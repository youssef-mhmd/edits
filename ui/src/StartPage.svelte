<script lang="ts">
  // The home page: a greeting, opening a file as the large panel, making
  // one, and the files opened lately.
  import Icon from "./Icon.svelte";
  import { lang, t } from "./i18n.svelte";
  import type { RecentEntry } from "./recent";
  import { isWriterFile } from "./tabs";

  interface Props {
    recent: RecentEntry[];
    onopenDialog: () => void;
    onopenPath: (path: string) => void;
    onforget: (path: string) => void;
    onnewWriter: () => void;
    onnewPdf: () => void;
    onmerge: () => void;
    onpictures: () => void;
  }
  let { recent, onopenDialog, onopenPath, onforget, onnewWriter, onnewPdf, onmerge, onpictures }: Props =
    $props();

  function greeting() {
    const h = new Date().getHours();
    return t(h < 12 ? "rib.morning" : h < 18 ? "rib.afternoon" : "rib.evening");
  }

  function describeRecent(r: RecentEntry) {
    const at =
      typeof r.page === "number"
        ? t("app.recentPage", { page: r.page + 1, pages: r.pages })
        : t("app.recentPages", { pages: r.pages });
    return `${at} · ${new Date(r.opened).toLocaleDateString(lang())}`;
  }
</script>

