<script lang="ts">
  // PDF/A conformance check panel (M19): checks against PDF/A-2b or PDF/A-3b
  // and lists issues with pages, translated through i18n.
  import Icon from "./Icon.svelte";
  import type { PdfaLevel, PdfaReport } from "./api";
  import { formatPdfaIssue, t } from "./i18n.svelte";

  interface Props {
    level: PdfaLevel;
    report: PdfaReport | null;
    checking: boolean;
    oncheck: (level: PdfaLevel) => void;
    ongoto: (page: number) => void;
    onclose: () => void;
  }

  let { level, report, checking, oncheck, ongoto, onclose }: Props = $props();
</script>

<div class="pdfa-panel">
  <div class="bar" role="toolbar" aria-label={t("pdfa.panel")}>
    <select
      aria-label={t("pdfa.level")}
      value={level}
      disabled={checking}
      onchange={(e) => oncheck(e.currentTarget.value as PdfaLevel)}
    >
      <option value="PDF/A-2b">PDF/A-2b</option>
      <option value="PDF/A-3b">PDF/A-3b</option>
    </select>
    <button
      type="button"
      class="icon-btn"
      disabled={checking}
      onclick={() => oncheck(level)}
      title={t("pdfa.check")}
      aria-label={t("pdfa.check")}
    >
      <Icon name="refresh" size={14} />
    </button>
    <span class="grow"></span>
    <button type="button" onclick={onclose} title={t("pdfa.closeTitle")}>
      {t("pdfa.close")}
    </button>
  </div>

  {#if checking && !report}
    <p class="note">{t("pdfa.checking")}</p>
  {:else if report}
    <div class="summary">
      <div class="verdict">
        <span class="dot" class:pass={report.passed} class:fail={!report.passed} aria-hidden="true"></span>
        <span>
          {#if report.passed}
            {t("pdfa.passed", { level: report.level })}
          {:else if report.issues.length === 1}
            {t("pdfa.failedOne", { level: report.level })}
          {:else}
            {t("pdfa.failed", { level: report.level, n: report.issues.length })}
          {/if}
        </span>
      </div>
      <p class="meta">
        {#if report.declared.pdfa}
          {t("pdfa.declared", {
            name:
              report.declared.pdfua !== null
                ? `${report.declared.pdfa}, ${t("pdfa.declaredUa", { n: report.declared.pdfua })}`
                : report.declared.pdfa,
          })}
        {:else if report.declared.pdfua !== null}
          {t("pdfa.declared", { name: t("pdfa.declaredUa", { n: report.declared.pdfua }) })}
        {:else}
          {t("pdfa.declaredNone")}
        {/if}
      </p>
      {#if report.declared.output_intents.length}
        <p class="meta" dir="auto">
          {t("pdfa.intents", { list: report.declared.output_intents.join(", ") })}
        </p>
      {/if}
    </div>

    {#if report.issues.length}
      <ul>
        {#each report.issues as issue, idx (idx)}
          <li class="issue">
            <div class="i-head">
              <span class="clause">{t("pdfa.clause", { clause: issue.clause })}</span>
              {#if issue.page !== null}
                <button
                  type="button"
                  class="page-btn"
                  onclick={() => ongoto(issue.page!)}
                  title={t("pdfa.page", { n: issue.page + 1 })}
                >
                  {t("pdfa.page", { n: issue.page + 1 })}
                </button>
              {:else if issue.object}
                <span class="obj">{t("pdfa.object", { obj: issue.object })}</span>
              {/if}
            </div>
            <p class="msg" dir="auto">
              {formatPdfaIssue(issue.pattern, issue.value, issue.values, issue.message)}
            </p>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
</div>

<style>
  .pdfa-panel {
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
  .bar select {
    height: 26px;
    padding: 0 4px;
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    background: var(--control);
    color: var(--text);
    font: inherit;
    font-size: 12px;
    flex: 0 0 auto;
  }
  .bar select:hover:not(:disabled) {
    border-color: var(--accent);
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
    gap: 4px;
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
    overflow-wrap: anywhere;
  }
  ul {
    flex: 1;
    overflow: auto;
    min-height: 0;
    margin: 0;
    padding: 4px 0;
    list-style: none;
  }
  .issue {
    display: grid;
    gap: 3px;
    padding: 8px 12px;
    border-bottom: 1px solid var(--line-soft);
    font-size: 12px;
  }
  .i-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }
  .clause,
  .obj {
    color: var(--muted);
    font-size: 11px;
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
  .msg {
    margin: 0;
    overflow-wrap: anywhere;
    line-height: 1.4;
  }
</style>
