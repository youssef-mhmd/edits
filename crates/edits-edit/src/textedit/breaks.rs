//! Breaking new text into lines in the file's own font, keeping the file's
//! breaks where it can.

use std::collections::HashMap;

use super::fonts::own::OwnFont;
use super::fonts::{FaceRef, FontResolver};
use super::read::join_ranges;
use crate::session::{OrigLine, ParaStyle, TextEdit};

/// The paragraph's lines with the new text, when the change stays inside
/// one line: that line's new text, the others as they were. None when the
/// change crosses lines (then the paragraph is broken into lines afresh).
pub(crate) fn local_lines(e: &TextEdit) -> Option<Vec<String>> {
    let (old, ranges) = join_ranges(e.lines.iter().map(|l| (l.text.as_str(), l.forced)));
    let old: Vec<char> = old.chars().collect();
    let new: Vec<char> = e.text.chars().collect();
    if old == new {
        return None;
    }
    let pre = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let max_suf = old.len().min(new.len()) - pre;
    let suf = old.iter().rev().zip(new.iter().rev()).take(max_suf).take_while(|(a, b)| a == b).count();
    let (a, b) = (pre, old.len() - suf);
    let k = ranges.iter().position(|r| r.0 <= a && b <= r.1 && r.1 > r.0)?;
    let delta = new.len() as isize - old.len() as isize;
    let end = (ranges[k].1 as isize + delta) as usize;
    let mid: String = new.get(ranges[k].0..end)?.iter().collect();
    if mid.contains('\n') || mid.trim().is_empty() {
        return None;
    }
    let piece = |r: &(usize, usize, bool), s: String| if r.2 { s + "-" } else { s };
    Some(
        ranges
            .iter()
            .enumerate()
            .map(|(j, r)| if j == k { piece(r, mid.clone()) } else { piece(r, old[r.0..r.1].iter().collect()) })
            .collect(),
    )
}

/// A line set in the file's own font: its words with where they start.
pub(crate) struct OwnLine {
    pub(crate) text: String,
    pub(crate) words: Vec<(f32, OwnWord)>,
}

