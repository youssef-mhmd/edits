//! `pdfa-check` (M19): checks every corpus file against PDF/A-2b and
//! PDF/A-3b through `edits-craft::pdfa`, one child process per file so a
//! panic, stack overflow or hang on a damaged file is caught and reported.
//! Also writes valid PDF/A-2b and PDF/A-3b fixtures under `DIR/pdfa/` if
//! missing so the corpus always includes files that declare and pass PDF/A.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use edits_craft::pdfa::{Level, WORDINGS, check_bytes, sample_pdfa};

use crate::Res;
use crate::check::{password_for, pdf_files, run_child};

pub fn run(dir: &Path) -> Res<bool> {
    // Ensure the corpus has valid PDF/A-2b and PDF/A-3b files alongside real
    // and damaged files.
    let pdfa_dir = dir.join("pdfa");
    std::fs::create_dir_all(&pdfa_dir)?;
    for (name, level) in [("valid-2b.pdf", Level::A2b), ("valid-3b.pdf", Level::A3b)] {
        let p = pdfa_dir.join(name);
        if !p.exists() {
            std::fs::write(&p, sample_pdfa(level)?)?;
        }
    }

    let files = pdf_files(dir)?;
    if files.is_empty() {
        return Err(format!("no PDF files under {}", dir.display()).into());
    }
    let (mut bad, mut refused, mut declared, mut passed_2b, mut passed_3b) = (0, 0, 0, 0, 0);
    for f in &files {
        let (verdict, detail) = run_child(&["pdfa-file", f.to_str().unwrap_or_default()]);
        let verdict = match verdict.as_str() {
            "OK" if detail.starts_with("WRONG") => "WRONG",
            v => v,
        };
        match verdict {
            "REFUSED" => refused += 1,
            "OK" => {
                if !detail.contains("declared=none") {
                    declared += 1;
                }
                if detail.contains("2b=pass") {
                    passed_2b += 1;
                }
                if detail.contains("3b=pass") {
                    passed_3b += 1;
                }
            }
            _ => bad += 1,
        }
        let name = f.strip_prefix(dir).unwrap_or(f).display();
        println!("{verdict:<8} {name}  {detail}");
    }
    let undeclared = files.len() - refused - declared - bad;
    println!(
        "\n{} files: {} declare PDF/A ({} pass 2b, {} pass 3b), {} do not declare PDF/A, {} refused cleanly, {} crashed, hung or gave unknown wording",
        files.len(),
        declared,
        passed_2b,
        passed_3b,
        undeclared,
        refused,
        bad
    );
    Ok(bad == 0 && declared >= 2 && passed_2b >= 1 && passed_3b >= 1)
}

fn one_line(s: impl ToString) -> String {
    s.to_string().replace(['\n', '\r'], " ")
}

/// Child process: one line, `OK ...`, `REFUSED ...` or `WRONG ...`.
pub fn file(path: &Path) -> Res<bool> {
    let pw = password_for(path).unwrap_or_default();
    let bytes = Arc::new(std::fs::read(path)?);
    let t = Instant::now();
    let r2 = match check_bytes(bytes.clone(), &pw, Level::A2b) {
        Ok(r) => r,
        Err(e) => {
            println!("REFUSED {}", one_line(e));
            return Ok(true);
        }
    };
    let r3 = match check_bytes(bytes, &pw, Level::A3b) {
        Ok(r) => r,
        Err(e) => {
            println!("WRONG 2b opened but 3b failed: {}", one_line(e));
            return Ok(true);
        }
    };
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    for i in r2.issues.iter().chain(r3.issues.iter()) {
        if !WORDINGS.contains(&i.pattern) {
            println!("WRONG unknown wording pattern: {}", i.pattern);
            return Ok(true);
        }
    }
    let decl = r2.declared.pdfa.as_deref().unwrap_or("none");
    let s2 = if r2.passed { "pass".to_string() } else { format!("{} issues", r2.issues.len()) };
    let s3 = if r3.passed { "pass".to_string() } else { format!("{} issues", r3.issues.len()) };
    println!("OK declared={decl} 2b={s2} 3b={s3} ms={ms:.0}");
    Ok(true)
}
