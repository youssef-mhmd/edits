//! `edits-bench content-check [DIR]`: edits' content model (edits_edit::content)
//! against PDFium on every corpus page. For each glyph the model places,
//! PDFium must have the same character at the same place; and the model
//! must place the characters PDFium has. Also times the model and lists
//! what it read only roughly.
//!
//! A file fails when fewer than 97% of the model's glyphs sit on a PDFium
//! character (fuzzed files excepted: they are for crashes). Files whose text
//! differs are listed as TEXT: PDFium reads some ToUnicode maps its own way,
//! and Arabic built from parts (letters and separate dots) is M8's.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::Instant;

use edits_core::Engine;
use edits_edit::content::page_content;
use edits_edit::pdf::{FileSource, PdfFile};

use unicode_normalization::UnicodeNormalization;

use crate::Res;
use crate::check::{password_for, pdf_files};

/// Pages read per file; long files are sampled evenly.
const MAX_PAGES: u32 = 60;
/// Below this share of glyphs found in place, a file is listed as a problem.
const GOOD: f64 = 0.97;

#[derive(Default)]
struct Tally {
    pages: u32,
    /// Our glyphs with visible text, and how many PDFium has in that place.
    ours: usize,
    ours_found: usize,
    /// PDFium's characters, and how many our glyphs cover.
    theirs: usize,
    theirs_found: usize,
    /// Our glyphs with no known text, and combining marks (not scored).
    unknown: usize,
    marks: usize,
    /// Our glyphs on some PDFium character, whatever its text.
    located: usize,
    ms: f64,
    /// Lines (left to right, visible) and how many PDFium's text has.
    lines: usize,
    lines_found: usize,
    paragraphs: usize,
    layout_ms: f64,
}

