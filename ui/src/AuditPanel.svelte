<script lang="ts">
  // Redaction audit panel (M22): lists opaque covers hiding extractable text
  // and unapplied redaction marks, each finding jumping to its page.
  import Icon from "./Icon.svelte";
  import type { AuditFinding, AuditReport } from "./api";
  import { t } from "./i18n.svelte";

  interface Props {
    report: AuditReport | null;
    checking: boolean;
    onrefresh: () => void;
    ongoto: (f: AuditFinding) => void;
    onapplyredact: () => void;
    onclose: () => void;
  }

  let { report, checking, onrefresh, ongoto, onapplyredact, onclose }: Props = $props();

  function kindLabel(kind: string): string {
    if (kind === "unapplied-mark") return t("audit.kindMark");
    if (kind === "hidden-under-white") return t("audit.kindWhite");
    return t("audit.kindCover");
  }
</script>

<div class="audit-panel">
  <div class="bar" role="toolbar" aria-label={t("audit.panel")}>
    <button
      type="button"
      class="icon-btn"
      disabled={checking}
      onclick={onrefresh}
      title={t("audit.refresh")}
      aria-label={t("audit.refresh")}
    >
      <Icon name="refresh" size={14} />
    </button>
    <span class="grow"></span>
    <button type="button" onclick={onclose} title={t("audit.closeTitle")}>
      {t("audit.close")}
    </button>
  </div>

  {#if checking && !report}
    <p class="note">{t("audit.checking")}</p>
  {:else if report}
    <div class="summary">
      <div class="verdict">
        <span class="dot" class:pass={report.passed} class:fail={!report.passed} aria-hidden="true"></span>
        <span>
          {#if report.passed}
            {t("audit.passed")}
          {:else if report.findings.length === 1}
            {t("audit.failedOne")}
          {:else}
            {t("audit.failed", { n: report.findings.length })}
          {/if}
        </span>
      </div>
      {#if !report.passed}
        <p class="meta">
          {t("audit.counts", {
            covered: report.covered_text + report.hidden_under_white,
            marks: report.unapplied_marks,
          })}
        </p>
        {#if report.unapplied_marks > 0}
          <button type="button" class="apply-btn" onclick={onapplyredact}>
            {t("redact.apply")}
          </button>
        {/if}
      {/if}
    </div>

    {#if report.findings.length}
      <ul>
        {#each report.findings as finding, idx (idx)}
          <li class="finding">
            <div class="f-head">
              <span class="kind">{kindLabel(finding.kind)}</span>
              <button
                type="button"
                class="page-btn"
                onclick={() => ongoto(finding)}
                title={t("audit.page", { n: finding.page + 1 })}
              >
                {t("audit.page", { n: finding.page + 1 })}
              </button>
            </div>
            {#if finding.covered_text}
              <p class="snippet" dir="auto">{finding.covered_text}</p>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
</div>

<style>
  .audit-panel {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 4px 8px;
    border-bottom: 1px solid var(--border);
  }
  .bar button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    height: 26px;
    padding: 0 6px;
    border: 1px solid transparent;
    border-radius: var(--r-control);
    background: none;
    color: var(--text);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
    white-space: nowrap;
  }
  .bar button.icon-btn {
    width: 26px;
    padding: 0;
  }
  .bar button:hover:not(:disabled) {
    background: var(--control-hover);
  }
  .bar button:disabled {
    color: var(--muted);
    cursor: default;
  }
  .grow {
    flex: 1;
  }
  .note {
    margin: 0;
    padding: 12px;
    color: var(--muted);
    font-size: 12px;
  }
  .summary {
    display: grid;
    gap: 6px;
    padding: 10px 12px;
    border-bottom: 1px solid var(--line-soft);
    font-size: 12px;
  }
  .verdict {
    display: flex;
    align-items: center;
    gap: 6px;
    font-weight: 600;
  }
  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    flex: none;
  }
  .dot.pass {
    background: var(--cmp-ins);
  }
  .dot.fail {
    background: var(--cmp-del);
  }
  .meta {
    margin: 0;
    color: var(--muted);
  }
  .apply-btn {
    justify-self: start;
    height: 26px;
    padding: 0 10px;
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    background: var(--control);
    color: var(--text);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .apply-btn:hover {
    background: var(--control-hover);
  }
  ul {
    flex: 1;
    overflow: auto;
    min-height: 0;
    margin: 0;
    padding: 4px 0;
    list-style: none;
  }
  .finding {
    display: grid;
    gap: 3px;
    padding: 8px 12px;
    border-bottom: 1px solid var(--line-soft);
    font-size: 12px;
  }
  .f-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }
  .kind {
    font-weight: 600;
    font-size: 11px;
    color: var(--text-2);
  }
  .page-btn {
    padding: 2px 6px;
    border: 1px solid transparent;
    border-radius: var(--r-control);
    background: none;
    color: var(--muted);
    font: inherit;
    font-size: 11px;
    cursor: pointer;
  }
  .page-btn:hover {
    background: var(--control-hover);
    color: var(--text);
  }
  .snippet {
    margin: 0;
    color: var(--muted);
    overflow-wrap: anywhere;
    line-height: 1.4;
  }
</style>
