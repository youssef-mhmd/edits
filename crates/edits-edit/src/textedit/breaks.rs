//! Breaking new text into lines in the file's own font, keeping the file's
//! breaks where it can.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use super::fonts::own::{OwnFont, OwnShaped};
use super::fonts::{FaceRef, FontResolver};
use super::read::join_ranges;
use super::spans::RunLook;
use crate::session::{OrigLine, ParaStyle, TextEdit};

/// The looks a block is set in (`SetBlock::looks`), each with its
/// fallback chain; a look is named by its index (`u16`).
pub(crate) struct Looks<'a> {
    pub(crate) looks: &'a [RunLook],
    pub(crate) fonts: &'a [FontResolver],
    /// The paragraph reads right to left: a word of the file's codes is put
    /// in visual order at that level.
    pub(crate) rtl: bool,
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

    /// A space in look `l`: its own font's (else `own`'s), at its size and
    /// scale; in a right-to-left paragraph a blank space glyph counts too.
    pub(crate) fn space(&self, l: u16, own: &OwnFont) -> f32 {
        let o = self.own(l).map_or(own, |o| o.as_ref());
        match o.space_code(self.rtl) {
            Some(c) => self.advance(l, o, c),
            None => 0.25 * self.size(l) * self.h_scale(l),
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

/// A line set in the file's own font: its words in logical order, each
/// with where its left edge is.
pub(crate) struct OwnLine {
    pub(crate) text: String,
    pub(crate) words: Vec<(f32, OwnWord)>,
    /// The paragraph reads right to left: the line starts at the right.
    pub(crate) rtl: bool,
    /// In a line put in visual order (right to left, or holding Arabic):
    /// the gap the space after each word takes, its left edge and width
    /// (None after the last). Empty in a line set left to right word by
    /// word, whose spaces end their words.
    pub(crate) spaces: Vec<Option<(f32, f32)>>,
}

/// The line is put in visual order with the bidi algorithm: the paragraph
/// reads right to left, or the line holds Arabic.
fn needs_bidi(rtl: bool, words: &[OwnWord]) -> bool {
    rtl || words.iter().any(|w| w.text.chars().any(|c| edits_text::script_of(c) == edits_text::Script::Arabic))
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
    let space = own.space(style.size, style.rtl);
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
        if needs_bidi(style.rtl, &line) {
            out.push(bidi_line(line, style, own, set, space, (indent, room, natural, last)));
            continue;
        }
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
        out.push(OwnLine { text, words: placed, rtl: false, spaces: Vec::new() });
    }
    Some(out)
}

/// A line's words (logical order) placed in visual order: the words and
/// the spaces between them take their levels from the bidi algorithm at the
/// paragraph's level, so a Latin word or a number in Arabic keeps its own
/// order, and Arabic words in a Latin line come right to left. A
/// right-to-left line starts at the right edge less the indent; the
/// alignments are those of a left-to-right line mirrored. `fit`: the
/// line's indent, room, natural width and whether it ends a paragraph.
fn bidi_line(
    line: Vec<OwnWord>,
    style: &ParaStyle,
    own: &OwnFont,
    set: &Looks,
    space: f32,
    fit: (f32, f32, f32, bool),
) -> OwnLine {
    use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};
    let (indent, room, natural, last) = fit;
    let width = style.width.max(1.0);
    let gaps = line.len().saturating_sub(1) as f32;
    let justify = style.align == "justify" && gaps > 0.0 && (!last || natural > room);
    let extra = if justify { (room - natural) / gaps } else { 0.0 };
    let start = if style.rtl {
        match style.align.as_str() {
            "left" => style.x,
            "center" => style.x + (width - natural) / 2.0,
            _ => style.x + width - indent - (natural + extra * gaps),
        }
    } else {
        match style.align.as_str() {
            "right" => style.x + width - natural,
            "center" => style.x + (width - natural) / 2.0,
            _ => style.x + indent,
        }
    };
    let text = line.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
    let para = if style.rtl { Level::rtl() } else { Level::ltr() };
    let info = BidiInfo::new(&text, Some(para));
    let level = |b: usize| info.levels.get(b).copied().unwrap_or(para);
    // Words and the spaces after them: (word, is the space, width, level).
    let mut items: Vec<(usize, bool, f32, Level)> = Vec::with_capacity(line.len() * 2);
    let mut b = 0;
    for (k, w) in line.iter().enumerate() {
        // A word's level is its first strong letter's (its marks and brackets follow it).
        let strong = w
            .text
            .char_indices()
            .find(|&(_, c)| matches!(bidi_class(c), BidiClass::L | BidiClass::R | BidiClass::AL))
            .map_or(0, |(i, _)| i);
        items.push((k, false, w.width, level(b + strong)));
        b += w.text.len();
        if k + 1 < line.len() {
            items.push((k, true, set.gap(w, own, space) + extra, level(b)));
            b += 1;
        }
    }
    let levels: Vec<Level> = items.iter().map(|i| i.3).collect();
    let mut xs = vec![0.0; line.len()];
    let mut spaces = vec![None; line.len()];
    let mut x = start;
    for i in BidiInfo::reorder_visual(&levels) {
        let (k, is_space, w, _) = items[i];
        if is_space {
            spaces[k] = Some((x, w));
        } else {
            xs[k] = x;
        }
        x += w;
    }
    OwnLine { text, words: xs.into_iter().zip(line).collect(), rtl: style.rtl, spaces }
}

