<script lang="ts">
  // The ribbon's contextual commands: the Format tab for what is chosen
  // (page items, a paragraph, an object, a link), and the chosen
  // annotation's or drawing tool's look.
  import ColorPick from "./ColorPick.svelte";
  import Icon from "./Icon.svelte";
  import ItemBar from "./ItemBar.svelte";
  import ParaBar from "./ParaBar.svelte";
  import type {
    AnnotView,
    EditTarget,
    ItemView,
    LinkView,
    ObjectView,
    ParagraphView,
    TextStyle,
  } from "./api";
  import { t, type Key } from "./i18n.svelte";
  import { DRAW_COLORS, DRAW_NAMES, STAMP_WORDS, type RibbonTab } from "./ribbontools";
  import { isMarkTool, type Tool, type Viewer } from "./viewer";

  /** What the Format commands do. */
  export interface FormatActions {
    itemStyle(st: Partial<TextStyle>): void;
    editTable(item: ItemView): void;
    replaceObject(): void;
    retargetLink(target: EditTarget): void;
    pickWidth(w: number): void;
    /** The drawing tool's or chosen annotation's colour. */
    pickColor(rgb: number[]): void;
    toggleFill(): void;
    pickTextSize(size: number): void;
    editNote(a: AnnotView): void;
    deleteSelected(): void;
  }

  interface Props {
    viewer: Viewer;
    ribbon: RibbonTab;
    selItems: ItemView[];
    editPara: ParagraphView | null;
    editObj: { page: number; obj: ObjectView } | null;
    editLink: { page: number; obj: LinkView } | null;
    linkKind: "page" | "uri";
    fonts: [string, boolean][];
    tool: Tool;
    /** The tool adds page items. */
    itemTool: boolean;
    selAnnot: AnnotView | null;
    currentColor: number[];
    drawWidth: number;
    drawFill: boolean;
    textSize: number;
    stampWord: string;
    act: FormatActions;
  }
  let {
    viewer,
    ribbon,
    selItems,
    editPara,
    editObj,
    editLink,
    linkKind = $bindable(),
    fonts,
    tool,
    itemTool,
    selAnnot,
    currentColor,
    drawWidth,
    drawFill,
    textSize,
    stampWord = $bindable(),
    act,
  }: Props = $props();
  // The chosen annotation's options, as one named group after the tab's
  // commands, on every tab. A tool's own options show only on the Comment
  // tab, where its tools are, so other tabs keep their labels; the status
  // bar names the tool everywhere.
  const opts = $derived(
    !!selAnnot ||
      (ribbon === "comment" &&
        !["select", "snip", "redact", "etext", "eobj", "elink", "certsign"].includes(tool) &&
        !isMarkTool(tool) &&
        !itemTool),
  );
</script>

