/** Agent tools for editing page content: paragraphs, objects, links, bookmarks, page items, scan text (M12). */
import {
  bookmarkEdit,
  itemPicture,
  itemSet,
  itemsPage,
  itemsSet,
  linkSet,
  paragraphsPage,
  objectSet,
  paragraphJoin,
  paragraphSet,
  paragraphSplit,
  scanSet,
  type BookmarkOp,
  type EditTarget,
  type ItemKind,
  type ItemView,
  type ParaStylePatch,
  type TextStyle,
} from "./api";
import {
  AgentError,
  centered,
  centerSpan,
  color,
  errorText,
  fitArg,
  notEditing,
  pageIndex,
  pathArg,
  pickByText,
  rectFr,
  status,
  viewerOf,
  type AgentHost,
  type Args,
  type Handler,
} from "./agent-util";
import { layoutToPoints, rectToPoints } from "./agentgeom";
import type { Viewer } from "./viewer";

/** Text of a page item (a text box's text, a table's cells), or "" for others. */
function itemText(kind: { type: string; text?: string; cells?: string[][] }): string {
  if (kind.type === "text") return kind.text ?? "";
  if (kind.type === "table") return (kind.cells ?? []).map((r) => r.join(" ")).join(" ");
  return "";
}

const STYLE: TextStyle = {
  font: "",
  bold: false,
  italic: false,
  size: 12,
  color: [0, 0, 0],
  align: "start",
  rtl: null,
  line_height: 1.2,
};

/** A text style from the agent: any of font, bold, italic, size, color, align, rtl. */
function textStyle(s: unknown): TextStyle {
  const o = (s && typeof s === "object" ? s : {}) as Partial<TextStyle>;
  return { ...STYLE, ...o, color: color(o as Args, "color", STYLE.color) };
}

/** An item's kind from the agent's short form, with the app's defaults. */
async function kindOf(v: Viewer, a: Args): Promise<ItemKind> {
  const stroke = color(a, "color", [0, 0, 0]);
  const width = typeof a.width === "number" ? a.width : 1;
  const fill = a.fill === undefined || a.fill === null ? null : color(a, "fill", [1, 1, 1]);
  switch (a.type) {
    case "text":
      if (typeof a.text !== "string") throw new AgentError("a text item needs `text`");
      return {
        type: "text",
        text: a.text,
        style: textStyle(a.style),
        fill,
        border: a.border ? color(a, "border", [0, 0, 0]) : null,
        border_width: typeof a.border_width === "number" ? a.border_width : 0,
        padding: 4,
      };
    case "image": {
      const pic = await itemPicture(v.info.doc, pathArg(a));
      return { type: "image", image: pic.image };
    }
    case "rect":
    case "ellipse":
      return { type: "shape", ellipse: a.type === "ellipse", stroke, width, fill };
    case "line":
    case "arrow":
      return {
        type: "line",
        flip: a.flip === true,
        reverse: false,
        color: stroke,
        width,
        arrow: a.type === "arrow",
      };
    case "table": {
      const cells = a.cells as string[][];
      if (
        !Array.isArray(cells) ||
        !cells.length ||
        !cells.every((r) => Array.isArray(r) && r.length === cells[0].length)
      )
        throw new AgentError("a table needs `cells`: rows of the same number of strings");
      const cols = cells[0].length;
      const style = textStyle(a.style);
      return {
        type: "table",
        widths: Array.isArray(a.widths) ? (a.widths as number[]) : Array(cols).fill(100),
        heights: Array.isArray(a.heights) ? (a.heights as number[]) : cells.map(() => 20),
        cells: cells.map((r) => r.map(String)),
        style: { ...style, size: Math.min(style.size, 11) },
        rtl: style.rtl ?? cells.flat().some((c) => /[֐-ࣿ]/.test(c)),
        border: [0, 0, 0],
        border_width: 0.75,
        header: a.header === false ? null : [0.9, 0.9, 0.9],
        padding: 3,
      };
    }
    default:
      throw new AgentError("`type` must be text, image, rect, ellipse, line, arrow or table");
  }
}

const r2 = (n: number) => Math.round(n * 100) / 100;

