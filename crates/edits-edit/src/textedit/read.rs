//! A page's paragraphs with their style, lines and whether they can be edited.

use std::collections::HashMap;

use super::fonts::installed::{arabic_family, arabic_family_words, family_for, family_without_arabic};
use super::spans::{LookPaint, RunLook, Span, from_chars, look_of_style};
use crate::content::layout::{Align, GlyphRef, Layout, Line};
use crate::content::{Element, PageContent, Paint, StreamId, TextRun};
use crate::session::{OrigLine, ParaLine, ParaStyle, Paragraph, span_views};
use edits_text::script::{MarkSet, is_mark};

/// A font as paragraphs tell them apart: its name, bold and italic.
type FontKey = (String, bool, bool);

/// Each font's words of joining scripts drawn wholly in it on a page (each
/// once), and how many ems wide they are together.
type FontWords = HashMap<FontKey, (Vec<String>, f32)>;

/// The page's words in each font (`FontWords`): a word counts when all its
/// glyphs are in one font at one size; its width is its glyphs' extent.
fn font_words(c: &PageContent, lay: &Layout) -> FontWords {
    let mut seen: HashMap<FontKey, (std::collections::BTreeMap<String, f32>,)> = HashMap::new();
    for line in &lay.lines {
        if line.invisible || (line.dir[0] - 1.0).abs() > 1e-3 {
            continue;
        }
        let text = &line.logical;
        let mut at = 0;
        for word in text.split(char::is_whitespace) {
            let start = text[at..].find(word).map_or(at, |k| at + k);
            let end = start + word.len();
            at = end;
            if word.is_empty() || !word.chars().any(super::fonts::forms::is_joining_letter) {
                continue;
            }
            let units: Vec<_> = line.units.iter().filter(|u| u.range.start < end && u.range.end > start).collect();
            if units.is_empty()
                || units.iter().any(|u| u.range.start < start || u.range.end > end || u.glyphs.is_empty())
            {
                continue;
            }
            let mut font: Option<(FontKey, f32)> = None;
            let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
            let mut whole = true;
            for &j in units.iter().flat_map(|u| u.glyphs.iter()) {
                let Some(r) = line.glyphs.get(j) else {
                    whole = false;
                    break;
                };
                let Some(Element::Text(run)) = c.elements.get(r.el) else {
                    whole = false;
                    break;
                };
                let Some(g) = run.glyphs.get(r.g) else {
                    whole = false;
                    break;
                };
                let k = (run.font.name.clone(), run.font.bold, run.font.italic);
                match &font {
                    None => font = Some((k, run.size)),
                    Some((f, size)) if *f == k && (*size - run.size).abs() < 1e-3 => {}
                    _ => {
                        whole = false;
                        break;
                    }
                }
                lo = lo.min(g.x);
                hi = hi.max(g.x + g.adv);
            }
            let Some((k, size)) = font.filter(|_| whole && hi > lo && lo.is_finite()) else { continue };
            if size > 0.0 && size.is_finite() {
                seen.entry(k).or_default().0.entry(word.to_string()).or_insert((hi - lo) / size);
            }
        }
    }
    seen.into_iter().map(|(k, (words,))| (k, sample_words(words))).collect()
}

/// At most this many words of a font are measured for its family: the fit
/// is a ratio, so more words add nothing but time.
const SAMPLE_WORDS: usize = 200;

/// A font's words for `font_words`: the `SAMPLE_WORDS` longest (most
/// characters, then in text order), and how many ems wide they are together.
fn sample_words(words: std::collections::BTreeMap<String, f32>) -> (Vec<String>, f32) {
    let mut words: Vec<(String, f32)> = words.into_iter().collect();
    if words.len() > SAMPLE_WORDS {
        // Stable: equal lengths stay in text order.
        words.sort_by_key(|(w, _)| std::cmp::Reverse(w.chars().count()));
        words.truncate(SAMPLE_WORDS);
        words.sort_by(|a, b| a.0.cmp(&b.0));
    }
    let em = words.iter().map(|w| w.1).sum();
    (words.into_iter().map(|w| w.0).collect(), em)
}

