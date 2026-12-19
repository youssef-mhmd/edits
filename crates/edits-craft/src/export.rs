//! Export to Word (.docx), HTML, RTF and Markdown through `pdfcraft-export` (M21).
//!
//! Pages are built from edits' own content model (`edits_edit::content`), using
//! edits' paragraph grouping and `Line::logical` so Arabic text stays in logical
//! reading order, and extracting embedded image XObjects and table rules.
//!
//! Because `pdfcraft-export` does not mark right-to-left paragraphs in `.docx`,
//! exported Word files are post-processed through `wordcraft-docx` so every
//! Arabic/Hebrew paragraph carries `w:bidi` (`ParaProps.bidi = Some(true)`),
//! opening right-to-left in both edits' own Word view (M15) and Microsoft Word.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use edits_edit::Session;
use edits_edit::content::image::extract_image;
use edits_edit::content::layout::{is_rtl, layout_with};
use edits_edit::content::{Element, page_box_and_rotate, page_content, paragraph_text};
use edits_edit::pdf::{FileSource, Layered, PdfFile, Ref, Source};
use pdfcraft_export::{Block, Image, Page};

use crate::Error;

/// Flowing document export formats powered by `pdfcraft-export`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Docx,
    Html,
    Rtf,
    Markdown,
}

/// Document-level metadata passed to the exporters.
#[derive(Clone, Debug, Default)]
pub struct ExportMeta {
    pub title: String,
    pub language: Option<String>,
}

/// Snapshotted source of an open PDF document for lock-free export.
pub struct ExportSource<'a> {
    pub path: &'a Path,
    pub tail: Arc<Vec<u8>>,
    pub password: &'a str,
    pub title: &'a str,
}