/** An optional `move`: [dx, dy] in points. */
function moveArg(a: Args): [number, number] | null {
  const m = a.move;
  if (m === undefined || m === null) return null;
  if (!Array.isArray(m) || m.length !== 2 || !m.every((n) => typeof n === "number" && Number.isFinite(n)))
    throw new AgentError("`move` must be [dx, dy] in points (x to the right, y down)");
  return [m[0], m[1]];
}

/** An optional `occurrence` (from 1). */
function occurrenceArg(a: Args): number | undefined {
  return a.occurrence === undefined || a.occurrence === null ? undefined : (a.occurrence as number);
}

/** A paragraph's id: `id`, or the paragraph on the page with the text `find` (M14). */
async function paragraphId(v: Viewer, page: number, a: Args): Promise<string> {
  if (typeof a.id === "string" && a.id) return a.id;
  if (typeof a.find !== "string")
    throw new AgentError("give the paragraph's `id` (see paragraphs) or `find`: its text");
  const list = await paragraphsPage(v.info.doc, page);
  try {
    const p = await pickByText(
      list,
      (p) => p.text,
      (p) => p.id,
      a.find,
      "paragraph",
      occurrenceArg(a),
    );
    return p.id;
  } catch (e) {
    throw new AgentError(`page ${page + 1}: ${errorText(e)}`);
  }
}

/** Bookmark path from the agent (positions from 1) as indexes. */
function bpath(a: Args, key: string): number[] {
  const p = a[key];
  if (!Array.isArray(p) || !p.length || !p.every((n) => Number.isInteger(n) && n >= 1))
    throw new AgentError(`\`${key}\` must be positions from 1, top level first, e.g. [2, 1]`);
  return (p as number[]).map((n) => n - 1);
}

