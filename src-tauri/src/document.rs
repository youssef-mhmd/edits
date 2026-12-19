//! Whole-document commands (PRD 5.8): protection with passwords and
//! permissions, applying redaction marks, document properties and taking
//! hidden data out.

use std::path::PathBuf;

use edits_core::DocId;
use edits_edit::{
    Clean, Cleaned, CompressLevel, Compressed, DocProperties, HiddenData, Properties, Protection, Redacted,
    SecurityInfo,
};

use crate::edit::{Changed, Saved, changed, with_session};

/// Refuses to rewrite a signed document unless the caller has confirmed that
/// breaking its signatures is intended (M18).
fn guard_signed(s: &edits_edit::Session, allow: Option<bool>) -> Result<(), String> {
    if !allow.unwrap_or(false) && edits_craft::sign::is_signed(s).unwrap_or(false) {
        return Err(
            "this document is signed; rewriting it will break its signatures (pass break_signatures: true to proceed)"
                .into(),
        );
    }
    Ok(())
}

/// How the document is protected now.
#[tauri::command]
pub async fn security_info(app: tauri::AppHandle, doc: DocId) -> Result<SecurityInfo, String> {
    with_session(app, doc, move |_, s| Ok(s.security())).await
}

/// Saves the document, to its own file or with `path` to a new one, written
/// anew and protected (or no longer protected) as `protection` says.
#[tauri::command]
pub async fn protect_doc(
    app: tauri::AppHandle,
    doc: DocId,
    path: Option<String>,
    protection: Protection,
    allow_break_signatures: Option<bool>,
) -> Result<Saved, String> {
    with_session(app, doc, move |engine, s| {
        guard_signed(s, allow_break_signatures)?;
        let t = std::time::Instant::now();
        let target = path.map(PathBuf::from).unwrap_or_else(|| s.path().to_path_buf());
        let before = s.path().to_path_buf();
        s.save_protected(&target, &protection).map_err(|e| format!("could not save {}: {e}", target.display()))?;
        s.take_layout_changed();
        s.take_redraw();
        crate::edit::saved_elsewhere(&before, s);
        let password = Some(s.password().to_string()).filter(|p| !p.is_empty());
        engine.reload_with_password(doc, Some(target.clone()), password).map_err(|e| e.to_string())?;
        Ok(Saved { status: s.status(), path: target.display().to_string(), ms: t.elapsed().as_secs_f64() * 1000.0 })
    })
    .await
}

/// What applying redaction marks saved.
#[derive(serde::Serialize)]
pub struct RedactSaved {
    #[serde(flatten)]
    pub saved: Saved,
    pub redacted: Redacted,
}

/// Saves the document (to its own file, or with `path` to a new one) with
/// every redaction mark applied: what lies under the marks is gone.
#[tauri::command]
pub async fn redact_apply(
    app: tauri::AppHandle,
    doc: DocId,
    path: Option<String>,
    allow_break_signatures: Option<bool>,
) -> Result<RedactSaved, String> {
    with_session(app, doc, move |engine, s| {
        guard_signed(s, allow_break_signatures)?;
        let t = std::time::Instant::now();
        let target = path.map(PathBuf::from).unwrap_or_else(|| s.path().to_path_buf());
        let before = s.path().to_path_buf();
        let redacted =
            s.apply_redactions(&target).map_err(|e| format!("could not redact {}: {e}", target.display()))?;
        s.take_layout_changed();
        s.take_redraw();
        crate::edit::saved_elsewhere(&before, s);
        let password = Some(s.password().to_string()).filter(|p| !p.is_empty());
        engine.reload_with_password(doc, Some(target.clone()), password).map_err(|e| e.to_string())?;
        let saved =
            Saved { status: s.status(), path: target.display().to_string(), ms: t.elapsed().as_secs_f64() * 1000.0 };
        Ok(RedactSaved { saved, redacted })
    })
    .await
}

/// The document's properties.
#[tauri::command]
pub async fn doc_properties(app: tauri::AppHandle, doc: DocId) -> Result<DocProperties, String> {
    with_session(app, doc, move |_, s| Ok(s.properties())).await
}

/// Changes the title, author, subject and keywords (one undo step).
#[tauri::command]
pub async fn props_set(app: tauri::AppHandle, doc: DocId, props: Properties) -> Result<Changed, String> {
    with_session(app, doc, move |engine, s| {
        s.set_properties(props).map_err(|e| e.to_string())?;
        changed(engine, doc, s, Vec::new(), None)
    })
    .await
}

/// Hidden data in the document as saved.
#[tauri::command]
pub async fn hidden_data(app: tauri::AppHandle, doc: DocId) -> Result<HiddenData, String> {
    with_session(app, doc, move |_, s| Ok(s.hidden_data())).await
}

/// What cleaning saved.
#[derive(serde::Serialize)]
pub struct CleanSaved {
    #[serde(flatten)]
    pub saved: Saved,
    pub cleaned: Cleaned,
}

/// Saves the document (to its own file, or with `path` to a new one)
/// written anew without what `clean` names.
#[tauri::command]
pub async fn clean_doc(
    app: tauri::AppHandle,
    doc: DocId,
    path: Option<String>,
    clean: Clean,
    allow_break_signatures: Option<bool>,
) -> Result<CleanSaved, String> {
    with_session(app, doc, move |engine, s| {
        guard_signed(s, allow_break_signatures)?;
        let t = std::time::Instant::now();
        let target = path.map(PathBuf::from).unwrap_or_else(|| s.path().to_path_buf());
        let before = s.path().to_path_buf();
        let cleaned =
            s.save_cleaned(&target, &clean).map_err(|e| format!("could not save {}: {e}", target.display()))?;
        s.take_layout_changed();
        s.take_redraw();
        crate::edit::saved_elsewhere(&before, s);
        let password = Some(s.password().to_string()).filter(|p| !p.is_empty());
        engine.reload_with_password(doc, Some(target.clone()), password).map_err(|e| e.to_string())?;
        let saved =
            Saved { status: s.status(), path: target.display().to_string(), ms: t.elapsed().as_secs_f64() * 1000.0 };
        Ok(CleanSaved { saved, cleaned })
    })
    .await
}

/// What compressing saved.
#[derive(serde::Serialize)]
pub struct CompressSaved {
    #[serde(flatten)]
    pub saved: Saved,
    pub compressed: Compressed,
}

/// Saves the document (to its own file, or with `path` to a new one)
/// written anew and made smaller as `level` says.
#[tauri::command]
pub async fn compress_doc(
    app: tauri::AppHandle,
    doc: DocId,
    path: Option<String>,
    level: CompressLevel,
    allow_break_signatures: Option<bool>,
) -> Result<CompressSaved, String> {
    with_session(app, doc, move |engine, s| {
        guard_signed(s, allow_break_signatures)?;
        let t = std::time::Instant::now();
        let target = path.map(PathBuf::from).unwrap_or_else(|| s.path().to_path_buf());
        let before = s.path().to_path_buf();
        let compressed =
            s.save_compressed(&target, level).map_err(|e| format!("could not save {}: {e}", target.display()))?;
        s.take_layout_changed();
        s.take_redraw();
        crate::edit::saved_elsewhere(&before, s);
        let password = Some(s.password().to_string()).filter(|p| !p.is_empty());
        engine.reload_with_password(doc, Some(target.clone()), password).map_err(|e| e.to_string())?;
        let saved =
            Saved { status: s.status(), path: target.display().to_string(), ms: t.elapsed().as_secs_f64() * 1000.0 };
        Ok(CompressSaved { saved, compressed })
    })
    .await
}
