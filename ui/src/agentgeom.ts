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
