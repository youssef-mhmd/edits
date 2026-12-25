// Calls into the Rust side.

import { Channel, type InvokeArgs, invoke as rawInvoke } from "@tauri-apps/api/core";
import type { Compared } from "./compare";

/** What kind of failure a command's error is (`src-tauri/src/error.rs`). */
export type ErrorCode =
  | "password_required"
  | "wrong_password"
  | "cancelled"
  | "not_pdf"
  | "signed"
  | "busy"
  | "not_found"
  | "invalid"
  | "io"
  | "internal"
  | "other";

/** A command's failure: `message` for the reader, `code` for the program.
 * `String(e)` gives the message, as when errors were plain strings. */
export class CmdError extends Error {
  constructor(
    readonly code: ErrorCode,
    message: string,
  ) {
    super(message);
    this.name = "CmdError";
  }
  toString() {
    return this.message;
  }
}

const isWireError = (e: unknown): e is { code: ErrorCode; message: string } =>
  typeof e === "object" &&
  e !== null &&
  typeof (e as { code?: unknown }).code === "string" &&
  typeof (e as { message?: unknown }).message === "string";

/** Runs a command; a `{ code, message }` failure is thrown as a `CmdError`. */
async function invoke<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  try {
    return await rawInvoke<T>(cmd, args);
  } catch (e) {
    throw isWireError(e) ? new CmdError(e.code, e.message) : e;
  }
}

/** The error's code, or null when it is not a `CmdError`. */
export const errCode = (e: unknown): ErrorCode | null => (e instanceof CmdError ? e.code : null);
/** The error's sentence for the reader. */
export const errMessage = (e: unknown): string => (e instanceof Error ? e.message : String(e));

export interface PageSize {
  w: number;
  h: number;
}

export interface DocInfo {
  doc: number;
  page_count: number;
  pages: PageSize[];
  /** Pages whose size could not be read; they show at a substitute size. */
  broken_pages: number[];
  open_us: number;
}

export interface RenderSpec {
  doc: number;
  page: number;
  page_w: number;
  page_h: number;
  x: number;
  y: number;
  w: number;
  h: number;
  /** View rotation, clockwise quarter turns (0 to 3). */
  rotation: number;
}

export interface Startup {
  file: string | null;
  bench: boolean;
  transport: "shm" | "protocol" | "ipc";
  main_unix_ms: number;
  setup_unix_ms: number;
}

export interface TileData {
  w: number;
  h: number;
  rgba: Uint8ClampedArray<ArrayBuffer>;
  renderUs: number;
  queuedUs: number;
  /** Request start until the pixels are in JS memory. */
  totalMs: number;
  /** Frees `rgba` early when it is borrowed (shared buffer). Do not use `rgba` after. */
  release?: () => void;
}

export const startup = () => invoke<Startup>("startup");
/** Opens `path`, or the file from the command line when `path` is null. */
export const openDoc = (path: string | null, password: string | null = null) =>
  invoke<DocInfo>("open_doc", { path, password });

/** True when an open failed because the file needs a (different) password. */
export const needsPassword = (e: unknown) => {
  const code = errCode(e);
  // Commands that still answer plain strings (compare) say it in words.
  if (code === null) return String(e).includes("needs a password");
  return code === "password_required" || code === "wrong_password";
};
export const closeDoc = (doc: number) => invoke<void>("close_doc", { doc });
export const setViewport = (doc: number, keep: [number, number][], keepWidths: number[]) =>
  invoke<number>("set_viewport", { doc, keep, keepWidths });
export const benchReport = (report: unknown) => invoke<void>("bench_report", { report });

/** Where a bookmark or link goes. Positions are page fractions, 0 = top. */
export type Target = { kind: "page"; page: number; y: number | null } | { kind: "uri"; uri: string };

export interface OutlineItem {
  title: string;
  target: Target | null;
  children: OutlineItem[];
}

export interface Link {
  /** [left, top, right, bottom] as fractions of the unrotated page. */
  rect: [number, number, number, number];
  target: Target;
}

export const outline = (doc: number) => invoke<OutlineItem[]>("outline", { doc });

/** Where an edited link or bookmark goes (M7): a page index and the top of the view (points), or a web address. */
export type EditTarget =
  | { type: "page"; page: number; top: number | null }
  | { type: "uri"; uri: string }
  | { type: "other"; what: string };

/** A link as it can be edited: its box in page fractions. */
export interface LinkView {
  id: string;
  rect: number[];
  target: EditTarget;
  edited: boolean;
}

export interface LinkChange {
  rect?: number[];
  target?: EditTarget;
  delete?: boolean;
}

export const linksPage = (doc: number, page: number) => invoke<LinkView[]>("links_page", { doc, page });
/** Changes link `id`, or adds one when `id` is null; returns the link's id. */
export const linkSet = (doc: number, page: number, id: string | null, change: LinkChange) =>
  invoke<WithId<string>>("link_set", { doc, page, id, change });

/** A change to the bookmarks; paths are indexes from the top level down. */
export type BookmarkOp =
  | { op: "add"; at: number[]; title: string; page: number; top: number | null }
  | { op: "rename"; path: number[]; title: string }
  | { op: "retarget"; path: number[]; page: number; top: number | null }
  | { op: "delete"; path: number[] }
  | { op: "move"; path: number[]; to: number[] };

export const bookmarkEdit = (doc: number, op: BookmarkOp) => invoke<Changed>("bookmark_edit", { doc, op });
export const pageLinks = (doc: number, page: number) => invoke<Link[]>("page_links", { doc, page });
export const loadState = () => invoke<unknown>("load_state");
export const saveState = (state: unknown) => invoke<void>("save_state", { state });

const tileBase = navigator.userAgent.includes("Windows") ? "http://tile.localhost" : "tile://localhost";

/** Thrown when the engine dropped the request because the view moved on. */
export class Cancelled extends Error {}

async function viaProtocol(s: RenderSpec, priority: number): Promise<TileData> {
  const t0 = performance.now();
  const url = `${tileBase}/${s.doc}/${s.page}/${s.page_w}/${s.page_h}/${s.x}/${s.y}/${s.w}/${s.h}/${s.rotation}?p=${priority}`;
  const res = await fetch(url);
  if (res.status === 409) throw new Cancelled();
  if (!res.ok) throw new Error(await res.text());
  const h = res.headers;
  return {
    w: Number(h.get("x-w")),
    h: Number(h.get("x-h")),
    rgba: new Uint8ClampedArray(await res.arrayBuffer()),
    renderUs: Number(h.get("x-render-us")),
    queuedUs: Number(h.get("x-queued-us")),
    totalMs: performance.now() - t0,
  };
}

