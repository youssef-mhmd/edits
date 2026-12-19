<script lang="ts">
  // Export comments (XFDF) or form data (XFDF, FDF, XML, CSV, tab-delimited).
  import { save as pickSavePath } from "@tauri-apps/plugin-dialog";
  import { untrack } from "svelte";
  import Dialog from "./Dialog.svelte";
  import { commentsExport, formDataExport, type DataFormat } from "./api";
  import { t } from "./i18n.svelte";
  import type { Viewer } from "./viewer";

  interface Props {
    viewer: Viewer;
    stem: string;
    dir: string;
    normalize: (p: string) => string;
    ondone: (text: string, path: string | null) => void;
    onclose: () => void;
  }
  let { viewer, stem, dir, normalize, ondone, onclose }: Props = $props();

  const doc = untrack(() => viewer.info.doc);
  type Choice = "comments-xfdf" | "forms-xfdf" | "forms-fdf" | "forms-xml" | "forms-csv" | "forms-txt";
  let choice: Choice = $state("comments-xfdf");
  let busy = $state(false);
  let error = $state("");

  function meta(c: Choice): { ext: string; name: string; format: DataFormat; commentsOnly: boolean } {
    switch (c) {
      case "comments-xfdf":
        return { ext: "xfdf", name: t("xdata.commentsXfdf"), format: "xfdf", commentsOnly: true };
      case "forms-xfdf":
        return { ext: "xfdf", name: t("xdata.formsXfdf"), format: "xfdf", commentsOnly: false };
      case "forms-fdf":
        return { ext: "fdf", name: t("xdata.formsFdf"), format: "fdf", commentsOnly: false };
      case "forms-xml":
        return { ext: "xml", name: t("xdata.formsXml"), format: "xml", commentsOnly: false };
      case "forms-csv":
        return { ext: "csv", name: t("xdata.formsCsv"), format: "csv", commentsOnly: false };
      case "forms-txt":
        return { ext: "txt", name: t("xdata.formsTxt"), format: "txt", commentsOnly: false };
    }
  }

  async function run() {
    const m = meta(choice);
    const target = await pickSavePath({
      defaultPath: `${dir}${stem}.${m.ext}`,
      filters: [{ name: m.name, extensions: [m.ext] }],
    });
    if (!target) return;
    busy = true;
    error = "";
    try {
      const path = normalize(target);
      const saved = m.commentsOnly
        ? await commentsExport(doc, path)
        : await formDataExport(doc, path, m.format, false);
      const name = saved.slice(Math.max(saved.lastIndexOf("\\"), saved.lastIndexOf("/")) + 1);
      ondone(t("xdata.exported", { name }), saved);
      onclose();
    } catch (e) {
      error = String(e);
      busy = false;
    }
  }
</script>

<Dialog
  title={t("xdata.exportTitle")}
  ok={t("export.ok")}
  {busy}
  {error}
  onok={() => void run()}
  oncancel={onclose}
>
  <fieldset>
    <legend>{t("xdata.commentsGroup")}</legend>
    <label><input type="radio" bind:group={choice} value="comments-xfdf" />{t("xdata.commentsXfdf")}</label>
  </fieldset>
  <fieldset>
    <legend>{t("xdata.formsGroup")}</legend>
    <label><input type="radio" bind:group={choice} value="forms-xfdf" />{t("xdata.formsXfdf")}</label>
    <label><input type="radio" bind:group={choice} value="forms-fdf" />{t("xdata.formsFdf")}</label>
    <label><input type="radio" bind:group={choice} value="forms-xml" />{t("xdata.formsXml")}</label>
    <label><input type="radio" bind:group={choice} value="forms-csv" />{t("xdata.formsCsv")}</label>
    <label><input type="radio" bind:group={choice} value="forms-txt" />{t("xdata.formsTxt")}</label>
  </fieldset>
</Dialog>
