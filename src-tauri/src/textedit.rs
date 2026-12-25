//! Editing text already on a page (M7): the page's paragraphs, and new text
//! for one of them. Geometry crosses as page fractions (left, top, right,
//! bottom, /Rotate applied), sizes in points.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use edits_core::DocId;
use edits_core::snippet::crop_fit;
use edits_edit::{Caret, LiveStep, SpanView, StylePatch, Substitution};
use serde::Serialize;
use tauri::Manager;

use crate::edit::{Changed, mutate, mutate_with_engine, show_effect, with_session};
use crate::error::CmdError;

/// Engine readers that must never see a live block's hole (export, the
/// agent's reading tools), counted per document. A block does not open
/// while one runs, and none starts while a block is open; both checks are
/// made under the sessions' lock.
#[derive(Default)]
pub struct Readers(Mutex<HashMap<DocId, u32>>);

/// The message when a reader meets an open block.
const BLOCK_OPEN: &str = "The reader is editing a paragraph in this tab. Reading tools work again once they finish it.";

impl Readers {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<DocId, u32>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Counts a reader in, unless a block is open (`live`).
    fn begin(&self, doc: DocId, live: bool) -> Result<(), String> {
        if live {
            return Err(BLOCK_OPEN.into());
        }
        *self.lock().entry(doc).or_default() += 1;
        Ok(())
    }

    fn end(&self, doc: DocId) {
        let mut m = self.lock();
        if let Some(n) = m.get_mut(&doc) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                m.remove(&doc);
            }
        }
    }

    fn idle(&self, doc: DocId) -> bool {
        !self.lock().contains_key(&doc)
    }
}

/// A reader at work on a document; counted out when dropped.
pub struct Reading {
    app: tauri::AppHandle,
    doc: DocId,
}

impl Drop for Reading {
    fn drop(&mut self) {
        if let Some(r) = self.app.try_state::<Readers>() {
            r.end(self.doc);
        }
    }
}

/// Starts an engine read of `doc` that must not see a hole: refused while a
/// paragraph is open for typing. Keep the guard until the read is done.
pub fn reading(app: &tauri::AppHandle, doc: DocId) -> Result<Reading, CmdError> {
    let edits = app.state::<crate::edit::EditState>();
    let readers = app.state::<Readers>();
    edits
        .with_live(doc, |live| readers.begin(doc, live))
        .map_err(|e| CmdError::coded(crate::error::ErrorCode::Busy, e))?;
    Ok(Reading { app: app.clone(), doc })
}

/// [`reading`] for async commands: the sessions' lock may be held a while
/// (a save, a rebuild), so it is taken on a blocking thread.
pub async fn begin_reading(app: &tauri::AppHandle, doc: DocId) -> Result<Reading, CmdError> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || reading(&app, doc)).await?
}

/// One line of a paragraph: its key (as for a split) and its box.
#[derive(Serialize)]
pub struct LineView {
    pub key: String,
    pub rect: [f32; 4],
}

/// A paragraph as the front end sees it.
#[derive(Serialize)]
pub struct ParagraphView {
    pub id: String,
    pub text: String,
    pub rect: [f32; 4],
    /// Font size and distance between baselines, points.
    pub size: f32,
    pub spacing: f32,
    /// First-line indent and width, as fractions of the page width.
    pub indent: f32,
    pub align: String,
    pub color: [f32; 3],
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    /// Why it cannot be edited ("form", "invisible", "rtl", "turned",
    /// "unknown", "edited": its glyphs are held by another paragraph's edit); None when it can.
    pub refused: Option<String>,
    /// The font the file uses, and when it is not installed, what is used instead.
    pub pdf_font: String,
    pub substitute: Option<String>,
    /// The characters the file's own font can draw (text made only of these
    /// is set in it); None when it cannot be used.
    pub own_chars: Option<String>,
    /// Right to left: the file's own font sets the words whose letter forms
    /// the page shows (other words fall back).
    pub own_words: bool,
    /// Its spans hold more than one look.
    pub mixed: bool,
    /// The paragraph reads right to left.
    pub rtl: bool,
    /// Recognised text on a scanned page (corrected with `scan_set`).
    pub scan: bool,
    pub edited: bool,
    /// Its lines, first first.
    pub lines: Vec<LineView>,
    /// Positions in `lines` (from 1) where the join to the line before is unsure.
    pub unsure: Vec<usize>,
    /// The text's looks (UTF-16 offsets into `text`).
    pub spans: Vec<SpanView>,
}

