//! A paragraph's text in pieces, each with the look of the run that drew
//! it (font, size, colour, rise, horizontal scale). Spans end at byte
//! offsets into the paragraph's text; on every wire offsets are UTF-16 code
//! units, converted only here (`utf16_to_byte`, `byte_to_utf16`).

use serde::{Deserialize, Serialize};

use crate::session::ParaStyle;

/// A fill colour as the file set it: its colour space (`DeviceGray`,
/// `DeviceRGB`, `DeviceCMYK` or a /ColorSpace resource name) and operands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LookPaint {
    pub space: String,
    pub args: Vec<f32>,
}

/// How a piece of text looks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunLook {
    /// The font the file used.
    pub pdf_font: String,
    /// A glyph drawn in that font (content stream, operator, glyph), to find
    /// the font object (`OwnFonts::get`). It is any glyph of the font in the
    /// paragraph (the first read), not one of this span's: every look in
    /// one font names the same glyph, so runs of it read as one span.
    #[serde(default)]
    pub own: Option<[u32; 3]>,
    /// The installed family the text is set in, and its style.
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    pub size: f32,
    /// RGB, 0 to 1.
    pub color: [f32; 3],
    /// The colour as the file set it; None: `color` as RGB.
    #[serde(default)]
    pub paint: Option<LookPaint>,
    /// Points above the line's baseline.
    #[serde(default)]
    pub rise: f32,
    /// Horizontal scaling (Tz / 100).
    #[serde(default = "one")]
    pub h_scale: f32,
}

fn one() -> f32 {
    1.0
}

/// A piece of text with one look: it starts where the one before ends (the
/// first at 0) and ends at byte `end` of the text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub end: usize,
    pub look: RunLook,
}

/// `spans` cover `text` exactly: there is at least one unless the text is
/// empty, their ends rise, the last ends at the text's end, and every end
/// is on a character boundary.
pub fn check(text: &str, spans: &[Span]) -> bool {
    if text.is_empty() {
        // An emptied text may keep one empty span, for the look to type in.
        return spans.len() <= 1 && spans.iter().all(|s| s.end == 0);
    }
    let mut at = 0;
    for s in spans {
        if s.end <= at || !text.is_char_boundary(s.end) {
            return false;
        }
        at = s.end;
    }
    at == text.len()
}

/// The byte offset of UTF-16 offset `u` in `text`: clamped to the text's
/// end, and an offset inside a character gives that character's start.
pub fn utf16_to_byte(text: &str, u: u32) -> usize {
    let mut n = 0u32;
    for (b, c) in text.char_indices() {
        let next = n + c.len_utf16() as u32;
        if next > u {
            return b;
        }
        n = next;
    }
    text.len()
}

/// The UTF-16 offset of byte offset `b` in `text` (clamped to the end; a
/// byte inside a character counts from that character's start).
pub fn byte_to_utf16(text: &str, b: usize) -> u32 {
    text.char_indices().take_while(|(i, c)| i + c.len_utf8() <= b).map(|(_, c)| c.len_utf16() as u32).sum()
}

/// The single look a paragraph had before spans: its style's.
pub(crate) fn look_of_style(s: &ParaStyle) -> RunLook {
    RunLook {
        pdf_font: s.pdf_font.clone(),
        own: s.own,
        family: s.family.clone(),
        bold: s.bold,
        italic: s.italic,
        size: s.size,
        color: s.color,
        paint: None,
        rise: 0.0,
        h_scale: 1.0,
    }
}

