//! Form scripts run in a process of their own (M24): the app's own exe
//! started with [`SCRIPT_WORKER_ARG`], one per document with scripts. The
//! app watches the worker's memory and time and ends it when a script goes
//! over either; the next script starts a new one. So a script that builds a
//! huge string or never ends can neither take the app's memory (an allocation
//! failure would abort the app) nor block the document's later scripts.
//!
//! The wire is length-prefixed JSON over the worker's stdin and stdout, as
//! the render workers use. A program that calls [`serve_if_requested`] first
//! in `main` runs scripts in workers; any other (unit tests) runs them in
//! its own process.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use pdfcraft_js::session::{Job, ScriptSession};
use pdfcraft_js::{DocInfo, Event, FieldState, FieldType};
use serde::{Deserialize, Serialize};

use crate::child::{self, Stop, Supervised};

/// The argument that makes the exe a script worker.
pub const SCRIPT_WORKER_ARG: &str = "--edits-script-worker";

/// A worker using more than this (private bytes on Windows) is ended.
pub const MEMORY_LIMIT: u64 = 256_000_000;

/// Time a worker gets past a run's own limit before it is ended (its own
/// limit answers first unless the engine is stuck).
const GRACE: Duration = Duration::from_millis(500);

/// Largest message on the wire.
const MAX_FRAME: usize = 64 << 20;

/// Set once this program can serve as a worker.
static SERVES: AtomicBool = AtomicBool::new(false);

/// If this process was started as a script worker, runs scripts until its
/// input closes and returns true; the caller should then exit. Call it first
/// in `main`: afterwards this program runs form scripts in workers.
pub fn serve_if_requested() -> bool {
    if std::env::args_os().nth(1).is_some_and(|a| a == SCRIPT_WORKER_ARG) {
        serve();
        return true;
    }
    SERVES.store(true, Ordering::Relaxed);
    false
}

/// A field as scripts see it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireField {
    pub name: String,
    pub object_id: u64,
    /// "text", "check", "radio", "combo", "list" or "button".
    pub kind: String,
    pub value: Vec<String>,
    pub default: Vec<String>,
    pub readonly: bool,
    pub required: bool,
    pub options: Vec<(String, String)>,
    pub char_limit: Option<usize>,
    pub rect: Option<[f64; 4]>,
    pub text_size: f64,
}

/// One script to run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireJob {
    pub script: String,
    /// The event's name: Keystroke, Validate, Calculate, Format, Mouse Up, Open.
    pub event: String,
    /// The field the event is for; None for a document event.
    pub target: Option<String>,
    pub target_id: Option<u64>,
    pub value: String,
    pub change: String,
    pub will_commit: bool,
    pub file_name: String,
    pub num_pages: usize,
    pub fields: Vec<WireField>,
    pub doc_scripts: Vec<String>,
    pub limit_ms: u64,
}

/// Something a script asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum WireRequest {
    Reset(Vec<String>),
    Print,
    Page(usize),
    Focus(String),
}

/// A field a script changed: its identity and new value.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireChanged {
    pub name: String,
    pub object_id: Option<u64>,
    pub value: Vec<String>,
}

/// What a script did.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WireOutcome {
    pub rc: bool,
    pub value: String,
    pub value_set: bool,
    pub change: String,
    pub changed: Vec<WireChanged>,
    pub alerts: Vec<String>,
    pub requests: Vec<WireRequest>,
    pub error: Option<String>,
    pub doc_errors: Vec<String>,
    /// The engine refused the run or a limit made its changes void.
    pub refused: bool,
    /// The script was ended (for its time or memory, or with its worker):
    /// running it again would only do the same.
    pub ended: bool,
}

impl WireOutcome {
    fn failed(error: &str) -> WireOutcome {
        WireOutcome { error: Some(error.into()), refused: true, ended: true, ..Default::default() }
    }
}

/// Runs scripts for one document: in a worker when this program serves as
/// one, else here.
#[derive(Default)]
pub struct ScriptEngine {
    here: Option<ScriptSession>,
    worker: Option<Worker>,
}

impl ScriptEngine {
    pub fn run(&mut self, job: WireJob) -> WireOutcome {
        if !SERVES.load(Ordering::Relaxed) {
            let session = self.here.get_or_insert_with(ScriptSession::default);
            return run_here(session, job).0;
        }
        let worker = match self.worker.take() {
            Some(w) => w,
            None => match Worker::spawn(SCRIPT_WORKER_ARG, "script-worker-replies", MAX_FRAME, MEMORY_LIMIT) {
                Ok(w) => w,
                Err(e) => return WireOutcome::failed(&format!("the script engine could not start: {e}")),
            },
        };
        let (outcome, keep) = run_in(worker, &job);
        self.worker = keep;
        outcome
    }
}

