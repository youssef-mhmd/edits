/**
 * Agent control (M12): AI agents drive the app over MCP. The Rust host
 * (`src-tauri/src/agent`) sends front-end tools here as `agent-call` events;
 * handlers run them through the same functions the ribbon uses.
 */
import { invoke } from "@tauri-apps/api/core";

/** Opens the agent pipe. Called once the first page is shown. */
export function agentStart(): Promise<void> {
  return invoke("agent_start");
}
