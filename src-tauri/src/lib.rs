//! The edits desktop app: Tauri commands and the tile protocol.
//!
//! Page tiles reach the WebView through the `tile` URL scheme
//! (`http://tile.localhost/...` on Windows). Each request is one render job
//! on the engine's queue; the response body is raw RGBA.

mod a11y;
pub mod agent;
mod bench;
mod compare;
mod document;
mod docx;
mod edit;
mod exchange;
mod export;
mod forms;
mod items;
mod linkedit;
mod measure;
mod nav;
mod objedit;
mod ocr;
mod pages;
mod pdfa;
mod scripts;
#[cfg(windows)]
mod shm;
mod sign;
mod state;
mod text;
mod textedit;
mod tiles;
mod writer;
pub(crate) mod xfa;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use edits_core::{DocId, DocInfo, Engine, EngineError};
use serde::Serialize;
use tauri::{Emitter, Manager};

/// Command-line options. `edits [--bench-out FILE] [PDF]`
#[derive(Debug, Default, Clone)]
pub struct Args {
    pub file: Option<PathBuf>,
    pub bench_out: Option<PathBuf>,
}

impl Args {
    fn parse() -> Self {
        let mut args = Args::default();
        let mut it = std::env::args_os().skip(1);
        while let Some(a) = it.next() {
            if a == "--bench-out" {
                args.bench_out = it.next().map(PathBuf::from);
            } else if a.to_string_lossy().starts_with("--") {
                // Flags this build does not know (and `--mcp`, handled in main) are not files.
            } else if args.file.is_none() {
                // Absolute, so the same file opened twice is recognised as one tab.
                let p = PathBuf::from(a);
                args.file = Some(std::path::absolute(&p).unwrap_or(p));
            }
        }
        args
    }
}

/// The open started at launch, so it overlaps WebView start-up.
type InitialOpen = Arc<Mutex<Option<std::sync::mpsc::Receiver<Result<DocInfo, EngineError>>>>>;

pub struct AppState {
    pub engine: Arc<Engine>,
    pub args: Args,
    initial: InitialOpen,
    /// Unix ms when `run` started and when Tauri finished setup (bench timing).
    main_unix_ms: f64,
    setup_unix_ms: Arc<Mutex<f64>>,
}

pub fn unix_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0)
}

#[derive(Serialize)]
struct Startup {
    file: Option<String>,
    bench: bool,
    /// Tile transport: "shm" (Windows default), "protocol" or "ipc";
    /// `EDITS_TRANSPORT` overrides it for measurements.
    transport: &'static str,
    main_unix_ms: f64,
    setup_unix_ms: f64,
}

#[tauri::command]
fn startup(state: tauri::State<'_, AppState>) -> Startup {
    Startup {
        file: state.args.file.as_ref().map(|p| p.display().to_string()),
        bench: state.args.bench_out.is_some(),
        transport: match std::env::var("EDITS_TRANSPORT").as_deref() {
            Ok("ipc") => "ipc",
            Ok("protocol") => "protocol",
            _ if cfg!(windows) => "shm",
            _ => "protocol",
        },
        main_unix_ms: state.main_unix_ms,
        setup_unix_ms: *state.setup_unix_ms.lock().unwrap_or_else(|e| e.into_inner()),
    }
}

/// Opens `path`, or with no path returns the file given on the command line.
#[tauri::command]
async fn open_doc(
    state: tauri::State<'_, AppState>,
    edits: tauri::State<'_, edit::EditState>,
    path: Option<String>,
    password: Option<String>,
) -> Result<DocInfo, EngineError> {
    let engine = state.engine.clone();
    let indexer = state.engine.clone();
    let initial = state.initial.clone();
    let initial_path = state.args.file.clone();
    let opened_path = path.clone().map(PathBuf::from).or_else(|| initial_path.clone());
    let pw = password.clone();
    let info = tauri::async_runtime::spawn_blocking(move || match path {
        Some(p) => engine.open(p, password),
        // A password for the launch file: open it again with the password.
        None if password.is_some() => {
            engine.open(initial_path.ok_or(EngineError::Open("no file given".into()))?, password)
        }
        None => {
            let rx = initial.lock().unwrap_or_else(|e| e.into_inner()).take();
            rx.ok_or(EngineError::Open("no file given".into()))?.recv().map_err(|_| EngineError::Stopped)?
        }
    })
    .await
    .map_err(|_| EngineError::Stopped)??;
    // Index the text in the background, so search can start at once.
    text::start_index(indexer, info.doc);
    if let Some(p) = opened_path {
        xfa::opened(info.doc, &p);
        edits.opened(info.doc, p, info.page_count, pw.as_deref().unwrap_or(""));
    }
    Ok(info)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // one state per kind of per-document work
fn close_doc(
    state: tauri::State<'_, AppState>,
    edits: tauri::State<'_, edit::EditState>,
    live: tauri::State<'_, textedit::LiveAffine>,
    ocr: tauri::State<'_, ocr::OcrState>,
    docx: tauri::State<'_, docx::DocxState>,
    measures: tauri::State<'_, measure::MeasureState>,
    scripts: tauri::State<'_, scripts::ScriptState>,
    doc: DocId,
) {
    ocr.cancel(doc);
    measures.closed(doc);
    scripts.closed(doc);
    edits.closed(doc);
    live.forget(doc);
    state.engine.close(doc);
    // After the engine lets go of its view file, so the file can go too.
    docx.closed(doc);
    xfa::closed(doc);
}

/// Cancels queued renders for `doc` except those for the listed
/// `[page, page_w]` pairs (the pages in view at their current sizes) and
/// any render whose width is in `keep_widths` (background previews), and
/// pictures an agent is waiting for.
#[tauri::command]
fn set_viewport(
    state: tauri::State<'_, AppState>,
    agent: tauri::State<'_, agent::host::AgentState>,
    doc: DocId,
    keep: Vec<[u32; 2]>,
    keep_widths: Vec<u32>,
) -> usize {
    state.engine.cancel_where(|s| {
        s.doc == doc
            && !keep.contains(&[s.page, s.page_w])
            && !keep_widths.contains(&s.page_w)
            && !agent.is_agent_render(s.doc, s.page, s.page_w, s.page_h)
    })
}

/// A document being written (`.edoc`), as opposed to a PDF.
fn is_writer_file(p: &std::path::Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("edoc"))
}

