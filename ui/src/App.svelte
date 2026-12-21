<script lang="ts">
  import CommandPalette, { type Extra } from "./CommandPalette.svelte";
  import SelectionBar from "./SelectionBar.svelte";
  import AgentMarker from "./AgentMarker.svelte";
  import TipsCard from "./TipsCard.svelte";
  import { fitRibbon } from "./ribbonfit";
  import { onMount, tick, untrack } from "svelte";
  import { AgentError, agentStart, agentStop, syncTabs, type AgentHost } from "./agent";
  import { notEditing } from "./agent-util";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { open as pickFile, save as pickSavePath } from "@tauri-apps/plugin-dialog";
  import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
  import {
    annotAdd,
    measureAdd,
    measureSetScale,
    type ScaleSpec,
    annotMove,
    annotRemove,
    annotResize,
    annotsAll,
    annotStyle,
    editRedo,
    editUndo,
    saveDoc,
    saveCopy,
    editGroupBegin,
    editGroupEnd,
    userName,
    recoveryOffer,
    recoveryRestore,
    recoveryDiscard,
    mergeFiles,
    imagesToPdf,
    pagesCrop,
    pagesDecorate,
    pagesDelete,
    pagesDuplicate,
    pagesExport,
    pagesInsertBlank,
    pagesInsertImages,
    pagesInsertPdf,
    pagesMove,
    pagesRotate,
    pagesSplit,
    pagesUndecorate,
    formFields,
    fieldButton,
    fieldCommit,
    fieldKeystroke,
    formScripts,
    formScriptsAllow,
    xfaOpen,
    flattenDoc,
    securityInfo,
    protectDoc,
    redactApply,
    docProperties,
    propsSet,
    hiddenData,
    cleanDoc,
    compressDoc,
    signaturesCheck,
    docIsSigned,
    signCertificate,
    pdfaCheck,
    a11yCheck,
    a11yFixLanguage,
    a11yFixTitle,
    a11ySaveReport,
    commentsExport,
    dataImport,
    redactionAudit,
    hasRedactMarks,
    type A11yReport,
    type AuditFinding,
    type AuditReport,
    type CertSignature,
    type PdfaLevel,
    type PdfaReport,
    type SignCertRequest,
    type Clean,
    type CompressLevel,
    type DocProperties,
    type HiddenData,
    type Properties,
    type Saved,
    type SecurityInfo,
    type Protection,
    fontFamilies,
    itemPicture,
    objectSet,
    linkSet,
    bookmarkEdit,
    docMargins,
    newDocument,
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
    ocrCancel,
    ocrFirst,
    ocrRegion,
    ocrStart,
    type OcrOptions,
    type OcrProgress,
    loadSignatures,
    saveSignatures,
    type Changed,
    type ScriptChanged,
    type Decor,
    type DocInfo,
    type XfaOpened,
    type AnnotStyle,
    type AnnotView,
    type MarkupKind,
    closeDoc,
    docxOpen,
    docxRedo,
    docxSave,
    docxUndo,
    isDocxFile,
    type DocxAnswer,
    type DocxOpened,
    needsPassword,
    compareCancel,
    compareFiles,
    openDoc,
    outline as loadOutline,
    startup,
    transports,
    type OutlineItem,
    type SearchOptions,
    type Transport,
    writerClose,
    writerExport,
    writerNew,
    writerOpen,
    writerPicture,
    writerSave,
    type WriterOpened,
  } from "./api";
  import type { Writer, WriterStatus } from "./writer/writer";
  import WriterBar from "./writer/WriterBar.svelte";
  import { Viewer, type FitMode, type Tool, type ViewMode, type ViewState } from "./viewer";
  import type { MeasureStatus } from "./measure";
  import { benchNoFile, benchWithFile } from "./bench";
  import Sidebar from "./Sidebar.svelte";
  import type { Compared, CompareProgress, CompareView } from "./compare";
  import PageGrid, { type InsertKind } from "./PageGrid.svelte";
  import CropDialog from "./CropDialog.svelte";
  import SplitDialog, { type Part } from "./SplitDialog.svelte";
  import MergeDialog from "./MergeDialog.svelte";
  import HeaderDialog from "./HeaderDialog.svelte";
  import OcrDialog from "./OcrDialog.svelte";
  import ItemBar from "./ItemBar.svelte";
  import ParaBar from "./ParaBar.svelte";
  import TableDialog from "./TableDialog.svelte";
  import NewDocDialog from "./NewDocDialog.svelte";
  import PicturesDialog from "./PicturesDialog.svelte";
  import SignatureDialog from "./SignatureDialog.svelte";
  import SignCertDialog, { type CertDraft } from "./SignCertDialog.svelte";
  import Dialog from "./Dialog.svelte";
  import SearchBar from "./SearchBar.svelte";
  import PrintDialog from "./PrintDialog.svelte";
  import ProtectDialog from "./ProtectDialog.svelte";
  import PropertiesDialog from "./PropertiesDialog.svelte";
  import CleanDialog from "./CleanDialog.svelte";
  import CompressDialog from "./CompressDialog.svelte";
  import ExportDialog from "./ExportDialog.svelte";
  import DataExportDialog from "./DataExportDialog.svelte";
  import SettingsDialog from "./SettingsDialog.svelte";
  import { formatSize, lang, t, type Key, type LangSetting } from "./i18n.svelte";
  import Icon from "./Icon.svelte";
  import { LOGO_SVG } from "./logo";
  import { applyLook, type Theme } from "./look";
  import { findUpdate, installUpdate, type Update } from "./update";
  import {
    flushRecent,
    forget,
    lastView,
    loadRecent,
    recentFiles,
    remember,
    settings,
    updateSettings,
    type RecentEntry,
  } from "./recent";

  interface Tab {
    id: number;
    path: string;
    name: string;
    viewer: Viewer | null;
    outline: OutlineItem[] | null;
    /** Unsaved changes, and whether undo and redo have anything to do. */
    dirty: boolean;
    canUndo: boolean;
    canRedo: boolean;
    /** Showing the page grid (organise pages) instead of the document. */
    organize: boolean;
    /** Text being recognised: the run and how far it is. */
    ocr: { run: number; done: number; total: number } | null;
    /** The offer to recognise text on a page without any was shown or answered. */
    ocrOffered: boolean;
    /** A document being written (M9) instead of a PDF; `path` is empty until saved. */
    writer: Writer | null;
    /** A Word document (M15), shown through a PDF laid out from it: never marked up as a PDF. */
    docx: boolean;
    /**
     * A dynamic XFA form shown as its converted copy (M25): `path` stays the
     * original until the copy is saved somewhere; saving is always Save As.
     */
    xfa?: { original: string; copy: string; warnings: string[] } | null;
    /**
     * A comparison shown on this tab (M16): the other file, which side this
     * tab's file is, the answer and the selected change. On screen only.
     */
    compare?: TabCompare | null;
  }

  interface TabCompare {
    other: string;
    /** The other file's password, if it has one, so Swap can open it. */
    otherPw: string | null;
    side: "old" | "new";
    result: Compared;
    current: number;
  }

  const STAMP_WORDS = ["معتمد", "مسودة", "سري", "APPROVED", "DRAFT", "CONFIDENTIAL", "RECEIVED"];
  /** Redaction marks are drawn in red, whatever colour is chosen. */
  const REDACT_COLOR = [0.86, 0.1, 0.1];
  // Ribbon commands: tool, icon (icons.ts) and short label (or none).
  const TOOLS: [Tool, string, Key | null][] = [
    ["note", "note", "tool.note"],
    ["text", "textbox", "tool.text"],
    ["stamp", "stamp", "tool.stamp"],
    ["image", "picture", "tool.image"],
    ["tick", "tick", null],
    ["cross", "cross", null],
    ["ink", "pen", "tool.ink"],
    ["line", "line", null],
    ["arrow", "arrow", null],
    ["square", "rect", null],
    ["circle", "ellipse", null],
  ];
  /** Measuring tools (M23). */
  const MEASURE_TOOLS: [Tool, string, Key][] = [
    ["mdist", "measureDistance", "tool.mdist"],
    ["mperim", "measurePerimeter", "tool.mperim"],
    ["marea", "measureArea", "tool.marea"],
  ];
  /** Tools that add page content (not annotations). */
  const ITEM_TOOLS: [Tool, string, Key][] = [
    ["itext", "itext", "tool.text"],
    ["iimage", "picture", "tool.image"],
    ["itable", "table", "rib.table"],
    ["irect", "rect", "tool.square"],
    ["iellipse", "ellipse", "tool.circle"],
    ["iline", "line", "tool.line"],
    ["iarrow", "arrow", "tool.arrow"],
  ];
  const MODES: [ViewMode, string, Key][] = [
    ["continuous", "continuous", "bar.continuous"],
    ["single", "single", "bar.single"],
    ["two-page", "twoPage", "bar.twoPage"],
  ];
  type RibbonTab = "home" | "insert" | "comment" | "view" | "document" | "format";
  const RIBBON_TABS: RibbonTab[] = ["home", "insert", "comment", "view", "document", "format"];

  const MARKUP_COLORS: { rgb: number[]; css: string }[] = [
    { rgb: [1, 0.92, 0.23], css: "#ffeb3b" },
    { rgb: [0.55, 0.9, 0.4], css: "#8ce666" },
    { rgb: [0.4, 0.75, 1], css: "#66bfff" },
    { rgb: [1, 0.55, 0.78], css: "#ff8cc7" },
    { rgb: [0.95, 0.3, 0.25], css: "#f24d40" },
  ];

  // Tabs hold class instances; keep the array itself reactive, not deep.
  let tabs: Tab[] = $state.raw([]);
  let activeId = $state(0);
  let nextId = 1;
  const hosts: Record<number, HTMLDivElement> = $state({});
  const active = $derived(tabs.find((t) => t.id === activeId) ?? null);
  const viewer = $derived(active?.viewer ?? null);
  const writer = $derived(active?.writer ?? null);
  /** The active writer's state, for its ribbon and status bar. */
  let wstatus: WriterStatus | null = $state.raw(null);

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

  let error = $state("");
  let recent: RecentEntry[] = $state.raw([]);
  let sidebarOpen = $state(false);
  let sidebarPanel:
    "pages" | "bookmarks" | "comments" | "signatures" | "pdfa" | "a11y" | "audit" | "changes" =
    $state("pages");
  let certSigs: CertSignature[] | null = $state.raw(null);
  let pdfaState: { level: PdfaLevel; report: PdfaReport | null; checking: boolean } | null = $state.raw(null);
  let a11yState: { report: A11yReport | null; checking: boolean; defaultTitle: string } | null =
    $state.raw(null);
  let auditState: { report: AuditReport | null; checking: boolean } | null = $state.raw(null);
  let saveAuditAsk: { tab: Tab; as: boolean } | null = $state(null);
  let findOpen = $state(false);
  let findBar: SearchBar | null = $state(null);
  let searchOptions: SearchOptions = $state(settings().searchOptions);
  let bench = false;
  let initialPath: string | null = $state(null);
  // Set while asking for a password; `path` null means the launch file.
  /** A protected file's password asked for: to open `path`, or for `then` (a file to compare). */
  let pwPrompt: { path: string | null; wrong: boolean; then?: (pw: string) => void } | null = $state(null);
  let password = $state("");
  let pwField: HTMLInputElement | null = $state(null);
  let transport: Transport = $state.raw(transports.protocol);
  let printOpen = $state(false);
  let hasSel = $state(false);
  let markupColor: number[] = $state(MARKUP_COLORS[0].rgb);
  let author = $state("");
  let defaultAuthor = $state("");
  let busy = false; // a save is running
  let editQueue: Promise<void> = Promise.resolve(); // edits run one after another, in order
  let tool: Tool = $state("select");
  let drawColor: number[] = $state([0.9, 0.12, 0.1]);
  let drawWidth = $state(2);
  let drawFill = $state(false);
  let selAnnot: AnnotView | null = $state.raw(null);
  // Every annotation of the active document, for the Comments panel; null until asked for.
  let comments: AnnotView[] | null = $state.raw(null);
  /**
   * The text dialog: a note or text box being written. `a` is an existing
   * annotation; `create` one to add where the page was clicked.
   */
  let noteEdit: {
    a?: AnnotView;
    create?: { kind: "note" | "freetext"; page: number; rect: number[] };
    /** A comment on selected text: a highlight with the comment as its contents. */
    marks?: { page: number; rects: number[][] }[];
    text: string;
  } | null = $state(null);
  let textSize = $state(12);
  // Set while offering to restore unsaved work kept after a crash.
  let restoreOffer: { tabId: number; name: string; when: number } | null = $state(null);
  let stampWord = $state(STAMP_WORDS[0]);
  // Set while asking whether to save a document before it closes.
  let unsavedPrompt: { tab: Tab; resolve: (r: "save" | "discard" | "cancel") => void } | null = $state(null);
  /** Saving a converted XFA form over its original asks first (M25). */
  let xfaReplace: { name: string; resolve: (yes: boolean) => void } | null = $state(null);
  let settingsOpen = $state(false);
  const appWindow = getCurrentWindow();
  let maximized = $state(false);
  // Signatures kept on this computer (PNG data URLs) and the one being placed.
  let signatures: string[] = $state.raw([]);
  let signature: string | null = $state(null);
  let signMenu = $state(false);
  let signDialog = $state(false);
  let flattenAsk = $state(false);
  // Document tab: applying redaction marks is being asked about.
  let redactAsk = $state(false);
  let redactBreakOk = $state(false);
  // True when the active document has certificate signatures (for Protect/Clean/Compress/Redact dialogs).
  let dialogSigned = $state(false);
  // Certificate signing dialog (M18) and its in-progress form when paused to draw a box.
  let certDialog = $state(false);
  /** What the status bar shows while measuring (M23). */
  let measureStatus = $state<MeasureStatus | null>(null);
  /** The scale dialog: its page, whether the page had none, a length drawn for it, the tool to go back to. */
  let scaleAsk = $state<{
    page: number;
    missing: boolean;
    drawn: { from: number[]; to: number[] } | null;
    back: Tool;
    hidden: boolean;
  } | null>(null);
  let certDraft: CertDraft | null = $state(null);
  let certFields: string[] = $state.raw([]);
  // Document tab: protection being chosen (the document's current one).
  let protectInfo: SecurityInfo | null = $state(null);
  let propsInfo: DocProperties | null = $state(null);
  let cleanFound: HiddenData | null = $state(null);
  /** The file's size while the Compress dialog is open. */
  let compressSize: number | null = $state(null);
  let exportOpen = $state(false);
  let dataExportOpen = $state(false);
  // Text recognition: installed (and its English models), its dialog open, and the tab offered it.
  let ocrInstalled = $state(false);
  let ocrEnglish = $state(false);
  let ocrOpen = $state(false);
  let picturesOpen = $state(false);
  let newOpen = $state(false);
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
  const itemTool = $derived(ITEM_TOOLS.some(([id]) => id === tool));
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
  let ocrOffer: number | null = $state(null);
  let ocrOptions: OcrOptions = $state(settings().ocr);
  let ocrSkipText = $state(settings().ocrSkipText);
  let lastShown = "";
  // Organise pages: open dialogs, with the pages they act on.
  let cropFor: number[] | null = $state(null);
  let headerFor: number[] | null = $state(null);
  let splitOpen = $state(false);
  let mergeFiles_: string[] | null = $state(null);
  /** A message with a file to show in its folder. */
  // A toast: a confirmation that needs no decision. It goes by itself
  // (unless `sticky`, for work still going on) and waits while pointed at.
  let notice: { text: string; path: string | null; sticky?: boolean; copy?: string } | null = $state(null);
  let noticeHeld = $state(false);
  $effect(() => {
    const n = notice;
    if (!n || n.sticky || noticeHeld) return;
    const timer = setTimeout(
      () => {
        if (notice === n) notice = null;
      },
      n.path ? 10_000 : 6_000,
    );
    return () => clearTimeout(timer);
  });
  let theme: Theme = $state("system");
  let language: LangSetting = $state("system");
  let ribbonSingle = $state(false);
  let paletteOpen = $state(false);
  let tipsOpen = $state(false);

  function closeTips() {
    tipsOpen = false;
    updateSettings({ tipsSeen: true });
  }
  $effect(() => {
    document.documentElement.classList.toggle("ribbon-single", ribbonSingle);
  });

  $effect(() => {
    const on = () => toggleRibbon();
    window.addEventListener("edits-ribbon-toggle", on);
    return () => window.removeEventListener("edits-ribbon-toggle", on);
  });

  /** The settings, as commands in the palette. */
  function settingCommands(): Extra[] {
    const set = (patch: Partial<{ theme: Theme; language: LangSetting }>) => () =>
      changeSettings({ theme, language, checkUpdates, ...patch });
    const g = t("pal.settings");
    return [
      { id: "th-light", label: t("pal.themeLight"), group: g, icon: "sun", run: set({ theme: "light" }) },
      { id: "th-dark", label: t("pal.themeDark"), group: g, icon: "moon", run: set({ theme: "dark" }) },
      { id: "th-sys", label: t("pal.themeSystem"), group: g, icon: "monitor", run: set({ theme: "system" }) },
      { id: "lg-en", label: "English", group: g, icon: "language", run: set({ language: "en" }) },
      { id: "lg-ar", label: "العربية", group: g, icon: "language", run: set({ language: "ar" }) },
      {
        id: "lg-sys",
        label: t("pal.langSystem"),
        group: g,
        icon: "language",
        run: set({ language: "system" }),
      },
      { id: "rib", label: t("rib.single"), group: g, icon: "collapse", run: toggleRibbon },
      { id: "tips", label: t("tips.show"), group: g, icon: "tip", run: () => (tipsOpen = true) },
      {
        id: "set",
        label: t("pal.allSettings"),
        group: g,
        icon: "settings",
        run: () => (settingsOpen = true),
      },
    ];
  }

  function toggleRibbon() {
    ribbonSingle = !ribbonSingle;
    updateSettings({ ribbonSingle });
  }
  let checkUpdates = $state(true);
  /** AI agents may control the app (Settings). */
  let agentsOn = $state(true);
  /** Form scripts run (Settings, M24). */
  let scriptsOn = $state(true);
  /** Tabs whose form scripts were decided on (allowed, refused or asked). */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- bookkeeping, never shown
  const scriptsDecided = new Map<number, Promise<void>>();
  /** A tab whose file came from the internet: may its scripts run? */
  let scriptAsk: { tabId: number; name: string } | null = $state(null);
  /** Messages form scripts showed (`app.alert`), first first. */
  let scriptAlerts: string[] = $state([]);
  let update: Update | null = $state.raw(null);
  let updatePct = $state(-1); // -1 until installing
  // Back and forward point the other way in a right-to-left interface.
  const rtlUi = $derived(lang() === "ar");

  const nameOf = (path: string) => path.split(/[\\/]/).pop() ?? path;
  const samePath = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
  // One spelling per file on Windows, so a file is never listed or opened twice.
  const onWindows = navigator.userAgent.includes("Windows");
  const normalize = (p: string) => (onWindows ? p.replace(/\//g, "\\") : p);

  /** Tabs are replaced, never mutated, so that everything derived from them updates. */
  function patchTab(id: number, patch: Partial<Tab>) {
    tabs = tabs.map((t) => (t.id === id ? { ...t, ...patch } : t));
  }

  function refresh(id: number) {
    const tab = tabs.find((t) => t.id === id);
    const v = tab?.viewer;
    if (!tab || !v || tab.id !== activeId) return;
    page = v.currentPage();
    if (!editingPage) pageInput = String(page + 1);
    fit = v.fit;
    mode = v.mode;
    rtl = v.rtl;
    canBack = v.canGoBack;
    canForward = v.canGoForward;
    // 100% is actual size: 96 CSS px per inch, 72 points per inch.
    zoomPct = Math.round(v.zoom * (72 / 96) * 100);
    if (!bench) remember(tab.path, tab.name, v.pageCount, v.viewState());
    ocrFollow(tab, v);
  }

  /**
   * While text is recognised, the pages on screen are read first. A page
   * shown without any text is offered recognition, once per document.
   */
  function ocrFollow(tab: Tab, v: Viewer) {
    const shown = v.shownPages();
    const key = `${tab.id}:${shown.join(",")}`;
    if (key === lastShown) return;
    lastShown = key;
    if (tab.ocr) {
      void ocrFirst(v.info.doc, shown).catch(() => {});
      return;
    }
    if (!ocrInstalled || tab.ocrOffered || bench) return;
    const p = shown[0];
    void v.loadText(p).then((txt) => {
      const now = tabs.find((x) => x.id === tab.id);
      if (!now || now.ocrOffered || now.ocr || now.viewer !== v || v.currentPage() !== p) return;
      if (!txt.text.trim()) {
        ocrOffer = tab.id;
        patchTab(tab.id, { ocrOffered: true });
      }
    });
  }

  /** Starts recognising text on `pages` of the active document. */
  async function startOcr(pages: number[], options: OcrOptions, skipText: boolean) {
    const tab = active;
    const v = tab?.viewer;
    if (!tab || !v) return;
    ocrOptions = options;
    ocrSkipText = skipText;
    updateSettings({ ocr: options, ocrSkipText: skipText });
    ocrOffer = null;
    let run: number;
    try {
      run = await ocrStart(v.info.doc, pages, v.shownPages(), options, skipText);
    } catch (e) {
      throw ocrMessage(e);
    }
    patchTab(tab.id, { ocr: { run, done: 0, total: pages.length }, ocrOffered: true });
  }

  /** An OCR error as the reader sees it: missing English models in their own words. */
  function ocrMessage(e: unknown): string {
    const s = String(e);
    return /english ocr models are not installed/i.test(s) ? t("ocr.englishMissing") : s;
  }

  function stopOcr(tab: Tab) {
    if (tab.viewer) void ocrCancel(tab.viewer.info.doc).catch(() => {});
    patchTab(tab.id, { ocr: null });
  }

  function onOcrProgress(p: OcrProgress) {
    const tab = tabs.find((x) => x.viewer?.info.doc === p.doc);
    if (!tab || !tab.ocr || tab.ocr.run !== p.run) return;
    if (p.pages.length) tab.viewer?.forgetText(p.pages);
    if (p.status)
      patchTab(tab.id, { dirty: p.status.dirty, canUndo: p.status.can_undo, canRedo: p.status.can_redo });
    if (!p.finished) {
      patchTab(tab.id, { ocr: { run: p.run, done: p.done, total: p.total } });
      return;
    }
    patchTab(tab.id, { ocr: null });
    if (p.error) error = `${tab.name}: ${ocrMessage(p.error)}`;
    else {
      const n = p.done - p.skipped;
      notice = {
        text: p.skipped ? t("ocr.doneSkipped", { n, skipped: p.skipped }) : t("ocr.done", { n }),
        path: null,
      };
    }
  }

  /** The snip tool: reads the text in a box and copies it. */
  async function snip(v: Viewer, page: number, rect: number[]) {
    if (!ocrInstalled) {
      error = t("ocr.missing");
      return;
    }
    notice = { text: t("ocr.snipReading"), path: null, sticky: true };
    try {
      const text = (await ocrRegion(v.info.doc, page, rect, ocrOptions)).trim();
      if (!text) {
        notice = { text: t("ocr.snipEmpty"), path: null };
        return;
      }
      await copyText(text, v);
      const short = text.length > 80 ? `${text.slice(0, 80)}…` : text;
      notice = { text: t("ocr.snipCopied", { text: short }), path: null };
    } catch (e) {
      notice = null;
      error = ocrMessage(e);
    }
  }

  /**
   * Shows tab `id`. Order matters: the old tab is deactivated while still
   * visible (it records its place), and the new one is activated only once
   * shown (a hidden element cannot be scrolled back to its place).
   */
  async function activate(id: number) {
    for (const t of tabs) if (t.id !== id) t.viewer?.setActive(false);
    activeId = id;
    await tick();
    const t = tabs.find((x) => x.id === id);
    t?.viewer?.setActive(true);
    if (t?.writer) {
      (window as unknown as { __writer: Writer }).__writer = t.writer;
      t.writer.setActive(true);
      t.writer.refreshStatus();
    }
    if (t?.viewer) {
      (window as unknown as { __viewer: Viewer }).__viewer = t.viewer;
      hasSel = t.viewer.hasSelection;
      selAnnot = t.viewer.selectedAnnot;
      t.viewer.tool = tool;
      comments = null;
      certSigs = null;
      pdfaState = null;
      a11yState = null;
      auditState = null;
      if (sidebarPanel === "pdfa" || sidebarPanel === "a11y" || sidebarPanel === "audit")
        sidebarPanel = "pages";
      if (sidebarOpen && sidebarPanel === "comments") void loadComments();
      if (sidebarOpen && sidebarPanel === "signatures") void loadCertSigs();
      refresh(t.id);
      t.viewer.scroller.focus();
    }
  }

  async function open(path: string | null, pw: string | null = null): Promise<Viewer | null> {
    error = "";
    path = path === null ? null : normalize(path);
    const realPath = path ?? (initialPath && normalize(initialPath));
    if (!realPath) return null;
    if (isWriterFile(realPath)) {
      await openWriter(realPath);
      return null;
    }
    if (isDocxFile(realPath)) return openDocx(realPath, pw);
    const existing = tabs.find((t) => samePath(t.path, realPath));
    if (existing && pw === null) {
      activate(existing.id);
      return existing.viewer;
    }
    try {
      const info = await openDoc(path, pw);
      pwPrompt = null;
      password = "";
      const { id, v } = await addPdfTab(realPath, info);
      // A dynamic XFA form is swapped for its copy later, off the first page's path.
      void xfaFollow(id, v, pw, 400).catch(() => {});
      return v;
    } catch (e) {
      if (needsPassword(e)) {
        pwPrompt = { path, wrong: pw !== null };
        password = "";
        await tick();
        pwField?.focus();
      } else {
        error = `${nameOf(realPath)}: ${e}`;
      }
      return null;
    }
  }

  /**
   * A dynamic XFA form (M25) shows "requires Adobe Reader": once the first
   * page is up, it is laid out as a copy and the tab shows the copy. The
   * new viewer, or null when the file is not such a form.
   */
  async function xfaFollow(
    tabId: number,
    v: Viewer,
    pw: string | null,
    wait: number,
  ): Promise<Viewer | null> {
    // `wait` ms: after the first pages are drawn (as form fields), so other
    // files open as fast as before. Agents wait for the answer, with no delay.
    if (wait > 0) await new Promise((r) => setTimeout(r, wait));
    let x: XfaOpened | null;
    // Other files answer at once; a form being laid out says so.
    let converting: typeof notice = null;
    const slow = setTimeout(() => {
      const name = tabs.find((t) => t.id === tabId)?.name ?? "";
      notice = { text: t("xfa.converting", { name }), path: null, sticky: true };
      converting = notice;
    }, 400);
    try {
      x = await xfaOpen(v.info.doc);
    } catch (e) {
      notice = { text: t("xfa.failed", { error: String(e) }), path: null };
      return null;
    } finally {
      clearTimeout(slow);
      if (converting && notice === converting) notice = null;
    }
    const tab = tabs.find((t) => t.id === tabId);
    if (!x || !tab || tab.viewer !== v) return null;
    let info: DocInfo;
    try {
      info = await openDoc(x.copy, pw);
    } catch (e) {
      notice = { text: t("xfa.failed", { error: String(e) }), path: null };
      return null;
    }
    void closeDoc(v.info.doc);
    replaceViewer(tabId, info);
    patchTab(tabId, { xfa: { original: tab.path, copy: x.copy, warnings: x.warnings } });
    const more = x.warnings.length ? ` ${t("xfa.warnings", { n: x.warnings.length })}` : "";
    notice = { text: t("xfa.converted") + more, path: null };
    return tabs.find((t) => t.id === tabId)?.viewer ?? null;
  }

  /** Where a converted form is saved unless the reader says otherwise: beside the original. */
  const convertedName = (p: string) => p.replace(/(\.pdf)?$/i, ` ${t("xfa.suffix")}.pdf`);

  /** Asks whether a converted form may replace its original. */
  function askXfaReplace(name: string): Promise<boolean> {
    return new Promise((resolve) => (xfaReplace = { name, resolve }));
  }

  /** Opens a Word document: WordCraft lays it out, and its pages show as a PDF. */
  async function openDocx(path: string, pw: string | null): Promise<Viewer | null> {
    const existing = tabs.find((x) => samePath(x.path, path));
    if (existing && pw === null) {
      activate(existing.id);
      return existing.viewer;
    }
    // Laying out a long document takes a moment: say so meanwhile.
    notice = { text: t("docx.layingOut", { name: nameOf(path) }), path: null, sticky: true };
    try {
      const o = await docxOpen(path, pw);
      notice = null;
      pwPrompt = null;
      password = "";
      const { id, v } = await addPdfTab(path, o.info, true);
      patchTab(id, { dirty: o.status.dirty, canUndo: o.status.can_undo, canRedo: o.status.can_redo });
      if (!bench) remember(path, nameOf(path), o.info.page_count, v.viewState());
      return v;
    } catch (e) {
      notice = null;
      if (needsPassword(e)) {
        pwPrompt = { path, wrong: pw !== null };
        password = "";
        await tick();
        pwField?.focus();
      } else {
        error = `${nameOf(path)}: ${e}`;
      }
      return null;
    }
  }

  /** Shows a Word tab after a change: its new pages, undo and saved state. */
  function docxChanged(tabId: number, a: DocxAnswer<unknown>) {
    patchTab(tabId, { dirty: a.status.dirty, canUndo: a.status.can_undo, canRedo: a.status.can_redo });
    if (a.info) replaceViewer(tabId, a.info);
  }

  /** Saves a Word tab: the .docx, or with `as` to a new .docx or a PDF. */
  async function saveDocx(tab: Tab, as: boolean): Promise<boolean> {
    const v = tab.viewer;
    if (!v) return false;
    let path: string | null = null;
    if (as) {
      path = await pickSavePath({
        defaultPath: tab.path,
        filters: [
          { name: t("docx.fileType"), extensions: ["docx"] },
          { name: "PDF", extensions: ["pdf"] },
        ],
      });
      if (!path) return false;
      path = normalize(path);
    }
    try {
      if (path && /\.pdf$/i.test(path)) {
        await docxSave(v.info.doc, path, true);
        notice = { text: t("docx.saveAsPdf", { name: nameOf(path) }), path };
        return true;
      }
      if (path && !isDocxFile(path)) path += ".docx";
      const st = await docxSave(v.info.doc, path, false);
      patchTab(tab.id, {
        path: st.path,
        name: nameOf(st.path),
        dirty: st.dirty,
        canUndo: st.can_undo,
        canRedo: st.can_redo,
      });
      return true;
    } catch (e) {
      error = t("save.failed", { error: String(e) });
      return false;
    }
  }

  /** Whether tab `id` holds a Word document. */
  const isDocxTab = (id: number | undefined) => !!tabs.find((x) => x.id === id)?.docx;

  /** Says a Word tab's pages are not marked up; true when `tab` is one. */
  function refuseDocx(tab: Tab | null | undefined): boolean {
    if (!tab?.docx) return false;
    notice = { text: t("docx.readonly"), path: null };
    return true;
  }

  /** Shows an opened PDF in a new tab and makes it the active one. */
  async function addPdfTab(
    realPath: string,
    info: DocInfo,
    docx = false,
  ): Promise<{ id: number; v: Viewer }> {
    {
      const id = nextId++;
      // Deactivate the visible tab while it is still visible, so it records
      // where the reader was before it is hidden.
      for (const t of tabs) t.viewer?.setActive(false);
      tabs = [
        ...tabs,
        {
          id,
          path: realPath,
          name: nameOf(realPath),
          viewer: null,
          outline: null,
          dirty: false,
          canUndo: false,
          canRedo: false,
          organize: false,
          ocr: null,
          ocrOffered: false,
          writer: null,
          docx,
        },
      ];
      activeId = id;
      await tick();
      const v = makeViewer(id, info);
      const saved = bench ? undefined : lastView(realPath);
      if (saved) v.restore(saved);
      patchTab(id, { viewer: v });
      activate(id);
      if (!bench && !docx)
        void recoveryOffer(info.doc)
          .then((when) => {
            if (when) restoreOffer = { tabId: id, name: nameOf(realPath), when };
          })
          .catch(() => {});
      void loadOutline(info.doc)
        .then((o) => patchTab(id, { outline: o }))
        .catch(() => patchTab(id, { outline: [] }));
      return { id, v };
    }
  }

  const isWriterFile = (p: string) => /\.edoc$/i.test(p);
  const writerFilter = () => [{ name: t("w.fileType"), extensions: ["edoc"] }];

  /** Opens a document to write: a saved one (`.edoc`), or a new one with null. */
  async function openWriter(path: string | null): Promise<Writer | null> {
    error = "";
    const existing = path ? tabs.find((x) => samePath(x.path, path)) : null;
    if (existing) {
      await activate(existing.id);
      return existing.writer;
    }
    let opened: WriterOpened;
    let mod: typeof import("./writer/writer");
    try {
      // The editor loads only when a document is written, not at start-up.
      [opened, mod] = await Promise.all([path ? writerOpen(path) : writerNew(), import("./writer/writer")]);
    } catch (e) {
      error = path ? `${nameOf(path)}: ${e}` : String(e);
      return null;
    }
    loadFonts();
    const id = nextId++;
    for (const x of tabs) x.viewer?.setActive(false);
    tabs = [
      ...tabs,
      {
        id,
        path: path ?? "",
        name: path ? nameOf(path) : t("w.untitled"),
        viewer: null,
        outline: null,
        dirty: false,
        canUndo: false,
        canRedo: false,
        organize: false,
        ocr: null,
        ocrOffered: false,
        writer: null,
        docx: false,
      },
    ];
    activeId = id;
    await tick();
    const w = new mod.Writer(hosts[id], opened, {
      pageBreak: t("w.pageBreakLabel"),
      preview: t("w.preview"),
      page: (n) => t("w.pageN", { n }),
    });
    w.onStatus = (s) => {
      const tab = tabs.find((x) => x.id === id);
      if (tab && (tab.dirty !== s.dirty || tab.canUndo !== s.canUndo || tab.canRedo !== s.canRedo))
        patchTab(id, { dirty: s.dirty, canUndo: s.canUndo, canRedo: s.canRedo });
      if (id === activeId) wstatus = s;
    };
    w.onError = (e) => (error = e);
    w.pickPicture = async () => {
      const r = await pickFile({
        filters: [{ name: t("tool.image"), extensions: ["png", "jpg", "jpeg", "gif", "webp"] }],
      });
      return typeof r === "string" ? writerPicture(w.id, normalize(r)) : null;
    };
    patchTab(id, { writer: w });
    if (path && !bench) remember(path, nameOf(path), 0, {} as ViewState);
    await activate(id);
    return w;
  }

  /** Saves the document being written in `tab` (`.edoc`), to a new file with `as`. */
  async function saveWriter(tab: Tab, as: boolean): Promise<boolean> {
    const w = tab.writer;
    if (!w) return false;
    let path = tab.path;
    if (as || !path) {
      const picked = await pickSavePath({
        defaultPath: path || `${tab.name}.edoc`,
        filters: writerFilter(),
      });
      if (!picked) return false;
      path = normalize(picked);
      if (!isWriterFile(path)) path += ".edoc";
    }
    try {
      await writerSave(w.id, path, w.setup, w.content());
      w.markSaved();
      patchTab(tab.id, { path, name: nameOf(path) });
      if (!bench) remember(path, nameOf(path), wstatus?.pages ?? 0, {} as ViewState);
      return true;
    } catch (e) {
      error = t("save.failed", { error: String(e) });
      return false;
    }
  }

  /** Lays out the active document and saves it as a PDF. */
  async function exportWriter() {
    const tab = active;
    const w = tab?.writer;
    if (!tab || !w) return;
    const base = tab.path ? tab.path.replace(/\.edoc$/i, "") : tab.name;
    const picked = await pickSavePath({ defaultPath: `${base}.pdf`, filters: pdfFilter });
    if (!picked) return;
    try {
      const out = await writerExport(w.id, normalize(picked), w.setup, w.content());
      notice = { text: t("w.exported", { name: nameOf(out) }), path: out };
    } catch (e) {
      error = t("w.exportFailed", { error: String(e) });
    }
  }

  /** A viewer for tab `id` showing `info`, wired to the toolbar and the editor. */
  function makeViewer(id: number, info: DocInfo): Viewer {
    const docx = isDocxTab(id);
    const v = new Viewer(hosts[id], info, transport);
    v.onUpdate = () => refresh(id);
    v.onExternalLink = (uri) => void openUrl(uri).catch((e) => (error = String(e)));
    v.onSelection = (has) => {
      if (id === activeId) hasSel = has;
    };
    v.onSnip = (page, rect) => void snip(v, page, rect);
    v.onCertSign = (page, rect) => {
      if (id !== activeId) return;
      setTool("select");
      const base: CertDraft = certDraft ?? {
        certPath: "",
        password: "",
        mode: "box",
        field: "",
        page: null,
        rect: null,
        picture: null,
        reason: "",
        location: "",
      };
      certDraft = { ...base, mode: "box", page, rect: rect as [number, number, number, number] };
      certDialog = true;
    };
    v.onItemsChanged = (c) => changed(id, c, false);
    v.onItemSelection = (items) => {
      if (id !== activeId) return;
      selItems = items;
      if (items.length) loadFonts();
    };
    v.onParagraph = (p) => {
      if (id !== activeId) return;
      editPara = p;
      if (p) loadFonts();
    };
    v.onObject = (o) => {
      if (id === activeId) editObj = o;
    };
    v.onNoText = (page) => {
      if (id !== activeId) return;
      if (!ocrInstalled) {
        error = t("etext.noText");
        return;
      }
      const tab = tabs.find((x) => x.id === id);
      if (tab?.ocr) return;
      notice = { text: t("etext.recognising", { page: page + 1 }), path: null, sticky: true };
      void startOcr([page], ocrOptions, ocrSkipText).catch((e) => {
        notice = null;
        error = String(e);
      });
    };
    v.onLink = (o) => {
      if (id === activeId) editLink = o;
    };
    v.onLostText = (text) => {
      // Never lost silently: on the clipboard, and in the notice until dismissed.
      void navigator.clipboard?.writeText(text).catch(() => {});
      notice = { text: t("etext.lost"), path: null, sticky: true, copy: text };
    };
    v.pickPicture = async () => {
      const r = await pickFile({ filters: [{ name: "JPEG, PNG", extensions: ["jpg", "jpeg", "png"] }] });
      return typeof r === "string" ? r : null;
    };
    v.onEditTable = (page, item) => (tableEdit = { page, item });
    void docMargins(info.doc)
      .then((m) => (v.margins = m))
      .catch(() => {});
    v.onError = (e) => (error = String(e));
    v.itemDefaults = () => ({
      text: { ...itemText },
      rtl: lang() === "ar",
      stroke: drawColor,
      fill: drawFill ? drawColor : null,
      width: drawWidth,
    });
    v.onAnnotOpen = (a) => {
      if (a.kind === "note" || a.kind === "freetext") noteEdit = { a, text: a.contents };
    };
    v.onAnnotSelect = (a) => {
      if (id === activeId) selAnnot = a;
    };
    v.onMeasure = (st) => {
      if (id === activeId) measureStatus = st;
    };
    v.onNoScale = (page) => {
      if (id === activeId) openScale(page, true);
    };
    v.onCalibrated = (page, from, to) => {
      if (id !== activeId || !scaleAsk) return;
      const back = scaleAsk.back;
      scaleAsk = { ...scaleAsk, page, drawn: { from, to }, hidden: false };
      setTool(back);
    };
    v.tool = tool;
    v.drawStyle = { width: drawWidth, fill: drawFill ? drawColor : null, color: drawColor };
    v.editor = {
      add: (n) =>
        runEdit(id, (doc) =>
          annotAdd(doc, {
            ...n,
            color: n.kind === "redact" ? REDACT_COLOR : drawColor,
            author: author || defaultAuthor,
          }),
        ),
      move: (aid, dx, dy) => runEdit(id, (doc) => annotMove(doc, aid, dx, dy)),
      resize: (aid, rect) => runEdit(id, (doc) => annotResize(doc, aid, rect)),
      place: (tl, page, rect) => void place(id, tl, page, rect),
      measure: (m) =>
        runEdit(id, (doc) => measureAdd(doc, { ...m, color: drawColor, author: author || defaultAuthor })),
      fields: () =>
        formFields(info.doc).then((f) => {
          if (f.length) void decideScripts(id, info.doc);
          return f;
        }),
      commitField: (fid, value) => runScriptEdit(id, (doc) => fieldCommit(doc, fid, value)),
      pressButton: (fid) => runScriptEdit(id, (doc) => fieldButton(doc, fid)),
      keystroke: (fid, value, change) => fieldKeystroke(info.doc, fid, value, change),
    };
    // A Word tab's view is a PDF made from the document: nothing is drawn on it.
    if (docx) v.editor = null;
    return v;
  }

  /**
   * Shows tab `tabId`'s document anew after its pages changed: a new viewer
   * at the same place, and the bookmarks read again (their pages moved).
   */
  function replaceViewer(tabId: number, info: DocInfo) {
    const tab = tabs.find((t) => t.id === tabId);
    const old = tab?.viewer;
    if (!tab || !old) return;
    const state = old.viewState();
    const isActive = tabId === activeId;
    old.destroy();
    if (tab.compare) {
      patchTab(tabId, { compare: null });
      if (tabId === activeId && sidebarPanel === "changes") sidebarPanel = "pages";
    }
    const v = makeViewer(tabId, info);
    v.restore(state);
    if (!isActive) v.setActive(false);
    patchTab(tabId, { viewer: v });
    if (isActive) {
      (window as unknown as { __viewer: Viewer }).__viewer = v;
      selAnnot = null;
      hasSel = false;
      refresh(tabId);
    }
    void loadOutline(info.doc)
      .then((o) => patchTab(tabId, { outline: o }))
      .catch(() => patchTab(tabId, { outline: [] }));
  }

  /** Asks whether to save `tab`'s changes. */
  function askUnsaved(tab: Tab): Promise<"save" | "discard" | "cancel"> {
    return new Promise((resolve) => (unsavedPrompt = { tab, resolve }));
  }

  function answerUnsaved(r: "save" | "discard" | "cancel") {
    const p = unsavedPrompt;
    unsavedPrompt = null;
    p?.resolve(r);
  }

  /** Lets `tab` close: saves or discards its changes as the reader chooses. False to keep it open. */
  async function releaseTab(tab: Tab): Promise<boolean> {
    if (tab.viewer?.textEdits.busy) {
      // A paragraph being typed is written first: it may make the tab dirty.
      await tab.viewer.textEdits.finish();
      tab = tabs.find((x) => x.id === tab.id) ?? tab;
    }
    if (!tab.dirty) return true;
    await activate(tab.id);
    const r = await askUnsaved(tab);
    if (r === "cancel") return false;
    if (r === "save") return tab.writer ? saveWriter(tab, false) : save(tab, false);
    if (tab.viewer) await recoveryDiscard(tab.viewer.info.doc).catch(() => {});
    return true;
  }

  async function closeTab(id: number) {
    const tab = tabs.find((t) => t.id === id);
    if (!tab || !(await releaseTab(tab))) return;
    const i = tabs.findIndex((t) => t.id === id);
    if (i < 0) return;
    const t = tabs[i];
    if (t.viewer) {
      if (!bench) remember(t.path, t.name, t.viewer.pageCount, t.viewer.viewState());
      void compareCancel(t.viewer.info.doc).catch(() => {});
      void closeDoc(t.viewer.info.doc);
      t.viewer.destroy();
    }
    if (t.writer) {
      void writerClose(t.writer.id).catch(() => {});
      t.writer.destroy();
      if (activeId === id) wstatus = null;
    }
    tabs = tabs.filter((x) => x.id !== id);
    delete hosts[id];
    if (activeId === id) {
      const next = tabs[Math.min(i, tabs.length - 1)];
      if (next) activate(next.id);
      else {
        activeId = 0;
        recent = recentFiles();
      }
    }
  }

  /**
   * Takes in a change: undo state on the tab, pages drawn again, annotations
   * and page items read again (`items` false when the item layer made it).
   */
  function changed(tabId: number, c: Changed, items = true) {
    patchTab(tabId, { dirty: c.status.dirty, canUndo: c.status.can_undo, canRedo: c.status.can_redo });
    if (c.info) {
      replaceViewer(tabId, c.info);
      if (tabId === activeId && comments !== null) void loadComments();
      return;
    }
    const v = tabs.find((t) => t.id === tabId)?.viewer;
    v?.invalidatePages(c.pages);
    v?.reloadAnnots(c.pages);
    // Scales may have changed (set, undone): measuring reads the pages again.
    v?.measure.refresh();
    if (items) v?.items.reload(c.pages);
    if (tabId === activeId && comments !== null) void loadComments();
    if (tabId === activeId && certSigs !== null) void loadCertSigs();
    if (tabId === activeId && a11yState !== null) void refreshA11y();
    if (tabId === activeId && auditState !== null) void refreshAudit();
  }

  /** Runs `fn` after the edits already asked for; its result or error is passed on. */
  function queued<T>(fn: () => Promise<T>): Promise<T> {
    const p = editQueue.then(fn);
    editQueue = p.then(
      () => {},
      () => {},
    );
    return p;
  }

  /**
   * The start of a queued agent edit of tab `id`, when its turn comes: the
   * call must still be wanted (`gate`), and the reader's open paragraph or
   * text box comes first (an edit, save or rewrite would close it).
   */
  async function agentTurn(id: number, gate: (() => Promise<void>) | undefined): Promise<Viewer> {
    await gate?.();
    const v = tabs.find((t) => t.id === id)?.viewer;
    if (!v) throw new AgentError(`tab ${id} was closed`);
    notEditing(v);
    return v;
  }

  /** What agents act through (M12, `agent.ts`): the ribbon's own paths, throwing instead of showing errors. */
  const agentHost: AgentHost = {
    tabs: () => tabs,
    activeId: () => activeId,
    async openTab(path, pw) {
      const realPath = normalize(path);
      const existing = tabs.find((t) => samePath(t.path, realPath));
      if (existing) {
        await activate(existing.id);
        return existing.id;
      }
      if (isDocxFile(realPath)) {
        let o: DocxOpened;
        try {
          o = await docxOpen(realPath, pw);
        } catch (e) {
          if (needsPassword(e))
            throw new AgentError(
              pw === null ? "the file needs a password: pass `password`" : "wrong password",
            );
          throw new AgentError(`${realPath}: ${e}`);
        }
        const { id } = await addPdfTab(realPath, o.info, true);
        patchTab(id, { dirty: o.status.dirty, canUndo: o.status.can_undo, canRedo: o.status.can_redo });
        return id;
      }
      let info: DocInfo;
      try {
        info = await openDoc(realPath, pw);
      } catch (e) {
        if (needsPassword(e))
          throw new AgentError(pw === null ? "the file needs a password: pass `password`" : "wrong password");
        throw new AgentError(`${realPath}: ${e}`);
      }
      const { id, v } = await addPdfTab(realPath, info);
      // A dynamic XFA form is answered as its converted copy (M25).
      await xfaFollow(id, v, pw, 0);
      return id;
    },
    async newDocument(path, size, pages, margins) {
      const out = await newDocument(normalize(path), size, pages, margins);
      return agentHost.openTab(out, null);
    },
    async closeTab(id, discard) {
      let tab = tabs.find((t) => t.id === id);
      if (!tab) throw new AgentError(`no tab ${id}`);
      if (tab.viewer?.textEdits.busy) {
        // A paragraph being typed is written first: it may make the tab dirty.
        await tab.viewer.textEdits.finish();
        tab = tabs.find((t) => t.id === id) ?? tab;
      }
      if (tab.dirty && discard) {
        if (tab.viewer) await recoveryDiscard(tab.viewer.info.doc).catch(() => {});
        patchTab(id, { dirty: false });
      }
      await closeTab(id);
    },
    async saveTab(id, path, gate) {
      const r = await queued(async () => {
        const v = await agentTurn(id, gate);
        return saveDoc(v.info.doc, path === null ? null : normalize(path));
      });
      patchTab(id, {
        xfa: null,
        path: r.path,
        name: nameOf(r.path),
        dirty: r.status.dirty,
        canUndo: r.status.can_undo,
        canRedo: r.status.can_redo,
      });
    },
    batch: (id, run, gate) =>
      queued(async () => {
        const v = await agentTurn(id, gate);
        const doc = v.info.doc;
        await editGroupBegin(doc);
        let ok = false;
        try {
          const r = await run(async (fn) => {
            const c = await fn(doc);
            changed(id, c);
            return c;
          });
          ok = true;
          return r;
        } finally {
          // A batch that failed part way is taken back whole.
          const c = await editGroupEnd(doc, ok).catch(() => null);
          if (c) changed(id, c);
        }
      }),
    async saveCopy(id, path, gate) {
      await queued(async () => {
        const v = await agentTurn(id, gate);
        return saveCopy(v.info.doc, normalize(path));
      });
    },
    activate: (id) => activate(id),
    docx: (id, fn, gate) =>
      queued(async () => {
        const v = await agentTurn(id, gate);
        const a = await fn(v.info.doc);
        docxChanged(id, a);
        return a;
      }),
    async saveDocx(id, path, how, gate) {
      const st = await queued(async () => {
        const v = await agentTurn(id, gate);
        return docxSave(v.info.doc, path === null ? null : normalize(path), how === "pdf", how === "copy");
      });
      patchTab(id, {
        path: st.path,
        name: nameOf(st.path),
        dirty: st.dirty,
        canUndo: st.can_undo,
        canRedo: st.can_redo,
      });
    },
    edit: (id, fn, gate) =>
      queued(async () => {
        const v = await agentTurn(id, gate);
        const c = await fn(v.info.doc);
        changed(id, c);
        return c;
      }),
    async scriptsReady(id) {
      const v = tabs.find((t) => t.id === id)?.viewer;
      if (v) await decideScripts(id, v.info.doc);
    },
    afterHistory(id) {
      tabs.find((t) => t.id === id)?.viewer?.reloadFields();
      reloadOutline(id);
    },
    author: () => author || defaultAuthor,
    colors: () => ({ markup: markupColor, draw: drawColor }),
    rewrite: (id, fn, gate) =>
      queued(async () => {
        const v = await agentTurn(id, gate);
        const r = await fn(v.info.doc);
        patchTab(id, {
          path: r.path,
          name: nameOf(r.path),
          dirty: r.status.dirty,
          canUndo: r.status.can_undo,
          canRedo: r.status.can_redo,
        });
        const all = [...Array(v.pageCount).keys()];
        v.invalidatePages(all);
        v.forgetText(all);
        v.reloadAnnots(all);
        v.items.reload(all);
        v.reloadFields();
        reloadOutline(id);
        if (comments !== null) void loadComments();
        if (certSigs !== null) void loadCertSigs();
        return r;
      }),
    ocrInstalled: () => ocrInstalled,
    async ocrStart(id, pages, options, skipText) {
      const tab = tabs.find((t) => t.id === id);
      const v = tab?.viewer;
      if (!tab || !v) throw new AgentError(`tab ${id} was closed`);
      if (tab.ocr) throw new AgentError("text recognition is already running in this tab; see ocr_status");
      const run = await ocrStart(v.info.doc, pages, v.shownPages(), { ...ocrOptions, ...options }, skipText);
      patchTab(id, { ocr: { run, done: 0, total: pages.length }, ocrOffered: true });
      return run;
    },
    async openWriter(path) {
      const w = await openWriter(path === null ? null : normalize(path));
      const tab = w && tabs.find((x) => x.writer === w);
      if (!tab) throw new AgentError(error || "the document could not be opened");
      return tab.id;
    },
    async saveWriter(id, path) {
      const w = tabs.find((x) => x.id === id)?.writer;
      if (!w) throw new AgentError(`tab ${id} is not a written document`);
      const p = normalize(path);
      await writerSave(w.id, p, w.setup, w.content());
      w.markSaved();
      patchTab(id, { path: p, name: nameOf(p) });
    },
    async exportWriter(id, path) {
      const w = tabs.find((x) => x.id === id)?.writer;
      if (!w) throw new AgentError(`tab ${id} is not a written document`);
      return writerExport(w.id, normalize(path), w.setup, w.content());
    },
    ocrStop(id) {
      const tab = tabs.find((t) => t.id === id);
      if (tab?.ocr) stopOcr(tab);
    },
  };
  // Rust-side agent tools find a tab's document through this list.
  $effect(() => {
    void tabs;
    untrack(() => syncTabs());
  });

  /**
   * Runs an edit of tab `tabId` after the ones before it, so they reach the
   * history in order.
   */
  function runEdit(tabId: number, fn: (doc: number) => Promise<Changed>): Promise<void> {
    const run = async () => {
      const tab = tabs.find((t) => t.id === tabId);
      const v = tab?.viewer;
      if (!tab || !v || refuseDocx(tab)) return;
      try {
        // A paragraph being typed is written first.
        await v.textEdits.finish();
        const c = await fn(v.info.doc);
        changed(tabId, c);
      } catch (e) {
        error = String(e);
      }
    };
    editQueue = editQueue.then(run);
    return editQueue;
  }

  /** `runEdit` for form scripts (M24), then what the scripts showed and asked for. */
  function runScriptEdit(
    tabId: number,
    fn: (doc: number) => Promise<ScriptChanged>,
  ): Promise<ScriptChanged | null> {
    let out: ScriptChanged | null = null;
    return runEdit(tabId, async (doc) => {
      out = await fn(doc);
      return out;
    }).then(() => {
      if (out) scriptEffects(tabId, out);
      return out;
    });
  }

  /** Shows what a form's scripts said and does what they asked for (M24). */
  function scriptEffects(tabId: number, c: ScriptChanged) {
    const v = tabs.find((x) => x.id === tabId)?.viewer;
    if (!c.ok && c.message) notice = { text: c.message, path: null };
    for (const e of c.effects.errors) notice = { text: t("scripts.error", { msg: e }), path: null };
    if (c.effects.alerts.length) scriptAlerts = [...scriptAlerts, ...c.effects.alerts];
    if (!v) return;
    v.applyFieldChanges(c);
    for (const r of c.effects.requests) {
      if (r.type === "print" && tabId === activeId) openPrint();
      else if (r.type === "page") v.goToPage(r.value);
      else if (r.type === "focus") v.focusFieldNamed(r.value);
    }
  }

  /**
   * Whether a tab's form scripts run (M24): not when Settings turns them
   * off; a file from the internet asks first; else they run. Once per tab.
   */
  function decideScripts(tabId: number, doc: number): Promise<void> {
    let p = scriptsDecided.get(tabId);
    if (!p) {
      p = decide(tabId, doc);
      scriptsDecided.set(tabId, p);
    }
    return p;
  }

  async function decide(tabId: number, doc: number) {
    try {
      const s = await formScripts(doc);
      if (!s.has_scripts) return;
      if (!scriptsOn) {
        await formScriptsAllow(doc, false);
        return;
      }
      const tab = tabs.find((x) => x.id === tabId);
      if (s.internet) scriptAsk = { tabId, name: tab ? nameOf(tab.path) : "" };
      else await allowScripts(tabId, true);
    } catch {
      // The form fills as a plain one.
    }
  }

  /** Lets a tab's scripts run, or not; allowed, the open action runs and fields show their formats. */
  async function allowScripts(tabId: number, yes: boolean) {
    await runScriptEdit(tabId, (doc) => formScriptsAllow(doc, yes));
    if (yes) tabs.find((x) => x.id === tabId)?.viewer?.reloadFields();
  }

  /** The Settings switch for form scripts. */
  function setScriptsOn(on: boolean) {
    scriptsOn = on;
    updateSettings({ scripts: on });
    for (const tab of tabs) {
      if (!tab.viewer || !scriptsDecided.has(tab.id)) continue;
      if (on) {
        scriptsDecided.delete(tab.id);
        void decideScripts(tab.id, tab.viewer.info.doc);
      } else {
        void formScriptsAllow(tab.viewer.info.doc, false).catch(() => {});
      }
    }
  }

  /** Edits the active tab (see `runEdit`). */
  function edit(fn: (tab: Tab, v: Viewer) => Promise<void>) {
    const tab = active;
    const v = tab?.viewer;
    if (!tab || !v || busy || refuseDocx(tab)) return;
    // A paragraph being typed is written first.
    editQueue = editQueue.then(() =>
      v.textEdits
        .finish()
        .then(() => fn(tab, v))
        .catch((e) => void (error = String(e))),
    );
  }

  function markup(kind: MarkupKind) {
    edit(async (tab, v) => {
      const parts = await v.selectionRects();
      for (const { page, rects } of parts) {
        changed(
          tab.id,
          await annotAdd(v.info.doc, {
            page,
            kind,
            rects,
            color: markupColor,
            opacity: 1,
            author: author || defaultAuthor,
          }),
        );
      }
      v.clearSelection();
    });
  }

  /** Undo or redo on a Word tab, after the changes already asked for. */
  function docxStep(redo: boolean) {
    const tab = active;
    const v = tab?.viewer;
    if (!tab || !v) return;
    void queued(() => (redo ? docxRedo(v.info.doc) : docxUndo(v.info.doc)))
      .then((a) => docxChanged(tab.id, a))
      .catch((e) => (error = String(e)));
  }

  function undo() {
    if (writer) return writer.undo();
    if (active?.docx) return docxStep(false);
    edit(async (tab, v) => {
      changed(tab.id, await editUndo(v.info.doc));
      v.reloadFields();
      reloadOutline(tab.id);
    });
  }

  function redo() {
    if (writer) return writer.redo();
    if (active?.docx) return docxStep(true);
    edit(async (tab, v) => {
      changed(tab.id, await editRedo(v.info.doc));
      v.reloadFields();
      reloadOutline(tab.id);
    });
  }

  /** Reads tab `tabId`'s bookmarks again (after they changed). */
  function reloadOutline(tabId: number) {
    const v = tabs.find((x) => x.id === tabId)?.viewer;
    if (!v) return;
    void loadOutline(v.info.doc)
      .then((o) => patchTab(tabId, { outline: o }))
      .catch(() => {});
  }

  /** Changes the active tab's bookmarks. */
  function editBookmarks(op: BookmarkOp) {
    const id = activeId;
    void runEdit(id, (doc) => bookmarkEdit(doc, op)).then(() => reloadOutline(id));
  }

  function setTool(t: Tool) {
    // Only reading tools on a Word tab's pages.
    if (t !== "select" && t !== "snip" && refuseDocx(active)) t = "select";
    tool = t;
    if (viewer) viewer.tool = t;
    if (t === "itext" || t === "itable") loadFonts();
  }

  /** Opens the scale dialog for `page` (M23); `missing` when measuring found no scale there. */
  function openScale(page = viewer?.currentPage() ?? 0, missing = false) {
    const back: Tool = tool === "mscale" ? "select" : tool;
    scaleAsk = { page, missing, drawn: null, back, hidden: false };
  }

  /** Sets the scale of `pages` as one undo step; the dialog shows an error. */
  async function applyScale(pages: number[], spec: ScaleSpec) {
    const tab = active;
    const v = tab?.viewer;
    if (!tab || !v || refuseDocx(tab)) return;
    const id = tab.id;
    await queued(async () => {
      await v.textEdits.finish();
      changed(id, await measureSetScale(v.info.doc, pages, spec));
    });
    // Measure on with the tool the reader had.
    if (scaleAsk && scaleAsk.back !== tool) setTool(scaleAsk.back);
  }

  function syncDrawStyle() {
    if (viewer) viewer.drawStyle = { width: drawWidth, fill: drawFill ? drawColor : null, color: drawColor };
  }

  /** Restyles the selected annotation, or sets the style for drawing. */
  function restyle(style: AnnotStyle) {
    const a = selAnnot;
    if (a && viewer) {
      const id = active!.id;
      void runEdit(id, (doc) => annotStyle(doc, a.id, style));
    }
  }

  const same = (a: number[], b: number[]) =>
    a.map((v) => v.toFixed(2)).join() === b.map((v) => v.toFixed(2)).join();
  /** The colour the swatches show: the selected annotation's, the drawing tool's, or text markup's. */
  const currentColor = $derived.by(() =>
    selAnnot ? selAnnot.color : tool !== "select" ? drawColor : markupColor,
  );

  function pickColor(c: number[]) {
    const a = selAnnot;
    if (a) {
      restyle({ color: c, ...(a.fill ? { fill: c } : {}) });
      if (a.kind === "highlight" || a.kind === "underline" || a.kind === "strikeout" || a.kind === "squiggly")
        markupColor = c;
      else drawColor = c;
    } else if (tool !== "select") {
      drawColor = c;
    } else {
      markupColor = c;
      updateSettings({ markupColor: c });
    }
    syncDrawStyle();
  }

  function pickWidth(w: number) {
    drawWidth = w;
    syncDrawStyle();
    if (selAnnot && selAnnot.kind !== "other") restyle({ width: w });
  }

  function toggleFill() {
    drawFill = !drawFill;
    syncDrawStyle();
    if (selAnnot && (selAnnot.kind === "square" || selAnnot.kind === "circle"))
      restyle({ fill: selAnnot.fill ? null : selAnnot.color });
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
      error = String(e);
    }
  }

  function deleteSelected() {
    const a = selAnnot;
    if (!a || !active) return;
    viewer?.selectAnnot(null);
    void runEdit(active.id, (doc) => annotRemove(doc, a.id));
  }

  /** A placing tool was used on tab `tabId`'s page `page`. */
  async function place(tabId: number, tl: Tool, page: number, rect: number[]) {
    const author_ = author || defaultAuthor;
    if (tl === "note") noteEdit = { create: { kind: "note", page, rect }, text: "" };
    else if (tl === "text") noteEdit = { create: { kind: "freetext", page, rect }, text: "" };
    else if (tl === "stamp")
      await runEdit(tabId, (doc) =>
        annotAdd(doc, {
          page,
          kind: "stamp",
          rect,
          label: stampWord,
          font_size: 20,
          color: drawColor,
          author: author_,
        }),
      );
    else if (tl === "tick" || tl === "cross") {
      // A mark 12 points across (or the box dragged), drawn as ink.
      const v = tabs.find((t) => t.id === tabId)?.viewer;
      const size = v?.info.pages[page];
      if (!size) return;
      let [x0, y0, x1, y1] = rect;
      if (Math.abs(x1 - x0) < 0.005) {
        const [hw, hh] = [6 / size.w, 6 / size.h];
        [x0, y0, x1, y1] = [x0 - hw, y0 - hh, x0 + hw, y0 + hh];
      }
      const [l, r] = [Math.min(x0, x1), Math.max(x0, x1)];
      const [tp, b] = [Math.min(y0, y1), Math.max(y0, y1)];
      const at = (fx: number, fy: number) => [l + (r - l) * fx, tp + (b - tp) * fy];
      const ink =
        tl === "tick"
          ? [[at(0.05, 0.55), at(0.38, 0.9), at(0.95, 0.1)]]
          : [
              [at(0.1, 0.1), at(0.9, 0.9)],
              [at(0.9, 0.1), at(0.1, 0.9)],
            ];
      await runEdit(tabId, (doc) =>
        annotAdd(doc, {
          page,
          kind: "ink",
          ink,
          width: Math.max(1, ((r - l) * size.w) / 8),
          color: [0, 0, 0],
          author: author_,
        }),
      );
    } else if (tl === "sign") {
      const png = signature;
      if (!png) {
        signDialog = true;
        return;
      }
      await runEdit(tabId, (doc) =>
        annotAdd(doc, { page, kind: "stamp", rect, image_data: png, color: [0, 0, 0], author: author_ }),
      );
    } else if (tl === "image") {
      const path = await pickFile({
        filters: [{ name: t("tool.image"), extensions: ["png", "jpg", "jpeg"] }],
      });
      if (typeof path !== "string") return;
      await runEdit(tabId, (doc) =>
        annotAdd(doc, { page, kind: "stamp", rect, image_path: path, color: drawColor, author: author_ }),
      );
    }
  }

  function pickTextSize(size: number) {
    textSize = size;
    const a = selAnnot;
    if (a && (a.kind === "freetext" || (a.kind === "stamp" && a.label))) restyle({ font_size: size });
  }

  function answerRestore(keep: boolean) {
    const o = restoreOffer;
    restoreOffer = null;
    const v = o && tabs.find((t) => t.id === o.tabId)?.viewer;
    if (!o || !v) return;
    if (keep) void runEdit(o.tabId, (doc) => recoveryRestore(doc)).then(() => v.reloadFields());
    else void recoveryDiscard(v.info.doc).catch(() => {});
  }

  // ------------------------------------------------------- organise pages

  function setOrganize(on: boolean, page?: number) {
    const tab = active;
    if (!tab?.viewer) return;
    if (!on && page !== undefined) tab.viewer.navigate(page);
    patchTab(tab.id, { organize: on });
    if (!on) void tick().then(() => viewer?.scroller.focus());
  }

  /** Runs a page change on the active tab; errors show and are passed on. */
  async function pageEdit(fn: (doc: number) => Promise<Changed>): Promise<void> {
    const tab = active;
    if (!tab?.viewer || busy) return;
    let failed: unknown = null;
    await runEdit(tab.id, async (doc) => {
      try {
        return await fn(doc);
      } catch (e) {
        failed = e;
        throw e;
      }
    });
    if (failed) throw failed;
  }

  const pdfFilter = [{ name: "PDF", extensions: ["pdf"] }];
  const baseName = (path: string) => nameOf(path).replace(/\.pdf$/i, "");

  async function insertPages(kind: InsertKind, at: number) {
    const v = viewer;
    if (!v) return;
    if (kind === "blank") {
      // The size of the page before (or after) it.
      const p = v.info.pages[Math.max(0, Math.min(at - 1, v.info.page_count - 1))];
      await pageEdit((doc) => pagesInsertBlank(doc, at, p.w, p.h, 1)).catch(() => {});
    } else if (kind === "images") {
      const r = await pickFile({
        multiple: true,
        filters: [{ name: t("tool.image"), extensions: ["png", "jpg", "jpeg"] }],
      });
      const paths = Array.isArray(r) ? r : typeof r === "string" ? [r] : [];
      if (paths.length) await pageEdit((doc) => pagesInsertImages(doc, at, paths)).catch(() => {});
    } else {
      const r = await pickFile({ multiple: true, filters: pdfFilter });
      const paths = Array.isArray(r) ? r : typeof r === "string" ? [r] : [];
      // Each file's pages after the previous file's.
      for (const p of paths.reverse()) await pageEdit((doc) => pagesInsertPdf(doc, at, p)).catch(() => {});
    }
  }

  async function extractPages(pages: number[]) {
    const tab = active;
    const v = viewer;
    if (!tab || !v || !pages.length) return;
    const sorted = [...pages].sort((a, b) => a - b);
    const label =
      sorted.length === 1 ? `${sorted[0] + 1}` : `${sorted[0] + 1}-${sorted[sorted.length - 1] + 1}`;
    const dir = tab.path.slice(0, tab.path.length - nameOf(tab.path).length);
    const target = await pickSavePath({
      defaultPath: `${dir}${baseName(tab.path)} (${t("org.pagesWord")} ${label}).pdf`,
      filters: pdfFilter,
    });
    if (!target) return;
    try {
      const out = await pagesExport(v.info.doc, sorted, normalize(target));
      notice = { text: t("org.extracted", { n: sorted.length, name: nameOf(out) }), path: out };
    } catch (e) {
      error = String(e);
    }
  }

  async function splitPages(parts: Part[]): Promise<string[] | null> {
    const tab = active;
    const v = viewer;
    if (!tab || !v) return null;
    const folder = await pickFile({ directory: true, title: t("split.folder") });
    if (typeof folder !== "string") return null;
    const written = await pagesSplit(v.info.doc, parts, normalize(folder));
    notice = { text: t("split.done", { n: written.length }), path: written[0] ?? null };
    return written;
  }

  async function cropPages(pages: number[], margins: number[] | null) {
    const v = viewer;
    if (!v) return;
    const crops = pages.map((page) => {
      if (!margins) return { page, margins: null };
      const p = v.info.pages[page];
      const [l, tp, r, b] = margins;
      return { page, margins: [l / p.w, tp / p.h, r / p.w, b / p.h] };
    });
    await pageEdit((doc) => pagesCrop(doc, crops));
  }

  async function combine(paths: string[]): Promise<boolean> {
    const first = paths[0];
    const dir = first.slice(0, first.length - nameOf(first).length);
    const target = await pickSavePath({
      defaultPath: `${dir}${t("merge.defaultName")}.pdf`,
      filters: pdfFilter,
    });
    if (!target) return false;
    const out = await mergeFiles(paths, normalize(target));
    await open(out);
    return true;
  }

  /** Makes a new document of empty pages and opens it. */
  async function makeNew(size: number[], pages: number, margins: number[]): Promise<boolean> {
    const target = await pickSavePath({ defaultPath: `${t("new.defaultName")}.pdf`, filters: pdfFilter });
    if (!target) return false;
    const out = await newDocument(normalize(target), size, pages, margins);
    const v = await open(out);
    if (v) setTool("itext");
    return true;
  }

  /** Makes a PDF of pictures, opens it, and recognises its text if asked. */
  async function makePictures(paths: string[], size: number[] | null, ocr: boolean): Promise<boolean> {
    const first = paths[0];
    const dir = first.slice(0, first.length - nameOf(first).length);
    const target = await pickSavePath({
      defaultPath: `${dir}${t("pics.defaultName")}.pdf`,
      filters: pdfFilter,
    });
    if (!target) return false;
    const out = await imagesToPdf(paths, normalize(target), size);
    const v = await open(out);
    if (ocr && v) {
      await tick();
      await startOcr([...Array(v.pageCount).keys()], ocrOptions, false);
    }
    return true;
  }

  // ------------------------------------------------------------- signing

  function chooseSignature(png: string) {
    signature = png;
    signMenu = false;
    setTool("sign");
  }

  function addSignature(png: string, keep: boolean) {
    if (keep) {
      signatures = [png, ...signatures.filter((s) => s !== png)].slice(0, 12);
      void saveSignatures(signatures).catch((e) => (error = String(e)));
    }
    chooseSignature(png);
  }

  function forgetSignature(png: string) {
    signatures = signatures.filter((s) => s !== png);
    if (signature === png) signature = null;
    void saveSignatures(signatures).catch((e) => (error = String(e)));
  }

  function flatten() {
    flattenAsk = false;
    const tab = active;
    if (tab) void runEdit(tab.id, (doc) => flattenDoc(doc));
  }

  async function openProtect() {
    const v = active?.viewer;
    if (!v) return;
    try {
      const [info, signed] = await Promise.all([
        securityInfo(v.info.doc),
        docIsSigned(v.info.doc).catch(() => false),
      ]);
      dialogSigned = signed;
      protectInfo = info;
    } catch (e) {
      error = String(e);
    }
  }

  /** Saves the active document protected as `p`; an error message, or null. */
  function applyProtection(p: Protection, allowBreakSignatures = false): Promise<string | null> {
    const tab = active;
    const v = tab?.viewer;
    if (!tab || !v) return Promise.resolve(null);
    const run = editQueue.then(async () => {
      try {
        const r = await protectDoc(v.info.doc, p, null, allowBreakSignatures);
        patchTab(tab.id, {
          path: r.path,
          name: nameOf(r.path),
          dirty: r.status.dirty,
          canUndo: r.status.can_undo,
          canRedo: r.status.can_redo,
        });
        notice = { text: t(p.kind === "remove" ? "prot.removed" : "prot.done"), path: null };
        if (certSigs !== null) void loadCertSigs();
        return null;
      } catch (e) {
        return String(e);
      }
    });
    editQueue = run.then(() => {});
    return run;
  }

  async function openProperties() {
    const v = active?.viewer;
    if (!v) return;
    try {
      propsInfo = await docProperties(v.info.doc);
    } catch (e) {
      error = String(e);
    }
  }

  /** Changes the active document's properties (an undo step); an error message, or null. */
  function applyProperties(p: Properties): Promise<string | null> {
    const tab = active;
    const v = tab?.viewer;
    if (!tab || !v) return Promise.resolve(null);
    const run = editQueue.then(async () => {
      try {
        changed(tab.id, await propsSet(v.info.doc, p));
        return null;
      } catch (e) {
        return String(e);
      }
    });
    editQueue = run.then(() => {});
    return run;
  }

  async function openClean() {
    const v = active?.viewer;
    if (!v) return;
    try {
      const [found, signed] = await Promise.all([
        hiddenData(v.info.doc),
        docIsSigned(v.info.doc).catch(() => false),
      ]);
      dialogSigned = signed;
      cleanFound = found;
    } catch (e) {
      error = String(e);
    }
  }

  async function openCompress() {
    const v = active?.viewer;
    if (!v) return;
    try {
      const [props, signed] = await Promise.all([
        docProperties(v.info.doc),
        docIsSigned(v.info.doc).catch(() => false),
      ]);
      dialogSigned = signed;
      compressSize = props.size;
    } catch (e) {
      error = String(e);
    }
  }

  async function openRedactAsk() {
    const v = active?.viewer;
    if (!v) return;
    dialogSigned = await docIsSigned(v.info.doc).catch(() => false);
    redactBreakOk = false;
    redactAsk = true;
  }

  /** Reads every certificate signature of the active document for the Signatures panel (M18). */
  async function loadCertSigs() {
    const v = viewer;
    if (!v) return;
    if (active?.docx) {
      certSigs = [];
      return;
    }
    try {
      const list = await signaturesCheck(v.info.doc);
      if (v === viewer) certSigs = list;
    } catch (e) {
      certSigs = [];
      error = String(e);
    }
  }

  function openSignaturesPanel() {
    if (!viewer) return;
    if (!sidebarOpen) {
      sidebarOpen = true;
      updateSettings({ sidebarOpen: true });
    }
    setPanel("signatures");
  }

  async function openPdfa(level: PdfaLevel = pdfaState?.level ?? "PDF/A-2b") {
    if (refuseDocx(active)) return;
    const v = viewer;
    if (!v) return;
    pdfaState = { level, report: pdfaState?.report ?? null, checking: true };
    if (!sidebarOpen) {
      sidebarOpen = true;
      updateSettings({ sidebarOpen: true });
    }
    sidebarPanel = "pdfa";
    try {
      const report = await pdfaCheck(v.info.doc, level);
      if (v === viewer) pdfaState = { level, report, checking: false };
    } catch (e) {
      if (v === viewer) pdfaState = { level, report: null, checking: false };
      error = String(e);
    }
  }

  function closePdfa() {
    pdfaState = null;
    if (sidebarPanel === "pdfa") sidebarPanel = "pages";
  }

  async function refreshA11y() {
    const v = viewer;
    if (!v || active?.docx) return;
    const stem = (active?.name ?? "document").replace(/\.pdf$/i, "");
    a11yState = {
      report: a11yState?.report ?? null,
      checking: true,
      defaultTitle: a11yState?.defaultTitle ?? stem,
    };
    try {
      const [report, props] = await Promise.all([
        a11yCheck(v.info.doc),
        docProperties(v.info.doc).catch(() => null),
      ]);
      if (v === viewer)
        a11yState = {
          report,
          checking: false,
          defaultTitle: props?.title?.trim() || stem,
        };
    } catch (e) {
      if (v === viewer) a11yState = { report: null, checking: false, defaultTitle: stem };
      error = String(e);
    }
  }

  async function openA11y() {
    if (refuseDocx(active)) return;
    if (!viewer) return;
    if (!sidebarOpen) {
      sidebarOpen = true;
      updateSettings({ sidebarOpen: true });
    }
    sidebarPanel = "a11y";
    await refreshA11y();
  }

  function closeA11y() {
    a11yState = null;
    if (sidebarPanel === "a11y") sidebarPanel = "pages";
  }

  function applyA11yLang(code: string) {
    const tab = active;
    if (!tab) return;
    void runEdit(tab.id, (doc) => a11yFixLanguage(doc, code)).then(() => {
      notice = { text: t("a11y.fixedLang", { lang: code }), path: null };
      void refreshA11y();
    });
  }

  function applyA11yTitle(title: string | null) {
    const tab = active;
    if (!tab) return;
    void runEdit(tab.id, (doc) => a11yFixTitle(doc, title)).then(() => {
      notice = { text: t("a11y.fixedTitle"), path: null };
      void refreshA11y();
    });
  }

  async function saveA11yHtmlReport() {
    const v = viewer;
    if (!v) return;
    const { stem, dir } = exportNames();
    const target = await pickSavePath({
      title: t("a11y.reportTitle"),
      defaultPath: `${dir}${stem}-accessibility.html`,
      filters: [{ name: "HTML", extensions: ["html"] }],
    });
    if (!target) return;
    try {
      const savedPath = await a11ySaveReport(v.info.doc, target, lang());
      notice = { text: t("a11y.reportSaved", { name: nameOf(savedPath) }), path: savedPath };
    } catch (e) {
      error = String(e);
    }
  }

  async function refreshAudit() {
    const v = viewer;
    if (!v) return;
    auditState = { report: auditState?.report ?? null, checking: true };
    try {
      const report = await redactionAudit(v.info.doc);
      if (v === viewer) auditState = { report, checking: false };
    } catch (e) {
      error = String(e);
      if (v === viewer) auditState = { report: null, checking: false };
    }
  }

  async function openAudit() {
    if (refuseDocx(active)) return;
    if (!viewer) return;
    if (!sidebarOpen) {
      sidebarOpen = true;
      updateSettings({ sidebarOpen: true });
    }
    sidebarPanel = "audit";
    await refreshAudit();
  }

  function closeAudit() {
    auditState = null;
    if (sidebarPanel === "audit") sidebarPanel = "pages";
  }

  function showAuditFinding(f: AuditFinding) {
    const v = viewer;
    if (!v) return;
    v.navigate(f.page, Math.max(0, f.rect[1] - 0.08));
  }

  async function exportCommentsFile() {
    if (refuseDocx(active)) return;
    const v = viewer;
    if (!v) return;
    const { stem, dir } = exportNames();
    const target = await pickSavePath({
      defaultPath: `${dir}${stem}.xfdf`,
      filters: [{ name: t("xdata.commentsXfdf"), extensions: ["xfdf"] }],
    });
    if (!target) return;
    try {
      const saved = await commentsExport(v.info.doc, normalize(target));
      notice = { text: t("xdata.exported", { name: nameOf(saved) }), path: saved };
    } catch (e) {
      error = String(e);
    }
  }

  async function importDataFile() {
    if (refuseDocx(active)) return;
    const tab = active;
    const v = tab?.viewer;
    if (!tab || !v) return;
    const picked = await pickFile({
      title: t("xdata.pickImport"),
      filters: [{ name: t("xdata.pickImport"), extensions: ["xfdf", "fdf", "xml", "csv", "txt"] }],
    });
    const path = typeof picked === "string" ? normalize(picked) : null;
    if (!path) return;
    try {
      let counts = { comments: 0, fields: 0 };
      await runEdit(tab.id, async (doc) => {
        const r = await dataImport(doc, path);
        counts = { comments: r.comments, fields: r.fields };
        return r;
      });
      if (counts.fields > 0) v.reloadFields();
      const text =
        counts.comments > 0 && counts.fields > 0
          ? t("xdata.importedBoth", { comments: counts.comments, fields: counts.fields })
          : counts.fields > 0
            ? t("xdata.importedFields", { n: counts.fields })
            : t("xdata.importedComments", { n: counts.comments });
      notice = { text, path: null };
    } catch (e) {
      error = String(e);
    }
  }

  async function openCertSign(field?: string) {
    if (refuseDocx(active)) return;
    const v = active?.viewer;
    if (!v) return;
    let unsigned: string[] = [];
    try {
      const list = await signaturesCheck(v.info.doc);
      if (v === viewer) certSigs = list;
      unsigned = list.filter((s) => !s.signed && !s.read_only).map((s) => s.field);
    } catch {
      // Leave empty if signature fields cannot be read.
    }
    certFields = unsigned;
    const pickedField = field ?? (unsigned.length ? unsigned[0] : "");
    certDraft = {
      certPath: certDraft?.certPath ?? "",
      password: "",
      mode: field ? "field" : unsigned.length ? "field" : "box",
      field: pickedField,
      page: null,
      rect: null,
      picture: null,
      reason: "",
      location: "",
    };
    certDialog = true;
  }

  function startCertBoxDraw(draft: CertDraft) {
    certDraft = draft;
    certDialog = false;
    setTool("certsign");
  }

  function applyCertSign(req: SignCertRequest): Promise<string | null> {
    const tab = active;
    const v = tab?.viewer;
    if (!tab || !v) return Promise.resolve(null);
    const run = editQueue.then(async () => {
      try {
        await v.textEdits.finish();
        const r = await signCertificate(v.info.doc, req);
        patchTab(tab.id, {
          path: r.path,
          name: nameOf(r.path),
          dirty: r.status.dirty,
          canUndo: r.status.can_undo,
          canRedo: r.status.can_redo,
        });
        const all = [...Array(v.pageCount).keys()];
        v.invalidatePages(all);
        v.forgetText(all);
        v.reloadAnnots(all);
        v.items.reload(all);
        v.reloadFields();
        notice = {
          text: t(r.left_out ? "csig.doneLeftOut" : "csig.done", { signer: r.signer, field: r.field }),
          path: null,
        };
        if (comments !== null) void loadComments();
        if (sidebarOpen && sidebarPanel === "signatures") void loadCertSigs();
        else certSigs = null;
        return null;
      } catch (e) {
        return String(e);
      }
    });
    editQueue = run.then(() => {});
    return run;
  }

  /**
   * Saves the active document written anew by `fn` (cleaned, compressed),
   * then shows it again from the saved file and tells `message`; an error
   * message, or null.
   */
  function rewriteSave<R extends Saved>(
    fn: (doc: number) => Promise<R>,
    message: (r: R) => string,
  ): Promise<string | null> {
    const tab = active;
    const v = tab?.viewer;
    if (!tab || !v) return Promise.resolve(null);
    const run = editQueue.then(async () => {
      try {
        // A paragraph being typed is written first.
        await v.textEdits.finish();
        const r = await fn(v.info.doc);
        patchTab(tab.id, {
          path: r.path,
          name: nameOf(r.path),
          dirty: r.status.dirty,
          canUndo: r.status.can_undo,
          canRedo: r.status.can_redo,
        });
        const all = [...Array(v.pageCount).keys()];
        v.invalidatePages(all);
        v.forgetText(all);
        v.reloadAnnots(all);
        v.items.reload(all);
        notice = { text: message(r), path: null };
        if (comments !== null) void loadComments();
        if (certSigs !== null) void loadCertSigs();
        return null;
      } catch (e) {
        return String(e);
      }
    });
    editQueue = run.then(() => {});
    return run;
  }

  const applyClean = (c: Clean, allowBreakSignatures = false) =>
    rewriteSave(
      (doc) => cleanDoc(doc, c, null, allowBreakSignatures),
      () => t("clean.done"),
    );

  const applyCompress = (level: CompressLevel, allowBreakSignatures = false) =>
    rewriteSave(
      (doc) => compressDoc(doc, level, null, allowBreakSignatures),
      (r) =>
        r.compressed.after < r.compressed.before
          ? t("compress.done", {
              before: formatSize(r.compressed.before),
              after: formatSize(r.compressed.after),
            })
          : t("compress.same"),
    );

  /** Arrow keys, Home and End move between the ribbon's tabs (reversed right to left). */
  function ribbonKey(e: KeyboardEvent) {
    const list = [...(e.currentTarget as HTMLElement).querySelectorAll<HTMLButtonElement>("[role=tab]")];
    const at = list.indexOf(document.activeElement as HTMLButtonElement);
    if (at < 0) return;
    const rtl = document.documentElement.dir === "rtl";
    const step = { ArrowRight: rtl ? -1 : 1, ArrowLeft: rtl ? 1 : -1 }[e.key];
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

  /** The active document's name without .pdf, and its folder. */
  function exportNames(): { stem: string; dir: string } {
    const path = active?.path ?? "";
    const name = active?.name ?? "document";
    return { stem: name.replace(/\.pdf$/i, ""), dir: path.slice(0, path.length - nameOf(path).length) };
  }

  /** Saves the active document with its redaction marks applied. */
  function applyRedactions() {
    const allowBreak = redactBreakOk;
    redactAsk = false;
    const tab = active;
    const v = tab?.viewer;
    if (!tab || !v) return;
    editQueue = editQueue.then(async () => {
      try {
        const r = await redactApply(v.info.doc, null, allowBreak);
        patchTab(tab.id, {
          path: r.path,
          name: nameOf(r.path),
          dirty: r.status.dirty,
          canUndo: r.status.can_undo,
          canRedo: r.status.can_redo,
        });
        const all = [...Array(v.pageCount).keys()];
        v.invalidatePages(all);
        v.forgetText(all);
        v.reloadAnnots(all);
        v.items.reload(all);
        if (tool === "redact") setTool("select");
        const d = r.redacted;
        notice = {
          text: t("redact.done", {
            glyphs: d.glyphs,
            images: d.images,
            paths: d.paths,
            annots: d.annots,
            fields: d.fields,
          }),
          path: null,
        };
        if (comments !== null) void loadComments();
        if (certSigs !== null) void loadCertSigs();
      } catch (e) {
        error = String(e);
      }
    });
  }

  function saveNote() {
    const n = noteEdit;
    noteEdit = null;
    if (n?.marks && active && n.text.trim()) {
      const tabId = active.id;
      for (const { page, rects } of n.marks)
        void runEdit(tabId, (doc) =>
          annotAdd(doc, {
            page,
            kind: "highlight",
            rects,
            color: markupColor,
            opacity: 1,
            contents: n.text,
            author: author || defaultAuthor,
          }),
        );
      viewer?.clearSelection();
      viewer?.scroller.focus();
      return;
    }
    const c = n?.create;
    if (n && c && active && n.text.trim()) {
      const tabId = active.id;
      void runEdit(tabId, (doc) =>
        annotAdd(doc, {
          page: c.page,
          kind: c.kind,
          rect: c.rect,
          contents: n.text,
          font_size: textSize,
          color: c.kind === "note" ? [1, 0.85, 0.2] : drawColor,
          author: author || defaultAuthor,
        }),
      );
      viewer?.scroller.focus();
      return;
    }
    if (!n?.a) return;
    const a = n.a;
    if (active) void runEdit(active.id, (doc) => annotStyle(doc, a.id, { contents: n.text }));
    viewer?.scroller.focus();
  }

  /** Reads every annotation of the active document for the Comments panel. */
  async function loadComments() {
    const v = viewer;
    if (!v) return;
    try {
      const all = await annotsAll(v.info.doc);
      if (v === viewer) comments = all;
    } catch (e) {
      comments = [];
      error = String(e);
    }
  }

  /** Goes to an annotation from the Comments panel and selects it. */
  function showComment(a: AnnotView) {
    const v = viewer;
    if (!v) return;
    setTool("select");
    v.navigate(a.page, Math.max(0, a.rect[1] - 0.05));
    v.selectAnnot(a);
  }

  /** Saves `tab`, to a new file with `as`. Returns true when saved. */
  async function save(tab: Tab, as: boolean, skipAuditOffer = false): Promise<boolean> {
    if (tab.docx) return saveDocx(tab, as);
    const v = tab.viewer;
    if (!v) return false;
    if (!skipAuditOffer && !bench) {
      try {
        if (await hasRedactMarks(v.info.doc)) {
          saveAuditAsk = { tab, as };
          return false;
        }
      } catch {
        // Proceed with save if the check cannot run on this file.
      }
    }
    let path: string | null = null;
    // A converted XFA form (M25) is never saved over its original unasked.
    const xfa = tab.xfa;
    if (as || xfa) {
      path = await pickSavePath({
        defaultPath: xfa ? convertedName(xfa.original) : tab.path,
        filters: [{ name: "PDF", extensions: ["pdf"] }],
      });
      if (!path) return false;
      path = normalize(path);
      if (xfa && samePath(path, xfa.original) && !(await askXfaReplace(nameOf(xfa.original)))) return false;
    }
    try {
      // A paragraph being typed is saved with the rest.
      await v.textEdits.finish();
      const r = await saveDoc(v.info.doc, path);
      patchTab(tab.id, {
        xfa: null,
        path: r.path,
        name: nameOf(r.path),
        dirty: r.status.dirty,
        canUndo: r.status.can_undo,
        canRedo: r.status.can_redo,
      });
      return true;
    } catch (e) {
      error = t("save.failed", { error: String(e) });
      return false;
    }
  }

  function saveActive(as: boolean) {
    const tab = active;
    if (tab?.writer && !busy) {
      busy = true;
      void saveWriter(tab, as).finally(() => (busy = false));
      return;
    }
    if (tab && !busy) {
      busy = true;
      // After the edits already asked for.
      editQueue = editQueue.then(() => save(tab, as).then(() => {})).finally(() => (busy = false));
    }
  }

  function cycleTab(dir: number) {
    if (tabs.length < 2) return;
    const i = tabs.findIndex((t) => t.id === activeId);
    activate(tabs[(i + dir + tabs.length) % tabs.length].id);
  }

  async function openDialog() {
    const picked = await pickFile({
      multiple: true,
      filters: [
        { name: `PDF, ${t("docx.fileType")}, ${t("w.fileType")}`, extensions: ["pdf", "docx", "edoc"] },
        { name: "PDF", extensions: ["pdf"] },
        { name: t("docx.fileType"), extensions: ["docx"] },
        ...writerFilter(),
      ],
    });
    const paths = Array.isArray(picked) ? picked : typeof picked === "string" ? [picked] : [];
    for (const p of paths) await open(p);
  }

  function submitPassword(e: SubmitEvent) {
    e.preventDefault();
    if (pwPrompt?.then) {
      const then = pwPrompt.then;
      pwPrompt = null;
      then(password);
      password = "";
    } else if (pwPrompt) void open(pwPrompt.path, password);
  }

  // ------------------------------------------------------------ compare (M16)

  /** Picks the older version of the active document and compares the two. */
  async function openCompare() {
    if (!active?.viewer) return;
    const r = await pickFile({ title: t("cmp.pickOlder"), filters: pdfFilter });
    if (typeof r === "string") await compareWith(r);
  }

  /**
   * Compares the active document (the newer version) with the file at
   * `older` and shows the changes on its pages; the answer, or null when it
   * failed, was cancelled or waits for a password.
   */
  async function compareWith(older: string, pw: string | null = null): Promise<Compared | null> {
    const tab = active;
    const v = tab?.viewer;
    if (!tab || !v) return null;
    const path = normalize(older);
    const doc = v.info.doc;
    // A paragraph being typed is written first: its page is read whole.
    await v.textEdits.finish();
    cmpMod ??= await import("./compare");
    const reading = (done: number, total: number) =>
      (notice = { text: t("cmp.reading", { done, total }), path: null, sticky: true });
    reading(0, 0);
    const off = await listen<CompareProgress>("compare-progress", (e) => {
      if (e.payload.doc === doc) reading(e.payload.done, e.payload.total);
    });
    let r: Compared;
    try {
      r = await compareFiles(doc, path, pw);
    } catch (e) {
      notice = null;
      if (needsPassword(e)) {
        pwPrompt = { path, wrong: pw !== null, then: (p) => void compareWith(path, p) };
        password = "";
        await tick();
        pwField?.focus();
      } else error = `${nameOf(path)}: ${e}`;
      return null;
    } finally {
      off();
    }
    notice = null;
    if (!r.complete || !tabs.some((x) => x.id === tab.id && x.viewer === v)) return null;
    showCompare(tab.id, { other: path, otherPw: pw, side: "new", result: r, current: -1 });
    if (r.old_words === 0 && r.new_words === 0) notice = { text: t("cmp.noText"), path: null };
    else if (!r.changes.length) notice = { text: t("cmp.identical"), path: null };
    else if (r.no_text_old.length || r.no_text_new.length)
      notice = { text: t("cmp.noTextPages", { n: r.no_text_old.length + r.no_text_new.length }), path: null };
    return r;
  }

  /** Compare's code (M16), loaded on first use: nothing of it at start-up. */
  let cmpMod: typeof import("./compare") | null = null;

  /** Shows `c` on the tab's pages and in the Changes panel. */
  function showCompare(tabId: number, c: TabCompare) {
    const v = tabs.find((x) => x.id === tabId)?.viewer;
    if (!v || !cmpMod) return;
    patchTab(tabId, { compare: c });
    v.setCompare(cmpMod.marksFor(c.result, c.side), c.current);
    if (tabId === activeId) {
      sidebarOpen = true;
      sidebarPanel = "changes";
    }
  }

  /** Ends the tab's comparison: its marks go and the Changes panel closes. */
  function endCompare(tabId: number) {
    const tab = tabs.find((x) => x.id === tabId);
    if (!tab?.compare) return;
    tab.viewer?.setCompare(null);
    patchTab(tabId, { compare: null });
    if (tabId === activeId && sidebarPanel === "changes") sidebarPanel = "pages";
  }

  function pickChange(i: number) {
    const tab = active;
    if (!tab?.compare || !tab.viewer) return;
    patchTab(tab.id, { compare: { ...tab.compare, current: i } });
    tab.viewer.showChange(i);
  }

  /** Shows the comparison on the other file's tab (opened as Open would). */
  async function swapCompare() {
    const tab = active;
    const c = tab?.compare;
    if (!tab || !c) return;
    const v = await open(c.other, c.otherPw);
    const other = tabs.find((x) => x.viewer === v);
    if (!v || !other || other.id === tab.id) return;
    endCompare(tab.id);
    showCompare(other.id, {
      other: tab.path,
      otherPw: null,
      side: c.side === "new" ? "old" : "new",
      result: c.result,
      current: c.current,
    });
    if (c.current >= 0) v.showChange(c.current);
  }

  const compareView: CompareView | null = $derived.by(() => {
    const c = active?.compare;
    if (!c) return null;
    return {
      result: c.result,
      side: c.side,
      other: nameOf(c.other),
      current: c.current,
      onpick: pickChange,
      onswap: () => void swapCompare(),
      onclose: () => active && endCompare(active.id),
    };
  });

  // The status bar's zoom slider runs from 20% to 500%, with 100% in the middle.
  function greeting() {
    const h = new Date().getHours();
    return t(h < 12 ? "rib.morning" : h < 18 ? "rib.afternoon" : "rib.evening");
  }

  function zoomToSlider(pct: number) {
    return Math.min(100, Math.max(0, 50 + (50 * Math.log(pct / 100)) / Math.log(5)));
  }
  function sliderToZoom(v: number) {
    return 100 * Math.pow(5, (v - 50) / 50);
  }
  function setZoomPct(pct: number) {
    viewer?.setZoom(pct / 100 / (72 / 96));
  }

  function zoomBy(k: number) {
    viewer?.setZoom(viewer.zoom * k);
  }

  function goToTyped() {
    const n = parseInt(pageInput, 10);
    if (viewer && Number.isFinite(n)) viewer.navigate(n - 1);
    editingPage = false;
    pageInput = String(page + 1);
    viewer?.scroller.focus();
  }

  function toggleSidebar() {
    sidebarOpen = !sidebarOpen;
    if (sidebarOpen && sidebarPanel === "signatures") void loadCertSigs();
    updateSettings({ sidebarOpen });
  }

  function setPanel(
    p: "pages" | "bookmarks" | "comments" | "signatures" | "pdfa" | "a11y" | "audit" | "changes",
  ) {
    sidebarPanel = p;
    if (p === "comments") void loadComments();
    else if (p === "signatures") void loadCertSigs();
    else if (p !== "changes" && p !== "pdfa" && p !== "a11y" && p !== "audit")
      updateSettings({ sidebarPanel: p });
  }

  function scrollBy(dy: number) {
    viewer?.scroller.scrollBy({ top: dy });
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

  /** The action for a key press, or null to let the browser handle it. */
  async function openFind() {
    findOpen = true;
    await tick();
    findBar?.focus();
  }

  async function copySelection(v: Viewer, tell = false) {
    const text = await v.selectedText();
    if (!text) return;
    await copyText(text, v);
    if (tell) notice = { text: t("selbar.copied"), path: null };
  }

  /** The selection toolbar's Comment: asks for the words, then highlights. */
  async function commentSelection(v: Viewer) {
    const marks = await v.selectionRects();
    if (marks.length) noteEdit = { marks, text: "" };
  }

  /** The selection toolbar's Edit text: opens the paragraph the selection starts in. */
  async function editSelection(v: Viewer) {
    const first = (await v.selectionRects())[0];
    const r = first?.rects[0];
    v.clearSelection();
    setTool("etext");
    if (first && r) void v.textEdits.down(first.page, (r[0] + r[2]) / 2, (r[1] + r[3]) / 2);
  }

  async function copyText(text: string, v: Viewer) {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      // Fallback for when the async clipboard is refused.
      const ta = document.createElement("textarea");
      ta.value = text;
      document.body.append(ta);
      ta.select();
      document.execCommand("copy");
      ta.remove();
      v.scroller.focus();
    }
  }

  function keyAction(e: KeyboardEvent, v: Viewer): (() => void) | null {
    const pageWise = v.mode !== "continuous";
    const turn = (forward: boolean) => () => (forward ? v.nextPage() : v.prevPage());
    const screen = (dir: number) => () => scrollBy(dir * v.scroller.clientHeight * 0.9);
    if (!e.altKey && !v.hasSelection && v.items.key(e, v.currentPage())) return () => {};
    if (!e.altKey && !e.ctrlKey && v.boxEdits?.key(e)) return () => {};
    if (!e.altKey && !e.ctrlKey && v.measure.key(e)) return () => {};
    if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === "c" && v.hasSelection)
      return () => void copySelection(v);
    if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === "z") return () => undo();
    if (e.ctrlKey && (e.key.toLowerCase() === "y" || (e.shiftKey && e.key.toLowerCase() === "z")))
      return () => redo();
    if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === "a")
      return () => void v.selectPage(v.currentPage());
    if (e.key === "Escape" && v.hasSelection) return () => v.clearSelection();
    if ((e.key === "Delete" || e.key === "Backspace") && v.selectedAnnot) return () => deleteSelected();
    if (e.key === "Escape" && v.selectedAnnot) return () => v.selectAnnot(null);
    if (e.key === "Escape" && tool === "mscale" && scaleAsk)
      return () => {
        setTool(scaleAsk?.back ?? "select");
        if (scaleAsk) scaleAsk = { ...scaleAsk, hidden: false };
      };
    if (e.key === "Escape" && tool === "certsign")
      return () => {
        setTool("select");
        if (certDraft) certDialog = true;
      };
    if (e.key === "Escape" && tool !== "select") return () => setTool("select");
    if (e.altKey && e.key === "ArrowLeft") return () => v.goBack();
    if (e.altKey && e.key === "ArrowRight") return () => v.goForward();
    if (e.ctrlKey && e.shiftKey && e.code === "Equal") return () => v.rotate(1);
    if (e.ctrlKey && e.shiftKey && e.code === "Minus") return () => v.rotate(-1);
    if (e.ctrlKey) {
      switch (e.key.toLowerCase()) {
        case "=":
        case "+":
          return () => zoomBy(1.25);
        case "-":
          return () => zoomBy(0.8);
        case "0":
          return () => v.fitWidth();
        case "1":
          return () => v.setZoom(96 / 72);
        case "2":
          return () => v.fitPage();
        case "g":
          return () => {
            editingPage = true;
            document.getElementById("page-input")?.focus();
          };
      }
      return null;
    }
    switch (e.key) {
      case "Home":
        return () => v.goToPage(0);
      case "End":
        return () => v.goToPage(v.pageCount - 1);
      case "PageDown":
        return pageWise ? turn(true) : screen(1);
      case "PageUp":
        return pageWise ? turn(false) : screen(-1);
      case " ":
        return pageWise ? turn(!e.shiftKey) : screen(e.shiftKey ? -1 : 1);
      case "ArrowRight":
      case "ArrowLeft": {
        // In page views without sideways scrolling, arrows turn pages, following
        // the reading direction in right-to-left two-page view.
        if (!pageWise || v.scroller.scrollWidth > v.scroller.clientWidth) return null;
        return turn((e.key === "ArrowRight") !== (v.mode === "two-page" && v.rtl));
      }
    }
    return null;
  }

  /** Keys that work with or without a document. */
  function appKeyAction(e: KeyboardEvent): (() => void) | null {
    const k = e.key.toLowerCase();
    if (e.ctrlKey && k === "o") return () => void openDialog();
    if (e.ctrlKey && k === "n") return () => (newOpen = true);
    if (e.ctrlKey && k === "w") return () => closeTab(activeId);
    if (e.ctrlKey && e.key === "Tab") return () => cycleTab(e.shiftKey ? -1 : 1);
    if (e.ctrlKey && e.key === "PageDown") return () => cycleTab(1);
    if (e.ctrlKey && e.key === "PageUp") return () => cycleTab(-1);
    if (e.key === "F4") return () => toggleSidebar();
    if (viewer && e.ctrlKey && k === "f") return () => void openFind();
    if (viewer && e.ctrlKey && k === "p") return () => openPrint();
    if ((viewer || writer) && e.ctrlKey && k === "s") return () => saveActive(e.shiftKey);
    if (e.ctrlKey && e.key === ",") return () => (settingsOpen = true);
    if (viewer && e.key === "F3") {
      return () => (findOpen && findBar ? findBar.step(e.shiftKey ? -1 : 1) : void openFind());
    }
    return null;
  }

  function onKey(e: KeyboardEvent) {
    // The command palette and the ribbon's size work everywhere outside dialogs.
    if (!document.querySelector("[aria-modal=true]")) {
      if (e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        paletteOpen = !paletteOpen;
        return;
      }
      if (e.ctrlKey && e.key === "F1") {
        e.preventDefault();
        toggleRibbon();
        return;
      }
    }
    if (paletteOpen) return;
    // Dialogs handle their own keys.
    if (
      printOpen ||
      settingsOpen ||
      pwPrompt ||
      unsavedPrompt ||
      noteEdit ||
      restoreOffer ||
      xfaReplace ||
      scriptAsk ||
      scriptAlerts.length
    )
      return;
    if (
      cropFor ||
      headerFor ||
      splitOpen ||
      mergeFiles_ ||
      signDialog ||
      certDialog ||
      flattenAsk ||
      redactAsk ||
      protectInfo ||
      propsInfo ||
      cleanFound ||
      compressSize !== null ||
      exportOpen ||
      dataExportOpen ||
      saveAuditAsk ||
      ocrOpen ||
      picturesOpen ||
      newOpen ||
      tableEdit
    )
      return;
    const typing =
      e.target instanceof HTMLInputElement ||
      e.target instanceof HTMLSelectElement ||
      e.target instanceof HTMLTextAreaElement;
    // The page grid handles its own keys; only undo and redo pass through.
    const organizing = !!active?.organize;
    const undoRedo = (k: KeyboardEvent): (() => void) | null => {
      if (k.ctrlKey && !k.shiftKey && k.key.toLowerCase() === "z") return () => undo();
      if (k.ctrlKey && (k.key.toLowerCase() === "y" || (k.shiftKey && k.key.toLowerCase() === "z")))
        return () => redo();
      return null;
    };
    const action =
      appKeyAction(e) ?? (viewer && !typing ? (organizing ? undoRedo(e) : keyAction(e, viewer)) : null);
    if (action) {
      e.preventDefault();
      action();
    }
  }

  function onWheel(e: WheelEvent) {
    if (!viewer || !e.ctrlKey) return;
    e.preventDefault();
    const r = viewer.scroller.getBoundingClientRect();
    viewer.setZoom(viewer.zoom * Math.exp(-e.deltaY / 500), e.clientX - r.left, e.clientY - r.top);
  }

  function describeRecent(r: RecentEntry) {
    const at =
      typeof r.page === "number"
        ? t("app.recentPage", { page: r.page + 1, pages: r.pages })
        : t("app.recentPages", { pages: r.pages });
    return `${at} · ${new Date(r.opened).toLocaleDateString(lang())}`;
  }

  function changeSettings(s: { theme: Theme; language: LangSetting; checkUpdates: boolean }) {
    theme = s.theme;
    language = s.language;
    checkUpdates = s.checkUpdates;
    applyLook(theme, language);
    updateSettings(s);
  }

  async function checkForUpdate(): Promise<string | null> {
    const u = await findUpdate();
    if (u) update = u;
    return u?.version ?? null;
  }

  /** How often a running edits looks for an update again. */
  const UPDATE_EVERY_MS = 4 * 60 * 60 * 1000;
  /** How long a window close waits for a paragraph being typed to be written. */
  const CLOSE_FINISH_MS = 1500;
  let updateTimer = 0;

  /** Looks for an update now and then every few hours, while the setting is on. */
  function watchUpdates() {
    const look = () => {
      // Nothing to do while one is shown or being installed; never in tests.
      if (!checkUpdates || update || navigator.webdriver) return;
      void checkForUpdate().catch(() => {});
    };
    setTimeout(look, 5000);
    clearInterval(updateTimer);
    updateTimer = window.setInterval(look, UPDATE_EVERY_MS);
  }

  async function install() {
    if (!update) return;
    updatePct = 0;
    try {
      await installUpdate(update, (pct) => (updatePct = pct));
    } catch (e) {
      updatePct = -1;
      error = t("up.failed", { error: String(e) });
    }
  }

  onMount(() => {
    // UI scenarios start a comparison without the file dialog.
    (window as unknown as { __compareWith: typeof compareWith }).__compareWith = compareWith;
    // Measured as "usable window" in bench mode: first frame after mount.
    let windowReady = 0;
    requestAnimationFrame(() => (windowReady = performance.timeOrigin + performance.now()));

    void (async () => {
      const s = await startup();
      void loadSignatures()
        .then((l) => (signatures = Array.isArray(l) ? l.filter((x) => typeof x === "string") : []))
        .catch(() => {});
      void userName()
        .then((n) => (defaultAuthor = n))
        .catch(() => {});
      bench = s.bench;
      transport = transports[s.transport];
      initialPath = s.file;
      if (!bench) {
        await loadRecent();
        recent = recentFiles();
        sidebarOpen = settings().sidebarOpen;
        sidebarPanel = settings().sidebarPanel;
        searchOptions = settings().searchOptions;
        theme = settings().theme;
        language = settings().language;
        checkUpdates = settings().checkUpdates;
        agentsOn = settings().agents !== false;
        scriptsOn = settings().scripts !== false;
        author = settings().author;
        if (Array.isArray(settings().markupColor)) markupColor = settings().markupColor;
        ocrOptions = settings().ocr;
        ocrSkipText = settings().ocrSkipText;
        ribbonSingle = settings().ribbonSingle;
        // First run: the tips card, once the window has settled.
        if (!settings().tipsSeen) setTimeout(() => (tipsOpen = true), 1500);
        applyLook(theme, language);
        // Look for an update once start-up is well over, then every few hours.
        watchUpdates();
      }
      const v = s.file ? await open(null) : null;
      // Agents may connect once the first page is up, so start-up never pays for it.
      if (!s.bench)
        setTimeout(
          () => {
            if (agentsOn) void agentStart(agentHost).catch(() => {});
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
          const at = viewer.info.page_count;
          const pdfs = paths.filter((p) => p.toLowerCase().endsWith(".pdf"));
          const pics = paths.filter((p) => /\.(png|jpe?g)$/i.test(p));
          void (async () => {
            if (pics.length) await pageEdit((doc) => pagesInsertImages(doc, at, pics)).catch(() => {});
            for (const p of pdfs.reverse())
              await pageEdit((doc) => pagesInsertPdf(doc, at, p)).catch(() => {});
          })();
          return;
        }
        for (const p of paths.filter((p) => /\.(pdf|edoc|docx)$/i.test(p))) void open(p);
      }
    });
    // Files from a second launch (double-click while running).
    const unlistenFiles = listen<string[]>("open-files", (e) => {
      for (const p of e.payload) void open(p);
    });
    const unlistenOcr = listen<OcrProgress>("ocr-progress", (e) => onOcrProgress(e.payload));
    void ocrAvailable()
      .then((a) => (ocrInstalled = a))
      .catch(() => {});
    void ocrEnglishAvailable()
      .then((a) => (ocrEnglish = a))
      .catch(() => {});
    // Save where the reader is, then let the window close. This handler must
    // never stop the close: it cannot throw, and it waits at most half a
    // second (positions are also saved continuously while reading).
    const unlistenClose = getCurrentWindow().onCloseRequested(async (event) => {
      if (bench) return;
      // Paragraphs being typed are written first, waiting a short while at
      // most: one still busy then is treated as unsaved.
      const typing = tabs.filter((t) => t.viewer?.textEdits.busy);
      if (typing.length) {
        const all = Promise.all(typing.map((t) => t.viewer!.textEdits.finish().catch(() => {})));
        await Promise.race([all, new Promise((r) => setTimeout(r, CLOSE_FINISH_MS))]);
      }
      const held = (t: Tab) => t.dirty || !!t.viewer?.textEdits.busy;
      // Unsaved changes: keep the window, ask, then close it ourselves.
      if (tabs.some(held)) {
        event.preventDefault();
        void (async () => {
          for (const tab of tabs.filter(held)) if (!(await releaseTab(tab))) return;
          for (const tab of tabs) patchTab(tab.id, { dirty: false });
          await getCurrentWindow().close();
        })().catch((e) => (error = String(e)));
        return;
      }
      try {
        for (const t of tabs)
          if (t.viewer) remember(t.path, t.name, t.viewer.pageCount, t.viewer.viewState());
        await Promise.race([flushRecent(), new Promise((r) => setTimeout(r, 500))]);
      } catch {
        // Closing matters more than the last position.
      }
    });
    return () => {
      void unlistenDrop.then((f) => f());
      void unlistenResize.then((f) => f());
      void unlistenFiles.then((f) => f());
      void unlistenOcr.then((f) => f());
      clearInterval(updateTimer);
      void unlistenClose.then((f) => f());
    };
  });
