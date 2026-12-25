//! Which characters a font in a PDF can draw, and with which code. Edited
//! text is set in the file's own font when it has every character
//! (`session/text.rs`); a subset font has only the glyphs the file used, so
//! this reads the embedded program (TrueType, CFF or Type 1) to see which
//! glyphs are really there. A simple font that is not embedded is drawn by
//! the reader from its own copy, so all of its encoding counts.

use std::collections::{HashMap, HashSet};

use ttf_parser::{Face, GlyphId, OutlineBuilder, cff};

use super::font::{Font, FontKind, dict_of, stream_data};
use crate::pdf::object::Obj;
use crate::pdf::{PdfFile, Source};

/// What a font in a PDF can draw for new text (see [`drawable`]).
pub struct Drawable {
    /// The characters the font draws, each with the code that draws it. A
    /// space is here only when its code is known to draw nothing.
    pub chars: HashMap<char, u32>,
    /// A code the font's map names a space that moves the pen and draws
    /// nothing (an empty glyph, a Type 1 glyph named `space`, or any space
    /// of a font the reader supplies). None when the font has none: a code
    /// mapped to a space that draws ink is never one.
    pub space: Option<u32>,
}

/// The characters `font` can draw, each with the code that draws it, and
/// its blank space. None when the font cannot be used for new text at all
/// (Type3, vertical, a composite font without its program, a program that
/// cannot be read).
pub fn drawable<S: Source>(f: &PdfFile<S>, font: &Font) -> Option<Drawable> {
    if font.kind == FontKind::Type3 || font.vertical || font.approx_widths && font.kind == FontKind::Simple {
        return None;
    }
    let dict = f.get(font.dict?).ok()?.as_dict()?.clone();
    let desc = if font.kind == FontKind::Type0 {
        match dict.get(b"DescendantFonts").and_then(|o| f.resolve(o).ok()) {
            Some(Obj::Array(a)) => dict_of(f, a.first()),
            _ => None,
        }
    } else {
        None
    };
    let owner = desc.as_ref().unwrap_or(&dict);
    let fd = dict_of(f, owner.get(b"FontDescriptor"));
    let program = |k: &[u8]| fd.as_ref().and_then(|fd| fd.get(k)).and_then(|o| stream_data(f, o));
    let codes = font.candidate_codes();
    let keep = |has: &dyn Fn(u32) -> bool| -> HashSet<u32> { codes.iter().copied().filter(|&c| has(c)).collect() };
    // The codes whose glyph is there, and those known to draw nothing: a
    // glyph of the program other than .notdef with no outline.
    let (ok, blank): (HashSet<u32>, HashSet<u32>) = if let Some(p) = program(b"FontFile") {
        let names = type1_glyphs(&p);
        if names.is_empty() {
            return None;
        }
        let ok = keep(&|code| font.glyph_name(code).is_some_and(|n| names.contains(&n)));
        let blank = keep(&|code| ok.contains(&code) && font.glyph_name(code).as_deref() == Some("space"));
        (ok, blank)
    } else if let Some(p) = program(b"FontFile2") {
        let gids = if font.kind == FontKind::Type0 { Some(cid_to_gid(f, owner)) } else { None };
        let face = Face::parse(&p, 0).ok()?;
        let glyphs = present_glyphs(&face);
        let count = face.number_of_glyphs();
        let gid = |code: u32| match &gids {
            Some(map) => map(font.cid_of(code)),
            None => simple_gid(&face, font, code).map(|g| g.0),
        };
        let ok = keep(&|code| gid(code).is_some_and(|g| glyphs.contains(&g)));
        let blank = keep(&|code| gid(code).is_some_and(|g| g != 0 && g < count && !glyphs.contains(&g)));
        (ok, blank)
    } else if let Some(p) = program(b"FontFile3") {
        let open_type = Face::parse(&p, 0).ok();
        let table = match &open_type {
            Some(face) => face.tables().cff,
            None => cff::Table::parse(&p),
        };
        let (glyphs, count): (HashSet<u16>, u16) = match (&open_type, &table) {
            (Some(face), _) => (present_glyphs(face), face.number_of_glyphs()),
            (None, Some(t)) => {
                ((0..t.number_of_glyphs()).filter(|&g| drawn(t, GlyphId(g))).collect(), t.number_of_glyphs())
            }
            _ => return None,
        };
        let gid: Box<dyn Fn(u32) -> Option<u16>> = if font.kind == FontKind::Type0 {
            // CID-keyed: find each CID's glyph.
            let t = table?;
            let by_cid: HashMap<u32, u16> =
                (0..t.number_of_glyphs()).filter_map(|g| Some((t.glyph_cid(GlyphId(g))? as u32, g))).collect();
            let identity = by_cid.is_empty();
            Box::new(move |code| {
                let cid = font.cid_of(code);
                if identity { u16::try_from(cid).ok() } else { by_cid.get(&cid).copied() }
            })
        } else {
            Box::new(|code| {
                let g = match (&open_type, &table) {
                    (Some(face), _) => simple_gid(face, font, code),
                    (None, Some(t)) => font
                        .glyph_name(code)
                        .and_then(|n| t.glyph_index_by_name(&n))
                        .or_else(|| t.glyph_index(u8::try_from(code).ok()?)),
                    _ => None,
                };
                g.map(|g| g.0)
            })
        };
        let ok = keep(&|code| gid(code).is_some_and(|g| glyphs.contains(&g)));
        let blank = keep(&|code| gid(code).is_some_and(|g| g != 0 && g < count && !glyphs.contains(&g)));
        (ok, blank)
    } else if font.kind == FontKind::Simple && !font.embedded {
        // The reader supplies the font: its whole encoding is there, and
        // its spaces draw nothing.
        let all: HashSet<u32> = codes.iter().copied().collect();
        (all.clone(), all)
    } else {
        return None;
    };
    let mut chars = HashMap::new();
    let mut space = None;
    for &code in &codes {
        let Some(text) = font.text(code) else { continue };
        let mut cs = text.chars();
        let (Some(ch), None) = (cs.next(), cs.next()) else { continue };
        if ch == ' ' && space.is_none() && font.width(code) > 0.0 && blank.contains(&code) {
            space = Some(code);
        }
        if ch == '\u{FFFD}' || chars.contains_key(&ch) || font.width(code) <= 0.0 && ch != ' ' {
            continue;
        }
        // A space only when it draws nothing: a glyph with ink that the map
        // names a space (some producers map marks so) would draw in every gap.
        if ok.contains(&code) && (ch != ' ' || blank.contains(&code)) {
            chars.insert(ch, code);
        }
    }
    Some(Drawable { chars, space })
}

