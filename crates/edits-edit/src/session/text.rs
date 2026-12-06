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
use crate::textedit::breaks::{local_lines, own_layout};
use crate::textedit::fonts::own::{OWN_SHARE, OwnFont, OwnFonts, own_share};
use crate::textedit::fonts::{FaceRef, FontResolver};
use crate::textedit::group::{self, GroupOverride};
use crate::textedit::read::read_paragraphs;
use crate::textedit::spans::{self, RunLook, Span, byte_to_utf16, look_of_style, utf16_to_byte};
use crate::textedit::write::{Block, SetBlock, SetLines, block_ops, font_prefix};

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
    /// The block is open for typing (`Session::open_live`): its lines are
    /// taken off the page and nothing is drawn in their place.
    #[serde(skip)]
    pub(super) hole: bool,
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
    /// well as the block (a size scales every span's size and rise).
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
                if patch.size.is_some() && (k - 1.0).abs() > 1e-6 {
                    // The block's size changed: every span's size and rise scale with it.
                    l.size = (s.look.size * k * 1000.0).round() / 1000.0;
                    l.rise = (s.look.rise * k * 1000.0).round() / 1000.0;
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
        }
        e.spans = if spans.is_empty() { spans } else { spans::merge(spans) };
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
        s
    }
}

/// About how far above the baseline a line's tallest letters reach, as a
/// share of the size: a new size keeps the paragraph's top in place.
const ASCENT: f32 = 0.75;

/// Edit `e` may be set in the file's own font: the face is the one the file
/// has, the block reads left to right and it is not a scan.
fn may_own(e: &TextEdit) -> bool {
    let same_face = e
        .orig_style
        .as_ref()
        .is_none_or(|o| o.family == e.style.family && o.bold == e.style.bold && o.italic == e.style.italic);
    // Right to left, letters join by shaping: a file's subset has no
    // shaping rules, and its map often names one letter for all its
    // forms. The installed font is used.
    same_face && !e.style.rtl && e.scan.is_none()
}

