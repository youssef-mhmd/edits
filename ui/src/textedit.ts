// Editing text already on a page (M7, M11). Pointing shows the paragraph
// under the pointer; a click opens it for typing. The engine takes the block
// off the page (the hole) and draws it again for every change: a hidden
// textarea takes the keys, and each state is laid out and rendered by the
// engine as a small snippet over the hole, one request at a time, only the
// newest state sent. Ctrl+Enter or leaving the editor gives the paragraph
// its new text (one undo step); Escape puts it back as it was. While a
// paragraph is open, the Format tab (ParaBar) changes the look of the
// selected text (font, size, style, colour, superscript and subscript), or
// of text typed at the caret when nothing is selected, and the paragraph's
// alignment; the snippet shows the new look. Changes go to the engine as
// steps (text, then a format of a range of it), which owns the looks; the
// front end follows them too, so ParaBar shows the selection's look at
// once. Recognised text
// on scans keeps a visible textarea and is written by `scanSet`. Paragraph
// geometry is in page fractions, sizes in points.

import {
  paraCancel,
  paraCommit,
  paraLive,
  paraOpen,
  paragraphJoin,
  paragraphSplit,
  paragraphsPage,
  scanSet,
  type Caret,
  type Changed,
  type LiveOpen,
  type LiveStep,
  type LiveView,
  type ParaStylePatch,
  type ParagraphView,
  type RunLook,
  type SpanView,
  type Substitution,
  type TileData,
} from "./api";
import {
  frac,
  lineEdge,
  moveLine,
  moveVisual,
  moveWord,
  offsetAt,
  placeOf,
  placeOn,
  selectionBoxes,
  unfrac,
  type Place,
} from "./caret";
import { t, type Key } from "./i18n.svelte";
import { iconSvg } from "./icons";

/** Why a paragraph cannot be edited, in words. */
const refusal = (p: ParagraphView) => t(`etext.no.${p.refused ?? "unknown"}` as Key);

export interface TextEditHost {
  doc(): number;
  /** CSS pixels per point. */
  zoom(): number;
  /** The layer over page `i` (in page fractions), or null when not shown. */
  layer(i: number): HTMLDivElement | null;
  /** Page `i`'s size in device pixels, as its layer is laid (view rotation not applied). */
  pagePixels(i: number): { w: number; h: number } | null;
  changed(c: Changed): void;
  error(e: unknown): void;
  /** The paragraph open for writing, with its look so far; null when none is. */
  editing(p: ParagraphView | null): void;
  /** A press on a page with no text at all (a scan not yet recognised). */
  noText(page: number): void;
  /** Another change closed the open paragraph before its text was written:
   * the reader is told and given `text` to paste again. */
  lost(text: string): void;
}

/** Controls that work on the open paragraph: focus there does not close it. */
const BAR = ".parabar";

/** Letters of the scripts `edits_text::joins` names: the engine never sets them in the file's font. */
const JOINING =
  /[\p{Script=Arabic}\p{Script=Syriac}\p{Script=Nko}\p{Script=Mongolian}\p{Script=Mandaic}\p{Script=Devanagari}\p{Script=Bengali}\p{Script=Gurmukhi}\p{Script=Gujarati}\p{Script=Oriya}\p{Script=Tamil}\p{Script=Telugu}\p{Script=Kannada}\p{Script=Malayalam}\p{Script=Sinhala}]/u;

/** The answer `para_live` gives when the block was closed by something else. */
const NOT_OPEN = "no paragraph is open";

/** The look of the selected text: the fields all of it shares, and the
 * names of those that differ (`mixed`). */
export type SelectionLook = Partial<RunLook> & { mixed: string[] };

/** A look set at the caret with nothing selected: text typed there takes it. */
interface Typing {
  at: number;
  look: RunLook;
}

/** The looks of a text of `n` UTF-16 units, one per unit. */
function unitLooks(spans: SpanView[], n: number): RunLook[] {
  const out: RunLook[] = new Array(n);
  for (const s of spans) for (let i = s.start; i < s.end && i < n; i++) out[i] = s.look;
  // Spans always cover the text; a gap would take the look before it.
  for (let i = 0; i < n; i++) out[i] ??= out[i - 1] ?? spans[0].look;
  return out;
}

const sameLook = (a: RunLook, b: RunLook) => a === b || JSON.stringify(a) === JSON.stringify(b);

/** Spans from per-unit looks, equal neighbours merged; an empty text keeps
 * one empty span with `first`. */
function toSpans(looks: RunLook[], first: RunLook): SpanView[] {
  if (looks.length === 0) return [{ start: 0, end: 0, look: first }];
  const spans: SpanView[] = [];
  looks.forEach((look, i) => {
    const last = spans[spans.length - 1];
    if (last && sameLook(last.look, look)) last.end = i + 1;
    else spans.push({ start: i, end: i + 1, look });
  });
  return spans;
}

/* followSpans, patchLook and formatSpans mirror the engine's
 * `spans::follow` and `spans::patch_look` / `spans::format`
 * (crates/edits-edit/src/textedit/spans.rs) and `Live::step` / `Live::format`
 * (session/live.rs): change them together. The engine's answer always wins;
 * these only keep ParaBar's state right until it comes. */

/** `spans` of `old` carried over to `now`, as the engine does: the common
 * start and end keep their looks, inserted text takes the look before it
 * (at the start, the first one's), or `typing` when it was set there. The
 * change ends at `caret` when that fits. */
export function followSpans(
  old: string,
  now: string,
  spans: SpanView[],
  caret: number | null,
  typing: Typing | null,
): SpanView[] {
  if (spans.length === 0 || old === now) return spans;
  const looks = unitLooks(spans, old.length);
  const first = looks[0] ?? spans[0].look;
  const max = Math.min(old.length, now.length);
  let pre = 0;
  while (pre < max && old[pre] === now[pre]) pre++;
  let suf = 0;
  while (suf < max - pre && old[old.length - 1 - suf] === now[now.length - 1 - suf]) suf++;
  // Repeated letters: the change ends at the caret.
  if (caret !== null && caret >= 0 && caret <= now.length) {
    const s = now.length - caret;
    // Only when that change is as small (the engine's `follow_at`).
    if (s <= old.length && old.endsWith(now.slice(caret))) {
      const p = Math.min(pre, old.length - s, now.length - s);
      if (p + s === pre + suf) [pre, suf] = [p, s];
    }
  }
  const ins = now.length - pre - suf;
  const look = typing && typing.at === pre && ins > 0 ? typing.look : pre > 0 ? looks[pre - 1] : first;
  const out = looks.slice(0, pre).concat(new Array<RunLook>(ins).fill(look), looks.slice(old.length - suf));
  return toSpans(out, first);
}

/** `look` with `patch` applied, as the engine does (`patch_look`): a script
 * sets size and rise from the block's main size, and a face or colour
 * patched back to the file's takes the file's font or paint again. */