pub fn run(dir: &Path) -> Res<bool> {
    let engine = Engine::start()?;
    let mut total = Tally::default();
    let mut problems = Vec::new();
    let mut warnings: BTreeMap<String, usize> = BTreeMap::new();
    for path in pdf_files(dir)? {
        let name = path.strip_prefix(dir).unwrap_or(&path).display().to_string();
        let pw = password_for(&path);
        let ours = FileSource::open(&path).map_err(|e| e.to_string()).and_then(|s| {
            PdfFile::open_with_password(s, pw.clone().unwrap_or_default().as_bytes()).map_err(|e| e.to_string())
        });
        let (Ok(f), Ok(info)) = (ours, engine.open(&path, pw)) else {
            println!("SKIP       {name}: not readable by both");
            continue;
        };
        let pages = info.page_count;
        if f.pages().map(|p| p.len() as u32).ok() != Some(pages) {
            println!("PAGES-DIFF {name}: damaged; edits does not edit it");
            engine.close(info.doc);
            continue;
        }
        let step = pages.div_ceil(MAX_PAGES).max(1);
        let mut t = Tally::default();
        for page in (0..pages).step_by(step as usize) {
            let start = Instant::now();
            let content = match page_content(&f, page) {
                Ok(c) => c,
                Err(e) => {
                    println!("FAIL       {name} page {}: {e}", page + 1);
                    continue;
                }
            };
            t.ms += start.elapsed().as_secs_f64() * 1000.0;
            t.pages += 1;
            for w in &content.warnings {
                // Font names vary; count kinds of warning.
                let kind = w.split(':').next().unwrap_or(w).split(" in ").next().unwrap_or(w);
                let kind = kind.split(" for ").next().unwrap_or(kind).to_string();
                *warnings.entry(kind).or_default() += 1;
            }
            let start = Instant::now();
            let lay = edits_edit::content::layout::layout(&content);
            t.layout_ms += start.elapsed().as_secs_f64() * 1000.0;
            t.paragraphs += lay.paragraphs.len();
            let Ok(text) = engine.page_text(info.doc, page, 0) else { continue };
            // Lines: their text without spaces must be in PDFium's (folded alike).
            let squash = |s: &str| s.nfkc().filter(|c| !c.is_whitespace()).collect::<String>();
            let show = std::env::var_os("EDITS_SHOW_MISSES").is_some();
            let theirs_text = squash(&text.text);
            for l in &lay.lines {
                // Right-to-left letters (reading order is M8's) and private-use
                // characters (a file's own mapping) are left out.
                let skip =
                    |c: char| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0xE000..=0xF8FF);
                if l.rtl || l.invisible || l.text.contains('\u{FFFD}') || l.text.chars().any(skip) {
                    continue;
                }
                // PDFium drops the hyphen of a word broken at the line's end.
                let ours = squash(l.text.trim_end_matches(['-', '\u{AD}']));
                if ours.chars().count() < 3 {
                    continue;
                }
                t.lines += 1;
                if theirs_text.contains(&ours) {
                    t.lines_found += 1;
                } else if show {
                    println!("  miss p{}: {}", page + 1, l.text);
                }
            }
            // PDFium's characters with boxes, by character.
            let mut theirs: HashMap<char, Vec<(usize, [f32; 4])>> = HashMap::new();
            let mut n_theirs = 0;
            for (i, c) in text.text.chars().enumerate() {
                let b = &text.boxes[4 * i..4 * i + 4];
                if c.is_whitespace() || b.iter().all(|v| *v == 0.0) || is_mark(fold(c)) {
                    continue;
                }
                theirs.entry(fold(c)).or_default().push((n_theirs, [b[0], b[1], b[2], b[3]]));
                n_theirs += 1;
            }
            // Our glyphs' centres, as page fractions.
            let mut glyphs = Vec::new();
            for run in content.runs() {
                for g in &run.glyphs {
                    // No text, or only a control character (some files map
                    // the parts letters are built from to U+0000).
                    let Some(c) = g.text.chars().next().filter(|c| !c.is_control()) else {
                        t.unknown += 1;
                        continue;
                    };
                    if c.is_whitespace() {
                        continue;
                    }
                    if is_mark(fold(c)) {
                        t.marks += 1;
                        continue;
                    }
                    let cx = (g.bbox[0] + g.bbox[2]) / 2.0;
                    let cy = (g.bbox[1] + g.bbox[3]) / 2.0;
                    glyphs.push((fold(c), [cx, cy]));
                }
            }
            let points: Vec<[f32; 2]> = glyphs.iter().map(|(_, p)| *p).collect();
            let fr = engine.to_fractions(info.doc, page, points).unwrap_or_default();
            let all: Vec<[f32; 4]> = theirs.values().flatten().map(|(_, b)| *b).collect();
            let mut covered = vec![false; n_theirs];
            let mut found = 0;
            for ((c, _), p) in glyphs.iter().zip(&fr) {
                if all.iter().any(|b| {
                    let m = 0.6 * (b[2] - b[0]).abs().max((b[3] - b[1]).abs());
                    p[0] >= b[0].min(b[2]) - m
                        && p[0] <= b[0].max(b[2]) + m
                        && p[1] >= b[1].min(b[3]) - m
                        && p[1] <= b[1].max(b[3]) + m
                }) {
                    t.located += 1;
                }
                // The nearest box of the same character within a margin,
                // one not claimed yet if there is one.
                let hit = theirs.get(c).and_then(|list| {
                    let near = |(k, b): &&(usize, [f32; 4])| {
                        let (w, h) = ((b[2] - b[0]).abs(), (b[3] - b[1]).abs());
                        let m = 0.6 * w.max(h);
                        let inside = p[0] >= b[0].min(b[2]) - m
                            && p[0] <= b[0].max(b[2]) + m
                            && p[1] >= b[1].min(b[3]) - m
                            && p[1] <= b[1].max(b[3]) + m;
                        let d = (p[0] - (b[0] + b[2]) / 2.0).hypot(p[1] - (b[1] + b[3]) / 2.0);
                        inside.then_some((covered[*k], d))
                    };
                    list.iter()
                        .filter_map(|e| near(&e).map(|key| (key, e)))
                        .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
                        .map(|(_, e)| e)
                });
                if let Some((k, _)) = hit {
                    found += 1;
                    covered[*k] = true;
                }
            }
            t.ours += glyphs.len();
            t.ours_found += found;
            t.theirs += n_theirs;
            t.theirs_found += covered.iter().filter(|c| **c).count();
        }
        engine.close(info.doc);
        let placed = ratio(t.ours_found, t.ours);
        let covered = ratio(t.theirs_found, t.theirs);
        // Positions are the model's job and must hold; text that differs from
        // PDFium's (odd ToUnicode maps, Arabic built from parts) is shown.
        let located = ratio(t.located, t.ours);
        let fuzzed = name.starts_with("fuzzed");
        let flag = if located < GOOD && !fuzzed {
            "LOW "
        } else if placed < GOOD || covered < GOOD {
            "TEXT"
        } else {
            "ok  "
        };
        println!(
            "{flag}       {name}: {} pages, {:.1} ms/page, placed {:.1}% of {} (on a character {:.1}%), covers {:.1}% of PDFium's {}{}",
            t.pages,
            t.ms / t.pages.max(1) as f64,
            placed * 100.0,
            t.ours,
            ratio(t.located, t.ours) * 100.0,
            covered * 100.0,
            t.theirs,
            if t.unknown > 0 { format!(", {} glyphs without text", t.unknown) } else { String::new() }
        );
        if t.lines > 0 {
            println!(
                "           {} lines ({:.1}% in PDFium's text), {} paragraphs, layout {:.2} ms/page",
                t.lines,
                ratio(t.lines_found, t.lines) * 100.0,
                t.paragraphs,
                t.layout_ms / t.pages.max(1) as f64
            );
        }
        if flag == "LOW " && (t.ours > 0 || t.theirs > 0) {
            problems.push(name);
        }
        total.pages += t.pages;
        total.ours += t.ours;
        total.ours_found += t.ours_found;
        total.theirs += t.theirs;
        total.theirs_found += t.theirs_found;
        total.ms += t.ms;
        total.unknown += t.unknown;
        total.marks += t.marks;
        total.located += t.located;
        total.lines += t.lines;
        total.lines_found += t.lines_found;
        total.paragraphs += t.paragraphs;
        total.layout_ms += t.layout_ms;
    }
    println!();
    println!(
        "{} pages, {:.1} ms/page: placed {:.2}% of {} glyphs; covers {:.2}% of PDFium's {} characters",
        total.pages,
        total.ms / total.pages.max(1) as f64,
        ratio(total.ours_found, total.ours) * 100.0,
        total.ours,
        ratio(total.theirs_found, total.theirs) * 100.0,
        total.theirs
    );
    println!(
        "lines: {} ({:.2}% in PDFium's text), {} paragraphs, layout {:.2} ms/page",
        total.lines,
        ratio(total.lines_found, total.lines) * 100.0,
        total.paragraphs,
        total.layout_ms / total.pages.max(1) as f64
    );
    println!(
        "on a PDFium character: {:.2}%; {} glyphs without text, {} combining marks (not scored)",
        ratio(total.located, total.ours) * 100.0,
        total.unknown,
        total.marks
    );
    for (w, n) in &warnings {
        println!("  {n:5} pages: {w}");
    }
    if !problems.is_empty() {
        println!("glyphs off PDFium's characters (below {:.0}%): {}", GOOD * 100.0, problems.join(", "));
    }
    Ok(problems.is_empty())
}

/// A character as compared: its compatibility form's first character, so
/// Arabic presentation forms and ligatures match their letters.
fn fold(c: char) -> char {
    c.to_string().nfkc().next().unwrap_or(c)
}

/// Combining marks: placed by their font at an offset the model does not
/// know without the glyph outlines, so they are not scored.
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036F | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06ED | 0xFE20..=0xFE2F)
}

fn ratio(a: usize, b: usize) -> f64 {
    if b == 0 { 1.0 } else { a as f64 / b as f64 }
}

