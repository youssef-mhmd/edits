<script lang="ts">
  // The command palette (Ctrl+K): every ribbon and title-bar command by name,
  // plus the settings. Commands are read from the buttons on screen, so the
  // palette always offers what the ribbon offers, and choosing one presses
  // that very button (after showing its ribbon tab).
  import { onMount, tick } from "svelte";
  import { registerModal } from "./modals";
  import Icon from "./Icon.svelte";
  import { t } from "./i18n.svelte";

  export interface Extra {
    id: string;
    label: string;
    group: string;
    icon: string;
    run: () => void;
  }

  let { extras, onclose }: { extras: Extra[]; onclose: () => void } = $props();

  interface Cmd {
    id: string;
    label: string;
    group: string;
    /** An icon's name (extras), or the markup of the button's own icon. */
    icon: string;
    svg: string;
    hint: string;
    /** The keys that run it, read from the end of its tooltip ("Save (Ctrl S)"). */
    keys: string[];
    run: () => void;
  }

  const KEYS = /\s*\(((?:Ctrl|Shift|Alt)[ +][^()]+|F\d{1,2}|Esc|Del|Delete|Tab)\)\s*$/;

  /** A tooltip without its keys, and the keys as caps ("Ctrl Shift +" gives three). */
  function splitKeys(title: string): [string, string[]] {
    const m = KEYS.exec(title);
    if (!m) return [title, []];
    return [title.slice(0, m.index), m[1].split(/ |\+(?=.)/).filter(Boolean)];
  }

  let query = $state("");
  let at = $state(0);
  let input: HTMLInputElement | undefined = $state();
  let list: HTMLUListElement | undefined = $state();
  let cmds: Cmd[] = $state([]);

  /** A button's name: its own text (samples hidden from readers left out), else its label or tooltip. */
  function nameOf(b: HTMLElement): string {
    let text = b.textContent ?? "";
    if (b.querySelector("[aria-hidden=true]:not(.icon)")) {
      const c = b.cloneNode(true) as HTMLElement;
      for (const n of c.querySelectorAll("[aria-hidden=true]")) n.remove();
      text = c.textContent ?? "";
    }
    const own = text.replace(/\s+/g, " ").trim();
    return own || b.getAttribute("aria-label") || b.getAttribute("title") || "";
  }

  function iconOf(b: HTMLElement): string {
    return b.querySelector(".icon svg")?.outerHTML ?? "";
  }

  function collect(): Cmd[] {
    const out: Cmd[] = [];
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- a local, not state
    const seen = new Set<string>();
    const ribbon = document.querySelector<HTMLElement>(".ribbon");
    const tabName = (tab: string) =>
      ribbon?.querySelector<HTMLElement>(`.rtab[data-tab="${tab}"]`)?.textContent?.trim() ?? "";
    const add = (b: HTMLButtonElement, group: string, before?: () => Promise<void>) => {
      if (b.disabled || b.closest("[aria-hidden=true]")) return;
      const label = nameOf(b);
      if (!label || label.length > 60) return;
      // A command shown twice (ribbon and title bar) is offered once.
      if (seen.has(label)) return;
      seen.add(label);
      const [hint, keys] = splitKeys(b.getAttribute("title") ?? "");
      out.push({
        id: `b${out.length}`,
        label,
        group,
        // A button may name its icon (a colour button's sample is no icon).
        icon: b.dataset.icon ?? "",
        svg: b.dataset.icon ? "" : iconOf(b),
        hint: hint && hint !== label ? hint : "",
        keys,
        run: () =>
          void (async () => {
            if (before) await before();
            b.click();
          })(),
      });
    };
    for (const panel of ribbon?.querySelectorAll<HTMLElement>(".panel[data-tab]") ?? []) {
      const tab = panel.dataset.tab ?? "";
      const show = async () => {
        ribbon?.querySelector<HTMLButtonElement>(`.rtab[data-tab="${tab}"]`)?.click();
        await tick();
        await new Promise((r) => requestAnimationFrame(r));
      };
      for (const b of panel.querySelectorAll<HTMLButtonElement>("button")) {
        // Colour swatches and other unnamed small controls are not commands.
        if (b.classList.contains("swatch")) continue;
        add(b, tabName(tab), show);
      }
    }
    // Organising pages: the page grid's own ribbon, while it is shown.
    const org = document.querySelector<HTMLElement>(".oribbon .panel");
    if (org?.offsetParent) {
      const name = document.querySelector(".rtab.contextual")?.textContent?.trim() ?? "";
      for (const b of org.querySelectorAll<HTMLButtonElement>("button")) add(b, name);
    }
    for (const b of document.querySelectorAll<HTMLButtonElement>(
      "header button[title], header button[aria-label]",
    )) {
      if (b.closest(".tabs, .tablist, [role=tablist]")) continue;
      add(b, t("pal.window"));
    }
    return out;
  }

  /** Every word of the query must start a word of the name or group, or appear in it. */
  function score(c: Cmd, words: string[]): number {
    const name = c.label.toLowerCase();
    const all = `${name} ${c.group.toLowerCase()} ${c.hint.toLowerCase()}`;
    let s = 0;
    for (const w of words) {
      if (name.startsWith(w)) s += 3;
      else if (name.includes(` ${w}`)) s += 2;
      else if (all.includes(w)) s += 1;
      else return -1;
    }
    return s;
  }

  const shown = $derived.by(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    if (!words.length) return cmds;
    return cmds
      .map((c) => ({ c, s: score(c, words) }))
      .filter((x) => x.s >= 0)
      .sort((a, b) => b.s - a.s)
      .map((x) => x.c);
  });

  $effect(() => {
    void shown;
    at = 0;
  });

  function choose(c: Cmd | undefined) {
    if (!c) return;
    onclose();
    c.run();
  }

  function key(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      onclose();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const n = shown.length;
      if (!n) return;
      at = (at + (e.key === "ArrowDown" ? 1 : n - 1)) % n;
      void tick().then(() => list?.querySelector(".on")?.scrollIntoView({ block: "nearest" }));
    } else if (e.key === "Enter") {
      e.preventDefault();
      choose(shown[at]);
    }
  }

  onMount(() => {
    cmds = [...collect(), ...extras.map((x) => ({ ...x, svg: "", hint: "", keys: [] }))];
    input?.focus();
    return registerModal("palette");
  });
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="scrim" onclick={onclose}></div>
<div class="palette" role="dialog" aria-modal="true" aria-label={t("pal.title")}>
  <div class="field">
    <Icon name="find" size={18} />
    <input
      bind:this={input}
      bind:value={query}
      dir="auto"
      placeholder={t("pal.placeholder")}
      aria-label={t("pal.placeholder")}
      role="combobox"
      aria-expanded="true"
      aria-controls="palette-list"
      aria-activedescendant={shown[at] ? `pal-${shown[at].id}` : undefined}
      onkeydown={key}
    />
    <kbd>Esc</kbd>
  </div>
  {#if shown.length}
    <ul id="palette-list" role="listbox" bind:this={list} aria-label={t("pal.title")}>
      {#each shown as c, i (c.id)}
        <li
          id={`pal-${c.id}`}
          role="option"
          class:on={i === at}
          aria-selected={i === at}
          onmousemove={() => (at = i)}
          onclick={() => choose(c)}
          onkeydown={() => {}}
        >
          <span class="ic">
            {#if c.svg}
              <!-- eslint-disable-next-line svelte/no-at-html-tags -- copied from an Icon on screen -->
              {@html c.svg}
            {:else if c.icon}
              <Icon name={c.icon} size={18} />
            {/if}
          </span>
          <span class="name" dir="auto">{c.label}</span>
          {#if c.keys.length}
            <span class="keys" dir="ltr">
              {#each c.keys as k, n (n)}<kbd>{k}</kbd>{/each}
            </span>
          {/if}
          <span class="group" dir="auto">{c.group}</span>
        </li>
      {/each}
    </ul>
  {:else}
    <p class="none">{t("pal.none")}</p>
  {/if}
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 40;
    background: var(--overlay);
  }
  .palette {
    position: fixed;
    top: 72px;
    left: 50%;
    z-index: 41;
    display: flex;
    flex-direction: column;
    width: min(560px, calc(100vw - 32px));
    max-height: min(480px, calc(100vh - 120px));
    transform: translateX(-50%);
    background: var(--raised);
    color: var(--text);
    border: 1px solid var(--edge);
    border-radius: var(--r-panel);
    box-shadow: 0 16px 48px var(--popup-shadow);
    overflow: hidden;
    animation: pal-in var(--dur) var(--ease);
  }
  @keyframes pal-in {
    from {
      opacity: 0;
      transform: translate(-50%, -8px);
    }
  }
  .field {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 12px;
    border-bottom: 1px solid var(--edge);
    color: var(--muted);
  }
  input {
    flex: 1;
    min-width: 0;
    padding: 8px 0;
    border: 0;
    background: transparent;
    color: var(--text);
    font-size: 15px;
  }
  input:focus-visible {
    outline: none;
  }
  kbd {
    padding: 0 4px;
    border: 1px solid var(--edge);
    border-radius: var(--r-control);
    font: inherit;
    font-size: 11px;
  }
  ul {
    margin: 0;
    padding: 4px 4px 8px;
    list-style: none;
    overflow-y: auto;
  }
  li {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 12px;
    border-radius: var(--r-control);
    cursor: pointer;
  }
  li.on {
    background: var(--selected);
  }
  .ic {
    display: inline-grid;
    place-content: center;
    width: 20px;
    height: 20px;
    flex: none;
  }
  .ic :global(svg) {
    width: 18px;
    height: 18px;
  }
  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .keys {
    display: flex;
    gap: 4px;
    flex: none;
  }
  .keys kbd {
    min-width: 20px;
    padding: 1px 4px;
    color: var(--text-2);
    background: var(--kbd);
    text-align: center;
  }
  .group {
    flex: none;
    min-width: 72px;
    color: var(--muted);
    font-size: 12px;
    text-align: end;
  }
  .none {
    margin: 0;
    padding: 24px 16px;
    color: var(--muted);
    text-align: center;
  }
</style>
