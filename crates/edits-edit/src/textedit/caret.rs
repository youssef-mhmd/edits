//! Caret stops: where the caret may stand in a block as it is set, with
//! each cluster's bidi level, for the live editor's caret and selection.
//!
//! Everything is in user space. Offsets are UTF-16 code units into the
//! edit's text (the textarea's units).

use serde::Serialize;
use unicode_bidi::{BidiInfo, Level};

use super::breaks::{OwnLine, OwnWord};
use super::write::{SetBlock, SetLines};
use crate::session::TextEdit;

/// A line's caret stops.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct CaretLine {
    /// The line's top and bottom: the baseline plus 0.8 and minus 0.2 of the size.
    pub top: f32,
    pub bottom: f32,
    /// The line's start: its left edge, or its right edge in a
    /// right-to-left paragraph (where an empty line's caret sits).
    pub x: f32,
    /// Where the line's text starts and ends.
    pub start: u32,
    pub end: u32,
    /// `[start, end, x0, x1, level]` per cluster, in visual order (left to
    /// right); `x0 < x1` are its edges, `level` its bidi level. A hyphen a
    /// break added has `start == end`.
    pub clusters: Vec<[f32; 5]>,
}

/// A block's caret stops.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Caret {
    /// The paragraph reads right to left.
    pub rtl: bool,
    pub lines: Vec<CaretLine>,
}

/// A cluster of a set line: its byte range in the edit's text and its
/// edges. A hyphen a break added has `start == end` (at the line's end)
/// and `hyphen` set.
struct Stop {
    start: usize,
    end: usize,
    x0: f32,
    x1: f32,
    hyphen: bool,
}

/// A glyph of a line drawn as the file has it: its text, its left and
/// right edges along the baseline, and the middle of its ink.
#[derive(Debug, Clone)]
pub(crate) struct KeptGlyph {
    pub(crate) text: String,
    pub(crate) x0: f32,
    pub(crate) x1: f32,
    pub(crate) mid: f32,
}

/// The caret stops of `set`, the block of edit `e` as set.
#[cfg(test)]
pub(crate) fn caret_of(set: &SetBlock, e: &TextEdit) -> Caret {
    caret_with(set, e, &[])
}

/// The caret stops of `set`, the block of edit `e` as set. Lines `k` with
/// `kept[k]` are drawn with the file's own glyphs: their stops are taken
/// from those glyphs (the set line's text, the glyphs' edges).
pub(crate) fn caret_with(set: &SetBlock, e: &TextEdit, kept: &[Option<Vec<KeptGlyph>>]) -> Caret {
    let text = e.text.as_str();
    let rtl = e.style.rtl;
    let info = BidiInfo::new(text, Some(if rtl { Level::rtl() } else { Level::ltr() }));
    let base_level = if rtl { 1 } else { 0 };
    let level_at = |b: usize| info.levels.get(b).map_or(base_level, |l| l.number());
    // UTF-16 offset at each byte (inside a character, its start's).
    let mut u16_at = vec![0u32; text.len() + 1];
    let mut u = 0u32;
    for (i, c) in text.char_indices() {
        u16_at[i..i + c.len_utf8()].fill(u);
        u += c.len_utf16() as u32;
    }
    u16_at[text.len()] = u;
    let mut lines: Vec<(std::ops::Range<usize>, Vec<Stop>, f32)> = match &set.lines {
        SetLines::Own { lines, .. } => lines.iter().enumerate().map(|(k, l)| own_stops(l, k, set, e)).collect(),
        SetLines::Installed(lay) => lay.lines.iter().map(|l| installed_stops(l, lay, set)).collect(),
    };
    for (k, glyphs) in kept.iter().enumerate() {
        if let (Some(glyphs), Some(line)) = (glyphs, lines.get_mut(k))
            && let Some((stops, x)) = kept_stops(text, &line.1, glyphs, rtl)
        {
            line.1 = stops;
            line.2 = x;
        }
    }
    let size = e.style.size;
    let mut out = Vec::with_capacity(lines.len());
    for (k, (range, stops, x)) in lines.into_iter().enumerate() {
        let mut clusters = Vec::with_capacity(stops.len());
        for s in stops {
            let ts = s.start.min(text.len());
            let te = s.end.clamp(ts, text.len());
            let parts = text.get(ts..te).map_or(Vec::new(), edits_text::clusters);
            if parts.len() <= 1 {
                clusters.push([u16_at[ts] as f32, u16_at[te] as f32, s.x0, s.x1, level_at(ts) as f32]);
                continue;
            }
            // Several letters drawn as one (a ligature): its width split evenly.
            let n = parts.len() as f32;
            let w = (s.x1 - s.x0) / n;
            let odd = level_at(ts) % 2 == 1;
            for (i, r) in parts.iter().enumerate() {
                let slot = if odd { parts.len() - 1 - i } else { i } as f32;
                let (a, b) = (ts + r.start, ts + r.end);
                clusters.push([
                    u16_at[a] as f32,
                    u16_at[b] as f32,
                    s.x0 + slot * w,
                    s.x0 + (slot + 1.0) * w,
                    level_at(a) as f32,
                ]);
            }
        }
        visual_order(&mut clusters);
        let start = range.start.min(text.len());
        let end = range.end.clamp(start, text.len());
        let baseline = set.baselines.get(k).copied().unwrap_or(e.style.baseline);
        out.push(CaretLine {
            top: baseline + 0.8 * size,
            bottom: baseline - 0.2 * size,
            x,
            start: u16_at[start],
            end: u16_at[end],
            clusters,
        });
    }
    Caret { rtl, lines: out }
}

