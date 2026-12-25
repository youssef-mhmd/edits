//! Whole-document commands (PRD 5.8): protection with passwords and
//! permissions, applying redaction marks, document properties and taking
//! hidden data out.

use edits_core::DocId;
use edits_edit::{
    Clean, Cleaned, CompressLevel, Compressed, DocProperties, HiddenData, Properties, Protection, Redacted,
    SecurityInfo,
};

use crate::edit::{Changed, Saved, mutate, rewrite_save, with_session};
use crate::error::CmdError;

/// Refuses to rewrite a signed document unless the caller has confirmed that
/// breaking its signatures is intended (M18).
fn guard_signed(s: &edits_edit::Session, allow: Option<bool>) -> Result<(), CmdError> {
    if !allow.unwrap_or(false) && edits_craft::sign::is_signed(s).unwrap_or(false) {
        return Err(CmdError::coded(
            crate::error::ErrorCode::Signed,
            "this document is signed; rewriting it will break its signatures (pass break_signatures: true to proceed)",
        ));
    }
    Ok(())
}

/// How the document is protected now.
#[tauri::command]
pub async fn security_info(app: tauri::AppHandle, doc: DocId) -> Result<SecurityInfo, CmdError> {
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
) -> Result<Saved, CmdError> {
    with_session(app, doc, move |engine, s| {
        guard_signed(s, allow_break_signatures)?;
        let (saved, ()) = rewrite_save(engine, doc, s, path, true, |s, target| {
            s.save_protected(target, &protection).map_err(|e| format!("could not save {}: {e}", target.display()))?;
            Ok(())
        })?;
        Ok(saved)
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
) -> Result<RedactSaved, CmdError> {
    with_session(app, doc, move |engine, s| {
        guard_signed(s, allow_break_signatures)?;
        let (saved, redacted) = rewrite_save(engine, doc, s, path, true, |s, target| {
            Ok(s.apply_redactions(target).map_err(|e| format!("could not redact {}: {e}", target.display()))?)
        })?;
        Ok(RedactSaved { saved, redacted })
    })
    .await
}

/// The document's properties.
#[tauri::command]
pub async fn doc_properties(app: tauri::AppHandle, doc: DocId) -> Result<DocProperties, CmdError> {
    with_session(app, doc, move |_, s| Ok(s.properties())).await
}

/// Changes the title, author, subject and keywords (one undo step).
#[tauri::command]
pub async fn props_set(app: tauri::AppHandle, doc: DocId, props: Properties) -> Result<Changed, CmdError> {
    mutate(app, doc, move |s| Ok(s.set_properties(props)?)).await
}

/// Hidden data in the document as saved.
#[tauri::command]
pub async fn hidden_data(app: tauri::AppHandle, doc: DocId) -> Result<HiddenData, CmdError> {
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
) -> Result<CleanSaved, CmdError> {
    with_session(app, doc, move |engine, s| {
        guard_signed(s, allow_break_signatures)?;
        let (saved, cleaned) = rewrite_save(engine, doc, s, path, true, |s, target| {
            Ok(s.save_cleaned(target, &clean).map_err(|e| format!("could not save {}: {e}", target.display()))?)
        })?;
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
) -> Result<CompressSaved, CmdError> {
    with_session(app, doc, move |engine, s| {
        guard_signed(s, allow_break_signatures)?;
        let (saved, compressed) = rewrite_save(engine, doc, s, path, true, |s, target| {
            Ok(s.save_compressed(target, level).map_err(|e| format!("could not save {}: {e}", target.display()))?)
        })?;
        Ok(CompressSaved { saved, compressed })
    })
    .await
}
