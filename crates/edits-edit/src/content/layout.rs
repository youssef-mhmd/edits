//! Text runs grouped into lines and paragraphs, as the reader sees them.
//!
//! Lines: glyphs with the same direction whose baselines agree, ordered
//! along the baseline; superscripts and subscripts join the line they sit
//! on; a gap wider than a column gutter splits a line. Paragraphs: lines
//! below one another with steady spacing, the same size and overlapping
//! extent; a first line may be indented; a list marker starts a paragraph.
//!
//! Coordinates: `t` runs along the baseline, `b` across it (for ordinary
//! text, `t` is x and `b` is y in user space). Lines keep glyphs in visual
//! order (left to right for ordinary text); right-to-left reading order is
//! M8's.

use super::{Element, PageContent};

/// A glyph: its element (a text run) and its index in the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlyphRef {
    pub el: usize,
    pub g: usize,
}

#[derive(Debug, Clone)]
pub struct Line {
    pub glyphs: Vec<GlyphRef>,
    /// The text in visual order, with spaces where the gaps are.
    pub text: String,
    pub bbox: [f32; 4],
    /// Unit vector along the baseline.
    pub dir: [f32; 2],
    /// Across the baseline: the main baseline's position.
    pub baseline: f32,
    /// Along the baseline: where the line starts and ends.
    pub start: f32,
    pub end: f32,
    /// The main text's size (superscripts are smaller).
    pub size: f32,
    /// Text drawn invisibly (mode 3), as over scans.
    pub invisible: bool,
    /// Most letters are right to left.
    pub rtl: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Right,
    Center,
    Justify,
}

#[derive(Debug, Clone)]
pub struct Paragraph {
    /// Indexes into `Layout::lines`, first line first.
    pub lines: Vec<usize>,
    pub bbox: [f32; 4],
    pub align: Align,
    /// Distance between baselines (0 for one line).
    pub spacing: f32,
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub lines: Vec<Line>,
    pub paragraphs: Vec<Paragraph>,
}

/// One glyph as grouping sees it.
#[derive(Clone)]
struct G {
    r: GlyphRef,
    t: f32,
    b: f32,
    adv: f32,
    size: f32,
    text: String,
    bbox: [f32; 4],
}

/// Baselines this close (in em) are one line.
const SAME_BASELINE: f32 = 0.2;
/// Superscripts and subscripts sit this far (in em of the line) off it.
const SCRIPT_OFFSET: f32 = 0.6;
/// A gap this wide (in em) along a baseline separates two lines (columns, tabs).
const SPLIT_GAP: f32 = 1.6;
/// A gap this wide (in em) between glyphs is a space.
const SPACE_GAP: f32 = 0.18;
/// Lines further apart than this (in em) are not one paragraph.
const MAX_LEADING: f32 = 1.75;

fn union(a: &mut [f32; 4], b: &[f32; 4]) {
    a[0] = a[0].min(b[0]);
    a[1] = a[1].min(b[1]);
    a[2] = a[2].max(b[2]);
    a[3] = a[3].max(b[3]);
}

/// A glyph known to be white space (glyphs with unknown text are ink).
fn blank(text: &str) -> bool {
    !text.is_empty() && text.trim().is_empty()
}

