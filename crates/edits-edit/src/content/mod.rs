//! The content model (M7): a page's content streams read into what they
//! draw — text runs glyph by glyph, images, form objects, paths and
//! shadings — each with its place on the page (PDF user space, before
//! /Rotate) and the operators that drew it, so an edit can change exactly
//! those and leave the rest of the page as it was.

pub(crate) mod base14;
pub mod encoding;
pub mod font;
pub mod image;
pub mod interp;
pub mod layout;
pub mod lex;
pub mod program;
pub mod rewrite;

use std::sync::Arc;

pub use font::{Font, FontKind};
pub use interp::Matrix;

use crate::pdf::object::{Obj, Ref};
use crate::pdf::{PdfError, PdfFile, Source, file::decode};

/// Which stream an element's operators are in.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StreamId {
    /// The page's n-th content stream.
    Page(usize),
    /// A form object's stream.
    Form(Ref),
}

/// The operators that drew an element: indexes into the stream's operators.
#[derive(Debug, Clone, PartialEq)]
pub struct Src {
    pub stream: StreamId,
    pub ops: std::ops::Range<usize>,
}

#[derive(Debug, Clone)]
pub struct Glyph {
    pub code: u32,
    /// Bytes the code takes in the string (1 for simple fonts).
    pub len: u8,
    /// The text the glyph stands for (empty when unknown).
    pub text: String,
    /// Drawn as part of another glyph's text (a letter's dots drawn apart
    /// from its body): it has no text of its own.
    pub part: bool,
    /// Origin on the baseline, user space.
    pub x: f32,
    pub y: f32,
    /// Distance to the next glyph's origin, user space (spacing included).
    pub adv: f32,
    /// [x0, y0, x1, y1] from the font's descent to its ascent.
    pub bbox: [f32; 4],
}

/// The glyphs one text-showing operator draws.
#[derive(Debug, Clone)]
pub struct TextRun {
    pub glyphs: Vec<Glyph>,
    pub font: Arc<Font>,
    /// The font's resource name (empty when set by an ExtGState).
    pub font_key: Vec<u8>,
    /// Font size as drawn, user space units.
    pub size: f32,
    /// Text rendering mode (3: invisible, as over scans).
    pub mode: u8,
    pub fill: [f32; 3],
    /// The fill colour as the content set it: its colour space and operands.
    pub paint: Paint,
    /// Text space to user space at the first glyph (size included).
    pub matrix: Matrix,
    pub bbox: [f32; 4],
    pub src: Src,
    /// The text state the operator ran with, for rewriting it.
    pub state: TextState,
}

/// Text state parameters (PDF 32000 §9.3) at a text-showing operator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextState {
    /// Font size as set by Tf (text space).
    pub size: f64,
    pub char_spacing: f64,
    pub word_spacing: f64,
    /// Horizontal scaling as a fraction (Tz / 100).
    pub h_scale: f64,
    /// Text rise (Ts), in text-space units.
    pub rise: f64,
}

impl TextState {
    /// How far glyph `g` of `run` moves the text position, in thousandths
    /// of a text-space unit, as a TJ number would (negated): the glyph's
    /// width with character and word spacing.
    pub fn advance_units(&self, run: &TextRun, g: &Glyph) -> Option<f64> {
        let w0 = run.font.width(g.code);
        let space = if g.len == 1 && g.code == 32 { self.word_spacing } else { 0.0 };
        let tx = (w0 * self.size + self.char_spacing + space) * self.h_scale;
        let unit = self.size * self.h_scale;
        (unit.abs() > 1e-9).then_some(tx * 1000.0 / unit)
    }
}

/// A fill colour as content sets it: the colour space (`DeviceGray`,
/// `DeviceRGB`, `DeviceCMYK`, `Pattern` or a /ColorSpace resource name;
/// empty for the initial black) and the operands of its last `sc`/`scn`
/// (none: the space's initial colour).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Paint {
    pub space: Vec<u8>,
    pub args: Vec<Obj>,
}

