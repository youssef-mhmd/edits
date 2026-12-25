//! Editing commands: annotations, undo and redo, save (PRD 8.4).
//!
//! Each open document has an editing session (`edits_edit::Session`): its
//! annotations, history, and the incremental update they make. After every
//! change the engine shows the file with that update on top, and the front
//! end is told which pages to draw again. Geometry crosses to the front end
//! in page fractions (top-left origin, /Rotate applied).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use edits_core::{DocId, Engine, EngineError};
use edits_edit::{Annot, AnnotId, Effect, Fit, Kind, Session, Status};
use serde::{Deserialize, Serialize};

use crate::docs::{Mode, PerDoc};
use crate::error::CmdError;

/// A document's session, or why it cannot be edited.
type Slot = Result<Session, String>;

/// Snapshotted source of an open PDF document for lock-free export.
pub(crate) struct ExportSnapshot {
    pub path: PathBuf,
    pub tail: Arc<Vec<u8>>,
    pub password: String,
    pub title: String,
}

/// Editing sessions of every open document, locked independently per document
/// so heavy operations on one tab never block typing or reads on another.
/// Clones share it.
#[derive(Clone, Default)]
pub struct EditState {
    slots: Arc<Mutex<HashMap<DocId, Open>>>,
    recovery: Arc<Mutex<HashMap<DocId, edits_edit::Recovery>>>,
}

/// An open document's session, and whether an agent opened it with `silent`.
struct Open {
    slot: Arc<Mutex<Slot>>,
    silent: bool,
}

/// Folder for crash-recovery files (set at start-up).
static RECOVERY_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn set_recovery_dir(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    let _ = RECOVERY_DIR.set(dir);
}

/// Tests share one recovery folder, never removed: it is set once per
/// process, so a test's own folder would go while others use it.
#[cfg(test)]
pub(crate) fn test_recovery_dir() {
    set_recovery_dir(std::env::temp_dir().join(format!("edits-test-recovery-{}", std::process::id())));
}

/// The recovery file for `path` (one per document, named by a hash of its path).
pub(crate) fn recovery_file(path: &std::path::Path) -> Option<PathBuf> {
    let key = path.display().to_string().to_lowercase();
    let h = key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    RECOVERY_DIR.get().map(|d| d.join(format!("{h:016x}.json")))
}

/// Writes the session's unsaved work, or removes the file when there is none.
fn persist(s: &Session) {
    let Some(file) = recovery_file(s.path()) else { return };
    match s.recovery() {
        Some(r) => {
            let Ok(text) = serde_json::to_vec(&r) else { return };
            let _ = edits_edit::write_atomic(&file, &text);
        }
        None => {
            let _ = std::fs::remove_file(&file);
        }
    }
}

fn forget_recovery(path: &std::path::Path) {
    if let Some(f) = recovery_file(path) {
        let _ = std::fs::remove_file(f);
    }
}

/// A session for `path`, or why it cannot be edited.
fn open_slot(path: &std::path::Path, pages: u32, password: &str) -> Slot {
    match Session::open_with_password(path, password) {
        Ok(s) if s.page_count().ok() == Some(pages) => Ok(s),
        Ok(_) => {
            Err("this file is damaged, so it cannot be changed. Save a copy with Save As, then edit the copy.".into())
        }
        Err(edits_edit::pdf::PdfError::Encrypted) => {
            Err("this file's protection could not be opened for changes".into())
        }
        Err(e) => Err(format!("this file cannot be changed: {e}")),
    }
}