</script>

<svelte:window onkeydown={onKey} />

<div class="app">
  <header>
    <!-- The window's own title bar: quick commands, tabs, space to drag the window, its buttons. -->
    <div class="titlebar" data-tauri-drag-region>
      <span class="brand" class:alone={!tabs.length} data-tauri-drag-region>
        <!-- eslint-disable-next-line svelte/no-at-html-tags -- generated by scripts/gen-brand.py -->
        <span class="logo" aria-hidden="true">{@html LOGO_SVG}</span>
        <span class="app-name" data-tauri-drag-region>edits</span>
      </span>
      <div class="tabbar" role="tablist" aria-label={t("app.documents")} data-tauri-drag-region>
        {#each tabs as tab (tab.id)}
          <div
            class="tab"
            class:active={tab.id === activeId}
            role="tab"
            tabindex="0"
            aria-selected={tab.id === activeId}
            title={tab.path}
            onclick={() => activate(tab.id)}
            onkeydown={(e) => e.key === "Enter" && activate(tab.id)}
            onauxclick={(e) => e.button === 1 && closeTab(tab.id)}
          >
            <span class="tab-icon" class:docfile={!!tab.writer || tab.docx} aria-hidden="true">
              {tab.writer ? "DOC" : tab.docx ? "DOCX" : "PDF"}
            </span>
            <!-- The badge names the type, so the name goes without it. -->
            <span class="tab-name" dir="auto">{tab.name.replace(/\.(pdf|docx|edoc)$/i, "")}</span>
            {#if tab.dirty}<span class="dirty" title={t("unsaved.marker")}></span>{/if}
            <button
              class="tab-close"
              aria-label={t("app.closeTab", { name: tab.name })}
              title={t("app.closeTabTitle")}
              onclick={(e) => {
                e.stopPropagation();
                closeTab(tab.id);
              }}
            >
              <Icon name="close" size={14} />
            </button>
          </div>
        {/each}
        {#if tabs.length}
          <button
            class="tab-new"
            onclick={openDialog}
            title={t("app.openTitle")}
            aria-label={t("app.openPdf")}
          >
            <Icon name="plus" size={16} />
          </button>
        {/if}
      </div>
      <span class="drag" data-tauri-drag-region></span>
      {#if viewer || writer}
        <div class="qat" role="toolbar" aria-label={t("rib.quick")}>
          <button
            onclick={() => saveActive(false)}
            disabled={!active?.dirty && !editPara}
            title={t("save.saveTitle")}
            aria-label={t("save.save")}
          >
            <Icon name="save" size={18} />
          </button>
          <button
            disabled={!active?.canUndo && !editPara}
            onclick={undo}
            title={t("edit.undoTitle")}
            aria-label={t("edit.undo")}
          >
            <Icon name="undo" size={18} />
          </button>
          <button
            disabled={!active?.canRedo}
            onclick={redo}
            title={t("edit.redoTitle")}
            aria-label={t("edit.redo")}
          >
            <Icon name="redo" size={18} />
          </button>
        </div>
      {/if}
      <AgentMarker />
      <button
        class="title-btn"
        onclick={() => (settingsOpen = true)}
        title={t("bar.settingsTitle")}
        aria-label={t("bar.settings")}
      >
        <Icon name="settings" size={18} />
      </button>
      <div class="winctl">
        <button
          tabindex="-1"
          aria-label={t("win.minimize")}
          title={t("win.minimize")}
          onclick={() => void appWindow.minimize()}
        >
          &#xE921;
        </button>
        <button
          tabindex="-1"
          aria-label={maximized ? t("win.restore") : t("win.maximize")}
          title={maximized ? t("win.restore") : t("win.maximize")}
          onclick={() => void appWindow.toggleMaximize()}
        >
          {String.fromCharCode(maximized ? 0xe923 : 0xe922)}
        </button>
        <button
          class="close"
          tabindex="-1"
          aria-label={t("win.close")}
          title={t("win.close")}
          onclick={() => void appWindow.close()}
        >
          &#xE8BB;
        </button>
      </div>
    </div>
    {#if viewer}
      <!-- The ribbon: its tabs, then the chosen tab's commands on a card. -->
      <div class="ribbon">
        <div class="rtabs" role="tablist" aria-label={t("rib.tabs")} tabindex="-1" onkeydown={ribbonKey}>
          {#each RIBBON_TABS as id (id)}
            {#if id !== "format" || selItems.length || editPara || editObj || editLink}
              <button
                class="rtab"
                data-tab={id}
                class:on={ribbon === id}
                class:contextual={id === "format"}
                role="tab"
                aria-selected={ribbon === id}
                tabindex={ribbon === id ? 0 : -1}
                onclick={() => {
                  ribbonSwitched = true;
                  ribbon = id;
                }}
                ondblclick={toggleRibbon}
              >
                {t(`rib.${id}` as "rib.home")}
              </button>
            {/if}
          {/each}
          <span class="grow"></span>
          <button class="rtool cmdk" onclick={() => (paletteOpen = true)} title={t("pal.openTitle")}>
            <Icon name="find" size={15} /><span class="rtool-label">{t("pal.open")}</span><kbd class="kcap">
              Ctrl K
            </kbd>
          </button>
          <button
            class="rtool"
            aria-pressed={ribbonSingle}
            onclick={toggleRibbon}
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
        >
          {#if active?.organize}
            <button
              class="big active"
              aria-pressed="true"
              onclick={() => setOrganize(false, page)}
              title={t("org.openTitle")}
            >
              <Icon name="pages" />{t("org.open")}
            </button>
            <span class="sep"></span>
            <button class="big" onclick={openPrint} title={t("bar.printTitle")}>
              <Icon name="print" />{t("bar.print")}
            </button>
          {:else}
            <!-- Home -->
            <div class="panel" data-tab="home" hidden={ribbon !== "home"}>
              <div class="grp" role="group" aria-label={t("grp.organise")}>
                <div class="cmds">
                  <button class="big" onclick={() => setOrganize(true)} title={t("org.openTitle")}>
                    <Icon name="pages" />{t("org.open")}
                  </button>
                  <button
                    class="big"
                    class:active={sidebarOpen}
                    aria-pressed={sidebarOpen}
                    onclick={toggleSidebar}
                    title={t("bar.panelTitle")}
                  >
                    <Icon name="panel" />{t("bar.panel")}
                  </button>
                </div>
                <span class="gname" aria-hidden="true">{t("grp.organise")}</span>
              </div>
              <span class="sep"></span>
              <div class="grp" role="group" aria-label={t("grp.edit")}>
                <div class="cmds">
                  <button
                    class="big"
                    class:active={tool === "select"}
                    aria-pressed={tool === "select"}
                    title={t("tool.select")}
                    aria-label={t("tool.select")}
                    onclick={() => setTool("select")}
                  >
                    <Icon name="select" /><span class="lbl">{t("rib.select")}</span>
                  </button>
                  <button
                    class="big"
                    class:active={tool === "snip"}
                    aria-pressed={tool === "snip"}
                    title={t("tool.snip")}
                    aria-label={t("tool.snip")}
                    onclick={() => setTool("snip")}
                  >
                    <Icon name="snip" /><span class="lbl">{t("rib.snip")}</span>
                  </button>
                  <button
                    class="big"
                    class:active={tool === "etext"}
                    aria-pressed={tool === "etext"}
                    title={t("tool.etext")}
                    aria-label={t("tool.etext")}
                    onclick={() => setTool("etext")}
                  >
                    <Icon name="editText" /><span class="lbl">{t("rib.etext")}</span>
                  </button>
                  <button
                    class="big"
                    class:active={tool === "eobj"}
                    aria-pressed={tool === "eobj"}
                    title={t("tool.eobj")}
                    aria-label={t("tool.eobj")}
                    onclick={() => setTool("eobj")}
                  >
                    <Icon name="editObject" /><span class="lbl">{t("rib.eobj")}</span>
                  </button>
                  <button class="big" onclick={() => void openFind()} title={t("rib.findTitle")}>
                    <Icon name="find" />{t("rib.find")}
                  </button>
                </div>
                <span class="gname" aria-hidden="true">{t("grp.edit")}</span>
              </div>
              <span class="sep"></span>
              <div class="grp" role="group" aria-label={t("grp.markup")}>
                <div class="cmds">
                  <span class="marks" role="group" aria-label={t("mark.color")}>
                    {#each MARKUP_COLORS.concat([{ rgb: [0, 0, 0], css: "#000" }]) as c (c.css)}
                      <button
                        class="swatch"
                        class:active={same(currentColor, c.rgb)}
                        aria-pressed={same(currentColor, c.rgb)}
                        style:background={c.css}
                        aria-label={c.css}
                        title={t("mark.color")}
                        onclick={() => pickColor(c.rgb)}
                      ></button>
                    {/each}
                  </span>
                  <button
                    disabled={!hasSel}
                    onclick={() => markup("highlight")}
                    title={hasSel ? t("mark.highlight") : t("mark.hint")}
                    aria-label={t("mark.highlight")}
                  >
                    <span
                      class="mk hl"
                      style:background={`rgb(${markupColor.map((c) => Math.round(c * 255)).join(" ")})`}
                    >
                      A
                    </span>
                  </button>
                  <button
                    disabled={!hasSel}
                    onclick={() => markup("underline")}
                    title={hasSel ? t("mark.underline") : t("mark.hint")}
                    aria-label={t("mark.underline")}
                  >
                    <span class="mk ul">A</span>
                  </button>
                  <button
                    disabled={!hasSel}
                    onclick={() => markup("strikeout")}
                    title={hasSel ? t("mark.strikeout") : t("mark.hint")}
                    aria-label={t("mark.strikeout")}
                  >
                    <span class="mk so">A</span>
                  </button>
                  <button
                    disabled={!hasSel}
                    onclick={() => markup("squiggly")}
                    title={hasSel ? t("mark.squiggly") : t("mark.hint")}
                    aria-label={t("mark.squiggly")}
                  >
                    <span class="mk sq">A</span>
                  </button>
                </div>
                <span class="gname" aria-hidden="true">{t("grp.markup")}</span>
              </div>
              <span class="sep"></span>
              <div class="grp" role="group" aria-label={t("grp.file")}>
                <div class="cmds">
                  {#if ocrInstalled}
                    <button
                      class="big"
                      onclick={() => (ocrOpen = true)}
                      disabled={!!active?.ocr}
                      title={t("ocr.buttonTitle")}
                    >
                      <Icon name="ocr" />{t("ocr.button")}
                    </button>
                  {/if}
                  <button class="big" onclick={openPrint} title={t("bar.printTitle")}>
                    <Icon name="print" />{t("bar.print")}
                  </button>
                  <button
                    class="big"
                    onclick={() => saveActive(false)}
                    disabled={!active?.dirty && !editPara}
                    title={t("save.saveTitle")}
                  >
                    <Icon name="save" />{t("save.save")}
                  </button>
                </div>
                <span class="gname" aria-hidden="true">{t("grp.file")}</span>
              </div>
            </div>
            <!-- Comment: annotations -->
            <div class="panel" data-tab="comment" hidden={ribbon !== "comment"}>
              <div class="grp" role="group" aria-label={t("grp.annotate")}>
                <div class="cmds">
                  {#each TOOLS.slice(0, 6) as [id, icon, label] (id)}
                    <button
                      class="big"
                      class:active={tool === id}
                      aria-pressed={tool === id}
                      title={t(`tool.${id}` as "tool.select")}
                      aria-label={t(`tool.${id}` as "tool.select")}
                      onclick={() => setTool(id as Tool)}
                    >
                      <Icon name={icon} />{#if label}<span class="lbl">{t(label)}</span>{/if}
                    </button>
                  {/each}
                </div>
                <span class="gname" aria-hidden="true">{t("grp.annotate")}</span>
              </div>
              <span class="sep"></span>
              <div class="grp" role="group" aria-label={t("grp.draw")}>
                <div class="cmds">
                  {#each TOOLS.slice(6) as [id, icon, label] (id)}
                    <button
                      class="big"
                      class:active={tool === id}
                      aria-pressed={tool === id}
                      title={t(`tool.${id}` as "tool.select")}
                      aria-label={t(`tool.${id}` as "tool.select")}
                      onclick={() => setTool(id as Tool)}
                    >
                      <Icon name={icon} />{#if label}<span class="lbl">{t(label)}</span>{/if}
                    </button>
                  {/each}
                </div>
                <span class="gname" aria-hidden="true">{t("grp.draw")}</span>
              </div>
              <span class="sep"></span>
              <div class="grp" role="group" aria-label={t("grp.measure")}>
                <div class="cmds">
                  {#each MEASURE_TOOLS as [id, icon, label] (id)}
                    <button
                      class="big"
                      class:active={tool === id}
                      aria-pressed={tool === id}
                      title={t(`hint.${id}` as "hint.mdist")}
                      onclick={() => setTool(id)}
                    >
                      <Icon name={icon} /><span class="lbl">{t(label)}</span>
                    </button>
                  {/each}
                  <button class="big" title={t("scale.buttonTitle")} onclick={() => openScale()}>
                    <Icon name="measureScale" /><span class="lbl">{t("scale.button")}</span>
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
                      onclick={() => (signatures.length ? (signMenu = !signMenu) : (signDialog = true))}
                    >
                      <Icon name="sign" />{t("sig.sign")}
                    </button>
                    {#if signMenu}
                      <div class="menu-list" role="menu">
                        {#each signatures as png (png)}
                          <span class="sig-item">
                            <button role="menuitem" class="sig-pick" onclick={() => chooseSignature(png)}>
                              <img src={png} alt={t("sig.saved")} />
                            </button>
                            <button
                              class="sig-forget"
                              aria-label={t("sig.forget")}
                              title={t("sig.forget")}
                              onclick={() => forgetSignature(png)}
                            >
                              <Icon name="dismiss" size={16} />
                            </button>
                          </span>
                        {/each}
                        <button
                          role="menuitem"
                          onclick={() => {
                            signMenu = false;
                            signDialog = true;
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
                  <button class="big" onclick={() => (flattenAsk = true)} title={t("flat.title")}>
                    <Icon name="flatten" />{t("flat.button")}
                  </button>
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
                      onclick={() => setTool(id as Tool)}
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
                      onclick={() => setTool(id as Tool)}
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
                    onclick={() => setTool("elink")}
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
                  <button class="big" onclick={() => void openProtect()} title={t("prot.buttonTitle")}>
                    <Icon name="lock" />{t("prot.button")}
                  </button>
                  <button class="big" onclick={() => void openCertSign()} title={t("csig.buttonTitle")}>
                    <Icon name="seal" />{t("csig.button")}
                  </button>
                  <button class="big" onclick={openSignaturesPanel} title={t("csig.panelTitle")}>
                    <Icon name="sign" />{t("csig.panel")}
                  </button>
                </div>
                <span class="gname" aria-hidden="true">{t("grp.security")}</span>
              </div>
              <span class="sep"></span>
              <div class="grp" role="group" aria-label={t("grp.redaction")}>
                <div class="cmds">
                  <button
                    class="big"
                    class:active={tool === "redact"}
                    aria-pressed={tool === "redact"}
                    title={t("tool.redact")}
                    onclick={() => setTool(tool === "redact" ? "select" : "redact")}
                  >
                    <Icon name="redact" />{t("redact.mark")}
                  </button>
                  <button class="big" onclick={() => void openRedactAsk()} title={t("redact.applyTitle")}>
                    <Icon name="applyRedact" />{t("redact.apply")}
                  </button>
                  <button class="big" onclick={() => void openAudit()} title={t("audit.buttonTitle")}>
                    <Icon name="find" />{t("audit.button")}
                  </button>
                </div>
                <span class="gname" aria-hidden="true">{t("grp.redaction")}</span>
              </div>
              <span class="sep"></span>
              <div class="grp" role="group" aria-label={t("grp.prepare")}>
                <div class="cmds">
                  <button class="big" onclick={() => void openProperties()} title={t("props.buttonTitle")}>
                    <Icon name="properties" />{t("props.button")}
                  </button>
                  <button class="big" onclick={() => void openClean()} title={t("clean.buttonTitle")}>
                    <Icon name="clean" />{t("clean.button")}
                  </button>
                  <button class="big" onclick={() => void openCompress()} title={t("compress.buttonTitle")}>
                    <Icon name="compress" />{t("compress.button")}
                  </button>
                  <button class="big" onclick={() => void openCompare()} title={t("cmp.buttonTitle")}>
                    <Icon name="twoPage" />{t("cmp.button")}
                  </button>
                  <button class="big" onclick={() => void openPdfa()} title={t("pdfa.buttonTitle")}>
                    <Icon name="archive" />{t("pdfa.button")}
                  </button>
                  <button class="big" onclick={() => void openA11y()} title={t("a11y.buttonTitle")}>
                    <Icon name="accessibility" />{t("a11y.button")}
                  </button>
                </div>
                <span class="gname" aria-hidden="true">{t("grp.prepare")}</span>
              </div>
              <span class="sep"></span>
              <div class="grp" role="group" aria-label={t("grp.output")}>
                <div class="cmds">
                  <button class="big" onclick={() => (exportOpen = true)} title={t("export.buttonTitle")}>
                    <Icon name="exportImage" />{t("export.button")}
                  </button>
                  <button
                    class="big"
                    onclick={() => (dataExportOpen = true)}
                    title={t("xdata.exportButtonTitle")}
                  >
                    <Icon name="exportText" />{t("xdata.exportButton")}
                  </button>
                  <button
                    class="big"
                    onclick={() => void importDataFile()}
                    title={t("xdata.importButtonTitle")}
                  >
                    <Icon name="open" />{t("xdata.importButton")}
                  </button>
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
            <!-- Format: the chosen page items -->
            {#if selItems.length && viewer}
              <div class="panel" data-tab="format" hidden={ribbon !== "format"}>
                <ItemBar
                  items={selItems}
                  layer={viewer.items}
                  {fonts}
                  onstyle={(st) => (itemText = { ...itemText, ...st })}
                  onedittable={(it) => (tableEdit = { page: viewer?.currentPage() ?? 0, item: it })}
                />
              </div>
            {:else if editPara && viewer}
              <div class="panel" data-tab="format" hidden={ribbon !== "format"}>
                <ParaBar para={editPara} edits={viewer.textEdits} {fonts} />
              </div>
            {:else if editObj && viewer}
              <div class="panel" data-tab="format" hidden={ribbon !== "format"}>
                <span class="objbar" role="group" aria-label={t("eobj.bar")}>
                  <span class="ctx-kind">{t(`eobj.kind.${editObj.obj.kind}` as Key)}</span>
                  {#if editObj.obj.kind === "image"}
                    <button onclick={() => void replaceObject()}>
                      <Icon name="pictures" /><span class="lbl">{t("eobj.replace")}</span>
                    </button>
                  {/if}
                  <button onclick={() => viewer?.objEdits.remove()}>
                    <Icon name="delete" /><span class="lbl">{t("eobj.delete")}</span>
                  </button>
                  <span class="ctx-hint">{t("eobj.hint")}</span>
                </span>
              </div>
            {:else if editLink && viewer}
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
                        if (n >= 1 && n <= (viewer?.info.page_count ?? 0))
                          retargetLink({ type: "page", page: n - 1, top: null });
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
                        if (u) retargetLink({ type: "uri", uri: u });
                      }}
                    />
                  {/if}
                  <button onclick={() => viewer?.linkEdits.remove()}>
                    <Icon name="delete" /><span class="lbl">{t("eobj.delete")}</span>
                  </button>
                  <span class="ctx-hint">{t("elink.hint")}</span>
                </span>
              </div>
            {/if}
            {#if (tool !== "select" && tool !== "etext" && tool !== "eobj" && tool !== "elink" && !itemTool) || selAnnot}<span
                class="sep"
              ></span>{/if}
            {#if selAnnot}
              <span class="ctx-kind">
                {selAnnot.measure
                  ? t(`measure.${selAnnot.measure}` as "measure.area")
                  : t(`kind.${selAnnot.kind}` as "kind.other")}{#if selAnnot.author}<span
                    class="ctx-by"
                    dir="auto"
                  >
                    · {selAnnot.author}
                  </span>{/if}
              </span>
            {/if}
            {#if (!selAnnot && tool !== "select" && tool !== "snip" && tool !== "redact" && tool !== "etext" && tool !== "eobj" && tool !== "elink" && !itemTool) || (selAnnot && ["ink", "line", "square", "circle"].includes(selAnnot.kind))}
              <label class="ctx-width">
                {t("ctx.width")}
                <select
                  value={String(selAnnot ? selAnnot.width : drawWidth)}
                  onchange={(e) => pickWidth(Number(e.currentTarget.value))}
                >
                  {#each [0.5, 1, 2, 3, 5, 8] as w (w)}<option value={String(w)}>{w} pt</option>{/each}
                </select>
              </label>
            {/if}
            {#if (!selAnnot && (tool === "square" || tool === "circle")) || (selAnnot && (selAnnot.kind === "square" || selAnnot.kind === "circle"))}
              <button
                class:active={selAnnot ? !!selAnnot.fill : drawFill}
                aria-pressed={selAnnot ? !!selAnnot.fill : drawFill}
                onclick={toggleFill}
              >
                {t("ctx.fill")}
              </button>
            {/if}
            {#if (!selAnnot && (tool === "text" || tool === "stamp")) || (selAnnot && (selAnnot.kind === "freetext" || (selAnnot.kind === "stamp" && selAnnot.label)))}
              <label class="ctx-width">
                {t("ctx.size")}
                <select
                  value={String(selAnnot ? selAnnot.font_size : textSize)}
                  onchange={(e) => pickTextSize(Number(e.currentTarget.value))}
                >
                  {#each [8, 10, 12, 14, 18, 24, 32, 48] as sz (sz)}<option value={String(sz)}>
                      {sz} pt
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
              <button onclick={() => selAnnot && (noteEdit = { a: selAnnot, text: selAnnot.contents })}>
                {selAnnot.kind === "freetext" ? t("ctx.text") : t("ctx.note")}
              </button>
              <button onclick={deleteSelected} title={t("ctx.deleteTitle")}>{t("ctx.delete")}</button>
            {/if}
          {/if}
        </div>
      </div>
    {:else if writer && wstatus}
      <WriterBar {writer} status={wstatus} {fonts} onexport={() => void exportWriter()} />
    {/if}
  </header>
  {#if update}
    <div class="update" role="status">
      {#if updatePct >= 0}
        <span>{t("up.downloading", { pct: updatePct })}</span>
      {:else}
        <span>{t("up.available", { version: update.version })}</span>
        <button class="primary" onclick={install}>{t("up.install")}</button>
        <button onclick={() => (update = null)}>{t("up.later")}</button>
      {/if}
    </div>
  {/if}
  {#if ocrOffer !== null && active && ocrOffer === active.id && !active.ocr}
    <div class="update" role="status">
      <span>{t("ocr.offer")}</span>
      <button
        class="primary"
        onclick={() => {
          ocrOffer = null;
          ocrOpen = true;
        }}
      >
        {t("ocr.offerButton")}
      </button>
      <button onclick={() => (ocrOffer = null)} aria-label={t("app.dismiss")}>
        <Icon name="dismiss" size={16} />
      </button>
    </div>
  {/if}
  <div class="body">
    {#if viewer && active && sidebarOpen && !active.organize}
      {#key viewer}
        <Sidebar
          {viewer}
          {page}
          outline={active.outline}
          panel={sidebarPanel === "changes" && !compareView
            ? "pages"
            : sidebarPanel === "pdfa" && !pdfaState
              ? "pages"
              : sidebarPanel === "a11y" && !a11yState
                ? "pages"
                : sidebarPanel === "audit" && !auditState
                  ? "pages"
                  : sidebarPanel}
          onpanel={setPanel}
          {comments}
          compare={compareView}
          {certSigs}
          onrefreshsigs={() => void loadCertSigs()}
          oncertsign={(f) => void openCertSign(f)}
          pdfa={pdfaState}
          onpdfacheck={(lvl) => void openPdfa(lvl)}
          onpdfaclose={closePdfa}
          a11y={a11yState}
          ona11yrefresh={() => void refreshA11y()}
          ona11yreport={() => void saveA11yHtmlReport()}
          ona11yfixlang={applyA11yLang}
          ona11yfixtitle={applyA11yTitle}
          ona11yclose={closeA11y}
          audit={auditState}
          onauditrefresh={() => void refreshAudit()}
          onauditgoto={showAuditFinding}
          onauditapply={() => void openRedactAsk()}
          onauditclose={closeAudit}
          onimportdata={() => void importDataFile()}
          onexportcomments={() => void exportCommentsFile()}
          selected={selAnnot?.id ?? null}
          oncomment={showComment}
          editable={!!viewer?.editor}
          onbookmark={(op) => editBookmarks(op)}
        />
      {/key}
    {/if}
    <main onwheel={onWheel}>
      {#each tabs as tab (tab.id)}
        <div class="doc" hidden={tab.id !== activeId} bind:this={hosts[tab.id]}></div>
      {/each}
      {#if viewer && active?.organize}
        {#key active.id}
          <PageGrid
            {viewer}
            start={page}
            onmove={(pages, before) => pageEdit((doc) => pagesMove(doc, pages, before)).catch(() => {})}
            onrotate={(pages, q) => pageEdit((doc) => pagesRotate(doc, pages, q)).catch(() => {})}
            ondelete={(pages) => pageEdit((doc) => pagesDelete(doc, pages)).catch(() => {})}
            onduplicate={(pages) => pageEdit((doc) => pagesDuplicate(doc, pages)).catch(() => {})}
            oninsert={insertPages}
            onextract={(pages) => void extractPages(pages)}
            oncrop={(pages) => (cropFor = pages)}
            onheader={(pages) => (headerFor = pages)}
            onsplit={() => (splitOpen = true)}
            ondone={(p) => setOrganize(false, p)}
          />
        {/key}
      {/if}
      {#if cropFor && viewer}
        <CropDialog
          chosen={cropFor}
          count={viewer.pageCount}
          oncrop={cropPages}
          onclose={() => (cropFor = null)}
        />
      {/if}
      {#if headerFor && viewer}
        <HeaderDialog
          chosen={headerFor}
          count={viewer.pageCount}
          ondecorate={(pages, d: Decor) => pageEdit((doc) => pagesDecorate(doc, pages, d))}
          onremove={(pages) => pageEdit((doc) => pagesUndecorate(doc, pages))}
          onclose={() => (headerFor = null)}
        />
      {/if}
      {#if splitOpen && viewer && active}
        <SplitDialog
          count={viewer.pageCount}
          outline={active.outline}
          base={baseName(active.path)}
          onsplit={splitPages}
          onclose={() => (splitOpen = false)}
        />
      {/if}
      {#if signDialog}
        <SignatureDialog ondone={addSignature} onclose={() => (signDialog = false)} />
      {/if}
      {#if scaleAsk && !scaleAsk.hidden && viewer}
        {@const ask = scaleAsk}
        {@const v = viewer}
        {#await import("./ScaleDialog.svelte") then m}
          <m.default
            page={ask.page}
            count={v.pageCount}
            missing={ask.missing}
            current={measureStatus?.page === ask.page ? measureStatus.ratio : null}
            drawn={ask.drawn}
            onapply={applyScale}
            ondraw={() => {
              if (!scaleAsk) return;
              scaleAsk = { ...scaleAsk, hidden: true, drawn: null };
              setTool("mscale");
            }}
            onpoints={() => v.measure.usePoints(ask.page)}
            onclose={() => {
              if (scaleAsk && !scaleAsk.hidden) scaleAsk = null;
            }}
          />
        {/await}
      {/if}
      {#if certDialog && certDraft}
        <SignCertDialog
          draft={certDraft}
          fields={certFields}
          pictures={signatures}
          ondraw={startCertBoxDraw}
          onapply={applyCertSign}
          onclose={() => (certDialog = false)}
        />
      {/if}
      {#if protectInfo}
        <ProtectDialog
          info={protectInfo}
          signed={dialogSigned}
          onapply={applyProtection}
          onclose={() => (protectInfo = null)}
        />
      {/if}
      {#if propsInfo}
        <PropertiesDialog info={propsInfo} onapply={applyProperties} onclose={() => (propsInfo = null)} />
      {/if}
      {#if cleanFound}
        <CleanDialog
          found={cleanFound}
          signed={dialogSigned}
          onapply={applyClean}
          onclose={() => (cleanFound = null)}
        />
      {/if}
      {#if compressSize !== null}
        <CompressDialog
          size={compressSize}
          signed={dialogSigned}
          onapply={applyCompress}
          onclose={() => (compressSize = null)}
        />
      {/if}
      {#if exportOpen && viewer}
        {@const names = exportNames()}
        <ExportDialog
          {viewer}
          stem={names.stem}
          dir={names.dir}
          {normalize}
          ondone={(text, path) => (notice = { text, path })}
          onclose={() => (exportOpen = false)}
        />
      {/if}
      {#if dataExportOpen && viewer}
        {@const names = exportNames()}
        <DataExportDialog
          {viewer}
          stem={names.stem}
          dir={names.dir}
          {normalize}
          ondone={(text, path) => (notice = { text, path })}
          onclose={() => (dataExportOpen = false)}
        />
      {/if}
      {#if saveAuditAsk}
        {@const req = saveAuditAsk}
        <Dialog
          title={t("audit.saveTitle")}
          ok={t("audit.saveRun")}
          wide
          onok={() => {
            saveAuditAsk = null;
            void openAudit();
          }}
          oncancel={() => (saveAuditAsk = null)}
        >
          <p class="note">{t("audit.saveBody")}</p>
          {#snippet extra()}
            <button
              type="button"
              onclick={() => {
                saveAuditAsk = null;
                void openRedactAsk();
              }}
            >
              {t("redact.apply")}
            </button>
            <button
              type="button"
              onclick={() => {
                saveAuditAsk = null;
                busy = true;
                editQueue = editQueue
                  .then(() => save(req.tab, req.as, true).then(() => {}))
                  .finally(() => (busy = false));
              }}
            >
              {t("audit.saveAnyway")}
            </button>
          {/snippet}
        </Dialog>
      {/if}
      {#if redactAsk}
        <Dialog
          title={t("redact.title")}
          ok={t("redact.ok")}
          canOk={!dialogSigned || redactBreakOk}
          onok={applyRedactions}
          oncancel={() => (redactAsk = false)}
        >
          {#if dialogSigned}
            <p class="sig-warn" role="alert">{t("csig.breakWarn")}</p>
            <label><input type="checkbox" bind:checked={redactBreakOk} />{t("csig.breakConfirm")}</label>
          {/if}
          <p class="note">{t("redact.body")}</p>
        </Dialog>
      {/if}
      {#if flattenAsk}
        <Dialog
          title={t("flat.title")}
          ok={t("flat.ok")}
          onok={flatten}
          oncancel={() => (flattenAsk = false)}
        >
          <p class="note">{t("flat.body")}</p>
        </Dialog>
      {/if}
      {#if ocrOpen && viewer}
        <OcrDialog
          current={page}
          count={viewer.pageCount}
          options={ocrOptions}
          skipText={ocrSkipText}
          english={ocrEnglish}
          onstart={startOcr}
          onclose={() => (ocrOpen = false)}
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
      {#if newOpen}
        <NewDocDialog onmake={makeNew} onclose={() => (newOpen = false)} />
      {/if}
      {#if picturesOpen}
        <PicturesDialog canOcr={ocrInstalled} onmake={makePictures} onclose={() => (picturesOpen = false)} />
      {/if}
      {#if mergeFiles_}
        <MergeDialog initial={mergeFiles_} onmerge={combine} onclose={() => (mergeFiles_ = null)} />
      {/if}
      {#if notice}
        <div
          class="toast notice"
          role="status"
          onmouseenter={() => (noticeHeld = true)}
          onmouseleave={() => (noticeHeld = false)}
          onfocusin={() => (noticeHeld = true)}
          onfocusout={() => (noticeHeld = false)}
        >
          <span dir="auto">{notice.text}</span>
          {#if notice.path}
            {@const where = notice.path}
            <button onclick={() => void revealItemInDir(where).catch((e) => (error = String(e)))}>
              {t("org.showFile")}
            </button>
          {/if}
          {#if notice.copy !== undefined}
            {@const text = notice.copy}
            <button
              onclick={() => void navigator.clipboard.writeText(text).catch((e) => (error = String(e)))}
            >
              {t("etext.copyText")}
            </button>
          {/if}
          <button onclick={() => (notice = null)} aria-label={t("app.dismiss")}>
            <Icon name="dismiss" size={16} />
          </button>
        </div>
      {/if}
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
      {#if error}
        <div class="toast" role="alert">
          <span>{error}</span>
          <button onclick={() => (error = "")} aria-label={t("app.dismiss")}>
            <Icon name="dismiss" size={16} />
          </button>
        </div>
      {/if}
      {#if pwPrompt}
        <div class="overlay">
          <form class="password" onsubmit={submitPassword}>
            <p dir="auto">
              {t("pw.protected", { name: pwPrompt.path ? nameOf(pwPrompt.path) : nameOf(initialPath ?? "") })}
            </p>
            <label>
              {t("pw.password")}
              <input
                type="password"
                bind:this={pwField}
                bind:value={password}
                autocomplete="off"
                onkeydown={(e) => e.key === "Escape" && (pwPrompt = null)}
              />
            </label>
            {#if pwPrompt.wrong}<p class="error" role="alert">{t("pw.wrong")}</p>{/if}
            <div class="actions">
              <button type="submit">{t("pw.open")}</button>
              <button type="button" onclick={() => (pwPrompt = null)}>{t("common.cancel")}</button>
            </div>
          </form>
        </div>
      {:else if !tabs.length}
        <div class="start">
          <div class="start-inner">
            <header class="hello">
              <h1>{greeting()}</h1>
              <p class="sub">{t("start.sub")}</p>
            </header>
            <div class="start-grid">
              <!-- Opening a file is what most starts are: the large panel. -->
              <button class="card primary-card" onclick={openDialog}>
                <span class="open-art"><Icon name="open" size={28} /></span>
                <span class="card-title">{t("app.openPdf")}</span>
                <span class="card-desc">{t("start.openDesc")}</span>
                <span class="open-hint">{t("app.openHint")}</span>
              </button>
              <div class="makes" role="group" aria-label={t("start.make")}>
                <button class="card make" onclick={() => void openWriter(null)}>
                  <span class="card-art"><Icon name="writeDoc" size={20} /></span>
                  <span class="card-text">
                    <span class="card-title">{t("w.new")}</span>
                    <span class="card-desc">{t("start.writeDesc")}</span>
                  </span>
                </button>
                <button class="card make" onclick={() => (newOpen = true)}>
                  <span class="card-art"><Icon name="newDoc" size={20} /></span>
                  <span class="card-text">
                    <span class="card-title">{t("new.open")}</span>
                    <span class="card-desc">{t("start.newDesc")}</span>
                  </span>
                </button>
                <button class="card make" onclick={() => (mergeFiles_ = [])}>
                  <span class="card-art"><Icon name="merge" size={20} /></span>
                  <span class="card-text">
                    <span class="card-title">{t("merge.open")}</span>
                    <span class="card-desc">{t("start.mergeDesc")}</span>
                  </span>
                </button>
                <button class="card make" onclick={() => (picturesOpen = true)}>
                  <span class="card-art"><Icon name="pictures" size={20} /></span>
                  <span class="card-text">
                    <span class="card-title">{t("pics.open")}</span>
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
                    <button class="recent-open" onclick={() => open(r.path)} title={r.path}>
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
                      onclick={() => {
                        forget(r.path);
                        recent = recentFiles();
                      }}
                    >
                      <Icon name="dismiss" size={16} />
                    </button>
                  </li>
                {/each}
              </ul>
            {/if}
          </div>
        </div>
      {/if}
      {#if viewer && hasSel && tool === "select" && !active?.organize && !noteEdit}
        {@const v = viewer}
        <SelectionBar
          viewer={v}
          editable={!!v.editor}
          onhighlight={() => markup("highlight")}
          oncopy={() => void copySelection(v, true)}
          oncomment={() => void commentSelection(v)}
          onedit={() => void editSelection(v)}
        />
      {/if}
      {#if tipsOpen}
        <TipsCard onclose={closeTips} />
      {/if}
      {#if paletteOpen}
        <CommandPalette
          extras={settingCommands()}
          onclose={() => {
            paletteOpen = false;
          }}
        />
      {/if}
      {#if restoreOffer}
        <div class="overlay">
          <div class="password" role="alertdialog" aria-modal="true" aria-labelledby="restore-title">
            <p id="restore-title" dir="auto">
              <strong>{t("restore.title", { name: restoreOffer.name })}</strong>
            </p>
            <p>{t("restore.body", { when: new Date(restoreOffer.when).toLocaleString(lang()) })}</p>
            <div class="actions">
              <!-- svelte-ignore a11y_autofocus -->
              <button class="primary" autofocus onclick={() => answerRestore(true)}>
                {t("restore.keep")}
              </button>
              <button onclick={() => answerRestore(false)}>{t("restore.discard")}</button>
            </div>
          </div>
        </div>
      {/if}
      {#if xfaReplace}
        {@const ask = xfaReplace}
        <div class="overlay">
          <div class="password" role="alertdialog" aria-modal="true" aria-labelledby="xfa-title">
            <p id="xfa-title"><strong>{t("xfa.replaceTitle")}</strong></p>
            <p dir="auto">{t("xfa.replaceBody", { name: ask.name })}</p>
            <div class="actions">
              <button
                class="xfa-replace"
                onclick={() => {
                  xfaReplace = null;
                  ask.resolve(true);
                }}
              >
                {t("xfa.replace")}
              </button>
              <!-- svelte-ignore a11y_autofocus -->
              <button
                class="primary xfa-cancel"
                autofocus
                onclick={() => {
                  xfaReplace = null;
                  ask.resolve(false);
                }}
              >
                {t("xfa.cancel")}
              </button>
            </div>
          </div>
        </div>
      {/if}
      {#if scriptAsk}
        {@const ask = scriptAsk}
        <div class="overlay">
          <div class="password" role="alertdialog" aria-modal="true" aria-labelledby="scripts-title">
            <p id="scripts-title"><strong>{t("scripts.askTitle")}</strong></p>
            <p dir="auto">{t("scripts.ask", { name: ask.name })}</p>
            <div class="actions">
              <!-- svelte-ignore a11y_autofocus -->
              <button
                class="primary scripts-run"
                autofocus
                onclick={() => {
                  scriptAsk = null;
                  void allowScripts(ask.tabId, true);
                }}
              >
                {t("scripts.run")}
              </button>
              <button
                class="scripts-dont"
                onclick={() => {
                  scriptAsk = null;
                  void allowScripts(ask.tabId, false);
                }}
              >
                {t("scripts.dontRun")}
              </button>
            </div>
          </div>
        </div>
      {:else if scriptAlerts.length}
        <div class="overlay">
          <div
            class="password script-alert"
            role="alertdialog"
            aria-modal="true"
            aria-labelledby="alert-title"
          >
            <p id="alert-title"><strong>{t("scripts.alertTitle")}</strong></p>
            <p dir="auto" class="alert-text">{scriptAlerts[0]}</p>
            <div class="actions">
              <!-- svelte-ignore a11y_autofocus -->
              <button class="primary" autofocus onclick={() => (scriptAlerts = scriptAlerts.slice(1))}>
                {t("scripts.ok")}
              </button>
            </div>
          </div>
        </div>
      {/if}
      {#if noteEdit}
        <div class="overlay">
          <form
            class="password"
            onsubmit={(e) => {
              e.preventDefault();
              saveNote();
            }}
          >
            <label>
              {noteEdit.marks
                ? t("selbar.commentTitle")
                : noteEdit.create?.kind === "freetext" || noteEdit.a?.kind === "freetext"
                  ? t("ctx.textTitle")
                  : t("ctx.noteTitle")}
              <!-- svelte-ignore a11y_autofocus -->
              <textarea
                rows="5"
                dir="auto"
                autofocus
                bind:value={noteEdit.text}
                onkeydown={(e) => {
                  if (e.key === "Escape") noteEdit = null;
                  if (e.key === "Enter" && e.ctrlKey) saveNote();
                }}></textarea>
            </label>
            <div class="actions">
              <button type="submit" class="primary">{t("ctx.noteSave")}</button>
              <button type="button" onclick={() => (noteEdit = null)}>{t("common.cancel")}</button>
            </div>
          </form>
        </div>
      {/if}
      {#if unsavedPrompt}
        <div class="overlay">
          <div class="password" role="alertdialog" aria-modal="true" aria-labelledby="unsaved-title">
            <p id="unsaved-title" dir="auto">
              <strong>{t("unsaved.title", { name: unsavedPrompt.tab.name })}</strong>
            </p>
            <p>{t("unsaved.body")}</p>
            <div class="actions">
              <!-- svelte-ignore a11y_autofocus -->
              <button class="primary" autofocus onclick={() => answerUnsaved("save")}>
                {t("unsaved.save")}
              </button>
              <button onclick={() => answerUnsaved("discard")}>{t("unsaved.discard")}</button>
              <button onclick={() => answerUnsaved("cancel")}>{t("common.cancel")}</button>
            </div>
          </div>
        </div>
      {/if}
      {#if printOpen && viewer}
        <PrintDialog
          {viewer}
          {transport}
          dpi={settings().printDpi}
          ondpi={(dpi) => updateSettings({ printDpi: dpi })}
          onclose={() => {
            printOpen = false;
            viewer?.scroller.focus();
          }}
        />
      {/if}
      {#if settingsOpen}
        <SettingsDialog
          {theme}
          {language}
          {checkUpdates}
          scripts={scriptsOn}
          onscripts={setScriptsOn}
          agents={agentsOn}
          onagents={(on) => {
            agentsOn = on;
            updateSettings({ agents: on });
            void (on ? agentStart(agentHost) : agentStop()).catch((e) => (error = String(e)));
          }}
          {author}
          {defaultAuthor}
          onauthor={(a) => {
            author = a;
            updateSettings({ author: a });
          }}
          onchange={changeSettings}
          oncheck={checkForUpdate}
          onclose={() => {
            settingsOpen = false;
            viewer?.scroller.focus();
          }}
        />
      {/if}
    </main>
  </div>
  {#if viewer}
    <!-- The status bar: page, text recognition, zoom. -->
    <footer>
      <label class="pageno">
        {t("rib.page")}
        <input
          id="page-input"
          inputmode="numeric"
          aria-label={t("bar.pageNumber")}
          bind:value={pageInput}
          onfocus={(e) => {
            editingPage = true;
            (e.currentTarget as HTMLInputElement).select();
          }}
          onblur={() => {
            editingPage = false;
            pageInput = String(page + 1);
          }}
          onkeydown={(e) => {
            if (e.key === "Enter") goToTyped();
            if (e.key === "Escape") (e.currentTarget as HTMLInputElement).blur();
          }}
          title={t("bar.goTo")}
        />
        <span>{t("rib.of", { pages: viewer.pageCount })}</span>
      </label>
      {#if active?.dirty}<span class="st-dirty">{t("unsaved.marker")}</span>{/if}
      <!-- What the chosen tool waits for, as Word says it: on the status bar. -->
      {#if !selAnnot && (tool === "note" || tool === "text" || tool === "stamp" || tool === "image" || tool === "tick" || tool === "cross" || tool === "sign")}
        <span class="ctx-hint st-hint">{t(`hint.${tool}` as "hint.note")}</span>
      {:else if tool === "certsign"}
        <span class="ctx-hint st-hint">{t("csig.drawHint")}</span>
      {:else if tool === "mscale"}
        <span class="ctx-hint st-hint">{t("hint.mscale")}</span>
      {:else if measureStatus && (tool === "mdist" || tool === "mperim" || tool === "marea")}
        {@const ms = measureStatus}
        <span class="st-measure" role="status">
          <button class="st-scale" title={t("scale.buttonTitle")} onclick={() => openScale(ms.page, false)}>
            <Icon name="measureScale" size={16} />{ms.ratio ?? t("scale.none")}
          </button>
          {#if ms.reading}<span class="st-reading">{ms.reading}</span>{/if}
          <span class="ctx-hint st-hint">
            {t(`hint.${tool}` as "hint.mdist")}{#if ms.snapping === "loading"}
              · {t("measure.snapLoading")}{/if}
          </span>
        </span>
      {/if}
      {#if active?.ocr}
        {@const run = active.ocr}
        {@const tab = active}
        <span class="ocr-run" role="status">
          <progress max={run.total} value={run.done}></progress>
          {t("ocr.running", { done: Math.min(run.done + 1, run.total), total: run.total })}
          <button onclick={() => stopOcr(tab)}>{t("ocr.stop")}</button>
        </span>
      {/if}
      <span class="grow"></span>
      {#each MODES as [m, icon, label] (m)}
        <button
          class="st-btn"
          class:active={mode === m}
          aria-pressed={mode === m}
          onclick={() => viewer?.setMode(m)}
          title={t(label)}
          aria-label={t(label)}
        >
          <Icon name={icon} size={16} />
        </button>
      {/each}
      <span class="sep"></span>
      <button
        class="st-btn"
        onclick={() => zoomBy(0.8)}
        title={t("bar.zoomOutTitle")}
        aria-label={t("bar.zoomOut")}
      >
        <Icon name="minus" size={16} />
      </button>
      <input
        class="zoom-slider"
        type="range"
        min="0"
        max="100"
        step="any"
        aria-label={t("rib.zoom")}
        value={zoomToSlider(zoomPct)}
        oninput={(e) => setZoomPct(sliderToZoom(Number(e.currentTarget.value)))}
        style:--fill={`${zoomToSlider(zoomPct)}%`}
      />
      <button
        class="st-btn"
        onclick={() => zoomBy(1.25)}
        title={t("bar.zoomInTitle")}
        aria-label={t("bar.zoomIn")}
      >
        <Icon name="plus" size={16} />
      </button>
      <button class="zoom" dir="ltr" onclick={() => viewer?.fitWidth()} title={t("bar.fitWidthTitle")}>
        {zoomPct}%
      </button>
    </footer>
  {:else if writer && wstatus}
    {@const ws = wstatus}
    <!-- The writer's status bar: pages, words, the preview's zoom. -->
    <footer>
      <span>{t("w.pageOf", { page: Math.min(ws.page + 1, Math.max(1, ws.pages)), pages: ws.pages })}</span>
      <span class="sep"></span>
      <span>{t("w.words", { n: ws.words })}</span>
      {#if ws.dirty}<span class="st-dirty">{t("unsaved.marker")}</span>{/if}
      {#if ws.error}
        <span class="sep"></span>
        <span class="st-error" dir="auto" title={ws.error}>{t("w.layoutFailed", { error: ws.error })}</span>
      {/if}
      <span class="grow"></span>
      <select
        class="wzoom"
        aria-label={t("w.zoom")}
        title={t("w.zoom")}
        value={String(writer.previewZoom)}
        onchange={(e) => writer?.setPreviewZoom(Number(e.currentTarget.value))}
      >
        <option value="0">{t("w.fit")}</option>
        {#each [0.5, 0.75, 1, 1.5, 2] as z (z)}
          <option value={String(z)}>{Math.round(z * 100)}%</option>
        {/each}
      </select>
    </footer>
  {/if}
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
  /* Title bar: brand colour in the light theme; the chosen document's tab
     joins the ribbon below it. */
  /* Title bar (Paper): flat, the mark and name, the document tabs as
     chips, then the quick tray, settings and the window controls. */
  .titlebar {
    display: flex;
    align-items: stretch;
    height: 44px;
    background: var(--title-bg);
    color: var(--title-text);
    border-bottom: 1px solid var(--edge);
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    align-self: center;
    height: 24px;
    padding-inline: 12px 14px;
    margin-inline-end: 4px;
    border-inline-end: 1px solid var(--line-soft);
  }
  .brand.alone {
    border-inline-end: 0;
  }
  /* The brand symbol, in the theme's logo colours (docs/brand.md). */
  .logo {
    display: grid;
    place-content: center;
    width: 22px;
    height: 22px;
  }
  .app-name {
    font-weight: 700;
    font-size: 14.5px;
    letter-spacing: -0.1px;
  }
  /* Save, Undo and Redo together on one tray. */
  .qat {
    display: flex;
    align-items: center;
    align-self: center;
    gap: 2px;
    padding: 3px;
    margin-inline-end: 6px;
    border-radius: 8px;
    background: var(--hover);
  }
  .qat button,
  .title-btn,
  .tab-new {
    display: grid;
    place-content: center;
    height: 28px;
    min-width: 28px;
    padding: 0 6px;
    border: 0;
    border-radius: var(--r-control);
    background: transparent;
    color: var(--text-2);
  }
  .qat button {
    height: 26px;
    min-width: 30px;
  }
  .title-btn {
    align-self: center;
    margin-inline-end: 4px;
    height: 32px;
    min-width: 32px;
  }
  .qat button:hover:not(:disabled) {
    background: var(--raised);
    color: var(--title-text);
  }
  .title-btn:hover,
  .tab-new:hover {
    background: var(--title-hover);
    color: var(--title-text);
  }
  .qat button:disabled {
    opacity: 0.4;
  }
  .tabbar {
    display: flex;
    align-items: center;
    gap: 2px;
    min-width: 0;
    padding: 0 4px;
    overflow-x: auto;
    scrollbar-width: none;
  }
  .tab-new {
    align-self: center;
    color: var(--muted);
  }
  .drag {
    flex: 1;
    min-width: 40px;
  }
  .winctl {
    display: flex;
    flex: none;
    margin-inline-start: 4px;
  }
  .winctl button {
    width: 46px;
    height: 100%;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--text-2);
    font-family: "Segoe Fluent Icons", "Segoe MDL2 Assets";
    font-size: 10px;
    padding: 0;
  }
  .winctl button:hover {
    background: var(--title-hover);
  }
  .winctl button.close:hover {
    background: var(--close-hover);
    color: #fff;
  }
  .tab {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 30px;
    max-width: 230px;
    min-width: 90px;
    padding-inline: 10px 6px;
    border-radius: 7px;
    color: var(--tab-text);
    cursor: default;
    transition:
      background-color var(--dur-fast) var(--ease),
      color var(--dur-fast) var(--ease);
  }
  .tab:hover {
    background: var(--tab-hover);
  }
  .tab.active {
    background: var(--tab-active);
    color: var(--text);
    box-shadow:
      0 0 0 1px var(--tab-border),
      0 1px 2px var(--tab-shadow);
  }
  /* The chosen document carries the cursor, as the mark does. */
  .tab.active::before {
    content: "";
    position: absolute;
    inset-inline-start: 0;
    top: 8px;
    bottom: 8px;
    width: 2px;
    border-radius: 1px;
    background: var(--brand-cursor);
    pointer-events: none;
  }
  .tab:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .tab-icon,
  .file-icon {
    flex: none;
    padding: 2px 4px 1px;
    border-radius: 3px;
    background: var(--pdf-badge);
    color: #fff;
    font-size: 8.5px;
    font-weight: 700;
    line-height: 1.2;
    letter-spacing: 0.04em;
  }
  .tab-icon.docfile,
  .file-icon.docfile {
    background: var(--doc-badge);
  }
  .tab-name {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tab-close {
    display: grid;
    place-content: center;
    width: 20px;
    height: 20px;
    border: 0;
    background: none;
    color: var(--muted);
    padding: 0;
    border-radius: 4px;
  }
  .tab-close:hover {
    background: var(--hover) !important;
    color: var(--text);
  }
  .tab:not(.active) .tab-close:hover {
    background: var(--title-hover) !important;
  }
  /* The ribbon: tab names, a search field for commands, then one row of
     commands on the same bar. */
  .ribbon {
    background: var(--bar);
    padding: 0 14px;
    border-bottom: 1px solid var(--edge);
  }
  .rtabs {
    display: flex;
    align-items: center;
    gap: 4px;
    height: 36px;
  }
  .rtab {
    position: relative;
    height: 36px;
    padding: 0 10px;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--text-2);
    transition: color var(--dur-fast) var(--ease);
  }
  .rtab:hover {
    background: transparent;
    color: var(--text);
  }
  .rtab.on {
    color: var(--text);
    font-weight: 700;
  }
  .rtab::after {
    content: "";
    position: absolute;
    left: 50%;
    bottom: 0;
    width: 0;
    height: 2px;
    border-radius: 2px 2px 0 0;
    background: var(--accent);
    transform: translateX(-50%);
    transition: width var(--dur) var(--ease);
  }
  .rtab.on::after {
    width: calc(100% - 20px);
  }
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
  .rtab.contextual,
  .rtab.contextual.on {
    color: var(--format);
  }
  .rtab.contextual::after {
    background: var(--format);
  }
  .ctxbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
    min-height: 46px;
    padding: 5px 0;
    border-top: 1px solid var(--line-soft);
    white-space: nowrap;
  }
  .panel {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px;
  }
  /* A run of commands with its name under it. The names fold away last
     when the ribbon is narrow (ribbonfit.ts), and in the single-line ribbon
     (app.css). */
  .grp {
    display: flex;
    flex-direction: column;
    align-items: center;
  }
  .cmds {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px;
  }
  .gname {
    font-size: 11px;
    line-height: 14px;
    color: var(--muted);
    white-space: nowrap;
    pointer-events: none;
  }
  .panel > .sep {
    height: 44px;
  }
  :global(.ctxbar.fitn) .panel > .sep,
  :global(html.ribbon-single) .panel > .sep {
    height: 26px;
  }
  /* Only when the reader changes tab: an animation as a document opens
     delays its first pages. */
  .ctxbar.switched .panel {
    animation: panel-in var(--dur) var(--ease);
  }
  .panel[hidden] {
    display: none;
  }
  @keyframes panel-in {
    from {
      opacity: 0;
      transform: translateY(-3px);
    }
  }
  /* Flat ribbon buttons: no frame until pointed at. */
  .ctxbar button:not(.primary):not(.swatch),
  header select,
  footer button {
    border-color: transparent;
    background: transparent;
    border-radius: 7px;
  }
  .ctxbar button:not(.primary):not(.swatch) {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    min-height: 34px;
    color: var(--text-2);
    transition:
      background-color var(--dur-fast) var(--ease),
      transform var(--dur-fast) var(--ease);
  }
  .ctxbar button:not(.primary):not(.swatch):hover:not(:disabled),
  header select:hover,
  footer button:hover:not(:disabled) {
    background: var(--hover);
    color: var(--text);
  }
  .ctxbar button:not(.swatch):active:not(:disabled) {
    transform: scale(0.96);
  }
  .ctxbar button.active,
  footer button.active {
    background: var(--accent-soft) !important;
    color: var(--accent-text) !important;
    border-color: transparent;
    font-weight: 700;
  }
  .ctxbar button.big {
    padding: 4px 10px;
  }
  .grow {
    flex: 1;
  }
  .ctx-hint {
    color: var(--muted);
  }
  .st-hint {
    margin-inline-start: 12px;
    padding: 1px 10px;
    border-radius: 10px;
    background: var(--accent-soft);
    color: var(--accent-text);
  }
  .ctx-kind {
    font-weight: 600;
  }
  /* Measuring (M23): the page's scale, the value so far, the tool's hint. */
  .st-measure {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin-inline-start: 8px;
  }
  .st-scale {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    direction: ltr;
  }
  .st-reading {
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    direction: ltr;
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
  .ocr-run {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-inline-start: 8px;
  }
  .ocr-run progress {
    width: 90px;
    accent-color: var(--accent);
  }
  textarea {
    width: min(420px, 80vw);
    background: var(--control);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    padding: 8px 8px;
    font: inherit;
    resize: vertical;
  }
  /* Unsaved changes: a dot in the accent. */
  .dirty {
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent);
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
    text-decoration-thickness: 2px;
    text-decoration-color: var(--hue-red);
  }
  .mk.sq {
    text-decoration: underline wavy;
    text-decoration-color: var(--hue-green);
  }
  .update {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 8px 8px 0;
    padding: 8px 8px 8px 16px;
    background: var(--note-bg);
    border: 1px solid var(--note-border);
    border-radius: var(--r-panel);
    flex: none;
  }
  .update button:not(.primary) {
    border-color: transparent;
    background: transparent;
    border-radius: var(--r-panel);
  }
  .update + .update {
    margin-top: 8px;
  }
  .update + .body,
  .update ~ .body {
    margin-top: 8px;
  }
  .sep {
    flex: none;
    width: 1px;
    height: 26px;
    margin-inline: 6px;
    background: var(--line-soft);
  }
  /* Status bar. */
  footer {
    display: flex;
    align-items: center;
    gap: 4px;
    height: 32px;
    padding: 0 14px;
    flex: none;
    background: var(--bar);
    border-top: 1px solid var(--edge);
    color: var(--text-2);
    font-size: 12px;
    user-select: none;
    white-space: nowrap;
  }
  footer .sep {
    height: 16px;
  }
  .st-btn {
    display: grid;
    place-content: center;
    width: 26px;
    height: 24px;
    padding: 0 !important;
    color: inherit;
  }
  .st-dirty {
    margin-inline-start: 8px;
    padding: 1px 8px;
    border-radius: 10px;
    background: var(--accent-soft);
    color: var(--accent);
  }
  .st-error {
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--error);
  }
  .wzoom {
    height: 24px;
    border: 1px solid transparent;
    border-radius: var(--r-control);
    background: transparent;
    color: inherit;
    font: inherit;
  }
  .pageno {
    display: flex;
    align-items: center;
    gap: 8px;
    font-variant-numeric: tabular-nums;
  }
  .pageno input {
    width: 5ch;
    height: 22px;
    padding: 0 4px;
    text-align: center;
    border-color: transparent;
    background: var(--raised);
    box-shadow: 0 0 0 1px var(--edge);
    border-radius: 5px;
    color: var(--text);
    font-size: 12px;
  }
  .zoom-slider {
    appearance: none;
    width: 110px;
    height: 4px;
    margin: 0 4px;
    padding: 0;
    border: 0;
    border-radius: 2px;
    background: linear-gradient(to right, var(--accent) var(--fill), var(--edge) var(--fill));
    cursor: pointer;
  }
  :global(html[dir="rtl"]) .zoom-slider {
    background: linear-gradient(to left, var(--accent) var(--fill), var(--edge) var(--fill));
  }
  .zoom-slider::-webkit-slider-thumb {
    appearance: none;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--raised);
    border: 0;
    box-shadow:
      0 0 0 1.5px var(--accent),
      0 1px 3px var(--popup-shadow);
    transition: transform var(--dur-fast) var(--ease);
  }
  .zoom-slider:hover::-webkit-slider-thumb {
    transform: scale(1.2);
  }
  .zoom {
    min-width: 6ch;
    padding: 2px 8px !important;
    text-align: center;
    font-size: 12px;
    color: inherit;
    font-variant-numeric: tabular-nums;
  }
  button,
  select,
  input {
    background: var(--control);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    padding: 4px 8px;
    font: inherit;
  }
  button {
    cursor: pointer;
  }
  button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  button:hover:not(:disabled),
  select:hover {
    background: var(--control-hover);
  }
  button.active {
    border-color: var(--accent);
    background: var(--selected);
  }
  button:focus-visible,
  select:focus-visible,
  input:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .body {
    flex: 1;
    display: flex;
    min-height: 0;
    background: var(--canvas);
  }
  main {
    position: relative;
    flex: 1;
    min-width: 0;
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
  .overlay {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    background: var(--overlay);
    z-index: 10;
  }
  .password {
    display: grid;
    gap: 12px;
    min-width: 320px;
    padding: 20px 24px;
    background: var(--bar);
    border: 1px solid var(--border);
    border-radius: var(--r-panel);
    color: var(--text);
  }
  .password p {
    margin: 0;
  }
  .password label {
    display: grid;
    gap: 4px;
  }
  .actions {
    display: flex;
    gap: 8px;
    justify-content: flex-end;
  }
  .error {
    color: var(--error);
  }
  .toast {
    position: absolute;
    left: 50%;
    bottom: 16px;
    transform: translateX(-50%);
    display: flex;
    gap: 12px;
    align-items: center;
    max-width: min(640px, 90%);
    padding: 8px 8px 8px 16px;
    background: var(--toast-bg);
    border: 1px solid var(--toast-border);
    border-radius: var(--r-panel);
    color: var(--toast-text);
    box-shadow: 0 8px 24px var(--popup-shadow);
    z-index: 11;
    animation: toast-in var(--dur) var(--ease);
  }
  @keyframes toast-in {
    from {
      opacity: 0;
      transform: translate(-50%, 8px);
    }
  }
  .toast button:not(.primary) {
    display: inline-grid;
    place-content: center;
    min-width: 28px;
    min-height: 28px;
    border-color: transparent;
    background: transparent;
    color: inherit;
  }
  .toast button:not(.primary):hover {
    background: color-mix(in srgb, currentColor 12%, transparent);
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
  .toast.notice {
    background: var(--bar);
    border-color: var(--border);
    color: var(--text);
  }

  /* The home page (Paper): a greeting, opening a file as the large panel,
     four ways to make something new, then the recent files. */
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
  .primary {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--on-accent);
    padding: 8px 16px;
  }
  .primary:hover {
    background: var(--primary-hover) !important;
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
  .sig-warn {
    margin: 0;
    padding: 8px 10px;
    border: 1px solid var(--error);
    border-radius: var(--r-control);
    color: var(--error);
    font-size: 12px;
  }
</style>
