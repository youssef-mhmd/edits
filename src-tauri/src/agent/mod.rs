//! Agent control (M12): AI agents drive the running app over MCP.
//!
//! `edits.exe --mcp` is a stdio bridge (`bridge.rs`) that connects to the
//! app's named pipe (`host.rs`). The host speaks MCP (`rpc.rs`), keeps the
//! tool list (`tools.rs`), runs heavy reads itself (`direct.rs`) and sends
//! every other call to the front end (`ui/src/agent.ts`) as an event.

pub mod bridge;
pub mod direct;
pub mod host;
pub mod rpc;
pub mod tools;