/// A piece of a word, in one face and one look (an index into the block's
/// looks, `SetBlock::looks`).
#[derive(Clone)]
pub(crate) enum Piece {
    /// Glyphs in the look's own font, in visual order. `actual`: the text
    /// the piece is written with as /ActualText, when its codes do not
    /// read back as it.
    Own { glyphs: Vec<OwnGlyph>, actual: Option<String>, look: u16 },
    /// Glyphs shaped in another face at `size` points, in visual order; x
    /// from the piece's start. `rtl`: shaped right to left (its script is).
    Face { font: edits_text::FontId, size: f32, glyphs: Vec<edits_text::Glyph>, width: f32, rtl: bool, look: u16 },
}

/// A glyph of an own-font piece: its code, its origin from the piece's
/// start on its baseline (points), and the kern after it (a share of the
/// size), which the writer gives as a TJ number when the next glyph
/// follows on.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OwnGlyph {
    pub(crate) code: u32,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) kern: f32,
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
    /// (byte offset in `text`, x from the word's start, whether the
    /// cluster starting there reads right to left) at each cluster
    /// boundary, each piece's end and the word's end included; in logical
    /// order. A cluster read right to left starts at its right edge. Where
    /// a piece ends and the next starts at one byte, the start comes last.
    pub(crate) edges: Vec<(usize, f32, bool)>,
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
    /// look's size. Arabic in the file's font is set from the forms the
    /// page shows (`OwnFont::shape`), right to left, kerned between letter
    /// bodies as the page kerns them; a piece of an Arabic word cut by a
    /// look keeps the joins across the cut. Other letters of the file's font
    /// take the page's ligatures where they fit, then go one by one, kerned;
    /// there is no kern across a piece's end. The others are shaped in their
    /// face, scaled to match. The pieces of a right-to-left word are put in
    /// visual order.
    pub(crate) fn new(text: &str, looks: &[u16], set: &Looks) -> OwnWord {
        let mut pieces = Vec::new();
        let mut widths: Vec<f32> = Vec::new();
        // Each piece's first byte and its first edge in `edges`.
        let mut starts: Vec<(usize, usize)> = Vec::new();
        let mut edges: Vec<(usize, f32, bool)> = Vec::new();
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
            // A piece of a word cut by a look: between zero-width joiners
            // where its letters join across the cut, so its forms are the
            // word's.
            let (lead, trail) = joins_across(text, seg, end);
            let wrapped: std::borrow::Cow<str> = if lead || trail {
                let zwj = |on: bool| if on { "\u{200D}" } else { "" };
                format!("{}{seg_text}{}", zwj(lead), zwj(trail)).into()
            } else {
                seg_text.into()
            };
            let shift = if lead { '\u{200D}'.len_utf8() } else { 0 };
            for run in fonts.runs(&wrapped) {
                let r0 = run.range.start.saturating_sub(shift).min(seg_text.len());
                let r1 = run.range.end.saturating_sub(shift).min(seg_text.len());
                if r1 <= r0 {
                    continue;
                }
                let part = &seg_text[r0..r1];
                let base = seg + r0;
                starts.push((base, edges.len()));
                let (piece, width) = match fonts.face(run.source) {
                    FaceRef::Face { id, .. } => {
                        face_piece(part, (id, size * run.scale, h_scale, look), (x, base), &mut edges)
                    }
                    FaceRef::Own(own) if part.chars().any(edits_text::joins) => {
                        let shaped_text = &wrapped[run.range.clone()];
                        match own.shape(shaped_text) {
                            Some(sh) => {
                                // A byte of the shaped text as one of `part`.
                                let at = |b: usize| (run.range.start + b).saturating_sub(shift).clamp(r0, r1) - r0;
                                shaped_piece(&sh, part, &at, &own, set, look, (x, base), &mut edges)
                            }
                            // The forms said yes and now say no (they never
                            // should): shaped by a face, never unshaped.
                            None => {
                                face_piece(part, (fonts.fallback_face(), size, h_scale, look), (x, base), &mut edges)
                            }
                        }
                    }
                    FaceRef::Own(own) => {
                        let mut placed = own_codes_at(part, &own);
                        // Right to left, codes reordered: each with whether it reads so.
                        let back = if set.rtl { visual_codes(part, &mut placed, &own) } else { Vec::new() };
                        let mut at = x;
                        let first = edges.len();
                        edges.push((base, x, false));
                        let mut glyphs = Vec::with_capacity(placed.len());
                        for (i, &(code, kern, start)) in placed.iter().enumerate() {
                            let adv = set.advance(look, &own, code);
                            let rtl = back.get(i) == Some(&true);
                            let edge = if rtl { at + adv } else { at };
                            if (start > 0 || !back.is_empty()) && graphemes.binary_search(&(base + start)).is_ok() {
                                edges.push((base + start, edge, rtl));
                            }
                            glyphs.push(OwnGlyph { code, x: at - x, y: 0.0, kern });
                            at += adv + kern * size;
                        }
                        if back.is_empty() {
                            edges.push((base + part.len(), at, false));
                        } else {
                            // In logical order: the start is its first code's edge.
                            edges.remove(first);
                            edges[first..].sort_by_key(|e| e.0);
                            // The end: where the logically last code ends.
                            let last = (0..placed.len()).max_by_key(|&i| placed[i].2).unwrap_or(0);
                            let g = &glyphs[last];
                            let end = if back[last] { x + g.x } else { x + g.x + set.advance(look, &own, g.code) };
                            edges.push((base + part.len(), end, false));
                        }
                        (Piece::Own { glyphs, actual: None, look }, at - x)
                    }
                };
                pieces.push((x, piece));
                widths.push(width);
                x += width;
            }
            seg = end;
        }
        if pieces.len() > 1 && right_to_left(text) {
            visual_pieces(text, &mut pieces, &widths, &starts, &mut edges);
        }
        edges.dedup();
        OwnWord { text: text.to_string(), looks: looks.to_vec(), pieces, width: x, edges, space: None }
    }
}

