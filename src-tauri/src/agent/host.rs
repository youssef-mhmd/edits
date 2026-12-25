//! The app's side of agent control: a named pipe that speaks MCP, one line
//! per message, and the calls waiting on the front end.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::oneshot;

use super::rpc::{BoxFuture, CallCtx, Conn, Content, Progress, Runner, error_line, handle_line};

/// `\\.\pipe\edits-agent-<user>`, or `EDITS_AGENT_PIPE` (a bare name gets
/// the `\\.\pipe\` prefix, so shells cannot mangle it).
pub fn pipe_name() -> String {
    pipe_name_from(std::env::var("EDITS_AGENT_PIPE").ok(), std::env::var("USERNAME").ok())
}

fn pipe_name_from(over: Option<String>, user: Option<String>) -> String {
    const PREFIX: &str = r"\\.\pipe\";
    let clean = |s: &str| -> String {
        s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
    };
    match over.filter(|n| !n.is_empty()) {
        Some(n) if n.starts_with(PREFIX) => n,
        Some(n) => format!("{PREFIX}{}", clean(&n)),
        None => format!("{PREFIX}edits-agent-{}", clean(&user.unwrap_or_default())),
    }
}

/// Where a front-end call is, as the front end tells it: each of its edits
/// says when it waits in the edit queue (`agent_wait`) and when it starts
/// (`agent_begin`), numbered from 1 within the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Stage {
    /// The last edit that waits in the queue.
    queued: u32,
    /// The last edit that started.
    begun: u32,
}

impl Stage {
    fn waiting(self) -> bool {
        self.queued > self.begun
    }
}

/// A call sent to the front end, waiting for its reply.
struct Pending {
    tx: oneshot::Sender<Result<Value, String>>,
    stage: tokio::sync::watch::Sender<Stage>,
}

/// Calls sent to the front end and waiting for `agent_reply`.
pub struct Front {
    next: AtomicU64,
    progress: std::sync::Mutex<HashMap<u64, Progress>>,
    pending: std::sync::Mutex<HashMap<u64, Pending>>,
    /// How long a call may run, counted from when it was sent or from the
    /// start of its last edit; never for `long` calls.
    pub timeout: Duration,
    /// How long an edit may wait in the queue behind the reader's own edits.
    pub queue_limit: Duration,
}

impl Default for Front {
    fn default() -> Self {
        Self {
            next: AtomicU64::new(1),
            progress: Default::default(),
            pending: Default::default(),
            timeout: Duration::from_secs(30),
            queue_limit: Duration::from_secs(600),
        }
    }
}

/// Forgets a call when its wait ends in any way, dropped included (the agent went).
struct Forget<'a> {
    front: &'a Front,
    id: u64,
}

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        self.front.lock().remove(&self.id);
        self.front.progress.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.id);
    }
}

