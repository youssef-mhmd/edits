//! The paragraph edit's data: how a paragraph is set (`ParaStyle`), its
//! file lines (`OrigLine`), the edit (`TextEdit`) and what the interface
//! and agents get (`Paragraph`, `SpanView`, `Substitution`). The `Session`
//! methods are in `session/text.rs`, the setter in `set.rs`.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::textedit::spans::{self, RunLook, Span, byte_to_utf16, look_of_style, utf16_to_byte};

/// How a paragraph is set, in PDF user space of its page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParaStyle {
    /// Where lines start (the first line may be indented from here).
    pub x: f32,
    pub indent: f32,
    /// The first line's baseline.
    pub baseline: f32,
    /// From `x` to the right edge of the paragraph.
    pub width: f32,
    pub size: f32,
    /// Baseline to baseline.
    pub spacing: f32,
    /// "left", "right", "center" or "justify".
    pub align: String,
    pub color: [f32; 3],
    /// The installed family the text is set in, and its style.
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    /// The font the file used.
    pub pdf_font: String,
    /// The paragraph reads right to left (its lines start at the right).
    #[serde(default)]
    pub rtl: bool,
    /// A glyph drawn in that font (content stream, operator, glyph): the
    /// text is set in the file's own font when it can draw every character.
    #[serde(default)]
    pub own: Option<[u32; 3]>,
}

/// A line of a paragraph as the file has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrigLine {
    pub text: String,
    pub baseline: f32,
    /// Its glyphs: content stream, operator, glyph in the operator.
    pub glyphs: Vec<[u32; 3]>,
    /// It ends in a forced break (`forced_breaks`).
    #[serde(default)]
    pub forced: bool,
    /// Its box (left, bottom, right, top), user space.
    #[serde(default)]
    pub bbox: [f32; 4],
    /// Its looks in logical order, adjacent equal ones merged (empty in
    /// edits from before spans).
    #[serde(default)]
    pub looks: Vec<RunLook>,
    /// Each character's look, as an index into `looks`: the characters of
    /// the paragraph's text the line holds (its text trimmed, without a
    /// line-end hyphen the paragraph took out). Empty in older edits.
    #[serde(default)]
    pub char_looks: Vec<u16>,
}

/// `Paragraph::refused` for a paragraph whose glyphs another paragraph's
/// edit already took out: a 1.0 edit restored from recovery holds its 1.0
/// block's lines, which the newer grouping may read as several paragraphs.
/// The edit shows all their text; the others are not edited again.
pub const HELD: &str = "edited";
pub(crate) const HELD_MSG: &str = "this text is part of a paragraph edited above it: edit that paragraph";

/// Whether paragraph `id`, with `lines`, has glyphs another paragraph's edit holds.
pub(crate) fn held_by_edit(edits: &[TextEdit], id: &str, lines: &[OrigLine]) -> bool {
    let mut others = edits.iter().filter(|e| e.id != id && e.scan.is_none()).peekable();
    if others.peek().is_none() {
        return false;
    }
    let held: std::collections::HashSet<[u32; 3]> =
        others.flat_map(|e| e.lines.iter().flat_map(|l| l.glyphs.iter().copied())).collect();
    lines.iter().any(|l| l.glyphs.iter().any(|g| held.contains(g)))
}

/// A paragraph's new text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextEdit {
    /// The paragraph, as `Paragraph::id` gives it.
    pub id: String,
    /// Its lines as the file has them.
    pub lines: Vec<OrigLine>,
    pub text: String,
    pub style: ParaStyle,
    /// The style the file has, when the paragraph was given another
    /// (`style` then sets every line again).
    #[serde(default)]
    pub orig_style: Option<ParaStyle>,
    /// Recognised text on a scan: what covers the old line (every line is
    /// written again over it).
    #[serde(default)]
    pub scan: Option<crate::session::ScanCover>,
    /// The text's looks, by byte offset (`spans::check`). Empty in edits
    /// from before spans: one look, the style's (`spans_or_style`).
    #[serde(default)]
    pub spans: Vec<Span>,
    /// Made or changed since right-to-left text may be set in the file's
    /// font (stage 5). Recovery files from before have none: such a
    /// right-to-left edit stays on the installed path it was saved with
    /// until it is changed, so loading it redraws it as it was.
    #[serde(default)]
    pub rtl_own: bool,
    /// The block is open for typing (`Session::open_live`): its lines are
    /// taken off the page and nothing is drawn in their place.
    #[serde(skip)]
    pub(crate) hole: bool,
    /// Every line is set again, even one whose text and looks are the
    /// file's (tests and the bench).
    #[serde(skip)]
    pub force: bool,
}

