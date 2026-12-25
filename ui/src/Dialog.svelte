<script lang="ts" module>
  /** What a dialog's `extra` buttons get. */
  export interface DialogExtra {
    busy: boolean;
    /** The signed-file warning was confirmed (or the file is not signed). */
    breakOk: boolean;
    /** Runs a second action as OK runs: busy meanwhile, its error shown, closed after. */
    run: (fn: () => unknown) => Promise<void>;
  }
</script>

<script lang="ts">
  // A modal form: title, fields, and OK / Cancel. Escape cancels.
  //
  // OK runs `onok`. When it gives back a promise, the form is busy until it
  // settles: a failure is shown and the form stays; `false` keeps the form
  // open with nothing said (a file picker cancelled); anything else closes
  // it. A plain value leaves closing to the caller.
  import { onMount, untrack, type Snippet } from "svelte";
  import { returnFocus, trapTab } from "./focus";
  import Icon from "./Icon.svelte";
  import { t } from "./i18n.svelte";
  import { registerModal } from "./modals";

  interface Props {
    title: string;
    /** Label of the main button. */
    ok: string;
    canOk?: boolean;
    /** Busy for the caller's own reasons (a run with its own progress). */
    busy?: boolean;
    /** The caller's message (a field that does not check out); a failed run's comes first. */
    error?: string;
    /**
     * The document holds certificate signatures that this will break (M18):
     * a warning and a box to confirm it, and OK waits for the box.
     */
    signed?: boolean;
    /** Gets whether the signed-file warning was confirmed. */
    onok: (breakOk: boolean) => unknown;
    oncancel: () => void;
    children: Snippet;
    /** More buttons, before Cancel. */
    extra?: Snippet<[DialogExtra]>;
    wide?: boolean;
    /** Wider still: a form with a preview beside it. */
    xwide?: boolean;
    /** The title's id, for tests and labels; one is made when not given. */
    titleId?: string;
  }
  let {
    title,
    ok,
    canOk = true,
    busy = false,
    error = "",
    signed = false,
    onok,
    oncancel,
    children,
    extra,
    wide = false,
    xwide = false,
    titleId,
  }: Props = $props();
  let form: HTMLFormElement | null = $state(null);
  const id = untrack(() => titleId) ?? `dlg-${Math.random().toString(36).slice(2)}`;
  let running = $state(false);
  let failed = $state("");
  let confirmed = $state(false);
  let alive = true;
  const breakOk = $derived(!signed || confirmed);
  const working = $derived(busy || running);

  /** Runs an action: busy meanwhile; its failure shown; closed after unless it says `false`. */
  async function run(fn: () => unknown): Promise<void> {
    const r = fn();
    if (!(r instanceof Promise)) return;
    running = true;
    failed = "";
    try {
      if ((await r) !== false && alive) oncancel();
    } catch (e) {
      failed = e instanceof Error ? e.message : String(e);
    } finally {
      running = false;
    }
  }

  onMount(() => {
    const back = returnFocus();
    const closed = registerModal();
    // The first control takes focus when it is a field to type in; when it
    // is a choice (a radio, a box, a button), the form does, so nothing is
    // chosen by focus and no ring shows on open.
    const first = form?.querySelector<HTMLElement>(":scope > .body :is(input, select, textarea, button)");
    const typed = first?.matches(
      'textarea, select, input:not([type="checkbox"], [type="radio"], [type="range"], [type="color"], [type="file"])',
    );
    (typed ? first : form)?.focus();
    return () => {
      alive = false;
      closed();
      back();
    };
  });
</script>

<div
  class="overlay"
  role="dialog"
  aria-modal="true"
  aria-labelledby={id}
  tabindex="-1"
  onkeydown={(e) => {
    e.stopPropagation();
    if (e.key === "Escape") oncancel();
    trapTab(e, form);
  }}