/// Reads the looks of a paragraph's glyphs, each kept once.
struct LookReader<'a> {
    c: &'a PageContent,
    /// For `arabic_family`: the paragraph reads right to left, and its
    /// longest line's text, size and width.
    rtl: bool,
    sample: &'a str,
    size: f32,
    width: f32,
    /// The page's words in each font, and the families read from them
    /// (one per font for the whole page).
    page_words: &'a FontWords,
    page_families: &'a std::cell::RefCell<HashMap<FontKey, (String, bool)>>,
    families: HashMap<FontKey, (String, bool)>,
    /// Each font's first glyph in the paragraph: the looks' `own`.
    owns: HashMap<FontKey, Option<[u32; 3]>>,
    looks: Vec<RunLook>,
    /// A run's look at a rise (its bits): an index into `looks`.
    seen: HashMap<(usize, u32), usize>,
}

impl<'a> LookReader<'a> {
    fn new(
        c: &'a PageContent,
        rtl: bool,
        (sample, size, width): (&'a str, f32, f32),
        page_words: &'a FontWords,
        page_families: &'a std::cell::RefCell<HashMap<FontKey, (String, bool)>>,
    ) -> Self {
        LookReader {
            c,
            rtl,
            sample,
            size,
            width,
            page_words,
            page_families,
            families: HashMap::new(),
            owns: HashMap::new(),
            looks: Vec::new(),
            seen: HashMap::new(),
        }
    }

    /// The installed family a font is set in, and whether it is the same font.
    fn family(&mut self, name: &str, bold: bool, italic: bool) -> (String, bool) {
        let k = (name.to_string(), bold, italic);
        if let Some(f) = self.families.get(&k) {
            return f.clone();
        }
        let f = if self.rtl {
            match family_without_arabic(name) {
                Some(family) => (family, true),
                // By the font's own words on the page: a family does not
                // change because other words on a line changed font.
                None => match self.page_words.get(&k).filter(|(w, em)| !w.is_empty() && *em > 0.0) {
                    Some((words, em)) => {
                        let found = self.page_families.borrow().get(&k).cloned();
                        found.unwrap_or_else(|| {
                            let f = arabic_family_words(name, bold, italic, words, *em);
                            self.page_families.borrow_mut().insert(k.clone(), f.clone());
                            f
                        })
                    }
                    None => arabic_family(name, bold, italic, self.sample, self.size, self.width),
                },
            }
        } else {
            family_for(name)
        };
        self.families.insert(k, f.clone());
        f
    }

    /// `look` kept once: its index.
    fn push(&mut self, look: RunLook) -> usize {
        match self.looks.iter().position(|l| *l == look) {
            Some(k) => k,
            None => {
                self.looks.push(look);
                self.looks.len() - 1
            }
        }
    }

    /// The look of glyph `j` of `line` (None: not text).
    fn glyph(&mut self, line: &Line, j: usize) -> Option<usize> {
        let r = *line.glyphs.get(j)?;
        let Some(Element::Text(run)) = self.c.elements.get(r.el) else { return None };
        let g = run.glyphs.get(r.g)?;
        // Arabic letters and marks move up and down as they join (cursive
        // attachment, stacked forms): that is shaping, not a rise. A joined
        // letter takes its word's rise, the middle of its letters' offsets,
        // so a few letters moved by shaping do not count but a raised word
        // does.
        let rise = if g.text.chars().any(joins) { self.word_rise(line, j) } else { rise(line, g.x, g.y) };
        if let Some(&k) = self.seen.get(&(r.el, rise.to_bits())) {
            return Some(k);
        }
        let look = self.run_look(run, rise);
        let k = self.push(look);
        self.seen.insert((r.el, rise.to_bits()), k);
        Some(k)
    }

    /// The rise of the word of joined letters glyph `j` of `line` is in:
    /// the median of their offsets from the baseline (see `rise`), the
    /// middle nearer the baseline when there are two.
    fn word_rise(&self, line: &Line, j: usize) -> f32 {
        let text_of = |k: usize| -> Option<(&str, f32, f32, f32)> {
            let r = line.glyphs.get(k)?;
            let Some(Element::Text(run)) = self.c.elements.get(r.el) else { return None };
            let g = run.glyphs.get(r.g)?;
            Some((g.text.as_str(), g.x, g.y, run.size))
        };
        // A glyph with no text (a part of a letter) stays in the word.
        let in_word = |k: usize| text_of(k).is_some_and(|(t, ..)| t.is_empty() || t.chars().any(joins));
        let mut a = j;
        while a > 0 && in_word(a - 1) {
            a -= 1;
        }
        let mut b = j;
        while in_word(b + 1) {
            b += 1;
        }
        let joined: Vec<(&str, f32, f32, f32)> =
            (a..=b).filter_map(text_of).filter(|(t, ..)| t.chars().any(joins)).collect();
        // A short word at the line's size may have every letter moved by
        // shaping: it is raised only when it is also smaller than the line,
        // as super- and subscripts are.
        let letters = joined.iter().filter(|(t, ..)| t.chars().any(|c| joins(c) && !is_mark(c, MarkSet::All))).count();
        if letters < MIN_RAISED_LETTERS && joined.iter().all(|(.., size)| *size >= 0.9 * line.size) {
            return 0.0;
        }
        let offsets: Vec<f32> = joined.iter().filter_map(|&(_, x, y, _)| offset(line, x, y)).collect();
        middle(offsets).map_or(0.0, |m| at_least(line, m))
    }

    fn run_look(&mut self, run: &TextRun, rise: f32) -> RunLook {
        let (bold, italic) = (run.font.bold, run.font.italic);
        let own = self.owns.get(&(run.font.name.clone(), bold, italic)).copied().flatten();
        let (family, _) = self.family(&run.font.name, bold, italic);
        RunLook {
            pdf_font: run.font.name.clone(),
            own,
            family,
            bold,
            italic,
            size: milli(run.size, 0.0),
            color: run.fill.map(|v| milli(v, 0.0)),
            paint: look_paint(&run.paint),
            rise,
            h_scale: milli(run.state.h_scale as f32, 1.0),
            underline: false,
            file: None,
        }
        .read_as_file()
    }

    /// The look of each character of `line`'s logical text: each unit has
    /// its letter's (its first glyph that is not a mark or a part, else its
    /// first), a space the look of the space glyph drawn there; spaces put
    /// in for gaps are None (`fill_gaps` gives them one).
    fn line(&mut self, line: &Line) -> Vec<Option<usize>> {
        let mut by_byte: Vec<Option<usize>> = vec![None; line.logical.len()];
        for u in &line.units {
            let letter = u.glyphs.iter().copied().find(|&j| {
                let Some(r) = line.glyphs.get(j) else { return false };
                matches!(self.c.elements.get(r.el), Some(Element::Text(run))
                    if run
                        .glyphs
                        .get(r.g)
                        .is_some_and(|g| !g.part && !(g.text.chars().all(|c| is_mark(c, MarkSet::All)) && !g.text.is_empty())))
            });
            let drawn = letter.or(u.glyphs.first().copied()).or(u.space);
            let Some(k) = drawn.and_then(|j| self.glyph(line, j)) else { continue };
            for b in u.range.clone() {
                if let Some(x) = by_byte.get_mut(b) {
                    *x = Some(k);
                }
            }
        }
        line.logical.char_indices().map(|(b, _)| by_byte[b]).collect()
    }
}

/// The median of `offsets`; of two middle ones, the one nearer 0, so a
/// two-letter word with one letter moved by shaping is not raised. None
/// when there are none.
fn middle(mut offsets: Vec<f32>) -> Option<f32> {
    offsets.sort_by(f32::total_cmp);
    let n = offsets.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(offsets[n / 2]),
        _ if offsets[n / 2 - 1].abs() <= offsets[n / 2].abs() => Some(offsets[n / 2 - 1]),
        _ => Some(offsets[n / 2]),
    }
}

