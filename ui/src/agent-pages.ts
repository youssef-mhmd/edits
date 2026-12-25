/** Agent tools for organising pages: move, turn, delete, insert, crop, headers (M12). Extract, split and merge write files and run in Rust (`agent/files.rs`). */
import {
  pagesCrop,
  pagesDecorate,
  pagesDelete,
  pagesDuplicate,
  pagesInsertBlank,
  pagesInsertImages,
  pagesInsertPdf,
  pagesMove,
  pagesRotate,
  pagesUndecorate,
  type Changed,
  type Decor,
} from "./api";
import {
  AgentError,
  color,
  fileExists,
  pathArg,
  status,
  viewerOf,
  type AgentHost,
  type Args,
  type Handler,
} from "./agent-util";
import type { Viewer } from "./viewer";

const MM = 72 / 25.4;
const SIZES: Record<string, [number, number]> = {
  a4: [210, 297],
  a5: [148, 210],
  a3: [297, 420],
  letter: [215.9, 279.4],
  legal: [215.9, 355.6],
};

/** Page numbers from 1 in `args[key]` (all pages when absent and `all`), as sorted indexes. */
export function pagesArg(v: Viewer, a: Args, key = "pages", all = false): number[] {
  const p = a[key];
  if (p === undefined && all) return [...Array(v.pageCount).keys()];
  if (!Array.isArray(p) || !p.length)
    throw new AgentError(`\`${key}\` must be a list of page numbers (from 1)`);
  for (const n of p)
    if (!Number.isInteger(n) || n < 1 || n > v.pageCount)
      throw new AgentError(`\`${key}\`: page ${n} is out of range: pages are 1 to ${v.pageCount}`);
  return [...new Set(p as number[])].map((n) => n - 1).sort((x, y) => x - y);
}

/** A position between pages: 1 is before the first page, page count + 1 after the last. */
function atArg(v: Viewer, a: Args, key: string): number {
  const n = a[key] ?? v.pageCount + 1;
  if (!Number.isInteger(n) || (n as number) < 1 || (n as number) > v.pageCount + 1)
    throw new AgentError(`\`${key}\` must be 1 to ${v.pageCount + 1} (the position the new pages take)`);
  return (n as number) - 1;
}

const DECOR: Decor = {
  header: ["", "", ""],
  footer: ["", "", ""],
  size: 10,
  color: [0, 0, 0],
  margin: 24,
  offset: 0,
  arabic_digits: false,
  watermark: "",
  watermark_size: 72,
  watermark_color: [0.6, 0.6, 0.6],
  watermark_opacity: 0.3,
};

function three(a: Args, key: string): [string, string, string] {
  const x = a[key];
  if (x === undefined) return ["", "", ""];
  if (!Array.isArray(x) || x.length !== 3 || !x.every((s) => typeof s === "string"))
    throw new AgentError(
      `\`${key}\` must be three strings: [left, centre, right]; {n} and {total} are filled in`,
    );
  return x as [string, string, string];
}

const pageResult = (tab: number, c: Changed, v: Viewer) => ({
  ...status(tab, c),
  pages: c.info?.page_count ?? v.pageCount,
});

