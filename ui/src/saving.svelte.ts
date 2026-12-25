import { save as pickSavePath } from "@tauri-apps/plugin-dialog";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  docxSave,
  hasRedactMarks,
  isDocxFile,
  recoveryDiscard,
  saveDoc,
  writerExport,
  writerSave,
} from "./api";
import type { DocOps } from "./docops.svelte";
import { fromSave } from "./editqueue";
import { t } from "./i18n.svelte";
import { toasts } from "./notices.svelte";
import { flushRecent, remember } from "./recent";
import { isWriterFile, nameOf, normalizePath, samePath, type Tab } from "./tabs";
import type { ViewState } from "./viewer";

const pdfFilter = [{ name: "PDF", extensions: ["pdf"] }];
/** How long a window close waits for a paragraph being typed to be written. */
const CLOSE_FINISH_MS = 1500;

/** Saving documents, and what closing a tab or the window asks first. */
export class Saving {
  constructor(private ops: DocOps) {}

  saveAuditAsk: { tab: Tab; as: boolean } | null = $state(null);
  // Set while asking whether to save a document before it closes.
  unsavedPrompt: { tab: Tab; resolve: (r: "save" | "discard" | "cancel") => void } | null = $state(null);
  /** Saving a converted XFA form over its original asks first (M25). */
  xfaReplace: { name: string; resolve: (yes: boolean) => void } | null = $state(null);

  savingWriters: Record<number, boolean> = {}; // writer tabs currently saving

  /** Where a converted form is saved unless the reader says otherwise: beside the original. */
  convertedName = (p: string) => p.replace(/(\.pdf)?$/i, ` ${t("xfa.suffix")}.pdf`);

  /** Asks whether a converted form may replace its original. */
  askXfaReplace = (name: string): Promise<boolean> => {
    return new Promise((resolve) => (this.xfaReplace = { name, resolve }));
  };

  /** Saves a Word tab: the .docx, or with `as` to a new .docx or a PDF. */
  saveDocx = async (tab: Tab, as: boolean): Promise<boolean> => {
    const v = tab.viewer;
    if (!v) return false;
    let path: string | null = null;
    if (as) {
      path = await pickSavePath({
        defaultPath: tab.path,
        filters: [
          { name: t("docx.fileType"), extensions: ["docx"] },
          { name: "PDF", extensions: ["pdf"] },
        ],
      });
      if (!path) return false;
      path = normalizePath(path);
    }
    try {
      if (path && /\.pdf$/i.test(path)) {
        await docxSave(v.info.doc, path, true);
        toasts.notice = { text: t("docx.saveAsPdf", { name: nameOf(path) }), path };
        return true;
      }
      if (path && !isDocxFile(path)) path += ".docx";
      const st = await docxSave(v.info.doc, path, false);
      this.ops.queue.apply(tab.id, fromSave({ status: st, path: st.path }));
      return true;
    } catch (e) {
      toasts.error = t("save.failed", { error: String(e) });
      return false;
    }
  };

  writerFilter = () => [{ name: t("w.fileType"), extensions: ["edoc"] }];

  /** Saves the document being written in `tab` (`.edoc`), to a new file with `as`. */
  saveWriter = async (tab: Tab, as: boolean): Promise<boolean> => {
    const w = tab.writer;
    if (!w) return false;
    let path = tab.path;
    if (as || !path) {
      const picked = await pickSavePath({
        defaultPath: path || `${tab.name}.edoc`,
        filters: this.writerFilter(),
      });
      if (!picked) return false;
      path = normalizePath(picked);
      if (!isWriterFile(path)) path += ".edoc";
    }
    try {
      await writerSave(w.id, path, w.setup, w.content());
      w.markSaved();
      this.ops.patchTab(tab.id, { path, name: nameOf(path) });
      if (!this.ops.bench) remember(path, nameOf(path), this.ops.wstatus?.pages ?? 0, {} as ViewState);
      return true;
    } catch (e) {
      toasts.error = t("save.failed", { error: String(e) });
      return false;
    }
  };

  /** Lays out the active document and saves it as a PDF. */
  exportWriter = async () => {
    const tab = this.ops.active;
    const w = tab?.writer;
    if (!tab || !w) return;
    const base = tab.path ? tab.path.replace(/\.edoc$/i, "") : tab.name;
    const picked = await pickSavePath({ defaultPath: `${base}.pdf`, filters: pdfFilter });
    if (!picked) return;
    try {
      const out = await writerExport(w.id, normalizePath(picked), w.setup, w.content());
      toasts.notice = { text: t("w.exported", { name: nameOf(out) }), path: out };
    } catch (e) {
      toasts.error = t("w.exportFailed", { error: String(e) });
    }
  };

  /** Asks whether to save `tab`'s changes. */
  askUnsaved = (tab: Tab): Promise<"save" | "discard" | "cancel"> => {
    return new Promise((resolve) => (this.unsavedPrompt = { tab, resolve }));
  };

  answerUnsaved = (r: "save" | "discard" | "cancel") => {
    const p = this.unsavedPrompt;
    this.unsavedPrompt = null;
    p?.resolve(r);
  };

