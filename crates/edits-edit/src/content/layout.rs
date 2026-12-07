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

use super::{Element, PageContent, PathEl};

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
    /// The text in reading order: right-to-left runs turned round with the
    /// bidirectional algorithm, combining marks after their letter, and
    /// Arabic presentation forms (contextual shapes, lam-alef) as the
    /// letters they show. For a left-to-right line, `text` as it is.
    pub logical: String,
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
    /// The font its glyphs are in (`Font::name`, ",Bold" added for a bold
    /// font whose name does not say so); empty when they mix fonts.
    pub font: String,
    /// What made each part of `logical`, in logical order: the glyphs (as
    /// indexes into `glyphs`) behind each letter with its marks, and the
    /// spaces inserted for gaps (which have none).
    pub units: Vec<Unit>,
    /// White space drawn after the line's last glyph (Word ends a
    /// paragraph with a space): not part of the line, but whatever sets the
    /// line again takes it out too, or it would land inside a longer line.
    pub trail: Vec<GlyphRef>,
}

/// A bit of a line's `logical` text and the glyphs that drew it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// Bytes of `Line::logical`.
    pub range: std::ops::Range<usize>,
    /// Indexes into `Line::glyphs`. A letter's marks, the glyphs that are
    /// part of its text and the copies drawn for fake bold belong to it.
    pub glyphs: Vec<usize>,
    /// For a space: the space glyph drawn there (an index into
    /// `Line::glyphs`); None for a space put in for a gap.
    pub space: Option<usize>,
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
    /// Positions in `lines` (from 1) where joining to the line before was
    /// unsure: the interface offers to split there.
    pub unsure: Vec<usize>,
}

/// A form field's widget box on the page, for telling labels from fields.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldBox {
    /// Left, bottom, right, top in user space.
    pub rect: [f32; 4],
    /// A check box or radio button.
    pub check: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub lines: Vec<Line>,
    pub paragraphs: Vec<Paragraph>,
    /// Upright borders that cut lines (x, bottom, top): table cell sides.
    pub walls: Vec<[f32; 3]>,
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
    /// Part of another glyph's text (a letter's dots): no text of its own.
    part: bool,
    /// Its text is white space but its glyph draws ink (a broken map).
    inked: bool,
    code: u32,
    /// What the font program says about glyphs without text.
    recovered: Option<std::sync::Arc<super::program::Recovered>>,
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
/// Lines shorter than this (in em) with another line of their size beside
/// them on their baseline, less than `CELL_GAP` away, are table cells.
const CELL_WIDTH: f32 = 18.0;
const CELL_GAP: f32 = 40.0;
/// A cell fills less than this share of the way to the next cell's start.
const CELL_FILL: f32 = 0.6;

/// The text ends a sentence or introduces what follows.
fn ends_sentence(text: &str) -> bool {
    text.trim_end().ends_with(['.', ':', '!', '?', ';', '\u{061F}', '\u{061B}', '\u{2026}'])
}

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

pub fn is_rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Combining marks used by Arabic, Persian, Urdu and Latin.
pub fn is_mark(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06DC | 0x06DF..=0x06E4
        | 0x06E7 | 0x06E8 | 0x06EA..=0x06ED | 0x08D3..=0x08FF | 0xFE20..=0xFE2F)
}

/// Letters drawn as several glyphs (a dotless body and its dots, as Noto
/// Naskh draws them) take their text from the font program: the body gets
/// the letter, the dots become parts of it. A letter's glyphs are drawn one
/// after another (often each by its own operator), in any order, in one font.
fn join_parts(glyphs: &mut [G]) {
    let same = |a: &G, b: &G| match (&a.recovered, &b.recovered) {
        (Some(x), Some(y)) => std::sync::Arc::ptr_eq(x, y),
        _ => false,
    };
    let mut i = 0;
    while i < glyphs.len() {
        let Some(rec) = glyphs[i].recovered.clone().filter(|r| !r.parts.is_empty()) else {
            i += 1;
            continue;
        };
        if !glyphs[i].text.is_empty() || glyphs[i].part {
            i += 1;
            continue;
        }
        let code = glyphs[i].code;
        'groups: for (codes, text) in rec.parts.iter().filter(|(c, _)| c.contains(&code)) {
            let len = codes.len();
            let mut want = codes.clone();
            want.sort_unstable();
            for start in i.saturating_sub(len - 1)..=i {
                let Some(w) = glyphs.get(start..start + len) else { break };
                if w.iter().any(|g| g.part || !g.text.is_empty() || !same(g, &glyphs[i])) {
                    continue;
                }
                let mut have: Vec<u32> = w.iter().map(|g| g.code).collect();
                have.sort_unstable();
                if have != want {
                    continue;
                }
                let body = (start..start + len).find(|&k| glyphs[k].code == codes[0]).unwrap_or(start);
                for (k, g) in glyphs.iter_mut().enumerate().skip(start).take(len) {
                    g.text = if k == body { text.clone() } else { String::new() };
                    g.part = k != body;
                }
                break 'groups;
            }
        }
        i += 1;
    }
}

/// Arabic presentation forms as the letters they show: "ﻻ" is "لا", "ﺑ" is
/// "ب". Other characters stay as they are.
pub fn letters(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        // The initial and medial forms of Persian yeh and of heh
        // doachashmee look just like Arabic yeh and heh; fonts give one glyph
        // both codes, and a file's map may name either. Arabic is meant far
        // more often (PDFium reads them so too).
        match c as u32 {
            0xFBFE | 0xFBFF => {
                out.push('\u{064A}');
                continue;
            }
            0xFBAC | 0xFBAD => {
                out.push('\u{0647}');
                continue;
            }
            _ => {}
        }
        if matches!(c as u32, 0xFB50..=0xFDFF | 0xFE70..=0xFEFF) {
            out.extend(c.to_string().nfkc());
        } else {
            out.push(c);
        }
    }
    out
}

/// A line's units in visual order (left to right) as reading order. Each
/// unit keeps its own characters as they are (a ligature's letters, a
/// letter and its marks); the units are turned round with the bidirectional
/// algorithm as pdf.js does, with the line's direction the majority's.
pub(crate) fn reading_order(units: &[String]) -> String {
    reading_units(units).into_iter().map(|(_, t)| t).collect()
}

/// `reading_order` unit by unit: each unit's index (in visual order) and its
/// text as read, in reading order.
pub(crate) fn reading_units(units: &[String]) -> Vec<(usize, String)> {
    let joined: String = units.concat();
    if !joined.chars().any(is_rtl) {
        return units.iter().cloned().enumerate().collect();
    }
    let (order, levels) = reading_permutation(units);
    // A bracket in a right-to-left run is drawn mirrored: what shows as
    // ")" is "(" in reading order (as pdf.js reads it).
    order
        .iter()
        .map(|&u| {
            let t =
                if levels[u] % 2 == 1 { units[u].chars().map(mirror).collect::<String>() } else { units[u].clone() };
            (u, t)
        })
        .collect()
}

/// A bracket as it reads when drawn in a right-to-left run.
pub(crate) fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '\u{AB}' => '\u{BB}',
        '\u{BB}' => '\u{AB}',
        c => c,
    }
}

/// `reading_order`'s steps: the units (in visual order) in reading order,
/// as indexes, and each unit's bidi level.
pub(crate) fn reading_permutation(units: &[String]) -> (Vec<usize>, Vec<u8>) {
    use unicode_bidi::{BidiInfo, Level};
    let joined: String = units.concat();
    let rtl = joined.chars().filter(|c| is_rtl(*c) && c.is_alphabetic()).count();
    let ltr = joined.chars().filter(|c| c.is_alphabetic() && !is_rtl(*c)).count();
    let para = if rtl > ltr { Level::rtl() } else { Level::ltr() };
    let info = BidiInfo::new(&joined, Some(para));
    let mut levels = Vec::with_capacity(units.len());
    let mut byte = 0;
    for t in units {
        levels.push(info.levels.get(byte).map(Level::number).unwrap_or(para.number()));
        byte += t.len();
    }
    // Reverse runs from the highest level down to the lowest odd level (rule L2).
    let mut order: Vec<usize> = (0..units.len()).collect();
    let max = levels.iter().copied().max().unwrap_or(0);
    let min_odd = levels.iter().copied().filter(|l| l % 2 == 1).min().unwrap_or(max + 1);
    let mut level = max;
    while level >= min_odd && level > 0 {
        let mut i = 0;
        while i < order.len() {
            if levels[order[i]] >= level {
                let start = i;
                while i < order.len() && levels[order[i]] >= level {
                    i += 1;
                }
                order[start..i].reverse();
            } else {
                i += 1;
            }
        }
        level -= 1;
    }
    (order, levels)
}

/// Groups a page's text into lines and paragraphs.
pub fn layout(content: &PageContent) -> Layout {
    layout_with(content, &[])
}

