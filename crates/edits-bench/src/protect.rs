//! `edits-bench protect-check DIR`: every editable corpus file is protected
//! with a user and an owner password (AES-256), then written again without
//! protection. PDFium and lopdf must open the protected file with either
//! password only, with the same pages and text, and the unprotected file
//! without one.

use std::path::Path;
use std::time::Instant;

use edits_core::{DocId, DocInfo, Engine};
use edits_edit::{Protection, Session, pdf::crypt::Permissions};

use crate::Res;
use crate::harness::{password_for, pdf_files};

/// Pages compared per file.
const PAGES: u32 = 5;
const USER: &str = "\u{0643}\u{0644}\u{0645}\u{0629} \u{0633}\u{0631}";
const OWNER: &str = "owner-2026";

fn fingerprint(engine: &Engine, doc: DocId, i: u32) -> String {
    engine
        .page_text(doc, i, 0)
        .map(|t| {
            let mut c: Vec<char> = t.text.chars().filter(|c| !c.is_whitespace()).collect();
            c.sort_unstable();
            c.into_iter().collect()
        })
        .unwrap_or_else(|_| "?".into())
}

pub fn run(dir: &Path) -> Res<bool> {
    let engine = Engine::start()?;
    let tmp = std::env::temp_dir().join(format!("edits-protect-check-{}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;
    let (mut ok, mut checked, mut refused) = (true, 0, 0);
    println!("{:<48} {:>6} {:>9} {:>9}  result", "file", "pages", "lock ms", "open ms");
    for path in pdf_files(dir)? {
        let name = path.strip_prefix(dir).unwrap_or(&path).display().to_string();
        let pw = password_for(&path);
        let Ok(info) = engine.open(&path, pw.clone()) else { continue };
        let n = info.page_count;
        let sample: Vec<u32> = (0..n.min(PAGES)).collect();
        let want: Vec<String> = sample.iter().map(|i| fingerprint(&engine, info.doc, *i)).collect();
        engine.close(info.doc);
        let session = Session::open_with_password(&path, pw.as_deref().unwrap_or(""));
        let Some(mut s) = session.ok().filter(|s| s.page_count().ok() == Some(n) && n > 0) else { continue };
        checked += 1;
        let locked = tmp.join("locked.pdf");
        let plain = tmp.join("plain.pdf");
        let perms = Permissions { copy: false, modify: false, ..Permissions::default() };
        let t = Instant::now();
        let set = Protection::Set { user: USER.into(), owner: OWNER.into(), permissions: perms };
        let result = (|| -> Result<(f64, f64), String> {
            s.save_protected(&locked, &set).map_err(|e| format!("protect: {e}"))?;
            let lock_ms = t.elapsed().as_secs_f64() * 1000.0;
            let same = |d: &DocInfo, what: &str| -> Result<(), String> {
                let (doc, got) = (d.doc, d.page_count);
                if got != n {
                    return Err(format!("{what}: {got} pages, expected {n}"));
                }
                for (k, i) in sample.iter().enumerate() {
                    if fingerprint(&engine, doc, *i) != want[k] {
                        return Err(format!("{what}: page {i} has other text"));
                    }
                }
                Ok(())
            };
            if engine.open(&locked, None).is_ok() {
                return Err("opens without a password".into());
            }
            if engine.open(&locked, Some("wrong".into())).is_ok() {
                return Err("opens with a wrong password".into());
            }
            let t = Instant::now();
            for p in [USER, OWNER] {
                let d = engine.open(&locked, Some(p.into())).map_err(|e| format!("PDFium with {p:?}: {e}"))?;
                let r = same(&d, "protected");
                engine.close(d.doc);
                r?;
            }
            let open_ms = t.elapsed().as_secs_f64() * 1000.0 / 2.0;
            // An independent reader, with either password.
            for p in [USER, OWNER] {
                let doc =
                    lopdf::Document::load_with_password(&locked, p).map_err(|e| format!("lopdf with {p:?}: {e}"))?;
                if doc.get_pages().len() as u32 != n {
                    return Err(format!("lopdf: {} pages", doc.get_pages().len()));
                }
            }
            if lopdf::Document::load_with_password(&locked, "wrong").map(|d| !d.get_pages().is_empty()).unwrap_or(false)
            {
                return Err("lopdf opens it with a wrong password".into());
            }
            let info = s.security();
            if info.method != "AES-256" || info.permissions != perms || !info.password {
                return Err(format!("security read back as {info:?}"));
            }
            s.save_protected(&plain, &Protection::Remove).map_err(|e| format!("remove: {e}"))?;
            let d = engine.open(&plain, None).map_err(|e| format!("unprotected: {e}"))?;
            let r = same(&d, "unprotected");
            engine.close(d.doc);
            r?;
            if lopdf::Document::load(&plain).map(|d| d.is_encrypted()).unwrap_or(true) {
                return Err("unprotected file still encrypted (lopdf)".into());
            }
            Ok((lock_ms, open_ms))
        })();
        match result {
            Ok((lock, open)) => println!("{name:<48} {n:>6} {lock:>9.0} {open:>9.0}  ok"),
            // Files with objects that cannot be read are never written anew.
            Err(e) if e.starts_with("protect: ") && e.contains("damaged") => {
                refused += 1;
                println!("{name:<48} {n:>6} {:>9} {:>9}  refused, damaged", "-", "-");
            }
            Err(e) => {
                ok = false;
                println!("{name:<48} {n:>6} {:>9} {:>9}  FAIL {e}", "-", "-");
            }
        }
        let _ = std::fs::remove_file(&locked);
        let _ = std::fs::remove_file(&plain);
    }
    let _ = std::fs::remove_dir_all(&tmp);
    println!("\n{checked} files checked ({refused} damaged, refused): {}", if ok { "OK" } else { "FAILED" });
    Ok(ok)
}
