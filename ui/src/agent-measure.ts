/** Agent tool `measure` (M23): saved measurements, readings, new measurements and page scales. */
import {
  measureAdd,
  measureList,
  measurePage,
  measureRead,
  measureSetScale,
  type MeasureKind,
  type ScaleSpec,
} from "./api";
import { pagesArg } from "./agent-pages";
import {
  AgentError,
  color,
  pageIndex,
  pointsFr,
  status,
  viewerOf,
  type AgentHost,
  type Args,
  type Handler,
} from "./agent-util";
import { toPoints } from "./agentgeom";
import type { Viewer } from "./viewer";

const KINDS: MeasureKind[] = ["distance", "perimeter", "area"];
const ACTIONS = ["list", "read", "add", "scale"];

function kindArg(a: Args): MeasureKind {
  const k = a.kind as MeasureKind;
  if (!KINDS.includes(k)) throw new AgentError(`\`kind\` must be one of ${KINDS.join(", ")}`);
  return k;
}

const round = (p: number[]) => p.map((x) => Math.round(x * 100) / 100);

/** A scale from `ratio`, or from `points` (two) and `real`; null when neither is given. */
function specArg(v: Viewer, page: number, a: Args): ScaleSpec | null {
  const precision = typeof a.precision === "number" ? a.precision : undefined;
  if (typeof a.ratio === "string") return { text: a.ratio, precision };
  if (typeof a.real === "string") {
    const pts = pointsFr(v, page, a.points, "points");
    if (pts.length !== 2) throw new AgentError("`points` must be the two ends of the length `real` gives");
    return { from: pts[0], to: pts[1], real: a.real, page, precision };
  }
  return null;
}

export function measureTools(h: AgentHost): Record<string, Handler> {
  return {
    measure: async (a) => {
      const { tab, v } = viewerOf(h, a);
      const action = (a.action as string) ?? "list";
      if (!ACTIONS.includes(action)) throw new AgentError(`\`action\` must be one of ${ACTIONS.join(", ")}`);
      const doc = v.info.doc;
      if (action === "list") {
        const r = await measureList(doc);
        const want = a.pages === undefined ? null : new Set(pagesArg(v, a));
        return {
          measurements: r.measurements
            .filter((m) => !want || want.has(m.page))
            .map((m) => ({
              page: m.page + 1,
              kind: m.kind,
              value: m.value,
              unit: m.unit,
              label: m.label,
              scale: m.ratio,
              points: toPoints(v.info.pages[m.page], m.points).map(round),
              ...(m.author ? { author: m.author } : {}),
            })),
          ...(r.unsupported.length
            ? { unsupported: r.unsupported.map((u) => ({ page: u.page + 1, reason: u.reason })) }
            : {}),
          ...(r.truncated ? { truncated: true } : {}),
        };
      }
      const page = pageIndex(v, a);
      const inPoints = a.in_points === true;
      if (action === "scale") {
        const spec = specArg(v, page, a);
        if (!spec) {
          const info = await measurePage(doc, page);
          return {
            page: page + 1,
            scales: info.scales.map((s) => ({
              scale: s.ratio,
              unit: s.unit,
              ...(s.name ? { name: s.name } : {}),
              ...(s.unsupported ? { unsupported: s.unsupported } : {}),
            })),
          };
        }
        const pages = a.pages === undefined ? [page] : pagesArg(v, a);
        let ratio = "";
        let unit = "";
        const c = await h.edit(tab.id, async (d) => {
          const r = await measureSetScale(d, pages, spec);
          ratio = r.ratio;
          unit = r.unit;
          return r;
        });
        return { pages: pages.map((p) => p + 1), scale: ratio, unit, ...status(tab.id, c) };
      }
      const kind = kindArg(a);
      const points = pointsFr(v, page, a.points, "points");
      if (action === "read") {
        const spec = specArg(v, page, { ...a, points: undefined, real: undefined });
        const r = await measureRead(doc, page, kind, points, spec, inPoints);
        return { value: r.value, unit: r.unit, label: r.label, scale: r.ratio };
      }
      // add: the value is fixed with the page's scale now, then the measurement is added.
      const r = await measureRead(doc, page, kind, points, null, inPoints);
      const c = await h.edit(tab.id, (d) =>
        measureAdd(d, {
          page,
          kind,
          points,
          color: color(a, "color", h.colors().draw),
          width: typeof a.width === "number" ? a.width : 1,
          author: h.author(),
          in_points: inPoints,
          note: typeof a.note === "string" ? a.note : "",
        }),
      );
      return {
        id: c.id,
        page: page + 1,
        value: r.value,
        unit: r.unit,
        label: r.label,
        scale: r.ratio,
        ...status(tab.id, c),
      };
    },
  };
}