type ImageCache = HashMap<Ref, Option<(&'static str, Arc<[u8]>)>>;

/// Page transform from PDF user space into displayed page points (y up).
#[derive(Clone, Copy)]
struct PageMap {
    x0: f64,
    y0: f64,
    cw: f64,
    ch: f64,
    rot: i32,
}

impl PageMap {
    fn new(crop: [f32; 4], rot: i32) -> Self {
        let x0 = f64::from(crop[0]);
        let y0 = f64::from(crop[1]);
        let cw = f64::from(crop[2] - crop[0]).max(1.0);
        let ch = f64::from(crop[3] - crop[1]).max(1.0);
        Self { x0, y0, cw, ch, rot }
    }

    fn size(self) -> (f64, f64) {
        match self.rot {
            90 | 270 => (self.ch, self.cw),
            _ => (self.cw, self.ch),
        }
    }

    fn point(self, x: f64, y: f64) -> (f64, f64) {
        let dx = x - self.x0;
        let dy = y - self.y0;
        match self.rot {
            90 => (dy, self.cw - dx),
            180 => (self.cw - dx, self.ch - dy),
            270 => (self.ch - dy, dx),
            _ => (dx, dy),
        }
    }

    fn rect(self, b: [f32; 4]) -> [f64; 4] {
        let pts = [
            self.point(f64::from(b[0]), f64::from(b[1])),
            self.point(f64::from(b[2]), f64::from(b[1])),
            self.point(f64::from(b[2]), f64::from(b[3])),
            self.point(f64::from(b[0]), f64::from(b[3])),
        ];
        let mut out = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for (x, y) in pts {
            out[0] = out[0].min(x);
            out[1] = out[1].min(y);
            out[2] = out[2].max(x);
            out[3] = out[3].max(y);
        }
        out
    }

    fn angle(self, user_deg: f64) -> f64 {
        let mut a = (user_deg - f64::from(self.rot)).rem_euclid(360.0);
        if a > 180.0 {
            a -= 360.0;
        }
        if a.abs() <= 0.1 { 0.0 } else { a }
    }
}

fn overlaps_page(r: [f64; 4], w: f64, h: f64) -> bool {
    r.iter().all(|v| v.is_finite()) && r[2] > 0.0 && r[0] < w && r[3] > 0.0 && r[1] < h
}

/// Cap on ruled lines collected per page (keeps table detection fast on complex vector drawings).
const MAX_RULES: usize = 2000;

/// Extracts one page from `pdf` into a `pdfcraft_export::Page`.
fn extract_page<S: Source>(pdf: &PdfFile<S>, page_index: u32, images: &mut ImageCache) -> Result<Page, Error> {
    let (crop, rot) = page_box_and_rotate(pdf, page_index).map_err(edits_edit::EditError::from)?;
    let map = PageMap::new(crop, rot);
    let (width, height) = map.size();
    let content = page_content(pdf, page_index).map_err(edits_edit::EditError::from)?;
    let lay = layout_with(&content, &[]);

    let mut blocks = Vec::with_capacity(lay.paragraphs.len());
    for para in &lay.paragraphs {
        let lines: Vec<&edits_edit::content::layout::Line> =
            para.lines.iter().filter_map(|&i| lay.lines.get(i)).collect();
        if lines.is_empty() {
            continue;
        }
        let text = paragraph_text(&lines, para.align);
        if text.trim().is_empty() {
            continue;
        }
        let rect = map.rect(para.bbox);
        if !rect.iter().all(|v| v.is_finite()) {
            continue;
        }
        let size = f64::from(lines[0].size);
        let size = if size.is_finite() && size > 0.0 { size } else { 11.0 };

        // Majority bold, italic and fill colour across the paragraph's glyphs.
        let mut bold_n = 0usize;
        let mut italic_n = 0usize;
        let mut total_n = 0usize;
        let mut colors: Vec<([u8; 3], [f32; 3], usize)> = Vec::new();
        for line in &lines {
            for g in &line.glyphs {
                if let Some(Element::Text(run)) = content.elements.get(g.el) {
                    total_n += 1;
                    if run.font.bold {
                        bold_n += 1;
                    }
                    if run.font.italic {
                        italic_n += 1;
                    }
                    let q = run.fill.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
                    match colors.iter_mut().find(|c| c.0 == q) {
                        Some(entry) => entry.2 += 1,
                        None => colors.push((q, run.fill, 1)),
                    }
                }
            }
        }
        let bold = total_n > 0 && bold_n * 2 >= total_n;
        let italic = total_n > 0 && italic_n * 2 >= total_n;
        let color = colors
            .into_iter()
            .max_by_key(|c| c.2)
            .map(|c| c.1.map(|v| f64::from(v.clamp(0.0, 1.0))))
            .unwrap_or([0.0; 3]);

        let user_deg = f64::from(lines[0].dir[1]).atan2(f64::from(lines[0].dir[0])).to_degrees();
        let rotation = map.angle(user_deg);

        blocks.push(Block { text, rect, size, bold, italic, color, rotation, space_around: [false, false] });
    }

    let mut page_images = Vec::new();
    let mut rules = Vec::new();

    for el in &content.elements {
        match el {
            Element::Image(im) => {
                let Some(r) = im.obj_ref else { continue };
                let [a, b, c, d, e, f] = im.matrix;
                let corners = [(e, f), (a + e, b + f), (a + c + e, b + d + f), (c + e, d + f)];
                let mut rect = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
                for (ux, uy) in corners {
                    let (px, py) = map.point(ux, uy);
                    rect[0] = rect[0].min(px);
                    rect[1] = rect[1].min(py);
                    rect[2] = rect[2].max(px);
                    rect[3] = rect[3].max(py);
                }
                if !overlaps_page(rect, width, height) || rect[2] - rect[0] < 1.0 || rect[3] - rect[1] < 1.0 {
                    continue;
                }
                let entry = images
                    .entry(r)
                    .or_insert_with(|| extract_image(pdf, r).map(|(ext, bytes)| (ext, Arc::<[u8]>::from(bytes))));
                let Some((ext, bytes)) = entry else { continue };
                let size = [a.hypot(b).max(1.0), c.hypot(d).max(1.0)];
                let rotation = map.angle(b.atan2(a).to_degrees());
                page_images.push(Image { ext, bytes: Arc::clone(bytes), rect, size, rotation });
            }
            Element::Path(p) if (p.stroke || p.fill) && !p.clip && rules.len() < MAX_RULES => {
                let rect = map.rect(p.bbox);
                if !overlaps_page(rect, width, height) {
                    continue;
                }
                let rw = rect[2] - rect[0];
                let rh = rect[3] - rect[1];
                if (rw <= 3.0 && rh > 3.0) || (rh <= 3.0 && rw > 3.0) {
                    rules.push(rect);
                }
            }
            _ => {}
        }
    }

    Ok(Page { width, height, blocks, images: page_images, background: None, rules })
}

/// Reads the PDF catalog's `/Lang` string, if present and non-empty.
fn catalog_lang<S: Source>(pdf: &PdfFile<S>) -> Option<String> {
    let root = pdf.resolve(pdf.trailer.get(b"Root")?).ok()?;
    let lang = root.as_dict()?.get(b"Lang")?;
    let text = pdf.resolve(lang).ok()?.text()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Whether `text` is a right-to-left paragraph: contains RTL script letters and
/// either starts with a strong RTL letter or has more RTL than LTR letters.
pub fn is_rtl_paragraph(text: &str) -> bool {
    let mut first_strong: Option<bool> = None;
    let mut rtl = 0usize;
    let mut ltr = 0usize;
    for c in text.chars() {
        if is_rtl(c) {
            first_strong.get_or_insert(true);
            rtl += 1;
        } else if c.is_alphabetic() {
            first_strong.get_or_insert(false);
            ltr += 1;
        }
    }
    rtl > 0 && (first_strong == Some(true) || rtl > ltr)
}

/// Whether the pages as a whole are predominantly Arabic (used as a fallback
/// language tag when the PDF has no `/Lang`).
fn looks_arabic(pages: &[Page]) -> bool {
    let mut arabic = 0usize;
    let mut other = 0usize;
    for b in pages.iter().flat_map(|p| &p.blocks) {
        for c in b.text.chars() {
            if matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
            {
                arabic += 1;
            } else if c.is_alphabetic() {
                other += 1;
            }
        }
    }
    arabic > 0 && arabic >= other
}

/// Builds `pdfcraft_export::Page` values from a snapshotted document. Returns
/// `(pages, meta, complete)` where `complete` is `false` if cancelled via `stop`.
pub fn build_pages_from_source(
    src: &ExportSource<'_>,
    page_indices: &[u32],
    stop: Option<&AtomicBool>,
    mut on_page: impl FnMut(u32),
) -> Result<(Vec<Page>, ExportMeta, bool), Error> {
    let base = Arc::new(FileSource::open(src.path)?);
    let pdf = PdfFile::open_with_password(Layered::new(base, Arc::clone(&src.tail)), src.password.as_bytes())
        .map_err(edits_edit::EditError::from)?;
    let total_pages = pdf.pages().map_err(edits_edit::EditError::from)?.len() as u32;
    let indices: Vec<u32> = if page_indices.is_empty() {
        (0..total_pages).collect()
    } else {
        page_indices.iter().copied().filter(|&p| p < total_pages).collect()
    };

    let title = if !src.title.trim().is_empty() {
        src.title.trim().to_string()
    } else {
        src.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Document".into())
    };
    let mut language = catalog_lang(&pdf);

    let mut pages = Vec::with_capacity(indices.len());
    let mut image_cache: ImageCache = HashMap::new();
    for (k, &p) in indices.iter().enumerate() {
        if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
            return Ok((pages, ExportMeta { title, language }, false));
        }
        let page = match catch_unwind(AssertUnwindSafe(|| extract_page(&pdf, p, &mut image_cache))) {
            Ok(Ok(pg)) => pg,
            Ok(Err(_)) | Err(_) => Page { width: 595.0, height: 842.0, ..Page::default() },
        };
        pages.push(page);
        on_page(k as u32 + 1);
    }

    if language.is_none() && looks_arabic(&pages) {
        language = Some("ar".into());
    }

    Ok((pages, ExportMeta { title, language }, true))
}

/// Builds `pdfcraft_export::Page` values from `session` (base file plus unsaved
/// edits, decrypted with the session's password). Returns `(pages, meta, complete)`
/// where `complete` is `false` if cancelled via `stop`.
pub fn build_pages(
    session: &Session,
    page_indices: &[u32],
    stop: Option<&AtomicBool>,
    on_page: impl FnMut(u32),
) -> Result<(Vec<Page>, ExportMeta, bool), Error> {
    let props = session.properties().props;
    let src = ExportSource {
        path: session.path(),
        tail: session.tail().unwrap_or_default(),
        password: session.password(),
        title: &props.title,
    };
    build_pages_from_source(&src, page_indices, stop, on_page)
}

/// Sets `bidi = Some(true)` on every right-to-left paragraph in `blocks`
/// (recursing into table cells).
fn mark_blocks_rtl(blocks: &mut [Arc<wordcraft_doc::Block>]) -> bool {
    let mut changed = false;
    for block in blocks {
        match Arc::make_mut(block) {
            wordcraft_doc::Block::Para(p) => {
                if p.props.bidi != Some(true) && is_rtl_paragraph(&p.plain_text()) {
                    p.props.bidi = Some(true);
                    changed = true;
                }
            }
            wordcraft_doc::Block::Table(t) => {
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        if mark_blocks_rtl(&mut cell.blocks) {
                            changed = true;
                        }
                    }
                }
            }
        }
    }
    changed
}