async function viaIpc(spec: RenderSpec, priority: number): Promise<TileData> {
  const t0 = performance.now();
  let buf: ArrayBuffer;
  try {
    buf = await rawInvoke<ArrayBuffer>("render_tile_ipc", { spec, priority });
  } catch (e) {
    if (String(e) === "cancelled") throw new Cancelled();
    throw e;
  }
  const head = new Uint32Array(buf, 0, 4);
  return {
    w: head[0],
    h: head[1],
    renderUs: head[2],
    queuedUs: head[3],
    rgba: new Uint8ClampedArray(buf, 16),
    totalMs: performance.now() - t0,
  };
}

// WebView2 shared buffers: the tile arrives as a `sharedbufferreceived` event.
interface SharedBufferEvent extends Event {
  getBuffer(): ArrayBuffer;
  additionalData: { id: number; w: number; h: number; render_us: number; queued_us: number };
}
interface WebView2 {
  addEventListener(type: "sharedbufferreceived", cb: (e: SharedBufferEvent) => void): void;
  releaseBuffer(buf: ArrayBuffer): void;
}
const webview2 = (window as unknown as { chrome?: { webview?: WebView2 } }).chrome?.webview;
const pendingShm = new Map<number, { t0: number; resolve: (t: TileData) => void }>();
let nextShmId = 1;

webview2?.addEventListener("sharedbufferreceived", (e) => {
  const meta = e.additionalData;
  const p = pendingShm.get(meta.id);
  const buf = e.getBuffer();
  if (!p) {
    webview2.releaseBuffer(buf);
    return;
  }
  pendingShm.delete(meta.id);
  // Read straight from shared memory; the consumer calls release() after use.
  p.resolve({
    w: meta.w,
    h: meta.h,
    rgba: new Uint8ClampedArray(buf),
    release: () => webview2.releaseBuffer(buf),
    renderUs: meta.render_us,
    queuedUs: meta.queued_us,
    totalMs: performance.now() - p.t0,
  });
});

async function viaShm(spec: RenderSpec, priority: number): Promise<TileData> {
  const id = nextShmId++;
  const t0 = performance.now();
  const done = new Promise<TileData>((resolve) => pendingShm.set(id, { t0, resolve }));
  try {
    // The tile commands answer the engine's plain strings ("cancelled").
    await rawInvoke("render_tile_shm", { spec, priority, id });
  } catch (e) {
    pendingShm.delete(id);
    if (String(e) === "cancelled") throw new Cancelled();
    throw e;
  }
  return done;
}

export type Transport = (spec: RenderSpec, priority: number) => Promise<TileData>;

export const transports: Record<Startup["transport"], Transport> = {
  shm: webview2 ? viaShm : viaProtocol,
  protocol: viaProtocol,
  ipc: viaIpc,
};

// ------------------------------------------------------------------ text

export interface PageText {
  /** The page's characters in reading order, one UTF-16 unit each. */
  text: string;
  /** Four numbers per character: left, top, right, bottom as page fractions; zeros for inserted spaces and line breaks. */
  boxes: number[];
}

export const pageText = (doc: number, page: number) => invoke<PageText>("page_text", { doc, page });

export interface SearchOptions {
  match_case: boolean;
  whole_word: boolean;
  /** Ignore Arabic diacritics and tatweel. */
  ignore_diacritics: boolean;
  /** أ إ آ = ا, ى = ي, ة = ه, Persian ی ک, and Arabic-Indic digits = 0-9. */
  letter_variants: boolean;
}

export type SearchEvent =
  | { kind: "batch"; results: [number, [number, number][]][]; searched: number }
  | { kind: "done"; searched: number }
  | { kind: "error"; message: string };

/** Starts a search; events arrive on `onEvent`. Returns its id, for `cancelSearch`. */
export function search(
  doc: number,
  query: string,
  options: SearchOptions,
  startPage: number,
  pageCount: number,
  onEvent: (e: SearchEvent) => void,
): Promise<number> {
  const channel = new Channel<SearchEvent>();
  channel.onmessage = onEvent;
  return invoke<number>("search", {
    request: { doc, query, options, start_page: startPage, page_count: pageCount },
    onEvent: channel,
  });
}

export const cancelSearch = (id: number) => invoke<void>("cancel_search", { id });

// ---------------------------------------------------------------- editing

export type MarkupKind = "highlight" | "underline" | "strikeout" | "squiggly";

export interface EditStatus {
  dirty: boolean;
  can_undo: boolean;
  can_redo: boolean;
}

/** A change that names what it changed: an annotation's id, or a link's. */
export type WithId<T> = Changed & { id: T };

/** A change's result: the new undo state and the pages to draw again. */
export interface Changed {
  status: EditStatus;
  pages: number[];
  /** The new page list after pages were added, removed, moved, turned or cropped. */
  info: DocInfo | null;
  /** What a text box or an edited paragraph drew, when asked (agents, M14). */
  layout?: LayoutView;
  /** True when form fields or flattened state changed. */
  fields_changed?: boolean;
  /** True when bookmarks (outline) changed. */
  outline_changed?: boolean;
}

/** How text fitted its box (agents, M14): "grow" the box, "shrink" the text. */
export type Fit = "grow" | "shrink";

/** What was drawn (agents, M14); boxes in page fractions, sizes in points. */
export interface LayoutView {
  /** Left, top, right, bottom. */
  rect: number[];
  lines?: number;
  wrapped?: boolean;
  /** Tables: [row, column] from 1 of each cell whose text wrapped. */
  wrapped_cells?: number[][];
  overflow?: { width?: number; height?: number };
  grew?: { width?: number; height?: number };
  /** With fit "shrink": the text size used. */
  size?: number;
  /** Edited paragraphs: where new lines run over other content. */
  runs_over?: number[][];
}

export interface Saved {
  status: EditStatus;
  path: string;
  ms: number;
}

export const annotRemove = (doc: number, id: number) => invoke<Changed>("annot_remove", { doc, id });
export const editUndo = (doc: number) => invoke<Changed>("edit_undo", { doc });
export const editRedo = (doc: number) => invoke<Changed>("edit_redo", { doc });
/** Changes until `editGroupEnd` undo as one step; `keep` false takes them back for good (agents' batch, M14). */
export const editGroupBegin = (doc: number) => invoke<void>("edit_group_begin", { doc });
export const editGroupEnd = (doc: number, keep: boolean) => invoke<Changed>("edit_group_end", { doc, keep });
export const saveDoc = (doc: number, path: string | null = null) => invoke<Saved>("save_doc", { doc, path });
/** Writes the document as it is now to `path`; the tab stays on its own file, its changes unsaved (agents, M14). */
export const saveCopy = (doc: number, path: string) => invoke<Saved>("save_copy", { doc, path });

// ------------------------------------------------------------------ document (M10)
export interface Permissions {
  print: boolean;
  print_high: boolean;
  modify: boolean;
  copy: boolean;
  annotate: boolean;
  fill: boolean;
  assemble: boolean;
}
export interface SecurityInfo {
  encrypted: boolean;
  password: boolean;
  method: string;
  permissions: Permissions;
}
export type Protection =
  { kind: "remove" } | { kind: "set"; user: string; owner: string; permissions: Permissions };
