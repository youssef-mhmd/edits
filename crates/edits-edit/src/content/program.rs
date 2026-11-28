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

/// The characters `font` can draw, each with the code that draws it. None
/// when the font cannot be used for new text at all (Type3, vertical, a
/// composite font without its program, a program that cannot be read).
pub fn drawable<S: Source>(f: &PdfFile<S>, font: &Font) -> Option<HashMap<char, u32>> {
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
    let ok: HashSet<u32> = if let Some(p) = program(b"FontFile") {
        let names = type1_glyphs(&p);
        if names.is_empty() {
            return None;
        }
        keep(&|code| font.glyph_name(code).is_some_and(|n| names.contains(&n)))
    } else if let Some(p) = program(b"FontFile2") {
        let gids = if font.kind == FontKind::Type0 { Some(cid_to_gid(f, owner)) } else { None };
        let face = Face::parse(&p, 0).ok()?;
        let glyphs = present_glyphs(&face);
        keep(&|code| match &gids {
            Some(map) => map(font.cid_of(code)).is_some_and(|g| glyphs.contains(&g)),
            None => simple_gid(&face, font, code).is_some_and(|g| glyphs.contains(&g.0)),
        })
    } else if let Some(p) = program(b"FontFile3") {
        let open_type = Face::parse(&p, 0).ok();
        let table = match &open_type {
            Some(face) => face.tables().cff,
            None => cff::Table::parse(&p),
        };
        let glyphs: HashSet<u16> = match (&open_type, &table) {
            (Some(face), _) => present_glyphs(face),
            (None, Some(t)) => (0..t.number_of_glyphs()).filter(|&g| drawn(t, GlyphId(g))).collect(),
            _ => return None,
        };
        if font.kind == FontKind::Type0 {
            // CID-keyed: find each CID's glyph.
            let t = table?;
            let by_cid: HashMap<u32, u16> =
                (0..t.number_of_glyphs()).filter_map(|g| Some((t.glyph_cid(GlyphId(g))? as u32, g))).collect();
            let identity = by_cid.is_empty();
            keep(&|code| {
                let cid = font.cid_of(code);
                let g = if identity { u16::try_from(cid).ok() } else { by_cid.get(&cid).copied() };
                g.is_some_and(|g| glyphs.contains(&g))
            })
        } else {
            keep(&|code| {
                let g = match (&open_type, &table) {
                    (Some(face), _) => simple_gid(face, font, code),
                    (None, Some(t)) => font
                        .glyph_name(code)
                        .and_then(|n| t.glyph_index_by_name(&n))
                        .or_else(|| t.glyph_index(u8::try_from(code).ok()?)),
                    _ => None,
                };
                g.is_some_and(|g| glyphs.contains(&g.0))
            })
        }
    } else if font.kind == FontKind::Simple && !font.embedded {
        // The reader supplies the font: its whole encoding is there.
        codes.iter().copied().collect()
    } else {
        return None;
    };
    let mut out = HashMap::new();
    for &code in &codes {
        let Some(text) = font.text(code) else { continue };
        let mut chars = text.chars();
        let (Some(ch), None) = (chars.next(), chars.next()) else { continue };
        if ch == '\u{FFFD}' || out.contains_key(&ch) || font.width(code) <= 0.0 && ch != ' ' {
            continue;
        }
        if ok.contains(&code) {
            out.insert(ch, code);
        }
    }
    Some(out)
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
