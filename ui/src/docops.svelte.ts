// The open documents: the tab list, opening and closing them, and the
// queue every change goes through. The shell (App.svelte) shows what
// happens through `DocOpsCallbacks`; operations that can fail throw, and
// the shell or the agents' host (`agent-host.ts`) say so in their own way.
import { tick } from "svelte";
import { listen } from "@tauri-apps/api/event";
import { open as pickFile } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { docxRefusal } from "./agent-docx";
import { AgentError, notEditing } from "./agent-util";
import {
  annotAdd,
  annotMove,
  annotResize,
  closeDoc,
  compareCancel,
  compareFiles,
  docMargins,
  docxOpen,
  editGroupBegin,
  editGroupEnd,
  fieldButton,
  fieldCommit,
  fieldKeystroke,
  formFields,
  formScripts,
  formScriptsAllow,
  measureAdd,
  ocrCancel,
  ocrFirst,
  ocrStart,
  openDoc,
  outline as loadOutline,
  recoveryOffer,
  transports,
  writerClose,
  writerNew,
  writerOpen,
  writerPicture,
  xfaOpen,
  type AnnotView,
  type Changed,
  type DocInfo,
  type ItemView,
  type LinkView,
  type ObjectView,
  type OcrOptions,
  type OcrProgress,
  type ParagraphView,
  type ScriptChanged,
  type Transport,
  type WriterOpened,
  type XfaOpened,
} from "./api";
import type { Compared, CompareProgress } from "./compare";
import { EditQueue, fromChanged, type ApplyAnswer } from "./editqueue";
import { t } from "./i18n.svelte";
import type { ItemDefaults } from "./items";
import type { MeasureStatus } from "./measure";
import { lastView, remember } from "./recent";
import { can, nameOf, normalizePath, samePath, type Capability, type Tab, type TabCompare } from "./tabs";
import { toasts, type Notice } from "./notices.svelte";
import { Viewer, type Tool, type ViewState } from "./viewer";
import type { Writer, WriterStatus } from "./writer/writer";

/** Redaction marks are drawn in red, whatever colour is chosen. */
const REDACT_COLOR = [0.86, 0.1, 0.1];

/** What the shell does when documents change. Calls for one tab come only while it is the active one. */
export interface DocOpsCallbacks {
  /** The active viewer moved, zoomed or turned a page. */
  onViewerRefresh(tab: Tab, v: Viewer): void;
  /** Tab `tab` became the active one. */
  onTabActivated(tab: Tab, v: Viewer): void;
  /** The active tab's viewer was replaced (its pages changed). */
  onViewerReplaced(v: Viewer): void;
  onSelection(has: boolean): void;
  onAnnotSelect(a: AnnotView | null): void;
  onAnnotOpen(a: AnnotView): void;
  onItemSelection(items: ItemView[]): void;
  onParagraph(p: ParagraphView | null): void;
  onObject(o: { page: number; obj: ObjectView } | null): void;
  onLink(o: { page: number; obj: LinkView } | null): void;
  onMeasure(st: MeasureStatus | null): void;
  onNoScale(page: number): void;
  onCalibrated(page: number, from: number[], to: number[]): void;
  onSnip(v: Viewer, page: number, rect: number[]): void;
  onCertSignBox(page: number, rect: [number, number, number, number]): void;
  onEditTable(page: number, item: ItemView): void;
  onPlace(tabId: number, tool: Tool, page: number, rect: number[]): void;
  onNoText(tabId: number, page: number): void;
  onLostText(text: string): void;
  onRestoreOffer(offer: { tabId: number; name: string; when: number }): void;
  onScriptAsk(ask: { tabId: number; name: string }): void;
  onScriptAlerts(alerts: string[]): void;
  onScriptPrint(): void;
  /** A page with no text was shown in tab `tabId`: offer recognition. */
  onOcrOffer(tabId: number): void;
  onAllTabsClosed(): void;
  /** The Changes panel opens (`on`) or closes for the active tab. */
  onCompareShown(on: boolean): void;
  /** After a change of tab `tabId`'s document: panels read it again. */
  refreshPanels(tabId: number, opts: { rewritten: boolean }): void;
  tool(): Tool;
  drawStyle(): { width: number; fill: number[] | null; color: number[] };
  itemDefaults(): ItemDefaults;
  author(): string;
  colors(): { markup: number[]; draw: number[] };
  ocrInstalled(): boolean;
  loadFonts(): void;
}

