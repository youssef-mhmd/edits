//! `print-check` (M26): print layouts made by `edits_craft::print`
//! (`pdfcraft-print`).
//!
//! First a fixture, `DIR/print/numbered.pdf` (written if missing: twelve
//! pages that say "Page N", the fifth one landscape), where each layout's
//! sheets are read back by PDFium and each page's words must be where the
//! layout puts them: in order across or down, booklet pages paired and on the
//! side the binding asks for, posters cut into tiles.
//!
//! Then every corpus file in its own process (a panic, stack overflow or hang
//! is caught): each layout is laid out on the first pages, and the sheets PDF
//! must open in PDFium with one page per sheet, each the sheet's size, every
//! placed page inside its sheet (centred when it was asked to be larger), and
//! each placed page's pixels on the sheet must match its own render mapped
//! through its placement (text is no test here: PDFium's reading order mixes
//! pages that sit side by side).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use edits_core::{DocId, Engine};
use edits_craft::print::{Imposed, PrintOptions, SheetView, display_sizes, impose_doc};

use crate::Res;
use crate::harness::{self, Verdict, is_damaged, one_line, password_for, pdf_files};

/// Pages laid out per corpus file and layout; the whole file is laid out once with Fit.
const PAGES: usize = 24;
/// The most pages of a corpus file laid out with Fit (time is reported).
const ALL_PAGES: usize = 2000;
const PRIORITY: edits_core::Priority = 2500;

/// A4 portrait, PdfCraft's margin for Fit, Multiple and Booklet.
const A4: [f64; 2] = [595.28, 841.89];
const MARGIN: f64 = 18.0;

pub const DIR: &str = crate::harness::CORPUS;

/// The layouts every file is laid out with: a name and the options.
fn layouts(pages: usize) -> Vec<(&'static str, PrintOptions)> {
    let base = PrintOptions { pages: (0..pages as u32).collect(), paper: A4, ..PrintOptions::default() };
    let with = |f: &dyn Fn(&mut PrintOptions)| {
        let mut o = base.clone();
        f(&mut o);
        o
    };
    vec![
        ("fit", base.clone()),
        ("actual", with(&|o| o.size = "actual".into())),
        ("shrink", with(&|o| o.size = "shrink".into())),
        (
            "custom-50",
            with(&|o| {
                o.size = "custom".into();
                o.scale = 50.0;
            }),
        ),
        (
            "multiple-2",
            with(&|o| {
                o.layout = "multiple".into();
                o.per_sheet = 2;
            }),
        ),
        (
            "multiple-4",
            with(&|o| {
                o.layout = "multiple".into();
                o.per_sheet = 4;
                o.border = true;
            }),
        ),
        (
            "multiple-4-rev",
            with(&|o| {
                o.layout = "multiple".into();
                o.per_sheet = 4;
                o.order = "horizontal-reversed".into();
            }),
        ),
        (
            "multiple-6",
            with(&|o| {
                o.layout = "multiple".into();
                o.per_sheet = 6;
            }),
        ),
        (
            "multiple-9",
            with(&|o| {
                o.layout = "multiple".into();
                o.per_sheet = 9;
            }),
        ),
        (
            "multiple-16",
            with(&|o| {
                o.layout = "multiple".into();
                o.per_sheet = 16;
            }),
        ),
        ("booklet", with(&|o| o.layout = "booklet".into())),
        (
            "booklet-right",
            with(&|o| {
                o.layout = "booklet".into();
                o.binding = "right".into();
            }),
        ),
        (
            "booklet-front",
            with(&|o| {
                o.layout = "booklet".into();
                o.subset = "front".into();
            }),
        ),
        (
            "poster-200",
            with(&|o| {
                o.layout = "poster".into();
                o.scale = 200.0;
            }),
        ),
    ]
}

/// Sheets the layout must give for `n` pages; `None` when it depends on the
/// pages' sizes (posters).
fn expected_sheets(o: &PrintOptions, n: usize) -> Option<usize> {
    let padded = n.div_ceil(4) * 4;
    match o.layout.as_str() {
        "size" => Some(n),
        "multiple" => Some(n.div_ceil(o.per_sheet)),
        "booklet" if o.subset == "both" => Some(padded / 2),
        "booklet" => Some(padded / 4),
        _ => None,
    }
}

