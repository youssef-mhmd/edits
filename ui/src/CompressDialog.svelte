<script lang="ts">
  // Compress: how much to give up for a smaller file. Saves the document
  // written anew.
  import Dialog from "./Dialog.svelte";
  import type { CompressLevel } from "./api";
  import { formatSize, t } from "./i18n.svelte";

  interface Props {
    /** The file's size now, in bytes. */
    size: number;
    /** Saves compressed; resolves with an error message, or null. */
    onapply: (level: CompressLevel) => Promise<string | null>;
    onclose: () => void;
  }
  let { size, onapply, onclose }: Props = $props();

  let level: CompressLevel = $state("balanced");
  let busy = $state(false);
  let error = $state("");

  async function ok() {
    busy = true;
    error = "";
    const e = await onapply(level);
    busy = false;
    if (e) error = e;
    else onclose();
  }
</script>

<Dialog
  title={t("compress.title")}
  ok={t("compress.ok")}
  {busy}
  {error}
  onok={() => void ok()}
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
