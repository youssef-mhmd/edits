// Compare (M16): the open document against an older file.
// The answer of `compare_files` and the marks it puts on the newer document's
// pages. Marks are on screen only: nothing is written into either file.

// Loaded on first use, never at start-up; the commands are in api.ts.

import type { CompareMark } from "./viewer";

export type ChangeKind = "inserted" | "deleted" | "replaced";

/** A box on a page (0-based), in page fractions [left, top, right, bottom]. */
export interface RectOn {
  page: number;
  rect: [number, number, number, number];
}

export interface CompareSide {
  text: string;
  page: number;
  last_page: number;
  rects: RectOn[];
  /** Where a change with no words on this side sits: the word after it, or before it when `near_before`. */
  near: RectOn | null;
  /** The change is at the end: `near` is the word before it. */
  near_before: boolean;
}

export interface CompareChange {
  kind: ChangeKind;
  old: CompareSide;
  new: CompareSide;
}

export interface Compared {
  /** False when cancelled. */
  complete: boolean;
  changes: CompareChange[];
  inserted: number;
  deleted: number;
  replaced: number;
  old_words: number;
  new_words: number;
  no_text_old: number[];
  no_text_new: number[];
}

/** Progress of a comparison (`compare-progress` events): pages read, both documents. */
export interface CompareProgress {
  doc: number;
  done: number;
  total: number;
}

const RTL = /[\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufeff]/;

/**
 * The marks on one side of a comparison: boxes on the words that side has,
 * and for a change with no words there, a bar where they would be (at the
 * start of the word after it, which is its right edge in right-to-left text).
 */
export function marksFor(c: Compared, side: "old" | "new"): CompareMark[] {
  const out: CompareMark[] = [];
  c.changes.forEach((ch, change) => {
    const s = ch[side];
    for (const r of s.rects) out.push({ page: r.page, rect: r.rect, kind: ch.kind, change });
    if (!s.rects.length && s.near) {
      const other = side === "old" ? ch.new : ch.old;
      const [l, t, r, b] = s.near.rect;
      // The start edge of the word after, or the end edge of the word before.
      const x = RTL.test(other.text) !== s.near_before ? r : l;
      out.push({ page: s.near.page, rect: [x, t, x, b], kind: ch.kind, change, bar: true });
    }
  });
  return out;
}

/** The page (0-based) a change starts on, on one side. */
export function changePage(ch: CompareChange, side: "old" | "new"): number {
  const s = ch[side];
  return s.rects[0]?.page ?? s.near?.page ?? s.page;
}

/** What the sidebar's Changes panel shows and does. */
export interface CompareView {
  result: Compared;
  /** Which file this tab shows. */
  side: "old" | "new";
  /** The other file's name. */
  other: string;
  /** The selected change, or -1. */
  current: number;
  onpick: (i: number) => void;
  onswap: () => void;
  onclose: () => void;
}
