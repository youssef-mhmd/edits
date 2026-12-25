//! A paragraph open for typing (M11 stage 3): the live block.
//!
//! Opening a block rebuilds the update with its lines taken off the page
//! (the hole), so the editor can draw the block over it. The live block is
//! outside the undo history and recovery: nothing is kept until the commit,
//! which is one `set_paragraph`. Any other change, undo, redo or save
//! closes it first, so the hole is never saved.

use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use super::pages::PageSlot;
use super::text::LIVE_LIST;
use super::{EditError, Session};
use crate::content::layout::GlyphRef;
use crate::content::{Element, PageContent};
use crate::report::{Excess, LayoutReport};
use crate::textedit::caret::Caret;
use crate::textedit::model::{SpanFormat, SpanView, StylePatch, Substitution, TextEdit, span_views, split_align};
use crate::textedit::preview::{SnippetBase, kept_ops, snippet_pdf};
use crate::textedit::set::{Laid, Other, OwnMap, PageText, line_boxes, over_runs, subs_of};
use crate::textedit::spans::{RunLook, Span, look_of_style, patch_look, utf16_to_byte};
use crate::textedit::write::{SetLines, block_ops, write_text};

/// The block open for typing.
pub(super) struct Live {
    /// Its page's key (its index may change while it is open).
    pub(super) key: u32,
    /// The paragraph, as `Paragraph::id` gives it.
    pub(super) id: String,
    /// The page's text edits, the open one marked `hole`.
    pub(super) list: Arc<Vec<TextEdit>>,
    /// The open edit's place in `list`.
    pub(super) at: usize,
    /// The open edit without the mark.
    pub(super) base: TextEdit,
    /// The edit as the steps so far made it.
    pub(super) cur: TextEdit,
    /// The look set at a caret with nothing chosen (byte offset into
    /// `cur.text`): text inserted exactly there takes it.
    pub(super) typing: Option<(usize, RunLook)>,
    /// What typing needs from the page, read once.
    pub(super) cache: LiveCache,
}

/// The page as the live block needs it, read when the block opens so that
/// typing never reads the page again.
pub(super) struct LiveCache {
    /// The page's content, glyphs and layout (`Reach::stopped` asked once).
    page: PageText,
    /// The objects every snippet copies.
    snippet: SnippetBase,
    /// The file's fonts the block's looks were drawn in, when they can be used.
    owns: OwnMap,
    /// What else the page draws, where grown text could run over it.
    others: Vec<Other>,
    /// The old block's bottom: only text below it counts as grown.
    old_bottom: f32,
}

/// One change of the live block: its whole new text, then a format of a
/// range of that text (UTF-16 offsets).
/// - A format over all of the text (`start == 0 && end == len`, an empty
///   text included) changes the whole block as `TextEdit::with` does.
/// - A format with `start == end` sets the typing look there and changes no
///   span; with an empty patch it is a caret move, which clears that look.
/// - Alignment is the paragraph's, whatever the range.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LiveStep {
    pub text: String,
    #[serde(default)]
    pub format: Option<SpanFormat>,
    /// The caret after the change (UTF-16 into `text`), when known: where
    /// repeated letters make the change ambiguous, it ends there.
    #[serde(default)]
    pub caret: Option<u32>,
}

impl LiveStep {
    /// A step that sets only the text.
    pub fn of(text: impl Into<String>) -> LiveStep {
        LiveStep { text: text.into(), ..Default::default() }
    }
}

impl Live {
    /// Applies `step` to the edit.
    fn step(&mut self, step: &LiveStep) {
        let text = step.text.replace("\r\n", "\n");
        if text != self.cur.text {
            let end = step.caret.filter(|_| text.len() == step.text.len()).map(|c| utf16_to_byte(&text, c));
            let typing = self.typing.take();
            self.cur = self.cur.typed(&text, end, typing.as_ref().map(|(at, l)| (*at, l)));
        }
        if let Some(f) = &step.format {
            self.format(f);
        }
    }

    /// Applies format `f` (see `LiveStep`).
    fn format(&mut self, f: &SpanFormat) {
        let typing = self.typing.take();
        let (align, rest) = split_align(&f.patch);
        if let Some(a) = &align {
            self.cur = self.cur.with(None, Some(a));
        }
        let len = self.cur.text.encode_utf16().count() as u32;
        if f.start == 0 && f.end == len {
            if rest != StylePatch::default() {
                self.cur = self.cur.with(None, Some(&rest));
            }
        } else if f.start == f.end {
            if rest != StylePatch::default() {
                let at = utf16_to_byte(&self.cur.text, f.start);
                let look = match typing {
                    Some((t, l)) if t == at => l,
                    _ => look_before(&self.cur, at),
                };
                self.typing = Some((at, patch_look(&look, &rest, self.cur.style.size)));
            }
        } else if f.start < f.end && rest != StylePatch::default() {
            self.cur = self.cur.formatted(&SpanFormat { start: f.start, end: f.end, patch: rest });
        }
    }
}

/// The look text inserted at byte `at` of `e` takes: the character's before
/// it, at the start the first character's.
fn look_before(e: &TextEdit, at: usize) -> RunLook {
    let spans = e.spans_or_style();
    let s: Option<&Span> = spans.iter().find(|s| at > 0 && s.end >= at).or(spans.first());
    s.map_or_else(|| look_of_style(&e.style), |s| s.look.clone())
}

/// The live block as set for one change: the snippet, what it covers, the
/// caret stops and the font note.
#[derive(Debug, Clone, Default)]
pub struct LiveSet {
    /// A one-page PDF of the block's operators; None when there is nothing
    /// to draw.
    pub pdf: Option<Arc<Vec<u8>>>,
    /// User space left, bottom, right, top: what to render.
    pub area: [f32; 4],
    pub caret: Caret,
    /// New lines over other content (filled by the growth tint).
    pub over: Vec<[f32; 4]>,
    pub subs: Vec<Substitution>,
    /// The text's looks, in UTF-16 offsets.
    pub spans: Vec<SpanView>,
    /// Microseconds spent setting the block and writing the snippet.
    pub set_us: u64,
    pub write_us: u64,
}

/// A block opened for typing, as the interface gets it.
#[derive(Debug, Clone, Serialize)]
pub struct LiveBlock {
    pub page: u32,
    pub id: String,
    /// Its text, in logical order.
    pub text: String,
    pub rtl: bool,
    /// The union of its lines' boxes, user space.
    pub bbox: [f32; 4],
}