/// Whether the letters of `text` join across `seg` and `end` (look cuts
/// inside the word): before `seg` when the letter there joins the next,
/// after `end` when the one there joins the one before (marks between
/// skipped).
fn joins_across(text: &str, seg: usize, end: usize) -> (bool, bool) {
    use super::fonts::forms::{Joining, joining};
    if !text.chars().any(edits_text::joins) {
        return (false, false);
    }
    let solid = |c: &char| joining(*c) != Joining::Transparent;
    let before = text[..seg].chars().rev().find(solid).map(joining);
    let after = text[end..].chars().find(solid).map(joining);
    let first = text[seg..end].chars().find(solid).map(joining);
    let last = text[seg..end].chars().rev().find(solid).map(joining);
    let lead = matches!(before, Some(Joining::Dual | Joining::Causing))
        && matches!(first, Some(Joining::Dual | Joining::Right | Joining::Causing));
    let trail = matches!(after, Some(Joining::Dual | Joining::Right | Joining::Causing))
        && matches!(last, Some(Joining::Dual | Joining::Causing));
    (lead, trail)
}

/// `part` shaped in face `id` at `size` (with horizontal scale `h_scale`)
/// in `look`, from `x` in the word; its edges (from byte `base`) go into
/// `edges`.
fn face_piece(
    part: &str,
    (id, size, h_scale, look): (edits_text::FontId, f32, f32, u16),
    (x, base): (f32, usize),
    edges: &mut Vec<(usize, f32, bool)>,
) -> (Piece, f32) {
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
    edges.push((base, x + if rtl { width } else { 0.0 }, rtl));
    for (&c, &(x0, x1)) in spans.iter().filter(|&(&c, _)| c > 0) {
        edges.push((base + c, x + if rtl { x1 } else { x0 }, rtl));
    }
    edges.push((base + part.len(), x + if rtl { 0.0 } else { width }, false));
    (Piece::Face { font: id, size, glyphs, width, rtl, look }, width)
}