/// The paragraphs on `page`.
#[tauri::command]
pub async fn paragraphs_page(app: tauri::AppHandle, doc: DocId, page: u32) -> Result<Vec<ParagraphView>, CmdError> {
    with_session(app, doc, move |engine, s| {
        let paras = s.paragraphs(page)?;
        if paras.is_empty() {
            return Ok(Vec::new());
        }
        let map = engine.page_map(doc, page)?;
        let mut out = Vec::with_capacity(paras.len());
        for p in paras {
            let b = p.bbox;
            let rect = map.rect_to_frac(b);
            let f_indent0 = map.to_frac([p.style.x, b[1]]);
            let f_indent1 = map.to_frac([p.style.x + p.style.indent, b[1]]);
            let lines = p.lines.into_iter().map(|l| LineView { key: l.key, rect: map.rect_to_frac(l.bbox) }).collect();
            out.push(ParagraphView {
                id: p.id,
                text: p.text,
                rect,
                size: p.style.size,
                spacing: p.style.spacing,
                indent: (f_indent1[0] - f_indent0[0]).abs(),
                align: p.style.align,
                color: p.style.color,
                family: p.style.family,
                bold: p.style.bold,
                italic: p.style.italic,
                refused: p.refused,
                pdf_font: p.style.pdf_font,
                substitute: p.substitute,
                own_chars: p.own_chars,
                own_words: p.own_words,
                mixed: p.mixed,
                rtl: p.style.rtl,
                scan: p.scan,
                edited: p.edited,
                lines,
                unsure: p.unsure,
                spans: p.spans,
            });
        }
        Ok(out)
    })
    .await
}

/// Corrects recognised line or paragraph `id` on a scanned `page`: the line
/// is rendered and measured (paper, ink, baseline, letter height), covered,
/// and written again with `text` (one undo step).
#[tauri::command]
pub async fn scan_set(
    app: tauri::AppHandle,
    doc: DocId,
    page: u32,
    id: String,
    text: String,
) -> Result<Changed, CmdError> {
    mutate_with_engine(app, doc, move |engine, s| {
        let p = s.paragraphs(page)?.into_iter().find(|p| p.id == id).ok_or("that line is not on the page")?;
        let size = *engine.info(doc)?.pages.get(page as usize).ok_or("no such page")?;
        let l = edits_core::sample::look(engine, doc, page, size, p.bbox)?;
        let look =
            edits_edit::ScanLook { paper: l.paper, ink: l.ink, ink_box: l.ink_box, baseline: l.baseline, tall: l.tall };
        Ok((s.set_scan_text(page, &id, &text, &look)?, None))
    })
    .await
}