  /** Lets `tab` close: saves or discards its changes as the reader chooses. False to keep it open. */
  releaseTab = async (tab: Tab): Promise<boolean> => {
    if (tab.viewer?.textEdits.busy) {
      // A paragraph being typed is written first: it may make the tab dirty.
      await tab.viewer.textEdits.finish();
      tab = this.ops.tabs.find((x) => x.id === tab.id) ?? tab;
    }
    if (!tab.dirty) return true;
    await this.ops.activate(tab.id);
    const r = await this.askUnsaved(tab);
    if (r === "cancel") return false;
    if (r === "save") return tab.writer ? this.saveWriter(tab, false) : this.save(tab, false);
    if (tab.viewer) await recoveryDiscard(tab.viewer.info.doc).catch(() => {});
    return true;
  };

  closeTab = async (id: number) => {
    const tab = this.ops.tab(id);
    if (!tab || !(await this.releaseTab(tab))) return;
    this.ops.closeTabNow(id);
  };

  /** Saves `tab`, to a new file with `as`. Returns true when saved. */
  save = async (tab: Tab, as: boolean, skipAuditOffer = false): Promise<boolean> => {
    if (tab.kind === "docx") return this.saveDocx(tab, as);
    const v = tab.viewer;
    if (!v) return false;
    if (!skipAuditOffer && !this.ops.bench) {
      try {
        if (await hasRedactMarks(v.info.doc)) {
          this.saveAuditAsk = { tab, as };
          return false;
        }
      } catch {
        // Proceed with save if the check cannot run on this file.
      }
    }
    let path: string | null = null;
    // A converted XFA form (M25) is never saved over its original unasked.
    const xfa = tab.xfa;
    if (as || xfa) {
      path = await pickSavePath({
        defaultPath: xfa ? this.convertedName(xfa.original) : tab.path,
        filters: [{ name: "PDF", extensions: ["pdf"] }],
      });
      if (!path) return false;
      path = normalizePath(path);
      if (xfa && samePath(path, xfa.original) && !(await this.askXfaReplace(nameOf(xfa.original))))
        return false;
    }
    try {
      // A paragraph being typed is saved with the rest.
      await v.textEdits.finish();
      const r = await saveDoc(v.info.doc, path);
      this.ops.queue.apply(tab.id, fromSave(r, true));
      return true;
    } catch (e) {
      toasts.error = t("save.failed", { error: String(e) });
      return false;
    }
  };

  saveActive = (as: boolean) => {
    const tab = this.ops.active;
    if (tab?.writer && !this.savingWriters[tab.id]) {
      this.savingWriters[tab.id] = true;
      void this.saveWriter(tab, as).finally(() => delete this.savingWriters[tab.id]);
      return;
    }
    if (tab && !this.ops.queue.isSaving(tab.id)) {
      // After the edits already asked for.
      void this.ops.queue.run(tab.id, () => this.save(tab, as).then(() => {}), {
        saving: true,
        docx: tab.kind === "docx",
        onEditing: "finish",
      });
    }
  };

  // Save where the reader is, then let the window close. This handler must
  // never stop the close: it cannot throw, and it waits at most half a
  // second (positions are also saved continuously while reading).
  closeRequested = async (event: { preventDefault(): void }) => {
    if (this.ops.bench) return;
    // Paragraphs being typed are written first, waiting a short while at
    // most: one still busy then is treated as unsaved.
    const typing = this.ops.tabs.filter((t) => t.viewer?.textEdits.busy);
    if (typing.length) {
      const all = Promise.all(typing.map((t) => t.viewer!.textEdits.finish().catch(() => {})));
      await Promise.race([all, new Promise((r) => setTimeout(r, CLOSE_FINISH_MS))]);
    }
    const held = (t: Tab) => t.dirty || !!t.viewer?.textEdits.busy;
    // Unsaved changes: keep the window, ask, then close it ourselves.
    if (this.ops.tabs.some(held)) {
      event.preventDefault();
      void (async () => {
        for (const tab of this.ops.tabs.filter(held)) if (!(await this.releaseTab(tab))) return;
        for (const tab of this.ops.tabs) this.ops.patchTab(tab.id, { dirty: false });
        await getCurrentWindow().close();
      })().catch((e) => (toasts.error = String(e)));
      return;
    }
    try {
      for (const t of this.ops.tabs)
        if (t.viewer) remember(t.path, t.name, t.viewer.pageCount, t.viewer.viewState());
      await Promise.race([flushRecent(), new Promise((r) => setTimeout(r, 500))]);
    } catch {
      // Closing matters more than the last position.
    }
  };

  /** Saves the document the audit was offered for, without the audit. */
  saveAnyway = () => {
    const req = this.saveAuditAsk;
    this.saveAuditAsk = null;
    const edits = this.ops.queue;
    if (!req || edits.isSaving(req.tab.id)) return;
    void edits.run(req.tab.id, () => this.save(req.tab, req.as, true).then(() => {}), {
      saving: true,
      docx: req.tab.kind === "docx",
      onEditing: "finish",
    });
  };
}
