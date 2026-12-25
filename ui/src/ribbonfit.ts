// Keeps a ribbon's command bar on one row as the window narrows, the way
// Office's ribbon does: one group at a time folds to icons only (`fold` on
// the group), the widest first, until the bar fits; only when every group
// is folded do the group names under the commands go (`fitn` on the bar),
// which mostly makes the bar taller. Names stay in the DOM for tooltips,
// screen readers and the command palette.
//
// Widest first: one fold then frees the most room, so the fewest groups
// lose their labels, and the order is the same in both directions. The
// order is measured once per fit, when nothing is folded.
//
// Sizes are read only in ResizeObserver callbacks, where layout is already
// done, so fitting never forces a layout of its own (a forced layout while
// a document opens cost about 15 ms to the first page). Each step observes
// the bar again, which calls back after the next layout, until the bar
// fits: one step a frame.

// The tallest one row can be: commands alone (contextual bars, and any bar
// once its group names fold), and commands with their group names under
// them (about 64 px with two-row stacks). Two rows are taller than either.
const ROW = 48;
const NAMED_ROW = 70;

interface Fold {
  el: HTMLElement;
  /** The bar's width when the fold was needed. */
  at: number;
  /** The group's width before the fold. */
  before: number;
  /** How much narrower the fold made it, once measured. */
  saved: number;
}

/** Svelte action for a `.ctxbar`. */
export function fitRibbon(bar: HTMLElement) {
  // Groups to fold, widest first; null until a fit needs it.
  let order: HTMLElement[] | null = null;
  const folds: Fold[] = [];
  let names = -1; // the bar's width when the names went, or -1
  let width = -1;
  // Observing the bar again makes the observer call back after the next
  // layout, whatever changed.
  const kick = () => {
    ro.unobserve(bar);
    ro.observe(bar);
  };
  const reset = () => {
    order = null;
    if (!folds.length && names < 0) return;
    for (const f of folds) f.el.classList.remove("fold");
    folds.length = 0;
    names = -1;
    bar.classList.remove("fitn");
    kick();
  };
  // Buttons that hold an icon get `data-ic`, which the folding styles use.
  // (A `:has()` selector would do it in CSS alone, but then every change to
  // the page's DOM is checked against it: about 15 ms on the first page.)
  const mark = () => {
    for (const icon of bar.querySelectorAll(":scope button > .icon"))
      icon.parentElement?.setAttribute("data-ic", "");
  };
  // A group folds if it has a label to hide; a part of the bar without
  // groups (a Format panel) folds as one.
  const foldable = (el: Element) =>
    !!el.querySelector(".lbl") ||
    [...el.querySelectorAll("button[data-ic]:not(.primary)")].some((b) => b.textContent?.trim());
  const groups = () => {
    const out: HTMLElement[] = [];
    for (const child of bar.children) {
      if (!(child instanceof HTMLElement) || child.offsetParent === null) continue;
      const inner = child.classList.contains("grp")
        ? [child]
        : [...child.querySelectorAll<HTMLElement>(".grp")];
      for (const el of inner.length ? inner : [child]) if (foldable(el)) out.push(el);
    }
    const w = new Map(out.map((el) => [el, el.offsetWidth]));
    return out.sort((a, b) => w.get(b)! - w.get(a)!);
  };
  const check = () => {
    const panel = bar.querySelector<HTMLElement>(":scope > .panel:not([hidden])") ?? bar;
    const row = names < 0 && panel.querySelector(".gname") ? NAMED_ROW : ROW;
    // Commands after the panel (a tool's options) count too: they must not
    // drop to a row of their own.
    let after: HTMLElement | null = null;
    for (let el = bar.lastElementChild; el && el !== panel; el = el.previousElementSibling) {
      if (el instanceof HTMLElement && el.offsetParent !== null) {
        after = el;
        break;
      }
    }
    const wrapped = !!after && after.offsetTop >= panel.offsetTop + panel.offsetHeight - 1;
    if (panel.offsetHeight <= row && !wrapped) return;
    order ??= groups();
    const next = order[folds.length];
    if (next) {
      folds.push({ el: next, at: width, before: next.offsetWidth, saved: -1 });
      next.classList.add("fold");
    } else if (names < 0) {
      names = width;
      bar.classList.add("fitn");
    } else return;
    kick();
  };
  // Wider: unfold what the new width has room for, the last fold first. A
  // fold comes back once the bar is as much wider than when it was needed
  // as the fold saved, so a group does not fold and unfold at every pixel.
  const widen = (w: number) => {
    let changed = false;
    if (names >= 0 && w > names) {
      names = -1;
      bar.classList.remove("fitn");
      changed = true;
    }
    while (names < 0 && folds.length) {
      const f = folds[folds.length - 1];
      if (f.saved < 0 || w < f.at + f.saved) break;
      f.el.classList.remove("fold");
      folds.pop();
      changed = true;
    }
    return changed;
  };
  const ro = new ResizeObserver(() => {
    // Layout is done: measure the last fold before changing anything.
    const last = folds[folds.length - 1];
    if (last && last.saved < 0) last.saved = Math.max(0, last.before - last.el.offsetWidth);
    const w = bar.clientWidth;
    const wider = w > width && width >= 0;
    width = w;
    if (wider && widen(w)) {
      // Look again after the next layout, never now.
      kick();
      return;
    }
    check();
  });
  mark();
  ro.observe(bar);
  // Another ribbon tab or other commands: fit again from the start.
  const mo = new MutationObserver((records) => {
    if (records.some((r) => r.type === "childList")) mark();
    reset();
  });
  mo.observe(bar, { subtree: true, attributes: true, attributeFilter: ["hidden"], childList: true });
  return {
    destroy() {
      ro.disconnect();
      mo.disconnect();
    },
  };
}
