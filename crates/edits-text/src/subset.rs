//! Fonts for PDF text: the subset of a font program that holds the glyphs
//! used, its widths, its subset tag and its ToUnicode map.

use std::collections::BTreeMap;

use crate::{FontId, PdfFont, get};

pub(crate) fn subset_font(id: FontId, remap: &subsetter::GlyphRemapper, to_uni: &BTreeMap<u16, String>) -> PdfFont {
    let f = get(id);
    // Glyph 0 (.notdef) is always kept by the subsetter.
    let program = subsetter::subset(f.data, f.index, remap).unwrap_or_else(|_| f.data.to_vec());
    let k = 1000.0 / f.units_per_em;
    let widths = remap
        .remapped_gids()
        .enumerate()
        .map(|(new, old)| {
            let adv = f.face.glyph_hor_advance(ttf_parser::GlyphId(old)).unwrap_or(0) as f32;
            (new as u16, adv * k)
        })
        .collect();
    PdfFont {
        program,
        widths,
        to_unicode: cmap(to_uni),
        base_font: format!("{}+{}", tag(to_uni), f.name),
        ascent: f.ascent * k,
        descent: f.descent * k,
        cap_height: f.cap_height * k,
        bbox: f.bbox.map(|v| v * k),
    }
}

/// A six-letter subset tag derived from the glyphs used.
fn tag(m: &BTreeMap<u16, String>) -> String {
    let mut h: u32 = 2_166_136_261;
    for (k, v) in m {
        for b in k.to_le_bytes().iter().chain(v.as_bytes()) {
            h = (h ^ *b as u32).wrapping_mul(16_777_619);
        }
    }
    (0..6).map(|i| (b'A' + ((h >> (i * 5)) % 26) as u8) as char).collect()
}

/// A ToUnicode CMap mapping each glyph to its text.
fn cmap(m: &BTreeMap<u16, String>) -> Vec<u8> {
    let mut s = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let entries: Vec<_> = m.iter().collect();
    for chunk in entries.chunks(100) {
        s += &format!("{} beginbfchar\n", chunk.len());
        for (g, t) in chunk {
            let hex: String = t.encode_utf16().map(|u| format!("{u:04X}")).collect();
            s += &format!("<{g:04X}> <{hex}>\n");
        }
        s += "endbfchar\n";
    }
    s += "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n";
    s.into_bytes()
}
