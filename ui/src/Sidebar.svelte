<script lang="ts">
  import type { CompareView } from "./compare";
  import EmptyState from "./EmptyState.svelte";
  import Icon from "./Icon.svelte";
  // Side panel: page thumbnails and the bookmark tree for the active tab.
  import { onDestroy, tick } from "svelte";
  import { SvelteMap, SvelteSet } from "svelte/reactivity";
  import type {
    A11yReport,
    AnnotView,
    AuditFinding,
    AuditReport,
    BookmarkOp,
    CertSignature,
    OutlineItem,
    PdfaLevel,
    PdfaReport,
  } from "./api";
  import { lang, t } from "./i18n.svelte";
  import type { Viewer } from "./viewer";

  interface Props {
    viewer: Viewer;
    /** Current page, 0-based. */
    page: number;
    outline: OutlineItem[] | null;
    panel: SidePanel;
    onpanel: (p: SidePanel) => void;
    /** Every annotation of the document; null while loading. */
    comments: AnnotView[] | null;
    selected: number | null;
    oncomment: (a: AnnotView) => void;
    /** Bookmarks can be changed; each change goes through `onbookmark`. */
    editable: boolean;
    onbookmark: (op: BookmarkOp) => void;
    /** The tab's comparison (M16), shown in the Changes panel; null when none. */
    compare: CompareView | null;
    /** Certificate signatures (M18); null while loading. */
    certSigs: CertSignature[] | null;
    onrefreshsigs: () => void;
    oncertsign: (field?: string) => void;
    /** PDF/A conformance check (M19), shown when open. */
    pdfa: { level: PdfaLevel; report: PdfaReport | null; checking: boolean } | null;
    onpdfacheck: (level: PdfaLevel) => void;
    onpdfaclose: () => void;
    /** Accessibility checker (M20), shown when open. */
    a11y: { report: A11yReport | null; checking: boolean; defaultTitle: string } | null;
    ona11yrefresh: () => void;
    ona11yreport: () => void;
    ona11yfixlang: (code: string) => void;
    ona11yfixtitle: (title: string | null) => void;
    ona11yclose: () => void;
    /** Redaction audit (M22), shown when open. */
    audit: { report: AuditReport | null; checking: boolean } | null;
    onauditrefresh: () => void;
    onauditgoto: (f: AuditFinding) => void;
    onauditapply: () => void;
    onauditclose: () => void;
    onimportdata: () => void;
    onexportcomments: () => void;
  }

  type SidePanel = "pages" | "bookmarks" | "comments" | "signatures" | "pdfa" | "a11y" | "audit" | "changes";
  let {
    viewer,
    page,
    outline,
    panel,
    onpanel,
    comments,
    selected,
    oncomment,
    editable,
    onbookmark,
    compare,
    certSigs,
    onrefreshsigs,
    oncertsign,
    pdfa,
    onpdfacheck,
    onpdfaclose,
    a11y,
    ona11yrefresh,
    ona11yreport,
    ona11yfixlang,
    ona11yfixtitle,
    ona11yclose,
    audit,
    onauditrefresh,
    onauditgoto,
    onauditapply,
    onauditclose,
    onimportdata,
    onexportcomments,
  }: Props = $props();
  const tabList = $derived([
    ["pages", "pages", t("side.pages")],
    ["comments", "comment", t("side.comments")],
    ["bookmarks", "bookmark", t("side.bookmarks")],
    ["signatures", "seal", t("csig.panel")],
    ...(pdfa ? [["pdfa", "archive", t("pdfa.panel")]] : []),
    ...(a11y ? [["a11y", "accessibility", t("a11y.panel")]] : []),
    ...(audit ? [["audit", "find", t("audit.panel")]] : []),
    ...(compare ? [["changes", "twoPage", t("cmp.panel")]] : []),
  ] as [SidePanel, string, string][]);

  const css = (c: number[]) => `rgb(${c.map((v) => Math.round(v * 255)).join(" ")})`;
  /** "D:20261127101500Z" as a short local date. */
  function when(d: string): string {
    const m = /^D:(\d{4})(\d{2})(\d{2})(\d{2})?(\d{2})?/.exec(d);
    if (!m) return "";
    const date = new Date(Date.UTC(+m[1], +m[2] - 1, +m[3], +(m[4] ?? 0), +(m[5] ?? 0)));
    return date.toLocaleDateString(lang());
  }

  // ------------------------------------------------------------ thumbnails
  const THUMB_W = 132; // CSS px
  const LABEL_H = 26;
  const PAD = 10;
  const MAX_URLS = 400;

  let list: HTMLDivElement | null = $state(null);
  let scrollTop = $state(0);
  let listHeight = $state(0);
  const urls = new SvelteMap<number, string>();
  // Bookkeeping only; nothing renders from it.
  // eslint-disable-next-line svelte/prefer-svelte-reactivity
  const asked = new Set<number>();

  const heights = $derived(viewer.info.pages.map((p) => Math.round((THUMB_W * p.h) / p.w) + LABEL_H + PAD));
  const offsets = $derived.by(() => {
    const out = [0];
    for (const h of heights) out.push(out[out.length - 1] + h);
    return out;
  });
  const total = $derived(offsets[offsets.length - 1]);

  /** First item whose bottom is below `y`. */
  function indexAt(y: number) {
    let lo = 0;
    let hi = heights.length - 1;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (offsets[mid + 1] <= y) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }

  const visible = $derived.by(() => {
    if (!heights.length) return [];
    const first = indexAt(Math.max(0, scrollTop - 200));
    const out: number[] = [];
    for (let i = first; i < heights.length && offsets[i] < scrollTop + listHeight + 200; i++) out.push(i);
    return out;
  });

  // Ask for images of the thumbnails in view.
  $effect(() => {
    for (const i of visible) {
      if (urls.has(i) || asked.has(i)) continue;
      asked.add(i);
      void viewer.previewBlob(i).then((b) => {
        if (urls.size >= MAX_URLS) {
          // Drop the oldest, unless it is on screen.
          for (const [k, u] of urls) {
            if (visible.includes(k)) continue;
            URL.revokeObjectURL(u);
            urls.delete(k);
            asked.delete(k);
            break;
          }
        }
        urls.set(i, URL.createObjectURL(b));
      });
    }
  });

  // Keep the current page's thumbnail in view while reading.
  let userScrolledAt = 0;
  $effect(() => {
    const p = page;
    if (panel !== "pages" || !list || performance.now() - userScrolledAt < 1500) return;
    const top = offsets[p];
    const bottom = offsets[p + 1];
    if (top < list.scrollTop || bottom > list.scrollTop + list.clientHeight) {
      list.scrollTop = top - (list.clientHeight - (bottom - top)) / 2;
    }
  });

  onDestroy(() => {
    for (const u of urls.values()) URL.revokeObjectURL(u);
  });

  // ------------------------------------------------------------- bookmarks
  const expanded = new SvelteSet<string>();

  /** Flattened bookmarks with a page, in document order, for "where am I". */
  const flat = $derived.by(() => {
    const out: { id: string; page: number }[] = [];
    const walk = (items: OutlineItem[], prefix: string) =>
      items.forEach((it, k) => {
        const id = `${prefix}${k}`;
        if (it.target?.kind === "page") out.push({ id, page: it.target.page });
        walk(it.children, `${id}.`);
      });
    walk(outline ?? [], "");
    return out;
  });

  /** The last bookmark at or before the current page. */
  const currentBookmark = $derived.by(() => {
    let best: string | null = null;
    let bestPage = -1;
    for (const b of flat) {
      if (b.page <= page && b.page >= bestPage) {
        best = b.id;
        bestPage = b.page;
      }
    }
    return best;
  });

  function toggle(id: string) {
    if (expanded.has(id)) expanded.delete(id);
    else expanded.add(id);
  }

  // Editing: the chosen bookmark (by path, "0.2.1") and the one being renamed.
  let chosen: string | null = $state(null);
  let renaming: string | null = $state(null);
  const pathOf = (id: string) => id.split(".").map(Number);
  const idOf = (p: number[]) => p.join(".");

  /** The list the bookmark at `path` is in. */
  function siblings(path: number[]): OutlineItem[] {
    let list = outline ?? [];
    for (const k of path.slice(0, -1)) list = list[k]?.children ?? [];
    return list;
  }

  function edit(op: BookmarkOp, after: string | null) {
    onbookmark(op);
    chosen = after;
  }

  /** A bookmark for the current page, after the chosen one (or at the end). */
  function add() {
    const at = chosen ? pathOf(chosen) : [outline?.length ?? 0];
    if (chosen) at[at.length - 1] += 1;
    const id = idOf(at);
    edit({ op: "add", at, title: t("bm.newTitle", { page: page + 1 }), page, top: null }, id);
    renaming = id;
  }

  function remove() {
    if (chosen) edit({ op: "delete", path: pathOf(chosen) }, null);
  }

  /** Moves the chosen bookmark: up, down, in (under the one above) or out. */
  function move(how: "up" | "down" | "in" | "out") {
    if (!chosen) return;
    const path = pathOf(chosen);
    const k = path[path.length - 1];
    const up = path.slice(0, -1);
    const n = siblings(path).length;
    let to: number[];
    if (how === "up" && k > 0) to = [...up, k - 1];
    else if (how === "down" && k < n - 1) to = [...up, k + 1];
    else if (how === "in" && k > 0) {
      const prev = [...up, k - 1];
      to = [...prev, siblings([...prev, 0]).length];
      expanded.add(idOf(prev));
    } else if (how === "out" && up.length > 0) to = [...up.slice(0, -1), up[up.length - 1] + 1];
    else return;
    edit({ op: "move", path, to }, idOf(to));
  }

  function rename(id: string, title: string) {
    renaming = null;
    const now = siblings(pathOf(id))[pathOf(id).at(-1) ?? 0];
    if (title.trim() && now && title.trim() !== now.title)
      edit({ op: "rename", path: pathOf(id), title }, id);
  }

  /** The chosen bookmark goes to the current page instead. */
  function retarget() {
    if (chosen) edit({ op: "retarget", path: pathOf(chosen), page, top: null }, chosen);
  }

  function keys(e: KeyboardEvent) {
    if (!editable || renaming || !chosen) return;
    if (e.key === "F2") renaming = chosen;
    else if (e.key === "Delete") remove();
    else if (e.altKey && e.key === "ArrowUp") move("up");
    else if (e.altKey && e.key === "ArrowDown") move("down");
    else return;
    e.preventDefault();
  }

  async function showPanel(p: SidePanel) {
    onpanel(p);
    await tick();
  }
