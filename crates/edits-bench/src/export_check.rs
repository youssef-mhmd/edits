//! Export to Word, HTML, RTF and Markdown (M21): round-trips every Arabic and
//! English Word PDF in `corpus/files/word` against its `.txt` source, verifies
//! `.docx` opens and lays out in edits' own Word view (M15) with Arabic
//! paragraphs marked right-to-left (`bidi`), and checks picture extraction.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use edits_craft::export::{ExportFormat, build_pages, export_pages, is_rtl_paragraph};
use edits_docx::DocxDoc;
use edits_docx::model::Block;
use edits_edit::Session;

use crate::Res;

/// Minimum share of source words (present in the PDF's own text) found in each exported format.
const MIN_WORDS: f64 = 0.95;

/// Words of `s` as compared: NFC, no tatweel, no edge punctuation, lowercase, >1 char.
fn words(s: &str) -> Vec<String> {
    use unicode_normalization::UnicodeNormalization;
    s.nfc()
        .filter(|c| *c != '\u{0640}')
        .collect::<String>()
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| w.chars().count() > 1)
        .collect()
}

fn recall(want: &[String], got: &str) -> f64 {
    if want.is_empty() {
        return 1.0;
    }
    let have: HashSet<String> = words(got).into_iter().collect();
    let found = want.iter().filter(|w| have.contains(*w)).count();
    found as f64 / want.len() as f64
}