impl EditState {
    /// Starts a session for a newly opened document. `pages` is the page
    /// count the renderer found; editing is refused if edits reads the file
    /// differently (damaged files), so changes never land on the wrong page.
    ///
    /// A document an agent opened with `silent` is for reading only: its
    /// session never reads, writes or removes a recovery file, which is the
    /// reader's, for the same path.
    pub fn open(&self, doc: DocId, path: PathBuf, pages: u32, password: &str, mode: Mode) {
        let slot = open_slot(&path, pages, password);
        let silent = mode == Mode::Silent;
        // Unsaved work from a session that ended without saving.
        let pending = if silent {
            None
        } else if let (Ok(s), Some(file)) = (&slot, recovery_file(&path)) {
            let r = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<edits_edit::Recovery>(&b).ok());
            match r {
                Some(r) if s.can_restore(&r) => Some(r),
                _ => {
                    let _ = std::fs::remove_file(file);
                    None
                }
            }
        } else {
            None
        };
        if let Some(r) = pending {
            self.recovery().insert(doc, r);
        }
        self.slots().insert(doc, Open { slot: Arc::new(Mutex::new(slot)), silent });
    }

    /// Clones `doc`'s per-document lock handle, releasing the map lock immediately.
    pub(crate) fn slot(&self, doc: DocId) -> Option<Arc<Mutex<Slot>>> {
        self.slots().get(&doc).map(|o| o.slot.clone())
    }

    #[cfg(test)]
    pub fn has_doc(&self, doc: DocId) -> bool {
        self.slots().contains_key(&doc)
    }

    /// Runs `f` with whether `doc` has a paragraph open for typing, under
    /// only `doc`'s lock (so no block opens or closes meanwhile).
    pub(crate) fn with_live<R>(&self, doc: DocId, f: impl FnOnce(bool) -> R) -> R {
        let Some(slot) = self.slot(doc) else {
            return f(false);
        };
        let guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        let live = matches!(guard.as_ref(), Ok(s) if s.live_page().is_some());
        f(live)
    }

    /// Snapshots the open document's path, incremental update bytes, password
    /// and title for long-running read-only exports without holding the lock.
    pub(crate) fn export_snapshot(&self, doc: DocId) -> Result<ExportSnapshot, CmdError> {
        let slot = self.slot(doc).ok_or("the document is not open")?;
        let guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            Ok(s) => Ok(ExportSnapshot {
                path: s.path().to_path_buf(),
                tail: s.tail().unwrap_or_default(),
                password: s.password().to_string(),
                title: s.properties().props.title,
            }),
            Err(e) => Err(CmdError::Msg(e.clone())),
        }
    }

    fn slots(&self) -> std::sync::MutexGuard<'_, HashMap<DocId, Open>> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn recovery(&self) -> std::sync::MutexGuard<'_, HashMap<DocId, edits_edit::Recovery>> {
        self.recovery.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl PerDoc for EditState {
    /// The session goes. A tab's recovery file goes with it (the document
    /// was saved, or its changes given up); a silent document's stays.
    fn closed(&self, doc: DocId) {
        self.recovery().remove(&doc);
        let removed = self.slots().remove(&doc);
        if let Some(o) = removed
            && !o.silent
            && let Ok(s) = o.slot.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
        {
            forget_recovery(s.path());
        }
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// The result of a change: the new undo state and the pages to draw again.
#[derive(Serialize)]
pub struct Changed {
    pub status: Status,
    pub pages: Vec<u32>,
    /// The new page list, when pages were added, removed, moved, turned or
    /// cropped: the document is shown anew.
    pub info: Option<edits_core::DocInfo>,
    /// What a text box or an edited paragraph drew, when asked (agents, M14).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<LayoutView>,
    /// True when form fields or flattened state changed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fields_changed: bool,
    /// True when bookmarks (outline) changed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub outline_changed: bool,
}

/// A change that names what it changed: an annotation's id, or a link's.
#[derive(Serialize)]
pub struct WithId<T> {
    #[serde(flatten)]
    pub changed: Changed,
    pub id: T,
}

/// What was drawn (`edits_edit::LayoutReport`), boxes in page fractions
/// (left, top, right, bottom); the agent tools give them in points.
#[derive(Serialize, Debug, Clone)]
pub struct LayoutView {
    pub rect: [f32; 4],
    #[serde(flatten)]
    pub report: edits_edit::LayoutReport,
    /// Where new lines run over other content.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runs_over: Vec<[f32; 4]>,
}

/// A user-space box (left, bottom, right, top) in page fractions.
pub(crate) fn fraction_rect(engine: &Engine, doc: DocId, page: u32, r: [f32; 4]) -> Result<[f32; 4], CmdError> {
    Ok(engine.page_map(doc, page)?.rect_to_frac(r))
}

/// `report` with its boxes in page fractions.
pub(crate) fn layout_view(
    engine: &Engine,
    doc: DocId,
    page: u32,
    report: edits_edit::LayoutReport,
) -> Result<LayoutView, CmdError> {
    let rect = fraction_rect(engine, doc, page, report.rect)?;
    let runs_over = report.runs_over.iter().map(|r| fraction_rect(engine, doc, page, *r)).collect::<Result<_, _>>()?;
    Ok(LayoutView { rect, report, runs_over })
}

/// An annotation for the front end, geometry in page fractions.
#[derive(Serialize)]
pub struct View {
    pub id: AnnotId,
    pub page: u32,
    pub kind: Kind,
    pub subtype: String,
    /// Left, top, right, bottom.
    pub rect: [f32; 4],
    pub line: Option<[f32; 4]>,
    pub color: [f32; 3],
    pub fill: Option<[f32; 3]>,
    pub opacity: f32,
    pub width: f32,
    pub arrow: bool,
    pub contents: String,
    pub author: String,
    pub modified: String,
    pub font_size: f32,
    pub label: String,
    /// A picture stamp.
    pub picture: bool,
    /// A measurement's kind (M23).
    pub measure: Option<edits_edit::MeasureKind>,
}

/// A new annotation from the front end, geometry in page fractions.
#[derive(Deserialize)]
pub struct NewAnnot {
    pub page: u32,
    pub kind: Kind,
    /// Text markup: one rectangle (left, top, right, bottom) per line.
    #[serde(default)]
    pub rects: Vec<[f32; 4]>,
    /// Freehand strokes.
    #[serde(default)]
    pub ink: Vec<Vec<[f32; 2]>>,
    /// Lines: x1, y1, x2, y2.
    #[serde(default)]
    pub line: Option<[f32; 4]>,
    /// Rectangles and ellipses: left, top, right, bottom.
    #[serde(default)]
    pub rect: Option<[f32; 4]>,
    pub color: [f32; 3],
    #[serde(default)]
    pub fill: Option<[f32; 3]>,
    #[serde(default = "one")]
    pub opacity: f32,
    #[serde(default = "one")]
    pub width: f32,
    #[serde(default)]
    pub arrow: bool,
    #[serde(default)]
    pub author: String,
    /// Notes and text boxes.
    #[serde(default)]
    pub contents: String,
    #[serde(default = "twelve")]
    pub font_size: f32,
    /// A stamp's word.
    #[serde(default)]
    pub label: String,
    /// A picture file for a picture stamp.
    #[serde(default)]
    pub image_path: Option<String>,
    /// Or the picture itself, as a PNG or JPEG data URL (signatures).
    #[serde(default)]
    pub image_data: Option<String>,
    /// Text boxes: "shrink" makes the text smaller until it fits the box's
    /// height; "grow" or none: the box takes its text's height (agents, M14).
    #[serde(default)]
    pub fit: Option<Fit>,
    /// Text boxes: answer with what was drawn (`Changed::layout`); also
    /// when `fit` is given (agents, M14).
    #[serde(default)]
    pub report: bool,
}

fn twelve() -> f32 {
    12.0
}

fn one() -> f32 {
    1.0
}

/// Changes to an annotation's look; absent fields stay as they are.
#[derive(Deserialize)]
pub struct Style {
    pub color: Option<[f32; 3]>,
    /// `Some(None)` removes the fill.
    #[serde(default, with = "serde_with_none")]
    pub fill: Option<Option<[f32; 3]>>,
    pub width: Option<f32>,
    pub opacity: Option<f32>,
    pub contents: Option<String>,
    pub font_size: Option<f32>,
}

/// Deserialises a field that may be absent, null, or a value.
mod serde_with_none {
    use serde::{Deserialize, Deserializer};

    pub fn deserialize<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
    where
        D: Deserializer<'de>,
        T: Deserialize<'de>,
    {
        Option::<T>::deserialize(d).map(Some)
    }
}

fn user(engine: &Engine, doc: DocId, page: u32, pts: Vec<[f32; 2]>) -> Result<Vec<[f32; 2]>, CmdError> {
    let map = engine.page_map(doc, page)?;
    Ok(pts.into_iter().map(|p| map.to_user(p)).collect())
}

/// A rectangle in fractions (left, top, right, bottom) to user space (left, bottom, right, top).
fn user_rect(engine: &Engine, doc: DocId, page: u32, r: [f32; 4]) -> Result<[f32; 4], CmdError> {
    Ok(engine.page_map(doc, page)?.rect_to_user(r))
}

fn view(engine: &Engine, doc: DocId, id: AnnotId, a: &Annot) -> Result<View, CmdError> {
    let map = engine.page_map(doc, a.page)?;
    let rect = map.rect_to_frac(a.rect);
    let line = a.line.map(|l| {
        let p0 = map.to_frac([l[0], l[1]]);
        let p1 = map.to_frac([l[2], l[3]]);
        [p0[0], p0[1], p1[0], p1[1]]
    });
    Ok(View {
        id,
        page: a.page,
        kind: a.kind,
        subtype: a.subtype.clone(),
        rect,
        line,
        color: a.color,
        fill: a.fill,
        opacity: a.opacity,
        width: a.width,
        arrow: a.arrow,
        contents: a.contents.clone(),
        author: a.author.clone(),
        modified: a.modified.clone(),
        font_size: a.font_size,
        label: a.label.clone(),
        picture: a.image.is_some(),
        measure: a.measure.as_ref().map(|m| m.kind),
    })
}

/// Runs `f` on `doc`'s session off the interface thread, locking only `doc`.
pub(crate) async fn with_session<R: Send + 'static>(
    app: tauri::AppHandle,
    doc: DocId,
    f: impl FnOnce(&Engine, &mut Session) -> Result<R, CmdError> + Send + 'static,
) -> Result<R, CmdError> {
    use tauri::Manager;
    if app.try_state::<crate::docx::DocxState>().is_some_and(|d| d.is_docx(doc)) {
        return Err(CmdError::coded(crate::error::ErrorCode::NotPdf, crate::docx::NOT_PDF));
    }
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<crate::AppState>();
        let slot = app.state::<EditState>().slot(doc).ok_or(EngineError::UnknownDoc(doc))?;
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        let s = guard.as_mut().map_err(|e| CmdError::Msg(e.clone()))?;
        f(&state.engine, s)
    })
    .await?
}