</script>

{#snippet tree(items: OutlineItem[], prefix: string, depth: number)}
  <ul role={depth === 0 ? "tree" : "group"}>
    {#each items as item, k (k)}
      {@const id = `${prefix}${k}`}
      {@const open = expanded.has(id)}
      <li
        role="treeitem"
        aria-expanded={item.children.length ? open : undefined}
        aria-selected={id === currentBookmark}
      >
        <div
          class="row"
          class:current={id === currentBookmark}
          style:padding-inline-start="{depth * 14 + 4}px"
        >
          {#if item.children.length}
            <button
              class="twisty"
              aria-label={open ? t("side.collapse") : t("side.expand")}
              onclick={() => toggle(id)}
            >
              <Icon name={open ? "chevron" : "chevronRight"} size={14} />
            </button>
          {:else}
            <span class="twisty"></span>
          {/if}
          {#if renaming === id}
            <!-- svelte-ignore a11y_autofocus -->
            <input
              class="rename"
              dir="auto"
              value={item.title}
              aria-label={t("bm.rename")}
              autofocus
              onfocus={(e) => e.currentTarget.select()}
              onkeydown={(e) => {
                e.stopPropagation();
                if (e.key === "Enter") rename(id, e.currentTarget.value);
                else if (e.key === "Escape") renaming = null;
              }}
              onblur={(e) => rename(id, e.currentTarget.value)}
            />
          {:else}
            <button
              class="title"
              class:chosen={editable && chosen === id}
              dir="auto"
              disabled={!item.target && !editable}
              title={item.target?.kind === "uri" ? item.target.uri : item.title}
              onclick={() => {
                chosen = id;
                if (item.target) viewer.follow(item.target);
              }}
              ondblclick={() => editable && (renaming = id)}
            >
              {item.title || "(untitled)"}
            </button>
          {/if}
        </div>
        {#if open}
          {@render tree(item.children, `${id}.`, depth + 1)}
        {/if}
      </li>
    {/each}
  </ul>
{/snippet}

<aside class="sidebar" aria-label={t("side.label")}>
  <div class="tabs" role="tablist">
    {#each tabList as [id, icon, name] (id)}
      <button
        role="tab"
        aria-selected={panel === id}
        aria-label={name}
        title={name}
        onclick={() => showPanel(id)}
      >
        <Icon name={icon} size={16} />
        {#if panel === id}<span>{name}</span>{/if}
      </button>
    {/each}
  </div>

  {#if panel === "pages"}
    <div
      class="thumbs"
      bind:this={list}
      bind:clientHeight={listHeight}
      onscroll={(e) => (scrollTop = e.currentTarget.scrollTop)}
      onwheel={() => (userScrolledAt = performance.now())}
      role="listbox"
      aria-label={t("side.pages")}
    >
      <div style:height="{total}px" style:position="relative">
        {#each visible as i (i)}
          <button
            class="thumb"
            class:current={i === page}
            role="option"
            aria-selected={i === page}
            style:top="{offsets[i]}px"
            onclick={() => viewer.navigate(i)}
            title={t("side.page", { n: i + 1 })}
          >
            <span class="img" style:width="{THUMB_W}px" style:height="{heights[i] - LABEL_H - PAD}px">
              {#if urls.get(i)}<img src={urls.get(i)} alt="" draggable="false" />{/if}
            </span>
            <span class="label">{i + 1}</span>
          </button>
        {/each}
      </div>
    </div>
  {:else if panel === "changes" && compare}
    {#await import("./ComparePanel.svelte") then m}<m.default {...compare} />{/await}
  {:else if panel === "a11y" && a11y}
    {#await import("./A11yPanel.svelte") then m}
      <m.default
        report={a11y.report}
        checking={a11y.checking}
        {editable}
        defaultTitle={a11y.defaultTitle}
        onrefresh={ona11yrefresh}
        onreport={ona11yreport}
        onfixlang={ona11yfixlang}
        onfixtitle={ona11yfixtitle}
        ongoto={(p) => viewer.navigate(p)}
        onclose={ona11yclose}
      />
    {/await}
  {:else if panel === "pdfa" && pdfa}
    {#await import("./PdfaPanel.svelte") then m}
      <m.default
        level={pdfa.level}
        report={pdfa.report}
        checking={pdfa.checking}
        oncheck={onpdfacheck}
        ongoto={(p) => viewer.navigate(p)}
        onclose={onpdfaclose}
      />
    {/await}
  {:else if panel === "audit" && audit}
    {#await import("./AuditPanel.svelte") then m}
      <m.default
        report={audit.report}
        checking={audit.checking}
        onrefresh={onauditrefresh}
        ongoto={onauditgoto}
        onapplyredact={onauditapply}
        onclose={onauditclose}
      />
    {/await}
  {:else if panel === "signatures"}
    {#await import("./SignaturesPanel.svelte") then m}
      <m.default
        list={certSigs}
        {editable}
        onrefresh={onrefreshsigs}
        onsign={oncertsign}
        ongoto={(p) => viewer.navigate(p)}
      />
    {/await}
  {:else if panel === "comments"}
    {#if editable}
      <div class="bmbar" role="toolbar" aria-label={t("side.comments")}>
        <button type="button" onclick={onimportdata} title={t("xdata.commentsImportTitle")}>
          <Icon name="open" size={14} />{t("xdata.commentsImport")}
        </button>
        <button type="button" onclick={onexportcomments} title={t("xdata.commentsExportTitle")}>
          <Icon name="exportText" size={14} />{t("xdata.commentsExport")}
        </button>
      </div>
    {/if}
    <div class="comments">
      {#if comments === null}
        <p class="note">{t("side.loading")}</p>
      {:else if comments.length === 0}
        <EmptyState icon="comment" title={t("empty.comments")} text={t("empty.commentsHint")} />
      {:else}
        <ul>
          {#each comments as c (c.id)}
            <li>
              <button class="comment" class:current={c.id === selected} onclick={() => oncomment(c)}>
                <span class="c-head">
                  <span class="dot" style:background={css(c.color)}></span>
                  <span class="c-kind">
                    {c.measure
                      ? t(`measure.${c.measure}` as "measure.area")
                      : t(`kind.${c.kind}` as "kind.other")}
                  </span>
                  <span class="c-page">{t("side.page", { n: c.page + 1 })}</span>
                </span>
                {#if c.contents}<span class="c-text" dir="auto">{c.contents}</span>{/if}
                {#if c.author || c.modified}
                  <span class="c-meta" dir="auto">
                    {c.author}{c.author && c.modified ? " · " : ""}{when(c.modified)}
                  </span>
                {/if}
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  {:else}
    {#if editable}
      <div class="bmbar" role="toolbar" aria-label={t("bm.tools")}>
        <button onclick={add} title={t("bm.add")} aria-label={t("bm.add")}>
          <Icon name="bookmarkAdd" size={16} />
        </button>
        <button
          disabled={!chosen}
          onclick={() => chosen && (renaming = chosen)}
          title={t("bm.rename")}
          aria-label={t("bm.rename")}
        >
          <Icon name="rename" size={16} />
        </button>
        <button disabled={!chosen} onclick={retarget} title={t("bm.here")} aria-label={t("bm.here")}>
          <Icon name="target" size={16} />
        </button>
        <button disabled={!chosen} onclick={() => move("up")} title={t("bm.up")} aria-label={t("bm.up")}>
          <Icon name="arrowUp" size={16} />
        </button>
        <button
          disabled={!chosen}
          onclick={() => move("down")}
          title={t("bm.down")}
          aria-label={t("bm.down")}
        >
          <Icon name="arrowDown" size={16} />
        </button>
        <button disabled={!chosen} onclick={() => move("in")} title={t("bm.in")} aria-label={t("bm.in")}>
          <Icon name="indentMore" size={16} />
        </button>
        <button disabled={!chosen} onclick={() => move("out")} title={t("bm.out")} aria-label={t("bm.out")}>
          <Icon name="indentLess" size={16} />
        </button>
        <button disabled={!chosen} onclick={remove} title={t("bm.delete")} aria-label={t("bm.delete")}>
          <Icon name="delete" size={16} />
        </button>
      </div>
    {/if}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="bookmarks" onkeydown={keys}>
      {#if outline === null}
        <p class="note">{t("side.loading")}</p>
      {:else if outline.length === 0}
        <EmptyState
          icon="bookmarkAdd"
          title={t("empty.bookmarks")}
          text={editable ? t("empty.bookmarksHint") : t("side.noBookmarks")}
        />
      {:else}
        {@render tree(outline, "", 0)}
      {/if}
    </div>
  {/if}
</aside>

<style>
  .sidebar {
    display: flex;
    flex-direction: column;
    width: 200px;
    min-width: 200px;
    background: var(--bar);
    border-inline-end: 1px solid var(--edge);
    min-height: 0;
  }
  /* A segmented control: three equal parts in one rounded track. */
  .tabs {
    display: flex;
    gap: 2px;
    margin: 8px;
    padding: 3px;
    border-radius: var(--r-panel);
    background: var(--hover);
  }
  /* Icons; the open panel's tab also shows its name and takes the room. */
  .tabs button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    flex: 0 0 28px;
    min-width: 0;
    padding: 4px;
    border: 0;
    border-radius: var(--r-control);
    background: transparent;
    color: var(--muted);
    font: inherit;
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tabs button:hover {
    color: var(--text);
  }
  .tabs button[aria-selected="true"] {
    flex: 1 1 auto;
    background: var(--raised);
    color: var(--text);
    font-weight: 700;
    box-shadow: 0 0 0 1px var(--edge);
  }
  .thumbs,
  .comments,
  .bookmarks {
    flex: 1;
    overflow: auto;
    min-height: 0;
  }
  .thumb {
    position: absolute;
    left: 0;
    right: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: 8px 0 0;
    background: none;
    border: 0;
    color: var(--muted);
    font: inherit;
    cursor: pointer;
  }
  .thumb .img {
    display: block;
    background: #fff;
    box-shadow: var(--page-elev);
    outline: 2px solid transparent;
    outline-offset: 2px;
  }
  .thumb img {
    display: block;
    width: 100%;
    height: 100%;
  }
  .thumb:hover .img {
    outline-color: var(--border);
  }
  /* The current page: an accent ring with a soft halo, its number in an
     accent pill. */
  .thumb.current .img {
    outline-color: var(--accent);
    box-shadow:
      var(--page-elev),
      0 0 0 6px var(--accent-soft);
  }
  .thumb.current .label {
    padding: 0 7px;
    border-radius: 9px;
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 700;
  }
  .thumb:focus-visible .img {
    outline-color: var(--accent);
  }
  .bmbar {
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
    padding: 4px 8px;
    border-bottom: 1px solid var(--border);
  }
  .bmbar button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    min-width: 28px;
    height: 26px;
    padding: 0 6px;
    border: 1px solid transparent;
    border-radius: var(--r-control);
    background: none;
    color: var(--text);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .bmbar button:hover:not(:disabled) {
    background: var(--hover);
  }
  .bmbar button:disabled {
    color: var(--muted);
    cursor: default;
  }
  .title.chosen {
    outline: 1.5px solid var(--accent);
    border-radius: var(--r-control);
  }
  .rename {
    flex: 1;
    min-width: 0;
    padding: 2px 4px;
    border: 1px solid var(--accent);
    border-radius: var(--r-control);
    background: var(--ribbon);
    color: var(--text);
    font: inherit;
  }
  .bookmarks ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .bookmarks > ul {
    padding: 8px 0;
  }
  .row {
    display: flex;
    align-items: flex-start;
    gap: 2px;
    padding-inline-end: 8px;
  }
  .row.current {
    background: var(--selected);
  }
  .twisty {
    flex: none;
    width: 18px;
    padding: 4px 0;
    background: none;
    border: 0;
    color: var(--muted);
    font: inherit;
    cursor: pointer;
  }
  .title {
    flex: 1;
    min-width: 0;
    padding: 4px 2px;
    background: none;
    border: 0;
    color: var(--text);
    font: inherit;
    text-align: start;
    cursor: pointer;
    overflow-wrap: anywhere;
  }
  .title:hover:not(:disabled) {
    text-decoration: underline;
  }
  .title:disabled {
    color: var(--muted);
    cursor: default;
  }
  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .comments ul {
    list-style: none;
    margin: 0;
    padding: 4px 0;
  }
  .comment {
    display: grid;
    gap: 2px;
    width: 100%;
    padding: 8px 8px;
    background: none;
    border: 0;
    color: var(--text);
    font: inherit;
    text-align: start;
    cursor: pointer;
  }
  .comment:hover {
    background: var(--control-hover);
  }
  .comment.current {
    background: var(--selected);
  }
  .c-head {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .dot {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    border: 1px solid var(--border);
    flex: none;
  }
  .c-kind {
    font-weight: 600;
    flex: 1;
  }
  .c-page,
  .c-meta {
    color: var(--muted);
    font-size: 12px;
  }
  .c-text {
    overflow-wrap: anywhere;
    white-space: pre-wrap;
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .note {
    padding: 12px;
    color: var(--muted);
  }
</style>