impl Front {
    /// Sends `{id, tool, args}` through `emit` and waits for the reply.
    /// A `long` call has no timeout and passes on progress. Once this
    /// returns, or is dropped, the call is forgotten: its edits not yet
    /// started are skipped (`begin` says no).
    pub async fn call(
        &self,
        emit: &(dyn Fn(Value) + Send + Sync),
        tool: &str,
        args: Value,
        long: bool,
        progress: Option<Progress>,
    ) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        let (stage, stage_rx) = tokio::sync::watch::channel(Stage::default());
        self.lock().insert(id, Pending { tx, stage });
        if let Some(p) = progress {
            self.progress.lock().unwrap_or_else(|e| e.into_inner()).insert(id, p);
        }
        let _forget = Forget { front: self, id };
        emit(serde_json::json!({"id": id, "tool": tool, "args": args}));
        let got = if long { rx.await.ok() } else { self.wait(rx, stage_rx).await? };
        got.unwrap_or_else(|| Err("edits dropped the call".into()))
    }

    /// Waits for the reply. The clock runs from the send, and again from the
    /// start of each edit; while an edit waits in the queue, the queue's limit applies.
    async fn wait(
        &self,
        mut rx: oneshot::Receiver<Result<Value, String>>,
        mut stage: tokio::sync::watch::Receiver<Stage>,
    ) -> Result<Option<Result<Value, String>>, String> {
        let mut deadline = tokio::time::Instant::now() + self.timeout;
        let mut watching = true;
        loop {
            tokio::select! {
                biased;
                r = &mut rx => return Ok(r.ok()),
                ch = stage.changed(), if watching => match ch {
                    Ok(()) => {
                        let s = *stage.borrow_and_update();
                        let limit = if s.waiting() { self.queue_limit } else { self.timeout };
                        deadline = tokio::time::Instant::now() + limit;
                    }
                    Err(_) => watching = false,
                },
                _ = tokio::time::sleep_until(deadline) => {
                    let queued = stage.borrow().waiting();
                    let limit = if queued { self.queue_limit } else { self.timeout };
                    let why = if queued { " waiting behind the reader's edits" } else { "" };
                    return Err(format!("timed out after {} s{why}", limit.as_secs_f32()));
                }
            }
        }
    }

    /// Edit `n` of call `id` waits in the front end's edit queue.
    pub fn waiting(&self, id: u64, n: u32) {
        if let Some(p) = self.lock().get(&id) {
            p.stage.send_if_modified(|s| {
                // Its start may have come first.
                let later = n > s.queued && n > s.begun;
                if later {
                    s.queued = n;
                }
                later
            });
        }
    }

    /// Edit `n` of call `id` starts: whether the call is still wanted. An
    /// edit of a call that timed out, or whose agent went, is skipped.
    pub fn begin(&self, id: u64, n: u32) -> bool {
        let pending = self.lock();
        let Some(p) = pending.get(&id) else { return false };
        p.stage.send_modify(|s| {
            s.begun = s.begun.max(n);
            s.queued = s.queued.max(n);
        });
        true
    }

    pub fn reply(&self, id: u64, ok: bool, value: Value) {
        if let Some(p) = self.lock().remove(&id) {
            let r = if ok {
                Ok(value)
            } else {
                Err(value.as_str().map(str::to_owned).unwrap_or_else(|| value.to_string()))
            };
            let _ = p.tx.send(r);
        }
    }

    pub fn progress(&self, id: u64, done: u64, total: u64, message: &str) {
        if let Some(p) = self.progress.lock().unwrap_or_else(|e| e.into_inner()).get(&id) {
            p.report(done, total, message);
        }
    }

    /// Fails every waiting call (the reader disconnected agents or turned
    /// them off); their edits not yet started are skipped.
    pub fn fail_all(&self, why: &str) {
        for (_, p) in self.lock().drain() {
            let _ = p.tx.send(Err(why.to_owned()));
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Pending>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What the reader asks of the server: drop every connection (each change
/// of `disconnects`), or stop serving.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ctl {
    pub disconnects: u64,
    pub stopped: bool,
}

/// Waits for the next change; never, once the sender is gone.
async fn changed(rx: &mut tokio::sync::watch::Receiver<Ctl>) -> Ctl {
    if rx.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
    *rx.borrow_and_update()
}

/// Serves MCP on the pipe `name` until `ctl` says stop. `clients` is told
/// the number of connections whenever it changes.
pub async fn serve(
    name: String,
    runner: Arc<dyn Runner>,
    clients: Arc<dyn Fn(usize) + Send + Sync>,
    ctl: tokio::sync::watch::Receiver<Ctl>,
) -> std::io::Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;
    let count = Arc::new(AtomicUsize::new(0));
    // Open to this user only: another signed-in user cannot connect.
    let mut server = super::handles::create_owner_only(
        ServerOptions::new().first_pipe_instance(true).reject_remote_clients(true),
        &name,
    )?;
    let mut watch = ctl.clone();
    if ctl.borrow().stopped {
        return Ok(());
    }
    loop {
        tokio::select! {
            r = server.connect() => r?,
            c = changed(&mut watch) => {
                if c.stopped {
                    return Ok(());
                }
                continue;
            }
        }
        let conn = server;
        server = super::handles::create_owner_only(ServerOptions::new().reject_remote_clients(true), &name)?;
        let (runner, clients, count, ctl) = (runner.clone(), clients.clone(), count.clone(), ctl.clone());
        tokio::spawn(async move {
            clients(count.fetch_add(1, Ordering::SeqCst) + 1);
            connection(conn, runner, ctl).await;
            clients(count.fetch_sub(1, Ordering::SeqCst) - 1);
        });
    }
}

/// Reads requests until the client goes; each runs on its own task, so a
/// long call (OCR) never holds up a quick one.
async fn connection(
    pipe: tokio::net::windows::named_pipe::NamedPipeServer,
    runner: Arc<dyn Runner>,
    mut ctl: tokio::sync::watch::Receiver<Ctl>,
) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let (read, mut write) = tokio::io::split(pipe);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        while let Some(mut line) = rx.recv().await {
            line.push('\n');
            if write.write_all(line.as_bytes()).await.is_err() || write.flush().await.is_err() {
                break;
            }
        }
    });
    let conn = Arc::new(Conn::new(tx));
    let mut lines = BufReader::new(read).lines();
    ctl.mark_unchanged();
    let mut kicked = false;
    loop {
        let line = tokio::select! {
            l = lines.next_line() => match l {
                Ok(Some(l)) => l,
                _ => break,
            },
            // The reader disconnected agents, or turned them off.
            _ = changed(&mut ctl) => {
                kicked = true;
                break;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        // Notifications change the connection's state: handle them in order.
        let is_request = serde_json::from_str::<Value>(&line).ok().is_some_and(|v| v.get("id").is_some());
        if !is_request {
            handle_line(&line, runner.as_ref(), &conn).await;
            continue;
        }
        let (runner, conn) = (runner.clone(), conn.clone());
        tokio::spawn(async move {
            let id =
                serde_json::from_str::<Value>(&line).ok().and_then(|v| v.get("id").cloned()).unwrap_or(Value::Null);
            let out = conn.out.clone();
            // On its own task, so a panic in a tool comes back as an error.
            let run = tokio::spawn(async move { handle_line(&line, runner.as_ref(), &conn).await });
            match run.await {
                Ok(Some(reply)) => drop(out.send(reply)),
                Ok(None) => {}
                Err(e) => {
                    log::error!("agent call failed: {e}");
                    drop(out.send(error_line(id, -32603, "edits failed on this call")));
                }
            }
        });
    }
    // Front-end calls still waiting are given up: their edits not yet started are skipped.
    conn.gone.send_replace(true);
    if kicked {
        // Calls still running answer to nobody.
        writer.abort();
        return;
    }
    drop(conn);
    let _ = writer.await;
}

/// A tab as the front end describes it, so Rust-side tools can find its document.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct TabRef {
    pub tab: u32,
    pub doc: Option<edits_core::DocId>,
    pub path: String,
    pub writer: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CallLog {
    pub tool: &'static str,
    pub ok: bool,
    pub ms: f64,
    pub at: f64,
}

/// The app's agent state (managed by Tauri).
#[derive(Default)]
pub struct AgentState {
    pub front: Arc<Front>,
    started: std::sync::atomic::AtomicBool,
    pub tabs: std::sync::Mutex<Vec<TabRef>>,
    pub log: std::sync::Mutex<std::collections::VecDeque<CallLog>>,
    pub clients: AtomicUsize,
    /// Page pictures agents are waiting for: (doc, page, width, height).
    /// The viewer's viewport changes must not cancel them.
    renders: std::sync::Mutex<Vec<(edits_core::DocId, u32, u32, u32)>>,
    /// Disconnects and stops the server.
    ctl: tokio::sync::watch::Sender<Ctl>,
    /// Files agents opened with `silent`: loaded for reading, never shown as tabs.
    silent: std::sync::Mutex<Vec<(u32, edits_core::DocId, String)>>,
    next_silent: std::sync::atomic::AtomicU32,
}

/// Silent documents are numbered from here, so they never meet a tab id.
pub const SILENT_BASE: u32 = 1_000_000;

/// Keeps an agent's render known until dropped.
pub struct Rendering<'a> {
    st: &'a AgentState,
    key: (edits_core::DocId, u32, u32, u32),
}