export const securityInfo = (doc: number) => invoke<SecurityInfo>("security_info", { doc });
export const protectDoc = (
  doc: number,
  protection: Protection,
  path: string | null = null,
  allowBreakSignatures = false,
) => invoke<Saved>("protect_doc", { doc, path, protection, allowBreakSignatures });
/** What applying redaction marks took out. */
export interface Redacted {
  marks: number;
  pages: number[];
  glyphs: number;
  paths: number;
  images: number;
  annots: number;
  fields: number;
}
export const redactApply = (doc: number, path: string | null = null, allowBreakSignatures = false) =>
  invoke<Saved & { redacted: Redacted }>("redact_apply", { doc, path, allowBreakSignatures });
/** Title, author, subject and keywords: what a reader can change. */
export interface Properties {
  title: string;
  author: string;
  subject: string;
  keywords: string;
}
export interface DocProperties extends Properties {
  creator: string;
  producer: string;
  /** PDF dates (D:YYYYMMDDHHmmSS...). */
  created: string;
  modified: string;
  pages: number;
  size: number;
  encrypted: boolean;
}
export interface Clean {
  metadata: boolean;
  attachments: boolean;
  scripts: boolean;
  comments: boolean;
}
export interface HiddenData {
  metadata: boolean;
  attachments: number;
  scripts: number;
  comments: number;
}
export type Cleaned = { metadata: number; attachments: number; scripts: number; comments: number };
export const docProperties = (doc: number) => invoke<DocProperties>("doc_properties", { doc });
export const propsSet = (doc: number, props: Properties) => invoke<Changed>("props_set", { doc, props });
export const hiddenData = (doc: number) => invoke<HiddenData>("hidden_data", { doc });
export const cleanDoc = (
  doc: number,
  clean: Clean,
  path: string | null = null,
  allowBreakSignatures = false,
) => invoke<Saved & { cleaned: Cleaned }>("clean_doc", { doc, path, clean, allowBreakSignatures });
export type ExportFormat = "png" | "jpeg" | "txt" | "docx" | "html" | "rtf" | "md";
export interface ExportOptions {
  format: ExportFormat;
  /** Page indexes; empty for all. */
  pages: number[];
  dpi: number;
  quality: number;
}
export interface ExportProgress {
  doc: number;
  done: number;
  total: number;
}
/** Pictures go to `target` as a folder (files named after `stem`), document formats to `target` as a file. */
export const exportDoc = (doc: number, target: string, stem: string, options: ExportOptions) =>
  invoke<{ files: string[]; complete: boolean }>("export_doc", { doc, target, stem, options });
export const exportCancel = (doc: number) => invoke<void>("export_cancel", { doc });
/** Compares the open document `doc` with the older file (M16); progress as `compare-progress`. */
export const compareFiles = (doc: number, older: string, password: string | null) =>
  invoke<Compared>("compare_files", { doc, older, password });
export const compareCancel = (doc: number) => invoke<void>("compare_cancel", { doc });
export type CompressLevel = "lossless" | "balanced" | "small";
export interface Compressed {
  before: number;
  after: number;
  pictures: number;
  streams: number;
}
export const compressDoc = (
  doc: number,
  level: CompressLevel,
  path: string | null = null,
  allowBreakSignatures = false,
) => invoke<Saved & { compressed: Compressed }>("compress_doc", { doc, path, level, allowBreakSignatures });

// ------------------------------------------------- certificate signatures

export interface CertSignature {
  field: string;
  signed: boolean;
  read_only: boolean;
  page: number | null;
  rect: [number, number, number, number] | null;
  visible: boolean;
  signer: string | null;
  issuer: string | null;
  date: string | null;
  reason: string | null;
  location: string | null;
  status: "valid" | "unknown" | "invalid" | "unsigned";
  intact: boolean;
  whole: boolean;
  changes: string[];
  changes_allowed: boolean;
  certify: number | null;
  doc_timestamp: boolean;
  timestamp: boolean;
  revision: number;
  algorithm: string | null;
  details: string[];
}

export interface SignCertRequest {
  cert_path: string;
  password: string;
  field?: string | null;
  page?: number | null;
  rect?: [number, number, number, number] | null;
  reason?: string | null;
  location?: string | null;
  contact?: string | null;
  graphic_data?: string | null;
  graphic_path?: string | null;
  path?: string | null;
  certify?: number | null;
}

export interface SignSaved extends Saved {
  field: string;
  signer: string;
  left_out: boolean;
}

export const signaturesCheck = (doc: number) => invoke<CertSignature[]>("signatures_check", { doc });
export const docIsSigned = (doc: number) => invoke<boolean>("doc_is_signed", { doc });
export const signCertificate = (doc: number, request: SignCertRequest) =>
  invoke<SignSaved>("sign_certificate", { doc, request });

// ------------------------------------------------------------ PDF/A checks

export type PdfaLevel = "PDF/A-2b" | "PDF/A-3b";

export interface PdfaDeclared {
  pdfa: string | null;
  pdfua: number | null;
  output_intents: string[];
}

export interface PdfaIssue {
  clause: string;
  message: string;
  pattern: string;
  value: string | null;
  values: [string, string][];
  page: number | null;
  object: string | null;
  fixable: boolean;
}

export interface PdfaReport {
  level: PdfaLevel;
  passed: boolean;
  declared: PdfaDeclared;
  issues: PdfaIssue[];
}

export const pdfaCheck = (doc: number, level: PdfaLevel = "PDF/A-2b") =>
  invoke<PdfaReport>("pdfa_check", { doc, level });

// ---------------------------------------------------------- print layouts

/** How pages go on sheets (M26, `edits_craft::print::PrintOptions`). */
export interface PrintOptions {
  /** Source pages, 0-based, in print order. */
  pages: number[];
  /** Paper in points, portrait. */
  paper: [number, number];
  orientation: "auto" | "portrait" | "landscape";
  layout: "size" | "multiple" | "booklet" | "poster";
  size: "fit" | "actual" | "shrink" | "custom";
  /** Custom size and poster tiles, percent. */
  scale: number;
  per_sheet: number;
  cols?: number;
  rows?: number;
  order: "horizontal" | "horizontal-reversed" | "vertical" | "vertical-reversed" | "cut-stack";
  border: boolean;
  auto_rotate: boolean;
  subset: "both" | "front" | "back";
  binding: "left" | "right";
  creep: number;
  /** Poster overlap, points. */
  overlap: number;
  cut_marks: boolean;
  content: "document" | "document-and-markups" | "document-and-stamps" | "form-fields-only";
}
export interface PlacedPage {
  page: number;
  /** Display space (points, bottom-left origin) to sheet. */
  matrix: [number, number, number, number, number, number];
  clip: [number, number, number, number];
}
export interface PrintSheet {
  /** Points. */
  w: number;
  h: number;
  placed: PlacedPage[];
}
/** The sheets as an engine document with no tab: render its pages, then `printClose`. */
export const printLayout = (doc: number, options: PrintOptions) =>
  invoke<{ doc: number; sheets: PrintSheet[] }>("print_layout", { doc, options });
