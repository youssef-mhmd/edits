<script lang="ts">
  // Remove hidden data: what was found, and which kinds to take out. Saves
  // the document written anew.
  import Dialog from "./Dialog.svelte";
  import type { Clean, HiddenData } from "./api";
  import { t } from "./i18n.svelte";

  interface Props {
    found: HiddenData;
    /** True when the document holds certificate signatures that rewriting will break (M18). */
    signed?: boolean;
    /** Saves without what `c` names; resolves with an error message, or null. */
    onapply: (c: Clean, allowBreakSignatures: boolean) => Promise<string | null>;
    onclose: () => void;
  }
  let { found, signed = false, onapply, onclose }: Props = $props();

  // svelte-ignore state_referenced_locally
  const start = found;
  let metadata = $state(true);
  let attachments = $state(start.attachments > 0);
  let scripts = $state(start.scripts > 0);
  let comments = $state(false);
  let breakOk = $state(false);
  let busy = $state(false);
  let error = $state("");

  async function ok() {
    busy = true;
    error = "";
    const e = await onapply({ metadata, attachments, scripts, comments }, breakOk);
    busy = false;
    if (e) error = e;
    else onclose();
  }
</script>

<Dialog
  title={t("clean.title")}
  ok={t("clean.ok")}
  canOk={(metadata || attachments || scripts || comments) && (!signed || breakOk)}
  {busy}
  {error}
  onok={() => void ok()}
  oncancel={onclose}
>
  {#if signed}
    <p class="sig-warn" role="alert">{t("csig.breakWarn")}</p>
    <label><input type="checkbox" bind:checked={breakOk} />{t("csig.breakConfirm")}</label>
  {/if}
  <fieldset>
    <label>
      <input type="checkbox" bind:checked={metadata} />
      <span>
        {t("clean.metadata")}
        <span class="muted">({start.metadata ? t("clean.found") : t("clean.notFound")})</span>
      </span>
    </label>
    <label>
      <input type="checkbox" bind:checked={attachments} disabled={!start.attachments} />
      {t("clean.attachments", { n: start.attachments })}
    </label>
    <label>
      <input type="checkbox" bind:checked={scripts} disabled={!start.scripts} />
      {t("clean.scripts", { n: start.scripts })}
    </label>
    <label>
      <input type="checkbox" bind:checked={comments} disabled={!start.comments} />
      {t("clean.comments", { n: start.comments })}
    </label>
  </fieldset>
  <p class="note">{t("clean.note")}</p>
</Dialog>

<style>
  .muted {
    color: var(--muted);
  }
  .sig-warn {
    margin: 0;
    padding: 8px 10px;
    border: 1px solid var(--error);
    border-radius: var(--r-control);
    color: var(--error);
    font-size: 12px;
  }
</style>
