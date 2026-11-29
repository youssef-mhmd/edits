//! The document writer (M9): one `edits_writer::Doc` per writer tab.
//!
//! The front end keeps the document (the editor's content and the page
//! setup) and sends it with every change; the session keeps the pictures
//! and the last layout. Pages are drawn for the preview on request
//! (`writer_page`, through a WebView2 shared buffer like page tiles).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use base64::Engine as _;
use edits_writer::model::{Node, Picture, Setup};
use edits_writer::{Doc, File};
use serde::Serialize;

pub type WriterId = u32;

struct Session {
    doc: Doc,
    images: BTreeMap<String, Picture>,
}

#[derive(Default)]
pub struct WriterState {
    next: AtomicU32,
    docs: Mutex<HashMap<WriterId, Arc<Mutex<Session>>>>,
}

impl WriterState {
    fn get(&self, id: WriterId) -> Result<Arc<Mutex<Session>>, String> {
        self.docs.lock().unwrap_or_else(|e| e.into_inner()).get(&id).cloned().ok_or_else(|| "document closed".into())
    }
}

fn installed() -> Arc<Vec<edits_text::system::FontFace>> {
    static F: OnceLock<Arc<Vec<edits_text::system::FontFace>>> = OnceLock::new();
    F.get_or_init(|| Arc::new(edits_edit::system_fonts().to_vec())).clone()
}

/// A picture as the editor shows it.
#[derive(Serialize)]
pub struct PictureView {
    key: String,
    name: String,
    /// A data URL of the file.
    url: String,
    w: u32,
    h: u32,
}

fn picture_view(key: &str, p: &Picture) -> Option<PictureView> {
    let (w, h) = edits_writer::picture_size(&p.data)?;
    let mime = match p.data.get(..4) {
        Some([0x89, b'P', ..]) => "image/png",
        Some([0xff, 0xd8, ..]) => "image/jpeg",
        Some([b'G', b'I', ..]) => "image/gif",
        _ => "image/webp",
    };
    let url = format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(&p.data));
    Some(PictureView { key: key.into(), name: p.name.clone(), url, w, h })
}

/// A document as the editor starts from.
#[derive(Serialize)]
pub struct Opened {
    id: WriterId,
    setup: Setup,
    content: serde_json::Value,
    pictures: Vec<PictureView>,
}

fn start(state: &WriterState, file: File) -> Opened {
    let id = state.next.fetch_add(1, Ordering::Relaxed) + 1;
    let pictures = file.images.iter().filter_map(|(k, p)| picture_view(k, p)).collect();
    let mut doc = Doc::new(installed());
    for (k, p) in &file.images {
        doc.set_picture(k, p.data.clone());
    }
    let content = serde_json::to_value(&file.content).unwrap_or(serde_json::Value::Null);
    let session = Session { doc, images: file.images };
    state.docs.lock().unwrap_or_else(|e| e.into_inner()).insert(id, Arc::new(Mutex::new(session)));
    Opened { id, setup: file.setup, content, pictures }
}

/// Runs `f` on the session off the interface's thread.
async fn with<T: Send + 'static>(
    state: &WriterState,
    id: WriterId,
    f: impl FnOnce(&mut Session) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let s = state.get(id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut s = s.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut s)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A new, empty document with the default setup.
#[tauri::command]
pub fn writer_new(state: tauri::State<'_, WriterState>) -> Opened {
    start(&state, File::default())
}

