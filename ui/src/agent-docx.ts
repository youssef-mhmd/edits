/**
 * Agent tools for Word documents (M15): list and change paragraphs, replace
 * text, fill content controls. A Word tab shows a PDF laid out from the
 * document; these tools change the document, and the view follows.
 */
import {
  docxFieldSet,
  docxFields,
  docxParagraphs,
  docxReplace,
  docxSet,
  type DocxAnswer,
  type DocxPara,
} from "./api";
import { normText, pickByText } from "./agentfind";
import { AgentError, tabOf, type AgentHost, type AgentTab, type Args, type Handler } from "./agent-util";

/** What PDF editing tools answer on a Word tab. */
export const docxRefusal = (tab: number) =>
  `tab ${tab} is a Word document: use docx_set, docx_replace or docx_field_set, or save it as PDF`;

/** The Word tab `args.tab` names, and its document's engine id. */
function docxOf(h: AgentHost, a: Args): { tab: AgentTab; doc: number } {
  const tab = tabOf(h, a);
  if (!tab.docx || !tab.viewer) throw new AgentError(`tab ${tab.id} is not a Word document`);
  return { tab, doc: tab.viewer.info.doc };
}

/** A string argument, checked. */
function str(a: Args, key: string, required: boolean): string | undefined {
  const v = a[key];
  if (v === undefined && !required) return undefined;
  if (typeof v !== "string") throw new AgentError(`\`${key}\` must be a string`);
  return v;
}

/** What a change answers: its tab's state, and the page count when it changed. */
const answered = (tab: number, x: DocxAnswer<unknown>) => ({
  tab,
  changed: !!x.info,
  pages: x.status.pages,
  dirty: x.status.dirty,
  can_undo: x.status.can_undo,
  can_redo: x.status.can_redo,
});

export function docxTools(h: AgentHost): Record<string, Handler> {
  /** The paragraph `id` names, or the one whose text is `find`. */
  async function paragraph(doc: number, a: Args): Promise<DocxPara> {
    const list = await docxParagraphs(doc);
    const id = str(a, "id", false);
    if (id !== undefined) {
      const p = list.find((x) => x.id === id);
      if (!p) throw new AgentError(`there is no paragraph ${id}: see docx_paragraphs`);
      return p;
    }
    const find = str(a, "find", false);
    if (find === undefined) throw new AgentError("give `id` or `find`");
    try {
      return pickByText(
        list,
        (p) => p.text,
        (p) => p.id,
        find,
        "paragraph",
        a.occurrence as number | undefined,
      );
    } catch (e) {
      throw new AgentError((e as Error).message);
    }
  }

  return {
    docx_paragraphs: async (a) => {
      const { doc } = docxOf(h, a);
      const list = await docxParagraphs(doc);
      const find = str(a, "find", false);
      const want = find === undefined ? "" : normText(find);
      return want ? list.filter((p) => normText(p.text).includes(want)) : list;
    },
    docx_set: async (a) => {
      const { tab, doc } = docxOf(h, a);
      const text = str(a, "text", false);
      if ((text === undefined) === (a.delete !== true))
        throw new AgentError("give `text`, or `delete: true` to remove the paragraph");
      const p = await paragraph(doc, a);
      const x = await h.docx(tab.id, (d) => docxSet(d, p.id, text ?? null));
      return { id: p.id, ...answered(tab.id, x) };
    },
    docx_replace: async (a) => {
      const { tab } = docxOf(h, a);
      const find = str(a, "find", true)!;
      const with_ = str(a, "with", true)!;
      if (!find) throw new AgentError("`find` is empty");
      const x = await h.docx(tab.id, (d) =>
        docxReplace(d, find, with_, a.all !== false, a.match_case === true),
      );
      return { count: x.result, ...answered(tab.id, x) };
    },
    docx_fields: async (a) => docxFields(docxOf(h, a).doc),
    docx_field_set: async (a) => {
      const { tab } = docxOf(h, a);
      let values: [string, string][];
      if (a.values !== undefined) {
        if (a.field !== undefined || a.value !== undefined)
          throw new AgentError("give `field` and `value`, or `values`, not both");
        const v = a.values;
        if (typeof v !== "object" || v === null || Array.isArray(v))
          throw new AgentError("`values` must be an object of field name to value");
        values = Object.entries(v).map(([k, x]) => {
          if (typeof x !== "string" && typeof x !== "boolean")
            throw new AgentError(`\`values.${k}\` must be a string or true/false`);
          return [k, String(x)];
        });
        if (!values.length) throw new AgentError("`values` is empty");
      } else {
        const field = str(a, "field", true)!;
        const value = a.value;
        if (typeof value !== "string" && typeof value !== "boolean")
          throw new AgentError("`value` must be a string, or true/false for a check box");
        values = [[field, String(value)]];
      }
      const x = await h.docx(tab.id, (d) => docxFieldSet(d, values));
      return answered(tab.id, x);
    },
  };
}