<!-- Format: the chosen page items -->
{#if selItems.length}
  <div class="panel" data-tab="format" hidden={ribbon !== "format"}>
    <ItemBar
      items={selItems}
      layer={viewer.items}
      {fonts}
      onstyle={(st) => act.itemStyle(st)}
      onedittable={(it) => act.editTable(it)}
    />
  </div>
{:else if editPara}
  <div class="panel" data-tab="format" hidden={ribbon !== "format"}>
    <ParaBar para={editPara} edits={viewer.textEdits} {fonts} />
  </div>
{:else if editObj}
  <div class="panel" data-tab="format" hidden={ribbon !== "format"}>
    <span class="objbar" role="group" aria-label={t("eobj.bar")}>
      <span class="ctx-kind">{t(`eobj.kind.${editObj.obj.kind}` as Key)}</span>
      {#if editObj.obj.kind === "image"}
        <button onclick={() => act.replaceObject()}>
          <Icon name="pictures" /><span class="lbl">{t("eobj.replace")}</span>
        </button>
      {/if}
      <button onclick={() => viewer.objEdits.remove()}>
        <Icon name="delete" /><span class="lbl">{t("eobj.delete")}</span>
      </button>
      <span class="ctx-hint">{t("eobj.hint")}</span>
    </span>
  </div>
{:else if editLink}
  {@const target = editLink.obj.target}
  <div class="panel" data-tab="format" hidden={ribbon !== "format"}>
    <span class="objbar" role="group" aria-label={t("elink.bar")}>
      <span class="ctx-kind">{t("elink.bar")}</span>
      <select bind:value={linkKind} aria-label={t("elink.bar")}>
        <option value="page">{t("elink.page")}</option>
        <option value="uri">{t("elink.web")}</option>
      </select>
      {#if linkKind === "page"}
        <input
          class="linkpage"
          type="number"
          min="1"
          max={viewer.info.page_count}
          value={target.type === "page" ? target.page + 1 : ""}
          title={t("elink.pageNo")}
          aria-label={t("elink.pageNo")}
          onchange={(e) => {
            const n = Math.round(Number(e.currentTarget.value));
            if (n >= 1 && n <= viewer.info.page_count)
              act.retargetLink({ type: "page", page: n - 1, top: null });
          }}
        />
      {:else}
        <input
          class="linkuri"
          type="url"
          placeholder={t("elink.uri")}
          value={target.type === "uri" ? target.uri : ""}
          aria-label={t("elink.web")}
          onchange={(e) => {
            const u = e.currentTarget.value.trim();
            if (u) act.retargetLink({ type: "uri", uri: u });
          }}
        />
      {/if}
      <button onclick={() => viewer.linkEdits.remove()}>
        <Icon name="delete" /><span class="lbl">{t("eobj.delete")}</span>
      </button>
      <span class="ctx-hint">{t("elink.hint")}</span>
    </span>
  </div>
{/if}
{#if opts}
  <span class="sep"></span>
  <div class="grp topts" role="group" aria-label={t("grp.toolOpts")}>
    <div class="cmds">
      {#if !selAnnot || !["highlight", "underline", "strikeout", "squiggly"].includes(selAnnot.kind)}
        <ColorPick
          kind="stroke"
          colors={DRAW_COLORS}
          names={DRAW_NAMES.map((k) => t(k))}
          value={currentColor}
          label={t("ctx.color")}
          onpick={(c) => c && act.pickColor(c)}
        />
      {/if}
      {#if selAnnot}
        <span class="ctx-kind">
          {selAnnot.measure
            ? t(`measure.${selAnnot.measure}` as "measure.area")
            : t(`kind.${selAnnot.kind}` as "kind.other")}{#if selAnnot.author}<span class="ctx-by" dir="auto">
              · {selAnnot.author}
            </span>{/if}
        </span>
      {/if}
      {#if (!selAnnot && tool !== "select" && tool !== "snip" && tool !== "redact" && tool !== "etext" && tool !== "eobj" && tool !== "elink" && !itemTool) || (selAnnot && ["ink", "line", "square", "circle"].includes(selAnnot.kind))}
        <label class="ctx-width">
          {t("ctx.width")}
          <select
            value={String(selAnnot ? selAnnot.width : drawWidth)}
            onchange={(e) => act.pickWidth(Number(e.currentTarget.value))}
          >
            {#each [0.5, 1, 2, 3, 5, 8] as w (w)}<option value={String(w)}>
                {t("unit.pt", { n: w })}
              </option>{/each}
          </select>
        </label>
      {/if}
      {#if (!selAnnot && (tool === "square" || tool === "circle")) || (selAnnot && (selAnnot.kind === "square" || selAnnot.kind === "circle"))}
        <button
          class:active={selAnnot ? !!selAnnot.fill : drawFill}
          aria-pressed={selAnnot ? !!selAnnot.fill : drawFill}
          onclick={() => act.toggleFill()}
        >
          {t("ctx.fill")}
        </button>
      {/if}
      {#if (!selAnnot && (tool === "text" || tool === "stamp")) || (selAnnot && (selAnnot.kind === "freetext" || (selAnnot.kind === "stamp" && selAnnot.label)))}
        <label class="ctx-width">
          {t("ctx.size")}
          <select
            value={String(selAnnot ? selAnnot.font_size : textSize)}
            onchange={(e) => act.pickTextSize(Number(e.currentTarget.value))}
          >
            {#each [8, 10, 12, 14, 18, 24, 32, 48] as sz (sz)}<option value={String(sz)}>
                {t("unit.pt", { n: sz })}
              </option>{/each}
          </select>
        </label>
      {/if}
      {#if !selAnnot && tool === "stamp"}
        <label class="ctx-width">
          {t("ctx.stampWord")}
          <select bind:value={stampWord}>
            {#each STAMP_WORDS as w (w)}<option value={w}>{w}</option>{/each}
          </select>
        </label>
      {/if}
      {#if selAnnot}
        {@const a = selAnnot}
        <button onclick={() => act.editNote(a)}>
          {a.kind === "freetext" ? t("ctx.text") : t("ctx.note")}
        </button>
        <button onclick={() => act.deleteSelected()} title={t("ctx.deleteTitle")}>{t("ctx.delete")}</button>
      {/if}
    </div>
    <span class="gname" aria-hidden="true">{t("grp.toolOpts")}</span>
  </div>
{/if}

<style>
  /* Panels, groups and flat buttons look as on the ribbon (app.css). */
  .sep {
    flex: none;
    width: 1px;
    height: 26px;
    margin-inline: 6px;
    background: var(--line-soft);
  }
  .ctx-hint {
    color: var(--muted);
  }
  .ctx-kind {
    font-weight: 600;
  }
  .ctx-by {
    font-weight: 400;
    color: var(--muted);
  }
  .ctx-width {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--muted);
  }
  .objbar {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .objbar select,
  .objbar input {
    height: 30px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: var(--r-panel);
    background: var(--ribbon);
    color: var(--text);
    font: inherit;
  }
  .linkpage {
    width: 5em;
  }
  .linkuri {
    width: 22em;
  }
</style>