export function pageTools(h: AgentHost): Record<string, Handler> {
  /** Runs a page change; the tab gets a new viewer when the page list changed. */
  async function pageEdit(a: Args, fn: (doc: number, v: Viewer) => Promise<Changed>) {
    const { tab, v } = viewerOf(h, a);
    const c = await h.edit(tab.id, (doc) => fn(doc, v));
    return pageResult(tab.id, c, v);
  }

  return {
    pages_move: (a) =>
      pageEdit(a, (doc, v) => {
        const pages = pagesArg(v, a);
        return pagesMove(doc, pages, atArg(v, a, "before"));
      }),
    pages_rotate: (a) =>
      pageEdit(a, (doc, v) => {
        const deg = a.degrees as number;
        if (![90, 180, 270, -90].includes(deg)) throw new AgentError("`degrees` must be 90, 180, 270 or -90");
        return pagesRotate(doc, pagesArg(v, a, "pages", true), (((deg / 90) % 4) + 4) % 4);
      }),
    pages_delete: (a) =>
      pageEdit(a, (doc, v) => {
        const pages = pagesArg(v, a);
        if (pages.length >= v.pageCount) throw new AgentError("a document keeps at least one page");
        return pagesDelete(doc, pages);
      }),
    pages_duplicate: (a) => pageEdit(a, (doc, v) => pagesDuplicate(doc, pagesArg(v, a))),
    pages_insert_blank: (a) =>
      pageEdit(a, (doc, v) => {
        const at = atArg(v, a, "at");
        const count = (a.count as number) ?? 1;
        if (!Number.isInteger(count) || count < 1 || count > 500)
          throw new AgentError("`count` must be 1 to 500");
        // Like the page beside it, unless a size is given.
        const near = v.info.pages[Math.max(0, Math.min(at, v.pageCount - 1))];
        let [w, hh] = [near?.w ?? 595, near?.h ?? 842];
        if (typeof a.size === "string") {
          const s = SIZES[a.size];
          if (!s) throw new AgentError(`\`size\` must be one of ${Object.keys(SIZES).join(", ")}`);
          [w, hh] = a.landscape === true ? [s[1] * MM, s[0] * MM] : [s[0] * MM, s[1] * MM];
        }
        return pagesInsertBlank(doc, at, w, hh, count);
      }),
    pages_insert_pdf: (a) =>
      pageEdit(a, async (doc, v) => {
        const path = pathArg(a);
        if (!(await fileExists(path))) throw new AgentError(`${path} does not exist`);
        const pages = Array.isArray(a.pages) ? (a.pages as number[]).map((n) => n - 1) : null;
        return pagesInsertPdf(doc, atArg(v, a, "at"), path, pages);
      }),
    pages_insert_images: (a) =>
      pageEdit(a, async (doc, v) => {
        if (!Array.isArray(a.paths) || !a.paths.length)
          throw new AgentError("`paths` must list PNG or JPEG files");
        const paths = (a.paths as string[]).map((p) => pathArg({ ...a, p }, "p"));
        return pagesInsertImages(doc, atArg(v, a, "at"), paths);
      }),
    pages_crop: (a) =>
      pageEdit(a, (doc, v) => {
        const pages = pagesArg(v, a, "pages", true);
        if (a.box === null || a.remove === true)
          return pagesCrop(
            doc,
            pages.map((page) => ({ page, margins: null })),
          );
        const b = a.box as number[];
        if (!Array.isArray(b) || b.length !== 4)
          throw new AgentError("`box` must be [x0, y0, x1, y1] in points (what to keep)");
        return pagesCrop(
          doc,
          pages.map((page) => {
            const { w, h: ph } = v.info.pages[page];
            const [x0, y0, x1, y1] = [
              Math.min(b[0], b[2]),
              Math.min(b[1], b[3]),
              Math.max(b[0], b[2]),
              Math.max(b[1], b[3]),
            ];
            if (x1 - x0 < 10 || y1 - y0 < 10)
              throw new AgentError("`box` must keep at least 10 points each way");
            return { page, margins: [x0 / w, y0 / ph, Math.max(0, 1 - x1 / w), Math.max(0, 1 - y1 / ph)] };
          }),
        );
      }),
    header_footer: (a) =>
      pageEdit(a, (doc, v) => {
        const pages = pagesArg(v, a, "pages", true);
        if (a.remove === true) return pagesUndecorate(doc, pages);
        const d: Decor = {
          ...DECOR,
          header: three(a, "header"),
          footer: three(a, "footer"),
          size: typeof a.size === "number" ? a.size : DECOR.size,
          color: color(a, "color", DECOR.color),
          margin: typeof a.margin === "number" ? a.margin : DECOR.margin,
          offset: typeof a.offset === "number" ? a.offset : 0,
          arabic_digits: a.arabic_digits === true,
          watermark: typeof a.watermark === "string" ? a.watermark : "",
        };
        if (![...d.header, ...d.footer, d.watermark].some((s) => s))
          throw new AgentError("give `header`, `footer` or `watermark` (or `remove: true`)");
        return pagesDecorate(doc, pages, d);
      }),
  };
}