fn apply(m: &[f64; 6], x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// The placed (clipped) part of a page on its sheet, [x0, y0, x1, y1].
fn on_sheet(m: &[f64; 6], c: &[f64; 4]) -> [f64; 4] {
    let pts = [apply(m, c[0], c[1]), apply(m, c[2], c[1]), apply(m, c[0], c[3]), apply(m, c[2], c[3])];
    let xs = pts.map(|p| p.0);
    let ys = pts.map(|p| p.1);
    [
        xs.iter().copied().fold(f64::INFINITY, f64::min),
        ys.iter().copied().fold(f64::INFINITY, f64::min),
        xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        ys.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    ]
}

/// Geometry: sheet count, pages inside their sheet (and its margin where the
/// layout keeps one), in order, booklet pairs.
fn check_geometry(name: &str, o: &PrintOptions, sizes: &[(f64, f64)], sheets: &[SheetView]) -> Result<(), String> {
    let n = o.pages.len();
    if let Some(want) = expected_sheets(o, n)
        && sheets.len() != want
    {
        return Err(format!("{name}: {} sheets for {n} pages, expected {want}", sheets.len()));
    }
    // Actual size and a custom scale may be larger than the paper.
    let grows = o.layout == "size" && (o.size == "actual" || o.size == "custom");
    let margin = if matches!(o.layout.as_str(), "multiple" | "booklet") || (o.layout == "size" && o.size == "fit") {
        MARGIN
    } else {
        0.0
    };
    let mut seen = Vec::new();
    for (i, s) in sheets.iter().enumerate() {
        let (short, long) = (s.w.min(s.h), s.w.max(s.h));
        if (short - A4[0]).abs() > 0.5 || (long - A4[1]).abs() > 0.5 {
            return Err(format!("{name}: sheet {} is {:.1} x {:.1}, not A4", i + 1, s.w, s.h));
        }
        for p in &s.placed {
            let r = on_sheet(&p.matrix, &p.clip);
            let tol = 0.5;
            if o.layout != "poster"
                && !grows
                && (r[0] < margin - tol
                    || r[1] < margin - tol
                    || r[2] > s.w - margin + tol
                    || r[3] > s.h - margin + tol)
            {
                return Err(format!(
                    "{name}: page {} on sheet {} at [{:.1} {:.1} {:.1} {:.1}] leaves the sheet's {margin} pt margin ({:.1} x {:.1})",
                    p.page + 1,
                    i + 1,
                    r[0],
                    r[1],
                    r[2],
                    r[3],
                    s.w,
                    s.h
                ));
            }
            // A page printed larger than its paper is centred on it.
            if grows && s.placed.len() == 1 {
                let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
                if (cx - s.w / 2.0).abs() > 1.0 || (cy - s.h / 2.0).abs() > 1.0 {
                    return Err(format!("{name}: page {} is not centred on sheet {}", p.page + 1, i + 1));
                }
            }
            if (p.page as usize) >= sizes.len() {
                return Err(format!("{name}: page {} placed, the file has {}", p.page + 1, sizes.len()));
            }
            seen.push(p.page);
        }
        // Pages on one sheet never overlap (posters show one page per sheet).
        if o.layout != "poster" {
            for (a, pa) in s.placed.iter().enumerate() {
                for pb in &s.placed[a + 1..] {
                    let ra = on_sheet(&pa.matrix, &pa.clip);
                    let rb = on_sheet(&pb.matrix, &pb.clip);
                    let ix = ra[2].min(rb[2]) - ra[0].max(rb[0]);
                    let iy = ra[3].min(rb[3]) - ra[1].max(rb[1]);
                    if ix > 1.0 && iy > 1.0 {
                        return Err(format!(
                            "{name}: pages {} and {} overlap on sheet {}",
                            pa.page + 1,
                            pb.page + 1,
                            i + 1
                        ));
                    }
                }
            }
        }
        if o.layout == "booklet" {
            let padded = (n.div_ceil(4) * 4) as u32;
            if s.placed.len() > 2 {
                return Err(format!("{name}: {} pages on sheet {}", s.placed.len(), i + 1));
            }
            if let [a, b] = s.placed.as_slice()
                && a.page + b.page != padded - 1
            {
                return Err(format!("{name}: pages {} and {} share sheet {}", a.page + 1, b.page + 1, i + 1));
            }
        }
    }
    // Every page printed (once, except posters and front- or back-only booklets).
    let mut want: Vec<u32> = o.pages.clone();
    seen.sort_unstable();
    seen.dedup();
    want.sort_unstable();
    if (o.layout != "booklet" || o.subset == "both") && seen != want {
        return Err(format!("{name}: {} of {} pages printed", seen.len(), want.len()));
    }
    if o.layout == "multiple" {
        let order: Vec<u32> = sheets.iter().flat_map(|s| s.placed.iter().map(|p| p.page)).collect();
        if order != o.pages {
            return Err(format!("{name}: pages out of order"));
        }
    }
    Ok(())
}

/// Sheets are rendered at this many pixels per point for the comparison.
const SHEET_PX: f64 = 3.0;
/// Pixels are compared in blocks of this many a side (one point), averaged.
const BLOCK: u32 = 3;
/// Variance of a placed part's grey below which it has no ink to compare.
const MIN_INK: f64 = 0.002;
/// Correlation of a placed page's pixels with its own render that passes.
const MIN_CORR: f64 = 0.6;

fn grey(px: &[u8], i: usize) -> f64 {
    (px[i] as f64 * 0.299 + px[i + 1] as f64 * 0.587 + px[i + 2] as f64 * 0.114) / 255.0
}

/// Pearson correlation of pairs; `None` when the source has (almost) no ink.
fn correlation(pairs: &[(f64, f64)]) -> Option<f64> {
    let n = pairs.len() as f64;
    if n < 100.0 {
        return None;
    }
    let (ma, mb) = pairs.iter().fold((0.0, 0.0), |(a, b), p| (a + p.0, b + p.1));
    let (ma, mb) = (ma / n, mb / n);
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for (a, b) in pairs {
        sab += (a - ma) * (b - mb);
        saa += (a - ma) * (a - ma);
        sbb += (b - mb) * (b - mb);
    }
    // A part of a page that is one colour (or paper grain on a scan) says
    // nothing about where it went.
    if saa / n < MIN_INK {
        return None;
    }
    Some(if sbb == 0.0 { 0.0 } else { sab / (saa * sbb).sqrt() })
}

fn invert(m: &[f64; 6]) -> Option<[f64; 6]> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

/// Pages with an annotation that prints differently from how it shows on
/// screen: one without the Print flag, or hidden, or not shown (NoView).
/// They print as Acrobat prints them, so their render is no reference.
fn print_differs(doc: &edits_craft::cos::Document) -> std::collections::HashSet<u32> {
    use edits_craft::cos::Object;
    let mut out = std::collections::HashSet::new();
    for (i, page) in edits_craft::pages(doc).into_iter().enumerate() {
        let p = doc.get(page);
        let annots = match p.as_dict().and_then(|d| d.get(b"Annots")) {
            Some(Object::Array(a)) => a.clone(),
            Some(Object::Ref(r)) => doc.get(*r).as_array().cloned().unwrap_or_default(),
            _ => continue,
        };
        for a in annots {
            let a = match a {
                Object::Ref(r) => doc.get(r),
                other => std::sync::Arc::new(other),
            };
            let Some(d) = a.as_dict() else { continue };
            if matches!(d.name(b"Subtype"), Some(b"Popup") | Some(b"Link")) {
                continue;
            }
            let f = d.get(b"F").and_then(Object::as_int).unwrap_or(0);
            if f & 4 == 0 || f & 2 != 0 || f & 32 != 0 {
                out.insert(i as u32);
                break;
            }
        }
    }
    out
}

/// What a placed page is compared with.
enum Reference<'a> {
    /// PDFium's render of the source page: what the screen shows.
    Screen(DocId),
    /// PdfCraft's own reading of the page: the file laid out at actual size,
    /// one page per sheet. Placement is checked against this, so a damaged
    /// file that PdfCraft and PDFium read differently is not a placement fault.
    Own { doc: DocId, sheets: &'a [SheetView] },
}

/// A reference render: pixels, width, height, and the pixel a display point lands on.
type Sampler = (Vec<u8>, u32, u32, Box<dyn Fn(f64, f64) -> (i64, i64)>);

impl Reference<'_> {
    /// Page `p` (display size `size`) at about `k` pixels per point.
    fn render(&self, engine: &Engine, p: u32, size: (f64, f64), k: f64) -> Option<Sampler> {
        match self {
            Reference::Screen(doc) => {
                let k = k.min(4000.0 / size.0.max(size.1));
                let (w, h) = ((size.0 * k).round().max(1.0) as u32, (size.1 * k).round().max(1.0) as u32);
                let px = engine.render_page(*doc, p, w, h, PRIORITY).ok()?;
                let dh = size.1;
                Some((px, w, h, Box::new(move |x, y| ((x * k) as i64, ((dh - y) * k) as i64))))
            }
            Reference::Own { doc, sheets } => {
                let i = sheets.iter().position(|s| s.placed.first().is_some_and(|q| q.page == p))?;
                let s = &sheets[i];
                let m = s.placed[0].matrix;
                let k = k.min(4000.0 / s.w.max(s.h));
                let (w, h) = ((s.w * k).round().max(1.0) as u32, (s.h * k).round().max(1.0) as u32);
                let px = engine.render_page(*doc, i as u32, w, h, PRIORITY).ok()?;
                let sh = s.h;
                Some((
                    px,
                    w,
                    h,
                    Box::new(move |x, y| {
                        let (sx, sy) = apply(&m, x, y);
                        ((sx * k) as i64, ((sh - sy) * k) as i64)
                    }),
                ))
            }
        }
    }
}