/// Gives paragraph `id` on `page` new text, a new look, or both (one undo
/// step). With `range` (UTF-16 start and end in the new text), the look
/// changes only there; alignment is always the paragraph's. `shift` moves
/// the whole paragraph, in page fractions as shown; `center` centres it
/// between two edges as shown, left and right in page fractions (agents, M14).
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn paragraph_set(
    app: tauri::AppHandle,
    doc: DocId,
    page: u32,
    id: String,
    text: Option<String>,
    style: Option<StylePatch>,
    range: Option<[u32; 2]>,
    report: Option<bool>,
    shift: Option<[f32; 2]>,
    center: Option<[f32; 2]>,
) -> Result<Changed, CmdError> {
    mutate_with_engine(app, doc, move |engine, s| {
        // A move as shown (page fractions) made a move in user space.
        let user_shift = |[dx, dy]: [f32; 2]| -> Result<[f32; 2], CmdError> {
            let map = engine.page_map(doc, page)?;
            let u0 = map.to_user([0.0, 0.0]);
            let u1 = map.to_user([dx, dy]);
            Ok([u1[0] - u0[0], u1[1] - u0[1]])
        };
        let mut style = match shift.filter(|d| d.iter().all(|v| v.is_finite()) && *d != [0.0; 2]) {
            Some(d) => Some(StylePatch { shift: Some(user_shift(d)?), ..style.unwrap_or_default() }),
            None => style,
        };
        // Centred between `center`'s left and right edges as shown: its lines
        // centred (unless an alignment is given), then the whole paragraph
        // moved so that the box its lines take is in the middle.
        if let Some([l, r]) = center.filter(|c| c.iter().all(|v| v.is_finite()) && c[1] > c[0]) {
            let mut st = style.unwrap_or_default();
            st.align.get_or_insert_with(|| "center".into());
            let b = s.paragraph_box(page, &id, text.as_deref(), Some(&st))?;
            let f = crate::edit::fraction_rect(engine, doc, page, b)?;
            let [dx, dy] = user_shift([(l + r) / 2.0 - (f[0] + f[2]) / 2.0, 0.0])?;
            let [x, y] = st.shift.unwrap_or([0.0; 2]);
            st.shift = Some([x + dx, y + dy]);
            style = Some(st);
        }
        let eff = match (style, range) {
            (Some(style), Some([a, b])) => s.set_paragraph_range(page, &id, text.as_deref(), &style, Some((a, b)))?,
            (None, Some(_)) => return Err("a range needs a style to apply".into()),
            (style, None) => s.set_paragraph(page, &id, text.as_deref(), style.as_ref())?,
        };
        // What was drawn (agents, M14); a report that cannot be read is left out.
        let lv = if report == Some(true)
            && let Ok(r) = s.paragraph_report(page, &id)
        {
            Some(crate::edit::layout_view(engine, doc, page, r)?)
        } else {
            None
        };
        Ok((eff, lv))
    })
    .await
}

/// A block opened for typing.
#[derive(Serialize)]
pub struct LiveOpenView {
    pub changed: Changed,
    /// Its text, in logical order.
    pub text: String,
    pub rtl: bool,
    /// User space to page fractions (top-left origin, /Rotate applied).
    pub to_frac: [f32; 6],
}

/// The open block laid out with new text.
#[derive(Serialize)]
pub struct LiveView {
    /// x, y, w, h device px within `page`; w == 0: nothing drawn.
    pub area: [u32; 4],
    /// The page size the snippet was drawn for: the view's, or smaller at
    /// high zoom (the view stretches it).
    pub page: [u32; 2],
    /// User space.
    pub caret: Caret,
    /// Page fractions l, t, r, b.
    pub over: Vec<[f32; 4]>,
    pub subs: Vec<Substitution>,
    /// The text's looks (UTF-16 offsets).
    pub spans: Vec<SpanView>,
    /// The shared buffer's id; 0 when no pixels come.
    pub msg: u64,
    pub set_ms: f64,
    pub render_ms: f64,
    /// The snippet could not be drawn or posted: keep the last one.
    #[serde(default)]
    pub render_failed: bool,
    /// The front end's number for this request, sent back.
    pub seq: u64,
}

/// A paragraph command that failed. When it still changed what the page
/// shows (a block closed), `changed` names the pages to draw again.
#[derive(Serialize)]
pub struct ParaError {
    pub message: String,
    pub changed: Option<Box<Changed>>,
}

impl From<String> for ParaError {
    fn from(message: String) -> Self {
        ParaError { message, changed: None }
    }
}

impl From<CmdError> for ParaError {
    fn from(e: CmdError) -> Self {
        ParaError { message: e.to_string(), changed: None }
    }
}

/// Runs a paragraph command on the session: `f` gives either the answer or
/// a failure with the pages it changed.
async fn para_session<R: Send + 'static>(
    app: tauri::AppHandle,
    doc: DocId,
    f: impl FnOnce(&edits_core::Engine, &mut edits_edit::Session) -> Result<Result<R, ParaError>, CmdError> + Send + 'static,
) -> Result<R, ParaError> {
    with_session(app, doc, f).await?
}

