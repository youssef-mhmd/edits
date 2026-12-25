//! What the content model needs from a font: how many bytes each code
//! takes, how wide each glyph is, what text it stands for, how tall the font
//! is, and whether the font is embedded (and complete or a subset).

use std::collections::HashMap;

use super::encoding::{Base, glyph_text};
use super::lex;
use crate::pdf::object::{Dict, Obj};
use crate::pdf::{PdfFile, Source, file::decode};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FontKind {
    /// Type1, TrueType, MMType1: one byte per code.
    Simple,
    /// Composite: codes of one or more bytes, widths by CID.
    Type0,
    /// Glyphs drawn by content streams, with their own matrix.
    Type3,
}

#[derive(Debug, Clone)]
pub struct Font {
    pub kind: FontKind,
    /// /BaseFont without a subset tag.
    pub name: String,
    /// The name had a subset tag (ABCDEF+): only the glyphs used are embedded.
    pub subset: bool,
    /// The font program is in the file.
    pub embedded: bool,
    pub bold: bool,
    pub italic: bool,
    /// Glyph widths were not in the file and are estimates.
    pub approx_widths: bool,
    /// Vertical writing (Identity-V and the like). Positions are then rough.
    pub vertical: bool,
    /// Above and below the baseline, as fractions of the font size.
    pub ascent: f64,
    pub descent: f64,
    /// Glyph space to text space (Type3 fonts have their own).
    pub matrix: [f64; 6],
    /// The font dictionary, when it is an indirect object.
    pub dict: Option<crate::pdf::Ref>,
    /// Text from the font program for codes the file's map leaves out.
    pub recovered: Option<std::sync::Arc<super::program::Recovered>>,
    /// Combining marks' ink, left to right, as a share of the size from the
    /// origin (embedded TrueType and OpenType fonts).
    pub mark_ink: HashMap<u32, (f32, f32)>,
    /// Codes the map calls white space whose glyphs draw ink (embedded
    /// TrueType and OpenType fonts).
    pub inked_blanks: std::collections::HashSet<u32>,
    codespace: Vec<(u32, u32, u8)>,
    /// Code to CID for Type0 fonts with an embedded CMap (None: identity).
    cids: Option<Ranges>,
    /// Widths in glyph space: by code for simple fonts, by CID for Type0.
    widths: HashMap<u32, f64>,
    default_width: f64,
    to_unicode: HashMap<u32, String>,
    /// Simple fonts: glyph names by code, from the encoding.
    names: HashMap<u32, String>,
    base: Option<Base>,
}

/// Code ranges mapped to a first value.
#[derive(Debug, Clone, Default)]
struct Ranges(Vec<(u32, u32, u32)>);

impl Ranges {
    fn get(&self, code: u32) -> Option<u32> {
        self.0.iter().rev().find(|(lo, hi, _)| (*lo..=*hi).contains(&code)).map(|(lo, _, v)| v + (code - lo))
    }
}

fn bytes_be(b: &[u8]) -> u32 {
    b.iter().take(4).fold(0, |a, &c| (a << 8) | c as u32)
}

/// Codespace and mappings read from a CMap stream.
#[derive(Default)]
struct CMap {
    codespace: Vec<(u32, u32, u8)>,
    /// bfchar/bfrange: code to text.
    text: HashMap<u32, String>,
    /// cidchar/cidrange: code to CID.
    cids: Ranges,
}

fn utf16be(b: &[u8]) -> String {
    let units: Vec<u16> = b.chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect();
    String::from_utf16_lossy(&units)
}

/// Ranges wider than this are clipped (hostile CMaps).
const MAX_RANGE: u32 = 0x10000;

