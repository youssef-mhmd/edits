<script lang="ts">
  // The writer's ribbon: Home (text), Insert (tables, pictures, page
  // breaks) and Layout (page setup, header, footer, numbers). Buttons keep
  // the editor's selection: they never take focus on mouse down.
  import Icon from "../Icon.svelte";
  import { fitRibbon } from "../ribbonfit";
  import { t, type Key } from "../i18n.svelte";
  import type { WriterSetup } from "../api";
  import type { Writer, WriterStatus } from "./writer";
  import type { Align } from "./schema";

  interface Props {
    writer: Writer;
    status: WriterStatus;
    /** Installed font families: [name, has Arabic]. */
    fonts: [string, boolean][];
    onexport: () => void;
  }
  let { writer, status, fonts, onexport }: Props = $props();

  type Pane = "home" | "insert" | "layout";
  const PANES: Pane[] = ["home", "insert", "layout"];
  let pane: Pane = $state("home");
  let switched = $state(false);
  let rows = $state(3);
  let cols = $state(3);
  // The writer's setup is plain data; `rev` makes the inputs read it again.
  let rev = $state(0);
  const setup: WriterSetup = $derived.by(() => {
    void rev;
    return writer.setup;
  });

  const keep = (e: MouseEvent) => e.preventDefault();
  const change = (patch: Partial<WriterSetup>) => {
    writer.setSetup(patch);
    rev++;
  };

  const COLORS = ["#000000", "#595959", "#c00000", "#e36c09", "#2e7d32", "#1f4e9c", "#6a1b9a"];
  const MARKS: {
    mark: "strong" | "em" | "underline" | "strike" | "sup" | "sub";
    key: Key;
    glyph: string;
    cls: string;
  }[] = [
    { mark: "strong", key: "w.bold", glyph: "B", cls: "b" },
    { mark: "em", key: "w.italic", glyph: "I", cls: "i" },
    { mark: "underline", key: "w.underline", glyph: "U", cls: "u" },
    { mark: "strike", key: "w.strike", glyph: "S", cls: "s" },
    { mark: "sup", key: "w.sup", glyph: "x²", cls: "" },
    { mark: "sub", key: "w.sub", glyph: "x₂", cls: "" },
  ];
  const ALIGNS: { align: Align; icon: string; key: Key }[] = [
    { align: "left", icon: "alignLeft", key: "w.alignLeft" },
    { align: "center", icon: "alignCenter", key: "w.alignCenter" },
    { align: "right", icon: "alignRight", key: "w.alignRight" },
    { align: "justify", icon: "alignJustify", key: "w.justify" },
  ];
  // Page sizes in millimetres, portrait.
  const SIZES: { key: Key; size: [number, number] }[] = [
    { key: "w.a4", size: [210, 297] },
    { key: "w.a5", size: [148, 210] },
    { key: "w.letter", size: [215.9, 279.4] },
    { key: "w.legal", size: [215.9, 355.6] },
  ];
  const MARGINS: { key: Key; m: [number, number, number, number] }[] = [
    { key: "w.marginsNormal", m: [25, 25, 25, 25] },
    { key: "w.marginsNarrow", m: [12.7, 12.7, 12.7, 12.7] },
    { key: "w.marginsWide", m: [25, 50, 25, 50] },
  ];
  const near = (a: number, b: number) => Math.abs(a - b) < 0.5;
  const landscape = $derived(setup.page[0] > setup.page[1]);
  const sizeIndex = $derived(
    SIZES.findIndex(({ size }) => {
      const [w, h] = landscape ? [size[1], size[0]] : size;
      return near(w, setup.page[0]) && near(h, setup.page[1]);
    }),
  );
  const marginIndex = $derived(MARGINS.findIndex(({ m }) => m.every((v, k) => near(v, setup.margins[k]))));
  const numbered = $derived(
    [
      setup.footer.left,
      setup.footer.center,
      setup.footer.right,
      setup.header.left,
      setup.header.center,
      setup.header.right,
    ].some((s) => s.includes("{page}")),
  );
  const families = $derived(fonts.map(([f]) => f));
  const withArabic = $derived(fonts.filter(([, a]) => a).map(([f]) => f));
  const listed = (list: string[], f: string) => (f && !list.includes(f) ? [f, ...list] : list);

  function setSize(i: number) {
    const s = SIZES[i]?.size;
    if (s) change({ page: landscape ? [s[1], s[0]] : [s[0], s[1]] });
  }

  function togglePageNumbers() {
    if (numbered) {
      const strip = (s: string) => s.replace(/\s*\{page\}(\s*\/\s*\{pages\})?\s*/g, "").trim();
      change({
        header: {
          left: strip(setup.header.left),
          center: strip(setup.header.center),
          right: strip(setup.header.right),
        },
        footer: {
          left: strip(setup.footer.left),
          center: strip(setup.footer.center),
          right: strip(setup.footer.right),
        },
      });
    } else {
      change({
        footer: {
          ...setup.footer,
          center: setup.footer.center ? `${setup.footer.center} {page}` : "{page} / {pages}",
        },
      });
    }
  }

  function num(e: Event, lo: number, hi: number): number | null {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    return Number.isFinite(v) && v >= lo && v <= hi ? v : null;
  }
