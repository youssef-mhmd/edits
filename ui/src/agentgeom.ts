/**
 * Agent geometry: PDF points (top-left origin, page /Rotate applied, as the
 * page is shown) to and from the page fractions the commands take.
 */
import type { PageSize } from "./api";

function num(v: unknown): number {
  if (typeof v !== "number" || !Number.isFinite(v)) throw new Error(`expected a number, got ${String(v)}`);
  return v;
}

export function toFractions(page: PageSize, pts: number[][]): number[][] {
  return pts.map((p) => [num(p[0]) / page.w, num(p[1]) / page.h]);
}

export function toPoints(page: PageSize, fr: number[][]): number[][] {
  return fr.map((f) => [num(f[0]) * page.w, num(f[1]) * page.h]);
}

function rect(r: number[]): number[] {
  if (!Array.isArray(r) || r.length !== 4) throw new Error("a rectangle is 4 numbers: [x0, y0, x1, y1]");
  const [a, b, c, d] = r.map(num);
  return [Math.min(a, c), Math.min(b, d), Math.max(a, c), Math.max(b, d)];
}

export function rectToFractions(page: PageSize, r: number[]): number[] {
  const [x0, y0, x1, y1] = rect(r);
  return [x0 / page.w, y0 / page.h, x1 / page.w, y1 / page.h];
}

export function rectToPoints(page: PageSize, r: number[]): number[] {
  const [x0, y0, x1, y1] = rect(r);
  return [x0 * page.w, y0 * page.h, x1 * page.w, y1 * page.h];
}

const r2 = (n: number) => Math.round(n * 100) / 100;

/**
 * Page sizes in points for `open` (M14): the first page's, whether they vary,
 * and when they do, each run of pages of one size ("1-3").
 */
export function pageSizes(pages: PageSize[]): {
  page_size: { width: number; height: number } | null;
  sizes_vary: boolean;
  page_sizes?: { pages: string; width: number; height: number }[];
} {
  const runs: { from: number; to: number; width: number; height: number }[] = [];
  pages.forEach((p, i) => {
    const [width, height] = [r2(p.w), r2(p.h)];
    const last = runs[runs.length - 1];
    if (last && last.width === width && last.height === height) last.to = i + 1;
    else runs.push({ from: i + 1, to: i + 1, width, height });
  });
  const first = runs[0] ? { width: runs[0].width, height: runs[0].height } : null;
  const vary = runs.some((r) => r.width !== runs[0].width || r.height !== runs[0].height);
  if (!vary) return { page_size: first, sizes_vary: false };
  const page_sizes = runs.map((r) => ({
    pages: r.from === r.to ? String(r.from) : `${r.from}-${r.to}`,
    width: r.width,
    height: r.height,
  }));
  return { page_size: first, sizes_vary: true, page_sizes };
}

/** What was drawn as `LayoutView` gives it (boxes in fractions). */
interface Drawn {
  rect: number[];
  runs_over?: number[][];
}

/**
 * A layout report for agents (M14): its box and the boxes its lines run
 * over in points, to a hundredth; the rest as it is.
 */
export function layoutToPoints<D extends Drawn>(page: PageSize, d: D): D {
  const pts = (r: number[]) => rectToPoints(page, r).map(r2);
  const out: D = { ...d, rect: pts(d.rect) };
  if (d.runs_over) out.runs_over = d.runs_over.map(pts);
  return out;
}

/** `rect` (fractions) moved across so that it is in the middle of `span` (M14). */
export function centered(rect: number[], span: [number, number]): number[] {
  const dx = (span[0] + span[1]) / 2 - (rect[0] + rect[2]) / 2;
  return [rect[0] + dx, rect[1], rect[2] + dx, rect[3]];
}

/**
 * The left and right margins of `page` as fractions: `margins` (left, top,
 * right, bottom, points) or `fallback` points on each side; the whole page
 * when they leave no room.
 */
export function marginSpan(page: PageSize, margins: number[] | null, fallback: number): [number, number] {
  const [l, r] = margins ? [margins[0], margins[2]] : [fallback, fallback];
  const span: [number, number] = [l / page.w, 1 - r / page.w];
  return span[1] > span[0] ? span : [0, 1];
}
