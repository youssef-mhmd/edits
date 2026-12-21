// Measuring on the page (M23): Distance, Perimeter and Area, and drawing a
// known length to set a scale.
//
// Points are clicked one by one; the pointer is snapped to the drawing's
// line ends, midpoints and crossings by the app (`measure_track`, answered
// from memory), with one request in flight and the newest pointer sent next.
// Shift holds a segment to 45° steps; Alt turns snapping off for the move.
// Double-click or Enter finishes; Backspace takes back the last point;
// Escape drops the shape. Geometry is in page fractions, as everywhere in
// the viewer; Rust converts it to user space.

import {
  measureEnd,
  measurePage,
  measureTrack,
  type MeasureKind,
  type MeasurePageInfo,
  type MeasureTrack,
  type NewMeasurement,
} from "./api";

/** The measuring tools; "mscale" draws a known length for a scale. */
export type MeasureTool = "mdist" | "mperim" | "marea" | "mscale";

export const MEASURE_TOOLS: MeasureTool[] = ["mdist", "mperim", "marea", "mscale"];

export function isMeasureTool(t: string): t is MeasureTool {
  return (MEASURE_TOOLS as string[]).includes(t);
}

const KIND: Record<MeasureTool, MeasureKind> = {
  mdist: "distance",
  mperim: "perimeter",
  marea: "area",
  mscale: "distance",
};

/** How near a line the pointer snaps, in CSS pixels. */
const SNAP_PX = 8;

/** What the status bar shows while measuring. */
export interface MeasureStatus {
  page: number;
  /** The scale in use ("1 cm = 1 m"), or null when the page has none. */
  ratio: string | null;
  /** The value so far ("4.25 m"). */
  reading: string | null;
  snapping: "ready" | "loading" | "failed";
  inPoints: boolean;
}

export interface MeasureHost {
  doc(): number;
  pageSize(i: number): { w: number; h: number };
  zoom(): number;
  /** The page in view. */
  current(): number;
  /** Draws page `i`'s annotation layer again (which calls `draw`). */
  redraw(i: number): void;
  /** Adds a finished measurement (through the edit queue); false while editing is not possible. */
  add(m: Omit<NewMeasurement, "color" | "author">): Promise<void> | null;
  /** The page has no scale: ask the reader for one (or to measure in points). */
  noScale(page: number): void;
  /** A known length was drawn for a scale: two points of `page`. */
  calibrated(page: number, from: number[], to: number[]): void;
  status(s: MeasureStatus | null): void;
  color(): number[];
  width(): number;
  error(e: unknown): void;
}

export class Measurer {
  private tool: MeasureTool | null = null;
  private page = -1;
  private pts: number[][] = [];
  /** The pointer as last answered (snapped), and the raw point it came from. */
  private cursor: { page: number; at: number[]; raw: number[]; snap: MeasureTrack["snap"] } | null = null;
  private reading: string | null = null;
  private ratio: string | null = null;
  private info = new Map<number, MeasurePageInfo | Promise<MeasurePageInfo>>();
  /** Pages the reader chose to measure in points (no scale). */
  private points = new Set<number>();
  private inflight = false;
  private next: { page: number; at: number[]; e: { shiftKey: boolean; altKey: boolean } } | null = null;
  private busy = false;
  /** A press is waiting for its snapped point; a double-click then finishes the shape. */
  private landingNow = false;
  private finishAfter = false;

  constructor(private host: MeasureHost) {}

  /** The tool in use changed. */
  setTool(t: string) {
    const was = this.tool;
    this.tool = isMeasureTool(t) ? t : null;
    const pages = new Set([this.page, this.cursor?.page ?? -1]);
    this.reset();
    for (const p of pages) if (p >= 0) this.host.redraw(p);
    if (!this.tool && was) {
      this.info.clear();
      this.host.status(null);
      void measureEnd(this.host.doc()).catch(() => {});
    } else if (this.tool && this.tool !== "mscale") {
      // The scale of the page in view shows at once, before the pointer moves.
      const page = this.host.current();
      this.publish(page);
      void this.pageInfo(page).then(
        () => {
          if (!this.cursor) this.publish(page);
        },
        () => {},
      );
    }
  }

  get active(): boolean {
    return this.tool !== null;
  }

  /** A shape is being drawn. */
  get drawing(): boolean {
    return this.pts.length > 0;
  }

  /** Measures page `page` in points from now on (it has no scale). */
  usePoints(page: number) {
    this.points.add(page);
    this.publish(page);
  }

