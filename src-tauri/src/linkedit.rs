//! Editing links and bookmarks (M7): links added, moved, resized, given
//! another target or deleted; bookmarks added, renamed, moved, deleted. Boxes
//! cross as page fractions (/Rotate applied); page targets as page indexes.

use edits_core::DocId;
use edits_edit::{LinkChange, Target};
use serde::{Deserialize, Serialize};

use crate::edit::{Changed, mutate, show_effect, with_session};
use crate::error::CmdError;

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

/// A link change with the link's id (a new link's too).
pub type LinkChanged = crate::edit::WithId<String>;

/// The links on `page`.
#[tauri::command]
pub async fn links_page(app: tauri::AppHandle, doc: DocId, page: u32) -> Result<Vec<LinkView>, CmdError> {
    with_session(app, doc, move |engine, s| {
        let links = s.page_links(page)?;
        if links.is_empty() {
            return Ok(Vec::new());
        }
        let map = engine.page_map(doc, page)?;
        Ok(links
            .into_iter()
            .map(|l| LinkView { id: l.id, rect: map.rect_to_frac(l.rect), target: l.target, edited: l.edited })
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
) -> Result<LinkChanged, CmdError> {
    with_session(app, doc, move |engine, s| {
        let rect = match change.rect {
            Some(r) => Some(engine.page_map(doc, page)?.rect_to_user(r)),
            None => None,
        };
        let (id, eff) =
            s.set_link(page, id.as_deref(), LinkChange { rect, target: change.target, delete: change.delete })?;
        Ok(LinkChanged { changed: show_effect(engine, doc, s, eff)?, id })
    })
    .await
}

/// Changes the bookmarks (one undo step); the front end reads the outline again.
#[tauri::command]
pub async fn bookmark_edit(app: tauri::AppHandle, doc: DocId, op: edits_edit::BookmarkOp) -> Result<Changed, CmdError> {
    mutate(app, doc, move |s| Ok(s.edit_bookmarks(op)?)).await
}
