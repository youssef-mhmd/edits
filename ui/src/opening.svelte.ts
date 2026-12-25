import { open as pickFile } from "@tauri-apps/plugin-dialog";
import { isDocxFile, needsPassword } from "./api";
import type { Compared, CompareView } from "./compare";
import type { DocOps } from "./docops.svelte";
import { t } from "./i18n.svelte";
import { toasts } from "./notices.svelte";
import { isWriterFile, nameOf, normalizePath, samePath } from "./tabs";
import type { Viewer } from "./viewer";
import type { Writer } from "./writer/writer";

/** Opening files (with the password prompt) and comparing the active one with an older version. */
export class Opening {
  constructor(
    private ops: DocOps,
    private writerFilter: () => { name: string; extensions: string[] }[],
  ) {}

  initialPath: string | null = $state(null);
  // Set while asking for a password; `path` null means the launch file.
  /** A protected file's password asked for: to open `path`, or for `then` (a file to compare). */
  pwPrompt: { path: string | null; wrong: boolean; then?: (pw: string) => void } | null = $state(null);

  activate = (id: number) => this.ops.activate(id);

  open = async (path: string | null, pw: string | null = null): Promise<Viewer | null> => {
    toasts.error = "";
    path = path === null ? null : normalizePath(path);
    const realPath = path ?? (this.initialPath && normalizePath(this.initialPath));
    if (!realPath) return null;
    if (isWriterFile(realPath)) {
      await this.openWriter(realPath);
      return null;
    }
    if (isDocxFile(realPath)) return this.openDocx(realPath, pw);
    const existing = this.ops.tabs.find((x) => samePath(x.path, realPath));
    if (existing && pw === null) {
      void this.activate(existing.id);
      return existing.viewer;
    }
    try {
      // A dynamic XFA form is swapped for its copy later, off the first page's path.
      const { v } = await this.ops.openPdf(path, realPath, pw, 400);
      this.pwPrompt = null;
      return v;
    } catch (e) {
      this.askPassword(e, path, pw, realPath);
      return null;
    }
  };

  /** A failed open: asks for the password the file needs, or says what went wrong. */
  askPassword = (e: unknown, path: string | null, pw: string | null, realPath: string) => {
    if (needsPassword(e)) {
      this.pwPrompt = { path, wrong: pw !== null };
    } else {
      toasts.error = `${nameOf(realPath)}: ${e}`;
    }
  };

  /** Opens a Word document: WordCraft lays it out, and its pages show as a PDF. */
  openDocx = async (path: string, pw: string | null): Promise<Viewer | null> => {
    const existing = this.ops.tabs.find((x) => samePath(x.path, path));
    if (existing && pw === null) {
      void this.activate(existing.id);
      return existing.viewer;
    }
    // Laying out a long document takes a moment: say so meanwhile.
    toasts.notice = { text: t("docx.layingOut", { name: nameOf(path) }), path: null, sticky: true };
    try {
      const { v } = await this.ops.openDocx(path, pw);
      toasts.notice = null;
      this.pwPrompt = null;
      return v;
    } catch (e) {
      toasts.notice = null;
      this.askPassword(e, path, pw, path);
      return null;
    }
  };

  /** Opens a document to write: a saved one (`.edoc`), or a new one with null. */
  openWriter = async (path: string | null): Promise<Writer | null> => {
    toasts.error = "";
    try {
      return (await this.ops.openWriter(path)).w;
    } catch (e) {
      toasts.error = path ? `${nameOf(path)}: ${e}` : String(e);
      return null;
    }
  };

  pdfFilter = [{ name: "PDF", extensions: ["pdf"] }];

  openDialog = async () => {
    const picked = await pickFile({
      multiple: true,
      filters: [
        { name: `PDF, ${t("docx.fileType")}, ${t("w.fileType")}`, extensions: ["pdf", "docx", "edoc"] },
        { name: "PDF", extensions: ["pdf"] },
        { name: t("docx.fileType"), extensions: ["docx"] },
        ...this.writerFilter(),
      ],
    });
    const paths = Array.isArray(picked) ? picked : typeof picked === "string" ? [picked] : [];
    for (const p of paths) await this.open(p);
  };

  submitPassword = (pw: string) => {
    if (this.pwPrompt?.then) {
      const then = this.pwPrompt.then;
      this.pwPrompt = null;
      then(pw);
    } else if (this.pwPrompt) void this.open(this.pwPrompt.path, pw);
  };

  /** Picks the older version of the active document and compares the two. */
  openCompare = async () => {
    if (!this.ops.active?.viewer || this.ops.refuse(this.ops.active, "pdfDocument")) return;
    const r = await pickFile({ title: t("cmp.pickOlder"), filters: this.pdfFilter });
    if (typeof r === "string") await this.compareWith(r);
  };

  /**
   * Compares the active document (the newer version) with the file at
   * `older` and shows the changes on its pages; the answer, or null when it
   * failed, was cancelled or waits for a password.
   */
  compareWith = async (older: string, pw: string | null = null): Promise<Compared | null> => {
    const tab = this.ops.active;
    if (!tab?.viewer) return null;
    const path = normalizePath(older);
    try {
      return await this.ops.compareWith(tab.id, path, pw);
    } catch (e) {
      if (needsPassword(e)) {
        this.pwPrompt = { path, wrong: pw !== null, then: (p) => void this.compareWith(path, p) };
      } else toasts.error = `${nameOf(path)}: ${e}`;
      return null;
    }
  };

  endCompare = (tabId: number) => this.ops.endCompare(tabId);

  pickChange = (i: number) => {
    if (this.ops.active) this.ops.pickChange(this.ops.active.id, i);
  };

  /** Shows the comparison on the other file's tab (opened as Open would). */
  swapCompare = async () => {
    const tab = this.ops.active;
    const c = tab?.compare;
    if (!tab || !c) return;
    const v = await this.open(c.other, c.otherPw);
    const other = this.ops.tabs.find((x) => x.viewer === v);
    if (!v || !other || other.id === tab.id) return;
    this.ops.endCompare(tab.id);
    this.ops.showCompare(other.id, {
      other: tab.path,
      otherPw: null,
      side: c.side === "new" ? "old" : "new",
      result: c.result,
      current: c.current,
    });
    if (c.current >= 0) v.showChange(c.current);
  };

  compareView: CompareView | null = $derived.by(() => {
    const c = this.ops.active?.compare;
    if (!c) return null;
    return {
      result: c.result,
      side: c.side,
      other: nameOf(c.other),
      current: c.current,
      onpick: this.pickChange,
      onswap: () => void this.swapCompare(),
      onclose: () => this.ops.active && this.endCompare(this.ops.active.id),
    };
  });
}
