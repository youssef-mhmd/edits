//! What corpus checks share (arch-11): the corpus's files, passwords and
//! damaged files, and running one file in a child process so that a crash
//! or hang is reported instead of ending the check.
//!
//! A child is this executable started with `--bench-child CHECK FILE`. It
//! prints one last line: `OK key=value ...`, `REFUSED why` (a damaged file
//! turned down cleanly) or `WRONG why` (it ran, and the result is wrong).

use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::Res;

/// The argument that starts a child for one file.
pub const CHILD_ARG: &str = "--bench-child";
/// How long a child may run before it is reported as hung.
pub const TIMEOUT: Duration = Duration::from_secs(120);

/// The default corpus folder.
pub const CORPUS: &str = "corpus/files";

/// How a child's run went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    Refused,
    Wrong,
    Crash,
    Hang,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Ok => "OK",
            Verdict::Refused => "REFUSED",
            Verdict::Wrong => "WRONG",
            Verdict::Crash => "CRASH",
            Verdict::Hang => "HANG",
        }
    }

    /// True for a run that fails a check: a wrong result, a crash or a hang.
    pub fn is_failure(self) -> bool {
        matches!(self, Verdict::Wrong | Verdict::Crash | Verdict::Hang)
    }
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

/// A child's last line (or what went wrong with it), with its `key=value`
/// fields readable.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report(String);

impl Report {
    /// Reads a child's last line.
    pub fn parse(line: &str) -> (Verdict, Report) {
        let verdict = if line.starts_with("REFUSED") {
            Verdict::Refused
        } else if line.starts_with("WRONG") {
            Verdict::Wrong
        } else {
            Verdict::Ok
        };
        (verdict, Report(line.to_string()))
    }

    fn raw_only(s: String) -> Report {
        Report(s)
    }

    pub fn raw(&self) -> &str {
        &self.0
    }

    /// The value of field `key` (`key=value`).
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.split_whitespace().find_map(|w| w.strip_prefix(key)?.strip_prefix('='))
    }

    pub fn get_f64(&self, key: &str) -> Option<f64> {
        self.get(key)?.parse().ok()
    }

    pub fn get_usize(&self, key: &str) -> Option<usize> {
        self.get(key)?.parse().ok()
    }

    /// True if the line has the word `word` (a flag or `key=value` as a whole).
    pub fn has(&self, word: &str) -> bool {
        self.0.split_whitespace().any(|w| w == word)
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Runs this executable with `args`, giving how it went and its last line.
pub fn run_child(args: &[&str]) -> (Verdict, Report) {
    let exe = std::env::current_exe().expect("current exe");
    let mut cmd = Command::new(exe);
    cmd.args(args);
    run_command(cmd, TIMEOUT)
}

/// Runs check `check` on `file` in a child process.
pub fn isolated(check: &str, file: &Path) -> (Verdict, Report) {
    run_child(&[CHILD_ARG, check, &file.to_string_lossy()])
}

/// Runs check `check` on each of `files` in a child process, prints a line
/// for each (`VERDICT  name  detail`, the name relative to `dir`), and hands
/// each result to `on`. Gives how many failed.
pub fn each_isolated(check: &str, dir: &Path, files: &[PathBuf], mut on: impl FnMut(Verdict, &Report)) -> usize {
    let mut failed = 0;
    for f in files {
        let (verdict, report) = isolated(check, f);
        if verdict.is_failure() {
            failed += 1;
        }
        on(verdict, &report);
        let name = f.strip_prefix(dir).unwrap_or(f).display();
        println!("{verdict:<8} {name}  {report}");
    }
    failed
}

/// Reads a pipe to the end on its own thread, so a child that writes a lot
/// never waits on a full pipe.
fn drain(pipe: Option<impl Read + Send + 'static>) -> Option<JoinHandle<String>> {
    pipe.map(|mut s| {
        std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = s.read_to_string(&mut buf);
            buf
        })
    })
}

fn joined(h: Option<JoinHandle<String>>) -> String {
    h.and_then(|h| h.join().ok()).unwrap_or_default()
}

