import { open as pickFile, save as pickSavePath } from "@tauri-apps/plugin-dialog";
import { tick } from "svelte";
import {
  imagesToPdf,
  mergeFiles,
  newDocument,
  pagesCrop,
  pagesExport,
  pagesInsertBlank,
  pagesInsertImages,
  pagesInsertPdf,
  pagesSplit,
  type Changed,
  type OcrOptions,
} from "./api";
import type { DocOps } from "./docops.svelte";
import { t } from "./i18n.svelte";
import { toasts } from "./notices.svelte";
import type { InsertKind } from "./PageGrid.svelte";
import type { Part } from "./SplitDialog.svelte";
import { baseName, nameOf, normalizePath } from "./tabs";
import type { Tool, Viewer } from "./viewer";

const pdfFilter = [{ name: "PDF", extensions: ["pdf"] }];

/** What the organising view and the new-document commands need from the shell. */
export interface OrganizeShell {
  open(path: string): Promise<Viewer | null>;
  setTool(t: Tool): void;
  startOcr(pages: number[], options: OcrOptions, skipText: boolean): Promise<void>;
  ocrOptions(): OcrOptions;
}

/** Organising pages (`OrganizeView.svelte`), and making documents from pages, pictures and files. */
export class Organize {
  constructor(
    private ops: DocOps,
    private shell: OrganizeShell,
  ) {}

  picturesOpen = $state(false);
  newOpen = $state(false);
  // Organise pages: open dialogs, with the pages they act on.
  cropFor: number[] | null = $state(null);
  headerFor: number[] | null = $state(null);
  splitOpen = $state(false);
  mergeFiles_: string[] | null = $state(null);

  setOrganize = (on: boolean, page?: number) => {
    const tab = this.ops.active;
    if (!tab?.viewer || (on && this.ops.refuse(tab))) return;
    if (!on && page !== undefined) tab.viewer.navigate(page);
    this.ops.patchTab(tab.id, { organize: on });
    if (!on) void tick().then(() => this.ops.viewer?.scroller.focus());
  };

  /** Runs a page change on the active tab; errors show and are passed on. */
  pageEdit = async (fn: (doc: number) => Promise<Changed>): Promise<void> => {
    const tab = this.ops.active;
    if (!tab?.viewer || this.ops.queue.isSaving(tab.id)) return;
    let failed: unknown = null;
    await this.ops.runEdit(tab.id, async (doc) => {
      try {
        return await fn(doc);
      } catch (e) {
        failed = e;
        throw e;
      }
    });
    if (failed) throw failed;
  };

  insertPages = async (kind: InsertKind, at: number) => {
    const v = this.ops.viewer;
    if (!v) return;
    if (kind === "blank") {
      // The size of the page before (or after) it.
      const p = v.info.pages[Math.max(0, Math.min(at - 1, v.info.page_count - 1))];
      await this.pageEdit((doc) => pagesInsertBlank(doc, at, p.w, p.h, 1)).catch(() => {});
    } else if (kind === "images") {
      const r = await pickFile({
        multiple: true,
        filters: [{ name: t("tool.image"), extensions: ["png", "jpg", "jpeg"] }],
      });
      const paths = Array.isArray(r) ? r : typeof r === "string" ? [r] : [];
      if (paths.length) await this.pageEdit((doc) => pagesInsertImages(doc, at, paths)).catch(() => {});
    } else {
      const r = await pickFile({ multiple: true, filters: pdfFilter });
      const paths = Array.isArray(r) ? r : typeof r === "string" ? [r] : [];
      // Each file's pages after the previous file's.
      for (const p of paths.reverse())
        await this.pageEdit((doc) => pagesInsertPdf(doc, at, p)).catch(() => {});
    }
  };