fn read_cmap(data: &[u8]) -> CMap {
    let mut m = CMap::default();
    for op in lex::ops(data) {
        let a = &op.args;
        match op.name.as_slice() {
            b"endcodespacerange" => {
                for p in a.chunks(2) {
                    if let [Obj::Str(lo), Obj::Str(hi)] = p {
                        m.codespace.push((bytes_be(lo), bytes_be(hi), lo.len().clamp(1, 4) as u8));
                    }
                }
            }
            b"endbfchar" => {
                for p in a.chunks(2) {
                    if let [Obj::Str(c), Obj::Str(t)] = p {
                        m.text.insert(bytes_be(c), utf16be(t));
                    }
                }
            }
            b"endbfrange" => {
                for p in a.chunks(3) {
                    let [Obj::Str(lo), Obj::Str(hi), dst] = p else { continue };
                    let (lo, hi) = (bytes_be(lo), bytes_be(hi));
                    if hi < lo || hi - lo > MAX_RANGE {
                        continue;
                    }
                    match dst {
                        Obj::Str(t) if !t.is_empty() => {
                            // The last code unit counts up through the range.
                            let mut units: Vec<u16> =
                                t.chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect();
                            for code in lo..=hi {
                                m.text.insert(code, String::from_utf16_lossy(&units));
                                if let Some(last) = units.last_mut() {
                                    *last = last.wrapping_add(1);
                                }
                            }
                        }
                        Obj::Array(list) => {
                            for (code, t) in (lo..=hi).zip(list) {
                                if let Obj::Str(t) = t {
                                    m.text.insert(code, utf16be(t));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            b"endcidrange" => {
                for p in a.chunks(3) {
                    if let [Obj::Str(lo), Obj::Str(hi), cid] = p
                        && let Some(cid) = cid.as_int()
                    {
                        m.cids.0.push((bytes_be(lo), bytes_be(hi), cid.max(0) as u32));
                    }
                }
            }
            b"endcidchar" => {
                for p in a.chunks(2) {
                    if let [Obj::Str(c), cid] = p
                        && let Some(cid) = cid.as_int()
                    {
                        let c = bytes_be(c);
                        m.cids.0.push((c, c, cid.max(0) as u32));
                    }
                }
            }
            _ => {}
        }
    }
    m
}

/// The encoding written in a Type 1 font program's clear-text part:
/// `dup <code> /<name> put` entries. Empty for StandardEncoding or none.
fn type1_encoding(program: &[u8]) -> Vec<(u32, String)> {
    // The clear text ends where the encrypted part begins.
    let end = program.windows(5).position(|w| w == b"eexec").unwrap_or(program.len().min(64 * 1024));
    let head = &program[..end];
    let Some(start) = head.windows(9).position(|w| w == b"/Encoding") else { return Vec::new() };
    let mut out = Vec::new();
    let mut words = head[start..].split(|c| crate::pdf::object::is_white(*c)).filter(|w| !w.is_empty()).peekable();
    while let Some(w) = words.next() {
        if w == b"readonly" || w == b"def" {
            break;
        }
        if w == b"dup"
            && let Some(code) =
                words.next().and_then(|c| std::str::from_utf8(c).ok()).and_then(|c| c.parse::<u32>().ok())
            && let Some(name) = words.next().and_then(|n| n.strip_prefix(b"/"))
            && code < 256
        {
            out.push((code, String::from_utf8_lossy(name).into_owned()));
        }
    }
    out
}

/// A Unicode map's text that says nothing: empty, control characters, or
/// private-use characters.
fn unknown(t: &str) -> bool {
    t.chars().all(|c| c.is_control() || matches!(c as u32, 0xE000..=0xF8FF | 0xF0000..))
}

pub(super) fn stream_data<S: Source>(f: &PdfFile<S>, o: &Obj) -> Option<Vec<u8>> {
    match f.resolve(o).ok()? {
        Obj::Stream(d, raw) => decode(&d, &raw).ok(),
        _ => None,
    }
}

pub(super) fn dict_of<S: Source>(f: &PdfFile<S>, o: Option<&Obj>) -> Option<Dict> {
    f.resolve(o?).ok()?.as_dict().cloned()
}

fn numbers_of<S: Source>(f: &PdfFile<S>, o: Option<&Obj>) -> Vec<f64> {
    match o.and_then(|o| f.resolve(o).ok()) {
        Some(Obj::Array(a)) => {
            a.iter().map(|o| f.resolve(o).ok().and_then(|o| o.as_f32()).unwrap_or(0.0) as f64).collect()
        }
        _ => Vec::new(),
    }
}

impl Font {
    /// A font that draws nothing known: used when /Tf names a missing font.
    pub fn missing() -> Font {
        Font {
            kind: FontKind::Simple,
            name: String::new(),
            subset: false,
            embedded: false,
            bold: false,
            italic: false,
            approx_widths: true,
            vertical: false,
            ascent: 0.8,
            descent: -0.2,
            matrix: [0.001, 0.0, 0.0, 0.001, 0.0, 0.0],
            dict: None,
            recovered: None,
            mark_ink: HashMap::new(),
            inked_blanks: Default::default(),
            codespace: Vec::new(),
            cids: None,
            widths: HashMap::new(),
            default_width: 500.0,
            to_unicode: HashMap::new(),
            names: HashMap::new(),
            base: Some(Base::Standard),
        }
    }

    /// Reads a font dictionary.
    pub fn load<S: Source>(f: &PdfFile<S>, d: &Dict) -> Font {
        let mut font = Font::missing();
        font.kind = match d.name(b"Subtype") {
            Some(b"Type0") => FontKind::Type0,
            Some(b"Type3") => FontKind::Type3,
            _ => FontKind::Simple,
        };
        let base = d.name(b"BaseFont").map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
        if base.len() > 7 && base.as_bytes()[6] == b'+' && base[..6].bytes().all(|c| c.is_ascii_uppercase()) {
            font.subset = true;
            font.name = base[7..].to_string();
        } else {
            font.name = base;
        }
        let lower = font.name.to_ascii_lowercase();
        font.bold = ["bold", "black", "heavy", "demi"].iter().any(|k| lower.contains(k));
        font.italic = lower.contains("italic") || lower.contains("oblique");

        // Composite fonts keep widths and the descriptor in the descendant.
        let desc_font = if font.kind == FontKind::Type0 {
            match d.get(b"DescendantFonts").and_then(|o| f.resolve(o).ok()) {
                Some(Obj::Array(a)) => dict_of(f, a.first()),
                _ => None,
            }
        } else {
            None
        };
        let fd_owner = desc_font.as_ref().unwrap_or(d);
        if let Some(fd) = dict_of(f, fd_owner.get(b"FontDescriptor")) {
            font.embedded = [&b"FontFile"[..], b"FontFile2", b"FontFile3"].iter().any(|k| fd.get(k).is_some());
            let num = |k: &[u8]| fd.get(k).and_then(|o| f.resolve(o).ok()).and_then(|o| o.as_f32()).map(f64::from);
            if let Some(a) = num(b"Ascent").filter(|a| *a > 0.0 && *a < 3000.0) {
                font.ascent = a / 1000.0;
            }
            if let Some(dsc) = num(b"Descent").filter(|d| *d < 0.0 && *d > -3000.0) {
                font.descent = dsc / 1000.0;
            }
            let flags = num(b"Flags").unwrap_or(0.0) as u32;
            font.italic |= flags & 64 != 0 || num(b"ItalicAngle").is_some_and(|a| a.abs() > 1.0);
            font.bold |= flags & (1 << 18) != 0 || num(b"FontWeight").is_some_and(|w| w >= 600.0);
            if let Some(mw) = num(b"MissingWidth") {
                font.default_width = mw;
            }
        }

        match font.kind {
            FontKind::Type0 => font.load_type0(f, d, desc_font.as_ref()),
            FontKind::Simple | FontKind::Type3 => font.load_simple(f, d),
        }
        if let Some(data) = d.get(b"ToUnicode").and_then(|o| stream_data(f, o)) {
            font.to_unicode = read_cmap(&data).text;
        }
        // A map that leaves glyphs out (or maps them to nothing): the font
        // program may say what they are.
        let gaps =
            font.to_unicode.values().any(|t| unknown(t)) || font.kind == FontKind::Type0 && font.to_unicode.is_empty();
        // Where marks' ink is, to put them on the right letter, and which
        // glyphs mapped to white space draw ink all the same.
        if font.embedded {
            let mut marks = Vec::new();
            let mut blanks = Vec::new();
            for (&c, t) in &font.to_unicode {
                if !t.is_empty() && t.chars().all(|c| edits_text::script::is_mark(c, edits_text::script::MarkSet::All))
                {
                    marks.push(c);
                } else if !t.is_empty() && t.trim().is_empty() {
                    blanks.push(c);
                }
            }
            if !marks.is_empty() || !blanks.is_empty() {
                let ink = super::program::ink(f, d, &font, &[marks.as_slice(), blanks.as_slice()].concat());
                font.inked_blanks = blanks.into_iter().filter(|c| ink.contains_key(c)).collect();
                font.mark_ink = marks.into_iter().filter_map(|c| ink.get(&c).map(|&v| (c, v))).collect();
            }
        }
        if font.embedded && gaps {
            font.recovered = super::program::recover(f, d, &font).map(std::sync::Arc::new);
        }
        font
    }

    fn load_simple<S: Source>(&mut self, f: &PdfFile<S>, d: &Dict) {
        let first =
            d.get(b"FirstChar").and_then(|o| f.resolve(o).ok()).and_then(|o| o.as_int()).unwrap_or(0).max(0) as u32;
        let widths = numbers_of(f, d.get(b"Widths"));
        self.approx_widths = widths.is_empty();
        for (i, w) in widths.iter().enumerate() {
            self.widths.insert(first + i as u32, *w);
        }
        if self.kind == FontKind::Type3 {
            let m = numbers_of(f, d.get(b"FontMatrix"));
            if m.len() == 6 {
                self.matrix = [m[0], m[1], m[2], m[3], m[4], m[5]];
            }
            // Height from the glyphs' bounding box in glyph space.
            let bb = numbers_of(f, d.get(b"FontBBox"));
            if bb.len() == 4 && self.matrix[3] != 0.0 && bb[3] > bb[1] {
                self.ascent = (bb[3] * self.matrix[3]).clamp(0.1, 3.0);
                self.descent = (bb[1] * self.matrix[3]).clamp(-3.0, 0.0);
            }
            self.default_width = 0.0;
        }
        // Encoding: a base and differences.
        let symbolic = self.name.contains("Symbol") || self.name.contains("Dingbats");
        self.base = if symbolic { None } else { Some(Base::Standard) };
        match d.get(b"Encoding").and_then(|o| f.resolve(o).ok()) {
            Some(Obj::Name(n)) => self.base = Base::from_name(&n).or(self.base),
            Some(Obj::Dict(e)) => {
                if let Some(b) = e.name(b"BaseEncoding").and_then(Base::from_name) {
                    self.base = Some(b);
                }
                if let Some(Obj::Array(diff)) = e.get(b"Differences").and_then(|o| f.resolve(o).ok()) {
                    let mut code = 0u32;
                    for o in diff {
                        match o {
                            Obj::Int(c) => code = c.clamp(0, 255) as u32,
                            Obj::Name(n) => {
                                self.names.insert(code, String::from_utf8_lossy(&n).into_owned());
                                code += 1;
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
        // Without /Encoding, an embedded Type 1 font's own encoding applies
        // (TeX's symbol and math fonts rely on it).
        let has_encoding = d.get(b"Encoding").is_some();
        if !has_encoding
            && self.kind == FontKind::Simple
            && let Some(fd) = dict_of(f, d.get(b"FontDescriptor"))
            && let Some(program) = fd.get(b"FontFile").and_then(|o| stream_data(f, o))
        {
            let builtin = type1_encoding(&program);
            if !builtin.is_empty() {
                self.base = None;
                for (code, name) in builtin {
                    self.names.entry(code).or_insert(name);
                }
            }
        }
        if self.approx_widths && self.kind == FontKind::Simple {
            self.standard_widths();
        }
    }

    /// Widths for the standard fonts, which files may use without /Widths.
    fn standard_widths(&mut self) {
        let lower = self.name.to_ascii_lowercase();
        if lower.contains("courier") {
            self.default_width = 600.0;
            self.widths.clear();
            self.approx_widths = false;
            return;
        }
        let family = if lower.contains("times") {
            "Times"
        } else if lower.contains("helvetica") || lower.contains("arial") {
            "Helvetica"
        } else {
            return;
        };
        let face = match (family, self.bold, self.italic) {
            ("Times", false, false) => "Times-Roman",
            ("Times", true, false) => "Times-Bold",
            ("Times", false, true) => "Times-Italic",
            ("Times", true, true) => "Times-BoldItalic",
            (_, false, false) => "Helvetica",
            (_, true, false) => "Helvetica-Bold",
            (_, false, true) => "Helvetica-Oblique",
            _ => "Helvetica-BoldOblique",
        };
        let Some((_, table)) = super::base14::WIDTHS.iter().find(|(n, _)| *n == face) else { return };
        for code in 0..=255u32 {
            let name = match self.names.get(&code) {
                Some(n) => Some(n.as_str()),
                None => self.base.and_then(|b| b.name(code as u8)),
            };
            if let Some(name) = name
                && let Some((_, w)) = table.iter().find(|(n, _)| *n == name)
            {
                self.widths.insert(code, *w as f64);
            }
        }
        self.approx_widths = false;
    }

    fn load_type0<S: Source>(&mut self, f: &PdfFile<S>, d: &Dict, desc: Option<&Dict>) {
        match d.get(b"Encoding").and_then(|o| f.resolve(o).ok()) {
            Some(Obj::Name(n)) => {
                self.vertical = n.ends_with(b"-V");
                if !n.starts_with(b"Identity") {
                    // Predefined CJK CMaps: most codes are two bytes. Without
                    // the CMap files, CIDs are not known; widths fall back.
                    self.cids = Some(Ranges::default());
                }
            }
            Some(Obj::Stream(sd, raw)) => {
                if let Ok(data) = decode(&sd, &raw) {
                    let m = read_cmap(&data);
                    self.codespace = m.codespace;
                    self.cids = Some(m.cids);
                }
                self.vertical = sd.get(b"WMode").and_then(Obj::as_int) == Some(1);
            }
            _ => {}
        }
        let Some(desc) = desc else { return };
        self.default_width =
            desc.get(b"DW").and_then(|o| f.resolve(o).ok()).and_then(|o| o.as_f32()).map_or(1000.0, f64::from);
        let w = match desc.get(b"W").and_then(|o| f.resolve(o).ok()) {
            Some(Obj::Array(a)) => a,
            _ => Vec::new(),
        };
        let num = |o: &Obj| f.resolve(o).ok().and_then(|o| o.as_f32()).map(f64::from);
        let mut i = 0;
        while i < w.len() {
            let Some(first) = num(&w[i]) else { break };
            let first = first.max(0.0) as u32;
            match w.get(i + 1).map(|o| f.resolve(o).unwrap_or(Obj::Null)) {
                Some(Obj::Array(list)) => {
                    for (k, o) in list.iter().enumerate() {
                        if let Some(v) = num(o) {
                            self.widths.insert(first + k as u32, v);
                        }
                    }
                    i += 2;
                }
                Some(last) => {
                    let (Some(last), Some(v)) = (last.as_f32(), w.get(i + 2).and_then(num)) else { break };
                    let last = (last.max(0.0) as u32).min(first + MAX_RANGE);
                    for c in first..=last {
                        self.widths.insert(c, v);
                    }
                    i += 3;
                }
                None => break,
            }
        }
    }

    /// Splits a string operand into codes and their byte lengths.
    pub fn codes(&self, s: &[u8]) -> Vec<(u32, usize)> {
        if self.kind != FontKind::Type0 {
            return s.iter().map(|&c| (c as u32, 1)).collect();
        }
        let mut out = Vec::with_capacity(s.len() / 2);
        let mut i = 0;
        while i < s.len() {
            let mut len = 0;
            if !self.codespace.is_empty() {
                for n in 1..=4usize {
                    if i + n > s.len() {
                        break;
                    }
                    let c = bytes_be(&s[i..i + n]);
                    if self.codespace.iter().any(|&(lo, hi, l)| l as usize == n && (lo..=hi).contains(&c)) {
                        len = n;
                        break;
                    }
                }
            }
            if len == 0 {
                len = 2.min(s.len() - i);
            }
            out.push((bytes_be(&s[i..i + len]), len));
            i += len;
        }
        out
    }

    fn cid(&self, code: u32) -> u32 {
        match &self.cids {
            Some(r) => r.get(code).unwrap_or(code),
            None => code,
        }
    }

    /// The advance of a glyph in text space, for a font size of 1.
    pub fn width(&self, code: u32) -> f64 {
        let key = if self.kind == FontKind::Type0 { self.cid(code) } else { code };
        let w = self.widths.get(&key).copied().unwrap_or(self.default_width);
        w * self.matrix[0]
    }

    /// Codes worth trying when looking for the code of a character: every
    /// byte for simple fonts, the codes with known text for Type0 fonts.
    pub fn candidate_codes(&self) -> Vec<u32> {
        match self.kind {
            FontKind::Type0 => {
                let mut c: Vec<u32> = self.to_unicode.keys().copied().collect();
                c.sort_unstable();
                c
            }
            _ => (0..=255).collect(),
        }
    }

    /// A simple font's glyph name for `code`, from its encoding.
    pub fn glyph_name(&self, code: u32) -> Option<String> {
        if self.kind == FontKind::Type0 {
            return None;
        }
        if let Some(n) = self.names.get(&code) {
            return Some(n.clone());
        }
        self.base.and_then(|b| b.name(u8::try_from(code).ok()?)).map(str::to_string)
    }

    /// The CID of a Type0 font's code.
    pub fn cid_of(&self, code: u32) -> u32 {
        self.cid(code)
    }

    /// The bytes that stand for `code` in a string.
    pub fn code_bytes(&self, code: u32) -> Vec<u8> {
        if self.kind != FontKind::Type0 {
            return vec![code as u8];
        }
        let len = self
            .codespace
            .iter()
            .find(|&&(lo, hi, _)| (lo..=hi).contains(&code))
            .map_or(2, |&(_, _, l)| l as usize)
            .clamp(1, 4);
        (0..len).rev().map(|k| (code >> (8 * k)) as u8).collect()
    }

    /// The text a code stands for, if known.
    pub fn text(&self, code: u32) -> Option<String> {
        if let Some(t) = self.to_unicode.get(&code).filter(|t| !unknown(t)) {
            return Some(t.clone());
        }
        if let Some(t) = self.recovered.as_ref().and_then(|r| r.text.get(&code)) {
            return Some(t.clone());
        }
        if self.to_unicode.contains_key(&code) {
            return None;
        }
        if self.kind == FontKind::Type0 {
            return None;
        }
        if let Some(n) = self.names.get(&code) {
            return glyph_text(n.as_bytes());
        }
        let c = u8::try_from(code).ok()?;
        self.base.and_then(|b| b.name(c)).and_then(|n| glyph_text(n.as_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmaps_codespace_and_text() {
        let src = b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap
            1 begincodespacerange <0000> <FFFF> endcodespacerange
            2 beginbfchar <0003> <0020> <0024> <00660069> endbfchar
            1 beginbfrange <0010> <0012> <0041> endbfrange
            1 beginbfrange <0020> <0021> [<0061> <D83DDE00>] endbfrange
            endcmap CMapName currentdict /CMap defineresource pop end end";
        let m = read_cmap(src);
        assert_eq!(m.codespace, vec![(0, 0xFFFF, 2)]);
        assert_eq!(m.text[&3], " ");
        assert_eq!(m.text[&0x24], "fi");
        assert_eq!(m.text[&0x11], "B");
        assert_eq!(m.text[&0x21], "\u{1F600}");
    }

    #[test]
    fn type1_programs_own_encoding() {
        let program = b"%!PS-AdobeFont-1.0: CMSY10\n/Encoding 256 array\n0 1 255 {1 index exch /.notdef put} for\n\
            dup 102 /braceleft put\ndup 103 /braceright put\nreadonly def\ncurrentfile eexec\n\x81\x82";
        assert_eq!(type1_encoding(program), vec![(102, "braceleft".to_string()), (103, "braceright".to_string())]);
        assert!(type1_encoding(b"/Encoding StandardEncoding def currentfile eexec").is_empty());
    }

    #[test]
    fn codes_by_codespace() {
        let mut font = Font::missing();
        font.kind = FontKind::Type0;
        assert_eq!(font.codes(&[0, 0x41, 0x12]), vec![(0x41, 2), (0x12, 1)], "two bytes by default");
        font.codespace = vec![(0, 0x80, 1), (0x8140, 0x9FFC, 2)];
        assert_eq!(font.codes(&[0x41, 0x81, 0x40]), vec![(0x41, 1), (0x8140, 2)]);
    }
}