impl Drop for Rendering<'_> {
    fn drop(&mut self) {
        let mut r = self.st.renders.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = r.iter().position(|k| *k == self.key) {
            r.swap_remove(i);
        }
    }
}

impl AgentState {
    pub fn rendering(&self, doc: edits_core::DocId, page: u32, w: u32, h: u32) -> Rendering<'_> {
        let key = (doc, page, w, h);
        self.renders.lock().unwrap_or_else(|e| e.into_inner()).push(key);
        Rendering { st: self, key }
    }

    pub fn is_agent_render(&self, doc: edits_core::DocId, page: u32, w: u32, h: u32) -> bool {
        self.renders.lock().unwrap_or_else(|e| e.into_inner()).contains(&(doc, page, w, h))
    }

    /// Keeps a silently opened document; returns the id agents use for it.
    pub fn add_silent(&self, doc: edits_core::DocId, path: String) -> u32 {
        let id = SILENT_BASE + self.next_silent.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.silent.lock().unwrap_or_else(|e| e.into_inner()).push((id, doc, path));
        id
    }

    pub fn is_silent(&self, id: u32) -> bool {
        self.silent.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|s| s.0 == id)
    }

    /// Forgets a silent document; returns its engine document to close.
    pub fn remove_silent(&self, id: u32) -> Option<edits_core::DocId> {
        let mut s = self.silent.lock().unwrap_or_else(|e| e.into_inner());
        let i = s.iter().position(|x| x.0 == id)?;
        Some(s.remove(i).1)
    }

    /// Forgets every silent document (the last agent went); returns them to close.
    pub fn drain_silent(&self) -> Vec<edits_core::DocId> {
        self.silent.lock().unwrap_or_else(|e| e.into_inner()).drain(..).map(|x| x.1).collect()
    }

    /// (id, document, path) of each silent document.
    pub fn silent_list(&self) -> Vec<(u32, edits_core::DocId, String)> {
        self.silent.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn doc_of(&self, tab: u32) -> Result<edits_core::DocId, String> {
        self.doc_and_path(tab).map(|(d, _)| d)
    }

    /// A tab's or silent document's engine document and the path it was
    /// opened from (a converted XFA form's original, not its copy).
    pub fn doc_and_path(&self, tab: u32) -> Result<(edits_core::DocId, String), String> {
        if let Some(s) = self.silent.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|s| s.0 == tab) {
            return Ok((s.1, s.2.clone()));
        }
        let tabs = self.tabs.lock().unwrap_or_else(|e| e.into_inner());
        match tabs.iter().find(|t| t.tab == tab) {
            None => Err(format!("no tab {tab}")),
            Some(TabRef { doc: Some(d), path, .. }) => Ok((*d, path.clone())),
            Some(_) => Err(format!("tab {tab} is not a PDF")),
        }
    }

    fn record(&self, tool: &'static str, ok: bool, ms: f64) {
        let mut log = self.log.lock().unwrap_or_else(|e| e.into_inner());
        log.push_back(CallLog { tool, ok, ms, at: crate::unix_ms() });
        while log.len() > 50 {
            log.pop_front();
        }
    }
}

