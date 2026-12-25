//! Worker processes the app watches (script and XFA workers): the app's own
//! exe started again with an argument, sent JSON jobs over the wire in
//! `edits_edit::wire`, and ended when it goes over its memory or time.

use std::io::{self, BufReader, BufWriter, Write};
use std::process::{Child, ChildStdin};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use edits_edit::wire::{read_json, send_json, spawn_piped};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// How often the app looks at a running worker.
const POLL: Duration = Duration::from_millis(15);

/// Why a call got no answer. The worker is no use afterwards.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// It went over its memory.
    Memory,
    /// It went over its time.
    Timeout,
    /// It ended, or its pipes broke.
    Stopped,
}

/// A running worker that answers `Res`. Dropping it ends the process.
pub(crate) struct Supervised<Res> {
    child: Child,
    input: BufWriter<ChildStdin>,
    replies: Receiver<io::Result<Res>>,
    sys: sysinfo::System,
    memory: u64,
}

impl<Res: DeserializeOwned + Send + 'static> Supervised<Res> {
    /// Starts this program again with `arg`. Replies are read on a thread
    /// named `name`, at most `max_frame` bytes each; a worker using more
    /// than `memory` bytes is ended.
    pub fn spawn(arg: &str, name: &str, max_frame: usize, memory: u64) -> io::Result<Self> {
        let sys = sysinfo::System::new().map_err(|e| io::Error::other(e.to_string()))?;
        let mut child = spawn_piped(&std::env::current_exe()?, &[arg], &[])?;
        let pipes = child.stdin.take().zip(child.stdout.take());
        let Some((stdin, stdout)) = pipes else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("no pipes to the worker"));
        };
        let mut output = BufReader::new(stdout);
        let (tx, replies) = sync_channel(1);
        let reader = std::thread::Builder::new().name(name.into()).spawn(move || {
            loop {
                let r = read_json::<Res>(&mut output, max_frame);
                let end = r.is_err();
                if tx.send(r).is_err() || end {
                    break;
                }
            }
        });
        if let Err(e) = reader {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(Supervised { child, input: BufWriter::new(stdin), replies, sys, memory })
    }

    /// Sends `req` and waits for the answer, at most `timeout`.
    pub fn call(&mut self, req: &impl Serialize, timeout: Duration) -> Result<Res, Stop> {
        if send_json(&mut self.input, req).and_then(|()| self.input.flush()).is_err() {
            return Err(Stop::Stopped);
        }
        let deadline = Instant::now() + timeout;
        loop {
            match self.replies.recv_timeout(POLL) {
                Ok(Ok(r)) => return Ok(r),
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => return Err(Stop::Stopped),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if process_memory(&mut self.sys, self.child.id()) > self.memory {
                return Err(Stop::Memory);
            }
            if Instant::now() > deadline {
                return Err(Stop::Timeout);
            }
        }
    }
}

impl<Res> Drop for Supervised<Res> {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The worker's side: answers each job read from stdin with `handle`, a
/// panic in it answered with `panicked`. Returns false when the input ends,
/// true when `handle` said the process must end (its second value), it
/// panicked or the answer could not be sent.
pub(crate) fn serve_loop<Req: DeserializeOwned, Res: Serialize>(
    max_frame: usize,
    panicked: impl Fn() -> Res,
    mut handle: impl FnMut(Req) -> (Res, bool),
) -> bool {
    let mut input = BufReader::new(io::stdin().lock());
    let mut out = BufWriter::new(io::stdout().lock());
    while let Ok(req) = read_json::<Req>(&mut input, max_frame) {
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(req)));
        let (reply, end) = ran.unwrap_or_else(|_| (panicked(), true));
        if send_json(&mut out, &reply).and_then(|()| out.flush()).is_err() || end {
            return true;
        }
    }
    false
}

/// The worker's side for one job: reads it, answers it with `handle` (a
/// panic answered with `panicked`) and returns.
pub(crate) fn serve_once<Req: DeserializeOwned, Res: Serialize>(
    max_frame: usize,
    panicked: impl FnOnce() -> Res,
    handle: impl FnOnce(Req) -> Res,
) {
    let mut input = BufReader::new(io::stdin().lock());
    let mut out = BufWriter::new(io::stdout().lock());
    let Ok(req) = read_json::<Req>(&mut input, max_frame) else { return };
    let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(req))).unwrap_or_else(|_| panicked());
    let _ = send_json(&mut out, &reply).and_then(|()| out.flush());
}

/// The memory process `pid` uses: private bytes on Windows.
fn process_memory(sys: &mut sysinfo::System, pid: u32) -> u64 {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate};
    let pid = Pid::from_u32(pid);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing().with_memory());
    sys.process(pid).map(|p| if cfg!(windows) { p.virtual_memory() } else { p.memory() }).unwrap_or(0)
}
