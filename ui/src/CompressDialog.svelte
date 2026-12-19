<script lang="ts">
  // Compress: how much to give up for a smaller file. Saves the document
  // written anew.
  import Dialog from "./Dialog.svelte";
  import type { CompressLevel } from "./api";
  import { formatSize, t } from "./i18n.svelte";

  interface Props {
    /** The file's size now, in bytes. */
    size: number;
    /** True when the document holds certificate signatures that rewriting will break (M18). */
    signed?: boolean;
    /** Saves compressed; resolves with an error message, or null. */
    onapply: (level: CompressLevel, allowBreakSignatures: boolean) => Promise<string | null>;
    onclose: () => void;
  }
  let { size, signed = false, onapply, onclose }: Props = $props();

  let level: CompressLevel = $state("balanced");
  let breakOk = $state(false);
  let busy = $state(false);
  let error = $state("");

  async function ok() {
    busy = true;
    error = "";
    const e = await onapply(level, breakOk);
    busy = false;
    if (e) error = e;
    else onclose();
  }
</script>

<Dialog
  title={t("compress.title")}
  ok={t("compress.ok")}
  canOk={!signed || breakOk}
  {busy}
  {error}
  onok={() => void ok()}
  oncancel={onclose}
>
  {#if signed}
    <p class="sig-warn" role="alert">{t("csig.breakWarn")}</p>
    <label><input type="checkbox" bind:checked={breakOk} />{t("csig.breakConfirm")}</label>
  {/if}
  {#if size > 0}<p class="note">{t("compress.size", { size: formatSize(size) })}</p>{/if}
  <fieldset>
    <label><input type="radio" bind:group={level} value="lossless" />{t("compress.lossless")}</label>
    <label><input type="radio" bind:group={level} value="balanced" />{t("compress.balanced")}</label>
    <label><input type="radio" bind:group={level} value="small" />{t("compress.small")}</label>
  </fieldset>
  <p class="note">{t("compress.note")}</p>
</Dialog>

<style>
  .sig-warn {
    margin: 0;
    padding: 8px 10px;
    border: 1px solid var(--error);
    border-radius: var(--r-control);
    color: var(--error);
    font-size: 12px;
  }
</style>