/// Runs calls for the app: front-end tools as `agent-call` events, the rest here.
struct AppRunner {
    app: tauri::AppHandle,
}

impl Runner for AppRunner {
    fn call<'a>(
        &'a self,
        tool: &'static super::tools::Tool,
        mut args: Value,
        ctx: CallCtx,
    ) -> BoxFuture<'a, Result<Content, String>> {
        use tauri::{Emitter, Manager};
        Box::pin(async move {
            let st = self.app.state::<AgentState>();
            let t0 = std::time::Instant::now();
            let tab = args["tab"].as_u64().and_then(|t| u32::try_from(t).ok());
            let silent_tab = tab.filter(|t| st.is_silent(*t));
            let r = match tool.route {
                _ if tool.name == "open" && args["silent"].as_bool() == Some(true) => {
                    open_silent(&self.app, &args, ctx.cwd.as_deref()).await
                }
                _ if tool.name == "close" && silent_tab.is_some() => {
                    let id = silent_tab.unwrap_or_default();
                    if let Some(doc) = st.remove_silent(id) {
                        close_silent(&self.app, doc);
                    }
                    Ok(Content::Json(serde_json::json!({"closed": id})))
                }
                super::tools::Route::Front if silent_tab.is_some() => Err(format!(
                    "tab {} was opened with `silent`, for reading only: open it without `silent` to change it",
                    silent_tab.unwrap_or_default()
                )),
                super::tools::Route::Front => {
                    if let (Some(cwd), Some(o)) = (&ctx.cwd, args.as_object_mut()) {
                        o.insert("_cwd".into(), Value::from(cwd.display().to_string()));
                    }
                    let app = self.app.clone();
                    let emit = move |v: Value| drop(app.emit("agent-call", v));
                    let progress = tool.long.then(|| ctx.progress.clone());
                    let mut gone = ctx.gone.clone();
                    let r = tokio::select! {
                        r = st.front.call(&emit, tool.name, args, tool.long, progress) => r,
                        _ = gone.wait_for(|g| *g) => Err("the agent's connection ended".into()),
                    };
                    match r {
                        Ok(Value::Array(mut tabs)) if tool.name == "list_tabs" => {
                            tabs.extend(st.silent_list().into_iter().map(|(id, _, path)| silent_info(id, &path)));
                            Ok(Content::Json(Value::Array(tabs)))
                        }
                        r => r.map(Content::Json),
                    }
                }
                super::tools::Route::Rust => super::direct::run(&self.app, tool, args, ctx).await,
            };
            st.record(tool.name, r.is_ok(), t0.elapsed().as_secs_f64() * 1000.0);
            r
        })
    }
}

/// Opens a PDF for agents to read without a tab: the reader's window does not change.
async fn open_silent(app: &tauri::AppHandle, args: &Value, cwd: Option<&std::path::Path>) -> Result<Content, String> {
    use tauri::Manager;
    let raw = args["path"].as_str().filter(|p| !p.trim().is_empty()).ok_or("missing argument `path`")?;
    let mut path = std::path::PathBuf::from(raw);
    if let (true, Some(c)) = (path.is_relative(), cwd) {
        path = c.join(path);
    }
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("edoc")) {
        return Err("`silent` opens PDFs only: open an .edoc without it".into());
    }
    if path.extension().is_some_and(|e| ["png", "jpg", "jpeg"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
        return Err("`silent` opens PDFs only: open a picture without it (it is made a PDF first)".into());
    }
    if crate::docx::is_docx_file(&path) {
        return Err("`silent` opens PDFs only: open a Word document without it".into());
    }
    let password = args["password"].as_str().map(str::to_owned);
    // A dynamic XFA form (M25) opens as its converted copy.
    let xfa = crate::xfa::prepare_here(path.clone(), password.clone().unwrap_or_default()).await?;
    let original = path.clone();
    if let Some(x) = &xfa {
        path = std::path::PathBuf::from(&x.copy);
    }
    // A session too, so comments, fields and paragraphs can be read. It
    // never touches the reader's recovery file for the same path.
    let info =
        crate::docs::open(app, Some(path), password, crate::docs::Mode::Silent).await.map_err(|e| e.to_string())?;
    // Named by the file the agent opened, not by a converted copy.
    let id = app.state::<AgentState>().add_silent(info.doc, original.display().to_string());
    let mut out = silent_info(id, &original.display().to_string());
    out["pages"] = Value::from(info.page_count);
    if let Some(x) = xfa {
        out["converted"] = Value::from(true);
        out["original"] = Value::from(original.display().to_string());
        out["xfa_warnings"] = Value::from(x.warnings);
    }
    if let (Value::Object(o), Value::Object(sizes)) = (&mut out, page_sizes(&info.pages)) {
        o.extend(sizes);
    }
    Ok(Content::Json(out))
}