/// The font's descriptor: the descendant's for a Type0 font.
fn descriptor<S: Source>(f: &PdfFile<S>, font: &Font) -> Option<crate::pdf::Dict> {
    let dict = f.get(font.dict?).ok()?.as_dict()?.clone();
    let owner = if font.kind == FontKind::Type0 {
        match dict.get(b"DescendantFonts").and_then(|o| f.resolve(o).ok()) {
            Some(Obj::Array(a)) => dict_of(f, a.first())?,
            _ => return None,
        }
    } else {
        dict
    };
    dict_of(f, owner.get(b"FontDescriptor"))
}

/// The font's TrueType program (/FontFile2), parsed.
fn with_truetype<S: Source, T>(f: &PdfFile<S>, font: &Font, read: impl FnOnce(&Face) -> Option<T>) -> Option<T> {
    let fd = descriptor(f, font)?;
    let data = stream_data(f, fd.get(b"FontFile2")?)?;
    let face = Face::parse(&data, 0).ok()?;
    read(&face)
}

/// The least x-height (share of the em) a descriptor's /XHeight is taken at.
const MIN_X_HEIGHT: f32 = 0.3;

/// The height of lower-case letters as a share of the em: the descriptor's
/// /XHeight when above 0, else a TrueType program's OS/2 sxHeight, else the
/// top of its 'x'.
pub fn x_height<S: Source>(f: &PdfFile<S>, font: &Font) -> Option<f32> {
    if font.kind == FontKind::Type3 {
        return None;
    }
    let fd = descriptor(f, font);
    let given = fd.as_ref().and_then(|fd| fd.get(b"XHeight")).and_then(|o| f.resolve(o).ok()).and_then(|o| o.as_f32());
    // Glyph space is 1/1000 em for every kind but Type3. PowerPoint writes
    // 250 for every font, a height no text face has: below 0.3 em the
    // descriptor is not believed.
    if let Some(h) = given.map(|h| h / 1000.0).filter(|h| (MIN_X_HEIGHT..2.0).contains(h)) {
        return Some(h);
    }
    with_truetype(f, font, |face| {
        let em = face.units_per_em().max(1) as f32;
        if let Some(h) = face.x_height().filter(|h| *h > 0) {
            return Some(h as f32 / em);
        }
        let g = face.glyph_index('x').filter(|g| g.0 != 0)?;
        face.glyph_bounding_box(g).map(|b| b.y_max as f32 / em).filter(|h| *h > 0.0)
    })
}

