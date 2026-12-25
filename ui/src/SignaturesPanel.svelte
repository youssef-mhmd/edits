<script lang="ts">
  // Certificate signatures (M18): lists every signature field, its validity,
  // integrity, coverage, and any changes made after signing.
  import EmptyState from "./EmptyState.svelte";
  import Icon from "./Icon.svelte";
  import type { CertSignature } from "./api";
  import { t } from "./i18n.svelte";

  interface Props {
    list: CertSignature[] | null;
    editable: boolean;
    onrefresh: () => void;
    onsign: (field?: string) => void;
    ongoto: (page: number) => void;
  }

  let { list, editable, onrefresh, onsign, ongoto }: Props = $props();

  const STATUS_KEY = {
    valid: "csig.statusValid",
    unknown: "csig.statusUnknown",
    invalid: "csig.statusInvalid",
    unsigned: "csig.statusUnsigned",
  } as const;
</script>

<div class="sig-panel">
  <div class="bar" role="toolbar" aria-label={t("csig.panel")}>
    {#if editable}
      <button onclick={() => onsign()} title={t("csig.buttonTitle")}>
        <Icon name="seal" size={14} />
        <span>{t("csig.signBtn")}</span>
      </button>
    {/if}
    <span class="grow"></span>
    <button onclick={onrefresh} title={t("csig.refresh")} aria-label={t("csig.refresh")}>
      <Icon name="refresh" size={15} />
    </button>
  </div>

  {#if list === null}
    <p class="loading">{t("side.loading")}</p>
  {:else if !list.length}
    <EmptyState icon="seal" title={t("csig.empty")} text={t("csig.emptyHint")} />
  {:else}
    <ul>
      {#each list as sig, i (sig.field + ":" + i)}
        <li class="sig-card">
          <div class="head">
            <span class="dot {sig.status}" aria-hidden="true"></span>
            <span class="status">{t(STATUS_KEY[sig.status])}</span>
            {#if sig.page !== null}
              <button
                type="button"
                class="page-btn"
                onclick={() => ongoto(sig.page!)}
                title={t("csig.page", { n: sig.page + 1 })}
              >
                {t("csig.page", { n: sig.page + 1 })}
              </button>
            {/if}
          </div>

          <div class="field" dir="auto">{sig.field}</div>

          {#if sig.signed}
            {#if sig.signer}
              <div class="meta" dir="auto">{t("csig.signedBy", { name: sig.signer })}</div>
            {/if}
            {#if sig.issuer}
              <div class="meta muted" dir="auto">{t("csig.issuer", { name: sig.issuer })}</div>
            {/if}
            {#if sig.date}
              <div class="meta muted">{t("csig.date", { date: sig.date })}</div>
            {/if}
            {#if sig.reason}
              <div class="meta muted" dir="auto">{t("csig.reason", { reason: sig.reason })}</div>
            {/if}
            {#if sig.location}
              <div class="meta muted" dir="auto">{t("csig.location", { location: sig.location })}</div>
            {/if}

            <div class="facts">
              <span class="fact" class:bad={!sig.intact}>
                {t(sig.intact ? "csig.intact" : "csig.broken")}
              </span>
              {#if sig.whole}
                <span class="fact">{t("csig.whole")}</span>
              {:else if sig.changes.length}
                <span class="fact" class:bad={!sig.changes_allowed}>
                  {t(sig.changes_allowed ? "csig.changedAllowed" : "csig.changedDisallowed", {
                    changes: sig.changes.join(", "),
                  })}
                </span>
              {/if}
            </div>

            {#if sig.details.length}
              <details class="details">
                <summary>{t("csig.details")}</summary>
                <ul>
                  {#each sig.details as line, k (k)}
                    <li dir="auto">{line}</li>
                  {/each}
                </ul>
              </details>
            {/if}
          {:else if editable && !sig.read_only}
            <div class="actions">
              <button type="button" class="sign-field" onclick={() => onsign(sig.field)}>
                {t("csig.signField")}
              </button>
            </div>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .sig-panel {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 4px 6px;
    border-bottom: 1px solid var(--border);
  }
  .bar button {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    min-width: 28px;
    height: 26px;
    padding: 0 8px;
    border: 1px solid transparent;
    border-radius: var(--r-control);
    background: none;
    color: var(--text);
    font: inherit;
    cursor: pointer;
  }
  .bar button:hover {
    background: var(--control-hover);
  }
  .grow {
    flex: 1;
  }
  .loading {
    margin: 0;
    padding: 12px;
    color: var(--muted);
    font-size: 12px;
  }
  .sig-panel > ul {
    flex: 1;
    overflow: auto;
    min-height: 0;
    margin: 0;
    padding: 4px 0;
    list-style: none;
  }
  .sig-card {
    display: grid;
    gap: 3px;
    padding: 10px 12px;
    border-bottom: 1px solid var(--line-soft);
    font-size: 12px;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    flex: none;
    background: var(--muted);
  }
  .dot.valid {
    background: var(--cmp-ins);
  }
  .dot.unknown {
    background: var(--cmp-rep);
  }
  .dot.invalid {
    background: var(--cmp-del);
  }
  .status {
    font-weight: 600;
    flex: 1;
    min-width: 0;
  }
  .page-btn {
    padding: 2px 6px;
    border: 1px solid transparent;
    border-radius: var(--r-control);
    background: none;
    color: var(--muted);
    font: inherit;
    cursor: pointer;
  }
  .page-btn:hover {
    background: var(--control-hover);
    color: var(--text);
  }
  .field {
    color: var(--muted);
    font-size: 11px;
    overflow-wrap: anywhere;
  }
  .meta {
    overflow-wrap: anywhere;
  }
  .muted {
    color: var(--muted);
  }
  .facts {
    display: grid;
    gap: 2px;
    margin-top: 2px;
  }
  .fact {
    color: var(--text-2);
  }
  .fact.bad {
    color: var(--error);
  }
  .details {
    margin-top: 4px;
    color: var(--muted);
  }
  .details summary {
    cursor: pointer;
    user-select: none;
  }
  .details summary:hover {
    color: var(--text);
  }
  .details ul {
    margin: 4px 0 0;
    padding-inline-start: 16px;
    display: grid;
    gap: 3px;
  }
  .actions {
    margin-top: 4px;
  }
  .sign-field {
    padding: 4px 10px;
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    background: var(--control);
    color: var(--text);
    font: inherit;
    cursor: pointer;
  }
  .sign-field:hover {
    background: var(--control-hover);
  }
</style>