fn merge_pages(mut pages: Vec<u32>, redraw: &[u32]) -> Vec<u32> {
    pages.extend_from_slice(redraw);
    pages.sort_unstable();
    pages.dedup();
    pages
}

/// Applies `effect` to the engine overlay, persists crash recovery, and builds
/// the wire `Changed` answer.
pub(crate) fn show_effect(engine: &Engine, doc: DocId, s: &Session, effect: Effect) -> Result<Changed, CmdError> {
    let mut pages = effect.pages;
    let info = if effect.layout {
        Some(engine.set_overlay_pages(doc, s.tail())?)
    } else if !effect.redraw.is_empty() {
        // Their text may have changed too (headers, recognised text, text boxes).
        engine.set_overlay_text(doc, s.tail(), effect.redraw.clone())?;
        pages = merge_pages(pages, &effect.redraw);
        None
    } else {
        engine.set_overlay(doc, s.tail())?;
        None
    };
    persist(s);
    Ok(Changed {
        status: s.status(),
        pages,
        info,
        layout: None,
        fields_changed: effect.fields,
        outline_changed: effect.outline,
    })
}

/// Runs one `Session` mutation on `doc`, then shows its [`Effect`] and persists recovery.
pub(crate) async fn mutate(
    app: tauri::AppHandle,
    doc: DocId,
    f: impl FnOnce(&mut Session) -> Result<Effect, CmdError> + Send + 'static,
) -> Result<Changed, CmdError> {
    with_session(app, doc, move |engine, s| {
        let effect = f(s)?;
        show_effect(engine, doc, s, effect)
    })
    .await
}