/** An OCR error as the reader sees it: missing English models in their own words. */
export function ocrMessage(e: unknown): string {
  const s = String(e);
  return /english ocr models are not installed/i.test(s) ? t("ocr.englishMissing") : s;
}

export class DocOps {
  // Tabs hold class instances; keep the array itself reactive, not deep.
  tabs: Tab[] = $state.raw([]);
  activeId = $state(0);
  /** Each tab's page area, bound by the shell. */
  hosts: Record<number, HTMLDivElement> = $state({});
  /** The active writer's state, for its ribbon and status bar. */
  wstatus: WriterStatus | null = $state.raw(null);
  /** Form scripts run (Settings, M24). */
  scriptsOn = $state(true);
  readonly active: Tab | null = $derived(this.tabs.find((x) => x.id === this.activeId) ?? null);
  readonly viewer: Viewer | null = $derived(this.active?.viewer ?? null);
  readonly writer: Writer | null = $derived(this.active?.writer ?? null);
  /** Per-tab edit queue and unified post-change refresh coordinator. */
  readonly queue: EditQueue;
  /** Bench mode: nothing remembered, no offers. */
  bench = false;
  transport: Transport = transports.protocol;

  private nextId = 1;
  private readonly cb: DocOpsCallbacks;
  /** Tabs whose form scripts were decided on (allowed, refused or asked). */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- bookkeeping, never shown
  private readonly scriptsDecided = new Map<number, Promise<void>>();
  private lastShown = "";
  /** Compare's code (M16), loaded on first use: nothing of it at start-up. */
  private cmpMod: typeof import("./compare") | null = null;

  constructor(cb: DocOpsCallbacks) {
    this.cb = cb;
    this.queue = new EditQueue({
      getTab: (id) => this.tab(id),
      isActive: (id) => id === this.activeId,
      patchStatus: (id, p) =>
        this.patchTab(id, {
          dirty: p.dirty,
          canUndo: p.canUndo,
          canRedo: p.canRedo,
          ...(p.path !== undefined ? { path: p.path, name: nameOf(p.path) } : {}),
          ...(p.clearXfa ? { xfa: null } : {}),
        }),
      replaceViewer: (id, info) => this.replaceViewer(id, info),
      reloadOutline: (id) => this.reloadOutline(id),
      refreshPanels: (id, o) => {
        if (id === this.activeId) cb.refreshPanels(id, o);
      },
      refuseDocx: (tab, isAgent) => {
        if (isAgent) throw new AgentError(docxRefusal(tab.id));
        return this.refuse(this.tab(tab.id));
      },
      notEditing: (v) => notEditing(v as Viewer),
      closedError: (id) => new AgentError(`tab ${id} was closed`),
      beginGroup: (doc) => editGroupBegin(doc),
      endGroup: (doc, keep) => editGroupEnd(doc, keep),
    });
  }

  tab(id: number | undefined): Tab | null {
    return this.tabs.find((x) => x.id === id) ?? null;
  }

  /** Tabs are replaced, never mutated, so that everything derived from them updates. */
  patchTab(id: number, patch: Partial<Tab>) {
    this.tabs = this.tabs.map((x) => (x.id === id ? { ...x, ...patch } : x));
  }

  /**
   * True when `tab` cannot do `cap` (`tabs.ts` `can`); a Word tab says its
   * pages are not marked up. False with no tab: callers check that themselves.
   */
  refuse(tab: Tab | null | undefined, cap: Capability = "pdfEdit"): boolean {
    if (!tab || can(tab, cap)) return false;
    if (tab.kind === "docx") toasts.show({ text: t("docx.readonly"), path: null });
    return true;
  }

