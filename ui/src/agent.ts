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
import { docxRefusal, docxTools } from "./agent-docx";
import { formTools } from "./agent-forms";
import { measureTools } from "./agent-measure";
import { pageTools } from "./agent-pages";
import { writerTools } from "./agent-writer";
import { AgentError, type AgentHost, type Args, type Ctx, type Gate, type Handler } from "./agent-util";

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
    await listen<{ id: number; tool: string; args: Args }>("agent-call", (e) => {
      if (host) void run(host, e.payload.id, e.payload.tool, e.payload.args ?? {});
    });
  }
  await invoke("agent_start");
  started = true;
  lastTabs = "";
  syncTabs();
}

/** Every tool's handler, acting through `h`. */
function handlersFor(h: AgentHost): Record<string, Handler> {
  return {
    ...documentTools(h),
    ...commentTools(h),
    ...pageTools(h),
    ...formTools(h),
    ...contentTools(h),
    ...documentTabTools(h),
    ...measureTools(h),
    ...writerTools(h),
    ...docxTools(h),
    batch: (a, ctx) => batch(h, a, ctx),
  };
}

/** Tools `batch` takes (M14): edits of one document's content, no saves or page changes. Keep in step with tools.rs. */
export const BATCHABLE = [
  "annotate",
  "annotation_update",
  "annotation_remove",
  "paragraph_set",
  "item_add",
  "item_set",
  "items_set",
  "object_set",
  "link_set",
  "field_set",
  "field_button",
  "scan_set",
  "bookmark_edit",
  "properties_set",
  "sign",
  "measure",
];
const MAX_BATCH = 100;

/**
 * Several edits of one tab in one call, as one undo step (M14). They run in
 * order in one turn of the edit queue, so nothing else comes between them;
 * if one fails, those before it are taken back and the call fails.
 */
async function batch(h: AgentHost, a: Args, ctx: Ctx) {
  const tab = a.tab as number;
  const edits = a.edits;
  if (!Array.isArray(edits) || !edits.length) throw new AgentError("`edits` must list {tool, args}");
  if (edits.length > MAX_BATCH) throw new AgentError(`at most ${MAX_BATCH} edits in one batch`);
  const list = edits.map((e, i) => {
    const o = (e && typeof e === "object" ? e : {}) as { tool?: unknown; args?: unknown };
    if (typeof o.tool !== "string" || !BATCHABLE.includes(o.tool))
      throw new AgentError(`edits[${i}].tool must be one of ${BATCHABLE.join(", ")}`);
    const args = (o.args ?? {}) as Args;
    if (typeof args !== "object" || Array.isArray(args))
      throw new AgentError(`edits[${i}].args must be an object`);
    if (args.tab !== undefined && args.tab !== tab)
      throw new AgentError(`edits[${i}]: a batch edits one tab; leave out \`tab\` or give ${tab}`);
    return { tool: o.tool, args };
  });
  // The host's own keys (`_cwd`) go to every edit.
  const own = Object.fromEntries(Object.entries(a).filter(([k]) => k.startsWith("_")));
  const refuse = () => {
    throw new AgentError("saves and rewrites cannot be in a batch");
  };
  // Decided before the batch's turn: deciding runs an edit, and the queue would wait on itself.
  if (list.some((e) => e.tool.startsWith("field_"))) await h.scriptsReady(tab);
  const results = await h.batch(tab, async (edit) => {
    const inner: AgentHost = {
      ...h,
      scriptsReady: async () => {},
      edit: (_id, fn) => edit(fn),
      saveTab: refuse,
      saveCopy: refuse,
      rewrite: refuse,
      batch: refuse,
    };
    const hs = handlersFor(inner);
    const out: unknown[] = [];
    for (const [i, e] of list.entries()) {
      try {
        out.push(await hs[e.tool]({ ...e.args, ...own, tab }, ctx));
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        throw new AgentError(`edits[${i}] (${e.tool}): ${msg}. Nothing in the batch was changed`);
      }
      ctx.progress(i + 1, list.length, e.tool);
    }
    return out;
  });
  // Each answer without the tab's state, which is given once, after all.
  const bare = results.map((r) => {
    if (!r || typeof r !== "object") return r;
    const rest = { ...(r as Record<string, unknown>) };
    for (const k of ["tab", "dirty", "can_undo", "can_redo"]) delete rest[k];
    return rest;
  });
  const t = h.tabs().find((x) => x.id === tab);
  return {
    results: bare,
    tab,
    ...(t ? { dirty: t.dirty, can_undo: t.canUndo, can_redo: t.canRedo } : {}),
  };
}

/**
 * The host as call `id` sees it: its edits tell the app when they wait in the
 * queue (no timeout meanwhile) and when they start (the timeout starts), and
 * they are skipped once the app no longer waits for the call (the agent went,
 * was disconnected, or the call timed out).
 */
function callHost(h: AgentHost, id: number): AgentHost {
  let edits = 0;
  // Edit `n` of this call: told as waiting now, checked when its turn comes.
  const turn = (): Gate => {
    const n = ++edits;
    void invoke("agent_wait", { id, n }).catch(() => {});
    return async () => {
      if (!(await invoke<boolean>("agent_begin", { id, n })))
        throw new AgentError("the call was given up (it timed out, or the agent went): nothing was changed");
    };
  };
  // A Word tab's view is never changed as a PDF (M15): refused before it waits.
  const pdf = (tab: number) => {
    if (h.tabs().find((t) => t.id === tab)?.docx) throw new AgentError(docxRefusal(tab));
  };
  return {
    ...h,
    saveTab: (tab, path) => h.saveTab(tab, path, turn()),
    saveCopy: (tab, path) => h.saveCopy(tab, path, turn()),
    batch: (tab, run) => (pdf(tab), h.batch(tab, run, turn())),
    edit: (tab, fn) => (pdf(tab), h.edit(tab, fn, turn())),
    rewrite: (tab, fn) => (pdf(tab), h.rewrite(tab, fn, turn())),
    docx: (tab, fn) => h.docx(tab, fn, turn()),
    saveDocx: (tab, path, how) => h.saveDocx(tab, path, how, turn()),
  };
}

/** Stops taking calls: every agent is disconnected (the setting was turned off). */
export async function agentStop(): Promise<void> {
  started = false;
  await invoke("agent_stop");
}

async function run(base: AgentHost, id: number, tool: string, args: Args) {
  const ctx: Ctx = {
    progress: (done, total, message) =>
      void invoke("agent_progress", { id, done, total, message }).catch(() => {}),
  };
  try {
    const h = handlersFor(callHost(base, id))[tool];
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