impl TextRun {
    pub fn text(&self) -> String {
        self.glyphs.iter().map(|g| g.text.as_str()).collect()
    }
}

#[derive(Debug, Clone)]
pub struct ImageEl {
    pub bbox: [f32; 4],
    /// The image's unit square to user space.
    pub matrix: Matrix,
    /// The XObject's resource name; None for inline images.
    pub name: Option<Vec<u8>>,
    /// The indirect object of an image XObject; None for inline or direct images.
    pub obj_ref: Option<Ref>,
    pub src: Src,
}

#[derive(Debug, Clone)]
pub struct PathEl {
    pub bbox: [f32; 4],
    pub stroke: bool,
    pub fill: bool,
    /// The path also sets the clip (`W`): what follows depends on it.
    pub clip: bool,
    /// User space at its operators (the CTM).
    pub ctm: Matrix,
    /// From the first path operator to the painting operator.
    pub src: Src,
}

#[derive(Debug, Clone)]
pub enum Element {
    Text(TextRun),
    Image(ImageEl),
    /// A form object (`Do`); what it draws follows as elements of its own.
    Form {
        bbox: [f32; 4],
        name: Vec<u8>,
        /// User space at the `Do` (the CTM, before the form's /Matrix).
        ctm: Matrix,
        src: Src,
    },
    Path(PathEl),
    /// `sh`: fills the clip area.
    Shading(Src),
}

/// What a page draws.
#[derive(Debug, Default)]
pub struct PageContent {
    /// The page's content streams (None for a stream written inline, which
    /// files should not have but some do).
    pub streams: Vec<Option<Ref>>,
    /// The streams' bytes, decoded.
    pub data: Vec<Vec<u8>>,
    pub elements: Vec<Element>,
    /// Things read only roughly or not at all.
    pub warnings: Vec<String>,
}

impl PageContent {
    pub fn runs(&self) -> impl Iterator<Item = &TextRun> {
        self.elements.iter().filter_map(|e| match e {
            Element::Text(t) => Some(t),
            _ => None,
        })
    }
}

/// Reads the content of page `index` (0-based).
pub fn page_content<S: Source>(f: &PdfFile<S>, index: u32) -> Result<PageContent, PdfError> {
    let (d, res) = page_and_resources(f, index)?;
    let mut streams = Vec::new();
    let mut data = Vec::new();
    let list = match d.get(b"Contents") {
        Some(Obj::Array(a)) => a.clone(),
        Some(Obj::Ref(r)) => match f.get(*r)? {
            Obj::Array(a) => a,
            _ => vec![Obj::Ref(*r)],
        },
        _ => Vec::new(),
    };
    for o in list {
        let r = o.as_ref();
        match f.resolve(&o) {
            Ok(Obj::Stream(sd, raw)) => {
                streams.push(r);
                data.push(decode(&sd, &raw).unwrap_or_default());
            }
            _ => {
                streams.push(r);
                data.push(Vec::new());
            }
        }
    }
    Ok(interpret(f, &res, streams, data))
}

/// Page `index` read again with its content streams' bytes replaced by
/// `data` (as rewritten, say); the page's resources stay as they are.
pub fn reread<S: Source>(
    f: &PdfFile<S>,
    index: u32,
    streams: Vec<Option<Ref>>,
    data: Vec<Vec<u8>>,
) -> Result<PageContent, PdfError> {
    let (_, res) = page_and_resources(f, index)?;
    Ok(interpret(f, &res, streams, data))
}

fn page_and_resources<S: Source>(f: &PdfFile<S>, index: u32) -> Result<(crate::pdf::Dict, crate::pdf::Dict), PdfError> {
    let pages = f.pages()?;
    let Some(&page) = pages.get(index as usize) else {
        return Err(PdfError::Damaged(format!("no page {index}")));
    };
    let d = crate::session::page_dict(f, page)?;
    let res = d.get(b"Resources").and_then(Obj::as_dict).cloned().unwrap_or_default();
    Ok((d, res))
}

