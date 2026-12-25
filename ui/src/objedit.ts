// Editing boxes already on a page (M7): pictures, form objects and paths
// ("Edit objects"), and links ("Links"). Pointing outlines the box under the
// pointer (the smallest one there); a click chooses it; dragging moves it,
// its corners resize it (pictures and forms keep their proportions unless
// Shift is held); Delete removes it and the arrow keys nudge it. With links,
// dragging on an empty part of the page draws a new one. Each change is one
// undo step, and the page is drawn again from the document. Geometry is in
// page fractions (left, top, right, bottom).

import {
  linkSet,
  linksPage,
  objectSet,
  objectsPage,
  type Changed,
  type LinkView,
  type ObjectView,
  type WithId,
} from "./api";
import { t } from "./i18n.svelte";

/** A box that can be chosen, moved and resized. */
export interface Box {
  id: string;
  rect: number[];
}

/** What the boxes are, and how they change. */
export interface BoxSource<T extends Box> {
  load(doc: number, page: number): Promise<T[]>;
  place(doc: number, page: number, id: string, rect: number[]): Promise<Changed>;
  remove(doc: number, page: number, id: string): Promise<Changed>;
  /** A new box drawn on the page; returns its id. Without it, nothing is drawn. */
  create?(doc: number, page: number, rect: number[]): Promise<WithId<string>>;
  /** What it is, in words (shown when pointing at it). */
  describe(b: T): string;
  /** Why it cannot be changed, or null. */
  refusal(b: T): string | null;
  /** Corners keep its proportions. */
  keep(b: T): boolean;
}

export const objectSource: BoxSource<ObjectView> = {
  load: objectsPage,
  place: (doc, page, id, rect) => objectSet(doc, page, id, { type: "place", rect }),
  remove: (doc, page, id) => objectSet(doc, page, id, { type: "delete" }),
  describe: (o) => t(`eobj.kind.${o.kind}`),
  refusal: (o) => (o.refused ? t("eobj.no.clip") : null),
  keep: (o) => o.kind !== "path",
};

export const linkSource: BoxSource<LinkView> = {
  load: linksPage,
  place: (doc, page, id, rect) => linkSet(doc, page, id, { rect }),
  remove: (doc, page, id) => linkSet(doc, page, id, { delete: true }),
  // A new link goes to its own page until it is given a target.
  create: (doc, page, rect) => linkSet(doc, page, null, { rect, target: { type: "page", page, top: null } }),
  describe: (l) =>
    l.target.type === "uri"
      ? l.target.uri
      : l.target.type === "page"
        ? t("elink.toPage", { page: l.target.page + 1 })
        : t("elink.other"),
  refusal: () => null,
  keep: () => false,
};

export interface BoxHost<T extends Box> {
  doc(): number;
  /** The layer over page `i` (in page fractions), or null when not shown. */
  layer(i: number): HTMLDivElement | null;
  changed(c: Changed): void;
  error(e: unknown): void;
  /** The chosen box, or null. */
  chosen(o: { page: number; obj: T } | null): void;
}

const pct = (v: number) => `${(v * 100).toFixed(4)}%`;
/** How near a corner (CSS pixels) a press resizes. */
const GRIP = 7;
/** How far (CSS pixels) the pointer must go before a press drags. */
const DEAD = 3;
/** Smallest new box, CSS pixels. */
const SMALLEST = 6;

/** 0–3 from the top left, clockwise; "new" draws a new box. */
type Corner = 0 | 1 | 2 | 3 | "new";

export class BoxEdits<T extends Box> {
  private pages = new Map<number, Promise<T[]>>();
  private hovered: HTMLDivElement | null = null;
  private sel: { page: number; obj: T; box: HTMLDivElement } | null = null;
  /** A box being drawn. */
  private drawing: { page: number; box: HTMLDivElement } | null = null;
  /** The mouse button is down after a press of this tool. */
  private pressed = false;
  private gesture: {
    corner: Corner | null;
    at: [number, number];
    /** Where the press was on screen: drags are measured from there, so
     * the page moving under the pointer (the ribbon changing) moves nothing. */
    client: [number, number];
    /** The pointer has gone past the dead zone. */
    moving: boolean;
    from: number[];
    rect: number[];
    keep: boolean;
  } | null = null;

  constructor(
    private host: BoxHost<T>,
    private source: BoxSource<T>,
  ) {}

  objects(page: number): Promise<T[]> {
    let p = this.pages.get(page);
    if (!p) {
      p = this.source.load(this.host.doc(), page).catch((e) => {
        this.pages.delete(page);
        throw e;
      });
      this.pages.set(page, p);
    }
    return p;
  }

  /** Pages whose content changed: their boxes are read again when needed. */
  forget(pages: number[]) {
    for (const p of pages) this.pages.delete(p);
  }