/// Like [`mutate`], for mutations that also need `&Engine` geometry
/// conversion or return a `LayoutView`.
pub(crate) async fn mutate_with_engine(
    app: tauri::AppHandle,
    doc: DocId,
    f: impl FnOnce(&Engine, &mut Session) -> Result<(Effect, Option<LayoutView>), CmdError> + Send + 'static,
) -> Result<Changed, CmdError> {
    with_session(app, doc, move |engine, s| {
        let (effect, layout) = f(engine, s)?;
        let mut c = show_effect(engine, doc, s, effect)?;
        c.layout = layout;
        Ok(c)
    })
    .await
}

/// Like [`mutate_with_engine`], for a change to one annotation: the answer
/// carries the annotation's id (a new one's too).
pub(crate) async fn mutate_annot(
    app: tauri::AppHandle,
    doc: DocId,
    f: impl FnOnce(&Engine, &mut Session) -> Result<(Effect, AnnotId, Option<LayoutView>), CmdError> + Send + 'static,
) -> Result<WithId<AnnotId>, CmdError> {
    with_session(app, doc, move |engine, s| {
        let (effect, id, layout) = f(engine, s)?;
        let mut changed = show_effect(engine, doc, s, effect)?;
        changed.layout = layout;
        Ok(WithId { changed, id })
    })
    .await
}

/// The annotations on `page` (comments, not links or form fields).
#[tauri::command]
pub async fn annots_page(app: tauri::AppHandle, doc: DocId, page: u32) -> Result<Vec<View>, CmdError> {
    with_session(app, doc, move |engine, s| {
        s.import(page)?;
        s.list(page).iter().map(|l| view(engine, doc, l.id, &l.annot)).collect()
    })
    .await
}

/// The annotations of every page, for the Comments panel.
#[tauri::command]
pub async fn annots_all(app: tauri::AppHandle, doc: DocId) -> Result<Vec<View>, CmdError> {
    with_session(app, doc, move |engine, s| {
        let pages = s.page_count()?;
        let mut out = Vec::new();
        for page in 0..pages {
            // A page that cannot be read lists nothing rather than failing the rest.
            if s.import(page).is_err() {
                continue;
            }
            for l in s.list(page) {
                out.push(view(engine, doc, l.id, &l.annot)?);
            }
        }
        Ok(out)
    })
    .await
}

