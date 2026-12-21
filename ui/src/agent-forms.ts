/** Agent tools for forms and signing: fill fields, flatten, sign (M12). */
import {
  annotAdd,
  fieldButton,
  fieldCommit,
  flattenDoc,
  formFields,
  loadSignatures,
  pictureDataUrl,
  type FieldValue,
  type FormField,
  type ScriptChanged,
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

/** The field named `field` (exactly, else the only one ending with it). */
function findField(all: FormField[], field: unknown): FormField {
  const name = String(field ?? "");
  const f = all.find((x) => x.name === name) ?? all.filter((x) => x.name.endsWith(name)).at(0);
  if (!f) throw new AgentError(`no field "${name}"; see fields`);
  return f;
}

/** What a form's scripts did, for an agent: other fields they changed, alerts and errors (M24). */
function scriptAnswer(all: FormField[], c: ScriptChanged, self: FormField | null) {
  const changed = c.fields
    .filter((x) => !self || x.id[0] !== self.id[0] || x.id[1] !== self.id[1])
    .map((x) => ({
      field: all.find((f) => f.id[0] === x.id[0] && f.id[1] === x.id[1])?.name ?? x.id.join(" "),
      value: x.value.value,
      ...(x.shown ? { shown: x.shown } : {}),
    }));
  return {
    ...(changed.length ? { changed } : {}),
    ...(c.effects.alerts.length ? { alerts: c.effects.alerts } : {}),
    ...(c.effects.errors.length ? { errors: c.effects.errors } : {}),
  };
}

export function formTools(h: AgentHost): Record<string, Handler> {
  return {
    field_set: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const all = await formFields(v.info.doc);
      const f = findField(all, a.field);
      if (f.read_only) throw new AgentError(`${f.name} is read-only`);
      const value = valueFor(f, a.value);
      await h.scriptsReady(tab.id);
      const c = (await h.edit(tab.id, (doc) => fieldCommit(doc, f.id, value))) as ScriptChanged;
      if (!c.ok) throw new AgentError(`${f.name}: ${c.message ?? "the form refused that value"}`);
      h.afterHistory(tab.id);
      const mine = c.fields.find((x) => x.id[0] === f.id[0] && x.id[1] === f.id[1]);
      return {
        field: f.name,
        value: mine?.value.value ?? value.value,
        ...(mine?.shown ? { shown: mine.shown } : {}),
        ...scriptAnswer(all, c, f),
        ...status(tab.id, c),
      };
    },
    field_button: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const all = await formFields(v.info.doc);
      const f = findField(all, a.field);
      if (f.kind !== "button") throw new AgentError(`${f.name} is not a push button with a script`);
      await h.scriptsReady(tab.id);
      const c = (await h.edit(tab.id, (doc) => fieldButton(doc, f.id))) as ScriptChanged;
      h.afterHistory(tab.id);
      return { field: f.name, ...scriptAnswer(all, c, null), ...status(tab.id, c) };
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
