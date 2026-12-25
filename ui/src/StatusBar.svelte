<script lang="ts">
  // The status bar: page, what the tool waits for, text recognition,
  // layout and zoom; for a document being written, pages, words and the
  // preview's zoom.
  import Icon from "./Icon.svelte";
  import type { AnnotView } from "./api";
  import { t } from "./i18n.svelte";
  import type { MeasureStatus } from "./measure";
  import { MODES } from "./ribbontools";
  import type { Tab } from "./tabs";
  import type { Tool, ViewMode, Viewer } from "./viewer";
  import type { Writer, WriterStatus } from "./writer/writer";

  interface Props {
    viewer: Viewer | null;
    writer: Writer | null;
    wstatus: WriterStatus | null;
    active: Tab | null;
    page: number;
    pageInput: string;
    /** The page number is being typed: the view does not overwrite it. */
    editingPage: boolean;
    zoomPct: number;
    mode: ViewMode;
    tool: Tool;
    selAnnot: AnnotView | null;
    measureStatus: MeasureStatus | null;
    /** Opens the scale dialog for a page. */
    onscale: (page: number) => void;
    onstopOcr: (tabId: number) => void;
  }
  let {
    viewer,
    writer,
    wstatus,
    active,
    page,
    pageInput = $bindable(),
    editingPage = $bindable(),
    zoomPct,
    mode,
    tool,
    selAnnot,
    measureStatus,
    onscale,
    onstopOcr,
  }: Props = $props();

  // The zoom slider runs from 20% to 500%, with 100% in the middle.
  const zoomToSlider = (pct: number) =>
    Math.min(100, Math.max(0, 50 + (50 * Math.log(pct / 100)) / Math.log(5)));
  const sliderToZoom = (v: number) => 100 * Math.pow(5, (v - 50) / 50);
  // 100% is actual size: 96 CSS px per inch, 72 points per inch.
  const setZoomPct = (pct: number) => viewer?.setZoom(pct / 100 / (72 / 96));
  const zoomBy = (k: number) => viewer?.setZoom(viewer.zoom * k);

  // The writer's preview zoom, shown with the same controls; read again after
  // each change and with each status (a fitted zoom follows the pane).
  let wzoom = $state(100);
  $effect(() => {
    void wstatus;
    if (writer) wzoom = writer.zoomPercent();
  });
  function setWriterZoom(pct: number) {
    if (!writer) return;
    writer.setPreviewZoom(pct / 100);
    wzoom = writer.zoomPercent();
  }
  function fitWriter() {
    if (!writer) return;
    writer.setPreviewZoom(0);
    wzoom = writer.zoomPercent();
  }

  function goToTyped() {
    const n = parseInt(pageInput, 10);
    if (viewer && Number.isFinite(n)) viewer.navigate(n - 1);
    editingPage = false;
    pageInput = String(page + 1);
    viewer?.scroller.focus();
  }
</script>