/// File paths from another launch's command line, made absolute.
fn files_from_argv(argv: &[String], cwd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip_next = false;
    for a in argv.iter().skip(1) {
        if skip_next {
            skip_next = false;
        } else if a == "--bench-out" {
            skip_next = true;
        } else if !a.starts_with("--") {
            let p = PathBuf::from(a);
            let p = if p.is_absolute() { p } else { PathBuf::from(cwd).join(p) };
            out.push(p.display().to_string());
        }
    }
    out
}

pub fn run() {
    let main_unix_ms = unix_ms();
    let args = Args::parse();
    let engine = Arc::new(Engine::start().unwrap_or_else(|e| {
        // Without PDFium nothing works; say why instead of opening a blank window.
        eprintln!("edits: {e}");
        std::process::exit(1);
    }));
    // Heavy pages render in worker processes (this executable again).
    // EDITS_WORKERS=0 keeps everything on the render thread, for comparison.
    let workers = std::env::var("EDITS_WORKERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(edits_core::default_worker_count);
    if let Some(cmd) = edits_core::worker::WorkerCommand::current_exe() {
        engine.enable_workers(cmd, workers);
    }

    let initial: InitialOpen = Arc::new(Mutex::new(None));
    // Documents being written (.edoc) and Word documents are opened by their own code, not PDFium.
    if let Some(file) = args.file.as_ref().filter(|f| !is_writer_file(f) && !docx::is_docx_file(f)) {
        let (tx, rx) = std::sync::mpsc::channel();
        engine.open_with(file.clone(), None, move |r| {
            let _ = tx.send(r);
        });
        *initial.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    }

    let tile_engine = engine.clone();
    let setup_ms = Arc::new(Mutex::new(0.0));
    let setup_ms_hook = setup_ms.clone();
    let mut builder = tauri::Builder::default();
    // One window: a second launch hands its files to the running app as
    // tabs. Bench runs and UI tests (EDITS_NO_SINGLE_INSTANCE) stay separate.
    if args.bench_out.is_none() && std::env::var_os("EDITS_NO_SINGLE_INSTANCE").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            let files = files_from_argv(&argv, &cwd);
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
            if !files.is_empty() {
                let _ = app.emit("open-files", files);
            }
        }));
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .register_asynchronous_uri_scheme_protocol("tile", move |_ctx, request, responder| {
            tiles::handle(&tile_engine, request, responder);
        })
        .manage(Arc::new(text::Searches::default()))
        .manage(edit::EditState::default())
        .manage(measure::MeasureState::default())
        .manage(scripts::ScriptState::default())
        .manage(textedit::LiveAffine::default())
        .manage(textedit::Readers::default())
        .manage(ocr::OcrState::default())
        .manage(export::ExportState::default())
        .manage(compare::CompareState::default())
        .manage(writer::WriterState::default())
        .manage(docx::DocxState::default())
        .manage(agent::host::AgentState::default())
        .manage(AppState { engine, args, initial, main_unix_ms, setup_unix_ms: setup_ms.clone() })
        .invoke_handler(tauri::generate_handler![
            startup,
            open_doc,
            close_doc,
            set_viewport,
            tiles::render_tile_ipc,
            #[cfg(windows)]
            shm::render_tile_shm,
            bench::bench_report,
            nav::outline,
            nav::page_links,
            text::page_text,
            text::search,
            text::cancel_search,
            state::load_state,
            state::save_state,
            state::third_party_licenses,
            edit::annots_page,
            edit::annots_all,
            edit::annot_add,
            edit::annot_move,
            edit::annot_resize,
            edit::annot_style,
            edit::annot_remove,
            edit::edit_undo,
            edit::edit_group_begin,
            edit::edit_group_end,
            edit::edit_redo,
            edit::save_doc,
            edit::save_copy,
            edit::edit_status,
            edit::user_name,
            edit::recovery_offer,
            edit::recovery_restore,
            edit::recovery_discard,
            pages::pages_move,
            pages::pages_rotate,
            pages::pages_delete,
            pages::pages_duplicate,
            pages::pages_insert_blank,
            pages::pages_insert_images,
            pages::pages_insert_pdf,
            pages::pages_crop,
            pages::pages_decorate,
            pages::pages_undecorate,
            pages::pages_export,
            pages::pages_split,
            pages::merge_files,
            pages::images_to_pdf,
            forms::form_fields,
            forms::field_set,
            scripts::form_scripts,
            scripts::form_scripts_allow,
            scripts::field_keystroke,
            scripts::field_commit,
            scripts::field_button,
            edit::flatten_doc,
            document::security_info,
            document::protect_doc,
            document::redact_apply,
            document::doc_properties,
            document::props_set,
            document::hidden_data,
            document::clean_doc,
            document::compress_doc,
            export::export_doc,
            export::export_cancel,
            compare::compare_files,
            compare::compare_cancel,
            sign::signatures_check,
            sign::doc_is_signed,
            sign::sign_certificate,
            pdfa::pdfa_check,
            a11y::a11y_check,
            measure::measure_page,
            measure::measure_end,
            measure::measure_track,
            measure::measure_add,
            measure::measure_set_scale,
            measure::measure_list,
            measure::measure_read,
            a11y::a11y_fix_language,
            a11y::a11y_fix_title,
            a11y::a11y_save_report,
            exchange::comments_export,
            exchange::form_data_export,
            exchange::data_import,
            exchange::redaction_audit,
            exchange::has_redact_marks,
            state::load_signatures,
            state::save_signatures,
            state::picture_data_url,
            textedit::paragraphs_page,
            textedit::paragraph_set,
            textedit::para_open,
            textedit::para_live,
            textedit::para_commit,
            textedit::para_cancel,
            textedit::paragraph_split,
            textedit::paragraph_join,
            textedit::scan_set,
            objedit::objects_page,
            objedit::object_set,
            linkedit::links_page,
            linkedit::link_set,
            writer::writer_new,
            writer::writer_open,
            writer::writer_close,
            writer::writer_layout,
            writer::writer_page,
            writer::writer_picture,
            writer::writer_picture_data,
            writer::writer_save,
            writer::writer_export,
            linkedit::bookmark_edit,
            items::items_page,
            items::items_set,
            items::item_set,
            items::item_picture,
            items::font_families,
            items::new_document,
            items::doc_margins,
            ocr::ocr_available,
            ocr::ocr_english_available,
            ocr::ocr_start,
            ocr::ocr_first,
            ocr::ocr_cancel,
            ocr::ocr_region,
            agent::host::agent_start,
            agent::host::agent_stop,
            agent::host::agent_disconnect,
            agent::host::agent_log,
            agent::host::agent_reply,
            agent::host::agent_progress,
            agent::host::agent_wait,
            agent::host::agent_begin,
            agent::host::agent_tabs,
            agent::host::agent_file_exists,
            agent::direct::agent_find,
            docx::docx_open,
            docx::docx_status,
            docx::docx_paragraphs,
            docx::docx_set,
            docx::docx_replace,
            docx::docx_fields,
            docx::docx_field_set,
            docx::docx_undo,
            docx::docx_redo,
            docx::docx_save,
            docx::docx_close,
            xfa::xfa_open,
        ])
        .setup(move |app| {
            *setup_ms_hook.lock().unwrap_or_else(|e| e.into_inner()) = unix_ms();
            if let Ok(dir) = state::data_dir(app.handle()) {
                edit::set_recovery_dir(dir.join("recovery"));
                docx::set_view_dir(dir.join("docx-view"));
                xfa::set_dir(dir.join("xfa"));
            }
            // The window starts dark (tauri.conf.json); paint it light at
            // once if that is the saved theme, so it never flashes dark.
            if let Some(w) = app.get_webview_window("main") {
                let light = match state::saved_theme(app.handle()).as_deref() {
                    Some("light") => true,
                    Some("dark") => false,
                    _ => matches!(w.theme(), Ok(tauri::Theme::Light)),
                };
                if light {
                    let _ = w.set_background_color(Some(tauri::window::Color(0xf6, 0xf4, 0xf0, 0xff)));
                }
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running edits");
}
