//! `edits.exe --mcp`: copies MCP lines between stdio and the app's pipe,
//! starting the app when it is not running.

use std::io;

use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncRead, AsyncWrite};

use super::rpc::BoxFuture;

/// A connection to the app: the pipe, or a test stream.
pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

pub type Connect = Box<dyn Fn() -> BoxFuture<'static, io::Result<Box<dyn Stream>>> + Send + Sync>;

/// Whether the command line asks for the bridge.
pub fn is_mcp(argv: &[std::ffi::OsString]) -> bool {
    argv.get(1).is_some_and(|a| a == "--mcp")
}

/// Runs the bridge when the command line says `--mcp`; returns whether it did.
pub fn bridge_if_requested() -> bool {
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if !is_mcp(&argv) {
        return false;
    }
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("edits --mcp: {e}");
            return true;
        }
    };
    let cwd = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    let stdin = tokio::io::BufReader::new(tokio::io::stdin());
    let connect: Connect = Box::new(|| Box::pin(connect_app()));
    if let Err(e) = rt.block_on(run(stdin, tokio::io::stdout(), cwd, connect)) {
        eprintln!("edits --mcp: {e}");
    }
    true
}

const NOT_ACCEPTING: &str = "edits is open but not accepting agents: turn on Settings > Let AI agents control edits. An edits from before agent support (M12) cannot accept them: update it, or close it so this one can start";

/// Connects to the app's pipe, starting the app if it is not running.
async fn connect_app() -> io::Result<Box<dyn Stream>> {
    use std::time::{Duration, Instant};
    use tokio::net::windows::named_pipe::ClientOptions;
    let name = super::host::pipe_name();
    if let Ok(c) = ClientOptions::new().open(&name) {
        return Ok(Box::new(c));
    }
    let running = app_running();
    if !running {
        start_app()?;
        eprintln!("edits --mcp: started edits");
    }
    // A running app opens its pipe a second or two after start-up.
    let deadline = Instant::now() + Duration::from_secs(if running { 4 } else { 10 });
    loop {
        match ClientOptions::new().open(&name) {
            Ok(c) => return Ok(Box::new(c)),
            Err(_) if Instant::now() < deadline => tokio::time::sleep(Duration::from_millis(200)).await,
            Err(_) if running => return Err(io::Error::other(NOT_ACCEPTING)),
            Err(e) => return Err(io::Error::other(format!("edits did not start: {e}"))),
        }
    }
}

/// Whether `exe` with `cmd` is an edits app: any copy (single-instance hands
/// a new start to whichever is open), not a render worker or another bridge.
fn is_edits_app(exe: &std::path::Path, cmd: &[std::ffi::OsString]) -> bool {
    exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case("edits.exe"))
        && !cmd.iter().any(|a| a == "--mcp" || a.to_string_lossy().starts_with("--edits-render-worker"))
}

/// Whether an edits app is running for this user.
fn app_running() -> bool {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let Ok(mut sys) = System::new() else { return false };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::Always).with_cmd(UpdateKind::Always),
    );
    let mine = sysinfo::get_current_pid().ok();
    sys.processes().iter().any(|(pid, p)| Some(*pid) != mine && p.exe().is_some_and(|e| is_edits_app(e, p.cmd())))
}

/// Starts the app on its own, with no console and none of our stdio.
fn start_app() -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    // Or the app holds the agent's pipe open until it closes.
    super::handles::keep_stdio_to_self();
    Command::new(std::env::current_exe()?)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map(drop)
}