  /**
   * Shows tab `id`. Order matters: the old tab is deactivated while still
   * visible (it records its place), and the new one is activated only once
   * shown (a hidden element cannot be scrolled back to its place).
   */
  async activate(id: number) {
    for (const x of this.tabs) if (x.id !== id) x.viewer?.setActive(false);
    this.activeId = id;
    await tick();
    const tab = this.tab(id);
    tab?.viewer?.setActive(true);
    if (tab?.writer) {
      (window as unknown as { __writer: Writer }).__writer = tab.writer;
      tab.writer.setActive(true);
      tab.writer.refreshStatus();
    }
    if (tab?.viewer) {
      (window as unknown as { __viewer: Viewer }).__viewer = tab.viewer;
      this.cb.onTabActivated(tab, tab.viewer);
      this.refresh(tab.id);
      tab.viewer.scroller.focus();
    }
  }

  /** Shows the next or previous tab. */
  cycle(dir: number) {
    if (this.tabs.length < 2) return;
    const i = this.tabs.findIndex((x) => x.id === this.activeId);
    void this.activate(this.tabs[(i + dir + this.tabs.length) % this.tabs.length].id);
  }

  /** Adds an empty tab of `kind` and makes it the active one; its id. */
  private async addTab(path: string, name: string, kind: Tab["kind"]): Promise<number> {
    const id = this.nextId++;
    // Deactivate the visible tab while it is still visible, so it records
    // where the reader was before it is hidden.
    for (const x of this.tabs) x.viewer?.setActive(false);
    this.tabs = [
      ...this.tabs,
      {
        id,
        path,
        name,
        viewer: null,
        outline: null,
        dirty: false,
        canUndo: false,
        canRedo: false,
        organize: false,
        ocr: null,
        ocrOffered: false,
        writer: null,
        kind,
      },
    ];
    this.activeId = id;
    await tick();
    return id;
  }

  /** Shows an opened PDF in a new tab and makes it the active one. */
  async addPdfTab(realPath: string, info: DocInfo, docx = false): Promise<{ id: number; v: Viewer }> {
    const id = await this.addTab(realPath, nameOf(realPath), docx ? "docx" : "pdf");
    const v = this.makeViewer(id, info);
    const saved = this.bench ? undefined : lastView(realPath);
    if (saved) v.restore(saved);
    this.patchTab(id, { viewer: v });
    void this.activate(id);
    if (!this.bench && !docx)
      void recoveryOffer(info.doc)
        .then((when) => {
          if (when) this.cb.onRestoreOffer({ tabId: id, name: nameOf(realPath), when });
        })
        .catch(() => {});
    void loadOutline(info.doc)
      .then((o) => this.patchTab(id, { outline: o }))
      .catch(() => this.patchTab(id, { outline: [] }));
    return { id, v };
  }

  /**
   * Opens a PDF in a new tab; `path` null opens the launch file (`realPath`
   * names it). A dynamic XFA form is swapped for its copy after `xfaWait` ms,
   * or before this answers with 0 (agents). Throws what the engine said.
   */
  async openPdf(
    path: string | null,
    realPath: string,
    pw: string | null,
    xfaWait: number,
  ): Promise<{ id: number; v: Viewer }> {
    const info = await openDoc(path, pw);
    const r = await this.addPdfTab(realPath, info);
    if (xfaWait > 0) {
      // Off the first page's path.
      void this.xfaFollow(r.id, r.v, pw, xfaWait).catch(() => {});
      return r;
    }
    const v = await this.xfaFollow(r.id, r.v, pw, 0);
    return { id: r.id, v: v ?? r.v };
  }

  /** Opens a Word document: WordCraft lays it out, and its pages show as a PDF. Throws. */
  async openDocx(path: string, pw: string | null): Promise<{ id: number; v: Viewer }> {
    const o = await docxOpen(path, pw);
    const r = await this.addPdfTab(path, o.info, true);
    this.patchTab(r.id, { dirty: o.status.dirty, canUndo: o.status.can_undo, canRedo: o.status.can_redo });
    if (!this.bench) remember(path, nameOf(path), o.info.page_count, r.v.viewState());
    return r;
  }

