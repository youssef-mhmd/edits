//! Tools that run in Rust, on the engine and sessions: heavy reads that
//! never need the window.

use serde_json::Value;

use super::rpc::{CallCtx, Content};
use super::tools::Tool;

pub async fn run(app: &tauri::AppHandle, tool: &Tool, args: Value, ctx: CallCtx) -> Result<Content, String> {
    let _ = (app, args, ctx);
    Err(format!("`{}` is not available yet", tool.name))
}