/// A word shaped from the page's forms (`sh`, for `part`; `at` takes a
/// byte of the shaped text to one of `part`) as an own-font piece in
/// `look`, from `x` in the word. Kerns go between letter bodies next to
/// each other, never to marks or dots; the glyphs after a kern move with
/// it. Each cluster's edge where it starts (its right edge when it reads
/// right to left) goes into `edges`, from byte `base`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn shaped_piece(
    sh: &OwnShaped,
    part: &str,
    at: &dyn Fn(usize) -> usize,
    own: &OwnFont,
    set: &Looks,
    look: u16,
    (x, base): (f32, usize),
    edges: &mut Vec<(usize, f32, bool)>,
) -> (Piece, f32) {
    use unicode_bidi::{BidiClass, bidi_class};
    let size = set.size(look);
    let sx = size * set.h_scale(look);
    let mut glyphs: Vec<OwnGlyph> = Vec::with_capacity(sh.shaped.glyphs.len());
    // Each body's place (a share of the size) and the kerns up to it.
    let mut bodies: Vec<(f32, f32)> = Vec::new();
    let mut off = 0.0;
    let mut prev_body: Option<usize> = None;
    for g in &sh.shaped.glyphs {
        if g.body {
            if let Some(p) = prev_body {
                let k = own.kerns.get(&(glyphs[p].code, g.code)).copied().unwrap_or(0.0);
                if k != 0.0 {
                    glyphs[p].kern = k;
                    off += k * size;
                }
            }
            prev_body = Some(glyphs.len());
            bodies.push((g.x, off));
        }
        glyphs.push(OwnGlyph { code: g.code, x: g.x * sx + off, y: g.y * size, kern: 0.0 });
    }
    let off_at = |s: f32| bodies.iter().take_while(|b| b.0 <= s + 1e-5).last().map_or(0.0, |b| b.1);
    let place = |s: f32| x + s * sx + off_at(s);
    let mut clusters = sh.shaped.edges.clone();
    clusters.sort_by_key(|e| e.0);
    let ltr = |b: usize| {
        part[at(b)..]
            .chars()
            .next()
            .is_some_and(|c| matches!(bidi_class(c), BidiClass::L | BidiClass::EN | BidiClass::AN))
    };
    let mut end = x;
    for &(b, x0, x1) in &clusters {
        let rtl = !ltr(b);
        let (from, to) = if rtl { (x1, x0) } else { (x0, x1) };
        edges.push((base + at(b), place(from), rtl));
        end = place(to);
    }
    if clusters.is_empty() {
        edges.push((base, x, false));
    }
    let width = sh.shaped.advance * sx + off;
    if clusters.is_empty() {
        end = x + width;
    }
    edges.push((base + part.len(), end, false));
    let actual = (!sh.reads_back).then(|| part.to_string());
    (Piece::Own { glyphs, actual, look }, width)
}

