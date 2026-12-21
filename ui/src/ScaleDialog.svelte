<script lang="ts">
  // A page's scale for measuring (M23): typed as a plan writes it ("1 cm = 1 m",
  // "1:50"), or from a length drawn on the page and its real size. With
  // `missing`, the page has none yet and the reader may measure in points.
  import { untrack } from "svelte";
  import Dialog from "./Dialog.svelte";
  import { t } from "./i18n.svelte";
  import type { ScaleSpec } from "./api";

  interface Props {
    page: number;
    count: number;
    /** The page has no scale: measuring stopped to ask for one. */
    missing: boolean;
    /** The scale in force now, if any. */
    current: string | null;
    /** A length drawn on the page (fractions), for "Draw a known length". */
    drawn: { from: number[]; to: number[] } | null;
    onapply: (pages: number[], spec: ScaleSpec) => Promise<void>;
    /** Start drawing a known length on the page. */
    ondraw: () => void;
    /** Measure this page in points instead. */
    onpoints: () => void;
    onclose: () => void;
  }
  let { page, count, missing, current, drawn, onapply, ondraw, onpoints, onclose }: Props = $props();

  // Opened again after drawing: on the drawn length.
  let how = $state<"type" | "draw">(untrack(() => (drawn ? "draw" : "type")));
  let text = $state("1 cm = 1 m");
  let real = $state("");
  let precision = $state(2);
  let which = $state<"page" | "all">("page");
  let busy = $state(false);
  let error = $state("");

  const canOk = $derived(how === "type" ? text.trim().length > 0 : drawn !== null && real.trim().length > 0);

  async function apply() {
    busy = true;
    error = "";
    const pages = which === "all" ? [...Array(count).keys()] : [page];
    const spec: ScaleSpec =
      how === "type"
        ? { text: text.trim(), precision }
        : { from: drawn!.from, to: drawn!.to, real: real.trim(), page, precision };
    try {
      await onapply(pages, spec);
      onclose();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<Dialog title={t("scale.title")} ok={t("scale.ok")} {canOk} {busy} {error} onok={apply} oncancel={onclose}>
  {#if missing}
    <p class="note missing">{t("scale.missing")}</p>
  {:else if current}
    <p class="note">{t("scale.current", { ratio: current })}</p>
  {/if}
  <fieldset>
    <legend>{t("scale.how")}</legend>
    <label><input type="radio" bind:group={how} value="type" /> {t("scale.type")}</label>
    <label><input type="radio" bind:group={how} value="draw" /> {t("scale.draw")}</label>
  </fieldset>
  {#if how === "type"}
    <label class="field">
      {t("scale.ratio")}
      <input type="text" bind:value={text} placeholder="1 cm = 1 m" spellcheck="false" dir="ltr" />
    </label>
    <p class="note">{t("scale.examples")}</p>
  {:else if drawn}
    <label class="field">
      {t("scale.real")}
      <input type="text" bind:value={real} placeholder="3.5 m" spellcheck="false" dir="ltr" />
    </label>
    <button type="button" class="redraw" onclick={ondraw}>{t("scale.redraw")}</button>
  {:else}
    <p class="note">{t("scale.drawHint")}</p>
    <button type="button" class="redraw" onclick={ondraw}>{t("scale.drawStart")}</button>
  {/if}
  <label class="field">
    {t("scale.precision")}
    <select bind:value={precision}>
      {#each [0, 1, 2, 3] as n (n)}<option value={n}>{n}</option>{/each}
    </select>
  </label>
  <fieldset>
    <legend>{t("scale.pages")}</legend>
    <label>
      <input type="radio" bind:group={which} value="page" />
      {t("scale.thisPage", { page: page + 1 })}
    </label>
    <label><input type="radio" bind:group={which} value="all" /> {t("scale.allPages", { n: count })}</label>
  </fieldset>
  {#snippet extra()}
    {#if missing}
      <button
        type="button"
        disabled={busy}
        onclick={() => {
          onpoints();
          onclose();
        }}
      >
        {t("scale.inPoints")}
      </button>
    {/if}
  {/snippet}
</Dialog>

<style>
  .field {
    display: grid;
    gap: 4px;
  }
  .missing {
    color: var(--text);
  }
  .redraw {
    justify-self: start;
  }
</style>