/// A change of a paragraph's look; fields left out stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StylePatch {
    pub family: Option<String>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub size: Option<f32>,
    pub color: Option<[f32; 3]>,
    pub align: Option<String>,
    /// "super", "sub" or "none": size and rise from the block's size.
    #[serde(default)]
    pub script: Option<String>,
    /// Underlined or not. A look of the text only: the block's style has
    /// no underline, so a whole-block patch gives every span one.
    #[serde(default)]
    pub underline: Option<bool>,
    /// Moves the whole paragraph by (dx, dy), user space (M14). Every line
    /// is set again where it was, moved; the file's line breaks stay.
    #[serde(default)]
    pub shift: Option<[f32; 2]>,
}

impl TextEdit {
    /// The text's spans; for an edit with none (or none that fit its text),
    /// one span of the style's look.
    pub fn spans_or_style(&self) -> Cow<'_, [Span]> {
        if !self.spans.is_empty() && spans::check(&self.text, &self.spans) {
            Cow::Borrowed(&self.spans)
        } else {
            Cow::Owned(vec![Span { end: self.text.len(), look: look_of_style(&self.style) }])
        }
    }

    /// The paragraph is set in a style other than the file's.
    pub(crate) fn restyled(&self) -> bool {
        self.orig_style.as_ref().is_some_and(|o| *o != self.style)
    }

    /// This edit given `text` and `style` (left out: as they are). The
    /// spans follow the text, and a style patch applies to every span as
    /// well as the block (a size is set on every span on the baseline;
    /// raised and lowered spans scale with the block's size).
    pub fn with(&self, text: Option<&str>, style: Option<&StylePatch>) -> TextEdit {
        let mut e = self.clone();
        // Spans that fit the current text; none for an edit from before spans.
        let mut spans: Vec<Span> = if spans::check(&self.text, &self.spans) { self.spans.clone() } else { Vec::new() };
        if let Some(text) = text {
            e.text = text.replace("\r\n", "\n");
            if e.text != self.text {
                spans = spans::follow(&self.text, &spans, &e.text, None);
            }
        }
        if let Some(patch) = style {
            let restyled = e.style.patched(patch);
            let needs_spans = patch.script.is_some() || patch.underline.is_some();
            if spans.is_empty() && needs_spans && !e.text.is_empty() {
                let mut base = TextEdit { text: e.text.clone(), spans: Vec::new(), ..self.clone() };
                base.style = self.style.clone();
                spans = base.spans_or_style().into_owned();
            }
            let k = restyled.size / self.style.size.max(0.1);
            for s in &mut spans {
                let mut l = spans::patch_look(&s.look, &StylePatch { size: None, ..patch.clone() }, restyled.size);
                if patch.size.is_some_and(f32::is_finite) {
                    // A size for all the text: text on the baseline takes
                    // it; super- and subscripts keep their share of it.
                    if s.look.rise == 0.0 {
                        l.size = (restyled.size * 1000.0).round() / 1000.0;
                    } else {
                        l.size = (s.look.size * k * 1000.0).round() / 1000.0;
                        l.rise = (s.look.rise * k * 1000.0).round() / 1000.0;
                    }
                    if patch.script.is_some() {
                        l = spans::patch_look(
                            &l,
                            &StylePatch { script: patch.script.clone(), ..Default::default() },
                            restyled.size,
                        );
                    }
                }
                s.look = l;
            }
            if restyled != e.style {
                e.orig_style.get_or_insert_with(|| self.style.clone());
                e.style = restyled;
            }
            // Patched back to the file's style: no change to it.
            if e.orig_style.as_ref() == Some(&e.style) {
                e.orig_style = None;
            }
        }
        e.spans = if spans.is_empty() { spans } else { spans::merge(spans) };
        e.changed_from(self);
        e
    }

    /// Marks this edit as made now (`rtl_own`) when it differs from `old`.
    fn changed_from(&mut self, old: &TextEdit) {
        if self.text != old.text || self.style != old.style || self.spans != old.spans {
            self.rtl_own = true;
        }
    }

    /// This edit given `text`, typed with the caret ending at byte `end` of
    /// it when known (`spans::follow_at`); `typing` is a look for text
    /// inserted exactly at its byte offset.
    pub(crate) fn typed(&self, text: &str, end: Option<usize>, typing: Option<(usize, &RunLook)>) -> TextEdit {
        let mut e = self.clone();
        e.text = text.replace("\r\n", "\n");
        if e.text == self.text {
            return e;
        }
        // An edit from before spans takes spans only for a typing look.
        let spans: Cow<'_, [Span]> = match typing {
            Some(_) => self.spans_or_style(),
            None if spans::check(&self.text, &self.spans) => Cow::Borrowed(&self.spans),
            None => Cow::Owned(Vec::new()),
        };
        let end = end.filter(|_| e.text.len() == text.len());
        e.spans = spans::follow_at(&self.text, &spans, &e.text, typing, end);
        e.changed_from(self);
        e
    }

    /// This edit with `f.patch` applied to the range `f.start..f.end` (UTF-16
    /// offsets into the text). The block's style stays as it is.
    pub fn formatted(&self, f: &SpanFormat) -> TextEdit {
        let mut e = self.clone();
        let (a, b) = (utf16_to_byte(&e.text, f.start), utf16_to_byte(&e.text, f.end));
        if a >= b {
            return e;
        }
        e.spans = spans::format(&e.text, &self.spans_or_style(), a..b, &f.patch, e.style.size);
        e.changed_from(self);
        e
    }
}