/// Opens a saved document (`.edoc`).
#[tauri::command]
pub async fn writer_open(state: tauri::State<'_, WriterState>, path: String) -> Result<Opened, String> {
    let file = tauri::async_runtime::spawn_blocking(move || {
        let data = std::fs::read(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
        File::from_json(&data)
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(start(&state, file))
}

#[tauri::command]
pub fn writer_close(state: tauri::State<'_, WriterState>, id: WriterId) {
    state.docs.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
}

fn content_of(content: serde_json::Value) -> Result<Node, String> {
    let n: Node = serde_json::from_value(content).map_err(|e| format!("bad document: {e}"))?;
    if !matches!(n, Node::Doc { .. }) {
        return Err("bad document: no content".into());
    }
    Ok(n)
}

#[derive(Serialize)]
pub struct LayoutView {
    #[serde(flatten)]
    layout: edits_writer::Layout,
    ms: f64,
}

/// Lays the document out as it is now.
#[tauri::command]
pub async fn writer_layout(
    state: tauri::State<'_, WriterState>,
    id: WriterId,
    setup: Setup,
    content: serde_json::Value,
) -> Result<LayoutView, String> {
    let content = content_of(content)?;
    with(&state, id, move |s| {
        let t = Instant::now();
        s.doc.set_content(&setup, &content);
        let layout = s.doc.layout()?;
        Ok(LayoutView { layout, ms: t.elapsed().as_secs_f64() * 1000.0 })
    })
    .await
}

/// Draws page `page` of the last layout at `scale` pixels a point. With
/// `msg` (Windows), the pixels are posted as a shared buffer with that id
/// and the reply is empty; otherwise the reply is the pixels after a
/// 16-byte header (width, height, render µs, 0).
#[tauri::command]
pub async fn writer_page(
    webview: tauri::Webview,
    state: tauri::State<'_, WriterState>,
    id: WriterId,
    page: u32,
    scale: f32,
    msg: Option<u64>,
) -> Result<tauri::ipc::Response, String> {
    let scale = if scale.is_finite() { scale.clamp(0.05, 8.0) } else { 1.0 };
    let (w, h, us, rgba) = with(&state, id, move |s| {
        let t = Instant::now();
        let (w, h, px) = s.doc.page_pixels(page as usize, scale).ok_or("no such page")?;
        Ok((w, h, t.elapsed().as_micros() as u32, px))
    })
    .await?;
    #[cfg(windows)]
    if let Some(msg) = msg {
        let meta = format!(r#"{{"id":{msg},"w":{w},"h":{h},"render_us":{us},"queued_us":0}}"#);
        webview
            .with_webview(move |pw| {
                if let Err(e) = crate::shm::post_rgba(pw, &rgba, &meta) {
                    log::error!("posting shared buffer failed: {e}");
                }
            })
            .map_err(|e| e.to_string())?;
        return Ok(tauri::ipc::Response::new(Vec::new()));
    }
    let _ = (&webview, msg);
    let mut body = Vec::with_capacity(16 + rgba.len());
    for v in [w, h, us, 0] {
        body.extend_from_slice(&v.to_le_bytes());
    }
    body.extend_from_slice(&rgba);
    Ok(tauri::ipc::Response::new(body))
}

fn add_picture(s: &mut Session, name: String, data: Vec<u8>) -> Result<PictureView, String> {
    let p = Picture { name, data };
    let mut n = s.images.len() + 1;
    let key = loop {
        let k = format!("p{n}");
        if !s.images.contains_key(&k) {
            break k;
        }
        n += 1;
    };
    let view = picture_view(&key, &p).ok_or("not a picture edits can read (PNG, JPEG, GIF or WebP)")?;
    s.doc.set_picture(&key, p.data.clone());
    s.images.insert(key, p);
    Ok(view)
}

/// Adds a picture from a file.
#[tauri::command]
pub async fn writer_picture(
    state: tauri::State<'_, WriterState>,
    id: WriterId,
    path: String,
) -> Result<PictureView, String> {
    with(&state, id, move |s| {
        let data = std::fs::read(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
        let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        add_picture(s, name, data)
    })
    .await
}

/// Adds a picture from a data URL (pasted or dropped).
#[tauri::command]
pub async fn writer_picture_data(
    state: tauri::State<'_, WriterState>,
    id: WriterId,
    url: String,
) -> Result<PictureView, String> {
    with(&state, id, move |s| {
        let b64 = url.split_once(";base64,").map(|x| x.1).ok_or("not a picture")?;
        let data = base64::engine::general_purpose::STANDARD.decode(b64.trim()).map_err(|e| e.to_string())?;
        add_picture(s, "pasted".into(), data)
    })
    .await
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    let tmp = edits_edit::temp_path_for(path);
    std::fs::write(&tmp, data).map_err(|e| format!("could not write {}: {e}", path.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("could not write {}: {e}", path.display())
    })
}

/// Saves the document (`.edoc`) to `path`.
#[tauri::command]
pub async fn writer_save(
    state: tauri::State<'_, WriterState>,
    id: WriterId,
    path: String,
    setup: Setup,
    content: serde_json::Value,
) -> Result<String, String> {
    let content = content_of(content)?;
    with(&state, id, move |s| {
        let file = File { setup, content, images: s.images.clone() };
        write_atomic(&PathBuf::from(&path), &file.to_json())?;
        Ok(path)
    })
    .await
}

/// Lays the document out and writes it as a PDF to `path`.
#[tauri::command]
pub async fn writer_export(
    state: tauri::State<'_, WriterState>,
    id: WriterId,
    path: String,
    setup: Setup,
    content: serde_json::Value,
) -> Result<String, String> {
    let content = content_of(content)?;
    with(&state, id, move |s| {
        s.doc.set_content(&setup, &content);
        s.doc.layout()?;
        let pdf = s.doc.pdf()?;
        write_atomic(&PathBuf::from(&path), &pdf)?;
        Ok(path)
    })
    .await
}