/// The file's pages laid out at actual size, one to a sheet, on paper that
/// holds the largest: PdfCraft's own reading of each page.
fn own_reading(doc: &edits_craft::cos::Document, sizes: &[(f64, f64)], pages: usize) -> Option<Imposed> {
    let short = sizes[..pages].iter().map(|s| s.0.min(s.1)).fold(72.0f64, f64::max);
    let long = sizes[..pages].iter().map(|s| s.0.max(s.1)).fold(72.0f64, f64::max);
    if long > 14400.0 {
        return None;
    }
    let o = PrintOptions {
        pages: (0..pages as u32).collect(),
        paper: [short, long],
        size: "actual".into(),
        ..PrintOptions::default()
    };
    impose_doc(doc, &o).ok()
}

/// Each placed page compared by pixels with its own render, mapped through
/// its placement: the worst correlation, pages with no ink left out.
#[allow(clippy::too_many_arguments)]
fn check_pixels(
    name: &str,
    engine: &Engine,
    reference: &Reference,
    sizes: &[(f64, f64)],
    sheets_doc: DocId,
    sheets: &[SheetView],
    up_to: usize,
    skip: &std::collections::HashSet<u32>,
) -> Result<Option<f64>, String> {
    let mut worst: Option<f64> = None;
    for (i, s) in sheets.iter().enumerate().take(up_to) {
        if s.placed.iter().all(|p| skip.contains(&p.page)) {
            continue;
        }
        let (sw, sh) = ((s.w * SHEET_PX).round() as u32, (s.h * SHEET_PX).round() as u32);
        let sheet = engine
            .render_page(sheets_doc, i as u32, sw, sh, PRIORITY)
            .map_err(|e| format!("{name}: sheet {}: {e}", i + 1))?;
        for p in s.placed.iter().filter(|p| !skip.contains(&p.page)) {
            let Some(inv) = invert(&p.matrix) else { continue };
            // The reference at the size the page is placed at, so both are sampled alike.
            let scale = (p.matrix[0] * p.matrix[3] - p.matrix[1] * p.matrix[2]).abs().sqrt();
            let Some((page, pw, ph, at)) = reference.render(engine, p.page, sizes[p.page as usize], scale * SHEET_PX)
            else {
                continue;
            };
            let r = on_sheet(&p.matrix, &p.clip);
            // Keep clear of the cell's edge (borders, cut marks, antialiasing).
            let (x0, x1) = (((r[0] * SHEET_PX) + 3.0).max(0.0) as u32, ((r[2] * SHEET_PX) - 3.0).min(sw as f64) as u32);
            let (y0, y1) = (
                ((s.h - r[3]) * SHEET_PX + 3.0).max(0.0) as u32,
                (((s.h - r[1]) * SHEET_PX) - 3.0).min(sh as f64) as u32,
            );
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            // Blocks of BLOCK x BLOCK pixels, every `step`th one on large cells.
            let blocks = ((x1 - x0) / BLOCK) as u64 * ((y1 - y0) / BLOCK) as u64;
            let step = ((blocks / 60_000) as f64).sqrt().max(1.0) as u32 * BLOCK;
            let mut pairs = Vec::new();
            for by in (y0..y1.saturating_sub(BLOCK)).step_by(step as usize) {
                for bx in (x0..x1.saturating_sub(BLOCK)).step_by(step as usize) {
                    let (mut a, mut b, mut n) = (0.0, 0.0, 0);
                    for py in by..by + BLOCK {
                        for px in bx..bx + BLOCK {
                            let (sx, sy) = ((px as f64 + 0.5) / SHEET_PX, s.h - (py as f64 + 0.5) / SHEET_PX);
                            let (x, y) = apply(&inv, sx, sy);
                            if x < p.clip[0] || x > p.clip[2] || y < p.clip[1] || y > p.clip[3] {
                                continue;
                            }
                            let (qx, qy) = at(x, y);
                            if qx < 0 || qy < 0 || qx >= pw as i64 || qy >= ph as i64 {
                                continue;
                            }
                            a += grey(&page, (qy as usize * pw as usize + qx as usize) * 4);
                            b += grey(&sheet, (py as usize * sw as usize + px as usize) * 4);
                            n += 1;
                        }
                    }
                    if n == (BLOCK * BLOCK) as i32 {
                        pairs.push((a / n as f64, b / n as f64));
                    }
                }
            }
            let Some(c) = correlation(&pairs) else { continue };
            worst = Some(worst.map_or(c, |w: f64| w.min(c)));
            if c < MIN_CORR {
                return Err(format!(
                    "{name}: page {} on sheet {} matches its own render by {:.2} (correlation)",
                    p.page + 1,
                    i + 1,
                    c
                ));
            }
        }
    }
    Ok(worst)
}

