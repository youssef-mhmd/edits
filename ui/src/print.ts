// Printing. Pages are rendered by the engine at print resolution, turned
// into PNG images in a print-only container (#print-root, see app.css),
// and the WebView's print dialog prints them, one picture per sheet.
//
// With a layout (M26) the pictures are the sheets edits_craft::print laid
// out (an engine document with no tab), each on paper of its own size
// through a named @page rule. Without one (a file edits cannot lay out) each
// page is printed on its own, scaled to fit, as before.

import { Cancelled, type RenderSpec, type Transport } from "./api";
import type { Viewer } from "./viewer";

/** Papers the Print dialog offers (points, portrait; PdfCraft's sizes). */
export const PAPERS: { id: string; name: string; w: number; h: number }[] = [
  { id: "a4", name: "A4", w: 595.28, h: 841.89 },
  { id: "a3", name: "A3", w: 841.89, h: 1190.55 },
  { id: "a5", name: "A5", w: 419.53, h: 595.28 },
  { id: "letter", name: "Letter", w: 612, h: 792 },
  { id: "legal", name: "Legal", w: 612, h: 1008 },
  { id: "tabloid", name: "Tabloid", w: 792, h: 1224 },
];

/** Letter in the United States and Canada, A4 elsewhere. */
export function defaultPaper(): string {
  return /-(US|CA)$/i.test(navigator.language) ? "letter" : "a4";
}

/** The Print dialog's choices kept between jobs. */
export interface PrintPrefs {
  paper: string;
  size: "fit" | "actual" | "shrink" | "custom";
  scale: number;
  content: "document" | "document-and-markups" | "document-and-stamps" | "form-fields-only";
  binding: "left" | "right";
}

/** The engine's largest render side; bigger pages are printed at a lower resolution. */
const MAX_SIDE = 4096;
/** Below visible tiles, above previews and background work. */
const PRIO_PRINT = 900;
const RETRIES = 3;

/**
 * Parses "1-5, 8, 10-" into 0-based page indices, in order, without
 * repeats. Returns null if any part is not a page between 1 and `count`.
 */
export function parseRange(text: string, count: number): number[] | null {
  const out: number[] = [];
  const seen = new Set<number>();
  const parts = text
    .split(/[,،;]/)
    .map((p) => p.trim())
    .filter(Boolean);
  if (!parts.length) return null;
  for (const part of parts) {
    const m = /^(\d*)\s*[-–]\s*(\d*)$/.exec(part) ?? /^(\d+)$/.exec(part);
    if (!m) return null;
    const a = m[1] === "" ? 1 : Number(m[1]);
    const b = m.length > 2 ? (m[2] === "" ? count : Number(m[2])) : a;
    if (!(a >= 1 && b >= a && b <= count)) return null;
    for (let p = a; p <= b; p++) {
      if (!seen.has(p)) {
        seen.add(p);
        out.push(p - 1);
      }
    }
  }
  return out;
}

function printRoot(): HTMLDivElement {
  let root = document.getElementById("print-root") as HTMLDivElement | null;
  if (!root) {
    root = document.createElement("div");
    root.id = "print-root";
    document.body.append(root);
  }
  return root;
}

/** Removes the prepared pages and frees their images. */
export function clearPrint() {
  document.getElementById("print-pages")?.remove();
  const root = document.getElementById("print-root");
  if (!root) return;
  for (const img of root.querySelectorAll("img")) URL.revokeObjectURL(img.src);
  root.replaceChildren();
}

/** Renders `page` of engine document `doc` (`size` in points) at `dpi` as a canvas. */
export async function renderCanvas(
  transport: Transport,
  doc: number,
  page: number,
  size: { w: number; h: number },
  dpi: number,
  priority = PRIO_PRINT,
): Promise<HTMLCanvasElement> {
  let w = Math.max(1, Math.round((size.w / 72) * dpi));
  let h = Math.max(1, Math.round((size.h / 72) * dpi));
  const k = Math.min(1, MAX_SIDE / Math.max(w, h));
  w = Math.max(1, Math.floor(w * k));
  h = Math.max(1, Math.floor(h * k));
  const spec: RenderSpec = { doc, page, page_w: w, page_h: h, x: 0, y: 0, w, h, rotation: 0 };
  for (let attempt = 0; ; attempt++) {
    try {
      const t = await transport(spec, priority);
      const c = document.createElement("canvas");
      c.width = t.w;
      c.height = t.h;
      c.getContext("2d", { alpha: false })!.putImageData(new ImageData(t.rgba, t.w, t.h), 0, 0);
      t.release?.();
      return c;
    } catch (e) {
      // The viewer cancels renders it no longer needs; a print render can
      // be caught up in that. Ask again.
      if (!(e instanceof Cancelled) || attempt >= RETRIES) throw e;
    }
  }
}