/// Page sizes in points for `open` and `new_document` (M14), for tabs
/// (through `agent_page_sizes`) and silent documents alike: the first
/// page's, whether they vary, and when they do, each run of pages of one
/// size ("1-3").
pub fn page_sizes(pages: &[edits_core::PageSize]) -> Value {
    let r2 = |v: f32| (v as f64 * 100.0).round() / 100.0;
    let mut runs: Vec<(usize, usize, f64, f64)> = Vec::new();
    for (i, p) in pages.iter().enumerate() {
        let (w, h) = (r2(p.w), r2(p.h));
        match runs.last_mut() {
            Some(last) if last.2 == w && last.3 == h => last.1 = i + 1,
            _ => runs.push((i + 1, i + 1, w, h)),
        }
    }
    let first = runs.first().map(|r| serde_json::json!({"width": r.2, "height": r.3}));
    let vary = runs.iter().any(|r| (r.2, r.3) != (runs[0].2, runs[0].3));
    let mut v = serde_json::json!({"page_size": first, "sizes_vary": vary});
    if vary {
        let list: Vec<Value> = runs
            .iter()
            .map(|&(a, b, w, h)| {
                let pages = if a == b { a.to_string() } else { format!("{a}-{b}") };
                serde_json::json!({"pages": pages, "width": w, "height": h})
            })
            .collect();
        v["page_sizes"] = Value::from(list);
    }
    v
}

/// [`page_sizes`] of an open document, for the front end's `open`.
#[tauri::command]
pub async fn agent_page_sizes(app: tauri::AppHandle, doc: edits_core::DocId) -> Result<Value, String> {
    use tauri::Manager;
    let engine = app.state::<crate::AppState>().engine.clone();
    let info = tauri::async_runtime::spawn_blocking(move || engine.info(doc))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    Ok(page_sizes(&info.pages))
}

/// How `list_tabs` and `open` describe a silent document.
fn silent_info(id: u32, path: &str) -> Value {
    let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned());
    serde_json::json!({"tab": id, "path": path, "name": name, "silent": true, "dirty": false, "active": false})
}

/// Closes a silent document as a tab is closed.
pub fn close_silent(app: &tauri::AppHandle, doc: edits_core::DocId) {
    crate::docs::close(app, doc);
}

/// Opens the pipe, once. The front end calls it after the first page is
/// shown, so start-up never pays for it.
/// Starts serving agents (the setting is on). Again after `agent_stop`, it serves again.
#[tauri::command]
pub fn agent_start(app: tauri::AppHandle, state: tauri::State<'_, AgentState>) {
    use std::sync::atomic::Ordering;
    if state.started.swap(true, Ordering::SeqCst) {
        return;
    }
    state.ctl.send_modify(|c| c.stopped = false);
    let ctl = state.ctl.subscribe();
    let runner: Arc<dyn Runner> = Arc::new(AppRunner { app: app.clone() });
    let clients: Arc<dyn Fn(usize) + Send + Sync> = Arc::new(move |n| {
        use tauri::{Emitter, Manager};
        let st = app.state::<AgentState>();
        st.clients.store(n, Ordering::SeqCst);
        // Silent documents last as long as an agent is connected.
        if n == 0 {
            for doc in st.drain_silent() {
                close_silent(&app, doc);
            }
        }
        let _ = app.emit("agent-clients", n);
    });
    tauri::async_runtime::spawn(async move {
        let name = pipe_name();
        if let Err(e) = serve(name.clone(), runner, clients, ctl).await {
            // Another edits window already serves agents (UI tests run beside the reader's app).
            log::warn!("agent pipe {name}: {e}");
        }
    });
}

/// Stops serving agents (the setting was turned off): every connection ends.
#[tauri::command]
pub fn agent_stop(state: tauri::State<'_, AgentState>) {
    state.ctl.send_modify(|c| {
        c.stopped = true;
        c.disconnects += 1;
    });
    state.front.fail_all("the reader turned agent control off");
    state.started.store(false, std::sync::atomic::Ordering::SeqCst);
}

/// Ends every agent connection; an agent's next call connects again.
#[tauri::command]
pub fn agent_disconnect(state: tauri::State<'_, AgentState>) {
    state.ctl.send_modify(|c| c.disconnects += 1);
    state.front.fail_all("the reader disconnected the agent");
}

/// The last calls agents made, newest last (at most 20).
#[tauri::command]
pub fn agent_log(state: tauri::State<'_, AgentState>) -> Vec<CallLog> {
    let log = state.log.lock().unwrap_or_else(|e| e.into_inner());
    log.iter().skip(log.len().saturating_sub(20)).cloned().collect()
}

#[tauri::command]
pub fn agent_reply(state: tauri::State<'_, AgentState>, id: u64, ok: bool, value: Value) {
    state.front.reply(id, ok, value);
}

/// A queued agent edit waits behind others (no timeout meanwhile).
#[tauri::command]
pub fn agent_wait(state: tauri::State<'_, AgentState>, id: u64, n: u32) {
    state.front.waiting(id, n);
}