  /**
   * A dynamic XFA form (M25) shows "requires Adobe Reader": once the first
   * page is up, it is laid out as a copy and the tab shows the copy. The
   * new viewer, or null when the file is not such a form.
   */
  async xfaFollow(tabId: number, v: Viewer, pw: string | null, wait: number): Promise<Viewer | null> {
    // `wait` ms: after the first pages are drawn (as form fields), so other
    // files open as fast as before. Agents wait for the answer, with no delay.
    if (wait > 0) await new Promise((r) => setTimeout(r, wait));
    let x: XfaOpened | null;
    // Other files answer at once; a form being laid out says so.
    let converting: Notice | null = null;
    const slow = setTimeout(() => {
      const name = this.tab(tabId)?.name ?? "";
      converting = { text: t("xfa.converting", { name }), path: null, sticky: true };
      toasts.show(converting);
    }, 400);
    try {
      x = await xfaOpen(v.info.doc);
    } catch (e) {
      toasts.show({ text: t("xfa.failed", { error: String(e) }), path: null });
      return null;
    } finally {
      clearTimeout(slow);
      if (converting) toasts.clear(converting);
    }
    const tab = this.tab(tabId);
    if (!x || !tab || tab.viewer !== v) return null;
    let info: DocInfo;
    try {
      info = await openDoc(x.copy, pw);
    } catch (e) {
      toasts.show({ text: t("xfa.failed", { error: String(e) }), path: null });
      return null;
    }
    void closeDoc(v.info.doc);
    this.replaceViewer(tabId, info);
    this.patchTab(tabId, { xfa: { original: tab.path, copy: x.copy, warnings: x.warnings } });
    const more = x.warnings.length ? ` ${t("xfa.warnings", { n: x.warnings.length })}` : "";
    toasts.show({ text: t("xfa.converted") + more, path: null });
    return this.tab(tabId)?.viewer ?? null;
  }

  /**
   * Opens a document to write: a saved one (`.edoc`), or a new one with
   * null. A tab that has it already is shown. Throws.
   */
  async openWriter(path: string | null): Promise<{ id: number; w: Writer | null }> {
    const existing = path ? this.tabs.find((x) => samePath(x.path, path)) : null;
    if (existing) {
      await this.activate(existing.id);
      return { id: existing.id, w: existing.writer };
    }
    // The editor loads only when a document is written, not at start-up.
    const [opened, mod]: [WriterOpened, typeof import("./writer/writer")] = await Promise.all([
      path ? writerOpen(path) : writerNew(),
      import("./writer/writer"),
    ]);
    this.cb.loadFonts();
    const id = await this.addTab(path ?? "", path ? nameOf(path) : t("w.untitled"), "writer");
    const w = new mod.Writer(this.hosts[id], opened, {
      pageBreak: t("w.pageBreakLabel"),
      preview: t("w.preview"),
      page: (n) => t("w.pageN", { n }),
    });
    w.onStatus = (s) => {
      const tab = this.tab(id);
      if (tab && (tab.dirty !== s.dirty || tab.canUndo !== s.canUndo || tab.canRedo !== s.canRedo))
        this.patchTab(id, { dirty: s.dirty, canUndo: s.canUndo, canRedo: s.canRedo });
      if (id === this.activeId) this.wstatus = s;
    };
    w.onError = (e) => toasts.fail(e);
    w.pickPicture = async () => {
      const r = await pickFile({
        filters: [{ name: t("tool.image"), extensions: ["png", "jpg", "jpeg", "gif", "webp"] }],
      });
      return typeof r === "string" ? writerPicture(w.id, normalizePath(r)) : null;
    };
    this.patchTab(id, { writer: w });
    if (path && !this.bench) remember(path, nameOf(path), 0, {} as ViewState);
    await this.activate(id);
    return { id, w };
  }

