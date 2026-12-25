//! One way to open and close a document, for tabs and for agents' silent
//! documents alike. Every store that keeps something per document
//! implements [`PerDoc`] and is listed once in [`Stores`], which both hands
//! it to Tauri and registers it, so a close always reaches every store.
//!
//! Not per document here: `textedit::Readers` (reads end with their guard),
//! `print`'s open sheets (closed by `print_close`) and `writer::WriterState`
//! (keyed by writer, not by document).

use std::path::PathBuf;
use std::sync::Arc;

use edits_core::{DocId, DocInfo, EngineError};
use tauri::Manager;

use crate::{compare, docx, edit, export, measure, ocr, scripts, text, xfa};

/// Who opened a document: the reader, in a tab, or an agent, with `silent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Tab,
    Silent,
}

/// When a store hears of a close: before the engine closes the document
/// (to stop work on it), or after (to remove files PDFium had open).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    BeforeEngine,
    AfterEngine,
}

/// A store that keeps something per document.
pub trait PerDoc: Send + Sync {
    /// The document closed: drop what is kept for it and stop its work.
    fn closed(&self, doc: DocId);
}

impl<T: PerDoc + ?Sized> PerDoc for Arc<T> {
    fn closed(&self, doc: DocId) {
        (**self).closed(doc);
    }
}

type Entry = (&'static str, Arc<dyn PerDoc>);

/// Every per-document store, in the order a close reaches them.
#[derive(Default)]
pub struct Registry {
    before: Vec<Entry>,
    after: Vec<Entry>,
}

impl Registry {
    pub fn register(&mut self, phase: Phase, name: &'static str, store: Arc<dyn PerDoc>) {
        match phase {
            Phase::BeforeEngine => self.before.push((name, store)),
            Phase::AfterEngine => self.after.push((name, store)),
        }
    }

    #[cfg(test)]
    pub fn names(&self) -> Vec<&'static str> {
        self.before.iter().chain(&self.after).map(|(n, _)| *n).collect()
    }

    /// Tells every store of the close, closing the engine's document
    /// between the two phases.
    pub fn close_with(&self, doc: DocId, close_engine: impl FnOnce()) {
        for (_, s) in &self.before {
            s.closed(doc);
        }
        close_engine();
        for (_, s) in &self.after {
            s.closed(doc);
        }
    }
}

/// The per-document stores. Each is a handle whose clones share one state,
/// so Tauri and the registry hold the same store.
#[derive(Clone, Default)]
pub struct Stores {
    pub searches: Arc<text::Searches>,
    pub edits: edit::EditState,
    pub measures: measure::MeasureState,
    pub scripts: scripts::ScriptState,
    pub ocr: ocr::OcrState,
    pub export: export::ExportState,
    pub compare: compare::CompareState,
    pub docx: docx::DocxState,
    pub xfa: xfa::XfaState,
}

impl Stores {
    /// Every store, registered. Taken apart field by field, so a new store
    /// does not compile until it is placed here.
    pub fn registry(&self) -> Registry {
        let Stores { searches, edits, measures, scripts, ocr, export, compare, docx, xfa } = self.clone();
        let mut r = Registry::default();
        use Phase::*;
        r.register(BeforeEngine, "ocr", Arc::new(ocr));
        r.register(BeforeEngine, "searches", Arc::new(searches));
        r.register(BeforeEngine, "export", Arc::new(export));
        r.register(BeforeEngine, "compare", Arc::new(compare));
        r.register(BeforeEngine, "measure", Arc::new(measures));
        r.register(BeforeEngine, "scripts", Arc::new(scripts));
        r.register(BeforeEngine, "edits", Arc::new(edits));
        // After the engine let go of the view file and the copy.
        r.register(AfterEngine, "docx", Arc::new(docx));
        r.register(AfterEngine, "xfa", Arc::new(xfa));
        r
    }

