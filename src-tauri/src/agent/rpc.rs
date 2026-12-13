//! MCP over JSON-RPC 2.0: one message per line.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use super::tools::{Tool, catalog, check_args, find};

/// Protocol versions this server speaks, newest first.
pub const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// What a tool gives back.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Json(Value),
    Image { png: Vec<u8> },
    Text(String),
}

/// Sends progress notifications for one call, if the client asked for them.
#[derive(Clone)]
pub struct Progress {
    token: Option<Value>,
    out: UnboundedSender<String>,
}

impl Progress {
    pub fn new(token: Option<Value>, out: UnboundedSender<String>) -> Self {
        Self { token, out }
    }

    pub fn report(&self, done: u64, total: u64, message: &str) {
        if let Some(token) = &self.token {
            let n = json!({"jsonrpc": "2.0", "method": "notifications/progress",
                           "params": {"progressToken": token, "progress": done, "total": total, "message": message}});
            let _ = self.out.send(n.to_string());
        }
    }
}

/// What a call knows besides its arguments.
#[derive(Clone)]
pub struct CallCtx {
    pub progress: Progress,
    /// The agent's working directory, for relative paths.
    pub cwd: Option<PathBuf>,
    /// True once the agent's connection has ended.
    pub gone: tokio::sync::watch::Receiver<bool>,
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Runs tools. The app's runner sends most of them to the front end.
pub trait Runner: Send + Sync {
    fn call<'a>(&'a self, tool: &'static Tool, args: Value, ctx: CallCtx) -> BoxFuture<'a, Result<Content, String>>;
}

/// One connection's state.
pub struct Conn {
    pub out: UnboundedSender<String>,
    pub cwd: std::sync::Mutex<Option<PathBuf>>,
    /// Set when the connection ends: calls still waiting are given up.
    pub gone: tokio::sync::watch::Sender<bool>,
}

impl Conn {
    pub fn new(out: UnboundedSender<String>) -> Self {
        Self { out, cwd: std::sync::Mutex::new(None), gone: tokio::sync::watch::channel(false).0 }
    }
}

/// Handles one JSON-RPC message; returns the response line, if any.
pub async fn handle_line(line: &str, runner: &dyn Runner, conn: &Conn) -> Option<String> {
    let msg: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return Some(error_line(Value::Null, -32700, &format!("parse error: {e}"))),
    };
    let id = msg.get("id").cloned();
    let method = msg["method"].as_str().unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let Some(id) = id else {
        // A notification: nothing goes back.
        if method == "edits/cwd"
            && let Some(cwd) = params["cwd"].as_str()
        {
            *conn.cwd.lock().unwrap_or_else(|e| e.into_inner()) = Some(PathBuf::from(cwd));
        }
        return None;
    };
    // A response to something we never send: ignore.
    msg.get("method")?;
    let result = match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or("");
            let version = VERSIONS.iter().find(|v| **v == asked).copied().unwrap_or(VERSIONS[0]);
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "edits", "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        "tools/list" => {
            let tools: Vec<Value> = catalog()
                .iter()
                .map(|t| json!({"name": t.name, "description": t.description, "inputSchema": (t.schema)()}))
                .collect();
            json!({ "tools": tools })
        }
        "tools/call" => call(&params, runner, conn).await,
        _ => return Some(error_line(id, -32601, &format!("method not found: {method}"))),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string())
}

/// Told to agents once, at the start.
const INSTRUCTIONS: &str = "edits is the reader's PDF app, open on their screen. Your changes show in its window and go into its undo history. Name documents by tab id (from open or list_tabs). Pages are numbered from 1. Positions and sizes are PDF points from the top-left of the page as shown. Use page_text, paragraphs and the other lists to find what to change, and page_image to see a page. To only read files, open them with silent: true, so the reader's window and tabs stay as they are. Text you give is written literally: no HTML entities or markup.";

async fn call(params: &Value, runner: &dyn Runner, conn: &Conn) -> Value {
    let name = params["name"].as_str().unwrap_or("");
    let Some(tool) = find(name) else { return tool_error(&format!("unknown tool `{name}`")) };
    let args = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(a) => a.clone(),
    };
    if let Err(e) = check_args(tool, &args) {
        return tool_error(&e);
    }
    let token = params["_meta"]["progressToken"].clone();
    let token = (!token.is_null()).then_some(token);
    let cwd = conn.cwd.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let ctx = CallCtx { progress: Progress::new(token, conn.out.clone()), cwd, gone: conn.gone.subscribe() };
    match runner.call(tool, args, ctx).await {
        Ok(c) => json!({"content": [item(c)], "isError": false}),
        Err(e) => tool_error(&e),
    }
}

fn item(c: Content) -> Value {
    use base64::Engine as _;
    match c {
        // Compact: pretty printing made answers two to three times longer (M14).
        Content::Json(v) => json!({"type": "text", "text": serde_json::to_string(&v).unwrap_or_default()}),
        Content::Text(t) => json!({"type": "text", "text": t}),
        Content::Image { png } => json!({
            "type": "image",
            "mimeType": "image/png",
            "data": base64::engine::general_purpose::STANDARD.encode(png),
        }),
    }
}

fn tool_error(msg: &str) -> Value {
    json!({"content": [{"type": "text", "text": msg}], "isError": true})
}

