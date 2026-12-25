<script lang="ts">
  // Print: which pages, how they go on the sheets (M26: size, several per
  // sheet, booklet, poster), the paper, and a preview of each sheet. The
  // sheets are laid out by edits_craft::print as an engine document with no
  // tab; the system print dialog that follows picks the printer and copies.
  // A file edits cannot lay out prints one page to a sheet, as before.
  import { onDestroy, untrack } from "svelte";
  import Dialog from "./Dialog.svelte";
  import Icon from "./Icon.svelte";
  import { printClose, printLayout, type PrintOptions, type PrintSheet, type Transport } from "./api";
  import { lang, t, type Key } from "./i18n.svelte";
  import {
    PAPERS,
    defaultPaper,
    parseRange,
    printPages,
    printSheets,
    renderCanvas,
    type PrintPrefs,
  } from "./print";
  import type { Viewer } from "./viewer";

  interface Props {
    viewer: Viewer;
    transport: Transport;
    dpi: number;
    ondpi: (dpi: number) => void;
    prefs: PrintPrefs | undefined;
    onprefs: (p: PrintPrefs) => void;
    onclose: () => void;
  }
  let { viewer, transport, dpi, ondpi, prefs, onprefs, onclose }: Props = $props();

  // Fixed while the dialog is open.
  const count = untrack(() => viewer.pageCount);
  const current = untrack(() => viewer.currentPage());
  const doc = untrack(() => viewer.info.doc);
  const saved = untrack(() => prefs);

  let which = $state<"all" | "current" | "range">("all");
  let range = $state("");
  let quality = $state(untrack(() => (dpi >= 300 ? 300 : 150)));
  let layout = $state<PrintOptions["layout"]>("size");
  let size = $state<PrintOptions["size"]>(saved?.size ?? "fit");
  let scale = $state(saved?.scale ?? 100);
  let perSheet = $state(4);
  let order = $state<PrintOptions["order"]>("horizontal");
  let border = $state(false);
  let subset = $state<PrintOptions["subset"]>("both");
  let binding = $state<PrintOptions["binding"]>(saved?.binding ?? (lang() === "ar" ? "right" : "left"));
  let tileScale = $state(200);
  let overlapMm = $state(6);
  let cutMarks = $state(true);
  let paper = $state(saved?.paper && PAPERS.some((p) => p.id === saved.paper) ? saved.paper : defaultPaper());
  let orientation = $state<PrintOptions["orientation"]>("auto");
  let content = $state<PrintOptions["content"]>(saved?.content ?? "document-and-markups");

  let done = $state(-1); // pictures prepared; -1 before starting
  let total = $state(0);
  let error = $state("");
  let stop = false;
  let closed = false;

  const pages = $derived(
    which === "all"
      ? Array.from({ length: count }, (_, i) => i)
      : which === "current"
        ? [current]
        : parseRange(range, count),
  );

  const scaleOk = (v: number) => Number.isFinite(v) && v >= 1 && v <= 1000;
  const optionsOk = $derived(
    !!pages?.length &&
      (layout !== "size" || size !== "custom" || scaleOk(scale)) &&
      (layout !== "poster" || (scaleOk(tileScale) && overlapMm >= 0 && overlapMm <= 50)),
  );

  const options: PrintOptions | null = $derived.by(() => {
    if (!optionsOk || !pages) return null;
    const p = PAPERS.find((x) => x.id === paper) ?? PAPERS[0];
    return {
      pages,
      paper: [p.w, p.h],
      orientation,
      layout,
      size,
      scale: layout === "poster" ? tileScale : scale,
      per_sheet: perSheet,
      order,
      border,
      auto_rotate: true,
      subset,
      binding,
      creep: 0,
      overlap: (overlapMm / 25.4) * 72,
      cut_marks: cutMarks,
      content,
    };
  });

  // ---- laying out: one call in flight, only the newest options laid out.
  type Laid = { doc: number; sheets: PrintSheet[]; key: string };
  let laid = $state.raw<Laid | null>(null);
  let layoutError = $state("");
  let laying = $state(false);
  let want: PrintOptions | null = null;
  let running: Promise<void> | null = null;
  let timer = 0;
  let laidWhat = "";

  async function runLayouts() {
    laying = true;
    while (want && !closed) {
      const o = want;
      want = null;
      const key = JSON.stringify(o);
      try {
        const r = await printLayout(doc, o);
        if (closed) {
          void printClose(r.doc);
          break;
        }
        const old = laid;
        laid = { ...r, key };
        layoutError = "";
        if (old) void printClose(old.doc);
        // Another kind of layout or other pages are other sheets: show the
        // first; a change of paper, scale or content keeps the sheet shown.
        const what = `${o.layout} ${o.pages.join(",")}`;
        sheet = what === laidWhat ? Math.min(sheet, Math.max(0, r.sheets.length - 1)) : 0;
        laidWhat = what;
      } catch (e) {
        layoutError = String(e);
        const old = laid;
        laid = null;
        if (old) void printClose(old.doc);
      }
    }
    laying = false;
    running = null;
  }

  function schedule(o: PrintOptions | null) {
    clearTimeout(timer);
    if (!o) return;
    want = o;
    timer = window.setTimeout(() => {
      if (!running) running = runLayouts();
    }, 120);
  }

  $effect(() => {
    schedule(options);
  });

  /** The sheets for the options shown now, waiting for a layout in flight. */
  async function settled(): Promise<Laid | null> {
    clearTimeout(timer);
    if (want && !running) running = runLayouts();
    while (running) await running;
    return laid && options && laid.key === JSON.stringify(options) ? laid : null;
  }

  // ---- preview
  let sheet = $state(0);
  let canvas = $state<HTMLCanvasElement | null>(null);
  let drawn = 0;
  const PREVIEW = 300; // CSS px, the longer side

  $effect(() => {
    const l = laid;
    const i = sheet;
    const c = canvas;
    if (!l || !c || !l.sheets[i]) return;
    const s = l.sheets[i];
    const ratio = window.devicePixelRatio || 1;
    const k = PREVIEW / Math.max(s.w, s.h);
    const previewDpi = 72 * k * ratio;
    const n = ++drawn;
    renderCanvas(transport, l.doc, i, s, previewDpi, 950)
      .then((img) => {
        if (n !== drawn || closed) return;
        c.width = img.width;
        c.height = img.height;
        c.style.width = `${Math.round(s.w * k)}px`;
        c.style.height = `${Math.round(s.h * k)}px`;
        c.getContext("2d")!.drawImage(img, 0, 0);
        img.width = img.height = 0;
      })
      .catch(() => {});
  });

  async function submit() {
    if (!pages?.length || done >= 0) return;
    ondpi(quality);
    onprefs({ paper, size, scale, content, binding });
    error = "";
    done = 0;
    stop = false;
    try {
      const l = await settled();
      let printed: boolean;
      if (l) {
        total = l.sheets.length;
        printed = await printSheets(
          transport,
          l.doc,
          l.sheets,
          quality,
          (n) => (done = n),
          () => stop,
        );
      } else {
        total = pages.length;
        printed = await printPages(
          viewer,
          transport,
          pages,
          quality,
          (n) => (done = n),
          () => stop,
        );
      }
      if (printed || stop) onclose();
    } catch (err) {
      error = t("print.failed", { error: String(err) });
      done = -1;
    }
  }

  function cancel() {
    if (done >= 0) stop = true;
    else onclose();
  }

  onDestroy(() => {
    closed = true;
    clearTimeout(timer);
    // The sheets stay open while the print preview reads the pictures; they
    // are pictures by then, so the document can go.
    if (laid) void printClose(laid.doc);
  });

  const layouts: { id: PrintOptions["layout"]; key: Key }[] = [
    { id: "size", key: "print.lay.size" },
    { id: "multiple", key: "print.lay.multiple" },
    { id: "booklet", key: "print.lay.booklet" },
    { id: "poster", key: "print.lay.poster" },
  ];
  const sheets = $derived(laid?.sheets.length ?? 0);
