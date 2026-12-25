//! A paragraph's text in pieces, each with the look of the run that drew
//! it (font, size, colour, rise, horizontal scale, underline). Spans end at byte
//! offsets into the paragraph's text; on every wire offsets are UTF-16 code
//! units, converted only here (`utf16_to_byte`, `byte_to_utf16`).

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::session::{ParaStyle, StylePatch};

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
    /// Underlined: a filled rule under the run, drawn in its colour.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub underline: bool,
    /// The face and colour the file drew the look in (None for looks not
    /// read from the file). Kept through every patch: a look patched back
    /// to them takes the file's font and paint again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileLook>,
}

/// What a look read from the file had (see `RunLook::file`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileLook {
    pub own: Option<[u32; 3]>,
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    pub color: [f32; 3],
    pub paint: Option<LookPaint>,
}

impl RunLook {
    /// This look's face and colour as the file's (`RunLook::file`).
    pub(crate) fn read_as_file(mut self) -> RunLook {
        self.file = Some(FileLook {
            own: self.own,
            family: self.family.clone(),
            bold: self.bold,
            italic: self.italic,
            color: self.color,
            paint: self.paint.clone(),
        });
        self
    }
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

/// The single look a paragraph had before spans: its style's, as the file's.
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
        underline: false,
        file: None,
    }
    .read_as_file()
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

/// Looks are kept to a thousandth of a point, as they are read.
fn r3(v: f32) -> f32 {
    (v * 1000.0).round() / 1000.0
}

/// Adjacent spans with equal looks joined and empty spans dropped (a text
/// that is empty keeps one empty span).
pub(crate) fn merge(spans: Vec<Span>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for s in spans {
        match out.last_mut() {
            None => out.push(s),
            Some(last) if s.end <= last.end => {}
            Some(last) if last.end == 0 => *last = s,
            Some(last) if last.look == s.look => last.end = s.end,
            Some(_) => out.push(s),
        }
    }
    out
}

/// `spans` of `old` made to cover `new`. The common prefix and suffix (by
/// characters) keep their looks and removed text takes its looks with it.
/// Inserted text takes the look of the character before it (at the start,
/// of the first); `typing` is a look for an insertion exactly at its byte
/// offset. An emptied text keeps one empty span with the first look.
pub(crate) fn follow(old: &str, spans: &[Span], new: &str, typing: Option<(usize, &RunLook)>) -> Vec<Span> {
    follow_at(old, spans, new, typing, None)
}

/// [`follow`] told where the change ends in `new` (a byte offset: the caret
/// after typing, Backspace or Delete). Where repeated characters make the
/// change ambiguous ("ll" less one "l"), the change is taken to end there;
/// a point no smallest change ends at is ignored.
pub(crate) fn follow_at(
    old: &str,
    spans: &[Span],
    new: &str,
    typing: Option<(usize, &RunLook)>,
    end: Option<usize>,
) -> Vec<Span> {
    let Some(first) = spans.first() else { return Vec::new() };
    if new.is_empty() {
        return vec![Span { end: 0, look: first.look.clone() }];
    }
    // The old text's look per character, as an index into `looks`.
    let mut looks: Vec<RunLook> = spans.iter().map(|s| s.look.clone()).collect();
    let mut old_looks: Vec<usize> = Vec::with_capacity(old.len());
    let mut k = 0;
    for (b, _) in old.char_indices() {
        while k + 1 < spans.len() && spans[k].end <= b {
            k += 1;
        }
        old_looks.push(k);
    }
    let old_c: Vec<char> = old.chars().collect();
    let new_c: Vec<char> = new.chars().collect();
    let mut p = 0;
    while p < old_c.len() && p < new_c.len() && old_c[p] == new_c[p] {
        p += 1;
    }
    let mut s = 0;
    while s < old_c.len() - p && s < new_c.len() - p && old_c[old_c.len() - 1 - s] == new_c[new_c.len() - 1 - s] {
        s += 1;
    }
    // The change ending at `end`, when that is as small a change.
    if let Some(tail) = end.filter(|&e| new.is_char_boundary(e)).map(|e| &new[e..])
        && old.ends_with(tail)
    {
        let s_at = tail.chars().count();
        let p_at = p.min(old_c.len().saturating_sub(s_at)).min(new_c.len() - s_at);
        if p_at + s_at == p + s {
            (p, s) = (p_at, s_at);
        }
    }
    let inserted = new_c.len() - p - s;
    let fill = if p > 0 { old_looks[p - 1] } else { 0 };
    let typed = match typing {
        Some((at, look)) if inserted > 0 && new.char_indices().nth(p).map(|(b, _)| b) == Some(at) => {
            looks.push(look.clone());
            Some(looks.len() - 1)
        }
        _ => None,
    };
    let mut per_char = Vec::with_capacity(new_c.len());
    per_char.extend(old_looks[..p].iter().copied());
    per_char.extend(std::iter::repeat_n(typed.unwrap_or(fill), inserted));
    per_char.extend(old_looks[old_c.len() - s..].iter().copied());
    from_chars(new, &looks, &per_char)
}