/// Post-processes a `.docx` produced by `pdfcraft-export` through `wordcraft-docx`
/// so Arabic/Hebrew paragraphs carry `w:bidi` (`ParaProps.bidi = Some(true)`),
/// opening right-to-left in edits' own Word view (M15) and Microsoft Word.
fn fix_docx_rtl(bytes: Vec<u8>) -> Result<Vec<u8>, Error> {
    let mut doc = wordcraft_docx::read(&bytes)
        .map_err(|e| Error::Export(format!("could not read exported Word document: {e}")))?;
    let mut changed = mark_blocks_rtl(&mut doc.body);
    for part in doc.parts.values_mut() {
        if mark_blocks_rtl(&mut part.blocks) {
            changed = true;
        }
    }
    if !changed {
        return Ok(bytes);
    }
    wordcraft_docx::write(&doc).map_err(|e| Error::Export(format!("could not write exported Word document: {e}")))
}

/// Exports extracted `pages` into `format`. Panics inside `pdfcraft-export` or
/// `wordcraft-docx` are caught and returned as `Error::Panicked`.
pub fn export_pages(pages: &[Page], meta: &ExportMeta, format: ExportFormat) -> Result<Vec<u8>, Error> {
    match catch_unwind(AssertUnwindSafe(|| match format {
        ExportFormat::Docx => {
            let bytes = pdfcraft_export::docx_with_language(pages, &meta.title, meta.language.as_deref());
            fix_docx_rtl(bytes)
        }
        ExportFormat::Html => {
            let mut html = pdfcraft_export::html_with_language(pages, &meta.title, meta.language.as_deref());
            // Ensure Arabic/mixed paragraphs flow naturally in browsers when craft-html
            // does not set a document direction.
            if !html.contains("dir=") {
                if looks_arabic(pages) {
                    html = html.replacen("<html", "<html dir=\"rtl\"", 1);
                } else if pages.iter().flat_map(|p| &p.blocks).any(|b| is_rtl_paragraph(&b.text)) {
                    html = html.replacen("<body", "<body dir=\"auto\"", 1);
                }
            }
            Ok(html.into_bytes())
        }
        ExportFormat::Rtf => Ok(pdfcraft_export::rtf_with_title(pages, &meta.title).into_bytes()),
        ExportFormat::Markdown => Ok(pdfcraft_export::markdown(pages).into_bytes()),
    })) {
        Ok(res) => res,
        Err(_) => Err(Error::Panicked),
    }
}