/// The top of the alef (U+0627) in a TrueType program, as a share of the
/// em, when its cmap has one.
pub fn alef_height<S: Source>(f: &PdfFile<S>, font: &Font) -> Option<f32> {
    with_truetype(f, font, |face| {
        let g = face.glyph_index('\u{627}').filter(|g| g.0 != 0)?;
        face.glyph_bounding_box(g).map(|b| b.y_max as f32 / face.units_per_em().max(1) as f32).filter(|h| *h > 0.0)
    })
}

/// A simple TrueType or OpenType font's glyph for `code`: through the
/// Unicode cmap for its character, then the symbolic and Mac cmaps by
/// code, then the glyph name.
fn simple_gid(face: &Face, font: &Font, code: u32) -> Option<GlyphId> {
    let name = font.glyph_name(code);
    if let Some(ch) = name.as_deref().and_then(|n| super::encoding::glyph_text(n.as_bytes())).and_then(|t| {
        let mut c = t.chars();
        c.next().filter(|_| c.next().is_none())
    }) && let Some(g) = face.glyph_index(ch).filter(|g| g.0 != 0)
    {
        return Some(g);
    }
    if let Some(cmap) = face.tables().cmap {
        for sub in cmap.subtables {
            use ttf_parser::PlatformId::{Macintosh, Windows};
            let g = match (sub.platform_id, sub.encoding_id) {
                (Windows, 0) => sub.glyph_index(0xF000 + code).or_else(|| sub.glyph_index(code)),
                (Macintosh, 0) => sub.glyph_index(code),
                _ => None,
            };
            if let Some(g) = g.filter(|g| g.0 != 0) {
                return Some(g);
            }
        }
    }
    name.and_then(|n| face.glyph_index_by_name(&n)).filter(|g| g.0 != 0)
}

/// A CIDFontType2's CID to glyph map.
fn cid_to_gid<S: Source>(f: &PdfFile<S>, desc: &crate::pdf::Dict) -> Box<dyn Fn(u32) -> Option<u16>> {
    match desc.get(b"CIDToGIDMap").and_then(|o| stream_data(f, o)) {
        Some(map) => Box::new(move |cid| {
            let at = cid as usize * 2;
            map.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]))
        }),
        None => Box::new(|cid| u16::try_from(cid).ok()),
    }
}

struct Nothing;
impl OutlineBuilder for Nothing {
    fn move_to(&mut self, _: f32, _: f32) {}
    fn line_to(&mut self, _: f32, _: f32) {}
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
    fn close(&mut self) {}
}

fn drawn(t: &cff::Table, g: GlyphId) -> bool {
    t.outline(g, &mut Nothing).is_ok()
}

/// The glyphs of a font that draw something. A subset keeps the others'
/// places but empties them.
fn present_glyphs(face: &Face) -> HashSet<u16> {
    (1..face.number_of_glyphs()).filter(|&g| face.outline_glyph(GlyphId(g), &mut Nothing).is_some()).collect()
}

