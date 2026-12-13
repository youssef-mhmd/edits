//! Editing text that is already on a page (M7).
//!
//! A paragraph is read with the content model (`crate::content`): its
//! glyphs, where its lines start and end, its size, spacing, alignment and
//! font. Editing it keeps the new text and that style; writing the page
//! removes the paragraph's glyphs from the operators that drew them (every
//! other glyph stays exactly where it was, see `content::rewrite`) and sets
//! the new text in their place, starting on the paragraph's first baseline,
//! reflowed within its width. A line whose text is unchanged keeps its own
//! glyphs, so fixing a typo redraws only the lines the change reaches. Text does not flow on to the next paragraph or
//! page. The font is the installed font of the same family; when there is
//! none, the nearest one, and the paragraph says so.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::pages::{Out, PageSrc};
use super::{EditError, Session, deflate, font_objects};
use crate::content::layout::{FieldBox, GlyphRef, Layout, layout_with};
use crate::content::{Element, PageContent, StreamId, page_content, rewrite::rewrite_page_with};
use crate::pdf::{Dict, Obj, Ref};
use crate::textedit::breaks::{Looks, Styled, local_placed, orig_placed, own_layout};
use crate::textedit::fonts::own::{OWN_SHARE, OwnFont, OwnFonts, own_count, own_share};
use crate::textedit::fonts::{FaceRef, FontResolver};
use crate::textedit::group::{self, GroupOverride};
use crate::textedit::read::read_paragraphs;
use crate::textedit::spans::{self, RunLook, Span, byte_to_utf16, look_of_style, utf16_to_byte};
use crate::textedit::write::{Block, SetBlock, SetLines, block_ops, block_refs, font_prefix};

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
const HELD_MSG: &str = "this text is part of a paragraph edited above it: edit that paragraph";

