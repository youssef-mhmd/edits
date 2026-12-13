// Checks a writer document sent by an agent (M14) before the editor reads
// it, so a wrong name gets an answer that lists the right ones.

import type { Schema } from "prosemirror-model";

/** Node names agents may use, with their attributes. */
export function nodeNames(schema: Schema): string[] {
  return Object.keys(schema.nodes).map((n) => withAttrs(n, schema.nodes[n].spec.attrs));
}

/** Mark names agents may use, with their attributes. */
export function markNames(schema: Schema): string[] {
  return Object.keys(schema.marks).map((n) => withAttrs(n, schema.marks[n].spec.attrs));
}

function withAttrs(name: string, attrs: Record<string, unknown> | undefined): string {
  const keys = Object.keys(attrs ?? {});
  return keys.length ? `${name} (${keys.join(", ")})` : name;
}

export interface DocCheck {
  /** Unknown node or mark names, each naming where it was. */
  unknown: string[];
  /** Attributes the schema does not have, which the editor drops, e.g. "table_cell.background". */
  ignored: string[];
}

/** Every unknown node and mark name in `json`, and every attribute that would be dropped. */
export function checkDoc(schema: Schema, json: unknown): DocCheck {
  const unknown = new Set<string>();
  const ignored = new Set<string>();
  const attrsOf = (
    kind: string,
    name: string,
    attrs: unknown,
    known: Record<string, unknown> | undefined,
  ) => {
    if (!attrs || typeof attrs !== "object") return;
    for (const k of Object.keys(attrs))
      if (!known || !(k in known)) ignored.add(`${kind === "mark" ? "mark " : ""}${name}.${k}`);
  };
  const walk = (j: unknown) => {
    if (!j || typeof j !== "object") return;
    const o = j as { type?: unknown; attrs?: unknown; marks?: unknown; content?: unknown };
    const type = typeof o.type === "string" ? o.type : null;
    if (type === null) unknown.add("a node with no type");
    else if (!(type in schema.nodes)) unknown.add(`node "${type}"`);
    else attrsOf("node", type, o.attrs, schema.nodes[type].spec.attrs);
    if (Array.isArray(o.marks))
      for (const m of o.marks) {
        const mt = m && typeof m === "object" ? (m as { type?: unknown }).type : null;
        if (typeof mt !== "string") unknown.add("a mark with no type");
        else if (!(mt in schema.marks)) unknown.add(`mark "${mt}"`);
        else attrsOf("mark", mt, (m as { attrs?: unknown }).attrs, schema.marks[mt].spec.attrs);
      }
    if (Array.isArray(o.content)) o.content.forEach(walk);
  };
  walk(json);
  return { unknown: [...unknown], ignored: [...ignored] };
}

/** The error for `unknown`: what was wrong and the names allowed. */
export function unknownMessage(schema: Schema, unknown: string[]): string {
  return (
    `unknown ${unknown.join(", ")}. Nodes: ${nodeNames(schema).join("; ")}. ` +
    `Marks: ${markNames(schema).join("; ")}. ` +
    `There is no code block: use a paragraph with a font mark (e.g. "Consolas") and hard_break between lines.`
  );
}