/// Groups a page's text into lines and paragraphs, with the boxes of the
/// form's fields on the page telling labels apart.
pub fn layout_with(content: &PageContent, fields: &[FieldBox]) -> Layout {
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
                part: glyph.part,
                inked: run.font.inked_blanks.contains(&glyph.code),
                bbox: glyph.bbox,
                code: glyph.code,
                recovered: run.font.recovered.clone(),
            });
        }
    }
    // Horizontal rules: [x0, x1, y]. Thin lines (table borders,
    // separators), and the top and bottom edges of outlined boxes (cells
    // drawn one by one, wider than tall). Shading alone is not a border:
    // Word fills a box behind every line of a shaded cell.
    let rules: Vec<[f32; 3]> = content
        .elements
        .iter()
        .flat_map(|e| match e {
            Element::Path(p) if p.bbox[2] - p.bbox[0] >= 3.0 => {
                let b = p.bbox;
                if b[3] - b[1] <= 1.5 {
                    vec![[b[0], b[2], (b[1] + b[3]) / 2.0]]
                } else if !p.stroke || b[2] - b[0] < 2.0 * (b[3] - b[1]) {
                    // Shading, or a box about as tall as wide: a checkbox.
                    Vec::new()
                } else {
                    vec![[b[0], b[2], b[1]], [b[0], b[2], b[3]]]
                }
            }
            _ => Vec::new(),
        })
        .collect();
    // Vertical borders: [x, y0, y1]. Thin vertical lines, and the sides of
    // drawn boxes that another box shares, as table cells do, along the
    // stretch where the two sit side by side. A box on its own (a word
    // shaded or framed) is not a border.
    let upright: Vec<[f32; 4]> = content
        .elements
        .iter()
        .filter_map(|e| match e {
            Element::Path(p) if p.bbox[3] - p.bbox[1] >= 3.0 => Some(p.bbox),
            _ => None,
        })
        .collect();
    let boxes: Vec<[f32; 4]> = upright.iter().copied().filter(|b| b[2] - b[0] > 1.5).collect();
    let shared = |x: f32, b: &[f32; 4], right: bool| -> Vec<[f32; 3]> {
        boxes
            .iter()
            .filter(|o| {
                let edge = if right { o[0] } else { o[2] };
                (edge - x).abs() <= 1.5 && o[1] < b[3] && o[3] > b[1]
            })
            .map(|o| [x, b[1].max(o[1]), b[3].min(o[3])])
            .collect()
    };
    let walls: Vec<[f32; 3]> = upright
        .iter()
        .flat_map(|b| {
            if b[2] - b[0] <= 1.5 {
                vec![[(b[0] + b[2]) / 2.0, b[1], b[3]]]
            } else {
                let mut w = shared(b[0], b, false);
                w.extend(shared(b[2], b, true));
                w
            }
        })
        .collect();
    // Small shapes and pictures: bullets drawn rather than typed.
    let marks: Vec<[f32; 4]> = content
        .elements
        .iter()
        .filter_map(|e| match e {
            Element::Path(PathEl { bbox, fill: true, .. }) | Element::Form { bbox, .. } => Some(*bbox),
            Element::Image(i) => Some(i.bbox),
            _ => None,
        })
        .filter(|b| b[2] - b[0] > 0.5 && b[3] - b[1] > 0.5 && b[2] - b[0] < 12.0 && b[3] - b[1] < 12.0)
        .collect();
    let mut out = Layout::default();
    for ((angle, invisible), (mut glyphs, dir)) in groups {
        join_parts(&mut glyphs);
        let first = out.lines.len();
        for cluster in marks_join(baselines(glyphs)) {
            // Borders are in user space; they split horizontal text.
            for (line, trail) in split(cluster, if angle == 0 { &walls } else { &[] }) {
                let mut line = make_line(line, dir, invisible);
                line.trail = trail;
                line.font = main_font(content, &line);
                out.lines.push(line);
            }
        }
        let lines: Vec<usize> = (first..out.lines.len()).collect();
        // Rules are in user space; they apply to horizontal text.
        let rules: &[[f32; 3]] = if angle == 0 { &rules } else { &[] };
        let marks: &[[f32; 4]] = if angle == 0 { &marks } else { &[] };
        let walls: &[[f32; 3]] = if angle == 0 { &walls } else { &[] };
        let fields: &[FieldBox] = if angle == 0 { fields } else { &[] };
        out.paragraphs.extend(paragraphs(&out.lines, &lines, Borders { rules, walls, marks, fields }));
    }
    out.walls = walls;
    out
}

/// The font a line's visible glyphs are in: empty when no font has 90% of
/// them (a line with bold words in it).
fn main_font(content: &PageContent, line: &Line) -> String {
    let mut counts: std::collections::HashMap<String, usize> = Default::default();
    for g in &line.glyphs {
        let Some(Element::Text(run)) = content.elements.get(g.el) else { continue };
        if run.glyphs.get(g.g).is_none_or(|x| x.text.trim().is_empty()) {
            continue;
        }
        let f = &run.font;
        let name = if f.bold && !f.name.to_ascii_lowercase().contains("bold") {
            format!("{},Bold", f.name)
        } else {
            f.name.clone()
        };
        *counts.entry(name).or_default() += 1;
    }
    let total: usize = counts.values().sum();
    // Only a line set (almost) wholly in one font has one.
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        .filter(|(_, n)| *n as f32 >= 0.9 * total as f32)
        .map(|(n, _)| n)
        .unwrap_or_default()
}

/// Glyphs into baselines, with superscripts and subscripts joined to theirs.
/// Marks and letters' dots drawn on a baseline of their own (raised over
/// their letters, as Simplified Arabic draws shadda) join the line they sit over: the nearest
/// within about an em whose glyphs they overlap.
fn marks_join(mut clusters: Vec<Vec<G>>) -> Vec<Vec<G>> {
    // Marks, and parts of letters drawn apart (dots), with nothing else.
    let only_marks = |c: &[G]| c.iter().all(|g| g.part || !g.text.is_empty() && g.text.chars().all(is_mark));
    let base = |c: &[G]| median(&mut c.iter().map(|g| g.b).collect::<Vec<_>>());
    let span = |c: &[G]| {
        c.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), g| (lo.min(g.t), hi.max(g.t + g.adv.max(0.0))))
    };
    let mut k = 0;
    while k < clusters.len() {
        if !only_marks(&clusters[k]) {
            k += 1;
            continue;
        }
        let (b, (lo, hi)) = (base(&clusters[k]), span(&clusters[k]));
        let size = clusters[k].iter().map(|g| g.size).fold(0.0, f32::max).max(0.1);
        let target = (0..clusters.len())
            .filter(|&j| j != k && !only_marks(&clusters[j]))
            .filter(|&j| {
                let (l, h) = span(&clusters[j]);
                l <= hi && h >= lo && (base(&clusters[j]) - b).abs() <= 1.2 * size
            })
            .min_by(|&a, &c| (base(&clusters[a]) - b).abs().total_cmp(&(base(&clusters[c]) - b).abs()));
        match target {
            Some(j) => {
                let marks = clusters.remove(k);
                let j = if j > k { j - 1 } else { j };
                clusters[j].extend(marks);
                clusters[j].sort_by(|a, b| a.t.total_cmp(&b.t));
            }
            None => k += 1,
        }
    }
    clusters
}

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

/// A baseline's glyphs in order, split where a gap is too wide to be one
/// line; each line with the white space drawn after its last glyph.
fn split(mut c: Vec<G>, walls: &[[f32; 3]]) -> Vec<(Vec<G>, Vec<GlyphRef>)> {
    c.sort_by(|a, b| a.t.total_cmp(&b.t));
    let mut out: Vec<Vec<G>> = Vec::new();
    let mut end = f32::NEG_INFINITY;
    // Where the last glyph with ink ends: a border after it, before the
    // next glyph's ink, ends the line (a cell's side).
    let mut ink_end = f32::NEG_INFINITY;
    for g in c {
        let gap = g.t - end;
        let mid = (g.bbox[1] + g.bbox[3]) / 2.0;
        let walled = !blank(&g.text)
            && g.t - ink_end >= 1.0
            && walls.iter().any(|w| w[0] > ink_end - 0.5 && w[0] < g.t + 0.5 && mid > w[1] && mid < w[2]);
        match out.last_mut() {
            Some(line) if !walled && (gap <= SPLIT_GAP * g.size.max(line[0].size) || blank(&g.text)) => {
                end = end.max(g.t + g.adv);
                line.push(g);
            }
            _ => {
                end = g.t + g.adv;
                out.push(vec![g]);
            }
        }
        if let Some(g) = out.last().and_then(|l| l.last()).filter(|g| !blank(&g.text)) {
            ink_end = g.t + g.adv;
        }
    }
    // Spaces at the end are not part of the line, and spaces alone are no line.
    out.retain(|line| line.iter().any(|g| !blank(&g.text)));
    out.into_iter()
        .map(|mut line| {
            let mut trail = Vec::new();
            while line.len() > 1 && line.last().is_some_and(|g| blank(&g.text)) {
                // Only glyphs with no ink: one the map calls a space but
                // that draws something stays on the page.
                trail.extend(line.pop().filter(|g| !g.inked).map(|g| g.r));
            }
            trail.reverse();
            (line, trail)
        })
        .collect()
}