/// `edits-bench content FILE [PAGE] [OUT.png]`: the content model of one page,
/// run by run, then its lines and paragraphs; with OUT, the page drawn with
/// each paragraph's box (blue) and each line's (orange).
pub fn dump(path: &Path, page: u32, png_out: Option<&Path>) -> Res<bool> {
    use edits_edit::content::Element;
    use edits_edit::content::layout::layout;
    let pw = password_for(path).unwrap_or_default();
    let f = PdfFile::open_with_password(FileSource::open(path)?, pw.as_bytes()).map_err(|e| e.to_string())?;
    let c = page_content(&f, page).map_err(|e| e.to_string())?;
    for w in &c.warnings {
        println!("warning: {w}");
    }
    for e in &c.elements {
        match e {
            Element::Text(r) => {
                let g = &r.glyphs[0];
                println!(
                    "text {:?} {:.1}pt {} {:?}{}{} mode {} at ({:.1}, {:.1}) codes {:?}",
                    r.text(),
                    r.size,
                    r.font.name,
                    r.font.kind,
                    if r.font.embedded { " embedded" } else { "" },
                    if r.font.subset { " subset" } else { "" },
                    r.mode,
                    g.x,
                    g.y,
                    r.glyphs.iter().take(6).map(|g| g.code).collect::<Vec<_>>()
                );
            }
            Element::Image(i) => {
                println!("image {:?} {:?}", i.name.as_ref().map(|n| String::from_utf8_lossy(n).into_owned()), i.bbox)
            }
            Element::Form { bbox, name, .. } => println!("form {} {:?}", String::from_utf8_lossy(name), bbox),
            Element::Path(p) => println!(
                "path {:?}{}{}",
                p.bbox,
                if p.fill { " fill" } else { "" },
                if p.stroke { " stroke" } else { "" }
            ),
            Element::Shading(_) => println!("shading"),
        }
    }
    let lay = layout(&c);
    println!();
    for (k, p) in lay.paragraphs.iter().enumerate() {
        println!(
            "paragraph {k}: {:?}, spacing {:.1}, {} lines, unsure at {:?}",
            p.align,
            p.spacing,
            p.lines.len(),
            p.unsure
        );
        for &i in &p.lines {
            let l = &lay.lines[i];
            println!(
                "    {:6.1} {:6.1}..{:6.1} {:4.1}pt [{}]{}{} {}",
                l.baseline,
                l.start,
                l.end,
                l.size,
                l.font,
                if l.rtl { " rtl" } else { "" },
                if l.invisible { " invisible" } else { "" },
                l.text
            );
        }
    }
    if let Some(out) = png_out {
        draw_layout(path, page, &lay, out)?;
        println!("wrote {}", out.display());
    }
    Ok(true)
}

/// The page with the layout's boxes drawn over it.
fn draw_layout(path: &Path, page: u32, lay: &edits_edit::content::layout::Layout, out: &Path) -> Res<()> {
    use edits_core::RenderSpec;
    let engine = Engine::start()?;
    let info = engine.open(path, password_for(path))?;
    let size = info.pages.get(page as usize).ok_or("no such page")?;
    let w = 1200u32;
    let h = ((w as f32) * size.h / size.w).round().clamp(1.0, 4096.0) as u32;
    let tile =
        engine.render(RenderSpec { doc: info.doc, page, page_w: w, page_h: h, x: 0, y: 0, w, h, rotation: 0 }, 0)?;
    let mut rgba = tile.rgba;
    let (tw, th) = (tile.w as i64, tile.h as i64);
    let mut rect = |b: [f32; 4], colour: [u8; 3], thick: i64| -> Res<()> {
        let pts = engine.to_fractions(info.doc, page, vec![[b[0], b[1]], [b[2], b[3]]])?;
        let (x0, x1) = ((pts[0][0].min(pts[1][0]) * w as f32) as i64, (pts[0][0].max(pts[1][0]) * w as f32) as i64);
        let (y0, y1) = ((pts[0][1].min(pts[1][1]) * h as f32) as i64, (pts[0][1].max(pts[1][1]) * h as f32) as i64);
        let mut put = |x: i64, y: i64| {
            if x >= 0 && y >= 0 && x < tw && y < th {
                let i = ((y * tw + x) * 4) as usize;
                rgba[i..i + 3].copy_from_slice(&colour);
            }
        };
        for k in 0..thick {
            for x in x0 - k..=x1 + k {
                put(x, y0 - k);
                put(x, y1 + k);
            }
            for y in y0 - k..=y1 + k {
                put(x0 - k, y);
                put(x1 + k, y);
            }
        }
        Ok(())
    };
    for l in &lay.lines {
        rect(l.bbox, [255, 140, 0], 1)?;
    }
    for p in &lay.paragraphs {
        rect(p.bbox, [30, 90, 230], 2)?;
    }
    let file = std::fs::File::create(out)?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(file), tile.w, tile.h);
    e.set_color(png::ColorType::Rgba);
    e.write_header()?.write_image_data(&rgba)?;
    engine.close(info.doc);
    Ok(())
}

/// `edits-bench rewrite-check [DIR]`: removes every other paragraph's glyphs
/// from sampled pages of every corpus file, reads the pages again and
/// checks that every other glyph is exactly where it was.
pub fn rewrite_check(dir: &Path) -> Res<bool> {
    use edits_edit::content::{Element, layout::layout, reread, rewrite::rewrite_page};
    let (mut pages_done, mut removed, mut kept, mut moved, mut refused) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut ok = true;
    for path in pdf_files(dir)? {
        let name = path.strip_prefix(dir).unwrap_or(&path).display().to_string();
        if name.starts_with("fuzzed") {
            continue;
        }
        let pw = password_for(&path).unwrap_or_default();
        let Ok(f) = FileSource::open(&path)
            .map_err(|e| e.to_string())
            .and_then(|s| PdfFile::open_with_password(s, pw.as_bytes()).map_err(|e| e.to_string()))
        else {
            continue;
        };
        let n = f.pages().map(|p| p.len() as u32).unwrap_or(0);
        let step = n.div_ceil(20).max(1);
        let mut file_moved = 0;
        let mut file_refused = Vec::new();
        for page in (0..n).step_by(step as usize) {
            let Ok(c) = page_content(&f, page) else { continue };
            let lay = layout(&c);
            let mut remove = Vec::new();
            for p in lay.paragraphs.iter().step_by(2) {
                for &l in &p.lines {
                    remove.extend(lay.lines[l].glyphs.iter().copied());
                }
            }
            if remove.is_empty() {
                continue;
            }
            // Paragraphs inside form objects are not editable; leave them.
            remove.retain(|g| matches!(&c.elements[g.el], Element::Text(r) if matches!(r.src.stream, edits_edit::content::StreamId::Page(_))));
            let new = match rewrite_page(&c, &remove) {
                Ok(n) => n,
                Err(e) => {
                    file_refused.push(format!("page {}: {e}", page + 1));
                    refused += 1;
                    continue;
                }
            };
            let mut data = c.data.clone();
            for (s, bytes) in new {
                data[s] = bytes;
            }
            let Ok(after) = reread(&f, page, c.streams.clone(), data) else { continue };
            pages_done += 1;
            let gone: std::collections::HashSet<(usize, usize)> = remove.iter().map(|g| (g.el, g.g)).collect();
            let gone_ref = &gone;
            let expect: Vec<(u32, f32, f32)> = c
                .elements
                .iter()
                .enumerate()
                .filter_map(|(el, e)| match e {
                    Element::Text(r) => Some((el, r)),
                    _ => None,
                })
                .flat_map(|(el, r)| {
                    r.glyphs
                        .iter()
                        .enumerate()
                        .filter(move |(g, _)| !gone_ref.contains(&(el, *g)))
                        .map(|(_, g)| (g.code, g.x, g.y))
                })
                .collect();
            let got: Vec<(u32, f32, f32)> =
                after.runs().flat_map(|r| r.glyphs.iter().map(|g| (g.code, g.x, g.y))).collect();
            removed += gone.len();
            kept += expect.len();
            let same = expect.len() == got.len()
                && expect
                    .iter()
                    .zip(&got)
                    .all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 0.01 && (a.2 - b.2).abs() < 0.01);
            if !same {
                file_moved += 1;
                moved += 1;
            }
        }
        if file_moved > 0 {
            ok = false;
            println!("MOVED   {name}: other glyphs moved on {file_moved} pages");
        } else if !file_refused.is_empty() {
            println!("REFUSED {name}: {}", file_refused.join("; "));
        } else {
            println!("ok      {name}");
        }
    }
    println!();
    println!(
        "{pages_done} pages: removed {removed} glyphs, {kept} others stayed in place; pages with moved glyphs: {moved}; refused: {refused}"
    );
    Ok(ok)
}