/// Writes the sheets, opens them in PDFium and checks pages and sizes.
fn open_sheets(engine: &Engine, name: &str, r: &Imposed, tmp: &Path) -> Result<DocId, String> {
    std::fs::write(tmp, &r.pdf).map_err(|e| e.to_string())?;
    let info = engine.open(tmp, None).map_err(|e| format!("{name}: PDFium could not open the sheets: {e}"))?;
    if info.page_count as usize != r.sheets.len() {
        engine.close(info.doc);
        return Err(format!("{name}: the PDF has {} pages for {} sheets", info.page_count, r.sheets.len()));
    }
    for (i, (p, s)) in info.pages.iter().zip(&r.sheets).enumerate() {
        if (p.w as f64 - s.w).abs() > 1.0 || (p.h as f64 - s.h).abs() > 1.0 {
            engine.close(info.doc);
            return Err(format!("{name}: page {} is {} x {}, sheet {:.1} x {:.1}", i + 1, p.w, p.h, s.w, s.h));
        }
    }
    Ok(info.doc)
}

fn tmp_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("edits-print-check-{}-{tag}.pdf", std::process::id()))
}

/// Removes a file when dropped.
struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

// ------------------------------------------------------------------ fixture

/// A small PDF of `pages` pages that say "Page N" in Helvetica, with the
/// fifth page landscape, written by hand so the check needs nothing else.
fn numbered_pdf(pages: usize) -> Vec<u8> {
    let mut objs: Vec<String> = Vec::new();
    // 1 catalog, 2 pages, 3 font, then a page and its content per page.
    objs.push("<< /Type /Catalog /Pages 2 0 R >>".into());
    let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", 4 + 2 * i)).collect();
    objs.push(format!("<< /Type /Pages /Count {pages} /Kids [{}] >>", kids.join(" ")));
    objs.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into());
    for i in 0..pages {
        let (w, h) = if i == 4 { (842, 595) } else { (595, 842) };
        objs.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            5 + 2 * i
        ));
        // The words near the middle, and a line of filler so there is text to find.
        let body = format!(
            "BT /F1 64 Tf {} {} Td (Page {}) Tj ET BT /F1 14 Tf 60 80 Td (The quick brown fox jumps over the lazy dog {}) Tj ET",
            w / 2 - 110,
            h / 2,
            i + 1,
            i + 1
        );
        objs.push(format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()));
    }
    let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes(),
    );
    out
}

