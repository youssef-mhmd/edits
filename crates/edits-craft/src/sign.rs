//! Certificate signatures (M18) with PdfCraft's `pdfcraft-sign`: the
//! signature fields of the document as on screen, each checked, and signing
//! with a digital ID file (.pfx/.p12) as PAdES B-B (`ETSI.CAdES.detached`).
//!
//! Signing appends its own incremental update after the session's: the file
//! as it would be saved, then the signature. Nothing already in the file is
//! written again, so earlier signatures stay intact.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use edits_edit::Session;
pub use pdfcraft_sign::{Appearance, AppearanceLabels, Certificate, DigitalId, Graphic, SignOptions, TrustStore};
use pdfcraft_sign::{Modification, SignError, SignatureInfo, Status};
use serde::Serialize;

use crate::{Error, open_bytes, open_session};

/// One signature field as the Signatures panel and agents see it.
#[derive(Debug, Clone, Serialize)]
pub struct Signature {
    /// Fully qualified field name.
    pub field: String,
    pub signed: bool,
    /// The field is read only: it cannot be signed.
    pub read_only: bool,
    /// Page from 0 and box in user space (left, bottom, right, top), when
    /// it has a widget on a page.
    pub page: Option<u32>,
    pub rect: Option<[f64; 4]>,
    pub visible: bool,
    /// The certificate's common name, else the signature's /Name.
    pub signer: Option<String>,
    /// Who issued the signer's certificate.
    pub issuer: Option<String>,
    /// When it was signed, as the signature says ("2026.12.19 16:12:00 Z").
    pub date: Option<String>,
    pub reason: Option<String>,
    pub location: Option<String>,
    /// "valid", "unknown" (intact, but the signer is not trusted), "invalid",
    /// or "unsigned" for an empty field.
    pub status: &'static str,
    /// The signed bytes are as they were signed and the signature value
    /// matches the certificate.
    pub intact: bool,
    /// Nothing was changed after signing: the signature covers the whole
    /// file.
    pub whole: bool,
    /// What was changed after signing, in PdfCraft's words
    /// (`pdfcraft_sign::kind`), and whether the signature permits it.
    pub changes: Vec<&'static str>,
    pub changes_allowed: bool,
    /// A certification signature's DocMDP permissions (1 to 3).
    pub certify: Option<u8>,
    /// A document timestamp, not a person's signature.
    pub doc_timestamp: bool,
    /// The signature carries a timestamp.
    pub timestamp: bool,
    /// The revision it covers, from 1.
    pub revision: usize,
    pub algorithm: Option<String>,
    /// PdfCraft's sentences explaining the verdict, in English.
    pub details: Vec<String>,
}

/// Details that say the signed bytes or the signature itself are broken
/// (`pdfcraft_sign::WORDINGS`), as opposed to later changes or trust.
const BROKEN: &[&str] = &[
    "The signature has no valid byte range.",
    "The signature's byte range does not match the file.",
    "The signature's byte range does not exclude exactly its contents.",
    "The signature contents are not hexadecimal.",
    "The signature could not be read ({}).",
    "The signature's signed attributes have no message digest, so the signature does not cover the document.",
    "The signature's signed attributes name a content type other than data, so it is not a signature of the document.",
    "The document has been altered or corrupted since the signature was applied.",
    "The signer's certificate is not in the signature.",
    "The signature value does not match the signer's certificate: the signature is corrupt.",
    "The timestamp has no valid byte range.",
    "The timestamp's byte range does not match the file.",
    "The timestamp's byte range does not exclude exactly its contents.",
    "The timestamp contents are not hexadecimal.",
    "The timestamp token could not be read ({}).",
    "The document has been altered or corrupted since the timestamp was applied.",
];