/// Breaks `text` into lines within the paragraph's width and lines them up
/// as it is aligned. Words are placed one by one, so nothing depends on the
/// font's space or on kerning.
pub(crate) fn own_layout(
    text: &str,
    style: &ParaStyle,
    own: &OwnFont,
    fonts: &FontResolver,
    orig: &[OrigLine],
    fixed: Option<&[String]>,
) -> Option<Vec<OwnLine>> {
    let space = own.space(style.size);
    let justify = style.align == "justify";
    // The file's own lines must fit again: measured with the font's widths
    // (which producers round), one can come out a little wider than the
    // room it took.
    let mut wider = style.clone();
    if !justify {
        for (k, line) in orig.iter().enumerate() {
            if !own.sets(&line.text) {
                continue;
            }
            let words: Vec<OwnWord> =
                line.text.split_whitespace().map(|w| OwnWord::new(w, fonts, own, style.size)).collect();
            let natural = words.iter().map(|w| w.width).sum::<f32>() + space * words.len().saturating_sub(1) as f32;
            let indent = if k == 0 { style.indent } else { 0.0 };
            wider.width = wider.width.max(natural + indent);
        }
        // Grown on the side the text is not lined up on.
        let extra = wider.width - style.width;
        match style.align.as_str() {
            "right" => wider.x -= extra,
            "center" => wider.x -= extra / 2.0,
            _ => {}
        }
    }
    let style = &wider;
    // Justified lines may squeeze their spaces as far as the file's own
    // lines did (Word and TeX both do), so unchanged lines break where they did.
    let tightest = if justify { tightest_space(orig, style, own, space) } else { space };
    let mut lines = match fixed {
        // The file's lines, one changed: each must fit as it is.
        Some(fixed) => {
            // A justified line squeezes as hard as it would to save a line,
            // so a change keeps the other lines where they are.
            let tightest = if justify { tightest.min(space * SQUEEZE) } else { tightest };
            let mut out = Vec::new();
            for (k, t) in fixed.iter().enumerate() {
                let words: Vec<OwnWord> =
                    t.split_whitespace().map(|w| OwnWord::new(w, fonts, own, style.size)).collect();
                let first = k == 0 || orig.get(k - 1).is_some_and(|o| o.forced);
                let need = words.iter().map(|w| w.width).sum::<f32>() + tightest * words.len().saturating_sub(1) as f32;
                let room = style.width.max(1.0) - if first { style.indent } else { 0.0 };
                if need > room + 0.01 {
                    return None;
                }
                let last = k + 1 == fixed.len() || orig.get(k).is_some_and(|o| o.forced);
                out.push((words, first, last));
            }
            out
        }
        None => own_break(text, style, own, fonts, orig, tightest),
    };
    // A line more than the file had would run into what follows: squeeze
    // harder if that saves it.
    if fixed.is_none() && justify && !orig.is_empty() && lines.len() > orig.len() {
        let tight = own_break(text, style, own, fonts, orig, space * SQUEEZE);
        if tight.len() < lines.len() {
            lines = tight;
        }
    }
    let width = style.width.max(1.0);
    let mut out = Vec::new();
    for (line, first, last) in lines {
        let indent = if first && style.align != "center" { style.indent } else { 0.0 };
        let room = width - indent;
        let gaps = line.len().saturating_sub(1) as f32;
        let natural: f32 = line.iter().map(|w| w.width).sum::<f32>() + space * gaps;
        let (start, gap) = match style.align.as_str() {
            "right" => (style.x + width - natural, space),
            "center" => (style.x + (width - natural) / 2.0, space),
            "justify" if gaps > 0.0 && (!last || natural > room) => (style.x + indent, space + (room - natural) / gaps),
            _ => (style.x + indent, space),
        };
        let mut x = start;
        let mut placed = Vec::new();
        for w in line {
            let next = x + w.width + gap;
            placed.push((x, w));
            x = next;
        }
        let text = placed.iter().map(|(_, w)| w.text.as_str()).collect::<Vec<_>>().join(" ");
        out.push(OwnLine { text, words: placed });
    }
    Some(out)
}

/// A piece of a word, in one face.
#[derive(Clone)]
pub(crate) enum Piece {
    /// Codes in the file's own font, each with the kern after it (a share of the size).
    Own(Vec<(u32, f32)>),
    /// Glyphs shaped in another face at `size` points, in visual order; x
    /// from the piece's start. `rtl`: shaped right to left (its script is).
    Face { font: edits_text::FontId, size: f32, glyphs: Vec<edits_text::Glyph>, width: f32, rtl: bool },
}

/// A word set in the file's own font, with the letters it lacks in other
/// faces: its pieces, each with where it starts from the word's start.
#[derive(Clone)]
pub(crate) struct OwnWord {
    pub(crate) text: String,
    pub(crate) pieces: Vec<(f32, Piece)>,
    pub(crate) width: f32,
    /// (byte offset in `text`, x from the word's start) at each cluster
    /// boundary, the word's end included; in logical order. In a piece
    /// set right to left a cluster starts at its right edge.
    pub(crate) edges: Vec<(usize, f32)>,
}