const NOT_OPEN: &str = "no paragraph is open";

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// Opens paragraph `id` on `page` for typing: the page is drawn again
/// without it (the hole), outside the undo history.
#[tauri::command]
pub async fn para_open(app: tauri::AppHandle, doc: DocId, page: u32, id: String) -> Result<LiveOpenView, ParaError> {
    let a = app.clone();
    para_session(app, doc, move |engine, s| {
        if !a.state::<Readers>().idle(doc) {
            return Err("the document is being read (an export, OCR or an agent): try again when that is done".into());
        }
        let map = engine.page_map(doc, page)?;
        let to_frac = map.affine_f32();
        let before = s.live_page();
        let (block, eff) = match s.open_live(page, &id) {
            Ok(v) => v,
            Err(e) => {
                // A block open before was closed: its page is whole again.
                let changed = match before {
                    Some(p) => Some(Box::new(show_effect(engine, doc, s, edits_edit::Effect::with_redraw(vec![p]))?)),
                    None => None,
                };
                return Ok(Err(ParaError { message: e.to_string(), changed }));
            }
        };
        let changed = show_effect(engine, doc, s, eff)?;
        Ok(Ok(LiveOpenView { changed, text: block.text, rtl: block.rtl, to_frac }))
    })
    .await
}

/// Applies `steps` to the open block (text, then a format of a range of it)
/// and lays it out; no steps: as it is. Its pixels, cropped
/// from a page of `page_w` x `page_h` device px (drawn smaller at high
/// zoom, `LiveView::page`), are posted as shared
/// buffer `msg` (Windows; none when `msg` is 0 or nothing is drawn).
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn para_live(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    doc: DocId,
    steps: Vec<LiveStep>,
    page_w: u32,
    page_h: u32,
    msg: u64,
    seq: u64,
) -> Result<LiveView, CmdError> {
    let t0 = Instant::now();
    let (set, map) = with_session(app.clone(), doc, move |engine, s| {
        let page = s.live_page().ok_or(NOT_OPEN)?;
        let set = s.live_set(&steps)?;
        let map = engine.page_map(doc, page)?;
        Ok((set, map))
    })
    .await?;
    let set_ms = ms(t0);
    let over = set.over.iter().map(|r| map.rect_to_frac(*r)).collect();
    let mut view = LiveView {
        area: [0; 4],
        page: [page_w, page_h],
        caret: set.caret,
        over,
        subs: set.subs,
        spans: set.spans,
        msg: 0,
        set_ms,
        render_ms: 0.0,
        render_failed: false,
        seq,
    };
    // Rendered after the session's lock is let go.
    let job = crop_fit(&map, set.area, page_w, page_h, 2).zip(set.pdf);
    #[cfg(windows)]
    if let (Some((spec, pdf)), true) = (job, msg != 0) {
        let t1 = Instant::now();
        let engine = app.state::<crate::AppState>().engine.clone();
        let snip = tauri::async_runtime::spawn_blocking(move || engine.render_snippet(pdf, spec))
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e| e.to_string()));
        view.render_ms = ms(t1);
        match snip {
            Ok(snip) => {
                let meta = format!(
                    r#"{{"id":{msg},"w":{},"h":{},"render_us":{},"queued_us":{}}}"#,
                    snip.w, snip.h, snip.render_us, snip.queued_us
                );
                let (w, h, rgba) = (snip.w, snip.h, snip.rgba);
                let (tx, rx) = tokio::sync::oneshot::channel();
                let posted = webview
                    .with_webview(move |pw| {
                        let _ = tx.send(crate::shm::post_rgba(pw, &rgba, &meta).map_err(|e| e.to_string()));
                    })
                    .map_err(|e| e.to_string());
                let posted = match posted {
                    Ok(()) => rx.await.unwrap_or_else(|_| Err("the window went away".into())),
                    Err(e) => Err(e),
                };
                match posted {
                    Ok(()) => {
                        view.area = [spec.x, spec.y, w, h];
                        view.page = [spec.page_w, spec.page_h];
                        view.msg = msg;
                    }
                    Err(e) => {
                        log::error!("posting a snippet failed: {e}");
                        view.render_failed = true;
                    }
                }
            }
            Err(e) => {
                log::error!("drawing a snippet failed: {e}");
                view.render_failed = true;
            }
        }
    }
    #[cfg(not(windows))]
    let _ = (&webview, job, msg);
    Ok(view)
}

/// Applies `steps` to the open block (see `para_live`) and closes it: one
/// undo step, none when nothing changed.
#[tauri::command]
pub async fn para_commit(app: tauri::AppHandle, doc: DocId, steps: Vec<LiveStep>) -> Result<Changed, ParaError> {
    para_session(app, doc, move |engine, s| {
        let page = s.live_page().ok_or(NOT_OPEN)?;
        let r = s.commit_live(&steps);
        // Shown either way: a refused commit still closes the block.
        let eff = match &r {
            Ok(e) => e.clone(),
            Err(_) => edits_edit::Effect::with_redraw(vec![page]),
        };
        let c = show_effect(engine, doc, s, eff)?;
        Ok(match r {
            Ok(_) => Ok(c),
            Err(e) => Err(ParaError { message: e.to_string(), changed: Some(Box::new(c)) }),
        })
    })
    .await
}

