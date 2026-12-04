/**
 * Agent control (M12): AI agents drive the app over MCP. The Rust host
 * (`src-tauri/src/agent`) sends front-end tools here as `agent-call` events;
 * handlers run them through the same functions the ribbon uses (given by
 * App.svelte as an `AgentHost`) and answer with `agent_reply`.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Changed } from "./api";
import type { Viewer } from "./viewer";

/** A message for the agent, passed on as it is. */
export class AgentError extends Error {}

export type Args = Record<string, unknown>;
export interface Ctx {
  progress(done: number, total: number, message: string): void;
}
export type Handler = (args: Args, ctx: Ctx) => Promise<unknown>;

/** A tab as handlers see it. */
export interface AgentTab {
  id: number;
  path: string;
  name: string;
  viewer: Viewer | null;
  writer: unknown;
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
}

/** What App.svelte gives the handlers. Every method throws on failure. */
export interface AgentHost {
  tabs(): AgentTab[];
  activeId(): number;
  /** Opens a file in a new tab (or shows it if open) and returns the tab id. */
  openTab(path: string, password: string | null): Promise<number>;
  newDocument(path: string, size: number[], pages: number, margins: number[]): Promise<number>;
  /** Closes a tab without asking; with `discard`, its changes are dropped. */
  closeTab(id: number, discard: boolean): Promise<void>;
  saveTab(id: number, path: string | null): Promise<void>;
  activate(id: number): Promise<void>;
  /** Runs an edit after the ones before it and shows its result. */
  edit(id: number, fn: (doc: number) => Promise<Changed>): Promise<Changed>;
  /** After undo or redo: fields and bookmarks read again. */
  afterHistory(id: number): void;
}

// ---- plumbing ----

let started = false;
let host: AgentHost | null = null;
let lastTabs = "";