fn view(s: SignatureInfo) -> Signature {
    let status = if !s.signed {
        "unsigned"
    } else {
        match s.status {
            Status::Valid => "valid",
            Status::Unknown => "unknown",
            Status::Invalid => "invalid",
        }
    };
    let intact = s.signed && !s.details.iter().any(|d| BROKEN.contains(&d.pattern));
    let (whole, changes, changes_allowed) = match s.modification {
        Modification::None => (true, Vec::new(), true),
        Modification::Allowed(c) => (false, c, true),
        Modification::Disallowed(c) => (false, c, false),
    };
    Signature {
        field: s.field,
        signed: s.signed,
        read_only: s.read_only,
        page: s.page.map(|p| p as u32),
        rect: s.rect,
        visible: s.visible,
        signer: s.signer,
        issuer: s.certificate.as_ref().map(|c| c.issuer.display_name()),
        date: s.date.as_deref().map(pdfcraft_sign::pdf::display_date),
        reason: s.reason,
        location: s.location,
        status,
        intact,
        whole: s.signed && whole,
        changes,
        changes_allowed,
        certify: s.certify,
        doc_timestamp: s.doc_timestamp,
        timestamp: s.timestamp,
        revision: s.revision,
        algorithm: s.algorithm,
        details: s.details.into_iter().map(|d| d.message).collect(),
    }
}

/// The signature fields of `data` (a whole file) opened with `password`,
/// checked against `trust`.
pub fn signatures_with_trust(data: Arc<Vec<u8>>, password: &str, trust: &TrustStore) -> Result<Vec<Signature>, Error> {
    let doc = open_bytes(data.clone(), password)?;
    let list = catch_unwind(AssertUnwindSafe(|| pdfcraft_sign::signatures(&doc, &data, trust)))
        .map_err(|_| Error::Panicked)?;
    Ok(list.into_iter().map(view).collect())
}

/// The signature fields of `data` (a whole file) opened with `password`,
/// each checked. Only certificates the reader trusts make a signature
/// valid; there are none yet, so an intact signature by anyone is
/// "unknown", as in Acrobat with an empty trust list.
pub fn signatures_of(data: Arc<Vec<u8>>, password: &str) -> Result<Vec<Signature>, Error> {
    signatures_with_trust(data, password, &TrustStore::default())
}

/// The session's signature fields as on screen (its file with the update
/// appended): unsaved changes count as changes after signing.
pub fn signatures(session: &Session) -> Result<Vec<Signature>, Error> {
    signatures_of(Arc::new(shown_bytes(session)?), session.password())
}

fn shown_bytes(session: &Session) -> Result<Vec<u8>, Error> {
    let mut data = std::fs::read(session.path())?;
    if let Some(tail) = session.tail() {
        data.extend_from_slice(&tail);
    }
    Ok(data)
}

/// True if the session's file holds a signature or a document timestamp,
/// which writing the file anew (protect, redact, clean, compress, a save
/// that deletes pages) would break.
pub fn is_signed(session: &Session) -> Result<bool, Error> {
    let doc = open_session(session)?;
    catch_unwind(AssertUnwindSafe(|| pdfcraft_sign::has_signatures(&doc))).map_err(|_| Error::Panicked)
}

/// Opens a digital ID file (.pfx/.p12) with its password.
pub fn open_id(bytes: &[u8], password: &str) -> Result<DigitalId, Error> {
    pdfcraft_sign::init_crypto();
    match catch_unwind(AssertUnwindSafe(|| pdfcraft_sign::pkcs12::open(bytes, password))) {
        Ok(Ok(id)) => Ok(id),
        Ok(Err(SignError::WrongPassword)) => Err(Error::WrongPassword),
        Ok(Err(e)) => Err(Error::Sign(format!("the digital ID could not be read: {e}"))),
        Err(_) => Err(Error::Panicked),
    }
}

/// What signing did.
#[derive(Debug, Clone, Serialize)]
pub struct Signed {
    /// The field signed (new fields are named Signature1, Signature2…).
    pub field: String,
    /// Bytes written.
    pub size: u64,
    /// The signer's name as the certificate gives it.
    pub signer: String,
    /// Parts of the visible signature left out because its fonts cannot
    /// draw them (the signer's name, reason or location in Arabic, say).
    pub left_out: bool,
}

/// The signing time now, as a PDF date in UTC (`D:20261219181200Z`).
pub fn pdf_date_now() -> String {
    edits_edit::pdf_date_now()
}

