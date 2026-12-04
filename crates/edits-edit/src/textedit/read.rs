//! A page's paragraphs with their style, lines and whether they can be edited.

use std::collections::HashMap;

use super::fonts::installed::{arabic_family, family_for};
use crate::content::layout::{Align, GlyphRef, Layout};
use crate::content::{Element, PageContent, StreamId};
use crate::session::{OrigLine, ParaLine, ParaStyle, Paragraph};

pub(crate) fn key(c: &PageContent, g: &GlyphRef) -> Option<[u32; 3]> {
    let Element::Text(run) = c.elements.get(g.el)? else { return None };
    let StreamId::Page(s) = run.src.stream else { return None };
    Some([s as u32, run.src.ops.start as u32, g.g as u32])
}

pub(crate) fn align_name(a: Align) -> &'static str {
    match a {
        Align::Left => "left",
        Align::Right => "right",
        Align::Center => "center",
        Align::Justify => "justify",
    }
}

/// A paragraph's lines as one text: a word broken with a hyphen at a
/// line's end ("no-" then "tations") is one word again. A line marked as
/// ending in a forced break is followed by a line break.
pub(crate) fn join_lines<'a>(lines: impl Iterator<Item = (&'a str, bool)>) -> String {
    join_ranges(lines).0
}

/// As `join_lines`, with where each line is in the text: its first and
/// last character (not counting a line-end hyphen that was taken out), and
/// whether it had one. Empty lines have an empty range.
pub(crate) fn join_ranges<'a>(lines: impl Iterator<Item = (&'a str, bool)>) -> (String, Vec<(usize, usize, bool)>) {
    let mut text = String::new();
    let mut chars = 0;
    let mut forced = false;
    let mut ranges: Vec<(usize, usize, bool)> = Vec::new();
    for (line, ends) in lines {
        let line = line.trim();
        if line.is_empty() {
            ranges.push((chars, chars, false));
            continue;
        }
        let broken = !forced
            && text.ends_with('-')
            && text.chars().rev().nth(1).is_some_and(char::is_alphabetic)
            && line.chars().next().is_some_and(char::is_lowercase);
        if broken {
            text.pop();
            chars -= 1;
            if let Some(r) = ranges.iter_mut().rev().find(|r| r.1 > r.0) {
                r.1 -= 1;
                r.2 = true;
            }
        } else if !text.is_empty() {
            text.push(if forced { '\n' } else { ' ' });
            chars += 1;
        }
        let n = line.chars().count();
        ranges.push((chars, chars + n, false));
        text.push_str(line);
        chars += n;
        forced = ends;
    }
    (text, ranges)
}

/// Which lines end in a forced break: a line that stops short of the
/// paragraph's right edge by more than the next line's first word needs
/// could have held that word, so it was broken on purpose.
pub(crate) fn forced_breaks(lines: &[&crate::content::layout::Line], align: Align, right: f32) -> Vec<bool> {
    let mut out = vec![false; lines.len()];
    if !matches!(align, Align::Left | Align::Justify) {
        return out;
    }
    for k in 0..lines.len().saturating_sub(1) {
        let next = lines[k + 1];
        let chars = next.text.chars().filter(|c| !c.is_whitespace()).count().max(1);
        let per_char = (next.end - next.start) / next.text.chars().count().max(1) as f32;
        let word = next.text.split_whitespace().next().map_or(0, |w| w.chars().count());
        let need = per_char * (word as f32 + 1.0);
        out[k] = chars > 0 && right - lines[k].end > need.max(lines[k].size);
    }
    out
}

/// How far a line may run on each side, in page x.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Reach {
    pub(crate) left: f32,
    pub(crate) right: f32,
    /// Other text or a border limits the left side (0) or the right (1);
    /// otherwise the side runs to the edge of the page's text.
    pub(crate) stopped: [bool; 2],
}

