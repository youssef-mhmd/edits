<script lang="ts">
  // A colour as one button: a sample of what it colours with the chosen
  // colour under it; the colours open below it. The colours stay in the
  // page while closed (hidden), so UI tests can pick one directly.
  import Icon from "./Icon.svelte";

  interface Props {
    /** What the colour paints: text, an outline, a fill or text mark-up. */
    kind: "text" | "stroke" | "fill" | "mark";
    colors: number[][];
    value: number[] | null;
    label: string;
    /** The "none" choice, when there is one. */
    noneLabel?: string;
    /** Whether the value is known (a mixed selection shows no colour). */
    known?: boolean;
    onpick: (c: number[] | null) => void;
    /** A name per colour ("Yellow"), for tooltips and screen readers. */
    names?: string[];
    /** Keeps focus where it is (the paragraph editor's bar). */
    keep?: (e: MouseEvent) => void;
  }
  let { kind, colors, value, label, noneLabel, known = true, names, onpick, keep }: Props = $props();

  let open = $state(false);
  let root: HTMLElement | undefined = $state();
  const css = (c: number[]) => `rgb(${c.map((v) => Math.round(v * 255)).join(" ")})`;
  // The chosen swatch: the colour itself, or failing that the nearest one
  // (a colour from another app is still shown near its swatch).
  const chosen = $derived.by(() => {
    if (!known || !value) return -1;
    let best = -1;
    let bestD = 0.12;
    colors.forEach((c, i) => {
      const d = c.reduce((sum, v, k) => sum + (v - value[k]) ** 2, 0);
      if (d < bestD) [best, bestD] = [i, d];
    });
    return best;
  });

  function pick(c: number[] | null) {
    open = false;
    onpick(c);
  }

  $effect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => {
      if (root && !root.contains(e.target as Node)) open = false;
    };
    const esc = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      open = false;
    };
    window.addEventListener("pointerdown", away, true);
    window.addEventListener("keydown", esc, true);
    return () => {
      window.removeEventListener("pointerdown", away, true);
      window.removeEventListener("keydown", esc, true);
    };
  });
</script>

<span class="cpick" bind:this={root}>
  <button
    type="button"
    class="cp-main"
    data-icon={kind === "mark" ? "marker" : kind === "text" ? "itext" : "rect"}
    title={label}
    aria-label={label}
    aria-haspopup="true"
    aria-expanded={open}
    onmousedown={keep}
    onclick={() => (open = !open)}
  >
    {#if kind === "text"}
      <span class="cp-a">A</span>
    {:else if kind === "mark"}
      <Icon name="marker" size={16} />
    {:else}
      <span class="cp-box" class:stroke={kind === "stroke"}></span>
    {/if}
    <span class="cp-bar" class:none={!known || !value} style:background={known && value ? css(value) : null}
    ></span>
    <Icon name="chevron" size={12} />
  </button>
  <span class="cp-pop" role="group" aria-label={label} hidden={!open}>
    {#if noneLabel}
      <button
        type="button"
        class="swatch none"
        class:active={known && !value}
        title={noneLabel}
        aria-label={noneLabel}
        onmousedown={keep}
        onclick={() => pick(null)}
      ></button>
    {/if}
    {#each colors as c, i (c.join())}
      <button
        type="button"
        class="swatch"
        class:active={i === chosen}
        style:background={css(c)}
        title={names ? `${label}: ${names[i]}` : label}
        aria-label={names?.[i] ?? css(c)}
        onmousedown={keep}
        onclick={() => pick(c)}
      ></button>
    {/each}
  </span>
</span>

<style>
  .cpick {
    position: relative;
    display: inline-flex;
  }
  .cp-main {
    display: inline-grid;
    grid-template-columns: auto auto;
    grid-template-rows: 18px 4px;
    column-gap: 2px;
    align-items: center;
    justify-items: center;
    min-width: 0;
    height: 32px;
    padding: 3px 4px 3px 8px;
    border: 1px solid transparent;
    border-radius: var(--r-control);
    background: transparent;
    color: var(--text);
  }
  .cp-main:hover {
    background: var(--hover);
  }
  .cp-main[aria-expanded="true"] {
    background: var(--accent-soft);
  }
  .cp-main :global(.icon) {
    grid-row: 1 / span 2;
    grid-column: 2;
    color: var(--muted);
  }
  .cp-a {
    font-size: 15px;
    font-weight: 700;
    line-height: 18px;
  }
  .cp-box {
    width: 14px;
    height: 14px;
    border: 1.5px solid var(--text-2);
    border-radius: 2px;
    background: var(--hover);
  }
  .cp-box.stroke {
    background: transparent;
    border-width: 2.5px;
  }
  .cp-bar {
    width: 18px;
    height: 4px;
    border-radius: 1px;
    box-shadow: 0 0 0 1px var(--field-border);
  }
  /* No colour, or a mixed choice: a diagonal line. */
  .cp-bar.none,
  .swatch.none {
    background: linear-gradient(
      to top right,
      transparent calc(50% - 1px),
      var(--muted) calc(50% - 1px),
      var(--muted) calc(50% + 1px),
      transparent calc(50% + 1px)
    );
  }
  .cp-pop {
    position: absolute;
    top: calc(100% + 4px);
    inset-inline-start: 0;
    z-index: 30;
    display: grid;
    grid-template-columns: repeat(6, 22px);
    gap: 6px;
    padding: 10px;
    background: var(--raised);
    border: 1px solid var(--border);
    border-radius: var(--r-panel);
    box-shadow: 0 4px 12px var(--popup-shadow);
  }
  .cp-pop[hidden] {
    display: none;
  }
  .swatch {
    width: 22px;
    height: 22px;
    min-width: 0;
    min-height: 0;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 50%;
    cursor: pointer;
  }
  .swatch.none {
    background-color: var(--control);
  }
  .swatch:hover {
    box-shadow: 0 0 0 2px var(--line-soft);
  }
  .swatch.active {
    box-shadow:
      0 0 0 2px var(--raised),
      0 0 0 4px var(--accent);
  }
</style>