  extractPages = async (pages: number[]) => {
    const tab = this.ops.active;
    const v = this.ops.viewer;
    if (!tab || !v || !pages.length) return;
    const sorted = [...pages].sort((a, b) => a - b);
    const label =
      sorted.length === 1 ? `${sorted[0] + 1}` : `${sorted[0] + 1}-${sorted[sorted.length - 1] + 1}`;
    const dir = tab.path.slice(0, tab.path.length - nameOf(tab.path).length);
    const target = await pickSavePath({
      defaultPath: `${dir}${baseName(tab.path)} (${t("org.pagesWord")} ${label}).pdf`,
      filters: pdfFilter,
    });
    if (!target) return;
    try {
      const out = await pagesExport(v.info.doc, sorted, normalizePath(target));
      toasts.notice = { text: t("org.extracted", { n: sorted.length, name: nameOf(out) }), path: out };
    } catch (e) {
      toasts.error = String(e);
    }
  };

  splitPages = async (parts: Part[]): Promise<string[] | null> => {
    const tab = this.ops.active;
    const v = this.ops.viewer;
    if (!tab || !v) return null;
    const folder = await pickFile({ directory: true, title: t("split.folder") });
    if (typeof folder !== "string") return null;
    const written = await pagesSplit(v.info.doc, parts, normalizePath(folder));
    toasts.notice = { text: t("split.done", { n: written.length }), path: written[0] ?? null };
    return written;
  };

  cropPages = async (pages: number[], margins: number[] | null) => {
    const v = this.ops.viewer;
    if (!v) return;
    const crops = pages.map((page) => {
      if (!margins) return { page, margins: null };
      const p = v.info.pages[page];
      const [l, tp, r, b] = margins;
      return { page, margins: [l / p.w, tp / p.h, r / p.w, b / p.h] };
    });
    await this.pageEdit((doc) => pagesCrop(doc, crops));
  };

  combine = async (paths: string[]): Promise<boolean> => {
    const first = paths[0];
    const dir = first.slice(0, first.length - nameOf(first).length);
    const target = await pickSavePath({
      defaultPath: `${dir}${t("merge.defaultName")}.pdf`,
      filters: pdfFilter,
    });
    if (!target) return false;
    const out = await mergeFiles(paths, normalizePath(target));
    await this.shell.open(out);
    return true;
  };

  /** Makes a new document of empty pages and opens it. */
  makeNew = async (size: number[], pages: number, margins: number[]): Promise<boolean> => {
    const target = await pickSavePath({ defaultPath: `${t("new.defaultName")}.pdf`, filters: pdfFilter });
    if (!target) return false;
    const out = await newDocument(normalizePath(target), size, pages, margins);
    const v = await this.shell.open(out);
    if (v) this.shell.setTool("itext");
    return true;
  };

  /** Makes a PDF of pictures, opens it, and recognises its text if asked. */
  makePictures = async (paths: string[], size: number[] | null, ocr: boolean): Promise<boolean> => {
    const first = paths[0];
    const dir = first.slice(0, first.length - nameOf(first).length);
    const target = await pickSavePath({
      defaultPath: `${dir}${t("pics.defaultName")}.pdf`,
      filters: pdfFilter,
    });
    if (!target) return false;
    const out = await imagesToPdf(paths, normalizePath(target), size);
    const v = await this.shell.open(out);
    if (ocr && v) {
      await tick();
      await this.shell.startOcr([...Array(v.pageCount).keys()], this.shell.ocrOptions(), false);
    }
    return true;
  };

  /** Files dropped on the document being organised go in at its end. */
  dropFiles = async (paths: string[]) => {
    const v = this.ops.viewer;
    if (!v) return;
    const at = v.info.page_count;
    const pdfs = paths.filter((p) => p.toLowerCase().endsWith(".pdf"));
    const pics = paths.filter((p) => /\.(png|jpe?g)$/i.test(p));
    if (pics.length) await this.pageEdit((doc) => pagesInsertImages(doc, at, pics)).catch(() => {});
    for (const p of pdfs.reverse()) await this.pageEdit((doc) => pagesInsertPdf(doc, at, p)).catch(() => {});
  };
}