impl OwnWord {
    /// A word cut where the fallback chain changes face. Letters of the
    /// file's font take the page's ligatures where they fit, then go one by
    /// one, kerned as the page kerns them; there is no kern across a piece's
    /// end. The others are shaped in their face, scaled to match.
    pub(crate) fn new(text: &str, fonts: &FontResolver, own: &OwnFont, size: f32) -> OwnWord {
        let mut pieces = Vec::new();
        let mut edges: Vec<(usize, f32)> = Vec::new();
        // Grapheme starts: the caret stops at no other place in own codes.
        let graphemes: Vec<usize> = edits_text::clusters(text).into_iter().map(|r| r.start).collect();
        let mut x = 0.0;
        for run in fonts.runs(text) {
            let part = &text[run.range.clone()];
            let base = run.range.start;
            let (piece, width) = match fonts.face(run.source) {
                FaceRef::Face { id, .. } => {
                    let size = size * run.scale;
                    let rtl = right_to_left(part);
                    let (glyphs, width) = edits_text::shape_text(part, rtl, size, id);
                    // Each cluster's left and right edges, by its start.
                    let mut spans: std::collections::BTreeMap<usize, (f32, f32)> = Default::default();
                    for g in &glyphs {
                        let adv = edits_text::advance(g.font, g.id) * size * g.scale;
                        let e = spans.entry(g.cluster).or_insert((f32::MAX, f32::MIN));
                        e.0 = e.0.min(g.x);
                        e.1 = e.1.max(g.x + adv);
                    }
                    edges.push((base, x + if rtl { width } else { 0.0 }));
                    for (&c, &(x0, x1)) in spans.iter().filter(|&(&c, _)| c > 0) {
                        edges.push((base + c, x + if rtl { x1 } else { x0 }));
                    }
                    edges.push((base + part.len(), x + if rtl { 0.0 } else { width }));
                    (Piece::Face { font: id, size, glyphs, width, rtl }, width)
                }
                FaceRef::Own(_) => {
                    let placed = own_codes_at(part, own);
                    let mut at = x;
                    edges.push((base, x));
                    for &(c, kern, start) in &placed {
                        if start > 0 && graphemes.binary_search(&(base + start)).is_ok() {
                            edges.push((base + start, at));
                        }
                        at += own.advance(c, size) + kern * size;
                    }
                    edges.push((base + part.len(), at));
                    let codes: Vec<(u32, f32)> = placed.iter().map(|&(c, k, _)| (c, k)).collect();
                    (Piece::Own(codes), at - x)
                }
            };
            pieces.push((x, piece));
            x += width;
        }
        edges.dedup();
        OwnWord { text: text.to_string(), pieces, width: x, edges }
    }
}

/// `text` is written right to left: its first letter that is neither
/// Common nor Inherited is of a right-to-left script.
fn right_to_left(text: &str) -> bool {
    use edits_text::Script;
    text.chars().map(edits_text::script_of).find(|s| !matches!(s, Script::Common | Script::Inherited)).is_some_and(
        |s| {
            matches!(
                s,
                Script::Arabic | Script::Hebrew | Script::Syriac | Script::Thaana | Script::Nko | Script::Mandaic
            )
        },
    )
}

/// `text` in the own font's codes: ligatures, then letters, kerned; each
/// with the byte where its text starts.
fn own_codes_at(text: &str, own: &OwnFont) -> Vec<(u32, f32, usize)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let only: Vec<char> = chars.iter().map(|&(_, c)| c).collect();
    let mut codes: Vec<(u32, f32, usize)> = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        if let Some((lig, code)) = own.ligatures.iter().find(|(l, _)| only[i..].starts_with(l)) {
            codes.push((*code, 0.0, chars[i].0));
            i += lig.len();
            continue;
        }
        if let Some(&code) = own.chars.get(&chars[i].1) {
            codes.push((code, 0.0, chars[i].0));
        }
        i += 1;
    }
    for k in 1..codes.len() {
        codes[k - 1].1 = own.kerns.get(&(codes[k - 1].0, codes[k].0)).copied().unwrap_or(0.0);
    }
    codes
}

/// A line's words, whether it starts a paragraph and whether it ends one.
pub(crate) type BrokenLine = (Vec<OwnWord>, bool, bool);

