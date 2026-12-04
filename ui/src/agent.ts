/**
 * Agent control (M12): AI agents drive the app over MCP. The Rust host
 * (`src-tauri/src/agent`) sends front-end tools here as `agent-call` events;
 * handlers run them through the same functions the ribbon uses (given by
 * App.svelte as an `AgentHost`) and answer with `agent_reply`.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { commentTools } from "./agent-comment";
import { contentTools } from "./agent-content";
import { documentTools } from "./agent-docs";
import { documentTabTools } from "./agent-document";
import { formTools } from "./agent-forms";
import { pageTools } from "./agent-pages";
import { writerTools } from "./agent-writer";
import { AgentError, type AgentHost, type Args, type Ctx, type Handler } from "./agent-util";

export { AgentError, type AgentHost } from "./agent-util";

// ---- plumbing ----

let started = false;
let listening = false;
let host: AgentHost | null = null;
let lastTabs = "";

/** Opens the agent pipe and starts taking calls. Called once the first page is shown, and when the setting is turned on. */
export async function agentStart(h: AgentHost): Promise<void> {
  host = h;
  if (!listening) {
    listening = true;
    const handlers = {
      ...documentTools(h),
      ...commentTools(h),
      ...pageTools(h),
      ...formTools(h),
      ...contentTools(h),
      ...documentTabTools(h),
      ...writerTools(h),
    };
    await listen<{ id: number; tool: string; args: Args }>("agent-call", (e) => {
      void run(handlers, e.payload.id, e.payload.tool, e.payload.args ?? {});
    });
  }
  await invoke("agent_start");
  started = true;
  lastTabs = "";
  syncTabs();
}

/** Stops taking calls: every agent is disconnected (the setting was turned off). */
export async function agentStop(): Promise<void> {
  started = false;
  await invoke("agent_stop");
}

async function run(handlers: Record<string, Handler>, id: number, tool: string, args: Args) {
  const ctx: Ctx = {
    progress: (done, total, message) =>
      void invoke("agent_progress", { id, done, total, message }).catch(() => {}),
  };
  try {
    const h = handlers[tool];
    if (!h) throw new AgentError(`no handler for ${tool}`);
    const value = (await h(args, ctx)) ?? {};
    await invoke("agent_reply", { id, ok: true, value });
  } catch (e) {
    const msg = e instanceof Error ? e.message : String(e);
    await invoke("agent_reply", { id, ok: false, value: msg }).catch(() => {});
  }
}

/** Tells the host which document each tab shows (for the tools that run in Rust). */
export function syncTabs(): void {
  if (!started || !host) return;
  const list = host.tabs().map((t) => ({
    tab: t.id,
    doc: t.viewer ? t.viewer.info.doc : null,
    path: t.path,
    writer: !!t.writer,
  }));
  const key = JSON.stringify(list);
  if (key === lastTabs) return;
  lastTabs = key;
  void invoke("agent_tabs", { tabs: list }).catch(() => {});
}