/// The visible box (CropBox intersected with MediaBox, normalised) and `/Rotate`
/// (0, 90, 180 or 270 clockwise degrees) of page `index`.
pub fn page_box_and_rotate<S: Source>(f: &PdfFile<S>, index: u32) -> Result<([f32; 4], i32), PdfError> {
    let (d, _) = page_and_resources(f, index)?;
    let norm = |b: Vec<f32>| -> Option<[f32; 4]> {
        (b.len() == 4 && b.iter().all(|v| v.is_finite()))
            .then(|| [b[0].min(b[2]), b[1].min(b[3]), b[0].max(b[2]), b[1].max(b[3])])
    };
    let media = d.get(b"MediaBox").and_then(Obj::numbers).and_then(norm).unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let box_ = match d.get(b"CropBox").and_then(Obj::numbers).and_then(norm) {
        Some(c) => {
            let inter = [media[0].max(c[0]), media[1].max(c[1]), media[2].min(c[2]), media[3].min(c[3])];
            if inter[2] > inter[0] && inter[3] > inter[1] { inter } else { media }
        }
        None => media,
    };
    let rot = d.get(b"Rotate").and_then(Obj::as_int).unwrap_or(0).rem_euclid(360) as i32;
    let rot = match rot {
        90 | 180 | 270 => rot,
        _ => 0,
    };
    Ok((box_, rot))
}

/// Joins a paragraph's lines into one logical string (`Line::logical` for RTL),
/// un-hyphenating words broken across soft wraps and preserving forced breaks as `\n`.
pub fn paragraph_text(lines: &[&layout::Line], align: layout::Align) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let rtl = lines[0].rtl;
    let views: Vec<layout::Line> = lines.iter().map(|l| layout::from_start(l)).collect();
    let view_refs: Vec<&layout::Line> = views.iter().collect();
    let align = match (rtl, align) {
        (true, layout::Align::Left) => layout::Align::Right,
        (true, layout::Align::Right) => layout::Align::Left,
        (_, a) => a,
    };
    let right = views.iter().map(|l| l.end).fold(f32::NEG_INFINITY, f32::max);
    let forced = crate::textedit::read::forced_breaks(&view_refs, align, right);
    crate::textedit::read::join_ranges(lines.iter().map(|l| l.logical.as_str()).zip(forced)).0
}