/// The union of boxes that are not empty.
fn union(boxes: impl Iterator<Item = [f32; 4]>) -> Option<[f32; 4]> {
    boxes
        .filter(|b| b[2] > b[0] || b[3] > b[1])
        .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

impl Session {
    /// Opens paragraph `id` on the page at `index` for typing: the page is
    /// drawn without it until `commit_live` or `cancel_live`. Any block
    /// already open is closed first.
    pub fn open_live(&mut self, index: u32, id: &str) -> Result<(LiveBlock, super::Effect), EditError> {
        let prev = self.drop_live_key();
        let opened = self.live_of(index, id);
        let (live, block) = match opened {
            Ok(v) => v,
            Err(e) => {
                if prev.is_some() {
                    self.rebuild()?;
                }
                return Err(e);
            }
        };
        let key = live.key;
        self.live = Some(live);
        if let Err(e) = self.rebuild() {
            self.live = None;
            self.rebuild()?;
            return Err(e.into());
        }
        let mut redraw: Vec<u32> =
            prev.into_iter().chain(std::iter::once(key)).filter_map(|k| self.index_of(k)).collect();
        redraw.sort_unstable();
        redraw.dedup();
        Ok((block, super::Effect::with_redraw(redraw)))
    }

    /// The live block for paragraph `id` on the page at `index`, refused as
    /// `set_paragraph` refuses.
    fn live_of(&self, index: u32, id: &str) -> Result<(Live, LiveBlock), EditError> {
        self.checked(&[index])?;
        let (mut edits, at, base) = self.edit_of(index, id, None, None)?;
        if base.scan.is_some() {
            return Err(EditError::Pages("recognised text on a scan is corrected with set_scan_text".into()));
        }
        let key = self.key_of(index).ok_or_else(|| EditError::Pages(format!("there is no page {}", index + 1)))?;
        edits[at].hole = true;
        let bbox = self.old_box(index, id, &base)?;
        let cache = self.live_cache(index, &base, bbox)?;
        let block = LiveBlock { page: index, id: id.to_string(), text: base.text.clone(), rtl: base.style.rtl, bbox };
        let cur = base.clone();
        Ok((Live { key, id: id.to_string(), list: Arc::new(edits), at, base, cur, typing: None, cache }, block))
    }

    /// Reads what typing in edit `e` on the page at `index` needs.
    fn live_cache(&self, index: u32, e: &TextEdit, bbox: [f32; 4]) -> Result<LiveCache, EditError> {
        let page = self.page_text(index)?;
        // Read whatever the style: a later change may set it in the file's face again.
        let owns = page.owns_for(&self.base, &self.own_cache, e, true);
        let snippet = page.snippet_base(&self.base, e, &owns)?;
        let others = page.others(e, bbox, self.page_area(index));
        Ok(LiveCache { page, snippet, owns, others, old_bottom: bbox[1] })
    }

    /// The area of the page at `index` (its /MediaBox; Letter when unreadable).
    fn page_area(&self, index: u32) -> f32 {
        let boxed = self.base_page_of(index).ok().and_then(|(n, _)| {
            let pages = self.base.pages().ok()?;
            let d = super::page_dict(&self.base, *pages.get(n as usize)?).ok()?;
            let v = self.base.resolve(d.get(b"MediaBox")?).ok()?.numbers()?;
            (v.len() == 4).then(|| ((v[2] - v[0]) * (v[3] - v[1])).abs())
        });
        boxed.filter(|a| *a > 0.0).unwrap_or(612.0 * 792.0)
    }

    /// Applies `steps` to the open block in order, then sets it as the
    /// commit would (no steps: as it is) and writes the snippet: kept lines
    /// copied glyph by glyph, changed lines as the page writer writes them.
    /// Kept lines with glyphs of a font that has no name (set by an
    /// ExtGState) are set again, the one place the snippet differs from the
    /// commit.
    pub fn live_set(&mut self, steps: &[LiveStep]) -> Result<LiveSet, EditError> {
        let t0 = Instant::now();
        let mut live = self.live.take().ok_or_else(|| EditError::Pages("no paragraph is open".into()))?;
        for step in steps {
            live.step(step);
        }
        let out = self.live_snippet(&mut live, t0);
        self.live = Some(live);
        Ok(out)
    }

    /// `live` set as the commit would set it, and its snippet: kept lines
    /// are copied when every glyph's font has a name and was copied;
    /// otherwise set again.
    fn live_snippet(&self, live: &mut Live, t0: Instant) -> LiveSet {
        let e = &live.cur;
        let cache = &mut live.cache;
        let snippet = &cache.snippet;
        let layout = self.group_layout(&cache.page);
        let copied = |c: &PageContent, g: &GlyphRef| matches!(c.elements.get(g.el), Some(Element::Text(r)) if snippet.has_font(&r.font_key));
        let Laid { set, kept, changed, caret } = cache.page.lay(e, &cache.owns, &layout, copied);
        let cache = &live.cache;
        let subs = subs_of(&set, e);
        let (spans, _) = span_views(&e.text, &set.spans);
        let set_us = t0.elapsed().as_micros() as u64;

        let t1 = Instant::now();
        let chunks = block_ops(&set, &changed, &|k| cache.snippet.has_space(k));
        let (mut pages, fonts) = write_text(&[&chunks], &cache.snippet.font_prefix());
        let ops = pages.pop().unwrap_or_default();
        let mut area: Option<[f32; 4]> = None;
        let mut any = false;
        let mut grow = |b: [f32; 4]| {
            area = Some(area.map_or(b, |a| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]));
        };
        for l in &caret.lines {
            // The clusters' x range; an empty line's caret.
            let (x0, x1) = match l.clusters.first() {
                None => (l.x, l.x),
                Some(c) => {
                    any = true;
                    l.clusters.iter().fold((c[2], c[3]), |(a, b), c| (a.min(c[2]), b.max(c[3])))
                }
            };
            grow([x0, l.bottom, x1, l.top]);
        }
        // The kept glyphs' ink, which may reach past their lines' boxes.
        for g in &kept {
            if let Some(Element::Text(r)) = cache.page.content.elements.get(g.el)
                && let Some(b) = r.glyphs.get(g.g).map(|x| x.bbox)
                && b[2] > b[0]
            {
                grow(b);
            }
        }
        let pad = 0.25 * e.style.size;
        let area = area.map_or([0.0; 4], |a| [a[0] - pad, a[1] - pad, a[2] + pad, a[3] + pad]);
        let over = over_runs(&cache.others, &line_boxes(&caret), cache.old_bottom);
        let pdf = any.then(|| {
            let content = format!("{}{ops}", kept_ops(&cache.page.content, &cache.snippet, &kept));
            Arc::new(snippet_pdf(&cache.snippet, &content, &fonts))
        });
        let write_us = t1.elapsed().as_micros() as u64;
        LiveSet { pdf, area, caret, over, subs, spans, set_us, write_us }
    }
}

impl Session {
    /// Paragraph `id` on the page at `index` with `text` and `style`, set
    /// as `paragraph_set` would set it, for the agents' reports (refused as
    /// `set_paragraph` refuses): the edit as it was, as it would be, its old
    /// box, the page and the block. Nothing is copied for a snippet.
    fn report_lay(
        &self,
        index: u32,
        id: &str,
        text: Option<&str>,
        style: Option<&StylePatch>,
    ) -> Result<(TextEdit, [f32; 4], PageText, Laid), EditError> {
        self.checked(&[index])?;
        let (_, _, base) = self.edit_of(index, id, None, None)?;
        if base.scan.is_some() {
            return Err(EditError::Pages("recognised text on a scan is corrected with set_scan_text".into()));
        }
        let bbox = self.old_box(index, id, &base)?;
        let cur = base.with(text, style);
        let mut page = self.page_text(index)?;
        let owns = page.owns_for(&self.base, &self.own_cache, &cur, false);
        let layout = self.group_layout(&page);
        // As the commit keeps lines: a glyph whose font has a name.
        let named = |c: &PageContent, g: &GlyphRef| matches!(c.elements.get(g.el), Some(Element::Text(r)) if !r.font_key.is_empty());
        let laid = page.lay(&cur, &owns, &layout, named);
        Ok((cur, bbox, page, laid))
    }

    /// The union of edit `e`'s old lines' boxes; the paragraph's for lines
    /// kept by an older version, which have none.
    fn old_box(&self, index: u32, id: &str, e: &TextEdit) -> Result<[f32; 4], EditError> {
        Ok(match union(e.lines.iter().map(|l| l.bbox)) {
            Some(b) => b,
            None => self.paragraph_lines(index, id)?.map_or([0.0; 4], |(p, _)| p.bbox),
        })
    }

    /// The box (left, bottom, right, top, user space) paragraph `id` on the
    /// page at `index` would take with `text` and `style`, as `paragraph_set`
    /// would set it, its lines' ink only: for centring it (agents, M14).
    /// Reads only; the paragraph's box when it would draw nothing.
    pub fn paragraph_box(
        &self,
        index: u32,
        id: &str,
        text: Option<&str>,
        style: Option<&StylePatch>,
    ) -> Result<[f32; 4], EditError> {
        let (_, bbox, _, Laid { caret, .. }) = self.report_lay(index, id, text, style)?;
        Ok(union(line_boxes(&caret).into_iter()).unwrap_or(bbox))
    }

    /// How paragraph `id` on the page at `index` is drawn now (agents,
    /// M14): its lines' box, how many lines, whether one was broken by the
    /// width, how far it runs past the box the file gave it (down, and wider
    /// when its lines had to be set wider), and where its new lines run over
    /// other content. Reads only.
    pub fn paragraph_report(&self, index: u32, id: &str) -> Result<LayoutReport, EditError> {
        let (e, bbox, page, Laid { set, caret, .. }) = self.report_lay(index, id, None, None)?;
        let e = &e;
        let boxes = line_boxes(&caret);
        let rect = union(boxes.iter().copied()).unwrap_or([bbox[0], bbox[3], bbox[2], bbox[3]]);
        // Down: the last line's baseline below the file's last line's; wider:
        // the box the lines were set in past the paragraph's own.
        // A moved paragraph is measured from where it was moved to, and
        // whatever its lines cover counts, not only what lies below.
        let [_, dy] = e.orig_style.as_ref().map_or([0.0; 2], |o| e.style.moved_from(o));
        let moved = e.orig_style.as_ref().is_some_and(|o| o.x != e.style.x || dy.abs() > 1e-3);
        let old_last = e.lines.last().map_or(e.style.baseline, |l| l.baseline + dy);
        let new_last = set.baselines.last().copied().unwrap_or(old_last);
        let width = e.orig_style.as_ref().map_or(e.style.width, |o| o.width).max(1.0);
        let overflow = Excess::of((width, 0.0), (set.width.max(width), (old_last - new_last).max(0.0)));
        // A deleted paragraph has no lines (the caret still has one).
        let lines = if e.text.trim().is_empty() { 0 } else { caret.lines.len() };
        // The installed path's layout knows which lines end a paragraph of
        // the text; the own path's lines are only counted.
        let wrapped = match &set.lines {
            SetLines::Installed(lay) => crate::report::wrapped(lay),
            SetLines::Own { .. } => lines > e.text.split('\n').count(),
        };
        Ok(LayoutReport {
            rect,
            lines: Some(lines),
            wrapped: Some(wrapped),
            overflow,
            runs_over: over_runs(
                &page.others(e, bbox, self.page_area(index)),
                &boxes,
                if moved { f32::INFINITY } else { bbox[1] },
            ),
            ..LayoutReport::default()
        })
    }
}

