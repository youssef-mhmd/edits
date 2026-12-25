<script lang="ts">
  import CleanDialog from "./CleanDialog.svelte";
  import CompressDialog from "./CompressDialog.svelte";
  import DataExportDialog from "./DataExportDialog.svelte";
  import Dialog from "./Dialog.svelte";
  import type { DocumentTab } from "./doctab.svelte";
  import ExportDialog from "./ExportDialog.svelte";
  import { t } from "./i18n.svelte";
  import { toasts } from "./notices.svelte";
  import type { Panels } from "./panels.svelte";
  import PropertiesDialog from "./PropertiesDialog.svelte";
  import ProtectDialog from "./ProtectDialog.svelte";
  import type { Saving } from "./saving.svelte";
  import SignCertDialog from "./SignCertDialog.svelte";
  import { exportNames, normalizePath, type Tab } from "./tabs";
  import type { Viewer } from "./viewer";

  /** The Document tab's dialogs (`doctab.svelte.ts`). */
  let {
    docTab,
    saving,
    panels,
    viewer,
    active,
    signatures,
  }: {
    docTab: DocumentTab;
    saving: Saving;
    panels: Panels;
    viewer: Viewer | null;
    active: Tab | null;
    signatures: string[];
  } = $props();
</script>

{#if docTab.certDialog && docTab.certDraft}
  <SignCertDialog
    draft={docTab.certDraft}
    fields={docTab.certFields}
    pictures={signatures}
    ondraw={docTab.startCertBoxDraw}
    onapply={docTab.applyCertSign}
    onclose={() => (docTab.certDialog = false)}
  />
{/if}
{#if docTab.protectInfo}
  <ProtectDialog
    info={docTab.protectInfo}
    signed={docTab.dialogSigned}
    onapply={docTab.applyProtection}
    onclose={() => (docTab.protectInfo = null)}
  />
{/if}
{#if docTab.propsInfo}
  <PropertiesDialog
    info={docTab.propsInfo}
    onapply={docTab.applyProperties}
    onclose={() => (docTab.propsInfo = null)}
  />
{/if}
{#if docTab.cleanFound}
  <CleanDialog
    found={docTab.cleanFound}
    signed={docTab.dialogSigned}
    onapply={docTab.applyClean}
    onclose={() => (docTab.cleanFound = null)}
  />
{/if}
{#if docTab.compressSize !== null}
  <CompressDialog
    size={docTab.compressSize}
    signed={docTab.dialogSigned}
    onapply={docTab.applyCompress}
    onclose={() => (docTab.compressSize = null)}
  />
{/if}
{#if docTab.exportOpen && viewer}
  {@const names = exportNames(active)}
  <ExportDialog
    {viewer}
    stem={names.stem}
    dir={names.dir}
    normalize={normalizePath}
    ondone={(text, path) => (toasts.notice = { text, path })}
    onclose={() => (docTab.exportOpen = false)}
  />
{/if}
{#if docTab.dataExportOpen && viewer}
  {@const names = exportNames(active)}
  <DataExportDialog
    {viewer}
    stem={names.stem}
    dir={names.dir}
    normalize={normalizePath}
    ondone={(text, path) => (toasts.notice = { text, path })}
    onclose={() => (docTab.dataExportOpen = false)}
  />
{/if}
{#if docTab.redactAsk}
  <Dialog
    title={t("redact.title")}
    ok={t("redact.ok")}
    signed={docTab.dialogSigned}
    onok={docTab.applyRedactions}
    oncancel={() => (docTab.redactAsk = false)}
  >
    <p class="note">{t("redact.body")}</p>
  </Dialog>
{/if}
{#if docTab.flattenAsk}
  <Dialog
    title={t("flat.title")}
    ok={t("flat.ok")}
    onok={docTab.flatten}
    oncancel={() => (docTab.flattenAsk = false)}
  >
    <p class="note">{t("flat.body")}</p>
  </Dialog>
{/if}
{#if saving.saveAuditAsk}
  <Dialog
    title={t("audit.saveTitle")}
    ok={t("audit.saveRun")}
    wide
    onok={() => {
      saving.saveAuditAsk = null;
      void panels.openAudit();
    }}
    oncancel={() => (saving.saveAuditAsk = null)}
  >
    <p class="note">{t("audit.saveBody")}</p>
    {#snippet extra()}
      <button
        type="button"
        onclick={() => {
          saving.saveAuditAsk = null;
          void docTab.openRedactAsk();
        }}
      >
        {t("redact.apply")}
      </button>
      <button type="button" onclick={saving.saveAnyway}>{t("audit.saveAnyway")}</button>
    {/snippet}
  </Dialog>
{/if}
