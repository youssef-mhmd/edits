<script lang="ts">
  // What a panel shows when it has nothing in it: an icon, a short title,
  // a line on how to fill it, and optionally a button that does so.
  import type { Snippet } from "svelte";
  import Icon from "./Icon.svelte";

  let {
    icon,
    title,
    text = "",
    compact = false,
    children,
  }: { icon: string; title: string; text?: string; compact?: boolean; children?: Snippet } = $props();
</script>

<div class="empty" class:compact role="status">
  <span class="art"><Icon name={icon} size={compact ? 20 : 28} /></span>
  <p class="title" dir="auto">{title}</p>
  {#if text}<p class="text" dir="auto">{text}</p>{/if}
  {@render children?.()}
</div>

<style>
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 32px 16px;
    text-align: center;
    color: var(--muted);
  }
  .compact {
    padding: 16px 12px;
    gap: 4px;
  }
  .art {
    display: grid;
    place-content: center;
    width: 56px;
    height: 56px;
    margin-bottom: 4px;
    border-radius: 50%;
    background: var(--accent-soft);
    color: var(--accent);
  }
  .compact .art {
    width: 36px;
    height: 36px;
  }
  p {
    margin: 0;
    max-width: 32ch;
  }
  .title {
    color: var(--text);
    font-weight: 600;
  }
  .text {
    font-size: 12px;
    line-height: 1.5;
  }
</style>