/// `look` with `patch` applied. A family, bold or italic that changes the
/// face drops the own font (it cannot draw another face), a colour drops
/// the file's paint, a size sets the size, and a script sets size and rise
/// from the block's main size. A face or colour patched back to the file's
/// takes the file's font or paint again. An underline changes nothing else.
pub(crate) fn patch_look(look: &RunLook, patch: &StylePatch, main: f32) -> RunLook {
    let mut l = look.clone();
    if let Some(f) = &patch.family
        && !f.trim().is_empty()
        && f.trim() != l.family
    {
        l.family = f.trim().to_string();
        l.own = None;
    }
    if let Some(b) = patch.bold
        && b != l.bold
    {
        l.bold = b;
        l.own = None;
    }
    if let Some(i) = patch.italic
        && i != l.italic
    {
        l.italic = i;
        l.own = None;
    }
    if let Some(c) = patch.color {
        let c = c.map(|v| r3(v.clamp(0.0, 1.0)));
        if c != l.color {
            l.color = c;
            l.paint = None;
        }
    }
    if let Some(f) = &look.file {
        if (patch.family.is_some() || patch.bold.is_some() || patch.italic.is_some())
            && (&l.family, l.bold, l.italic) == (&f.family, f.bold, f.italic)
        {
            l.own = f.own;
        }
        if patch.color.is_some() && l.color == f.color {
            l.paint = f.paint.clone();
        }
    }
    if let Some(size) = patch.size
        && size.is_finite()
    {
        l.size = r3(size.clamp(1.0, 400.0));
    }
    if let Some(u) = patch.underline {
        l.underline = u;
    }
    let (size, rise) = match patch.script.as_deref() {
        Some("super") => (Some(0.65 * main), Some(0.35 * main)),
        Some("sub") => (Some(0.65 * main), Some(-0.15 * main)),
        Some("none") => (Some(main), Some(0.0)),
        _ => (None, None),
    };
    if let (Some(size), Some(rise)) = (size, rise)
        && main.is_finite()
    {
        l.size = r3(size);
        l.rise = r3(rise);
    }
    l
}

/// `spans` of `text` with `patch` applied to the bytes in `range`.
pub(crate) fn format(text: &str, spans: &[Span], range: Range<usize>, patch: &StylePatch, main: f32) -> Vec<Span> {
    let mut start = range.start.min(text.len());
    let mut end = range.end.min(text.len());
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if start >= end {
        return spans.to_vec();
    }
    let mut out = Vec::with_capacity(spans.len() + 2);
    let mut at = 0;
    for s in spans {
        let (a, b) = (at, s.end);
        at = s.end;
        let (ia, ib) = (a.max(start), b.min(end));
        if ia >= ib {
            out.push(s.clone());
            continue;
        }
        if a < ia {
            out.push(Span { end: ia, look: s.look.clone() });
        }
        out.push(Span { end: ib, look: patch_look(&s.look, patch, main) });
        if ib < b {
            out.push(Span { end: b, look: s.look.clone() });
        }
    }
    merge(out)
}