/// Runs `cmd`, killing it after `timeout`.
pub fn run_command(mut cmd: Command, timeout: Duration) -> (Verdict, Report) {
    let mut child = match cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(c) => c,
        Err(e) => return (Verdict::Crash, Report::raw_only(e.to_string())),
    };
    let out_reader = drain(child.stdout.take());
    let err_reader = drain(child.stderr.take());
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = joined(out_reader);
                let err = joined(err_reader);
                if status.success() {
                    return Report::parse(out.lines().last().unwrap_or(""));
                }
                return (Verdict::Crash, Report::raw_only(format!("{status} {}", err.trim())));
            }
            Ok(None) if start.elapsed() <= timeout => std::thread::sleep(Duration::from_millis(20)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                // The readers are dropped, not joined: on Windows a grandchild
                // holding the pipes would keep them open forever.
                drop((out_reader, err_reader));
                return match result {
                    Err(e) => (Verdict::Crash, Report::raw_only(e.to_string())),
                    _ => (Verdict::Hang, Report::raw_only(format!("killed after {}s", timeout.as_secs()))),
                };
            }
        }
    }
}

/// A check run on one file in a child process.
type Child = fn(&Path) -> Res<bool>;

/// Every check that runs a file in a child, by the name `isolated` gives.
const CHILDREN: &[(&str, Child)] = &[
    ("render", crate::check::render_file),
    ("craft", crate::craft::file),
    ("pdfa", crate::pdfa_check::file),
    ("a11y", crate::a11y_check::file),
    ("print", crate::print_check::file),
    ("audit", crate::audit_check::file),
    ("xfdf", crate::xfdf_check::file),
    ("measure", crate::measure_check::file),
    ("js", crate::js_check::file),
    ("xfa", |p| crate::xfa_check::file(p, None)),
];

/// If `args` start a child (`--bench-child CHECK FILE`), runs it.
pub fn serve_child(args: &[String]) -> Option<Res<bool>> {
    if args.first().map(String::as_str) != Some(CHILD_ARG) {
        return None;
    }
    Some(match (args.get(1), args.get(2)) {
        (Some(check), Some(file)) => match CHILDREN.iter().find(|(n, _)| n == check) {
            Some((_, run)) => run(Path::new(file)),
            None => Err(format!("no child check {check}").into()),
        },
        _ => Err(format!("{CHILD_ARG} needs CHECK FILE").into()),
    })
}

/// Password convention for corpus files: `...-user-<password>.pdf`.
pub fn password_for(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    stem.rsplit_once("-user-").map(|(_, pw)| pw.to_string())
}

/// Every PDF under `dir`, sorted.
pub fn pdf_files(dir: &Path) -> Res<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))? {
            let p = entry?.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
                out.push(p);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Every PDF under `dir`; an error when there is none.
pub fn corpus_files(dir: &Path) -> Res<Vec<PathBuf>> {
    let files = pdf_files(dir)?;
    if files.is_empty() {
        return Err(format!("no PDF files under {}", dir.display()).into());
    }
    Ok(files)
}

/// True for files damaged on purpose to find crashes (`fuzz-corpus`: under
/// `fuzzed/`, or named `...-fuzz-N.pdf`). Checks of results skip them.
pub fn is_fuzzed(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str() == "fuzzed")
        || path.file_name().is_some_and(|f| f.to_string_lossy().contains("-fuzz-"))
}

/// True for fuzzed files and the corpus's own damaged ones (`damaged-*`).
pub fn is_damaged(path: &Path) -> bool {
    is_fuzzed(path) || path.file_name().is_some_and(|f| f.to_string_lossy().starts_with("damaged"))
}

/// Counts a check's results, printing each.
pub struct Tally {
    pub failed: usize,
    ok: &'static str,
}

impl Tally {
    /// Prints `ok  ` or `FAIL` before each result.
    pub fn ok_fail() -> Self {
        Tally { failed: 0, ok: "ok  " }
    }

    /// Prints `PASS` or `FAIL` before each result.
    pub fn pass_fail() -> Self {
        Tally { failed: 0, ok: "PASS" }
    }

    pub fn check(&mut self, ok: bool, what: impl fmt::Display) {
        println!("  {} {what}", if ok { self.ok } else { "FAIL" });
        if !ok {
            self.failed += 1;
        }
    }

    /// Prints the check's last line (`NAME: PASS` or `NAME: N FAILED`) and
    /// gives whether it passed.
    pub fn finish(&self, name: &str) -> bool {
        if self.failed == 0 {
            println!("\n{name}: PASS");
        } else {
            println!("\n{name}: {} FAILED", self.failed);
        }
        self.failed == 0
    }
}

