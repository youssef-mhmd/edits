<script lang="ts">
  // Export: pages as PNG or JPEG pictures (one file per page, in a folder),
  // or the text as a .txt file. Runs here, with progress and Stop.
  import { listen } from "@tauri-apps/api/event";
  import { open as pickFile, save as pickSavePath } from "@tauri-apps/plugin-dialog";
  import { untrack } from "svelte";
  import Dialog from "./Dialog.svelte";
  import { exportCancel, exportDoc, type ExportOptions, type ExportProgress } from "./api";
  import { t } from "./i18n.svelte";
  import { parseRange } from "./print";
  import type { Viewer } from "./viewer";

  interface Props {
    viewer: Viewer;
    /** The document's name without .pdf, and its folder (with a trailing separator). */
    stem: string;
    dir: string;
    normalize: (p: string) => string;
    /** A finished export: what to tell, and the file to show. */
    ondone: (text: string, path: string | null) => void;
    onclose: () => void;
  }
  let { viewer, stem, dir, normalize, ondone, onclose }: Props = $props();

  const count = untrack(() => viewer.pageCount);
  const current = untrack(() => viewer.currentPage());
  const doc = untrack(() => viewer.info.doc);
  let format: ExportOptions["format"] = $state("png");
  let which: "all" | "current" | "range" = $state("all");
  let range = $state("");
  let dpi = $state(150);
  let done = $state(-1); // pages exported; -1 before starting
  let total = $state(0);
  let error = $state("");

  const pages = $derived(
    which === "all"
      ? Array.from({ length: count }, (_, i) => i)
      : which === "current"
        ? [current]
        : parseRange(range, count),
  );

  async function run() {
    if (!pages?.length) return;
    let target: string | null;
    if (format === "txt") {
      target = await pickSavePath({
        defaultPath: `${dir}${stem}.txt`,
        filters: [{ name: t("export.txt"), extensions: ["txt"] }],
      });
    } else {
      const picked = await pickFile({
        directory: true,
        title: t("export.folder"),
        defaultPath: dir || undefined,
      });
      target = typeof picked === "string" ? picked : null;
    }
    if (!target) return;
    error = "";
    total = pages.length;
    done = 0;
    const off = await listen<ExportProgress>("export-progress", (e) => {
      if (e.payload.doc === doc) done = e.payload.done;
    });
    try {
      const all = which === "all";
      const r = await exportDoc(doc, normalize(target), stem, {
        format,
        pages: all ? [] : pages,
        dpi,
        quality: 85,
      });
      if (r.complete) {
        const last = r.files[r.files.length - 1] ?? null;
        const name = last ? last.slice(Math.max(last.lastIndexOf("\\"), last.lastIndexOf("/")) + 1) : "";
        ondone(
          format === "txt" ? t("export.doneText", { name }) : t("export.donePictures", { n: r.files.length }),
          r.files[0] ?? null,
        );
      }
      onclose();
    } catch (e) {
      error = String(e);
      done = -1;
    } finally {
      off();
    }
  }

  function cancel() {
    if (done >= 0) void exportCancel(doc);
    else onclose();
  }
</script>

<Dialog
  title={t("export.title")}
  ok={t("export.ok")}
  canOk={!!pages?.length}
  busy={done >= 0}
  {error}
  onok={() => void run()}
  oncancel={cancel}
>
  <fieldset>
    <legend>{t("export.as")}</legend>
    <label><input type="radio" bind:group={format} value="png" />{t("export.png")}</label>
    <label><input type="radio" bind:group={format} value="jpeg" />{t("export.jpeg")}</label>
    <label><input type="radio" bind:group={format} value="txt" />{t("export.txt")}</label>
  </fieldset>
  <fieldset>
    <legend>{t("print.pages")}</legend>
    <label><input type="radio" bind:group={which} value="all" />{t("print.all", { n: count })}</label>
    <label>
      <input type="radio" bind:group={which} value="current" />{t("print.current", { n: current + 1 })}
    </label>
    <label class="range">
      <input type="radio" bind:group={which} value="range" />
      {t("print.range")}
      <input
        type="text"
        dir="ltr"
        bind:value={range}
        placeholder={t("print.rangeHint")}
        onfocus={() => (which = "range")}
        aria-invalid={which === "range" && range.trim() !== "" && !pages}
        aria-label={t("print.range")}
      />
    </label>
    {#if which === "range" && range.trim() !== "" && !pages}
      <p class="error" role="alert">{t("print.badRange", { n: count })}</p>
    {/if}
  </fieldset>
  {#if format !== "txt"}
    <label>
      {t("export.resolution")}
      <select bind:value={dpi}>
        {#each [72, 150, 300, 600] as d (d)}
          <option value={d}>{t("export.dpi", { n: d })}</option>
        {/each}
      </select>
    </label>
    <p class="note">{t("export.note")}</p>
  {/if}
  {#if done >= 0}
    <p class="progress" aria-live="polite">
      {t("export.working", { done: Math.min(done + 1, total), total })}
      <progress max={total} value={done}></progress>
    </p>
  {/if}
</Dialog>

<style>
  .range input[type="text"] {
    flex: 1;
    min-width: 0;
  }
  .error {
    margin: 0;
    color: var(--error);
  }
  .progress {
    display: grid;
    gap: 8px;
    margin: 0;
  }
  progress {
    width: 100%;
  }
</style>
