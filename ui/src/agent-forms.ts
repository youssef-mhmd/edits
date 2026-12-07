/** Agent tools for forms and signing: fill fields, flatten, sign (M12). */
import {
  annotAdd,
  fieldSet,
  flattenDoc,
  formFields,
  loadSignatures,
  pictureDataUrl,
  type FieldValue,
  type FormField,
} from "./api";
import {
  AgentError,
  pageIndex,
  pathArg,
  rectFr,
  status,
  viewerOf,
  type AgentHost,
  type Handler,
} from "./agent-util";

/** What `value` means for this kind of field. */
function valueFor(f: FormField, value: unknown): FieldValue {
  switch (f.kind) {
    case "text":
      if (typeof value !== "string" && typeof value !== "number")
        throw new AgentError(`${f.name} is a text field: \`value\` must be text`);
      return { type: "text", value: String(value) };
    case "check": {
      // true ticks it (with the box's own "on" name), false clears it; a name picks that state.
      const on = f.boxes.find((b) => b.on)?.on ?? "Yes";
      if (typeof value === "boolean") return { type: "state", value: value ? on : null };
      if (typeof value === "string") return { type: "state", value };
      throw new AgentError(`${f.name} is a check box: \`value\` must be true or false`);
    }
    case "radio": {
      const states = f.boxes.map((b) => b.on).filter((s): s is string => !!s);
      if (value === null || value === false) return { type: "state", value: null };
      if (typeof value !== "string" || !states.includes(value))
        throw new AgentError(
          `${f.name} is a radio group: \`value\` must be one of ${JSON.stringify(states)}`,
        );
      return { type: "state", value };
    }
    case "combo":
    case "list": {
      const vals = (Array.isArray(value) ? value : [value]).map(String);
      const known = f.options.flatMap(([ex, shown]) => [ex, shown]);
      for (const v of vals)
        if (!f.editable && !known.includes(v))
          throw new AgentError(
            `${f.name}: "${v}" is not a choice; choices: ${JSON.stringify(f.options.map((o) => o[0]))}`,
          );
      // A shown text names its export value.
      return { type: "choice", value: vals.map((v) => f.options.find(([, shown]) => shown === v)?.[0] ?? v) };
    }
    default:
      throw new AgentError(`${f.name} cannot be filled in`);
  }
}

export function formTools(h: AgentHost): Record<string, Handler> {
  return {
    field_set: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const name = String(a.field ?? "");
      const all = await formFields(v.info.doc);
      const f = all.find((x) => x.name === name) ?? all.filter((x) => x.name.endsWith(name)).at(0);
      if (!f) throw new AgentError(`no field "${name}"; see fields`);
      if (f.read_only) throw new AgentError(`${f.name} is read-only`);
      const value = valueFor(f, a.value);
      const c = await h.edit(tab.id, (doc) => fieldSet(doc, f.id, value));
      h.afterHistory(tab.id);
      return { field: f.name, value: value.value, ...status(tab.id, c) };
    },
    flatten: async (a) => {
      const { tab } = viewerOf(h, a);
      const c = await h.edit(tab.id, (doc) => flattenDoc(doc));
      h.afterHistory(tab.id);
      return status(tab.id, c);
    },
    sign: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const page = pageIndex(v, a);
      const rect = rectFr(v, page, a.rect);
      let png: string;
      if (typeof a.png_path === "string") png = await pictureDataUrl(pathArg(a, "png_path"));
      else {
        const list = await loadSignatures();
        const n = (a.signature as number) ?? 1;
        if (!list.length)
          throw new AgentError("no saved signatures: pass `png_path`, or have the reader save one");
        if (!Number.isInteger(n) || n < 1 || n > list.length)
          throw new AgentError(`\`signature\` must be 1 to ${list.length}`);
        png = list[n - 1];
      }
      const c = await h.edit(tab.id, (doc) =>
        annotAdd(doc, { page, kind: "stamp", rect, image_data: png, color: [0, 0, 0], author: h.author() }),
      );
      return { id: c.id, ...status(tab.id, c) };
    },
  };
}
