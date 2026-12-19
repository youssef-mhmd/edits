//! PDF/A conformance checks (M19): checks the document as on screen against
//! PDF/A-2b or PDF/A-3b through `edits-craft` (`pdfcraft-preflight`).

use edits_core::DocId;
use edits_craft::pdfa::{Level, PdfaReport, check_session, parse_level};

use crate::edit::with_session;

/// Checks `doc` against `level` ("PDF/A-2b" default, or "PDF/A-3b").
#[tauri::command]
pub async fn pdfa_check(app: tauri::AppHandle, doc: DocId, level: Option<String>) -> Result<PdfaReport, String> {
    let level = match level.as_deref() {
        Some(s) if !s.trim().is_empty() => parse_level(s).map_err(|e| e.to_string())?,
        _ => Level::A2b,
    };
    with_session(app, doc, move |_, s| check_session(s, level).map_err(|e| e.to_string())).await
}
