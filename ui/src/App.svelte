<script lang="ts">
  import CommandPalette from "./CommandPalette.svelte";
  import SelectionBar from "./SelectionBar.svelte";
  import TitleBar from "./TitleBar.svelte";
  import StatusBar from "./StatusBar.svelte";
  import StartPage from "./StartPage.svelte";
  import Prompts from "./Prompts.svelte";
  import Ribbon, { type RibbonActions } from "./Ribbon.svelte";
  import { type RibbonTab } from "./ribbontools";
  import TipsCard from "./TipsCard.svelte";
  import { onMount, tick, untrack } from "svelte";
  import { agentStart, agentStop, syncTabs } from "./agent";
  import { agentHostFor } from "./agent-host";
  import { DocOps } from "./docops.svelte";
  import { toasts } from "./notices.svelte";
  import { Panels } from "./panels.svelte";
  import { DocumentTab } from "./doctab.svelte";
  import { Organize } from "./organize.svelte";
  import { Saving } from "./saving.svelte";
  import { Scaling } from "./scaling.svelte";
  import ScaleAsk from "./ScaleAsk.svelte";
  import Banners from "./Banners.svelte";
  import { Prefs } from "./prefs.svelte";
  import { Recognition } from "./recognition.svelte";
  import { Opening } from "./opening.svelte";
  import { copySelection } from "./clipboard";
  import { Annotating } from "./annotating.svelte";
  import OrganizeView from "./OrganizeView.svelte";
  import DocTabDialogs from "./DocTabDialogs.svelte";
  import Toasts from "./Toasts.svelte";
  import { fromChanged, fromDocx } from "./editqueue";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    editRedo,
    editUndo,
    userName,
    recoveryRestore,
    recoveryDiscard,
    fontFamilies,
    itemPicture,
    objectSet,
    linkSet,
    bookmarkEdit,
    type ItemView,
    type ObjectView,
    type LinkView,
    type EditTarget,
    type BookmarkOp,
    type ParagraphView,
    type TableData,
    type TextStyle,
    ocrAvailable,
    ocrEnglishAvailable,
    type OcrProgress,
    loadSignatures,
    type AnnotView,
    docxRedo,
    docxUndo,
    startup,
    transports,
    type SearchOptions,
    type Transport,
  } from "./api";
  import type {} from "./writer/writer";
  import WriterBar from "./writer/WriterBar.svelte";
  import { isMarkTool, Viewer, type FitMode, type Tool, type ViewMode } from "./viewer";
  import type { MeasureStatus } from "./measure";
  import { benchNoFile, benchWithFile } from "./bench";
  import Sidebar from "./Sidebar.svelte";
  import { handleKey, type KeyHost } from "./keys";
  import { type Capability, type Tab } from "./tabs";
  import OcrDialog from "./OcrDialog.svelte";
  import TableDialog from "./TableDialog.svelte";
  import SignatureDialog from "./SignatureDialog.svelte";
  import SearchBar from "./SearchBar.svelte";
  import PrintDialog from "./PrintDialog.svelte";
  import SettingsDialog from "./SettingsDialog.svelte";
  import { lang, t } from "./i18n.svelte";
  import { forget, loadRecent, recentFiles, settings, updateSettings, type RecentEntry } from "./recent";

  /** The open documents (`docops.svelte.ts`); the shell shows what they do. */
  const ops = new DocOps({
    onViewerRefresh(_tab, v) {
      page = v.currentPage();
      if (!editingPage) pageInput = String(page + 1);
      fit = v.fit;
      mode = v.mode;
      rtl = v.rtl;
      canBack = v.canGoBack;
      canForward = v.canGoForward;
      // 100% is actual size: 96 CSS px per inch, 72 points per inch.
      zoomPct = Math.round(v.zoom * (72 / 96) * 100);
    },
    onTabActivated(_tab, v) {
      hasSel = v.hasSelection;
      selAnnot = v.selectedAnnot;
      v.tool = tool;
      panels.tabChanged();
    },
    onViewerReplaced() {
      selAnnot = null;
      hasSel = false;
    },
    onSelection(has) {
      hasSel = has;
      // A mark-up tool marks each selection once it is made.
      if (has && isMarkTool(tool) && !ops.viewer?.selecting) ann.markup(tool);
    },
    onAnnotSelect: (a) => (selAnnot = a),
    onAnnotOpen(a) {
      if (a.kind === "note" || a.kind === "freetext") ann.noteEdit = { a, text: a.contents };
    },
    onItemSelection(items) {
      selItems = items;
      if (items.length) loadFonts();
    },
    onParagraph(p) {
      editPara = p;
      if (p) loadFonts();
    },
    onObject: (o) => (editObj = o),
    onLink: (o) => (editLink = o),
    onMeasure: (st) => (measureStatus = st),
    onNoScale: (p) => scaling.open(p, true),
    onCalibrated: (p, from, to) => scaling.calibrated(p, from, to),
    onSnip: (v, p, rect) => void rec.snip(v, p, rect),
    onCertSignBox: (p, rect) => docTab.certBox(p, rect),
    onEditTable: (p, item) => (tableEdit = { page: p, item }),
    onPlace: (tabId, tl, p, rect) => void ann.place(tabId, tl, p, rect),
    onNoText: (tabId, p) => rec.noText(tabId, p),
    onLostText(text) {
      // Never lost silently: on the clipboard, and in the notice until dismissed.
      void navigator.clipboard?.writeText(text).catch(() => {});
      toasts.notice = { text: t("etext.lost"), path: null, sticky: true, copy: text };
    },
    onRestoreOffer: (o) => (restoreOffer = o),
    onScriptAsk: (a) => (scriptAsk = a),
    onScriptAlerts: (a) => (scriptAlerts = [...scriptAlerts, ...a]),
    onScriptPrint: () => openPrint(),
    onOcrOffer: (id) => (rec.ocrOffer = id),
    onAllTabsClosed: () => (recent = recentFiles()),
    onCompareShown: (on) => panels.compareShown(on),
    refreshPanels: (_id, { rewritten }) => panels.changed(rewritten),
    tool: () => tool,
    drawStyle: () => ({
      width: ann.drawWidth,
      fill: ann.drawFill ? ann.drawColor : null,
      color: ann.drawColor,
    }),
    itemDefaults: () => ({
      text: { ...itemText },
      rtl: lang() === "ar",
      stroke: ann.drawColor,
      fill: ann.drawFill ? ann.drawColor : null,
      width: ann.drawWidth,
    }),
    author: () => ann.by(),
    colors: () => ({ markup: ann.markupColor, draw: ann.drawColor }),
    ocrInstalled: () => rec.ocrInstalled,
    loadFonts: () => loadFonts(),
  });
  const edits = ops.queue;
  const panels = new Panels(ops, (t) => setTool(t));
  const saving = new Saving(ops);
  const prefs = new Prefs();
  const rec: Recognition = new Recognition(ops);
  const opening: Opening = new Opening(ops, () => saving.writerFilter());
  const ann: Annotating = new Annotating(ops, {
    selAnnot: () => selAnnot,
    tool: () => tool,
    setTool: (t) => setTool(t),
    edit: (fn) => edit(fn),
  });
  const org = new Organize(ops, {
    open: (p) => opening.open(p),
    setTool: (t) => setTool(t),
    startOcr: (pages, options, skipText) => rec.startOcr(pages, options, skipText),
    ocrOptions: () => rec.ocrOptions,
  });
  const scaling = new Scaling(ops, { tool: () => tool, setTool: (t) => setTool(t) });
  const docTab = new DocumentTab(ops, panels, { setTool: (t) => setTool(t), tool: () => tool });
  const active = $derived(ops.active);
  const viewer = $derived(ops.viewer);
  const writer = $derived(ops.writer);

  // Toolbar state, copied from the active viewer on every update.
  let page = $state(0); // 0-based
  let pageInput = $state("1");
  let editingPage = $state(false);
  let zoomPct = $state(100);
  let fit: FitMode = $state("width");
  let mode: ViewMode = $state("continuous");
  let rtl = $state(false);
  let canBack = $state(false);
  let canForward = $state(false);

  let recent: RecentEntry[] = $state.raw([]);
  let findOpen = $state(false);
  let findBar: SearchBar | null = $state(null);
  let searchOptions: SearchOptions = $state(settings().searchOptions);
  let bench = false;
  let transport: Transport = $state.raw(transports.protocol);
  let printOpen = $state(false);
  let hasSel = $state(false);
  let tool: Tool = $state("select");
  let selAnnot: AnnotView | null = $state.raw(null);
  // Set while offering to restore unsaved work kept after a crash.
  let restoreOffer: { tabId: number; name: string; when: number } | null = $state(null);
  const appWindow = getCurrentWindow();
  let maximized = $state(false);
  /** What the status bar shows while measuring (M23). */
  let measureStatus = $state<MeasureStatus | null>(null);
  // Page items: the chosen ones, installed fonts (read once), the table being edited.
  let selItems: ItemView[] = $state.raw([]);
  // The paragraph open in "Edit text", with its look so far.
  let editPara: ParagraphView | null = $state.raw(null);
  // The picture or drawing chosen with "Edit objects".
  let editObj: { page: number; obj: ObjectView } | null = $state.raw(null);
  // The link chosen with "Links", and which kind of target its bar shows.
  let editLink: { page: number; obj: LinkView } | null = $state.raw(null);
  let linkKind: "page" | "uri" = $state("page");
  $effect(() => {
    const k = editLink?.obj.target.type;
    untrack(() => (linkKind = k === "uri" ? "uri" : "page"));
  });
  // The ribbon's chosen tab. Choosing page items shows their Format tab;
  // when nothing is chosen any more, the tab chosen before comes back.
  let ribbon: RibbonTab = $state("home");
  let ribbonBefore: RibbonTab = "home";
  let ribbonSwitched = $state(false);
  $effect(() => {
    const chosen = selItems.length > 0 || editPara !== null || editObj !== null || editLink !== null;
    untrack(() => {
      if (chosen && ribbon !== "format") {
        ribbonBefore = ribbon;
        ribbon = "format";
      } else if (!chosen && ribbon === "format") ribbon = ribbonBefore;
    });
  });
  let fonts: [string, boolean][] = $state.raw([]);
  let fontsAsked = false;
  let tableEdit: { page: number; item: ItemView } | null = $state.raw(null);
  let itemText: TextStyle = $state({
    font: "",
    bold: false,
    italic: false,
    size: 12,
    color: [0, 0, 0],
    align: "start",
    rtl: null,
    line_height: 1.3,
  });

  function loadFonts() {
    if (fontsAsked) return;
    fontsAsked = true;
    void fontFamilies()
      .then((f) => (fonts = f))
      .catch(() => {});
  }

  $effect(() => {
    document.documentElement.classList.toggle("ribbon-single", prefs.ribbonSingle);
  });

  $effect(() => {
    const on = () => prefs.toggleRibbon();
    window.addEventListener("edits-ribbon-toggle", on);
    return () => window.removeEventListener("edits-ribbon-toggle", on);
  });

  /** A tab whose file came from the internet: may its scripts run? */
  let scriptAsk: { tabId: number; name: string } | null = $state(null);
  /** Messages form scripts showed (`app.alert`), first first. */
  let scriptAlerts: string[] = $state([]);

  const refuse = (tab: Tab | null | undefined, cap?: Capability) => ops.refuse(tab, cap);

  /** What agents act through (M12): `agent-host.ts` over the open documents. */
  const agentHost = agentHostFor(ops, {
    author: () => ann.by(),
    colors: () => ({ markup: ann.markupColor, draw: ann.drawColor }),
    ocrInstalled: () => rec.ocrInstalled,
    ocrOptions: () => rec.ocrOptions,
    closeTab: (id) => saving.closeTab(id),
  });
  // Rust-side agent tools find a tab's document through this list.
  $effect(() => {
    void ops.tabs;
    untrack(() => syncTabs());
  });

  const runEdit: DocOps["runEdit"] = (tabId, fn, extra) => ops.runEdit(tabId, fn, extra);

  const allowScripts = (tabId: number, yes: boolean) => ops.allowScripts(tabId, yes);

  /** The Settings switch for form scripts. */
  function setScriptsOn(on: boolean) {
    ops.setScriptsOn(on);
    updateSettings({ scripts: on });
  }

  /** Edits the active tab (see `runEdit`). */
  function edit(fn: (tab: Tab, v: Viewer) => Promise<void>) {
    const tab = active;
    if (!tab?.viewer || edits.isSaving(tab.id) || refuse(tab)) return;
    void edits
      .run(tab.id, (_doc, v) => fn(tab, v as Viewer), { onEditing: "finish" })
      .catch((e) => void (toasts.error = String(e)));
  }

  /** Undo or redo on a Word tab, after the changes already asked for. */
  function docxStep(redo: boolean) {
    const tab = active;
    if (!tab?.viewer) return;
    void edits
      .run(
        tab.id,
        async (doc) => {
          edits.apply(tab.id, fromDocx(await (redo ? docxRedo(doc) : docxUndo(doc))));
        },
        { docx: true },
      )
      .catch((e) => (toasts.error = String(e)));
  }

  function undo() {
    if (writer) return writer.undo();
    if (active?.kind === "docx") return docxStep(false);
    edit(async (tab, v) => {
      edits.apply(tab.id, fromChanged(await editUndo(v.info.doc)));
    });
  }

  function redo() {
    if (writer) return writer.redo();
    if (active?.kind === "docx") return docxStep(true);
    edit(async (tab, v) => {
      edits.apply(tab.id, fromChanged(await editRedo(v.info.doc)));
    });
  }

  /** Changes the active tab's bookmarks. */
  function editBookmarks(op: BookmarkOp) {
    void runEdit(ops.activeId, (doc) => bookmarkEdit(doc, op));
  }

  function setTool(t: Tool) {
    // Only reading tools on a Word tab's pages.
    if (t !== "select" && t !== "snip" && refuse(active)) t = "select";
    tool = t;
    if (viewer) viewer.tool = t;
    if (t === "itext" || t === "itable") loadFonts();
  }

  /** Gives the chosen link another target. */
  function retargetLink(target: EditTarget) {
    viewer?.linkEdits.apply((doc, page, id) => linkSet(doc, page, id, { target }));
  }

  /** Draws the chosen picture with another one, picked from a file. */
  async function replaceObject() {
    const v = viewer;
    if (!v || !editObj) return;
    try {
      const path = await v.pickPicture();
      if (!path) return;
      const pic = await itemPicture(v.info.doc, path);
      v.objEdits.apply((doc, page, id) => objectSet(doc, page, id, { type: "replace", picture: pic.image }));
    } catch (e) {
      toasts.error = String(e);
    }
  }

  function answerRestore(keep: boolean) {
    const o = restoreOffer;
    restoreOffer = null;
    const v = o && ops.tabs.find((t) => t.id === o.tabId)?.viewer;
    if (!o || !v) return;
    if (keep) void runEdit(o.tabId, (doc) => recoveryRestore(doc));
    else void recoveryDiscard(v.info.doc).catch(() => {});
  }

  const cycleTab = (dir: number) => ops.cycle(dir);

  function zoomBy(k: number) {
    viewer?.setZoom(viewer.zoom * k);
  }

  /** Opens Print once the paragraph being edited is written: printed pages
   * never show a paragraph's hole. */
  function openPrint() {
    const v = viewer;
    if (!v) return;
    void v.textEdits.finish().then(() => {
      if (viewer === v) printOpen = true;
    });
  }

  /** Opens the find bar with the caret in it. */
  async function openFind() {
    findOpen = true;
    await tick();
    findBar?.focus();
  }

  /** The selection toolbar's Edit text: opens the paragraph the selection starts in. */
  async function editSelection(v: Viewer) {
    const first = (await v.selectionRects())[0];
    const r = first?.rects[0];
    v.clearSelection();
    setTool("etext");
    if (first && r) void v.textEdits.down(first.page, (r[0] + r[2]) / 2, (r[1] + r[3]) / 2);
  }

  /** What the ribbon's commands do (`Ribbon.svelte`). */
  const ribbonActs: RibbonActions = {
    refuse: () => refuse(active),
    toggleRibbon: prefs.toggleRibbon,
    openPalette: () => (prefs.paletteOpen = true),
    setOrganize: org.setOrganize,
    openPrint,
    toggleSidebar: panels.toggleSidebar,
    setTool,
    openFind: () => void openFind(),
    pickColor: ann.pickColor,
    pickMarkupColor: ann.pickMarkupColor,
    markup: ann.markup,
    openOcr: () => refuse(active) || (rec.ocrOpen = true),
    save: () => saving.saveActive(false),
    saveAs: () => saving.saveActive(true),
    openFile: () => void opening.openDialog(),
    openScale: () => scaling.open(),
    chooseSignature: ann.chooseSignature,
    forgetSignature: ann.forgetSignature,
    newSignature: () => (ann.signDialog = true),
    flatten: () => refuse(active, "pdfDocument") || (docTab.flattenAsk = true),
    protect: () => void docTab.openProtect(),
    certSign: () => void docTab.openCertSign(),
    signaturesPanel: panels.openSignaturesPanel,
    redactApply: () => void docTab.openRedactAsk(),
    audit: () => void panels.openAudit(),
    properties: () => void docTab.openProperties(),
    clean: () => void docTab.openClean(),
    compress: () => void docTab.openCompress(),
    compare: () => void opening.openCompare(),
    pdfa: () => void panels.openPdfa(),
    a11y: () => void panels.openA11y(),
    exportPages: () => (docTab.exportOpen = true),
    dataExport: () => refuse(active, "pdfDocument") || (docTab.dataExportOpen = true),
    importData: () => void panels.importDataFile(),
    itemStyle: (st) => (itemText = { ...itemText, ...st }),
    editTable: (it) => (tableEdit = { page: viewer?.currentPage() ?? 0, item: it }),
    replaceObject: () => void replaceObject(),
    retargetLink,
    pickWidth: ann.pickWidth,
    toggleFill: ann.toggleFill,
    pickTextSize: ann.pickTextSize,
    editNote: (a) => (ann.noteEdit = { a, text: a.contents }),
    deleteSelected: ann.deleteSelected,
  };

  /** What the window's keys act on (`keys.ts`). */
  const keyHost: KeyHost = {
    get viewer() {
      return viewer;
    },
    get writer() {
      return writer;
    },
    get organizing() {
      return !!active?.organize;
    },
    get tool() {
      return tool;
    },
    get scaleDrawing() {
      return scaling.ask !== null;
    },
    get findOpen() {
      return findOpen && findBar !== null;
    },
    findStep: (dir) => findBar?.step(dir),
    togglePalette: () => (prefs.paletteOpen = !prefs.paletteOpen),
    toggleRibbon: prefs.toggleRibbon,
    openDialog: () => void opening.openDialog(),
    openNew: () => (org.newOpen = true),
    closeActiveTab: () => void saving.closeTab(ops.activeId),
    cycleTab,
    toggleSidebar: panels.toggleSidebar,
    openFind: () => void openFind(),
    openPrint,
    saveActive: saving.saveActive,
    openSettings: () => (prefs.settingsOpen = true),
    undo,
    redo,
    copySelection: (v) => void copySelection(v),
    deleteSelected: ann.deleteSelected,
    cancelScaleDraw: scaling.cancelDraw,
    cancelCertDraw() {
      setTool("select");
      if (docTab.certDraft) docTab.certDialog = true;
    },
    setTool,
    zoomBy,
    focusPageInput() {
      editingPage = true;
      document.getElementById("page-input")?.focus();
    },
  };

  function onWheel(e: WheelEvent) {
    if (!viewer || !e.ctrlKey) return;
    e.preventDefault();
    const r = viewer.scroller.getBoundingClientRect();
    viewer.setZoom(viewer.zoom * Math.exp(-e.deltaY / 500), e.clientX - r.left, e.clientY - r.top);
  }

  onMount(() => {
    // UI scenarios start a comparison without the file dialog.
    (window as unknown as { __compareWith: typeof opening.compareWith }).__compareWith = opening.compareWith;
    // Measured as "usable window" in bench mode: first frame after mount.
    let windowReady = 0;
    requestAnimationFrame(() => (windowReady = performance.timeOrigin + performance.now()));

    void (async () => {
      const s = await startup();
      void loadSignatures()
        .then((l) => (ann.signatures = Array.isArray(l) ? l.filter((x) => typeof x === "string") : []))
        .catch(() => {});
      void userName()
        .then((n) => (ann.defaultAuthor = n))
        .catch(() => {});
      bench = s.bench;
      transport = transports[s.transport];
      ops.bench = bench;
      ops.transport = transport;
      opening.initialPath = s.file;
      if (!bench) {
        await loadRecent();
        recent = recentFiles();
        panels.sidebarOpen = settings().sidebarOpen;
        panels.sidebarPanel = settings().sidebarPanel;
        searchOptions = settings().searchOptions;
        ops.scriptsOn = settings().scripts !== false;
        ann.author = settings().author;
        if (Array.isArray(settings().markupColor)) ann.markupColor = settings().markupColor;
        rec.ocrOptions = settings().ocr;
        rec.ocrSkipText = settings().ocrSkipText;
        prefs.load();
      }
      const v = s.file ? await opening.open(null) : null;
      // Agents may connect once the first page is up, so start-up never pays for it.
      if (!s.bench)
        setTimeout(
          () => {
            if (prefs.agentsOn) void agentStart(agentHost).catch(() => {});
          },
          v ? 1000 : 2000,
        );
      if (s.bench) {
        while (!windowReady) await new Promise((r) => requestAnimationFrame(r));
        if (v) await benchWithFile(s, windowReady, v, transport);
        else await benchNoFile(s, windowReady);
      }
    })();

    // The maximise button shows restore while maximised.
    const syncMax = () =>
      void appWindow
        .isMaximized()
        .then((m) => (maximized = m))
        .catch(() => {});
    syncMax();
    const unlistenResize = appWindow.onResized(syncMax);
    const unlistenDrop = getCurrentWebview().onDragDropEvent((e) => {
      if (e.payload.type === "drop") {
        const paths = e.payload.paths;
        if (active?.organize && viewer) {
          // Into the document being organised, at the end.
          void org.dropFiles(paths);
          return;
        }
        for (const p of paths.filter((p) => /\.(pdf|edoc|docx)$/i.test(p))) void opening.open(p);
      }
    });
    // Files from a second launch (double-click while running).
    const unlistenFiles = listen<string[]>("open-files", (e) => {
      for (const p of e.payload) void opening.open(p);
    });
    const unlistenOcr = listen<OcrProgress>("ocr-progress", (e) => ops.onOcrProgress(e.payload));
    void ocrAvailable()
      .then((a) => (rec.ocrInstalled = a))
      .catch(() => {});
    void ocrEnglishAvailable()
      .then((a) => (rec.ocrEnglish = a))
      .catch(() => {});
    const unlistenClose = getCurrentWindow().onCloseRequested((event) => saving.closeRequested(event));
    return () => {
      void unlistenDrop.then((f) => f());
      void unlistenResize.then((f) => f());
      void unlistenFiles.then((f) => f());
      void unlistenOcr.then((f) => f());
      clearInterval(prefs.updateTimer);
      void unlistenClose.then((f) => f());
    };
  });