export const printClose = (doc: number) => invoke<void>("print_close", { doc });
export const printSave = (doc: number, options: PrintOptions, path: string) =>
  invoke<{ path: string; sheets: PrintSheet[] }>("print_save", { doc, options, path });

// --------------------------------------------------- accessibility checks

export type A11yStatus = "passed" | "failed" | "manual" | "skipped";

export interface A11yFinding {
  page: number | null;
  object: string | null;
  message: string;
  pattern: string;
  values: [string, string][];
}

export interface A11yRule {
  id: string;
  category: string;
  name: string;
  description: string;
  explanation: string;
  status: A11yStatus;
  fix: "language" | "title" | null;
  findings: A11yFinding[];
}

export interface A11yCategory {
  id: string;
  label: string;
  failed: number;
  manual: number;
  passed: number;
  skipped: number;
  rules: A11yRule[];
}

export interface A11yReport {
  passed: number;
  failed: number;
  manual: number;
  skipped: number;
  language: string | null;
  display_doc_title: boolean;
  categories: A11yCategory[];
}

export const a11yCheck = (doc: number) => invoke<A11yReport>("a11y_check", { doc });
export const a11yFixLanguage = (doc: number, lang: string) =>
  invoke<Changed>("a11y_fix_language", { doc, lang });
export const a11yFixTitle = (doc: number, title: string | null) =>
  invoke<Changed>("a11y_fix_title", { doc, title });
export const a11ySaveReport = (doc: number, path: string, lang: string) =>
  invoke<string>("a11y_save_report", { doc, path, lang });

// ------------------------------------------ comments/form data & audit (M22)

export type DataFormat = "xfdf" | "fdf" | "xml" | "csv" | "txt";

export interface ImportedData extends Changed {
  comments: number;
  fields: number;
  rejected: string[];
}

export interface AuditFinding {
  page: number;
  kind: "covered-text" | "unapplied-mark" | "hidden-under-white";
  rect: [number, number, number, number];
  covered_text: string;
}

export interface AuditReport {
  passed: boolean;
  covered_text: number;
  unapplied_marks: number;
  hidden_under_white: number;
  findings: AuditFinding[];
}

export const commentsExport = (doc: number, path: string) => invoke<string>("comments_export", { doc, path });
export const formDataExport = (doc: number, path: string, format: DataFormat, includeComments = false) =>
  invoke<string>("form_data_export", { doc, path, format, includeComments });
export const dataImport = (doc: number, path: string) => invoke<ImportedData>("data_import", { doc, path });
export const redactionAudit = (doc: number) => invoke<AuditReport>("redaction_audit", { doc });
export const hasRedactMarks = (doc: number) => invoke<boolean>("has_redact_marks", { doc });
export const userName = () => invoke<string>("user_name");
export const recoveryOffer = (doc: number) => invoke<number | null>("recovery_offer", { doc });
export const recoveryRestore = (doc: number) => invoke<Changed>("recovery_restore", { doc });
export const recoveryDiscard = (doc: number) => invoke<void>("recovery_discard", { doc });

// ------------------------------------------------------------------ forms

export type FieldValue =
  | { type: "text"; value: string }
  | { type: "state"; value: string | null }
  | { type: "choice"; value: string[] };

/** A form field; `boxes` are its widgets (page fractions: left, top, right, bottom). */
export interface FormField {
  id: [number, number];
  name: string;
  tooltip: string;
  /** "button": a push button with a script (M24). */
  kind: "text" | "check" | "radio" | "combo" | "list" | "button" | "other";
  read_only: boolean;
  required: boolean;
  multiline: boolean;
  password: boolean;
  comb: boolean;
  editable: boolean;
  multi_select: boolean;
  no_toggle_off: boolean;
  max_len: number | null;
  options: [string, string][];
  value: FieldValue;
  font_size: number;
  color: number[];
  align: number;
  boxes: { page: number; rect: number[]; on: string | null }[];
  /** What the field shows when its format changes the value (M24). */
  shown: string | null;
  /** It checks keys as they are typed (M24). */
  keystroke: boolean;
}

/** What form scripts showed, asked for, and their errors (each reported once), M24. */
export interface ScriptEffects {
  alerts: string[];
  requests: ({ type: "print" } | { type: "page"; value: number } | { type: "focus"; value: string })[];
  errors: string[];
}

/** A field commit, button press or open action with scripts (M24). */
export interface ScriptChanged extends Changed {
  /** False: the value was refused and nothing changed; `message` says why. */
  ok: boolean;
  message: string | null;
  fields: { id: [number, number]; value: FieldValue; shown: string | null }[];
  effects: ScriptEffects;
}

export const flattenDoc = (doc: number) => invoke<Changed>("flatten_doc", { doc });
/** Saved signatures: PNG data URLs. */
export const loadSignatures = () => invoke<string[]>("load_signatures");
export const saveSignatures = (list: string[]) => invoke<void>("save_signatures", { list });
export const pictureDataUrl = (path: string) => invoke<string>("picture_data_url", { path });
export const formFields = (doc: number) => invoke<FormField[]>("form_fields", { doc });
export const fieldSet = (doc: number, id: [number, number], value: FieldValue) =>
  invoke<Changed>("field_set", { doc, id, value });
/** Whether the document has form scripts and came from the internet (M24). */
/** A dynamic XFA form converted to a plain copy (M25): the copy's path and what laying it out gave. */
export interface XfaOpened {
  copy: string;
  pages: number;
  fields: number;
  warnings: string[];
}
/** Converts the open document if it is a dynamic XFA form; null for any other file. */
export const xfaOpen = (doc: number) => invoke<XfaOpened | null>("xfa_open", { doc });
export const formScripts = (doc: number) =>
  invoke<{ has_scripts: boolean; internet: boolean }>("form_scripts", { doc });
export const formScriptsAllow = (doc: number, yes: boolean) =>
  invoke<ScriptChanged>("form_scripts_allow", { doc, yes });
export const fieldKeystroke = (doc: number, id: [number, number], value: string, change: string) =>
  invoke<{ rc: boolean; change: string }>("field_keystroke", { doc, id, value, change });
/** Commits a field's value through its scripts (a plain fill when they may not run). */
export const fieldCommit = (doc: number, id: [number, number], value: FieldValue) =>
  invoke<ScriptChanged>("field_commit", { doc, id, value });
export const fieldButton = (doc: number, id: [number, number]) =>
  invoke<ScriptChanged>("field_button", { doc, id });

// ------------------------------------------------------------------ pages

export const pagesMove = (doc: number, pages: number[], before: number) =>
  invoke<Changed>("pages_move", { doc, pages, before });
export const pagesRotate = (doc: number, pages: number[], quarters: number) =>
  invoke<Changed>("pages_rotate", { doc, pages, quarters });