#[tauri::command]
pub async fn annot_add(app: tauri::AppHandle, doc: DocId, annot: NewAnnot) -> Result<WithId<AnnotId>, CmdError> {
    mutate_annot(app, doc, move |engine, s| {
        let n = annot;
        let mut a = Annot::new(n.page, n.kind);
        a.color = n.color.map(|c| c.clamp(0.0, 1.0));
        a.fill = n.fill.map(|f| f.map(|c| c.clamp(0.0, 1.0)));
        a.opacity = n.opacity.clamp(0.05, 1.0);
        a.width = n.width.clamp(0.1, 50.0);
        a.arrow = n.arrow;
        a.author = n.author;
        a.modified = edits_edit::pdf_date_now();
        let mut layout = None;
        match n.kind {
            k if k.is_markup() => {
                if n.rects.is_empty() {
                    return Err("nothing selected".into());
                }
                let pts =
                    n.rects.iter().flat_map(|r| [[r[0], r[1]], [r[2], r[1]], [r[0], r[3]], [r[2], r[3]]]).collect();
                let u = user(engine, doc, n.page, pts)?;
                a.quads = u
                    .chunks(4)
                    .map(|c| [c[0][0], c[0][1], c[1][0], c[1][1], c[2][0], c[2][1], c[3][0], c[3][1]])
                    .collect();
            }
            Kind::Ink => {
                for stroke in n.ink.into_iter().filter(|s| !s.is_empty()) {
                    a.ink.push(user(engine, doc, n.page, stroke)?);
                }
                if a.ink.is_empty() {
                    return Err("nothing drawn".into());
                }
            }
            Kind::Line => {
                let l = n.line.ok_or("no line")?;
                let u = user(engine, doc, n.page, vec![[l[0], l[1]], [l[2], l[3]]])?;
                a.line = Some([u[0][0], u[0][1], u[1][0], u[1][1]]);
            }
            Kind::Square | Kind::Circle | Kind::Redact => {
                a.rect = user_rect(engine, doc, n.page, n.rect.ok_or("no rectangle")?)?;
            }
            Kind::Note => {
                // The icon's top-left corner at the point clicked.
                let r = n.rect.ok_or("no place")?;
                let p = user(engine, doc, n.page, vec![[r[0], r[1]]])?[0];
                let s = edits_edit::model::NOTE_SIZE;
                a.rect = [p[0], p[1] - s, p[0] + s, p[1]];
                a.contents = n.contents;
            }
            Kind::FreeText => {
                if n.contents.trim().is_empty() {
                    return Err("the text box is empty".into());
                }
                let mut r = user_rect(engine, doc, n.page, n.rect.ok_or("no place")?)?;
                if r[2] - r[0] < 20.0 {
                    // A click, not a drag: a box 200 points wide.
                    r[2] = r[0] + 200.0;
                }
                a.rect = r;
                a.contents = n.contents;
                a.font_size = n.font_size.clamp(4.0, 144.0);
                a.width = 0.0;
                let asked = r[3] - r[1];
                let size = (n.fit == Some(Fit::Shrink)).then(|| a.shrink_text_to(asked));
                a.fit_text();
                if n.report || n.fit.is_some() {
                    let mut report = a.text_report(asked, n.fit);
                    report.size = size;
                    layout = Some(report);
                }
            }
            Kind::Stamp => {
                let r = n.rect.ok_or("no place")?;
                let p = user(engine, doc, n.page, vec![[r[0], r[1]], [r[2], r[3]], [0.0, 0.0], [1.0, 1.0]])?;
                let picture = match (n.image_path, n.image_data) {
                    (Some(path), _) => Some(std::fs::read(&path).map_err(|e| format!("cannot read {path}: {e}"))?),
                    (None, Some(url)) => {
                        let b64 = url.split_once(',').map_or(url.as_str(), |(_, d)| d);
                        Some(edits_edit::image::decode_base64(b64).ok_or("the picture could not be read")?)
                    }
                    _ => None,
                };
                if let Some(bytes) = picture {
                    let img = edits_edit::image::PdfImage::from_bytes(&bytes)?;
                    // A dragged box, or a third of the page wide around the click.
                    let (pw, ph) = ((p[3][0] - p[2][0]).abs(), (p[3][1] - p[2][1]).abs());
                    let dragged = (p[1][0] - p[0][0]).abs() > 10.0;
                    let w = if dragged { (p[1][0] - p[0][0]).abs() } else { (pw / 3.0).min(img.width as f32 * 0.75) };
                    let h = w * img.height as f32 / img.width as f32;
                    let (cx, cy) = if dragged {
                        ((p[0][0] + p[1][0]) / 2.0, (p[0][1] + p[1][1]) / 2.0)
                    } else {
                        (p[0][0], p[0][1])
                    };
                    let h = h.min(ph);
                    a.rect = [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0];
                    a.image = Some(std::sync::Arc::new(img));
                } else {
                    if n.label.trim().is_empty() {
                        return Err("the stamp has no word".into());
                    }
                    a.label = n.label;
                    a.font_size = n.font_size.clamp(4.0, 144.0);
                    a.fit_label(p[0][0], p[0][1]);
                }
            }
            _ => return Err("this kind of annotation cannot be added yet".into()),
        }
        a.fit_rect();
        let page = a.page;
        let (id, eff) = s.add(a)?;
        let lv = layout.map(|r| layout_view(engine, doc, page, r)).transpose()?;
        Ok((eff, id, lv))
    })
    .await
}

/// Moves an annotation by `dx`, `dy` in page fractions.
#[tauri::command]
pub async fn annot_move(
    app: tauri::AppHandle,
    doc: DocId,
    id: AnnotId,
    dx: f32,
    dy: f32,
) -> Result<WithId<AnnotId>, CmdError> {
    mutate_annot(app, doc, move |engine, s| {
        let mut a = s.get(id).ok_or("that annotation is gone")?;
        let u = user(engine, doc, a.page, vec![[0.0, 0.0], [dx, dy]])?;
        a.translate(u[1][0] - u[0][0], u[1][1] - u[0][1]);
        a.modified = edits_edit::pdf_date_now();
        Ok((s.change(id, a)?, id, None))
    })
    .await
}

/// Fits an annotation into `rect` (page fractions: left, top, right, bottom).
#[tauri::command]
pub async fn annot_resize(
    app: tauri::AppHandle,
    doc: DocId,
    id: AnnotId,
    rect: [f32; 4],
) -> Result<WithId<AnnotId>, CmdError> {
    mutate_annot(app, doc, move |engine, s| {
        let mut a = s.get(id).ok_or("that annotation is gone")?;
        let to = user_rect(engine, doc, a.page, rect)?;
        if to[2] - to[0] < 1.0 || to[3] - to[1] < 1.0 {
            return Err("too small".into());
        }
        if a.measure.is_some() {
            return Err("a measurement keeps its size; move it, or draw it again".into());
        }
        a.resize(to);
        if matches!(a.kind, Kind::Ink | Kind::Line | Kind::PolyLine | Kind::Polygon) {
            // Lines and ink were scaled; their /Rect follows the strokes.
            a.fit_rect();
        }
        if a.kind == Kind::FreeText {
            // The text wraps to the new width; the height follows the text.
            a.own_ap = true;
            a.fit_text();
        }
        if a.kind == Kind::Stamp && a.drawable() {
            a.own_ap = true;
        }
        a.modified = edits_edit::pdf_date_now();
        Ok((s.change(id, a)?, id, None))
    })
    .await
}

