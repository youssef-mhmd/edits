//! `edits-bench redact-check DIR`: on every editable corpus file a band
//! across the first page is marked for redaction and the mark applied.
//! PDFium must then find no character inside the band, nearly every
//! character outside it where it was (fuzzed files excepted: their damaged
//! streams are kept as far as they can be read), the same page count, the
//! second page unchanged, and no mark left in the file.

use std::path::Path;
use std::time::Instant;

use edits_core::{DocId, Engine};
use edits_edit::Session;
use edits_edit::model::{Annot, Kind};

use crate::Res;
use crate::check::{password_for, pdf_files};

/// The band marked, page fractions: left, top, right, bottom.
const BAND: [f32; 4] = [0.1, 0.35, 0.9, 0.55];

/// Characters of page `i` (centre in page fractions) and the whole text.
fn chars(engine: &Engine, doc: DocId, i: u32) -> Vec<(char, f32, f32)> {
    let Ok(t) = engine.page_text(doc, i, 0) else { return Vec::new() };
    t.text
        .chars()
        .zip(t.boxes.as_chunks::<4>().0)
        .filter(|(c, b)| !c.is_whitespace() && b.iter().any(|v| *v != 0.0))
        .map(|(c, b)| (c, (b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0))
        .collect()
}

fn within(x: f32, y: f32, m: f32) -> bool {
    x > BAND[0] + m && x < BAND[2] - m && y > BAND[1] + m && y < BAND[3] - m
}

fn outside(x: f32, y: f32, m: f32) -> bool {
    x < BAND[0] - m || x > BAND[2] + m || y < BAND[1] - m || y > BAND[3] + m
}

fn sorted(v: &[(char, f32, f32)]) -> String {
    let mut c: Vec<char> = v.iter().map(|c| c.0).collect();
    c.sort_unstable();
    c.into_iter().collect()
}

pub fn run(dir: &Path) -> Res<bool> {
    let engine = Engine::start()?;
    let tmp = std::env::temp_dir().join(format!("edits-redact-check-{}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;
    let (mut ok, mut checked, mut refused) = (true, 0, 0);
    println!("{:<48} {:>6} {:>7} {:>7} {:>8}  result", "file", "under", "gone", "kept", "ms");
    for path in pdf_files(dir)? {
        let name = path.strip_prefix(dir).unwrap_or(&path).display().to_string();
        let pw = password_for(&path);
        let fuzzed = name.contains("fuzz");
        let Ok(info) = engine.open(&path, pw.clone()) else { continue };
        let n = info.page_count;
        let before = chars(&engine, info.doc, 0);
        let second = (n > 1).then(|| sorted(&chars(&engine, info.doc, 1)));
        let rect = engine.to_user_space(info.doc, 0, vec![[BAND[0], BAND[1]], [BAND[2], BAND[3]]]);
        engine.close(info.doc);
        let Ok(p) = rect else { continue };
        let rect = [p[0][0].min(p[1][0]), p[0][1].min(p[1][1]), p[0][0].max(p[1][0]), p[0][1].max(p[1][1])];
        let session = Session::open_with_password(&path, pw.as_deref().unwrap_or(""));
        let Some(mut s) = session.ok().filter(|s| s.page_count().ok() == Some(n) && n > 0) else { continue };
        checked += 1;
        let under = before.iter().filter(|c| within(c.1, c.2, 0.0)).count();
        let out_before: Vec<_> = before.iter().filter(|c| outside(c.1, c.2, 0.02)).copied().collect();
        let mut mark = Annot::new(0, Kind::Redact);
        mark.rect = rect;
        let target = tmp.join("redacted.pdf");
        let t = Instant::now();
        let result = (|| -> Result<(usize, usize), String> {
            s.add(mark).map_err(|e| format!("mark: {e}"))?;
            let r = s.apply_redactions(&target).map_err(|e| format!("redact: {e}"))?;
            let d = engine.open(&target, pw.clone()).map_err(|e| format!("PDFium cannot open it: {e}"))?;
            let after = chars(&engine, d.doc, 0);
            let again = (n > 1).then(|| sorted(&chars(&engine, d.doc, 1)));
            engine.close(d.doc);
            if d.page_count != n {
                return Err(format!("{} pages, expected {n}", d.page_count));
            }
            let left: String = after.iter().filter(|c| within(c.1, c.2, 0.01)).map(|c| c.0).collect();
            if !left.is_empty() {
                return Err(format!("left under the mark: {:?}", left.chars().take(40).collect::<String>()));
            }
            let kept = after.iter().filter(|c| outside(c.1, c.2, 0.02)).count();
            // A damaged stream is written as far as it can be read: fuzzed
            // files only have to keep the secret out.
            if !fuzzed && out_before.len() >= 20 && kept * 100 < out_before.len() * 90 {
                return Err(format!("only {kept} of {} characters outside the mark kept", out_before.len()));
            }
            if second != again {
                return Err("the second page changed".into());
            }
            if s.list(0).iter().any(|l| l.annot.kind == Kind::Redact) {
                return Err("the mark is still there".into());
            }
            Ok((r.glyphs, kept))
        })();
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        match result {
            Ok((gone, kept)) => println!("{name:<48} {under:>6} {gone:>7} {kept:>7} {ms:>8.0}  ok"),
            Err(e) if e.starts_with("mark: ") || (e.starts_with("redact: ") && e.contains("damaged")) => {
                refused += 1;
                println!("{name:<48} {under:>6} {:>7} {:>7} {ms:>8.0}  refused ({e})", "-", "-");
            }
            Err(e) => {
                ok = false;
                println!("{name:<48} {under:>6} {:>7} {:>7} {ms:>8.0}  FAIL {e}", "-", "-");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    println!("{checked} files checked ({refused} refused): {}", if ok { "OK" } else { "FAILED" });
    Ok(ok)
}