export const pagesDelete = (doc: number, pages: number[]) => invoke<Changed>("pages_delete", { doc, pages });
export const pagesDuplicate = (doc: number, pages: number[]) =>
  invoke<Changed>("pages_duplicate", { doc, pages });
export const pagesInsertBlank = (doc: number, at: number, w: number, h: number, count: number) =>
  invoke<Changed>("pages_insert_blank", { doc, at, w, h, count });
export const pagesInsertImages = (doc: number, at: number, paths: string[]) =>
  invoke<Changed>("pages_insert_images", { doc, at, paths });
export const pagesInsertPdf = (doc: number, at: number, path: string, pages: number[] | null = null) =>
  invoke<Changed>("pages_insert_pdf", { doc, at, path, pages });
/** Margins as fractions of the shown page (left, top, right, bottom); null removes the crop. */
export const pagesCrop = (doc: number, crops: { page: number; margins: number[] | null }[]) =>
  invoke<Changed>("pages_crop", { doc, crops });
/** Page numbers, headers, footers and a watermark; `{n}` and `{total}` are filled in per page. */
export interface Decor {
  header: [string, string, string];
  footer: [string, string, string];
  size: number;
  color: number[];
  /** From the page edge, in points. */
  margin: number;
  /** Added to a page's position (1 for the first page) to give {n}. */
  offset: number;
  arabic_digits: boolean;
  watermark: string;
  watermark_size: number;
  watermark_color: number[];
  watermark_opacity: number;
}
export const pagesDecorate = (doc: number, pages: number[], decor: Decor) =>
  invoke<Changed>("pages_decorate", { doc, pages, decor });
export const pagesUndecorate = (doc: number, pages: number[]) =>
  invoke<Changed>("pages_undecorate", { doc, pages });
export const pagesExport = (doc: number, pages: number[], path: string) =>
  invoke<string>("pages_export", { doc, pages, path });
export const pagesSplit = (doc: number, parts: { pages: number[]; name: string }[], folder: string) =>
  invoke<string[]>("pages_split", { doc, parts, folder });
export const mergeFiles = (paths: string[], target: string) =>
  invoke<string>("merge_files", { paths, target });
/** A new PDF of pictures, one per page; `size` in points, or null for pages the shape of each picture. */
export const imagesToPdf = (paths: string[], target: string, size: number[] | null) =>
  invoke<string>("images_to_pdf", { paths, target, size });

export type AnnotKind =
  | "highlight"
  | "underline"
  | "strikeout"
  | "squiggly"
  | "ink"
  | "line"
  | "polyline"
  | "polygon"
  | "square"
  | "circle"
  | "note"
  | "freetext"
  | "stamp"
  | "redact"
  | "other";

/** An annotation, geometry in page fractions (top-left origin, /Rotate applied). */
export interface AnnotView {
  id: number;
  page: number;
  kind: AnnotKind;
  subtype: string;
  /** Left, top, right, bottom. */
  rect: number[];
  line: number[] | null;
  color: number[];
  fill: number[] | null;
  opacity: number;
  width: number;
  arrow: boolean;
  contents: string;
  author: string;
  modified: string;
  font_size: number;
  label: string;
  picture: boolean;
  /** A measurement's kind (M23); its value is in `contents`. */
  measure?: MeasureKind | null;
}

/** What a measurement measures (M23). */
export type MeasureKind = "distance" | "perimeter" | "area";

/** A page's measurement scale (a viewport), its box in page fractions. */
export interface ScaleView {
  ratio: string;
  unit: string;
  name: string;
  rect: number[];
  /** Why the file's scale cannot be used, if it cannot. */
  unsupported?: string;
}

export interface MeasurePageInfo {
  /** The page's scales, the one that wins first. */
  scales: ScaleView[];
  snapping: "ready" | "loading" | "failed";
  snap_error?: string;
}

export interface MeasureReading {
  value: number;
  unit: string;
  label: string;
}

/** The pointer while measuring: where it is taken to be, and the reading so far. */
export interface MeasureTrack {
  at: number[];
  snap: "endpoint" | "midpoint" | "intersection" | "path" | null;
  reading: MeasureReading | null;
  ratio: string | null;
  no_scale: boolean;
  snapping: "ready" | "loading" | "failed";
}

export interface NewMeasurement {
  page: number;
  kind: MeasureKind;
  /** Page fractions. */
  points: number[][];
  color: number[];
  width?: number;
  author?: string;
  /** Measure in points on a page with no scale. */
  in_points?: boolean;
  note?: string;
}

/** A scale as typed ("1 cm = 1 m", "1:50"), or two points of `page` and their real distance. */
export interface ScaleSpec {
  text?: string;
  from?: number[];
  to?: number[];
  real?: string;
  page?: number;
  precision?: number;
}

export interface ScaleSet extends Changed {
  ratio: string;
  unit: string;
}

export interface MeasureListed {
  page: number;
  kind: MeasureKind;
  value: number;
  unit: string;
  label: string;
  ratio: string;
  /** Page fractions. */
  points: number[][];
  author: string;
}

export interface MeasureListing {
  measurements: MeasureListed[];
  unsupported: { page: number; reason: string }[];
  truncated: boolean;
}

export const measurePage = (doc: number, page: number) =>
  invoke<MeasurePageInfo>("measure_page", { doc, page });
export const measureEnd = (doc: number) => invoke<void>("measure_end", { doc });
export const measureTrack = (
  doc: number,
  page: number,
  kind: MeasureKind,
  points: number[][],
  at: number[],
  o: { snap: boolean; ortho: boolean; tolerance: number; inPoints: boolean },
) => invoke<MeasureTrack>("measure_track", { doc, page, kind, points, at, ...o });
export const measureAdd = (doc: number, m: NewMeasurement) =>
  invoke<WithId<number>>("measure_add", { doc, m });
export const measureSetScale = (doc: number, pages: number[], spec: ScaleSpec) =>
  invoke<ScaleSet>("measure_set_scale", { doc, pages, spec });
export const measureList = (doc: number) => invoke<MeasureListing>("measure_list", { doc });
export const measureRead = (
  doc: number,
  page: number,
  kind: MeasureKind,
  points: number[][],
  spec: ScaleSpec | null,
  inPoints: boolean,
) => invoke<MeasureReading & { ratio: string }>("measure_read", { doc, page, kind, points, spec, inPoints });

export interface NewAnnot {
  page: number;
  kind: AnnotKind;
  rects?: number[][];
  ink?: number[][][];
  line?: number[];
  rect?: number[];
  color: number[];
  fill?: number[] | null;
  opacity?: number;
  width?: number;
  arrow?: boolean;
  author?: string;
  contents?: string;
  font_size?: number;
  label?: string;
  image_path?: string;
  /** Or the picture itself as a data URL (signatures). */
  image_data?: string;
  /** Text boxes: "shrink" the text to fit the box, or "grow" the box. */
  fit?: Fit;
  /** Text boxes: answer with what was drawn (`layout`). */
  report?: boolean;
}