/// The looks over a line's characters (`per_char` indexes `looks`), each
/// run once, and each character's index into them. Past `u16::MAX` runs the
/// rest take the last one.
fn looks_of_line(per_char: &[usize], looks: &[RunLook]) -> (Vec<RunLook>, Vec<u16>) {
    let mut line_looks: Vec<RunLook> = Vec::new();
    let mut char_looks: Vec<u16> = Vec::with_capacity(per_char.len());
    for &k in per_char {
        if line_looks.last() != Some(&looks[k]) && line_looks.len() <= usize::from(u16::MAX) {
            line_looks.push(looks[k].clone());
        }
        char_looks.push(u16::try_from(line_looks.len() - 1).unwrap_or(u16::MAX));
    }
    (line_looks, char_looks)
}

/// Fewer letters than this at the line's size: shaping may have moved
/// them all, so they read no rise (`word_rise`).
const MIN_RAISED_LETTERS: usize = 3;

/// `c` is an Arabic letter or mark (not a digit or punctuation): shaping
/// moves its glyph up or down.
fn joins(c: char) -> bool {
    matches!(c as u32, 0x0621..=0x064A | 0x064B..=0x065F | 0x0670..=0x06D3 | 0x06D5..=0x06ED | 0x06FA..=0x06FF
        | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFC)
}

