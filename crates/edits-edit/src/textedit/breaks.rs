//! Breaking new text into lines in the file's own font, keeping the file's
//! breaks where it can.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use super::fonts::own::OwnFont;
use super::fonts::{FaceRef, FontResolver};
use super::read::join_ranges;
use super::spans::RunLook;
use crate::session::{OrigLine, ParaStyle, TextEdit};

/// The looks a block is set in (`SetBlock::looks`), each with its
/// fallback chain; a look is named by its index (`u16`).
pub(crate) struct Looks<'a> {
    pub(crate) looks: &'a [RunLook],
    pub(crate) fonts: &'a [FontResolver],
}

impl Looks<'_> {
    /// The file's own font look `l` is set in, when it has one.
    pub(crate) fn own(&self, l: u16) -> Option<&Arc<OwnFont>> {
        self.fonts.get(l as usize).and_then(FontResolver::own)
    }

    pub(crate) fn size(&self, l: u16) -> f32 {
        self.looks.get(l as usize).map_or(1.0, |x| x.size)
    }

    /// Look `l`'s horizontal scale (`Tz` / 100).
    pub(crate) fn h_scale(&self, l: u16) -> f32 {
        self.looks.get(l as usize).map_or(1.0, |x| x.h_scale)
    }

    /// How far code `code` of `own` moves the pen in look `l`.
    pub(crate) fn advance(&self, l: u16, own: &OwnFont, code: u32) -> f32 {
        own.font.width(code) as f32 * self.size(l) * self.h_scale(l)
    }

    /// A space in look `l`: its own font's (else `own`'s), at its size and scale.
    pub(crate) fn space(&self, l: u16, own: &OwnFont) -> f32 {
        let o = self.own(l).map_or(own, |o| o.as_ref());
        match o.chars.get(&' ') {
            Some(&c) if o.font.width(c) > 0.0 => self.advance(l, o, c),
            _ => 0.25 * self.size(l) * self.h_scale(l),
        }
    }

    /// The space after word `w`: in the look the text gives it, else `main`.
    fn gap(&self, w: &OwnWord, own: &OwnFont, main: f32) -> f32 {
        w.space.map_or(main, |l| self.space(l, own))
    }

    /// The spaces between `words` (after each but the last).
    fn gaps(&self, words: &[OwnWord], own: &OwnFont, main: f32) -> f32 {
        words.iter().rev().skip(1).map(|w| self.gap(w, own, main)).sum()
    }
}

/// Text with a look for each of its bytes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Styled {
    pub(crate) text: String,
    pub(crate) looks: Vec<u16>,
}

impl Styled {
    /// `text` with each character's look: the look of its place in the new
    /// text (`places`, by character; `char_looks` by character of the new
    /// text). A character with no place (a hyphen a break added, a changed
    /// letter of an old line) takes the look before it, else the one after,
    /// else `or`.
    pub(crate) fn placed(text: &str, places: &[Option<usize>], char_looks: &[u16], or: u16) -> Styled {
        let per_char: Vec<Option<u16>> = (0..text.chars().count())
            .map(|i| places.get(i).copied().flatten().and_then(|p| char_looks.get(p).copied()))
            .collect();
        let mut filled = Vec::with_capacity(per_char.len());
        let mut before: Option<u16> = None;
        for (i, l) in per_char.iter().enumerate() {
            let l = l.or(before).or_else(|| per_char[i..].iter().flatten().next().copied()).unwrap_or(or);
            before = Some(l);
            filled.push(l);
        }
        let mut looks = Vec::with_capacity(text.len());
        for (c, l) in text.chars().zip(filled) {
            looks.extend(std::iter::repeat_n(l, c.len_utf8()));
        }
        Styled { text: text.to_string(), looks }
    }

    /// Lines joined with '\n' (each '\n' in the look before it).
    pub(crate) fn join(lines: &[Styled]) -> Styled {
        let mut out = Styled { text: String::new(), looks: Vec::new() };
        for (k, l) in lines.iter().enumerate() {
            if k > 0 {
                out.text.push('\n');
                out.looks.push(out.looks.last().copied().unwrap_or(0));
            }
            out.text.push_str(&l.text);
            out.looks.extend_from_slice(&l.looks);
        }
        out
    }

    /// This text without the whitespace at its ends.
    pub(crate) fn trimmed(&self) -> Styled {
        let start = self.text.len() - self.text.trim_start().len();
        let end = start + self.text.trim().len();
        Styled {
            text: self.text[start..end].to_string(),
            looks: self.looks.get(start..end).unwrap_or_default().to_vec(),
        }
    }