export interface AnnotStyle {
  color?: number[];
  fill?: number[] | null;
  width?: number;
  opacity?: number;
  contents?: string;
  font_size?: number;
}

export const annotsAll = (doc: number) => invoke<AnnotView[]>("annots_all", { doc });
export const annotsPage = (doc: number, page: number) => invoke<AnnotView[]>("annots_page", { doc, page });
export const annotAdd = (doc: number, annot: NewAnnot) => invoke<WithId<number>>("annot_add", { doc, annot });
export const annotMove = (doc: number, id: number, dx: number, dy: number) =>
  invoke<WithId<number>>("annot_move", { doc, id, dx, dy });
export const annotResize = (doc: number, id: number, rect: number[]) =>
  invoke<WithId<number>>("annot_resize", { doc, id, rect });
export const annotStyle = (doc: number, id: number, style: AnnotStyle) =>
  invoke<WithId<number>>("annot_style", { doc, id, style });

export interface OcrOptions {
  /** Keep diacritics (tashkeel). */
  diacritics: boolean;
  /** "keep" as printed, "western" 0-9, "arabic" Arabic-Indic. */
  digits: "keep" | "western" | "arabic";
  /** "auto" reads Arabic, and lines in English; or one script only. Missing in old settings: auto. */
  language?: OcrLanguage;
}

export type OcrLanguage = "auto" | "arabic" | "english";

/** Progress of a text recognition run (`ocr-progress` events). */
export interface OcrProgress {
  doc: number;
  run: number;
  done: number;
  /** Pages left alone because they already had text. */
  skipped: number;
  total: number;
  /** Pages whose text was just added. */
  pages: number[];
  status: EditStatus | null;
  finished: boolean;
  error: string | null;
}

export const ocrAvailable = () => invoke<boolean>("ocr_available");
/** True if the English models are installed (English and Auto need them). */
export const ocrEnglishAvailable = () => invoke<boolean>("ocr_english_available");
export const ocrStart = (
  doc: number,
  pages: number[],
  first: number[],
  options: OcrOptions,
  skipText: boolean,
) => invoke<number>("ocr_start", { doc, pages, first, options, skipText });
export const ocrFirst = (doc: number, pages: number[]) => invoke<void>("ocr_first", { doc, pages });
export const ocrCancel = (doc: number) => invoke<void>("ocr_cancel", { doc });
export const ocrRegion = (doc: number, page: number, rect: number[], options: OcrOptions) =>
  invoke<string>("ocr_region", { doc, page, rect, options });

// ------------------------------------------------------------ page items

export interface TextStyle {
  /** Font family; empty for the bundled IBM Plex Sans Arabic. */
  font: string;
  bold: boolean;
  italic: boolean;
  size: number;
  color: number[];
  align: "start" | "left" | "center" | "right";
  /** null: from the text; true: right to left. */
  rtl: boolean | null;
  line_height: number;
}

export interface TableData {
  widths: number[];
  heights: number[];
  cells: string[][];
  style: TextStyle;
  rtl: boolean;
  border: number[];
  border_width: number;
  header: number[] | null;
  padding: number;
}

export type ItemKind =
  | {
      type: "text";
      text: string;
      style: TextStyle;
      fill: number[] | null;
      border: number[] | null;
      border_width: number;
      padding: number;
    }
  | { type: "image"; image: number }
  | { type: "shape"; ellipse: boolean; stroke: number[] | null; width: number; fill: number[] | null }
  | { type: "line"; flip: boolean; reverse: boolean; color: number[]; width: number; arrow: boolean }
  | ({ type: "table" } & TableData);

/** A page item: text box, picture, shape, line or table, placed as page content. */
export interface ItemView {
  /** 0 for a new item. */
  id: number;
  /** Left, top, right, bottom in page fractions. */
  rect: number[];
  group: number | null;
  kind: ItemKind;
  /** Pictures: their size in pixels. */
  pixels?: [number, number] | null;
  /** Sent: how text that does not fit is fitted (agents). */
  fit?: Fit;
  /** Sent: report what this item drew (`layout`). */
  report?: boolean;
  /** Given back by `itemsSet` with `report`: what the item drew. */
  layout?: LayoutView;
}

export interface ItemsChanged extends Changed {
  items: ItemView[];
}

/** A paragraph already on a page (M7): geometry in page fractions, sizes in points. */
export interface ParagraphView {
  id: string;
  text: string;
  rect: [number, number, number, number];
  size: number;
  spacing: number;
  /** First-line indent, as a fraction of the page width. */
  indent: number;
  align: "left" | "right" | "center" | "justify";
  color: number[];
  family: string;
  bold: boolean;
  italic: boolean;
  /** Why it cannot be edited; null when it can. */
  refused: "form" | "invisible" | "rtl" | "turned" | "unknown" | "edited" | null;
  /** The font the file uses, and when it is not installed, what is used instead. */
  pdf_font: string;
  substitute: string | null;
  /** The characters the file's own font can draw (text made only of these is set in it). */
  own_chars: string | null;
  /** Right to left: the file's own font sets the words whose letter forms the page shows. */
  own_words: boolean;
  /** Its spans hold more than one look. */
  mixed: boolean;
  /** The paragraph reads right to left. */
  rtl: boolean;
  /** Recognised text on a scanned page: corrected by covering the line and writing it again. */
  scan: boolean;
  edited: boolean;
  /** Its lines, first first. */
  lines: LineView[];
  /** Positions in `lines` (from 1) where the join to the line before is unsure. */
  unsure: number[];
  /** The text's looks (UTF-16 offsets into `text`). */
  spans: SpanView[];
}

/** A fill colour as the file set it: its colour space and operands. */
export interface LookPaint {
  space: string;
  args: number[];
}
/** How a piece of text looks (as Rust's `RunLook`). */
export interface RunLook {
  /** The font the file used. */
  pdf_font: string;
  /** A glyph drawn in that font (content stream, operator, glyph). */
  own: [number, number, number] | null;
  /** The installed family the text is set in, and its style. */
  family: string;
  bold: boolean;
  italic: boolean;
  size: number;
  /** RGB, 0 to 1. */
  color: [number, number, number];
  /** The colour as the file set it; null: `color` as RGB. */
  paint: LookPaint | null;
  /** Points above the line's baseline. */
  rise: number;
  /** Horizontal scaling (1 is none). */
  h_scale: number;
  /** Underlined (left out when not). */
  underline?: boolean;
  /** The face and colour the file drew it in (left out for looks not read from the file). */
  file?: FileLook | null;
}
/** What a look read from the file had (as Rust's `FileLook`). */
export interface FileLook {
  own: [number, number, number] | null;
  family: string;
  bold: boolean;
  italic: boolean;
  color: [number, number, number];
  paint: LookPaint | null;
}
/** A piece of a paragraph's text with one look: UTF-16 offsets. */
export interface SpanView {
  start: number;
  end: number;
  look: RunLook;
}