/// Greedy line breaking with spaces of at least `tightest`; the first line
/// is shorter by the indent. A word the file broke with a hyphen at a
/// line's end may be broken at the same place again.
pub(crate) fn own_break(
    text: &str,
    style: &ParaStyle,
    own: &OwnFont,
    fonts: &FontResolver,
    orig: &[OrigLine],
    tightest: f32,
) -> Vec<BrokenLine> {
    let size = style.size;
    let width = style.width.max(1.0);
    let breaks = hyphen_points(orig);
    let hyphen = own.chars.contains_key(&'-');
    let mut out: Vec<BrokenLine> = Vec::new();
    for para in text.split('\n') {
        let mut queue: std::collections::VecDeque<OwnWord> =
            para.split_whitespace().map(|w| OwnWord::new(w, fonts, own, size)).collect();
        let mut cur: Vec<OwnWord> = Vec::new();
        let mut used = 0.0;
        let mut first = true;
        while let Some(w) = queue.pop_front() {
            let room = width - if first { style.indent } else { 0.0 };
            let need = if cur.is_empty() { w.width } else { used + tightest + w.width };
            if cur.is_empty() || need <= room + 0.01 {
                used = need;
                cur.push(w);
                continue;
            }
            // Broken where the file broke it, if the first part fits.
            if hyphen && let Some(&at) = breaks.get(&w.text) {
                let head: String = w.text.chars().take(at).chain(['-']).collect();
                let tail: String = w.text.chars().skip(at).collect();
                let head = OwnWord::new(&head, fonts, own, size);
                if used + tightest + head.width <= room + 0.01 {
                    cur.push(head);
                    queue.push_front(OwnWord::new(&tail, fonts, own, size));
                    out.push((std::mem::take(&mut cur), first, false));
                    first = false;
                    used = 0.0;
                    continue;
                }
            }
            out.push((std::mem::take(&mut cur), first, false));
            first = false;
            used = w.width;
            cur.push(w);
        }
        out.push((cur, first, true));
    }
    out
}

/// Words the file broke with a hyphen at a line's end, joined, with the
/// length of their first part ("learning" → 5 for "learn-" "ing").
pub(crate) fn hyphen_points(orig: &[OrigLine]) -> HashMap<String, usize> {
    let mut out = HashMap::new();
    for pair in orig.windows(2) {
        let (a, b) = (pair[0].text.trim_end(), pair[1].text.trim_start());
        let broken = a.ends_with('-')
            && a.chars().rev().nth(1).is_some_and(char::is_alphabetic)
            && b.chars().next().is_some_and(char::is_lowercase);
        if let (true, Some(head), Some(tail)) = (broken, a.split_whitespace().last(), b.split_whitespace().next()) {
            let head = head.trim_end_matches('-');
            out.insert(format!("{head}{tail}"), head.chars().count());
        }
    }
    out
}

/// How far a justified line's spaces may shrink to keep the file's line
/// breaks, at most, as a share of a space.
pub(crate) const SHRINK: f32 = 0.75;

/// How far they may shrink to keep the paragraph from gaining a line.
pub(crate) const SQUEEZE: f32 = 0.6;

/// The narrowest space between words in the paragraph's own justified
/// lines (all but the last), measured in this font; a normal space when
/// none was narrower.
pub(crate) fn tightest_space(orig: &[OrigLine], style: &ParaStyle, own: &OwnFont, space: f32) -> f32 {
    let mut tightest = space;
    for (k, line) in orig.iter().enumerate().take(orig.len().saturating_sub(1)) {
        let words: Vec<&str> = line.text.split_whitespace().collect();
        if words.len() < 2 || !own.sets(&line.text) {
            continue;
        }
        let ink: f32 = words
            .iter()
            .flat_map(|w| w.chars())
            .filter_map(|c| own.chars.get(&c))
            .map(|&c| own.advance(c, style.size))
            .sum();
        let room = style.width - if k == 0 { style.indent } else { 0.0 };
        let gap = (room - ink) / (words.len() - 1) as f32;
        tightest = tightest.min(gap - 0.01);
    }
    tightest.max(space * SHRINK)
}