/// Text compared line by line: runs of white space as one space.
fn squash(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The letters of edit `e` set in a face other than its first one (see
/// `Session::fallback_fonts`), from its fallback chain and own font.
pub(super) fn subs_of(fonts: &FontResolver, own: &Option<Arc<OwnFont>>, e: &TextEdit) -> Vec<Substitution> {
    let mut subs = fonts.substitutions(&e.text);
    if own.is_none() {
        subs.retain(|s| !s.family.eq_ignore_ascii_case(&e.style.family));
    }
    subs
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
    /// (and spaces) is set in it; other text in `style.family`.
    pub own_chars: Option<String>,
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

    /// The paragraphs on the page at `index`, with the text edited so far.
    pub fn paragraphs(&self, index: u32) -> Result<Vec<Paragraph>, EditError> {
        let (n, list) = self.base_page_of(index)?;
        let c = page_content(&self.base, n)?;
        let lay = self.grouped(index, &c);
        let edits = self.text_list(list);
        let mut fonts = OwnFonts::new(&c);
        let mut out: Vec<Paragraph> = read_paragraphs(&c, &lay)
            .into_iter()
            .map(|(mut p, _)| {
                p.own_chars = p.style.own.and_then(|k| fonts.get(&self.base, k)).map(|o| {
                    let mut v: Vec<char> = o.chars.keys().copied().collect();
                    v.sort_unstable();
                    v.into_iter().collect()
                });
                if let Some(e) = edits.iter().find(|e| e.id == p.id) {
                    if p.style.family != e.style.family {
                        p.substitute = None;
                    }
                    p.text = e.text.clone();
                    p.style = e.style.clone();
                    (p.spans, p.mixed) = span_views(&e.text, &e.spans_or_style());
                    p.edited = true;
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
        self.checked(&[index])?;
        let (edits, at, before) = self.edit_of(index, id, text, style)?;
        if edits[at] == before {
            return Ok(());
        }
        self.text_lists.push(Arc::new(edits));
        let mut order = self.order().to_vec();
        order[index as usize].text = Some(self.text_lists.len() as u32 - 1);
        self.set_order(order)?;
        Ok(())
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
        let (fonts, own) = self.resolver_for(&mut OwnFonts::new(&c), e);
        Ok(subs_of(&fonts, &own, e))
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
                    hole: false,
                });
                edits.len() - 1
            }
        };
        let before = edits[at].clone();
        edits[at] = before.with(text, style);
        Ok((edits, at, before))
    }

    /// The fallback chain for edit `e`, and the file's own font when the
    /// edit is set in it. The own path is taken when the font can be used,
    /// the face is the one the file has, the block reads left to right, it
    /// is not a scan, and the font sets at least `OWN_SHARE` of the new
    /// text; then only the letters it lacks fall back. Otherwise the
    /// installed path sets the whole block. The only place that chooses.
    fn resolver_for(&self, own_fonts: &mut OwnFonts, e: &TextEdit) -> (FontResolver, Option<Arc<OwnFont>>) {
        self.resolver_with(self.own_font(own_fonts, e), e)
    }

    /// The file's font edit `e` was drawn in, read only when the own path
    /// may take it (`resolver_with` decides).
    fn own_font(&self, own_fonts: &mut OwnFonts, e: &TextEdit) -> Option<Arc<OwnFont>> {
        e.style.own.filter(|_| may_own(e)).and_then(|k| own_fonts.get(&self.base, k))
    }

    /// `resolver_for` with the edit's own font already read.
    fn resolver_with(&self, own: Option<Arc<OwnFont>>, e: &TextEdit) -> (FontResolver, Option<Arc<OwnFont>>) {
        let own = own.filter(|o| may_own(e) && own_share(o, &e.text) >= OWN_SHARE);
        (FontResolver::for_block(own.clone(), &e.style, &e.text), own)
    }

    /// Sets edit `e`'s lines as the page writer writes them. `own` is the
    /// file's font the edit was drawn in (`own_font`); `reach` gives a
    /// one-line block's `Reach::stopped`, asked only when the block would
    /// grow.
    pub(super) fn set_block(
        &self,
        _c: &PageContent,
        e: &TextEdit,
        own: Option<Arc<OwnFont>>,
        reach: &mut dyn FnMut() -> [bool; 2],
    ) -> SetBlock {
        // On a scan every line is written again, over its cover.
        let restyled = e.restyled() || e.scan.is_some();
        let (fonts, own) = self.resolver_with(own, e);
        // The file's own lines must fit again in the installed face,
        // which may set wider than the file's: grown on the side the
        // text is not lined up on.
        let (x, width) = {
            let mut width = e.style.width.max(1.0);
            if own.is_none() {
                let style = e.style.text_style();
                for (k, o) in e.lines.iter().enumerate() {
                    let natural = edits_text::layout_with(o.text.trim(), &style, 0.0).width;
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
        let fixed = if restyled { None } else { local_lines(e) };
        let installed = |fixed: Option<&[String]>| {
            let style = e.style.text_style();
            // The chain's pieces not in the paragraph's face; the
            // rest is set as before (its face, then Plex).
            let spans = |text: &str| -> Vec<edits_text::FontSpan> {
                fonts
                    .runs(text)
                    .into_iter()
                    .filter_map(|run| match fonts.face(run.source) {
                        FaceRef::Face { id, .. } if run.source != 0 && (id != style.font || run.scale != 1.0) => {
                            Some(edits_text::FontSpan {
                                range: run.range,
                                font: id,
                                scale: run.scale,
                                rise: 0.0,
                                look: 0,
                            })
                        }
                        _ => None,
                    })
                    .collect()
            };
            if let Some(fx) = fixed {
                let text = fx.join("\n");
                let mut lay = edits_text::layout_runs(&text, &spans(&text), &style, width);
                if lay.lines.len() == fx.len() {
                    for (k, line) in lay.lines.iter_mut().enumerate() {
                        line.first = k == 0 || e.lines.get(k - 1).is_some_and(|o| o.forced);
                        line.last = k + 1 == fx.len() || e.lines.get(k).is_some_and(|o| o.forced);
                    }
                    return lay;
                }
            }
            edits_text::layout_runs(&e.text, &spans(&e.text), &style, width)
        };
        let lines = match &own {
            Some(o) => {
                let layout = |fx| own_layout(&e.text, &e.style, o, &fonts, &e.lines, fx);
                match fixed.as_deref().and_then(|fx| layout(Some(fx))) {
                    Some(lines) => SetLines::Own(lines),
                    None => SetLines::Own(layout(None).unwrap_or_default()),
                }
            }
            None => SetLines::Installed(installed(fixed.as_deref())),
        };
        let texts: Vec<String> = match &lines {
            // In reading order (glyphs are in visual order).
            SetLines::Installed(lay) => lay
                .lines
                .iter()
                .map(|l| {
                    let units: Vec<String> =
                        l.glyphs.iter().filter(|g| !g.text.is_empty()).map(|g| g.text.clone()).collect();
                    crate::content::layout::reading_order(&units)
                })
                .collect(),
            SetLines::Own(own_lines) => own_lines.iter().map(|l| l.text.clone()).collect(),
        };
        let kept: Vec<bool> = (0..texts.len())
            .map(|k| !restyled && e.lines.get(k).zip(texts.get(k)).is_some_and(|(o, t)| squash(&o.text) == squash(t)))
            .collect();
        // Each changed line on the original line's baseline; with a
        // new size, every line from the first.
        let resized = e.scan.is_some() || e.orig_style.as_ref().is_some_and(|o| (o.size - e.style.size).abs() > 1e-3);
        let baselines = (0..texts.len())
            .map(|k| match e.lines.get(k) {
                _ if resized => e.style.baseline - k as f32 * e.style.spacing,
                Some(o) => o.baseline,
                None => {
                    let last = e.lines.last().map_or(e.style.baseline, |o| o.baseline);
                    last - (k + 1 - e.lines.len()) as f32 * e.style.spacing
                }
            })
            .collect();
        SetBlock { lines, texts, baselines, kept, x, width, own, fonts }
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
        let own = self.own_font(&mut OwnFonts::new(&c), &e);
        let set = self.set_block(&c, &e, own, &mut || [true; 2]);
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
            let mut own_fonts = OwnFonts::new(&c);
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
                let own = self.own_font(&mut own_fonts, e);
                let mut reach = || {
                    let lay = grouped.get_or_insert_with(|| self.grouped_by(gk, Some(n), &c));
                    e.lines[0]
                        .glyphs
                        .first()
                        .and_then(|&k| group::line_of(&c, lay, k))
                        .map_or([true; 2], |i| crate::textedit::read::reach(lay, &lay.lines[i]).stopped)
                };
                let set = self.set_block(&c, e, own, &mut reach);
                let changed: Vec<usize> = (0..set.kept.len()).filter(|&k| !set.kept[k]).collect();
                let (ops, pieces) = block_ops(&set, &e.style, &changed);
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
        let paints: Vec<Vec<[String; 1]>> =
            texts.iter().map(|(_, b, _, _)| b.iter().map(|(.., c)| [edits_text::paint(*c)]).collect()).collect();
        let parts: Vec<Vec<edits_text::BlockRef>> = texts
            .iter()
            .zip(&paints)
            .map(|((_, b, _, _), ps)| b.iter().zip(ps).map(|((l, x, t, w, _), p)| (l, *x, *t, *w, &p[..])).collect())
            .collect();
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::tests::{HELV, pdf_with};
    use crate::pdf::{FileSource, PdfFile};
    use crate::session::pages::tests::temp;
    use crate::textedit::fonts::installed::{ARABIC_CLASSES, arabic_family, family_for};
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
    fn set_block_marks_kept_lines() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog.) Tj ET";
        let path = temp("text-set-block.pdf", &pdf_with(src, HELV));
        let s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let text = p.text.replace("lazy", "sleepy");
        let (edits, at, _) = s.edit_of(0, &p.id, Some(&text), None).unwrap();
        let e = &edits[at];
        let c = page_content(&s.base, 0).unwrap();
        let own = s.own_font(&mut OwnFonts::new(&c), e);
        let set = s.set_block(&c, e, own, &mut || [true; 2]);
        assert_eq!(set.kept, vec![true, false]);
        assert_eq!(set.baselines, vec![700.0, 688.0]);
        assert!(matches!(set.lines, SetLines::Own(_)));
        // Only line 2 is written.
        let (ops, pieces) = block_ops(&set, &e.style, &[1]);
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
                hole: false,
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
            hole: false,
        };
        let out = e.with(None, Some(&StylePatch { size: Some(18.0), ..Default::default() }));
        assert_eq!((out.spans[1].look.size, out.spans[1].look.rise), (11.7, 6.3));
        assert_eq!(out.spans[0].look.size, 18.0);
        assert_eq!(out.style.size, 18.0);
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
}
