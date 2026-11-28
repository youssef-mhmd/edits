//! Editing text already on a page (M7): the page's paragraphs, and new text
//! for one of them. Geometry crosses as page fractions (left, top, right,
//! bottom, /Rotate applied), sizes in points.

use edits_core::DocId;
use edits_edit::StylePatch;
use serde::Serialize;

use crate::edit::{Changed, changed, with_session};

/// A paragraph as the front end sees it.
#[derive(Serialize)]
pub struct ParagraphView {
    pub id: String,
    pub text: String,
    pub rect: [f32; 4],
    /// Font size and distance between baselines, points.
    pub size: f32,
    pub spacing: f32,
    /// First-line indent and width, as fractions of the page width.
    pub indent: f32,
    pub align: String,
    pub color: [f32; 3],
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    /// Why it cannot be edited ("form", "invisible", "rtl", "turned",
    /// "unknown"); None when it can.
    pub refused: Option<String>,
    /// The font the file uses, and when it is not installed, what is used instead.
    pub pdf_font: String,
    pub substitute: Option<String>,
    /// The characters the file's own font can draw (text made only of these
    /// is set in it); None when it cannot be used.
    pub own_chars: Option<String>,
    /// Parts are in another font or size (a changed line takes the main style).
    pub mixed: bool,
    /// The paragraph reads right to left.
    pub rtl: bool,
    /// Recognised text on a scanned page (corrected with `scan_set`).
    pub scan: bool,
    pub edited: bool,
}

/// The paragraphs on `page`.
#[tauri::command]
pub async fn paragraphs_page(app: tauri::AppHandle, doc: DocId, page: u32) -> Result<Vec<ParagraphView>, String> {
    with_session(app, doc, move |engine, s| {
        let paras = s.paragraphs(page).map_err(|e| e.to_string())?;
        let mut out = Vec::with_capacity(paras.len());
        for p in paras {
            let b = p.bbox;
            let f = engine
                .to_fractions(
                    doc,
                    page,
                    vec![[b[0], b[1]], [b[2], b[3]], [p.style.x, b[1]], [p.style.x + p.style.indent, b[1]]],
                )
                .map_err(|e| e.to_string())?;
            let rect = [f[0][0].min(f[1][0]), f[0][1].min(f[1][1]), f[0][0].max(f[1][0]), f[0][1].max(f[1][1])];
            out.push(ParagraphView {
                id: p.id,
                text: p.text,
                rect,
                size: p.style.size,
                spacing: p.style.spacing,
                indent: (f[3][0] - f[2][0]).abs(),
                align: p.style.align,
                color: p.style.color,
                family: p.style.family,
                bold: p.style.bold,
                italic: p.style.italic,
                refused: p.refused,
                pdf_font: p.style.pdf_font,
                substitute: p.substitute,
                own_chars: p.own_chars,
                mixed: p.mixed,
                rtl: p.style.rtl,
                scan: p.scan,
                edited: p.edited,
            });
        }
        Ok(out)
    })
    .await
}

/// Corrects recognised line or paragraph `id` on a scanned `page`: the line
/// is rendered and measured (paper, ink, baseline, letter height), covered,
/// and written again with `text` (one undo step).
#[tauri::command]
pub async fn scan_set(
    app: tauri::AppHandle,
    doc: DocId,
    page: u32,
    id: String,
    text: String,
) -> Result<Changed, String> {
    with_session(app, doc, move |engine, s| {
        let p = s
            .paragraphs(page)
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or("that line is not on the page")?;
        let size = *engine.info(doc).map_err(|e| e.to_string())?.pages.get(page as usize).ok_or("no such page")?;
        let l = edits_core::sample::look(engine, doc, page, size, p.bbox).map_err(|e| e.to_string())?;
        let look =
            edits_edit::ScanLook { paper: l.paper, ink: l.ink, ink_box: l.ink_box, baseline: l.baseline, tall: l.tall };
        s.set_scan_text(page, &id, &text, &look).map_err(|e| e.to_string())?;
        changed(engine, doc, s, vec![page], None)
    })
    .await
}

/// Gives paragraph `id` on `page` new text, a new look, or both (one undo step).
#[tauri::command]
pub async fn paragraph_set(
    app: tauri::AppHandle,
    doc: DocId,
    page: u32,
    id: String,
    text: Option<String>,
    style: Option<StylePatch>,
) -> Result<Changed, String> {
    with_session(app, doc, move |engine, s| {
        s.set_paragraph(page, &id, text.as_deref(), style.as_ref()).map_err(|e| e.to_string())?;
        changed(engine, doc, s, vec![page], None)
    })
    .await
}