/// A glyph's rise: how far its baseline is above the line's, on upright
/// lines only, and only when it is at least 0.15 of the line's size (to a
/// thousandth of a point).
fn rise(line: &Line, x: f32, y: f32) -> f32 {
    offset(line, x, y).map_or(0.0, |r| at_least(line, r))
}

/// How far a glyph's baseline is above the line's, on upright lines.
fn offset(line: &Line, x: f32, y: f32) -> Option<f32> {
    let d = line.dir;
    if d[1].atan2(d[0]).to_degrees().round() as i32 != 0 {
        return None;
    }
    let r = (-d[1] * x + d[0] * y) - line.baseline;
    r.is_finite().then_some(r)
}

/// Offset `r` as a rise: 0 below 0.15 of the line's size, else to a
/// thousandth of a point.
fn at_least(line: &Line, r: f32) -> f32 {
    if !r.is_finite() || r.abs() < 0.15 * line.size {
        return 0.0;
    }
    (r * 1000.0).round() / 1000.0
}

/// A run's colour as the file set it, kept when it can be set again as it
/// is: device spaces and named colour spaces with numbers (to a
/// thousandth). Patterns are not, and black in grey or RGB is the initial
/// black (None), so runs that look the same have the same look.
fn look_paint(p: &Paint) -> Option<LookPaint> {
    if p.space.is_empty() || p.space == b"Pattern" {
        return None;
    }
    let args: Vec<f32> =
        p.args.iter().map(|a| a.as_f32().filter(|v| v.is_finite()).map(|v| milli(v, 0.0))).collect::<Option<_>>()?;
    let black = args.iter().all(|v| *v == 0.0);
    if black && matches!(p.space.as_slice(), b"DeviceGray" | b"DeviceRGB") {
        return None;
    }
    Some(LookPaint { space: String::from_utf8_lossy(&p.space).into_owned(), args })
}

/// `v` to a thousandth (`or` when it is not a number), so that looks
/// compare without the noise of multiplying matrices.
fn milli(v: f32, or: f32) -> f32 {
    if v.is_finite() { (v * 1000.0).round() / 1000.0 } else { or }
}

