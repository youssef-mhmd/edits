/** Agent tools for the Comment tab: markup, notes, text boxes, shapes, ink and stamps (M12). */
import {
  annotAdd,
  annotMove,
  annotRemove,
  annotResize,
  annotStyle,
  annotsAll,
  type AnnotKind,
  type AnnotStyle,
  type NewAnnot,
} from "./api";
import {
  AgentError,
  centered,
  centerSpan,
  color,
  fitArg,
  matchRects,
  pageIndex,
  pointsFr,
  rectFr,
  status,
  viewerOf,
  type AgentHost,
  type Args,
  type Handler,
} from "./agent-util";
import { layoutToPoints } from "./agentgeom";
import type { Viewer } from "./viewer";

const MARKUP = ["highlight", "underline", "strikeout", "squiggly"];
const KINDS = [...MARKUP, "note", "freetext", "square", "circle", "line", "ink", "stamp"];
/** Kinds drawn in a box, which `center` can place. */
const BOXED = ["freetext", "square", "circle", "stamp"];
/** A note's icon, points. */
const NOTE = 24;

/** Union of boxes (fractions). */
const union = (rs: number[][]) => [
  Math.min(...rs.map((r) => r[0])),
  Math.min(...rs.map((r) => r[1])),
  Math.max(...rs.map((r) => r[2])),
  Math.max(...rs.map((r) => r[3])),
];

/** The box a non-markup comment goes in: `rect`, or the matched text's box. */
async function boxOf(v: Viewer, page: number, a: Args): Promise<number[] | null> {
  if (a.rect !== undefined) return rectFr(v, page, a.rect);
  if (a.match !== undefined) return union((await matchRects(v, page, a))[0]);
  return null;
}

