// The caret and the selection of a paragraph the engine draws (M11): where
// the caret stands and how keys move it, from the layout's caret stops.
// Offsets are UTF-16 units into the text (the textarea's); x and y are in
// user space. Clusters are `[start, end, x0, x1, level]` in visual order.

import type { Caret } from "./api";

/** Where the caret stands: its offset, its x and its line. */
export interface Place {
  offset: number;
  x: number;
  line: number;
}

type Cluster = number[];

const odd = (c: Cluster) => c[4] % 2 === 1;
/** The offset at a cluster's left side, and at its right side. */
const leftOff = (c: Cluster) => (odd(c) ? c[1] : c[0]);
const rightOff = (c: Cluster) => (odd(c) ? c[0] : c[1]);
/** Where the caret stands before the cluster (reading it), and after it. */
const leading = (c: Cluster) => (odd(c) ? c[3] : c[2]);
const trailing = (c: Cluster) => (odd(c) ? c[2] : c[3]);

/** The line an offset is on: the last that starts at or before it. */
function lineOf(c: Caret, offset: number): number {
  let k = 0;
  for (let i = 0; i < c.lines.length; i++) if (c.lines[i].start <= offset) k = i;
  return k;
}

/** The caret at `offset` on line `k` (clamped to the line). It stands
 * before the cluster that starts there, or after the one that ends there
 * at the line's end; `prefer` chooses the nearest of the places it has. */
export function placeOn(c: Caret, k: number, offset: number, prefer?: number): Place {
  const l = c.lines[k];
  if (!l) return { offset, x: 0, line: k };
  const o = Math.min(Math.max(offset, l.start), l.end);
  const cl = l.clusters.filter((q) => q[1] > q[0]);
  if (cl.length === 0) return { offset: o, x: l.x, line: k };
  const lead: number[] = [];
  const trail: number[] = [];
  const inside: number[] = [];
  for (const q of cl) {
    if (q[0] === o) lead.push(leading(q));
    else if (q[1] === o) trail.push(trailing(q));
    else if (q[0] < o && o < q[1]) inside.push(leading(q));
  }
  let xs =
    prefer === undefined
      ? lead.length
        ? lead
        : trail.length
          ? trail
          : inside
      : [...lead, ...trail, ...inside];
  if (xs.length === 0) {
    // No cluster has the offset (a map older than the text): the nearest one.
    let best = cl[0];
    let d = Infinity;
    for (const q of cl) {
      const e = Math.min(Math.abs(q[0] - o), Math.abs(q[1] - o));
      if (e < d) {
        d = e;
        best = q;
      }
    }
    xs = [o <= best[0] ? leading(best) : trailing(best)];
  }
  let x = xs[0];
  if (prefer !== undefined) for (const v of xs) if (Math.abs(v - prefer) < Math.abs(x - prefer)) x = v;
  return { offset: o, x, line: k };
}

/** The caret at `offset`. Offsets past the last stop (a layout not yet
 * back) are clamped to it. */
export function placeOf(c: Caret, offset: number, prefer?: number): Place {
  return placeOn(c, lineOf(c, offset), offset, prefer);
}

/** The gap between clusters the caret stands in: 0 before the first, n after the last. */
function slotOf(cl: Cluster[], p: Place): number {
  const n = cl.length;
  let best = 0;
  let bd = Infinity;
  for (let k = 0; k <= n; k++) {
    const x = k === 0 ? cl[0][2] : k === n ? cl[n - 1][3] : (cl[k - 1][3] + cl[k][2]) / 2;
    const ours = (k > 0 && rightOff(cl[k - 1]) === p.offset) || (k < n && leftOff(cl[k]) === p.offset);
    // Gaps at the same x: the one whose offset is the caret's.
    const d = Math.abs(x - p.x) + (ours ? 0 : 1e-3);
    if (d < bd) {
      bd = d;
      best = k;
    }
  }
  return best;
}

/** One step left (-1) or right (1): across one cluster, to its boundary on
 * the side the caret now stands. At a line's end, to the next or the
 * previous line in the paragraph's direction. */