  /** Closes tab `id` at once (its changes were saved or let go). */
  closeTabNow(id: number) {
    const i = this.tabs.findIndex((x) => x.id === id);
    if (i < 0) return;
    const tab = this.tabs[i];
    if (tab.viewer) {
      if (!this.bench) remember(tab.path, tab.name, tab.viewer.pageCount, tab.viewer.viewState());
      void compareCancel(tab.viewer.info.doc).catch(() => {});
      void closeDoc(tab.viewer.info.doc);
      tab.viewer.destroy();
    }
    if (tab.writer) {
      void writerClose(tab.writer.id).catch(() => {});
      tab.writer.destroy();
      if (this.activeId === id) this.wstatus = null;
    }
    this.tabs = this.tabs.filter((x) => x.id !== id);
    this.queue.drop(id);
    this.scriptsDecided.delete(id);
    delete this.hosts[id];
    if (this.activeId === id) {
      const next = this.tabs[Math.min(i, this.tabs.length - 1)];
      if (next) void this.activate(next.id);
      else {
        this.activeId = 0;
        this.cb.onAllTabsClosed();
      }
    }
  }

  /** The active viewer's place changed: the shell shows it, and it is remembered. */
  private refresh(id: number) {
    const tab = this.tab(id);
    const v = tab?.viewer;
    if (!tab || !v || tab.id !== this.activeId) return;
    this.cb.onViewerRefresh(tab, v);
    if (!this.bench) remember(tab.path, tab.name, v.pageCount, v.viewState());
    this.ocrFollow(tab, v);
  }

  /** A viewer for tab `id` showing `info`, wired to the shell and the editor. */
  private makeViewer(id: number, info: DocInfo): Viewer {
    const cb = this.cb;
    const docx = this.tab(id)?.kind === "docx";
    const isActive = () => id === this.activeId;
    const v = new Viewer(this.hosts[id], info, this.transport);
    v.onUpdate = () => this.refresh(id);
    v.onExternalLink = (uri) => void openUrl(uri).catch((e) => toasts.fail(String(e)));
    v.onSelection = (has) => {
      if (isActive()) cb.onSelection(has);
    };
    v.onSnip = (page, rect) => cb.onSnip(v, page, rect);
    v.onCertSign = (page, rect) => {
      if (isActive()) cb.onCertSignBox(page, rect as [number, number, number, number]);
    };
    v.onItemsChanged = (c) => this.queue.apply(id, fromChanged(c, { skipItems: true }));
    v.onItemSelection = (items) => {
      if (isActive()) cb.onItemSelection(items);
    };
    v.onParagraph = (p) => {
      if (isActive()) cb.onParagraph(p);
    };
    v.onObject = (o) => {
      if (isActive()) cb.onObject(o);
    };
    v.onNoText = (page) => {
      if (isActive()) cb.onNoText(id, page);
    };
    v.onLink = (o) => {
      if (isActive()) cb.onLink(o);
    };
    v.onLostText = (text) => cb.onLostText(text);
    v.pickPicture = async () => {
      const r = await pickFile({ filters: [{ name: "JPEG, PNG", extensions: ["jpg", "jpeg", "png"] }] });
      return typeof r === "string" ? r : null;
    };
    v.onEditTable = (page, item) => cb.onEditTable(page, item);
    void docMargins(info.doc)
      .then((m) => (v.margins = m))
      .catch(() => {});
    v.onError = (e) => toasts.fail(String(e));
    v.itemDefaults = () => cb.itemDefaults();
    v.onAnnotOpen = (a) => cb.onAnnotOpen(a);
    v.onAnnotSelect = (a) => {
      if (isActive()) cb.onAnnotSelect(a);
    };
    v.onMeasure = (st) => {
      if (isActive()) cb.onMeasure(st);
    };
    v.onNoScale = (page) => {
      if (isActive()) cb.onNoScale(page);
    };
    v.onCalibrated = (page, from, to) => {
      if (isActive()) cb.onCalibrated(page, from, to);
    };
    v.tool = cb.tool();
    v.drawStyle = cb.drawStyle();
    // A Word tab's view is a PDF made from the document: nothing is drawn on it.
    v.editor = docx
      ? null
      : {
          add: (n) =>
            this.runEdit(id, (doc) =>
              annotAdd(doc, {
                ...n,
                color: n.kind === "redact" ? REDACT_COLOR : cb.colors().draw,
                author: cb.author(),
              }),
            ),
          move: (aid, dx, dy) => this.runEdit(id, (doc) => annotMove(doc, aid, dx, dy)),
          resize: (aid, rect) => this.runEdit(id, (doc) => annotResize(doc, aid, rect)),
          place: (tl, page, rect) => cb.onPlace(id, tl, page, rect),
          measure: (m) =>
            this.runEdit(id, (doc) =>
              measureAdd(doc, { ...m, color: cb.colors().draw, author: cb.author() }),
            ),
          fields: () =>
            formFields(info.doc).then((f) => {
              if (f.length) void this.decideScripts(id, info.doc);
              return f;
            }),
          commitField: (fid, value) =>
            this.runScriptEdit(id, (doc) => fieldCommit(doc, fid, value), { skipFields: true }),
          pressButton: (fid) => this.runScriptEdit(id, (doc) => fieldButton(doc, fid), { skipFields: true }),
          keystroke: (fid, value, change) => fieldKeystroke(info.doc, fid, value, change),
        };
    return v;
  }