fn make_line(mut glyphs: Vec<G>, dir: [f32; 2], invisible: bool) -> Line {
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
    // Units for the reading order: letters (with their marks) and spaces,
    // left to right; each with the glyph's box for placing marks.
    // The third is the glyphs that made it (indexes into `glyphs`).
    let mut units: Vec<(String, [f32; 4], Vec<usize>)> = Vec::new();
    let mut marks: Vec<(String, [f32; 4], usize)> = Vec::new();
    // Each glyph's unit, and the glyphs that are part of another's text.
    let mut glyph_unit: Vec<Option<usize>> = vec![None; glyphs.len()];
    // Space units drawn as a glyph: the unit, and the glyph.
    let mut drawn: std::collections::HashMap<usize, usize> = Default::default();
    let mut parts: Vec<usize> = Vec::new();
    // Glyphs drawn again beside another (fake bold), and the glyph they repeat.
    let mut repeats: Vec<(usize, usize)> = Vec::new();
    let mut bbox = glyphs[0].bbox;
    let mut end = f32::NEG_INFINITY;
    let mut part_end = f32::NEG_INFINITY;
    let (mut rtl, mut ltr) = (0, 0);
    // Right-to-left lines: a drawn space sitting on a letter is the end of
    // a run drawn where the run starts (Word does this); it is not between
    // the letters it lands among once sorted. Spaces come back from gaps.
    let rtl_line = {
        let r = glyphs.iter().flat_map(|g| g.text.chars()).filter(|c| is_rtl(*c) && c.is_alphabetic()).count();
        let l = glyphs.iter().flat_map(|g| g.text.chars()).filter(|c| c.is_alphabetic() && !is_rtl(*c)).count();
        r > l
    };
    // Right to left, a letter begins at its right edge: order by that, so a
    // letter kerned under the next one (Simplified Arabic draws an alef
    // inside the reh before it) keeps its place.
    if rtl_line {
        glyphs.sort_by(|a, b| (a.t + a.adv).total_cmp(&(b.t + b.adv)));
    }
    let on_letter = |g: &G| {
        glyphs.iter().any(|o| {
            !blank(&o.text) && !o.text.is_empty() && g.t >= o.t - 0.05 * o.size && g.t < o.t + o.adv - 0.05 * o.size
        })
    };
    let mut prev_symbol = false;
    for (k, g) in glyphs.iter().enumerate() {
        union(&mut bbox, &g.bbox);
        // The same glyph drawn again just beside itself (fake bold, shadows)
        // is one character of text; the line keeps both glyphs.
        let repeat = (k.saturating_sub(3)..k).find(|&j| {
            let p = &glyphs[j];
            // The same glyph a hair away: two Arabic letters alike side by
            // side ("بب") are different glyphs, or a letter's width apart.
            !g.text.is_empty()
                && p.text == g.text
                && p.code == g.code
                && (p.t - g.t).abs() < 0.2 * g.size
                && (p.t - g.t).abs() < 0.5 * g.adv.max(p.adv).max(0.01 * g.size)
                && (p.b - g.b).abs() < 0.2 * g.size
        });
        if let Some(j) = repeat {
            repeats.push((k, j));
            end = end.max(g.t + g.adv);
            continue;
        }
        if g.part {
            // Not a letter for the gaps between words, but the line ends
            // where it does: a word whose text one glyph carries
            // (/ActualText) ends where its last glyph does.
            parts.push(k);
            part_end = part_end.max(g.t + g.adv);
            continue;
        }
        if rtl_line && blank(&g.text) && on_letter(g) {
            continue;
        }
        let gap = g.t - end;
        let space = blank(&g.text);
        let mark = !g.text.is_empty() && g.text.chars().all(is_mark);
        // Next to punctuation and symbols producers leave wider gaps
        // (Word before "٪" in Arabic text).
        let symbol = |t: &str| !t.is_empty() && !t.chars().any(char::is_alphanumeric);
        let least = if rtl_line && (symbol(&g.text) || prev_symbol) { 0.3 } else { SPACE_GAP };
        if !text.is_empty() && !space && !mark && !text.ends_with(' ') && gap > least * g.size {
            text.push(' ');
            units.push((" ".into(), g.bbox, Vec::new()));
        }
        if space {
            if !text.is_empty() && !text.ends_with(' ') {
                text.push(' ');
                drawn.insert(units.len(), k);
                units.push((" ".into(), g.bbox, Vec::new()));
            }
        } else if g.text.is_empty() {
            // Ink whose text is not known.
            text.push('\u{FFFD}');
            glyph_unit[k] = Some(units.len());
            units.push(("\u{FFFD}".into(), g.bbox, vec![k]));
        } else {
            text.push_str(&g.text);
            if mark {
                marks.push((g.text.clone(), g.bbox, k));
            } else {
                glyph_unit[k] = Some(units.len());
                units.push((letters(&g.text), g.bbox, vec![k]));
            }
        }
        // Some producers (Word, right to left) draw punctuation with almost no
        // advance; its ink is still there, so the gap after it is no space.
        let adv = if !space && !mark && g.adv < 0.05 * g.size { 0.3 * g.size } else { g.adv };
        end = end.max(g.t + adv);
        if !space && !mark {
            prev_symbol = symbol(&g.text);
        }
        for c in g.text.chars() {
            if is_rtl(c) {
                rtl += 1;
            } else if c.is_alphabetic() {
                ltr += 1;
            }
        }
    }
    // Each mark goes after the letter its middle is over (or the nearest).
    for (m, r, k) in marks {
        let mid = (r[0] + r[2]) / 2.0;
        let best = units
            .iter()
            .enumerate()
            .filter(|(_, (t, ..))| t.chars().any(char::is_alphabetic))
            .min_by(|(_, (_, a, _)), (_, (_, b, _))| {
                let d = |x: &[f32; 4]| (x[0] - mid).max(mid - x[2]).max(0.0);
                // Between two letters, the one to the right: a mark is put
                // where its letter starts, which is where the letter to its
                // left ends (Word), or just left of its letter (Chrome).
                d(a).total_cmp(&d(b)).then(b[0].total_cmp(&a[0]))
            })
            .map(|(k, _)| k);
        match best {
            Some(u) => {
                units[u].0.push_str(&m);
                units[u].2.push(k);
                glyph_unit[k] = Some(u);
            }
            None => {
                glyph_unit[k] = Some(units.len());
                units.push((m, r, vec![k]));
            }
        }
    }
    // A repeat belongs to the unit of the glyph it repeats (marks have theirs
    // only now); repeats of repeats come in order.
    for (k, j) in repeats {
        if let Some(u) = glyph_unit[j] {
            units[u].2.push(k);
            glyph_unit[k] = Some(u);
        }
    }
    // A glyph that is part of another's text goes with the nearest glyph
    // that has a unit.
    for k in parts {
        let mid = (glyphs[k].bbox[0] + glyphs[k].bbox[2]) / 2.0;
        let near = (0..glyphs.len()).filter(|&j| glyph_unit[j].is_some()).min_by(|&a, &b| {
            let d = |j: usize| (glyphs[j].bbox[0] - mid).max(mid - glyphs[j].bbox[2]).max(0.0);
            d(a).total_cmp(&d(b))
        });
        if let Some(u) = near.and_then(|j| glyph_unit[j]) {
            units[u].2.push(k);
            glyph_unit[k] = Some(u);
        }
    }
    let unit_text: Vec<String> = units.iter().map(|u| u.0.clone()).collect();
    let read = reading_units(&unit_text);
    let joined: String = read.iter().map(|(_, t)| t.as_str()).collect();
    let logical = joined.trim().to_string();
    // The units' byte ranges in `logical`: those the trim cut off are gone.
    let lead = joined.len() - joined.trim_start().len();
    let mut at = 0;
    let mut spans = Vec::with_capacity(read.len());
    for (u, t) in &read {
        let range = at..at + t.len();
        at = range.end;
        if range.start >= lead && range.end <= lead + logical.len() && !t.is_empty() {
            let mut g = units[*u].2.clone();
            g.sort_unstable();
            spans.push(Unit { range: range.start - lead..range.end - lead, glyphs: g, space: drawn.get(u).copied() });
        }
    }
    Line {
        units: spans,
        start: glyphs[0].t,
        end: end.max(part_end),
        logical,
        text: text.trim_end().to_string(),
        glyphs: glyphs.iter().map(|g| g.r).collect(),
        bbox,
        dir,
        baseline,
        size,
        invisible,
        rtl: rtl > ltr,
        font: String::new(),
        trail: Vec::new(),
    }
}

/// A line that starts with a list marker: a bullet, a dash, or a number or
/// letter followed by "." or ")".
fn starts_item(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(c) = chars.next() else { return false };
    // Footnotes: "†Work performed while ...".
    if matches!(c, '\u{2020}' | '\u{2021}' | '\u{00A7}') {
        return true;
    }
    // Numbered headings: "3.1. Residual Learning" (not "1.5 million").
    let mut groups = 0;
    let mut rest = text;
    while let Some(n) = rest.find(|c: char| !c.is_ascii_digit()).filter(|&n| (1..=2).contains(&n)) {
        if !rest[n..].starts_with('.') {
            break;
        }
        groups += 1;
        rest = &rest[n + 1..];
    }
    if groups >= 2 && rest.starts_with(' ') {
        return true;
    }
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

/// A right-to-left line seen from its start: mirrored, so that where it
/// starts (its right edge) is its `start`, and its text in reading order.
/// Grouping and alignment then read both directions alike.
pub(crate) fn from_start(l: &Line) -> Line {
    if !l.rtl {
        return l.clone();
    }
    Line { start: -l.end, end: -l.start, text: l.logical.clone(), ..l.clone() }
}

/// True if the text starts with a short label and a colon ("Browser:",
/// "Operating System:", "التاريخ :"): one to three words, each starting
/// with a capital or in a script without case, then something after.
fn starts_label(text: &str) -> bool {
    text.split_once(':').is_some_and(|(label, rest)| !rest.trim().is_empty() && is_label(label))
}

/// True if the line is only a label and a colon, with a blank after it to
/// fill in ("Observers:").
fn blank_label(text: &str) -> bool {
    text.trim_end().strip_suffix(':').is_some_and(|label| !label.contains(':') && is_label(label))
}

fn is_label(label: &str) -> bool {
    let words: Vec<&str> = label.split_whitespace().collect();
    (1..=3).contains(&words.len())
        && label.chars().count() <= 25
        && words.iter().all(|w| {
            w.chars().all(char::is_alphabetic)
                && w.chars().next().is_some_and(|c| c.is_uppercase() || (!c.is_lowercase() && c.is_alphabetic()))
        })
}

/// True if a small shape sits just before the line's start at text
/// height: a bullet drawn, not typed.
fn bulleted(l: &Line, marks: &[[f32; 4]]) -> bool {
    let em = l.size.max(1.0);
    marks.iter().any(|m| {
        let (w, h) = (m[2] - m[0], m[3] - m[1]);
        let mid = (m[1] + m[3]) / 2.0;
        let before = if l.rtl { m[0] - l.bbox[2] } else { l.bbox[0] - m[2] };
        w <= 0.8 * em
            && h <= 0.8 * em
            && before > 0.0
            && before < 2.0 * em
            && mid > l.baseline
            && mid < l.baseline + 0.8 * em
    })
}

/// Two fonts are styles of one typeface: "Arial-BoldMT" and "ArialMT",
/// "ABCDEF+Times-Italic" and "Times-Roman".
fn same_family(a: &str, b: &str) -> bool {
    let family = |f: &str| {
        let f = f.split_once('+').filter(|(tag, _)| tag.len() == 6).map_or(f, |(_, rest)| rest);
        f.split(['-', ',']).next().unwrap_or(f).to_string()
    };
    let (a, b) = (family(a), family(b));
    !a.is_empty() && !b.is_empty() && (a.starts_with(&b) || b.starts_with(&a))
}

/// Check boxes before a line by at most this (in em) make it an option.
const TICK_GAP: f32 = 2.0;
/// A line's caption field has its top at most this far (in em) below it.
const CAPTION_GAP: f32 = 1.5;
/// A label that wraps lies over its field's width widened by this (in em).
const CAPTION_WIDEN: f32 = 0.5;

/// How far two spans overlap (negative when apart).
fn span_overlap(a0: f32, a1: f32, b0: f32, b1: f32) -> f32 {
    a1.min(b1) - a0.max(b0)
}

/// True if a form's check box sits just before the line's start (after its
/// end for right to left), or inside it, at text height: an option to
/// tick, or a question answered by ticking ("... bonds? [ ] Yes").
fn ticked(l: &Line, fields: &[FieldBox]) -> bool {
    let em = l.size.max(1.0);
    let b = l.bbox;
    fields.iter().filter(|f| f.check).any(|f| {
        let r = f.rect;
        let before = if l.rtl { r[0] - b[2] } else { b[0] - r[2] };
        let inside = r[0] >= b[0] && r[2] <= b[2];
        span_overlap(r[1], r[3], b[1], b[3]) >= 0.5 * (b[3] - b[1])
            && (inside || (-0.2 * em..=TICK_GAP * em).contains(&before))
    })
}

/// The field a line names: the nearest text field below it (its top
/// within `CAPTION_GAP` em of the line's bottom), under the line, with no
/// other line between them.
fn caption(lines: &[Line], ids: &[usize], i: usize, fields: &[FieldBox]) -> Option<usize> {
    let l = &lines[i];
    let em = l.size.max(1.0);
    let b = l.bbox;
    fields
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.check)
        .filter_map(|(k, f)| {
            let r = f.rect;
            let d = b[1] - r[3];
            let between = ids.iter().any(|&j| {
                let m = &lines[j];
                j != i
                    && m.baseline < l.baseline
                    && m.bbox[3] > r[3]
                    && span_overlap(m.bbox[0], m.bbox[2], r[0], r[2]) > 0.0
                    && span_overlap(m.bbox[0], m.bbox[2], b[0], b[2]) > 0.0
            });
            ((-0.25 * em..=CAPTION_GAP * em).contains(&d) && span_overlap(r[0], r[2], b[0], b[2]) > 0.0 && !between)
                .then_some((k, d))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(k, _)| k)
}

/// A text field lies in the space between two lines, under both.
fn field_between(upper: &Line, lower: &Line, fields: &[FieldBox]) -> bool {
    fields.iter().filter(|f| !f.check).any(|f| {
        let r = f.rect;
        let mid = (r[1] + r[3]) / 2.0;
        mid < upper.bbox[1]
            && mid > lower.bbox[3]
            && span_overlap(r[0], r[2], upper.bbox[0], upper.bbox[2]) > 0.0
            && span_overlap(r[0], r[2], lower.bbox[0], lower.bbox[2]) > 0.0
    })
}

/// A text field lies over the line, as over a blank to fill in ("Social
/// Security Number? ____"): the line ends its block.
fn filled_in(l: &Line, fields: &[FieldBox]) -> bool {
    let b = l.bbox;
    fields.iter().filter(|f| !f.check).any(|f| {
        let r = f.rect;
        span_overlap(r[1], r[3], b[1], b[3]) >= 0.5 * (b[3] - b[1]) && span_overlap(r[0], r[2], b[0], b[2]) > 0.0
    })
}

/// The line goes on from the one above rather than starting anew: its
/// first letter is not a capital ("(see instructions)").
fn goes_on(text: &str) -> bool {
    text.chars().find(|c| c.is_alphabetic()).is_none_or(|c| !c.is_uppercase())
}

/// What the page draws that tells blocks apart: horizontal rules
/// [x0, x1, y], vertical borders [x, y0, y1], drawn bullets and the form's
/// field boxes.
struct Borders<'a> {
    rules: &'a [[f32; 3]],
    walls: &'a [[f32; 3]],
    marks: &'a [[f32; 4]],
    fields: &'a [FieldBox],
}