function patchLook(look: RunLook, patch: ParaStylePatch, main: number): RunLook {
  const l = { ...look };
  const family = patch.family?.trim();
  if (family && family !== l.family) {
    l.family = family;
    l.own = null;
  }
  if (patch.bold !== undefined && patch.bold !== l.bold) {
    l.bold = patch.bold;
    l.own = null;
  }
  if (patch.italic !== undefined && patch.italic !== l.italic) {
    l.italic = patch.italic;
    l.own = null;
  }
  if (patch.color) {
    const c = patch.color.map((v) => Math.min(1, Math.max(0, v))) as [number, number, number];
    if (c.some((v, k) => Math.abs(v - l.color[k]) > 1e-3)) {
      l.color = c;
      l.paint = null;
    }
  }
  // Patched back to the file's face or colour: the file's font or paint.
  const f = look.file;
  if (f) {
    const face = patch.family !== undefined || patch.bold !== undefined || patch.italic !== undefined;
    if (face && l.family === f.family && l.bold === f.bold && l.italic === f.italic) l.own = f.own;
    if (patch.color && l.color.every((v, k) => Math.abs(v - f.color[k]) <= 1e-3)) l.paint = f.paint;
  }
  if (patch.size !== undefined && Number.isFinite(patch.size))
    l.size = Math.min(400, Math.max(1, patch.size));
  if (patch.script === "super") [l.size, l.rise] = [0.65 * main, 0.35 * main];
  else if (patch.script === "sub") [l.size, l.rise] = [0.65 * main, -0.15 * main];
  else if (patch.script === "none") [l.size, l.rise] = [main, 0];
  // Left out when off, as the engine writes it.
  if (patch.underline === true) l.underline = true;
  else if (patch.underline === false) delete l.underline;
  return l;
}

/** `spans` with `patch` applied to the units in [start, end). */
function formatSpans(
  spans: SpanView[],
  n: number,
  start: number,
  end: number,
  patch: (l: RunLook) => RunLook,
): SpanView[] {
  if (spans.length === 0) return spans;
  if (n === 0) return spans.map((s) => ({ ...s, look: patch(s.look) }));
  const looks = unitLooks(spans, n);
  // One new look per old one, so equal neighbours merge.
  const done = new Map<RunLook, RunLook>();
  for (let i = start; i < end && i < n; i++) {
    const l = looks[i];
    let p = done.get(l);
    if (!p) done.set(l, (p = patch(l)));
    looks[i] = p;
  }
  return toSpans(looks, looks[0]);
}

/** The fields ParaBar shows, and how near two values must be to count as the same. */
const LOOK_FIELDS: [keyof RunLook, number][] = [
  ["family", 0],
  ["bold", 0],
  ["italic", 0],
  ["size", 0.01],
  ["color", 1e-3],
  ["rise", 0.01],
];
const sameField = (a: unknown, b: unknown, tol: number): boolean =>
  Array.isArray(a) && Array.isArray(b)
    ? a.length === b.length && a.every((v, k) => sameField(v, b[k], tol))
    : typeof a === "number" && typeof b === "number"
      ? Math.abs(a - b) <= tol
      : a === b;
/** `para_open` is refused for a while when the page is being read (OCR): tries and the wait between. */
const OPEN_TRIES = 8;
const OPEN_WAIT = 400;
/** How long the last snippet stays after a commit, while the page is drawn again. */
const LINGER = 400;

const pct = (v: number) => `${(v * 100).toFixed(4)}%`;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** How far around a line (page fraction) still counts as on it. */
const NEAR = 0.004;

/** The line under a point: its paragraph and its place in it. */
interface Hit {
  para: ParagraphView;
  line: number;
}

/** The line under (fx, fy): the nearest by its middle of those whose box,
 * grown by NEAR, holds the point. A linear scan of the page's lines. */
export function lineAt(paras: ParagraphView[], fx: number, fy: number): Hit | null {
  let best: Hit | null = null;
  let dist = Infinity;
  for (const para of paras) {
    for (let line = 0; line < para.lines.length; line++) {
      const r = para.lines[line].rect;
      if (fx < r[0] - NEAR || fx > r[2] + NEAR || fy < r[1] - NEAR || fy > r[3] + NEAR) continue;
      const d = Math.abs(fy - (r[1] + r[3]) / 2);
      if (d < dist) {
        dist = d;
        best = { para, line };
      }
    }
  }
  return best;
}

/** The paragraph whose last line is right above `p`'s first line. */
function above(paras: ParagraphView[], p: ParagraphView): ParagraphView | null {
  const first = p.lines[0]?.rect;
  if (!first) return null;
  let best: ParagraphView | null = null;
  let bottom = -Infinity;
  for (const q of paras) {
    const last = q.lines[q.lines.length - 1]?.rect;
    if (q === p || !last || q.rtl !== p.rtl) continue;
    const overlap = Math.min(last[2], first[2]) - Math.max(last[0], first[0]);
    if (overlap > 0 && last[3] <= first[1] + NEAR && last[3] > bottom) {
      bottom = last[3];
      best = q;
    }
  }
  return best;
}

/** A request out to the engine: what it was sent with. */
interface Out {
  seq: number;
  text: string;
  /** The newest change it holds. */
  change: number;
  w: number;
  h: number;
}

/** The engine side of an open paragraph (none for recognised text on scans). */
interface Live {
  /** The block's text when it was opened, in logical order. */
  base: string;
  rtl: boolean;
  toFrac: number[];
  snip: HTMLCanvasElement;
  /** The last request's number, and the newest drawn. */
  seq: number;
  drawnSeq: number;
  out: Out | null;
  /** The request out, settled once it is answered (a commit waits for it). */
  flight: Promise<void> | null;
  /** Steps not yet sent: text-only steps collapse, formats never do. */
  queue: LiveStep[];
  /** The text's looks as the engine keeps them, followed here for each
   * change (the newest answer puts them right), and the text they are for. */
  spans: SpanView[];
  spansText: string;
  /** The look set at the caret with nothing selected. */
  typing: Typing | null;
  /** The newest answer's spans (a test hook). */
  answered: SpanView[] | null;
  /** Changed since the request out was sent. */
  dirty: boolean;
  /** Changes so far, and those not yet drawn (number, time). */
  change: number;
  waiting: { n: number; t: number }[];
  caret: Caret | null;
  over: number[][];
  subs: Substitution[];
  lastDrawn: string | null;
  /** The page size the last request was sent for. */
  size: { w: number; h: number } | null;
  /** Where the caret was put last (its x tells an offset's two places
   * apart), and the x Up and Down keep. */
  place: Place | null;
  goal: number | null;
  /** The caret, the selection and the overlaps, as drawn, and the
   * selection they were drawn for. */
  marks: HTMLElement[];
  drawnSel: [number, number] | null;
  /** A press made before the first layout: the caret goes there when it comes. */
  pending: { fx: number; fy: number; shift: boolean } | null;
}

