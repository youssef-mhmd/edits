<script lang="ts">
  // Accessibility checker panel (M20): Acrobat's 32 rules grouped in 7
  // categories, clickable findings jumping to pages, plain undoable fixes
  // for language and title, and HTML report export.
  import Icon from "./Icon.svelte";
  import type { A11yReport } from "./api";
  import { lang, t, type Key } from "./i18n.svelte";

  interface Props {
    report: A11yReport | null;
    checking: boolean;
    editable: boolean;
    defaultTitle: string;
    onrefresh: () => void;
    onreport: () => void;
    onfixlang: (code: string) => void;
    onfixtitle: (title: string | null) => void;
    ongoto: (page: number) => void;
    onclose: () => void;
  }

  let {
    report,
    checking,
    editable,
    defaultTitle,
    onrefresh,
    onreport,
    onfixlang,
    onfixtitle,
    ongoto,
    onclose,
  }: Props = $props();

  let langDraft = $state(lang() === "ar" ? "ar" : "en");
  // svelte-ignore state_referenced_locally
  let titleDraft = $state(defaultTitle);
  let openFix: "language" | "title" | null = $state(null);

  function catLabel(id: string, fallback: string): string {
    const k = `a11y.cat.${id}` as Key;
    return t(k) || fallback;
  }

  function ruleLabel(id: string, fallback: string): string {
    const k = `a11y.rule.${id}` as Key;
    return t(k) || fallback;
  }

  function submitLang() {
    const code = langDraft.trim();
    if (!code) return;
    openFix = null;
    onfixlang(code);
  }

  function submitTitle() {
    openFix = null;
    onfixtitle(titleDraft.trim() || null);
  }
</script>