/// Closes the open block without a change (none open: nothing happens).
#[tauri::command]
pub async fn para_cancel(app: tauri::AppHandle, doc: DocId) -> Result<Changed, CmdError> {
    with_session(app, doc, move |engine, s| {
        if s.live_page().is_none() {
            return Ok(Changed {
                status: s.status(),
                pages: Vec::new(),
                info: None,
                layout: None,
                fields_changed: false,
                outline_changed: false,
            });
        }
        let eff = s.cancel_live()?;
        show_effect(engine, doc, s, eff)
    })
    .await
}

/// Starts a new paragraph at line `line` on `page`.
#[tauri::command]
pub async fn paragraph_split(app: tauri::AppHandle, doc: DocId, page: u32, line: String) -> Result<Changed, CmdError> {
    mutate(app, doc, move |s| Ok(s.split_paragraph(page, &line)?)).await
}

/// Joins paragraph `lower` to paragraph `upper` above it on `page`.
#[tauri::command]
pub async fn paragraph_join(
    app: tauri::AppHandle,
    doc: DocId,
    page: u32,
    upper: String,
    lower: String,
) -> Result<Changed, CmdError> {
    mutate(app, doc, move |s| Ok(s.join_paragraphs(page, &upper, &lower)?)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_commit_names_the_pages_to_draw() {
        let status = edits_edit::Status { dirty: false, can_undo: false, can_redo: false };
        let c =
            Changed { status, pages: vec![3], info: None, layout: None, fields_changed: false, outline_changed: false };
        let e = ParaError { message: "refused".into(), changed: Some(Box::new(c)) };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["message"], "refused");
        assert_eq!(v["changed"]["pages"], serde_json::json!([3]));
        let v = serde_json::to_value(ParaError::from("no paragraph is open".to_string())).unwrap();
        assert!(v["changed"].is_null());
    }

    #[test]
    fn readers_and_an_open_block_exclude_each_other() {
        let r = Readers::default();
        assert!(r.idle(7));
        // A block is open: no reader starts.
        assert_eq!(r.begin(7, true), Err(BLOCK_OPEN.to_string()));
        assert!(r.idle(7));
        // Readers at work: no block opens until the last ends.
        r.begin(7, false).unwrap();
        r.begin(7, false).unwrap();
        assert!(!r.idle(7) && r.idle(8));
        r.end(7);
        assert!(!r.idle(7));
        r.end(7);
        assert!(r.idle(7));
        r.end(7);
        assert!(r.idle(7));
    }

    #[test]
    fn over_rects_become_fractions() {
        use edits_core::PageMap;
        // 600 x 800 pt, user space up, fractions down.
        let id = PageMap::from_points([0.0, 1.0], [1.0 / 600.0, 1.0], [0.0, 1.0 - 1.0 / 800.0]).unwrap();
        let f = id.rect_to_frac([60.0, 80.0, 300.0, 400.0]);
        assert!(f[0] < f[2] && f[1] < f[3], "{f:?}");
        assert!((f[0] - 0.1).abs() < 1e-4 && (f[1] - 0.5).abs() < 1e-4, "{f:?}");
        assert!((f[2] - 0.5).abs() < 1e-4 && (f[3] - 0.9).abs() < 1e-4, "{f:?}");
        // /Rotate 90: x goes down, y goes right.
        let r90 = PageMap::from_points([0.0, 0.0], [0.0, 1.0 / 600.0], [1.0 / 800.0, 0.0]).unwrap();
        let f = r90.rect_to_frac([60.0, 80.0, 300.0, 400.0]);
        assert!(f[0] < f[2] && f[1] < f[3], "{f:?}");
        assert!((f[0] - 0.1).abs() < 1e-4 && (f[1] - 0.1).abs() < 1e-4, "{f:?}");
        assert!((f[2] - 0.5).abs() < 1e-4 && (f[3] - 0.5).abs() < 1e-4, "{f:?}");
    }
}
