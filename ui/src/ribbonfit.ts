// Keeps a ribbon's command bar on one row as the window narrows, the way
// Office's ribbon does: first the tool labels fold away (`fit1`), then
// every labelled button shows only its icon (`fit2`), and last the group
// names under the commands (`fitn`), which mostly make the bar taller.
// Names stay in the DOM for tooltips, screen readers and the command
// palette.
//
// Sizes are read only in ResizeObserver callbacks, where layout is already
// done, so fitting never forces a layout of its own (a forced layout while
// a document opens cost about 15 ms to the first page). Each step changes
// the bar's height, which calls back again, until the bar fits.

// The tallest one row can be: commands alone (contextual bars, and any bar
// once its group names fold), and commands with their group names under
// them (about 50 px). Two rows are taller than either.
const ROW = 48;
const NAMED_ROW = 64;

/** Svelte action for a `.ctxbar`. */
export function fitRibbon(bar: HTMLElement) {
  let tier = 0;
  let width = -1;
  const apply = (n: number) => {
    tier = n;
    bar.classList.toggle("fit1", n >= 1);
    bar.classList.toggle("fit2", n >= 2);
    bar.classList.toggle("fitn", n >= 3);
  };
  // Buttons that hold an icon get `data-ic`, which the folding styles use.
  // (A `:has()` selector would do it in CSS alone, but then every change to
  // the page's DOM is checked against it: about 15 ms on the first page.)
  const mark = () => {
    for (const icon of bar.querySelectorAll(":scope button > .icon"))
      icon.parentElement?.setAttribute("data-ic", "");
  };
  mark();
  let frame = 0;
  const check = () => {
    const panel = bar.querySelector<HTMLElement>(":scope > .panel:not([hidden])") ?? bar;
    const row = tier < 3 && panel.querySelector(".gname") ? NAMED_ROW : ROW;
    if (panel.offsetHeight <= row || tier >= 3) return;
    apply(tier + 1);
    // Usually the height changes and the observer calls back; if the bar
    // is still as tall (two rows either way), look again next frame.
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(check);
  };
  const ro = new ResizeObserver(() => {
    const w = bar.clientWidth;
    // Wider: start again from the labels and fold only what must be.
    if (w > width && width >= 0 && tier > 0) {
      width = w;
      apply(0);
      return;
    }
    width = w;
    check();
  });
  ro.observe(bar);
  // Another ribbon tab or other commands: fit again from the start.
  const mo = new MutationObserver((records) => {
    if (records.some((r) => r.type === "childList")) mark();
    if (tier > 0) apply(0);
  });
  mo.observe(bar, { subtree: true, attributes: true, attributeFilter: ["hidden"], childList: true });
  return {
    destroy() {
      cancelAnimationFrame(frame);
      ro.disconnect();
      mo.disconnect();
    },
  };
}
