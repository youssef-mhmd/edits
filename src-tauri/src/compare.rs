//! Compare (M16): the open document against an older file, word by word.
//!
//! The older file opens as an engine document with no tab, both documents'
//! pages are read off the interface thread (words from edits' own reader),
//! and `edits_compare` diffs them. Boxes go out as page fractions from the
//! top-left, as page text's do; nothing is written into either file.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use edits_core::{DocId, Engine, PageText};
use serde::Serialize;
use tauri::{Emitter, Manager};

/// Below what is on screen, above the background index.
const PRIORITY: edits_core::Priority = 2500;

/// Comparisons running, by the newer document; set to stop one.
#[derive(Default)]
pub struct CompareState(Mutex<HashMap<DocId, Arc<AtomicBool>>>);

/// A box on a page (0-based), in page fractions [left, top, right, bottom].
#[derive(Debug, Clone, Copy, Serialize)]
pub struct RectView {
    pub page: u32,
    pub rect: [f32; 4],
}

#[derive(Debug, Serialize)]
pub struct SideView {
    pub text: String,
    /// 0-based.
    pub page: u32,
    pub last_page: u32,
    /// Merged per line, each on its own page.
    pub rects: Vec<RectView>,
    /// Where a change with nothing on this side sits: beside its neighbour word.
    pub near: Option<RectView>,
}

#[derive(Debug, Serialize)]
pub struct ChangeView {
    /// "inserted", "deleted" or "replaced".
    pub kind: &'static str,
    pub old: SideView,
    pub new: SideView,
}

#[derive(Debug, Serialize)]
pub struct Compared {
    /// False when cancelled: nothing else is set then.
    pub complete: bool,
    pub changes: Vec<ChangeView>,
    pub inserted: usize,
    pub deleted: usize,
    pub replaced: usize,
    pub old_words: usize,
    pub new_words: usize,
    /// 0-based pages with no text.
    pub no_text_old: Vec<u32>,
    pub no_text_new: Vec<u32>,
}

#[derive(Clone, Serialize)]
struct Progress {
    doc: DocId,
    done: u32,
    total: u32,
}

/// Opens the older file as an engine document with no tab. A protected file
/// without its password gives the engine's "needs a password".
pub fn open_older(engine: &Engine, path: &str, password: Option<String>) -> Result<DocId, String> {
    engine.open(path, password).map(|i| i.doc).map_err(|e| e.to_string())
}

fn side(s: &edits_compare::SideRects) -> SideView {
    let f = |r: &edits_compare::RectOn| RectView { page: r.page as u32, rect: r.rect };
    SideView {
        text: s.text.clone(),
        page: s.page as u32,
        last_page: s.last_page as u32,
        rects: s.rects.iter().map(f).collect(),
        near: s.near.as_ref().map(f),
    }
}

/// Compares `older` to `newer` (both open in the engine; neither is closed).
/// `progress(done, total)` counts pages read, both documents.
pub fn run_compare(
    engine: &Engine,
    newer: DocId,
    older: DocId,
    stop: &AtomicBool,
    progress: impl Fn(u32, u32),
) -> Result<Compared, String> {
    let i_new = engine.info(newer).map_err(|e| e.to_string())?;
    let i_old = engine.info(older).map_err(|e| e.to_string())?;
    let total = i_new.page_count + i_old.page_count;
    let mut done = 0;
    let mut read = |doc: DocId, sizes: &[edits_core::PageSize]| -> Option<Vec<edits_compare::Page>> {
        let mut pages = Vec::with_capacity(sizes.len());
        for (p, size) in sizes.iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            // A page whose text cannot be read counts as a page with no text.
            let text = engine
                .page_text(doc, p as u32, PRIORITY)
                .unwrap_or(PageText { text: String::new(), boxes: Vec::new() });
            pages.push(edits_compare::Page { text, width: size.w, height: size.h });
            done += 1;
            progress(done, total);
        }
        Some(pages)
    };
    let cancelled = || Compared {
        complete: false,
        changes: Vec::new(),
        inserted: 0,
        deleted: 0,
        replaced: 0,
        old_words: 0,
        new_words: 0,
        no_text_old: Vec::new(),
        no_text_new: Vec::new(),
    };
    let Some(old) = read(older, &i_old.pages) else { return Ok(cancelled()) };
    let Some(new) = read(newer, &i_new.pages) else { return Ok(cancelled()) };
    let r = edits_compare::compare_pages(&old, &new);
    let kind = |k: edits_compare::Kind| match k {
        edits_compare::Kind::Inserted => "inserted",
        edits_compare::Kind::Deleted => "deleted",
        edits_compare::Kind::Replaced => "replaced",
    };
    Ok(Compared {
        complete: true,
        inserted: r.inserted,
        deleted: r.deleted,
        replaced: r.replaced,
        old_words: r.old_words,
        new_words: r.new_words,
        changes: r
            .changes
            .iter()
            .map(|ch| ChangeView { kind: kind(ch.kind), old: side(&ch.old), new: side(&ch.new) })
            .collect(),
        no_text_old: r.no_text_old.iter().map(|&p| p as u32).collect(),
        no_text_new: r.no_text_new.iter().map(|&p| p as u32).collect(),
    })
}