    /// The look of byte `b` (0 past the end).
    pub(crate) fn at(&self, b: usize) -> u16 {
        self.looks.get(b).copied().unwrap_or(0)
    }
}

/// Byte ranges of the words of `text` (its runs of non-whitespace).
pub(crate) fn words(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (b, c) in text.char_indices() {
        match (c.is_whitespace(), start) {
            (true, Some(s)) => {
                out.push(s..b);
                start = None;
            }
            (false, None) => start = Some(b),
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push(s..text.len());
    }
    out
}

/// An edit's old text (its lines joined, `join_ranges`), each line's
/// character range in it, the new text, and how many characters the two
/// share at the start and at the end.
struct Diff {
    old: Vec<char>,
    ranges: Vec<(usize, usize, bool)>,
    new: Vec<char>,
    pre: usize,
    suf: usize,
}

impl Diff {
    fn of(e: &TextEdit) -> Diff {
        let (old, ranges) = join_ranges(e.lines.iter().map(|l| (l.text.as_str(), l.forced)));
        let old: Vec<char> = old.chars().collect();
        let new: Vec<char> = e.text.chars().collect();
        let pre = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let max_suf = old.len().min(new.len()) - pre;
        let suf = old.iter().rev().zip(new.iter().rev()).take(max_suf).take_while(|(a, b)| a == b).count();
        Diff { old, ranges, new, pre, suf }
    }

    /// Where character `i` of the old text is in the new one (None: changed).
    fn place(&self, i: usize) -> Option<usize> {
        if i < self.pre {
            Some(i)
        } else if i >= self.old.len() - self.suf && i < self.old.len() {
            Some(i + self.new.len() - self.old.len())
        } else {
            None
        }
    }
}

/// A line's text with each character's place in the edit's new text.
pub(crate) type PlacedLine = (String, Vec<Option<usize>>);

/// The paragraph's lines with the new text, when the change stays inside
/// one line: that line's new text, the others as they were. None when the
/// change crosses lines (then the paragraph is broken into lines afresh).
/// Unchanged text gives the lines as they are.
#[cfg(test)]
pub(crate) fn local_lines(e: &TextEdit) -> Option<Vec<String>> {
    local_placed(e).map(|lines| lines.into_iter().map(|(t, _)| t).collect())
}

/// [`local_lines`], with each character's place in the new text (None for
/// a hyphen a break added).
pub(crate) fn local_placed(e: &TextEdit) -> Option<Vec<PlacedLine>> {
    let d = Diff::of(e);
    let old_line = |r: &(usize, usize, bool)| -> PlacedLine {
        (d.old[r.0..r.1].iter().collect(), (r.0..r.1).map(|i| d.place(i)).collect())
    };
    let hyphen = |r: &(usize, usize, bool), (mut t, mut at): PlacedLine| {
        if r.2 {
            t.push('-');
            at.push(None);
        }
        (t, at)
    };
    if d.old == d.new {
        return Some(d.ranges.iter().map(|r| hyphen(r, old_line(r))).collect());
    }
    let (a, b) = (d.pre, d.old.len() - d.suf);
    let k = d.ranges.iter().position(|r| r.0 <= a && b <= r.1 && r.1 > r.0)?;
    let delta = d.new.len() as isize - d.old.len() as isize;
    let end = (d.ranges[k].1 as isize + delta) as usize;
    let mid: String = d.new.get(d.ranges[k].0..end)?.iter().collect();
    if mid.contains('\n') || mid.trim().is_empty() {
        return None;
    }
    Some(
        d.ranges
            .iter()
            .enumerate()
            .map(
                |(j, r)| {
                    if j == k {
                        hyphen(r, (mid.clone(), (r.0..end).map(Some).collect()))
                    } else {
                        hyphen(r, old_line(r))
                    }
                },
            )
            .collect(),
    )
}

/// Each of the edit's lines as the file has it, with each character's place
/// in the new text where it is unchanged (spaces before the line, a
/// hyphen dropped by the join and changed letters have none).
pub(crate) fn orig_placed(e: &TextEdit) -> Vec<Vec<Option<usize>>> {
    let d = Diff::of(e);
    e.lines
        .iter()
        .zip(&d.ranges)
        .map(|(o, r)| {
            let lead = o.text.chars().take_while(|c| c.is_whitespace()).count();
            (0..o.text.chars().count())
                .map(|i| i.checked_sub(lead).map(|j| r.0 + j).filter(|&p| p < r.1).and_then(|p| d.place(p)))
                .collect()
        })
        .collect()
}

/// A line set in the file's own font: its words with where they start.
pub(crate) struct OwnLine {
    pub(crate) text: String,
    pub(crate) words: Vec<(f32, OwnWord)>,
}

/// `text`'s words, each cut by look and set in its look.
fn styled_words(text: &Styled, set: &Looks) -> Vec<OwnWord> {
    words(&text.text).into_iter().map(|r| OwnWord::of(text, r, set)).collect()
}

/// Every character of `text` but spaces is in its look's own font.
fn sets(text: &Styled, set: &Looks) -> bool {
    text.text
        .char_indices()
        .all(|(b, c)| c.is_whitespace() || set.own(text.at(b)).is_some_and(|o| o.chars.contains_key(&c)))
}

/// Breaks `text` into lines within the paragraph's width and lines them up
/// as it is aligned. Words are placed one by one, so nothing depends on the
/// font's space or on kerning. `own` is the block's main font (its spaces
/// part the words); each piece is set in its look (`set`). `orig` are the
/// file's lines with their looks.
pub(crate) fn own_layout(
    text: &Styled,
    style: &ParaStyle,
    own: &OwnFont,
    set: &Looks,
    orig: &[OrigLine],
    orig_looks: &[Styled],
    fixed: Option<&[Styled]>,
) -> Option<Vec<OwnLine>> {
    let space = own.space(style.size);
    let justify = style.align == "justify";
    // The spaces after words, each in its look, times `share`.
    let spaced = |words: &[OwnWord], share: f32| -> f32 { set.gaps(words, own, space) * share };
    // The file's own lines must fit again: measured with the font's widths
    // (which producers round), one can come out a little wider than the
    // room it took.
    let mut wider = style.clone();
    if !justify {
        for (k, line) in orig_looks.iter().enumerate() {
            if !sets(line, set) {
                continue;
            }
            let words = styled_words(line, set);
            let natural = words.iter().map(|w| w.width).sum::<f32>() + spaced(&words, 1.0);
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
    // lines did (Word and TeX both do), so unchanged lines break where they
    // did: as a share of each space.
    let tightest = if justify { tightest_space(orig_looks, style, set, space) / space.max(1e-3) } else { 1.0 };
    let mut lines = match fixed {
        // The file's lines, one changed: each must fit as it is.
        Some(fixed) => {
            // A justified line squeezes as hard as it would to save a line,
            // so a change keeps the other lines where they are.
            let tightest = if justify { tightest.min(SQUEEZE) } else { tightest };
            let mut out = Vec::new();
            for (k, t) in fixed.iter().enumerate() {
                let words = styled_words(t, set);
                let first = k == 0 || orig.get(k - 1).is_some_and(|o| o.forced);
                let need = words.iter().map(|w| w.width).sum::<f32>() + spaced(&words, tightest);
                let room = style.width.max(1.0) - if first { style.indent } else { 0.0 };
                // A line with the file's text and looks fitted there: measured with
                // the font's rounded widths it may not seem to.
                let as_file = orig_looks.get(k).is_some_and(|o| o.text == t.text && o.looks == t.looks);
                if need > room + 0.01 && !as_file {
                    return None;
                }
                let last = k + 1 == fixed.len() || orig.get(k).is_some_and(|o| o.forced);
                out.push((words, first, last));
            }
            out
        }
        None => own_break(text, style, own, set, orig, tightest),
    };
    // A line more than the file had would run into what follows: squeeze
    // harder if that saves it.
    if fixed.is_none() && justify && !orig.is_empty() && lines.len() > orig.len() {
        let tight = own_break(text, style, own, set, orig, SQUEEZE);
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
        let natural: f32 = line.iter().map(|w| w.width).sum::<f32>() + spaced(&line, 1.0);
        // Where the line starts, and what each gap gets beyond its space.
        let (start, extra) = match style.align.as_str() {
            "right" => (style.x + width - natural, 0.0),
            "center" => (style.x + (width - natural) / 2.0, 0.0),
            "justify" if gaps > 0.0 && (!last || natural > room) => (style.x + indent, (room - natural) / gaps),
            _ => (style.x + indent, 0.0),
        };
        let mut x = start;
        let mut placed = Vec::new();
        for w in line {
            let next = x + w.width + set.gap(&w, own, space) + extra;
            placed.push((x, w));
            x = next;
        }
        let text = placed.iter().map(|(_, w)| w.text.as_str()).collect::<Vec<_>>().join(" ");
        out.push(OwnLine { text, words: placed });
    }
    Some(out)
}

/// A piece of a word, in one face and one look (an index into the block's
/// looks, `SetBlock::looks`).
#[derive(Clone)]
pub(crate) enum Piece {
    /// Codes in the look's own font, each with the kern after it (a share of the size).
    Own { codes: Vec<(u32, f32)>, look: u16 },
    /// Glyphs shaped in another face at `size` points, in visual order; x
    /// from the piece's start. `rtl`: shaped right to left (its script is).
    Face { font: edits_text::FontId, size: f32, glyphs: Vec<edits_text::Glyph>, width: f32, rtl: bool, look: u16 },
}

impl Piece {
    pub(crate) fn look(&self) -> u16 {
        match self {
            Piece::Own { look, .. } | Piece::Face { look, .. } => *look,
        }
    }
}

/// A word set in the file's own font, with the letters it lacks in other
/// faces: its pieces, each with where it starts from the word's start.
#[derive(Clone)]
pub(crate) struct OwnWord {
    pub(crate) text: String,
    /// The look of each byte of `text`.
    pub(crate) looks: Vec<u16>,
    pub(crate) pieces: Vec<(f32, Piece)>,
    pub(crate) width: f32,
    /// (byte offset in `text`, x from the word's start) at each cluster
    /// boundary, the word's end included; in logical order. In a piece
    /// set right to left a cluster starts at its right edge.
    pub(crate) edges: Vec<(usize, f32)>,
    /// The look of the space after the word in the text, when one follows.
    pub(crate) space: Option<u16>,
}

impl OwnWord {
    /// The word at bytes `r` of `text`, with the look of the space after it.
    fn of(text: &Styled, r: Range<usize>, set: &Looks) -> OwnWord {
        let mut w = OwnWord::new(&text.text[r.clone()], &text.looks[r.clone()], set);
        w.space = (r.end < text.text.len()).then(|| text.at(r.end));
        w
    }

    /// A word cut where its look changes (`looks`, one per byte), then where
    /// the look's fallback chain changes face. Each piece is set at its
    /// look's size. Letters of the file's font take the page's ligatures
    /// where they fit, then go one by one, kerned as the page kerns them;
    /// there is no kern across a piece's end. The others are shaped in their
    /// face, scaled to match.
    pub(crate) fn new(text: &str, looks: &[u16], set: &Looks) -> OwnWord {
        let mut pieces = Vec::new();
        let mut edges: Vec<(usize, f32)> = Vec::new();
        // Grapheme starts: the caret stops at no other place in own codes.
        let graphemes: Vec<usize> = edits_text::clusters(text).into_iter().map(|r| r.start).collect();
        let look_at = |b: usize| looks.get(b).copied().unwrap_or(0);
        let mut x = 0.0;
        let mut seg = 0;
        while seg < text.len() {
            let look = look_at(seg);
            let mut end = seg;
            while end < text.len() && look_at(end) == look {
                end += 1;
            }
            while !text.is_char_boundary(end) {
                end += 1;
            }
            let Some(fonts) = set.fonts.get(look as usize) else { break };
            let size = set.size(look);
            let h_scale = set.h_scale(look);
            let seg_text = &text[seg..end];
            for run in fonts.runs(seg_text) {
                let part = &seg_text[run.range.clone()];
                let base = seg + run.range.start;
                let (piece, width) = match fonts.face(run.source) {
                    FaceRef::Face { id, .. } => {
                        let size = size * run.scale;
                        let rtl = right_to_left(part);
                        let (mut glyphs, width) = edits_text::shape_text(part, rtl, size, id);
                        let width = width * h_scale;
                        for g in &mut glyphs {
                            g.x *= h_scale;
                            g.h_scale = h_scale;
                        }
                        // Each cluster's left and right edges, by its start.
                        let mut spans: std::collections::BTreeMap<usize, (f32, f32)> = Default::default();
                        for g in &glyphs {
                            let adv = edits_text::advance(g.font, g.id) * size * g.scale * h_scale;
                            let e = spans.entry(g.cluster).or_insert((f32::MAX, f32::MIN));
                            e.0 = e.0.min(g.x);
                            e.1 = e.1.max(g.x + adv);
                        }
                        edges.push((base, x + if rtl { width } else { 0.0 }));
                        for (&c, &(x0, x1)) in spans.iter().filter(|&(&c, _)| c > 0) {
                            edges.push((base + c, x + if rtl { x1 } else { x0 }));
                        }
                        edges.push((base + part.len(), x + if rtl { 0.0 } else { width }));
                        (Piece::Face { font: id, size, glyphs, width, rtl, look }, width)
                    }
                    FaceRef::Own(own) => {
                        let placed = own_codes_at(part, &own);
                        let mut at = x;
                        edges.push((base, x));
                        for &(c, kern, start) in &placed {
                            if start > 0 && graphemes.binary_search(&(base + start)).is_ok() {
                                edges.push((base + start, at));
                            }
                            at += set.advance(look, &own, c) + kern * size;
                        }
                        edges.push((base + part.len(), at));
                        let codes: Vec<(u32, f32)> = placed.iter().map(|&(c, k, _)| (c, k)).collect();
                        (Piece::Own { codes, look }, at - x)
                    }
                };
                pieces.push((x, piece));
                x += width;
            }
            seg = end;
        }
        edges.dedup();
        OwnWord { text: text.to_string(), looks: looks.to_vec(), pieces, width: x, edges, space: None }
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

/// Greedy line breaking with spaces of at least `tightest` of each word's
/// space (`Looks::gap`); the first line
/// is shorter by the indent. A word the file broke with a hyphen at a
/// line's end may be broken at the same place again.
pub(crate) fn own_break(
    text: &Styled,
    style: &ParaStyle,
    own: &OwnFont,
    set: &Looks,
    orig: &[OrigLine],
    tightest: f32,
) -> Vec<BrokenLine> {
    let width = style.width.max(1.0);
    let breaks = hyphen_points(orig);
    let hyphen = own.chars.contains_key(&'-');
    let mut out: Vec<BrokenLine> = Vec::new();
    let mut at = 0;
    for para in text.text.split('\n') {
        let base = at;
        at += para.len() + 1;
        let mut queue: std::collections::VecDeque<OwnWord> =
            words(para).into_iter().map(|r| OwnWord::of(text, base + r.start..base + r.end, set)).collect();
        let mut cur: Vec<OwnWord> = Vec::new();
        let mut used = 0.0;
        let mut first = true;
        let space = own.space(style.size);
        while let Some(w) = queue.pop_front() {
            let room = width - if first { style.indent } else { 0.0 };
            let gap = cur.last().map_or(0.0, |p: &OwnWord| set.gap(p, own, space) * tightest);
            let need = if cur.is_empty() { w.width } else { used + gap + w.width };
            if cur.is_empty() || need <= room + 0.01 {
                used = need;
                cur.push(w);
                continue;
            }
            // Broken where the file broke it, if the first part fits.
            if hyphen && let Some(&at) = breaks.get(&w.text) {
                let cut = w.text.char_indices().nth(at).map_or(w.text.len(), |(b, _)| b);
                let mut head_looks = w.looks[..cut].to_vec();
                head_looks.push(head_looks.last().copied().unwrap_or(0));
                let head = OwnWord::new(&format!("{}-", &w.text[..cut]), &head_looks, set);
                if used + gap + head.width <= room + 0.01 {
                    cur.push(head);
                    let mut tail = OwnWord::new(&w.text[cut..], &w.looks[cut..], set);
                    tail.space = w.space;
                    queue.push_front(tail);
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
/// lines (all but the last), measured in their looks' own fonts; a normal
/// space when none was narrower.
pub(crate) fn tightest_space(orig: &[Styled], style: &ParaStyle, set: &Looks, space: f32) -> f32 {
    let mut tightest = space;
    for (k, line) in orig.iter().enumerate().take(orig.len().saturating_sub(1)) {
        let words = words(&line.text);
        if words.len() < 2 || !sets(line, set) {
            continue;
        }
        let ink: f32 = words
            .iter()
            .flat_map(|r| line.text[r.clone()].char_indices().map(move |(b, c)| (r.start + b, c)))
            .filter_map(|(b, c)| {
                let l = line.at(b);
                let own = set.own(l)?;
                own.chars.get(&c).map(|&code| set.advance(l, own, code))
            })
            .sum();
        let room = style.width - if k == 0 { style.indent } else { 0.0 };
        let gap = (room - ink) / (words.len() - 1) as f32;
        tightest = tightest.min(gap - 0.01);
    }
    tightest.max(space * SHRINK)
}