</script>

<svelte:window onkeydown={(e) => handleKey(e, keyHost)} />

<div class="app">
  <header>
    <TitleBar
      tabs={ops.tabs}
      activeId={ops.activeId}
      hasDoc={!!(viewer || writer)}
      canSave={!!active?.dirty || !!editPara}
      canUndo={!!active?.canUndo || !!editPara}
      canRedo={!!active?.canRedo}
      {maximized}
      onactivate={(id) => void opening.activate(id)}
      oncloseTab={(id) => void saving.closeTab(id)}
      onopen={() => void opening.openDialog()}
      onsave={() => saving.saveActive(false)}
      onundo={undo}
      onredo={redo}
      onsettings={() => (prefs.settingsOpen = true)}
      onminimize={() => void appWindow.minimize()}
      ontoggleMax={() => void appWindow.toggleMaximize()}
      oncloseWin={() => void appWindow.close()}
    />
    {#if viewer}
      <Ribbon
        {viewer}
        active={active!}
        bind:ribbon
        bind:ribbonSwitched
        ribbonSingle={prefs.ribbonSingle}
        sidebarOpen={panels.sidebarOpen}
        {tool}
        {hasSel}
        markupColor={ann.markupColor}
        currentColor={ann.currentColor}
        {fit}
        {mode}
        {rtl}
        {canBack}
        {canForward}
        ocrInstalled={rec.ocrInstalled}
        signatures={ann.signatures}
        {page}
        {selItems}
        {editPara}
        {editObj}
        {editLink}
        bind:linkKind
        {fonts}
        {selAnnot}
        drawWidth={ann.drawWidth}
        drawFill={ann.drawFill}
        textSize={ann.textSize}
        bind:stampWord={ann.stampWord}
        act={ribbonActs}
      />
    {:else if writer && ops.wstatus}
      <WriterBar {writer} status={ops.wstatus} {fonts} onexport={() => void saving.exportWriter()} />
    {/if}
  </header>
  <Banners part="app" {prefs} {rec} {active} />
  <div class="body">
    {#if viewer && active && panels.sidebarOpen && !active.organize}
      {#key viewer}
        <Sidebar
          {viewer}
          {page}
          outline={active.outline}
          panel={panels.shown(!!opening.compareView)}
          onpanel={panels.setPanel}
          comments={panels.comments}
          compare={opening.compareView}
          certSigs={panels.certSigs}
          onrefreshsigs={() => void panels.loadCertSigs()}
          oncertsign={(f) => void docTab.openCertSign(f)}
          pdfa={panels.pdfaState}
          onpdfacheck={(lvl) => void panels.openPdfa(lvl)}
          onpdfaclose={panels.closePdfa}
          a11y={panels.a11yState}
          ona11yrefresh={() => void panels.refreshA11y()}
          ona11yreport={() => void panels.saveA11yHtmlReport()}
          ona11yfixlang={panels.applyA11yLang}
          ona11yfixtitle={panels.applyA11yTitle}
          ona11yclose={panels.closeA11y}
          audit={panels.auditState}
          onauditrefresh={() => void panels.refreshAudit()}
          onauditgoto={panels.showAuditFinding}
          onauditapply={() => void docTab.openRedactAsk()}
          onauditclose={panels.closeAudit}
          onimportdata={() => void panels.importDataFile()}
          onexportcomments={() => void panels.exportCommentsFile()}
          selected={selAnnot?.id ?? null}
          oncomment={panels.showComment}
          editable={!!viewer?.editor}
          onbookmark={(op) => editBookmarks(op)}
        />
      {/key}
    {/if}
    <div class="pagecol">
      <Banners part="doc" {prefs} {rec} {active} />
      <main onwheel={onWheel}>
        {#each ops.tabs as tab (tab.id)}
          <div class="doc" hidden={tab.id !== ops.activeId} bind:this={ops.hosts[tab.id]}></div>
        {/each}
        <OrganizeView {org} {viewer} {active} {page} ocrInstalled={rec.ocrInstalled} onprint={openPrint} />
        {#if ann.signDialog}
          <SignatureDialog ondone={ann.addSignature} onclose={() => (ann.signDialog = false)} />
        {/if}
        <ScaleAsk {scaling} {viewer} status={measureStatus} />
        <DocTabDialogs {docTab} {saving} {panels} {viewer} {active} signatures={ann.signatures} />
        {#if rec.ocrOpen && viewer}
          <OcrDialog
            current={page}
            count={viewer.pageCount}
            options={rec.ocrOptions}
            skipText={rec.ocrSkipText}
            english={rec.ocrEnglish}
            onstart={rec.startOcr}
            onclose={() => (rec.ocrOpen = false)}
          />
        {/if}
        {#if tableEdit && viewer && tableEdit.item.kind.type === "table"}
          {@const te = tableEdit}
          {@const kind = te.item.kind as { type: "table" } & TableData}
          <TableDialog
            table={kind}
            ondone={(tb) => viewer?.setTable(te.page, te.item.id, tb)}
            onclose={() => (tableEdit = null)}
          />
        {/if}
        <Toasts />
        {#if viewer && active && findOpen && !active.organize}
          {#key viewer}
            <SearchBar
              bind:this={findBar}
              {viewer}
              options={searchOptions}
              onoptions={(o) => {
                searchOptions = o;
                updateSettings({ searchOptions: o });
              }}
              onclose={() => {
                findOpen = false;
                viewer?.scroller.focus();
              }}
            />
          {/key}
        {/if}
        {#if !opening.pwPrompt && !ops.tabs.length}
          <StartPage
            {recent}
            onopenDialog={() => void opening.openDialog()}
            onopenPath={(p) => void opening.open(p)}
            onforget={(p) => {
              forget(p);
              recent = recentFiles();
            }}
            onnewWriter={() => void opening.openWriter(null)}
            onnewPdf={() => (org.newOpen = true)}
            onmerge={() => (org.mergeFiles_ = [])}
            onpictures={() => (org.picturesOpen = true)}
          />
        {/if}
        {#if viewer && hasSel && tool === "select" && !active?.organize && !ann.noteEdit}
          {@const v = viewer}
          <SelectionBar
            viewer={v}
            editable={!!v.editor}
            onhighlight={() => ann.markup("highlight")}
            oncopy={() => void copySelection(v, true)}
            oncomment={() => void ann.commentSelection(v)}
            onedit={() => void editSelection(v)}
          />
        {/if}
        {#if prefs.tipsOpen || (prefs.tipsFirst && !ops.tabs.length)}
          <TipsCard onclose={prefs.closeTips} />
        {/if}
        {#if prefs.paletteOpen}
          <CommandPalette
            extras={prefs.settingCommands()}
            onclose={() => {
              prefs.paletteOpen = false;
            }}
          />
        {/if}
        <Prompts
          pwPrompt={opening.pwPrompt}
          initialPath={opening.initialPath}
          onsubmitPw={opening.submitPassword}
          oncancelPw={() => (opening.pwPrompt = null)}
          {restoreOffer}
          onanswerRestore={answerRestore}
          xfaReplace={saving.xfaReplace}
          onanswerXfa={(yes) => {
            const ask = saving.xfaReplace;
            saving.xfaReplace = null;
            ask?.resolve(yes);
          }}
          {scriptAsk}
          onanswerScripts={(yes) => {
            const ask = scriptAsk;
            scriptAsk = null;
            if (ask) void allowScripts(ask.tabId, yes);
          }}
          {scriptAlerts}
          ondismissAlert={() => (scriptAlerts = scriptAlerts.slice(1))}
          bind:noteEdit={ann.noteEdit}
          onsaveNote={ann.saveNote}
          unsavedPrompt={saving.unsavedPrompt}
          onanswerUnsaved={saving.answerUnsaved}
        />
        {#if printOpen && viewer}
          <PrintDialog
            {viewer}
            {transport}
            dpi={settings().printDpi}
            ondpi={(dpi) => updateSettings({ printDpi: dpi })}
            prefs={settings().print}
            onprefs={(p) => updateSettings({ print: p })}
            onclose={() => {
              printOpen = false;
              viewer?.scroller.focus();
            }}
          />
        {/if}
        {#if prefs.settingsOpen}
          <SettingsDialog
            theme={prefs.theme}
            language={prefs.language}
            checkUpdates={prefs.checkUpdates}
            scripts={ops.scriptsOn}
            onscripts={setScriptsOn}
            agents={prefs.agentsOn}
            onagents={(on) => {
              prefs.agentsOn = on;
              updateSettings({ agents: on });
              void (on ? agentStart(agentHost) : agentStop()).catch((e) => (toasts.error = String(e)));
            }}
            author={ann.author}
            defaultAuthor={ann.defaultAuthor}
            onauthor={(a) => {
              ann.author = a;
              updateSettings({ author: a });
            }}
            onchange={prefs.changeSettings}
            oncheck={prefs.checkForUpdate}
            onclose={() => {
              prefs.settingsOpen = false;
              viewer?.scroller.focus();
            }}
          />
        {/if}
      </main>
    </div>
  </div>
  <StatusBar
    {viewer}
    {writer}
    wstatus={ops.wstatus}
    {active}
    {page}
    bind:pageInput
    bind:editingPage
    {zoomPct}
    {mode}
    {tool}
    {selAnnot}
    {measureStatus}
    onscale={(p) => scaling.open(p, false)}
    onstopOcr={(id) => ops.stopOcr(id)}
  />
</div>

<style>
  .app {
    display: flex;
    flex-direction: column;
    height: 100%;
  }
  header {
    flex: none;
    user-select: none;
  }
  :global(.update) ~ .body {
    margin-top: 8px;
  }
  .body {
    flex: 1;
    display: flex;
    min-height: 0;
    background: var(--canvas);
  }
  .pagecol {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  main {
    position: relative;
    flex: 1;
    min-height: 0;
  }
  .doc {
    position: absolute;
    inset: 0;
  }
  .doc[hidden] {
    display: none;
  }
  main :global(.scroller:focus) {
    outline: none;
  }
</style>
