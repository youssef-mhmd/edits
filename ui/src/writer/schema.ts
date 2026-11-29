// The writer's document schema. Node and mark names and attributes match
// `crates/edits-writer/src/model.rs`, which reads the editor's JSON as is.

import { Schema, type DOMOutputSpec, type Mark, type Node as PMNode } from "prosemirror-model";
import { tableNodes } from "prosemirror-tables";

export type Align = "start" | "left" | "center" | "right" | "justify";
export type Dir = "ltr" | "rtl" | null;

const ALIGNS: Align[] = ["start", "left", "center", "right", "justify"];

/** Alignment and direction from a pasted or dropped element. */
function blockAttrs(el: HTMLElement): { align: Align; dir: Dir } {
  const a = (el.style.textAlign || el.getAttribute("align") || "").toLowerCase();
  const align: Align = ALIGNS.includes(a as Align) ? (a as Align) : a === "end" ? "start" : "start";
  const d = (el.getAttribute("dir") || el.style.direction || "").toLowerCase();
  return { align, dir: d === "rtl" ? "rtl" : d === "ltr" ? "ltr" : null };
}

function blockDom(node: PMNode): Record<string, string> {
  const out: Record<string, string> = { dir: node.attrs.dir ?? "auto" };
  if (node.attrs.align !== "start") out.style = `text-align: ${node.attrs.align}`;
  return out;
}