/// Where on sheet `sheet` the words "Page N" are: the centre of their
/// characters, as fractions of the sheet (x right, y down).
fn where_page(engine: &Engine, doc: DocId, sheet: u32, n: usize) -> Option<(f64, f64)> {
    let t = engine.page_text(doc, sheet, PRIORITY).ok()?;
    let want = format!("Page {n}");
    let chars: Vec<(char, &[f32; 4])> = t.text.chars().zip(t.boxes.as_chunks::<4>().0).collect();
    let text: String = chars.iter().map(|c| c.0).collect();
    // The big words: "Page N" not followed by another digit.
    let mut from = 0;
    while let Some(k) = text[from..].find(&want) {
        let start = text[..from + k].chars().count();
        let end = start + want.chars().count();
        let next = chars.get(end).map(|c| c.0);
        if !next.is_some_and(|c| c.is_ascii_digit()) {
            let b: Vec<&[f32; 4]> = chars[start..end].iter().map(|c| c.1).collect();
            let x = b.iter().map(|b| (b[0] + b[2]) as f64 / 2.0).sum::<f64>() / b.len() as f64;
            let y = b.iter().map(|b| (b[1] + b[3]) as f64 / 2.0).sum::<f64>() / b.len() as f64;
            return Some((x, y));
        }
        from += k + want.len();
    }
    None
}

