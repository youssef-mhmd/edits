//! Editing what a page draws (M7): its images, form objects and paths,
//! moved, resized, replaced or deleted. Geometry crosses as page fractions
//! (left, top, right, bottom, /Rotate applied).

use edits_core::DocId;
use edits_edit::ObjChange;
use serde::{Deserialize, Serialize};

use crate::edit::{Changed, mutate_with_engine, with_session};
use crate::error::CmdError;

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
pub async fn objects_page(app: tauri::AppHandle, doc: DocId, page: u32) -> Result<Vec<ObjectView>, CmdError> {
    with_session(app, doc, move |engine, s| {
        let objs = s.page_objects(page)?;
        if objs.is_empty() {
            return Ok(Vec::new());
        }
        let map = engine.page_map(doc, page)?;
        Ok(objs
            .into_iter()
            .map(|o| ObjectView {
                id: o.id,
                kind: o.kind,
                rect: map.rect_to_frac(o.bbox),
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
) -> Result<Changed, CmdError> {
    mutate_with_engine(app, doc, move |engine, s| {
        let change = match change {
            ChangeView::Place { rect } => ObjChange::Place { rect: engine.page_map(doc, page)?.rect_to_user(rect) },
            ChangeView::Delete => ObjChange::Delete,
            ChangeView::Replace { picture } => ObjChange::Replace { picture },
        };
        Ok((s.set_page_object(page, &id, &change)?, None))
    })
    .await
}