/// How far a line may run on each side (page x): to the edges of the
/// page's text, stopped by other text on its height (half an em short) or a
/// border (a fifth of an em short). Only upright lines grow: a turned
/// line's start and end are along its own baseline, not page x. Lines in
/// another direction set no edge of the page's text, but their boxes still
/// stop an upright line.
pub(crate) fn reach(lay: &Layout, line: &crate::content::layout::Line) -> Reach {
    // As `layout` groups them: the baseline's angle, in whole degrees, is 0.
    let upright = |d: [f32; 2]| d[1].atan2(d[0]).to_degrees().round() as i32 == 0;
    if !upright(line.dir) {
        return Reach { left: line.start, right: line.end, stopped: [true; 2] };
    }
    let visible = || lay.lines.iter().filter(|m| !m.invisible);
    let level = || visible().filter(|m| upright(m.dir));
    let mut left = level().map(|m| m.start).fold(line.start, f32::min);
    let mut right = level().map(|m| m.end).fold(line.end, f32::max);
    let mut stopped = [false; 2];
    let (bottom, top) = (line.bbox[1], line.bbox[3]);
    for m in visible() {
        if std::ptr::eq(m, line) || m.bbox[1] >= top || m.bbox[3] <= bottom {
            continue;
        }
        // Where the other line sits across the page: its box when turned.
        let (start, end) = if upright(m.dir) { (m.start, m.end) } else { (m.bbox[0], m.bbox[2]) };
        if end <= line.start {
            left = left.max(end + 0.5 * line.size);
            stopped[0] = true;
        } else if start >= line.end {
            right = right.min(start - 0.5 * line.size);
            stopped[1] = true;
        }
    }
    for w in &lay.walls {
        if w[1] < top && w[2] > bottom {
            if w[0] <= line.start {
                left = left.max(w[0] + 0.2 * line.size);
                stopped[0] = true;
            } else if w[0] >= line.end {
                right = right.min(w[0] - 0.2 * line.size);
                stopped[1] = true;
            }
        }
    }
    Reach { left: left.min(line.start), right: right.max(line.end), stopped }
}

/// A picture lies under `bbox` (its middle is on one): the page is a scan.
pub(crate) fn over_picture(c: &PageContent, bbox: [f32; 4]) -> bool {
    let (x, y) = ((bbox[0] + bbox[2]) / 2.0, (bbox[1] + bbox[3]) / 2.0);
    c.elements.iter().any(
        |e| matches!(e, Element::Image(im) if x >= im.bbox[0] && x <= im.bbox[2] && y >= im.bbox[1] && y <= im.bbox[3]),
    )
}