/// Clusters sorted left to right (see [`order`]).
fn visual_order(clusters: &mut [[f32; 5]]) {
    clusters.sort_by(order);
}

/// Left edge first. Clusters with the same left edge: those at even
/// levels before those at odd (right-to-left) levels; then even ones by
/// rising start and odd ones by falling start. A total order.
fn order(a: &[f32; 5], b: &[f32; 5]) -> std::cmp::Ordering {
    let odd = |c: &[f32; 5]| c[4] as u32 % 2 == 1;
    let signed = |c: &[f32; 5]| if odd(c) { -c[0] } else { c[0] };
    a[2].total_cmp(&b[2]).then(odd(a).cmp(&odd(b))).then(signed(a).total_cmp(&signed(b)))
}

/// The stops of a set line (stops `stops` into the edit's text `text`)
/// moved onto the file's own glyphs that draw it, and the line's start. The glyphs are put
/// in reading order (marks on their letter, presentation forms as letters)
/// and matched letter by letter with the line's text; a glyph that draws
/// several letters (a ligature) is shared evenly, as `caret_of` shares
/// one. Spaces fill the gaps between their neighbours. None when the
/// letters do not match (the set line's stops then stay).
fn kept_stops(text: &str, stops: &[Stop], glyphs: &[KeptGlyph], rtl: bool) -> Option<(Vec<Stop>, f32)> {
    use edits_text::script::{MarkSet, fold_presentation as letters, is_mark, mirror, reading_permutation};
    // Units in visual order: a glyph and the marks drawn on it.
    let mut sorted: Vec<&KeptGlyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
    sorted.sort_by(|a, b| a.mid.total_cmp(&b.mid));
    let mut units: Vec<(String, f32, f32)> = Vec::new();
    let mut marks: Vec<&KeptGlyph> = Vec::new();
    for g in sorted {
        let t = letters(&g.text);
        if t.chars().all(|c| is_mark(c, MarkSet::All)) {
            marks.push(g);
        } else {
            units.push((t, g.x0.min(g.x1), g.x0.max(g.x1)));
        }
    }
    for m in marks {
        let near = units.iter_mut().min_by(|a, b| {
            let d = |u: &(String, f32, f32)| if m.mid < u.1 { u.1 - m.mid } else { (m.mid - u.2).max(0.0) };
            d(a).total_cmp(&d(b))
        })?;
        near.0.push_str(&letters(&m.text));
    }
    let texts: Vec<String> = units.iter().map(|u| u.0.clone()).collect();
    let (order, levels) = reading_permutation(&texts);
    // The letters in reading order, each with its unit.
    let mut logical: Vec<(char, usize)> = Vec::new();
    for &u in &order {
        let odd = levels[u] % 2 == 1;
        logical.extend(texts[u].chars().map(|c| (if odd { mirror(c) } else { c }, u)));
    }
    // Each stop's units, and the stops sharing each unit.
    let mut pos = 0;
    let mut of_stop: Vec<Vec<usize>> = Vec::with_capacity(stops.len());
    let mut sharing: Vec<Vec<usize>> = vec![Vec::new(); units.len()];
    for (i, s) in stops.iter().enumerate() {
        let mut us: Vec<usize> = Vec::new();
        let drawn = if s.hyphen { "-".to_string() } else { letters(text.get(s.start..s.end)?) };
        for c in drawn.chars().filter(|c| !c.is_whitespace()) {
            let &(have, u) = logical.get(pos)?;
            if have != c {
                return None;
            }
            pos += 1;
            if !us.contains(&u) {
                us.push(u);
                sharing[u].push(i);
            }
        }
        of_stop.push(us);
    }
    if pos != logical.len() {
        return None;
    }
    let mut out: Vec<Option<(f32, f32)>> = of_stop
        .iter()
        .enumerate()
        .map(|(i, us)| {
            us.iter()
                .map(|&u| {
                    let (_, x0, x1) = units[u];
                    let n = sharing[u].len();
                    let j = sharing[u].iter().position(|&k| k == i).unwrap_or(0);
                    let slot = if levels[u] % 2 == 1 { n - 1 - j } else { j } as f32;
                    let w = (x1 - x0) / n as f32;
                    (x0 + slot * w, x0 + (slot + 1.0) * w)
                })
                .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
        })
        .collect();
    // Spaces: between their neighbours as now drawn, else beside the one
    // they have, on the side the set line had them.
    let placed: Vec<Option<(f32, f32)>> = out.clone();
    for i in 0..stops.len() {
        if placed[i].is_some() {
            continue;
        }
        let s = &stops[i];
        let w = s.x1 - s.x0;
        let prev = (0..i).rev().find(|&k| placed[k].is_some());
        let next = (i + 1..stops.len()).find(|&k| placed[k].is_some());
        out[i] = Some(match (prev.map(|k| (k, placed[k].unwrap())), next.map(|k| (k, placed[k].unwrap()))) {
            (Some((_, p)), Some((_, n))) if p.1 <= n.0 => (p.1, n.0),
            (Some((_, p)), Some((_, n))) if n.1 <= p.0 => (n.1, p.0),
            (Some((k, p)), _) if s.x0 >= stops[k].x1 - 0.01 => (p.1, p.1 + w),
            (Some((_, p)), _) => (p.0 - w, p.0),
            (None, Some((k, n))) if s.x1 <= stops[k].x0 + 0.01 => (n.0 - w, n.0),
            (None, Some((_, n))) => (n.1, n.1 + w),
            (None, None) => (s.x0, s.x1),
        });
    }
    let moved: Vec<Stop> = stops
        .iter()
        .zip(out)
        .map(|(s, e)| {
            let (x0, x1) = e.unwrap_or((s.x0, s.x1));
            Stop { start: s.start, end: s.end, x0, x1, hyphen: s.hyphen }
        })
        .collect();
    let x =
        if rtl { moved.iter().map(|s| s.x1).reduce(f32::max)? } else { moved.iter().map(|s| s.x0).reduce(f32::min)? };
    Some((moved, x))
}

