<script lang="ts">
  import { revealItemInDir } from "@tauri-apps/plugin-opener";
  import Icon from "./Icon.svelte";
  import { t } from "./i18n.svelte";
  import { toasts } from "./notices.svelte";

  // A notice goes by itself (unless `sticky`, for work still going on)
  // and waits while pointed at.
  let held = $state(false);
  $effect(() => {
    const n = toasts.notice;
    if (!n || n.sticky || held) return;
    const timer = setTimeout(() => toasts.clear(n), n.path ? 10_000 : 6_000);
    return () => clearTimeout(timer);
  });
  const fail = (e: unknown) => toasts.fail(String(e));
</script>

{#if toasts.notice}
  {@const notice = toasts.notice}
  <div
    class="toast notice"
    role="status"
    onmouseenter={() => (held = true)}
    onmouseleave={() => (held = false)}
    onfocusin={() => (held = true)}
    onfocusout={() => (held = false)}
  >
    <span dir="auto">{notice.text}</span>
    {#if notice.path}
      {@const where = notice.path}
      <button onclick={() => void revealItemInDir(where).catch(fail)}>
        {t("org.showFile")}
      </button>
    {/if}
    {#if notice.copy !== undefined}
      {@const text = notice.copy}
      <button onclick={() => void navigator.clipboard.writeText(text).catch(fail)}>
        {t("etext.copyText")}
      </button>
    {/if}
    <button onclick={() => toasts.show(null)} aria-label={t("app.dismiss")}>
      <Icon name="dismiss" size={16} />
    </button>
  </div>
{/if}
{#if toasts.error}
  <div class="toast" role="alert">
    <span>{toasts.error}</span>
    <button onclick={() => (toasts.error = "")} aria-label={t("app.dismiss")}>
      <Icon name="dismiss" size={16} />
    </button>
  </div>
{/if}

<style>
  .toast {
    position: absolute;
    left: 50%;
    bottom: 16px;
    transform: translateX(-50%);
    display: flex;
    gap: 12px;
    align-items: center;
    max-width: min(640px, 90%);
    padding: 8px 8px 8px 16px;
    background: var(--toast-bg);
    border: 1px solid var(--toast-border);
    border-radius: var(--r-panel);
    color: var(--toast-text);
    box-shadow: 0 8px 24px var(--popup-shadow);
    z-index: 11;
    animation: toast-in var(--dur) var(--ease);
  }
  @keyframes toast-in {
    from {
      opacity: 0;
      transform: translate(-50%, 8px);
    }
  }
  .toast button {
    display: inline-grid;
    place-content: center;
    min-width: 28px;
    min-height: 28px;
    padding: 4px 8px;
    border: 1px solid transparent;
    border-radius: var(--r-control);
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }
  .toast button:hover {
    background: color-mix(in srgb, currentColor 12%, transparent);
  }
  .toast button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .toast.notice {
    background: var(--bar);
    border-color: var(--border);
    color: var(--text);
  }
</style>