/// The page's paragraphs with their style, lines and whether they can be edited.
pub(crate) fn read_paragraphs(c: &PageContent, lay: &Layout) -> Vec<(Paragraph, Vec<OrigLine>)> {
    let mut out = Vec::new();
    // Recognised text on a scan is corrected line by line: each line is
    // measured on the page on its own.
    let mut paragraphs: Vec<crate::content::layout::Paragraph> = Vec::new();
    for p in &lay.paragraphs {
        let first = &lay.lines[p.lines[0]];
        if p.lines.len() > 1 && first.invisible && over_picture(c, p.bbox) {
            for &i in &p.lines {
                let l = &lay.lines[i];
                let align = if l.rtl { Align::Right } else { Align::Left };
                paragraphs.push(crate::content::layout::Paragraph {
                    lines: vec![i],
                    bbox: l.bbox,
                    align,
                    spacing: 0.0,
                    unsure: Vec::new(),
                });
            }
        } else {
            paragraphs.push(p.clone());
        }
    }
    for p in &paragraphs {
        let lines: Vec<&crate::content::layout::Line> = p.lines.iter().map(|&i| &lay.lines[i]).collect();
        let first = lines[0];
        let refs: Vec<GlyphRef> = lines.iter().flat_map(|l| l.glyphs.iter().copied()).collect();
        let keys: Vec<[u32; 3]> = refs.iter().filter_map(|g| key(c, g)).collect();
        let Some(id) = first.glyphs.first().and_then(|g| key(c, g)) else { continue };
        let id = format!("{}.{}.{}", id[0], id[1], id[2]);
        let refused = if keys.len() != refs.len() {
            Some("form")
        } else if first.invisible && !over_picture(c, p.bbox) {
            Some("invisible")
        } else if (first.dir[0] - 1.0).abs() > 1e-3 {
            Some("turned")
        } else if lines.iter().any(|l| l.text.contains('\u{FFFD}')) {
            Some("unknown")
        } else {
            None
        }
        .map(String::from);
        // The font most of the paragraph is in, and its colour.
        type Count = (usize, [f32; 3], Option<[u32; 3]>);
        let mut counts: HashMap<(String, bool, bool), Count> = HashMap::new();
        for g in &refs {
            if let Some(Element::Text(run)) = c.elements.get(g.el) {
                let e = counts.entry((run.font.name.clone(), run.font.bold, run.font.italic)).or_insert((
                    0,
                    run.fill,
                    key(c, g),
                ));
                e.0 += 1;
            }
        }
        // Text in another font or size: set in the main style when its line changes.
        let mixed = counts.len() > 1
            || refs.iter().any(|g| {
                matches!(c.elements.get(g.el), Some(Element::Text(run))
                    if (run.size - first.size).abs() > 0.08 * first.size && !run.glyphs[g.g].text.trim().is_empty())
            });
        let ((pdf_font, bold, italic), (_, color, own)) = counts
            .into_iter()
            .max_by_key(|(_, (n, _, _))| *n)
            .unwrap_or(((String::new(), false, false), (0, [0.0; 3], None)));
        let (family, same) = if first.rtl {
            // Matched by style, then by how wide the paragraph's longest line sets.
            let longest = lines.iter().max_by(|a, b| (a.end - a.start).total_cmp(&(b.end - b.start))).unwrap_or(&first);
            arabic_family(&pdf_font, bold, italic, &longest.logical, first.size, longest.end - longest.start)
        } else {
            family_for(&pdf_font)
        };
        let substitute = (!same).then(|| family.clone());
        // Where lines start and end, from where they start: a right-to-left
        // paragraph is measured mirrored (its lines start at the right) and
        // its box turned back after.
        let rtl = first.rtl;
        let views: Vec<crate::content::layout::Line> =
            lines.iter().map(|l| crate::content::layout::from_start(l)).collect();
        let full = lines;
        let lines: Vec<&crate::content::layout::Line> = views.iter().collect();
        let first = lines[0];
        let align = match (rtl, p.align) {
            (true, Align::Left) => Align::Right,
            (true, Align::Right) => Align::Left,
            (_, a) => a,
        };
        let body = if lines.len() > 1 { &lines[1..] } else { &lines[..] };
        let x = body.iter().map(|l| l.start).fold(f32::INFINITY, f32::min);
        let right = lines.iter().map(|l| l.end).fold(f32::NEG_INFINITY, f32::max);
        let (x, width) = match align {
            Align::Center => {
                let centre = lines.iter().map(|l| (l.start + l.end) / 2.0).sum::<f32>() / lines.len() as f32;
                let half = lines.iter().map(|l| (l.end - l.start) / 2.0).fold(0.0, f32::max);
                (centre - half, 2.0 * half)
            }
            _ => (x.min(first.start), right - x.min(first.start)),
        };
        // One line (a title, a label, a cell) may grow into the room beside
        // it, as far as the page's text goes or the nearest text or border.
        let (x, width) = if lines.len() == 1 && !first.invisible {
            let Reach { left: l, right: r, .. } = reach(lay, full[0]);
            let (l, r) = if rtl { (-r, -l) } else { (l, r) };
            match align {
                Align::Center => {
                    let centre = x + width / 2.0;
                    let half = (centre - l).min(r - centre).max(width / 2.0);
                    (centre - half, 2.0 * half)
                }
                Align::Right => (l.min(x), x + width - l.min(x)),
                _ => (x, (r - x).max(width)),
            }
        } else {
            (x, width)
        };
        let indent = if align == Align::Center || lines.len() == 1 { 0.0 } else { first.start - x };
        let x = if rtl { -(x + width) } else { x };
        let style = ParaStyle {
            x,
            indent,
            baseline: first.baseline,
            width,
            size: first.size,
            spacing: if p.spacing > 0.0 { p.spacing } else { first.size * 1.2 },
            align: align_name(p.align).to_string(),
            color,
            family,
            bold,
            italic,
            pdf_font,
            own,
            rtl,
        };
        let forced = forced_breaks(&lines, align, right);
        let lines = full;
        let text = join_lines(lines.iter().map(|l| l.logical.as_str()).zip(forced.iter().copied()));
        let para = Paragraph {
            id,
            text,
            bbox: p.bbox,
            style,
            refused,
            substitute,
            own_chars: None,
            mixed,
            scan: first.invisible,
            edited: false,
            lines: Vec::new(),
            unsure: p.unsure.clone(),
        };
        let orig = lines
            .iter()
            .zip(&forced)
            .map(|(l, &f)| OrigLine {
                text: l.logical.clone(),
                baseline: l.baseline,
                glyphs: l.glyphs.iter().filter_map(|g| key(c, g)).collect(),
                forced: f,
                bbox: l.bbox,
            })
            .collect::<Vec<OrigLine>>();
        // On a scan the invisible text's size is its box's: the line's look
        // is estimated from the box instead (measured when it is corrected).
        let mut para = para;
        para.lines = lines
            .iter()
            .filter_map(|l| {
                let k = l.glyphs.first().and_then(|g| key(c, g))?;
                Some(ParaLine { key: format!("{}.{}.{}", k[0], k[1], k[2]), bbox: l.bbox })
            })
            .collect();
        if para.scan {
            let boxes: Vec<[f32; 4]> = orig.iter().map(|l| l.bbox).collect();
            para.style = crate::session::scan_style(&boxes, &para.text, [0.0; 3], None);
            para.substitute = None;
        }
        out.push((para, orig));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::layout::layout;
    use crate::content::page_content;
    use crate::content::tests::{HELV, pdf_with};
    use crate::pdf::PdfFile;

    #[test]
    fn reach_stops_at_text_and_walls() {
        // A form row: two boxes side by side, a label in the first and
        // other text in the second.
        let src = b"70 690 180 20 re S 250 690 180 20 re S \
            BT /F1 10 Tf 72 695 Td (Name:) Tj ET BT /F1 10 Tf 300 695 Td (Other text) Tj ET";
        let f = PdfFile::open(pdf_with(src, HELV)).unwrap();
        let c = page_content(&f, 0).unwrap();
        let lay = layout(&c);
        let line = lay.lines.iter().find(|l| l.text.starts_with("Name:")).unwrap();
        let r = reach(&lay, line);
        assert!((r.right - 248.0).abs() < 0.5, "the wall at 250, less 0.2 em: {}", r.right);
        assert_eq!(r.stopped, [false, true]);
        assert_eq!(r.left, line.start);
    }

    #[test]
    fn reach_keeps_to_lines_of_its_own_direction() {
        // A short title, and a margin stamp turned a quarter (as arXiv
        // prints): the stamp's start and end are page y values, about 560
        // to 650, and must not widen the title.
        let src = b"BT /F1 10 Tf 72 700 Td (Title) Tj ET \
            BT /F1 10 Tf 0 1 -1 0 30 560 Tm (arXiv:1234.5678 stamp in the margin) Tj ET";
        let f = PdfFile::open(pdf_with(src, HELV)).unwrap();
        let c = page_content(&f, 0).unwrap();
        let lay = layout(&c);
        let title = lay.lines.iter().find(|l| l.text.starts_with("Title")).unwrap();
        let stamp = lay.lines.iter().find(|l| l.text.starts_with("arXiv")).unwrap();
        assert!(stamp.end > 600.0, "the stamp runs along page y: {}", stamp.end);
        let r = reach(&lay, title);
        assert_eq!((r.left, r.right), (title.start, title.end), "{r:?}");
        // A turned line does not grow at all.
        let r = reach(&lay, stamp);
        assert_eq!((r.left, r.right), (stamp.start, stamp.end), "{r:?}");
    }
}