/// The stops of a line set in the file's own font (line `k`), its bytes
/// in the edit's text and its start.
fn own_stops(line: &OwnLine, k: usize, set: &SetBlock, e: &TextEdit) -> (std::ops::Range<usize>, Vec<Stop>, f32) {
    let stops = own_line_stops(line);
    // Where the line starts: its first word's left edge, or right edge
    // when it reads right to left (words are in logical order).
    let x = match line.words.first() {
        Some((x, _)) if !line.rtl => *x,
        Some((x, w)) => x + w.width,
        None => {
            let indent = if k == 0 { e.style.indent } else { 0.0 };
            match e.style.align.as_str() {
                "right" => set.x + set.width,
                "center" => set.x + set.width / 2.0,
                _ if e.style.rtl => set.x + set.width - indent,
                _ => set.x + indent,
            }
        }
    };
    (line.range.clone(), stops, x)
}

/// The stops of a line set in the file's own font, in logical order.
fn own_line_stops(line: &OwnLine) -> Vec<Stop> {
    let mut stops = Vec::new();
    for (j, (wx, word)) in line.words.iter().enumerate() {
        // A word cut in two (`OwnWord::glued`) has no space inside it.
        if j > 0 && !line.words[j - 1].1.glued {
            // The space before the word: where the line put it in visual
            // order, else between the two words, whichever side each is on.
            let (px, prev) = &line.words[j - 1];
            let (x0, x1) = match line.spaces.get(j - 1).copied().flatten() {
                Some((sx, w)) => (sx, sx + w),
                None if px <= wx => (px + prev.width, *wx),
                None => (wx + word.width, *px),
            };
            stops.push(Stop { start: prev.range.end, end: word.range.start, x0, x1, hyphen: false });
        }
        // A byte of the word's text as one of the edit's: a hyphen the
        // break added is at the word's end.
        let len = word.range.len();
        let at = |b: usize| word.range.start + b.min(len);
        stops.extend(word_stops(word).into_iter().map(|(b0, b1, x0, x1)| Stop {
            start: at(b0),
            end: at(b1),
            x0: wx + x0,
            x1: wx + x1,
            hyphen: word.synthetic_hyphen && b0 >= len,
        }));
    }
    stops
}