export function moveVisual(c: Caret, from: Place, dir: -1 | 1): Place {
  const l = c.lines[from.line];
  if (!l) return from;
  // Clusters with no text (a hyphen a break added) are not stops, as in `placeOn`.
  const cl = l.clusters.filter((q) => q[1] > q[0]);
  const n = cl.length;
  if (n > 0) {
    const k = slotOf(cl, from);
    if (dir > 0 && k < n) return { offset: rightOff(cl[k]), x: cl[k][3], line: from.line };
    if (dir < 0 && k > 0) return { offset: leftOff(cl[k - 1]), x: cl[k - 1][2], line: from.line };
  }
  const forward = dir > 0 !== c.rtl;
  const next = from.line + (forward ? 1 : -1);
  const nl = c.lines[next];
  if (!nl) return from;
  return placeOn(c, next, forward ? nl.start : nl.end);
}

/** The caret on line `k` nearest to `x`: on the side of the cluster under it. */
function placeAtX(c: Caret, k: number, x: number): Place {
  const l = c.lines[k];
  const cl = l.clusters.filter((q) => q[1] > q[0]);
  if (cl.length === 0) return { offset: l.start, x: l.x, line: k };
  let q = cl[0];
  let d = Infinity;
  for (const r of cl) {
    const e = x < r[2] ? r[2] - x : x > r[3] ? x - r[3] : 0;
    if (e < d) {
      d = e;
      q = r;
    }
  }
  return x < (q[2] + q[3]) / 2
    ? { offset: leftOff(q), x: q[2], line: k }
    : { offset: rightOff(q), x: q[3], line: k };
}

/** One line up (-1) or down (1), keeping the x. Past the first or last
 * line, to that line's start or end. */
export function moveLine(c: Caret, from: Place, dir: -1 | 1): Place {
  const k = from.line + dir;
  if (k < 0 || k >= c.lines.length) return lineEdge(c, from, dir > 0);
  return placeAtX(c, k, from.x);
}

/** The logical start or end of the caret's line; the end without the
 * line's trailing whitespace when `text` is given. */
export function lineEdge(c: Caret, from: Place, end: boolean, text?: string): Place {
  const l = c.lines[from.line];
  if (!l) return from;
  let o = end ? l.end : l.start;
  if (end && text !== undefined) while (o > l.start && /\s/.test(text[o - 1] ?? "")) o--;
  return placeOn(c, from.line, o);
}

let words: Intl.Segmenter | null = null;

/** The start of the next word (forward) or of this or the previous word
 * (backward), in logical order. */
export function moveWord(text: string, offset: number, forward: boolean): number {
  words ??= new Intl.Segmenter(undefined, { granularity: "word" });
  let to = forward ? text.length : 0;
  for (const s of words.segment(text)) {
    if (!s.isWordLike) continue;
    if (forward && s.index > offset) return s.index;
    if (!forward) {
      if (s.index >= offset) break;
      to = s.index;
    }
  }
  return to;
}

/** The caret nearest to a point: the line by y, then the side of the
 * cluster under x. */
export function offsetAt(c: Caret, x: number, y: number): Place {
  let k = 0;
  let d = Infinity;
  c.lines.forEach((l, i) => {
    const lo = Math.min(l.top, l.bottom);
    const hi = Math.max(l.top, l.bottom);
    const e = y < lo ? lo - y : y > hi ? y - hi : 0;
    if (e < d) {
      d = e;
      k = i;
    }
  });
  if (!c.lines[k]) return { offset: 0, x, line: 0 };
  return placeAtX(c, k, x);
}

/** The boxes of the clusters from offset `a` to `b`, one per run of
 * clusters side by side: `[x0, bottom, x1, top]`. */
export function selectionBoxes(c: Caret, a: number, b: number): number[][] {
  const lo = Math.min(a, b);
  const hi = Math.max(a, b);
  const out: number[][] = [];
  if (lo === hi) return out;
  for (const l of c.lines) {
    let run: number[] | null = null;
    for (const q of l.clusters) {
      if (q[1] > q[0] && q[0] < hi && q[1] > lo) {
        if (run) run[2] = Math.max(run[2], q[3]);
        else {
          run = [q[2], l.bottom, q[3], l.top];
          out.push(run);
        }
      } else run = null;
    }
  }
  return out;
}

/** A point in user space as page fractions, through `m`. */
export function frac(m: number[], x: number, y: number): [number, number] {
  return [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
}

/** Page fractions back to user space (the inverse of `frac`). */
export function unfrac(m: number[], fx: number, fy: number): [number, number] {
  const det = m[0] * m[3] - m[2] * m[1];
  if (det === 0) return [0, 0];
  const u = fx - m[4];
  const v = fy - m[5];
  return [(m[3] * u - m[2] * v) / det, (m[0] * v - m[1] * u) / det];
}
