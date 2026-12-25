// What agents act through (M12, `agent.ts`): the documents' own paths
// (`docops.svelte.ts`), throwing instead of showing errors.
import { AgentError, type AgentHost, type Gate } from "./agent-util";
import {
  docxSave,
  isDocxFile,
  needsPassword,
  newDocument,
  recoveryDiscard,
  saveCopy,
  saveDoc,
  writerExport,
  writerSave,
  type OcrOptions,
} from "./api";
import type { DocOps } from "./docops.svelte";
import { fromChanged, fromDocx, fromRewrite, fromSave } from "./editqueue";
import { nameOf, normalizePath, samePath } from "./tabs";

/** What only the shell knows. */
export interface AgentShell {
  author(): string;
  colors(): { markup: number[]; draw: number[] };
  ocrInstalled(): boolean;
  /** The reader's OCR settings, which an agent's own options override. */
  ocrOptions(): OcrOptions;
  /** Closes a tab as the reader's close does (a dirty one asks first). */
  closeTab(id: number): Promise<void>;
}

/** An open failure in an agent's words: a password asked for, or the file and what went wrong. */
function openError(e: unknown, path: string, pw: string | null): AgentError {
  if (needsPassword(e))
    return new AgentError(pw === null ? "the file needs a password: pass `password`" : "wrong password");
  return new AgentError(`${path}: ${e instanceof Error ? e.message : e}`);
}

export function agentHostFor(ops: DocOps, shell: AgentShell): AgentHost {
  const normalize = (p: string) => normalizePath(p);
  /** Agents' edits: after the ones before, refused while the reader types on that tab. */
  const queued = (gate: Gate | undefined, docx = false) => ({
    gate,
    onEditing: "refuse" as const,
    requireOpen: true,
    ...(docx ? { docx: true } : {}),
  });
  const host: AgentHost = {
    tabs: () => ops.tabs,
    activeId: () => ops.activeId,
    async openTab(path, pw) {
      const realPath = normalize(path);
      const existing = ops.tabs.find((x) => samePath(x.path, realPath));
      if (existing) {
        await ops.activate(existing.id);
        return existing.id;
      }
      try {
        // A dynamic XFA form is answered as its converted copy (M25): no delay.
        const r = isDocxFile(realPath)
          ? await ops.openDocx(realPath, pw)
          : await ops.openPdf(realPath, realPath, pw, 0);
        return r.id;
      } catch (e) {
        throw openError(e, realPath, pw);
      }
    },
    async newDocument(path, size, pages, margins) {
      const out = await newDocument(normalize(path), size, pages, margins);
      return host.openTab(out, null);
    },
    async closeTab(id, discard) {
      let tab = ops.tab(id);
      if (!tab) throw new AgentError(`no tab ${id}`);
      if (tab.viewer?.textEdits.busy) {
        // A paragraph being typed is written first: it may make the tab dirty.
        await tab.viewer.textEdits.finish();
        tab = ops.tab(id) ?? tab;
      }
      if (tab.dirty && discard) {
        if (tab.viewer) await recoveryDiscard(tab.viewer.info.doc).catch(() => {});
        ops.patchTab(id, { dirty: false });
      }
      await shell.closeTab(id);
    },
    async saveTab(id, path, gate) {
      const r = await ops.queue.run(
        id,
        (doc) => saveDoc(doc, path === null ? null : normalize(path)),
        queued(gate),
      );
      ops.queue.apply(id, fromSave(r, true));
    },
    batch: (id, run, gate) => ops.queue.batch(id, (step) => run((fn) => step(fn)), queued(gate)),
    async saveCopy(id, path, gate) {
      await ops.queue.run(id, (doc) => saveCopy(doc, normalize(path)), queued(gate));
    },
    activate: (id) => ops.activate(id),
    docx: (id, fn, gate) =>
      ops.queue.run(
        id,
        async (doc) => {
          const a = await fn(doc);
          ops.queue.apply(id, fromDocx(a));
          return a;
        },
        queued(gate, true),
      ),
    async saveDocx(id, path, how, gate) {
      const st = await ops.queue.run(
        id,
        (doc) => docxSave(doc, path === null ? null : normalize(path), how === "pdf", how === "copy"),
        queued(gate, true),
      );
      ops.queue.apply(id, fromSave({ status: st, path: st.path }));
    },
    edit: (id, fn, gate) =>
      ops.queue.run(
        id,
        async (doc) => {
          const c = await fn(doc);
          ops.queue.apply(id, fromChanged(c));
          return c;
        },
        queued(gate),
      ),
    async scriptsReady(id) {
      const v = ops.tab(id)?.viewer;
      if (v) await ops.decideScripts(id, v.info.doc);
    },
    author: () => shell.author(),
    colors: () => shell.colors(),
    rewrite: (id, fn, gate) =>
      ops.queue.run(
        id,
        async (doc) => {
          const r = await fn(doc);
          ops.queue.apply(id, fromRewrite(r));
          return r;
        },
        queued(gate),
      ),
    ocrInstalled: () => shell.ocrInstalled(),
    async ocrStart(id, pages, options, skipText) {
      const tab = ops.tab(id);
      if (!tab?.viewer) throw new AgentError(`tab ${id} was closed`);
      if (tab.ocr) throw new AgentError("text recognition is already running in this tab; see ocr_status");
      return ops.startOcr(id, pages, { ...shell.ocrOptions(), ...options }, skipText);
    },
    async openWriter(path) {
      const p = path === null ? null : normalize(path);
      try {
        return (await ops.openWriter(p)).id;
      } catch (e) {
        throw new AgentError(p ? `${nameOf(p)}: ${e}` : String(e));
      }
    },
    async saveWriter(id, path) {
      const w = ops.tab(id)?.writer;
      if (!w) throw new AgentError(`tab ${id} is not a written document`);
      const p = normalize(path);
      await writerSave(w.id, p, w.setup, w.content());
      w.markSaved();
      ops.patchTab(id, { path: p, name: nameOf(p) });
    },
    async exportWriter(id, path) {
      const w = ops.tab(id)?.writer;
      if (!w) throw new AgentError(`tab ${id} is not a written document`);
      return writerExport(w.id, normalize(path), w.setup, w.content());
    },
    ocrStop(id) {
      if (ops.tab(id)?.ocr) ops.stopOcr(id);
    },
  };
  return host;
}
