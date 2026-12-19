//! Redaction audit (`pdfcraft-audit`, M22): detects opaque filled boxes or
//! annotations covering extractable text ("faux redactions") and unapplied
//! `/Redact` annotations on the document as shown on screen.

use std::panic::{AssertUnwindSafe, catch_unwind};

use edits_edit::Session;
use pdfcraft_cos::Document;
use serde::Serialize;

use crate::{Error, open_session};

/// One redaction audit finding on a page.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AuditFinding {
    /// 0-based page index.
    pub page: u32,
    /// `"covered-text"`, `"unapplied-mark"` or `"hidden-under-white"`.
    pub kind: String,
    /// Covering rectangle in PDF user space `[x0, y0, x1, y1]`.
    pub rect: [f32; 4],
    /// Extractable text still present under the cover (empty when copying is disallowed).
    pub covered_text: String,
}

/// Summary and full findings of a redaction audit.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AuditReport {
    pub passed: bool,
    pub covered_text: usize,
    pub unapplied_marks: usize,
    pub hidden_under_white: usize,
    pub findings: Vec<AuditFinding>,
}

/// Audits `doc` for faux redactions and unapplied redaction marks.
pub fn audit_document(doc: &Document) -> Result<AuditReport, Error> {
    let raw = match catch_unwind(AssertUnwindSafe(|| pdfcraft_audit::audit_redactions(doc))) {
        Ok(Ok(list)) => list,
        Ok(Err(e)) => return Err(Error::Audit(e.to_string())),
        Err(_) => return Err(Error::Panicked),
    };
    let mut covered_text = 0usize;
    let mut unapplied_marks = 0usize;
    let mut hidden_under_white = 0usize;
    let mut findings = Vec::with_capacity(raw.len());
    for f in raw {
        match f.kind {
            pdfcraft_audit::FindingKind::CoveredText => covered_text += 1,
            pdfcraft_audit::FindingKind::UnappliedMark => unapplied_marks += 1,
            pdfcraft_audit::FindingKind::HiddenUnderWhite => hidden_under_white += 1,
        }
        findings.push(AuditFinding {
            page: f.page as u32,
            kind: f.kind.id().to_string(),
            rect: [f.rect[0] as f32, f.rect[1] as f32, f.rect[2] as f32, f.rect[3] as f32],
            covered_text: f.covered_text,
        });
    }
    Ok(AuditReport { passed: findings.is_empty(), covered_text, unapplied_marks, hidden_under_white, findings })
}

/// Audits `session` as shown on screen (base file plus unsaved edits).
pub fn audit_session(session: &Session) -> Result<AuditReport, Error> {
    let shown = open_session(session)?;
    audit_document(&shown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use edits_edit::{Annot, Kind};

    fn pdf_with_content(stream: &[u8]) -> Vec<u8> {
        let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>";
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>"
                .to_string(),
            format!("<< /Length {} >>\nstream\n{}\nendstream", stream.len(), String::from_utf8_lossy(stream)),
            font.to_string(),
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offs = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offs.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let x = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for o in offs {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1).as_bytes(),
        );
        out
    }

    #[test]
    fn flags_black_box_over_text_and_unapplied_mark_then_passes_after_redaction() {
        let dir = std::env::temp_dir().join(format!("edits-craft-audit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Plain text passes.
        let plain_path = dir.join("plain.pdf");
        std::fs::write(&plain_path, pdf_with_content(b"BT /F1 12 Tf 72 700 Td (Secret SSN 123-45-6789) Tj ET"))
            .unwrap();
        let mut s = Session::open(&plain_path).unwrap();
        let rep = audit_session(&s).unwrap();
        assert!(rep.passed, "{rep:?}");

        // 2. Adding a black filled rectangle over text in content stream fails with covered-text.
        let faux_path = dir.join("faux.pdf");
        std::fs::write(
            &faux_path,
            pdf_with_content(b"BT /F1 12 Tf 72 700 Td (Secret SSN 123-45-6789) Tj ET\n0 0 0 rg 68 694 180 22 re f"),
        )
        .unwrap();
        let s_faux = Session::open(&faux_path).unwrap();
        let rep_faux = audit_session(&s_faux).unwrap();
        assert!(!rep_faux.passed);
        assert_eq!(rep_faux.covered_text, 1, "{rep_faux:?}");
        assert!(rep_faux.findings[0].covered_text.contains("Secret"), "{rep_faux:?}");

        // 3. Adding an unapplied Redact mark flags unapplied-mark.
        let mut mark = Annot::new(0, Kind::Redact);
        mark.rect = [68.0, 694.0, 250.0, 718.0];
        s.add(mark).unwrap();
        let rep_mark = audit_session(&s).unwrap();
        assert!(!rep_mark.passed);
        assert_eq!(rep_mark.unapplied_marks, 1, "{rep_mark:?}");

        // 4. Applying redactions removes the text underneath, so the audit passes.
        let redacted_path = dir.join("redacted.pdf");
        s.apply_redactions(&redacted_path).unwrap();
        let rep_after = audit_session(&s).unwrap();
        assert!(rep_after.passed, "properly redacted file should pass: {rep_after:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
