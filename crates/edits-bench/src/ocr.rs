//! OCR checks: parity with arabic-ocr (Python) and batch runs for scoring.
//!
//! - `ocr-parity [TESTS] [IMAGES]`: every tests/ocr/*.json (written by
//!   scripts/ocr-golden.py) against edits-ocr on the same grayscale page:
//!   same deskew angle, the same lines found (boxes within 2 px), the same
//!   symbols read, and the same final text, lines and word boxes.
//! - `ocr IN OUT [--correct-words]`: read a PNG file or a folder of them and
//!   write one arabic-ocr JSON file per image, for scripts/ocr-cer.py.

use std::path::{Path, PathBuf};
use std::time::Instant;

use edits_ocr::{Engine, Gray, Language, Options, Paths};
use serde_json::Value;

use crate::Res;

/// Boxes may differ by this much (PRD 8.5).
const BOX_TOLERANCE: f64 = 2.0;

pub fn load_png(path: &Path) -> Res<Gray> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut dec = png::Decoder::new(std::io::BufReader::new(file));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info()?;
    let mut buf = vec![0; r.output_buffer_size().ok_or("png too large")?];
    let info = r.next_frame(&mut buf)?;
    buf.truncate(info.buffer_size());
    let (w, h) = (info.width as usize, info.height as usize);
    Ok(match info.color_type {
        png::ColorType::Grayscale => Gray::from_vec(w, h, buf),
        png::ColorType::GrayscaleAlpha => Gray::from_vec(w, h, buf.as_chunks::<2>().0.iter().map(|p| p[0]).collect()),
        png::ColorType::Rgb => {
            let bgr: Vec<u8> = buf.as_chunks::<3>().0.iter().flat_map(|p| [p[2], p[1], p[0]]).collect();
            Gray::from_bgr(w, h, &bgr)
        }
        png::ColorType::Rgba => {
            let bgra: Vec<u8> = buf.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
            Gray::from_bgra(w, h, &bgra)
        }
        png::ColorType::Indexed => return Err("indexed PNG after EXPAND".into()),
    })
}

fn engine() -> Res<Engine> {
    let paths = Paths::beside_exe();
    if !paths.available() {
        return Err(format!(
            "OCR files missing in {} (run scripts/fetch-ocr.ps1, or set EDITS_OCR_DIR)",
            paths.models.display()
        )
        .into());
    }
    Ok(Engine::new(paths))
}

fn quad(v: &Value) -> Vec<(f64, f64)> {
    v.as_array()
        .map(|a| a.iter().map(|p| (p[0].as_f64().unwrap_or(f64::NAN), p[1].as_f64().unwrap_or(f64::NAN))).collect())
        .unwrap_or_default()
}

fn max_dist(a: &[(f64, f64)], b: &[(f64, f64)]) -> f64 {
    if a.len() != b.len() {
        return f64::INFINITY;
    }
    a.iter().zip(b).map(|(p, q)| (p.0 - q.0).abs().max((p.1 - q.1).abs())).fold(0.0, f64::max)
}

#[derive(Default)]
struct Tally {
    pages: usize,
    pages_ok: usize,
    lines: usize,
    lines_text_ok: usize,
    worst_box: f64,
    chars: usize,
    char_errors: usize,
}