  /** The document changed (a scale was set, an edit undone): read pages again. */
  refresh() {
    this.info.clear();
    this.ratio = null;
    if (!this.tool || this.tool === "mscale") return;
    const page = this.cursor?.page ?? this.host.current();
    void this.pageInfo(page).then(
      () => this.publish(this.cursor?.page ?? page),
      () => {},
    );
  }

  private reset() {
    this.pts = [];
    this.page = -1;
    this.reading = null;
    this.cursor = null;
    this.next = null;
  }

  private pageInfo(page: number): Promise<MeasurePageInfo> {
    const known = this.info.get(page);
    if (known) return Promise.resolve(known);
    const p = measurePage(this.host.doc(), page).then(
      (info) => {
        this.info.set(page, info);
        // Snapping is read in the background: ask again until it is ready.
        if (info.snapping === "loading") setTimeout(() => this.info.delete(page), 400);
        return info;
      },
      (e) => {
        this.info.delete(page);
        throw e;
      },
    );
    this.info.set(page, p);
    return p;
  }

  private hasScale(page: number): boolean | null {
    const i = this.info.get(page);
    if (!i || i instanceof Promise) return null;
    return i.scales.some((s) => !s.unsupported) || this.points.has(page);
  }

  private publish(page: number) {
    if (!this.tool || page < 0) return;
    const i = this.info.get(page);
    const info = i && !(i instanceof Promise) ? i : null;
    const ratio = this.ratio ?? info?.scales.find((s) => !s.unsupported)?.ratio ?? null;
    this.host.status({
      page,
      ratio: this.points.has(page) && !info?.scales.length ? "1 pt = 1 pt" : ratio,
      reading: this.reading,
      snapping: info?.snapping ?? "loading",
      inPoints: this.points.has(page),
    });
  }

  /** The pointer moved over `page`. */
  move(page: number, fx: number, fy: number, e: { shiftKey: boolean; altKey: boolean }) {
    if (!this.tool) return;
    if (this.pts.length && page !== this.page) return;
    this.next = { page, at: [fx, fy], e };
    void this.pump();
  }

  private async pump() {
    if (this.inflight || !this.next || !this.tool) return;
    const { page, at, e } = this.next;
    this.next = null;
    this.inflight = true;
    try {
      const r = await this.track(page, at, e);
      if (!this.tool) return;
      const old = this.cursor?.page;
      this.cursor = { page, at: r.at, raw: at, snap: r.snap };
      this.reading = this.tool === "mscale" ? null : (r.reading?.label ?? null);
      this.ratio = this.tool === "mscale" ? null : r.ratio;
      if (old !== undefined && old !== page) this.host.redraw(old);
      this.host.redraw(page);
      this.publish(page);
    } catch {
      // The page is not ready yet, or the document changed: the next move asks again.
    } finally {
      this.inflight = false;
      if (this.next) void this.pump();
    }
  }

  /** The pointer at `at` on `page`, snapped and with the reading so far. */
  private async track(page: number, at: number[], e: { shiftKey: boolean; altKey: boolean }) {
    if (!this.tool) throw new Error("no tool");
    await this.pageInfo(page);
    const p = this.host.pageSize(page);
    return measureTrack(this.host.doc(), page, KIND[this.tool], this.pts, at, {
      snap: !e.altKey,
      ortho: e.shiftKey && this.pts.length > 0,
      tolerance: SNAP_PX / Math.max(1, p.w * this.host.zoom()),
      inPoints: this.points.has(page) || this.tool === "mscale",
    });
  }

  /**
   * Where a click at `fx`, `fy` lands: the snapped pointer if it answered for
   * this place, else asked now (a quick click comes before the move's answer).
   */
  private async landing(page: number, fx: number, fy: number, e: MouseEvent): Promise<number[]> {
    const c = this.cursor;
    if (c && c.page === page && Math.abs(c.raw[0] - fx) < 1e-4 && Math.abs(c.raw[1] - fy) < 1e-4) return c.at;
    try {
      return (await this.track(page, [fx, fy], e)).at;
    } catch {
      return [fx, fy];
    }
  }

