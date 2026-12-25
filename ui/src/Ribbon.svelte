<script lang="ts">
  // The ribbon: its tabs, then the chosen tab's commands on one bar. Every
  // panel stays in the page, hidden, so UI tests can click any command; the
  // Comment panel comes before Insert so annotation tools are found first.
  import ColorPick from "./ColorPick.svelte";
  import FormatBar, { type FormatActions } from "./FormatBar.svelte";
  import Icon from "./Icon.svelte";
  import type { AnnotView, ItemView, LinkView, MarkupKind, ObjectView, ParagraphView } from "./api";
  import { lang, t, type Key } from "./i18n.svelte";
  import { fitRibbon } from "./ribbonfit";
  import {
    isItemTool,
    ITEM_TOOLS,
    MARKUP_COLORS,
    MEASURE_TOOLS,
    MODES,
    RIBBON_TABS,
    TOOLS,
    type RibbonTab,
    EDIT_TOOLS,
    TEXT_MARKS,
  } from "./ribbontools";
  import type { Tab } from "./tabs";
  import type { FitMode, Tool, ViewMode, Viewer } from "./viewer";

  /** What the ribbon's commands do. */
  export interface RibbonActions extends FormatActions {
    /** True when the document cannot be marked up (a Word tab says so). */
    refuse(): boolean;
    toggleRibbon(): void;
    openPalette(): void;
    setOrganize(on: boolean, page?: number): void;
    openPrint(): void;
    toggleSidebar(): void;
    setTool(t: Tool): void;
    openFind(): void;
    pickMarkupColor(rgb: number[]): void;
    markup(kind: MarkupKind): void;
    openOcr(): void;
    openFile(): void;
    save(): void;
    saveAs(): void;
    openScale(): void;
    chooseSignature(png: string): void;
    forgetSignature(png: string): void;
    newSignature(): void;
    flatten(): void;
    protect(): void;
    certSign(): void;
    signaturesPanel(): void;
    redactApply(): void;
    audit(): void;
    properties(): void;
    clean(): void;
    compress(): void;
    compare(): void;
    pdfa(): void;
    a11y(): void;
    exportPages(): void;
    dataExport(): void;
    importData(): void;
  }

  interface Props {
    viewer: Viewer;
    active: Tab;
    ribbon: RibbonTab;
    /** The reader changed tab: panels may animate in (never as a document opens). */
    ribbonSwitched: boolean;
    ribbonSingle: boolean;
    sidebarOpen: boolean;
    tool: Tool;
    hasSel: boolean;
    markupColor: number[];
    /** The colour the swatches show as chosen. */
    currentColor: number[];
    fit: FitMode;
    mode: ViewMode;
    rtl: boolean;
    canBack: boolean;
    canForward: boolean;
    ocrInstalled: boolean;
    signatures: string[];
    page: number;
    selItems: ItemView[];
    editPara: ParagraphView | null;
    editObj: { page: number; obj: ObjectView } | null;
    editLink: { page: number; obj: LinkView } | null;
    linkKind: "page" | "uri";
    fonts: [string, boolean][];
    selAnnot: AnnotView | null;
    drawWidth: number;
    drawFill: boolean;
    textSize: number;
    stampWord: string;
    act: RibbonActions;
  }
  let {
    viewer,
    active,
    ribbon = $bindable(),
    ribbonSwitched = $bindable(),
    ribbonSingle,
    sidebarOpen,
    tool,
    hasSel,
    markupColor,
    currentColor,
    fit,
    mode,
    rtl,
    canBack,
    canForward,
    ocrInstalled,
    signatures,
    page,
    selItems,
    editPara,
    editObj,
    editLink,
    linkKind = $bindable(),
    fonts,
    selAnnot,
    drawWidth,
    drawFill,
    textSize,
    stampWord = $bindable(),
    act,
  }: Props = $props();

  let signMenu = $state(false);
  // The mark-up colour button shows a chosen highlight's colour, else the next mark-up's.
  const markShown = $derived(
    selAnnot && ["highlight", "underline", "strikeout", "squiggly"].includes(selAnnot.kind)
      ? selAnnot.color
      : markupColor,
  );
  // The mark-up colours and black, with their names.
  const MARK_RGB = MARKUP_COLORS.map((c) => c.rgb).concat([[0, 0, 0]]);
  const MARK_NAMES: Key[] = [
    "color.yellow",
    "color.green",
    "color.blue",
    "color.pink",
    "color.red",
    "color.black",
  ];
  // Back and forward point the other way in a right-to-left interface.
  const rtlUi = $derived(lang() === "ar");

  /** A mark-up command marks the selection, or with none turns its sticky tool on or off. */
  function mark(kind: MarkupKind) {
    if (hasSel) act.markup(kind);
    else act.setTool(tool === kind ? "select" : kind);
  }

  /** Arrow keys, Home and End move between the ribbon's tabs (reversed right to left). */
  function ribbonKey(e: KeyboardEvent) {
    const list = [...(e.currentTarget as HTMLElement).querySelectorAll<HTMLButtonElement>("[role=tab]")];
    const at = list.indexOf(document.activeElement as HTMLButtonElement);
    if (at < 0) return;
    const dirRtl = document.documentElement.dir === "rtl";
    const step = { ArrowRight: dirRtl ? -1 : 1, ArrowLeft: dirRtl ? 1 : -1 }[e.key];
    let to = -1;
    if (step) to = (at + step + list.length) % list.length;
    else if (e.key === "Home") to = 0;
    else if (e.key === "End") to = list.length - 1;
    if (to < 0) return;
    e.preventDefault();
    e.stopPropagation();
    list[to].focus();
    list[to].click();
  }
