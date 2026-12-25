//! Which of the file's lines a change keeps: the edit's old and new text
//! compared (`Diff`), the file's lines with the new text when the change
//! stays inside one of them (`local_placed`), each with its bytes in the
//! new text, and text with a look for each byte (`Styled`).

use std::ops::Range;

use super::read::join_ranges;
use crate::session::TextEdit;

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

/// One of the file's lines kept as a line with the new text: its text with
/// each character's place in the new text, its bytes in the new text, and
/// whether a break added a hyphen to it (the text ends in it, the bytes do
/// not hold it).
pub(crate) struct LocalLine {
    pub(crate) text: String,
    pub(crate) places: Vec<Option<usize>>,
    pub(crate) range: Range<usize>,
    pub(crate) hyphen: bool,
}

/// A line of the file kept, with its looks: see [`LocalLine`].
pub(crate) struct FixedLine {
    pub(crate) styled: Styled,
    pub(crate) range: Range<usize>,
    pub(crate) hyphen: bool,
}

/// The paragraph's lines with the new text, when the change stays inside
/// one line: that line's new text, the others as they were. None when the
/// change crosses lines (then the paragraph is broken into lines afresh).
/// Unchanged text gives the lines as they are.
#[cfg(test)]
pub(crate) fn local_lines(e: &TextEdit) -> Option<Vec<String>> {
    local_placed(e).map(|lines| lines.into_iter().map(|l| l.text).collect())
}

/// [`local_lines`], with each character's place in the new text (None for
/// a hyphen a break added) and each line's bytes in it.
pub(crate) fn local_placed(e: &TextEdit) -> Option<Vec<LocalLine>> {
    let d = Diff::of(e);
    // The byte of each character of the new text, and its end.
    let bytes: Vec<usize> = e.text.char_indices().map(|(b, _)| b).chain([e.text.len()]).collect();
    let byte = |c: usize| bytes.get(c).copied().unwrap_or(e.text.len());
    // Line `r` (`n` characters from new character `start`) as a `LocalLine`.
    let local = |r: &(usize, usize, bool), (text, places): PlacedLine, start: usize, n: usize| LocalLine {
        text,
        places,
        range: byte(start)..byte(start + n),
        hyphen: r.2,
    };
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
        return Some(d.ranges.iter().map(|r| local(r, hyphen(r, old_line(r)), r.0, r.1 - r.0)).collect());
    }
    let (a, b) = (d.pre, d.old.len() - d.suf);
    let k = d.ranges.iter().position(|r| r.0 <= a && b <= r.1 && r.1 > r.0)?;
    let delta = d.new.len() as isize - d.old.len() as isize;
    let end = (d.ranges[k].1 as isize + delta) as usize;
    let mid: String = d.new.get(d.ranges[k].0..end)?.iter().collect();
    if mid.contains('\n') || mid.trim().is_empty() {
        return None;
    }
    // Lines before the changed one keep their places; those after it move
    // by the change's length.
    Some(
        d.ranges
            .iter()
            .enumerate()
            .map(|(j, r)| match j.cmp(&k) {
                std::cmp::Ordering::Equal => {
                    local(r, hyphen(r, (mid.clone(), (r.0..end).map(Some).collect())), r.0, end - r.0)
                }
                std::cmp::Ordering::Less => local(r, hyphen(r, old_line(r)), r.0, r.1 - r.0),
                std::cmp::Ordering::Greater => {
                    local(r, hyphen(r, old_line(r)), (r.0 as isize + delta) as usize, r.1 - r.0)
                }
            })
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