/// The pieces of right-to-left word `text` (in logical order, placed one
/// after another) put in visual order, each keeping its own glyph order;
/// their edges move with them. `starts`: each piece's first byte and first
/// edge.
fn visual_pieces(
    text: &str,
    pieces: &mut [(f32, Piece)],
    widths: &[f32],
    starts: &[(usize, usize)],
    edges: &mut [(usize, f32, bool)],
) {
    use unicode_bidi::{BidiInfo, Level};
    let info = BidiInfo::new(text, Some(Level::rtl()));
    let levels: Vec<Level> = starts.iter().map(|&(b, _)| info.levels.get(b).copied().unwrap_or(Level::rtl())).collect();
    let mut at = 0.0;
    let mut moved = vec![0.0; pieces.len()];
    for i in BidiInfo::reorder_visual(&levels) {
        moved[i] = at;
        at += widths[i];
    }
    for (i, p) in pieces.iter_mut().enumerate() {
        let d = moved[i] - p.0;
        let end = starts.get(i + 1).map_or(edges.len(), |s| s.1);
        for e in &mut edges[starts[i].1..end] {
            e.1 += d;
        }
        p.0 = moved[i];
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

/// Codes of `text` (`own_codes_at`, logical order) put in visual order in
/// a right-to-left paragraph: a number with an Arabic comma after it, a
/// bracket alone. Codes at a right-to-left level are reversed, brackets
/// mirrored (when the font has the mirrored one); kerns follow the new
/// order. Gives whether each code (in the new order) reads right to left;
/// empty when nothing changed (a Latin word, a number).
fn visual_codes(text: &str, codes: &mut Vec<(u32, f32, usize)>, own: &OwnFont) -> Vec<bool> {
    use unicode_bidi::{BidiInfo, Level};
    if codes.is_empty() {
        return Vec::new();
    }
    let info = BidiInfo::new(text, Some(Level::rtl()));
    let levels: Vec<Level> = codes.iter().map(|c| info.levels.get(c.2).copied().unwrap_or(Level::rtl())).collect();
    if levels.iter().all(|l| l.is_ltr()) && levels.windows(2).all(|w| w[0] == w[1]) {
        return Vec::new();
    }
    let order = BidiInfo::reorder_visual(&levels);
    let mut out: Vec<(u32, f32, usize)> = Vec::with_capacity(codes.len());
    let mut back = Vec::with_capacity(codes.len());
    for i in order {
        let (mut code, _, start) = codes[i];
        if levels[i].is_rtl() {
            let ch = text[start..].chars().next().unwrap_or(' ');
            let m = crate::content::layout::mirror(ch);
            if m != ch
                && let Some(&c) = own.chars.get(&m)
            {
                code = c;
            }
        }
        out.push((code, 0.0, start));
        back.push(levels[i].is_rtl());
    }
    for k in 1..out.len() {
        out[k - 1].1 = own.kerns.get(&(out[k - 1].0, out[k].0)).copied().unwrap_or(0.0);
    }
    *codes = out;
    back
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
        let space = own.space(style.size, style.rtl);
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
        // Joined letters take their forms' widths: the words as set.
        let shaped = line.text.chars().any(edits_text::joins);
        let ink: f32 = if shaped {
            styled_words(line, set).iter().map(|w| w.width).sum()
        } else {
            words
                .iter()
                .flat_map(|r| line.text[r.clone()].char_indices().map(move |(b, c)| (r.start + b, c)))
                .filter_map(|(b, c)| {
                    let l = line.at(b);
                    let own = set.own(l)?;
                    own.chars.get(&c).map(|&code| set.advance(l, own, code))
                })
                .sum()
        };
        let room = style.width - if k == 0 { style.indent } else { 0.0 };
        let gap = (room - ink) / (words.len() - 1) as f32;
        tightest = tightest.min(gap - 0.01);
    }
    tightest.max(space * SHRINK)
}
