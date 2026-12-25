//! XFA forms are laid out in a process of their own (M25): the app's own
//! exe started with [`XFA_WORKER_ARG`], one per conversion. PdfCraft bounds
//! what a template may cost, but within those bounds a hostile form can
//! still take seconds and hundreds of megabytes; the app ends the worker
//! past [`MEMORY_LIMIT`] or [`TIME_LIMIT`] instead of paying them itself.
//!
//! The wire is one length-prefixed JSON job on stdin and one reply on
//! stdout. A program that calls [`serve_if_requested`] first in `main`
//! converts in workers; any other (unit tests) converts in its own process.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::child::{self, Stop, Supervised};
use crate::xfa::{Report, convert_file};

/// The argument that makes the exe an XFA worker.
pub const XFA_WORKER_ARG: &str = "--edits-xfa-worker";

/// A worker using more than this (private bytes on Windows) is ended.
pub const MEMORY_LIMIT: u64 = 1_000_000_000;

/// A worker still converting after this is ended.
pub const TIME_LIMIT: Duration = Duration::from_secs(30);

/// Largest job or reply read (a report lists warnings; it stays small).
const MAX_FRAME: usize = 64 << 20;

/// Set once this program can serve as a worker.
static SERVES: AtomicBool = AtomicBool::new(false);

#[derive(Serialize, Deserialize)]
struct Job {
    src: PathBuf,
    password: String,
    out: PathBuf,
}

#[derive(Serialize, Deserialize)]
enum Reply {
    Converted(Report),
    NotXfa,
    Failed(String),
}

/// If this process was started as an XFA worker, converts one form and
/// returns true; the caller should then exit. Call it first in `main`:
/// afterwards this program converts forms in workers.
pub fn serve_if_requested() -> bool {
    if std::env::args_os().nth(1).is_some_and(|a| a == XFA_WORKER_ARG) {
        serve();
        return true;
    }
    SERVES.store(true, Ordering::Relaxed);
    false
}

fn serve() {
    let panicked = || Reply::Failed("PdfCraft failed on this form".into());
    child::serve_once(MAX_FRAME, panicked, |job: Job| match convert_file(&job.src, &job.password, &job.out) {
        Ok(Some(r)) => Reply::Converted(r),
        Ok(None) => Reply::NotXfa,
        Err(e) => Reply::Failed(e.to_string()),
    });
}

/// Converts the dynamic XFA form at `src` (opened with `password`) into a
/// file at `out` ([`convert_file`]), in a worker when this program serves
/// as one. `Ok(None)`: not a dynamic XFA form. An error is a sentence for
/// the reader; nothing is left at `out` then.
pub fn convert(src: &Path, password: &str, out: &Path) -> Result<Option<Report>, String> {
    let failed = |e: String| format!("the form could not be laid out: {e}");
    if !SERVES.load(Ordering::Relaxed) {
        return convert_file(src, password, out).map_err(|e| failed(e.to_string()));
    }
    let r = in_worker(src, password, out);
    if !matches!(r, Ok(Reply::Converted(_))) {
        let _ = std::fs::remove_file(out);
        let mut part = out.as_os_str().to_owned();
        part.push(".part");
        let _ = std::fs::remove_file(PathBuf::from(part));
    }
    match r {
        Ok(Reply::Converted(r)) => Ok(Some(r)),
        Ok(Reply::NotXfa) => Ok(None),
        Ok(Reply::Failed(e)) => Err(failed(e)),
        Err(e) => Err(e),
    }
}

fn in_worker(src: &Path, password: &str, out: &Path) -> Result<Reply, String> {
    let mut worker = Supervised::<Reply>::spawn(XFA_WORKER_ARG, "xfa-worker-reply", MAX_FRAME, MEMORY_LIMIT)
        .map_err(|e| format!("the form could not be laid out: {e}"))?;
    let job = Job { src: src.to_path_buf(), password: password.to_string(), out: out.to_path_buf() };
    worker.call(&job, TIME_LIMIT).map_err(|stop| match stop {
        Stop::Memory => "the form used too much memory to lay out".to_string(),
        Stop::Timeout => "the form took too long to lay out".to_string(),
        Stop::Stopped => "the form could not be laid out: the converter stopped".to_string(),
    })
}