interface Editing {
  page: number;
  para: ParagraphView;
  area: HTMLTextAreaElement;
  note: HTMLDivElement;
  style: ParaStylePatch;
  live: Live | null;
}

/** Times from a change to a snippet at least that new being drawn. */
interface Stats {
  sent: number;
  drawn: number;
  stale: number;
  lat: number[];
}

export class TextEdits {
  private pages = new Map<number, Promise<ParagraphView[]>>();
  /** The outlines of the paragraph under the pointer, and its split marks. */
  private hovered: { page: number; id: string; boxes: HTMLElement[] } | null = null;
  private editing: Editing | null = null;
  /** The last close (commit or cancel): settles once its change is shown. */
  private closing: Promise<void> = Promise.resolve();
  private closingNow = 0;
  /** Presses on the page, one after another (an open waits for the last close). */
  private queue: Promise<void> = Promise.resolve();
  private stats: Stats = { sent: 0, drawn: 0, stale: 0, lat: [] };
  /** The last open paragraph's text drawn last (kept after it closes, for tests). */
  private drawnText: string | null = null;
  /** A paragraph being opened: no outlines meanwhile, and a close waits for it. */
  private opening: Promise<void> | null = null;
  /** Told when the selection's look may have changed (ParaBar). */
  private watchers = new Set<() => void>();

  constructor(private host: TextEditHost) {}

  private paragraphs(page: number): Promise<ParagraphView[]> {
    let p = this.pages.get(page);
    if (!p) {
      p = paragraphsPage(this.host.doc(), page).catch((e) => {
        this.pages.delete(page);
        throw e;
      });
      this.pages.set(page, p);
    }
    return p;
  }

  /** Pages whose text changed: their paragraphs are read again when needed. */
  forget(pages: number[]) {
    for (const p of pages) this.pages.delete(p);
  }

  private async at(page: number, fx: number, fy: number): Promise<ParagraphView | null> {
    return lineAt(await this.paragraphs(page), fx, fy)?.para ?? null;
  }

  /** Shows the lines of the paragraph under the pointer. */
  async hover(page: number, fx: number, fy: number) {
    if (this.editing || this.opening) return;
    const p = await this.at(page, fx, fy).catch(() => null);
    if (this.editing || this.opening) return;
    const layer = this.host.layer(page);
    if (!p || !layer) {
      // The pointer on a split mark keeps its paragraph shown.
      if (!this.hovered?.boxes.some((b) => b.matches(":hover"))) this.clearHover();
      return;
    }
    const h = this.hovered;
    if (h && h.page === page && h.id === p.id && h.boxes[0]?.parentElement === layer) return;
    this.clearHover();
    const boxes: HTMLElement[] = [];
    p.lines.forEach((l, i) => {
      const box = document.createElement("div");
      box.className = "tline";
      box.classList.toggle("refused", p.refused !== null);
      box.classList.toggle("unsure-gap", p.unsure.includes(i));
      box.title = p.refused ? refusal(p) : "";
      place(box, l.rect);
      boxes.push(box);
    });
    if (!p.refused && !p.edited) {
      for (const i of p.unsure) {
        const line = p.lines[i];
        const prev = p.lines[i - 1];
        if (!line || !prev) continue;
        const mark = document.createElement("button");
        mark.className = "tsplit";
        mark.type = "button";
        mark.setAttribute("aria-label", t("etext.split"));
        mark.title = t("etext.split");
        mark.innerHTML = iconSvg("snip", 12);
        const s = mark.style;
        s.left = pct(p.rtl ? line.rect[2] : line.rect[0]);
        s.top = pct((prev.rect[3] + line.rect[1]) / 2);
        if (p.rtl) mark.classList.add("rtl");
        mark.addEventListener("mousedown", (e) => e.stopPropagation());
        mark.addEventListener("click", (e) => {
          e.stopPropagation();
          this.split(page, line.key);
        });
        boxes.push(mark);
      }
    }
    layer.append(...boxes);
    this.hovered = { page, id: p.id, boxes };
  }

  clearHover() {
    for (const b of this.hovered?.boxes ?? []) b.remove();
    this.hovered = null;
  }

  /** Runs `fn` after the presses before it. */
  private serial(fn: () => Promise<void>): Promise<void> {
    const run = this.queue.then(fn);
    this.queue = run.catch(() => {});
    return run;
  }

  /** Alt+click: on a line that is not its paragraph's first, starts a new
   * paragraph there; on a first line, joins that paragraph to the one right
   * above it. */
  regroup(page: number, fx: number, fy: number): Promise<void> {
    return this.serial(async () => {
      await this.finish();
      let paras: ParagraphView[];
      try {
        paras = await this.paragraphs(page);
      } catch (e) {
        this.host.error(e);
        return;
      }
      const hit = lineAt(paras, fx, fy);
      if (!hit) return;
      if (hit.line > 0) {
        this.split(page, hit.para.lines[hit.line].key);
        return;
      }
      const upper = above(paras, hit.para);
      if (upper) this.apply(page, paragraphJoin(this.host.doc(), page, upper.id, hit.para.id));
    });
  }

  private split(page: number, line: string) {
    this.apply(page, paragraphSplit(this.host.doc(), page, line));
  }

  private apply(page: number, change: Promise<Changed>) {
    this.clearHover();
    change
      .then((c) => {
        this.forget([page]);
        this.host.changed(c);
      })
      .catch((e) => this.host.error(e));
  }

  /** Opens the paragraph under the pointer for writing. */
  down(page: number, fx: number, fy: number): Promise<void> {
    return this.serial(async () => {
      // A press inside the open paragraph keeps it open (a second click
      // while it was opening, too).
      if (this.holds(page, fx, fy)) {
        this.editing?.area.focus();
        return;
      }
      await this.finish();
      let p: ParagraphView | null;
      try {
        p = await this.at(page, fx, fy);
      } catch (e) {
        this.host.error(e);
        return;
      }
      if (!p) {
        console.debug("etext: no paragraph under the press", page, fx, fy);
        // A scan whose text is not recognised yet: offer to recognise it.
        const all = await this.paragraphs(page).catch(() => null);
        if (all && all.length === 0) this.host.noText(page);
        return;
      }
      if (p.refused) {
        this.host.error(refusal(p));
        return;
      }
      if (p.scan) this.openScan(page, p);
      else await this.openLive(page, p);
    });
  }

