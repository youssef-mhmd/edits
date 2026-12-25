//! Accessibility checker commands (M20): runs Acrobat's 32 rules through
//! `edits-craft` (`pdfcraft-a11y`), applies plain undoable fixes (document
//! language, title shown in the title bar), and saves the HTML report.

use std::path::PathBuf;

use edits_core::DocId;
use edits_craft::a11y::{A11yReport, Options, check_session, report_html_session};

use crate::edit::{Changed, mutate, with_session};
use crate::error::CmdError;

/// Checks `doc` (as shown on screen, including unsaved edits) against
/// Acrobat's 32 accessibility rules in 7 categories.
#[tauri::command]
pub async fn a11y_check(app: tauri::AppHandle, doc: DocId) -> Result<A11yReport, CmdError> {
    with_session(app, doc, move |_, s| Ok(check_session(s, &Options::default())?)).await
}

/// Sets the document's primary language (`/Lang`) as an undoable session edit.
#[tauri::command]
pub async fn a11y_fix_language(app: tauri::AppHandle, doc: DocId, lang: String) -> Result<Changed, CmdError> {
    mutate(app, doc, move |s| Ok(s.set_document_language(&lang)?)).await
}

/// Sets `/ViewerPreferences /DisplayDocTitle true` and optionally `/Info /Title`,
/// as one undoable session edit.
#[tauri::command]
pub async fn a11y_fix_title(app: tauri::AppHandle, doc: DocId, title: Option<String>) -> Result<Changed, CmdError> {
    mutate(app, doc, move |s| Ok(s.set_display_doc_title(title.as_deref())?)).await
}

/// Writes the self-contained HTML accessibility report to `path`.
#[tauri::command]
pub async fn a11y_save_report(
    app: tauri::AppHandle,
    doc: DocId,
    path: String,
    lang: Option<String>,
) -> Result<String, CmdError> {
    with_session(app, doc, move |_, s| {
        let name =
            s.path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "document.pdf".into());
        let date = edits_edit::pdf_date_now();
        let lang = lang.as_deref().filter(|l| !l.trim().is_empty()).unwrap_or("en");
        let html = report_html_session(s, &name, &date, lang, &Options::default())?;
        let target = PathBuf::from(&path);
        std::fs::write(&target, html).map_err(|e| format!("could not write {}: {e}", target.display()))?;
        Ok(target.display().to_string())
    })
    .await
}

/// Returns the HTML accessibility report string (for agents requesting `html: true`).
pub(crate) async fn report_html(app: tauri::AppHandle, doc: DocId) -> Result<String, CmdError> {
    with_session(app, doc, move |_, s| {
        let name =
            s.path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "document.pdf".into());
        let date = edits_edit::pdf_date_now();
        Ok(report_html_session(s, &name, &date, "en", &Options::default())?)
    })
    .await
}
