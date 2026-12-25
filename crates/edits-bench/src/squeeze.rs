//! `edits-bench compress-check DIR` and `edits-bench clean-check DIR`.
//!
//! compress-check: every editable corpus file is written at the balanced
//! level. PDFium must open it with the same pages and text, the first page
//! must look the same (mean difference of a small rendering; not for fuzzed
//! files, whose damaged pictures each decoder fills in its own way), and the
//! sizes are reported (in all, the corpus must get smaller).
//!
//! clean-check: every editable corpus file is written without metadata,
//! attachments, scripts and comments. The pages and their text must stay,
//! and nothing hidden may be found in the result.

use std::path::Path;
use std::time::Instant;

use edits_core::{DocId, Engine};
use edits_edit::{Clean, CompressLevel, HiddenData, Session};

use crate::Res;
use crate::harness::{password_for, pdf_files};

/// Pages compared per file.
const PAGES: u32 = 5;
/// Width of the rendering compared.
const LOOK_W: u32 = 300;
/// Largest mean difference (0-255) of the first page's rendering.
const LOOK_MAX: f64 = 4.0;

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

fn look(engine: &Engine, doc: DocId) -> Option<Vec<u8>> {
    let info = engine.info(doc).ok()?;
    let p = info.pages.first()?;
    let h = ((LOOK_W as f32 * p.h / p.w).round() as u32).clamp(1, 4 * LOOK_W);
    engine.render_page(doc, 0, LOOK_W, h, 0).ok()
}

fn difference(a: &[u8], b: &[u8]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return f64::INFINITY;
    }
    let sum: u64 = a.iter().zip(b).map(|(x, y)| (*x as i32 - *y as i32).unsigned_abs() as u64).sum();
    sum as f64 / a.len() as f64
}

/// What a file looks like through PDFium: pages, text of the first pages
/// and (when `with_look`) a rendering of the first page.
struct Seen {
    pages: u32,
    text: Vec<String>,
    look: Option<Vec<u8>>,
}

fn seen(engine: &Engine, path: &Path, pw: Option<String>, with_look: bool) -> Result<Seen, String> {
    let d = engine.open(path, pw).map_err(|e| format!("PDFium cannot open it: {e}"))?;
    let n = d.page_count;
    let text = (0..n.min(PAGES)).map(|i| fingerprint(engine, d.doc, i)).collect();
    let look = if with_look { look(engine, d.doc) } else { None };
    engine.close(d.doc);
    Ok(Seen { pages: n, text, look })
}

fn same(before: &Seen, after: &Seen) -> Result<(), String> {
    if after.pages != before.pages {
        return Err(format!("{} pages, expected {}", after.pages, before.pages));
    }
    if let Some(i) = before.text.iter().zip(&after.text).position(|(a, b)| a != b) {
        return Err(format!("page {i} has other text"));
    }
    Ok(())
}