/// The glyph names in a Type 1 font program's CharStrings.
fn type1_glyphs(p: &[u8]) -> HashSet<String> {
    let mut out = HashSet::new();
    let Some(at) = p.windows(5).position(|w| w == b"eexec") else { return out };
    let mut i = at + 5;
    while i < p.len() && matches!(p[i], b' ' | b'\r' | b'\n' | b'\t') {
        i += 1;
    }
    let rest = &p[i..];
    let hex = rest.len() >= 4 && rest[..4].iter().all(u8::is_ascii_hexdigit);
    let cipher: Vec<u8> = if hex {
        let digits: Vec<u8> = rest
            .iter()
            .take_while(|c| c.is_ascii_hexdigit() || c.is_ascii_whitespace())
            .filter(|c| c.is_ascii_hexdigit())
            .map(|&c| (c as char).to_digit(16).unwrap_or(0) as u8)
            .collect();
        digits.chunks(2).map(|d| d[0] << 4 | d.get(1).copied().unwrap_or(0)).collect()
    } else {
        rest.to_vec()
    };
    let plain = decrypt(&cipher, 55665);
    let plain = plain.get(4..).unwrap_or_default();
    let Some(start) = plain.windows(12).position(|w| w == b"/CharStrings") else { return out };
    let mut i = start + 12;
    let white = |c: u8| matches!(c, b' ' | b'\r' | b'\n' | b'\t' | b'\x0c' | 0);
    let word = |i: &mut usize| -> &[u8] {
        *i = (*i).min(plain.len());
        while *i < plain.len() && white(plain[*i]) {
            *i += 1;
        }
        let s = *i;
        while *i < plain.len() && !white(plain[*i]) {
            *i += 1;
        }
        &plain[s..*i]
    };
    while i < plain.len() && out.len() < 70_000 {
        let w = word(&mut i);
        if w.is_empty() || w == b"end" {
            break;
        }
        let Some(name) = w.strip_prefix(b"/") else { continue };
        let name = String::from_utf8_lossy(name).into_owned();
        let Some(len) = std::str::from_utf8(word(&mut i)).ok().and_then(|n| n.parse::<usize>().ok()) else { break };
        let _rd = word(&mut i);
        // One space, then the charstring's bytes.
        i += 1 + len;
        out.insert(name);
    }
    out
}

/// Type 1 decryption (eexec and charstrings).
fn decrypt(data: &[u8], mut r: u16) -> Vec<u8> {
    data.iter()
        .map(|&c| {
            let p = c ^ (r >> 8) as u8;
            r = (c as u16).wrapping_add(r).wrapping_mul(52845).wrapping_add(22719);
            p
        })
        .collect()
}

/// What a font program says about glyphs a file's Unicode map leaves out
/// (or maps to nothing, as some producers do for the glyphs their shaping
/// made): text by code, and letters drawn as several glyphs (a dotless
/// shape and its dots, as Noto Naskh draws them) as groups of codes.
#[derive(Debug, Default)]
pub struct Recovered {
    pub text: HashMap<u32, String>,
    /// Codes drawn together for one text; the first is the letter's body.
    pub parts: Vec<(Vec<u32>, String)>,
}

/// Where the ink of a font's glyphs for `codes` is, left to right, as a
/// share of the size from the glyph's origin, by code; glyphs with no ink
/// are left out. Marks have no advance and are drawn over a letter to one
/// side of their origin, so the origin alone does not say which letter
/// they belong to; and a glyph mapped to a space may still draw ink.
pub fn ink<S: Source>(f: &PdfFile<S>, dict: &crate::pdf::Dict, font: &Font, codes: &[u32]) -> HashMap<u32, (f32, f32)> {
    let mut out = HashMap::new();
    let desc = if font.kind == FontKind::Type0 {
        match dict.get(b"DescendantFonts").and_then(|o| f.resolve(o).ok()) {
            Some(Obj::Array(a)) => dict_of(f, a.first()),
            _ => None,
        }
    } else {
        None
    };
    let owner = desc.as_ref().unwrap_or(dict);
    let Some(fd) = dict_of(f, owner.get(b"FontDescriptor")) else { return out };
    let Some(data) =
        ["FontFile2", "FontFile3"].iter().find_map(|k| fd.get(k.as_bytes()).and_then(|o| stream_data(f, o)))
    else {
        return out;
    };
    let Ok(face) = Face::parse(&data, 0) else { return out };
    let upem = face.units_per_em().max(1) as f32;
    let gid = cid_to_gid(f, owner);
    for &code in codes {
        let g = match font.kind {
            FontKind::Type0 => gid(font.cid_of(code)).map(GlyphId),
            _ => simple_gid(&face, font, code),
        };
        if let Some(b) = g.and_then(|g| face.glyph_bounding_box(g)).filter(|b| b.x_max > b.x_min && b.y_max > b.y_min) {
            out.insert(code, (b.x_min as f32 / upem, b.x_max as f32 / upem));
        }
    }
    out
}