/// How wide a centred line around `centre` could be on the page: as far
/// as the nearest text or border beside the lines between `top` and
/// `bottom` (baselines), or the page's text, on the nearer side.
fn room(lines: &[Line], ids: &[usize], skip: &[usize], walls: &[[f32; 3]], centre: f32, top: f32, bottom: f32) -> f32 {
    let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
    for &j in ids {
        left = left.min(lines[j].start);
        right = right.max(lines[j].end);
    }
    for &j in ids {
        let m = &lines[j];
        if skip.contains(&j) || m.baseline < bottom - 0.5 * m.size || m.baseline > top + 0.5 * m.size {
            continue;
        }
        if m.end <= centre {
            left = left.max(m.end);
        } else if m.start >= centre {
            right = right.min(m.start);
        }
    }
    for w in walls {
        if w[1] < top && w[2] > bottom {
            if w[0] <= centre {
                left = left.max(w[0]);
            } else {
                right = right.min(w[0]);
            }
        }
    }
    2.0 * (centre - left).min(right - centre)
}

fn paragraphs(lines: &[Line], ids: &[usize], borders: Borders) -> Vec<Paragraph> {
    let Borders { rules, walls, marks, fields } = borders;
    let original = lines;
    let mirrored: Vec<Line> = lines.iter().map(from_start).collect();
    let lines = &mirrored[..];
    // Top to bottom (baselines decrease down the page), then along the line.
    let mut order: Vec<usize> = ids.to_vec();
    order.sort_by(|&a, &b| {
        lines[b].baseline.total_cmp(&lines[a].baseline).then(lines[a].start.total_cmp(&lines[b].start))
    });
    // Table cells: short lines with another line beside them on their
    // baseline, filling little of the way to it (prose in narrow columns
    // fills its column). Measured on the page, so either direction
    // compares. Cells are not joined down a column.
    let mut on_page = vec![false; lines.len()];
    for &i in ids {
        on_page[i] = true;
    }
    let cell: Vec<bool> = (0..lines.len())
        .map(|i| {
            let (l, b) = (&lines[i], original[i].bbox);
            on_page[i]
                && l.end - l.start < CELL_WIDTH * l.size
                && ids.iter().any(|&j| {
                    let (m, c) = (&lines[j], original[j].bbox);
                    let gap = (c[0] - b[2]).max(b[0] - c[2]);
                    let pitch = (c[0] - b[0]).abs().max((c[2] - b[2]).abs());
                    j != i
                        && (m.size - l.size).abs() <= 0.1 * l.size.max(m.size)
                        && (m.baseline - l.baseline).abs() <= SAME_BASELINE * l.size.max(m.size)
                        && gap >= 0.0
                        && gap < CELL_GAP * l.size
                        && b[2] - b[0] < CELL_FILL * pitch
                })
        })
        .collect();
    // Fields: labelled lines with another labelled line next to them,
    // starting where they start or centred where they are.
    let labelled: Vec<bool> =
        (0..lines.len()).map(|i| on_page[i] && (starts_label(&lines[i].text) || blank_label(&lines[i].text))).collect();
    let field: Vec<bool> = (0..lines.len())
        .map(|i| {
            let l = &lines[i];
            labelled[i]
                && ids.iter().any(|&j| {
                    let m = &lines[j];
                    j != i
                        && labelled[j]
                        && ((m.start - l.start).abs() < 0.5 * l.size
                            || ((m.start + m.end) - (l.start + l.end)).abs() / 2.0 < 0.5 * l.size)
                        && (m.baseline - l.baseline).abs() <= 2.5 * l.size.max(m.size)
                })
        })
        .collect();
    // The form's fields: options with a check box, the field each line
    // names, and lines with a field over them.
    let ticks: Vec<bool> = (0..lines.len()).map(|i| on_page[i] && ticked(&original[i], fields)).collect();
    let captions: Vec<Option<usize>> =
        (0..lines.len()).map(|i| if on_page[i] { caption(original, ids, i, fields) } else { None }).collect();
    let filled: Vec<bool> = (0..lines.len()).map(|i| on_page[i] && filled_in(&original[i], fields)).collect();
    // Each paragraph's lines, and where joining a line was unsure.
    let mut paras: Vec<(Vec<usize>, Vec<usize>)> = Vec::new();
    for &i in &order {
        let l = &lines[i];
        let mut best: Option<(usize, f32, bool)> = None;
        let item = starts_item(&l.text) || bulleted(&original[i], marks) || field[i] || ticks[i];
        // A dash may go on with the sentence above rather than start an item.
        let dash = item && l.text.starts_with(['\u{2014}', '\u{2013}']);
        if !item || dash {
            for (p, (para, _)) in paras.iter().enumerate() {
                let last = &lines[*para.last().unwrap()];
                if item && (ends_sentence(&last.text) || starts_item(&last.text)) {
                    continue;
                }
                let em = l.size.max(last.size);
                let gap = last.baseline - l.baseline;
                if gap <= 0.1 * em || gap > MAX_LEADING * em {
                    continue;
                }
                if (l.size - last.size).abs() > 0.10 * em {
                    continue;
                }
                // A whole line in another font below a shorter line on its own:
                // a heading in the body's size. Or centred under it in
                // another typeface (not the bold of the same one): an
                // author's affiliation and e-mail.
                let centred_under = ((l.start + l.end) - (last.start + last.end)).abs() / 2.0 < 1.0 * em
                    && (l.start - last.start).abs() > 0.5 * em
                    && (l.end - last.end).abs() > 0.5 * em
                    && !same_family(&l.font, &last.font);
                if para.len() == 1
                    && (last.end - last.start < l.end - l.start - 2.0 * em || centred_under)
                    && !l.font.is_empty()
                    && !last.font.is_empty()
                    && l.font != last.font
                    && l.text.chars().count() > 3
                    && last.text.chars().count() > 3
                {
                    continue;
                }
                // A cell's lines go on with a small letter ("First date of"
                // then "employment"); a line below that does not is the next row.
                if cell[i] && cell[*para.last().unwrap()] && !l.text.starts_with(char::is_lowercase) {
                    continue;
                }
                let above = *para.last().unwrap();
                if ruled_between(&original[above], &original[i], rules) {
                    continue;
                }
                // A field between the lines, or over the line above, parts them.
                if field_between(&original[above], &original[i], fields) || filled[above] {
                    continue;
                }
                // A line naming a field does not join a line above that names
                // another (a heading over a caption), unless it goes on from
                // it over the field: a label that wraps. Such a label is one
                // block however its lines line up.
                let wraps = match captions[i] {
                    Some(k) if captions[above] != Some(k) => {
                        let r = fields[k].rect;
                        let (b, a) = (original[i].bbox, original[above].bbox);
                        let w = CAPTION_WIDEN * em;
                        if !goes_on(&l.text) || span_overlap(a[0], a[2], r[0] - w, r[2] + w) <= 0.0 {
                            continue;
                        }
                        let start = if original[i].rtl { b[2] } else { b[0] };
                        start >= a[0] - w && start <= a[2] + w
                    }
                    _ => false,
                };
                // A list item's lines start at or after its marker.
                let first = &lines[para[0]];
                if starts_item(&first.text) && l.start < first.start - 0.5 * em {
                    continue;
                }
                // Steady spacing.
                let mut unsure = para.len() == 1 && gap > 1.4 * em;
                if para.len() >= 2 {
                    let prev = &lines[para[para.len() - 2]];
                    let spacing = prev.baseline - last.baseline;
                    if (gap - spacing).abs() > 0.15 * em.max(spacing) || gap > 1.5 * spacing {
                        continue;
                    }
                    unsure |= (gap - spacing).abs() > 0.08 * em;
                }
                // Lines line up as paragraphs do: same start (a first line may
                // be indented), same centre, or same end; and overlap.
                let overlap = l.end.min(last.end) - l.start.max(last.start);
                let indented_first = para.len() == 1 && last.start > l.start && last.start - l.start < 5.0 * em;
                let starts = (l.start - last.start).abs() < 1.0 * em;
                let centres = ((l.start + l.end) - (last.start + last.end)).abs() / 2.0 < 1.0 * em;
                let ends = (l.end - last.end).abs() < 0.5 * em;
                // A hanging indent: the second line starts under the first
                // line's second word, after a short label or bullet ("6a", "o").
                let hanging = para.len() == 1 && l.start > last.start + 0.2 * em && {
                    let label = last.text.split_whitespace().next().map_or(0, |w| w.chars().count());
                    let per_char = (last.end - last.start) / last.text.chars().count().max(1) as f32;
                    label > 0 && label <= 3 && (l.start - last.start - per_char * (label as f32 + 1.0)).abs() < 1.0 * em
                };
                if overlap <= 0.0 || !(starts || indented_first || centres || ends || hanging || wraps) {
                    continue;
                }
                unsure |= !(starts || indented_first || hanging);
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
                // Centred lines: the line above was ended on purpose when
                // this line's first word would have fitted beside it with
                // room to spare (a report's header, one line a statement).
                // A line of punctuation alone ("?") is no statement.
                if centred && l.text.chars().any(char::is_alphanumeric) {
                    let width = |k: usize| lines[k].end - lines[k].start;
                    let per_char = width(i) / l.text.chars().count().max(1) as f32;
                    let word = l.text.split_whitespace().next().map_or(0, |w| w.chars().count());
                    let above = *para.last().unwrap();
                    let centre = (original[above].start + original[above].end) / 2.0;
                    let mut skip = para.clone();
                    skip.push(i);
                    let (top, bottom) = (original[para[0]].baseline, l.baseline);
                    let space = room(original, ids, &skip, walls, centre, top, bottom)
                        .max(para.iter().map(|&k| width(k)).fold(width(i), f32::max));
                    if word > 0 && space - width(above) > per_char * (word as f32 + 1.0) + 2.0 * em {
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
                if best.is_none_or(|(_, g, _)| gap < g) {
                    best = Some((p, gap, unsure));
                }
            }
        }
        match best {
            Some((p, _, unsure)) => {
                let (para, doubts) = &mut paras[p];
                if unsure {
                    doubts.push(para.len());
                }
                para.push(i);
            }
            None => paras.push((vec![i], Vec::new())),
        }
    }
    // A first line far in from lines that all start together is not their
    // first line (a right-aligned date above a paragraph, say).
    let mut split = Vec::with_capacity(paras.len());
    for (p, doubts) in paras {
        if p.len() >= 3 {
            let em = lines[p[1]].size;
            let body = &p[1..];
            let lo = body.iter().map(|&i| lines[i].start).fold(f32::INFINITY, f32::min);
            let hi = body.iter().map(|&i| lines[i].start).fold(f32::NEG_INFINITY, f32::max);
            if hi - lo < 0.3 * em && lines[p[0]].start - lo > 5.0 * em {
                split.push((vec![p[0]], Vec::new()));
                split.push((body.to_vec(), doubts.iter().filter(|&&k| k > 1).map(|k| k - 1).collect()));
                continue;
            }
        }
        split.push((p, doubts));
    }
    split.into_iter().map(|(p, doubts)| Paragraph { unsure: doubts, ..paragraph(original, p) }).collect()
}

pub(crate) fn paragraph(lines: &[Line], ids: Vec<usize>) -> Paragraph {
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
    Paragraph { lines: ids, bbox, align, spacing, unsure: Vec::new() }
}

fn alignment(lines: &[&Line]) -> Align {
    if lines.len() < 2 {
        return if lines.first().is_some_and(|l| l.rtl) { Align::Right } else { Align::Left };
    }
    // Right to left: read from the lines' start, then left and right swap back.
    if lines.iter().filter(|l| l.rtl).count() * 2 > lines.len() {
        let mirrored: Vec<Line> = lines.iter().map(|l| from_start(l)).collect();
        let refs: Vec<&Line> = mirrored.iter().collect();
        return match alignment_ltr(&refs) {
            Align::Left => Align::Right,
            Align::Right => Align::Left,
            a => a,
        };
    }
    alignment_ltr(lines)
}

fn alignment_ltr(lines: &[&Line]) -> Align {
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
    // Two lines flush on both sides are justified too (a full last line
    // cannot be told from a short one: they read as the paragraph's start).
    if starts && (ends && !ends_all || ends_all && lines.len() > 2) || starts_all && ends_all && lines.len() == 2 {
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
    use crate::content::tests::{HELV, pdf_with, pdf_with_fonts};
    use crate::pdf::PdfFile;

    fn lay(src: &[u8]) -> Layout {
        lay_with(src, &[])
    }

    /// As `lay`, with the form's field boxes.
    fn lay_with(src: &[u8], fields: &[FieldBox]) -> Layout {
        let f = PdfFile::open(pdf_with(src, HELV)).unwrap();
        layout_with(&page_content(&f, 0).unwrap(), fields)
    }

    fn text_field(rect: [f32; 4]) -> FieldBox {
        FieldBox { rect, check: false }
    }

    fn check_box(rect: [f32; 4]) -> FieldBox {
        FieldBox { rect, check: true }
    }

    #[test]
    fn check_box_options_are_blocks_of_their_own() {
        // Stacked options as a tax form has them, each after its box.
        let src = b"BT /F1 10 Tf 84 700 Td (Corporation \\(enter form number\\)) Tj ET \
                    BT /F1 10 Tf 84 688 Td (Personal service corporation) Tj ET";
        assert_eq!(lay(src).paragraphs.len(), 1, "without the fields");
        let boxes = [check_box([72.0, 699.0, 80.0, 707.0]), check_box([72.0, 687.0, 80.0, 695.0])];
        let l = lay_with(src, &boxes);
        assert_eq!(l.paragraphs.len(), 2, "{:?}", firsts(&l));
    }

    #[test]
    fn a_field_between_two_lines_parts_them() {
        // Lines 24 pt apart at 14 pt (within the body's leading), with a
        // text field in the space between them.
        let src = b"BT /F1 14 Tf 72 696 Td (Name of the business owner) Tj ET \
                    BT /F1 14 Tf 72 672 Td (Address of the business here) Tj ET";
        assert_eq!(lay(src).paragraphs.len(), 1, "without the fields");
        let l = lay_with(src, &[text_field([70.0, 680.0, 300.0, 692.0])]);
        assert_eq!(l.paragraphs.len(), 2, "{:?}", firsts(&l));
    }

    #[test]
    fn a_caption_above_a_field_stands_apart_from_the_heading_above() {
        let src = b"BT /F1 10 Tf 72 700 Td (Present Physical Address) Tj ET \
                    BT /F1 10 Tf 72 688 Td (Street Number and Name) Tj ET";
        assert_eq!(lay(src).paragraphs.len(), 1, "without the fields");
        let l = lay_with(src, &[text_field([72.0, 670.0, 300.0, 684.0])]);
        assert_eq!(l.paragraphs.len(), 2, "{:?}", firsts(&l));
    }

    #[test]
    fn a_label_that_wraps_above_one_field_stays_one_block() {
        let src = b"BT /F1 10 Tf 72 700 Td (Name of applicant \\(legal name\\)) Tj ET \
                    BT /F1 10 Tf 72 690 Td (\\(see instructions\\)) Tj ET";
        let l = lay_with(src, &[text_field([72.0, 670.0, 400.0, 686.0])]);
        assert_eq!(l.paragraphs.len(), 1, "{:?}", firsts(&l));
    }

    /// As `lay`, with Helvetica Bold as F2.
    fn lay2(src: &[u8]) -> Layout {
        let bold = HELV.replace("/Helvetica ", "/Helvetica-Bold ");
        let f = PdfFile::open(pdf_with_fonts(src, &[HELV, &bold])).unwrap();
        layout(&page_content(&f, 0).unwrap())
    }

    fn firsts(l: &Layout) -> Vec<&str> {
        l.paragraphs.iter().map(|p| l.lines[p.lines[0]].text.as_str()).collect()
    }

    #[test]
    fn a_heading_in_the_body_size_and_another_font_stands_apart() {
        let l = lay2(
            b"BT /F2 10 Tf 72 700 Td (Results) Tj ET \
            BT /F1 10 Tf 12 TL 72 688 Td (The body text starts here and) Tj T* (goes on for a second line.) Tj ET",
        );
        assert_eq!(l.lines[0].font, "Helvetica-Bold");
        assert_eq!(l.paragraphs.len(), 2, "{:?}", firsts(&l));
    }

    #[test]
    fn a_centred_line_in_another_font_stands_apart() {
        // An author's affiliation and e-mail on a paper's title page
        // (geometry from a real paper): centred one under the other, the
        // e-mail in a typewriter face and a little wider. Two blocks.
        // F1 Helvetica, F2 Helvetica-Bold, F3 Courier.
        let bold = HELV.replace("/Helvetica ", "/Helvetica-Bold ");
        let cour = "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>";
        let lay3 = |src: &[u8]| {
            let f = PdfFile::open(pdf_with_fonts(src, &[HELV, &bold, cour])).unwrap();
            layout(&page_content(&f, 0).unwrap())
        };
        let width = |f: &str, s: &str| {
            let l = lay3(format!("BT /{f} 10 Tf 100 700 Td ({s}) Tj ET").as_bytes()).lines[0].clone();
            l.end - l.start
        };
        let line =
            |f: &str, s: &str, y: f32| format!("BT /{f} 10 Tf {} {y} Td ({s}) Tj ET ", 168.7 - width(f, s) / 2.0);
        let src = line("F1", "Google Research", 488.4) + &line("F3", "llion@google.com", 477.5);
        let l = lay3(src.as_bytes());
        assert_eq!(l.lines[1].font, "Courier");
        assert_eq!(l.paragraphs.len(), 2, "{:?}", firsts(&l));
        // Centred lines in one font stay one block.
        let src = line("F1", "Google Research", 488.4) + &line("F1", "Mountain View, CA", 477.5);
        assert_eq!(lay3(src.as_bytes()).paragraphs.len(), 1);
        // So does a bold heading over a note in the same face (a table's
        // header cell: "ISSUE DATE" over "(Exact date or a").
        let src = line("F2", "ISSUE DATE", 488.4) + &line("F1", "(Exact date or a", 477.5);
        assert_eq!(lay3(src.as_bytes()).paragraphs.len(), 1);
    }

    #[test]
    fn a_small_size_change_ends_a_paragraph() {
        let l = lay(b"BT /F1 10 Tf 72 700 Td (A line set at ten points here) Tj ET \
            BT /F1 11.5 Tf 72 688 Td (and one at eleven and a half) Tj ET");
        assert_eq!(l.paragraphs.len(), 2, "{:?}", firsts(&l));
    }

    #[test]
    fn loose_first_joins_are_marked_unsure() {
        let l = lay(b"BT /F1 10 Tf 15 TL 72 700 Td (One line of the paragraph here) Tj T* (One line of the paragraph here) Tj ET");
        assert_eq!(l.paragraphs.len(), 1, "{:?}", firsts(&l));
        assert_eq!(l.paragraphs[0].unsure, vec![1]);
        let tight = lay(b"BT /F1 10 Tf 12 TL 72 700 Td (One line of the paragraph here) Tj T* (One line of the paragraph here) Tj ET");
        assert!(tight.paragraphs[0].unsure.is_empty());
    }

    #[test]
    fn table_cells_stay_apart() {
        let l = lay(b"BT /F1 10 Tf 72 700 Td (Region) Tj 128 0 Td (Q1) Tj ET \
            BT /F1 10 Tf 72 688 Td (North) Tj 128 0 Td (1,200) Tj ET");
        assert_eq!(l.lines.len(), 4);
        assert_eq!(l.paragraphs.len(), 4, "{:?}", firsts(&l));
    }

    #[test]
    fn rows_drawn_as_boxes_stay_apart() {
        // A seating list as a report generator draws it (geometry from a
        // real file): every cell outlined on its own (re S) and shaded
        // (re f), rows 14.2 pt apart, a name cell and a code cell side by
        // side with the text 4 pt inside each border.
        let mut src = String::new();
        let names = ["Ahmed Mohamed Fathy Abou", "Ahmed Mohamed Soliman Ali", "Ahmed Mohamed Abdel Moaty"];
        for (k, name) in names.iter().enumerate() {
            let base = 621.0 - 14.2 * k as f32;
            let (y, h) = (base - 3.7, 14.2);
            for (x, w) in [(100.0, 155.0), (255.0, 50.0)] {
                src += &format!("1 1 1 rg {x} {y} {w} {h} re f 0 0 0 RG {x} {y} {w} {h} re S ");
            }
            src += &format!("BT /F1 10 Tf 104 {base} Td ({name}) Tj 155 0 Td (2025021{k}) Tj ET ");
        }
        let l = lay(src.as_bytes());
        assert_eq!(
            l.lines.len(),
            6,
            "names and codes are separate lines: {:?}",
            l.lines.iter().map(|l| &l.text).collect::<Vec<_>>()
        );
        assert_eq!(l.paragraphs.len(), 6, "{:?}", firsts(&l));
        // A box around a whole paragraph does not cut it.
        let l = lay(b"70 670 230 44 re S BT /F1 10 Tf 12 TL 76 700 Td (A paragraph inside a box that) Tj T* (goes on to a second line here) Tj T* (and ends on its third line.) Tj ET");
        assert_eq!(l.paragraphs.len(), 1, "{:?}", firsts(&l));
    }

    #[test]
    fn a_cell_border_between_words_ends_the_line() {
        // Name, code and row number in three outlined cells with the text
        // 2 to 3 pt from each border, as in a real seating list: three
        // lines a row, not one. Where the name ends is measured first.
        let end = |s: &str| lay(format!("BT /F1 10 Tf 104 621 Td ({s}) Tj ET").as_bytes()).lines[0].end;
        let mut src = String::new();
        for (k, (name, code)) in
            [("Ahmed Mohamed Salem", "20250214"), ("Ahmed Mohsen Ezzat", "20250237")].iter().enumerate()
        {
            let base = 621.0 - 14.2 * k as f32;
            let border = end(name) + 2.0;
            let num = border + 3.0 + (end(code) - 104.0) + 2.0;
            for (x0, x1) in [(100.0, border), (border, num), (num, num + 12.0)] {
                src += &format!("{x0} {} {} 14.2 re S ", base - 3.7, x1 - x0);
            }
            src += &format!(
                "BT /F1 10 Tf 104 {base} Td ({name}) Tj ET BT /F1 10 Tf {} {base} Td ({code}) Tj ET BT /F1 10 Tf {} {base} Td ({}) Tj ET ",
                border + 3.0,
                num + 3.0,
                k + 1
            );
        }
        let l = lay(src.as_bytes());
        let texts: Vec<&str> = l.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts.len(), 6, "{texts:?}");
        assert_eq!(l.paragraphs.len(), 6, "{:?}", firsts(&l));
    }

    #[test]
    fn a_box_behind_one_word_does_not_cut_the_line() {
        // A worksheet shades the word it is about: a box filled and
        // outlined 2 pt around one word in the middle of a sentence
        // (geometry from a real Arabic grammar page). The line stays one.
        let end = |s: &str| lay(format!("BT /F1 18 Tf 100 455 Td ({s}) Tj ET").as_bytes()).lines[0].end;
        let (a, b) = (end("Stays"), end("Stays the"));
        let (x0, x1) = (a + 2.0, b + 2.0);
        let src = format!(
            "0.9 0.9 1 rg {x0} 448 {w} 21.5 re f 0 0 1 RG {x0} 448 {w} 21.5 re S \
             BT /F1 18 Tf 100 455 Td (Stays the nation, dearest of all) Tj ET",
            w = x1 - x0
        );
        let l = lay(src.as_bytes());
        let texts: Vec<&str> = l.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["Stays the nation, dearest of all"]);
    }

    #[test]
    fn shapes_touching_only_below_the_text_do_not_cut_it() {
        // A figure (from a real paper): the label "weight layer", a curved
        // arrow whose box begins between its two words, and a small circle
        // touching that box far below the label. They share an edge only
        // down there, so the label is one line.
        // "weight" ends at 157.5 and "layer" starts at 159.1, as there.
        let w = lay(b"BT /F1 7.3 Tf 100 690.7 Td (weight) Tj ET").lines[0].end - 100.0;
        let src = format!(
            "129 686.7 53.1 12.3 re S 159.57 649.9 m 204.3 680 l 159.57 707.1 l S 151.4 645.8 8.17 8.2 re S \
             BT /F1 7.3 Tf {} 690.7 Td (weight) Tj ET BT /F1 7.3 Tf 159.1 690.7 Td (layer) Tj ET",
            157.5 - w
        );
        let l = lay(src.as_bytes());
        let texts: Vec<&str> = l.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["weight layer"]);
    }

    #[test]
    fn checkboxes_are_not_cell_borders() {
        // A question with Yes and No boxes under a heading (geometry from
        // a real form): the boxes change nothing about the grouping.
        let text = "BT /F1 10 Tf 36 113.8 Td (4. MINORS - Provide details regarding any registrants who are currently minors.) Tj ET \
                    BT /F1 10 Tf 36 96.4 Td (Is there a minor named on the bonds? Yes) Tj ET \
                    BT /F1 10 Tf 288 96.4 Td (No) Tj ET BT /F1 10 Tf 36 79.1 Td (What is the minor's:) Tj ET";
        let group = |s: &str| {
            let l = lay(s.as_bytes());
            l.paragraphs
                .iter()
                .map(|p| p.lines.iter().map(|&i| l.lines[i].text.clone()).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        };
        let boxes = "216 93.8 14.9 14.2 re S 262.4 93 14.9 14.3 re S ";
        assert_eq!(group(&format!("{boxes}{text}")), group(text));
    }

    #[test]
    fn shading_behind_each_line_does_not_cut_the_paragraph() {
        // Word fills a box behind every line of a shaded table cell, the
        // boxes edge to edge with no outline (geometry from a real form):
        // the header "ISSUE DATE / (Exact date or a / range of dates)" is
        // still one paragraph.
        let text = "BT /F1 8 Tf 43.6 573.6 Td (ISSUE DATE) Tj ET BT /F1 8 Tf 39.2 563.4 Td (\\(Exact date or a) Tj ET \
                    BT /F1 8 Tf 40.7 553.4 Td (range of dates\\)) Tj ET";
        assert_eq!(lay(text.as_bytes()).paragraphs.len(), 1, "without the shading");
        let src = format!("1 1 1 rg 37 571.4 61.2 11.1 re f 37 561.5 61.2 9.9 re f 37 551.4 61.2 10.1 re f {text}");
        let l = lay(src.as_bytes());
        assert_eq!(l.paragraphs.len(), 1, "{:?}", firsts(&l));
    }

    #[test]
    fn bullets_drawn_as_shapes_start_items() {
        // Slides (Beamer) draw bullets as small shapes, not characters
        // (geometry from a real slide: 5 pt discs 5.5 pt left of the text).
        let disc = |y: f32| format!("q 1 0 0 1 25.7 {y} cm 0 0 5.1 5.1 re f Q ");
        let mut src = String::new();
        for y in [165.5, 149.0, 118.9] {
            src += &disc(y);
        }
        src += "BT /F1 10.9 Tf 36.3 165.3 Td (A linear data structure.) Tj ET \
                BT /F1 10.9 Tf 36.3 148.8 Td (Follows the LIFO principle:) Tj ET \
                BT /F1 10.9 Tf 36.3 135.2 Td (Last In, First Out.) Tj ET \
                BT /F1 10.9 Tf 36.3 118.7 Td (Insertion and deletion happen at one end) Tj ET \
                BT /F1 10.9 Tf 36.3 105.2 Td (only, called the top.) Tj ET";
        let l = lay(src.as_bytes());
        assert_eq!(
            firsts(&l),
            ["A linear data structure.", "Follows the LIFO principle:", "Insertion and deletion happen at one end"],
        );
    }

    #[test]
    fn a_run_of_labelled_lines_are_fields() {
        // From a real survey printout: "Label: value" lines one under the
        // other are separate fields; a value that wraps stays with its label.
        let l = lay(b"BT /F1 10 Tf 12 TL 72 700 Td (This question will not be displayed to the recipient.) Tj T* (Browser: Chrome) Tj T* (Version: 71.0.3578.98) Tj T* (Operating System: Macintosh) Tj T* (User Agent: Mozilla/5.0 \\(Macintosh; Intel Mac OS X 10_13_6\\)) Tj T* (AppleWebKit/537.36 \\(KHTML, like Gecko\\) Chrome/71.0) Tj ET");
        assert_eq!(
            firsts(&l),
            [
                "This question will not be displayed to the recipient.",
                "Browser: Chrome",
                "Version: 71.0.3578.98",
                "Operating System: Macintosh",
                "User Agent: Mozilla/5.0 (Macintosh; Intel Mac OS X 10_13_6)"
            ]
        );
        // One labelled line inside prose does not split it.
        let l = lay(b"BT /F1 10 Tf 12 TL 72 700 Td (The results of the study were mixed and the) Tj T* (Note: the second set of samples was smaller) Tj T* (than the first, so the numbers are not equal.) Tj ET");
        assert_eq!(l.paragraphs.len(), 1, "{:?}", firsts(&l));
    }

    #[test]
    fn a_stack_of_centred_lines_are_separate() {
        // A report's header (geometry from a real seating list): five
        // centred lines, each far shorter than the page, above a table
        // that spans it. Each line was ended on purpose.
        let width = |s: &str| {
            let l = lay(format!("BT /F1 10.1 Tf 100 700 Td ({s}) Tj ET").as_bytes()).lines[0].clone();
            l.end - l.start
        };
        let header = [
            "Seating plan for the first term exams 2026-2027",
            "Computing programme",
            "Course (Algorithms and Data Structures) (BCS214)",
            "Date: 10/11/2026 Time: from 12:00 to 13:00",
            "Room: number 1 Building B Place: B4-CLAB1",
        ];
        let mut src = String::new();
        for (k, s) in header.iter().enumerate() {
            src += &format!("BT /F1 10.1 Tf {} {} Td ({s}) Tj ET ", 297.7 - width(s) / 2.0, 785.1 - 11.5 * k as f32);
        }
        src += "BT /F1 10.1 Tf 36 691.9 Td (Signature) Tj ET BT /F1 10.1 Tf 530 691.9 Td (No.) Tj ET";
        let l = lay(src.as_bytes());
        assert_eq!(&firsts(&l)[..5], header, "{:?}", firsts(&l));
        // The same header as drawn there, its last three lines near one
        // width (scaled to the file's x ranges): the labelled lines are
        // fields, centred one under the other.
        let ranges = [(200.2, 392.9), (198.7, 397.0), (203.8, 391.8)];
        let mut src = String::new();
        for (k, (s, (x0, x1))) in header[2..].iter().zip(ranges).enumerate() {
            let tz = 100.0 * (x1 - x0) / width(s);
            src += &format!("BT /F1 10.1 Tf {tz} Tz {x0} {} Td ({s}) Tj ET ", 762.1 - 11.5 * k as f32);
        }
        src += "BT /F1 10.1 Tf 36 691.9 Td (Signature) Tj ET BT /F1 10.1 Tf 530 691.9 Td (No.) Tj ET";
        let l = lay(src.as_bytes());
        assert_eq!(&firsts(&l)[..3], &header[2..], "{:?}", firsts(&l));
        // A centred title that fills the page and wraps stays one.
        let title = ["A centred title long enough that it has to go on", "to a second line"];
        let mut src = String::new();
        for (k, s) in title.iter().enumerate() {
            src += &format!(
                "BT /F1 22 Tf {} {} Td ({s}) Tj ET ",
                297.7 - width(s) * 22.0 / 10.1 / 2.0,
                700.0 - 26.0 * k as f32
            );
        }
        src += "BT /F1 10.1 Tf 36 600 Td (Signature) Tj ET BT /F1 10.1 Tf 530 600 Td (No.) Tj ET";
        assert_eq!(lay(src.as_bytes()).paragraphs.len(), 3);
    }

    #[test]
    fn a_centred_mark_on_its_own_line_stays_with_the_title() {
        // A slide title (geometry from a real lecture): "What is Problem /
        // Solving" and a large "?" centred on a line of its own. A line of
        // punctuation alone is not a statement of its own.
        let l =
            lay(b"BT /F1 48 Tf 367.1 180.3 Td (What is Problem) Tj ET BT /F1 48 Tf 454.9 122.7 Td (Solving) Tj ET \
                      BT /F1 48 Tf 516 65.1 Td (?) Tj ET");
        assert_eq!(l.paragraphs.len(), 1, "{:?}", firsts(&l));
    }

    #[test]
    fn a_label_with_a_blank_after_it_is_a_field() {
        // A report's footer (geometry from a real seating list): a line of
        // totals with labels, and below it a label with a blank to fill in.
        let l = lay(b"BT /F1 10.1 Tf 14.9 TL 243 228.9 Td (Total: Present: 28 Absent: 2) Tj T* (Observers:) Tj ET");
        assert_eq!(firsts(&l), ["Total: Present: 28 Absent: 2", "Observers:"]);
    }

    #[test]
    fn narrow_prose_columns_keep_their_paragraphs() {
        // Two columns 140 pt wide with a 14 pt gutter, lines that fill
        // them and start with capitals: prose, not table cells.
        let l = lay(b"BT /F1 10 Tf 12 TL 72 700 Td (The town council met on the) Tj T* (Monday to hear the plans for) Tj T* (Library repairs and asked for) Tj T* (Mayor Jones to report back.) Tj ET \
            BT /F1 10 Tf 12 TL 226 700 Td (Residents filled the hall and) Tj T* (Several of them spoke about) Tj T* (Parking near the old school) Tj T* (Before the vote was taken.) Tj ET");
        assert_eq!(l.lines.len(), 8);
        assert_eq!(l.paragraphs.len(), 2, "{:?}", firsts(&l));
    }

    #[test]
    fn a_dash_inside_a_sentence_is_not_a_list_item() {
        // An em dash (WinAnsi 0227) going on with the sentence above.
        let l = lay(b"BT /F1 10 Tf 12 TL 72 700 Td (The field grew out of earlier strands) Tj T* (\\227 and acquired its present name.) Tj ET");
        assert_eq!(l.paragraphs.len(), 1, "{:?}", firsts(&l));
        // After a sentence that ends, a dash starts an item.
        let l =
            lay(b"BT /F1 10 Tf 12 TL 72 700 Td (The steps are these ones:) Tj T* (\\227 collect the data first) Tj ET");
        assert_eq!(l.paragraphs.len(), 2, "{:?}", firsts(&l));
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
        src.extend_from_slice(b" (left one of the column text) Tj T* (left two of the column text) Tj T* (left end of the column text) Tj ET");
        src.extend_from_slice(b" BT /F1 10 Tf 12 TL 300 700 Td (right one of the column text) Tj T* (right two of the column text) Tj T* (right end of the column text) Tj ET");
        let l = lay(&src);
        let texts: Vec<&str> = l.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(l.lines.len(), 6, "{texts:?}");
        assert_eq!(l.paragraphs.len(), 2);
        let first: Vec<&str> = l.paragraphs.iter().map(|p| l.lines[p.lines[0]].text.as_str()).collect();
        assert!(
            first.contains(&"left one of the column text") && first.contains(&"right one of the column text"),
            "{first:?}"
        );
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
    fn arabic_reading_order_and_letters() {
        // Presentation forms read as letters; lam-alef as two.
        assert_eq!(letters("\u{FEB3}\u{FEFC}\u{FEE1}"), "سلام");
        assert_eq!(letters("\u{FBFE}\u{FBAC}"), "يه", "initial and medial forms of yeh and heh");
        // Units in visual order (left to right) come back in reading order;
        // a number inside stays left to right, a mark stays on its letter.
        let units: Vec<String> =
            ["م", "ا", "ل", "س", " ", "12", " ", "ب\u{064E}"].iter().map(|s| s.to_string()).collect();
        assert_eq!(reading_order(&units), "بَ 12 سلام");
        assert_eq!(reading_order(&["ab".to_string(), " ".to_string(), "cd".to_string()]), "ab cd");
    }

    /// A unit's text and glyph count.
    fn unit_view(l: &Line) -> Vec<(&str, usize)> {
        l.units.iter().map(|u| (&l.logical[u.range.clone()], u.glyphs.len())).collect()
    }

    #[test]
    fn units_map_latin_glyphs_to_bytes() {
        let l = lay(b"BT /F1 10 Tf 72 700 Td (Hello world) Tj ET");
        let line = &l.lines[0];
        assert_eq!(line.logical, "Hello world");
        assert_eq!(line.units.len(), 11, "{:?}", unit_view(line));
        for (k, u) in line.units.iter().enumerate() {
            if k == 5 {
                assert_eq!(&line.logical[u.range.clone()], " ");
                assert!(u.glyphs.is_empty(), "the space has no glyph");
                assert_eq!(u.space.map(|j| line.glyphs[j].g), Some(5), "but it names the space drawn there");
            } else {
                assert_eq!(u.glyphs.len(), 1);
                assert_eq!(line.logical[u.range.clone()], line.logical[k..k + 1], "unit {k}");
                // The glyph is the line's, in the order drawn (the drawn space is glyph 5).
                assert_eq!(line.glyphs[u.glyphs[0]].g, k);
            }
        }
    }

    #[test]
    fn units_keep_marks_with_their_letter() {
        // Beh with a fatha over it, and an alef to its right. Each is drawn
        // as its own glyph; the alef is read first.
        let src = b"BT /F1 10 Tf 72 700 Td /Span <</ActualText <FEFF0628>>> BDC (m) Tj EMC ET \
            BT /F1 10 Tf 74 700 Td /Span <</ActualText <FEFF064E>>> BDC (i) Tj EMC ET \
            BT /F1 10 Tf 82 700 Td /Span <</ActualText <FEFF0627>>> BDC (l) Tj EMC ET";
        let l = lay(src);
        let line = &l.lines[0];
        assert_eq!(line.logical, "\u{627}\u{628}\u{64E}", "{:?}", unit_view(line));
        assert_eq!(line.units.len(), 2, "{:?}", unit_view(line));
        assert_eq!(line.units[0].range.start, 0, "logical order");
        assert_eq!(line.units[0].glyphs.len(), 1);
        assert_eq!(&line.logical[line.units[1].range.clone()], "\u{628}\u{64E}");
        assert_eq!(line.units[1].glyphs.len(), 2, "the letter and its mark");
    }

    #[test]
    fn a_repeated_mark_joins_its_letter() {
        // A fatha drawn twice at one place (fake bold) over beh.
        let src = b"BT /F1 10 Tf 72 700 Td /Span <</ActualText <FEFF0628>>> BDC (m) Tj EMC ET \
            BT /F1 10 Tf 74 700 Td /Span <</ActualText <FEFF064E>>> BDC (i) Tj EMC ET \
            BT /F1 10 Tf 74 700 Td /Span <</ActualText <FEFF064E>>> BDC (i) Tj EMC ET";
        let l = lay(src);
        let line = &l.lines[0];
        assert_eq!(unit_view(line), vec![("\u{628}\u{64E}", 3)], "{:?}", line.logical);
    }

    #[test]
    fn a_part_glyph_joins_the_nearest_unit() {
        // The ActualText goes to the wider glyph; the narrow one before it is
        // a part. A letter further right is not nearer.
        let src = b"BT /F1 10 Tf 72 700 Td /Span <</ActualText <FEFF0628>>> BDC (i) Tj (m) Tj EMC ET \
            BT /F1 10 Tf 90 700 Td (x) Tj ET";
        let l = lay(src);
        let line = &l.lines[0];
        assert_eq!(line.logical, "\u{628} x", "{:?}", unit_view(line));
        assert_eq!(line.units[0].glyphs.len(), 2, "the part and the letter");
        assert_eq!(line.units.last().unwrap().glyphs.len(), 1);
    }

    #[test]
    fn a_line_ends_with_the_parts_of_a_spanned_word() {
        // One /ActualText for a whole word: its text goes to one glyph, the
        // others are parts, and the line still runs to the last of them.
        let src = b"BT /F1 10 Tf 72 700 Td /Span <</ActualText <FEFF0628062A06440627>>> BDC (mmii) Tj EMC ET";
        let l = lay(src);
        let line = &l.lines[0];
        let ink = line.bbox[2] - line.bbox[0];
        assert!((line.end - line.start - ink).abs() < 1.0, "{} {} {ink}", line.start, line.end);
    }

    #[test]
    fn units_cover_logical_after_trim() {
        let l = lay(b"BT /F1 10 Tf 72 700 Td (one) Tj 40 0 Td (two) Tj ( ) Tj ET");
        for line in &l.lines {
            let joined: String = line.units.iter().map(|u| &line.logical[u.range.clone()]).collect();
            assert_eq!(joined, line.logical, "units tile the text");
            assert!(line.units.windows(2).all(|w| w[0].range.end == w[1].range.start));
            assert!(line.units.iter().all(|u| u.glyphs.iter().all(|&g| g < line.glyphs.len())));
        }
        // A repeated (fake bold) glyph belongs to the unit it repeats.
        let bold = lay(b"BT /F1 10 Tf 72 700 Td (o) Tj ET BT /F1 10 Tf 72.3 700 Td (o) Tj ET");
        assert_eq!(unit_view(&bold.lines[0]), vec![("o", 2)]);
        // Spaces the trim cuts off leave no unit.
        // A space put in for a gap names no glyph.
        let gap = lay(b"BT /F1 10 Tf 72 700 Td (one) Tj 20 0 Td (two) Tj ET");
        assert_eq!(gap.lines[0].logical, "one two");
        assert_eq!(gap.lines[0].units[3].space, None);
        let padded = lay(b"BT /F1 10 Tf 72 700 Td (  ab  ) Tj ET");
        assert_eq!(padded.lines[0].logical, "ab");
        assert_eq!(unit_view(&padded.lines[0]), vec![("a", 1), ("b", 1)]);
    }

    #[test]
    fn actual_text_names_what_a_span_draws() {
        // Two glyphs drawn for one letter (as Chrome draws a dotless body and
        // its dot): the span's ActualText is the text, given to the wider glyph.
        let src = b"BT /F1 10 Tf 72 700 Td /Span <</ActualText <FEFF0628>>> BDC (i) Tj (m) Tj EMC ( x) Tj ET";
        let f = PdfFile::open(pdf_with(src, HELV)).unwrap();
        let c = page_content(&f, 0).unwrap();
        let glyphs: Vec<(String, bool)> =
            c.runs().flat_map(|r| r.glyphs.iter().map(|g| (g.text.clone(), g.part))).collect();
        assert_eq!(glyphs[0], (String::new(), true), "i is narrower: a part");
        assert_eq!(glyphs[1], ("ب".to_string(), false));
        assert_eq!(glyphs[3], ("x".to_string(), false), "after the span, text as usual");
        let l = layout(&c);
        assert_eq!(l.lines[0].logical, "ب x");
    }

    #[test]
    fn alike_letters_side_by_side_are_both_read() {
        // "oo": the same glyph a letter's width apart is two letters; a hair
        // apart it is one drawn twice (fake bold).
        assert_eq!(lay(b"BT /F1 10 Tf 72 700 Td (oo) Tj ET").lines[0].text, "oo");
        let bold = b"BT /F1 10 Tf 72 700 Td (o) Tj ET BT /F1 10 Tf 72.3 700 Td (o) Tj ET";
        assert_eq!(lay(bold).lines[0].text, "o");
    }

    #[test]
    fn alignment_of_paragraphs() {
        // Justified: word spacing stretches the first line to the second's
        // width (Helvetica: "aaaa aaaa aaaa" is 72.28 at 10 pt, 14 b's 77.84).
        let src = b"BT /F1 10 Tf 2.78 Tw 72 700 Td (aaaa aaaa aaaa) Tj ET BT /F1 10 Tf 0 Tw 72 688 Td (bbbbbbbbbbbbbb) Tj ET             BT /F1 10 Tf 72 676 Td (end) Tj ET";
        let l = lay(src);
        assert_eq!(l.paragraphs.len(), 1);
        assert_eq!(l.paragraphs[0].align, Align::Justify);
        // Centred on 300: widths 77.26, 51.69 and 22.23 (each next word
        // would not have fitted on the line above).
        let src = b"BT /F1 10 Tf 261.37 700 Td (a longer line here) Tj ET BT /F1 10 Tf 274.155 688 Td (centred line) Tj ET             BT /F1 10 Tf 288.885 676 Td (short) Tj ET";
        let l = lay(src);
        assert_eq!(l.paragraphs.len(), 1);
        assert_eq!(l.paragraphs[0].align, Align::Center);
        // Left: ragged ends.
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (one line of text) Tj T* (longer second line) Tj T* (third) Tj ET";
        assert_eq!(lay(src).paragraphs.len(), 1);
        assert_eq!(lay(src).paragraphs[0].align, Align::Left);
        // Two lines flush on both sides: justified (Word's two-line
        // paragraphs stretched to the margins).
        let src =
            b"BT /F1 10 Tf 2.78 Tw 72 700 Td (aaaa aaaa aaaa) Tj ET BT /F1 10 Tf 0 Tw 72 688 Td (bbbbbbbbbbbbbb) Tj ET";
        let l = lay(src);
        assert_eq!(l.paragraphs.len(), 1);
        assert_eq!(l.paragraphs[0].align, Align::Justify);
        // Two lines with ragged ends stay left.
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (one line of text) Tj T* (longer second line) Tj ET";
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
        assert!(starts_item("\u{2020}Work performed while at Google"));
        assert!(starts_item("3.1. Residual Learning"));
        assert!(!starts_item("1.5 million people"));
    }

    #[test]
    fn a_hanging_indent_goes_on_under_the_second_word() {
        // A form's numbered label and a bullet whose text wraps under its words.
        let l =
            lay(b"BT /F1 10 Tf 72 700 Td (6a Your old address and the street) Tj 14 -12 Td (see instructions.) Tj ET");
        assert_eq!(l.paragraphs.len(), 1, "{:?}", firsts(&l));
        // A first line indented further than that is a new paragraph.
        let l =
            lay(b"BT /F1 10 Tf 72 700 Td (Here a paragraph ends.) Tj 40 -12 Td (another starts much further in) Tj ET");
        assert_eq!(l.paragraphs.len(), 2, "{:?}", firsts(&l));
    }

    #[test]
    fn a_space_drawn_after_a_line_is_its_trail() {
        let with = lay(b"BT /F1 10 Tf 72 700 Td (word.) Tj ( ) Tj ET");
        let without = lay(b"BT /F1 10 Tf 72 700 Td (word.) Tj ET");
        let (a, b) = (&with.lines[0], &without.lines[0]);
        assert_eq!(a.glyphs, b.glyphs);
        assert_eq!((a.text.as_str(), a.logical.as_str()), (b.text.as_str(), b.logical.as_str()));
        assert_eq!(a.bbox, b.bbox);
        assert_eq!(a.trail, [GlyphRef { el: 1, g: 0 }]);
        assert!(b.trail.is_empty());
    }

    /// Helvetica with a map that reads a, b, c and d as seen, lam, alef and
    /// meem, and the stream of that map (fonts F1 and F2 of `pdf_with_fonts`).
    fn arabic_helvetica() -> [String; 2] {
        let map = "/CIDInit /ProcSet findresource begin 12 dict begin begincmap \
            1 begincodespacerange <00> <FF> endcodespacerange \
            5 beginbfchar <20> <0020> <61> <0633> <62> <0644> <63> <0627> <64> <0645> endbfchar \
            endcmap CMapName currentdict /CMap defineresource pop end end";
        [
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding /ToUnicode 6 0 R >>".into(),
            format!("<< /Length {} >>\nstream\n{map}\nendstream", map.len()),
        ]
    }

    #[test]
    fn a_right_to_left_line_keeps_its_spaces() {
        let [font, map] = arabic_helvetica();
        // Drawn left to right as the eye sees it: the line reads from its
        // right. A space drawn after the rightmost letter (the line's
        // start) is its trail; one drawn first, at the left, is its end
        // and in the line.
        for (src, trail) in [
            (b"BT /F1 10 Tf 72 700 Td (dcba) Tj ( ) Tj ET".as_slice(), 1),
            (b"BT /F1 10 Tf 72 700 Td ( ) Tj (dcba) Tj ET".as_slice(), 0),
        ] {
            let f = PdfFile::open(pdf_with_fonts(src, &[&font, &map])).unwrap();
            let l = layout(&page_content(&f, 0).unwrap());
            assert_eq!(l.lines.len(), 1);
            let line = &l.lines[0];
            assert_eq!(line.logical.trim(), "\u{633}\u{644}\u{627}\u{645}");
            assert_eq!(line.trail.len(), trail, "{:?}", line.trail);
            assert_eq!(line.glyphs.len(), 4 + 1 - trail);
        }
    }

    #[test]
    fn a_whole_line_in_bold_inside_a_paragraph_stays_in_it() {
        let l = lay2(
            b"BT /F1 10 Tf 72 700 Td (A paragraph starts here and it goes on) Tj ET \
            BT /F2 10 Tf 72 688 Td (with a line set wholly in bold typeface) Tj ET \
            BT /F1 10 Tf 72 676 Td (and it ends in the body font again.) Tj ET",
        );
        assert_eq!(l.paragraphs.len(), 1, "{:?}", firsts(&l));
    }
}