  /** A press on the page. */
  async down(page: number, fx: number, fy: number, e: MouseEvent) {
    if (!this.tool) return;
    // A double-click's second press while its first still waits for its point.
    if (e.detail >= 2 && this.landingNow) {
      this.finishAfter = true;
      return;
    }
    if (this.busy || this.landingNow) return;
    if (this.pts.length && page !== this.page) return;
    if (e.detail >= 2 && this.pts.length) {
      await this.finish();
      return;
    }
    if (!this.pts.length && this.tool !== "mscale") {
      try {
        await this.pageInfo(page);
      } catch (err) {
        this.host.error(err);
        return;
      }
      if (!this.hasScale(page)) {
        this.host.noScale(page);
        return;
      }
    }
    this.landingNow = true;
    this.finishAfter = false;
    let at: number[];
    try {
      at = await this.landing(page, fx, fy, e);
    } finally {
      this.landingNow = false;
    }
    if (!this.tool || (this.pts.length && page !== this.page)) return;
    this.page = page;
    this.pts.push(at);
    const enough = this.tool === "mdist" || this.tool === "mscale" ? 2 : Infinity;
    const finish = this.finishAfter;
    this.finishAfter = false;
    if (this.pts.length >= enough || finish) await this.finish();
    else this.host.redraw(page);
  }

  /** Finishes the shape: adds it, or hands a known length to the scale dialog. */
  async finish() {
    const tool = this.tool;
    if (!tool || this.busy) return;
    const page = this.page;
    const pts = this.pts.filter((p, i, a) => i === 0 || p[0] !== a[i - 1][0] || p[1] !== a[i - 1][1]);
    const need = tool === "marea" ? 3 : 2;
    if (pts.length < need) return;
    this.pts = [];
    this.page = -1;
    this.reading = null;
    this.host.redraw(page);
    if (tool === "mscale") {
      this.host.calibrated(page, pts[0], pts[1]);
      return;
    }
    const added = this.host.add({
      page,
      kind: KIND[tool],
      points: pts,
      width: this.host.width(),
      in_points: this.points.has(page),
    });
    if (!added) return;
    this.busy = true;
    try {
      await added;
    } catch (err) {
      this.host.error(err);
    } finally {
      this.busy = false;
      this.publish(page);
    }
  }

  /** Keys while measuring; true when taken. */
  key(e: KeyboardEvent): boolean {
    if (!this.tool || !this.pts.length) return false;
    const page = this.page;
    if (e.key === "Escape") {
      this.reset();
      this.host.redraw(page);
      this.publish(page);
      return true;
    }
    if (e.key === "Backspace") {
      this.pts.pop();
      if (!this.pts.length) this.page = -1;
      this.host.redraw(page);
      return true;
    }
    if (e.key === "Enter") {
      void this.finish();
      return true;
    }
    return false;
  }

  /** Draws the shape so far, the snap mark and the value on page `i`'s layer. */
  draw(i: number, layer: HTMLElement) {
    if (!this.tool) return;
    const c = this.cursor?.page === i ? this.cursor : null;
    const pts = this.page === i ? [...this.pts] : [];
    if (!pts.length && !c) return;
    const all = c && (pts.length || !this.pts.length) ? [...pts, c.at] : pts;
    const ns = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(ns, "svg");
    svg.setAttribute("viewBox", "0 0 1 1");
    svg.setAttribute("preserveAspectRatio", "none");
    svg.classList.add("apreview", "mshape");
    if (all.length >= 2) {
      const closed = this.tool === "marea" && all.length >= 3;
      const el = document.createElementNS(ns, closed ? "polygon" : "polyline");
      el.setAttribute("points", all.map((p) => p.join(",")).join(" "));
      const css = `rgb(${this.host
        .color()
        .map((v) => Math.round(v * 255))
        .join(" ")})`;
      el.setAttribute("stroke", this.tool === "mscale" ? "var(--accent)" : css);
      el.setAttribute("stroke-width", String(Math.max(1.5, this.host.width() * this.host.zoom())));
      el.setAttribute("vector-effect", "non-scaling-stroke");
      el.setAttribute("stroke-linejoin", "round");
      el.setAttribute("fill", closed ? css : "none");
      if (closed) el.setAttribute("fill-opacity", "0.12");
      if (this.tool === "mscale") el.setAttribute("stroke-dasharray", "6 4");
      svg.append(el);
    }
    layer.append(svg);
    const pct = (x: number) => `${x * 100}%`;
    for (const p of pts) {
      const dot = document.createElement("div");
      dot.className = "mvertex";
      dot.style.left = pct(p[0]);
      dot.style.top = pct(p[1]);
      layer.append(dot);
    }
    if (c?.snap) {
      const mark = document.createElement("div");
      mark.className = `msnap ${c.snap}`;
      mark.style.left = pct(c.at[0]);
      mark.style.top = pct(c.at[1]);
      layer.append(mark);
    }
    if (c && this.reading && all.length >= 2) {
      const label = document.createElement("div");
      label.className = "mlabel";
      label.textContent = this.reading;
      label.style.left = pct(c.at[0]);
      label.style.top = pct(c.at[1]);
      layer.append(label);
    }
  }
}