/// Runs the bridge until `stdin` ends.
pub async fn run<R, W>(stdin: R, stdout: W, cwd: String, connect: Connect) -> io::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, ReadHalf, WriteHalf};
    type Lines = tokio::io::Lines<BufReader<ReadHalf<Box<dyn Stream>>>>;

    let mut stdin = stdin.lines();
    let mut stdout = stdout;
    let mut pipe: Option<(WriteHalf<Box<dyn Stream>>, Lines)> = None;
    // Requests sent and not yet answered, by id.
    let mut waiting: Vec<Value> = Vec::new();
    // Input ended: finish the replies still owed, then stop.
    let mut input_done = false;

    async fn emit<W: AsyncWrite + Unpin>(out: &mut W, line: &str) -> io::Result<()> {
        out.write_all(line.as_bytes()).await?;
        out.write_all(b"\n").await?;
        out.flush().await
    }
    let fail = |id: &Value, msg: &str| {
        serde_json::json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": msg}}).to_string()
    };

    loop {
        if input_done && (waiting.is_empty() || pipe.is_none()) {
            break;
        }
        let from_app = async {
            match pipe.as_mut() {
                Some((_, lines)) => lines.next_line().await,
                None => std::future::pending().await,
            }
        };
        let from_client = async { if input_done { std::future::pending().await } else { stdin.next_line().await } };
        tokio::select! {
            line = from_client => {
                let Some(line) = line? else {
                    input_done = true;
                    continue;
                };
                if line.trim().is_empty() {
                    continue;
                }
                let id = serde_json::from_str::<Value>(&line).ok().and_then(|v| v.get("id").cloned());
                if pipe.is_none() {
                    match connect().await {
                        Ok(s) => {
                            let (r, mut w) = tokio::io::split(s);
                            let hello = serde_json::json!({"jsonrpc": "2.0", "method": "edits/cwd", "params": {"cwd": cwd}});
                            if emit(&mut w, &hello.to_string()).await.is_ok() {
                                pipe = Some((w, BufReader::new(r).lines()));
                            }
                        }
                        Err(e) => {
                            if let Some(id) = &id {
                                emit(&mut stdout, &fail(id, &e.to_string())).await?;
                            }
                            continue;
                        }
                    }
                }
                let sent = match pipe.as_mut() {
                    Some((w, _)) => emit(w, &line).await.is_ok(),
                    None => false,
                };
                if let Some(id) = id {
                    waiting.push(id);
                }
                if !sent {
                    pipe = None;
                    for id in waiting.drain(..) {
                        emit(&mut stdout, &fail(&id, "edits closed")).await?;
                    }
                }
            }
            line = from_app => {
                match line {
                    Ok(Some(line)) => {
                        if let Some(id) = serde_json::from_str::<Value>(&line).ok().and_then(|v| v.get("id").cloned()) {
                            waiting.retain(|w| *w != id);
                        }
                        emit(&mut stdout, &line).await?;
                    }
                    _ => {
                        pipe = None;
                        for id in waiting.drain(..) {
                            emit(&mut stdout, &fail(&id, "edits closed")).await?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, duplex};

    /// Fake app: each connect hands the bridge one end of a duplex stream and
    /// queues the other end for the test.
    fn fake() -> (Connect, Arc<Mutex<Vec<DuplexStream>>>) {
        let hosts: Arc<Mutex<Vec<DuplexStream>>> = Arc::default();
        let h2 = hosts.clone();
        let connect: Connect = Box::new(move || {
            let h3 = h2.clone();
            Box::pin(async move {
                let (a, b) = duplex(1 << 16);
                h3.lock().unwrap().push(b);
                Ok(Box::new(a) as Box<dyn Stream>)
            })
        });
        (connect, hosts)
    }

    async fn next_host(hosts: &Arc<Mutex<Vec<DuplexStream>>>) -> DuplexStream {
        for _ in 0..200 {
            if let Some(h) = hosts.lock().unwrap().pop() {
                return h;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        panic!("bridge never connected");
    }

    async fn read_json<T: AsyncBufRead + Unpin>(r: &mut T) -> Value {
        let mut s = String::new();
        r.read_line(&mut s).await.unwrap();
        serde_json::from_str(&s).unwrap_or_else(|e| panic!("{e}: {s:?}"))
    }

    #[tokio::test]
    async fn bridge_sends_cwd_then_forwards_both_ways() {
        let (connect, hosts) = fake();
        let (mut client_in, bridge_in) = duplex(1 << 16);
        let (bridge_out, client_out) = duplex(1 << 16);
        let task = tokio::spawn(run(BufReader::new(bridge_in), bridge_out, "C:\\w".into(), connect));
        client_in.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n").await.unwrap();
        let host = next_host(&hosts).await;
        let (hr, mut hw) = tokio::io::split(host);
        let mut hr = BufReader::new(hr);
        let first = read_json(&mut hr).await;
        assert_eq!(first["method"], "edits/cwd");
        assert_eq!(first["params"]["cwd"], "C:\\w");
        assert_eq!(read_json(&mut hr).await["method"], "ping");
        hw.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n").await.unwrap();
        let mut co = BufReader::new(client_out);
        assert_eq!(read_json(&mut co).await["id"], 1);
        drop(client_in);
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn bridge_waits_for_replies_after_stdin_closes() {
        let (connect, hosts) = fake();
        let (mut client_in, bridge_in) = duplex(1 << 16);
        let (bridge_out, client_out) = duplex(1 << 16);
        let task = tokio::spawn(run(BufReader::new(bridge_in), bridge_out, "C:\\w".into(), connect));
        client_in.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"ping\"}\n").await.unwrap();
        drop(client_in);
        let host = next_host(&hosts).await;
        let (hr, mut hw) = tokio::io::split(host);
        let mut hr = BufReader::new(hr);
        read_json(&mut hr).await; // cwd
        read_json(&mut hr).await; // ping
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        hw.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":5,\"result\":{}}\n").await.unwrap();
        let mut co = BufReader::new(client_out);
        assert_eq!(read_json(&mut co).await["id"], 5);
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn bridge_reconnects() {
        let (connect, hosts) = fake();
        let (mut client_in, bridge_in) = duplex(1 << 16);
        let (bridge_out, client_out) = duplex(1 << 16);
        let task = tokio::spawn(run(BufReader::new(bridge_in), bridge_out, "C:\\w".into(), connect));
        let mut co = BufReader::new(client_out);

        client_in.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":\"a\",\"method\":\"ping\"}\n").await.unwrap();
        let host = next_host(&hosts).await;
        let mut hr = BufReader::new(host);
        read_json(&mut hr).await; // cwd
        read_json(&mut hr).await; // ping
        drop(hr); // the app closes mid-request
        let r = read_json(&mut co).await;
        assert_eq!(r["id"], "a");
        assert_eq!(r["error"]["code"], -32000);
        assert!(r["error"]["message"].as_str().unwrap().contains("edits closed"));

        client_in.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":\"b\",\"method\":\"ping\"}\n").await.unwrap();
        let host = next_host(&hosts).await;
        let (hr, mut hw) = tokio::io::split(host);
        let mut hr = BufReader::new(hr);
        assert_eq!(read_json(&mut hr).await["method"], "edits/cwd");
        assert_eq!(read_json(&mut hr).await["id"], "b");
        hw.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":\"b\",\"result\":{}}\n").await.unwrap();
        assert_eq!(read_json(&mut co).await["id"], "b");
        drop(client_in);
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn connect_failure_answers_requests() {
        let connect: Connect =
            Box::new(|| Box::pin(async { Err(io::Error::other("edits is not accepting agents: turn it on")) }));
        let (mut client_in, bridge_in) = duplex(1 << 16);
        let (bridge_out, client_out) = duplex(1 << 16);
        let task = tokio::spawn(run(BufReader::new(bridge_in), bridge_out, "C:\\w".into(), connect));
        client_in.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n").await.unwrap();
        client_in.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}\n").await.unwrap();
        let mut co = BufReader::new(client_out);
        let r = read_json(&mut co).await;
        assert_eq!(r["id"], 7);
        assert_eq!(r["error"]["code"], -32000);
        assert!(r["error"]["message"].as_str().unwrap().contains("not accepting agents"));
        drop(client_in);
        task.await.unwrap().unwrap();
    }

    #[test]
    fn any_edits_app_counts_as_running() {
        let args = |a: &[&str]| a.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
        // The installed copy counts too: single-instance hands a new start to it.
        let installed = std::path::Path::new(r"C:\Users\u\AppData\Local\edits\edits.exe");
        assert!(is_edits_app(installed, &args(&["edits.exe", "a.pdf"])));
        assert!(is_edits_app(std::path::Path::new(r"D:\x\EDITS.EXE"), &args(&["edits.exe"])));
        assert!(!is_edits_app(installed, &args(&["edits.exe", "--mcp"])));
        assert!(!is_edits_app(installed, &args(&["edits.exe", "--edits-render-worker", "3"])));
        assert!(!is_edits_app(std::path::Path::new(r"C:\x\notedits.exe"), &args(&["notedits.exe"])));
    }

    #[test]
    fn mcp_flag_is_recognised() {
        assert!(is_mcp(&["edits.exe".into(), "--mcp".into()]));
        assert!(!is_mcp(&["edits.exe".into(), "a.pdf".into()]));
        assert!(!is_mcp(&["edits.exe".into()]));
    }
}
