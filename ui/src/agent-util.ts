/**
 * Agent control (M12): what every tool set shares. Types, the host App.svelte
 * gives handlers, and checks for agents' arguments.
 */
import { invoke } from "@tauri-apps/api/core";
import { docMargins, type OcrOptions, type Saved, type Changed, type DocxAnswer, type Fit } from "./api";
import { marginSpan, rectToFractions, toFractions } from "./agentgeom";
export { centered } from "./agentgeom";
import type { Viewer } from "./viewer";
import type { Writer } from "./writer/writer";

/** A message for the agent, passed on as it is. */
export class AgentError extends Error {}

export type Args = Record<string, unknown>;
export interface Ctx {
  progress(done: number, total: number, message: string): void;
}
export type Handler = (args: Args, ctx: Ctx) => Promise<unknown>;

/** Runs when a queued agent edit's turn comes; throws when it must not run. */
export type Gate = () => Promise<void>;

/** The reader has a paragraph or text box open on `v`: their typing comes first. */
export function notEditing(v: Viewer) {
  if (v.textEdits.busy || v.items.busy)
    throw new AgentError("edits is busy: the reader is editing text; try again when they have finished");
}

/** A tab as handlers see it. */
export interface AgentTab {
  id: number;
  path: string;
  name: string;
  viewer: Viewer | null;
  writer: Writer | null;
  /** A Word document (M15) is shown through a PDF, changed only by the docx_* tools. */
  kind: "pdf" | "docx" | "writer";
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
  /** A text recognition run in progress. */
  ocr?: { run: number; done: number; total: number } | null;
  /** A dynamic XFA form shown as its converted copy (M25); `path` is the original. */
  xfa?: { original: string; copy: string; warnings: string[] } | null;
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
  /** Saves after the edits before it. `gate` (see `edit`) runs first. */
  saveTab(id: number, path: string | null, gate?: Gate): Promise<void>;
  /** Writes a copy to `path` after the edits before it; the tab stays on its own file (M14). */
  saveCopy(id: number, path: string, gate?: Gate): Promise<void>;
  activate(id: number): Promise<void>;
  /**
   * Runs an edit after the ones before it and shows its result. When its turn
   * comes, `gate` runs first (it throws when the call is no longer wanted),
   * and the edit is refused while the reader is editing text on that tab.
   */
  edit<C extends Changed>(id: number, fn: (doc: number) => Promise<C>, gate?: Gate): Promise<C>;
  /**
   * Runs `run` as one turn of the edit queue (agents' batch, M14): the edits
   * it makes with the `edit` it is given are one undo step, and when it
   * throws they are taken back. `gate` runs first, as for `edit`.
   */
  batch<T>(
    id: number,
    run: (edit: <C extends Changed>(fn: (doc: number) => Promise<C>) => Promise<C>) => Promise<T>,
    gate?: Gate,
  ): Promise<T>;
  /** Once the tab's form scripts are allowed or refused (M24; a file from the internet may still be asking). */
  scriptsReady(id: number): Promise<void>;
  /** The author name for new comments. */
  author(): string;
  /** The ribbon's current colours (0 to 1). */
  colors(): { markup: number[]; draw: number[] };
  /**
   * Saves the document written anew by `fn` (protect, redact, clean,
   * compress), after the edits before it, and shows it again from the saved file.
   */
  rewrite<R extends Saved>(id: number, fn: (doc: number) => Promise<R>, gate?: Gate): Promise<R>;
  /** Whether the OCR models are installed. */
  ocrInstalled(): boolean;
  /** Starts recognising `pages` (indexes) with the reader's OCR settings; returns the run. */
  ocrStart(id: number, pages: number[], options: Partial<OcrOptions>, skipText: boolean): Promise<number>;
  ocrStop(id: number): void;
  /** Opens a `.edoc` (or a new document with null) in a writer tab; returns the tab id. */
  openWriter(path: string | null): Promise<number>;
  /** Saves a writer tab as `path` (.edoc). */
  saveWriter(id: number, path: string): Promise<void>;
  /** Lays out a writer tab and writes it as a PDF; returns the file. */
  exportWriter(id: number, path: string): Promise<string>;
  /**
   * Runs a change of a Word tab's document after the edits before it, and
   * shows the result (M15). `gate` runs first, as for `edit`.
   */
  docx<R>(id: number, fn: (doc: number) => Promise<DocxAnswer<R>>, gate?: Gate): Promise<DocxAnswer<R>>;
  /** Saves a Word tab: as .docx (`path` or its own file), a .docx copy, or a PDF of its view. */
  saveDocx(id: number, path: string | null, how: "docx" | "copy" | "pdf", gate?: Gate): Promise<void>;
}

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

