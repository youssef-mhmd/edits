//! Word tabs (M15): a `.docx` is held as an `edits_docx::DocxDoc` and shown as
//! a PDF that WordCraft lays out (the view file), opened on the engine like any
//! other document, so rendering, page text and search need nothing new. Each
//! change writes a new view file and reloads the engine on it; the old one is
//! removed. The view is never edited as a PDF: Word tabs have no edit session,
//! and `edit::with_session` refuses them.
//!
//! All work runs off the interface thread (`spawn_blocking`); each document
//! has its own lock, so laying out one never holds up another.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use edits_core::{DocId, DocInfo, Engine};
use edits_docx::{DocxDoc, DocxField, DocxPara};
use serde::Serialize;
use tauri::Manager;

/// What edit commands answer for a Word tab.
pub const NOT_PDF: &str = "a Word document: use the docx_* tools or save it as PDF";

/// Where view files go: `<data dir>/docx-view`.
static VIEW_DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn set_view_dir(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    let _ = VIEW_DIR.set(dir);
}

fn view_dir() -> PathBuf {
    VIEW_DIR.get().cloned().unwrap_or_else(|| std::env::temp_dir().join("edits-docx-view"))
}

/// A hash of a path, as the recovery files use (FNV-1a of the lower-case path).
fn path_key(path: &Path) -> String {
    let key = path.display().to_string().to_lowercase();
    let h = key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    format!("{h:016x}")
}

/// The `n`th view file of the document at `path`.
fn view_path(dir: &Path, path: &Path, n: u64) -> PathBuf {
    dir.join(format!("{}-{n}.pdf", path_key(path)))
}

/// Removes the views of `path` in `dir` other than `keep` (old ones, and
/// those a session that crashed left behind). Files still open elsewhere
/// stay until the next time.
fn clean_views(dir: &Path, path: &Path, keep: Option<&Path>) {
    let prefix = format!("{}-", path_key(path));
    let Ok(list) = std::fs::read_dir(dir) else { return };
    for e in list.flatten() {
        let p = e.path();
        let ours = e.file_name().to_string_lossy().starts_with(&prefix) && p.extension().is_some_and(|x| x == "pdf");
        if ours && Some(p.as_path()) != keep {
            let _ = std::fs::remove_file(&p);
        }
    }
}

struct Entry {
    doc: DocxDoc,
    /// The .docx file the tab saves to.
    path: PathBuf,
    view: PathBuf,
    n: u64,
}

#[derive(Clone, Default)]
pub struct DocxState(Arc<Mutex<HashMap<DocId, Arc<Mutex<Entry>>>>>);

impl DocxState {
    pub fn is_docx(&self, doc: DocId) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&doc)
    }

    fn get(&self, doc: DocId) -> Result<Arc<Mutex<Entry>>, String> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&doc)
            .cloned()
            .ok_or_else(|| format!("no Word document with id {doc}"))
    }

    /// The view PDF the tab shows now (printing lays it out).
    pub fn view_of(&self, doc: DocId) -> Option<PathBuf> {
        let e = self.get(doc).ok()?;
        let e = e.lock().unwrap_or_else(|e| e.into_inner());
        Some(e.view.clone())
    }

    /// Drops a tab's document and its view file.
    pub fn closed(&self, doc: DocId) {
        let e = self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&doc);
        if let Some(e) = e {
            let e = e.lock().unwrap_or_else(|e| e.into_inner());
            clean_views(&view_dir(), &e.path, None);
        }
    }
}

#[cfg(test)]
impl DocxState {
    /// An open Word tab for `doc`, saving to `path`.
    pub fn track(&self, doc: DocId, path: &Path) {
        let e = Entry { doc: DocxDoc::from_text(""), path: path.to_path_buf(), view: path.to_path_buf(), n: 0 };
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(doc, Arc::new(Mutex::new(e)));
    }
}

