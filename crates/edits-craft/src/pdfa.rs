//! PDF/A conformance checks (M19) with PdfCraft's `pdfcraft-preflight`
//! (ISO 19005-2 / PDF/A-2b and ISO 19005-3 / PDF/A-3b).
//!
//! Only checking is exposed here (converting is not part of M19). Every
//! issue keeps PdfCraft's wording pattern and fill values alongside the
//! English message so the UI translates the wording through `i18n` instead
//! of showing raw crate text.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use edits_edit::Session;
use pdfcraft_preflight::{Declared, Issue};
pub use pdfcraft_preflight::{Level, WORDINGS};
use serde::Serialize;

use crate::{Error, open_bytes, open_session};

/// What the document declares about standards in its catalog and XMP.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PdfaDeclared {
    /// Declared PDF/A part and conformance (e.g. "PDF/A-2B"), if any.
    pub pdfa: Option<String>,
    /// Declared PDF/UA part (e.g. 1 or 2), if any.
    pub pdfua: Option<u8>,
    /// Output intents' condition identifiers (e.g. "sRGB").
    pub output_intents: Vec<String>,
}

/// One PDF/A rule the document fails.
#[derive(Debug, Clone, Serialize)]
pub struct PdfaIssue {
    /// ISO 19005-2/-3 clause.
    pub clause: &'static str,
    /// English sentence, ready for logs and agents.
    pub message: String,
    /// Wording pattern from [`WORDINGS`], for UI translation via `i18n`.
    pub pattern: &'static str,
    /// Value for `{}` in `pattern`, when present.
    pub value: Option<String>,
    /// Named holes (`("{object}", "4 0 R")`) in `pattern`.
    pub values: Vec<(&'static str, String)>,
    /// 0-based page index, when the issue is on a specific page.
    pub page: Option<u32>,
    /// Indirect object ("4 0 R"), when that locates the issue.
    pub object: Option<String>,
    /// Whether the rule is fixable without changing page appearance.
    pub fixable: bool,
}

/// Result of checking a document against a PDF/A level.
#[derive(Debug, Clone, Serialize)]
pub struct PdfaReport {
    /// "PDF/A-2b" or "PDF/A-3b".
    pub level: &'static str,
    /// True when no issues were found.
    pub passed: bool,
    pub declared: PdfaDeclared,
    pub issues: Vec<PdfaIssue>,
}

fn from_declared(d: Declared) -> PdfaDeclared {
    PdfaDeclared {
        pdfa: d.pdfa.map(|(part, conf)| format!("PDF/A-{part}{conf}")),
        pdfua: d.pdfua,
        output_intents: d.output_intents,
    }
}

fn from_issue(i: Issue) -> PdfaIssue {
    PdfaIssue {
        clause: i.clause,
        message: i.message,
        pattern: i.pattern,
        value: i.value,
        values: i.values,
        page: i.page.map(|p| p as u32),
        object: i.object.map(|r| format!("{} {} R", r.num, r.generation)),
        fixable: i.fixable,
    }
}

/// Parses `"2b"`, `"PDF/A-2b"`, `"3b"`, `"PDF/A-3b"`, etc.
pub fn parse_level(s: &str) -> Result<Level, Error> {
    Level::from_id(s).ok_or_else(|| Error::Sign(format!("unknown PDF/A level {s:?}; expected PDF/A-2b or PDF/A-3b")))
}

/// Checks `data` (a whole PDF file, opened with `password`) against `level`.
pub fn check_bytes(data: Arc<Vec<u8>>, password: &str, level: Level) -> Result<PdfaReport, Error> {
    let doc = open_bytes(data, password)?;
    check_doc(&doc, level)
}

/// Checks the session's document as shown on screen (saved file plus unsaved
/// update, protected files decrypted with the session's password).
pub fn check_session(session: &Session, level: Level) -> Result<PdfaReport, Error> {
    let doc = open_session(session)?;
    check_doc(&doc, level)
}

fn check_doc(doc: &pdfcraft_cos::Document, level: Level) -> Result<PdfaReport, Error> {
    let (decl, issues) = catch_unwind(AssertUnwindSafe(|| {
        let d = pdfcraft_preflight::declared(doc);
        let issues = pdfcraft_preflight::verify(doc, level);
        (d, issues)
    }))
    .map_err(|_| Error::Panicked)?;
    let issues: Vec<PdfaIssue> = issues.into_iter().map(from_issue).collect();
    Ok(PdfaReport { level: level.label(), passed: issues.is_empty(), declared: from_declared(decl), issues })
}

/// Bench and tests: makes a small valid PDF/A-2b or PDF/A-3b file for
/// checking files that declare and pass PDF/A.
pub fn sample_pdfa(level: Level) -> Result<Vec<u8>, Error> {
    let base = Arc::new(edits_edit::blank_pdf(595.0, 842.0, 1, None));
    let mut doc = pdfcraft_cos::Document::open_with_password(base, None)?;
    pdfcraft_preflight::convert(&mut doc, level)?;
    Ok(pdfcraft_cos::write_full(&doc, &pdfcraft_cos::SaveOptions::default())?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use edits_edit::pdf::crypt::Permissions;
    use edits_edit::{Protection, blank_pdf};
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("edits-pdfa-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn plain_pdf_reports_issues_from_known_wordings() {
        let data = Arc::new(blank_pdf(595.0, 842.0, 1, None));
        let r = check_bytes(data, "", Level::A2b).unwrap();
        assert_eq!(r.level, "PDF/A-2b");
        assert!(!r.passed);
        assert!(r.declared.pdfa.is_none());
        assert!(r.issues.iter().any(|i| i.pattern == "The document has no XMP metadata"));
        for i in &r.issues {
            assert!(WORDINGS.contains(&i.pattern), "unknown wording pattern: {}", i.pattern);
        }
    }

    #[test]
    fn valid_pdfa_passes_and_reports_declared_level() {
        for level in [Level::A2b, Level::A3b] {
            let base = Arc::new(blank_pdf(595.0, 842.0, 1, None));
            let mut doc = pdfcraft_cos::Document::open_with_password(base, None).unwrap();
            let conv = pdfcraft_preflight::convert(&mut doc, level).unwrap();
            assert!(conv.remaining.is_empty(), "fixture should convert cleanly: {:?}", conv.remaining);
            let bytes = pdfcraft_cos::write_full(&doc, &pdfcraft_cos::SaveOptions::default()).unwrap();
            let r = check_bytes(Arc::new(bytes), "", level).unwrap();
            assert!(r.passed, "expected {} to pass, got: {:?}", level.label(), r.issues);
            assert_eq!(r.declared.pdfa.as_deref(), Some(if level == Level::A2b { "PDF/A-2B" } else { "PDF/A-3B" }));
            assert!(!r.declared.output_intents.is_empty());
        }
    }

    #[test]
    fn encrypted_session_flags_encryption() {
        let dir = temp_dir("enc");
        let path = dir.join("plain.pdf");
        let locked = dir.join("locked.pdf");
        std::fs::write(&path, blank_pdf(595.0, 842.0, 1, None)).unwrap();
        let mut s = Session::open(&path).unwrap();
        let set = Protection::Set { user: "pw".into(), owner: "pw".into(), permissions: Permissions::default() };
        s.save_protected(&locked, &set).unwrap();

        let r = check_session(&s, Level::A2b).unwrap();
        assert!(!r.passed);
        assert!(r.issues.iter().any(|i| i.pattern == "The document is encrypted"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn level_parsing() {
        assert_eq!(parse_level("2b").unwrap(), Level::A2b);
        assert_eq!(parse_level("PDF/A-2b").unwrap(), Level::A2b);
        assert_eq!(parse_level("3b").unwrap(), Level::A3b);
        assert_eq!(parse_level("pdf/a-3b").unwrap(), Level::A3b);
        assert!(parse_level("1a").is_err());
    }

    #[test]
    fn every_wording_is_translated_in_ui_i18n() {
        let i18n = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui/src/i18n.svelte.ts"))
            .expect("ui/src/i18n.svelte.ts");
        for &w in WORDINGS {
            let needle = format!("\"{w}\"");
            assert!(i18n.contains(&needle), "missing PDF/A wording in ui/src/i18n.svelte.ts: {w}");
        }
    }
}