/// Changes an annotation's look or note.
#[tauri::command]
pub async fn annot_style(
    app: tauri::AppHandle,
    doc: DocId,
    id: AnnotId,
    style: Style,
) -> Result<WithId<AnnotId>, CmdError> {
    mutate_annot(app, doc, move |_, s| {
        let mut a = s.get(id).ok_or("that annotation is gone")?;
        let looks = style.color.is_some() || style.fill.is_some() || style.width.is_some() || style.opacity.is_some();
        if looks {
            if !a.kind.drawable() {
                return Err("edits cannot redraw this kind of annotation; it can be moved or deleted".into());
            }
            // From now on edits draws it; another app's measurement keeps
            // its value, from its note, as the caption.
            a.own_ap = true;
            if let Some(m) = a.measure.as_mut().filter(|m| m.label.is_empty()) {
                m.label = a.contents.split(':').next().unwrap_or_default().trim().to_string();
            }
        }
        if let Some(c) = style.color {
            a.color = c.map(|v| v.clamp(0.0, 1.0));
        }
        if let Some(f) = style.fill {
            a.fill = f.map(|f| f.map(|v| v.clamp(0.0, 1.0)));
        }
        if let Some(w) = style.width {
            a.width = w.clamp(0.1, 50.0);
            a.fit_rect();
        }
        if let Some(o) = style.opacity {
            a.opacity = o.clamp(0.05, 1.0);
        }
        if let Some(c) = style.contents {
            if a.kind == Kind::FreeText && c != a.contents {
                a.own_ap = true;
            }
            a.contents = c;
        }
        if let Some(size) = style.font_size {
            a.font_size = size.clamp(4.0, 144.0);
            if a.kind == Kind::Stamp && !a.label.is_empty() {
                a.own_ap = true;
                a.fit_label(a.rect[0], a.rect[3]);
            }
            if a.kind == Kind::FreeText {
                a.own_ap = true;
            }
        }
        if a.kind == Kind::FreeText && a.own_ap {
            a.fit_text();
        }
        a.modified = edits_edit::pdf_date_now();
        Ok((s.change(id, a)?, id, None))
    })
    .await
}

#[tauri::command]
pub async fn annot_remove(app: tauri::AppHandle, doc: DocId, id: AnnotId) -> Result<Changed, CmdError> {
    mutate(app, doc, move |s| Ok(s.remove(id)?)).await
}

#[tauri::command]
pub async fn edit_undo(app: tauri::AppHandle, doc: DocId) -> Result<Changed, CmdError> {
    mutate(app, doc, move |s| Ok(s.undo()?)).await
}

/// Starts a group of changes that undo as one step (agents' batch, M14).
#[tauri::command]
pub async fn edit_group_begin(app: tauri::AppHandle, doc: DocId) -> Result<(), CmdError> {
    with_session(app, doc, move |_, s| {
        s.begin_group();
        Ok(())
    })
    .await
}

/// Ends the group; with `keep` false its changes are taken back for good.
#[tauri::command]
pub async fn edit_group_end(app: tauri::AppHandle, doc: DocId, keep: bool) -> Result<Changed, CmdError> {
    mutate(app, doc, move |s| Ok(s.end_group(keep)?)).await
}

#[tauri::command]
pub async fn edit_redo(app: tauri::AppHandle, doc: DocId) -> Result<Changed, CmdError> {
    mutate(app, doc, move |s| Ok(s.redo()?)).await
}

#[derive(Serialize)]
pub struct Saved {
    pub status: Status,
    pub path: String,
    pub ms: f64,
}

/// Runs a save, whole-file rewrite, or sign closure on `s` targeting `path`
/// (or `s.path()`), updates recovery files, reloads the engine (dropping the
/// text index and updating the password when `rewrote` is true), and returns
/// [`Saved`] together with the closure's payload.
pub(crate) fn rewrite_save<T>(
    engine: &Engine,
    doc: DocId,
    s: &mut Session,
    path: Option<String>,
    rewrote: bool,
    f: impl FnOnce(&mut Session, &std::path::Path) -> Result<T, CmdError>,
) -> Result<(Saved, T), CmdError> {
    let t = std::time::Instant::now();
    let target = path.map(PathBuf::from).unwrap_or_else(|| s.path().to_path_buf());
    let before = s.path().to_path_buf();
    let value = f(s, &target)?;
    saved_elsewhere(&before, s);
    if rewrote {
        let password = Some(s.password().to_string()).filter(|p| !p.is_empty());
        engine.reload_with_password(doc, Some(target.clone()), password)?;
    } else {
        engine.reload(doc, Some(target.clone()))?;
    }
    let saved =
        Saved { status: s.status(), path: target.display().to_string(), ms: t.elapsed().as_secs_f64() * 1000.0 };
    Ok((saved, value))
}