impl crate::docs::PerDoc for DocxState {
    /// After the engine let go of the view file.
    fn closed(&self, doc: DocId) {
        DocxState::closed(self, doc);
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct DocxStatus {
    pub path: String,
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub pages: u32,
}

#[derive(Serialize)]
pub struct DocxOpened {
    pub info: DocInfo,
    pub status: DocxStatus,
}

#[derive(Serialize)]
pub struct DocxChanged {
    pub info: DocInfo,
    pub status: DocxStatus,
}

fn status(e: &Entry, pages: u32) -> DocxStatus {
    DocxStatus {
        path: e.path.display().to_string(),
        dirty: e.doc.dirty(),
        can_undo: e.doc.can_undo(),
        can_redo: e.doc.can_redo(),
        pages,
    }
}

/// Lays the document out again and shows it: a new view file, the engine
/// reloaded on it, the old file removed.
fn relayout(engine: &Engine, id: DocId, e: &mut Entry) -> Result<DocInfo, String> {
    let pdf = e.doc.to_pdf().map_err(|x| x.to_string())?;
    let dir = view_dir();
    let next = view_path(&dir, &e.path, e.n + 1);
    std::fs::write(&next, pdf).map_err(|x| x.to_string())?;
    if let Err(x) = engine.reload(id, Some(next.clone())) {
        let _ = std::fs::remove_file(&next);
        return Err(x.to_string());
    }
    let old = std::mem::replace(&mut e.view, next);
    e.n += 1;
    let _ = std::fs::remove_file(old);
    engine.info(id).map_err(|x| x.to_string())
}

/// Runs `f` on a Word tab's document off the interface thread; when it
/// answers that it changed the document, lays it out and shows it again. A
/// change whose layout fails is taken back.
async fn with_docx<R: Send + 'static>(
    app: tauri::AppHandle,
    doc: DocId,
    f: impl FnOnce(&mut DocxDoc) -> Result<(R, bool), String> + Send + 'static,
) -> Result<(R, Option<DocxChanged>), String> {
    let entry = app.state::<DocxState>().get(doc)?;
    tauri::async_runtime::spawn_blocking(move || {
        let engine = app.state::<crate::AppState>().engine.clone();
        let mut e = entry.lock().unwrap_or_else(|x| x.into_inner());
        let (r, changed) = f(&mut e.doc)?;
        if !changed {
            return Ok((r, None));
        }
        match relayout(&engine, doc, &mut e) {
            Ok(info) => {
                let status = status(&e, info.page_count);
                Ok((r, Some(DocxChanged { info, status })))
            }
            Err(x) => {
                e.doc.undo();
                Err(format!("could not lay out the change: {x}"))
            }
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// What a change command answers: the new view, or the status when nothing changed.
#[derive(Serialize)]
pub struct DocxAnswer<R> {
    pub result: R,
    /// The new view's pages, when the document changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info: Option<DocInfo>,
    pub status: DocxStatus,
}

async fn answer<R: Send + 'static>(
    app: tauri::AppHandle,
    doc: DocId,
    f: impl FnOnce(&mut DocxDoc) -> Result<(R, bool), String> + Send + 'static,
) -> Result<DocxAnswer<R>, String> {
    let (result, changed) = with_docx(app.clone(), doc, f).await?;
    Ok(match changed {
        Some(c) => DocxAnswer { result, info: Some(c.info), status: c.status },
        None => DocxAnswer { result, info: None, status: current_status(&app, doc)? },
    })
}

fn current_status(app: &tauri::AppHandle, doc: DocId) -> Result<DocxStatus, String> {
    let entry = app.state::<DocxState>().get(doc)?;
    let pages = app.state::<crate::AppState>().engine.info(doc).map(|i| i.page_count).unwrap_or(0);
    let e = entry.lock().unwrap_or_else(|x| x.into_inner());
    Ok(status(&e, pages))
}

/// Whether `path` names a Word document edits opens as one.
pub fn is_docx_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("docx"))
}

/// Opens a .docx: reads it, lays it out, and opens the view on the engine.
#[tauri::command]
pub async fn docx_open(app: tauri::AppHandle, path: String, password: Option<String>) -> Result<DocxOpened, String> {
    let engine = app.state::<crate::AppState>().engine.clone();
    let app2 = app.clone();
    let (info, entry) = tauri::async_runtime::spawn_blocking(move || {
        let path = PathBuf::from(path);
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let doc = DocxDoc::from_bytes(&bytes, password.as_deref()).map_err(|e| e.to_string())?;
        let pdf = doc.to_pdf().map_err(|e| e.to_string())?;
        let dir = view_dir();
        clean_views(&dir, &path, None);
        let view = view_path(&dir, &path, 0);
        std::fs::write(&view, pdf).map_err(|e| e.to_string())?;
        let info = engine.open(view.clone(), None).map_err(|e| e.to_string())?;
        Ok::<_, String>((info, Entry { doc, path, view, n: 0 }))
    })
    .await
    .map_err(|e| e.to_string())??;
    let status = status(&entry, info.page_count);
    app2.state::<DocxState>().0.lock().unwrap_or_else(|e| e.into_inner()).insert(info.doc, Arc::new(Mutex::new(entry)));
    crate::text::start_index(app2.state::<crate::AppState>().engine.clone(), info.doc);
    Ok(DocxOpened { info, status })
}

#[tauri::command]
pub async fn docx_paragraphs(app: tauri::AppHandle, doc: DocId, find: Option<String>) -> Result<Vec<DocxPara>, String> {
    let mut list = with_docx(app, doc, |d| Ok((d.paragraphs(), false))).await?.0;
    // Agents' `find` (M14), compared as every `find` is.
    if let Some(f) = find.filter(|f| !crate::agent::find::norm_text(f).is_empty()) {
        list.retain(|p| crate::agent::find::matches_text(&p.text, &f));
    }
    Ok(list)
}

#[tauri::command]
pub async fn docx_fields(app: tauri::AppHandle, doc: DocId) -> Result<Vec<DocxField>, String> {
    Ok(with_docx(app, doc, |d| Ok((d.fields(), false))).await?.0)
}

#[tauri::command]
pub async fn docx_status(app: tauri::AppHandle, doc: DocId) -> Result<DocxStatus, String> {
    current_status(&app, doc)
}

/// Runs a change and answers whether it changed the document.
fn changing<R>(
    d: &mut DocxDoc,
    f: impl FnOnce(&mut DocxDoc) -> Result<R, edits_docx::DocxError>,
) -> Result<(R, bool), String> {
    let before = d.generation();
    let r = f(d).map_err(|e| e.to_string())?;
    Ok((r, d.generation() != before))
}

/// Gives paragraph `id` new text; no text removes it.
#[tauri::command]
pub async fn docx_set(
    app: tauri::AppHandle,
    doc: DocId,
    id: String,
    text: Option<String>,
) -> Result<DocxAnswer<()>, String> {
    answer(app, doc, move |d| {
        changing(d, |d| match &text {
            Some(t) => d.set_paragraph(&id, t),
            None => d.delete_paragraph(&id),
        })
    })
    .await
}

#[tauri::command]
pub async fn docx_replace(
    app: tauri::AppHandle,
    doc: DocId,
    find: String,
    with: String,
    all: bool,
    match_case: bool,
) -> Result<DocxAnswer<usize>, String> {
    answer(app, doc, move |d| changing(d, |d| d.replace(&find, &with, all, match_case))).await
}

#[tauri::command]
pub async fn docx_field_set(
    app: tauri::AppHandle,
    doc: DocId,
    values: Vec<(String, String)>,
) -> Result<DocxAnswer<()>, String> {
    answer(app, doc, move |d| changing(d, |d| d.set_fields(&values))).await
}

#[tauri::command]
pub async fn docx_undo(app: tauri::AppHandle, doc: DocId) -> Result<DocxAnswer<bool>, String> {
    answer(app, doc, |d| {
        let done = d.undo();
        Ok((done, done))
    })
    .await
}

#[tauri::command]
pub async fn docx_redo(app: tauri::AppHandle, doc: DocId) -> Result<DocxAnswer<bool>, String> {
    answer(app, doc, |d| {
        let done = d.redo();
        Ok((done, done))
    })
    .await
}

/// Writes `bytes` to `target` through a file beside it and a rename, so a
/// failed write never leaves a half file where the document was.
fn write_through_temp(target: &Path, bytes: &[u8]) -> Result<(), String> {
    edits_edit::write_atomic(target, bytes).map_err(|e| e.to_string())
}

/// Saves a Word tab: as .docx to its own file (`path` none) or another one,
/// which the tab then saves to; with `pdf` the view as a PDF to `path`, and
/// with `copy` a .docx copy to `path`, both leaving the tab as it was.
#[tauri::command]
pub async fn docx_save(
    app: tauri::AppHandle,
    doc: DocId,
    path: Option<String>,
    pdf: bool,
    copy: Option<bool>,
) -> Result<DocxStatus, String> {
    let entry = app.state::<DocxState>().get(doc)?;
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut e = entry.lock().unwrap_or_else(|x| x.into_inner());
        if pdf {
            let target = PathBuf::from(path.ok_or("give the PDF's path")?);
            let bytes = std::fs::read(&e.view).map_err(|x| x.to_string())?;
            write_through_temp(&target, &bytes)?;
        } else if copy == Some(true) {
            let target = PathBuf::from(path.ok_or("give the copy's path")?);
            let bytes = e.doc.to_docx().map_err(|x| x.to_string())?;
            write_through_temp(&target, &bytes)?;
        } else {
            let target = path.map(PathBuf::from).unwrap_or_else(|| e.path.clone());
            let bytes = e.doc.to_docx().map_err(|x| x.to_string())?;
            write_through_temp(&target, &bytes)?;
            if target != e.path {
                // The view keeps its name; later views follow the new path.
                e.path = target;
            }
            e.doc.mark_saved();
        }
        drop(e);
        current_status(&app2, doc)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Closes a Word tab's document; the front end then closes the engine's.
#[tauri::command]
pub fn docx_close(state: tauri::State<'_, DocxState>, doc: DocId) {
    state.closed(doc);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("edits-docx-view-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn views_are_named_by_path_and_count() {
        let d = Path::new("V");
        let a = view_path(d, Path::new("C:/x/Report.docx"), 0);
        assert_eq!(a, view_path(d, Path::new("c:/X/report.DOCX"), 0), "case aside, as Windows paths are");
        assert_ne!(a, view_path(d, Path::new("C:/x/Report.docx"), 1));
        assert_ne!(a, view_path(d, Path::new("C:/x/Other.docx"), 0));
        assert!(a.to_string_lossy().ends_with("-0.pdf"));
    }

    #[test]
    fn old_views_are_removed_and_others_kept() {
        let d = dir("clean");
        let doc = Path::new("C:/x/Report.docx");
        for n in 0..3 {
            std::fs::write(view_path(&d, doc, n), b"%PDF").unwrap();
        }
        let other = view_path(&d, Path::new("C:/x/Other.docx"), 0);
        std::fs::write(&other, b"%PDF").unwrap();
        let keep = view_path(&d, doc, 2);
        clean_views(&d, doc, Some(&keep));
        assert!(keep.exists() && other.exists());
        assert!(!view_path(&d, doc, 0).exists() && !view_path(&d, doc, 1).exists());
        clean_views(&d, doc, None);
        assert!(!keep.exists() && other.exists());
    }

    #[test]
    fn a_save_goes_through_a_file_beside_it() {
        let d = dir("save");
        let target = d.join("Report.docx");
        std::fs::write(&target, b"old").unwrap();
        write_through_temp(&target, b"new").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert!(!edits_edit::temp_path_for(&target).exists());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
    }
}