impl Session {
    /// Applies `steps` to the open block (see `live_set`) and closes it:
    /// one undo step, none when nothing changed.
    pub fn commit_live(&mut self, steps: &[LiveStep]) -> Result<super::Effect, EditError> {
        let Some(mut live) = self.live.take() else {
            return Err(EditError::Pages("no paragraph is open".into()));
        };
        for step in steps {
            live.step(step);
        }
        debug_assert!(live.list.get(live.at).is_some_and(|e| e.hole && e.id == live.base.id));
        let steps_before = self.undo.len();
        let page = self.index_of(live.key);
        // The page by its key: its index is the one it has now.
        let mut r = match page {
            Some(index) => self.change_paragraph(index, &live.id, |_| Ok(live.cur.clone())),
            None => Err(EditError::Pages("the paragraph's page is gone".into())),
        };
        // Nothing pushed: the page is built again without the hole.
        if r.is_err() || self.undo.len() == steps_before {
            self.rebuild()?;
        }
        if let Ok(ref mut eff) = r
            && let Some(p) = page
        {
            eff.merge(super::Effect::with_redraw(vec![p]));
        }
        r
    }

    /// Closes the open block without a change.
    pub fn cancel_live(&mut self) -> Result<super::Effect, EditError> {
        let Some(key) = self.drop_live_key() else {
            return Ok(super::Effect::none());
        };
        self.rebuild()?;
        Ok(super::Effect::with_redraw(self.index_of(key).into_iter().collect()))
    }

    /// The page (index) of the block open for typing.
    pub fn live_page(&self) -> Option<u32> {
        self.live.as_ref().and_then(|l| self.index_of(l.key))
    }

    /// The page list with the open block's page given the live list.
    pub(super) fn live_order(&self) -> Option<Vec<PageSlot>> {
        let l = self.live.as_ref()?;
        let i = self.index_of(l.key)? as usize;
        let mut order = self.order().to_vec();
        order[i].layers.text = Some(LIVE_LIST);
        Some(order)
    }

    /// Forgets the open block and returns its page key (the caller rebuilds
    /// and includes it in `Effect::redraw`).
    pub(super) fn drop_live_key(&mut self) -> Option<u32> {
        self.live.take().map(|l| l.key)
    }

    /// Forgets the open block (for whole-file save/rewrite paths).
    pub(super) fn drop_live(&mut self) -> bool {
        self.drop_live_key().is_some()
    }