/// Renders page `page` of `path` at `w` pixels wide: (rgba, w, h).
fn render_page(engine: &Engine, path: &Path, page: u32, w: u32) -> Res<(Vec<u8>, u32, u32, edits_core::DocId)> {
    use edits_core::RenderSpec;
    let info = engine.open(path, password_for(path))?;
    let size = info.pages.get(page as usize).ok_or("no such page")?;
    let h = ((w as f32) * size.h / size.w).round().clamp(1.0, 4096.0) as u32;
    let tile =
        engine.render(RenderSpec { doc: info.doc, page, page_w: w, page_h: h, x: 0, y: 0, w, h, rotation: 0 }, 0)?;
    Ok((tile.rgba, tile.w, tile.h, info.doc))
}

fn write_png(path: &Path, rgba: &[u8], w: u32, h: u32) -> Res<()> {
    let file = std::fs::File::create(path)?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    e.set_color(png::ColorType::Rgba);
    e.write_header()?.write_image_data(rgba)?;
    Ok(())
}

/// Pixels that differ between two renders, inside and outside `boxes`
/// (pixel rectangles), and a picture of the differences.
fn compare(a: &[u8], b: &[u8], w: u32, h: u32, boxes: &[[i64; 4]]) -> (usize, usize, Vec<u8>) {
    compare_at(a, b, w, h, boxes, 24)
}

/// Differences of smoothing at the edges of shapes and letters (a page
/// written again can be smoothed a little differently, up to about 56 of
/// 255); a letter or line appearing or going changes pixels by far more.
const SMOOTHING: i32 = 64;

/// As `compare`, counting pixels that differ by more than `least`.
fn compare_at(a: &[u8], b: &[u8], w: u32, h: u32, boxes: &[[i64; 4]], least: i32) -> (usize, usize, Vec<u8>) {
    let (mut inside, mut outside) = (0, 0);
    let mut diff = a.to_vec();
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let i = ((y * w as i64 + x) * 4) as usize;
            let d = (0..3).map(|k| (a[i + k] as i32 - b[i + k] as i32).abs()).max().unwrap_or(0);
            // Faded copy of the old page, with changes in red.
            for k in 0..3 {
                diff[i + k] = 255 - (255 - a[i + k]) / 4;
            }
            if d > least {
                diff[i..i + 3].copy_from_slice(&[230, 20, 20]);
                if boxes.iter().any(|r| x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3]) {
                    inside += 1;
                } else {
                    outside += 1;
                }
            }
        }
    }
    (inside, outside, diff)
}

