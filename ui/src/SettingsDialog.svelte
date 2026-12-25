<script lang="ts">
  // Settings: theme, language, updates; and the version.
  import { onMount, untrack } from "svelte";
  import { getVersion } from "@tauri-apps/api/app";
  import { invoke } from "@tauri-apps/api/core";
  import { returnFocus, trapTab } from "./focus";
  import { registerModal } from "./modals";
  import { languages, t, type LangSetting } from "./i18n.svelte";
  import type { Key } from "./i18n.svelte";
  import type { Theme } from "./look";
  import Icon from "./Icon.svelte";
  import { LOGO_SVG } from "./logo";

  const THEMES: [Theme, string, Key][] = [
    ["system", "monitor", "set.system"],
    ["light", "sun", "set.light"],
    ["dark", "moon", "set.dark"],
  ];

  interface Props {
    theme: Theme;
    language: LangSetting;
    checkUpdates: boolean;
    /** AI agents may control the app. */
    agents: boolean;
    onagents: (on: boolean) => void;
    /** Form scripts run (M24). */
    scripts: boolean;
    onscripts: (on: boolean) => void;
    author: string;
    /** Used when `author` is empty. */
    defaultAuthor: string;
    onauthor: (a: string) => void;
    onchange: (s: { theme: Theme; language: LangSetting; checkUpdates: boolean }) => void;
    /** Looks for an update now; resolves to the new version, or null if up to date. */
    oncheck: () => Promise<string | null>;
    onclose: () => void;
  }
  let {
    theme,
    language,
    checkUpdates,
    agents,
    onagents,
    scripts,
    onscripts,
    author,
    defaultAuthor,
    onauthor,
    onchange,
    oncheck,
    onclose,
  }: Props = $props();

  // Edited here; the app is told of every change.
  let th: Theme = $state(untrack(() => theme));
  let lg: LangSetting = $state(untrack(() => language));
  let up = $state(untrack(() => checkUpdates));
  let ag = $state(untrack(() => agents));
  let sc = $state(untrack(() => scripts));
  let version = $state("");
  let checking = $state(false);
  let checkResult = $state("");
  let licenses: string | null = $state(null);

  async function showLicenses() {
    licenses =
      licenses === null ? await invoke<string>("third_party_licenses").catch((e) => String(e)) : null;
  }

  function changed() {
    onchange({ theme: th, language: lg, checkUpdates: up });
  }

  async function checkNow() {
    checking = true;
    checkResult = "";
    const found = await oncheck();
    checking = false;
    // When there is one, the update banner shows it.
    checkResult = found ? "" : t("set.upToDate", { version });
  }

  let box: HTMLDivElement | null = $state(null);

  onMount(() => {
    const back = returnFocus();
    const closed = registerModal();
    // The dialog itself takes focus: no ring on open, so only the chosen
    // options show cobalt. Tab goes on to the first control.
    box?.focus();
    void getVersion()
      .then((v) => (version = v))
      .catch(() => {});
    return () => {
      closed();
      back();
    };
  });
</script>

<div
  class="overlay"
  role="presentation"
  onkeydown={(e) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      onclose();
    }
    trapTab(e, box);
  }}