/// Characters' looks with the gaps (spaces no glyph drew, line joins)
/// filled: from the character before, unless that one is raised or lowered
/// and the one after is not (the space after a superscript is the body's);
/// at the start from the one after; `or` when none has one.
fn fill_gaps(looks: &[Option<usize>], all: &[RunLook], or: usize) -> Vec<usize> {
    let mut next: Vec<Option<usize>> = vec![None; looks.len()];
    let mut after = None;
    for (i, k) in looks.iter().enumerate().rev() {
        after = k.or(after);
        next[i] = after;
    }
    let mut before: Option<usize> = None;
    looks
        .iter()
        .zip(next)
        .map(|(k, n)| match (k, before, n) {
            (Some(k), ..) => {
                before = Some(*k);
                *k
            }
            (None, Some(p), Some(n)) if all[p].rise != 0.0 && all[n].rise == 0.0 => n,
            (None, Some(p), _) => p,
            (None, None, Some(n)) => n,
            (None, None, None) => or,
        })
        .collect()
}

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
#[cfg(test)]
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
    let page_words = font_words(c, lay);
    let page_families = std::cell::RefCell::new(HashMap::new());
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
        // Each glyph's look, and the font most of the paragraph is in (the
        // first of those used most), with its first glyph and its most used look.
        // Right to left, families are matched by style, then by how wide the
        // paragraph's longest line sets.
        let longest = lines.iter().max_by(|a, b| (a.end - a.start).total_cmp(&(b.end - b.start))).unwrap_or(&first);
        let mut looks = LookReader::new(
            c,
            first.rtl,
            (&longest.logical, first.size, longest.end - longest.start),
            &page_words,
            &page_families,
        );
        let mut fonts: Vec<(FontKey, usize, Option<[u32; 3]>)> = Vec::new();
        for g in &refs {
            if let Some(Element::Text(run)) = c.elements.get(g.el) {
                let k = (run.font.name.clone(), run.font.bold, run.font.italic);
                match fonts.iter_mut().find(|f| f.0 == k) {
                    Some(f) => f.1 += 1,
                    None => fonts.push((k, 1, key(c, g))),
                }
            }
        }
        looks.owns = fonts.iter().map(|f| (f.0.clone(), f.2)).collect();
        let main_font = fonts.iter().fold(None, |best: Option<&(FontKey, usize, Option<[u32; 3]>)>, f| match best {
            Some(b) if b.1 >= f.1 => Some(b),
            _ => Some(f),
        });
        let ((pdf_font, bold, italic), own) =
            main_font.map(|f| (f.0.clone(), f.2)).unwrap_or(((String::new(), false, false), None));
        let line_looks: Vec<Vec<Option<usize>>> = lines.iter().map(|l| looks.line(l)).collect();
        let mut used: Vec<usize> = Vec::new();
        for line in &lines {
            for j in 0..line.glyphs.len() {
                if let Some(k) = looks.glyph(line, j) {
                    used.resize(used.len().max(k + 1), 0);
                    used[k] += 1;
                }
            }
        }
        let main_look = (0..looks.looks.len())
            .filter(|&k| {
                let x = &looks.looks[k];
                x.pdf_font == pdf_font && x.bold == bold && x.italic == italic
            })
            .fold(None, |best: Option<usize>, k| match best {
                Some(b) if used.get(b) >= used.get(k) => Some(b),
                _ => Some(k),
            });
        let color = main_look.map_or([0.0; 3], |k| looks.looks[k].color);
        let (family, same) = looks.family(&pdf_font, bold, italic);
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
        let (text, ranges) = join_ranges(lines.iter().map(|l| l.logical.as_str()).zip(forced.iter().copied()));
        // Each character's look: a line's own; spaces put in for gaps and
        // what joins a line to the next by `fill_gaps`.
        let mut per_char: Vec<Option<usize>> = vec![None; text.chars().count()];
        for (&(a, b, _), ls) in ranges.iter().zip(&line_looks) {
            for (i, k) in (a..b).zip(ls) {
                per_char[i] = *k;
            }
        }
        let main_look = main_look.or_else(|| per_char.iter().flatten().next().copied());
        let fallback = match main_look {
            Some(k) => k,
            None => looks.push(look_of_style(&style)),
        };
        let per_char = fill_gaps(&per_char, &looks.looks, fallback);
        let spans = from_chars(&text, &looks.looks, &per_char);
        let para = Paragraph {
            id,
            text,
            bbox: p.bbox,
            style,
            refused,
            substitute,
            own_chars: None,
            own_words: false,
            mixed: false,
            scan: first.invisible,
            edited: false,
            lines: Vec::new(),
            unsure: p.unsure.clone(),
            spans: Vec::new(),
        };
        let orig = lines
            .iter()
            .zip(&forced)
            .zip(&ranges)
            .map(|((l, &f), &(a, b, _))| {
                let (line_looks, char_looks) = looks_of_line(per_char.get(a..b).unwrap_or_default(), &looks.looks);
                OrigLine {
                    text: l.logical.clone(),
                    baseline: l.baseline,
                    // The space drawn after it goes with it when it is set again.
                    glyphs: l.glyphs.iter().chain(&l.trail).filter_map(|g| key(c, g)).collect(),
                    forced: f,
                    bbox: l.bbox,
                    looks: line_looks,
                    char_looks,
                }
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
        (para.spans, para.mixed) = span_views(&para.text, &spans);
        if para.scan {
            let boxes: Vec<[f32; 4]> = orig.iter().map(|l| l.bbox).collect();
            para.style = crate::session::scan_style(&boxes, &para.text, [0.0; 3], None);
            para.substitute = None;
            let one = [Span { end: para.text.len(), look: look_of_style(&para.style) }];
            (para.spans, para.mixed) = span_views(&para.text, &one);
        }
        out.push((para, orig));
    }
    out
}

#[cfg(test)]
mod tests {
    /// Arabic test words, built from escapes.
    fn arabic_words(n: usize) -> Vec<String> {
        let letters = ['\u{0628}', '\u{062A}', '\u{0633}', '\u{0644}', '\u{0645}', '\u{0646}', '\u{0647}', '\u{064A}'];
        (0..n).map(|k| (0..3 + k % 7).map(|j| letters[(k * 3 + j * 5) % letters.len()]).collect()).collect()
    }