// ---- geometry: agents speak points, commands page fractions ----

/** A rectangle `[x0, y0, x1, y1]` in points on page index `page`, as fractions. */
export function rectFr(v: Viewer, page: number, r: unknown, key = "rect"): number[] {
  if (!Array.isArray(r)) throw new AgentError(`\`${key}\` must be [x0, y0, x1, y1] in points`);
  try {
    return rectToFractions(v.info.pages[page], r as number[]);
  } catch (e) {
    throw new AgentError(`\`${key}\`: ${(e as Error).message}`);
  }
}

/** Points `[[x, y], ...]` on page index `page`, as fractions. */
export function pointsFr(v: Viewer, page: number, pts: unknown, key: string): number[][] {
  if (!Array.isArray(pts)) throw new AgentError(`\`${key}\` must be a list of [x, y] points`);
  try {
    return toFractions(v.info.pages[page], pts as number[][]);
  } catch (e) {
    throw new AgentError(`\`${key}\`: ${(e as Error).message}`);
  }
}

/** Where `text` is on page index `page`: each match's boxes (one per line), as fractions. */
export const findText = (v: Viewer, page: number, query: string) =>
  invoke<number[][][]>("agent_find", { doc: v.info.doc, page, query });

/** The `occurrence`-th (from 1) match of `args.match` on the page, or every match with `all`. */
export async function matchRects(v: Viewer, page: number, args: Args): Promise<number[][][]> {
  const q = String(args.match ?? "");
  if (!q.trim()) throw new AgentError("`match` is empty");
  const found = await findText(v, page, q);
  if (!found.length) throw new AgentError(`"${q}" is not on page ${page + 1}; see page_text`);
  if (args.all === true) return found;
  const n = (args.occurrence as number) ?? 1;
  if (!Number.isInteger(n) || n < 1 || n > found.length)
    throw new AgentError(`\`occurrence\` ${n}: "${q}" is on page ${page + 1} ${found.length} time(s)`);
  return [found[n - 1]];
}

/** A colour `[r, g, b]` from 0 to 1, or the fallback. */
export function color(args: Args, key: string, fallback: number[]): number[] {
  const c = args[key];
  if (c === undefined || c === null) return fallback;
  if (!Array.isArray(c) || c.length !== 3 || !c.every((x) => typeof x === "number" && x >= 0 && x <= 1))
    throw new AgentError(`\`${key}\` must be [r, g, b] with each from 0 to 1`);
  return c as number[];
}

/** Margins of documents edits did not make (points): one inch on each side. */
export const DEFAULT_MARGIN = 72;

/**
 * An optional `center` (M14): "page" or "margins". Gives the left and right
 * edges to centre between on page index `page`, as page fractions: the
 * page's, or its margins (the document's own, from new_document, else
 * `DEFAULT_MARGIN`).
 */
export async function centerSpan(v: Viewer, page: number, a: Args): Promise<[number, number] | null> {
  const c = a.center;
  if (c === undefined || c === null) return null;
  if (c !== "page" && c !== "margins") throw new AgentError("`center` must be page or margins");
  if (c === "page") return [0, 1];
  return marginSpan(v.info.pages[page], await docMargins(v.info.doc), DEFAULT_MARGIN);
}

/** An optional `fit`: "grow" or "shrink" (M14). */
export function fitArg(a: Args, key = "fit"): Fit | undefined {
  const f = a[key];
  if (f === undefined || f === null) return undefined;
  if (f !== "grow" && f !== "shrink") throw new AgentError(`\`${key}\` must be grow or shrink`);
  return f;
}

/**
 * The entry of `list` whose text is `find` (agents, M14), picked by
 * `agent/find.rs` `pick_by_text`: an exact match (spaces and case aside)
 * wins, else the only one that contains it; with `occurrence` (from 1),
 * that one of all that contain it. Fails with why when none or several fit.
 */
export async function pickByText<T>(
  list: T[],
  textOf: (t: T) => string,
  idOf: (t: T) => string | number,
  find: string,
  what: string,
  occurrence?: number,
): Promise<T> {
  const candidates = list.map((t) => ({ id: idOf(t), text: textOf(t) }));
  const i = await invoke<number>("agent_pick_text", {
    list: candidates,
    find,
    what,
    occurrence: occurrence ?? null,
  });
  return list[i];
}

/** A failure's message: commands reject with a string, code with an Error. */
export const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));
