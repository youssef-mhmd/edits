/** Agent tools for text recognition and the Document tab: redact, protect, properties, clean, compress, export (M12). */
import { listen } from "@tauri-apps/api/event";
import {
  annotAdd,
  cleanDoc,
  commentsExport,
  compressDoc,
  dataImport,
  docProperties,
  exportDoc,
  formDataExport,
  loadSignatures,
  propsSet,
  protectDoc,
  redactApply,
  signCertificate,
  type CompressLevel,
  type DataFormat,
  type ExportFormat,
  type ExportProgress,
  type OcrLanguage,
  type OcrOptions,
  type OcrProgress,
  type Permissions,
} from "./api";
import { pagesArg } from "./agent-pages";
import {
  AgentError,
  checkOverwrite,
  matchRects,
  pageIndex,
  pathArg,
  rectFr,
  status,
  viewerOf,
  type AgentHost,
  type Args,
  type Handler,
} from "./agent-util";

const ALLOW: Permissions = {
  print: true,
  print_high: true,
  modify: true,
  copy: true,
  annotate: true,
  fill: true,
  assemble: true,
};

/** A whole-file rewrite goes to `path` (checked) or over the tab's own file. */
async function target(a: Args, own: string): Promise<string | null> {
  if (typeof a.path !== "string") return null;
  const p = pathArg(a);
  await checkOverwrite(a, p, own);
  return p;
}

