//! Agent control (M12): AI agents drive the running app over MCP.
//!
//! `edits.exe --mcp` is a stdio bridge (`bridge.rs`) that connects to the
//! app's named pipe (`host.rs`). The host speaks MCP (`rpc.rs`), keeps the
//! tool list (`tools.rs`), runs heavy reads (`direct.rs`) and the tools that
//! write files (`files.rs`) itself, and sends every other call to the front
//! end (`ui/src/agent.ts`) as an event.
//! `handles.rs` keeps the bridge's stdio out of the app it starts.

pub mod bridge;
pub mod direct;
pub mod files;
pub mod find;
pub mod handles;
pub mod host;
pub mod rpc;
pub mod tools;