/// `s` on one line, for a child's report.
pub fn one_line(s: impl ToString) -> String {
    s.to_string().replace(['\n', '\r'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        #[cfg(windows)]
        let mut c = {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-Command"]);
            c
        };
        #[cfg(not(windows))]
        let mut c = {
            let mut c = Command::new("sh");
            c.arg("-c");
            c
        };
        c.arg(script);
        c
    }

    #[test]
    fn report_reads_key_value_fields() {
        let (v, r) = Report::parse("OK pages=12 worst_ms=4.5 tagged=yes not-xfa");
        assert_eq!(v, Verdict::Ok);
        assert_eq!(r.get_usize("pages"), Some(12));
        assert_eq!(r.get_f64("worst_ms"), Some(4.5));
        assert_eq!(r.get("tagged"), Some("yes"));
        assert!(r.has("not-xfa") && r.has("tagged=yes") && !r.has("tagged"));
        assert_eq!(r.get("ms"), None, "a key is matched whole, not as the end of another");
        assert_eq!(r.get_usize("fields"), None);
    }

    #[test]
    fn wrong_line_maps_to_verdict_wrong() {
        let (v, _) = Report::parse("WRONG unexpected rule count: 31");
        assert_eq!(v, Verdict::Wrong);
        assert!(v.is_failure());
        let (v, r) = Report::parse("REFUSED open: damaged");
        assert_eq!(v, Verdict::Refused);
        assert!(!v.is_failure());
        assert_eq!(r.raw(), "REFUSED open: damaged");
        assert_eq!(format!("{:<8}|", Verdict::Ok), "OK      |");
    }

    #[test]
    fn fuzzed_and_damaged_names() {
        assert!(is_fuzzed(Path::new("corpus/files/fuzzed/a.pdf")));
        assert!(is_fuzzed(Path::new("out/report-fuzz-3.pdf")));
        assert!(!is_fuzzed(Path::new("corpus/files/generated/damaged-truncated.pdf")));
        assert!(is_damaged(Path::new("corpus/files/generated/damaged-truncated.pdf")));
        assert!(is_damaged(Path::new("fuzzed/sub/b.pdf")));
        assert!(!is_damaged(Path::new("corpus/files/word/ar-report-arial.pdf")));
        assert!(!is_damaged(Path::new("corpus/files/real/scan.pdf")));
    }

    #[test]
    fn drains_pipes_while_child_runs() {
        #[cfg(windows)]
        let script = "$s = 'x' * 4096; for ($i = 0; $i -lt 80; $i++) { [Console]::Out.WriteLine($s); \
                      [Console]::Error.WriteLine($s) }; [Console]::Out.WriteLine('OK pages=1')";
        #[cfg(not(windows))]
        let script = "for i in $(seq 1 80); do printf '%4096s\\n' x; printf '%4096s\\n' x >&2; done; echo 'OK pages=1'";
        let (v, r) = run_command(shell(script), Duration::from_secs(60));
        assert_eq!(v, Verdict::Ok, "{r}");
        assert_eq!(r.get_usize("pages"), Some(1));
    }

    #[test]
    fn wrong_refused_crash_and_hang() {
        #[cfg(windows)]
        let (wrong, refused, crash, hang) = (
            "[Console]::Out.WriteLine('WRONG mismatch')",
            "[Console]::Out.WriteLine('REFUSED damaged')",
            "[Console]::Error.WriteLine('boom'); exit 1",
            "Start-Sleep -Seconds 30",
        );
        #[cfg(not(windows))]
        let (wrong, refused, crash, hang) =
            ("echo 'WRONG mismatch'", "echo 'REFUSED damaged'", "echo boom >&2; exit 1", "sleep 30");
        let t = Duration::from_secs(60);
        assert_eq!(run_command(shell(wrong), t).0, Verdict::Wrong);
        assert_eq!(run_command(shell(refused), t), (Verdict::Refused, Report("REFUSED damaged".into())));
        let (v, r) = run_command(shell(crash), t);
        assert_eq!(v, Verdict::Crash);
        assert!(r.raw().contains("boom"), "{r}");
        assert_eq!(run_command(shell(hang), Duration::from_millis(500)).0, Verdict::Hang);
    }
}
