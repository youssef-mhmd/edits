/** Agent tools for writing documents (the editor of `.edoc` files, exported to PDF) (M12). */
import {
  AgentError,
  checkOverwrite,
  pathArg,
  tabOf,
  type AgentHost,
  type Args,
  type Handler,
} from "./agent-util";
import type { Writer } from "./writer/writer";
import { checkDoc, markNames, nodeNames, unknownMessage } from "./writer/check";
import { schema } from "./writer/schema";

function writerOf(h: AgentHost, a: Args): { id: number; w: Writer; path: string } {
  const tab = tabOf(h, a);
  if (!tab.writer) throw new AgentError(`tab ${tab.id} is a PDF, not a written document`);
  return { id: tab.id, w: tab.writer, path: tab.path };
}

const state = (h: AgentHost, id: number) => {
  const t = h.tabs().find((x) => x.id === id);
  return t
    ? { tab: id, path: t.path || null, dirty: t.dirty, can_undo: t.canUndo, can_redo: t.canRedo }
    : { tab: id };
};

const edoc = (p: string) => (/\.edoc$/i.test(p) ? p : `${p}.edoc`);

export function writerTools(h: AgentHost): Record<string, Handler> {
  return {
    writer_new: async () => state(h, await h.openWriter(null)),
    writer_open: async (a) => state(h, await h.openWriter(edoc(pathArg(a)))),
    writer_get: async (a) => {
      const { id, w } = writerOf(h, a);
      return {
        doc: w.content(),
        setup: w.setup,
        nodes: nodeNames(schema),
        marks: markNames(schema),
        ...state(h, id),
      };
    },
    writer_set: async (a) => {
      const { id, w } = writerOf(h, a);
      if (!a.doc || typeof a.doc !== "object")
        throw new AgentError("`doc` must be the document as writer_get gives it");
      // Names checked first, so a wrong one is answered with the right ones.
      const { unknown, ignored } = checkDoc(schema, a.doc);
      if (unknown.length) throw new AgentError(unknownMessage(schema, unknown));
      try {
        w.setContent(a.doc);
      } catch (e) {
        throw new AgentError(
          `the document does not fit: ${e instanceof Error ? e.message : String(e)}. ` +
            `Nodes: ${nodeNames(schema).join("; ")}. Marks: ${markNames(schema).join("; ")}.`,
        );
      }
      // Status follows the editor's next report.
      w.refreshStatus();
      return { ...state(h, id), ...(ignored.length ? { ignored } : {}) };
    },
    writer_save: async (a) => {
      const { id, path: own } = writerOf(h, a);
      let path: string;
      if (typeof a.path === "string") {
        path = edoc(pathArg(a));
        await checkOverwrite(a, path, own);
      } else if (own) path = own;
      else throw new AgentError("the document has no file yet: pass `path`");
      await h.saveWriter(id, path);
      return state(h, id);
    },
    writer_export: async (a) => {
      const { id } = writerOf(h, a);
      let path = pathArg(a);
      if (!/\.pdf$/i.test(path)) path += ".pdf";
      await checkOverwrite(a, path);
      return { path: await h.exportWriter(id, path) };
    },
  };
}
