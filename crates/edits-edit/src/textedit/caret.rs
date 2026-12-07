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

/// A cluster of a set line: its byte range in the line's text and its edges.
struct Stop {
    start: usize,
    end: usize,
    x0: f32,
    x1: f32,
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
    // UTF-16 offset at each byte boundary.
    let mut u16_at = vec![0u32; text.len() + 1];
    let mut u = 0u32;
    for (i, c) in text.char_indices() {
        u16_at[i] = u;
        u += c.len_utf16() as u32;
    }
    u16_at[text.len()] = u;
    let mut lines: Vec<(String, Vec<Stop>, f32)> = match &set.lines {
        SetLines::Own(lines) => lines.iter().enumerate().map(|(k, l)| own_stops(l, k, set, e)).collect(),
        SetLines::Installed(lay) => lay.lines.iter().map(|l| installed_stops(l, lay, set)).collect(),
    };
    for (k, glyphs) in kept.iter().enumerate() {
        if let (Some(glyphs), Some(line)) = (glyphs, lines.get_mut(k))
            && let Some((stops, x)) = kept_stops(&line.0, &line.1, glyphs, rtl)
        {
            line.1 = stops;
            line.2 = x;
        }
    }
    let size = e.style.size;
    let mut at = 0;
    let mut out = Vec::with_capacity(lines.len());
    for (k, (line_text, stops, x)) in lines.into_iter().enumerate() {
        let map = if line_text.is_empty() {
            vec![empty_line_at(text, at, k)]
        } else {
            find(text, at, &line_text).unwrap_or_else(|| vec![at; line_text.len() + 1])
        };
        let to = |b: usize| map[b.min(map.len() - 1)];
        let mut clusters = Vec::with_capacity(stops.len());
        for s in stops {
            let (ts, te) = (to(s.start), to(s.end));
            let parts = if te > ts { edits_text::clusters(&text[ts..te]) } else { Vec::new() };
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
        let (start, end) = (map[0], map[map.len() - 1]);
        at = end;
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

/// Where an empty line `k` starts, the line before it ending at byte `at`
/// of `text`: after the whitespace up to and including the next break.
fn empty_line_at(text: &str, at: usize, k: usize) -> usize {
    if k == 0 {
        return at;
    }
    let mut b = at;
    for c in text[at..].chars().take_while(|c| c.is_whitespace()) {
        b += c.len_utf8();
        if c == '\n' {
            break;
        }
    }
    b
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

/// Where the line text `line` is in `text`, searching forward from byte
/// `from` over whitespace only: the byte of `text` at each byte boundary
/// of `line`. A run of whitespace matches any run of whitespace; a hyphen
/// at the line's end that `text` does not have (a break added it) matches
/// nothing.
pub(crate) fn find(text: &str, from: usize, line: &str) -> Option<Vec<usize>> {
    let last = line.trim_end().len();
    let mut q = from;
    loop {
        if let Some(map) = match_at(text, q, line, last) {
            return Some(map);
        }
        let c = text[q..].chars().next().filter(|c| c.is_whitespace())?;
        q += c.len_utf8();
    }
}

/// `line` matched at byte `q` of `text` (see [`find`]); `last` is where
/// the line's trailing whitespace starts.
fn match_at(text: &str, q: usize, line: &str, last: usize) -> Option<Vec<usize>> {
    let ws_end = |s: &str, from: usize| from + s[from..].len() - s[from..].trim_start().len();
    // Bytes inside a character map with its start; only boundaries matter.
    let mut map = vec![q; line.len() + 1];
    let mut t = q;
    let mut l = 0;
    while l < line.len() {
        let c = line[l..].chars().next()?;
        if c.is_whitespace() {
            let (le, te) = (ws_end(line, l), ws_end(text, t));
            if te == t {
                return None;
            }
            // One character for one; the last takes the rest of the text's run.
            let mut tt = t;
            for (p, ch) in line[l..le].char_indices() {
                map[l + p..l + p + ch.len_utf8()].fill(tt.min(te));
                tt += text[tt.min(te)..te].chars().next().map_or(0, char::len_utf8);
            }
            l = le;
            t = te;
            continue;
        }
        if text[t..].starts_with(c) {
            map[l..l + c.len_utf8()].fill(t);
            t += c.len_utf8();
        } else if c == '-' && l + 1 == last {
            // A hyphen a break added.
            map[l] = t;
        } else {
            return None;
        }
        l += c.len_utf8();
    }
    map[line.len()] = t;
    Some(map)
}

/// The stops of a set line (text `line`, stops `stops`) moved onto the
/// file's own glyphs that draw it, and the line's start. The glyphs are put
/// in reading order (marks on their letter, presentation forms as letters)
/// and matched letter by letter with the line's text; a glyph that draws
/// several letters (a ligature) is shared evenly, as `caret_of` shares
/// one. Spaces fill the gaps between their neighbours. None when the
/// letters do not match (the set line's stops then stay).
fn kept_stops(line: &str, stops: &[Stop], glyphs: &[KeptGlyph], rtl: bool) -> Option<(Vec<Stop>, f32)> {
    use crate::content::layout::{is_mark, letters, mirror, reading_permutation};
    // Units in visual order: a glyph and the marks drawn on it.
    let mut sorted: Vec<&KeptGlyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
    sorted.sort_by(|a, b| a.mid.total_cmp(&b.mid));
    let mut units: Vec<(String, f32, f32)> = Vec::new();
    let mut marks: Vec<&KeptGlyph> = Vec::new();
    for g in sorted {
        let t = letters(&g.text);
        if t.chars().all(is_mark) {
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
        for c in letters(line.get(s.start..s.end)?).chars().filter(|c| !c.is_whitespace()) {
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
            Stop { start: s.start, end: s.end, x0, x1 }
        })
        .collect();
    let x =
        if rtl { moved.iter().map(|s| s.x1).reduce(f32::max)? } else { moved.iter().map(|s| s.x0).reduce(f32::min)? };
    Some((moved, x))
}

/// The stops of a line set in the file's own font (line `k`), its text and its start.
fn own_stops(line: &OwnLine, k: usize, set: &SetBlock, e: &TextEdit) -> (String, Vec<Stop>, f32) {
    let mut stops = Vec::new();
    let mut at = 0;
    for (j, (wx, word)) in line.words.iter().enumerate() {
        if j > 0 {
            // The space before the word: where the line put it in visual
            // order, else between the two words, whichever side each is on.
            let (px, prev) = &line.words[j - 1];
            let (x0, x1) = match line.spaces.get(j - 1).copied().flatten() {
                Some((sx, w)) => (sx, sx + w),
                None if px <= wx => (px + prev.width, *wx),
                None => (wx + word.width, *px),
            };
            stops.push(Stop { start: at, end: at + 1, x0, x1 });
            at += 1;
        }
        stops.extend(word_stops(word).into_iter().map(|(b0, b1, x0, x1)| Stop {
            start: at + b0,
            end: at + b1,
            x0: wx + x0,
            x1: wx + x1,
        }));
        at += word.text.len();
    }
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
    (line.text.clone(), stops, x)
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
/// `edits_text::pdf_text_fonts` places it), its text in logical order and its start.
fn installed_stops(line: &edits_text::Line, lay: &edits_text::Layout, set: &SetBlock) -> (String, Vec<Stop>, f32) {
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
    let mut text = String::new();
    let mut stops = Vec::with_capacity(spans.len());
    for (t, a, b) in spans.into_values() {
        stops.push(Stop { start: text.len(), end: text.len() + t.len(), x0: a, x1: b });
        text.push_str(&t);
    }
    let x = if line.glyphs.is_empty() || !line.rtl { x0 } else { x0 + line.width + spaces * stretch };
    (text, stops, x)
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
        let own = matches!(set.lines, SetLines::Own(_));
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

    #[test]
    fn lines_are_found_in_the_text() {
        // A hyphen a break added matches nothing.
        let map = find("well learning it", 0, "well learn-").unwrap();
        assert_eq!((map[0], map[10], map[11]), (0, 10, 10));
        // A run of whitespace matches any run.
        let map = find("a  b\nc", 0, "a b").unwrap();
        assert_eq!((map[1], map[2], map[3]), (1, 3, 4));
        assert_eq!(find("a  b\nc", 4, "c").unwrap(), vec![5, 6]);
    }

    #[test]
    fn an_empty_line_starts_after_its_break() {
        assert_eq!(empty_line_at("a \n\nb", 1, 1), 3);
        assert_eq!(empty_line_at("a\n\n\nb", 2, 2), 3);
        assert_eq!(empty_line_at("", 0, 0), 0);
        // The trailing space of the first paragraph is not a line's.
        let (_, caret, own) = caret_for("caret-empty-line", "a \n\nb", None, |_| {});
        assert!(own);
        let starts: Vec<u32> = caret.lines.iter().map(|l| l.start).collect();
        assert_eq!(starts, vec![0, 3, 4], "{caret:?}");
    }

    #[test]
    fn a_line_is_found_only_after_whitespace() {
        assert_eq!(find("  ab", 0, "ab").unwrap(), vec![2, 3, 4]);
        // A later copy of the text is not the line.
        assert!(find("xb ab", 0, "ab").is_none());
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
        let own = matches!(set.lines, SetLines::Own(_));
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