/// Whether paragraph `id`, with `lines`, has glyphs another paragraph's edit holds.
fn held_by_edit(edits: &[TextEdit], id: &str, lines: &[OrigLine]) -> bool {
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
    pub scan: Option<super::scan::ScanCover>,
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
    pub(super) hole: bool,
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
    fn restyled(&self) -> bool {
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
            let needs_spans = patch.script.is_some();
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

/// The text list of a page slot whose block is open for typing: the
/// session's live list (`Session::text_list`).
pub(super) const LIVE_LIST: u32 = u32::MAX;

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
    pub(super) fn moved_from(&self, o: &ParaStyle) -> [f32; 2] {
        let top = |s: &ParaStyle| s.baseline + ASCENT * s.size;
        [self.x - o.x, top(self) - top(o)]
    }

    /// The same style but for where it is (`x`, `baseline`).
    fn same_but_place(&self, o: &ParaStyle) -> bool {
        *self == ParaStyle { x: self.x, baseline: self.baseline, ..o.clone() }
    }
}

/// About how far above the baseline a line's tallest letters reach, as a
/// share of the size: a new size keeps the paragraph's top in place.
const ASCENT: f32 = 0.75;

/// Edit `e` may be set in the file's own font: the face is the one the file
/// has and it is not a scan. Right to left too: letters join by shaping,
/// and a file's subset has no shaping rules (its map often names one letter
/// for all its forms), so joining letters are set only as whole words in
/// the forms the page shows (`OwnFont::covers_word`); other words fall
/// back to an installed font, which shapes them.
fn may_own(e: &TextEdit) -> bool {
    let same_face = e
        .orig_style
        .as_ref()
        .is_none_or(|o| o.family == e.style.family && o.bold == e.style.bold && o.italic == e.style.italic);
    // A right-to-left edit from before stage 5 keeps the installed path.
    same_face && e.scan.is_none() && (!e.style.rtl || e.rtl_own)
}

/// Look `look` of edit `e` may be set in the file's font it names: the
/// block may take its own fonts (`may_own`) and the look has one (a look
/// whose face was changed has none, `spans::patch_look`).
fn may_own_look(e: &TextEdit, look: &RunLook) -> bool {
    look.own.is_some() && may_own(e)
}

/// The file's fonts an edit's looks were drawn in, by the glyph keys
/// their looks name (`RunLook::own`).
pub(super) type OwnMap = HashMap<[u32; 3], Arc<OwnFont>>;

/// The file's font edit `e` is set in on the own path: the font of its
/// style can be used, the face is the one the file has, it is not a scan,
/// and the file's fonts set at least `OWN_SHARE` of the new text; then each
/// look is set in its own font, and only the letters (or words of joining
/// scripts, set whole from the forms the page shows) it lacks fall back.
/// Otherwise the installed path sets the whole block. The only place that
/// chooses.
fn main_own(owns: &OwnMap, e: &TextEdit) -> Option<Arc<OwnFont>> {
    e.style
        .own
        .and_then(|k| owns.get(&k))
        .filter(|_| {
            may_own(e) && looks_share(owns, e) >= OWN_SHARE && (!e.style.rtl || page_words_shape(owns, &e.text))
        })
        .cloned()
}

/// Every word of `text` that the page drew in one of `owns` is set again
/// by that font's forms. A right-to-left block whose own words the forms
/// cannot set stays installed, as the file drew it; new words still count
/// toward `OWN_SHARE` and may fall back.
fn page_words_shape(owns: &OwnMap, text: &str) -> bool {
    text.split_whitespace()
        .all(|w| owns.values().all(|o| !o.forms.as_ref().is_some_and(|t| t.drew(w)) || o.shape(w).is_some()))
}

/// The share of edit `e`'s new text (white space left out) that the file's
/// fonts set, each piece in its own look's font, a word of a joining script
/// whole or not at all (`own_share` for an edit in one look).
fn looks_share(owns: &OwnMap, e: &TextEdit) -> f32 {
    let spans = e.spans_or_style();
    if let [one] = &spans[..] {
        return one.look.own.and_then(|k| owns.get(&k)).map_or(0.0, |o| own_share(o, &e.text));
    }
    let (mut all, mut set) = (0usize, 0usize);
    let mut at = 0;
    for s in spans.iter() {
        let piece = e.text.get(at..s.end).unwrap_or_default();
        match s.look.own.and_then(|k| owns.get(&k)) {
            Some(o) => {
                let (a, n) = own_count(o, piece);
                all += a;
                set += n;
            }
            None => all += piece.chars().filter(|c| !c.is_whitespace()).count(),
        }
        at = s.end;
    }
    if all == 0 { 1.0 } else { set as f32 / all as f32 }
}

/// Text compared line by line: runs of white space as one space.
fn squash(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The letters of edit `e` set in a face other than their look's first one
/// (see `Session::fallback_fonts`): each look's text through its own chain,
/// faces named once, in order of first use. A look not set in the file's
/// font is set in its family by its own choice, which is not named.
pub(super) fn subs_of(set: &SetBlock, e: &TextEdit) -> Vec<Substitution> {
    let mut texts: Vec<String> = vec![String::new(); set.looks.len()];
    let mut at = 0;
    for s in &set.spans {
        // An edit from before spans has one look (its scale may be the own font's).
        let k = set.looks.iter().position(|l| *l == s.look).unwrap_or(0);
        if let (Some(t), Some(piece)) = (texts.get_mut(k), e.text.get(at..s.end)) {
            if !t.is_empty() {
                t.push(' ');
            }
            t.push_str(piece);
        }
        at = s.end;
    }
    let mut out: Vec<Substitution> = Vec::new();
    for ((look, fonts), text) in set.looks.iter().zip(&set.fonts).zip(&texts) {
        if text.trim().is_empty() {
            continue;
        }
        for sub in fonts.substitutions(text) {
            if fonts.own().is_none() && sub.family.eq_ignore_ascii_case(&look.family) {
                continue;
            }
            match out.iter_mut().find(|o| o.family.eq_ignore_ascii_case(&sub.family)) {
                Some(o) => {
                    for c in sub.chars.chars() {
                        if !o.chars.contains(c) {
                            o.chars.push(c);
                        }
                    }
                }
                None => out.push(sub),
            }
        }
    }
    out
}

/// Glyph keys (content stream, operator, glyph) back to the model's glyphs.
pub(super) fn glyph_keys(c: &PageContent) -> HashMap<[u32; 3], GlyphRef> {
    let mut by_key = HashMap::new();
    for (el, e) in c.elements.iter().enumerate() {
        if let Element::Text(run) = e
            && let StreamId::Page(s) = run.src.stream
        {
            for g in 0..run.glyphs.len() {
                by_key.insert([s as u32, run.src.ops.start as u32, g as u32], GlyphRef { el, g });
            }
        }
    }
    by_key
}

/// A line or paragraph key, `"s.o.g"`.
fn parse_key(s: &str) -> Result<[u32; 3], EditError> {
    let v: Vec<u32> = s.split('.').filter_map(|x| x.parse().ok()).collect();
    match v[..] {
        [a, b, c] if s.split('.').count() == 3 => Ok([a, b, c]),
        _ => Err(EditError::Pages("that line is not on the page".into())),
    }
}

/// Line `i`'s key as a name, `"s.o.g"` (empty when it has none).
fn key_name(c: &PageContent, lay: &Layout, i: usize) -> String {
    group::line_key(c, lay, i).map(|k| format!("{}.{}.{}", k[0], k[1], k[2])).unwrap_or_default()
}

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

/// A page's content edits: its dictionary in `Out::objects`, its base page,
/// its text edits, its object edits and its splits and joins (indexes into
/// the session's lists).
pub(super) type ContentEdits = (usize, u32, Option<u32>, Option<u32>, Option<u32>);

impl ParaStyle {
    pub(super) fn text_style(&self) -> edits_text::Style {
        let plex = if self.bold { edits_text::DEFAULT_BOLD } else { edits_text::DEFAULT_FONT };
        let font = edits_text::system::pick(super::items::system_fonts(), &self.family, self.bold, self.italic)
            .and_then(|f| edits_text::load(&f.path, f.index).ok())
            .unwrap_or(plex);
        let size = self.size.clamp(1.0, 400.0);
        edits_text::Style {
            font,
            size,
            line_height: (self.spacing / size).clamp(0.5, 5.0),
            align: match self.align.as_str() {
                "right" => edits_text::Align::Right,
                "center" => edits_text::Align::Center,
                "justify" => edits_text::Align::Justify,
                _ => edits_text::Align::Left,
            },
            rtl: Some(self.rtl),
            indent: self.indent,
        }
    }
}

impl Session {
    /// Text list `k` of a page slot; `LIVE_LIST` gives the live block's.
    pub(super) fn text_list(&self, k: Option<u32>) -> Arc<Vec<TextEdit>> {
        match k {
            Some(LIVE_LIST) => self.live.as_ref().map(|l| l.list.clone()).unwrap_or_default(),
            Some(k) => self.text_lists.get(k as usize).cloned().unwrap_or_default(),
            None => Arc::default(),
        }
    }

    pub(super) fn base_page_of(&self, index: u32) -> Result<(u32, Option<u32>), EditError> {
        let slot = self
            .order()
            .get(index as usize)
            .ok_or_else(|| EditError::Pages(format!("there is no page {}", index + 1)))?;
        match slot.src {
            PageSrc::Base(n) => Ok((n, slot.text)),
            _ => Err(EditError::Pages("only pages of the file itself have text to edit".into())),
        }
    }

    /// Each word of a joining script the page at `index` drew wholly in
    /// one of the file's fonts, with the font's name and whether the forms
    /// learned from the page set it again (they should set every one).
    pub fn page_word_shapes(&self, index: u32) -> Result<Vec<(String, String, bool)>, EditError> {
        let (n, _) = self.base_page_of(index)?;
        let c = page_content(&self.base, n)?;
        let mut fonts = self.own_fonts(&c, n);
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for run in c.runs() {
            let (&StreamId::Page(st), Some(r)) = (&run.src.stream, run.font.dict) else { continue };
            if !seen.insert(r) {
                continue;
            }
            let Some(own) = fonts.get(&self.base, [st as u32, run.src.ops.start as u32, 0]) else { continue };
            let Some(t) = own.forms.clone() else { continue };
            let mut words: Vec<&str> = t.page_words().collect();
            words.sort_unstable();
            for w in words {
                out.push((own.font.name.clone(), w.to_string(), own.shape(w).is_some()));
            }
        }
        Ok(out)
    }

    /// The paragraphs on the page at `index`, with the text edited so far.
    pub fn paragraphs(&self, index: u32) -> Result<Vec<Paragraph>, EditError> {
        let (n, list) = self.base_page_of(index)?;
        let c = page_content(&self.base, n)?;
        let lay = self.grouped(index, &c);
        let edits = self.text_list(list);
        let mut fonts = self.own_fonts(&c, n);
        let mut out: Vec<Paragraph> = read_paragraphs(&c, &lay)
            .into_iter()
            .map(|(mut p, lines)| {
                let own = p.style.own.and_then(|k| fonts.get(&self.base, k));
                // Right to left, the font sets words, not letters.
                let by_words = p.style.rtl;
                p.own_words = by_words && own.as_ref().is_some_and(|o| o.forms.is_some());
                p.own_chars = own.filter(|_| !by_words).map(|o| {
                    let mut v: Vec<char> = o.chars.keys().copied().collect();
                    v.sort_unstable();
                    v.into_iter().collect()
                });
                if let Some(e) = edits.iter().find(|e| e.id == p.id) {
                    if p.style.family != e.style.family {
                        p.substitute = None;
                    }
                    // A moved paragraph's boxes go with it.
                    if let Some(o) = &e.orig_style {
                        let [dx, dy] = e.style.moved_from(o);
                        let by = |b: &mut [f32; 4]| *b = [b[0] + dx, b[1] + dy, b[2] + dx, b[3] + dy];
                        by(&mut p.bbox);
                        p.lines.iter_mut().for_each(|l| by(&mut l.bbox));
                    }
                    p.text = e.text.clone();
                    p.style = e.style.clone();
                    (p.spans, p.mixed) = span_views(&e.text, &e.spans_or_style());
                    p.edited = true;
                } else if held_by_edit(&edits, &p.id, &lines) {
                    p.refused = Some(HELD.into());
                }
                p
            })
            .collect();
        // Lines recognised in this session, and those already corrected.
        out.extend(self.ocr_paragraphs(index));
        for e in edits.iter().filter(|e| e.id.starts_with("ocr")) {
            let b = e.scan.as_ref().and_then(|s| s.rects.first().copied()).unwrap_or([0.0; 4]);
            let (spans, mixed) = span_views(&e.text, &e.spans_or_style());
            out.push(Paragraph {
                id: e.id.clone(),
                text: e.text.clone(),
                bbox: b,
                style: e.style.clone(),
                refused: None,
                substitute: None,
                own_chars: None,
                own_words: false,
                mixed,
                scan: true,
                edited: true,
                lines: vec![ParaLine { key: e.id.clone(), bbox: b }],
                unsure: Vec::new(),
                spans,
            });
        }
        Ok(out)
    }

    /// Paragraph `id` of the page at `index` as the file has it, with its lines.
    pub(super) fn paragraph_lines(
        &self,
        index: u32,
        id: &str,
    ) -> Result<Option<(Paragraph, Vec<OrigLine>)>, EditError> {
        let (n, _) = self.base_page_of(index)?;
        let c = page_content(&self.base, n)?;
        let lay = self.grouped(index, &c);
        Ok(read_paragraphs(&c, &lay).into_iter().find(|(p, _)| p.id == id))
    }

    /// The file's own fonts on base page `n` (whose content `c` is), read
    /// through the session's cache: each is read and its forms learned once
    /// until the base file changes.
    pub(super) fn own_fonts<'a>(&'a self, c: &'a PageContent, n: u32) -> OwnFonts<'a> {
        OwnFonts::cached(c, &self.own_cache, n)
    }

    /// The page's layout with the reader's splits and joins applied.
    fn grouped(&self, index: u32, c: &PageContent) -> Layout {
        let slot = self.order().get(index as usize);
        let base = match slot.map(|s| &s.src) {
            Some(PageSrc::Base(n)) => Some(*n),
            _ => None,
        };
        self.grouped_by(slot.and_then(|s| s.groups), base, c)
    }

    /// The page's layout with the splits and joins of list `groups` applied,
    /// grouped with the fields of base page `base`.
    pub(super) fn grouped_by(&self, groups: Option<u32>, base: Option<u32>, c: &PageContent) -> Layout {
        let fields = base.map(|n| self.page_fields(n)).unwrap_or_default();
        let mut lay = layout_with(c, &fields);
        if let Some(ov) = groups.and_then(|k| self.group_lists.get(k as usize)) {
            group::apply(c, &mut lay, ov);
        }
        lay
    }

    /// The widget boxes of the form's fields on base page `base_page`, read
    /// from the base file once.
    fn page_fields(&self, base_page: u32) -> Vec<FieldBox> {
        self.field_boxes_cache
            .get_or_init(|| {
                crate::forms::read_fields(&self.base).map(|f| crate::forms::boxes_by_page(&f)).unwrap_or_default()
            })
            .get(&base_page)
            .cloned()
            .unwrap_or_default()
    }

    /// The page's layout, its paragraph ids that have a text edit, and the
    /// key of `line` (`"s.o.g"`).
    fn grouping_of(&self, index: u32) -> Result<(PageContent, Layout, Vec<String>), EditError> {
        self.checked(&[index])?;
        let (n, list) = self.base_page_of(index)?;
        let c = page_content(&self.base, n)?;
        let lay = self.grouped(index, &c);
        let edited = self.text_list(list).iter().map(|e| e.id.clone()).collect();
        Ok((c, lay, edited))
    }

    /// Adds `o` to the page's splits and joins (one undo step).
    fn push_group(&mut self, index: u32, o: GroupOverride) -> Result<(), EditError> {
        let slot = &self.order()[index as usize];
        let mut list: Vec<GroupOverride> =
            slot.groups.and_then(|k| self.group_lists.get(k as usize)).map(|l| l.as_ref().clone()).unwrap_or_default();
        list.push(o);
        self.group_lists.push(Arc::new(list));
        let mut order = self.order().to_vec();
        order[index as usize].groups = Some(self.group_lists.len() as u32 - 1);
        self.set_order(order)
    }

    /// Starts a new paragraph at `line` (a line key, `"s.o.g"`) on the page
    /// at `index` (one undo step).
    pub fn split_paragraph(&mut self, index: u32, line: &str) -> Result<(), EditError> {
        let (c, lay, edited) = self.grouping_of(index)?;
        let k = parse_key(line)?;
        let l = group::line_of(&c, &lay, k).ok_or_else(|| EditError::Pages("that line is not on the page".into()))?;
        let p = lay
            .paragraphs
            .iter()
            .find(|p| p.lines.iter().skip(1).any(|&x| x == l))
            .ok_or_else(|| EditError::Pages("that line already starts a paragraph".into()))?;
        if edited.contains(&key_name(&c, &lay, p.lines[0])) {
            return Err(EditError::Pages("Save or undo the edit to this paragraph first".into()));
        }
        self.push_group(index, GroupOverride::Split { line: k })
    }

    /// Joins paragraph `lower` to paragraph `upper` above it, on the page at
    /// `index` (one undo step).
    pub fn join_paragraphs(&mut self, index: u32, upper: &str, lower: &str) -> Result<(), EditError> {
        let (c, lay, edited) = self.grouping_of(index)?;
        let find = |id: &str| -> Result<&crate::content::layout::Paragraph, EditError> {
            let k = parse_key(id)?;
            lay.paragraphs
                .iter()
                .find(|p| group::line_key(&c, &lay, p.lines[0]) == Some(k))
                .ok_or_else(|| EditError::Pages("that paragraph is not on the page".into()))
        };
        let (a, b) = (find(upper)?, find(lower)?);
        if edited.iter().any(|e| e == upper || e == lower) {
            return Err(EditError::Pages("Save or undo the edit to this paragraph first".into()));
        }
        let (_, list) = self.base_page_of(index)?;
        let edits = self.text_list(list);
        if read_paragraphs(&c, &lay)
            .iter()
            .any(|(p, l)| (p.id == upper || p.id == lower) && held_by_edit(&edits, &p.id, l))
        {
            return Err(EditError::Pages(HELD_MSG.into()));
        }
        let (u, l) = (*a.lines.last().unwrap_or(&0), b.lines[0]);
        if std::ptr::eq(a, b) || !group::can_join(&lay, u, l) {
            return Err(EditError::Pages("These lines cannot be one paragraph".into()));
        }
        let (Some(upper), Some(lower)) = (group::line_key(&c, &lay, u), group::line_key(&c, &lay, l)) else {
            return Err(EditError::Pages("These lines cannot be one paragraph".into()));
        };
        self.push_group(index, GroupOverride::Join { upper, lower })
    }

    /// Gives paragraph `id` on the page at `index` new text.
    pub fn set_paragraph_text(&mut self, index: u32, id: &str, text: &str) -> Result<(), EditError> {
        self.set_paragraph(index, id, Some(text), None)
    }

    /// Gives paragraph `id` on the page at `index` new text, a new look, or
    /// both (one undo step).
    pub fn set_paragraph(
        &mut self,
        index: u32,
        id: &str,
        text: Option<&str>,
        style: Option<&StylePatch>,
    ) -> Result<(), EditError> {
        self.change_paragraph(index, id, |e| Ok(e.with(text, style)))
    }

    /// Gives paragraph `id` on the page at `index` new text (left out: as
    /// it is), then `patch` over `range` of it (UTF-16 offsets into the new
    /// text); without a range, or with one over all of the text, over the
    /// whole paragraph as `set_paragraph`. Alignment is the paragraph's,
    /// whatever the range. A range that is empty, runs past the text or
    /// cuts a character in two is refused. One undo step.
    pub fn set_paragraph_range(
        &mut self,
        index: u32,
        id: &str,
        text: Option<&str>,
        patch: &StylePatch,
        range: Option<(u32, u32)>,
    ) -> Result<(), EditError> {
        let Some((start, end)) = range else { return self.set_paragraph(index, id, text, Some(patch)) };
        if start >= end {
            return Err(EditError::Pages("the range is empty: `start` must be before `end`".into()));
        }
        self.change_paragraph(index, id, |e| {
            let (align, rest) = split_align(patch);
            let new = e.with(text, align.as_ref());
            let len = new.text.encode_utf16().count() as u32;
            if end > len {
                return Err(EditError::Pages(format!(
                    "the range runs past the text: `end` is {end}, the text has {len} UTF-16 units"
                )));
            }
            let whole_char = |u: u32| byte_to_utf16(&new.text, utf16_to_byte(&new.text, u)) == u;
            if !whole_char(start) || !whole_char(end) {
                return Err(EditError::Pages("the range cuts a character in two (inside a surrogate pair)".into()));
            }
            if start == 0 && end == len {
                // All of it: the paragraph's look too, as a whole-block patch.
                return Ok(e.with(text, Some(patch)));
            }
            Ok(new.formatted(&SpanFormat { start, end, patch: rest }))
        })
    }

    /// Gives paragraph `id` on the page at `index` the edit `change` makes
    /// of its current one: one undo step, none when nothing changed.
    pub(super) fn change_paragraph(
        &mut self,
        index: u32,
        id: &str,
        change: impl FnOnce(&TextEdit) -> Result<TextEdit, EditError>,
    ) -> Result<(), EditError> {
        self.checked(&[index])?;
        let (mut edits, at, before) = self.edit_of(index, id, None, None)?;
        edits[at] = change(&before)?;
        if edits[at] == before {
            return Ok(());
        }
        self.text_lists.push(Arc::new(edits));
        let mut order = self.order().to_vec();
        order[index as usize].text = Some(self.text_lists.len() as u32 - 1);
        self.set_order(order)?;
        Ok(())
    }

    /// For checks only (`edits-bench style-check`): sets every line of
    /// paragraph `id` on the page at `index` again with its own text and
    /// looks, even lines the file already has (`TextEdit::force`). One undo
    /// step; the flag is not saved in recovery.
    pub fn set_paragraph_forced(&mut self, index: u32, id: &str) -> Result<(), EditError> {
        self.push_unchanged(index, id, true)
    }

    /// For checks only (`edits-bench style-check`): gives paragraph `id` on
    /// the page at `index` a text edit with its own text and looks, as an
    /// edit that changed nothing would be. Lines are kept or set again by
    /// the usual rule. One undo step.
    pub fn set_paragraph_unchanged(&mut self, index: u32, id: &str) -> Result<(), EditError> {
        self.push_unchanged(index, id, false)
    }

    fn push_unchanged(&mut self, index: u32, id: &str, force: bool) -> Result<(), EditError> {
        self.checked(&[index])?;
        let (mut edits, at, _) = self.edit_of(index, id, None, None)?;
        edits[at].force = force;
        self.text_lists.push(Arc::new(edits));
        let mut order = self.order().to_vec();
        order[index as usize].text = Some(self.text_lists.len() as u32 - 1);
        self.set_order(order)
    }

    /// The letters of `text` that paragraph `id` on the page at `index`
    /// would set in a face other than its first one, for the note in the
    /// editor: each face with its letters. Reads only. Empty when the
    /// installed path sets the block in the paragraph's family (its own
    /// choice, which the `substitute` note names) and nothing falls further.
    pub fn fallback_fonts(
        &self,
        index: u32,
        id: &str,
        text: &str,
        style: Option<&StylePatch>,
    ) -> Result<Vec<Substitution>, EditError> {
        let (n, _) = self.base_page_of(index)?;
        let (edits, at, _) = self.edit_of(index, id, Some(text), style)?;
        let e = &edits[at];
        let c = page_content(&self.base, n)?;
        let owns = self.owns_of(&mut self.own_fonts(&c, n), e);
        let set = self.set_block(&c, e, &owns, &mut || [true; 2]);
        Ok(subs_of(&set, e))
    }

    /// The page's edit list with paragraph `id` given `text` and `style`
    /// (not kept): the list, the edit's place in it, and the edit as it was.
    pub(super) fn edit_of(
        &self,
        index: u32,
        id: &str,
        text: Option<&str>,
        style: Option<&StylePatch>,
    ) -> Result<(Vec<TextEdit>, usize, TextEdit), EditError> {
        let (n, list) = self.base_page_of(index)?;
        let mut edits: Vec<TextEdit> = self.text_list(list).as_ref().clone();
        let at = match edits.iter().position(|e| e.id == id) {
            Some(at) => at,
            None => {
                let c = page_content(&self.base, n)?;
                let lay = self.grouped(index, &c);
                let (p, lines) = read_paragraphs(&c, &lay)
                    .into_iter()
                    .find(|(p, _)| p.id == id)
                    .ok_or_else(|| EditError::Pages("that paragraph is not on the page".into()))?;
                if let Some(why) = p.refused {
                    return Err(EditError::Pages(format!("this paragraph cannot be edited ({why})")));
                }
                if held_by_edit(&edits, id, &lines) {
                    return Err(EditError::Pages(HELD_MSG.into()));
                }
                if p.scan {
                    return Err(EditError::Pages("recognised text on a scan is corrected with set_scan_text".into()));
                }
                edits.push(TextEdit {
                    id: id.to_string(),
                    lines,
                    spans: spans_of_views(&p.text, &p.spans),
                    text: p.text,
                    style: p.style,
                    orig_style: None,
                    scan: None,
                    rtl_own: true,
                    hole: false,
                    force: false,
                });
                edits.len() - 1
            }
        };
        let before = edits[at].clone();
        edits[at] = before.with(text, style);
        Ok((edits, at, before))
    }

    /// The file's fonts edit `e`'s looks were drawn in, by their glyph keys,
    /// read only when the own path may take the block (`main_own` decides).
    pub(super) fn owns_of(&self, own_fonts: &mut OwnFonts, e: &TextEdit) -> OwnMap {
        if may_own(e) { self.read_owns(own_fonts, e) } else { OwnMap::new() }
    }

    /// The file's fonts of edit `e`'s style and looks, whatever the style.
    pub(super) fn read_owns(&self, own_fonts: &mut OwnFonts, e: &TextEdit) -> OwnMap {
        let mut out = OwnMap::new();
        let spans = e.spans_or_style();
        for k in e.style.own.into_iter().chain(spans.iter().filter_map(|s| s.look.own)) {
            if !out.contains_key(&k)
                && let Some(o) = own_fonts.get(&self.base, k)
            {
                out.insert(k, o);
            }
        }
        out
    }

    /// Sets edit `e`'s lines as the page writer writes them. `owns` are the
    /// file's fonts the edit was drawn in (`owns_of`); `reach` gives a
    /// one-line block's `Reach::stopped`, asked only when the block would
    /// grow. Each span is set in its look; a line is kept when its text and
    /// its looks are the file's (and the edit is not `force`d).
    pub(super) fn set_block(
        &self,
        _c: &PageContent,
        e: &TextEdit,
        owns: &OwnMap,
        reach: &mut dyn FnMut() -> [bool; 2],
    ) -> SetBlock {
        // On a scan every line is written again, over its cover.
        let restyled = e.restyled() || e.scan.is_some();
        let own = main_own(owns, e);
        let spans = e.spans_or_style().into_owned();
        // The looks, each once, and each character's.
        let mut looks: Vec<RunLook> = Vec::new();
        let mut char_looks: Vec<u16> = Vec::with_capacity(e.text.len());
        let mut at = 0;
        for s in &spans {
            let l = match looks.iter().position(|l| *l == s.look) {
                Some(l) => l,
                None => {
                    looks.push(s.look.clone());
                    looks.len() - 1
                }
            };
            char_looks.extend(e.text[at..s.end].chars().map(|_| u16::try_from(l).unwrap_or(u16::MAX)));
            at = s.end;
        }
        let style_look = look_of_style(&e.style);
        if looks.is_empty() {
            looks.push(style_look.clone());
        }
        // Each look's chain: on the own path its own font first, when it
        // may take it.
        let fonts: Vec<FontResolver> = looks
            .iter()
            .map(|l| {
                let own_l = own.as_ref().and(l.own.filter(|_| may_own_look(e, l))).and_then(|k| owns.get(&k).cloned());
                FontResolver::for_look(own_l, l, &e.text)
            })
            .collect();
        // An edit from before spans has one look, the style's, with no
        // scale of its own: it takes the own font's, as stage 3 set it.
        if e.spans.is_empty()
            && let (Some(o), [only]) = (&own, &mut looks[..])
        {
            only.h_scale = o.h_scale;
        }
        let set = Looks { looks: &looks, fonts: &fonts[..looks.len()], rtl: e.style.rtl };
        let all: Vec<Option<usize>> = (0..char_looks.len()).map(Some).collect();
        let text = Styled::placed(&e.text, &all, &char_looks, 0);
        // The file's lines with their looks, where the new text still has them.
        let orig_looks: Vec<Styled> = orig_placed(e)
            .iter()
            .zip(&e.lines)
            .map(|(places, o)| {
                let or = o.looks.first().and_then(|l| looks.iter().position(|x| x == l)).unwrap_or(0);
                Styled::placed(&o.text, places, &char_looks, u16::try_from(or).unwrap_or(u16::MAX))
            })
            .collect();
        let style = e.style.text_style();
        // A look's size as a share of the block's (1 for the same size, to a thousandth).
        let ratio = |l: &RunLook| {
            if (l.size * 1000.0).round() == (e.style.size * 1000.0).round() {
                1.0
            } else {
                l.size / e.style.size.max(0.1)
            }
        };
        // Look 0 in the block's own face, size and baseline: what is not in
        // a span is set so (its face, then Plex).
        let plain = |k: usize| {
            let l = &looks[k];
            k == 0
                && l.family == e.style.family
                && l.bold == e.style.bold
                && l.italic == e.style.italic
                && ratio(l) == 1.0
                && l.rise == 0.0
                && (l.h_scale - 1.0).abs() < 1e-3
        };
        // The pieces of `t` set in a face of their own, at their look's
        // size and rise; `measure`: only those not in plain look 0.
        let font_spans = |t: &Styled, measure: bool| -> Vec<edits_text::FontSpan> {
            let mut out = Vec::new();
            let mut seg = 0;
            while seg < t.text.len() {
                let k = t.at(seg) as usize;
                let mut end = seg;
                while end < t.text.len() && t.at(end) as usize == k {
                    end += 1;
                }
                let start = seg;
                seg = end;
                let (Some(l), Some(chain)) = (looks.get(k), fonts.get(k)) else { continue };
                if measure && plain(k) {
                    continue;
                }
                for run in chain.runs(&t.text[start..end]) {
                    let FaceRef::Face { id, .. } = chain.face(run.source) else { continue };
                    let scale = ratio(l) * run.scale;
                    if plain(k) && (run.source == 0 || (id == style.font && scale == 1.0)) {
                        continue;
                    }
                    let range = start + run.range.start..start + run.range.end;
                    let h_scale = l.h_scale;
                    out.push(edits_text::FontSpan {
                        range,
                        font: id,
                        scale,
                        rise: l.rise,
                        look: u16::try_from(k).unwrap_or(u16::MAX),
                        h_scale,
                    });
                }
            }
            out
        };
        // The file's own lines must fit again in the installed face,
        // which may set wider than the file's: grown on the side the
        // text is not lined up on.
        let (x, width) = {
            let mut width = e.style.width.max(1.0);
            if own.is_none() {
                for (k, o) in orig_looks.iter().enumerate() {
                    let o = o.trimmed();
                    let natural = edits_text::layout_runs(&o.text, &font_spans(&o, true), &style, 0.0).width;
                    width = width.max(natural + if k == 0 { e.style.indent } else { 0.0 });
                }
            }
            let extra = width - e.style.width.max(1.0);
            // Which page sides that growth would pass (left, right).
            let grows = match e.style.align.as_str() {
                "right" => [true, false],
                "center" => [true, true],
                _ => [false, true],
            };
            // A one-line block's box already runs to its reach: it
            // grows no further on a side where other text or a
            // border stops it, and wraps below instead.
            let stopped = extra > 0.0 && e.lines.len() == 1 && {
                let stops = reach();
                (grows[0] && stops[0]) || (grows[1] && stops[1])
            };
            let (width, extra) = if stopped { (e.style.width.max(1.0), 0.0) } else { (width, extra) };
            let x = match e.style.align.as_str() {
                "right" => e.style.x - extra,
                "center" => e.style.x - extra / 2.0,
                _ => e.style.x,
            };
            (x, width)
        };
        // A change inside one line keeps the file's line breaks (and
        // so every other line), when that line still fits.
        // A paragraph only moved keeps them too: its lines are all set
        // again, each moved.
        let moved_only = e.scan.is_none() && e.orig_style.as_ref().is_some_and(|o| e.style.same_but_place(o));
        let fixed: Option<Vec<Styled>> = if restyled && !moved_only {
            None
        } else {
            local_placed(e).map(|v| v.iter().map(|(t, at)| Styled::placed(t, at, &char_looks, 0)).collect())
        };
        let installed = |fixed: Option<&[Styled]>| {
            if let Some(fx) = fixed {
                // Laid out unwrapped, so each line is one of the file's. A
                // line with the file's text and looks fitted there, whatever
                // the installed face measures; every other line must fit.
                let joined = Styled::join(fx);
                let mut lay = edits_text::layout_runs(&joined.text, &font_spans(&joined, false), &style, 1.0e6);
                let as_file =
                    |k: usize, t: &Styled| orig_looks.get(k).is_some_and(|o| o.text == t.text && o.looks == t.looks);
                let fits = lay.lines.len() == fx.len()
                    && lay
                        .lines
                        .iter()
                        .zip(fx.iter())
                        .enumerate()
                        .all(|(k, (l, t))| l.width <= width + 0.01 || as_file(k, t));
                if fits {
                    for (k, line) in lay.lines.iter_mut().enumerate() {
                        line.first = k == 0 || e.lines.get(k - 1).is_some_and(|o| o.forced);
                        line.last = k + 1 == fx.len() || e.lines.get(k).is_some_and(|o| o.forced);
                    }
                    return lay;
                }
            }
            edits_text::layout_runs(&e.text, &font_spans(&text, false), &style, width)
        };
        let lines = match &own {
            Some(o) => {
                let layout = |fx| own_layout(&text, &e.style, o, &set, &e.lines, &orig_looks, fx);
                match fixed.as_deref().and_then(|fx| layout(Some(fx))) {
                    Some(lines) => SetLines::Own(lines),
                    None => SetLines::Own(layout(None).unwrap_or_default()),
                }
            }
            None => SetLines::Installed(installed(fixed.as_deref())),
        };
        let texts: Vec<String> = match &lines {
            // In reading order (glyphs are in visual order). A glyph's text
            // is the text it was shaped from, so a bracket drawn mirrored
            // already reads as it should: the order only, no mirroring.
            SetLines::Installed(lay) => lay
                .lines
                .iter()
                .map(|l| {
                    let units: Vec<String> =
                        l.glyphs.iter().filter(|g| !g.text.is_empty()).map(|g| g.text.clone()).collect();
                    let (order, _) = crate::content::layout::reading_permutation(&units);
                    order.iter().map(|&u| units[u].as_str()).collect()
                })
                .collect(),
            SetLines::Own(own_lines) => own_lines.iter().map(|l| l.text.clone()).collect(),
        };
        // Each character's look, its ends' whitespace left out and each
        // run of whitespace as one (as `squash` compares the text).
        fn squashed(chars: impl Iterator<Item = (char, Option<u16>)>) -> Option<Vec<u16>> {
            let mut out: Vec<u16> = Vec::new();
            let mut space: Option<Option<u16>> = None;
            for (c, l) in chars {
                if c.is_whitespace() {
                    space = space.or(Some(l));
                    continue;
                }
                if let (Some(sp), false) = (space.take(), out.is_empty()) {
                    out.push(sp?);
                }
                out.push(l?);
            }
            Some(out)
        }
        let styled = |t: &Styled| squashed(t.text.char_indices().map(|(b, c)| (c, Some(t.at(b)))));
        // Each new line's: where its text is in the block's; where it is
        // not found, the file's line's (as the new text has them).
        let mut from = 0;
        let new_looks: Vec<Option<Vec<u16>>> = texts
            .iter()
            .enumerate()
            .map(|(k, t)| match crate::textedit::caret::find(&e.text, from, t) {
                Some(map) => {
                    let (a, b) = (map[0], map[t.len()]);
                    from = b;
                    let seg = e.text.get(a..b)?;
                    squashed(seg.char_indices().map(|(i, c)| (c, Some(text.at(a + i)))))
                }
                None => orig_looks.get(k).and_then(styled),
            })
            .collect();
        // A line keeps its looks when each of its characters has the look
        // it had (a line-end hyphen the paragraph took out has none).
        let same_looks = |o: &OrigLine, k: usize| {
            if e.spans.is_empty() || o.looks.is_empty() {
                // An edit from before spans: one look.
                return true;
            }
            let Some(new) = &new_looks[k] else { return false };
            let block_look = |i: &u16| looks.iter().position(|x| Some(x) == o.looks.get(*i as usize)).map(|p| p as u16);
            if o.char_looks.is_empty() {
                // Older data: the looks in order, adjacent equal ones merged.
                let old: Option<Vec<u16>> =
                    o.looks.iter().map(|l| looks.iter().position(|x| x == l).map(|p| p as u16)).collect();
                let mut merged = new.clone();
                merged.dedup();
                return old.is_some_and(|old| old == merged);
            }
            let chars = o.text.trim().chars().zip(o.char_looks.iter().map(block_look));
            let Some(old) = squashed(chars) else { return false };
            // The new line may end in the hyphen the old one had no look for.
            new.len() >= old.len() && new.len() <= old.len() + 1 && new[..old.len()] == old[..]
        };
        let kept: Vec<bool> = (0..texts.len())
            .map(|k| {
                !e.force
                    && !restyled
                    && e.lines.get(k).is_some_and(|o| squash(&o.text) == squash(&texts[k]) && same_looks(o, k))
            })
            .collect();
        // Each changed line on the original line's baseline; with a
        // new size, every line from the first.
        // A moved paragraph's lines keep their spacing, moved with it.
        let resized = e.scan.is_some() || e.orig_style.as_ref().is_some_and(|o| (o.size - e.style.size).abs() > 1e-3);
        let dy = e.orig_style.as_ref().filter(|_| !resized).map_or(0.0, |o| e.style.baseline - o.baseline);
        let baselines = (0..texts.len())
            .map(|k| match e.lines.get(k) {
                _ if resized => e.style.baseline - k as f32 * e.style.spacing,
                Some(o) => o.baseline + dy,
                None => {
                    let last = e.lines.last().map_or(e.style.baseline, |o| o.baseline + dy);
                    last - (k + 1 - e.lines.len()) as f32 * e.style.spacing
                }
            })
            .collect();
        SetBlock { lines, texts, baselines, kept, x, width, own, spans, looks, fonts, rtl: e.style.rtl }
    }

    /// Paragraph `id` of page `index` given `text` and `patch`, then
    /// changed by `tweak`: the edit and its block as set (for tests).
    #[cfg(test)]
    pub(crate) fn block_for(
        &self,
        index: u32,
        id: &str,
        text: &str,
        patch: Option<&StylePatch>,
        tweak: impl FnOnce(&mut TextEdit),
    ) -> (TextEdit, SetBlock) {
        let (edits, at, _) = self.edit_of(index, id, Some(text), patch).unwrap();
        let mut e = edits[at].clone();
        tweak(&mut e);
        let (n, _) = self.base_page_of(index).unwrap();
        let c = page_content(&self.base, n).unwrap();
        let owns = self.owns_of(&mut self.own_fonts(&c, n), &e);
        let set = self.set_block(&c, &e, &owns, &mut || [true; 2]);
        (e, set)
    }

    /// Writes the text and object edits of the pages in `pages` (where each
    /// page dictionary is in `out.objects`, its base page, its text edits and
    /// its object edits).
    pub(super) fn draw_content_edits(&self, pages: &[ContentEdits], out: &mut Out) -> Result<(), EditError> {
        use std::fmt::Write as _;
        let mut texts: Vec<(usize, Vec<Block>, String, String)> = Vec::new();
        for &(at, n, tk, ok, gk) in pages {
            let edits = self.text_list(tk);
            let objects = ok.and_then(|k| self.object_lists.get(k as usize)).cloned().unwrap_or_default();
            if edits.is_empty() && objects.is_empty() {
                continue;
            }
            let c = page_content(&self.base, n)?;
            let by_key = glyph_keys(&c);
            // Each edit's new lines; original lines whose text is unchanged
            // stay as they are and are not drawn again.
            let mut blocks = Vec::new();
            let mut remove = Vec::new();
            let mut own_text = String::new();
            // Rectangles covering corrected lines of a scan (drawn first).
            let mut cover = String::new();
            let mut own_fonts = self.own_fonts(&c, n);
            // The page's /ColorSpace resources: a look's paint in one of them
            // is set again as it is.
            let spaces = self.color_spaces(&out.objects[at].1);
            // The page's layout, read once and only if a one-line block
            // needs its reach.
            let mut grouped: Option<Layout> = None;
            for e in edits.iter() {
                if e.hole {
                    // Open for typing: every line leaves the page.
                    remove.extend(e.lines.iter().flat_map(|o| o.glyphs.iter().filter_map(|k| by_key.get(k).copied())));
                    continue;
                }
                if let Some(sc) = &e.scan {
                    let [r, g, b] = sc.background;
                    let _ = writeln!(cover, "{r} {g} {b} rg");
                    for c in &sc.rects {
                        let _ = writeln!(cover, "{} {} {} {} re f", c[0], c[1], c[2] - c[0], c[3] - c[1]);
                    }
                }
                let owns = self.owns_of(&mut own_fonts, e);
                let mut reach = || {
                    let lay = grouped.get_or_insert_with(|| self.grouped_by(gk, Some(n), &c));
                    e.lines[0]
                        .glyphs
                        .first()
                        .and_then(|&k| group::line_of(&c, lay, k))
                        .map_or([true; 2], |i| crate::textedit::read::reach(lay, &lay.lines[i]).stopped)
                };
                let set = self.set_block(&c, e, &owns, &mut reach);
                let changed: Vec<usize> = (0..set.kept.len()).filter(|&k| !set.kept[k]).collect();
                let (ops, pieces) = block_ops(&set, &changed, &|k| spaces.iter().any(|s| s == k.as_bytes()));
                own_text.push_str(&ops);
                blocks.extend(pieces);
                for (k, o) in e.lines.iter().enumerate() {
                    if !set.kept.get(k).copied().unwrap_or(false) {
                        remove.extend(o.glyphs.iter().filter_map(|k| by_key.get(k).copied()));
                    }
                }
            }
            let (splices, pictures) = self.object_splices(&c, &objects);
            if remove.is_empty() && blocks.is_empty() && own_text.is_empty() && splices.is_empty() && cover.is_empty() {
                continue;
            }
            let unique: BTreeSet<(usize, usize)> = remove.iter().map(|g| (g.el, g.g)).collect();
            let remove: Vec<GlyphRef> = unique.into_iter().map(|(el, g)| GlyphRef { el, g }).collect();
            let new_streams = rewrite_page_with(&c, &remove, &splices).map_err(EditError::Pages)?;
            let mut replaced: HashMap<Ref, Ref> = HashMap::new();
            for (s, bytes) in new_streams {
                let Some(Some(old)) = c.streams.get(s) else { continue };
                let mut sd = Dict::default();
                sd.set(b"Filter", Obj::name("FlateDecode"));
                replaced.insert(*old, out.add(Obj::Stream(sd, deflate(&bytes))));
            }
            let Obj::Dict(dict) = &mut out.objects[at].1 else { continue };
            let mut contents: Vec<Obj> = match dict.get(b"Contents") {
                Some(Obj::Array(a)) => a.clone(),
                Some(c @ Obj::Ref(_)) => vec![c.clone()],
                _ => Vec::new(),
            };
            for o in &mut contents {
                if let Some(r) = o.as_ref()
                    && let Some(new) = replaced.get(&r)
                {
                    *o = Obj::Ref(*new);
                }
            }
            dict.set(b"Contents", Obj::Array(contents));
            if !pictures.is_empty() {
                let refs: Vec<(String, Ref)> = pictures
                    .iter()
                    .filter_map(|(name, n)| {
                        let img = self.images.get(*n as usize)?;
                        Some((name.clone(), super::image_objects(img, &mut |o| out.add(o))))
                    })
                    .collect();
                let Obj::Dict(dict) = &mut out.objects[at].1 else { continue };
                let mut res = dict.get(b"Resources").and_then(Obj::as_dict).cloned().unwrap_or_default();
                let mut xd = match res.get(b"XObject") {
                    Some(Obj::Dict(d)) => d.clone(),
                    Some(o) => self.base.resolve(o).ok().and_then(|o| o.as_dict().cloned()).unwrap_or_default(),
                    None => Dict::default(),
                };
                for (name, r) in refs {
                    xd.set(name.as_bytes(), Obj::Ref(r));
                }
                res.set(b"XObject", Obj::Dict(xd));
                dict.set(b"Resources", Obj::Dict(res));
            }
            if !blocks.is_empty() || !own_text.is_empty() || !cover.is_empty() {
                // The covers go first, in their own q/Q, under the text.
                if !cover.is_empty() {
                    cover = format!("q\n{cover}Q\n");
                }
                texts.push((at, blocks, own_text, cover));
            }
        }
        if texts.is_empty() {
            return Ok(());
        }
        let parts: Vec<Vec<edits_text::BlockRef>> = texts.iter().map(|(_, b, _, _)| block_refs(b)).collect();
        let refs: Vec<&edits_text::Blocks> = parts.iter().map(|p| p.as_slice()).collect();
        // Names free on every page written: a page saved with edited text
        // already has fonts of the first prefix.
        let taken: Vec<Vec<u8>> = texts
            .iter()
            .filter_map(|(at, ..)| match &out.objects[*at].1 {
                Obj::Dict(d) => d.get(b"Resources").and_then(Obj::as_dict)?.get(b"Font").and_then(Obj::as_dict),
                _ => None,
            })
            .flat_map(|fd| fd.0.iter().map(|(k, _)| k.clone()))
            .collect();
        let prefix = font_prefix(taken.iter().map(Vec::as_slice));
        let (ops, fonts) = edits_text::pdf_text_fonts(&refs, &prefix);
        let fonts: Vec<(String, Ref)> =
            fonts.iter().map(|(name, f)| (name.clone(), font_objects(f, true, &mut |o| out.add(o)))).collect();
        let mut open = Dict::default();
        open.set(b"EditsOpen", Obj::Bool(true));
        let open = out.add(Obj::Stream(open, b"q\n".to_vec()));
        for ((at, _, own, cover), ops) in texts.iter().zip(ops) {
            let content = format!("Q\nq\n{cover}{ops}{own}Q\n");
            let mut sd = Dict::default();
            sd.set(b"EditsText", Obj::Bool(true));
            sd.set(b"Filter", Obj::name("FlateDecode"));
            let stream = out.add(Obj::Stream(sd, deflate(content.as_bytes())));
            let Obj::Dict(dict) = &mut out.objects[*at].1 else { continue };
            let mut contents = vec![Obj::Ref(open)];
            if let Some(Obj::Array(a)) = dict.get(b"Contents") {
                contents.extend(a.iter().cloned());
            }
            contents.push(Obj::Ref(stream));
            dict.set(b"Contents", Obj::Array(contents));
            let mut res = dict.get(b"Resources").and_then(Obj::as_dict).cloned().unwrap_or_default();
            let mut fd = res.get(b"Font").and_then(Obj::as_dict).cloned().unwrap_or_default();
            for (name, r) in &fonts {
                fd.set(name.as_bytes(), Obj::Ref(*r));
            }
            res.set(b"Font", Obj::Dict(fd));
            dict.set(b"Resources", Obj::Dict(res));
        }
        Ok(())
    }

    /// The names of the /ColorSpace resources of page dictionary `page`.
    fn color_spaces(&self, page: &Obj) -> Vec<Vec<u8>> {
        let dict = |o: &Obj| self.base.resolve(o).ok().and_then(|o| o.as_dict().cloned());
        let Obj::Dict(page) = page else { return Vec::new() };
        page.get(b"Resources")
            .and_then(dict)
            .and_then(|res| res.get(b"ColorSpace").and_then(dict))
            .map(|cs| cs.0.iter().map(|(k, _)| k.clone()).collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::content::tests::{HELV, pdf_with};
    use crate::pdf::{FileSource, PdfFile};
    use crate::session::pages::tests::temp;
    use crate::textedit::breaks::{Piece, local_lines};
    use crate::textedit::fonts::installed::{ARABIC_CLASSES, arabic_family, family_for, family_without_arabic};
    use crate::textedit::read::join_lines;
    use crate::textedit::write::FONT_RES;

    fn glyphs_of(path: &std::path::Path) -> Vec<(String, f32, f32)> {
        let f = PdfFile::open(FileSource::open(path).unwrap()).unwrap();
        let c = page_content(&f, 0).unwrap();
        c.runs().flat_map(|r| r.glyphs.iter().map(|g| (g.text.clone(), g.x, g.y))).collect()
    }

    #[test]
    fn a_paragraph_gets_new_text_and_the_rest_stays() {
        // Two paragraphs: a justified one of three lines and a heading below.
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog and runs away from) Tj T* (the farm.) Tj ET \
            BT /F1 14 Tf 72 640 Td (Heading below) Tj ET";
        let path = temp("text-edit.pdf", &pdf_with(src, HELV));
        let before = glyphs_of(&path);
        let mut s = crate::Session::open(&path).unwrap();
        let paras = s.paragraphs(0).unwrap();
        assert_eq!(paras.len(), 2, "{:?}", paras.iter().map(|p| &p.text).collect::<Vec<_>>());
        let p = paras.iter().find(|p| p.text.starts_with("The quick")).unwrap();
        assert!(p.refused.is_none());
        assert_eq!(p.style.baseline, 700.0);
        assert_eq!(p.style.x, 72.0);
        assert_eq!(p.style.spacing, 12.0);
        assert_eq!(p.style.family, "Arial", "Helvetica is set in Arial");
        s.set_paragraph_text(0, &p.id.clone(), "The quick red fox jumps over the lazy dog.").unwrap();
        let shown = s.paragraphs(0).unwrap();
        assert!(shown.iter().any(|q| q.edited && q.text == "The quick red fox jumps over the lazy dog."));
        let out = path.with_file_name("text-edit-saved.pdf");
        s.save(&out).unwrap();

        let after = glyphs_of(&out);
        let text: String = after.iter().map(|g| g.0.as_str()).collect();
        assert!(text.contains("red fox"), "{text}");
        assert!(!text.contains("brown"), "the old words are gone: {text}");
        // The heading's glyphs are exactly where they were.
        let heading = |gs: &[(String, f32, f32)]| gs.iter().filter(|g| g.2 == 640.0).cloned().collect::<Vec<_>>();
        assert_eq!(heading(&before), heading(&after));
        // The new text starts on the old first baseline at the old start.
        let first = after.iter().find(|g| g.0 == "T" && g.2 > 650.0).unwrap();
        assert!((first.1 - 72.0).abs() < 0.01 && (first.2 - 700.0).abs() < 0.01, "{first:?}");

        // Undo brings the old text back.
        s.undo().unwrap();
        assert!(s.paragraphs(0).unwrap().iter().all(|q| !q.edited));
    }

    /// The fonts the page's text is drawn in, by resource name.
    fn fonts_of(path: &std::path::Path) -> Vec<(String, String)> {
        let f = PdfFile::open(FileSource::open(path).unwrap()).unwrap();
        let c = page_content(&f, 0).unwrap();
        c.runs()
            .map(|r| {
                (String::from_utf8_lossy(&r.font_key).into_owned(), r.glyphs.iter().map(|g| g.text.as_str()).collect())
            })
            .collect()
    }

    #[test]
    fn the_files_own_font_when_it_has_the_characters() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog.) Tj ET";
        let path = temp("text-own.pdf", &pdf_with(src, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let own = p.own_chars.clone().unwrap();
        assert!(own.contains('q') && own.contains('\u{e9}'), "WinAnsi text: {own}");
        s.set_paragraph_text(0, &p.id, "The quick red fox jumps over the lazy caf\u{e9} dog.").unwrap();
        let out = path.with_file_name("text-own-saved.pdf");
        s.save(&out).unwrap();
        let runs = fonts_of(&out);
        assert!(runs.iter().all(|(k, _)| k == "F1"), "set in the file's font: {runs:?}");
        let text: String = runs.iter().map(|r| r.1.as_str()).collect();
        assert!(text.contains("red") && text.contains("caf\u{e9}"), "{text}");
        let after = glyphs_of(&out);
        let first = after.iter().find(|g| g.0 == "T").unwrap();
        assert!((first.1 - 72.0).abs() < 0.01 && (first.2 - 700.0).abs() < 0.01, "{first:?}");

        // A character Helvetica's encoding does not have: it falls back to
        // an installed face.
        let mut s = crate::Session::open(&path).unwrap();
        s.set_paragraph_text(0, &p.id, "The quick fox \u{2192} the lazy dog.").unwrap();
        let out = path.with_file_name("text-own-arrow.pdf");
        s.save(&out).unwrap();
        let runs = fonts_of(&out);
        assert!(runs.iter().any(|(k, _)| k.starts_with(FONT_RES)), "{runs:?}");
    }

    #[test]
    fn own_fonts_are_read_once_until_the_base_changes() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog.) Tj ET";
        let path = temp("text-own-cache.pdf", &pdf_with(src, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let k = p.style.own.expect("Helvetica is the paragraph's own font");
        assert_eq!(s.own_cache.len(), 1);
        let c = page_content(&s.base, 0).unwrap();
        let a = s.own_fonts(&c, 0).get(&s.base, k).unwrap();
        let b = s.own_fonts(&c, 0).get(&s.base, k).unwrap();
        assert!(Arc::ptr_eq(&a, &b), "a second reader reads the font again");
        assert_eq!(s.own_cache.len(), 1);
        // A change and its rebuild keep it.
        let text = p.text.replace("lazy", "sleepy");
        s.set_paragraph_text(0, &p.id, &text).unwrap();
        let c = page_content(&s.base, 0).unwrap();
        assert!(Arc::ptr_eq(&a, &s.own_fonts(&c, 0).get(&s.base, k).unwrap()));
        // Saving makes the saved file the base: read again from it.
        let out = path.with_file_name("text-own-cache-saved.pdf");
        s.save(&out).unwrap();
        assert_eq!(s.own_cache.len(), 0);
    }

    #[test]
    fn set_block_marks_kept_lines() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog.) Tj ET";
        let path = temp("text-set-block.pdf", &pdf_with(src, HELV));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let text = p.text.replace("lazy", "sleepy");
        let (edits, at, _) = s.edit_of(0, &p.id, Some(&text), None).unwrap();
        let e = &edits[at];
        let c = page_content(&s.base, 0).unwrap();
        let owns = s.owns_of(&mut OwnFonts::new(&c), e);
        let set = s.set_block(&c, e, &owns, &mut || [true; 2]);
        assert_eq!(set.kept, vec![true, false]);
        assert_eq!(set.baselines, vec![700.0, 688.0]);
        assert!(matches!(set.lines, SetLines::Own(_)));
        // Only line 2 is written.
        let (ops, pieces) = block_ops(&set, &[1], &|_| false);
        assert!(ops.contains("688.000 Tm") && !ops.contains("700.000 Tm"), "{ops}");
        assert!(pieces.is_empty());
    }

    /// A glyph's text, origin and advance.
    type G = (String, f32, f32, f32);

    /// The page's text runs: font resource name, size and glyphs.
    fn glyph_runs(path: &std::path::Path) -> Vec<(String, f32, Vec<G>)> {
        let f = PdfFile::open(FileSource::open(path).unwrap()).unwrap();
        let c = page_content(&f, 0).unwrap();
        c.runs()
            .map(|r| {
                let glyphs = r.glyphs.iter().map(|g| (g.text.clone(), g.x, g.y, g.adv)).collect();
                (String::from_utf8_lossy(&r.font_key).into_owned(), r.size, glyphs)
            })
            .collect()
    }

    const TWO_LINES: &[u8] =
        b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog.) Tj ET";

    /// The two-line Helvetica paragraph with `ch` typed after "dog"'s "d",
    /// saved; the saved file.
    fn saved_with_letter(name: &str, ch: char) -> std::path::PathBuf {
        let path = temp(&format!("{name}.pdf"), &pdf_with(TWO_LINES, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let text = p.text.replace("dog", &format!("d{ch}og"));
        s.set_paragraph_text(0, &p.id, &text).unwrap();
        let out = path.with_file_name(format!("{name}-saved.pdf"));
        s.save(&out).unwrap();
        out
    }

    #[test]
    fn fallback_fonts_names_the_face_and_letters() {
        let path = temp("text-fallback-names.pdf", &pdf_with(TWO_LINES, HELV));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let text = p.text.replace("dog", "d\u{15F}o\u{11F}");
        let subs = s.fallback_fonts(0, &p.id, &text, None).unwrap();
        assert_eq!(subs.len(), 1, "{subs:?}");
        assert_eq!(subs[0].chars, "\u{15F}\u{11F}");
        assert!(!subs[0].family.is_empty(), "{subs:?}");
        // Nothing is pushed: the paragraph is not edited.
        assert!(!s.paragraphs(0).unwrap()[0].edited);
        // Text the file's font has names nothing.
        assert!(s.fallback_fonts(0, &p.id, &p.text, None).unwrap().is_empty());
    }

    #[test]
    fn one_missing_letter_keeps_the_rest_in_the_files_font() {
        let out = saved_with_letter("text-one-missing", '\u{15F}');
        let runs = glyph_runs(&out);
        let mut fallback = 0;
        for (key, _, glyphs) in &runs {
            for (t, ..) in glyphs.iter().filter(|g| !g.0.trim().is_empty()) {
                if t == "\u{15F}" {
                    assert!(key.starts_with(FONT_RES), "the missing letter falls back: {runs:?}");
                } else {
                    assert_eq!(key, "F1", "{t:?} stays in the file's font: {runs:?}");
                }
            }
            if glyphs.iter().any(|g| g.0 == "\u{15F}") {
                fallback += 1;
            }
        }
        assert_eq!(fallback, 1, "one run holds the letter: {runs:?}");
        let text: String = runs.iter().flat_map(|r| r.2.iter().map(|g| g.0.as_str())).collect();
        assert!(text.contains("lazy") && text.contains("og."), "{text}");
    }

    #[test]
    fn a_fallback_letter_sits_on_the_line_in_the_runs_size() {
        let out = saved_with_letter("text-fallback-line", '\u{15F}');
        let runs = glyph_runs(&out);
        let (_, size, glyphs) = runs.iter().find(|r| r.2.iter().any(|g| g.0 == "\u{15F}")).unwrap();
        let s = glyphs.iter().find(|g| g.0 == "\u{15F}").unwrap();
        assert!((s.2 - 688.0).abs() < 0.01, "on the second line's baseline: {s:?}");
        // Its neighbours, in the file's font.
        let on_line: Vec<&G> = runs
            .iter()
            .filter(|r| r.0 == "F1")
            .flat_map(|r| r.2.iter())
            .filter(|g| (g.2 - 688.0).abs() < 0.01)
            .collect();
        let d = on_line.iter().filter(|g| g.0 == "d").map(|g| g.1).fold(f32::MIN, f32::max);
        let o = on_line.iter().filter(|g| g.0 == "o").map(|g| g.1).fold(f32::MAX, f32::min);
        assert!(d > f32::MIN && o < f32::MAX, "its neighbours are in the file's font: {runs:?}");
        assert!(d < s.1 && s.1 < o, "between its neighbours: d {d}, \u{15F} {}, o {o}", s.1);
        assert!((0.8..=1.25).contains(&(size / 10.0)), "matched size: {size}");
    }

    #[test]
    fn fallback_faces_are_embedded_as_subsets_with_to_unicode() {
        let out = saved_with_letter("text-fallback-embed", '\u{15F}');
        let runs = glyph_runs(&out);
        let key = runs.iter().find(|r| r.2.iter().any(|g| g.0 == "\u{15F}")).map(|r| r.0.clone()).unwrap();
        assert!(key.starts_with(FONT_RES), "{key}");
        let f = PdfFile::open(FileSource::open(&out).unwrap()).unwrap();
        let page = f.get(f.pages().unwrap()[0]).unwrap();
        let dict = |o: &Obj| f.resolve(o).unwrap().as_dict().cloned().unwrap();
        let page = page.as_dict().unwrap();
        let res = dict(page.get(b"Resources").unwrap());
        let fonts = dict(res.get(b"Font").unwrap());
        let font = dict(fonts.get(key.as_bytes()).unwrap());
        assert_eq!(font.name(b"Subtype"), Some(&b"Type0"[..]));
        let base = font.name(b"BaseFont").map(|n| String::from_utf8_lossy(n).into_owned()).unwrap();
        let tag: Vec<char> = base.chars().take(7).collect();
        assert!(
            tag.len() == 7 && tag[..6].iter().all(|c| c.is_ascii_uppercase()) && tag[6] == '+',
            "a subset name: {base}"
        );
        assert!(font.get(b"ToUnicode").is_some(), "a ToUnicode map");
        let kids = f.resolve(font.get(b"DescendantFonts").unwrap()).unwrap();
        let cid = dict(&kids.as_array().unwrap()[0]);
        assert_eq!(cid.name(b"Subtype"), Some(&b"CIDFontType2"[..]));
        let desc = dict(cid.get(b"FontDescriptor").unwrap());
        assert!(desc.get(b"FontFile2").is_some(), "the program is embedded");
    }

    #[test]
    fn unchanged_lines_tighter_than_the_font_measures_are_kept() {
        // Justified lines the file set with less room than the font's
        // widths give: unchanged, they keep the file's breaks and are kept.
        let src = b"BT /F1 10 Tf -0.6 Tc 72 700 Td (aaaa aaaa aaaa aaaa) Tj ET \
            BT /F1 10 Tf -0.6 Tc 72 688 Td (bbbb bbbb bbbb bbbb) Tj ET BT /F1 10 Tf 72 676 Td (end) Tj ET";
        let path = temp("text-tight-kept.pdf", &pdf_with(src, HELV));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert_eq!(p.lines.len(), 3, "{:?}", p.text);
        let (_, set) = s.block_for(0, &p.id, &p.text, None, |_| {});
        assert_eq!(set.kept, vec![true, true, true], "{:?} {:?}", p.style.align, set.texts);
        // A change in the last line keeps the others too.
        let text = p.text.replace("end", "fin");
        let (_, set) = s.block_for(0, &p.id, &text, None, |_| {});
        assert_eq!(set.kept, vec![true, true, false], "{:?}", set.texts);
    }

    #[test]
    fn a_fallback_letter_in_a_justified_line_keeps_the_width() {
        let src = b"BT /F1 10 Tf 2.78 Tw 72 700 Td (aaaa aaaa aaaa) Tj ET BT /F1 10 Tf 0 Tw 72 688 Td (bbbbbbbbbbbbbb) Tj ET \
            BT /F1 10 Tf 72 676 Td (end) Tj ET";
        let path = temp("text-justify-fallback.pdf", &pdf_with(src, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert_eq!(p.style.align, "justify", "{:?}", p.style);
        let text = p.text.replacen("aaaa", "a\u{15F}aaa", 1);
        s.set_paragraph_text(0, &p.id, &text).unwrap();
        let out = path.with_file_name("text-justify-fallback-saved.pdf");
        s.save(&out).unwrap();
        let (x0, x1) = (p.style.x - 0.5, p.style.x + p.style.width + 0.5);
        let runs = glyph_runs(&out);
        let others = runs.iter().filter(|r| r.0 != "F1").flat_map(|r| r.2.iter()).filter(|g| g.0 != "\u{15F}");
        assert_eq!(others.count(), 0, "only the missing letter falls back: {runs:?}");
        let glyphs: Vec<G> = runs.into_iter().flat_map(|r| r.2).filter(|g| !g.0.trim().is_empty()).collect();
        assert!(glyphs.iter().any(|g| g.0 == "\u{15F}"), "{glyphs:?}");
        for g in &glyphs {
            assert!(g.1 >= x0 && g.1 + g.3 <= x1, "{g:?} inside [{x0}, {x1}]");
        }
    }

    #[test]
    fn an_arabic_word_in_a_latin_line_is_set_right_to_left() {
        let word = "\u{633}\u{644}\u{627}\u{645}";
        let path = temp("text-arabic-word.pdf", &pdf_with(TWO_LINES, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let text = p.text.replace("lazy", &format!("lazy {word}"));
        s.set_paragraph_text(0, &p.id, &text).unwrap();
        let out = path.with_file_name("text-arabic-word-saved.pdf");
        s.save(&out).unwrap();
        let runs = glyph_runs(&out);
        let mut arabic: Vec<G> = runs
            .iter()
            .flat_map(|r| r.2.iter())
            .filter(|g| g.0.chars().any(|c| ('\u{600}'..='\u{6FF}').contains(&c)))
            .cloned()
            .collect();
        assert!(!arabic.is_empty(), "{runs:?}");
        // Right to left: the first letter is rightmost, and the word reads
        // back in logical order from right to left.
        arabic.sort_by(|a, b| b.1.total_cmp(&a.1));
        let read: String = arabic.iter().map(|g| g.0.as_str()).collect();
        assert_eq!(read, word, "{arabic:?}");
        let latin = runs.iter().filter(|r| r.0 != "F1").flat_map(|r| r.2.iter()).filter(|g| g.0.is_ascii());
        assert_eq!(latin.filter(|g| !g.0.trim().is_empty()).count(), 0, "the Latin letters stay in F1: {runs:?}");
    }

    #[test]
    fn a_letter_no_font_has_still_saves() {
        let out = saved_with_letter("text-no-font", '\u{E000}');
        let runs = glyph_runs(&out);
        for (key, _, glyphs) in &runs {
            for (t, ..) in glyphs.iter().filter(|g| !g.0.trim().is_empty() && g.0 != "\u{E000}") {
                assert_eq!(key, "F1", "{t:?} stays in the file's font: {runs:?}");
            }
        }
    }

    #[test]
    fn a_letter_the_family_lacks_comes_from_the_next_font() {
        let faces = super::super::items::system_fonts();
        let installed = |name: &str| faces.iter().any(|f| f.family.eq_ignore_ascii_case(name));
        if !installed("Nirmala UI") || !installed("Courier New") {
            eprintln!("Nirmala UI or Courier New is not installed: skipped");
            return;
        }
        let path = temp("text-installed-chain.pdf", &pdf_with(TWO_LINES, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        // A word of its own: a word with a letter of a joining script
        // (Devanagari) falls back whole.
        let text = p.text.replace("dog", "\u{915} dog");
        let patch = StylePatch { family: Some("Courier New".into()), ..Default::default() };
        s.set_paragraph(0, &p.id, Some(&text), Some(&patch)).unwrap();
        let out = path.with_file_name("text-installed-chain-saved.pdf");
        s.save(&out).unwrap();

        // Each run's /BaseFont, with its glyphs.
        let f = PdfFile::open(FileSource::open(&out).unwrap()).unwrap();
        let page = f.get(f.pages().unwrap()[0]).unwrap();
        let dict = |o: &Obj| f.resolve(o).unwrap().as_dict().cloned().unwrap();
        let res = dict(page.as_dict().unwrap().get(b"Resources").unwrap());
        let fonts = dict(res.get(b"Font").unwrap());
        let base_of = |key: &str| {
            let font = dict(fonts.get(key.as_bytes()).unwrap());
            font.name(b"BaseFont").map(|n| String::from_utf8_lossy(n).into_owned()).unwrap()
        };
        let runs = glyph_runs(&out);
        let mut seen = false;
        for (key, _, glyphs) in &runs {
            let base = base_of(key);
            for (t, ..) in glyphs.iter().filter(|g| !g.0.trim().is_empty()) {
                if t == "\u{915}" {
                    seen = true;
                    assert!(!base.contains("Courier"), "the letter comes from the next font: {base}");
                } else {
                    assert!(base.contains("Courier"), "{t:?} is in Courier New: {base}");
                }
            }
        }
        assert!(seen, "{runs:?}");
    }

    /// Recovery written by 1.0 (tag v1.0.0): one text edit, with only the
    /// fields that version wrote. PATH, SIZE and TIME are filled in.
    const RECOVERY_1_0: &str = r#"{
        "path": "PATH", "stamp": [SIZE, TIME], "written": 0,
        "entries": {}, "imported": [],
        "undo": [[1, {"Pages": {"from": 0, "to": 1}}]], "redo": [],
        "next_id": 0, "next_seq": 1, "saved_at": 0,
        "orders": [
            [{"key": 0, "src": {"Base": 0}, "turn": 0, "crop": null, "decor": [], "ocr": null, "items": null,
              "text": null, "objects": null, "links": null}],
            [{"key": 0, "src": {"Base": 0}, "turn": 0, "crop": null, "decor": [], "ocr": null, "items": null,
              "text": 0, "objects": null, "links": null}]
        ],
        "order_at": 1, "next_key": 1, "images": [], "foreign": [], "decors": [], "ocr": [], "item_lists": [],
        "text_lists": [[{
            "id": "0.3.0",
            "lines": [{"text": "Old words", "baseline": 700.0,
                       "glyphs": [[0,3,0],[0,3,1],[0,3,2],[0,3,3],[0,3,4],[0,3,5],[0,3,6],[0,3,7],[0,3,8]],
                       "forced": false, "bbox": [72.0, 697.0, 115.0, 708.0]}],
            "text": "New words",
            "style": {"x": 72.0, "indent": 0.0, "baseline": 700.0, "width": 43.36, "size": 10.0,
                      "spacing": 12.0, "align": "left", "color": [0.0, 0.0, 0.0], "family": "Arial",
                      "bold": false, "italic": false, "pdf_font": "Helvetica", "rtl": false, "own": [0, 3, 0]},
            "orig_style": null, "scan": null
        }]],
        "object_lists": [], "link_lists": [], "outlines": [], "outline_at": null, "next_item": 0,
        "field_values": [], "flattened": false, "props": [], "props_at": null
    }"#;

    #[test]
    fn recovery_from_1_0_still_loads() {
        let path = temp("text-recovery-1-0.pdf", &pdf_with(b"BT /F1 10 Tf 72 700 Td (Old words) Tj ET", HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert_eq!(p.id, "0.3.0", "the keys the JSON names");
        let (size, time) = super::super::stamp_of(&path).unwrap();
        let json = RECOVERY_1_0
            .replace("PATH", &path.display().to_string().replace('\\', "/"))
            .replace("SIZE", &size.to_string())
            .replace("TIME", &time.to_string());
        let r: super::super::Recovery = serde_json::from_str(&json).unwrap();
        s.restore(r).unwrap();
        assert!(s.paragraphs(0).unwrap().iter().any(|q| q.edited && q.text == "New words"));
        let out = path.with_file_name("text-recovery-1-0-saved.pdf");
        s.save(&out).unwrap();
        let text: String = glyphs_of(&out).iter().map(|g| g.0.as_str()).collect();
        assert!(text.contains("New") && text.contains("words") && !text.contains("Old"), "{text}");
    }

    #[test]
    fn a_stage3_recovery_without_spans_loads() {
        let path = temp("text-recovery-stage3.pdf", &pdf_with(b"BT /F1 10 Tf 72 700 Td (Old words) Tj ET", HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let (size, time) = super::super::stamp_of(&path).unwrap();
        // Stage 3 wrote the style the file had when a patch changed it.
        let orig = r#"{"x": 72.0, "indent": 0.0, "baseline": 700.0, "width": 43.36, "size": 10.0,
                      "spacing": 12.0, "align": "left", "color": [1.0, 0.0, 0.0], "family": "Arial",
                      "bold": false, "italic": false, "pdf_font": "Helvetica", "rtl": false, "own": [0, 3, 0]}"#;
        let json = RECOVERY_1_0
            .replace("PATH", &path.display().to_string().replace('\\', "/"))
            .replace("SIZE", &size.to_string())
            .replace("TIME", &time.to_string())
            .replace(r#""orig_style": null"#, &format!(r#""orig_style": {orig}"#));
        let r: super::super::Recovery = serde_json::from_str(&json).unwrap();
        let e = r.text_lists[0][0].clone();
        assert!(e.orig_style.is_some() && e.spans.is_empty());
        assert!(e.lines.iter().all(|l| l.looks.is_empty()));
        let spans = e.spans_or_style();
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].end, e.text.len());
        assert_eq!(spans[0].look, look_of_style(&e.style));
        s.restore(r).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|q| q.edited).unwrap();
        assert_eq!(p.text, "New words");
        assert_eq!(p.spans.len(), 1);
        assert_eq!((p.spans[0].start, p.spans[0].end), (0, 9));
        assert!(!p.mixed);
    }

    #[test]
    fn a_paragraph_gets_a_new_look() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog.) Tj ET             BT /F1 14 Tf 72 640 Td (Heading below) Tj ET";
        let path = temp("text-style.pdf", &pdf_with(src, HELV));
        let before = glyphs_of(&path);
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with("The quick")).unwrap();
        // Nothing changes: no undo step.
        s.set_paragraph(0, &p.id, None, Some(&StylePatch::default())).unwrap();
        assert!(!s.status().can_undo);
        let patch =
            StylePatch { size: Some(12.0), color: Some([1.0, 0.0, 0.0]), bold: Some(true), ..Default::default() };
        s.set_paragraph(0, &p.id, None, Some(&patch)).unwrap();
        let q = s.paragraphs(0).unwrap().into_iter().find(|q| q.id == p.id).unwrap();
        assert!(q.edited && q.style.bold && q.style.size == 12.0);
        assert!((q.style.spacing - 14.4).abs() < 1e-3, "spacing scales with the size");
        assert!((q.style.baseline - 698.5).abs() < 1e-3, "the top stays: {}", q.style.baseline);
        assert_eq!(q.text, p.text);
        let out = path.with_file_name("text-style-saved.pdf");
        s.save(&out).unwrap();
        let after = glyphs_of(&out);
        let text: String = after.iter().map(|g| g.0.as_str()).collect();
        assert!(text.contains("quick") && text.contains("lazy"), "{text}");
        // Every line of the paragraph is set again (none of its old glyphs
        // left at 700 or 688); the heading is where it was.
        assert!(!after.iter().any(|g| g.2 == 700.0 || g.2 == 688.0), "{after:?}");
        let heading = |gs: &[(String, f32, f32)]| gs.iter().filter(|g| g.2 == 640.0).cloned().collect::<Vec<_>>();
        assert_eq!(heading(&before), heading(&after));
        // Text and look together, then undo goes back one step (the saved
        // file is the base now, so its paragraphs are read again).
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with("The quick")).unwrap();
        assert!(p.style.bold && !p.style.italic && (p.style.size - 12.0).abs() < 0.01, "{:?}", p.style);
        let italic = StylePatch { italic: Some(true), ..Default::default() };
        s.set_paragraph(0, &p.id, Some("The quick dog."), Some(&italic)).unwrap();
        let q = s.paragraphs(0).unwrap().into_iter().find(|q| q.id == p.id).unwrap();
        assert!(q.style.italic && q.style.bold && q.text == "The quick dog.");
        s.undo().unwrap();
        let q = s.paragraphs(0).unwrap().into_iter().find(|q| q.id == p.id).unwrap();
        assert!(!q.edited && q.text == p.text);
    }

    #[test]
    fn a_moved_paragraph_keeps_its_lines_and_the_rest_stays() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog.) Tj ET             BT /F1 14 Tf 72 640 Td (Heading below) Tj ET";
        let path = temp("text-move.pdf", &pdf_with(src, HELV));
        let before = glyphs_of(&path);
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with("The quick")).unwrap();
        let shift = StylePatch { shift: Some([30.0, 50.0]), ..Default::default() };
        s.set_paragraph(0, &p.id, None, Some(&shift)).unwrap();
        let q = s.paragraphs(0).unwrap().into_iter().find(|q| q.id == p.id).unwrap();
        assert!(q.edited && q.text == p.text);
        assert!((q.style.x - 102.0).abs() < 1e-3 && (q.style.baseline - 750.0).abs() < 1e-3, "{:?}", q.style);
        assert!((q.bbox[0] - p.bbox[0] - 30.0).abs() < 1e-3 && (q.bbox[3] - p.bbox[3] - 50.0).abs() < 1e-3);
        let out = path.with_file_name("text-move-saved.pdf");
        s.save(&out).unwrap();
        let after = glyphs_of(&out);
        // Both lines, moved by (30, 50), with the file's line break and spacing.
        let line = |gs: &[(String, f32, f32)], y: f32| -> String {
            gs.iter().filter(|g| (g.2 - y).abs() < 0.01).map(|g| g.0.as_str()).collect()
        };
        assert_eq!(line(&after, 750.0), line(&before, 700.0));
        assert_eq!(line(&after, 738.0), line(&before, 688.0));
        assert!(line(&after, 700.0).is_empty() && line(&after, 688.0).is_empty(), "{after:?}");
        let first = after.iter().find(|g| (g.2 - 750.0).abs() < 0.01).unwrap();
        assert!((first.1 - 102.0).abs() < 0.01, "{first:?}");
        // The heading is untouched.
        let heading = |gs: &[(String, f32, f32)]| gs.iter().filter(|g| g.2 == 640.0).cloned().collect::<Vec<_>>();
        assert_eq!(heading(&before), heading(&after));
    }

    #[test]
    fn a_deleted_paragraph_leaves_the_rest_and_undo_brings_it_back() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog.) Tj ET             BT /F1 14 Tf 72 640 Td (Heading below) Tj ET";
        let path = temp("text-delete.pdf", &pdf_with(src, HELV));
        let before = glyphs_of(&path);
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with("The quick")).unwrap();
        s.set_paragraph_text(0, &p.id, "").unwrap();
        let q = s.paragraphs(0).unwrap().into_iter().find(|q| q.id == p.id).unwrap();
        assert!(q.edited && q.text.is_empty());
        let out = path.with_file_name("text-delete-saved.pdf");
        std::fs::copy(&path, &out).unwrap();
        let mut c = crate::Session::open(&path).unwrap();
        c.set_paragraph_text(0, &p.id, "").unwrap();
        c.save(&out).unwrap();
        let after = glyphs_of(&out);
        assert!(after.iter().all(|g| g.2 == 640.0 || g.0.trim().is_empty()), "only the heading: {after:?}");
        let heading = |gs: &[(String, f32, f32)]| gs.iter().filter(|g| g.2 == 640.0).cloned().collect::<Vec<_>>();
        assert_eq!(heading(&before), heading(&after));
        // One undo step brings it back.
        s.undo().unwrap();
        assert!(s.paragraphs(0).unwrap().iter().all(|q| !q.edited));
        assert!(!s.status().can_undo);
    }

    #[test]
    fn a_paragraph_centred_by_its_box_sits_in_the_middle() {
        let src = b"BT /F1 18 Tf 72 700 Td (A title) Tj ET BT /F1 10 Tf 72 640 Td (Body text) Tj ET";
        let path = temp("text-centre.pdf", &pdf_with(src, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text == "A title").unwrap();
        let center = StylePatch { align: Some("center".into()), ..Default::default() };
        let b = s.paragraph_box(0, &p.id, None, Some(&center)).unwrap();
        assert!(b[2] > b[0] && b[3] > b[1], "{b:?}");
        // The page is 612 wide: its middle is 306.
        let dx = 306.0 - (b[0] + b[2]) / 2.0;
        let patch = StylePatch { shift: Some([dx, 0.0]), ..center };
        s.set_paragraph(0, &p.id, None, Some(&patch)).unwrap();
        let c = s.paragraph_box(0, &p.id, None, None).unwrap();
        assert!(((c[0] + c[2]) / 2.0 - 306.0).abs() < 0.1, "{c:?}");
        assert!((c[1] - b[1]).abs() < 0.01, "the same height: {c:?} {b:?}");
        // A box asked for new text is that text's.
        let longer = s.paragraph_box(0, &p.id, Some("A much longer title"), None).unwrap();
        assert!(longer[2] - longer[0] > c[2] - c[0]);
    }

    #[test]
    fn a_move_and_back_is_no_change_and_undo_restores() {
        let src = b"BT /F1 10 Tf 72 700 Td (A title) Tj ET";
        let path = temp("text-move-back.pdf", &pdf_with(src, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let by = |d: [f32; 2]| StylePatch { shift: Some(d), ..Default::default() };
        s.set_paragraph(0, &p.id, None, Some(&by([10.0, -5.0]))).unwrap();
        s.set_paragraph(0, &p.id, None, Some(&by([-10.0, 5.0]))).unwrap();
        let q = s.paragraphs(0).unwrap().remove(0);
        assert_eq!(q.style, p.style, "moved back: the file's place");
        s.undo().unwrap();
        s.undo().unwrap();
        assert!(!s.paragraphs(0).unwrap()[0].edited);
        // A move with new text keeps the text and the move.
        s.set_paragraph(0, &p.id, Some("A new title"), Some(&by([0.0, -20.0]))).unwrap();
        let q = s.paragraphs(0).unwrap().remove(0);
        assert!(q.text == "A new title" && (q.style.baseline - 680.0).abs() < 1e-3);
    }

    /// The baselines the page's text sits on, top first.
    fn baselines_of(path: &std::path::Path) -> Vec<f32> {
        let mut ys: Vec<f32> = glyphs_of(path).iter().filter(|g| !g.0.trim().is_empty()).map(|g| g.2).collect();
        ys.sort_by(|a, b| b.total_cmp(a));
        ys.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        ys
    }

    #[test]
    fn a_title_grows_into_the_room_beside_it() {
        // A slide: a short title over a long line. The title gets longer;
        // there is room beside it, so it stays one line.
        let src = b"BT /F1 30 Tf 72 700 Td (What is Agent?) Tj ET \
            BT /F1 16 Tf 72 640 Td (An agent is anything that can be viewed as an entity that perceives) Tj ET";
        let path = temp("text-title.pdf", &pdf_with(src, HELV));
        for (name, text) in [("own", "What is an Agent?"), ("installed", "What is an Agent \u{2192}")] {
            let mut s = crate::Session::open(&path).unwrap();
            let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with("What")).unwrap();
            s.set_paragraph_text(0, &p.id, text).unwrap();
            let out = path.with_file_name(format!("text-title-{name}.pdf"));
            s.save(&out).unwrap();
            assert_eq!(baselines_of(&out), vec![700.0, 640.0], "{name}: the title stays on one line");
        }
    }

    #[test]
    fn a_label_grows_only_to_its_wall() {
        // A form row: "Name:" in the first of two boxes side by side, other
        // text in the second. The label grows up to the boxes' shared side,
        // and wraps below rather than running over it.
        let src = b"70 690 180 20 re S 250 690 180 20 re S \
            BT /F1 10 Tf 72 695 Td (Name:) Tj ET BT /F1 10 Tf 300 695 Td (Other text) Tj ET";
        let path = temp("text-label.pdf", &pdf_with(src, HELV));
        let other = |gs: &[(String, f32, f32)]| gs.iter().filter(|g| g.1 >= 300.0).cloned().collect::<Vec<_>>();
        let before = other(&glyphs_of(&path));
        // The label's glyphs left of the other text: each one's text and
        // where its advance ends (origin plus advance).
        let label = |path: &std::path::Path| -> Vec<(String, f32)> {
            let f = PdfFile::open(FileSource::open(path).unwrap()).unwrap();
            let c = page_content(&f, 0).unwrap();
            c.runs()
                .flat_map(|r| r.glyphs.iter())
                .filter(|g| g.x < 300.0 && !g.text.trim().is_empty())
                .map(|g| (g.text.clone(), g.x + g.adv))
                .collect()
        };
        let long = "Name and surname of the applicant";
        for (name, text) in [("own", long.to_string()), ("installed", format!("{long} \u{2192}"))] {
            let mut s = crate::Session::open(&path).unwrap();
            let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with("Name:")).unwrap();
            s.set_paragraph_text(0, &p.id, &text).unwrap();
            let out = path.with_file_name(format!("text-label-{name}.pdf"));
            s.save(&out).unwrap();
            let block = label(&out);
            assert!(!block.is_empty(), "{name}: the label is drawn");
            assert!(block.iter().all(|g| g.1 < 250.0), "{name}: the label stays inside its box: {block:?}");
            assert_eq!(other(&glyphs_of(&out)), before, "{name}: the other text is unchanged");
        }
        // A label that nearly fills its box, set again in a wider face: the
        // box would widen to keep it on one line, but not past the wall.
        // Verdana is that wider face; without it this case checks nothing,
        // so it is left out.
        if edits_text::system::pick(crate::session::items::system_fonts(), "Verdana", false, false).is_none() {
            eprintln!("Verdana is not installed: the wider-face case is skipped");
            return;
        }
        let src = b"70 690 180 20 re S 250 690 180 20 re S \
            BT /F1 10 Tf 72 695 Td (Name and surname of the applicant:) Tj ET \
            BT /F1 10 Tf 300 695 Td (Other text) Tj ET";
        let path = temp("text-label-wide.pdf", &pdf_with(src, HELV));
        let before = other(&glyphs_of(&path));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with("Name")).unwrap();
        let patch = StylePatch { family: Some("Verdana".into()), ..Default::default() };
        s.set_paragraph(0, &p.id, None, Some(&patch)).unwrap();
        let out = path.with_file_name("text-label-wide-saved.pdf");
        s.save(&out).unwrap();
        let block = label(&out);
        assert!(!block.is_empty(), "wider face: the label is drawn");
        assert!(block.iter().all(|g| g.1 < 250.0), "wider face: the label stays inside its box: {block:?}");
        assert_eq!(other(&glyphs_of(&out)), before, "wider face: the other text is unchanged");
    }

    #[test]
    fn a_word_set_in_a_wider_font_is_not_broken() {
        // One word, the widest text on its page: set again in a bold
        // installed face (wider than the file's), it must not lose its
        // last letter to a line of its own.
        let src = b"BT /F1 16 Tf 72 700 Td (Environment) Tj ET";
        let path = temp("text-word.pdf", &pdf_with(src, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let patch = StylePatch { bold: Some(true), ..Default::default() };
        s.set_paragraph(0, &p.id, None, Some(&patch)).unwrap();
        let out = path.with_file_name("text-word-saved.pdf");
        s.save(&out).unwrap();
        assert_eq!(baselines_of(&out), vec![700.0], "one line");
    }

    #[test]
    fn a_change_inside_one_line_keeps_the_lines() {
        let edit = |lines: &[&str], text: &str| {
            let lines: Vec<OrigLine> = lines
                .iter()
                .map(|t| OrigLine {
                    text: t.to_string(),
                    baseline: 0.0,
                    glyphs: vec![],
                    forced: false,
                    bbox: [0.0; 4],
                    looks: vec![],
                    char_looks: vec![],
                })
                .collect();
            let style = ParaStyle {
                x: 0.0,
                indent: 0.0,
                baseline: 0.0,
                width: 100.0,
                size: 10.0,
                spacing: 12.0,
                align: "left".into(),
                color: [0.0; 3],
                family: String::new(),
                bold: false,
                italic: false,
                pdf_font: String::new(),
                rtl: false,
                own: None,
            };
            local_lines(&TextEdit {
                id: String::new(),
                lines,
                text: text.into(),
                style,
                orig_style: None,
                scan: None,
                spans: vec![],
                rtl_own: true,
                hole: false,
                force: false,
            })
        };
        let lines = ["The quick brown fox", "jumps over the", "lazy dog."];
        assert_eq!(
            edit(&lines, "The quick brown fox jumps under the lazy dog."),
            Some(vec!["The quick brown fox".into(), "jumps under the".into(), "lazy dog.".into()])
        );
        assert_eq!(
            edit(&lines, "The quick brown fox jumps over the lazy cat."),
            Some(vec!["The quick brown fox".into(), "jumps over the".into(), "lazy cat.".into()])
        );
        assert_eq!(edit(&lines, "The quick brown wolf jumps over a lazy dog."), None, "two lines change");
        // A word broken with a hyphen keeps its break.
        let lines = ["simplifying no-", "tations here"];
        assert_eq!(
            edit(&lines, "simplifying notations there"),
            Some(vec!["simplifying no-".into(), "tations there".into()])
        );
    }

    #[test]
    fn hyphenated_breaks_join() {
        let join = |l: &[&str]| join_lines(l.iter().map(|t| (*t, false)));
        assert_eq!(join(&["simplifying no-", "tations. The"]), "simplifying notations. The");
        assert_eq!(join(&["the end-", "To-do list"]), "the end- To-do list", "a capital follows: kept");
        assert_eq!(join(&["costs fell -", "slightly"]), "costs fell - slightly", "a dash, not a break");
        assert_eq!(join(&["one", "", "two"]), "one two");
        assert_eq!(join_lines([("the invoice.", true), ("The new", false)].into_iter()), "the invoice.\nThe new");
    }

    #[test]
    fn fonts_by_family() {
        if !cfg!(windows) {
            return;
        }
        assert_eq!(family_for("TimesNewRomanPS-BoldMT"), ("Times New Roman".to_string(), true));
        assert_eq!(family_for("Calibri-Bold"), ("Calibri".to_string(), true));
        assert_eq!(family_for("ArialMT"), ("Arial".to_string(), true));
        assert_eq!(family_for("Helvetica"), ("Arial".to_string(), true));
        assert_eq!(family_for("CMR10"), ("Times New Roman".to_string(), false));
        assert_eq!(family_for("CMTT10"), ("Courier New".to_string(), false));
        // Arabic: the same family when installed, else one of the style.
        // Simplified Arabic comes with Office, which build machines lack.
        if super::super::items::system_fonts().iter().any(|f| f.family == "Simplified Arabic") {
            assert_eq!(arabic_family("SimplifiedArabic-Bold", true, false, "", 12.0, 0.0).0, "Simplified Arabic");
        }
        assert_eq!(arabic_family("ArabicTransparent", false, false, "", 12.0, 0.0), ("Arial".to_string(), true));
        let naskh = arabic_family("NotoNaskhArabic-Bold", true, false, "سلام عليكم", 12.0, 50.0);
        assert!(!naskh.1 && ARABIC_CLASSES[3].1.contains(&naskh.0.as_str()), "{naskh:?}");
        let kufi = arabic_family("NotoKufiArabic", false, false, "سلام عليكم", 12.0, 50.0);
        assert!(["Segoe UI", "Tahoma", "Arial"].contains(&kufi.0.as_str()), "{kufi:?}");
    }

    #[test]
    fn faces_edits_embedded_read_back_under_their_family() {
        if !cfg!(windows) {
            return;
        }
        // Names as edits_text embeds installed faces, with a subset tag.
        assert_eq!(family_for("QWERTY+TimesNewRoman-Bold"), ("Times New Roman".to_string(), true));
        assert_eq!(family_for("QWERTY+SegoeUI-BoldItalic"), ("Segoe UI".to_string(), true));
        let tnr = arabic_family("QWERTY+TimesNewRoman-Bold", true, false, "سلام عليكم", 12.0, 50.0);
        assert_eq!(tnr, ("Times New Roman".to_string(), true));
        // A tagged name from another producer reads the same way.
        let arial = arabic_family("ABCDEF+Arial-BoldMT", true, false, "سلام عليكم", 12.0, 50.0);
        assert_eq!(arial, ("Arial".to_string(), true));
    }

    #[test]
    fn a_font_named_for_an_installed_face_without_arabic_is_that_face() {
        if !cfg!(windows) {
            return;
        }
        // In a right-to-left paragraph a symbol font reads as itself, not
        // as the Arabic face whose width is nearest the paragraph's.
        assert_eq!(family_without_arabic("IVSLED+SegoeUISymbol"), Some("Segoe UI Symbol".to_string()));
        assert_eq!(family_without_arabic("FAAAAA+SegoeUISymbol"), Some("Segoe UI Symbol".to_string()));
        // Faces with Arabic letters are left to arabic_family.
        assert_eq!(family_without_arabic("ABCDEF+Arial-BoldMT"), None);
        assert_eq!(family_without_arabic("NotoNaskhArabic-Bold"), None);
    }

    /// A session on a page drawn by `src` in Helvetica.
    fn session_of(name: &str, src: &[u8]) -> crate::Session {
        crate::Session::open(&temp(name, &pdf_with(src, HELV))).unwrap()
    }

    fn texts(s: &crate::Session) -> Vec<String> {
        s.paragraphs(0).unwrap().into_iter().map(|p| p.text).collect()
    }

    const THREE: &[u8] = b"BT /F1 10 Tf 12 TL 72 700 Td (line one of the paragraph) Tj T* (line two of the paragraph) Tj T* (line three of the paragraph) Tj ET";

    const FOUR: &[u8] = b"BT /F1 10 Tf 12 TL 72 700 Td (line one of the paragraph) Tj T* (line two of the paragraph) Tj T* (line three of the paragraph) Tj T* (line four of the paragraph) Tj ET";

    #[test]
    fn a_split_makes_two_paragraphs_and_undo_restores_one() {
        let mut s = session_of("split.pdf", FOUR);
        let p = s.paragraphs(0).unwrap();
        assert_eq!(p.len(), 1);
        s.split_paragraph(0, &p[0].lines[2].key).unwrap();
        let t = texts(&s);
        assert_eq!(t.len(), 2, "{t:?}");
        assert!(t[0].starts_with("line one") && t[1].starts_with("line three"), "{t:?}");
        // The page is named, so the interface reads its paragraphs again.
        assert_eq!(s.undo().unwrap(), vec![0]);
        assert_eq!(texts(&s).len(), 1);
        assert_eq!(s.redo().unwrap(), vec![0]);
        assert_eq!(texts(&s).len(), 2);
    }

    #[test]
    fn a_join_makes_one_and_survives_recovery() {
        let src = b"BT /F1 14 Tf 72 700 Td (Heading above) Tj ET BT /F1 10 Tf 12 TL 72 682 Td (A body line under the heading) Tj T* (and its second line here) Tj ET";
        let path = temp("join.pdf", &pdf_with(src, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap();
        assert_eq!(p.len(), 2);
        s.join_paragraphs(0, &p[0].id, &p[1].id).unwrap();
        assert_eq!(texts(&s).len(), 1);
        let r = s.recovery().unwrap();
        let mut again = crate::Session::open(&path).unwrap();
        again.restore(r).unwrap();
        assert_eq!(texts(&again).len(), 1);
    }

    #[test]
    fn split_refused_on_an_edited_paragraph() {
        let mut s = session_of("split-edited.pdf", FOUR);
        let p = s.paragraphs(0).unwrap();
        s.set_paragraph_text(0, &p[0].id, "new words").unwrap();
        let e = s.split_paragraph(0, &p[0].lines[2].key).unwrap_err();
        assert_eq!(e.to_string(), "Save or undo the edit to this paragraph first");
        assert_eq!(texts(&s).len(), 1);
    }

    #[test]
    fn a_paragraph_split_from_an_older_edit_is_not_edited_twice() {
        // A 1.0 edit held its whole block; the newer grouping reads the block
        // as two paragraphs (a split the reader could not make on an edited one).
        let mut s = session_of("held.pdf", FOUR);
        let p = s.paragraphs(0).unwrap();
        s.set_paragraph_text(0, &p[0].id, "new words").unwrap();
        let k = parse_key(&p[0].lines[2].key).unwrap();
        s.push_group(0, GroupOverride::Split { line: k }).unwrap();
        let p = s.paragraphs(0).unwrap();
        assert_eq!(p.len(), 2);
        let (a, b) = if p[0].edited { (&p[0], &p[1]) } else { (&p[1], &p[0]) };
        assert_eq!(a.text, "new words");
        assert!(!b.edited);
        assert_eq!(b.refused.as_deref(), Some(HELD));
        let e = s.set_paragraph_text(0, &b.id, "drawn over the other").unwrap_err();
        assert_eq!(e.to_string(), HELD_MSG);
        assert!(s.open_live(0, &b.id).is_err());
        assert!(s.join_paragraphs(0, &a.id, &b.id).is_err());
        // The edit itself is still edited.
        s.set_paragraph_text(0, &a.id, "newer words").unwrap();
        assert_eq!(s.paragraphs(0).unwrap().iter().filter(|p| p.edited).count(), 1);
    }

    #[test]
    fn join_refused_across_columns() {
        let src =
            b"BT /F1 10 Tf 12 TL 72 700 Td (left one of the column text) Tj T* (left two of the column text) Tj ET \
            BT /F1 10 Tf 12 TL 300 700 Td (right one of the column text) Tj T* (right two of the column text) Tj ET";
        let mut s = session_of("join-columns.pdf", src);
        let p = s.paragraphs(0).unwrap();
        assert_eq!(p.len(), 2);
        let (l, r) = if p[0].text.starts_with("left") { (&p[0], &p[1]) } else { (&p[1], &p[0]) };
        let e = s.join_paragraphs(0, &l.id, &r.id).unwrap_err();
        assert_eq!(e.to_string(), "These lines cannot be one paragraph");
    }

    #[test]
    fn paragraphs_on_a_form_read_its_fields() {
        // Two stacked options, each after its check box: the boxes are the
        // form's widgets (added as an update), not drawn.
        let src = b"BT /F1 10 Tf 84 700 Td (Corporation for profit) Tj ET BT /F1 10 Tf 84 688 Td (Personal service corporation) Tj ET";
        let mut pdf = pdf_with(src, HELV);
        let prev = String::from_utf8_lossy(&pdf).rfind("startxref").map(|k| {
            let s = String::from_utf8_lossy(&pdf[k + 10..]).into_owned();
            s.split_whitespace().next().unwrap().parse::<usize>().unwrap()
        });
        let objs = [
            (1, "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R 7 0 R] >> >>".to_string()),
            (6, "<< /Type /Annot /Subtype /Widget /T (a) /FT /Btn /Rect [72 699 80 707] /P 3 0 R >>".to_string()),
            (7, "<< /Type /Annot /Subtype /Widget /T (b) /FT /Btn /Rect [72 687 80 695] /P 3 0 R >>".to_string()),
        ];
        let mut offs = Vec::new();
        for (n, o) in &objs {
            offs.push((n, pdf.len()));
            pdf.extend_from_slice(format!("{n} 0 obj\n{o}\nendobj\n").as_bytes());
        }
        let x = pdf.len();
        let mut xref = String::from("xref\n1 1\n");
        xref += &format!("{:010} 00000 n \n6 2\n", offs[0].1);
        for (_, o) in &offs[1..] {
            xref += &format!("{o:010} 00000 n \n");
        }
        xref += &format!("trailer\n<< /Size 8 /Root 1 0 R /Prev {} >>\nstartxref\n{x}\n%%EOF\n", prev.unwrap());
        pdf.extend_from_slice(xref.as_bytes());
        let s = crate::Session::open(&temp("form-options.pdf", &pdf)).unwrap();
        assert_eq!(texts(&s), ["Corporation for profit", "Personal service corporation"]);
        // Without the fields the two lines are one paragraph.
        let plain = session_of("form-options-plain.pdf", src);
        assert_eq!(texts(&plain).len(), 1);
    }

    #[test]
    fn overrides_for_missing_lines_are_ignored() {
        let f = PdfFile::open(FileSource::open(&temp("missing.pdf", &pdf_with(FOUR, HELV))).unwrap()).unwrap();
        let c = page_content(&f, 0).unwrap();
        let mut lay = crate::content::layout::layout(&c);
        let before = lay.paragraphs.iter().map(|p| p.lines.clone()).collect::<Vec<_>>();
        crate::textedit::group::apply(
            &c,
            &mut lay,
            &[crate::textedit::group::GroupOverride::Split { line: [9, 9, 9] }],
        );
        assert_eq!(lay.paragraphs.iter().map(|p| p.lines.clone()).collect::<Vec<_>>(), before);
    }

    #[test]
    fn paragraphs_list_their_lines() {
        let s = session_of("lines.pdf", THREE);
        let p = &s.paragraphs(0).unwrap()[0];
        assert_eq!(p.lines.len(), 3);
        assert_eq!(p.lines[0].key, p.id);
        for l in &p.lines {
            assert!(l.bbox[0] >= p.bbox[0] - 0.01 && l.bbox[2] <= p.bbox[2] + 0.01, "{:?} in {:?}", l.bbox, p.bbox);
            assert!(l.bbox[1] >= p.bbox[1] - 0.01 && l.bbox[3] <= p.bbox[3] + 0.01, "{:?} in {:?}", l.bbox, p.bbox);
        }
    }

    #[test]
    fn a_second_edit_after_saving_keeps_the_first_ones_fonts() {
        // Two paragraphs set again in installed faces (Arabic text in a
        // Helvetica page), edited in two sessions with a save between.
        let src = b"BT /F1 12 Tf 72 700 Td (First paragraph here.) Tj ET BT /F1 12 Tf 72 600 Td (Second paragraph here.) Tj ET";
        let path = temp("text-two-saves.pdf", &pdf_with(src, HELV));
        let one = "\u{0645}\u{0631}\u{062d}\u{0628}\u{0627} \u{0628}\u{0643}\u{0645}";
        let two = "\u{0634}\u{0643}\u{0631}\u{0627} \u{062c}\u{0632}\u{064a}\u{0644}\u{0627} \u{0644}\u{0643}";
        let find =
            |s: &crate::Session, start: &str| s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with(start));

        let mut s = crate::Session::open(&path).unwrap();
        let p = find(&s, "First").unwrap();
        s.set_paragraph_text(0, &p.id, one).unwrap();
        let mid = path.with_file_name("text-two-saves-1.pdf");
        s.save(&mid).unwrap();
        let first_runs = fonts_of(&mid);
        assert!(first_runs.iter().any(|(k, _)| k.starts_with(FONT_RES)), "{first_runs:?}");
        let first_glyphs: Vec<_> = glyphs_of(&mid).into_iter().filter(|g| g.2 > 650.0).collect();

        let mut s = crate::Session::open(&mid).unwrap();
        let p = find(&s, "Second").unwrap();
        s.set_paragraph_text(0, &p.id, two).unwrap();
        let out = path.with_file_name("text-two-saves-2.pdf");
        s.save(&out).unwrap();

        // The first paragraph reads and sits as it did after the first save.
        let after: Vec<_> = glyphs_of(&out).into_iter().filter(|g| g.2 > 650.0).collect();
        assert_eq!(first_glyphs, after, "the first edit's glyphs keep their font");
        let s = crate::Session::open(&out).unwrap();
        let texts: Vec<String> = s.paragraphs(0).unwrap().into_iter().map(|p| p.text).collect();
        assert!(texts.iter().any(|t| t == one), "{texts:?}");
        assert!(texts.iter().any(|t| t == two), "{texts:?}");
        // Each edit's fonts have names of their own.
        let f = PdfFile::open(FileSource::open(&out).unwrap()).unwrap();
        let c = page_content(&f, 0).unwrap();
        let keys: BTreeSet<Vec<u8>> = c.runs().map(|r| r.font_key.clone()).collect();
        assert!(keys.len() >= 2, "two edits, two names at least: {keys:?}");
    }

    #[test]
    fn a_whole_block_size_patch_scales_spans_and_rise() {
        let l = look_of_style(&ParaStyle {
            x: 72.0,
            indent: 0.0,
            baseline: 700.0,
            width: 400.0,
            size: 12.0,
            spacing: 14.0,
            align: "left".into(),
            color: [0.0; 3],
            family: "Arial".into(),
            bold: false,
            italic: false,
            pdf_font: "F1".into(),
            rtl: false,
            own: None,
        });
        let style = ParaStyle {
            x: 72.0,
            indent: 0.0,
            baseline: 700.0,
            width: 400.0,
            size: 12.0,
            spacing: 14.0,
            align: "left".into(),
            color: [0.0; 3],
            family: "Arial".into(),
            bold: false,
            italic: false,
            pdf_font: "F1".into(),
            rtl: false,
            own: None,
        };
        let sup = RunLook { size: 7.8, rise: 4.2, ..l.clone() };
        let e = TextEdit {
            id: "p".into(),
            lines: Vec::new(),
            text: "hello".into(),
            style,
            orig_style: None,
            scan: None,
            spans: vec![Span { end: 3, look: l }, Span { end: 5, look: sup }],
            rtl_own: true,
            hole: false,
            force: false,
        };
        let out = e.with(None, Some(&StylePatch { size: Some(18.0), ..Default::default() }));
        assert_eq!((out.spans[1].look.size, out.spans[1].look.rise), (11.7, 6.3));
        assert_eq!(out.spans[0].look.size, 18.0);
        assert_eq!(out.style.size, 18.0);
        // Mixed sizes on the baseline: a size for all the text sets them
        // all; the superscript keeps its share of the new size.
        let big = RunLook { size: 18.0, bold: true, ..e.spans[0].look.clone() };
        let mixed = TextEdit {
            text: "hello big".into(),
            spans: vec![e.spans[0].clone(), e.spans[1].clone(), Span { end: 9, look: big }],
            ..e.clone()
        };
        let ten = mixed.with(None, Some(&StylePatch { size: Some(10.0), ..Default::default() }));
        let sizes: Vec<(f32, f32)> = ten.spans.iter().map(|s| (s.look.size, s.look.rise)).collect();
        assert_eq!(sizes, [(10.0, 0.0), (6.5, 3.5), (10.0, 0.0)]);
        // The block's own size on mixed text is not a no-op.
        let same = mixed.with(None, Some(&StylePatch { size: Some(12.0), ..Default::default() }));
        assert_eq!(same.spans[2].look.size, 12.0);
        // Old data stays old data; typing follows the spans.
        let typed = e.with(Some("helXlo"), None);
        assert!(spans::check(&typed.text, &typed.spans));
        let old = TextEdit { spans: Vec::new(), ..e.clone() };
        assert!(old.with(Some("hi"), None).spans.is_empty());
        let f = old.formatted(&SpanFormat {
            start: 1,
            end: 3,
            patch: StylePatch { bold: Some(true), ..Default::default() },
        });
        assert_eq!(f.spans.len(), 3);
        assert_eq!(f.style, old.style);
    }

    /// Puts edit `e` on the first page's text list, as a commit would.
    fn put_edit(s: &mut crate::Session, e: TextEdit) {
        s.text_lists.push(Arc::new(vec![e]));
        let mut order = s.order().to_vec();
        order[0].text = Some(s.text_lists.len() as u32 - 1);
        s.set_order(order).unwrap();
    }

    /// Edit `e`'s changed lines as the page writer writes them: the own
    /// font's operators and the installed blocks' (fonts named as `F`).
    fn written(s: &crate::Session, e: &TextEdit) -> (String, String) {
        let c = page_content(&s.base, 0).unwrap();
        let owns = s.owns_of(&mut OwnFonts::new(&c), e);
        let set = s.set_block(&c, e, &owns, &mut || [true; 2]);
        let changed: Vec<usize> = (0..set.kept.len()).filter(|&k| !set.kept[k]).collect();
        let (ops, blocks) = block_ops(&set, &changed, &|_| false);
        let refs = block_refs(&blocks);
        let (text, _) = edits_text::pdf_text_fonts(&[refs.as_slice()], "F");
        (ops, text.concat())
    }

    #[test]
    fn a_stage3_edit_without_spans_draws_as_before() {
        let path = temp("text-stage3-draw.pdf", &pdf_with(TWO_LINES, HELV));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let text = p.text.replace("lazy dog.", "lazy cat \u{2192}.");
        let (edits, at, _) = s.edit_of(0, &p.id, Some(&text), None).unwrap();
        let old = TextEdit { spans: Vec::new(), ..edits[at].clone() };
        let one = TextEdit { spans: vec![Span { end: text.len(), look: look_of_style(&old.style) }], ..old.clone() };
        let (own_old, blocks_old) = written(&s, &old);
        assert_eq!((own_old.clone(), blocks_old.clone()), written(&s, &one));
        // As stage 3 wrote it, but for the arrow: a fallback symbol keeps
        // its size now (no x-height to match), so the "." after it moves.
        assert_eq!(
            own_old,
            "BT\n/F1 10 Tf\n0 0 0 rg\n1 0 0 1 72.000 688.000 Tm [<74686520>] TJ\n1 0 0 1 88.680 688.000 Tm [<6C617A7920>] TJ\n\
             1 0 0 1 109.240 688.000 Tm [<63617420>] TJ\n1 0 0 1 135.360 688.000 Tm [<2E>] TJ\nET\n"
        );
        assert!(blocks_old.starts_with("BT\n0 0 0 rg\n"), "{blocks_old}");
        for (name, e) in [("old", old), ("one", one)] {
            let mut s = crate::Session::open(&path).unwrap();
            put_edit(&mut s, e);
            let out = path.with_file_name(format!("text-stage3-draw-{name}.pdf"));
            s.save(&out).unwrap();
            let q = read_back(&out).remove(0);
            assert_eq!(q.text, text, "{name}");
            for (t, l) in span_texts(&q).iter().filter(|(t, _)| !t.contains('\u{2192}')) {
                assert!(
                    l.pdf_font == p.style.pdf_font && l.size == p.style.size && !l.bold && !l.italic,
                    "{name}: {t:?} {l:?}"
                );
            }
        }
    }

    #[test]
    fn forced_unchanged_text_sets_every_line() {
        let src =
            b"BT /F1 10 Tf 12 TL 72 700 Td (A ) Tj /F2 10 Tf (bold) Tj /F1 10 Tf ( word on the first line) Tj T* \
            (and a square m) Tj /F1 7 Tf 4 Ts (2) Tj 0 Ts /F1 10 Tf ( on the second.) Tj ET";
        let path = temp("text-forced.pdf", &crate::content::tests::pdf_with_fonts(src, &[HELV, HELV_BOLD]));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert_eq!(p.lines.len(), 2, "{:?}", p.text);
        let (e, set) = s.block_for(0, &p.id, &p.text, None, |e| e.force = true);
        assert_eq!(set.kept, vec![false, false]);
        put_edit(&mut s, e);
        let out = path.with_file_name("text-forced-saved.pdf");
        s.save(&out).unwrap();
        // Every old glyph left: the lines were written again.
        let q = read_back(&out).remove(0);
        assert_eq!(q.text, p.text);
        let strip = |v: Vec<(String, RunLook)>| -> Vec<(String, RunLook)> {
            v.into_iter()
                .map(|(t, l)| (t, RunLook { own: None, file: None, rise: (l.rise * 2.0).round() / 2.0, ..l }))
                .collect()
        };
        assert_eq!(strip(span_texts(&q)), strip(span_texts(&p)));
    }

    #[test]
    fn set_paragraph_forced_writes_every_line_again() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (A ) Tj /F2 10 Tf (bold) Tj /F1 10 Tf ( word here.) Tj ET";
        let path = temp("text-forced-hook.pdf", &crate::content::tests::pdf_with_fonts(src, &[HELV, HELV_BOLD]));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        s.set_paragraph_forced(0, &p.id).unwrap();
        assert!(s.paragraphs(0).unwrap()[0].edited);
        let out = path.with_file_name("text-forced-hook-saved.pdf");
        s.save(&out).unwrap();
        let q = read_back(&out).remove(0);
        assert_eq!(q.text, p.text);
        // The old glyphs are gone: the line was written again.
        assert_ne!(q.id, p.id);
    }

    #[test]
    fn set_paragraph_unchanged_keeps_every_line() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (A ) Tj /F2 10 Tf (bold) Tj /F1 10 Tf ( word here.) Tj ET";
        let path = temp("text-unchanged-hook.pdf", &crate::content::tests::pdf_with_fonts(src, &[HELV, HELV_BOLD]));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        s.set_paragraph_unchanged(0, &p.id).unwrap();
        assert!(s.paragraphs(0).unwrap()[0].edited);
        let out = path.with_file_name("text-unchanged-hook-saved.pdf");
        s.save(&out).unwrap();
        let q = read_back(&out).remove(0);
        // The file's own glyphs stay: the line was kept.
        assert_eq!((q.id, q.text), (p.id, p.text));
    }

    #[test]
    fn a_fallback_in_a_small_span_takes_its_size() {
        let src = b"BT /F1 12 Tf 72 700 Td (Big words ) Tj /F1 7 Tf (small) Tj /F1 12 Tf ( end here) Tj ET";
        let s = session_of("text-small-fallback.pdf", src);
        let p = s.paragraphs(0).unwrap().remove(0);
        let text = p.text.replace("small", "sma\u{15F}ll");
        let (_, set) = s.block_for(0, &p.id, &text, None, |_| {});
        let SetLines::Own(lines) = &set.lines else { panic!("set in the file's font") };
        let pieces: Vec<&Piece> =
            lines.iter().flat_map(|l| l.words.iter()).flat_map(|(_, w)| w.pieces.iter().map(|p| &p.1)).collect();
        let face = pieces
            .iter()
            .find_map(|p| match p {
                Piece::Face { size, glyphs, look, .. } if glyphs.iter().any(|g| g.text == "\u{15F}") => {
                    Some((*size, *look))
                }
                _ => None,
            })
            .expect("the letter falls back");
        assert_eq!(set.looks[face.1 as usize].size, 7.0);
        let scale = face.0 / 7.0;
        assert!((0.8..=1.25).contains(&scale), "7 pt times the match scale: {}", face.0);
        // The small span's own letters are set at 7 pt as well.
        assert!(pieces.iter().any(|p| matches!(p, Piece::Own { look, .. } if set.looks[*look as usize].size == 7.0)));
    }

    #[test]
    fn a_span_set_bold_leaves_its_own_font() {
        let s = session_of("text-span-bold.pdf", b"BT /F1 10 Tf 72 700 Td (The quick brown fox) Tj ET");
        let p = s.paragraphs(0).unwrap().remove(0);
        let a = p.text.find("quick").unwrap() as u32;
        let format = SpanFormat { start: a, end: a + 5, patch: StylePatch { bold: Some(true), ..Default::default() } };
        let (_, set) = s.block_for(0, &p.id, &p.text, None, |e| *e = e.formatted(&format));
        let SetLines::Own(lines) = &set.lines else { panic!("the block stays on the file's font") };
        let Some(arial_bold) = crate::textedit::fonts::installed::FamilySource::new("Arial", true, false) else {
            eprintln!("Arial is not installed: skipped");
            return;
        };
        for (_, w) in lines.iter().flat_map(|l| l.words.iter()) {
            for (_, piece) in &w.pieces {
                match piece {
                    Piece::Face { font, look, .. } => {
                        assert_eq!(w.text, "quick", "only the bold word leaves the file's font");
                        assert!(set.looks[*look as usize].bold);
                        assert_eq!(*font, arial_bold.id, "the installed bold family");
                    }
                    Piece::Own { look, .. } => {
                        assert_ne!(w.text, "quick");
                        assert!(!set.looks[*look as usize].bold);
                    }
                }
            }
        }
    }

    const HELV_BOLD: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>";

    /// The text of each of `p`'s spans, with its look.
    fn span_texts(p: &Paragraph) -> Vec<(String, RunLook)> {
        let units: Vec<u16> = p.text.encode_utf16().collect();
        p.spans
            .iter()
            .map(|s| (String::from_utf16_lossy(&units[s.start as usize..s.end as usize]), s.look.clone()))
            .collect()
    }

    /// The paragraphs of the first page of `path`, read again from the file.
    fn read_back(path: &std::path::Path) -> Vec<Paragraph> {
        crate::Session::open(path).unwrap().paragraphs(0).unwrap()
    }

    #[test]
    fn a_span_made_bold_before_punctuation_keeps_its_text() {
        // Word draws a space after a paragraph's last letter. The line ends
        // before it, but setting the line again must take it out too: the
        // bold word is wider, and the space left behind would land before
        // the period and read as a word gap.
        let src = b"BT /F1 12 Tf 72 700 Td (A word underlined.) Tj ( ) Tj ET";
        let path = temp("text-bold-period.pdf", &crate::content::tests::pdf_with_fonts(src, &[HELV, HELV_BOLD]));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert_eq!(p.text, "A word underlined.");
        let a = p.text.find("underlined").unwrap() as u32;
        let bold = StylePatch { bold: Some(true), ..Default::default() };
        s.set_paragraph_range(0, &p.id, None, &bold, Some((a, a + 10))).unwrap();
        let out = path.with_file_name("text-bold-period-saved.pdf");
        s.save(&out).unwrap();
        let q = read_back(&out).remove(0);
        assert_eq!(q.text, "A word underlined.");
        let spans = span_texts(&q);
        assert!(spans.iter().any(|(t, l)| t == "underlined" && l.bold), "{spans:?}");
        assert!(spans.iter().filter(|(t, _)| t.contains('.')).all(|(_, l)| !l.bold), "{spans:?}");
    }

    #[test]
    fn a_bold_word_survives_a_sentence_rewrite() {
        let src = b"BT /F1 12 Tf 72 700 Td (A ) Tj /F2 12 Tf (bold) Tj /F1 12 Tf ( word here. Plain end.) Tj ET";
        let path = temp("text-bold-rewrite.pdf", &crate::content::tests::pdf_with_fonts(src, &[HELV, HELV_BOLD]));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert!(p.mixed, "{:?}", span_texts(&p));
        let text = p.text.replace("Plain end.", "New plain ending text.");
        s.set_paragraph_text(0, &p.id, &text).unwrap();
        let out = path.with_file_name("text-bold-rewrite-saved.pdf");
        s.save(&out).unwrap();
        let q = read_back(&out).into_iter().find(|q| q.text.starts_with("A bold")).unwrap();
        assert_eq!(q.text, text);
        let spans = span_texts(&q);
        let bold: Vec<&(String, RunLook)> = spans.iter().filter(|(_, l)| l.bold).collect();
        assert_eq!(bold.len(), 1, "{spans:?}");
        assert_eq!(bold[0].0, "bold");
        assert_eq!(bold[0].1.pdf_font, "Helvetica-Bold");
        assert!(spans.iter().filter(|(_, l)| !l.bold).all(|(_, l)| l.pdf_font == "Helvetica"), "{spans:?}");
    }

    #[test]
    fn a_spot_colour_survives_on_a_changed_line() {
        let src = b"/CS0 cs 1 scn BT /F1 12 Tf 72 700 Td (Spot words here) Tj ET";
        let path = temp("text-spot.pdf", &crate::textedit::spans::tests::with_spot(src));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        s.set_paragraph_text(0, &p.id, "Spot words there").unwrap();
        let out = path.with_file_name("text-spot-saved.pdf");
        s.save(&out).unwrap();
        let f = PdfFile::open(FileSource::open(&out).unwrap()).unwrap();
        let c = page_content(&f, 0).unwrap();
        let ops = String::from_utf8_lossy(c.data.last().unwrap()).into_owned();
        assert!(ops.contains("/CS0 cs 1 scn"), "{ops}");
        assert!(!ops.contains(" rg"), "{ops}");
        let q = read_back(&out).remove(0);
        assert_eq!(q.text, "Spot words there");
        assert!(q.spans.iter().all(|s| s.look.paint.as_ref().is_some_and(|p| p.space == "CS0")), "{:?}", q.spans);
    }

    #[test]
    fn a_superscript_keeps_its_rise_on_a_new_line() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (The room measures about forty m) Tj /F1 7 Tf 4 Ts (2) Tj 0 Ts \
            /F1 10 Tf T* (and it has two windows.) Tj ET";
        let path = temp("text-sup-wrap.pdf", &pdf_with(src, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert_eq!(p.lines.len(), 2, "{:?}", p.text);
        assert!(span_texts(&p).iter().any(|(t, l)| t == "2" && (l.rise - 4.0).abs() < 0.01), "{:?}", span_texts(&p));
        let text = p.text.replace("about", "nearly about");
        s.set_paragraph_text(0, &p.id, &text).unwrap();
        let out = path.with_file_name("text-sup-wrap-saved.pdf");
        s.save(&out).unwrap();
        // The "2" is now on the second line, raised above it.
        let two = glyphs_of(&out).into_iter().find(|g| g.0 == "2").unwrap();
        assert!((two.2 - 692.0).abs() < 0.5, "on the second line, raised: {two:?}");
        let q = read_back(&out).remove(0);
        assert_eq!(q.text, text);
        let spans = span_texts(&q);
        let sup = spans.iter().find(|(t, _)| t == "2").unwrap_or_else(|| panic!("{spans:?}"));
        assert!((sup.1.rise - 4.0).abs() < 0.5 && (sup.1.size - 7.0).abs() < 0.01, "{spans:?}");
    }

    #[test]
    fn a_format_across_lines_sets_both() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (alpha beta gamma delta epsilon zeta) Tj T* (eta theta iota kappa lambda mu nu) Tj T* (xi omicron pi rho) Tj ET";
        let s = session_of("text-format-lines.pdf", src);
        let p = s.paragraphs(0).unwrap().remove(0);
        assert_eq!(p.lines.len(), 3, "{:?}", p.text);
        let a = p.text.find("zeta").unwrap();
        let b = p.text.find(" eta").unwrap() + " eta".len();
        let format = SpanFormat {
            start: byte_to_utf16(&p.text, a),
            end: byte_to_utf16(&p.text, b),
            patch: StylePatch { italic: Some(true), ..Default::default() },
        };
        let (_, set) = s.block_for(0, &p.id, &p.text, None, |e| *e = e.formatted(&format));
        assert_eq!(set.kept, vec![false, false, true]);
        // Unformatted, every line is kept.
        let (_, set) = s.block_for(0, &p.id, &p.text, None, |_| {});
        assert_eq!(set.kept, vec![true, true, true]);
    }

    #[test]
    fn a_format_edge_moved_inside_a_line_redraws_it() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (The ) Tj /F2 10 Tf (quick brown) Tj /F1 10 Tf ( fox jumps over the lazy dog and) Tj \
            T* (runs far away into the deep green woods.) Tj ET";
        let path = temp("text-format-edge.pdf", &crate::content::tests::pdf_with_fonts(src, &[HELV, HELV_BOLD]));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert_eq!(p.lines.len(), 2, "{:?}", p.text);
        // "quick brown" bold, then only "quick", in the same two looks:
        // plain, bold, plain before and after; only the edge moved.
        let quick = p.text.find("quick").unwrap() + "quick".len();
        let (_, set) = s.block_for(0, &p.id, &p.text, None, |e| {
            let k = e.spans.iter().position(|s| s.look.bold).expect("a bold span");
            e.spans[k].end = quick;
        });
        assert_eq!(set.kept, vec![false, true]);
        let (_, set) = s.block_for(0, &p.id, &p.text, None, |_| {});
        assert_eq!(set.kept, vec![true, true]);
    }

    #[test]
    fn a_gap_after_a_small_word_is_a_small_space() {
        let src = b"BT /F1 12 Tf 72 700 Td (Big words ) Tj /F1 7 Tf (small tiny ) Tj /F1 12 Tf (end here) Tj ET";
        let path = temp("text-small-gap.pdf", &pdf_with(src, HELV));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let (_, set) = s.block_for(0, &p.id, &p.text, None, |e| e.force = true);
        let SetLines::Own(lines) = &set.lines else { panic!("set in the file's font") };
        let words: Vec<(f32, f32, &str)> =
            lines.iter().flat_map(|l| l.words.iter()).map(|(x, w)| (*x, w.width, w.text.as_str())).collect();
        let at = |t: &str| words.iter().position(|w| w.2 == t).unwrap();
        let (small, tiny) = (words[at("small")], words[at("tiny")]);
        // Helvetica's space is 0.278 em: at 7 pt, not 12.
        let gap = tiny.0 - (small.0 + small.1);
        assert!((gap - 0.278 * 7.0).abs() < 0.01, "{gap} {words:?}");
        // The words sit where the file drew them.
        let before = glyphs_of(&path);
        let x_of = |t: &str| before.iter().find(|g| g.0 == t).unwrap().1;
        assert!((tiny.0 - x_of("t")).abs() < 0.01, "{} {}", tiny.0, x_of("t"));
    }

    #[test]
    fn a_narrow_span_keeps_its_scale_on_the_own_path() {
        let src = b"BT /F1 10 Tf 72 700 Td (Wide words ) Tj 80 Tz (narrow words) Tj 100 Tz ( normal end) Tj ET";
        let path = temp("text-tz.pdf", &pdf_with(src, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert!(span_texts(&p).iter().any(|(t, l)| t.contains("narrow") && (l.h_scale - 0.8).abs() < 1e-3));
        let before = glyphs_of(&path);
        let (e, set) = s.block_for(0, &p.id, &p.text, None, |e| e.force = true);
        assert!(set.own.is_some());
        let (ops, _) = written(&s, &e);
        assert!(ops.contains("80 Tz"), "{ops}");
        put_edit(&mut s, e);
        let out = path.with_file_name("text-tz-saved.pdf");
        s.save(&out).unwrap();
        // Every glyph drawn again where it was.
        let after: Vec<(String, f32, f32)> = glyphs_of(&out).into_iter().filter(|g| !g.0.trim().is_empty()).collect();
        let before: Vec<(String, f32, f32)> = before.into_iter().filter(|g| !g.0.trim().is_empty()).collect();
        assert_eq!(after.len(), before.len());
        for (a, b) in after.iter().zip(&before) {
            assert!(a.0 == b.0 && (a.1 - b.1).abs() < 0.01, "{a:?} {b:?}");
        }
    }

    #[test]
    fn a_narrow_end_does_not_squeeze_the_next_edit() {
        // Two paragraphs that each end narrow; whichever is written second
        // starts at full width.
        let src = b"BT /F1 10 Tf 72 700 Td (Wide words first ) Tj 80 Tz (narrow end) Tj 100 Tz ET \
            BT /F1 10 Tf 72 600 Td (Second words here ) Tj 80 Tz (narrow too) Tj 100 Tz ET";
        let path = temp("text-tz-two.pdf", &pdf_with(src, HELV));
        let before: Vec<(String, f32, f32)> = glyphs_of(&path).into_iter().filter(|g| !g.0.trim().is_empty()).collect();
        let mut s = crate::Session::open(&path).unwrap();
        let paras = s.paragraphs(0).unwrap();
        assert_eq!(paras.len(), 2, "{:?}", paras.iter().map(|p| &p.text).collect::<Vec<_>>());
        let mut edits = Vec::new();
        for p in &paras {
            let (e, set) = s.block_for(0, &p.id, &p.text, None, |e| e.force = true);
            assert!(set.own.is_some());
            edits.push(e);
        }
        s.text_lists.push(Arc::new(edits));
        let mut order = s.order().to_vec();
        order[0].text = Some(s.text_lists.len() as u32 - 1);
        s.set_order(order).unwrap();
        let out = path.with_file_name("text-tz-two-saved.pdf");
        s.save(&out).unwrap();
        let after: Vec<(String, f32, f32)> = glyphs_of(&out).into_iter().filter(|g| !g.0.trim().is_empty()).collect();
        assert_eq!(after.len(), before.len());
        for b in &before {
            assert!(
                after.iter().any(|a| a.0 == b.0 && (a.1 - b.1).abs() < 0.01 && (a.2 - b.2).abs() < 0.01),
                "{b:?} not drawn in place"
            );
        }
    }

    /// Helvetica-Bold with l-slash at code 128 (Helvetica has none).
    const HELV_BOLD_L: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding << /Type /Encoding \
        /BaseEncoding /WinAnsiEncoding /Differences [128 /lslash] >> >>";

    #[test]
    fn letters_only_a_spans_font_has_keep_the_block_on_the_own_path() {
        let src =
            b"BT /F1 10 Tf 72 700 Td (Plain words come first here, ) Tj /F2 10 Tf (bold) Tj /F1 10 Tf ( end.) Tj ET";
        let path = temp("text-share.pdf", &crate::content::tests::pdf_with_fonts(src, &[HELV, HELV_BOLD_L]));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let many = "\u{142}".repeat(40);
        let text = p.text.replace("bold", &format!("bo{many}ld"));
        let (e, set) = s.block_for(0, &p.id, &text, None, |_| {});
        let bold = e.spans.iter().find(|s| s.look.bold).expect("a bold span");
        assert!(e.text[..bold.end].ends_with(&format!("{many}ld")), "{:?}", e.spans);
        assert!(set.own.is_some(), "the bold letters are in the bold look's own font");
    }

    #[test]
    fn a_block_opens_in_its_first_pieces_look() {
        let src = b"BT /F2 10 Tf 72 700 Td (Bold) Tj /F1 10 Tf ( plain words come after the bold one here) Tj ET";
        let path = temp("text-open-look.pdf", &crate::content::tests::pdf_with_fonts(src, &[HELV, HELV_BOLD]));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let (e, set) = s.block_for(0, &p.id, &p.text, None, |e| e.force = true);
        assert!(set.own.is_some());
        let (ops, _) = written(&s, &e);
        assert!(ops.starts_with("BT\n/F2 10 Tf\n0 0 0 rg\n1 0 0 1"), "{ops}");
    }

    #[test]
    fn a_glyph_mapped_to_a_space_that_draws_ink_is_no_trail() {
        // Plex with the x read as a space: the x still draws.
        let lay_x = edits_text::layout("word x", 10.0, 0.0);
        let paints = [edits_text::paint([0.0; 3])];
        let blocks = [(&lay_x, 72.0, 712.0, 200.0, &paints[..])];
        let (ops, mut fonts) = edits_text::pdf_text_fonts(&[&blocks[..]], "F");
        let map = String::from_utf8(fonts[0].1.to_unicode.clone()).unwrap();
        assert!(map.contains("<0078>"), "{map}");
        fonts[0].1.to_unicode = map.replace("<0078>", "<0020>").into_bytes();
        let f = PdfFile::open(pdf_of(&ops[0], &fonts)).unwrap();
        let c = page_content(&f, 0).unwrap();
        let l = crate::content::layout::layout(&c);
        assert_eq!(l.lines.len(), 1);
        let line = &l.lines[0];
        assert_eq!(line.text, "word");
        // The real space goes with the line; the inked x stays on the page.
        let texts: Vec<&str> = line
            .trail
            .iter()
            .map(|r| match &c.elements[r.el] {
                crate::content::Element::Text(run) => run.glyphs[r.g].text.as_str(),
                _ => "?",
            })
            .collect();
        assert_eq!(texts, [" "]);
        let crate::content::Element::Text(run) = &c.elements[line.trail[0].el] else { unreachable!() };
        let space = &run.glyphs[line.trail[0].g];
        let ink: Vec<f32> =
            c.runs().flat_map(|r| r.glyphs.iter()).filter(|g| g.text == " " && g.x > space.x).map(|g| g.x).collect();
        assert_eq!(ink.len(), 1, "the x is read as a space after the real one");
    }

    /// A one-page PDF drawing `content` with `fonts` (edits_text subsets).
    pub(crate) fn pdf_of(content: &str, fonts: &[(String, edits_text::PdfFont)]) -> Vec<u8> {
        use crate::pdf::object::write;
        let mut objs: Vec<Obj> = vec![Obj::Null; 3];
        objs.push(Obj::Stream(crate::pdf::Dict::default(), content.as_bytes().to_vec()));
        let mut font_dict = crate::pdf::Dict::default();
        for (name, f) in fonts {
            let r = crate::session::font_objects(f, true, &mut |o| {
                objs.push(o);
                (objs.len() as u32, 0)
            });
            font_dict.set(name.as_bytes(), Obj::Ref(r));
        }
        let parse = |s: &str| crate::pdf::object::parse(s.as_bytes(), &mut 0).unwrap();
        objs[0] = parse("<< /Type /Catalog /Pages 2 0 R >>");
        objs[1] = parse("<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
        let mut page = parse("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>");
        if let Obj::Dict(d) = &mut page {
            let mut res = crate::pdf::Dict::default();
            res.set(b"Font", Obj::Dict(font_dict));
            d.set(b"Resources", Obj::Dict(res));
        }
        objs[2] = page;
        let mut b = b"%PDF-1.7\n".to_vec();
        let mut offs = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offs.push(b.len());
            b.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            write(o, &mut b);
            b.extend_from_slice(b"\nendobj\n");
        }
        let x = b.len();
        b.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objs.len() + 1).as_bytes());
        for o in offs {
            b.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
        }
        b.extend_from_slice(
            format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF", objs.len() + 1).as_bytes(),
        );
        b
    }

    #[test]
    fn an_unchanged_arabic_line_wider_in_the_installed_face_is_kept() {
        // A line set in Plex but named Tahoma, which measures it wider than
        // the room it took; the line cannot grow (text on both sides).
        // Unchanged, it is not broken again: it is kept.
        let w = |cs: &[u32]| cs.iter().map(|&c| char::from_u32(c).unwrap()).collect::<String>();
        let words = [
            w(&[0x633, 0x644, 0x627, 0x645]),
            w(&[0x643, 0x62A, 0x627, 0x628]),
            w(&[0x645, 0x62F, 0x631, 0x633, 0x629]),
        ];
        let text = (0..6).map(|i| words[i % 3].as_str()).collect::<Vec<_>>().join(" ");
        let style = edits_text::Style {
            font: edits_text::DEFAULT_FONT,
            size: 12.0,
            line_height: 1.5,
            align: edits_text::Align::Right,
            rtl: Some(true),
            indent: 0.0,
        };
        let lay = edits_text::layout_runs(&text, &[], &style, 0.0);
        assert_eq!(lay.lines.len(), 1);
        let paints = [edits_text::paint([0.0; 3])];
        let blocks = [(&lay, 200.0, 712.0, lay.width, &paints[..])];
        let (ops, mut fonts) = edits_text::pdf_text_fonts(&[&blocks[..]], "F");
        fonts[0].1.base_font = "ABCDEF+Tahoma".into();
        let path = temp("text-arabic-wide-kept.pdf", &pdf_of(&ops[0], &fonts));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert!(p.style.rtl && p.text == text, "{:?}", p.text);
        if p.style.family != "Tahoma" {
            return; // Tahoma is not installed here.
        }
        // On the installed path (the file's own font, which now learns its
        // forms from the line, left out).
        let (e, _) = s.block_for(0, &p.id, &p.text, None, |_| {});
        let set = s.set_block(&page_content(&s.base, 0).unwrap(), &e, &OwnMap::new(), &mut || [true; 2]);
        assert!(matches!(set.lines, SetLines::Installed(_)));
        assert_eq!(set.kept, vec![true], "{:?}", set.texts);
        // On the own path it is kept too.
        let (_, set) = s.block_for(0, &p.id, &p.text, None, |_| {});
        assert_eq!(set.kept, vec![true], "{:?}", set.texts);
    }

    #[test]
    fn an_unchanged_arabic_line_with_brackets_is_kept() {
        // Brackets in right-to-left text are drawn mirrored; the installed
        // path's line text must still read as the file's.
        let w = |cs: &[u32]| cs.iter().map(|&c| char::from_u32(c).unwrap()).collect::<String>();
        let text = format!(
            "{} ({}) \u{BB}{}\u{AB}",
            w(&[0x633, 0x644, 0x627, 0x645]),
            w(&[0x643, 0x62A, 0x627, 0x628]),
            w(&[0x645, 0x62F, 0x631, 0x633])
        );
        let style = edits_text::Style {
            font: edits_text::DEFAULT_FONT,
            size: 12.0,
            line_height: 1.5,
            align: edits_text::Align::Right,
            rtl: Some(true),
            indent: 0.0,
        };
        let lay = edits_text::layout_runs(&text, &[], &style, 0.0);
        let paints = [edits_text::paint([0.0; 3])];
        let blocks = [(&lay, 200.0, 712.0, lay.width, &paints[..])];
        let (ops, fonts) = edits_text::pdf_text_fonts(&[&blocks[..]], "F");
        let path = temp("text-arabic-brackets-kept.pdf", &pdf_of(&ops[0], &fonts));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let (_, set) = s.block_for(0, &p.id, &p.text, None, |_| {});
        if matches!(set.lines, SetLines::Installed(_)) {
            assert_eq!(set.kept, vec![true], "{:?} for {:?}", set.texts, p.text);
        }
        // Set again, the line reads as it did.
        let (_, set) = s.block_for(0, &p.id, &p.text, None, |e| e.force = true);
        assert_eq!(set.texts, vec![p.text.clone()]);
    }

    /// Text from code points.
    pub(crate) fn ar(cs: &[u32]) -> String {
        cs.iter().map(|&c| char::from_u32(c).unwrap()).collect()
    }

    /// Kitab, madrasa, bayt: the page's words. Teh is never initial in
    /// them, nor beh final.
    pub(crate) fn page_words() -> String {
        [ar(&[0x643, 0x62A, 0x627, 0x628]), ar(&[0x645, 0x62F, 0x631, 0x633, 0x629]), ar(&[0x64A, 0x628, 0x64A, 0x62A])]
            .join(" ")
    }

    /// Teh then beh: forms the page never shows.
    fn unseen_word() -> String {
        ar(&[0x62A, 0x628])
    }

    /// A session on a one-line right-to-left paragraph of `text` set in
    /// Plex (embedded, its map naming the letters), with the paragraph.
    fn arabic_session(name: &str, text: &str) -> (crate::Session, Paragraph) {
        let style = edits_text::Style {
            font: edits_text::DEFAULT_FONT,
            size: 12.0,
            line_height: 1.5,
            align: edits_text::Align::Right,
            rtl: Some(true),
            indent: 0.0,
        };
        let lay = edits_text::layout_runs(text, &[], &style, 0.0);
        let paints = [edits_text::paint([0.0; 3])];
        let blocks = [(&lay, 400.0, 712.0, lay.width, &paints[..])];
        let (ops, fonts) = edits_text::pdf_text_fonts(&[&blocks[..]], "F");
        let path = temp(name, &pdf_of(&ops[0], &fonts));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert!(p.style.rtl && p.refused.is_none(), "{p:?}");
        (s, p)
    }

    /// Paragraph `p` given `text`, and the file's fonts it may take.
    fn own_edit(s: &crate::Session, p: &Paragraph, text: &str) -> (TextEdit, OwnMap) {
        let (edits, at, _) = s.edit_of(0, &p.id, Some(text), None).unwrap();
        let e = edits[at].clone();
        let c = page_content(&s.base, 0).unwrap();
        let owns = s.read_owns(&mut OwnFonts::new(&c), &e);
        (e, owns)
    }

    #[test]
    fn an_arabic_paragraph_whose_forms_are_all_on_the_page_takes_the_own_path() {
        let (s, p) = arabic_session("text-own-arabic.pdf", &page_words());
        assert!(p.own_words, "the font learned forms");
        let (e, owns) = own_edit(&s, &p, &format!("{} {}", p.text, page_words()));
        let own = main_own(&owns, &e).expect("set in the file's font");
        assert!(own.forms.is_some());
        let set = s.set_block(&page_content(&s.base, 0).unwrap(), &e, &owns, &mut || [true; 2]);
        assert!(matches!(set.lines, SetLines::Own(_)), "laid out right to left in the file's font");
    }

    /// A copy of `own` (with an empty shaping cache) changed by `f`.
    fn own_with(own: &OwnFont, f: impl FnOnce(&mut OwnFont)) -> Arc<OwnFont> {
        let mut o = OwnFont {
            key: own.key.clone(),
            font: own.font.clone(),
            chars: own.chars.clone(),
            h_scale: own.h_scale,
            kerns: own.kerns.clone(),
            ligatures: own.ligatures.clone(),
            x_height: own.x_height,
            alef_height: own.alef_height,
            forms: own.forms.clone(),
            shaped: Default::default(),
            space: own.space,
        };
        f(&mut o);
        Arc::new(o)
    }

    #[test]
    fn a_right_to_left_block_whose_page_words_do_not_shape_stays_installed() {
        use crate::textedit::fonts::forms::Form;
        let (s, p) = arabic_session("text-own-page-words.pdf", &page_words());
        // Every page word shapes; a new word the page never drew may fall back.
        let text = format!("{} {}", page_words(), unseen_word());
        let (e, owns) = own_edit(&s, &p, &text);
        assert!(main_own(&owns, &e).is_some(), "new words count toward the share");
        // The forms forget meem initial: the page's second word no longer shapes.
        let k = e.style.own.unwrap();
        let forgot = own_with(&owns[&k], |o| {
            o.forms = o.forms.as_ref().map(|t| Arc::new(t.without(char::from_u32(0x645).unwrap(), Form::Initial)));
        });
        assert!(forgot.shape(&page_word(1)).is_none());
        let owns: OwnMap = [(k, forgot)].into_iter().collect();
        assert!(main_own(&owns, &e).is_none(), "a page word that does not shape keeps the block installed");
    }

    #[test]
    fn a_word_with_an_unseen_form_falls_back_whole() {
        let (s, p) = arabic_session("text-own-arabic-unseen.pdf", &page_words());
        let words: Vec<String> = page_words().split(' ').map(String::from).collect();
        let text = format!("{} {} {}", words[0], unseen_word(), words[2]);
        let (e, owns) = own_edit(&s, &p, &text);
        let own = main_own(&owns, &e).expect("two of three words are the page's");
        // The subset's heights are not known: give it a tall alef and a
        // short x, so the fallback's scale says which it matched.
        let own = own_with(&own, |o| {
            o.x_height = Some(0.3);
            o.alef_height = Some(0.9);
        });
        let r = FontResolver::for_look(Some(own.clone()), &look_of_style(&e.style), &text);
        let runs = r.runs(&text);
        let at = words[0].len() + 1;
        let unseen = at..at + unseen_word().len();
        let fall = runs.iter().find(|run| run.range.start == unseen.start).expect("the word is a run of its own");
        assert_eq!(fall.range.end, unseen.end + 1, "the whole word and its space: {runs:?}");
        let FaceRef::Face { id, .. } = r.face(fall.source) else { panic!("an installed face") };
        let by_alef = crate::textedit::fonts::match_scale(Some(0.9), edits_text::alef_height(id));
        assert_ne!(by_alef, 1.0);
        assert_eq!(fall.scale, by_alef, "sized by the alef");
        for run in runs.iter().filter(|run| run.range.start != unseen.start) {
            assert!(matches!(r.face(run.source), FaceRef::Own(_)), "{runs:?}");
        }
        assert_eq!(runs.len(), 3, "{runs:?}");
    }

    #[test]
    fn an_arabic_paragraph_with_few_known_words_stays_installed() {
        let (s, p) = arabic_session("text-own-arabic-few.pdf", &page_words());
        let kitab = page_words().split(' ').next().unwrap().to_string();
        // Six letters in unseen words, four in a known one.
        let text = format!("{0} {0} {0} {kitab}", unseen_word());
        let (e, owns) = own_edit(&s, &p, &text);
        assert!(!owns.is_empty(), "the font is read");
        assert!(main_own(&owns, &e).is_none());
        // With the known word twice, half is enough.
        let text = format!("{0} {0} {kitab} {kitab}", unseen_word());
        let (e, owns) = own_edit(&s, &p, &text);
        assert!(main_own(&owns, &e).is_some());
    }

    #[test]
    fn a_programless_arabic_font_stays_installed() {
        // Beh initial, yeh medial, teh final drawn in a Type3 font, which
        // has no program to take glyphs from.
        let type3 = "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] \
            /CharProcs << >> /Encoding << /Type /Encoding /Differences [97 /a 98 /b 99 /c] >> /FirstChar 97 /LastChar 99 /Widths [500 500 500] >>";
        let hex = |c: u32| format!("{c:04X}");
        let span = |x: f32, code: &str, c: u32| {
            format!("BT /F1 10 Tf {x} 700 Td /Span <</ActualText <FEFF{}>>> BDC ({code}) Tj EMC ET ", hex(c))
        };
        let src = span(300.0, "a", 0x628) + &span(295.0, "b", 0x64A) + &span(290.0, "c", 0x62A);
        let path = temp("text-own-arabic-type3.pdf", &pdf_with(src.as_bytes(), type3));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert!(!p.own_words);
        assert!(p.refused.is_none() && p.style.rtl, "{p:?}");
        let (e, owns) = own_edit(&s, &p, &p.text.clone());
        // A Type3 font has no program to draw new text with: no own font.
        assert!(owns.is_empty(), "{:?}", owns.keys().collect::<Vec<_>>());
        assert!(main_own(&owns, &e).is_none());
    }

    #[test]
    fn arabic_letters_shaping_moves_down_read_no_rise() {
        // Segoe UI Bold draws some joined letters lower (cursive
        // attachment): written so, the paragraph reads one look, no rise.
        let Some(face) = edits_text::system::pick(super::super::items::system_fonts(), "Segoe UI", true, false) else {
            return;
        };
        let Ok(font) = edits_text::load(&face.path, face.index) else { return };
        let w = |cs: &[u32]| cs.iter().map(|&c| char::from_u32(c).unwrap()).collect::<String>();
        // "al-muwajjah", with its marks, twice, between plain words.
        let word = w(&[0x627, 0x644, 0x645, 0x64F, 0x648, 0x62C, 0x64E, 0x651, 0x647]);
        let text = format!("{} {word} {} {word}", w(&[0x633, 0x644, 0x627, 0x645]), w(&[0x643, 0x62A, 0x627, 0x628]));
        let style = edits_text::Style {
            font,
            size: 14.5,
            line_height: 1.5,
            align: edits_text::Align::Right,
            rtl: Some(true),
            indent: 0.0,
        };
        let lay = edits_text::layout_runs(&text, &[], &style, 0.0);
        if lay.lines[0].glyphs.iter().all(|g| g.y.abs() < 0.15 * 14.5) {
            return; // This Segoe UI moves nothing down.
        }
        let paints = [edits_text::paint([0.0; 3])];
        let blocks = [(&lay, 200.0, 712.0, lay.width, &paints[..])];
        let (ops, fonts) = edits_text::pdf_text_fonts(&[&blocks[..]], "F");
        let path = temp("text-arabic-shaped-down.pdf", &pdf_of(&ops[0], &fonts));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert!(p.spans.iter().all(|v| v.look.rise == 0.0), "{:?}", span_texts(&p));
    }

    #[test]
    fn a_symbol_in_a_right_to_left_paragraph_reads_as_its_font() {
        let Some(sym) = crate::textedit::fonts::installed::FamilySource::new("Segoe UI Symbol", false, false) else {
            return;
        };
        let w = |cs: &[u32]| cs.iter().map(|&c| char::from_u32(c).unwrap()).collect::<String>();
        let pencil = w(&[0x270E]);
        let text = format!("{} {} {}", pencil, w(&[0x633, 0x644, 0x627, 0x645]), w(&[0x643, 0x62A, 0x627, 0x628]));
        let style = edits_text::Style {
            font: edits_text::DEFAULT_FONT,
            size: 12.0,
            line_height: 1.5,
            align: edits_text::Align::Right,
            rtl: Some(true),
            indent: 0.0,
        };
        let span =
            edits_text::FontSpan { range: 0..pencil.len(), font: sym.id, scale: 1.0, rise: 0.0, look: 0, h_scale: 1.0 };
        let lay = edits_text::layout_runs(&text, &[span], &style, 300.0);
        let paints = [edits_text::paint([0.0; 3])];
        let blocks = [(&lay, 200.0, 712.0, 300.0, &paints[..])];
        let (ops, fonts) = edits_text::pdf_text_fonts(&[&blocks[..]], "F");
        let path = temp("text-arabic-symbol.pdf", &pdf_of(&ops[0], &fonts));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert!(p.style.rtl, "{:?}", p.text);
        let spans = span_texts(&p);
        assert!(spans.iter().any(|(t, l)| t.contains(&pencil) && l.family == "Segoe UI Symbol"), "{spans:?}");
    }

    #[test]
    fn a_bold_arabic_word_stays_bold() {
        let w = |cs: &[u32]| cs.iter().map(|&c| char::from_u32(c).unwrap()).collect::<String>();
        let (salam, kitab, madrasa, bayt, qalam) = (
            w(&[0x633, 0x644, 0x627, 0x645]),
            w(&[0x643, 0x62A, 0x627, 0x628]),
            w(&[0x645, 0x62F, 0x631, 0x633, 0x629]),
            w(&[0x628, 0x64A, 0x62A]),
            w(&[0x642, 0x644, 0x645]),
        );
        let text = format!("{salam} {kitab} {madrasa} {bayt}");
        let at = text.find(&kitab).unwrap();
        let style = edits_text::Style {
            font: edits_text::DEFAULT_FONT,
            size: 12.0,
            line_height: 1.5,
            align: edits_text::Align::Right,
            rtl: Some(true),
            indent: 0.0,
        };
        let bold = edits_text::FontSpan {
            range: at..at + kitab.len(),
            font: edits_text::DEFAULT_BOLD,
            scale: 1.0,
            rise: 0.0,
            look: 0,
            h_scale: 1.0,
        };
        let lay = edits_text::layout_runs(&text, &[bold], &style, 300.0);
        let paints = [edits_text::paint([0.0; 3])];
        let blocks = [(&lay, 200.0, 712.0, 300.0, &paints[..])];
        let (ops, fonts) = edits_text::pdf_text_fonts(&[&blocks[..]], "F");
        let path = temp("text-arabic-bold.pdf", &pdf_of(&ops[0], &fonts));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert!(p.style.rtl && p.text == text, "{:?}", p.text);
        assert!(span_texts(&p).iter().any(|(t, l)| t == &kitab && l.bold), "{:?}", span_texts(&p));
        let new = text.replace(&bayt, &qalam);
        s.set_paragraph_text(0, &p.id, &new).unwrap();
        let out = path.with_file_name("text-arabic-bold-saved.pdf");
        s.save(&out).unwrap();
        let q = read_back(&out).remove(0);
        assert_eq!(q.text, new, "in logical order");
        let spans = span_texts(&q);
        let bold: Vec<&(String, RunLook)> = spans.iter().filter(|(_, l)| l.bold).collect();
        assert_eq!(bold.len(), 1, "{spans:?}");
        assert_eq!(bold[0].0, kitab, "{spans:?}");
        assert!(bold[0].1.pdf_font.contains("Bold"), "{spans:?}");
        assert!(spans.iter().filter(|(_, l)| !l.bold).all(|(_, l)| !l.pdf_font.contains("Bold")), "{spans:?}");
    }

    #[test]
    fn a_short_arabic_word_moved_by_shaping_reads_no_rise() {
        // Helvetica read as Arabic letters (a seen, b lam, c alef, d meem,
        // e beh, f noon); a two-letter word drawn 4.25 pt low at full size,
        // as a font's cursive attachment can draw it.
        let map = "/CIDInit /ProcSet findresource begin 12 dict begin begincmap \
            1 begincodespacerange <00> <FF> endcodespacerange \
            7 beginbfchar <20> <0020> <61> <0633> <62> <0644> <63> <0627> <64> <0645> <65> <0628> <66> <0646> \
            endbfchar endcmap CMapName currentdict /CMap defineresource pop end end";
        let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding /ToUnicode 6 0 R >>";
        let stream = format!("<< /Length {} >>\nstream\n{map}\nendstream", map.len());
        let src = b"BT /F1 24 Tf 1 0 0 1 72 700 Tm (dcba dcba ) Tj 1 0 0 1 220 695.75 Tm (fe) Tj \
            1 0 0 1 250 700 Tm ( dcba) Tj ET";
        let path = temp("text-arabic-short.pdf", &crate::content::tests::pdf_with_fonts(src, &[font, &stream]));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert!(p.text.contains("\u{628}\u{646}"), "{:?}", p.text);
        assert!(span_texts(&p).iter().all(|(_, l)| l.rise == 0.0), "{:?}", span_texts(&p));
    }

    #[test]
    fn an_arabic_superscript_word_keeps_its_rise() {
        let w = |cs: &[u32]| cs.iter().map(|&c| char::from_u32(c).unwrap()).collect::<String>();
        let (salam, kitab, madrasa, bayt, qalam) = (
            w(&[0x633, 0x644, 0x627, 0x645]),
            w(&[0x643, 0x62A, 0x627, 0x628]),
            w(&[0x645, 0x62F, 0x631, 0x633, 0x629]),
            w(&[0x628, 0x64A, 0x62A]),
            w(&[0x642, 0x644, 0x645]),
        );
        let text = format!("{salam} {kitab} {madrasa} {bayt}");
        let at = text.find(&kitab).unwrap();
        let style = edits_text::Style {
            font: edits_text::DEFAULT_FONT,
            size: 12.0,
            line_height: 1.5,
            align: edits_text::Align::Right,
            rtl: Some(true),
            indent: 0.0,
        };
        let raised = edits_text::FontSpan {
            range: at..at + kitab.len(),
            font: edits_text::DEFAULT_FONT,
            scale: 0.65,
            rise: 4.0,
            look: 0,
            h_scale: 1.0,
        };
        let lay = edits_text::layout_runs(&text, &[raised], &style, 300.0);
        let paints = [edits_text::paint([0.0; 3])];
        let blocks = [(&lay, 200.0, 712.0, 300.0, &paints[..])];
        let (ops, fonts) = edits_text::pdf_text_fonts(&[&blocks[..]], "F");
        let path = temp("text-arabic-raised.pdf", &pdf_of(&ops[0], &fonts));
        let rise_of = |p: &Paragraph, word: &str| {
            span_texts(p).into_iter().find(|(t, _)| t.contains(word)).map(|(_, l)| l.rise).unwrap_or(f32::NAN)
        };
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        assert!((rise_of(&p, &kitab) - 4.0).abs() < 0.1, "{:?}", span_texts(&p));
        assert_eq!(rise_of(&p, &salam), 0.0, "{:?}", span_texts(&p));
        // Another word changed, saved and opened again: still raised.
        let new = text.replace(&bayt, &qalam);
        s.set_paragraph_text(0, &p.id, &new).unwrap();
        let out = path.with_file_name("text-arabic-raised-saved.pdf");
        s.save(&out).unwrap();
        let q = read_back(&out).remove(0);
        assert!((rise_of(&q, &kitab) - 4.0).abs() < 0.1, "{:?}", span_texts(&q));
        assert_eq!(rise_of(&q, &qalam), 0.0, "{:?}", span_texts(&q));
    }

    // Right-to-left own lines (M11 stage 5).

    /// The page's words, one by one: kitab, madrasa, yabit.
    fn page_word(k: usize) -> String {
        page_words().split(' ').nth(k).unwrap().to_string()
    }

    /// Beh, yeh, teh ("bayt"): beh initial, yeh medial, teh final.
    pub(crate) fn bayt() -> String {
        ar(&[0x628, 0x64A, 0x62A])
    }

    /// A page of Plex text: the right-to-left paragraph `text`, `width` wide
    /// (0: one line), and below it the left-to-right line `ltr` (empty:
    /// none). `fix` may change the content and the fonts before they are
    /// written.
    pub(crate) fn plex_page(
        name: &str,
        text: &str,
        width: f32,
        ltr: &str,
        fix: impl FnOnce(&mut String, &mut [(String, edits_text::PdfFont)]),
    ) -> std::path::PathBuf {
        let style = |rtl: bool| edits_text::Style {
            font: edits_text::DEFAULT_FONT,
            size: 12.0,
            line_height: 1.5,
            align: if rtl { edits_text::Align::Right } else { edits_text::Align::Left },
            rtl: Some(rtl),
            indent: 0.0,
        };
        let lay = edits_text::layout_runs(text, &[], &style(true), width);
        let w = if width > 0.0 { width } else { lay.width };
        let low = edits_text::layout_runs(ltr, &[], &style(false), 0.0);
        let paints = [edits_text::paint([0.0; 3])];
        let mut blocks = vec![(&lay, 300.0, 712.0, w, &paints[..])];
        if !ltr.is_empty() {
            blocks.push((&low, 72.0, 500.0, low.width, &paints[..]));
        }
        let (ops, mut fonts) = edits_text::pdf_text_fonts(&[&blocks[..]], "F");
        let mut ops = ops[0].clone();
        fix(&mut ops, &mut fonts);
        temp(name, &pdf_of(&ops, &fonts))
    }

    /// The page's paragraph that reads right to left (`rtl`) or not.
    pub(crate) fn para(s: &crate::Session, rtl: bool) -> Paragraph {
        s.paragraphs(0).unwrap().into_iter().find(|p| p.style.rtl == rtl).expect("the paragraph")
    }

    /// The glyphs drawn above y 600 (the right-to-left paragraph) that are
    /// not blank, left to right: code, x, and whether edits wrote their font.
    fn drawn(path: &std::path::Path) -> Vec<(u32, f32, bool)> {
        let f = PdfFile::open(FileSource::open(path).unwrap()).unwrap();
        let c = page_content(&f, 0).unwrap();
        let mut out: Vec<(u32, f32, bool)> = c
            .runs()
            .flat_map(|r| {
                let edit = crate::textedit::write::is_edit_font(&r.font_key);
                r.glyphs.iter().filter(|g| g.y > 600.0 && !g.text.trim().is_empty()).map(move |g| (g.code, g.x, edit))
            })
            .collect();
        out.sort_by(|a, b| a.1.total_cmp(&b.1));
        out
    }

    /// The own-font lines of `set`.
    pub(crate) fn own_lines(set: &SetBlock) -> &[crate::textedit::breaks::OwnLine] {
        match &set.lines {
            SetLines::Own(lines) => lines,
            SetLines::Installed(_) => panic!("set in installed faces"),
        }
    }

    /// Word `text` of the own lines: where it is and its own-font codes, left to right.
    fn own_word(set: &SetBlock, text: &str) -> (f32, Vec<u32>) {
        use crate::textedit::breaks::Piece;
        let (x, w) = own_lines(set)
            .iter()
            .flat_map(|l| l.words.iter())
            .find(|(_, w)| w.text == text)
            .unwrap_or_else(|| panic!("no word {text:?}"));
        let mut glyphs: Vec<(f32, u32)> = Vec::new();
        for (dx, p) in &w.pieces {
            let Piece::Own { glyphs: gs, .. } = p else { panic!("{text:?} has a piece in another face") };
            glyphs.extend(gs.iter().map(|g| (dx + g.x, g.code)));
        }
        glyphs.sort_by(|a, b| a.0.total_cmp(&b.0));
        (*x, glyphs.into_iter().map(|g| g.1).collect())
    }

    #[test]
    fn an_arabic_paragraph_re_set_draws_the_files_codes() {
        let text = format!("{} {}", page_words(), page_words());
        let path = plex_page("text-own-reset.pdf", &text, 0.0, "", |_, _| {});
        let mut s = crate::Session::open(&path).unwrap();
        let p = para(&s, true);
        s.set_paragraph_forced(0, &p.id).unwrap();
        let out = path.with_file_name("text-own-reset-saved.pdf");
        s.save(&out).unwrap();
        let q = para(&crate::Session::open(&out).unwrap(), true);
        assert_eq!(q.text, p.text);
        assert_ne!(q.id, p.id, "written again");
        let (before, after) = (drawn(&path), drawn(&out));
        assert!(after.iter().all(|g| !g.2), "every glyph in the file's font: {after:?}");
        let codes = |v: &[(u32, f32, bool)]| v.iter().map(|g| g.0).collect::<Vec<_>>();
        assert_eq!(codes(&after), codes(&before), "the file's codes in its visual order");
    }

    #[test]
    fn a_moved_arabic_paragraph_keeps_the_files_codes_moved() {
        let text = format!("{} {}", page_words(), page_words());
        let path = plex_page("text-own-move.pdf", &text, 0.0, "", |_, _| {});
        let mut s = crate::Session::open(&path).unwrap();
        let p = para(&s, true);
        s.set_paragraph(0, &p.id, None, Some(&StylePatch { shift: Some([-40.0, 0.0]), ..Default::default() })).unwrap();
        let out = path.with_file_name("text-own-move-saved.pdf");
        s.save(&out).unwrap();
        let (before, after) = (drawn(&path), drawn(&out));
        assert!(after.iter().all(|g| !g.2), "every glyph in the file's font: {after:?}");
        let codes = |v: &[(u32, f32, bool)]| v.iter().map(|g| g.0).collect::<Vec<_>>();
        assert_eq!(codes(&after), codes(&before), "the file's codes in its visual order");
        for (a, b) in after.iter().zip(&before) {
            assert!((a.1 - (b.1 - 40.0)).abs() < 0.05, "moved 40 to the left: {a:?} from {b:?}");
        }
    }

    #[test]
    fn an_own_arabic_edit_reads_back_its_text() {
        let path = plex_page("text-own-insert.pdf", &format!("{} {}", page_words(), bayt()), 0.0, "", |_, _| {});
        let mut s = crate::Session::open(&path).unwrap();
        let p = para(&s, true);
        let new = format!("{} {} {} {} {}", page_word(0), page_word(1), bayt(), page_word(2), page_word(0));
        s.set_paragraph_text(0, &p.id, &new).unwrap();
        let out = path.with_file_name("text-own-insert-saved.pdf");
        s.save(&out).unwrap();
        let q = para(&crate::Session::open(&out).unwrap(), true);
        assert_eq!(q.text, new, "in logical order");
        let after = drawn(&out);
        assert!(!after.is_empty() && after.iter().all(|g| !g.2), "in the file's font: {after:?}");
    }

    #[test]
    fn a_right_to_left_edit_from_an_older_recovery_file_redraws_as_saved() {
        let path = plex_page("text-own-recovery.pdf", &format!("{} {}", page_words(), bayt()), 0.0, "", |_, _| {});
        let mut s = crate::Session::open(&path).unwrap();
        let p = para(&s, true);
        let new = format!("{} {} {}", page_word(1), page_word(0), bayt());
        s.set_paragraph_text(0, &p.id, &new).unwrap();
        let json = serde_json::to_string(&s.recovery().unwrap()).unwrap();
        assert!(json.contains("\"rtl_own\":true"));
        let drawn_after = |json: &str, name: &str| {
            let mut t = crate::Session::open(&path).unwrap();
            t.restore(serde_json::from_str(json).unwrap()).unwrap();
            let out = path.with_file_name(name);
            t.save(&out).unwrap();
            assert_eq!(para(&crate::Session::open(&out).unwrap(), true).text, new);
            drawn(&out)
        };
        let now = drawn_after(&json, "text-own-recovery-now.pdf");
        assert!(!now.is_empty() && now.iter().all(|g| !g.2), "made now: in the file's font {now:?}");
        // Stage 3 and 4 files have no marker: the edit was set installed.
        let old = json.replace("\"rtl_own\":true,", "").replace(",\"rtl_own\":true", "");
        assert!(!old.contains("rtl_own"));
        let then = drawn_after(&old, "text-own-recovery-old.pdf");
        assert!(!then.is_empty() && then.iter().all(|g| g.2), "as saved: installed {then:?}");
    }

    #[test]
    fn an_uninstalled_fonts_family_does_not_change_when_other_words_change_font() {
        // The file's font is named as one that is not installed, so its
        // family is a guess among the installed Naskh fonts.
        let named = |_: &mut String, fonts: &mut [(String, edits_text::PdfFont)]| {
            for (_, f) in fonts.iter_mut() {
                f.base_font = "ABCDEF+NotoNaskhArabic-Regular".into();
            }
        };
        let text = format!("{} {} {}", page_words(), bayt(), page_words());
        let path = plex_page("text-own-family.pdf", &text, 0.0, "", named);
        let mut s = crate::Session::open(&path).unwrap();
        let p = para(&s, true);
        let before = p.style.family.clone();
        // Two words the forms cannot set fall back to an installed face,
        // narrower or wider than the file's: the line's width changes.
        let unseen = vec![unseen_word(); 8].join(" ");
        let new = format!("{unseen} {} {}", page_words(), page_words());
        s.set_paragraph_text(0, &p.id, &new).unwrap();
        let out = path.with_file_name("text-own-family-saved.pdf");
        s.save(&out).unwrap();
        let q = para(&crate::Session::open(&out).unwrap(), true);
        assert_eq!(q.text, new);
        let own: Vec<&str> = q
            .spans
            .iter()
            .filter(|sp| sp.look.pdf_font.contains("NotoNaskh"))
            .map(|sp| sp.look.family.as_str())
            .collect();
        assert!(!own.is_empty());
        assert!(own.iter().all(|f| *f == before), "{before} -> {own:?}");
    }

    #[test]
    fn an_uninstalled_font_reads_as_one_family_however_wide_its_lines_set() {
        // One font named as one not installed, in a short line and in
        // justified lines whose gaps are stretched far.
        let style = |align| edits_text::Style {
            font: edits_text::DEFAULT_FONT,
            size: 12.0,
            line_height: 1.5,
            align,
            rtl: Some(true),
            indent: 0.0,
        };
        let short = edits_text::layout_runs(&page_words(), &[], &style(edits_text::Align::Right), 0.0);
        let long = vec![page_words(); 6].join(" ");
        let wide = edits_text::layout_runs(&long, &[], &style(edits_text::Align::Justify), 400.0);
        let paints = [edits_text::paint([0.0; 3])];
        let blocks = [(&short, 400.0, 720.0, short.width, &paints[..]), (&wide, 100.0, 600.0, 400.0, &paints[..])];
        let (ops, mut fonts) = edits_text::pdf_text_fonts(&[&blocks[..]], "F");
        for (_, f) in fonts.iter_mut() {
            f.base_font = "ABCDEF+NotoNaskhArabic-Regular".into();
        }
        let path = temp("text-own-family-wide.pdf", &pdf_of(&ops[0], &fonts));
        let s = crate::Session::open(&path).unwrap();
        let ps: Vec<Paragraph> = s.paragraphs(0).unwrap().into_iter().filter(|p| p.style.rtl).collect();
        assert!(ps.len() >= 2, "{}", ps.len());
        let families: Vec<&str> = ps.iter().map(|p| p.style.family.as_str()).collect();
        assert!(families.iter().all(|f| *f == families[0]), "{families:?}");
    }

    #[test]
    fn typing_inside_a_word_changes_its_neighbours_forms() {
        use crate::textedit::fonts::forms::Form;
        let path = plex_page("text-own-typing.pdf", &format!("{} {}", page_words(), bayt()), 0.0, "", |_, _| {});
        let s = crate::Session::open(&path).unwrap();
        let p = para(&s, true);
        // Beh typed after the first beh: beh initial, beh medial, yeh, teh.
        let word = ar(&[0x628, 0x628, 0x64A, 0x62A]);
        let new = format!("{} {word}", page_words());
        let (e, owns) = own_edit(&s, &p, &new);
        let forms = owns.values().find_map(|o| o.forms.clone()).expect("forms learned");
        let code = |c: u32, f: Form| forms.entry(char::from_u32(c).unwrap(), f).expect("learned").glyphs[0].code;
        let set = s.set_block(&page_content(&s.base, 0).unwrap(), &e, &owns, &mut || [true; 2]);
        let (_, codes) = own_word(&set, &word);
        let want = [
            code(0x62A, Form::Final),
            code(0x64A, Form::Medial),
            code(0x628, Form::Medial),
            code(0x628, Form::Initial),
        ];
        assert_eq!(codes, want, "left to right: teh final, yeh and beh medial, beh initial");
        assert_ne!(code(0x628, Form::Medial), code(0x628, Form::Initial), "the forms differ");
    }

    #[test]
    fn a_latin_word_and_digits_in_an_arabic_line_keep_their_order() {
        let path = plex_page("text-own-mixed.pdf", &page_words(), 0.0, "abc 123", |_, _| {});
        let mut s = crate::Session::open(&path).unwrap();
        let p = para(&s, true);
        let new = format!("{} abc {} 123 {}", page_word(0), page_word(1), page_word(2));
        let (_, set) = s.block_for(0, &p.id, &new, None, |_| {});
        let at = |w: &str| own_word(&set, w).0;
        let xs = [at(&page_word(0)), at("abc"), at(&page_word(1)), at("123"), at(&page_word(2))];
        assert!(xs.windows(2).all(|w| w[0] > w[1]), "right to left by word: {xs:?}");
        let own = own_lines(&set)[0].words[0].1.pieces.iter().find_map(|(_, p)| match p {
            crate::textedit::breaks::Piece::Own { look, .. } => Some(*look),
            _ => None,
        });
        assert!(own.is_some());
        let c = page_content(&s.base, 0).unwrap();
        let o = s.read_owns(&mut OwnFonts::new(&c), &s.edit_of(0, &p.id, Some(&new), None).unwrap().0[0]);
        let o = o.values().next().unwrap();
        let chars = |t: &str| t.chars().map(|ch| o.chars[&ch]).collect::<Vec<_>>();
        assert_eq!(own_word(&set, "abc").1, chars("abc"), "left to right inside");
        assert_eq!(own_word(&set, "123").1, chars("123"));
        s.set_paragraph_text(0, &p.id, &new).unwrap();
        let out = path.with_file_name("text-own-mixed-saved.pdf");
        s.save(&out).unwrap();
        assert_eq!(para(&crate::Session::open(&out).unwrap(), true).text, new);
    }

    #[test]
    fn a_number_with_an_arabic_comma_keeps_the_comma_on_its_left() {
        let comma = '\u{60C}';
        let path = plex_page("text-own-comma.pdf", &format!("{}{comma}", page_words()), 0.0, "2026", |_, _| {});
        let mut s = crate::Session::open(&path).unwrap();
        let p = para(&s, true);
        let word = format!("2026{comma}");
        let new = format!("{} {word} {}", page_word(0), page_word(1));
        let (e, owns) = own_edit(&s, &p, &new);
        let o = owns.values().next().unwrap().clone();
        let set = s.set_block(&page_content(&s.base, 0).unwrap(), &e, &owns, &mut || [true; 2]);
        let codes = |t: &str| t.chars().map(|ch| o.chars[&ch]).collect::<Vec<_>>();
        let want: Vec<u32> = codes(&comma.to_string()).into_iter().chain(codes("2026")).collect();
        assert_eq!(own_word(&set, &word).1, want, "the comma reads after the number: on its left");
        s.set_paragraph_text(0, &p.id, &new).unwrap();
        let out = path.with_file_name("text-own-comma-saved.pdf");
        s.save(&out).unwrap();
        assert_eq!(para(&crate::Session::open(&out).unwrap(), true).text, new);
    }

    #[test]
    fn brackets_in_an_arabic_line_are_mirrored() {
        let path = plex_page("text-own-brackets.pdf", &page_words(), 0.0, "(abc)", |_, _| {});
        let mut s = crate::Session::open(&path).unwrap();
        let p = para(&s, true);
        let word = format!("({})", page_word(1));
        let new = format!("{} {word} {}", page_word(0), page_word(2));
        let (e, owns) = own_edit(&s, &p, &new);
        let o = owns.values().next().unwrap().clone();
        let set = s.set_block(&page_content(&s.base, 0).unwrap(), &e, &owns, &mut || [true; 2]);
        let (_, codes) = own_word(&set, &word);
        // Logical ")" ends the word at the left, drawn as "(".
        assert_eq!(codes.first(), Some(&o.chars[&'(']), "{codes:?}");
        assert_eq!(codes.last(), Some(&o.chars[&')']), "{codes:?}");
        s.set_paragraph_text(0, &p.id, &new).unwrap();
        let out = path.with_file_name("text-own-brackets-saved.pdf");
        s.save(&out).unwrap();
        assert_eq!(para(&crate::Session::open(&out).unwrap(), true).text, new);
    }

    #[test]
    fn several_arabic_words_in_a_latin_own_line_are_in_bidi_order() {
        let path = plex_page("text-own-ltr-arabic.pdf", &page_words(), 0.0, "abc def ghi", |_, _| {});
        let mut s = crate::Session::open(&path).unwrap();
        let p = para(&s, false);
        // Kitab and yabit: fewer Arabic letters than Latin, so the line
        // still reads left to right.
        let new = format!("abc {} {} def ghi", page_word(0), page_word(2));
        let (_, set) = s.block_for(0, &p.id, &new, None, |_| {});
        let at = |w: &str| own_word(&set, w).0;
        let xs = [at("abc"), at(&page_word(2)), at(&page_word(0)), at("def"), at("ghi")];
        assert!(xs.windows(2).all(|w| w[0] < w[1]), "abc, then the Arabic right to left, then def: {xs:?}");
        s.set_paragraph_text(0, &p.id, &new).unwrap();
        let out = path.with_file_name("text-own-ltr-arabic-saved.pdf");
        s.save(&out).unwrap();
        let q = crate::Session::open(&out).unwrap().paragraphs(0).unwrap();
        assert!(q.iter().any(|q| q.text == new && !q.style.rtl), "{:?}", q.iter().map(|q| &q.text).collect::<Vec<_>>());
    }

    /// A Plex page as `plex_page` makes it, with "abc." below, whose map
    /// names the period's glyph (it draws ink) a space; `no_space` also
    /// takes the real space out of the map and off the page (the gaps part
    /// the words). The page and the period's code.
    fn inked_space_page(name: &str, no_space: bool) -> (std::path::PathBuf, u32) {
        let mut dot = 0;
        let path = plex_page(name, &page_words(), 0.0, "abc.", |ops, fonts| {
            let map = String::from_utf8(fonts[0].1.to_unicode.clone()).unwrap();
            let line = map.lines().find(|l| l.ends_with("<002E>")).expect("a period").to_string();
            let code = line.split(' ').next().unwrap().to_string();
            dot = u32::from_str_radix(code.trim_matches(['<', '>']), 16).unwrap();
            let mut map = map.replace(&line, &format!("{code} <0020>"));
            if no_space {
                let space = map.lines().find(|l| l.ends_with("<0020>") && !l.starts_with(&code)).expect("a space");
                let drawn = format!("{} Tj", space.split(' ').next().unwrap());
                *ops = ops.lines().filter(|l| !l.ends_with(&drawn)).map(|l| format!("{l}\n")).collect();
                map = map.replace(&format!("{space}\n"), "");
            }
            fonts[0].1.to_unicode = map.into_bytes();
        });
        (path, dot)
    }

    /// Every code drawn above y 600 (the right-to-left paragraph), blank or not.
    fn codes_drawn(path: &std::path::Path) -> Vec<u32> {
        let f = PdfFile::open(FileSource::open(path).unwrap()).unwrap();
        let c = page_content(&f, 0).unwrap();
        c.runs().flat_map(|r| r.glyphs.iter().filter(|g| g.y > 600.0).map(|g| g.code).collect::<Vec<_>>()).collect()
    }

    #[test]
    fn a_code_mapped_to_space_that_draws_ink_is_never_the_space() {
        let (path, dot) = inked_space_page("text-own-inked-space.pdf", false);
        let mut s = crate::Session::open(&path).unwrap();
        let p = para(&s, true);
        let (_, owns) = own_edit(&s, &p, &p.text);
        let o = owns.values().next().expect("the file's font").clone();
        assert_ne!(o.chars.get(&' '), Some(&dot), "the period's glyph is no space");
        let space = o.space.expect("the font's blank space");
        assert_ne!(space, dot);
        s.set_paragraph_forced(0, &p.id).unwrap();
        let out = path.with_file_name("text-own-inked-space-saved.pdf");
        s.save(&out).unwrap();
        let codes = codes_drawn(&out);
        assert!(!codes.contains(&dot), "no ink in the gaps: {codes:?}");
        assert!(codes.contains(&space), "the gaps take the blank space: {codes:?}");
        assert_eq!(para(&crate::Session::open(&out).unwrap(), true).text, p.text);
    }

    #[test]
    fn with_no_blank_space_code_word_gaps_draw_nothing() {
        let (path, dot) = inked_space_page("text-own-no-space.pdf", true);
        let mut s = crate::Session::open(&path).unwrap();
        let p = para(&s, true);
        let (_, owns) = own_edit(&s, &p, &p.text);
        let o = owns.values().next().expect("the file's font").clone();
        assert_eq!(o.space, None, "no code draws a blank space");
        s.set_paragraph_forced(0, &p.id).unwrap();
        let out = path.with_file_name("text-own-no-space-saved.pdf");
        s.save(&out).unwrap();
        let codes = codes_drawn(&out);
        assert!(!codes.is_empty() && !codes.contains(&dot), "no ink in the gaps: {codes:?}");
        assert_eq!(para(&crate::Session::open(&out).unwrap(), true).text, p.text);
    }

    #[test]
    fn actual_text_wraps_only_words_that_would_read_wrong() {
        // Salam's lam-alef mapped to lam alone, as some files map it; the
        // page names it with /ActualText, as Chrome does.
        let salam = ar(&[0x633, 0x644, 0x627, 0x645]);
        let path = plex_page("text-own-actual.pdf", &format!("{} {salam}", page_words()), 0.0, "", |ops, fonts| {
            let map = String::from_utf8(fonts[0].1.to_unicode.clone()).unwrap();
            let line = map.lines().find(|l| l.ends_with("<06440627>")).expect("a lam-alef");
            let code = line.split(' ').next().unwrap().to_string();
            fonts[0].1.to_unicode = map.replace(line, &format!("{code} <0644>")).into_bytes();
            let drawn = format!("{code} Tj");
            assert!(ops.contains(&drawn), "{ops}");
            *ops = ops.replace(&drawn, &format!("/Span <</ActualText <FEFF06440627>>> BDC {code} Tj EMC"));
        });
        let s = crate::Session::open(&path).unwrap();
        let p = para(&s, true);
        assert!(p.text.ends_with(&salam), "{:?}", p.text);
        let new = format!("{salam} {} {salam}", page_word(0));
        let (e, _) = own_edit(&s, &p, &new);
        let e = TextEdit { force: true, ..e };
        let (ops, blocks) = written(&s, &e);
        assert!(blocks.is_empty(), "nothing falls back: {blocks}");
        let wrapped = "/Span <</ActualText <FEFF0633064406270645>>> BDC";
        assert_eq!(ops.matches("BDC").count(), 2, "{ops}");
        assert_eq!(ops.matches(wrapped).count(), 2, "{ops}");
        assert_eq!(ops.matches("EMC").count(), 2, "{ops}");
    }

    #[test]
    fn right_to_left_lines_start_at_the_right_edge() {
        let text = (0..4).map(|_| page_words()).collect::<Vec<_>>().join(" ");
        let path = plex_page("text-own-right-edge.pdf", &text, 130.0, "", |_, _| {});
        let s = crate::Session::open(&path).unwrap();
        let p = para(&s, true);
        assert!(p.lines.len() > 2, "{:?}", p.lines);
        let (e, set) = s.block_for(0, &p.id, &p.text, None, |e| e.force = true);
        let lines = own_lines(&set);
        assert!(lines.len() > 2);
        for (k, l) in lines.iter().enumerate() {
            assert!(l.rtl);
            let (x, w) = &l.words[0];
            let indent = if k == 0 { e.style.indent } else { 0.0 };
            let right = e.style.x + e.style.width - indent;
            assert!((x + w.width - right).abs() < 0.01, "line {k}: {} against {right}", x + w.width);
            assert!(l.words.iter().all(|(wx, _)| *wx <= *x + 0.01), "the first word is rightmost");
        }
    }

    #[test]
    fn invisible_bidi_marks_in_a_word_need_no_glyph() {
        let (s, p) = arabic_session("text-own-bidi-marks.pdf", &page_words());
        let kitab = page_word(0);
        for mark in ['\u{200E}', '\u{200F}', '\u{61C}'] {
            let cut = kitab.char_indices().nth(2).unwrap().0;
            let marked = format!("{}{mark}{}", &kitab[..cut], &kitab[cut..]);
            let new = format!("{} {marked} {}", page_word(1), page_word(2));
            let (e, owns) = own_edit(&s, &p, &new);
            let own = main_own(&owns, &e).expect("the own path");
            let plain = own.shape(&kitab).expect("shaped");
            let with = own.shape(&marked).expect("shaped with the mark");
            let codes = |sh: &crate::textedit::fonts::own::OwnShaped| {
                sh.shaped.glyphs.iter().map(|g| g.code).collect::<Vec<_>>()
            };
            assert_eq!(codes(&with), codes(&plain), "the mark has no glyph");
            assert!(with.shaped.edges.iter().all(|e| marked.is_char_boundary(e.0) && e.0 < marked.len()));
            let set = s.set_block(&page_content(&s.base, 0).unwrap(), &e, &owns, &mut || [true; 2]);
            assert_eq!(own_word(&set, &marked).1, codes(&plain), "written without a glyph for it");
            assert!(own_lines(&set)[0].text.contains(mark), "kept in the text");
        }
    }

    #[test]
    fn kerns_go_only_between_letter_bodies() {
        use crate::textedit::breaks::{Looks, Piece, shaped_piece};
        use crate::textedit::fonts::forms::{Shaped, ShapedGlyph};
        use crate::textedit::fonts::own::OwnShaped;
        let (s, p) = arabic_session("text-own-kerns.pdf", &page_words());
        let (e, owns) = own_edit(&s, &p, &p.text.clone());
        let own = owns.values().next().unwrap().clone();
        let (a, b, m) = (1u32, 2u32, 3u32);
        // Body a, its mark m, then body b; and b right after a.
        let g = |code, x, body| ShapedGlyph { code, x, y: 0.0, body };
        let with_mark = Shaped {
            glyphs: vec![g(a, 0.0, true), g(m, 0.1, false), g(b, 0.5, true)],
            advance: 1.0,
            edges: Vec::new(),
        };
        let kerned = own_with(&own, |o| {
            o.kerns.insert((a, b), 0.1);
            o.kerns.insert((a, m), 0.3);
            o.kerns.insert((m, b), 0.3);
        });
        let look = look_of_style(&e.style);
        let fonts = [FontResolver::for_look(Some(kerned.clone()), &look, &p.text)];
        let looks = [look];
        let set = Looks { looks: &looks, fonts: &fonts, rtl: true };
        let sh = OwnShaped { shaped: with_mark, reads_back: true };
        let (piece, width) = shaped_piece(&sh, "ab", &|x| x.min(2), &kerned, &set, 0, (0.0, 0), &mut Vec::new());
        let Piece::Own { glyphs, .. } = piece else { panic!() };
        let size = e.style.size;
        assert_eq!(glyphs[0].x, 0.0);
        assert!((glyphs[1].x - 0.1 * size).abs() < 1e-4, "the mark does not move: {glyphs:?}");
        assert!((glyphs[2].x - 0.6 * size).abs() < 1e-4, "b moves by a's kern with it: {glyphs:?}");
        assert_eq!((glyphs[0].kern, glyphs[1].kern), (0.1, 0.0), "the kern is a's, before b");
        assert!((width - 1.1 * size).abs() < 1e-4);
    }
}
