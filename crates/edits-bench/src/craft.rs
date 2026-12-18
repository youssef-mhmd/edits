//! `craft-check` (M17): every corpus file opened by PdfCraft's object layer
//! through `edits-craft`, one process each, so a panic, a stack overflow or a
//! hang is contained and reported. A file edits can edit is opened as a
//! session, a square added on page 1 (unsaved), and the document as on screen
//! (file plus update) is what PdfCraft reads: it must see the same pages and
//! the new annotation. Other files are read as they are on disk.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use edits_craft::cos::{Document, ObjRef, Object};
use edits_edit::{Annot, Kind, Session};

use crate::Res;
use crate::check::{password_for, pdf_files, run_child};

pub fn run(dir: &Path) -> Res<bool> {
    let files = pdf_files(dir)?;
    if files.is_empty() {
        return Err(format!("no PDF files under {}", dir.display()).into());
    }
    let (mut bad, mut refused, mut differ) = (0, 0, 0);
    for f in &files {
        let (verdict, detail) = run_child(&["craft-file", f.to_str().unwrap_or_default()]);
        let verdict = match verdict.as_str() {
            "OK" if detail.starts_with("WRONG") => "WRONG",
            v => v,
        };
        match verdict {
            "REFUSED" => refused += 1,
            "OK" if detail.contains("differ") => differ += 1,
            "OK" => {}
            _ => bad += 1,
        }
        let name = f.strip_prefix(dir).unwrap_or(f).display();
        println!("{verdict:<8} {name}  {detail}");
    }
    println!(
        "\n{} files: {} refused cleanly, {} read with a page count other than edits' reader, {} crashed, hung or read the update wrong",
        files.len(),
        refused,
        differ,
        bad
    );
    Ok(bad == 0)
}

fn annots(doc: &Document, page: ObjRef) -> usize {
    let p = doc.get(page);
    match p.as_dict().and_then(|d| d.get(b"Annots")) {
        Some(Object::Array(a)) => a.len(),
        Some(Object::Ref(r)) => doc.get(*r).as_array().map_or(0, Vec::len),
        _ => 0,
    }
}

fn one_line(s: impl ToString) -> String {
    s.to_string().replace(['\n', '\r'], " ")
}

/// Child process: one line, `OK ...`, `REFUSED ...` or `WRONG ...`.
pub fn file(path: &Path) -> Res<bool> {
    let pw = password_for(path).unwrap_or_default();
    let t = Instant::now();
    let mut session = match Session::open_with_password(path, &pw) {
        Ok(s) => s,
        Err(e) => {
            // Not editable here (damaged, or a page count PDFium disagrees
            // with): PdfCraft reads the file as it is.
            let raw = edits_craft::open_bytes(Arc::new(std::fs::read(path)?), &pw);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            match raw {
                Ok(doc) => println!(
                    "OK raw pages={} ms={ms:.0} repairs={} (edits: {})",
                    edits_craft::pages(&doc).len(),
                    doc.repair_log().len(),
                    one_line(e)
                ),
                Err(c) => println!("REFUSED open: {} (edits: {})", one_line(c), one_line(e)),
            }
            return Ok(true);
        }
    };
    let ours = session.page_count()?;
    let doc = match edits_craft::open_session(&session) {
        Ok(d) => d,
        Err(e) => {
            println!("REFUSED open: {} (edits reads {ours} pages)", one_line(e));
            return Ok(true);
        }
    };
    let open_ms = t.elapsed().as_secs_f64() * 1000.0;
    let pages = edits_craft::pages(&doc);
    let repairs = doc.repair_log().len();
    let differ = if pages.len() as u32 == ours { String::new() } else { format!(" pages differ (edits {ours})") };
    if ours == 0 || pages.is_empty() {
        println!("OK pages={} ms={open_ms:.0} repairs={repairs}{differ}", pages.len());
        return Ok(true);
    }
    let before = annots(&doc, pages[0]);
    drop(doc);
    let mut a = Annot::new(0, Kind::Square);
    a.rect = [10.0, 10.0, 40.0, 40.0];
    if let Err(e) = session.add(a) {
        println!("OK pages={} ms={open_ms:.0} repairs={repairs}{differ}, no edit: {}", pages.len(), one_line(e));
        return Ok(true);
    }
    let t2 = Instant::now();
    let shown = match edits_craft::open_session(&session) {
        Ok(d) => d,
        Err(e) => {
            println!("WRONG the file opens but not with its update: {}", one_line(e));
            return Ok(true);
        }
    };
    let update_ms = t2.elapsed().as_secs_f64() * 1000.0;
    let pages2 = edits_craft::pages(&shown);
    let after = pages2.first().map_or(0, |p| annots(&shown, *p));
    if pages2.len() != pages.len() || after != before + 1 {
        println!(
            "WRONG with the update: pages {} -> {}, page 1 annotations {before} -> {after}",
            pages.len(),
            pages2.len()
        );
        return Ok(true);
    }
    println!("OK pages={} ms={open_ms:.0} update_ms={update_ms:.0} repairs={repairs}{differ}", pages.len());
    Ok(true)
}
