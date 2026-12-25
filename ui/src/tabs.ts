/**
 * What a tab holds (App.svelte keeps them in `$state.raw`, replaced through
 * `patchTab`, never changed in place), what each kind of tab can do, and
 * the path helpers the shell and agents share.
 */
import type { OutlineItem } from "./api";
import type { Compared } from "./compare";
import type { Viewer } from "./viewer";
import type { Writer } from "./writer/writer";

/**
 * A PDF; a Word document (M15), shown through a PDF laid out from it and
 * never marked up as a PDF; or a document being written (M9).
 */
export type TabKind = "pdf" | "docx" | "writer";

/** A comparison shown on a tab (M16). On screen only. */
export interface TabCompare {
  other: string;
  /** The other file's password, if it has one, so Swap can open it. */
  otherPw: string | null;
  side: "old" | "new";
  result: Compared;
  current: number;
}

export interface Tab {
  id: number;
  kind: TabKind;
  /** Empty for a document being written until it is saved. */
  path: string;
  name: string;
  /** PDF and Word tabs; null until the first page is laid out, and on writer tabs. */
  viewer: Viewer | null;
  outline: OutlineItem[] | null;
  /** Unsaved changes, and whether undo and redo have anything to do. */
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
  /** Showing the page grid (organise pages) instead of the document. */
  organize: boolean;
  /** Text being recognised: the run and how far it is. */
  ocr: { run: number; done: number; total: number } | null;
  /** The offer to recognise text on a page without any was shown or answered. */
  ocrOffered: boolean;
  /** Writer tabs only, once its editor is made. */
  writer: Writer | null;
  /**
   * A dynamic XFA form shown as its converted copy (M25): `path` stays the
   * original until the copy is saved somewhere; saving is always Save As.
   */
  xfa?: { original: string; copy: string; warnings: string[] } | null;
  compare?: TabCompare | null;
}

/**
 * What a tab can do:
 * - `pdfEdit`: mark up and change the PDF (annotations, text, pages, forms, OCR, measuring).
 * - `pdfDocument`: whole-file PDF work (protect, properties, clean, compress, redact,
 *   compare, sign, PDF/A and accessibility checks, data exchange, flatten).
 * - `export`: export pages as pictures, text or other formats.
 * - `print`, `find`: print, and search the text shown.
 * - `docxEdit`, `writerEdit`: the Word and writer tools.
 */
export type Capability = "pdfEdit" | "pdfDocument" | "export" | "print" | "find" | "docxEdit" | "writerEdit";

const CAN: Record<TabKind, readonly Capability[]> = {
  pdf: ["pdfEdit", "pdfDocument", "export", "print", "find"],
  docx: ["print", "find", "docxEdit"],
  writer: ["writerEdit"],
};

export function can(tab: Pick<Tab, "kind"> | null | undefined, cap: Capability): boolean {
  return !!tab && CAN[tab.kind].includes(cap);
}

/** A path's file name. */
export const nameOf = (path: string) => path.split(/[\\/]/).pop() ?? path;
/** A PDF's file name without `.pdf`, as files written from it are named. */
export const baseName = (path: string) => nameOf(path).replace(/\.pdf$/i, "");
/** Windows paths: the same file whatever the case. */
export const samePath = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
export const isWriterFile = (p: string) => /\.edoc$/i.test(p);

const onWindowsHost = typeof navigator !== "undefined" && navigator.userAgent.includes("Windows");

/** One spelling per file on Windows, so a file is never listed or opened twice. */
export const normalizePath = (p: string, onWindows = onWindowsHost) =>
  onWindows ? p.replace(/\//g, "\\") : p;

/** A tab's name without .pdf, and its file's folder: where its exports go unless the reader says otherwise. */
export function exportNames(tab: Pick<Tab, "path" | "name"> | null | undefined): {
  stem: string;
  dir: string;
} {
  const path = tab?.path ?? "";
  const name = tab?.name ?? "document";
  return { stem: name.replace(/\.pdf$/i, ""), dir: path.slice(0, path.length - nameOf(path).length) };
}