/// `edits-bench compress SRC OUT [LEVEL]`: one file, with its sizes.
pub fn compress_file(src: &Path, out: &Path, level: Option<&str>) -> Res<bool> {
    let level = match level.unwrap_or("balanced") {
        "lossless" => CompressLevel::Lossless,
        "small" => CompressLevel::Small,
        _ => CompressLevel::Balanced,
    };
    let mut s = Session::open_with_password(src, password_for(src).as_deref().unwrap_or(""))?;
    let t = Instant::now();
    let r = s.save_compressed(out, level)?;
    println!("{level:?}: {r:?} in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
    Ok(true)
}

pub fn compress(dir: &Path) -> Res<bool> {
    let engine = Engine::start()?;
    let tmp = std::env::temp_dir().join(format!("edits-compress-check-{}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;
    let (mut ok, mut checked, mut refused) = (true, 0, 0);
    let (mut all_before, mut all_after) = (0u64, 0u64);
    println!("{:<48} {:>10} {:>10} {:>6} {:>5} {:>8}  result", "file", "before", "after", "pics", "diff", "ms");
    for path in pdf_files(dir)? {
        let name = path.strip_prefix(dir).unwrap_or(&path).display().to_string();
        let pw = password_for(&path);
        let Ok(before) = seen(&engine, &path, pw.clone(), true) else { continue };
        let session = Session::open_with_password(&path, pw.as_deref().unwrap_or(""));
        let Some(mut s) = session.ok().filter(|s| s.page_count().ok() == Some(before.pages) && before.pages > 0) else {
            continue;
        };
        checked += 1;
        let out = tmp.join("small.pdf");
        let t = Instant::now();
        let result = (|| -> Result<(u64, u64, usize, f64), String> {
            let r = s.save_compressed(&out, CompressLevel::Balanced).map_err(|e| format!("compress: {e}"))?;
            let after = seen(&engine, &out, pw.clone(), true)?;
            same(&before, &after)?;
            let diff = match (&before.look, &after.look) {
                (Some(a), Some(b)) => difference(a, b),
                _ => 0.0,
            };
            if diff > LOOK_MAX && !crate::harness::is_fuzzed(&path) {
                return Err(format!("the first page looks different (mean difference {diff:.1})"));
            }
            Ok((r.before, r.after, r.pictures, diff))
        })();
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        match result {
            Ok((b, a, pics, diff)) => {
                all_before += b;
                all_after += a;
                println!("{name:<48} {b:>10} {a:>10} {pics:>6} {diff:>5.1} {ms:>8.0}  ok");
            }
            Err(e) if e.starts_with("compress: ") && e.contains("damaged") => {
                refused += 1;
                println!("{name:<48} {:>10} {:>10} {:>6} {:>5} {ms:>8.0}  refused, damaged", "-", "-", "-", "-");
            }
            Err(e) => {
                ok = false;
                println!("{name:<48} {:>10} {:>10} {:>6} {:>5} {ms:>8.0}  FAIL {e}", "-", "-", "-", "-");
            }
        }
        let _ = std::fs::remove_file(&out);
    }
    let _ = std::fs::remove_dir_all(&tmp);
    if all_after >= all_before && checked > refused {
        ok = false;
        println!("the files did not get smaller in all");
    }
    let pct = if all_before > 0 { 100.0 * all_after as f64 / all_before as f64 } else { 0.0 };
    println!(
        "\n{checked} files checked ({refused} damaged, refused): {} -> {} bytes ({pct:.0}%): {}",
        all_before,
        all_after,
        if ok { "OK" } else { "FAILED" }
    );
    Ok(ok)
}

pub fn clean(dir: &Path) -> Res<bool> {
    let engine = Engine::start()?;
    let tmp = std::env::temp_dir().join(format!("edits-clean-check-{}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;
    let (mut ok, mut checked, mut refused) = (true, 0, 0);
    let all = Clean { metadata: true, attachments: true, scripts: true, comments: true };
    println!("{:<48} {:>4} {:>6} {:>7} {:>8} {:>8}  result", "file", "meta", "files", "scripts", "comments", "ms");
    for path in pdf_files(dir)? {
        let name = path.strip_prefix(dir).unwrap_or(&path).display().to_string();
        let pw = password_for(&path);
        let Ok(before) = seen(&engine, &path, pw.clone(), false) else { continue };
        let session = Session::open_with_password(&path, pw.as_deref().unwrap_or(""));
        let Some(mut s) = session.ok().filter(|s| s.page_count().ok() == Some(before.pages) && before.pages > 0) else {
            continue;
        };
        checked += 1;
        let h = s.hidden_data();
        let out = tmp.join("clean.pdf");
        let t = Instant::now();
        let result = (|| -> Result<(), String> {
            s.save_cleaned(&out, &all).map_err(|e| format!("clean: {e}"))?;
            let after = seen(&engine, &out, pw.clone(), false)?;
            same(&before, &after)?;
            let left = s.hidden_data();
            if left != HiddenData::default() {
                return Err(format!("still hidden: {left:?}"));
            }
            Ok(())
        })();
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let row = format!(
            "{name:<48} {:>4} {:>6} {:>7} {:>8} {ms:>8.0}",
            if h.metadata { "yes" } else { "-" },
            h.attachments,
            h.scripts,
            h.comments
        );
        match result {
            Ok(()) => println!("{row}  ok"),
            Err(e) if e.starts_with("clean: ") && e.contains("damaged") => {
                refused += 1;
                println!("{row}  refused, damaged");
            }
            Err(e) => {
                ok = false;
                println!("{row}  FAIL {e}");
            }
        }
        let _ = std::fs::remove_file(&out);
    }
    let _ = std::fs::remove_dir_all(&tmp);
    println!("\n{checked} files checked ({refused} damaged, refused): {}", if ok { "OK" } else { "FAILED" });
    Ok(ok)
}

/// `edits-bench render-png FILE PAGE OUT [WIDTH]`: one page as PDFium draws it.
pub fn render_png(file: &Path, page: u32, out: &Path, width: u32) -> Res<bool> {
    let engine = Engine::start()?;
    let d = engine.open(file, password_for(file))?;
    let p = d.pages.get(page as usize).ok_or("no such page")?;
    let h = ((width as f32 * p.h / p.w).round() as u32).max(1);
    let rgba = engine.render_page(d.doc, page, width, h, 0)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(out)?), width, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&rgba)?;
    Ok(true)
}