/// The underlined pieces of line `k` of `set` as set: each look's index
/// into `set.looks` and its left and right edges, user space. Clusters in
/// one underlined look next to each other on the line (spaces between them
/// included) make one piece; whitespace at a piece's ends is left out, so a
/// line's trailing space is not underlined. A hyphen a break added takes
/// the look of the letter before it.
pub(crate) fn underlines(set: &SetBlock, k: usize) -> Vec<(usize, f32, f32)> {
    if !set.spans.iter().any(|s| s.look.underline) {
        return Vec::new();
    }
    let mut stops = match &set.lines {
        SetLines::Own { lines, .. } => lines.get(k).map(own_line_stops),
        SetLines::Installed(lay) => lay.lines.get(k).map(|l| installed_stops(l, lay, set).1),
    }
    .unwrap_or_default();
    stops.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    let text = set.text.as_str();
    // The look of byte `b`: underlined or not, and its index.
    let look_at = |b: usize| -> Option<usize> {
        let span = set.spans.iter().find(|s| s.end > b).or(set.spans.last())?;
        span.look.underline.then(|| set.looks.iter().position(|l| *l == span.look).unwrap_or(0))
    };
    let mut out = Vec::new();
    let mut cur: Option<(usize, f32, f32)> = None;
    for s in stops {
        let at = if s.start < s.end { s.start } else { s.start.saturating_sub(1) };
        let look = look_at(at);
        let blank = s.start < s.end && text.get(s.start..s.end).is_some_and(|t| t.trim().is_empty());
        match (&mut cur, look) {
            (Some(c), Some(l)) if c.0 == l => {
                if !blank {
                    c.1 = c.1.min(s.x0);
                    c.2 = c.2.max(s.x1);
                }
            }
            _ => {
                out.extend(cur.take());
                if let (Some(l), false) = (look, blank) {
                    cur = Some((l, s.x0, s.x1));
                }
            }
        }
    }
    out.extend(cur);
    out.retain(|(_, a, b)| b > a);
    out
}

/// The clusters of own word `word`, in logical order: byte range and left
/// and right edges from the word's start. A cluster starts at an edge (its
/// left, or its right when it reads right to left) and ends at the nearest
/// boundary of the word on its reading side, so a cluster beside a change
/// of direction (a number before an Arabic comma, a bracket) keeps its own
/// width.
fn word_stops(word: &OwnWord) -> Vec<(usize, usize, f32, f32)> {
    const EPS: f32 = 1e-3;
    let edges = &word.edges;
    let bounds: Vec<f32> = edges.iter().map(|e| e.1).chain([0.0, word.width]).collect();
    let mut out = Vec::with_capacity(edges.len());
    for (k, &(b0, x, rtl)) in edges.iter().enumerate() {
        // A start is followed by a later byte; a piece's end is not.
        let Some(&(b1, ..)) = edges.get(k + 1).filter(|e| e.0 > b0) else { continue };
        let (x0, x1) = if rtl {
            (bounds.iter().copied().filter(|&o| o < x - EPS).reduce(f32::max).unwrap_or(x), x)
        } else {
            (x, bounds.iter().copied().filter(|&o| o > x + EPS).reduce(f32::min).unwrap_or(x))
        };
        out.push((b0, b1, x0, x1));
    }
    out
}

