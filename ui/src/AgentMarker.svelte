<script lang="ts">
  // The title-bar marker shown while an AI agent is connected (M12): what it
  // did last, and a button to disconnect it.
  import { onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import Icon from "./Icon.svelte";
  import { t } from "./i18n.svelte";

  interface CallLog {
    tool: string;
    ok: boolean;
    ms: number;
    at: number;
  }

  let clients = $state(0);
  let open = $state(false);
  let log: CallLog[] = $state([]);
  let root: HTMLSpanElement | null = $state(null);

  const off = listen<number>("agent-clients", (e) => {
    clients = e.payload;
    if (!clients) open = false;
  });
  onDestroy(() => void off.then((f) => f()));

  async function toggle() {
    open = !open;
    if (open) log = (await invoke<CallLog[]>("agent_log").catch(() => [])).reverse();
  }

  async function disconnect() {
    open = false;
    await invoke("agent_disconnect").catch(() => {});
  }

  function away(e: PointerEvent) {
    if (open && root && !root.contains(e.target as Node)) open = false;
  }
  function key(e: KeyboardEvent) {
    if (open && e.key === "Escape") open = false;
  }
</script>

<svelte:window onpointerdown={away} onkeydown={key} />

{#if clients > 0}
  <span class="agent" bind:this={root}>
    <button
      class="agent-btn"
      onclick={() => void toggle()}
      aria-label={t("agent.connected")}
      aria-expanded={open}
      title={t("agent.connectedTitle")}
    >
      <span class="dot" aria-hidden="true"></span>
      <Icon name="link" size={16} />
      <span class="label">{t("agent.connected")}</span>
    </button>
    {#if open}
      <div class="pop" role="dialog" aria-label={t("agent.connected")}>
        <p class="head">{t("agent.recent")}</p>
        {#if log.length}
          <ul class="calls">
            {#each log as c, i (i)}
              <li class:bad={!c.ok}>
                <span class="tool" dir="ltr">{c.tool}</span>
                <span class="ms" dir="ltr">{c.ok ? "" : "✕ "}{Math.round(c.ms)} ms</span>
              </li>
            {/each}
          </ul>
        {:else}
          <p class="muted">{t("agent.none")}</p>
        {/if}
        <button class="disconnect" onclick={() => void disconnect()}>{t("agent.disconnect")}</button>
      </div>
    {/if}
  </span>
{/if}

<style>
  .agent {
    position: relative;
    align-self: center;
    margin-inline-end: 4px;
  }
  .agent-btn {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 8px;
    border: 0;
    border-radius: 6px;
    background: var(--accent-soft);
    color: inherit;
    font: inherit;
    font-size: 12px;
  }
  .agent-btn:hover {
    background: var(--title-hover);
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--hue-green);
  }
  .pop {
    position: absolute;
    inset-inline-end: 0;
    top: calc(100% + 4px);
    z-index: 50;
    width: 260px;
    padding: 8px;
    border: 1px solid var(--border);
    border-radius: var(--r-panel);
    background: var(--bg);
    color: var(--text);
    box-shadow: var(--popup-shadow);
  }
  .head {
    margin: 0 0 4px;
    font-weight: 600;
  }
  .muted {
    margin: 4px 0;
    color: var(--muted);
  }
  .calls {
    max-height: 240px;
    margin: 0 0 8px;
    padding: 0;
    overflow: auto;
    list-style: none;
  }
  .calls li {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    padding: 2px 4px;
    border-radius: var(--r-control);
  }
  .calls li:hover {
    background: var(--control-hover);
  }
  .bad .ms {
    color: var(--error);
  }
  .ms {
    color: var(--muted);
  }
  .disconnect {
    width: 100%;
  }
  .disconnect:hover {
    background: var(--control-hover);
  }
</style>