/// Compares the open document `doc` (the newer version) with the file at
/// `older`. Progress goes out as `compare-progress`.
#[tauri::command]
pub async fn compare_files(
    app: tauri::AppHandle,
    doc: DocId,
    older: String,
    password: Option<String>,
) -> Result<Compared, String> {
    // Never the text of a page with a paragraph's hole in it.
    let _reading = crate::textedit::begin_reading(&app, doc).await?;
    let stop = Arc::new(AtomicBool::new(false));
    app.state::<CompareState>().0.lock().unwrap_or_else(|e| e.into_inner()).insert(doc, stop.clone());
    let app2 = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let state = app2.state::<crate::AppState>();
        let engine = &state.engine;
        let old = open_older(engine, &older, password)?;
        let r = run_compare(engine, doc, old, &stop, |done, total| {
            let _ = app2.emit("compare-progress", Progress { doc, done, total });
        });
        engine.close(old);
        r
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    app.state::<CompareState>().0.lock().unwrap_or_else(|e| e.into_inner()).remove(&doc);
    result
}

/// Stops the document's comparison, if one is running.
#[tauri::command]
pub fn compare_cancel(state: tauri::State<'_, CompareState>, doc: DocId) {
    if let Some(stop) = state.0.lock().unwrap_or_else(|e| e.into_inner()).get(&doc) {
        stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;

    fn fixture(name: &str) -> Option<PathBuf> {
        let p = PathBuf::from("../corpus/files").join(name);
        p.exists().then_some(p)
    }

    #[test]
    fn same_file_is_identical() {
        let Some(p) = fixture("compare/en-word-old.pdf") else { return };
        let engine = edits_core::Engine::start().unwrap();
        let a = engine.open(&p, None).unwrap().doc;
        let b = open_older(&engine, &p.display().to_string(), None).unwrap();
        let r = run_compare(&engine, a, b, &AtomicBool::new(false), |_, _| {}).unwrap();
        assert!(r.complete);
        assert!(r.changes.is_empty());
        assert!(r.new_words > 0 && r.new_words == r.old_words);
    }

    #[test]
    fn a_replaced_word_is_found_with_its_boxes() {
        let (Some(old), Some(new)) = (fixture("compare/en-word-old.pdf"), fixture("compare/en-word-new.pdf")) else {
            return;
        };
        let engine = edits_core::Engine::start().unwrap();
        let a = engine.open(&new, None).unwrap().doc;
        let b = open_older(&engine, &old.display().to_string(), None).unwrap();
        let r = run_compare(&engine, a, b, &AtomicBool::new(false), |_, _| {}).unwrap();
        assert_eq!((r.inserted, r.deleted, r.replaced), (0, 0, 1));
        let c = &r.changes[0];
        assert_eq!(c.kind, "replaced");
        assert_eq!((c.old.text.as_str(), c.new.text.as_str()), ("annual", "quarterly"));
        assert_eq!(c.new.rects[0].page, 0);
        let b = c.new.rects[0].rect;
        assert!(b[0] < b[2] && b[1] < b[3] && b[2] <= 1.0 && b[3] <= 1.0, "{b:?}");
    }

    #[test]
    fn a_protected_older_file_asks_for_its_password() {
        let Some(p) = fixture("synthetic/encrypted-aes256-user-edits.pdf") else { return };
        let engine = edits_core::Engine::start().unwrap();
        let e = open_older(&engine, &p.display().to_string(), None).unwrap_err();
        assert!(e.contains("needs a password"), "{e}");
        assert!(open_older(&engine, &p.display().to_string(), Some("edits".into())).is_ok());
    }

    #[test]
    fn cancel_stops_early() {
        let Some(p) = fixture("compare/en-word-old.pdf") else { return };
        let engine = edits_core::Engine::start().unwrap();
        let a = engine.open(&p, None).unwrap().doc;
        let b = open_older(&engine, &p.display().to_string(), None).unwrap();
        let r = run_compare(&engine, a, b, &AtomicBool::new(true), |_, _| {}).unwrap();
        assert!(!r.complete);
    }
}