>
  <div
    class="dialog"
    role="dialog"
    aria-modal="true"
    aria-labelledby="settings-title"
    tabindex="-1"
    bind:this={box}
  >
    <header class="head">
      <h1 id="settings-title">{t("set.title")}</h1>
      <button
        type="button"
        class="close"
        onclick={onclose}
        aria-label={t("common.close")}
        title={t("common.close")}
      >
        <Icon name="close" size={16} />
      </button>
    </header>

    <div class="body">
      <section class="card">
        <fieldset>
          <legend><Icon name="sun" size={18} />{t("set.theme")}</legend>
          <div class="tiles">
            {#each THEMES as [id, icon, key] (id)}
              <label class="tile" class:on={th === id}>
                <input type="radio" bind:group={th} value={id} onchange={changed} />
                <span class="ring" aria-hidden="true"></span>
                {#if th === id}<span class="tick" aria-hidden="true">
                    <Icon name="tick" size={14} />
                  </span>{/if}
                <span class="tile-art"><Icon name={icon} size={26} /></span>
                {t(key)}
              </label>
            {/each}
          </div>
        </fieldset>
      </section>

      <section class="card">
        <fieldset>
          <legend><Icon name="globe" size={18} />{t("set.language")}</legend>
          <div class="seg">
            <label class:on={lg === "system"}>
              <input type="radio" bind:group={lg} value="system" onchange={changed} />
              <span class="ring" aria-hidden="true"></span>
              {t("set.system")}
            </label>
            {#each languages as l (l.id)}
              <label lang={l.id} class:on={lg === l.id}>
                <input type="radio" bind:group={lg} value={l.id} onchange={changed} />
                <span class="ring" aria-hidden="true"></span>
                {l.name}
              </label>
            {/each}
          </div>
        </fieldset>
      </section>

      <section class="card">
        <label class="row field">
          <span class="row-label"><Icon name="person" size={18} />{t("set.author")}</span>
          <input
            type="text"
            dir="auto"
            value={author}
            placeholder={defaultAuthor}
            onchange={(e) => onauthor(e.currentTarget.value.trim())}
          />
        </label>
      </section>

      <section class="card">
        <div class="row">
          <span class="row-label"><Icon name="refresh" size={18} />{t("set.updatesTitle")}</span>
          <button type="button" onclick={checkNow} disabled={checking}>
            {checking ? t("set.checking") : t("set.checkNow")}
          </button>
        </div>
        <label class="row switch-row">
          <span class="muted">{t("set.updates")}</span>
          <input class="switch" type="checkbox" role="switch" bind:checked={up} onchange={changed} />
        </label>
        {#if checkResult}<p class="result" aria-live="polite">{checkResult}</p>{/if}
      </section>

      <section class="card">
        <div class="row">
          <span class="row-label"><Icon name="textbox" size={18} />{t("set.scriptsTitle")}</span>
        </div>
        <label class="row switch-row">
          <span class="muted">{t("set.scripts")}</span>
          <input
            class="switch scripts-switch"
            type="checkbox"
            role="switch"
            bind:checked={sc}
            onchange={() => onscripts(sc)}
          />
        </label>
      </section>

      <section class="card">
        <div class="row">
          <span class="row-label"><Icon name="link" size={18} />{t("set.agentsTitle")}</span>
        </div>
        <label class="row switch-row">
          <span class="muted">{t("set.agents")}</span>
          <input
            class="switch agents-switch"
            type="checkbox"
            role="switch"
            bind:checked={ag}
            onchange={() => onagents(ag)}
          />
        </label>
      </section>

      <section class="card about">
        <!-- eslint-disable-next-line svelte/no-at-html-tags -- generated by scripts/gen-brand.py -->
        <span class="about-mark" aria-hidden="true">{@html LOGO_SVG}</span>
        <div>
          <strong>{t("set.aboutTitle")}</strong>
          {#if version}<span class="muted"> · {t("set.version", { version })}</span>{/if}
          <p class="muted">
            {t("set.about")}
            <button type="button" class="link" onclick={showLicenses}>{t("set.licenses")}</button>
          </p>
        </div>
      </section>
      {#if licenses !== null}
        <pre class="licenses" dir="ltr">{licenses}</pre>
      {/if}
    </div>

    <div class="actions">
      <button type="button" onclick={onclose}>{t("common.close")}</button>
    </div>
  </div>
</div>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    display: grid;
    place-content: center;
    background: var(--overlay);
    z-index: 20;
  }
  .dialog {
    display: grid;
    grid-template-rows: auto minmax(0, 1fr) auto;
    width: min(520px, 92vw);
    max-height: min(720px, calc(100vh - 96px));
    background: var(--raised);
    color: var(--text);
    border: 0;
    border-radius: var(--r-panel);
    box-shadow:
      0 0 0 1px var(--edge),
      0 24px 60px var(--popup-shadow);
    overflow: hidden;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 14px 14px 10px 20px;
    color: var(--text);
  }
  h1 {
    flex: 1;
    margin: 0;
    font-size: 16px;
    font-weight: 700;
  }
  .close {
    display: grid;
    place-content: center;
    width: 32px;
    height: 32px;
    padding: 0;
    border: 0;
    background: transparent;
    color: inherit;
  }
  .close:hover:not(:disabled) {
    background: var(--hover);
  }
  .body {
    display: grid;
    gap: 8px;
    padding: 4px 20px 14px;
    overflow: auto;
  }
  /* Plain sections with a line between them (no cards in the card). */
  .card {
    display: grid;
    gap: 8px;
    padding: 14px 0;
  }
  .card + .card {
    border-top: 1px solid var(--line-soft);
  }
  .dialog:focus {
    outline: none;
  }
  fieldset {
    display: grid;
    gap: 8px;
    margin: 0;
    padding: 0;
    border: 0;
    min-width: 0;
  }
  legend,
  .row-label {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0;
    font-weight: 700;
  }
  legend {
    margin-bottom: 10px;
  }
  /* The radios and the switch stay real inputs; their look is drawn here. */
  .tile input,
  .seg input {
    position: absolute;
    opacity: 0;
    width: 1px;
    height: 1px;
    margin: 0;
  }
  .tiles {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 8px;
  }
  .tile {
    position: relative;
    display: grid;
    justify-items: center;
    gap: 8px;
    padding: 12px 8px 10px;
    border: 1px solid var(--edge);
    border-radius: var(--r-panel);
    cursor: pointer;
    transition:
      border-color var(--dur-fast) var(--ease),
      background-color var(--dur-fast) var(--ease);
  }
  .tile:hover {
    background: var(--hover);
  }
  /* Chosen: a 1.5 px cobalt edge, a wash and a tick. Focused: a ring set
     off from the edge (keyboard only), so the two never look alike. */
  .tile.on {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent-text);
    font-weight: 700;
    box-shadow: 0 0 0 0.5px var(--accent);
  }
  .tick {
    position: absolute;
    top: 6px;
    inset-inline-end: 6px;
    display: grid;
    place-content: center;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: var(--accent);
    color: var(--primary-text);
  }
  .ring {
    position: absolute;
    inset: -4px;
    border-radius: calc(var(--r-panel) + 3px);
    pointer-events: none;
  }
  .seg .ring {
    border-radius: calc(var(--r-control) + 3px);
  }
  input:focus-visible ~ .ring {
    outline: 2px solid var(--accent);
  }
  .tile-art {
    display: grid;
    place-content: center;
    width: 100%;
    height: 28px;
    color: inherit;
  }
  .seg {
    display: flex;
    gap: 4px;
    padding: 3px;
    border-radius: var(--r-panel);
    background: var(--hover);
  }
  .seg label {
    position: relative;
    flex: 1;
    padding: 6px 8px;
    border-radius: var(--r-control);
    color: var(--text-2);
    text-align: center;
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease);
  }
  .seg label:hover {
    color: var(--text);
  }
  .seg label.on {
    background: var(--raised);
    color: var(--accent-text);
    font-weight: 700;
    box-shadow: 0 0 0 1px var(--edge);
  }
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .field {
    flex-wrap: wrap;
  }
  .field input {
    flex: 1;
    min-width: 160px;
    height: 32px;
    padding: 0 8px;
    background: var(--control);
    color: var(--text);
    border: 1px solid var(--field-border);
    border-radius: var(--r-control);
    font: inherit;
  }
  .muted {
    color: var(--muted);
  }
  .result {
    margin: 0;
    color: var(--muted);
  }
  /* A switch drawn over the checkbox. */
  .switch {
    appearance: none;
    flex: none;
    position: relative;
    width: 40px;
    height: 22px;
    margin: 0;
    border-radius: 11px;
    background: var(--border);
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease);
  }
  .switch::after {
    content: "";
    position: absolute;
    top: 3px;
    inset-inline-start: 3px;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: var(--paper);
    box-shadow: 0 1px 2px var(--ribbon-shadow);
    transition: inset-inline-start var(--dur-fast) var(--ease);
  }
  .switch:checked {
    background: var(--accent);
  }
  .switch:checked::after {
    inset-inline-start: 21px;
  }
  .switch-row {
    cursor: pointer;
  }
  .about {
    grid-template-columns: auto 1fr;
    align-items: start;
    gap: 16px;
  }
  .about p {
    margin: 4px 0 0;
    line-height: 1.5;
  }
  .about-mark {
    display: grid;
    place-content: center;
    width: 44px;
    height: 44px;
    border-radius: var(--r-panel);
    background: var(--bg);
  }
  .about-mark :global(svg) {
    width: 30px;
    height: 30px;
  }
  .link {
    min-height: 0;
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent);
    text-decoration: underline;
  }
  .link:hover:not(:disabled) {
    background: none;
  }
  .licenses {
    max-height: 200px;
    overflow: auto;
    margin: 0;
    padding: 8px;
    background: var(--bg);
    border-radius: var(--r-panel);
    font-size: 11px;
    white-space: pre-wrap;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    padding: 12px 20px 16px;
    border-top: 1px solid var(--line-soft);
  }
  button {
    min-height: 32px;
    background: var(--control);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    padding: 4px 16px;
    font: inherit;
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease);
  }
  button:hover:not(:disabled) {
    background: var(--hover);
  }
  button:disabled {
    opacity: 0.5;
    cursor: default;
  }
  button:focus-visible,
  .field input:focus-visible,
  .switch:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
</style>