/** One line of a paragraph: its key (as for a split) and its box in page fractions. */
export interface LineView {
  key: string;
  rect: [number, number, number, number];
}

/** Corrects a recognised line on a scan (covered, then written again). */
export const scanSet = (doc: number, page: number, id: string, text: string) =>
  invoke<Changed>("scan_set", { doc, page, id, text });
export const paragraphsPage = (doc: number, page: number) =>
  invoke<ParagraphView[]>("paragraphs_page", { doc, page });
/** A change of a paragraph's look; fields left out stay as they are. */
export interface ParaStylePatch {
  family?: string;
  bold?: boolean;
  italic?: boolean;
  size?: number;
  color?: number[];
  align?: ParagraphView["align"];
  /** Superscript, subscript or neither: size and rise from the paragraph's size. */
  script?: "super" | "sub" | "none";
  /** Underlined or not: a look of the text only, never the paragraph's style. */
  underline?: boolean;
}
/** New text, a new look, or both (one undo step). With `range` (UTF-16
 * start and end in the new text) the look changes only there; alignment
 * is always the paragraph's. */
export const paragraphSet = (
  doc: number,
  page: number,
  id: string,
  text: string | null,
  style: ParaStylePatch | null = null,
  range: [number, number] | null = null,
  report = false,
  /** Moves the whole paragraph by [dx, dy] in page fractions (agents, M14). */
  shift: [number, number] | null = null,
  /** Centres it between these left and right edges, page fractions (agents, M14). */
  center: [number, number] | null = null,
) => invoke<Changed>("paragraph_set", { doc, page, id, text, style, range, report, shift, center });
/** One change of the open paragraph: its whole new text, then a format of
 * a range of it (UTF-16). A format over all of the text changes the whole
 * block; one with `start == end` sets the look of text typed there (an
 * empty patch: a caret move, which clears it). `caret` is where the caret
 * is after the change, when known. */
export interface LiveStep {
  text: string;
  format?: { start: number; end: number; patch: ParaStylePatch };
  caret?: number;
}
/** Letters of new text set in another face than the paragraph's own. */
export interface Substitution {
  family: string;
  chars: string;
}
/** A line's caret stops, user space. `clusters` are `[start, end, x0, x1,
 * level]` in visual order; offsets are UTF-16 code units. */
export interface CaretLine {
  top: number;
  bottom: number;
  x: number;
  start: number;
  end: number;
  clusters: number[][];
}
export interface Caret {
  rtl: boolean;
  lines: CaretLine[];
}
/** A paragraph opened for typing; `to_frac` maps user space to page fractions. */
export interface LiveOpen {
  changed: Changed;
  text: string;
  rtl: boolean;
  to_frac: number[];
}
/** The open paragraph laid out: `area` is x, y, w, h device px (w 0: nothing
 * drawn), `over` page fractions (left, top, right, bottom). */
export interface LiveView {
  /** x, y, w, h device px within `page`. */
  area: number[];
  /** The page size the snippet was drawn for (smaller than the view's at
   * high zoom: the canvas stretches it). */
  page: number[];
  caret: Caret;
  over: number[][];
  subs: Substitution[];
  /** The text's looks (UTF-16 offsets). */
  spans: SpanView[];
  msg: number;
  set_ms: number;
  render_ms: number;
  /** The snippet could not be drawn: keep the last one. */
  render_failed: boolean;
  /** The `seq` the request was sent with. */
  seq: number;
}
/** A paragraph command that failed; `changed` (when not null) names pages
 * the failure still drew again (a block closed). */
export class ParaFailed extends Error {
  constructor(
    message: string,
    readonly changed: Changed | null,
  ) {
    super(message);
  }
  toString() {
    return this.message;
  }
}
/** Runs a paragraph command; on failure, `redraw` gets the pages it still
 * changed before the error is thrown. */
async function para<T>(
  cmd: string,
  args: Record<string, unknown>,
  redraw?: (c: Changed) => void,
): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    const err = e as { message?: string; changed?: Changed | null } | string;
    if (typeof err === "string") throw new ParaFailed(err, null);
    const changed = err.changed ?? null;
    if (changed && redraw) redraw(changed);
    throw new ParaFailed(err.message ?? String(e), changed);
  }
}
/** Opens a paragraph for typing: its page is drawn without it (no undo step). */
export const paraOpen = (doc: number, page: number, id: string, redraw?: (c: Changed) => void) =>
  para<LiveOpen>("para_open", { doc, page, id }, redraw);
/** Applies `steps` to the open block in order and lays it out (no steps:
 * as it is); its pixels come as a shared buffer (`tile`, null when nothing
 * is drawn). `seq` comes back in the view. */
export async function paraLive(
  doc: number,
  steps: LiveStep[],
  pageW: number,
  pageH: number,
  seq: number,
): Promise<{ view: LiveView; tile: Promise<TileData> | null }> {
  const t0 = performance.now();
  const msg = webview2 ? nextShmId++ : 0;
  const done = msg ? new Promise<TileData>((resolve) => pendingShm.set(msg, { t0, resolve })) : null;
  let view: LiveView;
  try {
    view = await invoke<LiveView>("para_live", { doc, steps, pageW, pageH, msg, seq });
  } catch (e) {
    if (msg) pendingShm.delete(msg);
    throw e;
  }
  if (view.msg === 0) {
    if (msg) pendingShm.delete(msg);
    return { view, tile: null };
  }
  return { view, tile: done };
}
/** Applies `steps` to the open paragraph and closes it; one undo step. A
 * refused commit still closes it: `redraw` gets its page. */
export const paraCommit = (doc: number, steps: LiveStep[], redraw?: (c: Changed) => void) =>
  para<Changed>("para_commit", { doc, steps }, redraw);
/** Closes the open paragraph without a change. */
export const paraCancel = (doc: number) => invoke<Changed>("para_cancel", { doc });
/** Starts a new paragraph at a line (one undo step). */
export const paragraphSplit = (doc: number, page: number, line: string) =>
  invoke<Changed>("paragraph_split", { doc, page, line });
/** Joins paragraph `lower` to paragraph `upper` above it (one undo step). */
export const paragraphJoin = (doc: number, page: number, upper: string, lower: string) =>
  invoke<Changed>("paragraph_join", { doc, page, upper, lower });

/** A picture, form object or path on a page (M7), its box in page fractions. */
export interface ObjectView {
  id: string;
  kind: "image" | "form" | "path";
  rect: number[];
  /** Why it cannot be changed; null when it can. */
  refused: "clip" | null;
  edited: boolean;
}

export type ObjectChange =
  { type: "place"; rect: number[] } | { type: "delete" } | { type: "replace"; picture: number };

export const objectsPage = (doc: number, page: number) => invoke<ObjectView[]>("objects_page", { doc, page });
export const objectSet = (doc: number, page: number, id: string, change: ObjectChange) =>
  invoke<Changed>("object_set", { doc, page, id, change });

