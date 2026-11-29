<script lang="ts">
  // The small toolbar over selected text: highlight, copy, comment and edit
  // text. It follows the selection as the page scrolls and stays out of the
  // way while the selection is still being dragged.
  import { onDestroy, onMount } from "svelte";
  import Icon from "./Icon.svelte";
  import { t } from "./i18n.svelte";
  import type { Viewer } from "./viewer";

  let {
    viewer,
    editable,
    onhighlight,
    oncopy,
    oncomment,
    onedit,
  }: {
    viewer: Viewer;
    editable: boolean;
    onhighlight: () => void;
    oncopy: () => void;
    oncomment: () => void;
    onedit: () => void;
  } = $props();

  let bar: HTMLDivElement | undefined = $state();
  let pos: { x: number; y: number } | null = $state(null);
  let frame = 0;

  function place() {
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => {
      const box = viewer.selecting ? null : viewer.selectionBox();
      const view = viewer.scroller.getBoundingClientRect();
      if (!box || box.bottom < view.top || box.top > view.bottom) {
        pos = null;
        return;
      }
      const w = bar?.offsetWidth ?? 200;
      const h = bar?.offsetHeight ?? 40;
      const x = Math.min(Math.max(box.left + box.width / 2 - w / 2, view.left + 8), view.right - w - 8);
      // Above the selection, or below it when there is no room above.
      let y = box.top - h - 8;
      if (y < view.top + 4) y = Math.min(box.bottom + 8, view.bottom - h - 4);
      pos = { x, y };
    });
  }

  onMount(() => {
    place();
    viewer.scroller.addEventListener("scroll", place, { passive: true });
    window.addEventListener("resize", place);
    window.addEventListener("mouseup", place);
  });
  onDestroy(() => {
    cancelAnimationFrame(frame);
    viewer.scroller.removeEventListener("scroll", place);
    window.removeEventListener("resize", place);
    window.removeEventListener("mouseup", place);
  });

  // Keep clicks on the bar from starting a new selection.
  const hold = (e: MouseEvent) => e.preventDefault();
</script>

<div
  class="selbar"
  bind:this={bar}
  role="toolbar"
  aria-label={t("selbar.label")}
  tabindex="-1"
  style:visibility={pos ? "visible" : "hidden"}
  style:left={`${pos?.x ?? 0}px`}
  style:top={`${pos?.y ?? 0}px`}
  onmousedown={hold}
>
  {#if editable}
    <button onclick={onhighlight} title={t("mark.highlight")}>
      <Icon name="highlight" size={18} /><span>{t("selbar.highlight")}</span>
    </button>
    <button onclick={oncomment} title={t("selbar.commentTitle")}>
      <Icon name="commentAdd" size={18} /><span>{t("selbar.comment")}</span>
    </button>
  {/if}
  <button onclick={oncopy} title={t("selbar.copyTitle")}>
    <Icon name="copy" size={18} /><span>{t("selbar.copy")}</span>
  </button>
  {#if editable}
    <button onclick={onedit} title={t("selbar.editTitle")}>
      <Icon name="editText" size={18} /><span>{t("selbar.edit")}</span>
    </button>
  {/if}
</div>

<style>
  .selbar {
    position: fixed;
    z-index: 12;
    display: flex;
    gap: 2px;
    padding: 4px;
    background: var(--bar);
    color: var(--text);
    border: 1px solid var(--edge);
    border-radius: var(--r-panel);
    box-shadow: 0 8px 24px var(--popup-shadow);
    animation: selbar-in var(--dur-fast) var(--ease);
  }
  @keyframes selbar-in {
    from {
      opacity: 0;
      transform: translateY(4px);
    }
  }
  button {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    min-height: 32px;
    padding: 4px 8px;
    border: 0;
    border-radius: var(--r-control);
    background: transparent;
    color: inherit;
    font-size: 12px;
    white-space: nowrap;
  }
  button:hover {
    background: var(--control-hover);
  }
</style>