export function contentTools(h: AgentHost): Record<string, Handler> {
  return {
    paragraph_set: async (a) => {
      const { tab, v } = viewerOf(h, a);
      notEditing(v);
      const page = pageIndex(v, a);
      const style: ParaStylePatch = {};
      if (typeof a.family === "string") style.family = a.family;
      if (typeof a.bold === "boolean") style.bold = a.bold;
      if (typeof a.italic === "boolean") style.italic = a.italic;
      if (typeof a.underline === "boolean") style.underline = a.underline;
      if (typeof a.size === "number") style.size = a.size;
      if (a.color !== undefined) style.color = color(a, "color", [0, 0, 0]);
      if (typeof a.align === "string") style.align = a.align as ParaStylePatch["align"];
      if (a.script !== undefined) {
        if (a.script !== "super" && a.script !== "sub" && a.script !== "none")
          throw new AgentError("`script` must be super, sub or none");
        style.script = a.script;
      }
      if (a.delete === true && (a.text !== undefined || a.start !== undefined || a.end !== undefined))
        throw new AgentError(
          "`delete` takes the paragraph's text away: give no `text`, `start` or `end` with it",
        );
      // Deleting is setting no text, as before: one undo step.
      const text = a.delete === true ? "" : typeof a.text === "string" ? a.text : null;
      const hasStyle = Object.keys(style).length > 0;
      const size = v.info.pages[page];
      const move = moveArg(a);
      const shift: [number, number] | null = move ? [move[0] / size.w, move[1] / size.h] : null;
      const center = await centerSpan(v, page, a);
      if (text === null && !hasStyle && !shift && !center)
        throw new AgentError(
          "give `text`, `move`, `center`, `delete` or a style (family, bold, italic, underline, size, color, align, script)",
        );
      let range: [number, number] | null = null;
      if (a.start !== undefined || a.end !== undefined) {
        const [s, e] = [a.start, a.end];
        if (
          !Number.isInteger(s) ||
          !Number.isInteger(e) ||
          (s as number) < 0 ||
          (e as number) <= (s as number)
        )
          throw new AgentError("`start` and `end` must be whole numbers with start < end");
        if (!hasStyle) throw new AgentError("`start` and `end` need a style to apply");
        range = [s as number, e as number];
      }
      const id = await paragraphId(v, page, a);
      const c = await h.edit(tab.id, (doc) =>
        paragraphSet(doc, page, id, text, hasStyle ? style : null, range, true, shift, center),
      );
      return {
        ...(a.id === undefined ? { id } : {}),
        ...(c.layout ? { layout: layoutToPoints(size, c.layout) } : {}),
        ...status(tab.id, c),
      };
    },
    paragraph_split: async (a) => {
      const { tab, v } = viewerOf(h, a);
      notEditing(v);
      const page = pageIndex(v, a);
      return status(tab.id, await h.edit(tab.id, (doc) => paragraphSplit(doc, page, String(a.line))));
    },
    paragraph_join: async (a) => {
      const { tab, v } = viewerOf(h, a);
      notEditing(v);
      const page = pageIndex(v, a);
      return status(
        tab.id,
        await h.edit(tab.id, (doc) => paragraphJoin(doc, page, String(a.upper), String(a.lower))),
      );
    },
    scan_set: async (a) => {
      const { tab, v } = viewerOf(h, a);
      notEditing(v);
      const page = pageIndex(v, a);
      return status(
        tab.id,
        await h.edit(tab.id, (doc) => scanSet(doc, page, String(a.id), String(a.text ?? ""))),
      );
    },
    object_set: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const page = pageIndex(v, a);
      const id = String(a.id);
      let change: Parameters<typeof objectSet>[3];
      if (a.delete === true) change = { type: "delete" };
      else if (typeof a.replace_path === "string")
        change = {
          type: "replace",
          picture: (await itemPicture(v.info.doc, pathArg(a, "replace_path"))).image,
        };
      else if (a.rect !== undefined) change = { type: "place", rect: rectFr(v, page, a.rect) };
      else
        throw new AgentError(
          "give `rect` (move or resize), `replace_path` (a new picture) or `delete: true`",
        );
      return status(tab.id, await h.edit(tab.id, (doc) => objectSet(doc, page, id, change)));
    },
    link_set: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const page = pageIndex(v, a);
      const id = typeof a.id === "string" ? a.id : null;
      let target: EditTarget | undefined;
      if (typeof a.uri === "string") target = { type: "uri", uri: a.uri };
      else if (a.dest_page !== undefined) {
        const to = pageIndex(v, a, "dest_page");
        // Link targets are kept in PDF user space: y from the bottom.
        const top = typeof a.dest_y === "number" ? v.info.pages[to].h - a.dest_y : null;
        target = { type: "page", page: to, top };
      }
      if (!id && a.delete !== true && (!target || a.rect === undefined))
        throw new AgentError("a new link needs `rect` and `uri` or `dest_page`");
      const change = {
        ...(a.rect !== undefined ? { rect: rectFr(v, page, a.rect) } : {}),
        ...(target ? { target } : {}),
        ...(a.delete === true ? { delete: true } : {}),
      };
      const c = await h.edit(tab.id, async (doc) => linkSet(doc, page, id, change));
      return { id: (c as unknown as { id?: string }).id ?? id, ...status(tab.id, c) };
    },
    bookmark_edit: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const top = (p: number) => (typeof a.y === "number" ? v.info.pages[p].h - a.y : null);
      let op: BookmarkOp;
      switch (a.op) {
        case "add": {
          const page = pageIndex(v, a);
          if (typeof a.title !== "string" || !a.title) throw new AgentError("`title` is needed");
          op = { op: "add", at: bpath(a, "at"), title: a.title, page, top: top(page) };
          break;
        }
        case "rename":
          if (typeof a.title !== "string" || !a.title) throw new AgentError("`title` is needed");
          op = { op: "rename", path: bpath(a, "path"), title: a.title };
          break;
        case "retarget": {
          const page = pageIndex(v, a);
          op = { op: "retarget", path: bpath(a, "path"), page, top: top(page) };
          break;
        }
        case "delete":
          op = { op: "delete", path: bpath(a, "path") };
          break;
        case "move":
          op = { op: "move", path: bpath(a, "path"), to: bpath(a, "to") };
          break;
        default:
          throw new AgentError("`op` must be add, rename, retarget, delete or move");
      }
      const c = await h.edit(tab.id, (doc) => bookmarkEdit(doc, op));
      return status(tab.id, c);
    },
    item_add: async (a) => {
      const { tab, v } = viewerOf(h, a);
      notEditing(v);
      const page = pageIndex(v, a);
      const span = await centerSpan(v, page, a);
      const rect = span ? centered(rectFr(v, page, a.rect), span) : rectFr(v, page, a.rect);
      const fit = fitArg(a);
      if (fit && a.type !== "text" && a.type !== "table")
        throw new AgentError("`fit` is for text and table items only");
      const kind = await kindOf(v, a);
      const before = await itemsPage(v.info.doc, page);
      const item: ItemView = { id: 0, rect, group: null, kind, report: true, ...(fit ? { fit } : {}) };
      let made: ItemView | undefined;
      const c = await h.edit(tab.id, async (doc) => {
        const r = await itemsSet(doc, page, [...before, item]);
        made = r.items.find((it) => !before.some((b) => b.id === it.id));
        return r;
      });
      const size = v.info.pages[page];
      return {
        id: made?.id ?? null,
        ...(made?.layout ? { layout: layoutToPoints(size, made.layout) } : {}),
        ...status(tab.id, c),
      };
    },
    item_set: async (a) => {
      const { tab, v } = viewerOf(h, a);
      notEditing(v);
      const page = pageIndex(v, a);
      const fit = fitArg(a);
      const all = await itemsPage(v.info.doc, page);
      let it: ItemView | undefined;
      if (typeof a.id === "number") {
        it = all.find((x) => x.id === a.id);
        if (!it) throw new AgentError(`there is no item ${a.id} on page ${page + 1}; see items`);
      } else if (typeof a.find === "string") {
        // By its text (M14): text boxes and tables.
        try {
          it = await pickByText(
            all,
            (x) => itemText(x.kind),
            (x) => x.id,
            a.find,
            "item",
            occurrenceArg(a),
          );
        } catch (e) {
          throw new AgentError(`page ${page + 1}: ${errorText(e)}`);
        }
      } else throw new AgentError("give the item's `id` (see items) or `find`: its text");
      const id = it.id;
      if (fit && it.kind.type !== "text" && it.kind.type !== "table")
        throw new AgentError("`fit` is for text and table items only");
      if (a.delete === true) {
        const c = await h.edit(tab.id, (doc) => itemSet(doc, page, id, null, null, true));
        return { id, deleted: true, ...status(tab.id, c) };
      }
      const size = v.info.pages[page];
      let rect = a.rect !== undefined ? rectFr(v, page, a.rect) : it.rect;
      const move = moveArg(a);
      if (move)
        rect = [
          rect[0] + move[0] / size.w,
          rect[1] + move[1] / size.h,
          rect[2] + move[0] / size.w,
          rect[3] + move[1] / size.h,
        ];
      const span = await centerSpan(v, page, a);
      if (span) rect = centered(rect, span);
      if (a.rect === undefined && !move && !span)
        throw new AgentError("give `rect` (a new box), `move` ([dx, dy] points), `center` or `delete: true`");
      const c = await h.edit(tab.id, (doc) => itemSet(doc, page, id, rect, fit ?? null));
      const made = c.items.find((x) => x.id === id);
      return {
        id,
        ...(made ? { rect: rectToPoints(size, made.rect).map(r2) } : {}),
        ...(made?.layout ? { layout: layoutToPoints(size, made.layout) } : {}),
        ...status(tab.id, c),
      };
    },
    items_set: async (a) => {
      const { tab, v } = viewerOf(h, a);
      notEditing(v);
      const page = pageIndex(v, a);
      if (!Array.isArray(a.items))
        throw new AgentError("`items` must be the page's whole list, as `items` gives it");
      const list: ItemView[] = (a.items as ItemView[]).map((it, i) => {
        if (!it || typeof it !== "object" || !it.kind) throw new AgentError(`items[${i}] has no \`kind\``);
        const fit = fitArg(it as unknown as Args, "fit");
        if (fit && it.kind.type !== "text" && it.kind.type !== "table")
          throw new AgentError(`items[${i}]: \`fit\` is for text and table items only`);
        return {
          id: it.id ?? 0,
          rect: rectFr(v, page, it.rect, `items[${i}].rect`),
          group: it.group ?? null,
          kind: it.kind,
          ...(fit ? { fit } : {}),
        };
      });
      const c = await h.edit(tab.id, (doc) => itemsSet(doc, page, list, true));
      const size = v.info.pages[page];
      const items = (c as unknown as { items: ItemView[] }).items.map((it) => ({
        ...it,
        rect: rectToPoints(size, it.rect),
        ...(it.layout ? { layout: layoutToPoints(size, it.layout) } : {}),
      }));
      return { items, ...status(tab.id, c) };
    },
  };
}