export const itemsPage = (doc: number, page: number) => invoke<ItemView[]>("items_page", { doc, page });
/** With `report`, each item gives back what it drew (`layout`). */
export const itemsSet = (doc: number, page: number, items: ItemView[], report = false) =>
  invoke<ItemsChanged>("items_set", { doc, page, items, report });
/** Gives one item a new box (fractions), keeping its contents and the other items, or deletes it (agents, M14). */
export const itemSet = (
  doc: number,
  page: number,
  id: number,
  rect: number[] | null,
  fit: Fit | null = null,
  del = false,
) => invoke<ItemsChanged>("item_set", { doc, page, id, rect, fit, delete: del });
export const itemPicture = (doc: number, path: string) =>
  invoke<{ image: number; pixels: [number, number] }>("item_picture", { doc, path });
/** Installed fonts text can be set in: [family, has Arabic]. */
export const fontFamilies = () => invoke<[string, boolean][]>("font_families");
/** Writes a new document of empty pages; `size` and `margins` in points. */
export const newDocument = (target: string, size: number[], pages: number, margins: number[]) =>
  invoke<string>("new_document", { target, size, pages, margins });
export const docMargins = (doc: number) => invoke<number[] | null>("doc_margins", { doc });

// The document writer (M9). The editor keeps the document; Rust keeps its
// pictures and last layout.

export type WriterAlign = "start" | "left" | "center" | "right" | "justify";

export interface Band {
  left: string;
  center: string;
  right: string;
}

/** Page setup and default text; lengths in millimetres, sizes in points. */
export interface WriterSetup {
  page: [number, number];
  margins: [number, number, number, number];
  font: string;
  arabic_font: string;
  size: number;
  line_spacing: number;
  header: Band;
  footer: Band;
  title_page: boolean;
  number_headings: boolean;
  title: string;
}

export interface WriterPicture {
  key: string;
  name: string;
  url: string;
  w: number;
  h: number;
}

export interface WriterOpened {
  id: number;
  setup: WriterSetup;
  content: unknown;
  pictures: WriterPicture[];
}

export interface WriterLayout {
  pages: { w: number; h: number; hash: string }[];
  /** Per top-level block: [page, y in points], or null. */
  blocks: ([number, number] | null)[];
  warnings: string[];
  ms: number;
}

export const writerNew = () => invoke<WriterOpened>("writer_new");
export const writerOpen = (path: string) => invoke<WriterOpened>("writer_open", { path });
export const writerClose = (id: number) => invoke<void>("writer_close", { id });
export const writerLayout = (id: number, setup: WriterSetup, content: unknown) =>
  invoke<WriterLayout>("writer_layout", { id, setup, content });
export const writerPicture = (id: number, path: string) =>
  invoke<WriterPicture>("writer_picture", { id, path });
export const writerPictureData = (id: number, url: string) =>
  invoke<WriterPicture>("writer_picture_data", { id, url });
export const writerSave = (id: number, path: string, setup: WriterSetup, content: unknown) =>
  invoke<string>("writer_save", { id, path, setup, content });
export const writerExport = (id: number, path: string, setup: WriterSetup, content: unknown) =>
  invoke<string>("writer_export", { id, path, setup, content });

/** Draws page `page` of the last layout at `scale` pixels a point. */
export async function writerPage(id: number, page: number, scale: number): Promise<TileData> {
  const t0 = performance.now();
  if (webview2) {
    const msg = nextShmId++;
    const done = new Promise<TileData>((resolve) => pendingShm.set(msg, { t0, resolve }));
    try {
      await invoke("writer_page", { id, page, scale, msg });
    } catch (e) {
      pendingShm.delete(msg);
      throw e;
    }
    return done;
  }
  const buf = await invoke<ArrayBuffer>("writer_page", { id, page, scale, msg: null });
  const head = new Uint32Array(buf, 0, 4);
  return {
    w: head[0],
    h: head[1],
    renderUs: head[2],
    queuedUs: 0,
    rgba: new Uint8ClampedArray(buf, 16),
    totalMs: performance.now() - t0,
  };
}

// Word documents (M15): a .docx shown through a PDF that WordCraft lays out.
export interface DocxStatus {
  path: string;
  dirty: boolean;
  can_undo: boolean;
  can_redo: boolean;
  pages: number;
}
export interface DocxOpened {
  info: DocInfo;
  status: DocxStatus;
}
/** What a change answers: its result, the new view's pages when the document changed, and the status. */
export interface DocxAnswer<R> {
  result: R;
  info?: DocInfo;
  status: DocxStatus;
}
export interface DocxPara {
  id: string;
  text: string;
  style?: string;
  in_table: boolean;
}
export interface DocxField {
  name: string;
  kind: string;
  value: string;
  choices?: string[];
  locked?: boolean;
}
export const isDocxFile = (p: string) => /\.docx$/i.test(p);
export const docxOpen = (path: string, password: string | null) =>
  invoke<DocxOpened>("docx_open", { path, password });
export const docxStatus = (doc: number) => invoke<DocxStatus>("docx_status", { doc });
/** Page sizes for agents' `open` (M14): `agent/host.rs` `page_sizes`, shared with silent documents. */
export const agentPageSizes = (doc: number) =>
  invoke<{
    page_size: { width: number; height: number } | null;
    sizes_vary: boolean;
    page_sizes?: { pages: string; width: number; height: number }[];
  }>("agent_page_sizes", { doc });
/** The Word document's paragraphs; with `find`, those with that text (as agents' `find` compares it). */
export const docxParagraphs = (doc: number, find?: string) =>
  invoke<DocxPara[]>("docx_paragraphs", { doc, find: find ?? null });
/** Gives paragraph `id` new text; null removes it. */
export const docxSet = (doc: number, id: string, text: string | null) =>
  invoke<DocxAnswer<null>>("docx_set", { doc, id, text });
export const docxReplace = (
  doc: number,
  find: string,
  replaceWith: string,
  all: boolean,
  matchCase: boolean,
) => invoke<DocxAnswer<number>>("docx_replace", { doc, find, with: replaceWith, all, matchCase });
export const docxFields = (doc: number) => invoke<DocxField[]>("docx_fields", { doc });
/** Fills fields, `[name, value]` each, as one undo step. */
export const docxFieldSet = (doc: number, values: [string, string][]) =>
  invoke<DocxAnswer<null>>("docx_field_set", { doc, values });
export const docxUndo = (doc: number) => invoke<DocxAnswer<boolean>>("docx_undo", { doc });
export const docxRedo = (doc: number) => invoke<DocxAnswer<boolean>>("docx_redo", { doc });
/**
 * Saves the .docx (to `path`, or its own file), or with `pdf` the view as a
 * PDF to `path`; with `copy` a .docx copy, the tab staying on its own file.
 */
export const docxSave = (doc: number, path: string | null, pdf: boolean, copy = false) =>
  invoke<DocxStatus>("docx_save", { doc, path, pdf, copy });
export const docxClose = (doc: number) => invoke<void>("docx_close", { doc });