/// `edits-bench text-edit FILE PAGE N TEXT OUT.pdf`: gives paragraph N of
/// page PAGE new text (TEXT "=" keeps its text, to compare the redraw;
/// "s/OLD/NEW/" replaces the first OLD),
/// saves OUT, and writes OUT-before.png, OUT-after.png and OUT-diff.png.
/// STYLE, as JSON (`{"size": 12, "bold": true}`), gives it a new look too.
/// Lists the page's paragraphs when N is missing.
pub fn text_edit(
    path: &Path,
    page: u32,
    n: Option<usize>,
    text: Option<&str>,
    out: Option<&Path>,
    style: Option<&str>,
) -> Res<bool> {
    let mut s = edits_edit::Session::open(path).map_err(|e| e.to_string())?;
    let paras = s.paragraphs(page).map_err(|e| e.to_string())?;
    let (Some(n), Some(text), Some(out)) = (n, text, out) else {
        for (k, p) in paras.iter().enumerate() {
            let t: String = p.text.chars().take(70).collect();
            println!(
                "{k:3} {} {:?} {:.1}pt {} {}{}{}",
                p.style.align,
                p.style.family,
                p.style.size,
                t,
                p.refused.as_deref().map(|r| format!(" [refused: {r}]")).unwrap_or_default(),
                p.substitute
                    .as_deref()
                    .map(|r| format!(" [{} not installed: {r}]", p.style.pdf_font))
                    .unwrap_or_default(),
                match &p.own_chars {
                    Some(c) => format!(" [own font: {} chars]", c.chars().count()),
                    None => " [own font: none]".into(),
                }
            );
        }
        return Ok(true);
    };
    let p = paras.get(n).ok_or("no such paragraph")?.clone();
    let new = if text == "=" {
        p.text.clone()
    } else if let Some((from, to)) =
        text.strip_prefix("s/").and_then(|r| r.strip_suffix('/')).and_then(|r| r.split_once('/'))
    {
        if !p.text.contains(from) {
            return Err(format!("{from:?} is not in the paragraph").into());
        }
        p.text.replacen(from, to, 1)
    } else {
        text.to_string()
    };
    let style: Option<edits_edit::StylePatch> =
        style.map(serde_json::from_str).transpose().map_err(|e| format!("STYLE: {e}"))?;
    if p.scan {
        // Recognised text on a scan: covered and written again, in the
        // paper's and the ink's colours as the page shows them.
        let engine = Engine::start()?;
        let info = engine.open(path, password_for(path))?;
        let size = *info.pages.get(page as usize).ok_or("no such page")?;
        let l = edits_core::sample::look(&engine, info.doc, page, size, p.bbox)?;
        engine.close(info.doc);
        println!("scan: {l:?}");
        let look =
            edits_edit::ScanLook { paper: l.paper, ink: l.ink, ink_box: l.ink_box, baseline: l.baseline, tall: l.tall };
        s.set_scan_text(page, &p.id, &new, &look).map_err(|e| e.to_string())?;
        if let Some(q) = s.paragraphs(page).map_err(|e| e.to_string())?.into_iter().find(|q| q.id == p.id) {
            println!(
                "scan line {:?}: set in {} at {:.1} pt, baseline {:.1}, colour {:?}",
                p.bbox, q.style.family, q.style.size, q.style.baseline, q.style.color
            );
        }
    } else {
        s.set_paragraph(page, &p.id, Some(&new), style.as_ref()).map_err(|e| e.to_string())?;
    }
    s.save(out).map_err(|e| e.to_string())?;
    let engine = Engine::start()?;
    let (a, w, h, doc) = render_page(&engine, path, page, 1200)?;
    let (b, _, _, _) = render_page(&engine, out, page, 1200)?;
    // The paragraph's box, a little larger, in pixels.
    let m = 2.0;
    let fr = engine.to_fractions(doc, page, vec![[p.bbox[0] - m, p.bbox[1] - m], [p.bbox[2] + m, p.bbox[3] + m]])?;
    let px = |v: f32, side: u32| (v * side as f32) as i64;
    let rect = [
        px(fr[0][0].min(fr[1][0]), w),
        px(fr[0][1].min(fr[1][1]), h),
        px(fr[0][0].max(fr[1][0]), w),
        px(fr[0][1].max(fr[1][1]), h),
    ];
    let (inside, outside, diff) = compare(&a, &b, w, h, &[rect]);
    let stem = out.with_extension("");
    let name = |suffix: &str| std::path::PathBuf::from(format!("{}-{suffix}.png", stem.display()));
    write_png(&name("before"), &a, w, h)?;
    write_png(&name("after"), &b, w, h)?;
    write_png(&name("diff"), &diff, w, h)?;
    println!("paragraph {n}: {:?} -> {:?}", p.text, new);
    let missing: String = match &p.own_chars {
        Some(own) => new.chars().filter(|c| !c.is_whitespace() && !own.contains(*c)).collect(),
        None => "(no usable font in the file)".into(),
    };
    if missing.is_empty() {
        println!("set in the file's font {}", p.style.pdf_font);
    } else {
        println!("not in the file's font {}: {missing:?} (installed family {})", p.style.pdf_font, p.style.family);
    }
    println!("changed pixels: {inside} inside the paragraph, {outside} outside it");
    Ok(outside == 0)
}

/// The colour that marks the glyphs `own_check` looks at.
const MARK: [f32; 3] = [0.5, 0.0, 0.25];

/// The font resource name edits gives its own fonts; glyphs in it are not
/// in the file's font.
const FONT_RES: &str = "EditsE";

/// Letters a file's own font is unlikely to have: one of them typed into a
/// paragraph forces the part of the text that needs it out of that font.
const MISSING: [char; 7] = ['\u{15F}', '\u{11F}', '\u{142}', '\u{151}', '\u{167}', '\u{14B}', '\u{20AC}'];

/// What share of text must stay in the file's font after one missing letter.
const ONE_MISSING_GATE: f64 = 0.95;

/// The first of `MISSING` that the font (`own_chars`) does not have.
fn missing_letter(own_chars: &str) -> Option<char> {
    MISSING.into_iter().find(|c| !own_chars.contains(*c))
}

/// `text` with `ch` typed after the first character of its first word of
/// three or more letters; None when it has no such word.
fn with_letter(text: &str, ch: char) -> Option<String> {
    let mut start = None;
    let mut len = 0;
    for (i, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        if c.is_alphabetic() {
            start.get_or_insert(i);
            len += 1;
        } else {
            if let (Some(s), true) = (start, len >= 3) {
                let first = text[s..].chars().next()?.len_utf8();
                let mut out = String::with_capacity(text.len() + ch.len_utf8());
                out.push_str(&text[..s + first]);
                out.push(ch);
                out.push_str(&text[s + first..]);
                return Some(out);
            }
            start = None;
            len = 0;
        }
    }
    None
}