</script>

<!-- A large command: its icon, label and title (i18n keys). -->
{#snippet big(icon: string, label: Key, title: Key, run: () => void)}
  <button class="big" onclick={() => run()} title={t(title)}><Icon name={icon} />{t(label)}</button>
{/snippet}

<!-- A small command for a two-row stack: its icon, label and title (i18n keys). -->
{#snippet small(icon: string, label: Key, title: Key, run: () => void, disabled = false)}
  <button class="sm" onclick={() => run()} {disabled} title={t(title)}>
    <Icon name={icon} size={16} /><span class="lbl">{t(label)}</span>
  </button>
{/snippet}

<!-- A tool as a small command; icon only when it has no label. -->
{#snippet smallTool(id: Tool, icon: string, label: Key | null, title: Key)}
  <button
    class="sm"
    class:ic={!label}
    class:active={tool === id}
    aria-pressed={tool === id}
    title={t(title)}
    aria-label={t(title)}
    onclick={() => act.setTool(id)}
  >
    <Icon name={icon} size={16} />{#if label}<span class="lbl">{t(label)}</span>{/if}
  </button>
{/snippet}

<!-- Text mark-up: highlight, underline, strike-through, squiggly; labelled or icons only. -->
{#snippet markTools(labelled: boolean)}
  <button
    class="sm"
    class:ic={!labelled}
    class:active={tool === "highlight"}
    aria-pressed={tool === "highlight"}
    onclick={() => mark("highlight")}
    title={t("mark.highlight")}
    aria-label={t("mark.highlight")}
  >
    <span
      class="mk hl"
      aria-hidden="true"
      style:background={`rgb(${markupColor.map((c) => Math.round(c * 255)).join(" ")})`}
    >
      A
    </span>{#if labelled}<span class="lbl">{t("mark.highlight")}</span>{/if}
  </button>
  {#each TEXT_MARKS as [kind, cls] (kind)}
    <button
      class="sm"
      class:ic={!labelled}
      class:active={tool === kind}
      aria-pressed={tool === kind}
      onclick={() => mark(kind)}
      title={t(`mark.${kind}`)}
      aria-label={t(`mark.${kind}`)}
    >
      <span class="mk {cls}" aria-hidden="true">A</span>{#if labelled}<span class="lbl">
          {t(`mark.${kind}`)}
        </span>{/if}
    </button>
  {/each}
{/snippet}

<!-- The ribbon: its tabs, then the chosen tab's commands on a card. -->
<div class="ribbon">
  <div class="rtabs" role="tablist" aria-label={t("rib.tabs")} tabindex="-1" onkeydown={ribbonKey}>
    {#each RIBBON_TABS as id (id)}
      {#if id !== "format" || selItems.length || editPara || editObj || editLink}
        <button
          class="rtab"
          data-tab={id}
          class:on={ribbon === id && !active.organize}
          class:contextual={id === "format"}
          role="tab"
          aria-selected={ribbon === id && !active.organize}
          tabindex={ribbon === id ? 0 : -1}
          onclick={() => {
            if (active.organize) act.setOrganize(false, page);
            ribbonSwitched = true;
            ribbon = id;
          }}
          ondblclick={() => act.toggleRibbon()}
        >
          {t(`rib.${id}` as "rib.home")}
        </button>
      {/if}
    {/each}
    {#if active.organize}
      <!-- The page grid's own bar stands in for the commands. -->
      <button class="rtab contextual on" role="tab" aria-selected="true" tabindex="0">
        {t("org.label")}
      </button>
    {/if}
    <span class="grow"></span>
    <button class="rtool cmdk" onclick={() => act.openPalette()} title={t("pal.openTitle")}>
      <Icon name="find" size={15} /><span class="rtool-label">{t("pal.open")}</span><kbd class="kcap">
        Ctrl K
      </kbd>
    </button>
    <button
      class="rtool"
      aria-pressed={ribbonSingle}
      onclick={() => act.toggleRibbon()}
      title={t("rib.singleTitle")}
      aria-label={t("rib.single")}
    >
      <Icon name="collapse" size={16} />
    </button>
  </div>
  <div
    class="ctxbar"
    use:fitRibbon
    class:switched={ribbonSwitched}
    role="toolbar"
    aria-label={t("ctx.label")}
    hidden={active.organize}
  >
    {#if !active.organize}
      <!-- Home -->
      <div class="panel" data-tab="home" hidden={ribbon !== "home"}>
        <div class="grp" role="group" aria-label={t("grp.organise")}>
          <div class="cmds stack">
            <button class="sm" onclick={() => act.setOrganize(true)} title={t("org.openTitle")}>
              <Icon name="pages" size={16} /><span class="lbl">{t("org.open")}</span>
            </button>
            <button
              class="sm"
              class:active={sidebarOpen}
              aria-pressed={sidebarOpen}
              onclick={() => act.toggleSidebar()}
              title={t("bar.panelTitle")}
            >
              <Icon name="panel" size={16} /><span class="lbl">{t("bar.panel")}</span>
            </button>
          </div>
          <span class="gname" aria-hidden="true">{t("grp.organise")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.edit")}>
          <div class="cmds">
            {#each EDIT_TOOLS as [tl, icon, label] (tl)}
              <button
                class="big"
                class:active={tool === tl}
                aria-pressed={tool === tl}
                title={t(`tool.${tl}` as Key)}
                aria-label={t(`tool.${tl}` as Key)}
                onclick={() => act.setTool(tl)}
              >
                <Icon name={icon} /><span class="lbl">{t(label)}</span>
              </button>
            {/each}
            {@render big("find", "rib.find", "rib.findTitle", act.openFind)}
          </div>
          <span class="gname" aria-hidden="true">{t("grp.edit")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.markup")}>
          <div class="cmds">
            <ColorPick
              kind="mark"
              colors={MARK_RGB}
              names={MARK_NAMES.map((k) => t(k))}
              value={markShown}
              label={t("mark.color")}
              onpick={(c) => c && act.pickMarkupColor(c)}
            />
            <div class="stack">
              {@render markTools(true)}
            </div>
          </div>
          <span class="gname" aria-hidden="true">{t("grp.markup")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.file")}>
          <div class="cmds">
            <div class="stack">
              {@render small("open", "rib.open", "app.openTitle", act.openFile)}
              {@render small("saveAs", "rib.saveAs", "save.asTitle", act.saveAs)}
            </div>
            <button
              class="big"
              onclick={() => act.save()}
              disabled={!active.dirty && !editPara}
              title={t("save.saveTitle")}
            >
              <Icon name="save" />{t("save.save")}
            </button>
            {@render big("print", "bar.print", "bar.printTitle", act.openPrint)}
          </div>
          <span class="gname" aria-hidden="true">{t("grp.file")}</span>
        </div>
      </div>
      <!-- Comment: annotations -->
      <div class="panel" data-tab="comment" hidden={ribbon !== "comment"}>
        <div class="grp" role="group" aria-label={t("grp.markup")}>
          <div class="cmds">
            <ColorPick
              kind="mark"
              colors={MARK_RGB}
              names={MARK_NAMES.map((k) => t(k))}
              value={markShown}
              label={t("mark.color")}
              onpick={(c) => c && act.pickMarkupColor(c)}
            />
            <div class="stack">
              {@render markTools(false)}
            </div>
          </div>
          <span class="gname" aria-hidden="true">{t("grp.markup")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.annotate")}>
          <div class="cmds">
            {#each TOOLS.slice(0, 4) as [id, icon, label] (id)}
              <button
                class="big"
                class:active={tool === id}
                aria-pressed={tool === id}
                title={t(`tool.${id}` as "tool.select")}
                aria-label={t(`tool.${id}` as "tool.select")}
                onclick={() => act.setTool(id as Tool)}
              >
                <Icon name={icon} />{#if label}<span class="lbl">{t(label)}</span>{/if}
              </button>
            {/each}
            <div class="stack">
              {#each TOOLS.slice(4, 6) as [id, icon, label] (id)}
                {@render smallTool(id, icon, label, `tool.${id}` as Key)}
              {/each}
            </div>
          </div>
          <span class="gname" aria-hidden="true">{t("grp.annotate")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.draw")}>
          <div class="cmds">
            {#each TOOLS.slice(6, 7) as [id, icon, label] (id)}
              <button
                class="big"
                class:active={tool === id}
                aria-pressed={tool === id}
                title={t(`tool.${id}` as "tool.select")}
                aria-label={t(`tool.${id}` as "tool.select")}
                onclick={() => act.setTool(id as Tool)}
              >
                <Icon name={icon} />{#if label}<span class="lbl">{t(label)}</span>{/if}
              </button>
            {/each}
            <div class="stack">
              {#each TOOLS.slice(7) as [id, icon, label] (id)}
                {@render smallTool(id, icon, label, `tool.${id}` as Key)}
              {/each}
            </div>
          </div>
          <span class="gname" aria-hidden="true">{t("grp.draw")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.measure")}>
          <div class="cmds stack">
            {#each MEASURE_TOOLS as [id, icon, label] (id)}
              <button
                class="sm"
                class:active={tool === id}
                aria-pressed={tool === id}
                title={t(`hint.${id}` as "hint.mdist")}
                onclick={() => act.setTool(id)}
              >
                <Icon name={icon} size={16} /><span class="lbl">{t(label)}</span>
              </button>
            {/each}
            <button class="sm" title={t("scale.buttonTitle")} onclick={() => act.openScale()}>
              <Icon name="measureScale" size={16} /><span class="lbl">{t("scale.button")}</span>
            </button>
          </div>
          <span class="gname" aria-hidden="true">{t("grp.measure")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.approve")}>
          <div class="cmds">
            <span class="menu sign">
              <button
                class="big"
                class:active={tool === "sign"}
                aria-pressed={tool === "sign"}
                aria-haspopup="menu"
                aria-expanded={signMenu}
                title={t("sig.menuTitle")}
                onclick={() => {
                  if (act.refuse()) return;
                  if (signatures.length) signMenu = !signMenu;
                  else act.newSignature();
                }}
              >
                <Icon name="sign" />{t("sig.sign")}
              </button>
              {#if signMenu}
                <div class="menu-list" role="menu">
                  {#each signatures as png (png)}
                    <span class="sig-item">
                      <button
                        role="menuitem"
                        class="sig-pick"
                        onclick={() => {
                          signMenu = false;
                          act.chooseSignature(png);
                        }}
                      >
                        <img src={png} alt={t("sig.saved")} />
                      </button>
                      <button
                        class="sig-forget"
                        aria-label={t("sig.forget")}
                        title={t("sig.forget")}
                        onclick={() => act.forgetSignature(png)}
                      >
                        <Icon name="dismiss" size={16} />
                      </button>
                    </span>
                  {/each}
                  <button
                    role="menuitem"
                    onclick={() => {
                      signMenu = false;
                      act.newSignature();
                    }}
                  >
                    {t("sig.new")}
                  </button>
                </div>
              {/if}
            </span>
          </div>
          <span class="gname" aria-hidden="true">{t("grp.approve")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.finish")}>
          <div class="cmds">
            {@render big("flatten", "flat.button", "flat.title", act.flatten)}
          </div>
          <span class="gname" aria-hidden="true">{t("grp.finish")}</span>
        </div>
      </div>
      <!-- Insert: page content -->
      <div class="panel" data-tab="insert" hidden={ribbon !== "insert"}>
        <div class="grp" role="group" aria-label={t("grp.content")}>
          <div class="cmds">
            {#each ITEM_TOOLS.slice(0, 3) as [id, icon, label] (id)}
              <button
                class="big"
                class:active={tool === id}
                aria-pressed={tool === id}
                title={t(`tool.${id}` as "tool.select")}
                aria-label={t(`tool.${id}` as "tool.select")}
                onclick={() => act.setTool(id as Tool)}
              >
                <Icon name={icon} /><span class="lbl">{t(label)}</span>
              </button>
            {/each}
          </div>
          <span class="gname" aria-hidden="true">{t("grp.content")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.shapes")}>
          <div class="cmds">
            {#each ITEM_TOOLS.slice(3) as [id, icon, label] (id)}
              <button
                class="big"
                class:active={tool === id}
                aria-pressed={tool === id}
                title={t(`tool.${id}` as "tool.select")}
                aria-label={t(`tool.${id}` as "tool.select")}
                onclick={() => act.setTool(id as Tool)}
              >
                <Icon name={icon} /><span class="lbl">{t(label)}</span>
              </button>
            {/each}
          </div>
          <span class="gname" aria-hidden="true">{t("grp.shapes")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.navigation")}>
          <div class="cmds">
            <button
              class="big"
              class:active={tool === "elink"}
              aria-pressed={tool === "elink"}
              title={t("tool.elink")}
              aria-label={t("tool.elink")}
              onclick={() => act.setTool("elink")}
            >
              <Icon name="link" /><span class="lbl">{t("rib.elink")}</span>
            </button>
          </div>
          <span class="gname" aria-hidden="true">{t("grp.navigation")}</span>
        </div>
      </div>
      <!-- Document: protect, clean, export -->
      <div class="panel" data-tab="document" hidden={ribbon !== "document"}>
        <div class="grp" role="group" aria-label={t("grp.security")}>
          <div class="cmds">
            {@render big("lock", "prot.button", "prot.buttonTitle", act.protect)}
            <div class="stack">
              {@render small("seal", "csig.button", "csig.buttonTitle", act.certSign)}
              {@render small("sign", "csig.panel", "csig.panelTitle", act.signaturesPanel)}
            </div>
          </div>
          <span class="gname" aria-hidden="true">{t("grp.security")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.redaction")}>
          <div class="cmds stack">
            <button
              class="sm"
              class:active={tool === "redact"}
              aria-pressed={tool === "redact"}
              title={t("tool.redact")}
              onclick={() => act.setTool(tool === "redact" ? "select" : "redact")}
            >
              <Icon name="redact" size={16} /><span class="lbl">{t("redact.mark")}</span>
            </button>
            {@render small("applyRedact", "redact.apply", "redact.applyTitle", act.redactApply)}
            {@render small("find", "audit.button", "audit.buttonTitle", act.audit)}
          </div>
          <span class="gname" aria-hidden="true">{t("grp.redaction")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.prepare")}>
          <div class="cmds stack">
            {@render small("properties", "props.button", "props.buttonTitle", act.properties)}
            {@render small("clean", "clean.button", "clean.buttonTitle", act.clean)}
            {@render small("compress", "compress.button", "compress.buttonTitle", act.compress)}
            {#if ocrInstalled}
              {@render small("ocr", "ocr.button", "ocr.buttonTitle", act.openOcr, !!active.ocr)}
            {/if}
          </div>
          <span class="gname" aria-hidden="true">{t("grp.prepare")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.check")}>
          <div class="cmds">
            {@render big("twoPage", "cmp.button", "cmp.buttonTitle", act.compare)}
            <div class="stack">
              {@render small("archive", "pdfa.button", "pdfa.buttonTitle", act.pdfa)}
              {@render small("accessibility", "a11y.button", "a11y.buttonTitle", act.a11y)}
            </div>
          </div>
          <span class="gname" aria-hidden="true">{t("grp.check")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.output")}>
          <div class="cmds">
            {@render big("exportImage", "export.button", "export.buttonTitle", act.exportPages)}
            <div class="stack">
              {@render small("exportText", "xdata.exportButton", "xdata.exportButtonTitle", act.dataExport)}
              {@render small("open", "xdata.importButton", "xdata.importButtonTitle", act.importData)}
            </div>
          </div>
          <span class="gname" aria-hidden="true">{t("grp.output")}</span>
        </div>
      </div>
      <!-- View -->
      <div class="panel" data-tab="view" hidden={ribbon !== "view"}>
        <div class="grp" role="group" aria-label={t("grp.zoom")}>
          <div class="cmds">
            <button
              class="big"
              class:active={fit === "width"}
              aria-pressed={fit === "width"}
              onclick={() => viewer?.fitWidth()}
              title={t("bar.fitWidthTitle")}
            >
              <Icon name="fitWidth" />{t("bar.fitWidth")}
            </button>
            <button
              class="big"
              class:active={fit === "page"}
              aria-pressed={fit === "page"}
              onclick={() => viewer?.fitPage()}
              title={t("bar.fitPageTitle")}
            >
              <Icon name="fitPage" />{t("bar.fitPage")}
            </button>
          </div>
          <span class="gname" aria-hidden="true">{t("grp.zoom")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.layout")}>
          <div class="cmds">
            {#each MODES as [m, icon, label] (m)}
              <button
                class="big"
                class:active={mode === m}
                aria-pressed={mode === m}
                onclick={() => viewer?.setMode(m)}
                title={t("bar.layout")}
              >
                <Icon name={icon} />{t(label)}
              </button>
            {/each}
            {#if mode === "two-page"}
              <button
                class="big"
                class:active={rtl}
                aria-pressed={rtl}
                onclick={() => viewer?.setRtl(!rtl)}
                title={t("bar.rtlTitle")}
              >
                <Icon name="rtl" />{t("bar.rtl")}
              </button>
            {/if}
          </div>
          <span class="gname" aria-hidden="true">{t("grp.layout")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.rotate")}>
          <div class="cmds">
            <button
              class="big"
              onclick={() => viewer?.rotate(-1)}
              title={t("bar.rotateLeftTitle")}
              aria-label={t("bar.rotateLeft")}
            >
              <Icon name="rotateLeft" /><span class="lbl">{t("bar.rotateLeft")}</span>
            </button>
            <button
              class="big"
              onclick={() => viewer?.rotate(1)}
              title={t("bar.rotateRightTitle")}
              aria-label={t("bar.rotateRight")}
            >
              <Icon name="rotateRight" /><span class="lbl">{t("bar.rotateRight")}</span>
            </button>
          </div>
          <span class="gname" aria-hidden="true">{t("grp.rotate")}</span>
        </div>
        <span class="sep"></span>
        <div class="grp" role="group" aria-label={t("grp.history")}>
          <div class="cmds">
            <button
              disabled={!canBack}
              onclick={() => viewer?.goBack()}
              title={t("bar.backTitle")}
              aria-label={t("bar.back")}
            >
              <Icon name={rtlUi ? "forward" : "back"} />
            </button>
            <button
              disabled={!canForward}
              onclick={() => viewer?.goForward()}
              title={t("bar.forwardTitle")}
              aria-label={t("bar.forward")}
            >
              <Icon name={rtlUi ? "back" : "forward"} />
            </button>
          </div>
          <span class="gname" aria-hidden="true">{t("grp.history")}</span>
        </div>
      </div>
      <FormatBar
        {viewer}
        {ribbon}
        {selItems}
        {editPara}
        {editObj}
        {editLink}
        bind:linkKind
        {fonts}
        {tool}
        itemTool={isItemTool(tool)}
        {selAnnot}
        {currentColor}
        {drawWidth}
        {drawFill}
        {textSize}
        bind:stampWord
        {act}
      />
    {/if}
  </div>
</div>

<style>
  /* The ribbon's shared look (tabs, bar, groups, stacks) is in app.css. */
  .rtool {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    align-self: center;
    height: 28px;
    padding: 0 8px;
    border: 0;
    border-radius: var(--r-control);
    background: transparent;
    color: var(--muted);
    font-size: 12px;
  }
  .rtool:hover {
    background: var(--hover);
    color: var(--text);
  }
  /* The command palette, shown as the search field it is. */
  .rtool.cmdk {
    min-width: 220px;
    padding-inline: 10px 5px;
    background: var(--raised);
    box-shadow: 0 0 0 1px var(--edge);
    font-size: 12.5px;
  }
  .rtool.cmdk:hover {
    background: var(--raised);
    box-shadow: 0 0 0 1px var(--border);
    color: var(--text-2);
  }
  .rtool-label {
    flex: 1;
    text-align: start;
  }
  .kcap {
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--kbd);
    color: var(--muted);
    font: inherit;
    font-size: 10.5px;
  }
  .rtool[aria-pressed="true"] :global(svg) {
    transform: rotate(180deg);
  }
  .marks {
    display: flex;
    gap: 4px;
    padding-inline: 4px;
  }
  .swatch {
    width: 18px;
    height: 18px;
    padding: 0;
    border-radius: 50%;
    border: 2px solid var(--ribbon);
    box-shadow: 0 0 0 1px var(--border);
    transition: transform var(--dur-fast) var(--ease);
  }
  .swatch:hover {
    transform: scale(1.15);
  }
  .swatch.active {
    box-shadow: 0 0 0 2px var(--accent);
  }
  .mk {
    display: inline-block;
    min-width: 16px;
    padding: 0 4px;
    line-height: 18px;
    font-size: 14px;
    font-weight: 600;
  }
  .mk.hl {
    color: #000;
    border-radius: 3px;
  }
  .mk.ul {
    text-decoration: underline;
    text-decoration-thickness: 2px;
    text-decoration-color: var(--hue-blue);
  }
  .mk.so {
    text-decoration: line-through;
    text-decoration-thickness: 1.5px;
  }
  .mk.sq {
    text-decoration: underline wavy;
    text-decoration-color: var(--hue-green);
  }
  .menu {
    position: relative;
  }
  .menu-list {
    position: absolute;
    top: 100%;
    inset-inline-start: 0;
    z-index: 30;
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 220px;
    padding: 8px;
    background: var(--control);
    border: 1px solid var(--border);
    border-radius: var(--r-panel);
    box-shadow: 0 4px 12px var(--popup-shadow);
  }
  .sig-item {
    display: flex;
    gap: 4px;
    align-items: stretch;
  }
  .sig-pick {
    flex: 1;
    background: var(--paper) !important;
    padding: 4px;
  }
  .sig-pick img {
    display: block;
    max-width: 200px;
    max-height: 50px;
    margin: auto;
  }
  .grow {
    flex: 1;
  }
</style>