async function renderPng(
  transport: Transport,
  doc: number,
  page: number,
  size: { w: number; h: number },
  dpi: number,
) {
  const c = await renderCanvas(transport, doc, page, size, dpi);
  const blob = await new Promise<Blob | null>((r) => c.toBlob(r, "image/png"));
  c.width = c.height = 0;
  if (!blob) throw new Error("could not encode the page");
  return blob;
}

/** One picture to print: a page of an engine document, and, for a sheet, its paper in points. */
interface Job {
  doc: number;
  page: number;
  size: { w: number; h: number };
  paper: boolean;
}

/** The @page rules for each paper size the sheets use. */
function pageRules(jobs: Job[]): Map<string, string> {
  const names = new Map<string, string>();
  for (const j of jobs) {
    if (!j.paper) continue;
    const key = `${j.size.w.toFixed(2)}pt ${j.size.h.toFixed(2)}pt`;
    if (!names.has(key)) names.set(key, `sheet${names.size}`);
  }
  return names;
}

function setPageStyle(names: Map<string, string>) {
  document.getElementById("print-pages")?.remove();
  if (!names.size) return;
  const style = document.createElement("style");
  style.id = "print-pages";
  style.textContent = [...names]
    .map(([size, name]) => `@page ${name} { size: ${size}; margin: 0; }`)
    .join("\n");
  document.head.append(style);
}

async function printJobs(
  transport: Transport,
  jobs: Job[],
  dpi: number,
  progress: (done: number) => void,
  cancelled: () => boolean,
): Promise<boolean> {
  clearPrint();
  const root = printRoot();
  const names = pageRules(jobs);
  // Two pictures in flight: one renders while the other is encoded.
  const render = (j: Job) => renderPng(transport, j.doc, j.page, j.size, dpi);
  let next: Promise<Blob> | null = jobs.length ? render(jobs[0]) : null;
  for (let i = 0; i < jobs.length; i++) {
    const blob = await next!;
    next = i + 1 < jobs.length ? render(jobs[i + 1]) : null;
    if (cancelled()) {
      await next?.catch(() => {});
      clearPrint();
      return false;
    }
    const sheet = document.createElement("div");
    const j = jobs[i];
    if (j.paper) {
      // A sheet fills its own paper exactly: no scaling by the browser.
      sheet.className = "sheet";
      sheet.style.setProperty("page", names.get(`${j.size.w.toFixed(2)}pt ${j.size.h.toFixed(2)}pt`)!);
      sheet.style.width = `${j.size.w}pt`;
      sheet.style.height = `${j.size.h}pt`;
    }
    const img = document.createElement("img");
    img.alt = "";
    img.src = URL.createObjectURL(blob);
    sheet.append(img);
    root.append(sheet);
    progress(i + 1);
  }
  setPageStyle(names);
  // Every image must be decoded before the print preview snapshots the page.
  await Promise.all([...root.querySelectorAll("img")].map((img) => img.decode().catch(() => {})));
  window.addEventListener("afterprint", clearPrint, { once: true });
  window.print();
  return true;
}

/** Prints the sheets of an engine document from `printLayout`, each on its own paper. */
export function printSheets(
  transport: Transport,
  doc: number,
  sheets: { w: number; h: number }[],
  dpi: number,
  progress: (done: number) => void,
  cancelled: () => boolean,
): Promise<boolean> {
  const jobs = sheets.map((s, page) => ({ doc, page, size: { w: s.w, h: s.h }, paper: true }));
  return printJobs(transport, jobs, dpi, progress, cancelled);
}

/**
 * Prepares `pages` of the viewer's document and opens the print dialog, one
 * page per sheet scaled to fit: the path for files edits cannot lay out.
 * `progress` is called after each page; `cancelled` is checked between pages.
 */
export function printPages(
  v: Viewer,
  transport: Transport,
  pages: number[],
  dpi: number,
  progress: (done: number) => void,
  cancelled: () => boolean,
): Promise<boolean> {
  const jobs = pages.map((page) => ({ doc: v.info.doc, page, size: v.info.pages[page], paper: false }));
  return printJobs(transport, jobs, dpi, progress, cancelled);
}