/// Spans from a look per character of `text` (adjacent equal looks merged).
pub(crate) fn from_chars(text: &str, looks: &[RunLook], per_char: &[usize]) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    for ((b, c), &k) in text.char_indices().zip(per_char) {
        let end = b + c.len_utf8();
        match out.last_mut() {
            Some(s) if s.look == looks[k] => s.end = end,
            _ => out.push(Span { end, look: looks[k].clone() }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::layout::layout;
    use crate::content::page_content;
    use crate::content::tests::{HELV, pdf_with, pdf_with_fonts};
    use crate::pdf::PdfFile;
    use crate::session::Paragraph;
    use crate::textedit::read::read_paragraphs;

    const HELV_BOLD: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>";

    fn paragraphs(pdf: Vec<u8>) -> Vec<(Paragraph, Vec<crate::session::OrigLine>)> {
        let f = PdfFile::open(pdf).unwrap();
        let c = page_content(&f, 0).unwrap();
        read_paragraphs(&c, &layout(&c))
    }

    /// A one-page PDF with `content`, font F1 (Helvetica) and colour space
    /// CS0, a Separation.
    fn with_spot(content: &[u8]) -> Vec<u8> {
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
             /Resources << /Font << /F1 5 0 R >> /ColorSpace << /CS0 6 0 R >> >> >>"
                .to_string(),
            format!("<< /Length {} >>\nstream\n{}\nendstream", content.len(), String::from_utf8_lossy(content)),
            HELV.to_string(),
            "[/Separation /Spot /DeviceCMYK << /FunctionType 2 /Domain [0 1] /C0 [0 0 0 0] /C1 [0 1 0 0] /N 1 >>]"
                .to_string(),
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", i + 1, o).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes(),
        );
        out
    }

    /// The spans' texts in byte form, from their views.
    fn texts(p: &Paragraph) -> Vec<String> {
        let units: Vec<u16> = p.text.encode_utf16().collect();
        p.spans.iter().map(|s| String::from_utf16_lossy(&units[s.start as usize..s.end as usize])).collect()
    }

    fn byte_spans(p: &Paragraph) -> Vec<Span> {
        p.spans.iter().map(|s| Span { end: utf16_to_byte(&p.text, s.end), look: s.look.clone() }).collect()
    }

    #[test]
    fn a_bold_word_reads_as_its_own_span() {
        let src = b"BT /F1 12 Tf 72 700 Td (A ) Tj /F2 12 Tf (bold) Tj /F1 12 Tf ( word) Tj ET";
        let ps = paragraphs(pdf_with_fonts(src, &[HELV, HELV_BOLD]));
        let p = &ps[0].0;
        assert_eq!(p.text, "A bold word");
        assert_eq!(texts(p), ["A ", "bold", " word"], "the space drawn in F1 is F1's");
        assert!(p.spans[1].look.bold && !p.spans[0].look.bold && !p.spans[2].look.bold);
        assert!(p.mixed);
        assert!(!p.style.bold, "the block's look is the most used");
        assert!(check(&p.text, &byte_spans(p)));
    }

    #[test]
    fn a_raised_small_run_reads_as_a_superscript() {
        let src = b"BT /F1 12 Tf 72 700 Td (Area 5 m) Tj /F1 7 Tf 4 Ts (2) Tj 0 Ts /F1 12 Tf ( here) Tj ET";
        let ps = paragraphs(pdf_with(src, HELV));
        let p = &ps[0].0;
        assert_eq!(texts(p), ["Area 5 m", "2", " here"]);
        let look = &p.spans[1].look;
        assert!((3.5..=4.5).contains(&look.rise), "{look:?}");
        assert_eq!(look.size, 7.0);
        assert_eq!(p.spans[0].look.rise, 0.0);
        assert!(p.mixed);
    }

    #[test]
    fn a_gap_after_a_superscript_is_the_bodys() {
        // No space is drawn after the "2": the gap is a space put in.
        let src = b"BT /F1 12 Tf 72 700 Td (m) Tj /F1 7 Tf 4 Ts (2) Tj 0 Ts /F1 12 Tf [-500 (here)] TJ ET";
        let ps = paragraphs(pdf_with(src, HELV));
        let p = &ps[0].0;
        assert_eq!(texts(p), ["m", "2", " here"]);
        assert_eq!((p.spans[2].look.size, p.spans[2].look.rise), (12.0, 0.0));
        assert_eq!(p.spans[2].look, p.spans[0].look);
    }

    #[test]
    fn a_superscript_raised_by_tm_reads_as_one() {
        // As Word writes it: no Ts, the "2" set on its own raised baseline.
        let src = b"BT /F1 12 Tf 1 0 0 1 72 700 Tm (m) Tj /F1 7 Tf 1 0 0 1 82 704 Tm (2) Tj             /F1 12 Tf 1 0 0 1 86 700 Tm ( here) Tj ET";
        let ps = paragraphs(pdf_with(src, HELV));
        let p = &ps[0].0;
        assert_eq!(texts(p), ["m", "2", " here"]);
        assert!((p.spans[1].look.rise - 4.0).abs() < 0.01, "{:?}", p.spans[1].look);
        assert_eq!(p.spans[1].look.size, 7.0);
    }

    #[test]
    fn black_set_explicitly_is_the_initial_black() {
        let src = b"BT /F1 12 Tf 72 700 Td (one ) Tj 0 g (two ) Tj 0 0 0 rg (three) Tj ET";
        let ps = paragraphs(pdf_with(src, HELV));
        assert_eq!(ps[0].0.spans.len(), 1, "{:?}", texts(&ps[0].0));
        assert_eq!(ps[0].0.spans[0].look.paint, None);
    }

    #[test]
    fn float_noise_does_not_split_a_look() {
        // The same 12 pt reached by two matrices: 12 x 1 and 120 x 0.1.
        let src = b"BT /F1 12 Tf 1 0 0 1 72 700 Tm (one ) Tj /F1 120 Tf 0.1 0 0 0.1 100 700 Tm (two) Tj ET";
        let ps = paragraphs(pdf_with(src, HELV));
        assert_eq!(ps[0].0.spans.len(), 1, "{:?}", ps[0].0.spans);
    }

    #[test]
    fn odd_runs_read_without_panic() {
        // A run of size 0, a degenerate matrix and positions that overflow.
        let srcs: [&[u8]; 3] = [
            b"BT /F1 12 Tf 72 700 Td (ab) Tj /F1 0 Tf (zero) Tj /F1 12 Tf (cd) Tj ET",
            b"BT /F1 12 Tf 72 700 Td (ab) Tj 0 0 0 0 0 0 Tm (gone) Tj ET",
            b"BT /F1 12 Tf 72 700 Td (ab) Tj 1e39 1e39 Td (far) Tj -1e39 -1e39 Td (back) Tj ET",
        ];
        for src in srcs {
            for (p, _) in paragraphs(pdf_with(src, HELV)) {
                assert!(check(&p.text, &byte_spans(&p)), "{:?} {:?}", p.text, p.spans);
            }
        }
    }

    #[test]
    fn a_spot_colour_is_kept_in_the_look() {
        let src = b"/CS0 cs 1 scn BT /F1 12 Tf 72 700 Td (Spot words) Tj ET";
        let ps = paragraphs(with_spot(src));
        let p = &ps[0].0;
        assert_eq!(p.spans.len(), 1);
        assert_eq!(p.spans[0].look.paint, Some(LookPaint { space: "CS0".into(), args: vec![1.0] }));
        assert!(!p.mixed);
    }

    #[test]
    fn a_pattern_colour_is_not_kept() {
        let src = b"/Pattern cs /P0 scn BT /F1 12 Tf 72 700 Td (Patterned) Tj ET";
        let ps = paragraphs(pdf_with(src, HELV));
        assert_eq!(ps[0].0.spans[0].look.paint, None);
    }

    #[test]
    fn a_colour_change_inside_one_font_is_a_new_span() {
        let src = b"BT /F1 12 Tf 72 700 Td (Black ) Tj 1 0 0 rg (red) Tj 0 g ( black again) Tj ET";
        let ps = paragraphs(pdf_with(src, HELV));
        let p = &ps[0].0;
        assert_eq!(texts(p), ["Black ", "red", " black again"]);
        assert_eq!(p.spans[1].look.color, [1.0, 0.0, 0.0]);
        assert_eq!(p.style.color, [0.0, 0.0, 0.0], "the most used colour");
        assert!(p.mixed);
    }

    #[test]
    fn spans_cover_the_text() {
        let pdfs = [
            pdf_with_fonts(b"BT /F1 12 Tf 72 700 Td (A ) Tj /F2 12 Tf (bold) Tj /F1 12 Tf ( word) Tj ET", &[HELV, HELV_BOLD]),
            pdf_with(b"BT /F1 12 Tf 72 700 Td (Area 5 m) Tj /F1 7 Tf 4 Ts (2) Tj 0 Ts /F1 12 Tf ( here) Tj ET", HELV),
            pdf_with(b"BT /F1 12 Tf 72 700 Td (Black ) Tj 1 0 0 rg (red) Tj 0 g ( black again) Tj ET", HELV),
            // Two lines, the first ending in a hyphen, the second in another colour.
            pdf_with(
                b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over the ever-) Tj T* 0 0 1 rg (lasting dog.) Tj ET",
                HELV,
            ),
            // Arabic with a mark: beh with a fatha, and an alef; then a Latin word.
            pdf_with(
                b"BT /F1 10 Tf 72 700 Td /Span <</ActualText <FEFF0628>>> BDC (m) Tj EMC ET \
                  BT /F1 10 Tf 74 700 Td /Span <</ActualText <FEFF064E>>> BDC (i) Tj EMC ET \
                  BT /F1 10 Tf 82 700 Td /Span <</ActualText <FEFF0627>>> BDC (l) Tj EMC ET",
                HELV,
            ),
            // Glyphs with no text.
            pdf_with(b"BT /F1 10 Tf 72 700 Td <0102> Tj (ab) Tj ET", HELV),
        ];
        let mut n = 0;
        for pdf in pdfs {
            for (p, lines) in paragraphs(pdf) {
                let spans = byte_spans(&p);
                assert!(check(&p.text, &spans), "{:?} {:?}", p.text, texts(&p));
                assert_eq!(p.spans.first().map(|s| s.start), (!p.text.is_empty()).then_some(0));
                for l in &lines {
                    assert!(!l.looks.is_empty() || l.text.is_empty(), "{l:?}");
                    assert!(l.looks.windows(2).all(|w| w[0] != w[1]), "merged: {l:?}");
                }
                n += 1;
            }
        }
        assert!(n >= 6, "{n}");
    }

    #[test]
    fn utf16_offsets_round_trip() {
        let text = "a\u{1F600}\u{628}";
        for (u, b) in [(0, 0), (1, 1), (3, 5), (4, 7)] {
            assert_eq!(utf16_to_byte(text, u), b, "utf16 {u}");
            assert_eq!(byte_to_utf16(text, b), u, "byte {b}");
        }
        assert_eq!(utf16_to_byte(text, 2), 1, "inside the surrogate pair");
        assert_eq!(utf16_to_byte(text, 99), text.len(), "clamped");
        assert_eq!(byte_to_utf16(text, 99), 4);
    }

    #[test]
    fn check_rejects_what_does_not_cover() {
        let look = RunLook {
            pdf_font: String::new(),
            own: None,
            family: String::new(),
            bold: false,
            italic: false,
            size: 10.0,
            color: [0.0; 3],
            paint: None,
            rise: 0.0,
            h_scale: 1.0,
        };
        let s = |end| Span { end, look: look.clone() };
        assert!(check("", &[]));
        assert!(check("", &[s(0)]), "an emptied text keeps one empty span");
        assert!(!check("ab", &[]));
        assert!(!check("ab", &[s(1)]));
        assert!(!check("ab", &[s(1), s(1), s(2)]));
        assert!(check("ab", &[s(1), s(2)]));
        assert!(!check("\u{628}", &[s(1), s(2)]), "not on a character boundary");
    }
}
