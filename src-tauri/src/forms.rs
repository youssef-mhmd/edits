//! Filling forms (PRD 5.4): the fields of a document for the front end,
//! with widget boxes in page fractions, and setting their values.

use edits_core::DocId;
use edits_edit::forms::{Field, FieldValue};
use serde::Serialize;

use crate::edit::{Changed, mutate, with_session};
use crate::error::CmdError;

/// A widget of a field: its page and box (left, top, right, bottom in page
/// fractions), and for check boxes and radio buttons its "on" state.
#[derive(Serialize)]
pub struct WidgetOut {
    pub page: u32,
    pub rect: [f32; 4],
    pub on: Option<String>,
}

#[derive(Serialize)]
pub struct FieldOut {
    /// Object number and generation: the field's id.
    pub id: (u32, u16),
    #[serde(flatten)]
    pub field: Field,
    pub boxes: Vec<WidgetOut>,
    /// What the field shows when its format changes the value (M24).
    pub shown: Option<String>,
    /// It has a keystroke check to run while typing (M24).
    pub keystroke: bool,
}

/// The document's form fields, in tab order (page by page, as the file lists them).
#[tauri::command]
pub async fn form_fields(app: tauri::AppHandle, doc: DocId) -> Result<Vec<FieldOut>, CmdError> {
    let a = app.clone();
    with_session(app, doc, move |engine, s| {
        let mut out = Vec::new();
        let mut from_scripts = crate::scripts::shown_texts(&a, doc, s);
        for f in s.fields()? {
            let mut boxes = Vec::new();
            for w in &f.views {
                let rect = engine.page_map(doc, w.page)?.rect_to_frac(w.rect);
                boxes.push(WidgetOut { page: w.page, rect, on: w.on.clone() });
            }
            let shown = f.shown.or_else(|| from_scripts.remove(&f.id));
            let mut field = f.field;
            let keystroke = field.scripts.keystroke.is_some() || field.scripts.format.is_some();
            // The scripts stay here; the front end needs to know only that they are there.
            field.scripts = Default::default();
            field.action = None;
            out.push(FieldOut { id: f.id, field, boxes, shown, keystroke });
        }
        // Tab order: by page, then as the file lists them.
        out.sort_by_key(|f| f.boxes.first().map_or(u32::MAX, |b| b.page));
        Ok(out)
    })
    .await
}

#[tauri::command]
pub async fn field_set(
    app: tauri::AppHandle,
    doc: DocId,
    id: (u32, u16),
    value: FieldValue,
) -> Result<Changed, CmdError> {
    mutate(app, doc, move |s| Ok(s.set_field(id, value)?)).await
}
