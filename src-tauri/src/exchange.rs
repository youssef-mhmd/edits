//! Comment and form data exchange (`pdfcraft-xfdf`) and redaction audit
//! (`pdfcraft-audit`) commands (M22).

use std::path::PathBuf;

use edits_core::DocId;
use edits_craft::audit::audit_session;
use edits_craft::xfdf::{DataFormat, export_comments_xfdf, export_form_data, import_session};
use serde::Serialize;

use crate::edit::{Changed, fraction_rect, show_effect, with_session};
use crate::error::CmdError;

/// Writes `bytes` atomically beside `target` and renames it into place.
fn write_atomic(target: &std::path::Path, bytes: &[u8]) -> Result<String, CmdError> {
    edits_edit::write_atomic(target, bytes)?;
    Ok(target.display().to_string())
}

/// Exports all comments on `doc` (as shown on screen) to an XFDF file at `path`.
#[tauri::command]
pub async fn comments_export(app: tauri::AppHandle, doc: DocId, path: String) -> Result<String, CmdError> {
    with_session(app, doc, move |_, s| {
        let xml = export_comments_xfdf(s)?;
        write_atomic(&PathBuf::from(path), xml.as_bytes())
    })
    .await
}

/// Exports form data (and optionally comments for XFDF/FDF) to `path`.
#[tauri::command]
pub async fn form_data_export(
    app: tauri::AppHandle,
    doc: DocId,
    path: String,
    format: DataFormat,
    include_comments: Option<bool>,
) -> Result<String, CmdError> {
    let comments = include_comments.unwrap_or(false);
    with_session(app, doc, move |_, s| {
        let bytes = export_form_data(s, format, comments)?;
        write_atomic(&PathBuf::from(path), &bytes)
    })
    .await
}

/// Result of importing comments and/or form data into an open document.
#[derive(Serialize)]
pub struct Imported {
    pub comments: usize,
    pub fields: usize,
    pub rejected: Vec<String>,
    #[serde(flatten)]
    pub changed: Changed,
}

/// Imports comments and/or form data (XFDF, FDF, XML, CSV, or tab-delimited text)
/// from `path` into `doc` as one undo step.
#[tauri::command]
pub async fn data_import(app: tauri::AppHandle, doc: DocId, path: String) -> Result<Imported, CmdError> {
    let bytes = std::fs::read(&path).map_err(|e| format!("could not read {path}: {e}"))?;
    with_session(app, doc, move |engine, s| {
        let rep = import_session(s, &bytes)?;
        let ch = show_effect(engine, doc, s, rep.effect)?;
        Ok(Imported { comments: rep.comments, fields: rep.fields, rejected: rep.rejected, changed: ch })
    })
    .await
}

/// One redaction audit finding with page-fraction box (`[left, top, right, bottom]`).
#[derive(Serialize)]
pub struct AuditFindingView {
    pub page: u32,
    pub kind: String,
    pub rect: [f32; 4],
    pub covered_text: String,
}

/// Result of a redaction audit on the document as shown on screen.
#[derive(Serialize)]
pub struct AuditReportView {
    pub passed: bool,
    pub covered_text: usize,
    pub unapplied_marks: usize,
    pub hidden_under_white: usize,
    pub findings: Vec<AuditFindingView>,
}

/// Audits `doc` for opaque covers hiding extractable text and unapplied `/Redact` marks.
#[tauri::command]
pub async fn redaction_audit(app: tauri::AppHandle, doc: DocId) -> Result<AuditReportView, CmdError> {
    with_session(app, doc, move |engine, s| {
        let rep = audit_session(s)?;
        let mut findings = Vec::with_capacity(rep.findings.len());
        for f in rep.findings {
            let rect = fraction_rect(engine, doc, f.page, f.rect).unwrap_or([0.0; 4]);
            findings.push(AuditFindingView { page: f.page, kind: f.kind, rect, covered_text: f.covered_text });
        }
        Ok(AuditReportView {
            passed: rep.passed,
            covered_text: rep.covered_text,
            unapplied_marks: rep.unapplied_marks,
            hidden_under_white: rep.hidden_under_white,
            findings,
        })
    })
    .await
}

/// True if `doc` currently has any unapplied redaction marks (in the session or base file).
#[tauri::command]
pub async fn has_redact_marks(app: tauri::AppHandle, doc: DocId) -> Result<bool, CmdError> {
    with_session(app, doc, move |_, s| {
        let n = s.page_count().unwrap_or(0);
        for p in 0..n {
            let _ = s.import(p);
            if s.list(p).iter().any(|l| l.annot.kind == edits_edit::Kind::Redact) {
                return Ok(true);
            }
        }
        Ok(false)
    })
    .await
}