/// Exports a snapshotted document to `format`. Returns `Ok(None)` if cancelled via `stop`.
pub fn export_source(
    src: &ExportSource<'_>,
    page_indices: &[u32],
    format: ExportFormat,
    stop: Option<&AtomicBool>,
    on_page: impl FnMut(u32),
) -> Result<Option<Vec<u8>>, Error> {
    let (pages, meta, complete) = build_pages_from_source(src, page_indices, stop, on_page)?;
    if !complete {
        return Ok(None);
    }
    Ok(Some(export_pages(&pages, &meta, format)?))
}

/// Exports `session` to `format`. Returns `Ok(None)` if cancelled via `stop`.
pub fn export_session(
    session: &Session,
    page_indices: &[u32],
    format: ExportFormat,
    stop: Option<&AtomicBool>,
    on_page: impl FnMut(u32),
) -> Result<Option<Vec<u8>>, Error> {
    let props = session.properties().props;
    let src = ExportSource {
        path: session.path(),
        tail: session.tail().unwrap_or_default(),
        password: session.password(),
        title: &props.title,
    };
    export_source(&src, page_indices, format, stop, on_page)
}

#[cfg(test)]
mod tests {
    use super::*;
    use edits_edit::blank_pdf;

    #[test]
    fn rtl_detection_handles_arabic_english_and_mixed() {
        assert!(is_rtl_paragraph("مرحبا بالعالم"));
        assert!(is_rtl_paragraph("1. تقرير سنوي عن المبيعات"));
        assert!(is_rtl_paragraph("PDF هو معيار عالمي للمستندات"));
        assert!(!is_rtl_paragraph("Hello world"));
        assert!(!is_rtl_paragraph("Report about مرحبا in English text"));
        assert!(!is_rtl_paragraph("12345"));
    }