  /** The open paragraph is under (fx, fy) on `page`: one of its lines as
   * last laid out (typed lines too), across the block's width. */
  holds(page: number, fx: number, fy: number): boolean {
    const ed = this.editing;
    const live = ed?.live;
    if (!ed || !live || ed.page !== page) return false;
    const c = live.caret;
    if (!c) return lineAt([ed.para], fx, fy) !== null;
    const [x, y] = unfrac(live.toFrac, fx, fy);
    let left = Infinity;
    let right = -Infinity;
    for (const l of c.lines) {
      left = Math.min(left, l.x, ...l.clusters.map((q) => q[2]));
      right = Math.max(right, l.x, ...l.clusters.map((q) => q[3]));
    }
    return c.lines.some((l) => {
      const lo = Math.min(l.top, l.bottom);
      const hi = Math.max(l.top, l.bottom);
      // A little room around, as for pointing at a line.
      const slack = (hi - lo) * 0.25;
      return y >= lo - slack && y <= hi + slack && x >= left - slack && x <= right + slack;
    });
  }

  /** A press inside the open paragraph: the caret goes there (Shift
   * extends the selection), and a drag extends it. `toPage` turns window
   * pixels into a page point. */
  press(
    page: number,
    fx: number,
    fy: number,
    shift: boolean,
    toPage: (x: number, y: number) => { page: number; fx: number; fy: number } | null,
  ) {
    const ed = this.editing;
    const live = ed?.live;
    if (!ed || !live || ed.page !== page) return;
    const area = ed.area;
    area.focus();
    const at = (x: number, y: number): Place | null => {
      const c = live.caret;
      return c ? offsetAt(c, ...unfrac(live.toFrac, x, y)) : null;
    };
    const p = at(fx, fy);
    if (!p) {
      // Not laid out yet: placed when the first layout comes.
      live.pending = { fx, fy, shift };
      return;
    }
    live.pending = null;
    const anchor = shift ? anchorOf(area) : p.offset;
    this.select(ed, anchor, p);
    const move = (e: MouseEvent) => {
      const q = toPage(e.clientX, e.clientY);
      const r = q && q.page === page && this.editing === ed ? at(q.fx, q.fy) : null;
      if (r && (r.offset !== live.place?.offset || r.x !== live.place?.x)) this.select(ed, anchor, r);
    };
    const up = () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
  }

  /** Sets the textarea's selection from `anchor` to the caret at `to`, and draws it. */
  private select(ed: Editing, anchor: number, to: Place, goal: number | null = null) {
    const live = ed.live!;
    const area = ed.area;
    const n = area.value.length;
    const a = Math.min(anchor, n);
    const f = Math.min(to.offset, n);
    area.setSelectionRange(Math.min(a, f), Math.max(a, f), f < a ? "backward" : "forward");
    live.place = { ...to, offset: f };
    live.goal = goal;
    this.moved(ed);
    this.drawMarks(ed);
  }

  /** The caret moved: a look set at the caret no longer holds, and the
   * engine is told (a format with an empty patch). */
  private moved(ed: Editing) {
    const live = ed.live;
    const a = ed.area;
    if (!live?.typing) return;
    if (a.selectionStart === a.selectionEnd && a.selectionStart === live.typing.at) return;
    live.typing = null;
    const c = focusOf(a);
    this.push(live, { text: a.value, caret: c, format: { start: c, end: c, patch: {} } });
    this.send(ed);
  }

  /** Queues a step: one with only text takes the place of a text-only step before it. */
  private push(live: Live, step: LiveStep) {
    const last = live.queue[live.queue.length - 1];
    if (!step.format && last && !last.format) live.queue[live.queue.length - 1] = step;
    else live.queue.push(step);
  }

  /** The arrow keys, Home and End (Shift extends, Ctrl moves by word):
   * the caret moves as the engine set the text. False for other keys. */
  private move(ed: Editing, e: KeyboardEvent): boolean {
    const live = ed.live;
    const c = live?.caret;
    if (!live || !c || e.altKey || e.metaKey) return false;
    const area = ed.area;
    const key = e.key;
    const from = this.current(ed);
    if (!from) return false;
    const collapse = !e.shiftKey && area.selectionStart !== area.selectionEnd;
    let to: Place;
    let goal: number | null = null;
    if (key === "ArrowLeft" || key === "ArrowRight") {
      const dir = key === "ArrowRight" ? 1 : -1;
      // Right reads on in a left-to-right paragraph, back in a right-to-left one.
      const forward = dir > 0 !== c.rtl;
      if (e.ctrlKey) to = placeOf(c, moveWord(area.value, from.offset, forward));
      else if (collapse) {
        // A selection collapses to its end on that side.
        const o = forward ? area.selectionEnd : area.selectionStart;
        to = placeOf(c, o);
      } else to = moveVisual(c, from, dir);
    } else if (key === "ArrowUp" || key === "ArrowDown") {
      goal = live.goal ?? from.x;
      to = moveLine(c, { ...from, x: goal }, key === "ArrowDown" ? 1 : -1);
    } else if (key === "Home" || key === "End") {
      const end = key === "End";
      if (e.ctrlKey) to = placeOf(c, end ? area.value.length : 0);
      else to = lineEdge(c, from, end, area.value);
    } else return false;
    this.select(ed, e.shiftKey ? anchorOf(area) : to.offset, to, goal);
    return true;
  }

  /** Where the caret stands now: where it was put, if the textarea's caret
   * is still there, else at the textarea's caret. */
  private current(ed: Editing): Place | null {
    const live = ed.live;
    const c = live?.caret;
    if (!live || !c) return null;
    const focus = focusOf(ed.area);
    const p = live.place;
    if (p && p.offset === focus) {
      const l = c.lines[p.line];
      // The same line if it still holds the offset (a line's end is also the next one's start).
      if (l && l.start <= focus && focus <= l.end) return placeOn(c, p.line, focus, p.x);
      return placeOf(c, focus, p.x);
    }
    return placeOf(c, focus);
  }