/// The stops of a line set in installed faces (placed as
/// `edits_text::pdf_text_fonts` places it), its bytes in the edit's text and its start.
fn installed_stops(
    line: &edits_text::Line,
    lay: &edits_text::Layout,
    set: &SetBlock,
) -> (std::ops::Range<usize>, Vec<Stop>, f32) {
    let stretch = lay.space_stretch(line, set.width);
    let x0 = if stretch > 0.0 {
        set.x + if line.rtl || !line.first { 0.0 } else { lay.indent }
    } else {
        set.x + lay.line_x(line, set.width)
    };
    // Each cluster's text and edges, by where it starts in the text laid out.
    let mut spans: std::collections::BTreeMap<usize, (String, f32, f32)> = Default::default();
    let mut spaces = 0.0;
    for g in &line.glyphs {
        let space = g.text == " ";
        if space {
            spaces += 1.0;
        }
        let shift = if space { (spaces - 1.0) * stretch } else { spaces * stretch };
        let left = x0 + g.x + shift;
        let adv =
            edits_text::advance(g.font, g.id) * lay.size * g.scale * g.h_scale + if space { stretch } else { 0.0 };
        let s = spans.entry(g.cluster).or_insert_with(|| (String::new(), f32::MAX, f32::MIN));
        s.0.push_str(&g.text);
        s.1 = s.1.min(left);
        s.2 = s.2.max(left + adv);
    }
    let end = line.range.end;
    let mut stops = Vec::with_capacity(spans.len());
    for (c, (t, a, b)) in spans {
        // Past the line's bytes: a hyphen a break added.
        let stop = if c >= end {
            Stop { start: end, end, x0: a, x1: b, hyphen: true }
        } else {
            Stop { start: c, end: (c + t.len()).min(end), x0: a, x1: b, hyphen: false }
        };
        stops.push(stop);
    }
    let x = if line.glyphs.is_empty() || !line.rtl { x0 } else { x0 + line.width + spaces * stretch };
    (line.range.clone(), stops, x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::tests::{HELV, pdf_with};
    use crate::session::temp;
    use crate::session::{StylePatch, TextEdit};
    use crate::textedit::write::SetLines;

    const ONE_LINE: &[u8] = b"BT /F1 10 Tf 72 700 Td (The quick brown fox) Tj ET";
    const ARABIC: &str = "\u{633}\u{644}\u{627}\u{645}";

    /// The one-line Helvetica paragraph given `text` (and `patch`, then
    /// `tweak`): the edit, its caret stops, and whether it is set in the
    /// file's own font.
    fn caret_for(
        name: &str,
        text: &str,
        patch: Option<&StylePatch>,
        tweak: impl FnOnce(&mut TextEdit),
    ) -> (TextEdit, Caret, bool) {
        let path = temp(&format!("{name}.pdf"), &pdf_with(ONE_LINE, HELV));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let (e, set) = s.block_for(0, &p.id, text, patch, tweak);
        let own = matches!(set.lines, SetLines::Own { .. });
        let caret = caret_of(&set, &e);
        (e, caret, own)
    }

    fn arial() -> StylePatch {
        StylePatch { family: Some("Arial".into()), ..Default::default() }
    }

    #[test]
    fn caret_stops_cover_every_cluster_in_order() {
        let (e, caret, own) = caret_for("caret-order", "The quick fox", None, |_| {});
        assert!(own, "set in the file's font");
        assert!(!caret.rtl);
        assert_eq!(caret.lines.len(), 1, "{caret:?}");
        let line = &caret.lines[0];
        let starts: Vec<u32> = line.clusters.iter().map(|c| c[0] as u32).collect();
        assert_eq!(starts, (0..13).collect::<Vec<u32>>(), "{line:?}");
        assert!(line.clusters.windows(2).all(|w| w[0][2] < w[1][2]), "{line:?}");
        assert!((line.clusters[0][2] - e.style.x).abs() < 0.01, "{line:?} at {}", e.style.x);
        assert_eq!(line.clusters.last().unwrap()[1], 13.0);
        assert!(line.clusters.iter().all(|c| c[4] == 0.0), "{line:?}");
        assert_eq!((line.start, line.end), (0, 13));
        assert!((line.top - (700.0 + 8.0)).abs() < 0.01 && (line.bottom - (700.0 - 2.0)).abs() < 0.01, "{line:?}");
    }

    /// The starts of `line`'s clusters, in visual order.
    fn starts(line: &CaretLine) -> Vec<u32> {
        line.clusters.iter().map(|c| c[0] as u32).collect()
    }

    #[test]
    fn caret_in_mixed_arabic_and_english() {
        let text = format!("abc {ARABIC} def");
        // Helvetica's family is Arial already, so the patch alone keeps the
        // file's font: the edit is told it has none.
        let (_, caret, own) = caret_for("caret-mixed", &text, Some(&arial()), |e| e.style.own = None);
        assert!(!own, "the installed path");
        assert_eq!(caret.lines.len(), 1, "{caret:?}");
        let line = &caret.lines[0];
        // The Arabic word is UTF-16 units 4 to 8.
        let mut arabic: Vec<&[f32; 5]> = line.clusters.iter().filter(|c| (4.0..8.0).contains(&c[0])).collect();
        assert_eq!(arabic.len(), 4, "{line:?}");
        assert!(arabic.iter().all(|c| c[4] == 1.0), "{line:?}");
        arabic.sort_by(|a, b| a[0].total_cmp(&b[0]));
        assert!(arabic.windows(2).all(|w| w[0][2] > w[1][2]), "x0 falls as start grows: {line:?}");
        // Between "c" and "d".
        let at = |s: f32| line.clusters.iter().find(|c| c[0] == s).unwrap();
        let (c, d) = (at(2.0), at(9.0));
        assert!(arabic.iter().all(|a| a[2] >= c[3] - 0.01 && a[3] <= d[2] + 0.01), "{line:?}");

        // The file's own font, with the word as a piece of another face.
        let (_, own_caret, own) = caret_for("caret-mixed-own", &text, None, |_| {});
        assert!(own, "the own path");
        assert_eq!(own_caret.lines.len(), 1, "{own_caret:?}");
        assert_eq!(starts(&own_caret.lines[0]), starts(line), "{own_caret:?}");
    }

    #[test]
    fn caret_in_a_right_to_left_paragraph() {
        let text = "\u{645}\u{631}\u{62D}\u{628}\u{627} abc";
        let (_, caret, own) = caret_for("caret-rtl", text, None, |e| {
            e.style.rtl = true;
            e.style.align = "right".into();
        });
        assert!(!own);
        assert!(caret.rtl);
        assert_eq!(caret.lines.len(), 1, "{caret:?}");
        let line = &caret.lines[0];
        let first = line.clusters.iter().find(|c| c[0] == 0.0).unwrap();
        assert!((first[3] - line.x).abs() < 0.5, "at the right edge {}: {line:?}", line.x);
        let latin: Vec<&[f32; 5]> = line.clusters.iter().filter(|c| c[0] >= 6.0).collect();
        assert_eq!(latin.len(), 3, "{line:?}");
        assert!(latin.iter().all(|c| c[4] == 2.0), "{line:?}");
    }

    #[test]
    fn an_empty_block_has_one_caret_stop() {
        let (e, caret, _) = caret_for("caret-empty", "", None, |_| {});
        assert_eq!(caret.lines.len(), 1, "{caret:?}");
        let line = &caret.lines[0];
        assert!(line.clusters.is_empty(), "{line:?}");
        assert_eq!((line.start, line.end), (0, 0));
        assert!((line.x - e.style.x).abs() < 0.01, "{line:?} at {}", e.style.x);
    }

    const HYPHENED: &[u8] = b"BT /F1 10 Tf 12 TL 72 700 Td (simplifying no-) Tj T* (tations here) Tj ET";

    /// The two-line hyphenated paragraph given `text` (then `tweak`): the
    /// edit and its block.
    fn hyphened(name: &str, text: &str, tweak: impl FnOnce(&mut TextEdit)) -> (TextEdit, SetBlock) {
        let path = temp(&format!("{name}.pdf"), &pdf_with(HYPHENED, HELV));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert_eq!(p.text, "simplifying notations here");
        s.block_for(0, &p.id, text, None, tweak)
    }

    #[test]
    fn line_ranges_handle_spaces_empty_lines_and_hyphens() {
        // A run of spaces fills the gap between its words, a stop per space.
        let (_, caret, own) = caret_for("caret-spaces", "a  b\nc", None, |_| {});
        assert!(own);
        let l0 = &caret.lines[0];
        assert_eq!((l0.start, l0.end), (0, 4), "{caret:?}");
        let ranges: Vec<(f32, f32)> = l0.clusters.iter().map(|c| (c[0], c[1])).collect();
        assert_eq!(ranges, vec![(0.0, 1.0), (1.0, 2.0), (2.0, 3.0), (3.0, 4.0)], "{l0:?}");
        assert!((l0.clusters[1][3] - l0.clusters[2][2]).abs() < 0.01, "{l0:?}");
        assert_eq!((caret.lines[1].start, caret.lines[1].end), (5, 6), "{caret:?}");
        // An empty line starts after its break; the trailing space of the
        // first paragraph is not a line's.
        let (_, caret, own) = caret_for("caret-empty-line", "a \n\nb", None, |_| {});
        assert!(own);
        let starts: Vec<u32> = caret.lines.iter().map(|l| l.start).collect();
        assert_eq!(starts, vec![0, 3, 4], "{caret:?}");
        // A hyphen a break added: a stop of its own at the line's end, on both paths.
        for (name, installed) in [("caret-hyphen-own", false), ("caret-hyphen-installed", true)] {
            let (e, set) = hyphened(name, "simplifying notations there", |e| {
                if installed {
                    e.style.own = None;
                }
            });
            assert_eq!(matches!(set.lines, SetLines::Installed(_)), installed, "{name}");
            let caret = caret_of(&set, &e);
            assert_eq!(caret.lines.len(), 2, "{name}: {caret:?}");
            let (l0, l1) = (&caret.lines[0], &caret.lines[1]);
            assert_eq!((l0.start, l0.end, l1.start, l1.end), (0, 14, 14, 27), "{name}: {caret:?}");
            let hyphen: Vec<&[f32; 5]> = l0.clusters.iter().filter(|c| c[0] == 14.0).collect();
            assert_eq!(hyphen.len(), 1, "{name}: {l0:?}");
            assert_eq!(hyphen[0][1], 14.0, "{name}: the hyphen has no text");
            assert!(l1.clusters.iter().all(|c| c[0] >= 14.0), "{name}: {l1:?}");
        }
    }

    #[test]
    fn kept_line_with_break_hyphen_matches_stops() {
        let (e, set) = hyphened("caret-hyphen-kept", "simplifying notations there", |_| {});
        let set_caret = caret_of(&set, &e);
        // The first line drawn with the file's glyphs, 5 pt right of where it is set.
        let glyphs: Vec<KeptGlyph> = set_caret.lines[0]
            .clusters
            .iter()
            .map(|c| {
                let (a, b) = (c[0] as usize, c[1] as usize);
                let text = if a == b { "-".to_string() } else { e.text[a..b].to_string() };
                KeptGlyph { text, x0: c[2] + 5.0, x1: c[3] + 5.0, mid: (c[2] + c[3]) / 2.0 + 5.0 }
            })
            .collect();
        let caret = caret_with(&set, &e, &[Some(glyphs), None]);
        let (was, now) = (&set_caret.lines[0], &caret.lines[0]);
        assert_eq!(was.clusters.len(), now.clusters.len());
        for (a, b) in was.clusters.iter().zip(&now.clusters) {
            assert_eq!((a[0], a[1]), (b[0], b[1]));
            assert!((b[2] - a[2] - 5.0).abs() < 0.01, "moved onto the file's glyphs: {was:?} {now:?}");
        }
    }

    #[test]
    fn equal_edges_right_to_left_order_by_falling_start() {
        let mut cs = vec![[2.0, 2.0, 5.0, 5.0, 1.0], [3.0, 3.0, 5.0, 5.0, 1.0], [0.0, 1.0, 1.0, 2.0, 0.0]];
        visual_order(&mut cs);
        let starts: Vec<f32> = cs.iter().map(|c| c[0]).collect();
        assert_eq!(starts, vec![0.0, 3.0, 2.0]);
        let mut cs = vec![[3.0, 3.0, 5.0, 5.0, 0.0], [2.0, 2.0, 5.0, 5.0, 0.0]];
        visual_order(&mut cs);
        assert_eq!(cs[0][0], 2.0);
    }

    #[test]
    fn equal_edges_of_mixed_levels_have_one_order() {
        // Odd and even levels at one left edge: whichever comes first, the
        // order is the same (the comparison is a total order).
        let a = [
            [4.0, 4.0, 5.0, 5.0, 1.0],
            [2.0, 2.0, 5.0, 5.0, 0.0],
            [3.0, 3.0, 5.0, 5.0, 1.0],
            [6.0, 6.0, 5.0, 5.0, 2.0],
        ];
        let mut first = a.to_vec();
        visual_order(&mut first);
        for (i, j) in [(0, 1), (0, 3), (1, 2), (2, 3)] {
            let mut v = a.to_vec();
            v.swap(i, j);
            visual_order(&mut v);
            assert_eq!(v, first);
        }
        // Even levels by rising start, then odd ones by falling start.
        let starts: Vec<f32> = first.iter().map(|c| c[0]).collect();
        assert_eq!(starts, vec![2.0, 6.0, 4.0, 3.0]);
        for x in &first {
            for y in &first {
                assert_eq!(order(x, y), order(y, x).reverse(), "{x:?} {y:?}");
            }
        }
    }

    // Right-to-left own lines (M11 stage 5).

    /// Kaf, teh, beh ("kataba"): kaf initial, teh medial, beh final.
    fn kataba() -> String {
        crate::session::ar(&[0x643, 0x62A, 0x628])
    }

    /// A Plex page whose right-to-left paragraph shows every form of
    /// `text`'s words (and a Latin word and digits below), with the paragraph given `text`:
    /// the edit, its caret stops, its own lines' words (left edge, width,
    /// text) and whether it is set in the file's own font. `installed`:
    /// the edit is told it has no own font.
    fn own_arabic_caret(name: &str, text: &str, installed: bool) -> (Caret, Vec<(f32, f32, String)>, bool) {
        use crate::session::{bayt, page_words, para, plex_page};
        let page = format!("{} {} {}\u{60C}", page_words(), bayt(), kataba());
        let path = plex_page(&format!("{name}.pdf"), &page, 0.0, "abc 1234567890", |_, _| {});
        let s = crate::Session::open(&path).unwrap();
        let p = para(&s, true);
        let (e, set) = s.block_for(0, &p.id, text, None, |e| {
            if installed {
                e.style.own = None;
            }
        });
        let own = matches!(set.lines, SetLines::Own { .. });
        let words = if own {
            crate::session::own_lines(&set)
                .iter()
                .flat_map(|l| l.words.iter().map(|(x, w)| (*x, w.width, w.text.clone())))
                .collect()
        } else {
            Vec::new()
        };
        (caret_of(&set, &e), words, own)
    }

    /// The word of `words` (in logical order, one space apart) holding
    /// UTF-16 offset `u` of their text.
    fn word_at(words: &[(f32, f32, String)], u: f32) -> Option<&(f32, f32, String)> {
        let mut at = 0.0;
        for w in words {
            let n = w.2.encode_utf16().count() as f32;
            if u >= at && u < at + n {
                return Some(w);
            }
            at += n + 1.0;
        }
        None
    }

    #[test]
    fn caret_stops_in_an_own_arabic_line_run_right_to_left() {
        let text = format!("{} {}", crate::session::bayt(), kataba());
        let (caret, words, own) = own_arabic_caret("caret-own-arabic", &text, false);
        assert!(own, "set in the file's font");
        assert!(caret.rtl);
        assert_eq!(caret.lines.len(), 1, "{caret:?}");
        let line = &caret.lines[0];
        assert_eq!(starts(line), vec![6, 5, 4, 3, 2, 1, 0], "right to left: {line:?}");
        assert!(line.clusters.iter().all(|c| c[4] == 1.0), "{line:?}");
        assert!(line.clusters.windows(2).all(|w| w[0][3] <= w[1][2] + 0.01), "side by side: {line:?}");
        for c in &line.clusters {
            assert!(c[2] < c[3], "{c:?}");
            if let Some((x, w, t)) = word_at(&words, c[0]) {
                assert!(c[2] >= x - 0.01 && c[3] <= x + w + 0.01, "{c:?} inside {t:?} at {x}..{}", x + w);
            }
        }
        // The line starts at its first word's right edge.
        let first = line.clusters.iter().find(|c| c[0] == 0.0).unwrap();
        assert!((first[3] - line.x).abs() < 0.01, "{line:?}");
    }

    #[test]
    fn a_number_in_an_own_arabic_line_has_a_left_to_right_level() {
        let text = format!("{} 123 {}", crate::session::bayt(), kataba());
        let (caret, words, own) = own_arabic_caret("caret-own-number", &text, false);
        assert!(own, "set in the file's font");
        let line = &caret.lines[0];
        // Kataba, the number left to right, then bayt.
        assert_eq!(starts(line), vec![10, 9, 8, 7, 4, 5, 6, 3, 2, 1, 0], "{line:?}");
        for c in &line.clusters {
            let want = if (4.0..7.0).contains(&c[0]) { 2.0 } else { 1.0 };
            assert_eq!(c[4], want, "{c:?}");
            if let Some((x, w, t)) = word_at(&words, c[0]) {
                assert!(c[2] >= x - 0.01 && c[3] <= x + w + 0.01, "{c:?} inside {t:?} at {x}..{}", x + w);
            }
        }
        assert!(line.clusters.windows(2).all(|w| w[0][3] <= w[1][2] + 0.01), "side by side: {line:?}");
    }

    #[test]
    fn own_and_installed_arabic_stops_agree_in_order() {
        use crate::session::bayt;
        for (k, text) in [
            format!("{} {}", bayt(), kataba()),
            format!("{} 123 {}", bayt(), kataba()),
            format!("{} abc {} 123 {}", kataba(), bayt(), kataba()),
            // Two Latin words together: the spaces either side of them are
            // not where their logical neighbours are.
            format!("{} abc 123 {}", kataba(), bayt()),
            // A number with an Arabic comma after it: the comma on its left.
            format!("{} 2026\u{60C} {}", bayt(), kataba()),
        ]
        .iter()
        .enumerate()
        {
            let (own, _, is_own) = own_arabic_caret(&format!("caret-agree-own-{k}"), text, false);
            let (inst, _, is_own_too) = own_arabic_caret(&format!("caret-agree-inst-{k}"), text, true);
            assert!(is_own && !is_own_too, "{text:?}");
            assert_eq!(own.lines.len(), 1, "{own:?}");
            assert_eq!(inst.lines.len(), 1, "{inst:?}");
            let levels = |l: &CaretLine| l.clusters.iter().map(|c| c[4] as u32).collect::<Vec<_>>();
            assert_eq!(starts(&own.lines[0]), starts(&inst.lines[0]), "{text:?}: {own:?} {inst:?}");
            assert_eq!(levels(&own.lines[0]), levels(&inst.lines[0]), "{text:?}");
            let line = &own.lines[0];
            assert!(line.clusters.windows(2).all(|w| w[0][3] <= w[1][2] + 0.01), "side by side: {line:?}");
        }
    }

    #[test]
    fn offsets_count_utf16_units() {
        let (_, caret, _) = caret_for("caret-utf16", "a\u{1F600}b", None, |_| {});
        assert_eq!(caret.lines.len(), 1, "{caret:?}");
        assert_eq!(starts(&caret.lines[0]), vec![0, 1, 3], "{caret:?}");
        assert_eq!(caret.lines[0].end, 4);
    }
}
