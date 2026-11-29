<script lang="ts">
  // Document properties: title, author, subject and keywords can be changed
  // (one undo step, saved with the document); the rest is shown.
  import Dialog from "./Dialog.svelte";
  import type { DocProperties, Properties } from "./api";
  import { formatPdfDate, formatSize, t } from "./i18n.svelte";

  interface Props {
    info: DocProperties;
    /** Applies the change; resolves with an error message, or null. */
    onapply: (p: Properties) => Promise<string | null>;
    onclose: () => void;
  }
  let { info, onapply, onclose }: Props = $props();

  // svelte-ignore state_referenced_locally
  const start = info;
  let title = $state(start.title);
  let author = $state(start.author);
  let subject = $state(start.subject);
  let keywords = $state(start.keywords);
  let busy = $state(false);
  let error = $state("");

  const facts = $derived(
    [
      [t("props.creator"), start.creator],
      [t("props.producer"), start.producer],
      [t("props.created"), formatPdfDate(start.created)],
      [t("props.modified"), formatPdfDate(start.modified)],
      [t("props.pages"), String(start.pages)],
      [t("props.size"), formatSize(start.size)],
      [t("props.protection"), start.encrypted ? t("props.encrypted") : t("props.none")],
    ].filter(([, v]) => v),
  );

  async function ok() {
    const p = { title, author, subject, keywords };
    if (
      p.title === start.title &&
      p.author === start.author &&
      p.subject === start.subject &&
      p.keywords === start.keywords
    ) {
      onclose();
      return;
    }
    busy = true;
    error = "";
    const e = await onapply(p);
    busy = false;
    if (e) error = e;
    else onclose();
  }
</script>

<Dialog
  title={t("props.title")}
  ok={t("props.ok")}
  {busy}
  {error}
  onok={() => void ok()}
  oncancel={onclose}
  wide
>
  <div class="fields">
    <label for="props-title">{t("props.docTitle")}</label>
    <input id="props-title" type="text" dir="auto" bind:value={title} />
    <label for="props-author">{t("props.author")}</label>
    <input id="props-author" type="text" dir="auto" bind:value={author} />
    <label for="props-subject">{t("props.subject")}</label>
    <input id="props-subject" type="text" dir="auto" bind:value={subject} />
    <label for="props-keywords">{t("props.keywords")}</label>
    <input id="props-keywords" type="text" dir="auto" bind:value={keywords} />
  </div>
  <dl class="facts">
    {#each facts as [k, v] (k)}
      <dt>{k}</dt>
      <dd dir="auto">{v}</dd>
    {/each}
  </dl>
  <p class="note">{t("props.note")}</p>
</Dialog>

<style>
  .fields {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 8px 12px;
    align-items: center;
  }
  .fields input {
    min-width: 0;
  }
  .facts {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 4px 12px;
    margin: 0;
    padding-top: 8px;
    border-top: 1px solid var(--border);
  }
  .facts dt {
    color: var(--muted);
  }
  .facts dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
</style>