</script>

<div class="ribbon">
  <div class="rtabs" role="tablist" aria-label={t("rib.tabs")}>
    {#each PANES as id (id)}
      <button
        class="rtab"
        data-tab={id}
        class:on={pane === id}
        role="tab"
        aria-selected={pane === id}
        onclick={() => {
          switched = true;
          pane = id;
        }}
        ondblclick={() => window.dispatchEvent(new Event("edits-ribbon-toggle"))}
      >
        {t(`w.tab.${id}` as Key)}
      </button>
    {/each}
  </div>
  <div class="ctxbar" use:fitRibbon class:switched role="toolbar" aria-label={t("w.bar")}>
    <!-- Home -->
    <div class="panel" data-tab="home" hidden={pane !== "home"}>
      <button class="big" onclick={onexport} title={t("w.exportTitle")}>
        <Icon name="exportPdf" />{t("w.export")}
      </button>
      <span class="sep"></span>
      <select
        class="style"
        value={status.block}
        title={t("w.style")}
        aria-label={t("w.style")}
        onchange={(e) => writer.setBlock(e.currentTarget.value)}
      >
        {#if !status.block}<option value="" disabled>—</option>{/if}
        <option value="paragraph">{t("w.normal")}</option>
        <option value="h1">{t("w.h1")}</option>
        <option value="h2">{t("w.h2")}</option>
        <option value="h3">{t("w.h3")}</option>
      </select>
      <select
        class="font"
        value={status.font}
        title={t("w.font")}
        aria-label={t("w.font")}
        onchange={(e) => writer.setMark("font", e.currentTarget.value || null)}
      >
        <option value="">{t("w.fontDefault")}</option>
        {#each listed(families, status.font) as f (f)}
          <option value={f}>{f}</option>
        {/each}
      </select>
      <input
        class="size"
        type="number"
        min="4"
        max="200"
        step="0.5"
        placeholder={String(setup.size)}
        value={status.size ?? ""}
        title={t("w.size")}
        aria-label={t("w.size")}
        onchange={(e) => {
          const raw = e.currentTarget.value;
          writer.setMark("size", raw === "" ? null : num(e, 4, 200));
        }}
      />
      <span class="sep"></span>
      {#each MARKS as m (m.mark)}
        <button
          class="mark {m.cls}"
          class:active={status.marks.has(m.mark)}
          aria-pressed={status.marks.has(m.mark)}
          title={t(m.key)}
          aria-label={t(m.key)}
          onmousedown={keep}
          onclick={() => writer.toggle(m.mark)}
        >
          {m.glyph}
        </button>
      {/each}
      <span class="swatches" role="group" aria-label={t("w.color")}>
        {#each COLORS as c (c)}
          <button
            class="swatch"
            class:active={(status.color ?? "#000000") === c}
            style:background={c}
            title={t("w.color")}
            aria-label={c}
            onmousedown={keep}
            onclick={() => writer.setMark("color", c === "#000000" ? null : c)}
          ></button>
        {/each}
      </span>
      <span class="sep"></span>
      {#each ALIGNS as a (a.align)}
        <button
          class:active={status.align === a.align}
          aria-pressed={status.align === a.align}
          title={t(a.key)}
          aria-label={t(a.key)}
          onmousedown={keep}
          onclick={() => writer.setAlign(status.align === a.align ? "start" : a.align)}
        >
          <Icon name={a.icon} />
        </button>
      {/each}
      <select
        value={status.dir ?? ""}
        title={t("w.dir")}
        aria-label={t("w.dir")}
        onchange={(e) => {
          const v = e.currentTarget.value;
          writer.setDir(v === "rtl" || v === "ltr" ? v : null);
        }}
      >
        <option value="">{t("item.dirAuto")}</option>
        <option value="rtl">{t("item.dirRtl")}</option>
        <option value="ltr">{t("item.dirLtr")}</option>
      </select>
      <span class="sep"></span>
      <button
        class:active={status.list === "bullet"}
        aria-pressed={status.list === "bullet"}
        title={t("w.bullets")}
        aria-label={t("w.bullets")}
        onmousedown={keep}
        onclick={() => writer.toggleList("bullet")}
      >
        <Icon name="listBullet" />
      </button>
      <button
        class:active={status.list === "ordered"}
        aria-pressed={status.list === "ordered"}
        title={t("w.numbers")}
        aria-label={t("w.numbers")}
        onmousedown={keep}
        onclick={() => writer.toggleList("ordered")}
      >
        <Icon name="listNumber" />
      </button>
      <button
        title={t("w.outdent")}
        aria-label={t("w.outdent")}
        onmousedown={keep}
        onclick={() => writer.indent(false)}
      >
        <Icon name="indentLess" />
      </button>
      <button
        title={t("w.indent")}
        aria-label={t("w.indent")}
        onmousedown={keep}
        onclick={() => writer.indent(true)}
      >
        <Icon name="indentMore" />
      </button>
    </div>

    <!-- Insert -->
    <div class="panel" data-tab="insert" hidden={pane !== "insert"}>
      <span class="tablemake" role="group" aria-label={t("w.table")}>
        <button
          class="big"
          onmousedown={keep}
          onclick={() => writer.insertTable(rows, cols)}
          title={t("w.tableTitle")}
        >
          <Icon name="table" />{t("w.table")}
        </button>
        <input
          type="number"
          min="1"
          max="100"
          bind:value={rows}
          aria-label={t("w.rows")}
          title={t("w.rows")}
        />
        ×
        <input
          type="number"
          min="1"
          max="20"
          bind:value={cols}
          aria-label={t("w.cols")}
          title={t("w.cols")}
        />
      </span>
      <button class="big" onclick={() => void writer.addPicture()} title={t("w.pictureTitle")}>
        <Icon name="picture" />{t("w.picture")}
      </button>
      <button
        class="big"
        onmousedown={keep}
        onclick={() => writer.insertPageBreak()}
        title={t("w.breakTitle")}
      >
        <Icon name="pageBreak" />{t("w.break")}
      </button>
      {#if status.inTable}
        <span class="sep"></span>
        <span class="ctx-kind">{t("w.tableTools")}</span>
        <button onmousedown={keep} onclick={() => writer.table("rowBefore")}>{t("w.rowAbove")}</button>
        <button onmousedown={keep} onclick={() => writer.table("rowAfter")}>{t("w.rowBelow")}</button>
        <button onmousedown={keep} onclick={() => writer.table("colBefore")}>{t("w.colBefore")}</button>
        <button onmousedown={keep} onclick={() => writer.table("colAfter")}>{t("w.colAfter")}</button>
        <button onmousedown={keep} onclick={() => writer.table("header")}>{t("w.headerRow")}</button>
        <button onmousedown={keep} onclick={() => writer.table("merge")}>{t("w.merge")}</button>
        <button onmousedown={keep} onclick={() => writer.table("split")}>{t("w.split")}</button>
        <button onmousedown={keep} onclick={() => writer.table("delRow")}>{t("w.delRow")}</button>
        <button onmousedown={keep} onclick={() => writer.table("delCol")}>{t("w.delCol")}</button>
        <button onmousedown={keep} onclick={() => writer.table("delTable")}>
          <Icon name="delete" />{t("w.delTable")}
        </button>
      {/if}
      {#if status.picture}
        {@const pic = status.picture}
        <span class="sep"></span>
        <span class="ctx-kind">{t("w.pictureTools")}</span>
        <label class="field">
          {t("w.width")}
          <input
            type="range"
            min="10"
            max="100"
            step="5"
            value={pic.width}
            oninput={(e) => writer.setPicture({ width: Number(e.currentTarget.value) })}
          />
          {pic.width}%
        </label>
        {#each ALIGNS.slice(0, 3) as a (a.align)}
          <button
            class:active={pic.align === a.align}
            aria-pressed={pic.align === a.align}
            title={t(a.key)}
            aria-label={t(a.key)}
            onmousedown={keep}
            onclick={() => writer.setPicture({ align: a.align })}
          >
            <Icon name={a.icon} />
          </button>
        {/each}
        <input
          class="caption"
          dir="auto"
          placeholder={t("w.caption")}
          aria-label={t("w.caption")}
          value={pic.caption}
          onchange={(e) => writer.setPicture({ caption: e.currentTarget.value })}
        />
      {/if}
    </div>

    <!-- Layout -->
    <div class="panel" data-tab="layout" hidden={pane !== "layout"}>
      <label class="field">
        <Icon name="pageSetup" />
        <select
          value={sizeIndex}
          aria-label={t("w.pageSize")}
          title={t("w.pageSize")}
          onchange={(e) => setSize(+e.currentTarget.value)}
        >
          {#if sizeIndex < 0}<option value={-1}>
              {Math.round(setup.page[0])} × {Math.round(setup.page[1])} mm
            </option>{/if}
          {#each SIZES as s, i (s.key)}
            <option value={i}>{t(s.key)}</option>
          {/each}
        </select>
      </label>
      <button
        class:active={landscape}
        aria-pressed={landscape}
        title={t("w.landscape")}
        onclick={() => change({ page: [setup.page[1], setup.page[0]] })}
      >
        <Icon name="orientation" />{t("w.landscape")}
      </button>
      <label class="field">
        {t("w.margins")}
        <select
          value={marginIndex}
          aria-label={t("w.margins")}
          onchange={(e) => {
            const m = MARGINS[+e.currentTarget.value]?.m;
            if (m) change({ margins: [...m] as [number, number, number, number] });
          }}
        >
          {#if marginIndex < 0}<option value={-1}>{t("w.marginsCustom")}</option>{/if}
          {#each MARGINS as m, i (m.key)}
            <option value={i}>{t(m.key)}</option>
          {/each}
        </select>
      </label>
      <span class="sep"></span>
      <label class="field">
        {t("w.bodyFont")}
        <select
          class="font"
          value={setup.font}
          aria-label={t("w.bodyFont")}
          onchange={(e) => change({ font: e.currentTarget.value })}
        >
          {#each listed(families, setup.font) as f (f)}
            <option value={f}>{f}</option>
          {/each}
        </select>
      </label>
      <label class="field">
        {t("w.arabicFont")}
        <select
          class="font"
          value={setup.arabic_font}
          aria-label={t("w.arabicFont")}
          onchange={(e) => change({ arabic_font: e.currentTarget.value })}
        >
          {#each listed(withArabic, setup.arabic_font) as f (f)}
            <option value={f}>{f}</option>
          {/each}
        </select>
      </label>
      <input
        class="size"
        type="number"
        min="6"
        max="72"
        step="0.5"
        value={setup.size}
        title={t("w.bodySize")}
        aria-label={t("w.bodySize")}
        onchange={(e) => {
          const v = num(e, 6, 72);
          if (v) change({ size: v });
        }}
      />
      <label class="field">
        {t("w.spacing")}
        <select
          value={String(setup.line_spacing)}
          aria-label={t("w.spacing")}
          onchange={(e) => change({ line_spacing: Number(e.currentTarget.value) })}
        >
          {#each ["1", "1.15", "1.5", "2"] as v (v)}
            <option value={v}>{v}</option>
          {/each}
          {#if !["1", "1.15", "1.5", "2"].includes(String(setup.line_spacing))}
            <option value={String(setup.line_spacing)}>{setup.line_spacing}</option>
          {/if}
        </select>
      </label>
      <span class="sep"></span>
      <button
        class:active={numbered}
        aria-pressed={numbered}
        title={t("w.pageNumbersTitle")}
        onclick={togglePageNumbers}
      >
        <Icon name="pageNumber" />{t("w.pageNumbers")}
      </button>
      <label class="check">
        <input
          type="checkbox"
          checked={setup.title_page}
          onchange={(e) => change({ title_page: e.currentTarget.checked })}
        />
        {t("w.titlePage")}
      </label>
      <label class="check">
        <input
          type="checkbox"
          checked={setup.number_headings}
          onchange={(e) => change({ number_headings: e.currentTarget.checked })}
        />
        {t("w.numberHeadings")}
      </label>
      <span class="sep"></span>
      {#each [["header", "w.header"], ["footer", "w.footer"]] as [band, key] (band)}
        {@const b = band === "header" ? setup.header : setup.footer}
        <span class="band" role="group" aria-label={t(key as Key)} title={t("w.bandTitle")}>
          <Icon name={band} />
          {#each ["left", "center", "right"] as side (side)}
            <input
              dir="auto"
              class="bandin"
              placeholder={t(`w.${side}` as Key)}
              aria-label={`${t(key as Key)}: ${t(`w.${side}` as Key)}`}
              value={b[side as "left"]}
              onchange={(e) => change({ [band]: { ...b, [side]: e.currentTarget.value } })}
            />
          {/each}
        </span>
      {/each}
    </div>
  </div>
</div>

<style>
  .ribbon {
    background: var(--bar);
    padding: 0 8px 8px;
    border-bottom: 1px solid var(--edge);
    flex: none;
  }
  .rtabs {
    display: flex;
    gap: 2px;
    padding: 4px;
  }
  .rtab {
    position: relative;
    padding: 4px 12px 8px;
    border: 0;
    border-radius: var(--r-control);
    background: transparent;
    color: var(--muted);
  }
  .rtab:hover {
    background: var(--control-hover);
    color: var(--text);
  }
  .rtab.on {
    color: var(--accent);
    font-weight: 600;
  }
  .rtab.on::after {
    content: "";
    position: absolute;
    left: 11px;
    right: 11px;
    bottom: 2px;
    height: 3px;
    border-radius: 2px;
    background: currentColor;
  }
  .ctxbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
    min-height: 48px;
    padding: 4px 8px;
    background: var(--ribbon);
    border-radius: var(--r-panel);
    box-shadow:
      0 1px 2px var(--ribbon-shadow),
      0 1px 5px var(--ribbon-shadow);
    white-space: nowrap;
  }
  .panel {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
  }
  .panel[hidden] {
    display: none;
  }
  .ctxbar.switched .panel {
    animation: panel-in var(--dur) var(--ease);
  }
  @keyframes panel-in {
    from {
      opacity: 0;
      transform: translateY(-3px);
    }
  }
  .ctxbar button:not(.swatch) {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-height: 36px;
    border-color: transparent;
    background: transparent;
    border-radius: 6px;
  }
  .ctxbar button:not(.swatch):hover:not(:disabled) {
    background: var(--control-hover);
  }
  .ctxbar button.active {
    background: var(--selected);
    color: var(--accent);
  }
  .ctxbar button.big {
    padding: 4px 8px;
  }
  select,
  input:not([type="checkbox"]):not([type="range"]) {
    height: 30px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    background: var(--ribbon);
    color: var(--text);
    font: inherit;
  }
  .font {
    max-width: 160px;
  }
  .style {
    min-width: 110px;
  }
  .size {
    width: 4.5em;
  }
  .mark {
    min-width: 32px;
    justify-content: center;
    font-size: 15px;
  }
  .mark.b {
    font-weight: 700;
  }
  .mark.i {
    font-style: italic;
    font-family: Georgia, serif;
  }
  .mark.u {
    text-decoration: underline;
  }
  .mark.s {
    text-decoration: line-through;
  }
  .swatches {
    display: flex;
    gap: 4px;
    padding-inline: 4px;
  }
  .swatch {
    width: 18px;
    height: 18px;
    padding: 0;
    border-radius: 50%;
    border: 2px solid var(--ribbon);
    box-shadow: 0 0 0 1px var(--border);
    cursor: pointer;
  }
  .swatch.active {
    box-shadow: 0 0 0 2px var(--accent);
  }
  .sep {
    flex: none;
    width: 1px;
    height: 26px;
    margin-inline: 4px;
    background: var(--border);
    opacity: 0.7;
  }
  .field,
  .check,
  .tablemake,
  .band {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    color: var(--muted);
  }
  .tablemake input {
    width: 3.8em;
  }
  .ctx-kind {
    font-weight: 600;
    color: var(--format);
  }
  .caption {
    width: 16em;
  }
  .bandin {
    width: 9em;
  }
</style>