/// Records a glyph's outline as text, in thousandths of the em rounded, so
/// the same glyph in two programs (a subset and the font it came from) gives
/// the same text.
struct Trace {
    k: f32,
    out: String,
}

impl Trace {
    fn pts(&mut self, op: char, p: &[f32]) {
        self.out.push(op);
        for v in p {
            self.out += &format!(" {}", (v * self.k).round() as i32);
        }
        self.out.push(';');
    }
}

impl OutlineBuilder for Trace {
    fn move_to(&mut self, x: f32, y: f32) {
        self.pts('M', &[x, y]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.pts('L', &[x, y]);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.pts('Q', &[x1, y1, x, y]);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.pts('C', &[x1, y1, x2, y2, x, y]);
    }
    fn close(&mut self) {
        self.out.push('Z');
    }
}

fn trace(face: &Face, g: GlyphId) -> String {
    let mut t = Trace { k: 1000.0 / face.units_per_em().max(1) as f32, out: String::new() };
    face.outline_glyph(g, &mut t);
    t.out
}

/// The outline of the glyph each of `codes` draws in a font's embedded
/// TrueType or OpenType program, as text (thousandths of the em): equal
/// texts are the same shape. Codes whose glyph is not found are left out;
/// a glyph with no ink gives an empty text. For checks that compare what a
/// file draws with what shaping gives (`edits-bench scripts-check`).
pub fn outlines<S: Source>(
    f: &PdfFile<S>,
    dict: &crate::pdf::Dict,
    font: &Font,
    codes: &[u32],
) -> HashMap<u32, String> {
    let mut out = HashMap::new();
    let desc = if font.kind == FontKind::Type0 {
        match dict.get(b"DescendantFonts").and_then(|o| f.resolve(o).ok()) {
            Some(Obj::Array(a)) => dict_of(f, a.first()),
            _ => None,
        }
    } else {
        None
    };
    let owner = desc.as_ref().unwrap_or(dict);
    let Some(fd) = dict_of(f, owner.get(b"FontDescriptor")) else { return out };
    let Some(data) =
        ["FontFile2", "FontFile3"].iter().find_map(|k| fd.get(k.as_bytes()).and_then(|o| stream_data(f, o)))
    else {
        return out;
    };
    let Ok(face) = Face::parse(&data, 0) else { return out };
    let gid = cid_to_gid(f, owner);
    for &code in codes {
        let g = match font.kind {
            FontKind::Type0 => gid(font.cid_of(code)).map(GlyphId),
            _ => simple_gid(&face, font, code),
        };
        if let Some(g) = g {
            out.insert(code, trace(&face, g));
        }
    }
    out
}

/// The outlines of glyphs `gids` of a font file (`index` in a collection),
/// as [`outlines`] gives them; None when the file is not a font.
pub fn face_outlines(data: &[u8], index: u32, gids: &[u16]) -> Option<Vec<String>> {
    let face = Face::parse(data, index).ok()?;
    Some(gids.iter().map(|&g| trace(&face, GlyphId(g))).collect())
}

/// Most glyphs a font is searched for (against hostile files).
const MAX_GLYPHS: u16 = 20_000;

/// Text for a font's glyphs from its embedded TrueType or OpenType program:
/// its character map read backwards, then its substitutions (contextual
/// forms, ligatures, one glyph made of several) followed back to the
/// letters they came from. None when the font has no such program.
pub fn recover<S: Source>(f: &PdfFile<S>, dict: &crate::pdf::Dict, font: &Font) -> Option<Recovered> {
    use ttf_parser::gsub::{SingleSubstitution, SubstitutionSubtable};
    let desc = if font.kind == FontKind::Type0 {
        match dict.get(b"DescendantFonts").and_then(|o| f.resolve(o).ok()) {
            Some(Obj::Array(a)) => dict_of(f, a.first()),
            _ => None,
        }
    } else {
        None
    };
    let owner = desc.as_ref().unwrap_or(dict);
    let fd = dict_of(f, owner.get(b"FontDescriptor"))?;
    let data = ["FontFile2", "FontFile3"].iter().find_map(|k| fd.get(k.as_bytes()).and_then(|o| stream_data(f, o)))?;
    let face = Face::parse(&data, 0).ok()?;
    let n = face.number_of_glyphs().min(MAX_GLYPHS);

    // Glyph to code.
    let mut code_of: HashMap<u16, u32> = HashMap::new();
    if font.kind == FontKind::Type0 {
        let gid = cid_to_gid(f, owner);
        for code in 0..(n as u32 * 4).min(65_536) {
            if let Some(g) = gid(font.cid_of(code)).filter(|g| *g < n) {
                code_of.entry(g).or_insert(code);
            }
        }
    } else {
        for code in 0..=255 {
            if let Some(g) = simple_gid(&face, font, code).filter(|g| g.0 < n) {
                code_of.entry(g.0).or_insert(code);
            }
        }
    }

    // Glyph to text: the character map backwards (plain letters before
    // presentation forms), then substitutions followed back.
    let mut text: HashMap<u16, String> = HashMap::new();
    if let Some(cmap) = face.tables().cmap {
        let mut best: HashMap<u16, char> = HashMap::new();
        for sub in cmap.subtables {
            if !sub.is_unicode() {
                continue;
            }
            sub.codepoints(|cp| {
                let (Some(c), Some(g)) = (char::from_u32(cp), sub.glyph_index(cp)) else { return };
                let form = |c: char| matches!(c as u32, 0xFB50..=0xFDFF | 0xFE70..=0xFEFF);
                let e = best.entry(g.0).or_insert(c);
                if form(*e) && !form(c) || form(*e) == form(c) && c < *e {
                    *e = c;
                }
            });
        }
        text.extend(best.into_iter().map(|(g, c)| (g, edits_text::script::fold_presentation(&c.to_string()))));
    }
    let mut parts: Vec<(Vec<u16>, u16)> = Vec::new();
    if let Some(gsub) = face.tables().gsub {
        let mut singles: Vec<(u16, u16)> = Vec::new();
        let mut ligatures: Vec<(Vec<u16>, u16)> = Vec::new();
        for lookup in gsub.lookups {
            for sub in lookup.subtables.into_iter::<SubstitutionSubtable>() {
                match sub {
                    SubstitutionSubtable::Single(s) => {
                        for g in 0..n {
                            let id = ttf_parser::GlyphId(g);
                            let out = match s {
                                SingleSubstitution::Format1 { coverage, delta } => {
                                    coverage.get(id).map(|_| (g as i32 + delta as i32) as u16)
                                }
                                SingleSubstitution::Format2 { coverage, substitutes } => {
                                    coverage.get(id).and_then(|k| substitutes.get(k)).map(|o| o.0)
                                }
                            };
                            if let Some(o) = out.filter(|o| *o < n) {
                                singles.push((g, o));
                            }
                        }
                    }
                    SubstitutionSubtable::Multiple(m) => {
                        for g in 0..n {
                            let Some(k) = m.coverage.get(ttf_parser::GlyphId(g)) else { continue };
                            let Some(seq) = m.sequences.get(k) else { continue };
                            let seq: Vec<u16> = seq.substitutes.into_iter().map(|o| o.0).collect();
                            if seq.len() > 1 && seq.iter().all(|o| *o < n) {
                                parts.push((seq, g));
                            } else if let [o] = seq.as_slice() {
                                singles.push((g, *o));
                            }
                        }
                    }
                    SubstitutionSubtable::Ligature(l) => {
                        for g in 0..n {
                            let Some(k) = l.coverage.get(ttf_parser::GlyphId(g)) else { continue };
                            let Some(set) = l.ligature_sets.get(k) else { continue };
                            for lig in set {
                                let mut seq = vec![g];
                                seq.extend(lig.components.into_iter().map(|o| o.0));
                                ligatures.push((seq, lig.glyph.0));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        // Followed back until nothing more is learnt (forms of forms).
        for _ in 0..6 {
            let before = text.len();
            for &(from, to) in &singles {
                if !text.contains_key(&to)
                    && let Some(t) = text.get(&from).cloned()
                {
                    text.insert(to, t);
                }
            }
            for (seq, lig) in &ligatures {
                if !text.contains_key(lig) {
                    let t: Option<String> = seq.iter().map(|g| text.get(g).cloned()).collect();
                    if let Some(t) = t {
                        text.insert(*lig, t);
                    }
                }
            }
            if text.len() == before {
                break;
            }
        }
    }
    let mut out = Recovered::default();
    for (g, t) in &text {
        if let Some(&code) = code_of.get(g)
            && !t.is_empty()
        {
            out.text.insert(code, t.clone());
        }
    }
    for (seq, from) in parts {
        let (Some(t), Some(codes)) =
            (text.get(&from), seq.iter().map(|g| code_of.get(g).copied()).collect::<Option<Vec<u32>>>())
        else {
            continue;
        };
        out.parts.push((codes, t.clone()));
    }
    // Longer groups first: a letter with two dots before one with one.
    out.parts.sort_by_key(|(c, _)| std::cmp::Reverse(c.len()));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encrypt(plain: &[u8], mut r: u16) -> Vec<u8> {
        plain
            .iter()
            .map(|&p| {
                let c = p ^ (r >> 8) as u8;
                r = (c as u16).wrapping_add(r).wrapping_mul(52845).wrapping_add(22719);
                c
            })
            .collect()
    }

    #[test]
    fn an_x_height_of_250_is_not_believed() {
        use crate::content::tests::pdf_with_fonts;
        let font = |h: u32| {
            format!(
                "<< /Type /Font /Subtype /TrueType /BaseFont /Times#20New#20Roman,Bold /FontDescriptor \
                 << /Type /FontDescriptor /FontName /Times#20New#20Roman,Bold /Flags 32 /XHeight {h} >> >>"
            )
        };
        for (h, want) in [(250, None), (480, Some(0.48))] {
            let pdf = pdf_with_fonts(b"BT /F1 24 Tf 72 700 Td (Closed set) Tj ET", &[&font(h)]);
            let f = crate::pdf::PdfFile::open(pdf).unwrap();
            let c = crate::content::page_content(&f, 0).unwrap();
            let run = c.elements.iter().find_map(|e| match e {
                crate::content::Element::Text(r) => Some(r),
                _ => None,
            });
            assert_eq!(x_height(&f, &run.unwrap().font), want, "XHeight {h}");
        }
    }

    #[test]
    fn type1_charstrings() {
        let body = b"xxxx/Private 8 dict dup begin /Subrs 0 array ND\n2 index /CharStrings 3 dict dup begin\n\
            /.notdef 3 RD \x01\x02\x03 ND\n/a 2 RD \x20\x0d ND\n/germandbls 4 -| abcd |-\nend\nend";
        let mut program = b"%!PS-AdobeFont-1.0: CMR10\ncurrentfile eexec\r\n".to_vec();
        program.extend(encrypt(body, 55665));
        let names = type1_glyphs(&program);
        let mut v: Vec<_> = names.into_iter().collect();
        v.sort();
        assert_eq!(v, [".notdef", "a", "germandbls"]);

        // The same in hex.
        let hex: String = encrypt(body, 55665).iter().map(|b| format!("{b:02x}")).collect();
        let mut program = b"currentfile eexec\n".to_vec();
        program.extend(hex.as_bytes());
        assert_eq!(type1_glyphs(&program).len(), 3);
    }
}