  /** Draws the caret (or the selection) and the overlaps; the hidden
   * textarea moves to the caret, so an IME's window opens beside it. */
  private drawMarks(ed: Editing) {
    const live = ed.live;
    if (!live) return;
    for (const m of live.marks) m.remove();
    live.marks = [];
    live.drawnSel = [ed.area.selectionStart, ed.area.selectionEnd];
    const c = live.caret;
    const layer = ed.area.parentElement;
    if (!c || !layer) return;
    const m = live.toFrac;
    const area = ed.area;
    const marks: HTMLElement[] = [];
    const box = (cls: string, r: number[]) => {
      const [x0, y0] = frac(m, r[0], r[1]);
      const [x1, y1] = frac(m, r[2], r[3]);
      const el = document.createElement("div");
      el.className = cls;
      place(el, [Math.min(x0, x1), Math.min(y0, y1), Math.max(x0, x1), Math.max(y0, y1)]);
      marks.push(el);
      return el;
    };
    const p = this.current(ed);
    if (area.selectionStart !== area.selectionEnd) {
      for (const r of selectionBoxes(c, area.selectionStart, area.selectionEnd)) box("tsel", r);
    }
    if (p) {
      const l = c.lines[p.line];
      const [ax, ay] = frac(m, p.x, l.bottom);
      const [bx, by] = frac(m, p.x, l.top);
      const s = area.style;
      s.left = pct(Math.min(ax, bx));
      s.top = pct(Math.min(ay, by));
      if (area.selectionStart === area.selectionEnd) {
        const el = document.createElement("div");
        el.className = "tcaret";
        const st = el.style;
        st.left = pct(Math.min(ax, bx));
        st.top = pct(Math.min(ay, by));
        // A line 1.5 px across, along the line's height (sideways on turned pages).
        if (Math.abs(bx - ax) < Math.abs(by - ay)) {
          st.width = "1.5px";
          st.height = pct(Math.abs(by - ay));
        } else {
          st.width = pct(Math.abs(bx - ax));
          st.height = "1.5px";
        }
        marks.push(el);
      }
    }
    for (const r of live.over) {
      const el = document.createElement("div");
      el.className = "tover";
      el.title = t("etext.over");
      place(el, r);
      marks.push(el);
    }
    // Under the textarea: it stays last.
    for (const el of marks) layer.insertBefore(el, area);
    live.marks = marks;
    this.notify();
  }

  /** Calls `fn` whenever the selection or its look may have changed; returns
   * the call that stops it. */
  watch(fn: () => void): () => void {
    this.watchers.add(fn);
    return () => this.watchers.delete(fn);
  }

  private notify() {
    for (const fn of this.watchers) fn();
  }

  /** Waits until no paragraph is being opened. */
  private async opened(): Promise<void> {
    while (this.opening) await this.opening.catch(() => {});
  }

  /** The note that names the fonts the text is set in. */
  private makeNote(p: ParagraphView): HTMLDivElement {
    const note = document.createElement("div");
    note.className = "tnote";
    note.style.left = pct(p.rect[0]);
    note.style.bottom = `calc(${pct(1 - p.rect[1])} + 6px)`;
    return note;
  }

