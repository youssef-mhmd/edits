/** Agent tools for documents: tabs, open, save, close, undo, go to (M12). */
import { docxRedo, docxUndo, editRedo, editUndo, imagesToPdf } from "./api";
import { pageSizes } from "./agentgeom";
import {
  AgentError,
  checkOverwrite,
  pageIndex,
  pathArg,
  status,
  tabOf,
  viewerOf,
  type AgentHost,
  type AgentTab,
  type Handler,
} from "./agent-util";

const MM = 72 / 25.4;
const SIZES: Record<string, [number, number]> = {
  a4: [210, 297],
  a5: [148, 210],
  a3: [297, 420],
  letter: [215.9, 279.4],
  legal: [215.9, 355.6],
};

export function documentTools(h: AgentHost): Record<string, Handler> {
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
    ...(t.docx ? { docx: true } : {}),
  });
  const tabStatus = (id: number) => {
    const t = h.tabs().find((x) => x.id === id);
    if (!t) throw new AgentError(`tab ${id} was closed`);
    return { tab: id, path: t.path, dirty: t.dirty, can_undo: t.canUndo, can_redo: t.canRedo };
  };
  return {
    list_tabs: async () => h.tabs().map(tabInfo),
    open: async (a) => {
      let path = pathArg(a);
      // A picture (M14) is made a one-page PDF the shape of the picture first,
      // beside it with the same name, or at pdf_path.
      let made: string | null = null;
      if (/\.(png|jpe?g)$/i.test(path)) {
        const target = a.pdf_path !== undefined ? pathArg(a, "pdf_path") : path.replace(/\.[^.\\]+$/, ".pdf");
        if (!/\.pdf$/i.test(target)) throw new AgentError("`pdf_path` must end in .pdf");
        await checkOverwrite(a, target);
        made = path = await imagesToPdf([path], target, null);
      } else if (a.pdf_path !== undefined) throw new AgentError("`pdf_path` is for pictures (PNG, JPEG)");
      const id = await h.openTab(path, typeof a.password === "string" ? a.password : null);
      const t = h.tabs().find((x) => x.id === id);
      const sizes = t?.viewer ? pageSizes(t.viewer.info.pages) : {};
      return {
        tab: id,
        pages: t?.viewer?.pageCount ?? null,
        name: t?.name,
        ...(t?.docx ? { docx: true } : {}),
        ...(t?.xfa ? { converted: true, original: t.xfa.original, xfa_warnings: t.xfa.warnings } : {}),
        ...(made ? { made } : {}),
        ...sizes,
      };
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
      const t = h.tabs().find((x) => x.id === id);
      return { tab: id, pages, ...(t?.viewer ? pageSizes(t.viewer.info.pages) : {}) };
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
      if (t.docx) {
        // A Word tab (M15): its .docx, a .docx copy, or a PDF of its pages (the tab stays).
        const pdf = !!path && /\.pdf$/i.test(path);
        if (a.copy === true && !path) throw new AgentError("`copy` needs `path`");
        if (path) await checkOverwrite(a, path, pdf || a.copy === true ? undefined : t.path);
        await h.saveDocx(t.id, path, pdf ? "pdf" : a.copy === true ? "copy" : "docx");
        return { ...(pdf ? { pdf: path } : a.copy === true ? { copy: path } : {}), ...tabStatus(t.id) };
      }
      if (a.copy === true) {
        // A copy (M14): the tab stays on its own file, its changes unsaved.
        if (!path) throw new AgentError("`copy` needs `path`");
        await checkOverwrite(a, path);
        await h.saveCopy(t.id, path);
        return { copy: path, ...tabStatus(t.id) };
      }
      if (t.xfa) {
        // A converted XFA form (M25): written only where the agent says, never
        // over the original without `overwrite`.
        if (!path)
          throw new AgentError(
            `tab ${t.id} is a converted XFA form: pass \`path\` to save it (the original is never written without \`overwrite\`)`,
          );
        await checkOverwrite(a, path);
      } else if (path) await checkOverwrite(a, path, t.path);
      await h.saveTab(t.id, path);
      return tabStatus(t.id);
    },
    undo: async (a) => {
      const { tab } = viewerOf(h, a);
      if (!tab.canUndo) throw new AgentError("nothing to undo");
      if (tab.docx) {
        const x = await h.docx(tab.id, (doc) => docxUndo(doc));
        return {
          tab: tab.id,
          dirty: x.status.dirty,
          can_undo: x.status.can_undo,
          can_redo: x.status.can_redo,
        };
      }
      const c = await h.edit(tab.id, (doc) => editUndo(doc));
      h.afterHistory(tab.id);
      return status(tab.id, c);
    },
    redo: async (a) => {
      const { tab } = viewerOf(h, a);
      if (!tab.canRedo) throw new AgentError("nothing to redo");
      if (tab.docx) {
        const x = await h.docx(tab.id, (doc) => docxRedo(doc));
        return {
          tab: tab.id,
          dirty: x.status.dirty,
          can_undo: x.status.can_undo,
          can_redo: x.status.can_redo,
        };
      }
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