<div class="a11y-panel">
  <div class="bar" role="toolbar" aria-label={t("a11y.panel")}>
    <button
      type="button"
      class="icon-btn"
      disabled={checking}
      onclick={onrefresh}
      title={t("a11y.refresh")}
      aria-label={t("a11y.refresh")}
    >
      <Icon name="refresh" size={14} />
    </button>
    <button type="button" disabled={checking || !report} onclick={onreport} title={t("a11y.reportTitle")}>
      {t("a11y.report")}
    </button>
    <span class="grow"></span>
    <button type="button" onclick={onclose} title={t("a11y.closeTitle")}>
      {t("a11y.close")}
    </button>
  </div>

  {#if checking && !report}
    <p class="note">{t("a11y.checking")}</p>
  {:else if report}
    <div class="summary">
      <span><span class="dot failed"></span>{t("a11y.failed", { n: report.failed })}</span>
      <span><span class="dot manual"></span>{t("a11y.manual", { n: report.manual })}</span>
      <span><span class="dot passed"></span>{t("a11y.passed", { n: report.passed })}</span>
      {#if report.skipped > 0}
        <span><span class="dot skipped"></span>{t("a11y.skipped", { n: report.skipped })}</span>
      {/if}
    </div>

    <div class="cats">
      {#each report.categories as cat (cat.id)}
        <details class="cat" open={cat.failed > 0}>
          <summary>
            <span class="cat-name">{catLabel(cat.id, cat.label)}</span>
            <span class="cat-counts">
              {#if cat.failed > 0}<span class="bad">{cat.failed}</span>{/if}
              <span>{cat.passed}/{cat.rules.length}</span>
            </span>
          </summary>
          <ul class="rules">
            {#each cat.rules as rule (rule.id)}
              <li class="rule">
                <div class="r-head">
                  <span class="dot {rule.status}" aria-hidden="true"></span>
                  <span class="r-name" title={rule.explanation}>{ruleLabel(rule.id, rule.name)}</span>
                  <span class="r-stat {rule.status}">{t(`a11y.status.${rule.status}` as Key)}</span>
                </div>

                {#if editable && rule.fix === "language"}
                  {#if openFix === "language"}
                    <form
                      class="fix-form"
                      onsubmit={(e) => {
                        e.preventDefault();
                        submitLang();
                      }}
                    >
                      <input
                        type="text"
                        bind:value={langDraft}
                        placeholder={t("a11y.fixLangPlaceholder")}
                        aria-label={t("a11y.fixLang")}
                        dir="ltr"
                      />
                      <button type="submit" class="primary">{t("a11y.applyFix")}</button>
                    </form>
                  {:else}
                    <button
                      type="button"
                      class="fix-btn"
                      onclick={() => {
                        langDraft = report?.language || (lang() === "ar" ? "ar" : "en");
                        openFix = "language";
                      }}
                    >
                      {t("a11y.fixLang")}
                    </button>
                  {/if}
                {:else if editable && rule.fix === "title"}
                  {#if openFix === "title"}
                    <form
                      class="fix-form"
                      onsubmit={(e) => {
                        e.preventDefault();
                        submitTitle();
                      }}
                    >
                      <input
                        type="text"
                        bind:value={titleDraft}
                        placeholder={t("a11y.fixTitlePlaceholder")}
                        aria-label={t("a11y.fixTitle")}
                        dir="auto"
                      />
                      <button type="submit" class="primary">{t("a11y.applyFix")}</button>
                    </form>
                  {:else}
                    <button
                      type="button"
                      class="fix-btn"
                      onclick={() => {
                        titleDraft = defaultTitle;
                        openFix = "title";
                      }}
                    >
                      {t("a11y.fixTitle")}
                    </button>
                  {/if}
                {/if}

                {#if rule.findings.length}
                  <ul class="findings">
                    {#each rule.findings as finding, idx (idx)}
                      <li>
                        {#if finding.page !== null}
                          <button
                            type="button"
                            class="finding-btn"
                            onclick={() => ongoto(finding.page!)}
                            title={t("a11y.page", { n: finding.page + 1 })}
                          >
                            <span dir="auto">{finding.message}</span>
                            <span class="pg">{t("a11y.page", { n: finding.page + 1 })}</span>
                          </button>
                        {:else}
                          <span class="finding-txt" dir="auto">{finding.message}</span>
                        {/if}
                      </li>
                    {/each}
                  </ul>
                {/if}
              </li>
            {/each}
          </ul>
        </details>
      {/each}
    </div>
  {/if}
</div>

<style>
  .a11y-panel {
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
    display: flex;
    flex-wrap: wrap;
    gap: 4px 10px;
    padding: 8px 10px;
    border-bottom: 1px solid var(--line-soft);
    font-size: 12px;
  }
  .summary > span {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex: none;
    background: var(--muted);
  }
  .dot.passed {
    background: var(--cmp-ins);
  }
  .dot.failed {
    background: var(--cmp-del);
  }
  .dot.manual {
    background: var(--cmp-rep);
  }
  .cats {
    flex: 1;
    overflow: auto;
    min-height: 0;
  }
  .cat {
    border-bottom: 1px solid var(--line-soft);
  }
  .cat summary {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 7px 10px;
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
    user-select: none;
    list-style: none;
  }
  .cat summary:hover {
    background: var(--control-hover);
  }
  .cat-counts {
    display: inline-flex;
    gap: 6px;
    color: var(--muted);
    font-weight: 400;
    font-size: 11px;
  }
  .cat-counts .bad {
    color: var(--error);
    font-weight: 600;
  }
  .rules {
    margin: 0;
    padding: 0 0 4px;
    list-style: none;
  }
  .rule {
    display: grid;
    gap: 4px;
    padding: 5px 10px 6px 14px;
    font-size: 12px;
  }
  .r-head {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .r-name {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .r-stat {
    color: var(--muted);
    font-size: 11px;
    white-space: nowrap;
  }
  .r-stat.failed {
    color: var(--error);
  }
  .fix-btn {
    justify-self: start;
    padding: 3px 8px;
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    background: var(--control);
    color: var(--text);
    font: inherit;
    font-size: 11px;
    cursor: pointer;
  }
  .fix-btn:hover {
    background: var(--control-hover);
  }
  .fix-form {
    display: flex;
    gap: 4px;
  }
  .fix-form input {
    flex: 1;
    min-width: 0;
    padding: 3px 6px;
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    background: var(--control);
    color: var(--text);
    font: inherit;
    font-size: 12px;
  }
  .fix-form button {
    padding: 3px 8px;
    font-size: 11px;
    border-radius: var(--r-control);
    cursor: pointer;
  }
  .fix-form button:hover {
    filter: brightness(1.06);
  }
  .findings {
    margin: 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 2px;
  }
  .finding-btn {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 6px;
    width: 100%;
    padding: 3px 6px;
    border: 0;
    border-radius: var(--r-control);
    background: none;
    color: var(--text-2);
    font: inherit;
    font-size: 11px;
    text-align: start;
    cursor: pointer;
  }
  .finding-btn:hover {
    background: var(--control-hover);
    color: var(--text);
  }
  .finding-txt {
    display: block;
    padding: 2px 6px;
    color: var(--muted);
    font-size: 11px;
    overflow-wrap: anywhere;
  }
  .pg {
    color: var(--muted);
    white-space: nowrap;
    flex: none;
  }
</style>