/// Signs the session's document with `id` and writes it to `target`: the
/// file as it would be saved (base plus the session's incremental update),
/// then the signature as its own incremental update. Nothing already in the
/// file is written again, so earlier signatures stay intact. The session
/// then works on the signed file.
pub fn sign_session(session: &mut Session, target: &Path, id: &DigitalId, opts: &SignOptions) -> Result<Signed, Error> {
    let password = session.password().to_string();
    let mut field = String::new();
    let mut left_out = false;
    let size = session.save_through(target, |data| -> Result<Vec<u8>, Error> {
        let doc = open_bytes(Arc::new(data), &password)?;
        let before: std::collections::HashSet<String> =
            catch_unwind(AssertUnwindSafe(|| pdfcraft_sign::signatures(&doc, &[], &TrustStore::default())))
                .map_err(|_| Error::Panicked)?
                .into_iter()
                .filter(|s| s.signed)
                .map(|s| s.field)
                .collect();
        let run = |o: &SignOptions| catch_unwind(AssertUnwindSafe(|| pdfcraft_sign::sign(&doc, id, o)));
        let out = match run(opts).map_err(|_| Error::Panicked)? {
            Err(SignError::Unsupported(_)) if opts.rect.is_some() || opts.field.is_some() => {
                // A detail its fonts cannot draw: the name, reason and location
                // are left out of the picture (they stay in the signature).
                let mut plain = opts.clone();
                plain.appearance = Appearance {
                    name: false,
                    reason: false,
                    location: false,
                    distinguished_name: false,
                    ..opts.appearance.clone()
                };
                left_out = true;
                run(&plain).map_err(|_| Error::Panicked)?
            }
            other => other,
        }
        .map_err(|e| Error::Sign(e.to_string()))?;
        // The field signed is the one signed now that was not before.
        let signed = open_bytes(Arc::new(out.clone()), &password)?;
        field = catch_unwind(AssertUnwindSafe(|| pdfcraft_sign::signatures(&signed, &[], &TrustStore::default())))
            .map_err(|_| Error::Panicked)?
            .into_iter()
            .find(|s| s.signed && !before.contains(&s.field))
            .map(|s| s.field)
            .unwrap_or_default();
        Ok(out)
    })?;
    Ok(Signed { field, size, signer: id.certificate.display_name(), left_out })
}