  private async at(page: number, fx: number, fy: number): Promise<T | null> {
    const objs = await this.objects(page);
    const m = 0.003;
    const hits = objs.filter(
      (o) => fx >= o.rect[0] - m && fx <= o.rect[2] + m && fy >= o.rect[1] - m && fy <= o.rect[3] + m,
    );
    const area = (o: T) => (o.rect[2] - o.rect[0]) * (o.rect[3] - o.rect[1]);
    hits.sort((a, b) => area(a) - area(b));
    return hits[0] ?? null;
  }

  private place(box: HTMLDivElement, r: number[]) {
    const s = box.style;
    s.left = pct(r[0]);
    s.top = pct(r[1]);
    s.width = pct(r[2] - r[0]);
    s.height = pct(r[3] - r[1]);
  }

  /** Shows the box under the pointer. */
  async hover(page: number, fx: number, fy: number) {
    if (this.gesture) return;
    const o = await this.at(page, fx, fy).catch(() => null);
    const layer = this.host.layer(page);
    if (!o || !layer || (this.sel && this.sel.obj.id === o.id && this.sel.page === page)) {
      this.clearHover();
      return;
    }
    let box = this.hovered;
    if (!box || box.parentElement !== layer) {
      this.clearHover();
      box = document.createElement("div");
      box.className = "tobj";
      layer.append(box);
      this.hovered = box;
    }
    const why = this.source.refusal(o);
    box.classList.toggle("refused", why !== null);
    box.title = why ?? this.source.describe(o);
    this.place(box, o.rect);
  }

  clearHover() {
    this.hovered?.remove();
    this.hovered = null;
  }

  /** The corner of the chosen box at (fx, fy), if any. */
  private corner(page: number, fx: number, fy: number): Corner | null {
    const s = this.sel;
    const layer = this.host.layer(page);
    if (!s || s.page !== page || !layer) return null;
    const { width, height } = layer.getBoundingClientRect();
    const r = s.obj.rect;
    const corners: [number, number][] = [
      [r[0], r[1]],
      [r[2], r[1]],
      [r[2], r[3]],
      [r[0], r[3]],
    ];
    const k = corners.findIndex(
      ([x, y]) => Math.abs(x - fx) * width <= GRIP && Math.abs(y - fy) * height <= GRIP,
    );
    return k < 0 ? null : (k as Corner);
  }

  private start(corner: Corner | null, fx: number, fy: number, e: MouseEvent, from: number[], keep: boolean) {
    this.gesture = {
      corner,
      at: [fx, fy],
      client: [e.clientX, e.clientY],
      moving: false,
      from: [...from],
      rect: [...from],
      keep: keep && !e.shiftKey,
    };
  }

  /** A press: on a corner of the chosen box resizes it, inside it moves it,
   * on another box chooses that, elsewhere draws a new box (if it can). */
  async down(page: number, fx: number, fy: number, e: MouseEvent) {
    this.pressed = true;
    const corner = this.corner(page, fx, fy);
    const s = this.sel;
    const r = s?.obj.rect;
    const inside = s && r && s.page === page && fx >= r[0] && fx <= r[2] && fy >= r[1] && fy <= r[3];
    if (s && (corner !== null || inside)) {
      this.start(corner, fx, fy, e, s.obj.rect, this.source.keep(s.obj));
      return;
    }
    let o: T | null;
    try {
      o = await this.at(page, fx, fy);
    } catch (err) {
      this.host.error(err);
      return;
    }
    if (!o) {
      this.clear();
      const layer = this.host.layer(page);
      if (this.source.create && this.pressed && layer) {
        const box = document.createElement("div");
        box.className = "tobj chosen";
        layer.append(box);
        this.drawing = { page, box };
        this.start("new", fx, fy, e, [fx, fy, fx, fy], false);
        this.place(box, [fx, fy, fx, fy]);
      }
      return;
    }
    const why = this.source.refusal(o);
    if (why) {
      this.host.error(why);
      return;
    }
    this.choose(page, o);
    // The button may be up already (the page's boxes took a moment).
    if (this.pressed) this.start(null, fx, fy, e, o.rect, false);
  }

  private choose(page: number, o: T) {
    const layer = this.host.layer(page);
    if (!layer) return;
    this.clearHover();
    if (!this.sel || this.sel.box.parentElement !== layer) {
      this.sel?.box.remove();
      const box = document.createElement("div");
      box.className = "tobj chosen";
      for (const c of ["nw", "ne", "se", "sw"]) {
        const h = document.createElement("span");
        h.className = `ograb ${c}`;
        box.append(h);
      }
      layer.append(box);
      this.sel = { page, obj: o, box };
    } else {
      this.sel = { ...this.sel, page, obj: o };
    }
    this.place(this.sel.box, o.rect);
    this.host.chosen({ page, obj: o });
  }

  get busy() {
    return this.gesture !== null;
  }

