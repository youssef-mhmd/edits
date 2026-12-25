<script lang="ts">
  // First-run tips: a small card in the corner that walks through the main
  // tools. It never blocks the window; closing it ends it for good (the
  // command palette brings it back).
  import { onMount } from "svelte";
  import Icon from "./Icon.svelte";
  import { t, type Key } from "./i18n.svelte";
  import { dialogOpen, watchModals } from "./modals";

  let { onclose }: { onclose: () => void } = $props();

  const TIPS: { icon: string; title: Key; body: Key }[] = [
    { icon: "command", title: "tips.paletteTitle", body: "tips.palette" },
    { icon: "highlight", title: "tips.selectTitle", body: "tips.select" },
    { icon: "comment", title: "tips.commentTitle", body: "tips.comment" },
    { icon: "editText", title: "tips.editTitle", body: "tips.edit" },
    { icon: "editText", title: "tips.groupTitle", body: "etext.tip.alt" },
    { icon: "pages", title: "tips.pagesTitle", body: "tips.pages" },
    { icon: "collapse", title: "tips.ribbonTitle", body: "tips.ribbon" },
  ];
  let at = $state(0);
  // Out of the way while a dialog or prompt is open.
  let covered = $state(dialogOpen());
  onMount(() => watchModals(() => (covered = dialogOpen())));
  const tip = $derived(TIPS[at]);
</script>

<aside class="tips" aria-labelledby="tips-title" aria-live="polite" hidden={covered}>
  <div class="head">
    <span class="art"><Icon name={tip.icon} size={20} /></span>
    <div class="words">
      <p class="count">{t("tips.count", { n: at + 1, total: TIPS.length })}</p>
      <h2 id="tips-title" dir="auto">{t(tip.title)}</h2>
    </div>
    <button class="close" onclick={onclose} title={t("tips.close")} aria-label={t("tips.close")}>
      <Icon name="dismiss" size={16} />
    </button>
  </div>
  <p class="body" dir="auto">{t(tip.body)}</p>
  <div class="foot">
    <span class="dots" aria-hidden="true">
      {#each TIPS as tp, i (tp.title)}<span class="dot" class:on={i === at}></span>{/each}
    </span>
    {#if at > 0}
      <button onclick={() => at--}>{t("tips.back")}</button>
    {/if}
    {#if at < TIPS.length - 1}
      <button class="primary" onclick={() => at++}>{t("tips.next")}</button>
    {:else}
      <button class="primary" onclick={onclose}>{t("tips.done")}</button>
    {/if}
  </div>
</aside>

<style>
  .tips[hidden] {
    display: none;
  }
  .tips {
    position: absolute;
    right: 16px;
    bottom: 16px;
    z-index: 10;
    width: min(320px, calc(100% - 32px));
    padding: 16px;
    background: var(--bar);
    color: var(--text);
    border: 1px solid var(--edge);
    border-radius: var(--r-panel);
    box-shadow: 0 12px 32px var(--popup-shadow);
    animation: tips-in var(--dur-slow) var(--ease);
  }
  :global([dir="rtl"]) .tips {
    right: auto;
    left: 16px;
  }
  @keyframes tips-in {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
  }
  .head {
    display: flex;
    align-items: flex-start;
    gap: 12px;
  }
  .art {
    display: grid;
    place-content: center;
    width: 36px;
    height: 36px;
    flex: none;
    border-radius: var(--r-panel);
    background: var(--accent-soft);
    color: var(--accent);
  }
  .words {
    flex: 1;
    min-width: 0;
  }
  .count {
    margin: 0;
    color: var(--muted);
    font-size: 11px;
  }
  h2 {
    margin: 0;
    font-size: 14px;
  }
  .close {
    display: grid;
    place-content: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--muted);
  }
  .close:hover {
    background: var(--control-hover);
    color: var(--text);
  }
  .body {
    margin: 8px 0 16px;
    font-size: 13px;
    line-height: 1.5;
  }
  .foot {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .dots {
    flex: 1;
    display: flex;
    gap: 4px;
  }
  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--edge);
  }
  .dot.on {
    background: var(--accent);
  }
</style>