    #[test]
    fn a_family_fit_is_the_same_as_measured_on_a_bounded_line() {
        // The fit used to lay the words out with a huge max width; set
        // unbounded (0) it must measure exactly the same.
        let words = arabic_words(60);
        let joined = words.join(" ");
        let font = edits_text::DEFAULT_FONT;
        let em = 25.0;
        let style = edits_text::Style {
            font,
            size: 100.0,
            line_height: 1.2,
            align: edits_text::Align::Start,
            rtl: Some(true),
            indent: 0.0,
        };
        let lay = edits_text::layout_with(&joined, &style, 1.0e9);
        let space = edits_text::shape_text(" ", false, 100.0, font).1;
        let w = (lay.lines.iter().map(|l| l.width).sum::<f32>() - space * (words.len() - 1) as f32) / 100.0;
        let old = (em / w).ln().abs();
        let new = crate::textedit::fonts::installed::words_fit(font, &joined, words.len(), em);
        assert_eq!(old, new);
    }

    #[test]
    fn a_font_s_sample_keeps_its_longest_words() {
        let few: std::collections::BTreeMap<String, f32> =
            arabic_words(10).into_iter().enumerate().map(|(k, w)| (w, 1.0 + k as f32)).collect();
        let (words, em) = super::sample_words(few.clone());
        assert_eq!(words, few.keys().cloned().collect::<Vec<_>>());
        assert_eq!(em, few.values().sum::<f32>());

        let many: std::collections::BTreeMap<String, f32> =
            (0..1000).map(|k| ("\u{0628}".repeat(1 + k % 40) + &k.to_string(), 1.0)).collect();
        let (words, em) = super::sample_words(many);
        assert_eq!(words.len(), super::SAMPLE_WORDS);
        assert_eq!(em, super::SAMPLE_WORDS as f32);
        let shortest = words.iter().map(|w| w.chars().count()).min().unwrap();
        assert!(shortest >= 35, "kept a short word: {shortest}");
        assert!(words.windows(2).all(|p| p[0] < p[1]));
    }

    #[test]
    fn a_line_with_more_looks_than_an_index_holds_reads() {
        let base = crate::textedit::spans::look_of_style(&crate::session::ParaStyle {
            x: 0.0,
            indent: 0.0,
            baseline: 0.0,
            width: 100.0,
            size: 10.0,
            spacing: 12.0,
            align: "left".into(),
            color: [0.0; 3],
            family: "Arial".into(),
            bold: false,
            italic: false,
            pdf_font: "F1".into(),
            rtl: false,
            own: None,
        });
        let n = 70_000;
        let looks: Vec<RunLook> = (0..n).map(|k| RunLook { size: 1.0 + k as f32, ..base.clone() }).collect();
        let per_char: Vec<usize> = (0..n).collect();
        let (line, chars) = super::looks_of_line(&per_char, &looks);
        assert_eq!(chars.len(), n);
        assert!(chars.iter().all(|&c| usize::from(c) < line.len()));
        assert_eq!(line.len(), usize::from(u16::MAX) + 1);
    }

    #[test]
    fn a_word_s_offset_is_its_middle_letter_s() {
        assert_eq!(super::middle(vec![]), None);
        assert_eq!(super::middle(vec![0.0, -3.96, 0.0]), Some(0.0), "one letter moved");
        // Two letters, one moved by shaping (Simplified Arabic Bold): no rise.
        assert_eq!(super::middle(vec![-7.03, 0.0]), Some(0.0));
        assert_eq!(super::middle(vec![0.0, 4.6]), Some(0.0));
        // A raised word: every letter up, some more than others.
        assert_eq!(super::middle(vec![4.0, 4.0, 0.1]), Some(4.0));
        assert_eq!(super::middle(vec![4.0, 5.5]), Some(4.0));
    }

    use super::*;
    use crate::content::layout::layout;
    use crate::content::page_content;
    use crate::content::tests::{HELV, pdf_with};
    use crate::pdf::PdfFile;

    #[test]
    fn a_position_that_is_not_a_number_has_no_rise() {
        let f = PdfFile::open(pdf_with(b"BT /F1 10 Tf 72 700 Td (Words) Tj ET", HELV)).unwrap();
        let c = page_content(&f, 0).unwrap();
        let line = &layout(&c).lines[0];
        assert_eq!(rise(line, f32::NAN, f32::NAN), 0.0);
        assert_eq!(rise(line, 72.0, f32::INFINITY), 0.0);
        assert_eq!(rise(line, 72.0, 704.0), 4.0);
        assert_eq!(rise(line, 72.0, 701.0), 0.0, "under 0.15 of the size");
    }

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