/// Saves the document, to its own file or with `path` to a new one (Save As).
#[tauri::command]
pub async fn save_doc(app: tauri::AppHandle, doc: DocId, path: Option<String>) -> Result<Saved, CmdError> {
    with_session(app, doc, move |engine, s| {
        let (saved, ()) = rewrite_save(engine, doc, s, path, false, |s, target| {
            // A signed document is never rewritten by a plain Save, even when
            // pages were deleted (M18): append the update so signed bytes stay.
            let save_res = if s.save_rewrites() && edits_craft::sign::is_signed(s).unwrap_or(false) {
                s.save_appending(target)
            } else {
                s.save(target)
            };
            save_res.map_err(|e| format!("could not save {}: {e}", target.display()))?;
            Ok(())
        })?;
        Ok(saved)
    })
    .await
}

/// Writes the document as it is now to `path`, a new file, and stays on its
/// own file with its changes unsaved (Save a copy, agents M14).
#[tauri::command]
pub async fn save_copy(app: tauri::AppHandle, doc: DocId, path: String) -> Result<Saved, CmdError> {
    with_session(app, doc, move |_, s| {
        let t = std::time::Instant::now();
        let target = PathBuf::from(path);
        s.save_copy(&target).map_err(|e| format!("could not save a copy to {}: {e}", target.display()))?;
        Ok(Saved { status: s.status(), path: target.display().to_string(), ms: t.elapsed().as_secs_f64() * 1000.0 })
    })
    .await
}

/// After a save from `before`: its recovery file goes, the session's (if
/// any work is left) is written.
pub(crate) fn saved_elsewhere(before: &std::path::Path, s: &Session) {
    forget_recovery(before);
    persist(s);
}

#[tauri::command]
pub async fn edit_status(app: tauri::AppHandle, doc: DocId) -> Result<Status, CmdError> {
    with_session(app, doc, move |_, s| Ok(s.status())).await
}

/// When unsaved work for `doc` was kept after edits last closed without
/// saving it (Unix ms), or null.
#[tauri::command]
pub fn recovery_offer(edits: tauri::State<'_, EditState>, doc: DocId) -> Option<u64> {
    edits.recovery().get(&doc).map(|r| r.written as u64)
}

/// Brings back the unsaved work offered by `recovery_offer`.
#[tauri::command]
pub async fn recovery_restore(app: tauri::AppHandle, doc: DocId) -> Result<Changed, CmdError> {
    use tauri::Manager;
    let r = app.state::<EditState>().recovery().remove(&doc).ok_or("nothing to restore")?;
    mutate(app, doc, move |s| Ok(s.restore(r)?)).await
}

/// Gives up kept or current unsaved work for `doc` (the reader chose not to keep it).
#[tauri::command]
pub fn recovery_discard(edits: tauri::State<'_, EditState>, doc: DocId) {
    edits.recovery().remove(&doc);
    if let Some(slot) = edits.slot(doc)
        && let Ok(s) = slot.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
    {
        forget_recovery(s.path());
    }
}

/// Draws every annotation and form field into the pages (undoable until saved).
#[tauri::command]
pub async fn flatten_doc(app: tauri::AppHandle, doc: DocId) -> Result<Changed, CmdError> {
    mutate(app, doc, move |s| Ok(s.flatten()?)).await
}

/// The Windows user name, as the default author of annotations.
#[tauri::command]
pub fn user_name() -> String {
    std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default()
}

/// Gives pages the text recognised on them (one undo step per OCR run) and
/// shows it, if the page list is still `keys`. Returns the new undo state.
pub(crate) fn commit_ocr(
    app: &tauri::AppHandle,
    doc: DocId,
    keys: &[u32],
    run: u64,
    layers: Vec<(u32, edits_edit::OcrLayer)>,
) -> Result<Status, CmdError> {
    use tauri::Manager;
    let state = app.state::<crate::AppState>();
    let slot = app.state::<EditState>().slot(doc).ok_or("the document was closed")?;
    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    let s = guard.as_mut().map_err(|e| CmdError::Msg(e.clone()))?;
    if s.page_keys() != keys {
        return Err("the pages changed while their text was being read".into());
    }
    let mut pages: Vec<u32> = layers.iter().map(|l| l.0).collect();
    let eff = s.set_page_text(run, layers)?;
    // The layer is invisible: only text is read again (plus any closed live hole).
    pages = merge_pages(pages, &eff.redraw);
    state.engine.set_overlay_text(doc, s.tail(), pages)?;
    persist(s);
    Ok(s.status())
}