  /** The keys every editor shares: Escape, Ctrl+Enter, Ctrl+U (live only), and leaving it. */
  private keys(area: HTMLTextAreaElement, escape: () => void) {
    area.addEventListener("keydown", (e) => {
      // Ctrl+S goes on to the window's keys: saving writes the paragraph first.
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "s") return;
      e.stopPropagation();
      // Keys that end an IME's composition are its own.
      if (e.isComposing) return;
      if (e.key === "Escape") escape();
      else if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) void this.finish();
      else if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "u" && this.editing?.live) {
        // Underline the selection, or the text typed at the caret.
        e.preventDefault();
        const look = this.selectionLook();
        this.restyle({ underline: look.mixed.includes("underline") || !look.underline });
      }
    });
    area.addEventListener("mousedown", (e) => e.stopPropagation());
    area.addEventListener("blur", (e) => {
      if (this.editing?.area === area && !inBar(e.relatedTarget)) void this.finish();
    });
  }

  /** Opens `p` for typing: the engine draws it, the textarea is hidden. */
  private async openLive(page: number, p: ParagraphView) {
    if (!this.host.layer(page)) {
      console.debug("etext: page not shown, nothing opened", page);
      return;
    }
    this.clearHover();
    const run = this.openLiveNow(page, p);
    this.opening = run;
    try {
      await run;
    } finally {
      if (this.opening === run) this.opening = null;
    }
  }

  private async openLiveNow(page: number, p: ParagraphView) {
    const doc = this.host.doc();
    const redraw = (c: Changed) => this.host.changed(c);
    let open: LiveOpen | null = null;
    for (let k = 1; !open; k++) {
      try {
        open = await paraOpen(doc, page, p.id, redraw);
      } catch (e) {
        // The page is being read (OCR): it is free again in a moment.
        if (String(e).includes("try again") && k < OPEN_TRIES) await sleep(OPEN_WAIT);
        else {
          this.host.error(e);
          return;
        }
      }
    }
    this.host.changed(open.changed);
    const layer = this.host.layer(page);
    if (!layer || this.host.doc() !== doc) {
      // The page went from view while it opened: nothing is typed yet.
      await paraCancel(doc).then(redraw, (e) => this.host.error(e));
      return;
    }
    const area = document.createElement("textarea");
    area.className = "tedit live";
    area.setAttribute("aria-label", t("etext.live"));
    area.value = open.text;
    area.spellcheck = false;
    area.dir = open.rtl ? "rtl" : "ltr";
    const st = area.style;
    // Where the paragraph starts, so an IME's window opens near it.
    st.left = pct(open.rtl ? p.rect[2] : p.rect[0]);
    st.top = pct(p.rect[1]);
    this.look(area, p);
    const snip = document.createElement("canvas");
    snip.className = "tsnip";
    snip.hidden = true;
    const note = this.makeNote(p);
    layer.append(snip, note, area);
    const live: Live = {
      base: open.text,
      rtl: open.rtl,
      toFrac: open.to_frac,
      snip,
      seq: 0,
      drawnSeq: 0,
      out: null,
      flight: null,
      queue: [],
      spans: open.text === p.text ? p.spans : [],
      spansText: open.text,
      typing: null,
      answered: null,
      dirty: false,
      change: 0,
      waiting: [],
      caret: null,
      over: [],
      subs: [],
      lastDrawn: null,
      size: null,
      place: null,
      goal: null,
      marks: [],
      drawnSel: null,
      pending: null,
    };
    const ed: Editing = { page, para: p, area, note, style: {}, live };
    // Never two editors: one left open is taken away (its block is gone in Rust).
    if (this.editing) this.drop(this.editing);
    this.editing = ed;
    this.stats = { sent: 0, drawn: 0, stale: 0, lat: [] };
    this.drawnText = null;
    const change = () => {
      if (this.editing !== ed) return;
      const text = area.value;
      const caret = focusOf(area);
      if (text !== live.spansText) {
        live.spans = followSpans(live.spansText, text, live.spans, caret, live.typing);
        live.spansText = text;
        // The engine takes a look set at the caret with the next change.
        live.typing = null;
      }
      this.push(live, { text, caret });
      live.change++;
      live.waiting.push({ n: live.change, t: performance.now() });
      this.fontNote();
      this.send(ed);
      // With the last map until the new layout comes.
      live.goal = null;
      this.drawMarks(ed);
    };
    area.addEventListener("input", change);
    area.addEventListener("compositionupdate", change);
    this.keys(area, () => void this.cancel());
    area.addEventListener("keydown", (e) => {
      if (e.isComposing || this.editing !== ed) return;
      if (this.move(ed, e)) e.preventDefault();
    });
    // The selection changed some other way (Ctrl+A, undo, Backspace).
    // Both ends count: Ctrl+A leaves the caret's end where it was.
    const sync = () => {
      if (this.editing !== ed) return;
      const d = live.drawnSel;
      if (
        d &&
        d[0] === area.selectionStart &&
        d[1] === area.selectionEnd &&
        live.place?.offset === focusOf(area)
      )
        return;
      if (live.place?.offset !== focusOf(area)) live.goal = null;
      this.moved(ed);
      this.drawMarks(ed);
    };
    area.addEventListener("keyup", sync);
    area.addEventListener("selectionchange", sync);
    this.fontNote();
    area.focus();
    this.host.editing(p);
    this.send(ed);
  }

  /** Asks the engine for the newest state, unless a request is out (then
   * it is sent when that one is answered). */
  private send(ed: Editing) {
    const live = ed.live;
    if (!live) return;
    if (live.out) {
      live.dirty = true;
      return;
    }
    const size = this.host.pagePixels(ed.page);
    if (!size) {
      // Not laid out: sent again by `rezoom`.
      live.dirty = true;
      return;
    }
    live.dirty = false;
    const out: Out = { seq: ++live.seq, text: ed.area.value, change: live.change, w: size.w, h: size.h };
    live.out = out;
    live.size = size;
    this.stats.sent++;
    // No steps: laid out as it is (a new size).
    const steps = live.queue.splice(0);
    live.flight = paraLive(this.host.doc(), steps, out.w, out.h, out.seq)
      .then(async ({ view, tile }) => {
        const data = tile ? await tile : null;
        if (this.editing !== ed) {
          data?.release?.();
          return;
        }
        this.answer(ed, out, view, data);
      })
      .catch((e) => {
        const closed = String(e).includes(NOT_OPEN);
        // A format the reader sees is never lost: its steps go again (with
        // the next request, or the commit). Text goes with the next text step.
        if (!closed) live.queue.unshift(...steps.filter((st) => st.format));
        if (this.editing !== ed) return;
        // Something else closed the block (an OCR batch, another change).
        if (closed) void this.closedOutside(ed);
        // Other errors keep the last snippet.
        else console.warn("para_live:", e);
      })
      .finally(() => {
        if (live.out === out) live.out = null;
        if (this.editing !== ed) return;
        if (live.dirty) this.send(ed);
        // Gone quiet with an older snippet on show.
        else if (live.lastDrawn !== ed.area.value) this.stats.stale++;
      });
  }

  /** Draws an answer: the snippet, then the caret, the overlaps and the note. */
  private answer(ed: Editing, out: Out, view: LiveView, data: TileData | null) {
    const live = ed.live!;
    if (view.seq < live.drawnSeq) {
      data?.release?.();
      return;
    }
    live.caret = view.caret;
    live.over = view.over;
    live.subs = view.subs;
    live.answered = view.spans;
    // The engine's looks, when nothing was changed since this was sent.
    if (view.seq === live.seq && live.queue.length === 0 && out.text === ed.area.value) {
      live.spans = view.spans;
      live.spansText = out.text;
    }
    this.fontNote();
    const pending = live.pending;
    if (pending) {
      live.pending = null;
      const p = offsetAt(view.caret, ...unfrac(live.toFrac, pending.fx, pending.fy));
      this.select(ed, pending.shift ? anchorOf(ed.area) : p.offset, p);
    } else this.drawMarks(ed);
    // Not drawn: the last snippet stays.
    if (view.render_failed) {
      data?.release?.();
      return;
    }
    live.drawnSeq = view.seq;
    drawSnippet(live.snip, data, view.area, view.page[0] || out.w, view.page[1] || out.h);
    live.lastDrawn = out.text;
    this.drawnText = out.text;
    this.stats.drawn++;
    const now = performance.now();
    while (live.waiting.length && live.waiting[0].n <= out.change) {
      this.stats.lat.push(now - live.waiting.shift()!.t);
    }
  }

  /** The view's scale changed: the snippet is drawn again at the new size. */
  rezoom() {
    const ed = this.editing;
    const live = ed?.live;
    if (!ed || !live) return;
    const size = this.host.pagePixels(ed.page);
    if (!size || (live.size && live.size.w === size.w && live.size.h === size.h && !live.dirty)) return;
    this.send(ed);
  }

  /** Recognised text on a scan: a visible textarea over the line, written
   * by covering it (its look is measured on the page). */
  private openScan(page: number, p: ParagraphView) {
    const layer = this.host.layer(page);
    if (!layer) return;
    this.clearHover();
    const area = document.createElement("textarea");
    area.className = "iedit tedit";
    area.value = p.text;
    area.spellcheck = true;
    // Right-to-left paragraphs are written right to left; the browser moves
    // the caret through mixed Arabic and English as it shows them.
    area.dir = p.rtl ? "rtl" : "ltr";
    const st = area.style;
    // A little room around the text, so the caret at either end shows.
    const pad = 2;
    st.left = `calc(${pct(p.rect[0])} - ${pad}px)`;
    st.top = `calc(${pct(p.rect[1])} - ${pad}px)`;
    st.width = `calc(${pct(p.rect[2] - p.rect[0])} + ${2 * pad + 1}px)`;
    st.minHeight = `calc(${pct(p.rect[3] - p.rect[1])} + ${2 * pad}px)`;
    st.padding = `${pad}px`;
    this.look(area, p);
    st.textIndent = `${p.indent * layer.getBoundingClientRect().width}px`;
    const grow = () => {
      area.style.height = "auto";
      area.style.height = `${area.scrollHeight}px`;
    };
    area.addEventListener("input", grow);
    this.keys(area, () => {
      area.value = p.text;
      void this.finish();
    });
    const note = this.makeNote(p);
    layer.append(note, area);
    this.editing = { page, para: p, area, note, style: {}, live: null };
    this.fontNote();
    grow();
    area.focus();
    this.host.editing(p);
  }

  /** Sets the editor's text in the paragraph's look. */
  private look(area: HTMLTextAreaElement, p: ParagraphView) {
    const z = this.host.zoom();
    const st = area.style;
    st.fontSize = `${p.size * z}px`;
    st.lineHeight = `${p.spacing * z}px`;
    st.fontFamily = `"${p.family}", serif`;
    st.fontWeight = p.bold ? "700" : "400";
    st.fontStyle = p.italic ? "italic" : "normal";
    st.color = `rgb(${p.color.map((c) => Math.round(c * 255)).join(" ")})`;
    st.textAlign = p.align === "justify" ? "justify" : p.align;
  }

  /** The open paragraph with its look so far. */
  private shown(): ParagraphView | null {
    const ed = this.editing;
    if (!ed) return null;
    const s = ed.style;
    const p = { ...ed.para, ...s } as ParagraphView;
    if (s.size !== undefined && s.size !== ed.para.size) {
      // As the engine does: spacing and indent go with the size.
      const k = s.size / ed.para.size;
      p.spacing = ed.para.spacing * k;
      p.indent = ed.para.indent * k;
    }
    if (s.family !== undefined && s.family !== ed.para.family) p.substitute = null;
    return p;
  }

  /** The block's main size: superscript and subscript are set from it. */
  private mainSize(ed: Editing): number {
    return ed.style.size ?? ed.para.size;
  }

  /**
   * Changes the look of the selection ([selectionStart, selectionEnd)), or
   * sets the look of text typed at the caret when nothing is selected.
   * Alignment, and any change while the block is empty or all selected, is
   * the whole block's. The selection and the focus stay.
   */
  restyle(patch: ParaStylePatch) {
    const ed = this.editing;
    if (!ed) return;
    const live = ed.live;
    const area = ed.area;
    const { align, ...rest } = patch;
    // The block's own look takes all but a script and an underline.
    const plain: ParaStylePatch = { ...rest };
    delete plain.script;
    delete plain.underline;
    if (!live) {
      // Recognised text on a scan: one look for all of it.
      ed.style = { ...ed.style, ...patch };
    } else {
      const text = area.value;
      const n = text.length;
      const caret = focusOf(area);
      const [start, end] = [area.selectionStart, area.selectionEnd];
      if (align !== undefined) {
        ed.style = { ...ed.style, align };
        this.push(live, { text, caret, format: { start: 0, end: n, patch: { align } } });
      }
      if (Object.keys(rest).length > 0) {
        const main = this.mainSize(ed);
        if (start === end && n > 0) {
          // Nothing selected: text typed here takes the look.
          const base = live.typing?.at === start ? live.typing.look : this.lookBefore(live, start);
          if (base) live.typing = { at: start, look: patchLook(base, rest, main) };
        } else {
          const whole = start === 0 && end === n;
          let each = rest;
          if (whole && plain.size !== undefined) {
            // As the engine: text on the baseline takes the size; super-
            // and subscripts keep their share of it.
            const size = Math.min(400, Math.max(1, plain.size));
            const k = size / main;
            live.spans = formatSpans(live.spans, n, 0, n, (l) =>
              l.rise === 0 ? { ...l, size } : { ...l, size: l.size * k, rise: l.rise * k },
            );
            each = { ...rest, size: undefined };
          }
          live.spans = formatSpans(live.spans, n, start, end, (l) => patchLook(l, each, main));
          if (whole) ed.style = { ...ed.style, ...plain };
          live.typing = null;
        }
        this.push(live, { text, caret, format: { start, end, patch: rest } });
      }
      live.change++;
      live.waiting.push({ n: live.change, t: performance.now() });
      this.send(ed);
    }
    const p = this.shown()!;
    this.look(area, p);
    this.fontNote();
    area.focus();
    this.host.editing(p);
    this.notify();
  }

  /** The look of text typed at `at`: the character's before it, at the start the first one's. */
  private lookBefore(live: Live, at: number): RunLook | null {
    const s = live.spans;
    return (at > 0 ? s.find((x) => x.start < at && at <= x.end) : null)?.look ?? s[0]?.look ?? null;
  }

  /** The look of the selection: the fields all of it shares, and the names
   * of those that differ. With nothing selected, the look text typed at
   * the caret takes. */
  selectionLook(): SelectionLook {
    const ed = this.editing;
    if (!ed) return { mixed: [] };
    const p = this.shown()!;
    const live = ed.live;
    const para: Partial<RunLook> = {
      family: p.family,
      bold: p.bold,
      italic: p.italic,
      size: p.size,
      color: p.color as [number, number, number],
      rise: 0,
      underline: false,
    };
    if (!live || live.spans.length === 0) return { ...para, mixed: [] };
    const a = ed.area;
    const [start, end] = [a.selectionStart, a.selectionEnd];
    let looks: RunLook[];
    if (start === end) {
      const l = live.typing?.at === start ? live.typing.look : this.lookBefore(live, start);
      looks = l ? [l] : [];
    } else looks = live.spans.filter((s) => s.start < end && s.end > start).map((s) => s.look);
    if (looks.length === 0) return { ...para, mixed: [] };
    const out: SelectionLook = { mixed: [] };
    const first = looks[0];
    for (const [f, tol] of LOOK_FIELDS) {
      if (looks.every((l) => sameField(l[f], first[f], tol))) Object.assign(out, { [f]: first[f] });
      else out.mixed.push(f);
    }
    // Left out of a look when off.
    if (looks.every((l) => !!l.underline === !!first.underline)) out.underline = !!first.underline;
    else out.mixed.push("underline");
    return out;
  }

  /**
   * Says which font the text will be set in, as the engine chooses it: the
   * file's own font when it sets at least half the letters (and the face
   * was not changed), else the installed family; and each face letters fall
   * back to, as the engine's last answer names them (`subs`).
   */
  private fontNote() {
    const ed = this.editing;
    if (!ed) return;
    const p = this.shown()!;
    const s = ed.style;
    const sameFace =
      (s.family ?? p.family) === ed.para.family &&
      (s.bold ?? ed.para.bold) === ed.para.bold &&
      (s.italic ?? ed.para.italic) === ed.para.italic;
    // Right to left, the file's font sets whole words in the forms its page
    // shows (`own_words`); the engine's answer names the words that fall
    // back. Otherwise it sets letters one by one.
    const own = sameFace && (ed.para.rtl ? ed.para.own_words : true);
    const chars = ed.para.own_chars;
    // As the engine: the file's font is used when it sets half the letters
    // (it never sets letters of joining scripts one by one).
    const letters = [...ed.area.value].filter((c) => !/\s/.test(c));
    let ownPath = false;
    if (own && ed.para.rtl) ownPath = true;
    else if (own && chars !== null) {
      const set = letters.filter((c) => chars.includes(c) && !JOINING.test(c)).length;
      ownPath = letters.length === 0 || set / letters.length >= 0.5;
    }
    const parts: string[] = [];
    if (!ownPath && p.substitute)
      parts.push(t("etext.substitute", { font: p.pdf_font, family: p.substitute }));
    // Until the engine answers for the newest text, the last answer stays.
    for (const sub of ed.live?.subs ?? []) {
      const chars = [...new Set([...sub.chars])];
      parts.push(
        t(chars.length === 1 ? "etext.fallback.one" : "etext.fallback.many", {
          n: chars.length,
          family: sub.family,
          chars: chars.slice(0, 6).join(" "),
        }),
      );
    }
    let text = parts.join(" · ");
    if (ed.para.scan) text = t("etext.scan");
    ed.note.textContent = text;
    ed.note.hidden = text === "";
  }

  /** Focus left the Format tab's controls for somewhere other than the editor. */
  barBlur(to: EventTarget | null) {
    const ed = this.editing;
    if (ed && to !== ed.area && !inBar(to)) void this.finish();
  }

  /** Runs `close` as the editor's close: `busy` until it settles, and
   * `finish()` returns it meanwhile. */
  private closeWith(close: () => Promise<void>): Promise<void> {
    this.closingNow++;
    this.closing = close()
      .catch((e) => this.host.error(e))
      .finally(() => {
        this.closingNow--;
      });
    return this.closing;
  }

  /** Ends writing; gives the paragraph its new text if it changed. The
   * promise settles once that change is shown (print and save wait for it). */
  finish(): Promise<void> {
    // A paragraph still opening is opened first, then closed: print and
    // save never see its hole.
    if (this.opening) return this.opened().then(() => this.finish());
    const ed = this.editing;
    if (!ed) return this.closing;
    this.editing = null;
    ed.area.remove();
    ed.note.remove();
    for (const m of ed.live?.marks ?? []) m.remove();
    const text = ed.area.value.replace(/\s+$/, "");
    const live = ed.live;
    const base = live ? live.base : ed.para.text;
    const sameText = text === base.replace(/\s+$/, "");
    const doc = this.host.doc();
    if (!live) {
      // Recognised text on a scan: covered and written again.
      this.host.editing(null);
      if (sameText) return this.closing;
      return this.closeWith(async () => {
        const c = await scanSet(doc, ed.page, ed.para.id, text);
        this.forget([ed.page]);
        this.host.changed(c);
      });
    }
    return this.closeWith(async () => {
      try {
        // The steps sent before go first: wait until no request is out
        // (one may have been sent as the last one was answered).
        for (let f = live.flight; f; f = live.flight) {
          await f;
          if (live.flight === f) break;
        }
        const final = sameText ? base : text;
        const steps = [...live.queue, { text: final, caret: Math.min(focusOf(ed.area), final.length) }];
        // Always sent: the block is closed either way (no undo step when nothing changed).
        const c = await paraCommit(doc, steps, (c) => this.host.changed(c));
        this.forget([ed.page]);
        this.host.changed(c);
        // The page is drawn again under it meanwhile.
        setTimeout(() => live.snip.remove(), LINGER);
      } catch (e) {
        // Refused: the page shows the paragraph as it was, so the new text goes at once.
        live.snip.remove();
        // Another change closed the block first: the typed text is kept for the reader.
        if (String(e).includes(NOT_OPEN)) {
          if (!sameText) this.host.lost(text);
          this.forget([ed.page]);
          this.host.changed({ ...(await paraCancel(doc)), pages: [ed.page] });
          return;
        }
        throw e;
      } finally {
        this.host.editing(null);
      }
    });
  }

  /** Escape: the paragraph goes back as it was. */
  private cancel(): Promise<void> {
    if (this.opening) return this.opened().then(() => this.cancel());
    const ed = this.editing;
    if (!ed?.live) return this.closing;
    this.editing = null;
    const snip = ed.live.snip;
    return this.closeWith(async () => {
      try {
        this.host.changed(await paraCancel(this.host.doc()));
      } finally {
        ed.area.remove();
        ed.note.remove();
        snip.remove();
        for (const m of ed.live?.marks ?? []) m.remove();
        this.host.editing(null);
      }
    });
  }

  /** The block was closed by another change: the editor goes, nothing is
   * written, and the text typed is handed to the reader (`lost`). */
  private closedOutside(ed: Editing): Promise<void> {
    if (this.editing !== ed) return this.closing;
    this.editing = null;
    const text = ed.area.value.replace(/\s+$/, "");
    const base = (ed.live ? ed.live.base : ed.para.text).replace(/\s+$/, "");
    if (text !== base) this.host.lost(text);
    this.drop(ed);
    return this.closeWith(async () => {
      try {
        // Nothing is open: this only reads the status. Its page is drawn again.
        const c = await paraCancel(this.host.doc());
        this.host.changed({ ...c, pages: [ed.page] });
      } finally {
        this.host.editing(null);
      }
    });
  }

  /** Takes an editor's pieces off the page, writing nothing. */
  private drop(ed: Editing) {
    ed.area.remove();
    ed.note.remove();
    ed.live?.snip.remove();
    for (const m of ed.live?.marks ?? []) m.remove();
  }

  get busy() {
    return this.editing !== null || this.opening !== null || this.closingNow > 0;
  }

  /** Speed of the open (or last) paragraph's drawing, in ms. */
  liveStats(): { sent: number; drawn: number; p50: number; p95: number; stale: number } {
    const s = this.stats;
    const lat = [...s.lat].sort((a, b) => a - b);
    const q = (k: number) => (lat.length ? lat[Math.min(lat.length - 1, Math.floor(k * lat.length))] : 0);
    const r = (v: number) => Math.round(v * 10) / 10;
    return { sent: s.sent, drawn: s.drawn, p50: r(q(0.5)), p95: r(q(0.95)), stale: s.stale };
  }

  /** The open paragraph's caret stops (user space), from the last answer. */
  get caret(): Caret | null {
    return this.editing?.live?.caret ?? null;
  }

  /** User space to page fractions for the open paragraph. */
  get toFrac(): number[] | null {
    return this.editing?.live?.toFrac ?? null;
  }

  /** The newest answer's looks (a test hook). */
  get answerSpans(): SpanView[] | null {
    return this.editing?.live?.answered ?? null;
  }

  /** The text of the snippet drawn last (a test hook). */
  get lastDrawn(): string | null {
    return this.drawnText;
  }
}