/** CSS colour to #rrggbb, or null. */
export function hexColor(css: string): string | null {
  const s = css.trim().toLowerCase();
  if (/^#[0-9a-f]{6}$/.test(s)) return s;
  if (/^#[0-9a-f]{3}$/.test(s)) return `#${s[1]}${s[1]}${s[2]}${s[2]}${s[3]}${s[3]}`;
  const m = s.match(/^rgba?\((\d+)[ ,]+(\d+)[ ,]+(\d+)/);
  if (m) return `#${[m[1], m[2], m[3]].map((v) => Math.min(255, +v).toString(16).padStart(2, "0")).join("")}`;
  return null;
}

/** A CSS font size in points, or null. */
function sizePt(css: string): number | null {
  const m = css.trim().match(/^([\d.]+)(pt|px)$/);
  if (!m) return null;
  const v = m[2] === "pt" ? +m[1] : (+m[1] * 72) / 96;
  return v > 0 && v < 400 ? Math.round(v * 2) / 2 : null;
}

const tables = tableNodes({
  tableGroup: "block",
  cellContent: "block+",
  cellAttributes: {},
});

export const schema = new Schema({
  nodes: {
    doc: { content: "block+" },
    paragraph: {
      group: "block",
      content: "inline*",
      attrs: { align: { default: "start" }, dir: { default: null } },
      parseDOM: [{ tag: "p", getAttrs: (el) => blockAttrs(el as HTMLElement) }],
      toDOM: (node): DOMOutputSpec => ["p", blockDom(node), 0],
    },
    heading: {
      group: "block",
      content: "inline*",
      defining: true,
      attrs: { level: { default: 1 }, align: { default: "start" }, dir: { default: null } },
      parseDOM: [1, 2, 3, 4, 5, 6].map((level) => ({
        tag: `h${level}`,
        getAttrs: (el: HTMLElement) => ({ level: Math.min(level, 3), ...blockAttrs(el) }),
      })),
      toDOM: (node): DOMOutputSpec => [`h${node.attrs.level}`, blockDom(node), 0],
    },
    bullet_list: {
      group: "block",
      content: "list_item+",
      parseDOM: [{ tag: "ul" }],
      toDOM: (): DOMOutputSpec => ["ul", { dir: "auto" }, 0],
    },
    ordered_list: {
      group: "block",
      content: "list_item+",
      attrs: { order: { default: 1 } },
      parseDOM: [
        {
          tag: "ol",
          getAttrs: (el) => ({ order: +((el as HTMLElement).getAttribute("start") ?? 1) || 1 }),
        },
      ],
      toDOM: (node): DOMOutputSpec => [
        "ol",
        node.attrs.order === 1 ? { dir: "auto" } : { dir: "auto", start: String(node.attrs.order) },
        0,
      ],
    },
    list_item: {
      content: "paragraph block*",
      defining: true,
      parseDOM: [{ tag: "li" }],
      toDOM: (): DOMOutputSpec => ["li", 0],
    },
    ...tables,
    image: {
      group: "block",
      atom: true,
      draggable: true,
      attrs: {
        src: { default: "" },
        width: { default: 50 },
        align: { default: "center" },
        caption: { default: "" },
      },
      // Pictures come back only from edits' own copies; others are added
      // through the writer (pasted data URLs, see writer.ts).
      parseDOM: [
        {
          tag: "figure[data-picture]",
          getAttrs: (el) => {
            const e = el as HTMLElement;
            return {
              src: e.dataset.picture ?? "",
              width: +(e.dataset.width ?? 50) || 50,
              align: e.dataset.align ?? "center",
              caption: e.dataset.caption ?? "",
            };
          },
        },
      ],
      toDOM: (node): DOMOutputSpec => [
        "figure",
        {
          "data-picture": node.attrs.src,
          "data-width": String(node.attrs.width),
          "data-align": node.attrs.align,
          "data-caption": node.attrs.caption,
        },
      ],
    },
    page_break: {
      group: "block",
      atom: true,
      parseDOM: [{ tag: "hr.page-break" }],
      toDOM: (): DOMOutputSpec => ["hr", { class: "page-break" }],
    },
    text: { group: "inline" },
    hard_break: {
      inline: true,
      group: "inline",
      selectable: false,
      parseDOM: [{ tag: "br" }],
      toDOM: (): DOMOutputSpec => ["br"],
    },
  },
  marks: {
    strong: {
      parseDOM: [
        { tag: "strong" },
        { tag: "b", getAttrs: (el) => (el as HTMLElement).style.fontWeight !== "normal" && null },
        {
          style: "font-weight",
          getAttrs: (v) => (/^(bold(er)?|[6-9]\d\d)$/.test(v as string) ? null : false),
        },
      ],
      toDOM: (): DOMOutputSpec => ["strong", 0],
    },
    em: {
      parseDOM: [{ tag: "i" }, { tag: "em" }, { style: "font-style=italic" }],
      toDOM: (): DOMOutputSpec => ["em", 0],
    },
    underline: {
      parseDOM: [
        { tag: "u" },
        { style: "text-decoration", getAttrs: (v) => ((v as string).includes("underline") ? null : false) },
      ],
      toDOM: (): DOMOutputSpec => ["u", 0],
    },
    strike: {
      parseDOM: [
        { tag: "s" },
        { tag: "del" },
        { tag: "strike" },
        {
          style: "text-decoration",
          getAttrs: (v) => ((v as string).includes("line-through") ? null : false),
        },
      ],
      toDOM: (): DOMOutputSpec => ["s", 0],
    },
    sup: {
      excludes: "sub sup",
      parseDOM: [{ tag: "sup" }],
      toDOM: (): DOMOutputSpec => ["sup", 0],
    },
    sub: {
      excludes: "sub sup",
      parseDOM: [{ tag: "sub" }],
      toDOM: (): DOMOutputSpec => ["sub", 0],
    },
    font: {
      attrs: { family: { default: "" } },
      parseDOM: [
        {
          style: "font-family",
          getAttrs: (v) => {
            const family = (v as string)
              .split(",")[0]
              .trim()
              .replace(/^["']|["']$/g, "");
            return family ? { family } : false;
          },
        },
      ],
      toDOM: (m: Mark): DOMOutputSpec => ["span", { style: `font-family: "${m.attrs.family}"` }, 0],
    },
    size: {
      attrs: { size: { default: 11 } },
      parseDOM: [
        {
          style: "font-size",
          getAttrs: (v) => {
            const size = sizePt(v as string);
            return size ? { size } : false;
          },
        },
      ],
      toDOM: (m: Mark): DOMOutputSpec => ["span", { style: `font-size: ${m.attrs.size}pt` }, 0],
    },
    color: {
      attrs: { color: { default: "#000000" } },
      parseDOM: [
        {
          style: "color",
          getAttrs: (v) => {
            const color = hexColor(v as string);
            return color && color !== "#000000" ? { color } : false;
          },
        },
      ],
      toDOM: (m: Mark): DOMOutputSpec => ["span", { style: `color: ${m.attrs.color}` }, 0],
    },
  },
});

/** Drops nodes and marks the schema does not know, so a newer file still opens. */
export function cleanJson(j: unknown): unknown {
  if (!j || typeof j !== "object") return j;
  const o = j as { type?: string; content?: unknown[]; marks?: { type: string }[] };
  const out: Record<string, unknown> = { ...o };
  if (Array.isArray(o.content)) {
    out.content = o.content
      .filter((c) => c && typeof c === "object" && (c as { type?: string }).type! in schema.nodes)
      .map(cleanJson);
  }
  if (Array.isArray(o.marks)) out.marks = o.marks.filter((m) => m.type in schema.marks);
  return out;
}
