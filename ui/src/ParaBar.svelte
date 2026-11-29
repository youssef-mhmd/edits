<script lang="ts">
  // The look of the paragraph open in "Edit text": font, size, bold,
  // italic, colour and alignment. Changes show in the editor at once and
  // are saved with its text when it closes (one undo step). Focus in these
  // controls keeps the paragraph open; buttons never take it.
  import type { ParagraphView, ParaStylePatch } from "./api";
  import type { TextEdits } from "./textedit";
  import { t } from "./i18n.svelte";

  interface Props {
    para: ParagraphView;
    edits: TextEdits;
    /** Installed font families: [name, has Arabic]. */
    fonts: [string, boolean][];
  }
  let { para, edits, fonts }: Props = $props();

  const COLORS: number[][] = [
    [0, 0, 0],
    [0.35, 0.35, 0.38],
    [1, 1, 1],
    [0.85, 0.15, 0.12],
    [0.95, 0.55, 0.1],
    [0.15, 0.55, 0.25],
    [0.15, 0.4, 0.8],
    [0.45, 0.2, 0.65],
  ];
  const css = (c: number[]) => `rgb(${c.map((v) => Math.round(v * 255)).join(" ")})`;
  const same = (a: number[], b: number[]) => a.every((v, k) => Math.abs(v - b[k]) < 0.01);
  // The paragraph's family is offered even when it is not in the list.
  const families = $derived(
    fonts.some(([f]) => f === para.family) ? fonts : [[para.family, false], ...fonts],
  );
  const set = (s: ParaStylePatch) => edits.restyle(s);
  const keep = (e: MouseEvent) => e.preventDefault();
</script>

<span
  class="parabar"
  role="group"
  aria-label={t("etext.bar")}
  onfocusout={(e) => edits.barBlur(e.relatedTarget)}
>
  <select
    class="font"
    value={para.family}
    title={t("item.font")}
    aria-label={t("item.font")}
    onchange={(e) => set({ family: e.currentTarget.value })}
  >
    {#each families as [name] (name)}
      <option value={name}>{name}</option>
    {/each}
  </select>
  <input
    class="size"
    type="number"
    min="4"
    max="400"
    step="0.5"
    value={Math.round(para.size * 10) / 10}
    title={t("item.size")}
    aria-label={t("item.size")}
    onchange={(e) => {
      const v = Number(e.currentTarget.value);
      if (v >= 4 && v <= 400) set({ size: v });
    }}
  />
  <button
    class:active={para.bold}
    aria-pressed={para.bold}
    title={t("item.bold")}
    onmousedown={keep}
    onclick={() => set({ bold: !para.bold })}
  >
    <b>B</b>
  </button>
  <button
    class:active={para.italic}
    aria-pressed={para.italic}
    title={t("item.italic")}
    onmousedown={keep}
    onclick={() => set({ italic: !para.italic })}
  >
    <i>I</i>
  </button>
  <span class="swatches" role="group" aria-label={t("item.textColor")}>
    {#each COLORS as c (c.join())}
      <button
        class="swatch"
        class:active={same(para.color, c)}
        style:background={css(c)}
        title={t("item.textColor")}
        aria-label={css(c)}
        onmousedown={keep}
        onclick={() => set({ color: c })}
      ></button>
    {/each}
  </span>
  <select
    value={para.align}
    title={t("item.align")}
    aria-label={t("item.align")}
    onchange={(e) => set({ align: e.currentTarget.value as ParagraphView["align"] })}
  >
    <option value="left">{t("item.alignLeft")}</option>
    <option value="center">{t("item.alignCenter")}</option>
    <option value="right">{t("item.alignRight")}</option>
    <option value="justify">{t("etext.justify")}</option>
  </select>
</span>

<style>
  .parabar {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-wrap: wrap;
  }
  .font {
    max-width: 170px;
  }
  .size {
    width: 4.5em;
  }
  .swatches {
    display: flex;
    gap: 2px;
  }
  .swatch {
    width: 18px;
    height: 18px;
    min-width: 18px;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 50%;
    cursor: pointer;
    transition: transform var(--dur-fast) var(--ease);
  }
  .swatch:hover {
    transform: scale(1.15);
  }
  .swatch.active {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  button:not(.swatch) {
    min-width: 32px;
    min-height: 32px;
    padding: 2px 8px;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--text);
    font: inherit;
    transition: background-color var(--dur-fast) var(--ease);
  }
  button:not(.swatch):hover {
    background: var(--control-hover);
  }
  button.active {
    background: var(--selected) !important;
    color: var(--accent);
  }
  select,
  input {
    height: 30px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    background: var(--ribbon);
    color: var(--text);
    font: inherit;
  }
  select:hover,
  input:hover {
    border-color: var(--accent);
  }
</style>