</script>

<Dialog
  title={t("print.title")}
  titleId="print-title"
  ok={t("print.next")}
  canOk={!!options}
  busy={done >= 0}
  {error}
  xwide
  onok={() => void submit()}
  oncancel={cancel}
>
  <div class="cols">
    <div class="opts">
      <fieldset>
        <legend>{t("print.pages")}</legend>
        <label>
          <input type="radio" bind:group={which} value="all" />
          {t("print.all", { n: count })}
        </label>
        <label>
          <input type="radio" bind:group={which} value="current" />
          {t("print.current", { n: current + 1 })}
        </label>
        <label class="range">
          <input type="radio" bind:group={which} value="range" />
          {t("print.range")}
          <input
            type="text"
            dir="ltr"
            bind:value={range}
            placeholder={t("print.rangeHint")}
            onfocus={() => (which = "range")}
            aria-invalid={which === "range" && range.trim() !== "" && !pages}
          />
        </label>
        {#if which === "range" && range.trim() !== "" && !pages}
          <p class="bad" role="alert">{t("print.badRange", { n: count })}</p>
        {/if}
      </fieldset>

      <fieldset>
        <legend>{t("print.layout")}</legend>
        <div class="seg" role="radiogroup" aria-label={t("print.layout")}>
          {#each layouts as l (l.id)}
            <label class:on={layout === l.id}>
              <input type="radio" name="print-layout" bind:group={layout} value={l.id} />
              {t(l.key)}
            </label>
          {/each}
        </div>
        {#if layout === "size"}
          <label><input type="radio" bind:group={size} value="fit" />{t("print.fit")}</label>
          <label><input type="radio" bind:group={size} value="actual" />{t("print.actual")}</label>
          <label><input type="radio" bind:group={size} value="shrink" />{t("print.shrink")}</label>
          <label>
            <input type="radio" bind:group={size} value="custom" />{t("print.custom")}
            <input
              type="number"
              min="1"
              max="1000"
              bind:value={scale}
              aria-label={t("print.scale")}
              onfocus={() => (size = "custom")}
              aria-invalid={size === "custom" && !scaleOk(scale)}
            />%
          </label>
        {:else if layout === "multiple"}
          <label class="pair">
            {t("print.perSheet")}
            <select bind:value={perSheet}>
              {#each [2, 4, 6, 9, 16] as n (n)}<option value={n}>{n}</option>{/each}
            </select>
          </label>
          <label class="pair">
            {t("print.order")}
            <select bind:value={order}>
              <option value="horizontal">{t("print.order.h")}</option>
              <option value="horizontal-reversed">{t("print.order.hr")}</option>
              <option value="vertical">{t("print.order.v")}</option>
              <option value="vertical-reversed">{t("print.order.vr")}</option>
            </select>
          </label>
          <label><input type="checkbox" bind:checked={border} />{t("print.border")}</label>
        {:else if layout === "booklet"}
          <label class="pair">
            {t("print.subset")}
            <select bind:value={subset}>
              <option value="both">{t("print.subset.both")}</option>
              <option value="front">{t("print.subset.front")}</option>
              <option value="back">{t("print.subset.back")}</option>
            </select>
          </label>
          <label class="pair">
            {t("print.binding")}
            <select bind:value={binding}>
              <option value="left">{t("print.binding.left")}</option>
              <option value="right">{t("print.binding.right")}</option>
            </select>
          </label>
          <p class="note">{t("print.bookletNote")}</p>
        {:else}
          <label class="pair">
            {t("print.tile")}
            <input
              type="number"
              min="1"
              max="1000"
              bind:value={tileScale}
              aria-invalid={!scaleOk(tileScale)}
            />
          </label>
          <label class="pair">
            {t("print.overlap")}
            <input
              type="number"
              min="0"
              max="50"
              step="1"
              bind:value={overlapMm}
              aria-invalid={!(overlapMm >= 0 && overlapMm <= 50)}
            />
          </label>
          <label><input type="checkbox" bind:checked={cutMarks} />{t("print.cutMarks")}</label>
        {/if}
      </fieldset>

      <fieldset>
        <legend>{t("print.sheet")}</legend>
        <label class="pair">
          {t("print.paper")}
          <select bind:value={paper}>
            {#each PAPERS as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
          </select>
        </label>
        <label class="pair">
          {t("print.orientation")}
          <select bind:value={orientation}>
            <option value="auto">{t("print.orient.auto")}</option>
            <option value="portrait">{t("print.orient.portrait")}</option>
            <option value="landscape">{t("print.orient.landscape")}</option>
          </select>
        </label>
        <label class="pair">
          {t("print.content")}
          <select bind:value={content}>
            <option value="document-and-markups">{t("print.content.markups")}</option>
            <option value="document">{t("print.content.document")}</option>
            <option value="document-and-stamps">{t("print.content.stamps")}</option>
            <option value="form-fields-only">{t("print.content.fields")}</option>
          </select>
        </label>
        <label class="pair">
          {t("print.quality")}
          <select bind:value={quality}>
            <option value={150}>{t("print.standard")}</option>
            <option value={300}>{t("print.high")}</option>
          </select>
        </label>
      </fieldset>
    </div>

    <div class="preview" aria-label={t("print.preview")}>
      <div class="frame" class:dim={laying}>
        {#if laid}
          <canvas bind:this={canvas} class="sheet"></canvas>
        {:else if layoutError}
          <p class="note">{t("print.noLayout", { error: layoutError })}</p>
        {:else}
          <p class="note">{t("print.laying")}</p>
        {/if}
      </div>
      {#if laid && sheets > 0}
        <div class="nav">
          <button
            type="button"
            class="icon prev"
            aria-label={t("print.prevSheet")}
            disabled={sheet <= 0}
            onclick={() => (sheet = Math.max(0, sheet - 1))}
          >
            <Icon name="chevronRight" size={16} />
          </button>
          <span class="count" aria-live="polite">{t("print.sheetOf", { n: sheet + 1, total: sheets })}</span>
          <button
            type="button"
            class="icon next"
            aria-label={t("print.nextSheet")}
            disabled={sheet >= sheets - 1}
            onclick={() => (sheet = Math.min(sheets - 1, sheet + 1))}
          >
            <Icon name="chevronRight" size={16} />
          </button>
        </div>
      {/if}
      {#if done >= 0}
        <p class="progress" aria-live="polite">
          {t("print.preparingSheet", { done: Math.min(done + 1, total), total })}
          <progress max={total} value={done}></progress>
        </p>
      {:else}
        <p class="note">{t("print.note")}</p>
      {/if}
    </div>
  </div>
</Dialog>

<style>
  .cols {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 320px;
    gap: 20px;
  }
  @media (max-width: 720px) {
    .cols {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  .opts {
    display: grid;
    gap: 16px;
    align-content: start;
  }
  .range input[type="text"] {
    flex: 1;
  }
  .pair {
    justify-content: space-between;
  }
  .pair select,
  .pair input {
    width: 13em;
  }
  .bad {
    margin: 0;
    color: var(--error);
  }
  .seg {
    display: flex;
    gap: 4px;
    padding: 3px;
    border-radius: var(--r-panel);
    background: var(--hover);
  }
  .seg label {
    position: relative;
    flex: 1;
    justify-content: center;
    padding: 4px 6px;
    border-radius: var(--r-control);
    color: var(--text-2);
    cursor: pointer;
  }
  .seg label:hover {
    color: var(--text);
  }
  .seg label.on {
    background: var(--raised);
    color: var(--accent-text);
    font-weight: 700;
    box-shadow: 0 0 0 1px var(--edge);
  }
  .seg label:focus-within {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .seg input {
    position: absolute;
    opacity: 0;
    width: 1px;
    height: 1px;
    margin: 0;
  }
  .preview {
    display: grid;
    gap: 8px;
    align-content: start;
  }
  .frame {
    display: grid;
    place-items: center;
    height: 320px;
    padding: 10px;
    border-radius: var(--r-panel);
    background: var(--canvas);
  }
  .frame.dim .sheet {
    opacity: 0.6;
  }
  .sheet {
    background: #fff;
    box-shadow: var(--page-elev);
  }
  .nav {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
  }
  /* One chevron, turned for Previous; both turn again in right-to-left. */
  .nav .prev :global(svg) {
    transform: scaleX(-1);
  }
  :global([dir="rtl"]) .nav .next :global(svg) {
    transform: scaleX(-1);
  }
  :global([dir="rtl"]) .nav .prev :global(svg) {
    transform: none;
  }
  .nav .icon {
    padding: 4px;
    display: grid;
    place-items: center;
  }
  .count {
    min-width: 9em;
    text-align: center;
    color: var(--text-2);
  }
  .progress {
    display: grid;
    gap: 8px;
    margin: 0;
    color: var(--muted);
  }
  progress {
    width: 100%;
  }
</style>
