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