    /// Hands every store, and their registry, to Tauri.
    pub fn manage<R: tauri::Runtime>(self, builder: tauri::Builder<R>) -> tauri::Builder<R> {
        let registry = self.registry();
        let Stores { searches, edits, measures, scripts, ocr, export, compare, docx, xfa } = self;
        builder
            .manage(registry)
            .manage(searches)
            .manage(edits)
            .manage(measures)
            .manage(scripts)
            .manage(ocr)
            .manage(export)
            .manage(compare)
            .manage(docx)
            .manage(xfa)
    }
}

/// Opens a document. A tab with no path takes the file given on the
/// command line: the open started at launch (so it overlaps WebView
/// start-up), or with a password, that file again. Tabs get their text
/// indexed in the background; silent documents are read on demand.
pub async fn open(
    app: &tauri::AppHandle,
    path: Option<PathBuf>,
    password: Option<String>,
    mode: Mode,
) -> Result<DocInfo, EngineError> {
    let state = app.state::<crate::AppState>();
    let engine = state.engine.clone();
    let initial = state.initial.clone();
    let initial_path = state.args.file.clone().filter(|_| mode == Mode::Tab);
    let opened_path = path.clone().or_else(|| initial_path.clone());
    let pw = password.clone();
    let info = tauri::async_runtime::spawn_blocking(move || match path {
        Some(p) => engine.open(p, password),
        // A password for the launch file: open it again with the password.
        None if password.is_some() => {
            engine.open(initial_path.ok_or(EngineError::Open("no file given".into()))?, password)
        }
        None if mode == Mode::Tab => {
            let rx = initial.lock().unwrap_or_else(|e| e.into_inner()).take();
            rx.ok_or(EngineError::Open("no file given".into()))?.recv().map_err(|_| EngineError::Stopped)?
        }
        None => Err(EngineError::Open("no file given".into())),
    })
    .await
    .map_err(|_| EngineError::Stopped)??;
    if mode == Mode::Tab {
        // So search can start at once.
        text::start_index(state.engine.clone(), info.doc);
    }
    if let Some(p) = opened_path {
        app.state::<xfa::XfaState>().opened(info.doc, &p);
        app.state::<edit::EditState>().open(info.doc, p, info.page_count, pw.as_deref().unwrap_or(""), mode);
    }
    Ok(info)
}