    #[test]
    fn exports_all_four_formats_and_marks_arabic_rtl_in_docx() {
        let pages = vec![Page {
            width: 595.0,
            height: 842.0,
            blocks: vec![
                Block {
                    text: "Quarterly Report".into(),
                    rect: [72.0, 760.0, 260.0, 782.0],
                    size: 20.0,
                    bold: true,
                    italic: false,
                    color: [0.0; 3],
                    rotation: 0.0,
                    space_around: [false; 2],
                },
                Block {
                    text: "This is an English paragraph.".into(),
                    rect: [72.0, 720.0, 320.0, 734.0],
                    size: 12.0,
                    bold: false,
                    italic: false,
                    color: [0.0; 3],
                    rotation: 0.0,
                    space_around: [false; 2],
                },
                Block {
                    text: "هذا نص عربي يجب أن يكون من اليمين إلى اليسار.".into(),
                    rect: [180.0, 680.0, 523.0, 694.0],
                    size: 12.0,
                    bold: false,
                    italic: false,
                    color: [0.0; 3],
                    rotation: 0.0,
                    space_around: [false; 2],
                },
            ],
            images: Vec::new(),
            background: None,
            rules: Vec::new(),
        }];
        let meta = ExportMeta { title: "Report".into(), language: None };

        // Word (.docx): opens in wordcraft-docx, Arabic paragraph has bidi=Some(true), English does not.
        let docx = export_pages(&pages, &meta, ExportFormat::Docx).unwrap();
        let doc = wordcraft_docx::read(&docx).unwrap();
        let mut found_en = false;
        let mut found_ar = false;
        for b in &doc.body {
            if let wordcraft_doc::Block::Para(p) = b.as_ref() {
                let text = p.plain_text();
                if text.contains("English paragraph") {
                    found_en = true;
                    assert_ne!(p.props.bidi, Some(true), "English should stay LTR");
                }
                if text.contains("نص عربي") {
                    found_ar = true;
                    assert_eq!(p.props.bidi, Some(true), "Arabic must be RTL");
                }
            }
        }
        assert!(found_en && found_ar);

        // HTML, RTF and Markdown keep logical text.
        let html = String::from_utf8(export_pages(&pages, &meta, ExportFormat::Html).unwrap()).unwrap();
        assert!(html.contains("Quarterly Report") && html.contains("نص عربي"), "{html}");

        let rtf = String::from_utf8(export_pages(&pages, &meta, ExportFormat::Rtf).unwrap()).unwrap();
        assert!(rtf.starts_with("{\\rtf"), "{rtf}");
        assert!(rtf.contains("Quarterly Report"), "{rtf}");

        let md = String::from_utf8(export_pages(&pages, &meta, ExportFormat::Markdown).unwrap()).unwrap();
        assert!(md.contains("Quarterly Report") && md.contains("نص عربي"), "{md}");
    }

    #[test]
    fn session_export_includes_unsaved_image_and_text_item() {
        let dir = std::env::temp_dir().join(format!("edits-craft-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.pdf");
        std::fs::write(&path, blank_pdf(595.0, 842.0, 1, None)).unwrap();
        let mut s = Session::open(&path).unwrap();

        // Add a small valid PNG picture via an ImageOn page and verify it is extracted.
        let mut png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png, 4, 4);
            enc.set_color(png::ColorType::Rgb);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[200, 40, 20].repeat(16)).unwrap();
        }
        let img = edits_edit::image::PdfImage::from_bytes(&png).unwrap();
        s.insert_images_on(0, vec![img], Some((595.0, 842.0))).unwrap();

        let (pages, meta, complete) = build_pages(&s, &[0], None, |_| {}).unwrap();
        assert!(complete);
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].images.len(), 1, "picture extracted from content model");
        assert_eq!(pages[0].images[0].ext, "png");
        assert!(pages[0].images[0].bytes.starts_with(b"\x89PNG"));

        let docx = export_pages(&pages, &meta, ExportFormat::Docx).unwrap();
        let doc = wordcraft_docx::read(&docx).unwrap();
        assert!(!doc.media.is_empty(), "picture embedded in .docx");

        let html = String::from_utf8(export_pages(&pages, &meta, ExportFormat::Html).unwrap()).unwrap();
        assert!(html.contains("data:image/png;base64,"), "picture embedded in .html");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