#[cfg(test)]
pub(crate) mod tests {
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
    pub(crate) fn with_spot(content: &[u8]) -> Vec<u8> {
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

    fn look(bold: bool) -> RunLook {
        RunLook {
            pdf_font: "F1".into(),
            own: Some([0, 0, 0]),
            family: "Arial".into(),
            bold,
            italic: false,
            size: 12.0,
            color: [0.0; 3],
            paint: None,
            rise: 0.0,
            h_scale: 1.0,
            underline: false,
            file: None,
        }
    }

    fn sp(end: usize, bold: bool) -> Span {
        Span { end, look: look(bold) }
    }

    fn ends(s: &[Span]) -> Vec<(usize, bool)> {
        s.iter().map(|s| (s.end, s.look.bold)).collect()
    }

    fn rbr() -> Vec<Span> {
        vec![sp(2, false), sp(6, true), sp(8, false)]
    }

    #[test]
    fn follow_typing_after_a_bold_word_continues_bold() {
        let out = follow("a BOLD b", &rbr(), "a BOLDX b", None);
        assert_eq!(ends(&out), [(2, false), (7, true), (9, false)]);
    }

    #[test]
    fn follow_typing_at_the_start_takes_the_first_look() {
        let out = follow("a BOLD b", &rbr(), "Xa BOLD b", None);
        assert_eq!(ends(&out), [(3, false), (7, true), (9, false)]);
        let out = follow("BOLD b", &[sp(4, true), sp(6, false)], "XBOLD b", None);
        assert_eq!(ends(&out), [(5, true), (7, false)]);
    }

    #[test]
    fn follow_deleting_a_bold_word_leaves_no_empty_span() {
        let out = follow("a BOLD b", &rbr(), "a  b", None);
        assert_eq!(ends(&out), [(4, false)]);
    }

    #[test]
    fn follow_emptying_keeps_one_look() {
        let out = follow("a BOLD b", &rbr(), "", None);
        assert_eq!(ends(&out), [(0, false)]);
        assert!(check("", &out));
        let out = follow("", &out, "x", None);
        assert_eq!(ends(&out), [(1, false)]);
    }

    #[test]
    fn follow_typing_look_applies_at_its_offset_only() {
        let b = look(true);
        let r = vec![sp(5, false)];
        let at2 = follow("hello", &r, "heXllo", Some((2, &b)));
        assert_eq!(ends(&at2), [(2, false), (3, true), (6, false)]);
        let at3 = follow("hello", &r, "helXlo", Some((2, &b)));
        assert_eq!(ends(&at3), [(6, false)]);
    }

    #[test]
    fn follow_with_the_edit_point_takes_the_right_repeated_letter() {
        // "aXXb", the first X bold: Backspace after it leaves the caret at 1.
        let spans = vec![sp(1, false), sp(2, true), sp(4, false)];
        assert_eq!(ends(&follow_at("aXXb", &spans, "aXb", None, Some(1))), [(3, false)]);
        // Without the point the second X goes, and the bold one stays.
        assert_eq!(ends(&follow("aXXb", &spans, "aXb", None)), [(1, false), (2, true), (3, false)]);
        // "aXb", X bold: an X typed before it leaves the caret at 2, and
        // takes the look before it.
        let spans = vec![sp(1, false), sp(2, true), sp(3, false)];
        assert_eq!(ends(&follow_at("aXb", &spans, "aXXb", None, Some(2))), [(2, false), (3, true), (4, false)]);
        assert_eq!(ends(&follow("aXb", &spans, "aXXb", None)), [(1, false), (3, true), (4, false)]);
        // The typing look meets the insertion at the real point.
        let b = look(true);
        let r = vec![sp(3, false)];
        assert_eq!(ends(&follow_at("aaa", &r, "aaaa", Some((1, &b)), Some(2))), [(1, false), (2, true), (4, false)]);
        // A point the change cannot end at is ignored.
        assert_eq!(
            ends(&follow_at("aXXb", &spans_x(), "aXb", None, Some(3))),
            ends(&follow("aXXb", &spans_x(), "aXb", None))
        );
    }

    fn spans_x() -> Vec<Span> {
        vec![sp(1, false), sp(2, true), sp(4, false)]
    }

    #[test]
    fn format_bolds_a_range_inside_one_span() {
        let patch = StylePatch { bold: Some(true), ..Default::default() };
        let out = format("hello world", &[sp(11, false)], 2..5, &patch, 12.0);
        assert_eq!(ends(&out), [(2, false), (5, true), (11, false)]);
        assert_eq!(out[1].look.own, None, "the own font cannot draw bold");
        assert_eq!(out[0].look.own, Some([0, 0, 0]));
        let same = format("hello world", &[sp(11, false)], 4..4, &patch, 12.0);
        assert_eq!(ends(&same), [(11, false)]);
    }

    #[test]
    fn format_across_spans_keeps_their_other_fields() {
        let patch = StylePatch { color: Some([1.0, 0.0, 0.0]), ..Default::default() };
        let out = format("a BOLD b", &rbr(), 1..4, &patch, 12.0);
        assert_eq!(ends(&out), [(1, false), (2, false), (4, true), (6, true), (8, false)]);
        assert_eq!(out[1].look.color, [1.0, 0.0, 0.0]);
        assert_eq!(out[2].look.color, [1.0, 0.0, 0.0]);
        assert_eq!(out[3].look.color, [0.0; 3]);
    }

    #[test]
    fn superscript_sets_size_and_rise() {
        let r = look(false);
        let up = patch_look(&r, &StylePatch { script: Some("super".into()), ..Default::default() }, 12.0);
        assert_eq!((up.size, up.rise), (7.8, 4.2));
        let down = patch_look(&r, &StylePatch { script: Some("sub".into()), ..Default::default() }, 12.0);
        assert_eq!((down.size, down.rise), (7.8, -1.8));
        let none = patch_look(&up, &StylePatch { script: Some("none".into()), ..Default::default() }, 12.0);
        assert_eq!((none.size, none.rise), (12.0, 0.0));
        assert_eq!(none, r);
    }

    #[test]
    fn underline_changes_only_the_underline() {
        let r = look(false);
        let on = StylePatch { underline: Some(true), ..Default::default() };
        let out = format("hello world", &[sp(11, false)], 6..11, &on, 12.0);
        assert_eq!(ends(&out), [(6, false), (11, false)]);
        assert!(!out[0].look.underline && out[1].look.underline);
        assert_eq!(out[1].look.own, r.own, "the own font still draws it");
        assert_eq!(RunLook { underline: false, ..out[1].look.clone() }, r);
        let off = StylePatch { underline: Some(false), ..Default::default() };
        let back = format("hello world", &out, 0..11, &off, 12.0);
        assert_eq!(ends(&back), [(11, false)], "merged again");
        // Not written when off, so older data reads the same.
        let json = serde_json::to_string(&r).unwrap();
        assert!(!json.contains("underline"), "{json}");
        let read: RunLook = serde_json::from_str(&serde_json::to_string(&out[1].look).unwrap()).unwrap();
        assert!(read.underline);
    }

    #[test]
    fn check_holds_after_every_operation() {
        let mut seed = 12345u64;
        let mut rnd = move |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as usize) % n.max(1)
        };
        let alphabet = ['a', 'b', ' ', '\u{628}', '\u{1F600}', 'z'];
        let mut text = String::from("hello \u{628}\u{627} world");
        let mut spans = vec![Span { end: text.len(), look: look(false) }];
        for step in 0..200 {
            if rnd(2) == 0 {
                let chars: Vec<char> = text.chars().collect();
                let a = rnd(chars.len() + 1);
                let b = (a + rnd(4)).min(chars.len());
                let mut new: String = chars[..a].iter().collect();
                for _ in 0..rnd(4) {
                    new.push(alphabet[rnd(alphabet.len())]);
                }
                new.extend(&chars[b..]);
                let typing = look(true);
                let at = (rnd(3) == 0).then(|| (new.char_indices().nth(a).map_or(new.len(), |(i, _)| i), &typing));
                spans = follow(&text, &spans, &new, at);
                text = new;
            } else {
                let a = utf16_to_byte(&text, rnd(20) as u32);
                let b = utf16_to_byte(&text, rnd(20) as u32);
                let patch = match rnd(5) {
                    0 => StylePatch { bold: Some(rnd(2) == 0), ..Default::default() },
                    1 => StylePatch { color: Some([1.0, 0.0, 0.0]), ..Default::default() },
                    2 => StylePatch { script: Some("super".into()), ..Default::default() },
                    3 => StylePatch { underline: Some(rnd(2) == 0), ..Default::default() },
                    _ => StylePatch { size: Some(10.0 + rnd(5) as f32), ..Default::default() },
                };
                spans = format(&text, &spans, a.min(b)..a.max(b), &patch, 12.0);
            }
            assert!(check(&text, &spans), "step {step}: {text:?} {:?}", ends(&spans));
            assert!(spans.windows(2).all(|w| w[0].look != w[1].look), "step {step}: not merged");
        }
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
            underline: false,
            file: None,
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