/// `edits-bench own-check [DIR]`: edited text set in the file's own font.
/// On sampled pages, every paragraph that font can set is recoloured, which
/// sets all its lines again in it; then the new glyphs are compared with
/// the old: each should be on an old glyph of the same character. Shows
/// how many paragraphs can use the file's font, and how faithfully lines
/// are set again. Any panic fails.
pub fn own_check(dir: &Path) -> Res<bool> {
    let (mut paras, mut editable, mut own, mut glyphs, mut on, mut near) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let mut ok = true;
    let tmp = std::env::temp_dir().join("edits-own-check.pdf");
    for path in pdf_files(dir)? {
        let name = path.strip_prefix(dir).unwrap_or(&path).display().to_string();
        if name.starts_with("fuzzed") {
            continue;
        }
        let pw = password_for(&path).unwrap_or_default();
        type Counts = (usize, usize, usize, usize, usize, usize);
        let res = std::panic::catch_unwind(|| -> Result<Counts, String> {
            let Ok(mut s) = edits_edit::Session::open_with_password(&path, &pw) else { return Ok((0, 0, 0, 0, 0, 0)) };
            let n = s.page_count().unwrap_or(0);
            let step = n.div_ceil(10).max(1);
            let (mut p_all, mut p_edit, mut p_own) = (0, 0, 0);
            let mut pages = Vec::new();
            for page in (0..n).step_by(step as usize) {
                let Ok(list) = s.paragraphs(page) else { continue };
                p_all += list.len();
                let mut any = false;
                for p in list.iter().filter(|p| p.refused.is_none()) {
                    p_edit += 1;
                    let fits = p
                        .own_chars
                        .as_ref()
                        .is_some_and(|o| p.text.chars().all(|c| c.is_whitespace() || o.contains(c)));
                    if fits {
                        p_own += 1;
                        let patch = edits_edit::StylePatch { color: Some(MARK), ..Default::default() };
                        s.set_paragraph(page, &p.id, None, Some(&patch)).map_err(|e| e.to_string())?;
                        any = true;
                    }
                }
                if any {
                    pages.push(page);
                }
            }
            if pages.is_empty() {
                return Ok((p_all, p_edit, p_own, 0, 0, 0));
            }
            s.save(&tmp).map_err(|e| e.to_string())?;
            let open = |p: &Path| {
                FileSource::open(p)
                    .map_err(|e| e.to_string())
                    .and_then(|f| PdfFile::open_with_password(f, pw.as_bytes()).map_err(|e| e.to_string()))
            };
            let (before, after) = (open(&path)?, open(&tmp)?);
            let (mut g_all, mut g_on, mut g_near) = (0, 0, 0);
            for page in pages {
                let (Ok(a), Ok(b)) = (page_content(&before, page), page_content(&after, page)) else { continue };
                let old: Vec<(&str, f32, f32)> =
                    a.runs().flat_map(|r| r.glyphs.iter().map(|g| (g.text.as_str(), g.x, g.y))).collect();
                for r in b.runs().filter(|r| r.fill == MARK) {
                    for g in &r.glyphs {
                        if g.text.trim().is_empty() {
                            continue;
                        }
                        g_all += 1;
                        let at = |d: f32| {
                            old.iter().any(|o| o.0 == g.text && (o.1 - g.x).abs() < d && (o.2 - g.y).abs() < 0.6)
                        };
                        if at(2.0) {
                            g_near += 1;
                        }
                        if at(0.6) {
                            g_on += 1;
                        } else if std::env::var_os("EDITS_SHOW_MISSES").is_some() {
                            let near = old
                                .iter()
                                .filter(|o| o.0 == g.text && (o.2 - g.y).abs() < 2.0)
                                .min_by(|a, b| (a.1 - g.x).abs().total_cmp(&(b.1 - g.x).abs()));
                            println!("  miss {:?} at ({:.2}, {:.2}); nearest {near:?}", g.text, g.x, g.y);
                        }
                    }
                }
            }
            Ok((p_all, p_edit, p_own, g_all, g_on, g_near))
        });
        match res {
            Ok(Ok((a, e, o, g, n, m))) => {
                if e > 0 {
                    let pc = |n: usize| if g > 0 { format!("{:.1}%", 100.0 * n as f64 / g as f64) } else { "-".into() };
                    println!(
                        "ok    {name}: {a} paragraphs, {e} editable, {o} in the file's font; of {g} glyphs {} in place, {} within 2 pt",
                        pc(n),
                        pc(m)
                    );
                }
                (paras, editable, own, glyphs, on, near) =
                    (paras + a, editable + e, own + o, glyphs + g, on + n, near + m);
            }
            Ok(Err(e)) => {
                println!("FAIL  {name}: {e}");
                ok = false;
            }
            Err(_) => {
                println!("PANIC {name}");
                ok = false;
            }
        }
    }
    // Second pass: one letter the file's font lacks is typed into each
    // paragraph it could set; how much of the text stays in that font?
    let (mut m_paras, mut m_glyphs, mut m_own) = (0usize, 0usize, 0usize);
    for path in pdf_files(dir)? {
        let name = path.strip_prefix(dir).unwrap_or(&path).display().to_string();
        if name.starts_with("fuzzed") {
            continue;
        }
        let pw = password_for(&path).unwrap_or_default();
        let res = std::panic::catch_unwind(|| -> Result<(usize, usize, usize), String> {
            let Ok(mut s) = edits_edit::Session::open_with_password(&path, &pw) else { return Ok((0, 0, 0)) };
            let n = s.page_count().unwrap_or(0);
            let step = n.div_ceil(10).max(1);
            let (mut count, mut pages) = (0, Vec::new());
            for page in (0..n).step_by(step as usize) {
                let Ok(list) = s.paragraphs(page) else { continue };
                let mut any = false;
                for p in list.iter().filter(|p| p.refused.is_none() && !p.style.rtl && !p.scan) {
                    let Some(own_chars) = p.own_chars.as_ref() else { continue };
                    let Some(ch) = missing_letter(own_chars) else { continue };
                    let Some(text) = with_letter(&p.text, ch) else { continue };
                    let patch = edits_edit::StylePatch { color: Some(MARK), ..Default::default() };
                    s.set_paragraph(page, &p.id, Some(&text), Some(&patch)).map_err(|e| e.to_string())?;
                    count += 1;
                    any = true;
                }
                if any {
                    pages.push(page);
                }
            }
            if pages.is_empty() {
                return Ok((0, 0, 0));
            }
            s.save(&tmp).map_err(|e| e.to_string())?;
            let after = FileSource::open(&tmp)
                .map_err(|e| e.to_string())
                .and_then(|f| PdfFile::open_with_password(f, pw.as_bytes()).map_err(|e| e.to_string()))?;
            let (mut g_all, mut g_own) = (0, 0);
            for page in pages {
                let Ok(b) = page_content(&after, page) else { continue };
                for r in b.runs().filter(|r| r.fill == MARK) {
                    let in_own = !r.font_key.starts_with(FONT_RES.as_bytes());
                    let n = r.glyphs.iter().filter(|g| !g.text.trim().is_empty()).count();
                    g_all += n;
                    if in_own {
                        g_own += n;
                    }
                }
            }
            Ok((count, g_all, g_own))
        });
        match res {
            Ok(Ok((c, g, o))) => (m_paras, m_glyphs, m_own) = (m_paras + c, m_glyphs + g, m_own + o),
            Ok(Err(e)) => {
                println!("FAIL  {name} (one missing letter): {e}");
                ok = false;
            }
            Err(_) => {
                println!("PANIC {name} (one missing letter)");
                ok = false;
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    println!(
        "\n{paras} paragraphs, {editable} editable, {own} ({:.1}%) in the file's font; of {glyphs} glyphs set again {:.2}% in place (0.6 pt), {:.2}% within 2 pt",
        100.0 * own as f64 / editable.max(1) as f64,
        100.0 * on as f64 / glyphs.max(1) as f64,
        100.0 * near as f64 / glyphs.max(1) as f64
    );
    let kept = m_own as f64 / m_glyphs.max(1) as f64;
    println!("one missing letter: {m_paras} paragraphs, {m_glyphs} glyphs, {:.1}% in the file's font", 100.0 * kept);
    if m_glyphs > 0 && kept < ONE_MISSING_GATE {
        println!("FAIL  one missing letter: under {:.0}% in the file's font", 100.0 * ONE_MISSING_GATE);
        ok = false;
    }
    Ok(ok)
}

/// One edit of `damage_check`: what it is, and the boxes (user space) it may change.
type Damage = (String, Vec<[f32; 4]>);

/// An edit of `damage_check`, made on a fresh session of the original file.
type DamageEdit = Box<dyn Fn(&mut edits_edit::Session) -> Option<Damage>>;

/// `edits-bench damage-check [DIR] [OUT]`: edits do not damage the rest of
/// the page. On up to three pages of each file, each of these is made on
/// the original file, saved and rendered: a word of a paragraph written
/// with its letters reversed (same width, so the line stays), an object
/// moved, the same object deleted, a link added, a bookmark added. No pixel
/// may change outside the edited boxes (links and bookmarks: none at all).
/// Pages that fail are written to OUT (default: the temp folder) as
/// before, after and difference pictures.
pub fn damage_check(dir: &Path, out_dir: Option<&Path>) -> Res<bool> {
    use edits_edit::{BookmarkOp, LinkChange, ObjChange, Target};
    let engine = Engine::start()?;
    let out_dir = out_dir.map(Path::to_path_buf).unwrap_or_else(|| std::env::temp_dir().join("edits-damage"));
    std::fs::create_dir_all(&out_dir)?;
    let tmp = std::env::temp_dir().join("edits-damage-check.pdf");
    let (mut tests, mut failed, mut skipped) = (BTreeMap::<String, usize>::new(), 0usize, 0usize);
    let mut ok = true;
    for path in pdf_files(dir)? {
        let name = path.strip_prefix(dir).unwrap_or(&path).display().to_string();
        if name.starts_with("fuzzed") {
            continue;
        }
        let pw = password_for(&path).unwrap_or_default();
        let Ok(s) = edits_edit::Session::open_with_password(&path, &pw) else { continue };
        let n = s.page_count().unwrap_or(0);
        if n == 0 {
            continue;
        }
        let step = n.div_ceil(3).max(1);
        let Ok(before_info) = engine.open(&path, password_for(&path)) else { continue };
        for page in (0..n).step_by(step as usize).take(3) {
            let Some(size) = before_info.pages.get(page as usize).copied() else { continue };
            let w = 700u32;
            let h = ((w as f32) * size.h / size.w).round().clamp(1.0, 4096.0) as u32;
            let render = |doc| {
                engine
                    .render(
                        edits_core::RenderSpec { doc, page, page_w: w, page_h: h, x: 0, y: 0, w, h, rotation: 0 },
                        0,
                    )
                    .map(|t| t.rgba)
            };
            let Ok(before) = render(before_info.doc) else { continue };
            let mut edits: Vec<DamageEdit> = Vec::new();
            edits.push(Box::new(move |s| {
                let paras = s.paragraphs(page).ok()?;
                // Mixed fonts and sizes take the main style (a known limit).
                for p in paras.iter().filter(|p| p.refused.is_none() && !p.mixed) {
                    let Some(word) = p
                        .text
                        .split_whitespace()
                        .find(|w| w.chars().count() >= 5 && w.chars().all(char::is_alphabetic))
                    else {
                        continue;
                    };
                    let rev: String = word.chars().rev().collect();
                    if rev == word {
                        continue;
                    }
                    let text = p.text.replacen(word, &rev, 1);
                    s.set_paragraph_text(page, &p.id, &text).ok()?;
                    // A line more at most, below; a line may also run into
                    // the room beside it (its box: x and width).
                    let b = p.bbox;
                    let (x, w) = (p.style.x, p.style.width);
                    return Some(("text".into(), vec![[b[0].min(x), b[1] - p.style.spacing, b[2].max(x + w), b[3]]]));
                }
                None
            }));
            let pick = move |s: &edits_edit::Session| {
                let objs = s.page_objects(page).ok()?;
                let page_area = size.w * size.h;
                let area = |b: &[f32; 4]| (b[2] - b[0]) * (b[3] - b[1]);
                ["image", "form", "path"].iter().find_map(|k| {
                    objs.iter()
                        .find(|o| {
                            o.kind == *k
                                && o.refused.is_none()
                                && area(&o.bbox) > 50.0
                                && area(&o.bbox) < 0.6 * page_area
                        })
                        .cloned()
                })
            };
            edits.push(Box::new(move |s| {
                let o = pick(s)?;
                let b = o.bbox;
                let to = [b[0] + 12.0, b[1] - 12.0, b[2] + 12.0, b[3] - 12.0];
                s.set_page_object(page, &o.id, &ObjChange::Place { rect: to }).ok()?;
                Some((format!("move {}", o.kind), vec![b, to]))
            }));
            edits.push(Box::new(move |s| {
                let o = pick(s)?;
                s.set_page_object(page, &o.id, &ObjChange::Delete).ok()?;
                Some((format!("delete {}", o.kind), vec![o.bbox]))
            }));
            edits.push(Box::new(move |s| {
                let change = LinkChange {
                    rect: Some([20.0, 20.0, 120.0, 40.0]),
                    target: Some(Target::Uri { uri: "https://example.com/".into() }),
                    delete: false,
                };
                s.set_link(page, None, change).ok()?;
                Some(("link".into(), Vec::new()))
            }));
            edits.push(Box::new(move |s| {
                s.edit_bookmarks(BookmarkOp::Add { at: vec![0], title: "Check".into(), page, top: None }).ok()?;
                Some(("bookmark".into(), Vec::new()))
            }));
            for edit in &edits {
                let Ok(mut s) = edits_edit::Session::open_with_password(&path, &pw) else { continue };
                let Some((what, boxes)) = edit(&mut s) else {
                    skipped += 1;
                    continue;
                };
                let kind = what.split(' ').next().unwrap_or("").to_string();
                *tests.entry(kind).or_default() += 1;
                let fail = |why: String| {
                    println!("FAIL  {name} page {}: {what}: {why}", page + 1);
                };
                if let Err(e) = s.save(&tmp) {
                    fail(format!("saving: {e}"));
                    failed += 1;
                    ok = false;
                    continue;
                }
                let self_check = std::env::var_os("EDITS_DAMAGE_SELF").is_some();
                let reopen: &Path = if self_check { &path } else { &tmp };
                let Ok(after_info) = engine.open(reopen, password_for(&path)) else {
                    fail("the saved file does not open".into());
                    failed += 1;
                    ok = false;
                    continue;
                };
                let after = render(after_info.doc);
                engine.close(after_info.doc);
                let Ok(after) = after else {
                    fail("the saved page does not render".into());
                    failed += 1;
                    ok = false;
                    continue;
                };
                // The boxes in pixels, with room for strokes and smoothing.
                let m = 4.0;
                let mut rects = Vec::new();
                for b in &boxes {
                    let Ok(fr) =
                        engine.to_fractions(before_info.doc, page, vec![[b[0] - m, b[1] - m], [b[2] + m, b[3] + m]])
                    else {
                        continue;
                    };
                    let px = |v: f32, side: u32| (v * side as f32) as i64;
                    rects.push([
                        px(fr[0][0].min(fr[1][0]), w) - 1,
                        px(fr[0][1].min(fr[1][1]), h) - 1,
                        px(fr[0][0].max(fr[1][0]), w) + 1,
                        px(fr[0][1].max(fr[1][1]), h) + 1,
                    ]);
                }
                let (_, outside, diff) = compare_at(&before, &after, w, h, &rects, SMOOTHING);
                if outside > 0 {
                    failed += 1;
                    ok = false;
                    let safe: String =
                        name.chars().map(|c| if c.is_alphanumeric() || c == '.' { c } else { '_' }).collect();
                    let stem = format!("{safe}-p{}-{}", page + 1, what.replace(' ', "-"));
                    let file = |s: &str| out_dir.join(format!("{stem}-{s}.png"));
                    write_png(&file("before"), &before, w, h)?;
                    write_png(&file("after"), &after, w, h)?;
                    write_png(&file("diff"), &diff, w, h)?;
                    fail(format!("{outside} pixels changed outside the edit"));
                }
            }
        }
        engine.close(before_info.doc);
    }
    let _ = std::fs::remove_file(&tmp);
    let total: usize = tests.values().sum();
    println!(
        "\n{total} edits ({}), {failed} changed the page outside the edit; {skipped} pages had nothing of a kind to edit",
        tests.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", ")
    );
    Ok(ok)
}

/// `edits-bench arabic-check [DIR]`: the content model's right-to-left
/// lines in reading order (`Line::logical`) against the reader's page text
/// (PDFium's characters put in reading order by edits-core). Presentation
/// forms are read as the letters they show on both sides, and runs of
/// white space as one space. A line counts as found when its text is in the
/// page text, or in FILE.txt when there is one (the text the file was made
/// from, as for the Arabic Word documents). Lines with characters whose text is not known are counted apart.
/// `EDITS_SHOW_MISSES=1` lists the lines not found.
pub fn arabic_check(dir: &Path) -> Res<bool> {
    use edits_edit::content::layout::{layout, letters};
    let engine = Engine::start()?;
    let show = std::env::var_os("EDITS_SHOW_MISSES").is_some();
    let squash = |s: &str| letters(s).split_whitespace().collect::<Vec<_>>().join(" ");
    let (mut lines_all, mut found, mut unknown, mut pages_done) = (0usize, 0usize, 0usize, 0usize);
    for path in pdf_files(dir)? {
        let name = path.strip_prefix(dir).unwrap_or(&path).display().to_string();
        if name.starts_with("fuzzed") {
            continue;
        }
        let pw = password_for(&path).unwrap_or_default();
        let Ok(f) = FileSource::open(&path)
            .map_err(|e| e.to_string())
            .and_then(|s| PdfFile::open_with_password(s, pw.as_bytes()).map_err(|e| e.to_string()))
        else {
            continue;
        };
        let n = f.pages().map(|p| p.len() as u32).unwrap_or(0);
        let Ok(info) = engine.open(&path, password_for(&path)) else { continue };
        let step = n.div_ceil(10).max(1);
        let (mut file_lines, mut file_found, mut file_unknown) = (0, 0, 0);
        // The text the file was made from, when it is known (FILE.txt).
        let source = std::fs::read_to_string(path.with_extension("txt")).ok().map(|t| squash(&t));
        for page in (0..n).step_by(step as usize) {
            let Ok(c) = page_content(&f, page) else { continue };
            let lay = layout(&c);
            let rtl: Vec<_> = lay.lines.iter().filter(|l| l.rtl && !l.invisible).collect();
            if rtl.is_empty() {
                continue;
            }
            let page_text = match &source {
                Some(s) => s.clone(),
                None => {
                    let Ok(t) = engine.page_text(info.doc, page, 0) else { continue };
                    squash(&t.text)
                }
            };
            pages_done += 1;
            for l in rtl {
                let want = squash(&l.logical);
                if want.chars().count() < 3 {
                    continue;
                }
                if want.contains('\u{FFFD}') {
                    file_unknown += 1;
                    continue;
                }
                file_lines += 1;
                if page_text.contains(&want) {
                    file_found += 1;
                } else if show {
                    println!("  miss p{}: {want}", page + 1);
                }
            }
        }
        engine.close(info.doc);
        if file_lines + file_unknown > 0 {
            println!(
                "{:5.1}%  {name}: {file_found} of {file_lines} right-to-left lines found{}; {file_unknown} with unknown characters",
                100.0 * file_found as f64 / file_lines.max(1) as f64,
                if source.is_some() { " in its source text" } else { "" }
            );
        }
        (lines_all, found, unknown) = (lines_all + file_lines, found + file_found, unknown + file_unknown);
    }
    println!(
        "\n{pages_done} pages: {found} of {lines_all} right-to-left lines ({:.2}%) are in the reader's text; {unknown} lines have characters whose text is not known",
        100.0 * found as f64 / lines_all.max(1) as f64
    );
    Ok(true)
}

#[cfg(test)]
mod own_check_tests {
    use super::*;

    #[test]
    fn with_letter_types_inside_the_first_word() {
        assert_eq!(with_letter("The quick fox", '\u{15F}'), Some("T\u{15F}he quick fox".to_string()));
        assert_eq!(with_letter("a b", 'x'), None);
    }

    #[test]
    fn missing_letter_skips_letters_the_font_has() {
        assert_eq!(missing_letter("abc\u{15F}"), Some('\u{11F}'));
        assert_eq!(missing_letter("abc"), Some('\u{15F}'));
    }
}