fn median(v: &mut [f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

fn is_rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Groups a page's text into lines and paragraphs.
pub fn layout(content: &PageContent) -> Layout {
    // Glyphs by direction (whole degrees) and visibility.
    let mut groups: std::collections::BTreeMap<(i32, bool), (Vec<G>, [f32; 2])> = Default::default();
    for (el, e) in content.elements.iter().enumerate() {
        let Element::Text(run) = e else { continue };
        let m = run.matrix;
        let len = m[0].hypot(m[1]);
        if len <= 0.0 || !len.is_finite() {
            continue;
        }
        let d = [(m[0] / len) as f32, (m[1] / len) as f32];
        let angle = (d[1].atan2(d[0]).to_degrees()).round() as i32;
        let n = [-d[1], d[0]];
        let entry = groups.entry((angle, run.mode == 3)).or_insert_with(|| (Vec::new(), d));
        for (g, glyph) in run.glyphs.iter().enumerate() {
            if run.size <= 0.0 {
                continue;
            }
            entry.0.push(G {
                r: GlyphRef { el, g },
                t: glyph.x * d[0] + glyph.y * d[1],
                b: glyph.x * n[0] + glyph.y * n[1],
                adv: glyph.adv,
                size: run.size,
                text: glyph.text.clone(),
                bbox: glyph.bbox,
            });
        }
    }
    // Thin horizontal lines (table borders, separators): [x0, x1, y].
    let rules: Vec<[f32; 3]> = content
        .elements
        .iter()
        .filter_map(|e| match e {
            Element::Path(p) if p.bbox[3] - p.bbox[1] <= 1.5 && p.bbox[2] - p.bbox[0] >= 3.0 => {
                Some([p.bbox[0], p.bbox[2], (p.bbox[1] + p.bbox[3]) / 2.0])
            }
            _ => None,
        })
        .collect();
    let mut out = Layout::default();
    for ((angle, invisible), (glyphs, dir)) in groups {
        let first = out.lines.len();
        for cluster in baselines(glyphs) {
            for line in split(cluster) {
                out.lines.push(make_line(line, dir, invisible));
            }
        }
        let lines: Vec<usize> = (first..out.lines.len()).collect();
        // Rules are in user space; they apply to horizontal text.
        let rules: &[[f32; 3]] = if angle == 0 { &rules } else { &[] };
        out.paragraphs.extend(paragraphs(&out.lines, &lines, rules));
    }
    out
}

/// Glyphs into baselines, with superscripts and subscripts joined to theirs.
fn baselines(mut glyphs: Vec<G>) -> Vec<Vec<G>> {
    glyphs.sort_by(|a, b| b.b.total_cmp(&a.b));
    let mut clusters: Vec<Vec<G>> = Vec::new();
    for g in glyphs {
        match clusters.last_mut() {
            Some(c) if (c[c.len() - 1].b - g.b).abs() <= SAME_BASELINE * g.size.max(c[0].size) => c.push(g),
            _ => clusters.push(vec![g]),
        }
    }
    // Smaller text just off a line's baseline, within its extent, joins it.
    let info: Vec<(f32, f32, f32, f32)> = clusters
        .iter()
        .map(|c| {
            let size = median(&mut c.iter().map(|g| g.size).collect::<Vec<_>>());
            let b = median(&mut c.iter().map(|g| g.b).collect::<Vec<_>>());
            let t0 = c.iter().map(|g| g.t).fold(f32::INFINITY, f32::min);
            let t1 = c.iter().map(|g| g.t + g.adv).fold(f32::NEG_INFINITY, f32::max);
            (size, b, t0, t1)
        })
        .collect();
    let mut target: Vec<usize> = (0..clusters.len()).collect();
    for i in 0..clusters.len() {
        let (size, b, t0, t1) = info[i];
        let best = [i.wrapping_sub(1), i + 1]
            .into_iter()
            .filter(|&j| j < clusters.len())
            .filter(|&j| {
                let (js, jb, jt0, jt1) = info[j];
                size < 0.9 * js
                    && (b - jb).abs() <= SCRIPT_OFFSET * js
                    && t0 >= jt0 - js
                    && t1 <= jt1 + js
                    && clusters[j].len() > clusters[i].len()
            })
            .min_by(|&a, &c| (info[a].1 - b).abs().total_cmp(&(info[c].1 - b).abs()));
        if let Some(j) = best {
            target[i] = j;
        }
    }
    let mut merged: Vec<Vec<G>> = vec![Vec::new(); clusters.len()];
    for (i, c) in clusters.into_iter().enumerate() {
        let mut t = target[i];
        // Follow one step further when the target itself joined another.
        if target[t] != t {
            t = target[t];
        }
        merged[t].extend(c);
    }
    merged.into_iter().filter(|c| !c.is_empty()).collect()
}

/// A baseline's glyphs in order, split where a gap is too wide to be one line.
fn split(mut c: Vec<G>) -> Vec<Vec<G>> {
    c.sort_by(|a, b| a.t.total_cmp(&b.t));
    let mut out: Vec<Vec<G>> = Vec::new();
    let mut end = f32::NEG_INFINITY;
    for g in c {
        let gap = g.t - end;
        match out.last_mut() {
            Some(line) if gap <= SPLIT_GAP * g.size.max(line[0].size) || blank(&g.text) => {
                end = end.max(g.t + g.adv);
                line.push(g);
            }
            _ => {
                end = g.t + g.adv;
                out.push(vec![g]);
            }
        }
    }
    // Spaces at the end are not part of the line, and spaces alone are no line.
    for line in &mut out {
        while line.len() > 1 && line.last().is_some_and(|g| blank(&g.text)) {
            line.pop();
        }
    }
    out.retain(|line| line.iter().any(|g| !blank(&g.text)));
    out
}

fn make_line(glyphs: Vec<G>, dir: [f32; 2], invisible: bool) -> Line {
    let size = {
        let mut s: Vec<f32> = glyphs.iter().map(|g| g.size).collect();
        let max = s.iter().copied().fold(0.0, f32::max);
        // The main text is the largest size that most glyphs use.
        let m = median(&mut s);
        if m > 0.0 { m } else { max }
    };
    let main: Vec<&G> = glyphs.iter().filter(|g| g.size >= 0.9 * size).collect();
    let baseline = median(&mut main.iter().map(|g| g.b).collect::<Vec<_>>());
    let mut text = String::new();
    let mut bbox = glyphs[0].bbox;
    let mut end = f32::NEG_INFINITY;
    let (mut rtl, mut ltr) = (0, 0);
    for (k, g) in glyphs.iter().enumerate() {
        union(&mut bbox, &g.bbox);
        // The same glyph drawn again just beside itself (fake bold, shadows)
        // is one character of text; the line keeps both glyphs.
        let repeat = glyphs[k.saturating_sub(3)..k].iter().any(|p| {
            !g.text.is_empty()
                && p.text == g.text
                && (p.t - g.t).abs() < 0.2 * g.size
                && (p.b - g.b).abs() < 0.2 * g.size
        });
        if repeat {
            end = end.max(g.t + g.adv);
            continue;
        }
        let gap = g.t - end;
        let space = blank(&g.text);
        if !text.is_empty() && !space && !text.ends_with(' ') && gap > SPACE_GAP * g.size {
            text.push(' ');
        }
        if space {
            if !text.is_empty() && !text.ends_with(' ') {
                text.push(' ');
            }
        } else if g.text.is_empty() {
            // Ink whose text is not known.
            text.push('\u{FFFD}');
        } else {
            text.push_str(&g.text);
        }
        end = end.max(g.t + g.adv);
        for c in g.text.chars() {
            if is_rtl(c) {
                rtl += 1;
            } else if c.is_alphabetic() {
                ltr += 1;
            }
        }
    }
    Line {
        start: glyphs[0].t,
        end,
        text: text.trim_end().to_string(),
        glyphs: glyphs.iter().map(|g| g.r).collect(),
        bbox,
        dir,
        baseline,
        size,
        invisible,
        rtl: rtl > ltr,
    }
}

/// A line that starts with a list marker: a bullet, a dash, or a number or
/// letter followed by "." or ")".
fn starts_item(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(c) = chars.next() else { return false };
    if matches!(c, '•' | '◦' | '▪' | '■' | '●' | '–' | '—' | '-' | '*' | '\u{F0B7}' | '\u{F0A7}') {
        return text.chars().nth(1).is_none_or(|c| c == ' ');
    }
    let head: String = text.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    let rest = &text[head.len()..];
    !head.is_empty()
        && head.len() <= 3
        && (head.chars().all(|c| c.is_ascii_digit()) || head.len() == 1)
        && (rest.starts_with(". ") || rest.starts_with(") "))
}

/// A rule lies in the space between two lines of text (not an underline or
/// a strike-through, which sit on a line) and runs under both.
fn ruled_between(upper: &Line, lower: &Line, rules: &[[f32; 3]]) -> bool {
    let em = upper.size.max(lower.size);
    let (lo, hi) = (lower.baseline + 0.55 * em, upper.baseline - 0.25 * em);
    rules
        .iter()
        .any(|r| r[2] > lo && r[2] < hi && r[0] < upper.end.min(lower.end) && r[1] > upper.start.max(lower.start))
}

fn paragraphs(lines: &[Line], ids: &[usize], rules: &[[f32; 3]]) -> Vec<Paragraph> {
    // Top to bottom (baselines decrease down the page), then along the line.
    let mut order: Vec<usize> = ids.to_vec();
    order.sort_by(|&a, &b| {
        lines[b].baseline.total_cmp(&lines[a].baseline).then(lines[a].start.total_cmp(&lines[b].start))
    });
    let mut paras: Vec<Vec<usize>> = Vec::new();
    for &i in &order {
        let l = &lines[i];
        let mut best: Option<(usize, f32)> = None;
        if !starts_item(&l.text) {
            for (p, para) in paras.iter().enumerate() {
                let last = &lines[*para.last().unwrap()];
                let em = l.size.max(last.size);
                let gap = last.baseline - l.baseline;
                if gap <= 0.1 * em || gap > MAX_LEADING * em {
                    continue;
                }
                if (l.size - last.size).abs() > 0.15 * em {
                    continue;
                }
                if ruled_between(last, l, rules) {
                    continue;
                }
                // A list item's lines start at or after its marker.
                let first = &lines[para[0]];
                if starts_item(&first.text) && l.start < first.start - 0.5 * em {
                    continue;
                }
                // Steady spacing.
                if para.len() >= 2 {
                    let prev = &lines[para[para.len() - 2]];
                    let spacing = prev.baseline - last.baseline;
                    if (gap - spacing).abs() > 0.15 * em.max(spacing) {
                        continue;
                    }
                }
                // Lines line up as paragraphs do: same start (a first line may
                // be indented), same centre, or same end; and overlap.
                let overlap = l.end.min(last.end) - l.start.max(last.start);
                let indented_first = para.len() == 1 && last.start > l.start && last.start - l.start < 5.0 * em;
                let starts = (l.start - last.start).abs() < 1.0 * em;
                let centres = ((l.start + l.end) - (last.start + last.end)).abs() / 2.0 < 1.0 * em;
                let ends = (l.end - last.end).abs() < 0.5 * em;
                if overlap <= 0.0 || !(starts || indented_first || centres || ends) {
                    continue;
                }
                // In lines that start together, the line above ending where
                // this line's first word would have fitted was ended on
                // purpose: a heading, or the end of a paragraph. And a line
                // starting further in than the paragraph's lines is a new
                // paragraph's indented first line.
                let centred = centres && !ends;
                if starts || indented_first && !centred {
                    let per_char = (l.end - l.start) / l.text.chars().count().max(1) as f32;
                    let word = l.text.split_whitespace().next().map_or(0, |w| w.chars().count());
                    let right = para.iter().map(|&k| lines[k].end).fold(l.end, f32::max);
                    if word > 0 && right - last.end > per_char * (word as f32 + 1.0) + 0.5 * em {
                        continue;
                    }
                }
                if para.len() >= 2 && !centred {
                    let body: Vec<f32> = para[1..].iter().map(|&k| lines[k].start).collect();
                    let lo = body.iter().copied().fold(f32::INFINITY, f32::min);
                    let hi = body.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                    if hi - lo < 0.3 * em && (l.start - lo).abs() > 0.5 * em && (l.start - lo).abs() < 5.0 * em {
                        continue;
                    }
                }
                if best.is_none_or(|(_, g)| gap < g) {
                    best = Some((p, gap));
                }
            }
        }
        match best {
            Some((p, _)) => paras[p].push(i),
            None => paras.push(vec![i]),
        }
    }
    // A first line far in from lines that all start together is not their
    // first line (a right-aligned date above a paragraph, say).
    let mut split = Vec::with_capacity(paras.len());
    for p in paras {
        if p.len() >= 3 {
            let em = lines[p[1]].size;
            let body = &p[1..];
            let lo = body.iter().map(|&i| lines[i].start).fold(f32::INFINITY, f32::min);
            let hi = body.iter().map(|&i| lines[i].start).fold(f32::NEG_INFINITY, f32::max);
            if hi - lo < 0.3 * em && lines[p[0]].start - lo > 5.0 * em {
                split.push(vec![p[0]]);
                split.push(body.to_vec());
                continue;
            }
        }
        split.push(p);
    }
    split.into_iter().map(|p| paragraph(lines, p)).collect()
}

fn paragraph(lines: &[Line], ids: Vec<usize>) -> Paragraph {
    let mut bbox = lines[ids[0]].bbox;
    for &i in &ids {
        union(&mut bbox, &lines[i].bbox);
    }
    let spacing = if ids.len() > 1 {
        median(&mut ids.windows(2).map(|w| lines[w[0]].baseline - lines[w[1]].baseline).collect::<Vec<_>>())
    } else {
        0.0
    };
    let align = alignment(&ids.iter().map(|&i| &lines[i]).collect::<Vec<_>>());
    Paragraph { lines: ids, bbox, align, spacing }
}

fn alignment(lines: &[&Line]) -> Align {
    if lines.len() < 2 {
        return Align::Left;
    }
    let em = lines[0].size.max(1.0);
    let tol = 0.3 * em;
    let close = |v: Vec<f32>| {
        let lo = v.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = v.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        hi - lo <= tol
    };
    // The first line may be indented and the last may be short.
    let body = &lines[1..];
    let starts = close(body.iter().map(|l| l.start).collect());
    let all_but_last = &lines[..lines.len() - 1];
    let ends = all_but_last.len() >= 2 && close(all_but_last.iter().map(|l| l.end).collect());
    let ends_all = close(lines.iter().map(|l| l.end).collect());
    let centres = close(lines.iter().map(|l| (l.start + l.end) / 2.0).collect());
    let starts_all = close(lines.iter().map(|l| l.start).collect());
    // Justified: lines start and end together, the last one perhaps short.
    if starts && (ends && !ends_all || ends_all && lines.len() > 2) {
        Align::Justify
    } else if starts_all || starts {
        if centres && !starts_all { Align::Center } else { Align::Left }
    } else if ends_all {
        Align::Right
    } else if centres {
        Align::Center
    } else {
        Align::Left
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::page_content;
    use crate::content::tests::{HELV, pdf_with};
    use crate::pdf::PdfFile;

    fn lay(src: &[u8]) -> Layout {
        let f = PdfFile::open(pdf_with(src, HELV)).unwrap();
        layout(&page_content(&f, 0).unwrap())
    }

    #[test]
    fn runs_join_into_lines_with_spaces_and_scripts() {
        // One line drawn as three runs, a word gap without a space glyph, and
        // a superscript.
        let l = lay(b"BT /F1 10 Tf 72 700 Td (Area) Tj 30 0 Td (5) Tj ET BT /F1 6 Tf 107.6 704 Td (2) Tj ET BT /F1 10 Tf 114 700 Td (m) Tj ET");
        assert_eq!(l.lines.len(), 1, "{:?}", l.lines.iter().map(|l| &l.text).collect::<Vec<_>>());
        assert_eq!(l.lines[0].text, "Area 52 m");
        assert_eq!(l.lines[0].size, 10.0);
        assert_eq!(l.lines[0].baseline, 700.0);
    }

    #[test]
    fn columns_split_and_paragraphs_form() {
        // Two columns of three lines; each column is a paragraph.
        let mut src = b"BT /F1 10 Tf 12 TL 72 700 Td".to_vec();
        src.extend_from_slice(b" (left one) Tj T* (left two) Tj T* (left end) Tj ET");
        src.extend_from_slice(b" BT /F1 10 Tf 12 TL 300 700 Td (right one) Tj T* (right two) Tj T* (right end) Tj ET");
        let l = lay(&src);
        let texts: Vec<&str> = l.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(l.lines.len(), 6, "{texts:?}");
        assert_eq!(l.paragraphs.len(), 2);
        let first: Vec<&str> = l.paragraphs.iter().map(|p| l.lines[p.lines[0]].text.as_str()).collect();
        assert!(first.contains(&"left one") && first.contains(&"right one"), "{first:?}");
        assert!(l.paragraphs.iter().all(|p| p.lines.len() == 3 && (p.spacing - 12.0).abs() < 1e-3));
    }

    #[test]
    fn gaps_bullets_and_sizes_end_paragraphs() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (A paragraph line) Tj T* (and its second) Tj ET \
            BT /F1 10 Tf 12 TL 72 650 Td (After a gap) Tj T* (- a list item) Tj T* (- another item) Tj ET \
            BT /F1 18 Tf 72 600 Td (Heading) Tj ET BT /F1 10 Tf 72 588 Td (Body under it) Tj ET";
        let l = lay(src);
        let paras: Vec<Vec<&str>> =
            l.paragraphs.iter().map(|p| p.lines.iter().map(|&i| l.lines[i].text.as_str()).collect()).collect();
        assert_eq!(
            paras,
            vec![
                vec!["A paragraph line", "and its second"],
                vec!["After a gap"],
                vec!["- a list item"],
                vec!["- another item"],
                vec!["Heading"],
                vec!["Body under it"],
            ]
        );
    }

    #[test]
    fn alignment_of_paragraphs() {
        // Justified: word spacing stretches the first line to the second's
        // width (Helvetica: "aaaa aaaa aaaa" is 72.28 at 10 pt, 14 b's 77.84).
        let src = b"BT /F1 10 Tf 2.78 Tw 72 700 Td (aaaa aaaa aaaa) Tj ET BT /F1 10 Tf 0 Tw 72 688 Td (bbbbbbbbbbbbbb) Tj ET             BT /F1 10 Tf 72 676 Td (end) Tj ET";
        let l = lay(src);
        assert_eq!(l.paragraphs.len(), 1);
        assert_eq!(l.paragraphs[0].align, Align::Justify);
        // Centred on 300: widths 33.35, 77.26 and 22.23.
        let src = b"BT /F1 10 Tf 283.325 700 Td (centred) Tj ET BT /F1 10 Tf 261.37 688 Td (a longer line here) Tj ET             BT /F1 10 Tf 288.885 676 Td (short) Tj ET";
        let l = lay(src);
        assert_eq!(l.paragraphs.len(), 1);
        assert_eq!(l.paragraphs[0].align, Align::Center);
        // Left: ragged ends.
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (one line of text) Tj T* (longer second line) Tj T* (third) Tj ET";
        assert_eq!(lay(src).paragraphs.len(), 1);
        assert_eq!(lay(src).paragraphs[0].align, Align::Left);
    }

    #[test]
    fn headings_and_indented_paragraphs_stand_apart() {
        // Two headings: the second's first word would have fitted after the first.
        let src = b"BT /F1 12 Tf 14 TL 72 700 Td (2 Background) Tj T* (2.1 Earlier work on the subject) Tj ET";
        assert_eq!(lay(src).paragraphs.len(), 2);
        // Two justified paragraphs with indented first lines, evenly spaced.
        let src = b"BT /F1 10 Tf 12 TL 84 700 Td (aaaa aaaa aaaa aaaa) Tj -12 -12 Td (bbbb bbbb bbbb bbbb bbb) Tj             0 -12 Td (cccc cccc cccc cccc ccc) Tj 12 -12 Td (dddd dddd dddd dddd) Tj -12 -12 Td (eeee eeee eeee eeee eee) Tj ET";
        let l = lay(src);
        assert_eq!(l.paragraphs.len(), 2, "{:?}", l.paragraphs.iter().map(|p| p.lines.len()).collect::<Vec<_>>());
        assert_ne!(l.paragraphs[0].align, Align::Right);
    }

    #[test]
    fn rules_and_list_items_end_paragraphs() {
        // A table: two rows with a border between them; a list item then a
        // paragraph starting left of the bullet; an underline is no border.
        let src = b"BT /F1 10 Tf 72 700 Td (Region) Tj ET 70 695 m 200 695 l S BT /F1 10 Tf 72 686 Td (North) Tj ET \
            BT /F1 10 Tf 90 650 Td (- item) Tj ET BT /F1 10 Tf 72 638 Td (Normal text) Tj ET \
            BT /F1 10 Tf 72 600 Td (underlined words) Tj ET 72 598.5 m 140 598.5 l S BT /F1 10 Tf 72 588 Td (go on here) Tj ET";
        let l = lay(src);
        let paras: Vec<Vec<&str>> =
            l.paragraphs.iter().map(|p| p.lines.iter().map(|&i| l.lines[i].text.as_str()).collect()).collect();
        assert_eq!(
            paras,
            vec![
                vec!["Region"],
                vec!["North"],
                vec!["- item"],
                vec!["Normal text"],
                vec!["underlined words", "go on here"]
            ]
        );
    }

    #[test]
    fn a_right_aligned_line_is_not_a_first_line() {
        // A date ending where the lines below end, far in from their start.
        let src = b"BT /F1 10 Tf 450 712 Td (28 November) Tj ET BT /F1 10 Tf 12 TL 72 700 Td \
            (a full line of the paragraph that ends) Tj T* (another full line of the paragraph) Tj T* (and the end) Tj ET";
        let l = lay(src);
        let sizes: Vec<usize> = l.paragraphs.iter().map(|p| p.lines.len()).collect();
        assert_eq!(sizes, [1, 3], "{:?}", l.lines.iter().map(|l| (&l.text, l.start, l.end)).collect::<Vec<_>>());
    }

    #[test]
    fn text_drawn_twice_is_one_text() {
        // Fake bold: the word again, 0.3 pt to the right.
        let l = lay(b"BT /F1 10 Tf 72 700 Td (ResNet) Tj ET BT /F1 10 Tf 72.3 700 Td (ResNet) Tj ET");
        assert_eq!(l.lines.len(), 1);
        assert_eq!(l.lines[0].text, "ResNet");
        assert_eq!(l.lines[0].glyphs.len(), 12, "both copies stay in the line");
    }

    #[test]
    fn blank_lines_are_dropped() {
        let l = lay(b"BT /F1 10 Tf 72 700 Td (   ) Tj 0 -12 Td (text) Tj ET");
        assert_eq!(l.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["text"]);
    }

    #[test]
    fn list_markers() {
        assert!(starts_item("• item"));
        assert!(starts_item("1. First"));
        assert!(starts_item("a) choice"));
        assert!(starts_item("- dash"));
        assert!(!starts_item("2026 was a year"));
        assert!(!starts_item("-5 degrees"));
    }
}