/// Strips HTML tags and decodes common entities for word recall checking.
fn html_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut in_style = false;
    let bytes = html.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !in_tag && html[i..].starts_with("<style") {
            in_style = true;
        }
        if in_style {
            if let Some(end) = html[i..].find("</style>") {
                i += end + 8;
                in_style = false;
                out.push(' ');
                continue;
            }
            break;
        }
        let b = bytes[i];
        if b == b'<' {
            in_tag = true;
            out.push(' ');
            i += 1;
        } else if b == b'>' {
            in_tag = false;
            out.push(' ');
            i += 1;
        } else if !in_tag {
            let ch = html[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        } else {
            i += 1;
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
}

/// Counts `(rtl_total, rtl_marked_bidi)` across body paragraphs, tables and text boxes.
fn count_rtl_bidi(doc: &edits_docx::Document) -> (usize, usize) {
    fn walk(blocks: &[std::sync::Arc<Block>], total: &mut usize, bidi: &mut usize) {
        for b in blocks {
            match b.as_ref() {
                Block::Para(p) => {
                    if is_rtl_paragraph(&p.plain_text()) {
                        *total += 1;
                        if p.props.bidi == Some(true) {
                            *bidi += 1;
                        }
                    }
                }
                Block::Table(t) => {
                    for row in &t.rows {
                        for cell in &row.cells {
                            walk(&cell.blocks, total, bidi);
                        }
                    }
                }
            }
        }
    }
    let (mut total, mut bidi) = (0, 0);
    walk(&doc.body, &mut total, &mut bidi);
    for part in doc.parts.values() {
        walk(&part.blocks, &mut total, &mut bidi);
    }
    (total, bidi)
}

pub fn run(dir: &Path) -> Res<bool> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf")))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(format!("no PDF files found in {}", dir.display()).into());
    }

    let engine = edits_core::Engine::start()?;
    let mut all_ok = true;
    println!(
        "{:<32} {:>6} {:>7} {:>7} {:>7} {:>7} {:>7} {:>8} {:>6}",
        "file", "ms", "pdf/src", "docx", "html", "rtf", "md", "rtl", "m15"
    );

    for pdf_path in &files {
        let name = pdf_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let is_ar = name.starts_with("ar-");
        let src_words: Vec<String> = match std::fs::read_to_string(pdf_path.with_extension("txt")) {
            Ok(s) => words(&s),
            Err(_) => Vec::new(),
        };
        // Words that PDFium itself can read from the PDF (Word's PDF export drops
        // some Traditional Arabic ligature letters from /ToUnicode).
        let info = engine.open(pdf_path.clone(), None)?;
        let mut pdf_text = String::new();
        for p in 0..info.page_count {
            pdf_text.push_str(&engine.page_text(info.doc, p, 0)?.text);
            pdf_text.push('\n');
        }
        engine.close(info.doc);
        let pdf_have: HashSet<String> = words(&pdf_text).into_iter().collect();
        let want: Vec<String> = src_words.iter().filter(|w| pdf_have.contains(*w)).cloned().collect();
        let pdf_src_share = if src_words.is_empty() { 1.0 } else { want.len() as f64 / src_words.len() as f64 };

        let t0 = Instant::now();
        let session = Session::open(pdf_path)?;
        let (pages, meta, complete) = build_pages(&session, &[], None, |_| {})?;
        if !complete {
            println!("{name:<32} FAILED: cancelled");
            all_ok = false;
            continue;
        }
        let docx_bytes = export_pages(&pages, &meta, ExportFormat::Docx)?;
        let html_bytes = export_pages(&pages, &meta, ExportFormat::Html)?;
        let rtf_bytes = export_pages(&pages, &meta, ExportFormat::Rtf)?;
        let md_bytes = export_pages(&pages, &meta, ExportFormat::Markdown)?;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;

        // Open .docx in edits' own Word view (M15) and lay it out to PDF.
        let docx_doc = DocxDoc::from_bytes(&docx_bytes, None)?;
        let m15_pdf = docx_doc.to_pdf()?;
        let m15_ok = m15_pdf.starts_with(b"%PDF-");
        let docx_text: String = docx_doc.paragraphs().into_iter().map(|p| p.text).collect::<Vec<_>>().join("\n");
        let (rtl_total, rtl_bidi) = count_rtl_bidi(docx_doc.document());
        let rtl_ok = !is_ar || (rtl_total > 0 && rtl_total == rtl_bidi);

        let html_str = String::from_utf8(html_bytes)?;
        let html_dir_ok = !is_ar || html_str.contains("dir=\"rtl\"");
        let html_plain = html_text(&html_str);

        let rtf_doc = wordcraft_formats::rtf::import(&rtf_bytes)
            .map_err(|e| format!("{name}: exported RTF failed to import: {e}"))?;
        let rtf_text: String =
            DocxDoc::from_document(rtf_doc).paragraphs().into_iter().map(|p| p.text).collect::<Vec<_>>().join("\n");

        let md_str = String::from_utf8(md_bytes)?;

        let r_docx = recall(&want, &docx_text);
        let r_html = recall(&want, &html_plain);
        let r_rtf = recall(&want, &rtf_text);
        let r_md = recall(&want, &md_str);

        let pass = m15_ok
            && rtl_ok
            && html_dir_ok
            && pdf_src_share >= 0.85
            && r_docx >= MIN_WORDS
            && r_html >= MIN_WORDS
            && r_rtf >= MIN_WORDS
            && r_md >= MIN_WORDS;
        all_ok &= pass;

        let rtl_label = if is_ar { format!("{rtl_bidi}/{rtl_total}") } else { "-".into() };
        println!(
            "{name:<32} {:>6.0} {:>6.1}% {:>6.1}% {:>6.1}% {:>6.1}% {:>6.1}% {:>8} {:>6}",
            ms,
            pdf_src_share * 100.0,
            r_docx * 100.0,
            r_html * 100.0,
            r_rtf * 100.0,
            r_md * 100.0,
            rtl_label,
            if m15_ok { "ok" } else { "FAIL" }
        );
        if !pass {
            let show_missing = |label: &str, got: &str| {
                let have: HashSet<String> = words(got).into_iter().collect();
                let miss: Vec<&String> = want.iter().filter(|w| !have.contains(*w)).take(8).collect();
                if !miss.is_empty() {
                    println!("  {label} missing: {miss:?}");
                }
            };
            if r_docx < MIN_WORDS {
                show_missing("docx", &docx_text);
            }
            if r_html < MIN_WORDS {
                show_missing("html", &html_plain);
            }
            if r_rtf < MIN_WORDS {
                show_missing("rtf", &rtf_text);
            }
            if r_md < MIN_WORDS {
                show_missing("md", &md_str);
            }
            if !rtl_ok {
                println!("  rtl failed: {rtl_bidi}/{rtl_total} marked bidi");
            }
            if !html_dir_ok {
                println!("  html missing dir=\"rtl\"");
            }
        }
    }

    // Picture extraction check on a corpus image PDF if present beside `dir`.
    let img_pdf = dir.parent().unwrap_or(Path::new("corpus/files")).join("synthetic/images-10mb.pdf");
    if img_pdf.exists() {
        let session = Session::open(&img_pdf)?;
        let (pages, meta, _) = build_pages(&session, &[0], None, |_| {})?;
        let imgs = pages.first().map_or(0, |p| p.images.len());
        let docx_bytes = export_pages(&pages, &meta, ExportFormat::Docx)?;
        let docx_doc = DocxDoc::from_bytes(&docx_bytes, None)?;
        let media = docx_doc.document().media.len();
        let html_str = String::from_utf8(export_pages(&pages, &meta, ExportFormat::Html)?)?;
        let has_img = html_str.contains("data:image/");
        let pic_ok = imgs > 0 && media > 0 && has_img;
        all_ok &= pic_ok;
        println!(
            "pictures (images-10mb.pdf p1): extracted={imgs}, docx_media={media}, html_img={has_img} ({})",
            if pic_ok { "PASS" } else { "FAIL" }
        );
    }

    Ok(all_ok)
}
