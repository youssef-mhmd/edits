//! Print layouts (M26): the pages to print laid out on sheets by
//! `edits_craft::print` (`pdfcraft-print`), from the document as on screen.
//!
//! `print_layout` writes the sheets as a PDF in `<data dir>/print` and opens
//! it in the engine as a document with no tab: the dialog's previews and the
//! printed pictures are its pages. `print_close` closes it and removes the
//! file. `print_save` writes the sheets where an agent asks.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use edits_core::DocId;
use edits_craft::print::{PrintOptions, SheetView, impose_doc};
use serde::Serialize;
use tauri::Manager;

static DIR: OnceLock<PathBuf> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);

/// Sheets documents open in the engine, and their files.
static OPEN: Mutex<Option<HashMap<DocId, PathBuf>>> = Mutex::new(None);

/// Sets where sheets go and removes any a crash left behind.
pub fn set_dir(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(list) = std::fs::read_dir(&dir) {
        for e in list.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let _ = DIR.set(dir);
}

fn dir() -> PathBuf {
    DIR.get().cloned().unwrap_or_else(|| std::env::temp_dir().join("edits-print"))
}

/// The document as on screen: a PDF tab's file with its unsaved update, or
/// a Word tab's view.
fn source(app: &tauri::AppHandle, doc: DocId) -> Result<edits_craft::Shown, String> {
    if let Some(view) = app.state::<crate::docx::DocxState>().view_of(doc) {
        let data = std::fs::read(&view).map_err(|e| e.to_string())?;
        return edits_craft::open_bytes(Arc::new(data), "").map_err(|e| e.to_string());
    }
    // Never a page with a paragraph's hole in it.
    let _reading = crate::textedit::reading(app, doc)?;
    let snap = app.state::<crate::edit::EditState>().export_snapshot(doc)?;
    let mut data = std::fs::read(&snap.path).map_err(|e| e.to_string())?;
    data.extend_from_slice(&snap.tail);
    edits_craft::open_bytes(Arc::new(data), &snap.password).map_err(|e| e.to_string())
}

fn impose(app: &tauri::AppHandle, doc: DocId, options: &PrintOptions) -> Result<edits_craft::print::Imposed, String> {
    let shown = source(app, doc)?;
    // Page numbers are the screen's: a file PdfCraft counts otherwise (damaged)
    // is not laid out, and the dialog prints its pages one to a sheet.
    let ours = app.state::<crate::AppState>().engine.info(doc).map_err(|e| e.to_string())?.page_count as usize;
    let theirs = edits_craft::print::display_sizes(&shown).len();
    if theirs != ours {
        return Err(format!("this file is damaged: {theirs} pages are read for printing, {ours} are shown"));
    }
    impose_doc(&shown, options).map_err(|e| e.to_string())
}

/// Sheets ready to preview and print.
#[derive(Serialize)]
pub struct PrintLayout {
    /// The sheets as an engine document (no tab): render its pages.
    pub doc: DocId,
    pub sheets: Vec<SheetView>,
}

/// Lays out `doc`'s pages for `options` and opens the sheets in the engine.
#[tauri::command]
pub async fn print_layout(app: tauri::AppHandle, doc: DocId, options: PrintOptions) -> Result<PrintLayout, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let r = impose(&app, doc, &options)?;
        let dir = dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("sheets-{}-{}.pdf", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&path, &r.pdf).map_err(|e| e.to_string())?;
        let engine = &app.state::<crate::AppState>().engine;
        let info = match engine.open(&path, None) {
            Ok(i) => i,
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                return Err(e.to_string());
            }
        };
        OPEN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(info.doc, path);
        Ok(PrintLayout { doc: info.doc, sheets: r.sheets })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Closes a sheets document from [`print_layout`] and removes its file.
/// Anything else is left alone.
#[tauri::command]
pub fn print_close(app: tauri::AppHandle, doc: DocId) {
    let path = OPEN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().remove(&doc);
    if let Some(path) = path {
        app.state::<crate::AppState>().engine.close(doc);
        let _ = std::fs::remove_file(path);
    }
}

/// What `print_save` wrote.
#[derive(Serialize)]
pub struct PrintSaved {
    pub path: String,
    pub sheets: Vec<SheetView>,
}

/// Writes `doc`'s sheets for `options` to `path` (a temporary file renamed
/// over it, so a failed write leaves what was there).
#[tauri::command]
pub async fn print_save(
    app: tauri::AppHandle,
    doc: DocId,
    options: PrintOptions,
    path: String,
) -> Result<PrintSaved, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let r = impose(&app, doc, &options)?;
        write_over(Path::new(&path), &r.pdf)?;
        Ok(PrintSaved { path, sheets: r.sheets })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn write_over(path: &Path, data: &[u8]) -> Result<(), String> {
    edits_edit::write_atomic(path, data).map_err(|e| e.to_string())
}