/// Closes a document: every store hears of it, and the engine closes it.
pub fn close(app: &tauri::AppHandle, doc: DocId) {
    let engine = app.state::<crate::AppState>().engine.clone();
    app.state::<Registry>().close_with(doc, || engine.close(doc));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Log(&'static str, Arc<Mutex<Vec<(&'static str, DocId)>>>);

    impl PerDoc for Log {
        fn closed(&self, doc: DocId) {
            self.1.lock().unwrap().push((self.0, doc));
        }
    }

    #[test]
    fn before_and_after_engine_phases_run_in_order() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut reg = Registry::default();
        reg.register(Phase::AfterEngine, "a1", Arc::new(Log("a1", log.clone())));
        reg.register(Phase::BeforeEngine, "b1", Arc::new(Log("b1", log.clone())));
        reg.register(Phase::BeforeEngine, "b2", Arc::new(Log("b2", log.clone())));
        reg.register(Phase::AfterEngine, "a2", Arc::new(Log("a2", log.clone())));
        reg.close_with(42, || log.lock().unwrap().push(("engine", 42)));
        let got = log.lock().unwrap().clone();
        assert_eq!(got.iter().map(|e| e.0).collect::<Vec<_>>(), ["b1", "b2", "engine", "a1", "a2"]);
        assert!(got.iter().all(|e| e.1 == 42));
    }

    #[test]
    fn arc_per_doc_blanket_impl_forwards_closed() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let store = Arc::new(Log("s", log.clone()));
        let shared: Arc<dyn PerDoc> = Arc::new(store.clone());
        shared.closed(5);
        store.closed(6);
        assert_eq!(*log.lock().unwrap(), [("s", 5), ("s", 6)]);
    }

    /// A one-page PDF in a fresh folder, and where its recovery file is.
    fn fixture(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("edits-docs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        edit::test_recovery_dir();
        let pdf = dir.join(format!("{name}.pdf"));
        std::fs::write(&pdf, edits_edit::blank_pdf(612.0, 792.0, 1, None)).unwrap();
        let rec = edit::recovery_file(&pdf).unwrap();
        (dir, pdf, rec)
    }

    #[test]
    fn every_registered_store_is_cleaned_up_on_tab_and_silent_close() {
        use std::sync::atomic::Ordering;
        let stores = Stores::default();
        let reg = stores.registry();
        let mut names = reg.names();
        names.sort_unstable();
        assert_eq!(names, ["compare", "docx", "edits", "export", "measure", "ocr", "scripts", "searches", "xfa"]);

        let (dir, tab_pdf, tab_rec) = fixture("tab");
        let silent_pdf = dir.join("silent.pdf");
        std::fs::copy(&tab_pdf, &silent_pdf).unwrap();
        let silent_rec = edit::recovery_file(&silent_pdf).unwrap();
        std::fs::write(&tab_rec, b"x").unwrap();
        std::fs::write(&silent_rec, b"the reader's work").unwrap();

        let (tab, silent) = (101, 102);
        let copies: Vec<PathBuf> = [tab, silent]
            .iter()
            .map(|d| {
                let c = xfa::dir().join(format!("docs-test-{d}-{}.pdf", std::process::id()));
                std::fs::create_dir_all(xfa::dir()).unwrap();
                std::fs::write(&c, b"x").unwrap();
                c
            })
            .collect();
        let mut stops = Vec::new();
        for (doc, pdf, mode, copy) in
            [(tab, &tab_pdf, Mode::Tab, &copies[0]), (silent, &silent_pdf, Mode::Silent, &copies[1])]
        {
            stores.edits.open(doc, pdf.clone(), 1, "", mode);
            stores.scripts.touch(doc);
            stores.xfa.opened(doc, copy);
            stops.push((stores.searches.track(doc), stores.export.track(doc), stores.compare.register(doc)));
            stores.ocr.track(doc);
            stores.measures.track(doc);
            stores.docx.track(doc, pdf);
        }

        let engine_closed = Arc::new(Mutex::new(Vec::new()));
        for doc in [tab, silent] {
            reg.close_with(doc, || {
                // Stores of the first phase are done; the second has not run.
                assert!(!stores.edits.has_doc(doc) && !stores.scripts.has_doc(doc));
                assert!(stores.xfa.is_tracking(doc) && stores.docx.is_docx(doc));
                engine_closed.lock().unwrap().push(doc);
            });
        }
        assert_eq!(*engine_closed.lock().unwrap(), [tab, silent]);
        for (doc, (search, export, compare)) in [tab, silent].into_iter().zip(&stops) {
            assert!(!stores.edits.has_doc(doc));
            assert!(!stores.scripts.has_doc(doc));
            assert!(!stores.xfa.is_tracking(doc));
            assert!(!stores.docx.is_docx(doc));
            assert!(!stores.ocr.has_jobs(doc));
            assert!(!stores.measures.has_doc(doc));
            assert!(
                search.load(Ordering::Relaxed) && export.load(Ordering::Relaxed) && compare.load(Ordering::Relaxed)
            );
        }
        assert!(copies.iter().all(|c| !c.exists()), "XFA copies go after the engine closes");
        assert!(!tab_rec.exists(), "a tab's recovery file goes");
        assert_eq!(std::fs::read(&silent_rec).unwrap(), b"the reader's work", "a silent document's stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn silent_close_clears_script_state_and_keeps_recovery() {
        let stores = Stores::default();
        let reg = stores.registry();
        let (dir, pdf, rec) = fixture("silent-scripts");
        std::fs::write(&rec, b"the reader's work").unwrap();
        stores.edits.open(7, pdf, 1, "", Mode::Silent);
        // Reading a silent document's fields leaves a script entry.
        stores.scripts.touch(7);
        reg.close_with(7, || ());
        assert!(!stores.scripts.has_doc(7));
        assert!(!stores.edits.has_doc(7));
        assert_eq!(std::fs::read(&rec).unwrap(), b"the reader's work");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