/// Levenshtein distance over chars.
fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let sub = prev[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            cur[j] = sub.min(prev[j] + 1).min(cur[j - 1] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

pub fn parity(tests: &Path, images: &Path) -> Res<bool> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(tests)
        .map_err(|e| format!("{}: {e}", tests.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(format!("no parity files in {}", tests.display()).into());
    }
    let mut ocr = engine()?;
    let mut t = Tally::default();
    let mut seconds = 0.0;
    for f in &files {
        let want: Value = serde_json::from_str(&std::fs::read_to_string(f)?)?;
        let img = images.join(want["image"].as_str().unwrap_or_default());
        if !img.is_file() {
            println!("{}: image missing ({}); run scripts/ocr-golden.py", f.display(), img.display());
            continue;
        }
        let gray = load_png(&img)?;
        let name = f.file_stem().unwrap_or_default().to_string_lossy().to_string();
        let mut problems: Vec<String> = Vec::new();

        // Steps: deskew, then the lines found and what each reads.
        let prep = edits_ocr::preprocess::preprocess(&gray, true, false, false);
        let want_angle = want["angle"].as_f64().unwrap_or(f64::NAN);
        if (prep.angle - want_angle).abs() > 1e-9 {
            problems.push(format!("angle {} vs {}", prep.angle, want_angle));
        }
        let engine = ocr.load()?;
        let dets = engine.detector.detect(&prep.image)?;
        let want_dets = want["detections"].as_array().cloned().unwrap_or_default();
        if dets.len() != want_dets.len() {
            problems.push(format!("{} lines found vs {}", dets.len(), want_dets.len()));
        }
        let mut crops = Vec::new();
        let mut matched = Vec::new(); // (index in want, our detection)
        for d in &dets {
            let q: Vec<(f64, f64)> = d.quad.iter().map(|p| (p[0] as f64, p[1] as f64)).collect();
            let best = want_dets
                .iter()
                .enumerate()
                .map(|(i, w)| (i, max_dist(&q, &quad(&w["quad"]))))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((i, dist)) = best {
                t.worst_box = t.worst_box.max(dist);
                if dist > BOX_TOLERANCE {
                    problems.push(format!("line box off by {dist:.2} px"));
                }
                matched.push(i);
            }
            let rect = edits_ocr::detect::quad_to_rect(&d.quad);
            crops.push(edits_ocr::pipeline::crop_line(&prep.image, &rect).0);
        }
        // EDITS_OCR_DEBUG=DIR: compare with the crops ocr-golden.py --debug saved.
        if let Some(dbg) = std::env::var_os("EDITS_OCR_DEBUG") {
            let dbg = Path::new(&dbg).join(&name);
            let mut report = Vec::new();
            for (k, (c, &i)) in crops.iter().zip(&matched).enumerate() {
                let p = dbg.join(format!("crop{i:03}.png"));
                if let Ok(py) = load_png(&p) {
                    if (py.width, py.height) != (c.width, c.height) {
                        report.push(format!(
                            "crop {k}->{i}: size {}x{} vs {}x{}",
                            c.width, c.height, py.width, py.height
                        ));
                    } else {
                        let n = c.data.iter().zip(&py.data).filter(|(a, b)| a != b).count();
                        if n > 0 {
                            report.push(format!("crop {k}->{i}: {n} px differ"));
                        }
                    }
                }
            }
            let mut qd: Vec<f64> = dets
                .iter()
                .zip(&matched)
                .map(|(d, &i)| {
                    let q: Vec<(f64, f64)> = d.quad.iter().map(|p| (p[0] as f64, p[1] as f64)).collect();
                    max_dist(&q, &quad(&want_dets[i]["quad"]))
                })
                .collect();
            qd.sort_by(f64::total_cmp);
            report.push(format!("quad diff median {:.4} max {:.4}", qd[qd.len() / 2], qd[qd.len() - 1]));
            let sd: f64 = dets
                .iter()
                .zip(&matched)
                .map(|(d, &i)| (d.score - want_dets[i]["score"].as_f64().unwrap_or(0.0)).abs())
                .fold(0.0, f64::max);
            report.push(format!("score diff max {sd:.6}"));
            if let Ok(py) = load_png(&dbg.join("prep.png")) {
                let n = py.data.iter().zip(&prep.image.data).filter(|(a, b)| a != b).count();
                report.push(format!("prep: {n} px differ"));
            }
            println!("  debug: {}", if report.is_empty() { "crops identical".into() } else { report.join(", ") });
        }
        let workers = engine.workers;
        let decoded = engine.recognizer.recognize_batch(&crops, workers, 16)?;
        for (dec, &i) in decoded.iter().zip(&matched) {
            let ids: Vec<usize> = want_dets[i]["ids"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_u64().map(|v| v as usize)).collect())
                .unwrap_or_default();
            t.lines += 1;
            if dec.ids == ids {
                t.lines_text_ok += 1;
            } else {
                let a = edits_ocr::charset::decode(&dec.ids);
                let b = edits_ocr::charset::decode(&ids);
                problems.push(format!("line {i} reads differently ({} edits)", edit_distance(&a, &b)));
            }
        }

        // The whole page, with and without word correction.
        for (key, correct) in [("page", false), ("page_corrected", true)] {
            let clock = Instant::now();
            let page =
                ocr.read(&gray, &Options { language: Language::Arabic, correct_words: correct, ..Options::default() })?;
            if !correct {
                seconds += clock.elapsed().as_secs_f64();
            }
            let got = edits_ocr::json::page(&page, 0);
            let (gt, wt) = (got["text"].as_str().unwrap_or(""), want[key]["text"].as_str().unwrap_or(""));
            if !correct {
                t.chars += wt.chars().count();
                t.char_errors += edit_distance(gt, wt);
            }
            if gt != wt {
                problems.push(format!("{key}: text differs ({} edits)", edit_distance(gt, wt)));
            }
            let lines = |v: &Value| -> Vec<Value> {
                v["blocks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .flat_map(|b| b["lines"].as_array().cloned().unwrap_or_default())
                    .collect()
            };
            let (gl, wl) = (lines(&got), lines(&want[key]));
            if gl.len() != wl.len() {
                problems.push(format!("{key}: {} lines vs {}", gl.len(), wl.len()));
            }
            for (a, b) in gl.iter().zip(&wl) {
                let d = max_dist(&quad(&a["box"]), &quad(&b["box"]));
                if d > BOX_TOLERANCE {
                    problems.push(format!("{key}: line box off by {d:.2} px"));
                }
                let (aw, bw) = (
                    a["words"].as_array().cloned().unwrap_or_default(),
                    b["words"].as_array().cloned().unwrap_or_default(),
                );
                if aw.len() == bw.len() {
                    for (x, y) in aw.iter().zip(&bw) {
                        let d = max_dist(&quad(&x["box"]), &quad(&y["box"]));
                        t.worst_box = t.worst_box.max(d);
                        if d > BOX_TOLERANCE {
                            problems.push(format!("{key}: word box off by {d:.2} px"));
                        }
                    }
                }
            }
        }
        t.pages += 1;
        problems.dedup();
        if problems.is_empty() {
            t.pages_ok += 1;
            println!("{name}: ok ({} lines)", dets.len());
        } else {
            println!("{name}: {}", problems.join("; "));
        }
    }
    let cer = 100.0 * t.char_errors as f64 / t.chars.max(1) as f64;
    println!(
        "\n{}/{} pages identical; {}/{} lines read the same; worst box difference {:.2} px; \
         page text differs from Python by {cer:.3}% of characters; {:.2} s per page",
        t.pages_ok,
        t.pages,
        t.lines_text_ok,
        t.lines,
        t.worst_box,
        seconds / t.pages.max(1) as f64
    );
    Ok(t.pages_ok == t.pages && t.pages > 0)
}

pub fn batch(input: &Path, out: &Path, correct_words: bool) -> Res<bool> {
    let mut files: Vec<PathBuf> = if input.is_dir() {
        std::fs::read_dir(input)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
            .collect()
    } else {
        vec![input.to_owned()]
    };
    files.sort();
    std::fs::create_dir_all(out)?;
    let mut ocr = engine()?;
    let options = Options { language: Language::Arabic, correct_words, ..Options::default() };
    let clock = Instant::now();
    for f in &files {
        let gray = load_png(f)?;
        let page = ocr.read(&gray, &options)?;
        let tm = &page.timings;
        eprintln!(
            "{}: preprocess {:.2} detect {:.2} recognize {:.2} layout {:.3}",
            f.display(),
            tm.preprocess,
            tm.detect,
            tm.recognize,
            tm.layout
        );
        let name = f.file_name().map(|n| n.to_string_lossy().to_string());
        let doc = edits_ocr::json::document(std::slice::from_ref(&page), name.as_deref());
        let stem = f.file_stem().unwrap_or_default().to_string_lossy();
        std::fs::write(out.join(format!("{stem}.json")), serde_json::to_string_pretty(&doc)?)?;
    }
    println!("{} pages, {:.2} s per page", files.len(), clock.elapsed().as_secs_f64() / files.len().max(1) as f64);
    Ok(true)
}

/// Character error rate limits of `ocr-en-check`, as fractions.
const EN_CLEAN_LIMIT: f64 = 0.01;
const EN_SCAN_LIMIT: f64 = 0.03;

/// Axis-aligned bounds of four corners: x0, y0, x1, y1.
fn bounds(pts: impl IntoIterator<Item = (f64, f64)>) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for (x, y) in pts {
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    b
}

fn iou(a: [f64; 4], b: [f64; 4]) -> f64 {
    let inter = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0) * (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let area = |r: [f64; 4]| (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0);
    let union = area(a) + area(b) - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

/// Character errors of a page's lines against reference lines: each
/// reference line is paired with the unused line read whose box overlaps it
/// most (IoU at least 0.5), so the order lines come in does not matter. A
/// reference line with no partner counts all its characters; a line read
/// with no partner counts all of its own (insertions). Spaces at the ends
/// of a reference line are left out: RapidOCR keeps them, edits trims its
/// lines (the recogniser's own output is compared untrimmed in
/// crates/edits-ocr/tests/latin.rs).
fn line_errors(page: &edits_ocr::Page, want: &[Value]) -> (usize, usize) {
    let got: Vec<(&str, [f64; 4])> =
        page.lines().map(|l| (l.text.as_str(), bounds(l.corners.iter().map(|p| (p[0] as f64, p[1] as f64))))).collect();
    let mut used = vec![false; got.len()];
    let (mut errors, mut chars) = (0, 0);
    for line in want {
        let text = line["text"].as_str().unwrap_or("");
        chars += text.chars().count();
        let r = bounds(quad(&line["corners"]));
        let best = (0..got.len())
            .filter(|&i| !used[i])
            .map(|i| (i, iou(r, got[i].1)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|&(_, v)| v >= 0.5);
        match best {
            Some((i, _)) => {
                used[i] = true;
                errors += edit_distance(got[i].0, text.trim());
            }
            None => errors += text.chars().count(),
        }
    }
    errors += got.iter().zip(&used).filter(|(_, u)| !**u).map(|((t, _), _)| t.trim().chars().count()).sum::<usize>();
    (errors, chars)
}

/// Seconds for one read of `gray`.
fn timed(ocr: &mut Engine, gray: &Gray, language: Language) -> Res<(edits_ocr::Page, f64)> {
    let clock = Instant::now();
    let page = ocr.read(gray, &Options { language, ..Options::default() })?;
    Ok((page, clock.elapsed().as_secs_f64()))
}

fn pngs(dir: &Path) -> Res<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
        .collect();
    files.sort();
    Ok(files)
}

/// `ocr-en-check [TESTS] [IMAGES] [ARABIC]`: the English pipeline on every
/// tests/ocr-en reference (RapidOCR's text, scripts/ocr-en-golden.py) with
/// its CER and seconds per page, the Arabic pipeline's seconds on the same
/// pages, and what Auto costs over Arabic on the Arabic pages in ARABIC
/// (corpus/files/ocr). Fails when CER passes 1 % on the clean pages or 3 %
/// on the scans and the turned page (names starting `scan-` or `rotated-`).
pub fn en_check(tests: &Path, images: &Path, arabic: &Path, threads: Option<usize>) -> Res<bool> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(tests)
        .map_err(|e| format!("{}: {e}", tests.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(format!("no references in {}", tests.display()).into());
    }
    let mut ocr = engine()?;
    if let Some(n) = threads {
        ocr.set_threads(n);
    }
    if !ocr.paths().latin_available() {
        return Err(format!(
            "English OCR files missing in {} (run scripts/fetch-ocr.ps1)",
            ocr.paths().models.display()
        )
        .into());
    }
    // Load both pipelines before anything is timed.
    let warm = Gray::new(64, 64, 255);
    for language in [Language::Arabic, Language::English, Language::Auto] {
        ocr.read(&warm, &Options { language, ..Options::default() })?;
    }

    // (errors, chars, pages, English seconds, Arabic seconds) per group.
    let mut groups = [(0usize, 0usize, 0usize, 0f64, 0f64); 2];
    let mut ok = true;
    println!(
        "{:<24} {:<5} {:>5} {:>6} {:>6} {:>7} {:>8} {:>8} {:>8} {:>8} {:>8}",
        "fixture", "kind", "lines", "chars", "errors", "CER %", "en s", "en det", "en rec", "ar s", "ar rec"
    );
    for f in &files {
        let name = f.file_stem().unwrap_or_default().to_string_lossy().to_string();
        let img = images.join(format!("{name}.png"));
        if !img.is_file() {
            println!("{name}: image missing ({}); run scripts/ocr-en-fixtures.py", img.display());
            continue;
        }
        let want: Value = serde_json::from_str(&std::fs::read_to_string(f)?)?;
        let lines = want["lines"].as_array().cloned().unwrap_or_default();
        let gray = load_png(&img)?;
        let (page, en) = timed(&mut ocr, &gray, Language::English)?;
        let (ar_page, ar) = timed(&mut ocr, &gray, Language::Arabic)?;
        let (errors, chars) = line_errors(&page, &lines);
        let scan = name.starts_with("scan-") || name.starts_with("rotated-");
        let g = &mut groups[usize::from(scan)];
        *g = (g.0 + errors, g.1 + chars, g.2 + 1, g.3 + en, g.4 + ar);
        let cer = if chars == 0 { 0.0 } else { 100.0 * errors as f64 / chars as f64 };
        println!(
            "{name:<24} {:<5} {:>5} {chars:>6} {errors:>6} {cer:>7.3} {en:>8.2} {:>8.2} {:>8.2} {ar:>8.2} {:>8.2}",
            if scan { "scan" } else { "clean" },
            lines.len(),
            page.timings.detect,
            page.timings.recognize,
            ar_page.timings.recognize
        );
        if chars == 0 && errors > 0 {
            println!("  {name}: {errors} characters read on a page with no text");
            ok = false;
        }
    }
    println!();
    for (k, (label, limit)) in [("clean pages", EN_CLEAN_LIMIT), ("scans and turned", EN_SCAN_LIMIT)].iter().enumerate()
    {
        let (errors, chars, pages, en, ar) = groups[k];
        let cer = errors as f64 / chars.max(1) as f64;
        let pass = cer <= *limit;
        ok &= pass;
        println!(
            "{} {label}: {pages} pages, CER {:.3} % ({errors} of {chars}, limit {:.0} %); \
             English {:.2} s per page, Arabic {:.2} s per page",
            if pass { "PASS" } else { "FAIL" },
            cer * 100.0,
            limit * 100.0,
            en / pages.max(1) as f64,
            ar / pages.max(1) as f64
        );
    }
    let (pages, en, ar) = (groups[0].2 + groups[1].2, groups[0].3 + groups[1].3, groups[0].4 + groups[1].4);
    let (en, ar) = (en / pages.max(1) as f64, ar / pages.max(1) as f64);
    println!(
        "all {pages} pages: English {en:.2} s per page, Arabic {ar:.2} s per page ({:+.0} %)",
        100.0 * (en / ar.max(1e-9) - 1.0)
    );
    speed_warnings(en, ar);

    // Auto against Arabic on Arabic pages: the English re-reads' cost.
    let ar_pages = if arabic.is_dir() { pngs(arabic)? } else { Vec::new() };
    if ar_pages.is_empty() {
        println!("Auto overhead: no Arabic pages in {}", arabic.display());
    } else {
        let (mut t_ar, mut t_auto, mut changed) = (0.0, 0.0, 0);
        for p in &ar_pages {
            let gray = load_png(p)?;
            let (a, s) = timed(&mut ocr, &gray, Language::Arabic)?;
            let (b, u) = timed(&mut ocr, &gray, Language::Auto)?;
            t_ar += s;
            t_auto += u;
            changed += a.lines().zip(b.lines()).filter(|(x, y)| x.text != y.text).count();
        }
        let n = ar_pages.len() as f64;
        println!(
            "Auto on {} Arabic pages: Arabic {:.2} s per page, Auto {:.2} s per page ({:+.0} %); {changed} lines read differently",
            ar_pages.len(),
            t_ar / n,
            t_auto / n,
            100.0 * (t_auto / t_ar.max(1e-9) - 1.0)
        );
    }
    Ok(ok)
}

/// PRD 7: one page read in at most this many seconds.
const PAGE_SECONDS: f64 = 1.5;

/// Warns (timing is noisy, so it does not fail) when English is slower than
/// Arabic or than the PRD's time per page.
fn speed_warnings(en: f64, ar: f64) {
    if en > ar {
        println!("WARNING English is slower than Arabic: {en:.2} s against {ar:.2} s per page");
    }
    if en > PAGE_SECONDS {
        println!("WARNING English takes {en:.2} s per page, over the {PAGE_SECONDS} s target (PRD 7)");
    }
}

/// `ocr-speed [--threads N] FILE PAGE [FILE PAGE...]`: each page (from 1)
/// rendered as OCR renders it (300 dpi) and read in English, Arabic and Auto,
/// models loaded first; seconds per page.
pub fn speed(pages: &[(PathBuf, u32)], threads: Option<usize>) -> Res<bool> {
    use edits_core::{Engine as Pdf, RenderSpec};
    let pdf = Pdf::start()?;
    let mut ocr = engine()?;
    if let Some(n) = threads {
        ocr.set_threads(n);
    }
    let warm = Gray::new(64, 64, 255);
    for language in [Language::Arabic, Language::English, Language::Auto] {
        ocr.read(&warm, &Options { language, ..Options::default() })?;
    }
    let langs = [Language::English, Language::Arabic, Language::Auto];
    let mut total = [0.0; 3];
    println!(
        "{:<40} {:>5} {:>11} {:>6} {:>8} {:>8} {:>8}",
        "file", "page", "pixels", "lines", "en s", "ar s", "auto s"
    );
    for (file, page) in pages {
        let info = pdf.open(file, None)?;
        let p = page.saturating_sub(1).min(info.page_count.saturating_sub(1));
        let size = &info.pages[p as usize];
        let (w, h) = ocr_size(size.w, size.h);
        let spec = RenderSpec { doc: info.doc, page: p, page_w: w, page_h: h, x: 0, y: 0, w, h, rotation: 0 };
        let tile = pdf.render(spec, 0)?;
        pdf.close(info.doc);
        let gray = Gray::from_rgba(tile.w as usize, tile.h as usize, &tile.rgba);
        let mut secs = [0.0; 3];
        let mut lines = 0;
        for (k, &language) in langs.iter().enumerate() {
            let (read, s) = timed(&mut ocr, &gray, language)?;
            secs[k] = s;
            total[k] += s;
            if k == 0 {
                lines = read.lines().count();
            }
        }
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        println!(
            "{name:<40} {:>5} {:>11} {lines:>6} {:>8.2} {:>8.2} {:>8.2}",
            p + 1,
            format!("{}x{}", tile.w, tile.h),
            secs[0],
            secs[1],
            secs[2]
        );
    }
    let n = pages.len().max(1) as f64;
    let [en, ar, auto] = total.map(|t| t / n);
    println!(
        "{} pages, {} threads: English {en:.2} s per page, Arabic {ar:.2}, Auto {auto:.2}",
        pages.len(),
        threads.map_or("default".to_string(), |t| t.to_string())
    );
    speed_warnings(en, ar);
    Ok(true)
}

/// Lowercase words of letters and digits, counted.
fn word_bag(text: &str) -> std::collections::HashMap<String, usize> {
    let mut bag = std::collections::HashMap::new();
    for w in text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        *bag.entry(w.to_lowercase()).or_insert(0) += 1;
    }
    bag
}

/// (words of `truth` found in `read`, words in `truth`, words in `read`).
fn word_overlap(truth: &str, read: &str) -> (usize, usize, usize) {
    let (t, r) = (word_bag(truth), word_bag(read));
    let hit = t.iter().map(|(w, n)| (*n).min(r.get(w).copied().unwrap_or(0))).sum();
    (hit, t.values().sum(), r.values().sum())
}

/// `ocr-compare [--pages N] FILE...`: pages of PDFs that have their own text
/// (up to N per file, spread evenly; default 6) rendered at 300 dpi and read
/// in Arabic, English and Auto. Each reading is scored against the page's
/// own text by words (letters and digits, case ignored): recall is the share
/// of the page's words read, precision the share of words read that are on
/// the page. With `--text DIR`, each page's own text and the three
/// readings are written there as .txt files.
pub fn compare(files: &[PathBuf], per_file: usize, text_dir: Option<&Path>) -> Res<bool> {
    if let Some(d) = text_dir {
        std::fs::create_dir_all(d)?;
    }
    use edits_core::{Engine as Pdf, RenderSpec};
    let pdf = Pdf::start()?;
    let mut ocr = engine()?;
    let warm = Gray::new(64, 64, 255);
    let langs = [Language::Arabic, Language::English, Language::Auto];
    for language in langs {
        ocr.read(&warm, &Options { language, ..Options::default() })?;
    }
    // Per language: words hit, page words, words read, seconds.
    let mut total = [(0usize, 0usize, 0usize, 0.0f64); 3];
    let mut pages_done = 0;
    println!(
        "{:<44} {:>4} {:>6}   {:>15} {:>15} {:>15}",
        "file", "page", "words", "arabic R/P s", "english R/P s", "auto R/P s"
    );
    for file in files {
        let info = pdf.open(file, None)?;
        let n = info.page_count as usize;
        let take = per_file.min(n).max(1);
        let picks: Vec<u32> = (0..take).map(|i| ((i * n) / take) as u32).collect();
        for p in picks {
            let truth = pdf.page_text(info.doc, p, 0)?.text;
            let size = &info.pages[p as usize];
            let (w, h) = ocr_size(size.w, size.h);
            let spec = RenderSpec { doc: info.doc, page: p, page_w: w, page_h: h, x: 0, y: 0, w, h, rotation: 0 };
            let tile = pdf.render(spec, 0)?;
            let gray = Gray::from_rgba(tile.w as usize, tile.h as usize, &tile.rgba);
            let mut cells = Vec::new();
            for (k, &language) in langs.iter().enumerate() {
                let (read, s) = timed(&mut ocr, &gray, language)?;
                let (hit, tw, rw) = word_overlap(&truth, &read.text());
                if let Some(d) = text_dir {
                    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
                    let lang = ["arabic", "english", "auto"][k];
                    std::fs::write(d.join(format!("{stem}-p{}-{lang}.txt", p + 1)), read.text())?;
                    if k == 0 {
                        std::fs::write(d.join(format!("{stem}-p{}-truth.txt", p + 1)), &truth)?;
                    }
                }
                let t = &mut total[k];
                *t = (t.0 + hit, t.1 + tw, t.2 + rw, t.3 + s);
                let pct = |a: usize, b: usize| if b == 0 { 100.0 } else { 100.0 * a as f64 / b as f64 };
                cells.push(format!("{:>4.0}/{:>3.0} {:>5.2}", pct(hit, tw), pct(hit, rw), s));
            }
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let words: usize = word_bag(&truth).values().sum();
            println!("{:<44} {:>4} {words:>6}   {:>15} {:>15} {:>15}", name, p + 1, cells[0], cells[1], cells[2]);
            pages_done += 1;
        }
        pdf.close(info.doc);
    }
    println!();
    for (k, name) in ["Arabic (before M13)", "English", "Auto (default)"].iter().enumerate() {
        let (hit, tw, rw, s) = total[k];
        println!(
            "{name:<20} word recall {:>5.1} %  precision {:>5.1} %  {:.2} s per page",
            100.0 * hit as f64 / tw.max(1) as f64,
            100.0 * hit as f64 / rw.max(1) as f64,
            s / pages_done.max(1) as f64
        );
    }
    Ok(true)
}

/// Pixels per inch pages are read at (arabic-ocr's PDF_DPI).
pub const PAGE_DPI: f32 = 300.0;

/// The size a page is rendered at for OCR: 300 dpi, smaller for pages so
/// large that a side would pass the engine's largest tile.
pub fn ocr_size(w_pt: f32, h_pt: f32) -> (u32, u32) {
    let scale = (PAGE_DPI / 72.0).min(edits_core::MAX_TILE_SIDE as f32 / w_pt.max(h_pt).max(1.0));
    (((w_pt * scale).round() as u32).max(1), ((h_pt * scale).round() as u32).max(1))
}

/// `ocr-pdf SRC OUT [FIRST LAST]`: reads pages of SRC (all, or FIRST..=LAST,
/// 1-based), writes OUT with an invisible text layer, then reads OUT's text
/// back with PDFium and compares it with what was recognised (whitespace
/// ignored), and searches for a word of each page.
pub fn to_pdf(src: &Path, out: &Path, range: Option<(u32, u32)>) -> Res<bool> {
    use edits_core::{Engine as Pdf, RenderSpec, SearchOptions};
    std::fs::copy(src, out)?;
    let pdf = Pdf::start()?;
    let info = pdf.open(out, None)?;
    let (first, last) = range.unwrap_or((1, info.page_count));
    let pages: Vec<u32> = (first.max(1) - 1..last.min(info.page_count)).collect();
    let mut ocr = engine()?;
    let mut session = edits_edit::Session::open(out)?;
    let mut layers = Vec::new();
    let mut texts = Vec::new();
    let clock = Instant::now();
    for &p in &pages {
        let size = &info.pages[p as usize];
        let (w, h) = ocr_size(size.w, size.h);
        let t = Instant::now();
        let spec = RenderSpec { doc: info.doc, page: p, page_w: w, page_h: h, x: 0, y: 0, w, h, rotation: 0 };
        let tile = pdf.render(spec, 0)?;
        let render = t.elapsed().as_secs_f64();
        let gray = Gray::from_rgba(tile.w as usize, tile.h as usize, &tile.rgba);
        let page = ocr.read(&gray, &Options { language: Language::Arabic, ..Options::default() })?;
        let words = page.layer_words();
        let points: Vec<[f32; 2]> =
            words.iter().flat_map(|(q, _)| q.iter().map(|c| [c[0] / tile.w as f32, c[1] / tile.h as f32])).collect();
        let map = pdf.page_map(info.doc, p)?;
        let user: Vec<[f32; 2]> = points.into_iter().map(|pt| map.to_user(pt)).collect();
        let layer = edits_edit::OcrLayer {
            words: words
                .into_iter()
                .zip(user.as_chunks::<4>().0)
                .map(|((_, shown), q)| edits_edit::OcrWord { quad: *q, shown })
                .collect(),
        };
        println!(
            "page {}: {}x{} px, render {render:.2} s, OCR {:.2} s, {} words",
            p + 1,
            tile.w,
            tile.h,
            t.elapsed().as_secs_f64() - render,
            layer.words.len()
        );
        layers.push((p, layer));
        texts.push((p, page.text()));
    }
    session.set_page_text(1, layers)?;
    let len = session.save(out)?;
    pdf.close(info.doc);
    println!(
        "{}: {len} bytes, {:.2} s per page",
        out.display(),
        clock.elapsed().as_secs_f64() / pages.len().max(1) as f64
    );

    // Read back.
    let back = pdf.open(out, None)?;
    let squash = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let (mut errors, mut chars, mut found, mut searched) = (0, 0, 0, 0);
    for (p, want) in &texts {
        let got = pdf.page_text(back.doc, *p, 0)?.text;
        let (a, b) = (squash(want), squash(&got));
        let e = edit_distance(&a, &b);
        errors += e;
        chars += a.chars().count();
        if e > 0 {
            println!("page {}: read back with {e} differences in {} characters", p + 1, a.chars().count());
            if std::env::var_os("OCR_DUMP").is_some() {
                std::fs::write(out.with_extension(format!("{}.want.txt", p + 1)), want)?;
                std::fs::write(out.with_extension(format!("{}.got.txt", p + 1)), &got)?;
            }
        }
        // The longest word of the page should be found on it.
        if let Some(word) = want.split_whitespace().max_by_key(|w| w.chars().count()) {
            searched += 1;
            let hits = pdf.search_pages(back.doc, vec![*p], word.to_string(), SearchOptions::default(), 0)?;
            if hits.iter().any(|(_, m)| !m.is_empty()) {
                found += 1;
            } else {
                println!("page {}: \"{word}\" not found", p + 1);
            }
        }
    }
    let rate = errors as f64 / chars.max(1) as f64;
    println!(
        "read back: {errors} differences in {chars} characters ({:.3}%), search found {found} of {searched}",
        rate * 100.0
    );
    Ok(rate < 0.01 && found == searched)
}