>
  <form
    class="dlg"
    tabindex="-1"
    class:wide
    class:xwide
    bind:this={form}
    onsubmit={(e) => {
      e.preventDefault();
      if (canOk && breakOk && !working) void run(() => onok(breakOk));
    }}
  >
    <div class="head">
      <h1 {id}>{title}</h1>
      <button
        type="button"
        class="x"
        onclick={oncancel}
        title={t("common.close")}
        aria-label={t("common.close")}
      >
        <Icon name="close" size={16} />
      </button>
    </div>
    {#if signed}
      <p class="sig-warn" role="alert">{t("csig.breakWarn")}</p>
      <label class="sig-ok"><input type="checkbox" bind:checked={confirmed} />{t("csig.breakConfirm")}</label>
    {/if}
    <fieldset class="body" disabled={working}>
      {@render children()}
    </fieldset>
    {#if failed || error}<p class="error" role="alert">{failed || error}</p>{/if}
    <div class="actions">
      <button type="submit" class="primary" disabled={!canOk || !breakOk || working}>{ok}</button>
      {@render extra?.({ busy: working, breakOk, run })}
      <button type="button" onclick={oncancel}>{t("common.cancel")}</button>
    </div>
  </form>
</div>

<style>
  /* The scrim covers the whole window, as the command palette's does. */
  .overlay {
    position: fixed;
    inset: 0;
    display: grid;
    place-content: center;
    background: var(--overlay);
    z-index: 20;
  }
  /* One skeleton for every dialog: title and close, fields, then the
     actions with one primary button. */
  .dlg {
    display: flex;
    flex-direction: column;
    gap: 16px;
    width: min(440px, 92vw);
    max-height: calc(100vh - 96px);
    overflow: hidden;
    padding: 24px;
    background: var(--raised);
    color: var(--text);
    border: 0;
    border-radius: var(--r-panel);
    box-shadow:
      0 0 0 1px var(--edge),
      0 24px 60px var(--popup-shadow);
  }
  .dlg:focus {
    outline: none;
  }
  .dlg.wide {
    width: min(620px, 94vw);
  }
  .dlg.xwide {
    width: min(820px, 94vw);
  }
  .head {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: -4px -8px -4px 0;
  }
  h1 {
    flex: 1;
    margin: 0;
    font-size: 16px;
    font-weight: 700;
  }
  .dlg .x {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--text-2);
  }
  .dlg .x:hover {
    background: var(--hover);
    color: var(--text);
  }
  /* Only the fields scroll: the title and the buttons always show. */
  .dlg > .body {
    flex: 1 1 auto;
    display: grid;
    gap: 8px;
    margin: 0 -8px;
    padding: 2px 8px;
    border: 0;
    min-width: 0;
    min-height: 0;
    overflow: auto;
  }
  .head,
  .actions,
  .sig-warn,
  .sig-ok,
  .error {
    flex: none;
  }
  .error {
    margin: 0;
    color: var(--error);
  }
  .sig-warn {
    margin: 0;
    padding: 8px 10px;
    border: 1px solid var(--error);
    border-radius: var(--r-control);
    color: var(--error);
    font-size: 12px;
  }
  .actions {
    display: flex;
    gap: 8px;
    justify-content: flex-end;
    padding-top: 4px;
  }
  .dlg :global(fieldset) {
    display: grid;
    gap: 8px;
    margin: 0;
    padding: 0;
    border: 0;
    min-width: 0;
  }
  .dlg :global(legend) {
    padding: 0;
    margin-bottom: 8px;
    color: var(--muted);
  }
  .dlg :global(label) {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .dlg :global(.note) {
    margin: 0;
    color: var(--muted);
  }
  .dlg :global(input[type="text"]),
  .dlg :global(input[type="number"]),
  .dlg :global(select) {
    background: var(--control);
    color: var(--text);
    border: 1px solid var(--field-border);
    border-radius: var(--r-control);
    padding: 4px 8px;
    font: inherit;
    min-width: 0;
  }
  .dlg :global(input[type="number"]) {
    width: 5em;
  }
  .dlg :global(input[aria-invalid="true"]) {
    border-color: var(--error);
  }
  .dlg :global(button) {
    min-height: 32px;
    background: var(--control);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    padding: 4px 14px;
    font: inherit;
    cursor: pointer;
  }
  .dlg :global(button:hover:not(:disabled)) {
    background: var(--control-hover);
  }
  .dlg :global(button:disabled) {
    opacity: 0.5;
    cursor: default;
  }
  .dlg :global(.primary) {
    background: var(--primary);
    border-color: var(--primary);
    color: var(--primary-text);
  }
  /* A primary button that cannot act yet looks like any idle control. */
  .dlg :global(.primary:disabled) {
    background: var(--control);
    border-color: var(--border);
    color: var(--muted);
    opacity: 1;
  }
  .dlg :global(.primary:hover:not(:disabled)) {
    background: var(--primary-hover);
  }
  .dlg :global(button:focus-visible),
  .dlg :global(input:focus-visible),
  .dlg :global(select:focus-visible) {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
</style>
