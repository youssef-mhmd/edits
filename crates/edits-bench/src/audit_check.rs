//! `audit-check` (M22): verifies that files redacted by edits pass the
//! redaction audit, that opaque boxes drawn over text and unapplied redaction
//! marks fail it, and runs the audit across the corpus (one process per file).

use std::path::Path;
use std::time::Instant;

use edits_craft::audit::audit_session;
use edits_edit::{Annot, Kind, Session};

use crate::Res;
use crate::check::{password_for, pdf_files, run_child};

pub fn run(dir: &Path) -> Res<bool> {
    let files = pdf_files(dir)?;
    if files.is_empty() {
        return Err(format!("no PDF files under {}", dir.display()).into());
    }

    let gate_ok = check_redaction_gates(dir)?;

    let (mut bad, mut refused, mut passed, mut flagged) = (0, 0, 0, 0);
    for f in &files {
        let (verdict, detail) = run_child(&["audit-file", f.to_str().unwrap_or_default()]);
        match verdict.as_str() {
            "REFUSED" => refused += 1,
            "OK" => {
                if detail.contains("passed=true") {
                    passed += 1;
                } else {
                    flagged += 1;
                }
            }
            _ => bad += 1,
        }
        let name = f.strip_prefix(dir).unwrap_or(f).display();
        println!("{verdict:<8} {name}  {detail}");
    }
    println!(
        "\n{} files: {} clean, {} flagged, {} refused cleanly, {} crashed/hung; redaction gates: {}",
        files.len(),
        passed,
        flagged,
        refused,
        bad,
        if gate_ok { "PASS" } else { "FAIL" }
    );
    Ok(bad == 0 && gate_ok)
}

/// Verifies:
/// 1. A real PDF with an unapplied redaction mark FAILS (`unapplied_marks >= 1`).
/// 2. After `Session::apply_redactions`, the redacted file PASSES (`passed == true`).
/// 3. An opaque black filled box drawn over text FAILS (`covered_text >= 1`).
/// 4. An opaque white filled box drawn over dark text FAILS (`hidden_under_white >= 1`).
fn check_redaction_gates(dir: &Path) -> Res<bool> {
    let tmp = std::env::temp_dir().join(format!("edits-audit-gate-{}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;

    let candidates = [dir.join("word/report-calibri.pdf"), dir.join("word/ar-report-arial.pdf")];
    let mut all_ok = true;
    for src in candidates.iter().filter(|p| p.exists()) {
        let name = src.file_name().unwrap_or_default().to_string_lossy();
        let work = tmp.join(format!("work-{name}"));
        std::fs::copy(src, &work)?;
        let mut s = Session::open(&work)?;

        // Pick a real paragraph box on page 0.
        let paras = s.paragraphs(0)?;
        let bbox = paras.first().map(|p| p.bbox).unwrap_or([72.0, 680.0, 300.0, 760.0]);
        let cover_rect = [bbox[0] - 4.0, bbox[1] - 4.0, bbox[2] + 4.0, bbox[3] + 4.0];

        // 1. Opaque black filled Square annotation over text -> must FAIL with covered-text.
        let mut black = Annot::new(0, Kind::Square);
        black.rect = cover_rect;
        black.color = [0.0, 0.0, 0.0];
        black.fill = Some([0.0, 0.0, 0.0]);
        black.opacity = 1.0;
        s.add(black)?;
        let r_black = audit_session(&s)?;
        let black_ok = !r_black.passed && r_black.covered_text >= 1;
        s.undo()?;

        // 2. Opaque white filled Square annotation over text -> must FAIL with hidden-under-white.
        let mut white = Annot::new(0, Kind::Square);
        white.rect = cover_rect;
        white.color = [1.0, 1.0, 1.0];
        white.fill = Some([1.0, 1.0, 1.0]);
        white.opacity = 1.0;
        s.add(white)?;
        let r_white = audit_session(&s)?;
        let white_ok = !r_white.passed && r_white.hidden_under_white >= 1;
        s.undo()?;

        // 3. Unapplied Redact mark -> must FAIL with unapplied-mark.
        let mut mark = Annot::new(0, Kind::Redact);
        mark.rect = cover_rect;
        s.add(mark)?;
        let r_mark = audit_session(&s)?;
        let mark_ok = !r_mark.passed && r_mark.unapplied_marks >= 1;

        // 4. Apply redactions -> must PASS with 0 findings.
        let redacted = tmp.join(format!("redacted-{name}"));
        s.apply_redactions(&redacted)?;
        let r_redacted = audit_session(&s)?;
        let redacted_ok = r_redacted.passed;

        let ok = black_ok && white_ok && mark_ok && redacted_ok;
        all_ok &= ok;
        println!(
            "gate audit ({name}): black_box={black_ok} white_box={white_ok} mark={mark_ok} redacted_pass={redacted_ok} ({})",
            if ok { "PASS" } else { "FAIL" }
        );
    }

    let _ = std::fs::remove_dir_all(&tmp);
    Ok(all_ok)
}

/// Child-process worker for one corpus PDF.
pub fn file(path: &Path) -> Res<bool> {
    let pw = password_for(path).unwrap_or_default();
    let t0 = Instant::now();
    let s = match Session::open_with_password(path, &pw) {
        Ok(s) => s,
        Err(e) => {
            println!("REFUSED {e}");
            return Ok(true);
        }
    };
    let rep = match audit_session(&s) {
        Ok(r) => r,
        Err(e) => {
            println!("REFUSED {e}");
            return Ok(true);
        }
    };
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "OK passed={} covered={} marks={} white={} {ms:.0} ms",
        rep.passed, rep.covered_text, rep.unapplied_marks, rep.hidden_under_white
    );
    Ok(true)
}
