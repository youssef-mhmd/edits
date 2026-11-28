//! Editing what a page draws (M7): its images, form objects and paths,
//! moved, resized, replaced or deleted. Geometry crosses as page fractions
//! (left, top, right, bottom, /Rotate applied).

use edits_core::DocId;
use edits_edit::ObjChange;
use serde::{Deserialize, Serialize};

use crate::edit::{Changed, changed, with_session};

/// An object as the front end sees it.
#[derive(Serialize)]
pub struct ObjectView {
    pub id: String,
    /// "image", "form" or "path".
    pub kind: &'static str,
    pub rect: [f32; 4],
    /// Why it cannot be changed ("clip"); None when it can.
    pub refused: Option<String>,
    pub edited: bool,
}

/// A change, with a new box in page fractions.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ChangeView {
    Place { rect: [f32; 4] },
    Delete,
    Replace { picture: u32 },
}

/// The objects on `page`.
#[tauri::command]
pub async fn objects_page(app: tauri::AppHandle, doc: DocId, page: u32) -> Result<Vec<ObjectView>, String> {
    with_session(app, doc, move |engine, s| {
        let objs = s.page_objects(page).map_err(|e| e.to_string())?;
        if objs.is_empty() {
            return Ok(Vec::new());
        }
        let points: Vec<[f32; 2]> =
            objs.iter().flat_map(|o| [[o.bbox[0], o.bbox[1]], [o.bbox[2], o.bbox[3]]]).collect();
        let f = engine.to_fractions(doc, page, points).map_err(|e| e.to_string())?;
        Ok(objs
            .into_iter()
            .zip(f.chunks(2))
            .map(|(o, p)| ObjectView {
                id: o.id,
                kind: o.kind,
                rect: [p[0][0].min(p[1][0]), p[0][1].min(p[1][1]), p[0][0].max(p[1][0]), p[0][1].max(p[1][1])],
                refused: o.refused,
                edited: o.edited,
            })
            .collect())
    })
    .await
}

/// Moves, resizes, replaces or deletes object `id` on `page` (one undo step).
#[tauri::command]
pub async fn object_set(
    app: tauri::AppHandle,
    doc: DocId,
    page: u32,
    id: String,
    change: ChangeView,
) -> Result<Changed, String> {
    with_session(app, doc, move |engine, s| {
        let change = match change {
            ChangeView::Place { rect } => {
                let u = engine
                    .to_user_space(doc, page, vec![[rect[0], rect[1]], [rect[2], rect[3]]])
                    .map_err(|e| e.to_string())?;
                ObjChange::Place {
                    rect: [u[0][0].min(u[1][0]), u[0][1].min(u[1][1]), u[0][0].max(u[1][0]), u[0][1].max(u[1][1])],
                }
            }
            ChangeView::Delete => ObjChange::Delete,
            ChangeView::Replace { picture } => ObjChange::Replace { picture },
        };
        s.set_page_object(page, &id, &change).map_err(|e| e.to_string())?;
        changed(engine, doc, s, vec![page], None)
    })
    .await
}