  /**
   * Shows tab `tabId`'s document anew after its pages changed: a new viewer
   * at the same place, and the bookmarks read again (their pages moved).
   */
  replaceViewer(tabId: number, info: DocInfo) {
    const tab = this.tab(tabId);
    const old = tab?.viewer;
    if (!tab || !old) return;
    const state = old.viewState();
    const isActive = tabId === this.activeId;
    old.destroy();
    if (tab.compare) {
      this.patchTab(tabId, { compare: null });
      if (isActive) this.cb.onCompareShown(false);
    }
    const v = this.makeViewer(tabId, info);
    v.restore(state);
    if (!isActive) v.setActive(false);
    this.patchTab(tabId, { viewer: v });
    if (isActive) {
      (window as unknown as { __viewer: Viewer }).__viewer = v;
      this.cb.onViewerReplaced(v);
      this.refresh(tabId);
    }
    void loadOutline(info.doc)
      .then((o) => this.patchTab(tabId, { outline: o }))
      .catch(() => this.patchTab(tabId, { outline: [] }));
  }

  /** Reads tab `tabId`'s bookmarks again (after they changed). */
  reloadOutline(tabId: number) {
    const v = this.tab(tabId)?.viewer;
    if (!v) return;
    void loadOutline(v.info.doc)
      .then((o) => this.patchTab(tabId, { outline: o }))
      .catch(() => {});
  }

  // ------------------------------------------------------------- edits

  /**
   * Runs an edit of tab `tabId` after the ones before it, so they reach the
   * history in order; the shell shows a failure.
   */
  runEdit(tabId: number, fn: (doc: number) => Promise<Changed>, extra?: Partial<ApplyAnswer>): Promise<void> {
    return this.queue
      .run(
        tabId,
        async (doc) => {
          const c = await fn(doc);
          this.queue.apply(tabId, fromChanged(c, extra));
        },
        { onEditing: "finish" },
      )
      .catch((e) => toasts.fail(String(e)));
  }

  /** `runEdit` for form scripts (M24), then what the scripts showed and asked for. */
  runScriptEdit(
    tabId: number,
    fn: (doc: number) => Promise<ScriptChanged>,
    extra?: Partial<ApplyAnswer>,
  ): Promise<ScriptChanged | null> {
    let out: ScriptChanged | null = null;
    return this.runEdit(
      tabId,
      async (doc) => {
        out = await fn(doc);
        return out;
      },
      extra,
    ).then(() => {
      if (out) this.scriptEffects(tabId, out);
      return out;
    });
  }

