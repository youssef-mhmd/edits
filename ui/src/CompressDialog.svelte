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
    /** Saves compressed; rejects with what went wrong. */
    onapply: (level: CompressLevel, allowBreakSignatures: boolean) => Promise<void>;
    onclose: () => void;
  }
  let { size, signed = false, onapply, onclose }: Props = $props();

  let level: CompressLevel = $state("balanced");
</script>

<Dialog
  title={t("compress.title")}
  ok={t("compress.ok")}
  {signed}
  onok={(breakOk) => onapply(level, breakOk)}
  oncancel={onclose}
>
  {#if size > 0}<p class="note">{t("compress.size", { size: formatSize(size) })}</p>{/if}
  <fieldset>
    <label><input type="radio" bind:group={level} value="lossless" />{t("compress.lossless")}</label>
    <label><input type="radio" bind:group={level} value="balanced" />{t("compress.balanced")}</label>
    <label><input type="radio" bind:group={level} value="small" />{t("compress.small")}</label>
  </fieldset>
  <p class="note">{t("compress.note")}</p>
</Dialog>