/// Where a page's words must be: layout, sheet from 1, page from 1, in the
/// left half (or not), in the top half (or not); `None` leaves that side free.
type Spot = (&'static str, u32, usize, Option<bool>, Option<bool>);

fn fixture(dir: &Path, engine: &Engine) -> Result<Vec<String>, String> {
    let path = dir.join("print").join("numbered.pdf");
    if !path.exists() {
        std::fs::create_dir_all(path.parent().unwrap_or(dir)).map_err(|e| e.to_string())?;
        std::fs::write(&path, numbered_pdf(12)).map_err(|e| e.to_string())?;
    }
    let doc = edits_craft::open_bytes(Arc::new(std::fs::read(&path).map_err(|e| e.to_string())?), "")
        .map_err(|e| e.to_string())?;
    let sizes = display_sizes(&doc);
    let skip = print_differs(&doc);
    let src = engine.open(&path, None).map_err(|e| e.to_string())?.doc;
    let mut lines = Vec::new();
    let own = own_reading(&doc, &sizes, sizes.len()).ok_or("the file could not be laid out at actual size")?;
    let own_tmp = tmp_path("own");
    let own_doc = open_sheets(engine, "own", &own, &own_tmp)?;
    let reference = Reference::Own { doc: own_doc, sheets: &own.sheets };
    // PdfCraft's reading of this clean file is what the screen shows.
    match check_pixels("own reading", engine, &Reference::Screen(src), &sizes, own_doc, &own.sheets, usize::MAX, &skip)
    {
        Ok(w) => lines.push(format!("own reading against the screen: {}", w.map_or("-".into(), |w| format!("{w:.2}")))),
        Err(e) => return Err(format!("PdfCraft's reading differs from the screen: {e}")),
    }
    // Where each page must be: (layout, sheet from 1, page from 1, left half?, top half?).
    let expect: &[Spot] = &[
        ("multiple-4", 1, 1, Some(true), Some(true)),
        ("multiple-4", 1, 2, Some(false), Some(true)),
        ("multiple-4", 1, 3, Some(true), Some(false)),
        ("multiple-4", 1, 4, Some(false), Some(false)),
        ("multiple-4-rev", 1, 1, Some(false), Some(true)),
        ("multiple-4-rev", 1, 2, Some(true), Some(true)),
        ("multiple-2", 1, 1, Some(true), None),
        ("multiple-2", 1, 2, Some(false), None),
        // A left-bound booklet of 12: the outer sheet's front has 12 then 1,
        // its back 2 then 11; bound on the right, each side reads the other way.
        ("booklet", 1, 12, Some(true), None),
        ("booklet", 1, 1, Some(false), None),
        ("booklet", 2, 2, Some(true), None),
        ("booklet", 2, 11, Some(false), None),
        ("booklet", 5, 8, Some(true), None),
        ("booklet", 5, 5, Some(false), None),
        ("booklet", 6, 6, Some(true), None),
        ("booklet", 6, 7, Some(false), None),
        ("booklet-right", 1, 1, Some(true), None),
        ("booklet-right", 1, 12, Some(false), None),
        ("booklet-front", 1, 12, Some(true), None),
        ("booklet-front", 2, 10, Some(true), None),
    ];
    let mut failed = Vec::new();
    for (name, o) in layouts(12) {
        let t = Instant::now();
        let r = impose_doc(&doc, &o).map_err(|e| format!("{name}: {e}"))?;
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        check_geometry(name, &o, &sizes, &r.sheets)?;
        let tmp = tmp_path(name);
        let sheets_doc = open_sheets(engine, name, &r, &tmp)?;
        let text = check_pixels(name, engine, &reference, &sizes, sheets_doc, &r.sheets, usize::MAX, &skip);
        let mut placed = 0;
        for &(l, sheet, page, left, top) in expect.iter().filter(|e| e.0 == name) {
            match where_page(engine, sheets_doc, sheet - 1, page) {
                Some((x, y)) => {
                    let ok = left.is_none_or(|l| (x < 0.5) == l) && top.is_none_or(|t| (y < 0.5) == t);
                    if ok {
                        placed += 1;
                    } else {
                        failed.push(format!("{l}: \"Page {page}\" at ({x:.2}, {y:.2}) on sheet {sheet}"));
                    }
                }
                None => failed.push(format!("{l}: \"Page {page}\" is not on sheet {sheet}")),
            }
        }
        if name == "multiple-4" {
            // The check itself: page 1 moved 40 pt across its cell must fail.
            let mut moved = r.sheets[..1].to_vec();
            moved[0].placed[0].matrix[4] += 40.0;
            match check_pixels(name, engine, &reference, &sizes, sheets_doc, &moved, 1, &skip) {
                Ok(_) => failed.push("the pixel check passed a page moved by 40 pt".into()),
                Err(e) => lines
                    .push(format!("self-test: page 1 moved 40 pt fails ({})", e.rsplit("by ").next().unwrap_or(""))),
            }
        }
        if name == "poster-200" {
            // An A4 page at 200% takes four A4 sheets (less the overlap), each showing part of it.
            let per_page = r.sheets.iter().filter(|s| s.placed.iter().any(|p| p.page == 0)).count();
            if per_page < 4 {
                failed.push(format!("poster-200: page 1 on {per_page} sheets"));
            }
        }
        engine.close(sheets_doc);
        let _ = std::fs::remove_file(&tmp);
        let text = match text {
            Ok(w) => w.map_or("-".to_string(), |w| format!("{w:.2}")),
            Err(e) => {
                failed.push(e);
                "FAIL".into()
            }
        };
        lines.push(format!(
            "{name:<15} {:>3} sheets  {ms:>6.1} ms  match {text:>4}  positions {placed}",
            r.sheets.len()
        ));
    }
    engine.close(src);
    engine.close(own_doc);
    let _ = std::fs::remove_file(&own_tmp);
    if failed.is_empty() { Ok(lines) } else { Err(failed.join("; ")) }
}

// ------------------------------------------------------------------ corpus

pub fn run(dir: &Path) -> Res<bool> {
    let engine = Engine::start()?;
    println!("Fixture print/numbered.pdf (12 pages, page 5 landscape, A4 sheets):");
    let fixture_ok = match fixture(dir, &engine) {
        Ok(lines) => {
            for l in lines {
                println!("  {l}");
            }
            true
        }
        Err(e) => {
            println!("  WRONG {e}");
            false
        }
    };
    drop(engine);

    let files = pdf_files(dir)?;
    let (mut bad, mut refused, mut slowest, mut differ, mut drawn_otherwise) = (0, 0, (0.0f64, String::new()), 0, 0);
    for f in &files {
        let (verdict, r) = harness::isolated("print", f);
        match verdict {
            Verdict::Refused => refused += 1,
            Verdict::Ok => {
                if r.get("screen").is_some_and(|v| v.starts_with("differs")) {
                    differ += 1;
                }
                if r.has("match=damaged") {
                    drawn_otherwise += 1;
                }
                if let Some(ms) = r.get_f64("all_ms")
                    && ms > slowest.0
                {
                    slowest = (ms, f.strip_prefix(dir).unwrap_or(f).display().to_string());
                }
            }
            _ => bad += 1,
        }
        let name = f.strip_prefix(dir).unwrap_or(f).display();
        println!("{verdict:<8} {name}  {r}");
    }
    println!(
        "\n{} files: {} laid out every layout, {} refused cleanly, {} crashed, hung or laid out wrong; slowest whole file (Fit) {:.0} ms ({})",
        files.len(),
        files.len() - refused - bad,
        refused,
        bad,
        slowest.0,
        slowest.1
    );
    println!(
        "{differ} damaged files print otherwise than the screen shows them (PdfCraft and PDFium read the damage differently; only fuzzed/ and damaged-* may)"
    );
    println!(
        "{drawn_otherwise} damaged files draw a page otherwise on a sheet than on its own (placement checked by geometry; only fuzzed/ and damaged-* may)"
    );
    println!("fixture: {}", if fixture_ok { "pass" } else { "FAIL" });
    Ok(bad == 0 && fixture_ok)
}

/// Child process: one line, `OK ...`, `REFUSED ...` or `WRONG ...`.
pub fn file(path: &Path) -> Res<bool> {
    let pw = password_for(path).unwrap_or_default();
    let data = Arc::new(std::fs::read(path)?);
    let doc = match edits_craft::open_bytes(data, &pw) {
        Ok(d) => d,
        Err(e) => {
            println!("REFUSED open: {}", one_line(e));
            return Ok(true);
        }
    };
    let sizes = display_sizes(&doc);
    if sizes.is_empty() {
        println!("REFUSED no pages");
        return Ok(true);
    }
    // Pages PdfCraft cannot size can't be laid out: refused, never wrong.
    if sizes.iter().any(|(w, h)| !(w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0)) {
        println!("REFUSED a page with no size");
        return Ok(true);
    }
    // Removed after the engine below has closed it (dropped in reverse order).
    let own_tmp = tmp_path("own");
    let _cleanup = Cleanup(own_tmp.clone());
    let engine = Engine::start()?;
    let skip = print_differs(&doc);
    let src = engine.open(path, (!pw.is_empty()).then(|| pw.clone())).ok().map(|i| i.doc);
    let n = sizes.len().min(PAGES);
    // Placement is checked against PdfCraft's own reading of each page; that
    // reading is checked against the screen once, below.
    let own = own_reading(&doc, &sizes, n);
    let own_doc = own.as_ref().and_then(|o| open_sheets(&engine, "own", o, &own_tmp).ok());
    let reference = match (&own, own_doc, src) {
        (Some(o), Some(d), _) => Some(Reference::Own { doc: d, sheets: &o.sheets }),
        (_, _, Some(s)) => Some(Reference::Screen(s)),
        _ => None,
    };
    let screen = match (&own, own_doc, src) {
        (Some(o), Some(d), Some(s)) => {
            match check_pixels("screen", &engine, &Reference::Screen(s), &sizes, d, &o.sheets, n, &skip) {
                Ok(w) => w.map_or("-".to_string(), |w| format!("{w:.2}")),
                Err(e) => format!(
                    "differs({})",
                    e.trim_start_matches("screen: ")
                        .replace(" matches its own render by ", " ")
                        .replace(" (correlation)", "")
                ),
            }
        }
        _ => "-".into(),
    };
    let damaged = is_damaged(path);
    if screen.starts_with("differs") && !damaged {
        println!("WRONG the printed pages differ from the screen: {screen} (repairs={})", doc.repair_log().len());
        return Ok(true);
    }
    let (mut sheets, mut worst_text, mut max_ms) = (0usize, None::<f64>, 0.0f64);
    let mut damaged_pixels = None::<String>;
    for (name, o) in layouts(n) {
        let t = Instant::now();
        let r = match impose_doc(&doc, &o) {
            Ok(r) => r,
            Err(e) if name == "fit" => {
                println!("REFUSED {name}: {}", one_line(e));
                return Ok(true);
            }
            Err(e) => {
                println!("WRONG {name}: {} (fit worked)", one_line(e));
                return Ok(true);
            }
        };
        max_ms = max_ms.max(t.elapsed().as_secs_f64() * 1000.0);
        if let Err(e) = check_geometry(name, &o, &sizes, &r.sheets) {
            println!("WRONG {e}");
            return Ok(true);
        }
        let tmp = tmp_path(name);
        let sheets_doc = match open_sheets(&engine, name, &r, &tmp) {
            Ok(d) => d,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                println!("WRONG {e}");
                return Ok(true);
            }
        };
        // Pixels are checked on a few sheets of the layouts that move pages about.
        if let Some(reference) = &reference
            && matches!(name, "fit" | "multiple-4" | "booklet" | "poster-200")
        {
            match check_pixels(name, &engine, reference, &sizes, sheets_doc, &r.sheets, 4, &skip) {
                Ok(Some(w)) => worst_text = Some(worst_text.map_or(w, |x: f64| x.min(w))),
                Ok(None) => {}
                // A damaged page may draw otherwise inside a sheet than on its
                // own (a fuzzed path that fills the page once it is a form);
                // its placement is checked by the geometry above, so in damaged
                // files this is reported, not counted as a wrong layout.
                Err(e) if damaged => {
                    if damaged_pixels.is_none() {
                        damaged_pixels = Some(one_line(e).replace(' ', "_"));
                    }
                }
                Err(e) => {
                    engine.close(sheets_doc);
                    if std::env::var_os("EDITS_KEEP_SHEETS").is_some() {
                        eprintln!("kept {}", tmp.display());
                    } else {
                        let _ = std::fs::remove_file(&tmp);
                    }
                    println!("WRONG {e} (repairs={})", doc.repair_log().len());
                    return Ok(true);
                }
            }
        }
        engine.close(sheets_doc);
        if std::env::var_os("EDITS_KEEP_SHEETS").is_some() {
            eprintln!("kept {}", tmp.display());
        } else {
            let _ = std::fs::remove_file(&tmp);
        }
        sheets += r.sheets.len();
    }
    // The whole file once, for time.
    let all = sizes.len().min(ALL_PAGES);
    let t = Instant::now();
    let whole =
        impose_doc(&doc, &PrintOptions { pages: (0..all as u32).collect(), paper: A4, ..PrintOptions::default() });
    let all_ms = t.elapsed().as_secs_f64() * 1000.0;
    if let Err(e) = whole {
        println!("WRONG all {all} pages: {}", one_line(e));
        return Ok(true);
    }
    let text = match damaged_pixels {
        Some(e) => format!("damaged({e})"),
        None => worst_text.map_or("-".to_string(), |w| format!("{w:.2}")),
    };
    println!(
        "OK pages={} layouts=14 sheets={sheets} max_ms={max_ms:.0} all_ms={all_ms:.0} match={text} screen={screen} unprinted_annots={} repairs={}",
        sizes.len(),
        skip.len(),
        doc.repair_log().len()
    );
    Ok(true)
}
