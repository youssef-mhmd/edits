/** Agent tools for documents: tabs, open, save, close, undo, go to (M12). */
import { editRedo, editUndo } from "./api";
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
  });
  const tabStatus = (id: number) => {
    const t = h.tabs().find((x) => x.id === id);
    if (!t) throw new AgentError(`tab ${id} was closed`);
    return { tab: id, path: t.path, dirty: t.dirty, can_undo: t.canUndo, can_redo: t.canRedo };
  };
  return {
    list_tabs: async () => h.tabs().map(tabInfo),
    open: async (a) => {
      const path = pathArg(a);
      const id = await h.openTab(path, typeof a.password === "string" ? a.password : null);
      const t = h.tabs().find((x) => x.id === id);
      const sizes = t?.viewer ? pageSizes(t.viewer.info.pages) : {};
      return { tab: id, pages: t?.viewer?.pageCount ?? null, name: t?.name, ...sizes };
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
      return { tab: id, pages };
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
      if (path) await checkOverwrite(a, path, t.path);
      await h.saveTab(t.id, path);
      return tabStatus(t.id);
    },
    undo: async (a) => {
      const { tab } = viewerOf(h, a);
      if (!tab.canUndo) throw new AgentError("nothing to undo");
      const c = await h.edit(tab.id, (doc) => editUndo(doc));
      h.afterHistory(tab.id);
      return status(tab.id, c);
    },
    redo: async (a) => {
      const { tab } = viewerOf(h, a);
      if (!tab.canRedo) throw new AgentError("nothing to redo");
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
