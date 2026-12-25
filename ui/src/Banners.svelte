<script lang="ts">
  import Icon from "./Icon.svelte";
  import { t } from "./i18n.svelte";
  import type { Prefs } from "./prefs.svelte";
  import type { Recognition } from "./recognition.svelte";
  import type { Tab } from "./tabs";

  /** Bars under the ribbon: an update to install, and recognising text on a scan. */
  /** `app` bars span the window; `doc` bars sit over the page column only. */
  let {
    part,
    prefs,
    rec,
    active,
  }: { part: "app" | "doc"; prefs: Prefs; rec: Recognition; active: Tab | null } = $props();
</script>

{#if part === "app" && prefs.update}
  <div class="update" role="status">
    {#if prefs.updatePct >= 0}
      <span>{t("up.downloading", { pct: prefs.updatePct })}</span>
    {:else}
      <span>{t("up.available", { version: prefs.update.version })}</span>
      <button class="primary" onclick={prefs.install}>{t("up.install")}</button>
      <button onclick={() => (prefs.update = null)}>{t("up.later")}</button>
    {/if}
  </div>
{/if}
{#if part === "doc" && rec.ocrOffer !== null && active && rec.ocrOffer === active.id && !active.ocr}
  <div class="update" role="status">
    <span>{t("ocr.offer")}</span>
    <button
      class="act"
      onclick={() => {
        rec.ocrOffer = null;
        rec.ocrOpen = true;
      }}
    >
      {t("ocr.offerButton")}
    </button>
    <button onclick={() => (rec.ocrOffer = null)} aria-label={t("app.dismiss")}>
      <Icon name="dismiss" size={16} />
    </button>
  </div>
{/if}

<style>
  .update {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 8px 8px 0;
    padding: 8px 8px 8px 16px;
    background: var(--note-bg);
    border: 1px solid var(--note-border);
    border-radius: var(--r-panel);
    flex: none;
  }
  .update button:not(.primary, .act) {
    border-color: transparent;
    background: transparent;
    border-radius: var(--r-panel);
  }
  .update + .update {
    margin-top: 8px;
  }
  button {
    background: var(--control);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    padding: 4px 8px;
    font: inherit;
  }
  button {
    cursor: pointer;
  }
  button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  button:hover:not(:disabled) {
    background: var(--control-hover);
  }
  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .primary {
    background: var(--primary);
    border-color: var(--primary);
    color: var(--primary-text);
    padding: 8px 16px;
  }
  .primary:hover {
    background: var(--primary-hover) !important;
  }
</style>