/// Bench and tests: a self-signed RSA (2048) or P-256 digital ID for `name`,
/// valid for a year from now, as a .p12 file locked with `password`.
pub fn test_id(name: &str, rsa: bool, password: &str) -> Result<Vec<u8>, Error> {
    use pdfcraft_sign::x509::{Certificate, Name};
    pdfcraft_sign::init_crypto();
    let e = |e: SignError| Error::Sign(e.to_string());
    let key =
        if rsa { pdfcraft_sign::PrivateKey::generate_rsa(2048) } else { pdfcraft_sign::PrivateKey::generate_p256() }
            .map_err(e)?;
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    // Start an hour before now so clocks slightly behind still see it valid.
    let from = pdfcraft_sign::Time::from_unix(secs.saturating_sub(3600));
    let cert =
        Certificate::self_signed(&Name::build(name, "", "edits", "", "AE"), &key, from, 1, &[1, 8]).map_err(e)?;
    let id = DigitalId { key, certificate: cert, chain: Vec::new(), friendly_name: Some(name.to_string()) };
    pdfcraft_sign::pkcs12::write(&id, password).map_err(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use edits_edit::{Annot, Kind, blank_pdf};
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("edits-sign-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn opts(page: usize, rect: Option<[f64; 4]>) -> SignOptions {
        SignOptions { page, rect, date: pdf_date_now(), ..SignOptions::default() }
    }

    #[test]
    fn signs_incrementally_after_session_update_and_preserves_earlier_signature() {
        let dir = temp_dir("inc");
        let path = dir.join("doc.pdf");
        let base = blank_pdf(595.0, 842.0, 1, None);
        std::fs::write(&path, &base).unwrap();

        let p12_a = test_id("Alice Example", true, "secret").unwrap();
        let id_a = open_id(&p12_a, "secret").unwrap();
        assert!(matches!(open_id(&p12_a, "wrong"), Err(Error::WrongPassword)));

        let mut s = Session::open(&path).unwrap();
        assert!(!is_signed(&s).unwrap());
        let mut a = Annot::new(0, Kind::Square);
        a.rect = [50.0, 500.0, 150.0, 600.0];
        s.add(a).unwrap();

        let r1 = sign_session(&mut s, &path, &id_a, &opts(0, Some([50.0, 50.0, 250.0, 120.0]))).unwrap();
        assert_eq!(r1.field, "Signature1");
        assert_eq!(r1.signer, "Alice Example");
        assert!(!r1.left_out);
        assert!(is_signed(&s).unwrap());

        let signed1 = std::fs::read(&path).unwrap();
        assert!(signed1.starts_with(&base), "original bytes are untouched");

        let list = signatures(&s).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].status, "unknown");
        assert!(list[0].intact);
        assert!(list[0].whole);
        assert!(list[0].changes.is_empty());

        let mut trust = TrustStore::default();
        trust.certs.push(id_a.certificate.clone());
        let trusted = signatures_with_trust(Arc::new(signed1.clone()), "", &trust).unwrap();
        assert_eq!(trusted[0].status, "valid");

        // Second signer signs after an unsaved comment: first stays intact.
        let mut note = Annot::new(0, Kind::Note);
        note.rect = [300.0, 500.0, 320.0, 520.0];
        note.contents = "looks good".into();
        s.add(note).unwrap();
        // Before saving, the unsaved comment is visible as a change after signing.
        let dirty = signatures(&s).unwrap();
        assert!(!dirty[0].whole);
        assert!(dirty[0].intact);
        assert!(dirty[0].changes.contains(&"comments"));

        let p12_b = test_id("Bob Example", false, "pw2").unwrap();
        let id_b = open_id(&p12_b, "pw2").unwrap();
        let mut o2 = opts(0, Some([300.0, 50.0, 500.0, 120.0]));
        o2.reason = Some("Approved".into());
        o2.location = Some("Dubai".into());
        // Carry a small RGBA picture as signatures.json would.
        let rgba = [0x10u8, 0x20, 0x80, 0xff].repeat(16 * 8);
        o2.graphic = Some(Graphic::Image { width: 16, height: 8, rgba: Arc::new(rgba) });
        let r2 = sign_session(&mut s, &path, &id_b, &o2).unwrap();
        assert_eq!(r2.field, "Signature2");

        let signed2 = std::fs::read(&path).unwrap();
        assert!(signed2.starts_with(&signed1), "first signature's bytes are untouched");

        trust.certs.push(id_b.certificate.clone());
        let both = signatures_with_trust(Arc::new(signed2), "", &trust).unwrap();
        assert_eq!(both.len(), 2);
        assert!(both[0].intact && !both[0].whole && both[0].changes_allowed);
        assert_eq!(both[0].status, "valid");
        assert!(both[1].intact && both[1].whole);
        assert_eq!(both[1].status, "valid");
        assert_eq!(both[1].reason.as_deref(), Some("Approved"));
        assert_eq!(both[1].location.as_deref(), Some("Dubai"));

        // Tampering with a signed byte breaks both signatures.
        let mut tampered = std::fs::read(&path).unwrap();
        tampered[10] ^= 0xff;
        let bad = signatures_with_trust(Arc::new(tampered), "", &trust).unwrap();
        assert_eq!(bad[0].status, "invalid");
        assert!(!bad[0].intact);
        assert_eq!(bad[1].status, "invalid");
        assert!(!bad[1].intact);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn arabic_signer_falls_back_cleanly() {
        let dir = temp_dir("arabic");
        let path = dir.join("doc.pdf");
        std::fs::write(&path, blank_pdf(595.0, 842.0, 1, None)).unwrap();
        let p12 = test_id("يوسف", false, "pw").unwrap();
        let id = open_id(&p12, "pw").unwrap();
        let mut s = Session::open(&path).unwrap();
        let r = sign_session(&mut s, &path, &id, &opts(0, Some([50.0, 50.0, 250.0, 120.0]))).unwrap();
        assert!(r.left_out, "Arabic name cannot be drawn by PdfCraft's fonts so it is left out of the picture");
        let list = signatures(&s).unwrap();
        assert_eq!(list.len(), 1);
        assert!(list[0].intact && list[0].whole);
        assert_eq!(list[0].signer.as_deref(), Some("يوسف"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