/// A range of a paragraph's text and a change of its look (UTF-16 offsets
/// into the text of the step it comes with).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpanFormat {
    pub start: u32,
    pub end: u32,
    pub patch: StylePatch,
}

/// `patch` as what only the whole paragraph takes, its alignment and a move
/// (None when it sets neither), and the rest, which a range of its text takes.
pub(crate) fn split_align(patch: &StylePatch) -> (Option<StylePatch>, StylePatch) {
    let block = (patch.align.is_some() || patch.shift.is_some()).then(|| StylePatch {
        align: patch.align.clone(),
        shift: patch.shift,
        ..Default::default()
    });
    (block, StylePatch { align: None, shift: None, ..patch.clone() })
}

impl ParaStyle {
    /// This style with `patch` applied. A new size scales the line spacing
    /// with it and keeps the top of the first line where it was.
    fn patched(&self, patch: &StylePatch) -> ParaStyle {
        let mut s = self.clone();
        if let Some(f) = &patch.family
            && !f.trim().is_empty()
        {
            s.family = f.trim().to_string();
        }
        if let Some(b) = patch.bold {
            s.bold = b;
        }
        if let Some(i) = patch.italic {
            s.italic = i;
        }
        if let Some(c) = patch.color {
            s.color = c.map(|v| v.clamp(0.0, 1.0));
        }
        if let Some(a) = &patch.align
            && ["left", "right", "center", "justify"].contains(&a.as_str())
        {
            s.align = a.clone();
        }
        if let Some(size) = patch.size
            && size.is_finite()
            && (size - self.size).abs() > 1e-3
        {
            let size = size.clamp(1.0, 400.0);
            let k = size / self.size.max(0.1);
            s.baseline -= (size - self.size) * ASCENT;
            s.spacing *= k;
            s.indent *= k;
            s.size = size;
        }
        if let Some([dx, dy]) = patch.shift
            && dx.is_finite()
            && dy.is_finite()
        {
            s.x += dx;
            s.baseline += dy;
        }
        s
    }

