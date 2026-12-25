//! Certificate signatures (M18): listing and verifying signatures in the
//! document as on screen, and signing with a `.pfx`/`.p12` digital ID
//! through `edits-craft` (`pdfcraft-sign`).

use std::sync::Arc;

use edits_core::DocId;
use edits_craft::sign::{Appearance, Graphic, SignOptions, Signature};
use serde::{Deserialize, Serialize};

use crate::edit::{Saved, with_session};
use crate::error::CmdError;

/// One signature field for the Signatures panel and agents: geometry is in
/// page fractions (left, top, right, bottom), page from 0.
#[derive(Serialize)]
pub struct SignatureOut {
    pub field: String,
    pub signed: bool,
    pub read_only: bool,
    pub page: Option<u32>,
    pub rect: Option<[f32; 4]>,
    pub visible: bool,
    pub signer: Option<String>,
    pub issuer: Option<String>,
    pub date: Option<String>,
    pub reason: Option<String>,
    pub location: Option<String>,
    pub status: &'static str,
    pub intact: bool,
    pub whole: bool,
    pub changes: Vec<&'static str>,
    pub changes_allowed: bool,
    pub certify: Option<u8>,
    pub doc_timestamp: bool,
    pub timestamp: bool,
    pub revision: usize,
    pub algorithm: Option<String>,
    pub details: Vec<String>,
}

fn to_out(engine: &edits_core::Engine, doc: DocId, s: Signature) -> SignatureOut {
    let rect = s.page.zip(s.rect).filter(|_| s.visible).and_then(|(page, r)| {
        Some(engine.page_map(doc, page).ok()?.rect_to_frac([r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32]))
    });
    SignatureOut {
        field: s.field,
        signed: s.signed,
        read_only: s.read_only,
        page: s.page,
        rect,
        visible: s.visible,
        signer: s.signer,
        issuer: s.issuer,
        date: s.date,
        reason: s.reason,
        location: s.location,
        status: s.status,
        intact: s.intact,
        whole: s.whole,
        changes: s.changes,
        changes_allowed: s.changes_allowed,
        certify: s.certify,
        doc_timestamp: s.doc_timestamp,
        timestamp: s.timestamp,
        revision: s.revision,
        algorithm: s.algorithm,
        details: s.details,
    }
}

/// Lists every signature field in the document as on screen (including
/// unsaved edits), with validity, integrity and changes after signing.
#[tauri::command]
pub async fn signatures_check(app: tauri::AppHandle, doc: DocId) -> Result<Vec<SignatureOut>, CmdError> {
    with_session(app, doc, move |engine, s| {
        let list = edits_craft::sign::signatures(s)?;
        Ok(list.into_iter().map(|sig| to_out(engine, doc, sig)).collect())
    })
    .await
}

/// True if the document already holds at least one signature or document
/// timestamp, so rewriting the whole file would break it.
#[tauri::command]
pub async fn doc_is_signed(app: tauri::AppHandle, doc: DocId) -> Result<bool, CmdError> {
    with_session(app, doc, move |_, s| Ok(edits_craft::sign::is_signed(s)?)).await
}

/// What the Sign with Certificate dialog or `sign_certificate` tool sends.
#[derive(Deserialize)]
pub struct SignRequest {
    /// Path to the `.pfx` / `.p12` digital ID file.
    pub cert_path: String,
    pub password: String,
    /// Existing unsigned signature field to sign, if any.
    #[serde(default)]
    pub field: Option<String>,
    /// 0-based page for a new signature field (default 0).
    #[serde(default)]
    pub page: Option<u32>,
    /// Left, top, right, bottom in page fractions for a visible signature.
    #[serde(default)]
    pub rect: Option<[f32; 4]>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub contact: Option<String>,
    /// Optional PNG/JPEG data URL (from `signatures.json`) for the appearance.
    #[serde(default)]
    pub graphic_data: Option<String>,
    /// Optional PNG/JPEG file path for the appearance.
    #[serde(default)]
    pub graphic_path: Option<String>,
    /// Save the signed file to this path instead of over the open file.
    #[serde(default)]
    pub path: Option<String>,
    /// Optional DocMDP certification permissions (1, 2 or 3).
    #[serde(default)]
    pub certify: Option<u8>,
}

/// What signing saved.
#[derive(Serialize)]
pub struct SignSaved {
    #[serde(flatten)]
    pub saved: Saved,
    pub field: String,
    pub signer: String,
    pub left_out: bool,
}

fn decode_graphic(data: Option<&str>, path: Option<&str>) -> Result<Option<Graphic>, CmdError> {
    let bytes = match (path, data) {
        (Some(p), _) => std::fs::read(p).map_err(|e| format!("cannot read {p}: {e}"))?,
        (None, Some(url)) => {
            let b64 = url.split_once(',').map_or(url, |(_, d)| d);
            edits_edit::image::decode_base64(b64).ok_or("the signature picture could not be read")?
        }
        (None, None) => return Ok(None),
    };
    let img = image::load_from_memory(&bytes)
        .map_err(|e| format!("the signature picture could not be read: {e}"))?
        .to_rgba8();
    let (width, height) = img.dimensions();
    Ok(Some(Graphic::Image { width, height, rgba: Arc::new(img.into_raw()) }))
}

/// Signs the document with a `.pfx`/`.p12` certificate file as an
/// incremental update after the session's update, then reloads it.
#[tauri::command]
pub async fn sign_certificate(app: tauri::AppHandle, doc: DocId, request: SignRequest) -> Result<SignSaved, CmdError> {
    // Open the digital ID and decode any picture before taking the session lock.
    let cert_path = request.cert_path.clone();
    let password = request.password.clone();
    let g_data = request.graphic_data.clone();
    let g_path = request.graphic_path.clone();
    let (id, graphic) = tauri::async_runtime::spawn_blocking(move || -> Result<_, CmdError> {
        let bytes = std::fs::read(&cert_path).map_err(|e| format!("could not read {cert_path}: {e}"))?;
        let id = edits_craft::sign::open_id(&bytes, &password)?;
        let graphic = decode_graphic(g_data.as_deref(), g_path.as_deref())?;
        Ok((id, graphic))
    })
    .await??;

    with_session(app, doc, move |engine, s| {
        let page = request.page.unwrap_or(0);
        let rect = match request.rect {
            Some(r) => {
                let u = engine.page_map(doc, page)?.rect_to_user(r).map(f64::from);
                if u[2] - u[0] < 10.0 || u[3] - u[1] < 10.0 {
                    return Err("the signature box is too small".into());
                }
                Some(u)
            }
            None => None,
        };
        let reason = request.reason.filter(|v| !v.trim().is_empty());
        let location = request.location.filter(|v| !v.trim().is_empty());
        let contact = request.contact.filter(|v| !v.trim().is_empty());
        let appearance = Appearance { reason: reason.is_some(), location: location.is_some(), ..Appearance::default() };
        let opts = SignOptions {
            field: request.field.filter(|v| !v.trim().is_empty()),
            page: page as usize,
            rect,
            reason,
            location,
            contact,
            date: edits_craft::sign::pdf_date_now(),
            certify: request.certify,
            appearance,
            graphic,
            ..SignOptions::default()
        };
        let (saved, signed) = crate::edit::rewrite_save(engine, doc, s, request.path, true, |s, target| {
            Ok(edits_craft::sign::sign_session(s, target, &id, &opts)
                .map_err(|e| format!("could not sign {}: {e}", target.display()))?)
        })?;
        Ok(SignSaved { saved, field: signed.field, signer: signed.signer, left_out: signed.left_out })
    })
    .await
}
