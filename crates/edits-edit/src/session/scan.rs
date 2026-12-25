//! Correcting recognised text on scanned pages (M8).
//!
//! A scan's text is a picture; its recognised text is an invisible layer
//! over it (edits' own, `session/ocr.rs`, or one another program wrote).
//! A recognised line can be given new text: the line is covered with a
//! rectangle the colour of the paper and the new text is written over it,
//! visible, in the colour of the ink, in an installed font chosen by the
//! line's width and at a size from the line's height. The recognised words
//! of the line are taken out of the text layer, so search finds the new text.
//!
//! Lines recognised in this session are known by "ocr<layer>.<line>";
//! invisible text in the file is edited as its paragraphs are.

use serde::{Deserialize, Serialize};

use super::ocr::{OcrLayer, OcrWord};
use super::pages::PageSrc;
use super::{EditError, Session};
use crate::content::layout::reading_order;
use crate::textedit::fonts::installed::{arabic_family, family_for};
use crate::textedit::model::{OrigLine, ParaStyle, Paragraph, TextEdit};

/// How an edit on a scan covers what it replaces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanCover {
    /// Rectangles to cover (left, bottom, right, top), user space.
    pub rects: Vec<[f32; 4]>,
    /// The paper's colour.
    pub background: [f32; 3],
}

/// How a scanned line looks where it is drawn (measured on a render of it).
/// Places in user space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScanLook {
    pub paper: [f32; 3],
    pub ink: [f32; 3],
    /// Where its ink is: left, bottom, right, top.
    pub ink_box: [f32; 4],
    pub baseline: f32,
    /// How far its tall letters (alef, lam) reach above the baseline.
    pub tall: f32,
}

/// A recognised line of this session's text layer.
pub(super) struct OcrLine {
    /// Indexes into the layer's words.
    pub words: Vec<usize>,
    /// Its box (left, bottom, right, top).
    pub bbox: [f32; 4],
    /// Its text in reading order.
    pub text: String,
}

fn word_box(w: &OcrWord) -> [f32; 4] {
    let xs = w.quad.iter().map(|p| p[0]);
    let ys = w.quad.iter().map(|p| p[1]);
    [
        xs.clone().fold(f32::INFINITY, f32::min),
        ys.clone().fold(f32::INFINITY, f32::min),
        xs.fold(f32::NEG_INFINITY, f32::max),
        ys.fold(f32::NEG_INFINITY, f32::max),
    ]
}

/// A layer's words as lines: words whose boxes overlap in height by half
/// the smaller one, top to bottom.
pub(super) fn ocr_lines(layer: &OcrLayer) -> Vec<OcrLine> {
    let boxes: Vec<[f32; 4]> = layer.words.iter().map(word_box).collect();
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| (boxes[b][1] + boxes[b][3]).total_cmp(&(boxes[a][1] + boxes[a][3])));
    let mut lines: Vec<Vec<usize>> = Vec::new();
    for i in order {
        let b = boxes[i];
        let fit = lines.iter_mut().find(|l| {
            let lb = line_box(&boxes, l);
            let overlap = b[3].min(lb[3]) - b[1].max(lb[1]);
            overlap > 0.5 * (b[3] - b[1]).min(lb[3] - lb[1])
        });
        match fit {
            Some(l) => l.push(i),
            None => lines.push(vec![i]),
        }
    }
    lines
        .into_iter()
        .map(|mut words| {
            // Left to right, as the words' characters are (display order).
            words.sort_by(|&a, &b| boxes[a][0].total_cmp(&boxes[b][0]));
            let shown: String = words.iter().map(|&w| layer.words[w].shown.as_str()).collect();
            // Units for the reading order: a letter with its marks (in
            // display order a letter's marks come just before it).
            let mut units: Vec<String> = Vec::new();
            let mut marks = String::new();
            for c in shown.chars() {
                if edits_text::script::is_mark(c, edits_text::script::MarkSet::All) {
                    marks.push(c);
                } else {
                    units.push(format!("{c}{marks}"));
                    marks.clear();
                }
            }
            if let Some(last) = units.last_mut() {
                last.push_str(&marks);
            }
            let text = reading_order(&units).split_whitespace().collect::<Vec<_>>().join(" ");
            OcrLine { bbox: line_box(&boxes, &words), words, text }
        })
        .collect()
}