    /// How far this style's top-left corner is from `o`'s (user space):
    /// zero when only the size or the face changed (a new size keeps the top).
    pub(crate) fn moved_from(&self, o: &ParaStyle) -> [f32; 2] {
        let top = |s: &ParaStyle| s.baseline + ASCENT * s.size;
        [self.x - o.x, top(self) - top(o)]
    }

    /// The same style but for where it is (`x`, `baseline`).
    pub(crate) fn same_but_place(&self, o: &ParaStyle) -> bool {
        *self == ParaStyle { x: self.x, baseline: self.baseline, ..o.clone() }
    }
}

/// About how far above the baseline a line's tallest letters reach, as a
/// share of the size: a new size keeps the paragraph's top in place.
const ASCENT: f32 = 0.75;

/// Letters of edited text set in a face other than the paragraph's first
/// one, for the note in the editor: the face's family and the letters, in
/// order of first use.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Substitution {
    pub family: String,
    pub chars: String,
}

/// A paragraph as the interface shows it.
#[derive(Debug, Clone, Serialize)]
pub struct Paragraph {
    pub id: String,
    pub text: String,
    /// [x0, y0, x1, y1], user space.
    pub bbox: [f32; 4],
    pub style: ParaStyle,
    /// Why it cannot be edited ("form", "invisible", "rtl", "turned",
    /// "unknown"); None when it can.
    pub refused: Option<String>,
    /// The file's font (`style.pdf_font`) is not installed: the family the
    /// text is set in instead.
    pub substitute: Option<String>,
    /// The characters the file's own font can draw. Text made only of these
    /// (and spaces) is set in it; other text in `style.family`. None for a
    /// right-to-left paragraph set by words (`own_words`).
    pub own_chars: Option<String>,
    /// Right to left: the file's own font learned letter forms from the
    /// page, so it sets the words whose forms it shows; other words fall
    /// back to an installed font.
    #[serde(default)]
    pub own_words: bool,
    /// Its spans hold more than one look.
    pub mixed: bool,
    /// Recognised text on a scanned page: corrected by covering the line
    /// and writing it again (`Session::set_scan_text`).
    pub scan: bool,
    pub edited: bool,
    /// Its lines, first first.
    #[serde(default)]
    pub lines: Vec<ParaLine>,
    /// Positions in `lines` (from 1) where joining to the line before was
    /// unsure: the interface offers to split there.
    #[serde(default)]
    pub unsure: Vec<usize>,
    /// The text's looks, in UTF-16 offsets.
    pub spans: Vec<SpanView>,
}

/// A span as the interface sees it: UTF-16 offsets into the text.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SpanView {
    pub start: u32,
    pub end: u32,
    pub look: RunLook,
}

/// `spans` of `text` as views, and whether they hold more than one look.
pub(crate) fn span_views(text: &str, spans: &[Span]) -> (Vec<SpanView>, bool) {
    let mut at = 0;
    let views: Vec<SpanView> = spans
        .iter()
        .map(|s| {
            let start = byte_to_utf16(text, at);
            at = s.end;
            SpanView { start, end: byte_to_utf16(text, s.end), look: s.look.clone() }
        })
        .collect();
    let mixed = spans.iter().any(|s| s.look != spans[0].look);
    (views, mixed)
}

/// Views back to spans of `text`.
pub(crate) fn spans_of_views(text: &str, views: &[SpanView]) -> Vec<Span> {
    views.iter().map(|v| Span { end: utf16_to_byte(text, v.end), look: v.look.clone() }).collect()
}

/// One line of a paragraph: its first glyph's key (`"s.o.g"`, as
/// `Paragraph::id`) and its box in user space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParaLine {
    pub key: String,
    pub bbox: [f32; 4],
}
