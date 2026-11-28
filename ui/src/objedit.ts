// Editing what a page draws (M7): its pictures, form objects and paths.
// Pointing outlines the object under the pointer (the smallest one there);
// a click chooses it; dragging moves it, its corners resize it (pictures and
// forms keep their proportions unless Shift is held); Delete removes it and
// the arrow keys nudge it. Each change is one undo step, and the page is
// drawn again from the document. Geometry is in page fractions (left, top,
// right, bottom).

import { objectSet, objectsPage, type Changed, type ObjectChange, type ObjectView } from "./api";
import { t } from "./i18n.svelte";

export interface ObjEditHost {
  doc(): number;
  /** The layer over page `i` (in page fractions), or null when not shown. */
  layer(i: number): HTMLDivElement | null;
  changed(c: Changed): void;
  error(e: unknown): void;
  /** The chosen object, or null. */
  chosen(o: { page: number; obj: ObjectView } | null): void;
}

const pct = (v: number) => `${(v * 100).toFixed(4)}%`;
/** How near a corner (CSS pixels) a press resizes. */
const GRIP = 7;
/** How far (CSS pixels) the pointer must go before a press drags. */
const DEAD = 3;

type Corner = 0 | 1 | 2 | 3;

export class ObjEdits {
  private pages = new Map<number, Promise<ObjectView[]>>();
  private hovered: HTMLDivElement | null = null;
  private sel: { page: number; obj: ObjectView; box: HTMLDivElement } | null = null;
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

  constructor(private host: ObjEditHost) {}

  private objects(page: number): Promise<ObjectView[]> {
    let p = this.pages.get(page);
    if (!p) {
      p = objectsPage(this.host.doc(), page).catch((e) => {
        this.pages.delete(page);
        throw e;
      });
      this.pages.set(page, p);
    }
    return p;
  }

  /** Pages whose content changed: their objects are read again when needed. */
  forget(pages: number[]) {
    for (const p of pages) this.pages.delete(p);
  }

  private async at(page: number, fx: number, fy: number): Promise<ObjectView | null> {
    const objs = await this.objects(page);
    const m = 0.003;
    const hits = objs.filter(
      (o) => fx >= o.rect[0] - m && fx <= o.rect[2] + m && fy >= o.rect[1] - m && fy <= o.rect[3] + m,
    );
    const area = (o: ObjectView) => (o.rect[2] - o.rect[0]) * (o.rect[3] - o.rect[1]);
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

  /** Shows the object under the pointer. */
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
    box.classList.toggle("refused", o.refused !== null);
    box.title = o.refused ? t("eobj.no.clip") : t(`eobj.kind.${o.kind}`);
    this.place(box, o.rect);
  }

  clearHover() {
    this.hovered?.remove();
    this.hovered = null;
  }

  /** The corner of the chosen object at (fx, fy), if any. */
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

  /** A press: on a corner of the chosen object resizes it, inside it moves it, elsewhere chooses. */
  async down(page: number, fx: number, fy: number, e: MouseEvent) {
    this.pressed = true;
    const corner = this.corner(page, fx, fy);
    const s = this.sel;
    const inside =
      s &&
      s.page === page &&
      fx >= s.obj.rect[0] &&
      fx <= s.obj.rect[2] &&
      fy >= s.obj.rect[1] &&
      fy <= s.obj.rect[3];
    if (s && (corner !== null || inside)) {
      this.gesture = {
        corner,
        at: [fx, fy],
        client: [e.clientX, e.clientY],
        moving: false,
        from: [...s.obj.rect],
        rect: [...s.obj.rect],
        keep: s.obj.kind !== "path" && !e.shiftKey,
      };
      return;
    }
    let o: ObjectView | null;
    try {
      o = await this.at(page, fx, fy);
    } catch (err) {
      this.host.error(err);
      return;
    }
    if (!o) {
      this.clear();
      return;
    }
    if (o.refused) {
      this.host.error(t("eobj.no.clip"));
      return;
    }
    this.choose(page, o);
    // The button may be up already (the page's objects took a moment).
    if (this.pressed)
      this.gesture = {
        corner: null,
        at: [fx, fy],
        client: [e.clientX, e.clientY],
        moving: false,
        from: [...o.rect],
        rect: [...o.rect],
        keep: false,
      };
  }

  private choose(page: number, o: ObjectView) {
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
    const s = this.sel;
    const layer = s && this.host.layer(s.page);
    if (!g || !s || !layer) return;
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
    this.place(s.box, r);
  }

  up() {
    this.pressed = false;
    const g = this.gesture;
    const s = this.sel;
    this.gesture = null;
    if (!g || !s) return;
    const moved = g.rect.some((v, k) => Math.abs(v - g.from[k]) > 1e-4);
    if (moved) this.apply({ type: "place", rect: g.rect });
  }

  private apply(change: ObjectChange) {
    const s = this.sel;
    if (!s) return;
    const { page, obj } = s;
    objectSet(this.host.doc(), page, obj.id, change)
      .then(async (c) => {
        this.forget([page]);
        this.host.changed(c);
        const now = (await this.objects(page)).find((o) => o.id === obj.id);
        if (now && this.sel?.obj.id === obj.id) this.choose(page, now);
        else if (!now) this.clear();
      })
      .catch((e) => {
        if (this.sel) this.place(this.sel.box, this.sel.obj.rect);
        this.host.error(e);
      });
  }

  /** Removes the chosen object. */
  remove() {
    if (this.sel) this.apply({ type: "delete" });
  }

  /** Draws the chosen picture with picture `picture` instead. */
  replace(picture: number) {
    if (this.sel?.obj.kind === "image") this.apply({ type: "replace", picture });
  }

  /** Keys for the chosen object; true if handled. */
  key(e: KeyboardEvent): boolean {
    const s = this.sel;
    if (!s) return false;
    const layer = this.host.layer(s.page);
    const step = (e.shiftKey ? 10 : 1) / Math.max(1, layer?.getBoundingClientRect().width ?? 600);
    const r = s.obj.rect;
    const nudge = (dx: number, dy: number) =>
      this.apply({ type: "place", rect: [r[0] + dx, r[1] + dy, r[2] + dx, r[3] + dy] });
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
    if (this.sel) {
      this.sel.box.remove();
      this.sel = null;
      this.host.chosen(null);
    }
  }
}