  /** Shows what a form's scripts said and does what they asked for (M24). */
  private scriptEffects(tabId: number, c: ScriptChanged) {
    const cb = this.cb;
    const v = this.tab(tabId)?.viewer;
    if (!c.ok && c.message) toasts.show({ text: c.message, path: null });
    for (const e of c.effects.errors) toasts.show({ text: t("scripts.error", { msg: e }), path: null });
    if (c.effects.alerts.length) cb.onScriptAlerts(c.effects.alerts);
    if (!v) return;
    v.applyFieldChanges(c);
    for (const r of c.effects.requests) {
      if (r.type === "print" && tabId === this.activeId) cb.onScriptPrint();
      else if (r.type === "page") v.goToPage(r.value);
      else if (r.type === "focus") v.focusFieldNamed(r.value);
    }
  }

  /**
   * Whether a tab's form scripts run (M24): not when Settings turns them
   * off; a file from the internet asks first; else they run. Once per tab.
   */
  decideScripts(tabId: number, doc: number): Promise<void> {
    let p = this.scriptsDecided.get(tabId);
    if (!p) {
      p = this.decide(tabId, doc);
      this.scriptsDecided.set(tabId, p);
    }
    return p;
  }

  private async decide(tabId: number, doc: number) {
    try {
      const s = await formScripts(doc);
      if (!s.has_scripts) return;
      if (!this.scriptsOn) {
        await formScriptsAllow(doc, false);
        return;
      }
      const tab = this.tab(tabId);
      if (s.internet) this.cb.onScriptAsk({ tabId, name: tab ? nameOf(tab.path) : "" });
      else await this.allowScripts(tabId, true);
    } catch {
      // The form fills as a plain one.
    }
  }

  /** Lets a tab's scripts run, or not; allowed, the open action runs and fields show their formats. */
  async allowScripts(tabId: number, yes: boolean) {
    await this.runScriptEdit(tabId, (doc) => formScriptsAllow(doc, yes), { fields: yes });
  }

  /** The Settings switch for form scripts. */
  setScriptsOn(on: boolean) {
    this.scriptsOn = on;
    for (const tab of this.tabs) {
      if (!tab.viewer || !this.scriptsDecided.has(tab.id)) continue;
      if (on) {
        this.scriptsDecided.delete(tab.id);
        void this.decideScripts(tab.id, tab.viewer.info.doc);
      } else {
        void formScriptsAllow(tab.viewer.info.doc, false).catch(() => {});
      }
    }
  }

  // --------------------------------------------------------------- OCR

  /**
   * While text is recognised, the pages on screen are read first. A page
   * shown without any text is offered recognition, once per document.
   */
  private ocrFollow(tab: Tab, v: Viewer) {
    const shown = v.shownPages();
    const key = `${tab.id}:${shown.join(",")}`;
    if (key === this.lastShown) return;
    this.lastShown = key;
    if (tab.ocr) {
      void ocrFirst(v.info.doc, shown).catch(() => {});
      return;
    }
    if (!this.cb.ocrInstalled() || tab.ocrOffered || this.bench) return;
    const p = shown[0];
    void v.loadText(p).then((txt) => {
      const now = this.tab(tab.id);
      if (!now || now.ocrOffered || now.ocr || now.viewer !== v || v.currentPage() !== p) return;
      if (!txt.text.trim()) {
        this.cb.onOcrOffer(tab.id);
        this.patchTab(tab.id, { ocrOffered: true });
      }
    });
  }

  /** Starts recognising text on `pages` of tab `tabId`; the run's number. Throws the reader's message. */
  async startOcr(tabId: number, pages: number[], options: OcrOptions, skipText: boolean): Promise<number> {
    const v = this.tab(tabId)?.viewer;
    if (!v) throw new AgentError(`tab ${tabId} was closed`);
    let run: number;
    try {
      run = await ocrStart(v.info.doc, pages, v.shownPages(), options, skipText);
    } catch (e) {
      // The reader's words, as the OCR dialog and agents show them.
      throw ocrMessage(e);
    }
    this.patchTab(tabId, { ocr: { run, done: 0, total: pages.length }, ocrOffered: true });
    return run;
  }