fn interpret<S: Source>(
    f: &PdfFile<S>,
    res: &crate::pdf::Dict,
    streams: Vec<Option<Ref>>,
    data: Vec<Vec<u8>>,
) -> PageContent {
    let mut it = interp::Interp::new(f);
    for (i, bytes) in data.iter().enumerate() {
        let ops = lex::ops(bytes);
        it.run(&ops, res, StreamId::Page(i), 0);
    }
    PageContent { streams, data, elements: it.elements, warnings: it.warnings }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A one-page PDF with `content` and a Helvetica (WinAnsi) font F1.
    pub(crate) fn pdf_with(content: &[u8], font: &str) -> Vec<u8> {
        pdf_with_fonts(content, &[font])
    }

    /// A one-page PDF with `content` and fonts F1, F2, ... as given.
    pub(crate) fn pdf_with_fonts(content: &[u8], fonts: &[&str]) -> Vec<u8> {
        let names: String = (0..fonts.len()).map(|i| format!("/F{} {} 0 R ", i + 1, i + 5)).collect();
        let mut objs = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << {names}>> >> >>"
            ),
            format!("<< /Length {} >>\nstream\n{}\nendstream", content.len(), String::from_utf8_lossy(content)),
        ];
        objs.extend(fonts.iter().map(|f| f.to_string()));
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

    pub(crate) const HELV: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding /FirstChar 32 /LastChar 122 /Widths [278 278 355 556 556 889 667 191 333 333 389 584 278 333 278 278 556 556 556 556 556 556 556 556 556 556 278 278 584 584 584 556 1015 667 667 722 722 667 611 778 722 278 500 667 556 833 722 778 667 778 722 667 611 722 667 944 667 667 611 278 278 278 469 556 333 556 556 500 556 556 278 556 556 222 222 500 222 833 556 556 556 556 333 500 278 556 500 722 500 500 500] >>";

    fn content(src: &[u8]) -> PageContent {
        let f = PdfFile::open(pdf_with(src, HELV)).unwrap();
        page_content(&f, 0).unwrap()
    }

    #[test]
    fn text_runs_with_positions_and_text() {
        let c = content(b"BT /F1 10 Tf 72 700 Td (Hi there) Tj ET");
        let runs: Vec<_> = c.runs().collect();
        assert_eq!(runs.len(), 1);
        let r = runs[0];
        assert_eq!(r.text(), "Hi there");
        assert_eq!(r.size, 10.0);
        let g = &r.glyphs;
        assert_eq!((g[0].x, g[0].y), (72.0, 700.0));
        // H is 722/1000 wide: the next glyph starts 7.22 further on.
        assert!((g[1].x - 79.22).abs() < 1e-3, "{}", g[1].x);
        assert!((g[0].adv - 7.22).abs() < 1e-3);
        assert_eq!(r.src, Src { stream: StreamId::Page(0), ops: 3..4 });
    }

    #[test]
    fn spacing_adjustments_and_matrices() {
        // Word spacing applies to the space; TJ numbers move left by n/1000 em;
        // cm scales everything.
        let c = content(b"q 2 0 0 2 0 0 cm BT /F1 10 Tf 3 Tw 10 20 Td [(a) -1000 (b)] TJ ( c) ' ET Q");
        let runs: Vec<_> = c.runs().collect();
        let g = &runs[0].glyphs;
        assert_eq!((g[0].x, g[0].y), (20.0, 40.0));
        // a is 556 wide, then -1000 moves on one em (10): 5.56 + 10, doubled by cm.
        assert!((g[1].x - (20.0 + 2.0 * 15.56)).abs() < 1e-3, "{}", g[1].x);
        assert_eq!(runs[0].size, 20.0);
        // ' starts a new line (leading 0 here) at the line's start.
        let g2 = &runs[1].glyphs;
        assert_eq!((g2[0].x, g2[0].y), (20.0, 40.0));
        // The space gets word spacing: 2.78 + 3, doubled.
        assert!((g2[1].x - (20.0 + 2.0 * 5.78)).abs() < 1e-3, "{}", g2[1].x);
    }

    #[test]
    fn paths_and_images_with_their_operators() {
        let c = content(b"0 0 1 rg 10 10 100 50 re f q 50 0 0 25 200 300 cm BI /W 1 /H 1 /BPC 8 /CS /G ID \x80 EI Q");
        let path = c.elements.iter().find_map(|e| if let Element::Path(p) = e { Some(p) } else { None }).unwrap();
        assert_eq!(path.bbox, [10.0, 10.0, 110.0, 60.0]);
        assert_eq!(path.src.ops, 1..3);
        let img = c.elements.iter().find_map(|e| if let Element::Image(i) = e { Some(i) } else { None }).unwrap();
        assert_eq!(img.bbox, [200.0, 300.0, 250.0, 325.0]);
        assert!(img.name.is_none());
    }

    #[test]
    fn damaged_content_does_not_fail() {
        for src in [&b"BT (no font) Tj ET"[..], b"Q Q Q ET BT /F9 12 Tf (x) Tj", b"1 2 3 cm ] ) BT", b""] {
            let c = content(src);
            assert!(c.elements.iter().all(|e| !matches!(e, Element::Path(_))));
        }
        let c = content(b"BT /F9 12 Tf (x) Tj ET");
        assert_eq!(c.runs().count(), 1, "a missing font still places its glyphs");
    }
}