/// The page keys of a document now, and whether it can be changed.
pub(crate) fn page_keys(app: &tauri::AppHandle, doc: DocId) -> Result<Vec<u32>, CmdError> {
    use tauri::Manager;
    let slot = app.state::<EditState>().slot(doc).ok_or("the document was closed")?;
    let guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    let s = guard.as_ref().map_err(|e| CmdError::Msg(e.clone()))?;
    Ok(s.page_keys())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_documents_never_touch_recovery_files() {
        let dir = std::env::temp_dir().join(format!("edits-silent-recovery-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        test_recovery_dir();
        let pdf = dir.join("Report.pdf");
        std::fs::write(&pdf, edits_edit::blank_pdf(612.0, 792.0, 1, None)).unwrap();
        // The reader's unsaved work from a session that crashed.
        let file = recovery_file(&pdf).unwrap();
        std::fs::write(&file, b"the reader's work").unwrap();

        let st = EditState::default();
        st.open(1, pdf.clone(), 1, "", Mode::Silent);
        assert!(st.slot(1).is_some_and(|s| s.lock().unwrap().is_ok()));
        assert!(st.recovery().is_empty());
        PerDoc::closed(&st, 1);
        assert!(st.slots().is_empty());
        assert_eq!(std::fs::read(&file).unwrap(), b"the reader's work");

        // A tab's close does remove it (the test sees the right file).
        st.open(2, pdf, 1, "", Mode::Tab);
        PerDoc::closed(&st, 2);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn slow_op_on_doc_a_does_not_block_doc_b() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        let dir = std::env::temp_dir().join(format!("edits-perdoc-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pdf1 = dir.join("a.pdf");
        let pdf2 = dir.join("b.pdf");
        std::fs::write(&pdf1, edits_edit::blank_pdf(612.0, 792.0, 1, None)).unwrap();
        std::fs::write(&pdf2, edits_edit::blank_pdf(612.0, 792.0, 1, None)).unwrap();

        let st = Arc::new(EditState::default());
        st.open(1, pdf1, 1, "", Mode::Tab);
        st.open(2, pdf2.clone(), 1, "", Mode::Tab);

        let (locked_tx, locked_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let slot1 = st.slot(1).unwrap();
        let holder = std::thread::spawn(move || {
            let _guard = slot1.lock().unwrap();
            locked_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        locked_rx.recv().unwrap();

        let t0 = Instant::now();
        // Doc 2 snapshot, with_live, and opening/closing doc 3 all run without blocking on doc 1.
        assert!(st.export_snapshot(2).is_ok());
        assert_eq!(
            st.with_live(2, |live| {
                assert!(!live);
                42
            }),
            42
        );
        assert!(!st.with_live(999, |live| live));
        st.open(3, pdf2, 1, "", Mode::Tab);
        st.closed(3);
        assert!(t0.elapsed() < Duration::from_secs(2));

        release_tx.send(()).unwrap();
        holder.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn show_effect_merges_and_dedups_pages_and_redraw() {
        assert_eq!(merge_pages(vec![2, 0], &[0, 1]), vec![0, 1, 2]);
        assert_eq!(merge_pages(vec![], &[3, 1, 3]), vec![1, 3]);
    }

    #[test]
    fn changed_flags_do_not_collide_with_flattened_structs() {
        let status = edits_edit::Status { dirty: true, can_undo: true, can_redo: false };
        let changed =
            Changed { status, pages: vec![0], info: None, layout: None, fields_changed: true, outline_changed: true };
        let sc = crate::scripts::ScriptChanged {
            changed,
            ok: true,
            message: None,
            fields: vec![],
            effects: Default::default(),
        };
        let v = serde_json::to_value(&sc).unwrap();
        assert_eq!(v["fields_changed"], serde_json::json!(true));
        assert_eq!(v["outline_changed"], serde_json::json!(true));
        assert_eq!(v["fields"], serde_json::json!([]));
    }

    fn some_changed() -> Changed {
        let status = edits_edit::Status { dirty: true, can_undo: true, can_redo: false };
        Changed { status, pages: vec![0], info: None, layout: None, fields_changed: false, outline_changed: false }
    }

    #[test]
    fn changed_has_no_id_field() {
        let v = serde_json::to_value(some_changed()).unwrap();
        assert!(v.get("id").is_none(), "{v}");
    }

    #[test]
    fn with_id_serialises_single_id_key() {
        let link: crate::linkedit::LinkChanged = WithId { changed: some_changed(), id: "L7".to_string() };
        let raw = serde_json::to_string(&link).unwrap();
        assert_eq!(raw.matches("\"id\"").count(), 1, "{raw}");
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["id"], serde_json::json!("L7"));
        assert_eq!(v["pages"], serde_json::json!([0]));
        assert!(v["status"]["dirty"].as_bool().unwrap());
        assert!(v.get("info").is_some());

        let annot = WithId { changed: some_changed(), id: 12 as AnnotId };
        let raw = serde_json::to_string(&annot).unwrap();
        assert_eq!(raw.matches("\"id\"").count(), 1, "{raw}");
        assert_eq!(serde_json::from_str::<serde_json::Value>(&raw).unwrap()["id"], serde_json::json!(12));
    }

    #[test]
    fn saved_elsewhere_removes_old_recovery_and_leaves_no_stale_file() {
        let dir = std::env::temp_dir().join(format!("edits-saved-elsewhere-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        test_recovery_dir();
        let orig = dir.join("orig.pdf");
        let saved = dir.join("saved.pdf");
        std::fs::write(&orig, edits_edit::blank_pdf(612.0, 792.0, 1, None)).unwrap();

        let mut s = Session::open(&orig).unwrap();
        let mut note = edits_edit::Annot::new(0, edits_edit::Kind::Note);
        note.rect = [10.0, 10.0, 30.0, 30.0];
        note.contents = "unsaved".into();
        s.add(note).unwrap();
        persist(&s);
        let old_rec = recovery_file(&orig).unwrap();
        assert!(old_rec.exists());

        s.save(&saved).unwrap();
        saved_elsewhere(&orig, &s);
        assert!(!old_rec.exists(), "old path recovery file must be removed after Save As");
        assert!(!recovery_file(&saved).unwrap().exists(), "clean saved session must not leave a recovery file");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
