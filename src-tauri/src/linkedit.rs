//! Editing links and bookmarks (M7): links added, moved, resized, given
//! another target or deleted; bookmarks added, renamed, moved, deleted. Boxes
//! cross as page fractions (/Rotate applied); page targets as page indexes.

use edits_core::DocId;
use edits_edit::{LinkChange, Target};
use serde::{Deserialize, Serialize};

use crate::edit::{Changed, changed, with_session};

#[derive(Serialize)]
pub struct LinkView {
    pub id: String,
    pub rect: [f32; 4],
    pub target: Target,
    pub edited: bool,
}

#[derive(Deserialize)]
pub struct LinkChangeView {
    #[serde(default)]
    pub rect: Option<[f32; 4]>,
    #[serde(default)]
    pub target: Option<Target>,
    #[serde(default)]
    pub delete: bool,
}

#[derive(Serialize)]
pub struct LinkChanged {
    #[serde(flatten)]
    pub changed: Changed,
    /// The link's id (a new link's too).
    pub id: String,
}

/// The links on `page`.
#[tauri::command]
pub async fn links_page(app: tauri::AppHandle, doc: DocId, page: u32) -> Result<Vec<LinkView>, String> {
    with_session(app, doc, move |engine, s| {
        let links = s.page_links(page).map_err(|e| e.to_string())?;
        if links.is_empty() {
            return Ok(Vec::new());
        }
        let points: Vec<[f32; 2]> =
            links.iter().flat_map(|l| [[l.rect[0], l.rect[1]], [l.rect[2], l.rect[3]]]).collect();
        let f = engine.to_fractions(doc, page, points).map_err(|e| e.to_string())?;
        Ok(links
            .into_iter()
            .zip(f.chunks(2))
            .map(|(l, p)| LinkView {
                id: l.id,
                rect: [p[0][0].min(p[1][0]), p[0][1].min(p[1][1]), p[0][0].max(p[1][0]), p[0][1].max(p[1][1])],
                target: l.target,
                edited: l.edited,
            })
            .collect())
    })
    .await
}

/// Changes link `id` on `page`, or adds a link when `id` is None (one undo step).
#[tauri::command]
pub async fn link_set(
    app: tauri::AppHandle,
    doc: DocId,
    page: u32,
    id: Option<String>,
    change: LinkChangeView,
) -> Result<LinkChanged, String> {
    with_session(app, doc, move |engine, s| {
        let rect = match change.rect {
            Some(r) => {
                let u = engine.to_user_space(doc, page, vec![[r[0], r[1]], [r[2], r[3]]]).map_err(|e| e.to_string())?;
                Some([u[0][0].min(u[1][0]), u[0][1].min(u[1][1]), u[0][0].max(u[1][0]), u[0][1].max(u[1][1])])
            }
            None => None,
        };
        let id = s
            .set_link(page, id.as_deref(), LinkChange { rect, target: change.target, delete: change.delete })
            .map_err(|e| e.to_string())?;
        Ok(LinkChanged { changed: changed(engine, doc, s, vec![page], None)?, id })
    })
    .await
}

/// Changes the bookmarks (one undo step); the front end reads the outline again.
#[tauri::command]
pub async fn bookmark_edit(app: tauri::AppHandle, doc: DocId, op: edits_edit::BookmarkOp) -> Result<Changed, String> {
    with_session(app, doc, move |engine, s| {
        s.edit_bookmarks(op).map_err(|e| e.to_string())?;
        changed(engine, doc, s, Vec::new(), None)
    })
    .await
}