/// A job as pdfcraft-js takes it.
fn job_of(j: WireJob) -> (Job, Duration) {
    let fields = j
        .fields
        .into_iter()
        .map(|f| {
            let kind = match f.kind.as_str() {
                "text" => FieldType::Text,
                "check" => FieldType::CheckBox,
                "radio" => FieldType::RadioButton,
                "combo" => FieldType::ComboBox,
                "list" => FieldType::ListBox,
                _ => FieldType::Button,
            };
            let mut st = FieldState::new(f.name, kind, f.value);
            st.object_id = Some(f.object_id);
            st.default = f.default;
            st.readonly = f.readonly;
            st.required = f.required;
            st.options = f.options;
            st.char_limit = f.char_limit;
            st.rect = f.rect;
            st.text_size = f.text_size;
            st
        })
        .collect::<Vec<_>>();
    let mut event = match &j.target {
        Some(t) => Event::field(&j.event, t, &j.value),
        None => Event::doc(&j.event),
    };
    event.target_id = j.target_id;
    event.change = j.change;
    event.will_commit = j.will_commit;
    let job = Job {
        script: j.script,
        event,
        doc: DocInfo { file_name: j.file_name, num_pages: j.num_pages, ..Default::default() },
        fields: std::sync::Arc::new(fields),
        doc_scripts: j.doc_scripts,
        calculations: Vec::new(),
        timer: None,
    };
    (job, Duration::from_millis(j.limit_ms))
}

/// Runs a job on `session`; true when the session is still busy with it (its
/// script ran out of time) and can run nothing more.
fn run_here(session: &mut ScriptSession, j: WireJob) -> (WireOutcome, bool) {
    let (job, limit) = job_of(j);
    let o = session.run_with_limit(job, &[], limit);
    let requests = o
        .requests
        .iter()
        .filter_map(|r| match r {
            pdfcraft_js::Request::Reset(names) => Some(WireRequest::Reset(names.clone())),
            pdfcraft_js::Request::Print => Some(WireRequest::Print),
            pdfcraft_js::Request::GoToPage(p) => Some(WireRequest::Page(*p)),
            pdfcraft_js::Request::Focus(n) | pdfcraft_js::Request::FocusField { name: n, .. } => {
                Some(WireRequest::Focus(n.clone()))
            }
            _ => None,
        })
        .collect();
    let mut out = WireOutcome {
        rc: o.rc,
        value: o.value,
        value_set: o.value_set,
        change: o.change,
        changed: o
            .changed
            .into_iter()
            .map(|f| WireChanged { name: f.name, object_id: f.object_id, value: f.value })
            .collect(),
        alerts: o.alerts.into_iter().map(|m| m.text).collect(),
        requests,
        error: o.error,
        doc_errors: o.doc_errors,
        refused: o.execution_refused || o.reset_limit_exceeded || o.calculation_limit_exceeded,
        ended: false,
    };
    let stuck = session.is_executing();
    if stuck {
        out.error = Some("the script ran out of time".into());
        out.refused = true;
        out.ended = true;
    }
    (out, stuck)
}

fn serve() {
    let mut session = ScriptSession::default();
    let panicked = || WireOutcome::failed("the script engine failed");
    if child::serve_loop(MAX_FRAME, panicked, |job: WireJob| run_here(&mut session, job)) {
        // A script still running holds the engine: end the process, and
        // with it the script; the app starts a new worker.
        std::process::exit(0);
    }
}

/// A running script worker.
type Worker = Supervised<WireOutcome>;

/// Runs a job; gives the worker back unless it was ended.
fn run_in(mut worker: Worker, job: &WireJob) -> (WireOutcome, Option<Worker>) {
    match worker.call(job, Duration::from_millis(job.limit_ms) + GRACE) {
        // A worker whose script was ended ends itself after answering.
        Ok(o) => {
            let keep = !o.ended;
            (o, keep.then_some(worker))
        }
        Err(Stop::Memory) => (WireOutcome::failed("the script used too much memory"), None),
        Err(Stop::Timeout) => (WireOutcome::failed("the script ran out of time"), None),
        Err(Stop::Stopped) => (WireOutcome::failed("the script engine stopped"), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_crosses_the_wire() {
        let job = WireJob {
            script: "event.value = 1".into(),
            event: "Calculate".into(),
            target: Some("a".into()),
            target_id: Some(7),
            value: String::new(),
            change: String::new(),
            will_commit: true,
            file_name: "f.pdf".into(),
            num_pages: 1,
            fields: Vec::new(),
            doc_scripts: Vec::new(),
            limit_ms: 1000,
        };
        let mut b = Vec::new();
        edits_edit::wire::send_json(&mut b, &job).unwrap();
        let back: WireJob = edits_edit::wire::read_json(&mut b.as_slice(), MAX_FRAME).unwrap();
        assert_eq!(back.script, job.script);
        assert_eq!(back.target_id, Some(7));
    }

    #[test]
    fn runs_here_without_a_worker() {
        let mut e = ScriptEngine::default();
        let o = e.run(WireJob {
            script: "event.value = 6 * 7;".into(),
            event: "Calculate".into(),
            target: Some("a".into()),
            target_id: None,
            value: String::new(),
            change: String::new(),
            will_commit: true,
            file_name: "f.pdf".into(),
            num_pages: 1,
            fields: Vec::new(),
            doc_scripts: Vec::new(),
            limit_ms: 1000,
        });
        assert!(o.value_set && o.value == "42", "{o:?}");
    }
}
