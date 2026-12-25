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
    /** Saves without what `c` names; rejects with what went wrong. */
    onapply: (c: Clean, allowBreakSignatures: boolean) => Promise<void>;
    onclose: () => void;
  }
  let { found, signed = false, onapply, onclose }: Props = $props();

  // svelte-ignore state_referenced_locally
  const start = found;
  let metadata = $state(true);
  let attachments = $state(start.attachments > 0);
  let scripts = $state(start.scripts > 0);
  let comments = $state(false);
</script>

<Dialog
  title={t("clean.title")}
  ok={t("clean.ok")}
  canOk={metadata || attachments || scripts || comments}
  {signed}
  onok={(breakOk) => onapply({ metadata, attachments, scripts, comments }, breakOk)}
  oncancel={onclose}
>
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
</style>