/** Opens the agent pipe and starts taking calls. Called once the first page is shown. */
export async function agentStart(h: AgentHost): Promise<void> {
  host = h;
  const handlers = { ...documentTools(h) };
  await listen<{ id: number; tool: string; args: Args }>("agent-call", (e) => {
    void run(handlers, e.payload.id, e.payload.tool, e.payload.args ?? {});
  });
  await invoke("agent_start");
  started = true;
  syncTabs();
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

// ---- argument helpers ----

export function tabOf(h: AgentHost, args: Args): AgentTab {
  const id = args.tab as number;
  const t = h.tabs().find((x) => x.id === id);
  if (!t) throw new AgentError(`no tab ${id} (it may have been closed); see list_tabs`);
  return t;
}

export function viewerOf(h: AgentHost, args: Args): { tab: AgentTab; v: Viewer } {
  const tab = tabOf(h, args);
  if (!tab.viewer) throw new AgentError(`tab ${tab.id} is not a PDF`);
  return { tab, v: tab.viewer };
}

/** Page number from 1 in `args[key]`, checked, as an index from 0. */
export function pageIndex(v: Viewer, args: Args, key = "page"): number {
  const p = args[key] as number;
  if (!Number.isInteger(p) || p < 1 || p > v.pageCount)
    throw new AgentError(`\`${key}\` ${p} is out of range: pages are 1 to ${v.pageCount}`);
  return p - 1;
}

/** A path from the agent, made absolute against its folder. */
export function pathArg(args: Args, key = "path"): string {
  const p = String(args[key] ?? "");
  if (!p) throw new AgentError(`missing argument \`${key}\``);
  if (/^([a-zA-Z]:[\\/]|\\\\|\/)/.test(p)) return tidy(p);
  const cwd = typeof args._cwd === "string" ? args._cwd : "";
  if (!cwd) throw new AgentError(`\`${key}\` must be an absolute path`);
  return tidy(`${cwd}\\${p}`);
}

/** Backslashes, and no doubled separators (a leading `\\` of a network path stays). */
function tidy(p: string): string {
  const s = p.replace(/\//g, "\\");
  const unc = s.startsWith("\\\\");
  return (unc ? "\\" : "") + s.replace(/\\+/g, "\\");
}

export const fileExists = (path: string) => invoke<boolean>("agent_file_exists", { path });

/** Fails when `path` exists and the agent did not say `overwrite`. */
export async function checkOverwrite(args: Args, path: string, own?: string): Promise<void> {
  if (own && sameFile(own, path)) return;
  if (args.overwrite === true) return;
  if (await fileExists(path)) throw new AgentError(`${path} exists: pass \`overwrite: true\` to replace it`);
}

const sameFile = (a: string, b: string) =>
  a.replace(/\//g, "\\").toLowerCase() === b.replace(/\//g, "\\").toLowerCase();

export function status(tab: number, c: { status: { dirty: boolean; can_undo: boolean; can_redo: boolean } }) {
  return { tab, dirty: c.status.dirty, can_undo: c.status.can_undo, can_redo: c.status.can_redo };
}

// ---- documents ----

const MM = 72 / 25.4;
const SIZES: Record<string, [number, number]> = {
  a4: [210, 297],
  a5: [148, 210],
  a3: [297, 420],
  letter: [215.9, 279.4],
  legal: [215.9, 355.6],
};

function documentTools(h: AgentHost): Record<string, Handler> {
  const tabInfo = (t: AgentTab) => ({
    tab: t.id,
    path: t.path,
    name: t.name,
    pages: t.viewer?.pageCount ?? null,
    dirty: t.dirty,
    can_undo: t.canUndo,
    can_redo: t.canRedo,
    active: t.id === h.activeId(),
    writer: !!t.writer,
  });
  const tabStatus = (id: number) => {
    const t = h.tabs().find((x) => x.id === id);
    if (!t) throw new AgentError(`tab ${id} was closed`);
    return { tab: id, path: t.path, dirty: t.dirty, can_undo: t.canUndo, can_redo: t.canRedo };
  };
  return {
    list_tabs: async () => h.tabs().map(tabInfo),
    open: async (a) => {
      const path = pathArg(a);
      const id = await h.openTab(path, typeof a.password === "string" ? a.password : null);
      const t = h.tabs().find((x) => x.id === id);
      return { tab: id, pages: t?.viewer?.pageCount ?? null, name: t?.name };
    },
    new_document: async (a) => {
      const path = pathArg(a);
      await checkOverwrite(a, path);
      const [w, hh] = SIZES[(a.size as string) ?? "a4"] ?? SIZES.a4;
      const [sw, sh] = a.landscape === true ? [hh, w] : [w, hh];
      const pages = (a.pages as number) ?? 1;
      if (!Number.isInteger(pages) || pages < 1 || pages > 500)
        throw new AgentError("`pages` must be 1 to 500");
      const m = ((a.margin_mm as number) ?? 20) * MM;
      const id = await h.newDocument(path, [sw * MM, sh * MM], pages, [m, m, m, m]);
      return { tab: id, pages };
    },
    close: async (a) => {
      const t = tabOf(h, a);
      if (t.dirty && a.discard !== true)
        throw new AgentError(
          `tab ${t.id} has unsaved changes: save it, or pass \`discard: true\` to lose them`,
        );
      await h.closeTab(t.id, a.discard === true);
      return { closed: t.id };
    },
    save: async (a) => {
      const t = tabOf(h, a);
      const path = a.path === undefined ? null : pathArg(a);
      if (path) await checkOverwrite(a, path, t.path);
      await h.saveTab(t.id, path);
      return tabStatus(t.id);
    },
    undo: async (a) => {
      const { tab } = viewerOf(h, a);
      if (!tab.canUndo) throw new AgentError("nothing to undo");
      const { editUndo } = await import("./api");
      const c = await h.edit(tab.id, (doc) => editUndo(doc));
      h.afterHistory(tab.id);
      return status(tab.id, c);
    },
    redo: async (a) => {
      const { tab } = viewerOf(h, a);
      if (!tab.canRedo) throw new AgentError("nothing to redo");
      const { editRedo } = await import("./api");
      const c = await h.edit(tab.id, (doc) => editRedo(doc));
      h.afterHistory(tab.id);
      return status(tab.id, c);
    },
    status: async (a) => tabStatus(tabOf(h, a).id),
    activate_tab: async (a) => {
      await h.activate(tabOf(h, a).id);
      return { active: a.tab };
    },
    go_to: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const page = pageIndex(v, a);
      const y = typeof a.y === "number" ? a.y : 0;
      const hgt = v.info.pages[page]?.h || 1;
      if (tab.id !== h.activeId()) await h.activate(tab.id);
      v.navigate(page, Math.min(1, Math.max(0, y / hgt)));
      return { tab: tab.id, page: page + 1 };
    },
  };
}