  stopOcr(tabId: number) {
    const tab = this.tab(tabId);
    if (tab?.viewer) void ocrCancel(tab.viewer.info.doc).catch(() => {});
    this.patchTab(tabId, { ocr: null });
  }

  onOcrProgress(p: OcrProgress) {
    const tab = this.tabs.find((x) => x.viewer?.info.doc === p.doc);
    if (!tab || !tab.ocr || tab.ocr.run !== p.run) return;
    if (p.pages.length) tab.viewer?.forgetText(p.pages);
    if (p.status)
      this.patchTab(tab.id, {
        dirty: p.status.dirty,
        canUndo: p.status.can_undo,
        canRedo: p.status.can_redo,
      });
    if (!p.finished) {
      this.patchTab(tab.id, { ocr: { run: p.run, done: p.done, total: p.total } });
      return;
    }
    this.patchTab(tab.id, { ocr: null });
    if (p.error) toasts.fail(`${tab.name}: ${ocrMessage(p.error)}`);
    else {
      const n = p.done - p.skipped;
      toasts.show({
        text: p.skipped ? t("ocr.doneSkipped", { n, skipped: p.skipped }) : t("ocr.done", { n }),
        path: null,
      });
    }
  }

  // ------------------------------------------------------- compare (M16)

  /**
   * Compares tab `tabId`'s document (the newer version) with the file at
   * `older` (a path as typed) and shows the changes on its pages. The
   * answer, or null when it was cancelled or the tab changed meanwhile;
   * throws what failed (a password needed among them).
   */
  async compareWith(tabId: number, older: string, pw: string | null): Promise<Compared | null> {
    const tab = this.tab(tabId);
    const v = tab?.viewer;
    if (!tab || !v) return null;
    const doc = v.info.doc;
    // A paragraph being typed is written first: its page is read whole.
    await v.textEdits.finish();
    this.cmpMod ??= await import("./compare");
    const reading = (done: number, total: number) =>
      toasts.show({ text: t("cmp.reading", { done, total }), path: null, sticky: true });
    reading(0, 0);
    const off = await listen<CompareProgress>("compare-progress", (e) => {
      if (e.payload.doc === doc) reading(e.payload.done, e.payload.total);
    });
    let r: Compared;
    try {
      r = await compareFiles(doc, older, pw);
    } finally {
      off();
      toasts.show(null);
    }
    if (!r.complete || !this.tabs.some((x) => x.id === tab.id && x.viewer === v)) return null;
    this.showCompare(tab.id, { other: older, otherPw: pw, side: "new", result: r, current: -1 });
    if (r.old_words === 0 && r.new_words === 0) toasts.show({ text: t("cmp.noText"), path: null });
    else if (!r.changes.length) toasts.show({ text: t("cmp.identical"), path: null });
    else if (r.no_text_old.length || r.no_text_new.length)
      toasts.show({
        text: t("cmp.noTextPages", { n: r.no_text_old.length + r.no_text_new.length }),
        path: null,
      });
    return r;
  }

  /** Shows `c` on the tab's pages and in the Changes panel. */
  showCompare(tabId: number, c: TabCompare) {
    const v = this.tab(tabId)?.viewer;
    if (!v || !this.cmpMod) return;
    this.patchTab(tabId, { compare: c });
    v.setCompare(this.cmpMod.marksFor(c.result, c.side), c.current);
    if (tabId === this.activeId) this.cb.onCompareShown(true);
  }

  /** Ends the tab's comparison: its marks go and the Changes panel closes. */
  endCompare(tabId: number) {
    const tab = this.tab(tabId);
    if (!tab?.compare) return;
    tab.viewer?.setCompare(null);
    this.patchTab(tabId, { compare: null });
    if (tabId === this.activeId) this.cb.onCompareShown(false);
  }

  /** Shows change `i` of the tab's comparison. */
  pickChange(tabId: number, i: number) {
    const tab = this.tab(tabId);
    if (!tab?.compare || !tab.viewer) return;
    this.patchTab(tab.id, { compare: { ...tab.compare, current: i } });
    tab.viewer.showChange(i);
  }
}