  drag(e: MouseEvent) {
    const g = this.gesture;
    const page = this.drawing?.page ?? this.sel?.page;
    const box = this.drawing?.box ?? this.sel?.box;
    const layer = page === undefined ? null : this.host.layer(page);
    if (!g || !box || !layer) return;
    const [mx, my] = [e.clientX - g.client[0], e.clientY - g.client[1]];
    // A click does not move anything.
    if (!g.moving && Math.hypot(mx, my) < DEAD) return;
    g.moving = true;
    const { width, height } = layer.getBoundingClientRect();
    const [dx, dy] = [mx / Math.max(1, width), my / Math.max(1, height)];
    const [fx, fy] = [g.at[0] + dx, g.at[1] + dy];
    const f = g.from;
    let r: number[];
    if (g.corner === null) {
      r = [f[0] + dx, f[1] + dy, f[2] + dx, f[3] + dy];
    } else if (g.corner === "new") {
      r = [Math.min(f[0], fx), Math.min(f[1], fy), Math.max(f[0], fx), Math.max(f[1], fy)];
    } else {
      // The opposite corner stays.
      const ax = g.corner === 0 || g.corner === 3 ? f[2] : f[0];
      const ay = g.corner === 0 || g.corner === 1 ? f[3] : f[1];
      let w = fx - ax;
      let h = fy - ay;
      if (g.keep && f[2] > f[0] && f[3] > f[1]) {
        const k = Math.max(Math.abs(w) / (f[2] - f[0]), Math.abs(h) / (f[3] - f[1]));
        w = Math.sign(w || 1) * k * (f[2] - f[0]);
        h = Math.sign(h || 1) * k * (f[3] - f[1]);
      }
      r = [Math.min(ax, ax + w), Math.min(ay, ay + h), Math.max(ax, ax + w), Math.max(ay, ay + h)];
    }
    g.rect = r;
    this.place(box, r);
  }

  up() {
    this.pressed = false;
    const g = this.gesture;
    this.gesture = null;
    const d = this.drawing;
    if (d) {
      this.drawing = null;
      d.box.remove();
      const layer = this.host.layer(d.page);
      const size = layer?.getBoundingClientRect();
      if (!g || !size || !this.source.create) return;
      const r = g.rect;
      if ((r[2] - r[0]) * size.width < SMALLEST || (r[3] - r[1]) * size.height < SMALLEST) return;
      const create = this.source.create;
      this.run(d.page, null, () => create(this.host.doc(), d.page, r));
      return;
    }
    const s = this.sel;
    if (!g || !s) return;
    const moved = g.rect.some((v, k) => Math.abs(v - g.from[k]) > 1e-4);
    if (moved) this.apply((doc, page, id) => this.source.place(doc, page, id, g.rect));
  }

  /** Runs a change of the chosen box (then shows it as it is now). */
  apply(change: (doc: number, page: number, id: string) => Promise<Changed>) {
    const s = this.sel;
    if (!s) return;
    this.run(s.page, s.obj.id, () => change(this.host.doc(), s.page, s.obj.id));
  }

  private run(page: number, id: string | null, change: () => Promise<Changed | WithId<string>>) {
    change()
      .then(async (c) => {
        this.forget([page]);
        this.host.changed(c);
        const want = "id" in c ? c.id : id;
        const now = (await this.objects(page)).find((o) => o.id === want);
        if (now && (id === null || this.sel?.obj.id === id)) this.choose(page, now);
        else if (!now) this.clear();
      })
      .catch((e) => {
        if (this.sel) this.place(this.sel.box, this.sel.obj.rect);
        this.host.error(e);
      });
  }

  /** Removes the chosen box. */
  remove() {
    this.apply((doc, page, id) => this.source.remove(doc, page, id));
  }

  /** Keys for the chosen box; true if handled. */
  key(e: KeyboardEvent): boolean {
    const s = this.sel;
    if (!s) return false;
    const layer = this.host.layer(s.page);
    const step = (e.shiftKey ? 10 : 1) / Math.max(1, layer?.getBoundingClientRect().width ?? 600);
    const r = s.obj.rect;
    const nudge = (dx: number, dy: number) =>
      this.apply((doc, page, id) =>
        this.source.place(doc, page, id, [r[0] + dx, r[1] + dy, r[2] + dx, r[3] + dy]),
      );
    if (e.key === "Delete" || e.key === "Backspace") this.remove();
    else if (e.key === "Escape") this.clear();
    else if (e.key === "ArrowLeft") nudge(-step, 0);
    else if (e.key === "ArrowRight") nudge(step, 0);
    else if (e.key === "ArrowUp") nudge(0, -step);
    else if (e.key === "ArrowDown") nudge(0, step);
    else return false;
    return true;
  }

  clear() {
    this.gesture = null;
    this.clearHover();
    this.drawing?.box.remove();
    this.drawing = null;
    if (this.sel) {
      this.sel.box.remove();
      this.sel = null;
      this.host.chosen(null);
    }
  }
}