/// A JSON-RPC error response.
pub fn error_line(id: Value, code: i64, msg: &str) -> String {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc::unbounded_channel;

    struct Echo;
    impl Runner for Echo {
        fn call<'a>(&'a self, _t: &'static Tool, args: Value, _c: CallCtx) -> BoxFuture<'a, Result<Content, String>> {
            Box::pin(async move {
                if args.get("image").is_some() {
                    return Ok(Content::Image { png: vec![0x89, b'P', b'N', b'G'] });
                }
                Ok(Content::Json(args))
            })
        }
    }

    async fn ask(msg: Value) -> Option<Value> {
        let (tx, _rx) = unbounded_channel();
        let conn = Conn::new(tx);
        handle_line(&msg.to_string(), &Echo, &conn).await.map(|s| serde_json::from_str(&s).unwrap())
    }

    fn init(v: &str) -> Value {
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
               "params": {"protocolVersion": v, "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}})
    }

    #[tokio::test]
    async fn initialize_echoes_known_version() {
        let r = ask(init("2025-03-26")).await.unwrap();
        assert_eq!(r["id"], 1);
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r["result"]["serverInfo"]["name"], "edits");
        assert!(r["result"]["capabilities"]["tools"].is_object());
    }

    #[tokio::test]
    async fn initialize_unknown_version_gets_ours() {
        let r = ask(init("1999-01-01")).await.unwrap();
        assert_eq!(r["result"]["protocolVersion"], VERSIONS[0]);
    }

    #[tokio::test]
    async fn tools_list_has_every_catalog_tool() {
        let r = ask(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).await.unwrap();
        let listed: Vec<&str> =
            r["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        let all: Vec<&str> = super::super::tools::catalog().iter().map(|t| t.name).collect();
        assert_eq!(listed, all);
        assert!(r["result"]["tools"][0]["inputSchema"]["type"] == "object");
    }

    #[tokio::test]
    async fn unknown_method_is_32601() {
        let r = ask(json!({"jsonrpc": "2.0", "id": 3, "method": "nope"})).await.unwrap();
        assert_eq!(r["error"]["code"], -32601);
    }

    #[tokio::test]
    async fn bad_json_is_32700() {
        let (tx, _rx) = unbounded_channel();
        let conn = Conn::new(tx);
        let r: Value = serde_json::from_str(&handle_line("{nope", &Echo, &conn).await.unwrap()).unwrap();
        assert_eq!(r["error"]["code"], -32700);
        assert_eq!(r["id"], Value::Null);
    }

    #[tokio::test]
    async fn missing_required_arg_is_tool_error() {
        let r = ask(
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "status", "arguments": {}}}),
        )
        .await
        .unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("tab"));
    }

    #[tokio::test]
    async fn wrong_arg_type_is_tool_error() {
        let r = ask(json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
                           "params": {"name": "status", "arguments": {"tab": "one"}}}))
        .await
        .unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("tab"));
    }

    #[tokio::test]
    async fn unknown_tool_is_tool_error() {
        let r =
            ask(json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "zzz", "arguments": {}}}))
                .await
                .unwrap();
        assert_eq!(r["result"]["isError"], true);
    }

    #[tokio::test]
    async fn notification_gets_no_reply() {
        assert!(ask(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await.is_none());
    }

    #[tokio::test]
    async fn cwd_notification_is_kept() {
        let (tx, _rx) = unbounded_channel();
        let conn = Conn::new(tx);
        let m = json!({"jsonrpc": "2.0", "method": "edits/cwd", "params": {"cwd": "C:\\work"}});
        assert!(handle_line(&m.to_string(), &Echo, &conn).await.is_none());
        assert_eq!(conn.cwd.lock().unwrap().as_deref(), Some(std::path::Path::new("C:\\work")));
    }

    #[tokio::test]
    async fn json_content_is_text_item() {
        let r = ask(json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call",
                           "params": {"name": "status", "arguments": {"tab": 1}}}))
        .await
        .unwrap();
        assert_eq!(r["result"]["isError"], false);
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert_eq!(serde_json::from_str::<Value>(text).unwrap()["tab"], 1);
    }

    #[tokio::test]
    async fn image_content_is_base64_png() {
        let r = ask(json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
                           "params": {"name": "status", "arguments": {"tab": 1, "image": true}}}))
        .await
        .unwrap();
        let item = &r["result"]["content"][0];
        assert_eq!(item["type"], "image");
        assert_eq!(item["mimeType"], "image/png");
        assert_eq!(item["data"], "iVBORw==");
    }

    #[tokio::test]
    async fn progress_sends_notification_with_token() {
        let (tx, mut rx) = unbounded_channel();
        Progress::new(Some(json!("t1")), tx).report(2, 5, "page 2");
        let n: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(n["method"], "notifications/progress");
        assert_eq!(n["params"]["progressToken"], "t1");
        assert_eq!(n["params"]["progress"], 2);
        assert_eq!(n["params"]["total"], 5);
        assert_eq!(n["params"]["message"], "page 2");
    }

    #[test]
    fn progress_without_token_sends_nothing() {
        let (tx, mut rx) = unbounded_channel();
        Progress::new(None, tx).report(1, 2, "x");
        assert!(rx.try_recv().is_err());
    }
}