{#if viewer}
  <!-- The status bar: page, text recognition, zoom. -->
  <footer>
    <label class="pageno">
      {t("rib.page")}
      <input
        id="page-input"
        inputmode="numeric"
        aria-label={t("bar.pageNumber")}
        bind:value={pageInput}
        onfocus={(e) => {
          editingPage = true;
          (e.currentTarget as HTMLInputElement).select();
        }}
        onblur={() => {
          editingPage = false;
          pageInput = String(page + 1);
        }}
        onkeydown={(e) => {
          if (e.key === "Enter") goToTyped();
          if (e.key === "Escape") (e.currentTarget as HTMLInputElement).blur();
        }}
        title={t("bar.goTo")}
      />
      <span>{t("rib.of", { pages: viewer.pageCount })}</span>
    </label>
    {#if active?.dirty}<span class="st-dirty">{t("unsaved.marker")}</span>{/if}
    <!-- What the chosen tool waits for, as Word says it: on the status bar. -->
    {#if !selAnnot && (tool === "note" || tool === "text" || tool === "stamp" || tool === "image" || tool === "tick" || tool === "cross" || tool === "sign" || tool === "ink" || tool === "line" || tool === "arrow" || tool === "square" || tool === "circle")}
      <span class="ctx-hint st-hint">{t(`hint.${tool}` as "hint.note")}</span>
    {:else if tool === "highlight" || tool === "underline" || tool === "strikeout" || tool === "squiggly"}
      <span class="ctx-hint st-hint">{t(`hint.${tool}`)}</span>
    {:else if tool === "certsign"}
      <span class="ctx-hint st-hint">{t("csig.drawHint")}</span>
    {:else if tool === "mscale"}
      <span class="ctx-hint st-hint">{t("hint.mscale")}</span>
    {:else if measureStatus && (tool === "mdist" || tool === "mperim" || tool === "marea")}
      {@const ms = measureStatus}
      <span class="st-measure" role="status">
        <button class="st-scale" title={t("scale.buttonTitle")} onclick={() => onscale(ms.page)}>
          <Icon name="measureScale" size={16} />{ms.ratio ?? t("scale.none")}
        </button>
        {#if ms.reading}<span class="st-reading">{ms.reading}</span>{/if}
        <span class="ctx-hint st-hint">
          {t(`hint.${tool}` as "hint.mdist")}{#if ms.snapping === "loading"}
            · {t("measure.snapLoading")}{/if}
        </span>
      </span>
    {/if}
    {#if active?.ocr}
      {@const run = active.ocr}
      {@const tab = active}
      <span class="ocr-run" role="status">
        <progress max={run.total} value={run.done}></progress>
        {t("ocr.running", { done: Math.min(run.done + 1, run.total), total: run.total })}
        <button onclick={() => onstopOcr(tab.id)}>{t("ocr.stop")}</button>
      </span>
    {/if}
    <span class="grow"></span>
    <!-- Layout and zoom do nothing while pages are organised. -->
    {#if !active?.organize}
      {#each MODES as [m, icon, label] (m)}
        <button
          class="st-btn"
          class:active={mode === m}
          aria-pressed={mode === m}
          onclick={() => viewer?.setMode(m)}
          title={t(label)}
          aria-label={t(label)}
        >
          <Icon name={icon} size={16} />
        </button>
      {/each}
      <span class="sep"></span>
      <button
        class="st-btn"
        onclick={() => zoomBy(0.8)}
        title={t("bar.zoomOutTitle")}
        aria-label={t("bar.zoomOut")}
      >
        <Icon name="minus" size={16} />
      </button>
      <input
        class="zoom-slider"
        type="range"
        min="0"
        max="100"
        step="any"
        aria-label={t("rib.zoom")}
        value={zoomToSlider(zoomPct)}
        oninput={(e) => setZoomPct(sliderToZoom(Number(e.currentTarget.value)))}
        style:--fill={`${zoomToSlider(zoomPct)}%`}
      />
      <button
        class="st-btn"
        onclick={() => zoomBy(1.25)}
        title={t("bar.zoomInTitle")}
        aria-label={t("bar.zoomIn")}
      >
        <Icon name="plus" size={16} />
      </button>
      <button class="zoom" dir="ltr" onclick={() => viewer?.fitWidth()} title={t("bar.fitWidthTitle")}>
        {zoomPct}%
      </button>
    {/if}
  </footer>
{:else if writer && wstatus}
  {@const ws = wstatus}
  <!-- The writer's status bar: pages, words, the preview's zoom. -->
  <footer>
    <span>{t("w.pageOf", { page: Math.min(ws.page + 1, Math.max(1, ws.pages)), pages: ws.pages })}</span>
    <span class="sep"></span>
    <span>{t("w.words", { n: ws.words })}</span>
    {#if ws.dirty}<span class="st-dirty">{t("unsaved.marker")}</span>{/if}
    {#if ws.error}
      <span class="sep"></span>
      <span class="st-error" dir="auto" title={ws.error}>{t("w.layoutFailed", { error: ws.error })}</span>
    {/if}
    <span class="grow"></span>
    <button
      class="st-btn"
      onclick={() => setWriterZoom(wzoom * 0.8)}
      title={t("bar.zoomOutTitle")}
      aria-label={t("bar.zoomOut")}
    >
      <Icon name="minus" size={16} />
    </button>
    <input
      class="zoom-slider"
      type="range"
      min="0"
      max="100"
      step="any"
      aria-label={t("w.zoom")}
      value={zoomToSlider(wzoom)}
      oninput={(e) => setWriterZoom(sliderToZoom(Number(e.currentTarget.value)))}
      style:--fill={`${zoomToSlider(wzoom)}%`}
    />
    <button
      class="st-btn"
      onclick={() => setWriterZoom(wzoom * 1.25)}
      title={t("bar.zoomInTitle")}
      aria-label={t("bar.zoomIn")}
    >
      <Icon name="plus" size={16} />
    </button>
    <button class="zoom" dir="ltr" onclick={fitWriter} title={t("w.fit")}>{wzoom}%</button>
  </footer>
{/if}

<style>
  /* Status bar. */
  footer {
    display: flex;
    align-items: center;
    gap: 4px;
    height: 32px;
    padding: 0 14px;
    flex: none;
    background: var(--bar);
    border-top: 1px solid var(--edge);
    color: var(--text-2);
    font-size: 12px;
    user-select: none;
    white-space: nowrap;
  }
  footer .sep {
    height: 16px;
  }
  /* What is on the right (layout, zoom) never gives way; a long hint is
     cut with an ellipsis instead. */
  footer > :global(*) {
    flex: none;
  }
  .st-btn {
    display: grid;
    place-content: center;
    width: 26px;
    height: 24px;
    padding: 0 !important;
    color: inherit;
  }
  /* State, not a control: a cobalt dot and its words. */
  .st-dirty {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    margin-inline-start: 12px;
    color: var(--text-2);
  }
  .st-dirty::before {
    content: "";
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent);
  }
  .st-error {
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--error);
  }
  .pageno {
    display: flex;
    align-items: center;
    gap: 8px;
    font-variant-numeric: tabular-nums;
  }
  .pageno input {
    width: 5ch;
    height: 22px;
    padding: 0 4px;
    text-align: center;
    border-color: transparent;
    background: var(--raised);
    box-shadow: 0 0 0 1px var(--edge);
    border-radius: 5px;
    color: var(--text);
    font-size: 12px;
  }
  .zoom-slider {
    appearance: none;
    width: 110px;
    height: 4px;
    margin: 0 4px;
    padding: 0;
    border: 0;
    border-radius: 2px;
    background: linear-gradient(to right, var(--accent) var(--fill), var(--edge) var(--fill));
    cursor: pointer;
  }
  :global(html[dir="rtl"]) .zoom-slider {
    background: linear-gradient(to left, var(--accent) var(--fill), var(--edge) var(--fill));
  }
  .zoom-slider::-webkit-slider-thumb {
    appearance: none;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--raised);
    border: 0;
    box-shadow:
      0 0 0 1.5px var(--accent),
      0 1px 3px var(--popup-shadow);
    transition: transform var(--dur-fast) var(--ease);
  }
  .zoom-slider:hover::-webkit-slider-thumb {
    transform: scale(1.2);
  }
  .zoom {
    min-width: 6ch;
    padding: 2px 8px !important;
    text-align: center;
    font-size: 12px;
    color: inherit;
    font-variant-numeric: tabular-nums;
  }
  /* What the tool waits for: plain words, cut short when the bar is full. */
  footer > .st-hint,
  .st-hint {
    flex: 0 1 auto;
    min-width: 0;
    margin-inline-start: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--text-2);
  }
  footer > .st-measure {
    display: inline-flex;
    flex: 0 1 auto;
    align-items: center;
    gap: 4px;
    min-width: 0;
    margin-inline-start: 8px;
    overflow: hidden;
  }
  .st-measure > :global(button),
  .st-reading {
    flex: none;
  }
  .st-scale {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    direction: ltr;
  }
  .st-reading {
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    direction: ltr;
  }
  .ocr-run {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-inline-start: 8px;
  }
  .ocr-run progress {
    width: 90px;
    accent-color: var(--accent);
  }
  /* Flat status bar buttons: no frame until pointed at. */
  footer button {
    border-color: transparent;
    background: transparent;
    border-radius: 7px;
  }
  footer button:hover:not(:disabled) {
    background: var(--hover);
    color: var(--text);
  }
  footer button.active {
    background: var(--accent-soft) !important;
    color: var(--accent-text) !important;
    border-color: transparent;
  }
  footer > .grow,
  .grow {
    flex: 1 1 0;
    min-width: 8px;
  }
  .sep {
    flex: none;
    width: 1px;
    height: 26px;
    margin-inline: 6px;
    background: var(--line-soft);
  }
</style>
