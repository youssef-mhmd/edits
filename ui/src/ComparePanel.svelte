<script lang="ts">
  // Compare (M16): the list of changes between two files, shown in the sidebar.
  import { changePage, type Compared } from "./compare";
  import Icon from "./Icon.svelte";
  import { t } from "./i18n.svelte";

  interface Props {
    result: Compared;
    /** Which file this tab shows: the newer ("new") or the older ("old"). */
    side: "old" | "new";
    /** The other file's name. */
    other: string;
    /** The selected change, or -1. */
    current: number;
    onpick: (i: number) => void;
    onswap: () => void;
    onclose: () => void;
  }

  let { result, side, other, current, onpick, onswap, onclose }: Props = $props();

  const KIND = { inserted: "cmp.inserted", deleted: "cmp.deleted", replaced: "cmp.replaced" } as const;
  const DOT = { inserted: "ins", deleted: "del", replaced: "rep" } as const;
  const noText = $derived(side === "new" ? result.no_text_new : result.no_text_old);
  const noTextOther = $derived(side === "new" ? result.no_text_old : result.no_text_new);
  const nothing = $derived(result.old_words === 0 && result.new_words === 0);

  function step(d: number) {
    const n = result.changes.length;
    if (!n) return;
    onpick(current < 0 ? (d > 0 ? 0 : n - 1) : (current + d + n) % n);
  }

  /** Shortens a change's words for the list. */
  const short = (s: string) => (s.length > 80 ? `${s.slice(0, 80)}…` : s);
</script>

<div class="cmp-panel">
  <div class="bar" role="toolbar" aria-label={t("cmp.panel")}>
    <button
      onclick={() => step(-1)}
      disabled={!result.changes.length}
      title={t("cmp.prev")}
      aria-label={t("cmp.prev")}
    >
      <Icon name="arrowUp" size={16} />
    </button>
    <button
      onclick={() => step(1)}
      disabled={!result.changes.length}
      title={t("cmp.next")}
      aria-label={t("cmp.next")}
    >
      <Icon name="arrowDown" size={16} />
    </button>
    <span class="grow"></span>
    <button onclick={onswap} title={t("cmp.swapTitle", { name: other })}>{t("cmp.swap")}</button>
    <button onclick={onclose} title={t("cmp.closeTitle")}>{t("cmp.close")}</button>
  </div>
  <p class="sum" dir="auto">
    {t(side === "new" ? "cmp.againstOlder" : "cmp.againstNewer", { name: other })}
  </p>
  {#if nothing}
    <p class="note">{t("cmp.noText")}</p>
  {:else if !result.changes.length}
    <p class="note">{t("cmp.identical")}</p>
  {:else}
    <p class="counts">
      <span><span class="dot ins"></span>{t("cmp.inserted")} {result.inserted}</span>
      <span><span class="dot del"></span>{t("cmp.deleted")} {result.deleted}</span>
      <span><span class="dot rep"></span>{t("cmp.replaced")} {result.replaced}</span>
    </p>
  {/if}
  {#if !nothing && (noText.length || noTextOther.length)}
    <p class="note">{t("cmp.noTextPages", { n: noText.length + noTextOther.length })}</p>
  {/if}
  <ul>
    {#each result.changes as c, i (i)}
      <li>
        <button class="change" class:current={i === current} onclick={() => onpick(i)}>
          <span class="c-head">
            <span class="dot {DOT[c.kind]}"></span>
            <span class="c-kind">{t(KIND[c.kind])}</span>
            <span class="c-page">{t("cmp.page", { n: changePage(c, side) + 1 })}</span>
          </span>
          {#if c.old.text}<span class="c-text was" dir="auto">{short(c.old.text)}</span>{/if}
          {#if c.new.text}<span class="c-text now" dir="auto">{short(c.new.text)}</span>{/if}
        </button>
      </li>
    {/each}
  </ul>
</div>

<style>
  .cmp-panel {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .bar {
    display: flex;
    gap: 2px;
    padding: 4px 8px;
    border-bottom: 1px solid var(--border);
  }
  .bar button {
    min-width: 28px;
    height: 26px;
    padding: 0 6px;
    border: 1px solid transparent;
    border-radius: var(--r-control);
    background: none;
    color: var(--text);
    font: inherit;
    cursor: pointer;
  }
  .bar button:hover:not(:disabled) {
    background: var(--control-hover);
  }
  .bar button:disabled {
    color: var(--muted);
    cursor: default;
  }
  .grow {
    flex: 1;
  }
  .sum,
  .counts,
  .note {
    margin: 0;
    padding: 8px 12px 0;
    color: var(--muted);
    font-size: 12px;
  }
  .counts {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    color: var(--text);
  }
  .counts > span {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  ul {
    flex: 1;
    overflow: auto;
    min-height: 0;
    margin: 8px 0 0;
    padding: 0;
    list-style: none;
  }
  .change {
    display: grid;
    gap: 2px;
    width: 100%;
    padding: 8px;
    background: none;
    border: 0;
    color: var(--text);
    font: inherit;
    text-align: start;
    cursor: pointer;
  }
  .change:hover {
    background: var(--control-hover);
  }
  .change.current {
    background: var(--selected);
  }
  .c-head {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .c-kind {
    font-weight: 600;
  }
  .c-page {
    color: var(--muted);
    font-size: 12px;
  }
  .c-text {
    overflow-wrap: anywhere;
  }
  .c-text.was {
    color: var(--muted);
    text-decoration: line-through;
  }
  .dot {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    flex: none;
  }
  .dot.ins {
    background: var(--cmp-ins);
  }
  .dot.del {
    background: var(--cmp-del);
  }
  .dot.rep {
    background: var(--cmp-rep);
  }
</style>