fn line_box(boxes: &[[f32; 4]], words: &[usize]) -> [f32; 4] {
    words.iter().fold([f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY], |a, &w| {
        let b = boxes[w];
        [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
    })
}

/// How a recognised line's new text is set: from the line's box (the
/// recognised box runs from the tallest letters to the deepest), the size
/// and baseline; the font, of those installed, that sets the old text
/// closest to the line's width; then the size fitted to that width.
pub(crate) fn scan_style(lines: &[[f32; 4]], text: &str, ink: [f32; 3], look: Option<&ScanLook>) -> ParaStyle {
    let rtl = text.chars().filter(|c| edits_text::script::is_rtl(*c)).count() * 2 > text.chars().count();
    let mut heights: Vec<f32> = lines.iter().map(|b| b[3] - b[1]).collect();
    heights.sort_by(f32::total_cmp);
    let h = heights.get(heights.len() / 2).copied().unwrap_or(12.0).max(1.0);
    // Arabic boxes hold dots above and long tails below.
    let (per_size, below) = if rtl { (1.45, 0.28) } else { (1.2, 0.2) };
    let first = lines.first().copied().unwrap_or([0.0, 0.0, 100.0, 12.0]);
    let x = lines.iter().map(|b| b[0]).fold(f32::INFINITY, f32::min);
    let right = lines.iter().map(|b| b[2]).fold(f32::NEG_INFINITY, f32::max);
    let first_text = text.lines().next().unwrap_or(text);
    let size0 = (h / per_size).clamp(2.0, 200.0);
    let (family, _) = if rtl {
        arabic_family("", false, false, first_text, size0, first[2] - first[0])
    } else {
        family_for("Helvetica")
    };
    let mut style = ParaStyle {
        x,
        indent: 0.0,
        baseline: first[1] + below * h,
        width: (right - x).max(1.0),
        size: size0,
        spacing: if lines.len() > 1 { (lines[0][1] - lines[1][1]).abs().max(h) } else { 1.4 * h },
        align: if rtl { "right" } else { "left" }.into(),
        color: ink,
        family,
        bold: false,
        italic: false,
        pdf_font: String::new(),
        own: None,
        rtl,
    };
    // Measured on the page: the font whose tall letters at the line's
    // height set the text as wide as the ink, on the ink's baseline.
    if let Some(look) = look.filter(|l| l.tall > 0.5 && l.ink_box[2] > l.ink_box[0]) {
        let ink_w = look.ink_box[2] - look.ink_box[0];
        let classes: &[&str] = if rtl {
            &[
                "Sakkal Majalla",
                "Simplified Arabic",
                "Traditional Arabic",
                "Arabic Typesetting",
                "Times New Roman",
                "Arial",
                "Tahoma",
                "Segoe UI",
            ]
        } else {
            &["Times New Roman", "Arial", "Georgia", "Calibri"]
        };
        let mut best: Option<(f32, String, f32)> = None;
        for (k, family) in classes.iter().enumerate() {
            let Some((size, w)) = sized(family, rtl, first_text, look.tall) else { continue };
            // Printed Arabic is Naskh far more often: sans fonts must fit clearly better.
            let fit = (ink_w / w).ln().abs() + if rtl && k >= 5 { 0.15 } else { 0.0 };
            if best.as_ref().is_none_or(|b| fit < b.0) {
                best = Some((fit, family.to_string(), size * (ink_w / w).clamp(0.92, 1.08)));
            }
        }
        if let Some((_, family, size)) = best {
            style.family = family;
            style.size = size.clamp(2.0, 200.0);
        }
        style.x = style.x.min(look.ink_box[0]);
        style.width = (right.max(look.ink_box[2]) - style.x).max(1.0);
        style.baseline = look.baseline;
        style.color = look.ink;
        return style;
    }
    // The size that sets the first line as wide as it was.
    let lay = edits_text::layout_with(first_text, &style.text_style(), 1.0e6);
    let w: f32 = lay.lines.iter().map(|l| l.width).sum();
    if w > 0.0 {
        style.size = (size0 * ((first[2] - first[0]) / w).clamp(0.8, 1.25)).clamp(2.0, 200.0);
    }
    style
}

/// For installed `family`: the size at which its tall letter (alef, or
/// "l") is `tall` high, and the width of `text` at that size.
fn sized(family: &str, rtl: bool, text: &str, tall: f32) -> Option<(f32, f32)> {
    let faces = super::items::system_fonts();
    let face = edits_text::system::pick(faces, family, false, false).filter(|f| !rtl || f.arabic)?;
    let data = std::fs::read(&face.path).ok()?;
    let ttf = ttf_parser::Face::parse(&data, face.index).ok()?;
    let g = ttf.glyph_index(if rtl { '\u{0627}' } else { 'l' })?;
    let em = ttf.glyph_bounding_box(g)?.y_max as f32 / ttf.units_per_em().max(1) as f32;
    if em <= 0.05 {
        return None;
    }
    let size = (tall / em).clamp(2.0, 200.0);
    let font = edits_text::load(&face.path, face.index).ok()?;
    let style = edits_text::Style {
        font,
        size,
        line_height: 1.2,
        align: edits_text::Align::Start,
        rtl: Some(rtl),
        indent: 0.0,
    };
    let w: f32 = edits_text::layout_with(text, &style, 1.0e6).lines.iter().map(|l| l.width).sum();
    (w > 0.0).then_some((size, w))
}

/// The rectangle covering a line's ink as measured on the page, with a
/// little room for the letters' edges.
fn ink_cover(look: &ScanLook) -> Vec<[f32; 4]> {
    let b = look.ink_box;
    let m = (0.12 * look.tall).max(0.5);
    vec![[b[0] - m, b[1] - m, b[2] + m, b[3] + m]]
}

/// The rectangles covering recognised lines, a little larger than their
/// boxes (letters' ink reaches past what was recognised).
fn covers(lines: &[[f32; 4]]) -> Vec<[f32; 4]> {
    lines
        .iter()
        .map(|b| {
            let h = b[3] - b[1];
            [b[0] - 0.08 * h, b[1] - 0.12 * h, b[2] + 0.08 * h, b[3] + 0.12 * h]
        })
        .collect()
}

impl Session {
    /// The lines recognised on the page at `index` in this session, as
    /// paragraphs (one a line) that can be corrected.
    pub(super) fn ocr_paragraphs(&self, index: u32) -> Vec<Paragraph> {
        let Some(slot) = self.order().get(index as usize) else { return Vec::new() };
        let Some(k) = slot.layers.ocr else { return Vec::new() };
        let Some(layer) = self.layers.ocr.at(Some(k)) else { return Vec::new() };
        ocr_lines(layer)
            .into_iter()
            .enumerate()
            .filter(|(_, l)| !l.text.is_empty())
            .map(|(i, l)| {
                let style = scan_style(&[l.bbox], &l.text, [0.0; 3], None);
                let one = [crate::textedit::spans::Span {
                    end: l.text.len(),
                    look: crate::textedit::spans::look_of_style(&style),
                }];
                let (spans, _) = crate::textedit::model::span_views(&l.text, &one);
                Paragraph {
                    id: format!("ocr{k}.{i}"),
                    style,
                    lines: vec![super::ParaLine { key: format!("ocr{k}.{i}"), bbox: l.bbox }],
                    text: l.text,
                    bbox: l.bbox,
                    refused: None,
                    substitute: None,
                    own_chars: None,
                    own_words: false,
                    mixed: false,
                    scan: true,
                    edited: false,
                    unsure: Vec::new(),
                    spans,
                }
            })
            .collect()
    }

    /// Gives recognised line or paragraph `id` on the scanned page at
    /// `index` new text: it is covered with `background` and written in
    /// `ink` (one undo step).
    pub fn set_scan_text(
        &mut self,
        index: u32,
        id: &str,
        text: &str,
        look: &ScanLook,
    ) -> Result<super::Effect, EditError> {
        let (background, ink) = (look.paper, look.ink);
        self.checked(&[index])?;
        let text = text.replace("\r\n", "\n");
        let slot = self.order().get(index as usize).cloned().ok_or_else(|| EditError::Pages("no such page".into()))?;
        if !matches!(slot.src, PageSrc::Base(_)) {
            return Err(EditError::Pages("only pages of the file itself can be corrected".into()));
        }
        let mut edits: Vec<TextEdit> = self.layers.text.clone_at(slot.layers.text);
        let mut order = self.order().to_vec();
        let kept = self.layers.ocr.len();
        if let Some(e) = edits.iter_mut().find(|e| e.id == id) {
            // Corrected again.
            e.text = text;
            e.style.color = ink;
            if let Some(s) = &mut e.scan {
                s.background = background;
            }
            let boxes: Vec<[f32; 4]> = e.lines.iter().map(|l| l.bbox).collect();
            e.style = scan_style(
                &boxes,
                &e.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n"),
                ink,
                Some(look),
            );
        } else if let Some(rest) = id.strip_prefix("ocr") {
            // A line recognised in this session: out of the layer, into the edits.
            let (k, i) = rest.split_once('.').ok_or_else(|| EditError::Pages("no such line".into()))?;
            let (k, i): (u32, usize) = (
                k.parse().map_err(|_| EditError::Pages("no such line".into()))?,
                i.parse().map_err(|_| EditError::Pages("no such line".into()))?,
            );
            if slot.layers.ocr != Some(k) {
                return Err(EditError::Pages("that line is no longer recognised".into()));
            }
            let layer = self.layers.ocr.at(Some(k)).cloned().ok_or_else(|| EditError::Pages("no such line".into()))?;
            let line = ocr_lines(&layer).into_iter().nth(i).ok_or_else(|| EditError::Pages("no such line".into()))?;
            let mut rest = layer.as_ref().clone();
            let gone: std::collections::HashSet<usize> = line.words.iter().copied().collect();
            rest.words =
                rest.words.into_iter().enumerate().filter(|(w, _)| !gone.contains(w)).map(|(_, w)| w).collect();
            order[index as usize].layers.ocr = Some(self.layers.ocr.push(rest));
            edits.push(TextEdit {
                id: id.to_string(),
                lines: vec![OrigLine {
                    text: line.text.clone(),
                    baseline: 0.0,
                    glyphs: Vec::new(),
                    forced: false,
                    bbox: line.bbox,
                    looks: Vec::new(),
                    char_looks: Vec::new(),
                }],
                text,
                style: scan_style(&[line.bbox], &line.text, ink, Some(look)),
                orig_style: None,
                scan: Some(ScanCover { rects: ink_cover(look), background }),
                spans: Vec::new(),
                rtl_own: true,
                hole: false,
                force: false,
            });
        } else {
            // Invisible text in the file over a scan.
            let (p, lines) = self
                .paragraph_lines(index, id)?
                .filter(|(p, _)| p.scan)
                .ok_or_else(|| EditError::Pages("that is not recognised text on a scan".into()))?;
            let boxes: Vec<[f32; 4]> = lines.iter().map(|l| l.bbox).collect();
            edits.push(TextEdit {
                id: id.to_string(),
                text,
                style: scan_style(&boxes, &p.text, ink, Some(look)),
                lines,
                orig_style: None,
                scan: Some(ScanCover {
                    rects: if boxes.len() == 1 { ink_cover(look) } else { covers(&boxes) },
                    background,
                }),
                spans: Vec::new(),
                rtl_own: true,
                hole: false,
                force: false,
            });
        }
        order[index as usize].layers.text = Some(self.layers.text.push(edits));
        self.set_order(order).inspect_err(|_| {
            self.layers.text.pop();
            self.layers.ocr.truncate(kept);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::pages::tests::{pages_pdf, temp};

    fn word(x0: f32, x1: f32, y0: f32, y1: f32, shown: &str) -> OcrWord {
        OcrWord { quad: [[x0, y1], [x1, y1], [x1, y0], [x0, y0]], shown: shown.into() }
    }

    #[test]
    fn recognised_words_make_lines_in_reading_order() {
        // Two Arabic words on one line (display order: left word first,
        // each word's letters left to right as drawn), another line below,
        // and a number in brackets as drawn right to left.
        let layer = OcrLayer {
            words: vec![
                word(60.0, 100.0, 700.0, 720.0, "مالس "),
                word(110.0, 150.0, 702.0, 719.0, "ابحرم "),
                word(60.0, 150.0, 670.0, 690.0, "(١٥) ةنس "),
            ],
        };
        let lines = ocr_lines(&layer);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "مرحبا سلام");
        assert_eq!(lines[0].words, vec![0, 1]);
        assert_eq!(lines[1].text, "سنة (١٥)", "brackets read the right way round");
    }

    #[test]
    fn a_recognised_line_is_covered_and_written_again() {
        let path = temp("scan-line.pdf", &pages_pdf(1));
        let mut s = crate::Session::open(&path).unwrap();
        let layer =
            OcrLayer { words: vec![word(60.0, 100.0, 50.0, 70.0, "مالس "), word(60.0, 90.0, 20.0, 40.0, "ال ")] };
        s.set_page_text(1, vec![(0, layer)]).unwrap();
        let lines = s.paragraphs(0).unwrap().into_iter().filter(|p| p.scan).collect::<Vec<_>>();
        assert_eq!(lines.len(), 2);
        // Each recognised line is one line the interface can point at.
        for p in &lines {
            assert_eq!(p.lines.len(), 1, "{}", p.text);
            assert_eq!((p.lines[0].key.as_str(), p.lines[0].bbox), (p.id.as_str(), p.bbox));
        }
        let first = lines.iter().find(|p| p.text == "سلام").unwrap().id.clone();
        let look = ScanLook {
            paper: [0.9, 0.9, 0.85],
            ink: [0.1, 0.1, 0.1],
            ink_box: [62.0, 52.0, 99.0, 68.0],
            baseline: 56.0,
            tall: 9.0,
        };
        s.set_scan_text(0, &first, "سلامٌ", &look).unwrap();
        let now = s.paragraphs(0).unwrap();
        assert!(
            now.iter().any(|p| p.edited && p.text == "سلامٌ" && p.lines.len() == 1),
            "a correction can be opened again"
        );
        assert_eq!(now.iter().filter(|p| p.scan && !p.edited).count(), 1, "the other line is still recognised");
        assert!(
            !s.order()[0]
                .layers
                .ocr
                .is_some_and(|k| ocr_lines(&s.layers.ocr[k as usize]).iter().any(|l| l.text == "سلام"))
        );
        // One undo step brings the line back, recognised.
        s.undo().unwrap();
        assert!(s.paragraphs(0).unwrap().iter().any(|p| p.scan && !p.edited && p.text == "سلام"));
        s.redo().unwrap();

        let out = path.with_file_name("scan-line-saved.pdf");
        s.save(&out).unwrap();
        let f = crate::pdf::PdfFile::open(crate::pdf::FileSource::open(&out).unwrap()).unwrap();
        let c = crate::content::page_content(&f, 0).unwrap();
        let visible: String = c.runs().filter(|r| r.mode != 3).map(|r| r.text()).collect();
        assert!(!visible.is_empty(), "the new text is written, visible");
        let covered = c
            .elements
            .iter()
            .any(|e| matches!(e, crate::content::Element::Path(p) if p.fill && p.bbox[0] < 62.0 && p.bbox[2] > 99.0));
        assert!(covered, "the old line is covered (its ink, with a margin)");
    }
}