<div class="start">
  <div class="start-inner">
    <header class="hello">
      <h1>{greeting()}</h1>
      <p class="sub">{t("start.sub")}</p>
    </header>
    <div class="start-grid">
      <!-- Opening a file is what most starts are: the large panel. -->
      <button class="card primary-card" onclick={onopenDialog}>
        <span class="open-art"><Icon name="open" size={28} /></span>
        <span class="card-title">{t("app.openPdf")}</span>
        <span class="card-desc">{t("start.openDesc")}</span>
        <span class="open-hint">{t("app.openHint")}</span>
      </button>
      <div class="makes" role="group" aria-label={t("start.make")}>
        <button class="card make" onclick={onnewWriter}>
          <span class="card-art"><Icon name="writeDoc" size={20} /></span>
          <span class="card-text">
            <span class="card-title">{t("w.new")}</span>
            <span class="card-desc">{t("start.writeDesc")}</span>
          </span>
        </button>
        <button class="card make" onclick={onnewPdf}>
          <span class="card-art"><Icon name="newDoc" size={20} /></span>
          <span class="card-text">
            <span class="card-title">{t("start.newTitle")}</span>
            <span class="card-desc">{t("start.newDesc")}</span>
          </span>
        </button>
        <button class="card make" onclick={onmerge}>
          <span class="card-art"><Icon name="merge" size={20} /></span>
          <span class="card-text">
            <span class="card-title">{t("start.mergeTitle")}</span>
            <span class="card-desc">{t("start.mergeDesc")}</span>
          </span>
        </button>
        <button class="card make" onclick={onpictures}>
          <span class="card-art"><Icon name="pictures" size={20} /></span>
          <span class="card-text">
            <span class="card-title">{t("start.picsTitle")}</span>
            <span class="card-desc">{t("start.picsDesc")}</span>
          </span>
        </button>
      </div>
    </div>
    <h2>{t("app.recent")}</h2>
    {#if !recent.length}
      <div class="recent recent-none">
        <span class="card-art"><Icon name="folder" size={20} /></span>
        <span class="card-text">
          <span class="card-title">{t("empty.recent")}</span>
          <span class="card-desc">{t("empty.recentHint")}</span>
        </span>
      </div>
    {:else}
      <ul class="recent">
        {#each recent.slice(0, 12) as r (r.path)}
          <li>
            <button class="recent-open" onclick={() => onopenPath(r.path)} title={r.path}>
              <span class="file-icon" class:docfile={isWriterFile(r.path)} aria-hidden="true">
                {isWriterFile(r.path) ? "DOC" : "PDF"}
              </span>
              <span class="recent-name" dir="auto">{r.name}</span>
              <span class="recent-meta">{describeRecent(r)}</span>
              <span class="recent-path" dir="auto">{r.path}</span>
            </button>
            <button
              class="recent-forget"
              aria-label={t("app.forget", { name: r.name })}
              title={t("app.forgetTitle")}
              onclick={() => onforget(r.path)}
            >
              <Icon name="dismiss" size={16} />
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </div>
</div>

<style>
  /* The file's kind in a quiet chip: the colour stays for the cursor. */
  .file-icon {
    flex: none;
    padding: 1px 4px;
    border-radius: 3px;
    background: var(--badge-bg);
    color: var(--badge-text);
    font-size: 10px;
    font-weight: 700;
    line-height: 14px;
    letter-spacing: 0.02em;
  }
  .start {
    position: absolute;
    inset: 0;
    overflow: auto;
    background: var(--bg);
  }
  .start-inner {
    max-width: 1000px;
    margin: 0 auto;
    padding: 56px 32px 40px;
    animation: panel-in var(--dur-slow) var(--ease);
  }
  .hello {
    margin-bottom: 28px;
  }
  h1 {
    margin: 0;
    font-size: 28px;
    font-weight: 700;
    letter-spacing: -0.3px;
  }
  .sub {
    margin: 6px 0 0;
    color: var(--text-2);
    font-size: 14px;
  }
  .start-grid {
    display: grid;
    grid-template-columns: minmax(240px, 1fr) minmax(0, 2fr);
    gap: 12px;
  }
  .makes {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
  }
  @media (max-width: 760px) {
    .start-grid,
    .makes {
      grid-template-columns: 1fr;
    }
  }
  .card {
    display: flex;
    align-items: center;
    gap: 14px;
    min-width: 0;
    padding: 16px;
    border: 0;
    border-radius: 10px;
    background: var(--raised) !important;
    color: var(--text);
    text-align: start;
    box-shadow: 0 0 0 1px var(--edge);
    transition: box-shadow var(--dur-fast) var(--ease);
  }
  .card:hover {
    box-shadow:
      0 0 0 1px var(--accent),
      0 6px 18px var(--ribbon-shadow);
  }
  .card-art {
    display: grid;
    place-content: center;
    flex: none;
    width: 40px;
    height: 40px;
    border-radius: 9px;
    background: var(--accent-soft);
    color: var(--accent-text);
  }
  .card-text {
    display: grid;
    gap: 2px;
    min-width: 0;
  }
  .card-title {
    font-weight: 700;
  }
  .card-desc {
    color: var(--muted);
    font-size: 12.5px;
    line-height: 1.45;
  }
  .primary-card {
    flex-direction: column;
    align-items: flex-start;
    justify-content: flex-end;
    gap: 6px;
    padding: 20px;
  }
  .primary-card .card-title {
    font-size: 16px;
  }
  .open-art {
    display: grid;
    place-content: center;
    width: 52px;
    height: 52px;
    margin-bottom: auto;
    border-radius: 12px;
    background: var(--brand);
    color: #fff;
  }
  .open-hint {
    margin-top: 10px;
    padding-top: 10px;
    border-top: 1px solid var(--line-soft);
    align-self: stretch;
    color: var(--muted);
    font-size: 12px;
  }
  h2 {
    margin: 36px 0 10px;
    font-size: 13px;
    font-weight: 700;
    color: var(--text-2);
  }
  .recent {
    list-style: none;
    margin: 0;
    padding: 4px;
    border-radius: 10px;
    background: var(--raised);
    box-shadow: 0 0 0 1px var(--edge);
  }
  .recent-none {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 14px 16px;
  }
  .recent-none .card-art {
    background: var(--hover);
    color: var(--muted);
  }
  .recent li {
    display: flex;
    align-items: stretch;
    border-radius: 7px;
    transition: background-color var(--dur-fast) var(--ease);
  }
  .recent li:hover {
    background: var(--hover);
  }
  .recent-open {
    flex: 1;
    min-width: 0;
    display: grid;
    grid-template-columns: auto 1fr auto;
    grid-template-areas:
      "icon name meta"
      "icon path path";
    align-items: center;
    column-gap: 12px;
    row-gap: 2px;
    padding: 8px 8px;
    background: none;
    border: 0;
    text-align: start;
  }
  .recent-open .file-icon {
    grid-area: icon;
    padding: 4px 4px;
    font-size: 9px;
    border-radius: var(--r-control);
  }
  .recent-open:hover {
    background: none !important;
  }
  .recent-name {
    grid-area: name;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .recent-meta {
    grid-area: meta;
  }
  .recent-path {
    grid-area: path;
  }
  .recent-meta,
  .recent-path {
    color: var(--muted);
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .recent-forget {
    background: none;
    border: 0;
    color: var(--muted);
    visibility: hidden;
  }
  .recent li:hover .recent-forget,
  .recent-forget:focus-visible {
    visibility: visible;
  }
</style>