export function commentTools(h: AgentHost): Record<string, Handler> {
  async function annotate(a: Args) {
    const { tab, v } = viewerOf(h, a);
    const page = pageIndex(v, a);
    const kind = a.kind as string;
    if (!KINDS.includes(kind)) throw new AgentError(`\`kind\` must be one of ${KINDS.join(", ")}`);
    const { markup, draw } = h.colors();
    const base: NewAnnot = {
      page,
      kind: kind as AnnotKind,
      color: color(a, "color", MARKUP.includes(kind) ? markup : draw),
      author: h.author(),
    };
    if (a.fill !== undefined) base.fill = a.fill === null ? null : color(a, "fill", draw);
    if (typeof a.opacity === "number") base.opacity = a.opacity;
    if (typeof a.width === "number") base.width = a.width;
    if (typeof a.contents === "string") base.contents = a.contents;
    if (typeof a.font_size === "number") base.font_size = a.font_size;
    // Only text boxes fit their text; checked before anything is added.
    const fit = fitArg(a);
    if (fit && kind !== "freetext") throw new AgentError("`fit` is for freetext only");
    const span = await centerSpan(v, page, a);
    if (span && !BOXED.includes(kind)) throw new AgentError(`\`center\` is for ${BOXED.join(", ")} only`);
    if (a.each === true && !(MARKUP.includes(kind) && Array.isArray(a.rects)))
      throw new AgentError("`each` is for markup given `rects`");
    const box = async () => {
      const b = await boxOf(v, page, a);
      return b && span ? centered(b, span) : b;
    };
    const size = v.info.pages[page];
    let adds: NewAnnot[];
    if (MARKUP.includes(kind)) {
      // Text markup: one rectangle per line, from the matched text or given.
      if (a.match !== undefined) adds = (await matchRects(v, page, a)).map((rects) => ({ ...base, rects }));
      else if (Array.isArray(a.rects) && a.rects.length) {
        const rects = (a.rects as unknown[]).map((r) => rectFr(v, page, r, "rects"));
        // `each` (M14): one annotation per box, so each can be removed alone.
        adds = a.each === true ? rects.map((r) => ({ ...base, rects: [r] })) : [{ ...base, rects }];
      } else throw new AgentError("markup needs `match` (text on the page) or `rects`");
    } else if (kind === "note") {
      // A note's icon goes at the top right of the matched text, or at `rect`'s top left.
      const b = await boxOf(v, page, a);
      if (!b) throw new AgentError("a note needs `rect` (its top left is used) or `match`");
      const [x, y] = a.rect !== undefined ? [b[0], b[1]] : [b[2], b[1]];
      adds = [
        {
          ...base,
          rect: [x, y, x + NOTE / size.w, y + NOTE / size.h],
          contents: (a.contents as string) ?? "",
        },
      ];
    } else if (kind === "freetext" || kind === "square" || kind === "circle") {
      const b = await box();
      if (!b) throw new AgentError(`${kind} needs \`rect\` or \`match\``);
      if (kind === "freetext" && typeof a.contents !== "string")
        throw new AgentError("freetext needs `contents`");
      adds = [
        {
          ...base,
          rect: b,
          font_size: base.font_size ?? (kind === "freetext" ? 12 : undefined),
          ...(kind === "freetext" ? { report: true, ...(fit ? { fit } : {}) } : {}),
        },
      ];
    } else if (kind === "line") {
      if (!Array.isArray(a.line) || a.line.length !== 4)
        throw new AgentError("line needs `line`: [x1, y1, x2, y2]");
      const [p, q] = pointsFr(v, page, [a.line.slice(0, 2), a.line.slice(2)], "line");
      adds = [{ ...base, line: [...p, ...q], arrow: a.arrow === true }];
    } else if (kind === "ink") {
      if (!Array.isArray(a.ink) || !a.ink.length)
        throw new AgentError("ink needs `ink`: strokes of [x, y] points");
      adds = [{ ...base, ink: (a.ink as unknown[]).map((s) => pointsFr(v, page, s, "ink")) }];
    } else {
      // stamp: a word, or a picture
      const b = await box();
      if (!b) throw new AgentError("a stamp needs `rect` or `match`");
      if (typeof a.image_path === "string") adds = [{ ...base, rect: b, image_path: a.image_path }];
      else
        adds = [
          { ...base, rect: b, label: (a.label as string) ?? "APPROVED", font_size: base.font_size ?? 20 },
        ];
    }
    const ids: number[] = [];
    let last = null;
    for (const add of adds) {
      last = await h.edit(tab.id, (doc) => annotAdd(doc, add));
      if (last.id !== null) ids.push(last.id);
    }
    // A text box says what it drew: its box, lines, and how far it ran past the box given.
    const layout = last?.layout ? { layout: layoutToPoints(size, last.layout) } : {};
    return { ids, page: page + 1, ...layout, ...(last ? status(tab.id, last) : {}) };
  }

  /** The annotation `args.id` and its page. */
  async function find(v: Viewer, a: Args) {
    const id = a.id as number;
    const found = (await annotsAll(v.info.doc)).find((x) => x.id === id);
    if (!found) throw new AgentError(`no annotation ${id}; see annotations`);
    return found;
  }

  return {
    annotate,
    annotation_update: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const an = await find(v, a);
      const size = v.info.pages[an.page];
      let last = null;
      if (a.move !== undefined) {
        const m = a.move as number[];
        if (!Array.isArray(m) || m.length !== 2 || !m.every(Number.isFinite))
          throw new AgentError("`move` must be [dx, dy] in points");
        last = await h.edit(tab.id, (doc) => annotMove(doc, an.id, m[0] / size.w, m[1] / size.h));
      }
      if (a.rect !== undefined) {
        const r = rectFr(v, an.page, a.rect);
        last = await h.edit(tab.id, (doc) => annotResize(doc, an.id, r));
      }
      const style: AnnotStyle = {};
      if (a.color !== undefined) style.color = color(a, "color", [0, 0, 0]);
      if (a.fill !== undefined) style.fill = a.fill === null ? null : color(a, "fill", [1, 1, 1]);
      if (typeof a.width === "number") style.width = a.width;
      if (typeof a.opacity === "number") style.opacity = a.opacity;
      if (typeof a.contents === "string") style.contents = a.contents;
      if (typeof a.font_size === "number") style.font_size = a.font_size;
      if (Object.keys(style).length) last = await h.edit(tab.id, (doc) => annotStyle(doc, an.id, style));
      // Centred last, as its box is now.
      const span = await centerSpan(v, an.page, a);
      if (span) {
        const now = await find(v, a);
        const dx = centered(now.rect, span)[0] - now.rect[0];
        last = await h.edit(tab.id, (doc) => annotMove(doc, an.id, dx, 0));
      }
      if (!last)
        throw new AgentError(
          "nothing to change: pass move, rect, center, color, fill, width, opacity, contents or font_size",
        );
      return { id: an.id, ...status(tab.id, last) };
    },
    annotation_remove: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const an = await find(v, a);
      return status(tab.id, await h.edit(tab.id, (doc) => annotRemove(doc, an.id)));
    },
  };
}