export function documentTabTools(h: AgentHost): Record<string, Handler> {
  return {
    ocr: async (a, ctx) => {
      const { tab, v } = viewerOf(h, a);
      if (!h.ocrInstalled())
        throw new AgentError("text recognition is not installed (the OCR models are missing)");
      const pages = pagesArg(v, a, "pages", true);
      const options: Partial<OcrOptions> = {};
      if (typeof a.diacritics === "boolean") options.diacritics = a.diacritics;
      if (a.digits === "keep" || a.digits === "western" || a.digits === "arabic") options.digits = a.digits;
      // The tool's own default, whatever the reader chose in the dialog.
      const language: OcrLanguage = a.language === "arabic" || a.language === "english" ? a.language : "auto";
      options.language = language;
      const doc = v.info.doc;
      let run = -1;
      const early: OcrProgress[] = [];
      let finish: (p: OcrProgress | null) => void = () => {};
      const ended = new Promise<OcrProgress | null>((res) => (finish = res));
      const take = (p: OcrProgress) => {
        if (p.run !== run) return;
        ctx.progress(p.done, p.total, `page ${p.done} of ${p.total}`);
        if (p.finished) finish(p);
      };
      const off = await listen<OcrProgress>("ocr-progress", (e) => {
        if (e.payload.doc !== doc) return;
        if (run < 0) early.push(e.payload);
        else take(e.payload);
      });
      // A cancelled run sends nothing more: notice the tab stopping or closing.
      const watch = setInterval(() => {
        const t = h.tabs().find((x) => x.id === tab.id);
        if (run >= 0 && (!t || !t.ocr || t.ocr.run !== run)) finish(null);
      }, 500);
      try {
        run = await h.ocrStart(tab.id, pages, options, a.skip_text !== false);
        early.forEach(take);
        const p = await ended;
        if (!p) throw new AgentError("text recognition was cancelled");
        if (p.error) throw new AgentError(p.error);
        const t = h.tabs().find((x) => x.id === tab.id);
        return {
          pages_done: p.done - p.skipped,
          language,
          skipped: p.skipped,
          ...(t ? { dirty: t.dirty, can_undo: t.canUndo, can_redo: t.canRedo } : {}),
        };
      } finally {
        clearInterval(watch);
        off();
      }
    },
    ocr_status: async (a) => {
      const { tab } = viewerOf(h, a);
      const o = tab.ocr;
      return o ? { running: true, done: o.done, total: o.total } : { running: false };
    },
    ocr_cancel: async (a) => {
      const { tab } = viewerOf(h, a);
      h.ocrStop(tab.id);
      return { running: false };
    },
    redact: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const out: Record<string, unknown> = {};
      if (a.mark === undefined && a.apply !== true)
        throw new AgentError("give `mark` ({page, match} or {page, rect}) and/or `apply: true`");
      if (a.mark !== undefined) {
        const m = a.mark as Args;
        if (!m || typeof m !== "object") throw new AgentError("`mark` must be {page, match} or {page, rect}");
        const page = pageIndex(v, m);
        let rects: number[][];
        if (m.rect !== undefined) rects = [rectFr(v, page, m.rect, "mark.rect")];
        else if (m.match !== undefined) rects = (await matchRects(v, page, m)).flat();
        else throw new AgentError("`mark` needs `match` (text on the page) or `rect`");
        const ids: number[] = [];
        for (const rect of rects) {
          const c = await h.edit(tab.id, (doc) =>
            annotAdd(doc, { page, kind: "redact", rect, color: [1, 0, 0], width: 1.5, author: h.author() }),
          );
          if (c.id !== null) ids.push(c.id);
        }
        out.marks = ids;
      }
      if (a.apply === true) {
        const path = await target(a, tab.path);
        const allowBreak = a.break_signatures === true;
        const r = await h.rewrite(tab.id, (doc) => redactApply(doc, path, allowBreak));
        out.path = r.path;
        out.redacted = r.redacted;
      }
      const t = h.tabs().find((x) => x.id === tab.id)!;
      return { ...out, dirty: t.dirty, can_undo: t.canUndo, can_redo: t.canRedo };
    },
    protect: async (a) => {
      const { tab } = viewerOf(h, a);
      const path = await target(a, tab.path);
      const allowBreak = a.break_signatures === true;
      if (a.remove === true) {
        const r = await h.rewrite(tab.id, (doc) => protectDoc(doc, { kind: "remove" }, path, allowBreak));
        return { path: r.path, protected: false };
      }
      const user = typeof a.user_password === "string" ? a.user_password : "";
      const owner = typeof a.owner_password === "string" ? a.owner_password : "";
      if (!user && !owner)
        throw new AgentError("give `user_password` and/or `owner_password`, or `remove: true`");
      const p = (
        a.permissions && typeof a.permissions === "object" ? a.permissions : {}
      ) as Partial<Permissions>;
      const permissions = { ...ALLOW, ...p };
      const r = await h.rewrite(tab.id, (doc) =>
        protectDoc(doc, { kind: "set", user, owner: owner || user, permissions }, path, allowBreak),
      );
      return { path: r.path, protected: true };
    },
    properties_set: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const now = await docProperties(v.info.doc);
      const props = { title: now.title, author: now.author, subject: now.subject, keywords: now.keywords };
      let any = false;
      for (const k of ["title", "author", "subject", "keywords"] as const)
        if (typeof a[k] === "string") {
          props[k] = a[k] as string;
          any = true;
        }
      if (!any) throw new AgentError("give `title`, `author`, `subject` or `keywords`");
      const c = await h.edit(tab.id, (doc) => propsSet(doc, props));
      return { ...props, ...status(tab.id, c) };
    },
    clean: async (a) => {
      const { tab } = viewerOf(h, a);
      const path = await target(a, tab.path);
      const allowBreak = a.break_signatures === true;
      const clean = {
        metadata: a.metadata !== false,
        attachments: a.attachments !== false,
        scripts: a.scripts !== false,
        comments: a.comments === true,
      };
      const r = await h.rewrite(tab.id, (doc) => cleanDoc(doc, clean, path, allowBreak));
      return { path: r.path, cleaned: r.cleaned };
    },
    compress: async (a) => {
      const { tab } = viewerOf(h, a);
      const level = (a.level ?? "balanced") as CompressLevel;
      if (!["lossless", "balanced", "small"].includes(level))
        throw new AgentError("`level` must be lossless, balanced or small");
      const path = await target(a, tab.path);
      const allowBreak = a.break_signatures === true;
      const r = await h.rewrite(tab.id, (doc) => compressDoc(doc, level, path, allowBreak));
      return { path: r.path, ...r.compressed };
    },
    sign_certificate: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const cert_path = pathArg(a, "cert_path");
      const password = typeof a.password === "string" ? a.password : "";
      const field = typeof a.field === "string" && a.field.trim() ? a.field.trim() : null;
      let page: number | null = null;
      let rect: [number, number, number, number] | null = null;
      if (!field && a.rect !== undefined) {
        page = a.page !== undefined ? pageIndex(v, a) : 0;
        rect = rectFr(v, page, a.rect) as [number, number, number, number];
      }
      let graphic_data: string | null = null;
      let graphic_path: string | null = null;
      if (typeof a.png_path === "string") {
        graphic_path = pathArg(a, "png_path");
      } else if (a.signature !== undefined) {
        const list = await loadSignatures();
        const n = a.signature as number;
        if (!list.length)
          throw new AgentError("no saved signatures: pass `png_path`, or have the reader save one");
        if (!Number.isInteger(n) || n < 1 || n > list.length)
          throw new AgentError(`\`signature\` must be 1 to ${list.length}`);
        graphic_data = list[n - 1];
      }
      let certify: number | null = null;
      if (a.certify !== undefined) {
        const c = a.certify as number;
        if (!Number.isInteger(c) || c < 1 || c > 3) throw new AgentError("`certify` must be 1, 2 or 3");
        certify = c;
      }
      const path = await target(a, tab.path);
      const r = await h.rewrite(tab.id, (doc) =>
        signCertificate(doc, {
          cert_path,
          password,
          field,
          page,
          rect,
          reason: typeof a.reason === "string" ? a.reason : null,
          location: typeof a.location === "string" ? a.location : null,
          graphic_data,
          graphic_path,
          path,
          certify,
        }),
      );
      return {
        path: r.path,
        field: r.field,
        signer: r.signer,
        left_out: r.left_out,
        dirty: r.status.dirty,
        can_undo: r.status.can_undo,
        can_redo: r.status.can_redo,
      };
    },
    export: async (a, ctx) => {
      const { tab, v } = viewerOf(h, a);
      const raw = a.format === "markdown" ? "md" : a.format;
      const format = raw as ExportFormat;
      if (!["png", "jpeg", "txt", "docx", "html", "rtf", "md"].includes(format))
        throw new AgentError("`format` must be png, jpeg, txt, docx, html, rtf or md");
      const pages = a.pages === undefined ? [] : pagesArg(v, a);
      const stem = tab.name.replace(/\.pdf$/i, "");
      const isPicture = format === "png" || format === "jpeg";
      let to: string;
      if (!isPicture) {
        to = pathArg(a);
        await checkOverwrite(a, to);
      } else {
        to = pathArg(a, "folder");
        if (a.overwrite !== true) {
          const n = v.pageCount;
          const width = String(n).length;
          const first = (pages[0] ?? 0) + 1;
          const f = `${to}\\${stem}-${String(first).padStart(width, "0")}.${format === "jpeg" ? "jpg" : "png"}`;
          await checkOverwrite(a, f);
        }
      }
      const doc = v.info.doc;
      const off = await listen<ExportProgress>("export-progress", (e) => {
        if (e.payload.doc === doc) ctx.progress(e.payload.done, e.payload.total, `page ${e.payload.done}`);
      });
      try {
        const dpi = typeof a.dpi === "number" ? a.dpi : 150;
        if (dpi < 36 || dpi > 600) throw new AgentError("`dpi` must be 36 to 600");
        const r = await exportDoc(doc, to, stem, {
          format,
          pages,
          dpi,
          quality: typeof a.quality === "number" ? a.quality : 90,
        });
        return { files: r.files, complete: r.complete };
      } finally {
        off();
      }
    },
    comments_export: async (a) => {
      const { v } = viewerOf(h, a);
      const path = pathArg(a);
      await checkOverwrite(a, path);
      const ext = path.slice(path.lastIndexOf(".") + 1).toLowerCase();
      const fmtRaw =
        typeof a.format === "string"
          ? a.format
          : ["xfdf", "fdf", "xml", "csv", "txt"].includes(ext)
            ? ext
            : "xfdf";
      if (!["xfdf", "fdf", "xml", "csv", "txt"].includes(fmtRaw))
        throw new AgentError("`format` must be xfdf, fdf, xml, csv or txt");
      const format = fmtRaw as DataFormat;
      const scope = typeof a.scope === "string" ? a.scope : format === "xfdf" ? "comments" : "forms";
      if (!["comments", "forms", "both"].includes(scope))
        throw new AgentError("`scope` must be comments, forms or both");
      let saved: string;
      if (scope === "comments" && format === "xfdf") {
        saved = await commentsExport(v.info.doc, path);
      } else {
        saved = await formDataExport(v.info.doc, path, format, scope === "both");
      }
      return { path: saved, format, scope };
    },
    comments_import: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const path = pathArg(a);
      let imported = { comments: 0, fields: 0, rejected: [] as string[] };
      const c = await h.edit(tab.id, async (doc) => {
        const r = await dataImport(doc, path);
        imported = { comments: r.comments, fields: r.fields, rejected: r.rejected };
        return r;
      });
      if (imported.fields > 0) v.reloadFields();
      return {
        comments: imported.comments,
        fields: imported.fields,
        rejected: imported.rejected,
        ...status(tab.id, c),
      };
    },
  };
}
