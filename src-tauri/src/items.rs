//! Page items (PRD 5.6): text boxes, pictures, shapes, lines and tables
//! placed on pages as page content. The front end edits a page's whole list
//! and sends it back; geometry crosses as page fractions (left, top, right,
//! bottom, /Rotate applied), as for annotations.

use edits_core::{DocId, Engine};
use edits_edit::{Fit, Item, ItemKind};
use serde::{Deserialize, Serialize};

use crate::edit::{Changed, LayoutView, changed, layout_view, with_session};

/// An item as the front end sees it: its box in page fractions.
#[derive(Serialize, Deserialize, Clone)]
pub struct ItemView {
    /// 0 for a new item.
    #[serde(default)]
    pub id: u32,
    pub rect: [f32; 4],
    #[serde(default)]
    pub group: Option<u32>,
    pub kind: ItemKind,
    /// For pictures: the picture's size in pixels.
    #[serde(default)]
    pub pixels: Option<[u32; 2]>,
    /// Text boxes and tables whose text does not fit: "shrink" makes the
    /// text smaller to fit the box; "grow" or none: the box grows (agents,
    /// M14). Never kept.
    #[serde(default, skip_serializing)]
    pub fit: Option<Fit>,
    /// Report what this item drew, whatever `items_set`'s `report` says.
    #[serde(default, skip_serializing)]
    pub report: bool,
    /// What the item drew, when `items_set` is asked to report (agents, M14).
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub layout: Option<LayoutView>,
}

/// Quarter turns clockwise of the page as shown, from where its shown x axis
/// points in user space.
fn turn_of(engine: &Engine, doc: DocId, page: u32) -> Result<u8, String> {
    let p = engine.to_user_space(doc, page, vec![[0.0, 0.0], [1.0, 0.0]]).map_err(|e| e.to_string())?;
    let (dx, dy) = (p[1][0] - p[0][0], p[1][1] - p[0][1]);
    Ok(if dx.abs() >= dy.abs() {
        if dx >= 0.0 { 0 } else { 2 }
    } else if dy >= 0.0 {
        1
    } else {
        3
    })
}

fn to_view(engine: &Engine, doc: DocId, page: u32, it: &Item, pixels: Option<[u32; 2]>) -> Result<ItemView, String> {
    let r = it.rect;
    let f = engine.to_fractions(doc, page, vec![[r[0], r[1]], [r[2], r[3]]]).map_err(|e| e.to_string())?;
    let rect = [f[0][0].min(f[1][0]), f[0][1].min(f[1][1]), f[0][0].max(f[1][0]), f[0][1].max(f[1][1])];
    Ok(ItemView {
        id: it.id,
        rect,
        group: it.group,
        kind: it.kind.clone(),
        pixels,
        fit: None,
        report: false,
        layout: None,
    })
}

fn views(
    engine: &Engine,
    doc: DocId,
    page: u32,
    s: &edits_edit::Session,
    items: &[Item],
) -> Result<Vec<ItemView>, String> {
    items
        .iter()
        .map(|it| {
            let px = match it.kind {
                ItemKind::Image { image } => s.picture_size(image).map(|(w, h)| [w, h]),
                _ => None,
            };
            to_view(engine, doc, page, it, px)
        })
        .collect()
}

/// The items on `page`.
#[tauri::command]
pub async fn items_page(app: tauri::AppHandle, doc: DocId, page: u32) -> Result<Vec<ItemView>, String> {
    with_session(app, doc, move |engine, s| {
        let items = s.items(page);
        views(engine, doc, page, s, &items)
    })
    .await
}

#[derive(Serialize)]
pub struct ItemsChanged {
    #[serde(flatten)]
    pub changed: Changed,
    /// The page's items as they are now (new ones with their ids, boxes fitted).
    pub items: Vec<ItemView>,
}

/// Replaces the items on `page` with `items` (one undo step). With
/// `report`, each item says what it drew (`ItemView::layout`); an item
/// with its own `report`, that one.
#[tauri::command]
pub async fn items_set(
    app: tauri::AppHandle,
    doc: DocId,
    page: u32,
    items: Vec<ItemView>,
    report: Option<bool>,
) -> Result<ItemsChanged, String> {
    with_session(app, doc, move |engine, s| {
        let old = s.items(page);
        let turn = turn_of(engine, doc, page)?;
        let mut list = Vec::with_capacity(items.len());
        // Each item's box as asked (shown width and height), its fit, and
        // the text size a shrink gave it.
        let mut asked = Vec::with_capacity(items.len());
        for v in items {
            let p = engine
                .to_user_space(doc, page, vec![[v.rect[0], v.rect[1]], [v.rect[2], v.rect[3]]])
                .map_err(|e| e.to_string())?;
            // An item keeps the turn it was placed with.
            let kept = old.iter().find(|o| o.id == v.id && v.id != 0).map(|o| o.turn);
            let mut it = Item {
                id: v.id,
                rect: [p[0][0].min(p[1][0]), p[0][1].min(p[1][1]), p[0][0].max(p[1][0]), p[0][1].max(p[1][1])],
                turn: kept.unwrap_or(turn),
                group: v.group,
                kind: v.kind,
            };
            let size = if v.fit == Some(Fit::Shrink) { it.shrink_to_fit() } else { None };
            asked.push((it.shown_size(), v.fit, size, v.report || report == Some(true)));
            list.push(it);
        }
        let set = s.set_items(page, list).map_err(|e| e.to_string())?;
        let mut items = views(engine, doc, page, s, &set)?;
        for ((view, it), (asked, fit, size, wanted)) in items.iter_mut().zip(&set).zip(asked) {
            if wanted {
                let mut r = it.report(asked, fit);
                r.size = size;
                view.layout = Some(layout_view(engine, doc, page, r)?);
            }
        }
        let changed = changed(engine, doc, s, vec![page], None)?;
        Ok(ItemsChanged { changed, items })
    })
    .await
}