/** The selection's moving end, and its fixed end. */
const focusOf = (a: HTMLTextAreaElement) =>
  a.selectionDirection === "backward" ? a.selectionStart : a.selectionEnd;
const anchorOf = (a: HTMLTextAreaElement) =>
  a.selectionDirection === "backward" ? a.selectionEnd : a.selectionStart;

function inBar(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest(BAR) !== null;
}

/** Draws a snippet's pixels at `area` (device px within a page of `w` x
 * `h`), or hides the canvas when nothing is drawn. Frees the pixels. */
function drawSnippet(c: HTMLCanvasElement, data: TileData | null, area: number[], w: number, h: number) {
  if (!data || area[2] === 0 || area[3] === 0) {
    data?.release?.();
    c.width = 0;
    c.height = 0;
    c.hidden = true;
    return;
  }
  try {
    if (c.width !== data.w) c.width = data.w;
    if (c.height !== data.h) c.height = data.h;
    c.getContext("2d")!.putImageData(new ImageData(data.rgba, data.w, data.h), 0, 0);
  } finally {
    data.release?.();
  }
  place(c, [area[0] / w, area[1] / h, (area[0] + data.w) / w, (area[1] + data.h) / h]);
  c.hidden = false;
}

/** Places `el` over `r` (page fractions: left, top, right, bottom). */
function place(el: HTMLElement, r: number[]) {
  const s = el.style;
  s.left = pct(r[0]);
  s.top = pct(r[1]);
  s.width = pct(r[2] - r[0]);
  s.height = pct(r[3] - r[1]);
}