/// A queued agent edit starts: false when the call was given up, and the edit is skipped.
#[tauri::command]
pub fn agent_begin(state: tauri::State<'_, AgentState>, id: u64, n: u32) -> bool {
    state.front.begin(id, n)
}

#[tauri::command]
pub fn agent_progress(state: tauri::State<'_, AgentState>, id: u64, done: u64, total: u64, message: String) {
    state.front.progress(id, done, total, &message);
}

/// Whether a file exists (agents must say `overwrite` to replace one).
#[tauri::command]
pub fn agent_file_exists(path: String) -> bool {
    std::path::Path::new(&path).exists()
}

#[tauri::command]
pub fn agent_tabs(state: tauri::State<'_, AgentState>, tabs: Vec<TabRef>) {
    *state.tabs.lock().unwrap_or_else(|e| e.into_inner()) = tabs;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tools::Tool;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};

    struct Echo;
    impl Runner for Echo {
        fn call<'a>(&'a self, _t: &'static Tool, args: Value, ctx: CallCtx) -> BoxFuture<'a, Result<Content, String>> {
            Box::pin(async move { Ok(Content::Json(json!({"args": args, "cwd": ctx.cwd}))) })
        }
    }

    /// Control that never changes.
    fn quiet() -> tokio::sync::watch::Receiver<Ctl> {
        tokio::sync::watch::channel(Ctl::default()).1
    }

    fn test_pipe() -> String {
        static N: AtomicU64 = AtomicU64::new(0);
        format!(
            r"\\.\pipe\edits-agent-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        )
    }

    /// Connects as a client (plain file I/O), sends lines, reads `n` replies.
    fn client(name: &str, lines: &[Value], n: usize) -> Vec<Value> {
        let mut f = None;
        for _ in 0..100 {
            match std::fs::OpenOptions::new().read(true).write(true).open(name) {
                Ok(x) => {
                    f = Some(x);
                    break;
                }
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        let mut f = f.expect("pipe never appeared");
        for l in lines {
            writeln!(f, "{l}").unwrap();
        }
        let mut r = BufReader::new(f);
        (0..n)
            .map(|_| {
                let mut s = String::new();
                r.read_line(&mut s).unwrap();
                serde_json::from_str(&s).unwrap()
            })
            .collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn host_answers_initialize() {
        let name = test_pipe();
        let counts = Arc::new(std::sync::Mutex::new(Vec::new()));
        let c2 = counts.clone();
        tokio::spawn(serve(name.clone(), Arc::new(Echo), Arc::new(move |n| c2.lock().unwrap().push(n)), quiet()));
        let got = tokio::task::spawn_blocking(move || {
            client(
                &name,
                &[
                    json!({"jsonrpc": "2.0", "method": "edits/cwd", "params": {"cwd": "C:\\w"}}),
                    json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
                    json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "status", "arguments": {"tab": 3}}}),
                ],
                2,
            )
        })
        .await
        .unwrap();
        let init = got.iter().find(|v| v["id"] == 1).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "edits");
        let call = got.iter().find(|v| v["id"] == 2).unwrap();
        let text: Value = serde_json::from_str(call["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text["cwd"], "C:\\w");
        // Connected, then gone once the client's handle dropped.
        for _ in 0..50 {
            if counts.lock().unwrap().last() == Some(&0) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(counts.lock().unwrap().first(), Some(&1));
        assert_eq!(counts.lock().unwrap().last(), Some(&0));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn disconnect_ends_connections_and_stop_closes_the_pipe() {
        let name = test_pipe();
        let (ctl, rx) = tokio::sync::watch::channel(Ctl::default());
        let counts = Arc::new(std::sync::Mutex::new(Vec::new()));
        let c2 = counts.clone();
        let server =
            tokio::spawn(serve(name.clone(), Arc::new(Echo), Arc::new(move |n| c2.lock().unwrap().push(n)), rx));
        let n2 = name.clone();
        // The client says when the ping's answer is in: disconnecting before
        // that would end the connection with the ping unanswered.
        let (answered_tx, answered) = tokio::sync::oneshot::channel::<()>();
        let client = tokio::task::spawn_blocking(move || {
            let mut f = None;
            for _ in 0..100 {
                if let Ok(x) = std::fs::OpenOptions::new().read(true).write(true).open(&n2) {
                    f = Some(x);
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let mut f = f.expect("pipe never appeared");
            writeln!(f, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})).unwrap();
            let mut r = BufReader::new(f);
            let mut s = String::new();
            r.read_line(&mut s).unwrap();
            let _ = answered_tx.send(());
            // The next read ends when the app drops the connection.
            let mut rest = String::new();
            let n = r.read_line(&mut rest).unwrap_or(0);
            (s, n)
        });
        tokio::time::timeout(Duration::from_secs(5), answered).await.expect("no answer to ping").unwrap();
        assert!(counts.lock().unwrap().contains(&1));
        ctl.send_modify(|c| c.disconnects += 1);
        let (first, after) =
            tokio::time::timeout(Duration::from_secs(5), client).await.expect("still connected").unwrap();
        assert!(first.contains("\"id\":1"), "{first}");
        assert_eq!(after, 0);
        ctl.send_modify(|c| c.stopped = true);
        tokio::time::timeout(Duration::from_secs(5), server).await.expect("still serving").unwrap().unwrap();
        // The last listening instance closes once its cancelled connect has
        // completed on the runtime: shortly after `serve` returns, not at once.
        let mut closed = false;
        for _ in 0..50 {
            if std::fs::OpenOptions::new().read(true).write(true).open(&name).is_err() {
                closed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(closed, "the pipe is still open a second after stop");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn two_clients_at_once() {
        let name = test_pipe();
        tokio::spawn(serve(name.clone(), Arc::new(Echo), Arc::new(|_| {}), quiet()));
        let ping = json!({"jsonrpc": "2.0", "id": 9, "method": "ping"});
        let (a, b) = (name.clone(), name.clone());
        let (p1, p2) = (ping.clone(), ping);
        let t1 = tokio::task::spawn_blocking(move || client(&a, &[p1], 1));
        let t2 = tokio::task::spawn_blocking(move || client(&b, &[p2], 1));
        assert_eq!(t1.await.unwrap()[0]["id"], 9);
        assert_eq!(t2.await.unwrap()[0]["id"], 9);
    }

    #[tokio::test]
    async fn front_call_gets_reply() {
        let front = Arc::new(Front::default());
        let f2 = front.clone();
        let emit = move |v: Value| {
            let f3 = f2.clone();
            let id = v["id"].as_u64().unwrap();
            assert_eq!(v["tool"], "status");
            tokio::spawn(async move { f3.reply(id, true, json!({"ok": 1})) });
        };
        assert_eq!(front.call(&emit, "status", json!({"tab": 1}), false, None).await.unwrap(), json!({"ok": 1}));
    }

    #[tokio::test]
    async fn front_error_reply_is_error() {
        let front = Arc::new(Front::default());
        let f2 = front.clone();
        let emit = move |v: Value| {
            let f3 = f2.clone();
            let id = v["id"].as_u64().unwrap();
            tokio::spawn(async move { f3.reply(id, false, json!("tab 4 was closed")) });
        };
        assert_eq!(front.call(&emit, "status", json!({}), false, None).await.unwrap_err(), "tab 4 was closed");
    }

    #[tokio::test]
    async fn front_call_times_out() {
        let front = Front { timeout: Duration::from_millis(50), ..Default::default() };
        let e = front.call(&|_| {}, "status", json!({}), false, None).await.unwrap_err();
        assert!(e.contains("timed out after"), "{e}");
        assert!(front.pending.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_queued_edit_has_no_timeout_until_it_starts() {
        let front = Arc::new(Front { timeout: Duration::from_millis(80), ..Default::default() });
        let f2 = front.clone();
        let emit = move |v: Value| {
            let f3 = f2.clone();
            let id = v["id"].as_u64().unwrap();
            tokio::spawn(async move {
                f3.waiting(id, 1);
                // Behind the reader's edits for longer than the timeout.
                tokio::time::sleep(Duration::from_millis(250)).await;
                assert!(f3.begin(id, 1));
                tokio::time::sleep(Duration::from_millis(20)).await;
                f3.reply(id, true, json!({"ok": 1}));
            });
        };
        assert_eq!(front.call(&emit, "annotate", json!({}), false, None).await.unwrap(), json!({"ok": 1}));
    }

    #[tokio::test]
    async fn a_started_edit_times_out_from_its_start() {
        let front = Arc::new(Front { timeout: Duration::from_millis(80), ..Default::default() });
        let f2 = front.clone();
        let emit = move |v: Value| {
            let f3 = f2.clone();
            let id = v["id"].as_u64().unwrap();
            tokio::spawn(async move {
                f3.waiting(id, 1);
                tokio::time::sleep(Duration::from_millis(150)).await;
                assert!(f3.begin(id, 1));
                // Runs too long: the agent is told, and a later edit of the call is skipped.
                tokio::time::sleep(Duration::from_millis(200)).await;
                assert!(!f3.begin(id, 2));
            });
        };
        let t0 = std::time::Instant::now();
        let e = front.call(&emit, "annotate", json!({}), false, None).await.unwrap_err();
        assert!(e.contains("timed out"), "{e}");
        assert!(t0.elapsed() >= Duration::from_millis(220), "{:?}", t0.elapsed());
        assert!(front.pending.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_start_before_its_wait_keeps_the_clock() {
        let front = Front::default();
        let (tx, rx) = oneshot::channel();
        let (stage, _keep) = tokio::sync::watch::channel(Stage::default());
        front.lock().insert(7, Pending { tx, stage });
        assert!(front.begin(7, 1));
        // The wait came late: the edit is still running, not waiting.
        front.waiting(7, 1);
        assert!(!front.lock()[&7].stage.borrow().waiting());
        front.waiting(7, 2);
        assert!(front.lock()[&7].stage.borrow().waiting());
        drop(rx);
    }

    #[tokio::test]
    async fn edits_of_given_up_calls_are_skipped() {
        // The reader disconnected agents.
        let front = Arc::new(Front::default());
        let ids = Arc::new(std::sync::Mutex::new(Vec::new()));
        let i2 = ids.clone();
        let emit = move |v: Value| i2.lock().unwrap().push(v["id"].as_u64().unwrap());
        let f2 = front.clone();
        let call = tokio::spawn(async move { f2.call(&emit, "save", json!({}), true, None).await });
        while ids.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
        let id = ids.lock().unwrap()[0];
        front.waiting(id, 1);
        front.fail_all("the reader disconnected the agent");
        assert_eq!(call.await.unwrap().unwrap_err(), "the reader disconnected the agent");
        assert!(!front.begin(id, 1));

        // The agent's connection ended: the call's wait is dropped.
        let ids = Arc::new(std::sync::Mutex::new(Vec::new()));
        let i2 = ids.clone();
        let emit = move |v: Value| i2.lock().unwrap().push(v["id"].as_u64().unwrap());
        let (gone_tx, mut gone) = tokio::sync::watch::channel(false);
        let f2 = front.clone();
        let call = tokio::spawn(async move {
            tokio::select! {
                r = f2.call(&emit, "annotate", json!({}), false, None) => r,
                _ = gone.wait_for(|g| *g) => Err("gone".into()),
            }
        });
        while ids.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
        let id = ids.lock().unwrap()[0];
        gone_tx.send_replace(true);
        assert_eq!(call.await.unwrap().unwrap_err(), "gone");
        assert!(!front.begin(id, 1));
    }

    #[test]
    fn silent_documents_have_their_own_ids_and_never_show_as_tabs() {
        let st = AgentState::default();
        *st.tabs.lock().unwrap() = vec![TabRef { tab: 1, doc: Some(7), path: "shown.pdf".into(), writer: false }];
        let a = st.add_silent(20, "a.pdf".into());
        let b = st.add_silent(21, "b.pdf".into());
        assert!(a >= SILENT_BASE && b > a);
        assert!(st.is_silent(a) && !st.is_silent(1));
        assert_eq!(st.doc_of(a), Ok(20));
        assert_eq!(st.doc_of(1), Ok(7));
        assert_eq!(st.silent_list().len(), 2);
        assert_eq!(st.remove_silent(a), Some(20));
        assert_eq!(st.remove_silent(a), None);
        assert!(st.doc_of(a).is_err());
        assert_eq!(st.drain_silent(), vec![21]);
        assert!(st.silent_list().is_empty());
    }

    #[test]
    fn agent_renders_are_known_while_running() {
        let st = AgentState::default();
        assert!(!st.is_agent_render(1, 0, 800, 1000));
        {
            let _g = st.rendering(1, 0, 800, 1000);
            assert!(st.is_agent_render(1, 0, 800, 1000));
            assert!(!st.is_agent_render(1, 1, 800, 1000));
            assert!(!st.is_agent_render(2, 0, 800, 1000));
        }
        assert!(!st.is_agent_render(1, 0, 800, 1000));
    }

    #[test]
    fn open_gives_page_sizes() {
        use edits_core::PageSize;
        let letter = PageSize { w: 612.0, h: 792.0 };
        let wide = PageSize { w: 792.0, h: 612.0 };
        assert_eq!(
            page_sizes(&[letter, letter]),
            json!({"page_size": {"width": 612.0, "height": 792.0}, "sizes_vary": false})
        );
        assert_eq!(
            page_sizes(&[letter, letter, wide, letter]),
            json!({"page_size": {"width": 612.0, "height": 792.0}, "sizes_vary": true, "page_sizes": [
                {"pages": "1-2", "width": 612.0, "height": 792.0},
                {"pages": "3", "width": 792.0, "height": 612.0},
                {"pages": "4", "width": 612.0, "height": 792.0}]})
        );
        assert_eq!(page_sizes(&[]), json!({"page_size": null, "sizes_vary": false}));
        let a4 = PageSize { w: 595.2756, h: 841.8898 };
        assert_eq!(page_sizes(&[a4]), json!({"page_size": {"width": 595.28, "height": 841.89}, "sizes_vary": false}));
    }

    #[test]
    fn pipe_name_override() {
        assert_eq!(pipe_name_from(Some("t1".into()), None), r"\\.\pipe\t1");
        assert_eq!(pipe_name_from(Some(r"\\.\pipe\x y".into()), None), r"\\.\pipe\x y");
        assert_eq!(pipe_name_from(Some(String::new()), Some("Jo Ann".into())), r"\\.\pipe\edits-agent-Jo_Ann");
    }

    #[test]
    fn pipe_name_is_per_user_and_safe() {
        let n = pipe_name();
        assert!(n.starts_with(r"\\.\pipe\edits-agent-"), "{n}");
        assert!(n[r"\\.\pipe\".len()..].chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'), "{n}");
    }
}