    /// Closes the open block when there is nothing else to do (undo or redo
    /// with an empty history).
    pub(super) fn closed_live(&mut self) -> Result<super::Effect, EditError> {
        let Some(key) = self.drop_live_key() else {
            return Ok(super::Effect::none());
        };
        self.rebuild()?;
        Ok(super::Effect::with_redraw(self.index_of(key).into_iter().collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::LiveSet;
    use crate::content::tests::{HELV, pdf_with};
    use crate::content::{PageContent, page_content};
    use crate::model::{Annot, Kind};
    use crate::pdf::PdfFile;
    use crate::session::pages::tests::{pages_pdf, temp};
    use crate::session::{OcrLayer, OcrWord, ScanLook, Session};

    /// The page of `a_paragraph_gets_new_text_and_the_rest_stays`: a
    /// paragraph of three lines (baselines 700, 688, 676) and a heading at 640.
    const SRC: &[u8] = b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog and runs away from) Tj T* (the farm.) Tj ET \
        BT /F1 14 Tf 72 640 Td (Heading below) Tj ET";

    type G = (String, f32, f32);

    fn glyphs_in(bytes: Vec<u8>) -> Vec<G> {
        let f = PdfFile::open(bytes).unwrap();
        let c = page_content(&f, 0).unwrap();
        c.runs().flat_map(|r| r.glyphs.iter().map(|g| (g.text.clone(), g.x, g.y))).collect()
    }

    /// The page's glyphs as readers see it: base plus update.
    fn glyphs(s: &Session) -> Vec<G> {
        let mut bytes = std::fs::read(s.path()).unwrap();
        if let Some(t) = s.tail() {
            bytes.extend_from_slice(&t);
        }
        glyphs_in(bytes)
    }

    fn heading(gs: &[G]) -> Vec<G> {
        gs.iter().filter(|g| g.2 == 640.0).cloned().collect()
    }

    /// The session on a fresh copy of the page, and the paragraph's id and text.
    fn open(name: &str) -> (Session, String, String) {
        let path = temp(&format!("{name}.pdf"), &pdf_with(SRC, HELV));
        let s = Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with("The quick")).unwrap();
        (s, p.id, p.text)
    }

    #[test]
    fn reports_and_box_match_live_without_snippet_base() {
        use crate::textedit::preview::BUILT;
        let built = || BUILT.with(std::cell::Cell::get);
        let (mut s, id, text) = open("live-report-no-snippet");
        let longer = format!("{text} and a good deal more text to set");
        let before = built();
        let report = s.paragraph_report(0, &id).unwrap();
        let bbox = s.paragraph_box(0, &id, Some(&longer), None).unwrap();
        assert_eq!(built(), before, "reports copy nothing for a snippet");
        assert_eq!(report.lines, Some(3));
        s.open_live(0, &id).unwrap();
        assert_eq!(built(), before + 1, "opening copies once");
        let set = s.live_set(&[LiveStep::of(longer.clone())]).unwrap();
        let set2 = s.live_set(&[LiveStep::of(text.clone())]).unwrap();
        assert_eq!(built(), before + 1, "typing copies nothing again");
        let live_box = super::union(crate::textedit::set::line_boxes(&set.caret).into_iter()).unwrap();
        for k in 0..4 {
            assert!((live_box[k] - bbox[k]).abs() < 0.01, "{live_box:?} {bbox:?}");
        }
        assert_eq!(set2.caret.lines.len(), 3);
    }

    #[test]
    fn a_one_line_blocks_reach_is_read_once() {
        let (s, _, _) = open("live-reach-once");
        let h = s.paragraphs(0).unwrap().into_iter().find(|p| p.text == "Heading below").unwrap();
        let (edits, at, _) = s.edit_of(0, &h.id, None, None).unwrap();
        let mut page = s.page_text(0).unwrap();
        let calls = std::cell::Cell::new(0);
        let layout = |c: &PageContent| {
            calls.set(calls.get() + 1);
            s.grouped_by(None, Some(0), c)
        };
        let a = page.reach_of(&edits[at], &layout);
        let b = page.reach_of(&edits[at], &layout);
        assert_eq!(a, b);
        assert_eq!(calls.get(), 1, "the page is laid out once");
    }

    #[test]
    fn an_open_block_leaves_a_hole() {
        let (mut s, id, text) = open("live-hole");
        let before = glyphs(&s);
        let status = s.status();
        let (live, _) = s.open_live(0, &id).unwrap();
        assert_eq!((live.page, live.id.as_str(), live.text.as_str(), live.rtl), (0, id.as_str(), text.as_str(), false));
        let [x0, y0, x1, y1] = live.bbox;
        assert!(x0 <= 72.5 && x1 > 150.0 && y0 < 676.0 && y1 > 700.0, "the block's lines: {:?}", live.bbox);
        assert_eq!(s.live_page(), Some(0));
        let after = glyphs(&s);
        assert!(after.iter().all(|g| g.2 < 650.0), "none of the paragraph's glyphs: {after:?}");
        assert_eq!(heading(&before), heading(&after), "the heading stays");
        assert_eq!(s.status(), status, "nothing to undo or save");
        assert!(s.recovery().is_none(), "nothing for recovery");
    }

    #[test]
    fn escape_restores_the_page() {
        let (mut s, id, _) = open("live-escape");
        let before = glyphs(&s);
        s.open_live(0, &id).unwrap();
        s.cancel_live().unwrap();
        assert!(s.tail().is_none());
        assert_eq!(s.live_page(), None);
        assert_eq!(glyphs(&s), before);
    }

    #[test]
    fn commit_is_one_undo_step() {
        let (mut s, id, text) = open("live-commit");
        s.open_live(0, &id).unwrap();
        s.commit_live(&[super::LiveStep::of("The quick red fox.")]).unwrap();
        assert_eq!(s.live_page(), None);
        assert!(s.paragraphs(0).unwrap().iter().any(|p| p.edited && p.text == "The quick red fox."));
        assert!(glyphs(&s).iter().any(|g| g.0 == "r" && g.2 == 700.0), "the new text is drawn");
        s.undo().unwrap();
        assert!(s.paragraphs(0).unwrap().iter().any(|p| !p.edited && p.text == text));
        assert!(!s.status().can_undo);
    }

    #[test]
    fn committing_unchanged_text_adds_nothing() {
        let (mut s, id, text) = open("live-unchanged");
        s.open_live(0, &id).unwrap();
        s.commit_live(&[super::LiveStep::of(&text)]).unwrap();
        assert!(!s.status().can_undo);
        assert!(s.tail().is_none(), "no hole left");
        assert_eq!(s.live_page(), None);
    }

    #[test]
    fn a_commit_without_an_open_block_is_an_error() {
        let (mut s, ..) = open("live-none");
        let e = s.commit_live(&[super::LiveStep::of("x")]).unwrap_err();
        assert_eq!(e.to_string(), "no paragraph is open");
    }

    #[test]
    fn saving_while_a_block_is_open_keeps_its_text() {
        let (mut s, id, _) = open("live-save");
        let before = glyphs(&s);
        s.open_live(0, &id).unwrap();
        let out = s.path().with_file_name("live-save-saved.pdf");
        s.save(&out).unwrap();
        assert_eq!(s.live_page(), None);
        assert_eq!(glyphs_in(std::fs::read(&out).unwrap()), before, "every glyph saved");
    }

    #[test]
    fn a_whole_file_save_never_writes_the_hole() {
        let (mut s, id, _) = open("live-rewrite");
        let before = glyphs(&s);
        s.open_live(0, &id).unwrap();
        let out = s.path().with_file_name("live-rewrite-saved.pdf");
        s.save_protected(&out, &crate::session::Protection::Remove).unwrap();
        assert_eq!(s.live_page(), None);
        assert_eq!(glyphs_in(std::fs::read(&out).unwrap()), before, "every glyph saved");
    }

    #[test]
    fn another_change_closes_the_block() {
        let (mut s, id, _) = open("live-other");
        let before = glyphs(&s);
        let (_, open_eff) = s.open_live(0, &id).unwrap();
        assert_eq!(open_eff.redraw, vec![0]);
        let mut a = Annot::new(0, Kind::Highlight);
        a.quads = vec![[72.0, 650.0, 150.0, 650.0, 72.0, 636.0, 150.0, 636.0]];
        a.fit_rect();
        let (_, add_eff) = s.add(a).unwrap();
        assert_eq!(s.live_page(), None);
        assert_eq!(add_eff.redraw, vec![0], "the page with the hole is drawn again");
        assert_eq!(glyphs(&s), before, "the paragraph is back");
        let mut bytes = std::fs::read(s.path()).unwrap();
        bytes.extend_from_slice(&s.tail().unwrap());
        let f = PdfFile::open(bytes).unwrap();
        let (_, _, annots) = f.page_annots(0).unwrap();
        let kinds: Vec<Kind> =
            annots.iter().filter_map(|o| Annot::from_dict(0, f.resolve(o).ok()?.as_dict()?)).map(|a| a.kind).collect();
        assert_eq!(kinds, vec![Kind::Highlight]);
        // Undo and redo close it too.
        s.open_live(0, &id).unwrap();
        s.undo().unwrap();
        assert_eq!(s.live_page(), None);
        assert_eq!(glyphs(&s), before);
    }

    #[test]
    fn a_scan_line_is_not_opened_live() {
        let path = temp("live-scan.pdf", &pages_pdf(1));
        let mut s = Session::open(&path).unwrap();
        let word = |x0: f32, x1: f32, y0: f32, y1: f32, shown: &str| OcrWord {
            quad: [[x0, y1], [x1, y1], [x1, y0], [x0, y0]],
            shown: shown.into(),
        };
        let layer =
            OcrLayer { words: vec![word(60.0, 100.0, 50.0, 70.0, "abc "), word(60.0, 90.0, 20.0, 40.0, "de ")] };
        s.set_page_text(1, vec![(0, layer)]).unwrap();
        let lines: Vec<_> = s.paragraphs(0).unwrap().into_iter().filter(|p| p.scan).collect();
        assert_eq!(lines.len(), 2);
        assert!(s.open_live(0, &lines[0].id).is_err(), "a recognised line");
        let look =
            ScanLook { paper: [1.0; 3], ink: [0.0; 3], ink_box: [62.0, 52.0, 99.0, 68.0], baseline: 56.0, tall: 9.0 };
        s.set_scan_text(0, &lines[0].id, "abd", &look).unwrap();
        let fixed = s.paragraphs(0).unwrap().into_iter().find(|p| p.scan && p.edited).unwrap();
        assert!(s.open_live(0, &fixed.id).is_err(), "a corrected line");
        assert_eq!(s.live_page(), None);
    }

    #[test]
    fn restore_closes_the_block() {
        let (mut s, id, _) = open("live-restore");
        let before = glyphs(&s);
        let mut a = Annot::new(0, Kind::Highlight);
        a.quads = vec![[72.0, 650.0, 150.0, 650.0, 72.0, 636.0, 150.0, 636.0]];
        a.fit_rect();
        s.add(a).unwrap();
        let r = s.recovery().unwrap();
        s.open_live(0, &id).unwrap();
        s.restore(r).unwrap();
        assert_eq!(s.live_page(), None);
        assert_eq!(glyphs(&s), before, "the paragraph is back");
    }

    // ---------------------------------------------------------------- the snippet

    /// A glyph's text, origin and size.
    type SG = (String, f32, f32, f32);

    /// The snippet's page as the content model reads it.
    fn snip(l: &LiveSet) -> PageContent {
        let bytes = l.pdf.as_ref().expect("a snippet").as_ref().clone();
        page_content(&PdfFile::open(bytes).unwrap(), 0).unwrap()
    }

    fn sized(c: &PageContent) -> Vec<SG> {
        c.runs().flat_map(|r| r.glyphs.iter().map(|g| (g.text.clone(), g.x, g.y, r.size))).collect()
    }

    fn near(a: &SG, b: &SG) -> bool {
        a.0 == b.0 && (a.1 - b.1).abs() <= 0.01 && (a.2 - b.2).abs() <= 0.01 && (a.3 - b.3).abs() <= 0.01
    }

    /// A PDF of `objects`, numbered from 1 (the first is the catalog).
    fn pdf_of(objects: &[String]) -> Vec<u8> {
        let mut b = b"%PDF-1.7\n".to_vec();
        let mut offs = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            offs.push(b.len());
            b.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let x = b.len();
        b.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objects.len() + 1).as_bytes());
        for o in offs {
            b.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
        }
        b.extend_from_slice(
            format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF", objects.len() + 1).as_bytes(),
        );
        b
    }

    fn stream(content: &[u8]) -> String {
        format!("<< /Length {} >>\nstream\n{}\nendstream", content.len(), String::from_utf8_lossy(content))
    }

    const TWO_LINES: &[u8] =
        b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog.) Tj ET";
    const ARABIC: &str = "\u{633}\u{644}\u{627}\u{645}";

    /// The first paragraph of `src` (Helvetica) opened live and set with
    /// `change(text)`: the session, the snippet and the new text.
    fn live_on(name: &str, src: &[u8], change: impl Fn(&str) -> String) -> (Session, LiveSet, String) {
        let path = temp(&format!("{name}.pdf"), &pdf_with(src, HELV));
        let mut s = Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        s.open_live(0, &p.id).unwrap();
        let text = change(&p.text);
        let l = s.live_set(&[super::LiveStep::of(&text)]).unwrap();
        (s, l, text)
    }

    /// The cases of `the_snippet_draws_what_the_commit_writes`.
    type Case = (&'static str, &'static [u8], Box<dyn Fn(&str) -> String>);

    fn cases() -> Vec<Case> {
        vec![
            ("live-snip-word", SRC, Box::new(|t: &str| t.replace("lazy", "sleepy"))),
            ("live-snip-reflow", SRC, Box::new(|t: &str| t.replace("quick", "quick \u{15F}ahin and very much greyer"))),
            ("live-snip-arabic", TWO_LINES, Box::new(|t: &str| t.replace("lazy", &format!("lazy {ARABIC}")))),
        ]
    }

    #[test]
    fn the_snippet_draws_what_the_commit_writes() {
        for (name, src, change) in cases() {
            let (mut s, l, text) = live_on(name, src, change);
            let shown = sized(&snip(&l));
            assert!(!shown.is_empty(), "{name}");
            s.commit_live(&[super::LiveStep::of(&text)]).unwrap();
            let out = s.path().with_file_name(format!("{name}-saved.pdf"));
            s.save(&out).unwrap();
            let saved = sized(&page_content(&PdfFile::open(std::fs::read(&out).unwrap()).unwrap(), 0).unwrap());
            for g in &shown {
                assert!(saved.iter().any(|h| near(g, h)), "{name}: {g:?} is not saved: {saved:?}");
            }
            let [x0, y0, x1, y1] = l.area;
            for g in saved.iter().filter(|g| g.1 >= x0 && g.1 <= x1 && g.2 >= y0 && g.2 <= y1) {
                assert!(shown.iter().any(|h| near(g, h)), "{name}: {g:?} is not in the snippet: {shown:?}");
            }
            if name == "live-snip-reflow" {
                assert!(shown.iter().any(|g| g.0 == "\u{15F}"), "the fallback piece: {shown:?}");
            }
            if name == "live-snip-arabic" {
                assert!(shown.iter().any(|g| g.0.chars().any(|c| ('\u{600}'..='\u{6FF}').contains(&c))), "{shown:?}");
            }
        }
    }

    #[test]
    fn caret_edges_sit_on_the_glyphs() {
        for (name, src, change) in cases() {
            let (_, l, text) = live_on(&format!("{name}-caret"), src, change);
            let units: Vec<u16> = text.encode_utf16().collect();
            let piece = |c: &[f32; 5]| String::from_utf16_lossy(&units[c[0] as usize..c[1] as usize]);
            let c = snip(&l);
            for run in c.runs() {
                for g in run.glyphs.iter().filter(|g| !g.text.trim().is_empty()) {
                    let hit = l.caret.lines.iter().flat_map(|line| line.clusters.iter()).any(|c| {
                        let odd = c[4] as u32 % 2 == 1;
                        // The cluster of the glyph's first character (a
                        // ligature holds several).
                        let p = piece(c);
                        (p.contains(g.text.as_str()) || g.text.starts_with(p.as_str()))
                            && if odd { (c[3] - (g.x + g.adv)).abs() < 0.5 } else { (c[2] - g.x).abs() < 0.5 }
                    });
                    assert!(hit, "{name}: no caret edge on {:?} at {} (+{}): {:?}", g.text, g.x, g.adv, l.caret);
                }
            }
        }
    }

    /// A right-to-left paragraph of three Arabic lines in Plex (bundled),
    /// drawn stretched by `spread` so the file's glyphs are not where the
    /// installed face would set them.
    fn arabic_pdf(spread: f32) -> Vec<u8> {
        let w = |cs: &[u32]| cs.iter().map(|&c| char::from_u32(c).unwrap()).collect::<String>();
        let (salam, kitab, madrasa, bayt, qalam, nur) = (
            w(&[0x633, 0x644, 0x627, 0x645]),
            w(&[0x643, 0x62A, 0x627, 0x628]),
            w(&[0x645, 0x62F, 0x631, 0x633, 0x629]),
            w(&[0x628, 0x64A, 0x62A]),
            w(&[0x642, 0x644, 0x645]),
            w(&[0x646, 0x648, 0x631]),
        );
        let text = format!("{salam} {kitab} {madrasa} {bayt}\n{qalam} {nur} {salam} {kitab}\n{madrasa} {bayt} {qalam}");
        let style = edits_text::Style {
            font: edits_text::DEFAULT_FONT,
            size: 12.0,
            line_height: 1.5,
            align: edits_text::Align::Right,
            rtl: Some(true),
            indent: 0.0,
        };
        let lay = edits_text::layout_with(&text, &style, 200.0);
        assert_eq!(lay.lines.len(), 3);
        let paints = [edits_text::paint([0.0; 3])];
        let blocks = [(&lay, 300.0, 712.0, 200.0, &paints[..])];
        let (ops, fonts) = edits_text::pdf_text_fonts(&[&blocks[..]], "F");
        // Stretched about the right edge (x 500).
        let content = format!("q {spread} 0 0 1 {} 0 cm\n{}Q\n", 500.0 * (1.0 - spread), ops[0]);
        crate::session::text::tests::pdf_of(&content, &fonts)
    }

    #[test]
    fn caret_stops_on_kept_lines_sit_on_the_files_glyphs() {
        let path = temp("live-arabic-kept.pdf", &arabic_pdf(1.15));
        let mut s = Session::open(&path).unwrap();
        let paras = s.paragraphs(0).unwrap();
        let nur: String = [0x646u32, 0x648, 0x631].iter().map(|&c| char::from_u32(c).unwrap()).collect();
        let p = paras.iter().find(|p| p.text.contains(&nur)).unwrap_or_else(|| panic!("{paras:?}"));
        assert!(p.style.rtl, "{:?}", p.style);
        assert_eq!(p.lines.len(), 3, "one paragraph of three lines: {paras:?}");
        s.open_live(0, &p.id).unwrap();
        let maa: String = [0x645u32, 0x627, 0x621].iter().map(|&c| char::from_u32(c).unwrap()).collect();
        let text = p.text.replace(&nur, &maa);
        let l = s.live_set(&[super::LiveStep::of(&text)]).unwrap();
        let c = snip(&l);
        // Lines 1 and 3 are the file's own glyphs.
        let kept = [p.lines[0].bbox, p.lines[2].bbox];
        let units: Vec<u16> = text.encode_utf16().collect();
        let piece = |c: &[f32; 5]| String::from_utf16_lossy(&units[c[0] as usize..c[1] as usize]);
        let mut checked = 0;
        for run in c.runs() {
            for g in run.glyphs.iter().filter(|g| !g.text.trim().is_empty()) {
                let on_kept = kept.iter().any(|b| g.y >= b[1] && g.y <= b[3]);
                let first = edits_text::script::fold_presentation(&g.text).chars().next().unwrap().to_string();
                let hit = l.caret.lines.iter().flat_map(|line| line.clusters.iter()).any(|c| {
                    let odd = c[4] as u32 % 2 == 1;
                    piece(c) == first && if odd { (c[3] - (g.x + g.adv)).abs() < 0.5 } else { (c[2] - g.x).abs() < 0.5 }
                });
                assert!(hit, "no caret edge on {:?} at {} (+{}): {:?}", g.text, g.x, g.adv, l.caret);
                if on_kept {
                    checked += 1;
                }
                let [a0, a1, a2, a3] = l.area;
                assert!(
                    g.bbox[0] >= a0 && g.bbox[2] <= a2 && g.bbox[1] >= a1 && g.bbox[3] <= a3,
                    "{:?} {:?} outside {:?}",
                    g.text,
                    g.bbox,
                    l.area
                );
            }
        }
        assert!(checked > 10, "kept glyphs checked: {checked}");
    }

    #[test]
    fn a_kept_line_keeps_its_spot_colour() {
        let content =
            b"/CS0 cs 1 scn BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog.) Tj ET";
        let path = temp(
            "live-spot.pdf",
            &pdf_of(&[
                "<< /Type /Catalog /Pages 2 0 R >>".into(),
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> /ColorSpace << /CS0 6 0 R >> >> >>".into(),
                stream(content),
                HELV.into(),
                "[/Separation /Spot /DeviceCMYK << /FunctionType 2 /Domain [0 1] /C0 [0 0 0 0] /C1 [0 1 0 0] /N 1 >>]".into(),
            ]),
        );
        let mut s = Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        s.open_live(0, &p.id).unwrap();
        let l = s.live_set(&[super::LiveStep::of(p.text.replace("lazy", "sleepy"))]).unwrap();
        let f = PdfFile::open(l.pdf.as_ref().unwrap().as_ref().clone()).unwrap();
        let c = page_content(&f, 0).unwrap();
        let first = c.runs().find(|r| r.glyphs.iter().any(|g| g.text == "q")).expect("line 1 is drawn");
        assert_eq!(first.paint.space, b"CS0".to_vec(), "{:?}", first.paint);
        assert_eq!(first.paint.args, vec![crate::pdf::Obj::Int(1)]);
        let page = f.get(f.pages().unwrap()[0]).unwrap();
        let res = page.as_dict().unwrap().get(b"Resources").and_then(|o| o.as_dict()).cloned().unwrap();
        let spaces = res.get(b"ColorSpace").and_then(|o| o.as_dict()).cloned().expect("its colour space is copied");
        let cs0 = f.resolve(spaces.get(b"CS0").unwrap()).unwrap();
        assert_eq!(cs0.as_array().and_then(|a| a.first()).cloned(), Some(crate::pdf::Obj::name("Separation")));
    }

    #[test]
    fn the_snippet_has_the_pages_boxes() {
        let path = temp(
            "live-boxes.pdf",
            &pdf_of(&[
                "<< /Type /Catalog /Pages 2 0 R >>".into(),
                "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [10 20 622 812] /CropBox [10 20 600 800] /Rotate 90 /Resources << /Font << /F1 5 0 R >> >> >>".into(),
                "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>".into(),
                stream(TWO_LINES),
                HELV.into(),
            ]),
        );
        let mut s = Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        s.open_live(0, &p.id).unwrap();
        let l = s.live_set(&[super::LiveStep::of(p.text.replace("lazy", "sleepy"))]).unwrap();
        let f = PdfFile::open(l.pdf.as_ref().unwrap().as_ref().clone()).unwrap();
        let page = f.get(f.pages().unwrap()[0]).unwrap();
        let d = page.as_dict().unwrap();
        assert_eq!(d.get(b"MediaBox").and_then(|o| o.numbers()), Some(vec![10.0, 20.0, 622.0, 812.0]));
        assert_eq!(d.get(b"CropBox").and_then(|o| o.numbers()), Some(vec![10.0, 20.0, 600.0, 800.0]));
        assert_eq!(d.get(b"Rotate").and_then(|o| o.as_int()), Some(90));
    }

    #[test]
    fn a_kept_line_without_a_font_name_is_set_again() {
        let content =
            b"BT /GS1 gs 12 TL 72 700 Td (The quick brown fox jumps over) Tj /F1 10 Tf T* (the lazy dog.) Tj ET";
        let path = temp(
            "live-gs-font.pdf",
            &pdf_of(&[
                "<< /Type /Catalog /Pages 2 0 R >>".into(),
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> /ExtGState << /GS1 << /Font [5 0 R 10] >> >> >> >>".into(),
                stream(content),
                HELV.into(),
            ]),
        );
        let mut s = Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.contains("lazy")).unwrap();
        assert!(p.text.contains("quick"), "one paragraph: {:?}", p.text);
        s.open_live(0, &p.id).unwrap();
        let l = s.live_set(&[super::LiveStep::of(p.text.replace("lazy", "sleepy"))]).unwrap();
        let text: String = sized(&snip(&l)).iter().map(|g| g.0.as_str()).collect();
        assert!(text.contains("quick") && text.contains("brown") && text.contains("sleepy"), "{text}");
    }

    #[test]
    fn a_kept_line_in_an_earlier_edits_font_keeps_it_in_the_snippet() {
        // The paragraph set in an installed Arabic face and saved: its
        // fonts are EditsE ones. A new letter on its last line needs a new
        // subset, which must not take the kept lines' font name.
        let (mut s, id, _) = open("live-two-saves");
        let words = ["\u{645}\u{631}\u{62d}\u{628}\u{627}", "\u{628}\u{643}\u{645}", "\u{641}\u{64a}"];
        let text = (0..12).map(|i| words[i % 3]).collect::<Vec<_>>().join(" ");
        s.set_paragraph_text(0, &id, &text).unwrap();
        let out = s.path().with_file_name("live-two-saves-1.pdf");
        s.save(&out).unwrap();
        let saved = sized(&page_content(&PdfFile::open(std::fs::read(&out).unwrap()).unwrap(), 0).unwrap());

        let mut s = Session::open(&out).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with(words[0])).unwrap();
        let top = saved.iter().map(|g| g.2).fold(f32::MIN, f32::max);
        assert!(saved.iter().any(|g| g.2 < top - 1.0 && g.2 > 650.0), "two lines at least: {saved:?}");
        s.open_live(0, &p.id).unwrap();
        let l = s.live_set(&[super::LiveStep::of(format!("{} \u{636}\u{638}", p.text))]).unwrap();
        let shown = sized(&snip(&l));
        let first = |gs: &[SG]| {
            let mut v: Vec<SG> = gs.iter().filter(|g| (g.2 - top).abs() < 0.01).cloned().collect();
            v.sort_by(|a, b| a.1.total_cmp(&b.1));
            v
        };
        let (a, b) = (first(&saved), first(&shown));
        assert!(!a.is_empty());
        assert_eq!(a.len(), b.len(), "{a:?}\n{b:?}");
        assert!(a.iter().zip(&b).all(|(g, h)| near(g, h)), "the kept line reads the same: {a:?}\n{b:?}");
        assert!(shown.iter().any(|g| g.0 == "\u{636}" || g.0.contains('\u{636}')), "{shown:?}");
    }

    #[test]
    fn the_snippet_of_a_protected_file_opens() {
        let (mut s, ..) = open("live-protected");
        let out = s.path().with_file_name("live-protected-locked.pdf");
        let p = crate::session::Protection::Set {
            user: "".into(),
            owner: "boss".into(),
            permissions: crate::pdf::crypt::Permissions::default(),
        };
        s.save_protected(&out, &p).unwrap();
        assert!(s.security().encrypted);
        let para = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with("The quick")).unwrap();
        s.open_live(0, &para.id).unwrap();
        let l = s.live_set(&[super::LiveStep::of(para.text.replace("lazy", "sleepy"))]).unwrap();
        let bytes = l.pdf.as_ref().unwrap();
        assert!(!bytes.windows(8).any(|w| w == b"/Encrypt"), "the snippet is not protected");
        let text: String = sized(&snip(&l)).iter().map(|g| g.0.as_str()).collect();
        assert!(text.contains("sleepy") && text.contains("quick"), "{text}");
    }

    #[test]
    fn live_set_with_no_text_draws_nothing() {
        let (mut s, id, _) = open("live-empty");
        s.open_live(0, &id).unwrap();
        let l = s.live_set(&[super::LiveStep::of("")]).unwrap();
        assert!(l.pdf.is_none());
        assert_eq!(l.caret.lines.len(), 1, "{:?}", l.caret);
        assert!(l.subs.is_empty());
    }

    #[test]
    fn live_set_reads_the_page_once() {
        let (mut s, id, text) = open("live-speed");
        s.open_live(0, &id).unwrap();
        let t = std::time::Instant::now();
        let mut typed = text.clone();
        for i in 0..50 {
            typed.push(if i % 6 == 5 { ' ' } else { 'a' });
            let l = s.live_set(&[super::LiveStep::of(&typed)]).unwrap();
            assert!(l.pdf.is_some());
        }
        let took = t.elapsed();
        assert!(took.as_secs_f32() < 2.0, "50 changes took {took:?}");
    }

    #[test]
    fn live_set_without_an_open_block_is_an_error() {
        let (mut s, ..) = open("live-set-none");
        assert_eq!(s.live_set(&[super::LiveStep::of("x")]).unwrap_err().to_string(), "no paragraph is open");
    }

    // ---------------------------------------------------------------- the growth tint

    /// Paragraph text of `n` copies.
    fn grown(text: &str, n: usize) -> String {
        vec![text; n].join(" ")
    }

    fn over_of(src: &[u8], name: &str, n: usize) -> (Vec<[f32; 4]>, f32) {
        let path = temp(&format!("{name}.pdf"), &pdf_with(src, HELV));
        let mut s = Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let (b, _) = s.open_live(0, &p.id).unwrap();
        let l = s.live_set(&[super::LiveStep::of(grown(&p.text, n))]).unwrap();
        (l.over, b.bbox[1])
    }

    #[test]
    fn text_that_grows_over_a_heading_is_tinted() {
        let (over, bottom) = over_of(SRC, "live-over-heading", 3);
        assert!(!over.is_empty());
        let c = page_content(&PdfFile::open(pdf_with(SRC, HELV)).unwrap(), 0).unwrap();
        let h = c.runs().find(|r| r.text().starts_with("Heading")).unwrap();
        let hb =
            h.glyphs.iter().filter(|g| g.bbox[2] > g.bbox[0]).fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, g| {
                [a[0].min(g.bbox[0]), a[1].min(g.bbox[1]), a[2].max(g.bbox[2]), a[3].max(g.bbox[3])]
            });
        for r in &over {
            assert!(
                r[0] >= hb[0] - 0.5 && r[1] >= hb[1] - 0.5 && r[2] <= hb[2] + 0.5 && r[3] <= hb[3] + 0.5,
                "{r:?} {hb:?}"
            );
            assert!(r[3] <= bottom + 0.01, "{r:?} below {bottom}");
        }
    }

    #[test]
    fn text_that_fits_has_no_tint() {
        let (mut s, id, text) = open("live-over-fits");
        s.open_live(0, &id).unwrap();
        let l = s.live_set(&[super::LiveStep::of(text.replace("lazy", "sleepy"))]).unwrap();
        assert!(l.over.is_empty(), "{:?}", l.over);
    }

    #[test]
    fn a_paragraph_report_says_how_far_it_ran_down_and_what_it_ran_over() {
        let (mut s, id, text) = open("live-report");
        // As the file has it: three lines from width, nothing past its box.
        let r = s.paragraph_report(0, &id).unwrap();
        assert_eq!((r.lines, r.wrapped, r.overflow), (Some(3), Some(true), None), "{r:?}");
        assert!(r.runs_over.is_empty());
        assert!((r.rect[1] - (676.0 - 2.0)).abs() < 1.0 && (r.rect[3] - 708.0).abs() < 1.0, "{:?}", r.rect);
        // Three times the text runs down over the heading at 640.
        s.set_paragraph_text(0, &id, &grown(&text, 3)).unwrap();
        let r = s.paragraph_report(0, &id).unwrap();
        let lines = r.lines.unwrap();
        assert!(lines > 3, "{r:?}");
        let down = r.overflow.and_then(|e| e.height).expect("it ran down");
        assert!((down - 12.0 * (lines - 3) as f32).abs() < 0.2, "{down} for {lines} lines");
        assert!(!r.runs_over.is_empty());
        assert!(s.live.is_none(), "reading the report opens nothing");
    }

    const PARA: &str = "BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog and runs away from) Tj T* (the farm.) Tj ET";

    #[test]
    fn a_frame_around_the_block_tints_only_its_edge() {
        let src = format!("60 600 400 120 re S {PARA}");
        let (over, _) = over_of(src.as_bytes(), "live-over-frame", 12);
        assert!(!over.is_empty());
        for r in &over {
            assert!(r[3] - r[1] <= 1.01, "{r:?}");
            assert!((r[1] - 600.0).abs() <= 1.0 || (r[3] - 600.0).abs() <= 1.0, "{r:?}");
        }
        assert!(over.iter().any(|r| (r[1] - 600.0).abs() <= 1.0 || (r[3] - 600.0).abs() <= 1.0), "{over:?}");
    }

    #[test]
    fn a_frame_whose_bottom_is_the_blocks_old_bottom_still_tints() {
        // Tight leading: the next line's top reaches the old bottom.
        let tight = PARA.replace("12 TL", "10 TL");
        let (_, bottom) = over_of(tight.as_bytes(), "live-over-edge-probe", 1);
        let src = format!("60 {bottom} 400 {} re S {tight}", 720.0 - bottom);
        let (over, _) = over_of(src.as_bytes(), "live-over-edge", 12);
        assert!(over.iter().any(|r| (r[1] - bottom).abs() <= 1.0), "{over:?} at {bottom}");
    }

    #[test]
    fn a_page_background_is_not_tinted() {
        let src = format!("0.9 g 0 0 612 792 re f 0 g {PARA}");
        let (over, _) = over_of(src.as_bytes(), "live-over-bg", 12);
        assert!(over.is_empty(), "{over:?}");
    }

    #[test]
    fn a_path_with_a_bad_box_is_not_an_other() {
        use crate::content::{Element, PathEl, Src};
        let path = |bbox: [f32; 4]| {
            Element::Path(PathEl {
                bbox,
                stroke: true,
                fill: false,
                clip: false,
                ctm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                src: Src { stream: crate::content::StreamId::Page(0), ops: 0..1 },
            })
        };
        let c = PageContent {
            elements: vec![
                path([f32::NAN, 0.0, 100.0, 100.0]),
                path([0.0, 0.0, f32::INFINITY, 100.0]),
                path([f32::MAX, f32::MAX, f32::MIN, f32::MIN]),
            ],
            ..Default::default()
        };
        let (mut s, id, _) = open("live-over-bad-box");
        s.open_live(0, &id).unwrap();
        let e = s.live.as_ref().unwrap().base.clone();
        let page = crate::textedit::set::PageText::of_content(c);
        let others = page.others(&e, [72.0, 600.0, 300.0, 710.0], 612.0 * 792.0);
        assert!(others.is_empty(), "{others:?}");
        let over = super::over_runs(&[], &[[72.0, 0.0, 300.0, 100.0]], 600.0);
        assert!(over.is_empty());
    }

    // ---------------------------------------------------------------- steps and spans

    use super::LiveStep;
    use crate::session::{SpanFormat, SpanView, StylePatch};

    fn bold() -> StylePatch {
        StylePatch { bold: Some(true), ..Default::default() }
    }

    fn fmt(text: &str, start: u32, end: u32, patch: StylePatch) -> LiveStep {
        LiveStep { text: text.into(), format: Some(SpanFormat { start, end, patch }), caret: None }
    }

    /// Each span's text and whether it is bold.
    fn looks(text: &str, spans: &[SpanView]) -> Vec<(String, bool)> {
        let units: Vec<u16> = text.encode_utf16().collect();
        spans
            .iter()
            .map(|v| (String::from_utf16_lossy(&units[v.start as usize..v.end as usize]), v.look.bold))
            .collect()
    }

    #[test]
    fn steps_apply_in_order() {
        let (mut s, id, _) = open("live-steps");
        s.open_live(0, &id).unwrap();
        let l = s.live_set(&[LiveStep::of("a b"), fmt("a b", 2, 3, bold()), LiveStep::of("a bX")]).unwrap();
        assert_eq!(looks("a bX", &l.spans), [("a ".to_string(), false), ("bX".to_string(), true)]);
        // No steps: the state as it is.
        let again = s.live_set(&[]).unwrap();
        assert_eq!(again.spans, l.spans);
    }

    #[test]
    fn a_caret_format_sets_the_typing_look() {
        let (mut s, id, _) = open("live-typing");
        s.open_live(0, &id).unwrap();
        let l = s.live_set(&[fmt("a b", 1, 1, bold()), LiveStep::of("aZ b")]).unwrap();
        assert_eq!(looks("aZ b", &l.spans), [("a".into(), false), ("Z".into(), true), (" b".into(), false)]);
        // A caret move (an empty patch) clears it.
        let l = s
            .live_set(&[fmt("a b", 1, 1, bold()), fmt("a b", 1, 1, StylePatch::default()), LiveStep::of("aZ b")])
            .unwrap();
        assert!(l.spans.iter().all(|v| !v.look.bold), "{:?}", looks("aZ b", &l.spans));
    }

    #[test]
    fn a_format_over_the_whole_text_changes_the_block() {
        let (mut s, id, _) = open("live-whole");
        s.open_live(0, &id).unwrap();
        let patch = StylePatch { align: Some("center".into()), ..bold() };
        s.live_set(&[fmt("a b", 0, 3, patch)]).unwrap();
        let cur = &s.live.as_ref().unwrap().cur;
        assert!(cur.style.bold && cur.style.align == "center", "{:?}", cur.style);
        assert!(cur.spans.iter().all(|x| x.look.bold));
        // Alignment on a range is the paragraph's; the rest takes the range.
        s.live_set(&[fmt(
            "a b",
            2,
            3,
            StylePatch { align: Some("right".into()), italic: Some(true), ..Default::default() },
        )])
        .unwrap();
        let cur = &s.live.as_ref().unwrap().cur;
        assert_eq!(cur.style.align, "right");
        assert!(!cur.style.italic);
        assert_eq!(cur.spans.iter().map(|x| x.look.italic).collect::<Vec<_>>(), [false, true]);
    }

    #[test]
    fn the_caret_tells_which_repeated_letter_went() {
        let (mut s, id, _) = open("live-caret-hint");
        s.open_live(0, &id).unwrap();
        s.live_set(&[fmt("aXXb", 1, 2, bold())]).unwrap();
        // Backspace after the bold X: the caret is at 1.
        let step = LiveStep { text: "aXb".into(), format: None, caret: Some(1) };
        let l = s.live_set(&[step]).unwrap();
        assert!(l.spans.iter().all(|v| !v.look.bold), "{:?}", looks("aXb", &l.spans));
    }

    #[test]
    fn commit_writes_the_spans() {
        let (mut s, id, _) = open("live-commit-spans");
        s.open_live(0, &id).unwrap();
        let text = "The quick red fox.";
        s.commit_live(&[LiveStep::of(text), fmt(text, 10, 13, bold())]).unwrap();
        assert!(s.status().can_undo);
        let out = s.path().with_file_name("live-commit-spans-saved.pdf");
        s.save(&out).unwrap();
        let s = Session::open(&out).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with("The quick red")).unwrap();
        let got = looks(&p.text, &p.spans);
        assert!(got.iter().any(|(t, b)| *b && t.trim() == "red"), "{got:?}");
        assert!(got.iter().filter(|(_, b)| *b).all(|(t, _)| t.trim() == "red"), "{got:?}");
    }

    #[test]
    fn an_underline_shows_in_the_snippet() {
        let (mut s, id, _) = open("live-underline");
        s.open_live(0, &id).unwrap();
        let text = "The quick red fox.";
        let on = StylePatch { underline: Some(true), ..Default::default() };
        let l = s.live_set(&[LiveStep::of(text), fmt(text, 10, 13, on)]).unwrap();
        assert!(l.spans.iter().any(|v| v.look.underline));
        let rules: Vec<[f32; 4]> = snip(&l)
            .elements
            .iter()
            .filter_map(|e| match e {
                crate::content::Element::Path(p) if p.fill && !p.stroke => Some(p.bbox),
                _ => None,
            })
            .collect();
        assert_eq!(rules.len(), 1, "{rules:?}");
        let r = rules[0];
        // Under "red" only, just below the baseline, inside the snippet's area.
        let line = &l.caret.lines.iter().find(|c| c.start <= 10 && c.end >= 13).unwrap().clusters;
        let edge = |u: u32| line.iter().find(|c| c[0] as u32 == u).copied().unwrap();
        assert!((r[0] - edge(10)[2]).abs() < 0.01 && (r[2] - edge(12)[3]).abs() < 0.01, "{r:?}");
        assert!(r[1] >= l.area[1] && r[2] <= l.area[2], "{r:?} in {:?}", l.area);
    }

    #[test]
    fn live_spans_answer_in_utf16() {
        let (mut s, id, _) = open("live-utf16");
        s.open_live(0, &id).unwrap();
        let text = "\u{1F600} x";
        let l = s.live_set(&[LiveStep::of(text), fmt(text, 3, 4, bold())]).unwrap();
        let x = l.spans.iter().find(|v| v.look.bold).expect("a bold span");
        assert_eq!((x.start, x.end), (3, 4));
        assert_eq!((l.spans[0].start, l.spans[0].end), (0, 3));
    }

    #[test]
    fn the_font_note_names_each_looks_fallbacks() {
        // Helvetica (the file's, WinAnsi) has neither letter. The bold word
        // is in an installed bold face, which has its letter.
        let (mut s, id, _) = open("live-subs");
        s.open_live(0, &id).unwrap();
        let text = "The \u{15F}ab and \u{11F}og.";
        let l = s.live_set(&[LiveStep::of(text), fmt(text, 4, 7, bold())]).unwrap();
        let named: String = l.subs.iter().map(|x| x.chars.as_str()).collect();
        assert!(named.contains('\u{11F}'), "{:?}", l.subs);
        if crate::session::system_fonts().iter().any(|f| f.family.eq_ignore_ascii_case("Arial") && f.bold) {
            assert!(!named.contains('\u{15F}'), "the bold face has it: {:?}", l.subs);
        }
        let families: Vec<&str> = l.subs.iter().map(|x| x.family.as_str()).collect();
        let mut once = families.clone();
        once.dedup();
        assert_eq!(families, once, "each face once");
    }

    #[test]
    fn a_range_of_a_paragraph_is_styled_alone() {
        let (mut s, id, _) = open("text-range");
        let text = "The quick red fox.";
        let patch = StylePatch { align: Some("center".into()), ..bold() };
        s.set_paragraph_range(0, &id, Some(text), &patch, Some((10, 13))).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text == text).unwrap();
        assert_eq!(
            looks(text, &p.spans),
            [("The quick ".into(), false), ("red".into(), true), (" fox.".into(), false)]
        );
        assert_eq!(p.style.align, "center");
        assert!(!p.style.bold);
        let e = s.set_paragraph_range(0, &id, None, &bold(), Some((3, 3))).unwrap_err();
        assert!(e.to_string().contains("empty"), "{e}");
        let e = s.set_paragraph_range(0, &id, None, &bold(), Some((4, 3))).unwrap_err();
        assert!(e.to_string().contains("empty"), "{e}");
        let len = text.encode_utf16().count() as u32;
        let e = s.set_paragraph_range(0, &id, None, &bold(), Some((10, len + 1))).unwrap_err();
        assert!(e.to_string().contains("past the text"), "{e}");
        // The refusals pushed nothing.
        let again = s.paragraphs(0).unwrap().into_iter().find(|p| p.text == text).unwrap();
        assert_eq!(again.spans, p.spans);
        // Inside a surrogate pair.
        let emoji = "a \u{1F600} b";
        let e = s.set_paragraph_range(0, &id, Some(emoji), &bold(), Some((3, 5))).unwrap_err();
        assert!(e.to_string().contains("surrogate"), "{e}");
        s.set_paragraph_range(0, &id, Some(emoji), &bold(), Some((2, 4))).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text == emoji).unwrap();
        assert_eq!(looks(emoji, &p.spans), [("a ".into(), false), ("\u{1F600}".into(), true), (" b".into(), false)]);
    }

    #[test]
    fn a_format_toggled_back_is_no_change() {
        use crate::content::tests::pdf_with_fonts;
        const HELV_BOLD: &str =
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>";
        let src = b"0 g BT /F1 10 Tf 72 700 Td (Plain words and some more words here.) Tj ET";
        let path = temp("live-toggle.pdf", &pdf_with_fonts(src, &[HELV, HELV_BOLD]));
        let unbold = StylePatch { bold: Some(false), ..Default::default() };
        let grey = StylePatch { color: Some([0.5; 3]), ..Default::default() };
        let black = StylePatch { color: Some([0.0; 3]), ..Default::default() };
        let mut s = Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let len = p.text.encode_utf16().count() as u32;
        let before = glyphs(&s);
        for (a, b) in [(6, 11), (0, len)] {
            for (on, off) in [(bold(), unbold.clone()), (grey.clone(), black.clone())] {
                s.open_live(0, &p.id).unwrap();
                let base = s.live.as_ref().unwrap().base.clone();
                s.live_set(&[fmt(&p.text, a, b, on), fmt(&p.text, a, b, off)]).unwrap();
                let cur = s.live.as_ref().unwrap().cur.clone();
                assert_eq!(cur.spans, base.spans, "{a}..{b}");
                // The file's font still sets the block, every line kept.
                let (_, set) = s.block_for(0, &p.id, &p.text, None, |e| *e = cur.clone());
                assert!(set.is_own() && set.kept.iter().all(|&k| k), "{a}..{b}");
                s.commit_live(&[]).unwrap();
                assert!(!s.status().can_undo, "{a}..{b}: no undo step for no change");
                assert_eq!(glyphs(&s), before);
            }
        }
    }

    #[test]
    fn a_range_over_the_whole_text_styles_the_paragraph() {
        let (mut s, id, text) = open("text-range-whole");
        let len = text.encode_utf16().count() as u32;
        s.set_paragraph_range(0, &id, None, &bold(), Some((0, len))).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text == text).unwrap();
        assert!(p.style.bold, "the paragraph's look: {:?}", p.style);
        assert!(p.spans.iter().all(|v| v.look.bold), "{:?}", p.spans);
        assert!(!p.mixed);
    }
}