/// Gives item `id` on `page` a new box, `rect` in page fractions, keeping
/// its contents and every other item as it is, or with `delete` takes it
/// off the page (one undo step; agents, M14). `fit` as in `items_set`; the
/// item says what it drew.
#[tauri::command]
pub async fn item_set(
    app: tauri::AppHandle,
    doc: DocId,
    page: u32,
    id: u32,
    rect: Option<[f32; 4]>,
    fit: Option<Fit>,
    delete: Option<bool>,
) -> Result<ItemsChanged, String> {
    with_session(app, doc, move |engine, s| {
        let mut list = s.items(page);
        let at = list
            .iter()
            .position(|it| it.id == id)
            .ok_or_else(|| format!("there is no item {id} on page {}; see items", page + 1))?;
        if delete == Some(true) {
            list.remove(at);
            let set = s.set_items(page, list).map_err(|e| e.to_string())?;
            let items = views(engine, doc, page, s, &set)?;
            let changed = changed(engine, doc, s, vec![page], None)?;
            return Ok(ItemsChanged { changed, items });
        }
        let rect = rect.ok_or("give a new box or delete")?;
        let p =
            engine.to_user_space(doc, page, vec![[rect[0], rect[1]], [rect[2], rect[3]]]).map_err(|e| e.to_string())?;
        let it = &mut list[at];
        it.rect = [p[0][0].min(p[1][0]), p[0][1].min(p[1][1]), p[0][0].max(p[1][0]), p[0][1].max(p[1][1])];
        let size = if fit == Some(Fit::Shrink) { it.shrink_to_fit() } else { None };
        let asked = it.shown_size();
        let set = s.set_items(page, list).map_err(|e| e.to_string())?;
        let mut items = views(engine, doc, page, s, &set)?;
        if let Some((view, it)) = items.iter_mut().zip(&set).find(|(_, it)| it.id == id) {
            let mut r = it.report(asked, fit);
            r.size = size;
            view.layout = Some(layout_view(engine, doc, page, r)?);
        }
        let changed = changed(engine, doc, s, vec![page], None)?;
        Ok(ItemsChanged { changed, items })
    })
    .await
}

#[derive(Serialize)]
pub struct Picture {
    pub image: u32,
    pub pixels: [u32; 2],
}

/// Reads a JPEG or PNG file for a picture item; place it with `items_set`.
#[tauri::command]
pub async fn item_picture(app: tauri::AppHandle, doc: DocId, path: String) -> Result<Picture, String> {
    with_session(app, doc, move |_, s| {
        let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
        let img = edits_edit::image::PdfImage::from_bytes(&bytes).map_err(|e| format!("{path}: {e}"))?;
        let pixels = [img.width, img.height];
        Ok(Picture { image: s.add_picture(img), pixels })
    })
    .await
}

/// The installed fonts text can be set in: (family, has Arabic).
#[tauri::command]
pub async fn font_families() -> Vec<(String, bool)> {
    tauri::async_runtime::spawn_blocking(edits_edit::font_families).await.unwrap_or_default()
}

/// Writes a new document of `pages` empty pages, `size` points (width,
/// height), with `margins` (left, top, right, bottom, points) for guides.
#[tauri::command]
pub async fn new_document(target: String, size: [f32; 2], pages: u32, margins: [f32; 4]) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (w, h) = (size[0].clamp(72.0, 14_400.0), size[1].clamp(72.0, 14_400.0));
        let m = margins.map(|v| v.clamp(0.0, w.min(h) / 3.0));
        let bytes = edits_edit::blank_pdf(w, h, pages, Some(m));
        let tmp = edits_edit::temp_path_for(std::path::Path::new(&target));
        std::fs::write(&tmp, bytes).map_err(|e| format!("could not write {target}: {e}"))?;
        std::fs::rename(&tmp, &target).map_err(|e| format!("could not write {target}: {e}"))?;
        Ok(target)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The margins a document was made with (left, top, right, bottom, points), or null.
#[tauri::command]
pub async fn doc_margins(app: tauri::AppHandle, doc: DocId) -> Result<Option<[f32; 4]>, String> {
    with_session(app, doc, |_, s| Ok(s.margins())).await
}
