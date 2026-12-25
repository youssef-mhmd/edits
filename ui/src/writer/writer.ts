// The document writer (M9): a rich text editor beside a live preview of
// the laid-out pages. Plain DOM, like the viewer; Svelte is only the shell.
//
// The editor (ProseMirror) holds the document. After every change its JSON
// and the page setup go to Rust (`writer_layout`), which lays the pages out
// with Typst and answers with each page's hash and where each top-level
// block starts. Pages whose hash changed are drawn again, visible ones
// first. Only the newest state is ever laid out: changes made while a
// layout runs are sent together once it is done.

import { baseKeymap, chainCommands, lift, setBlockType, toggleMark } from "prosemirror-commands";
import { dropCursor } from "prosemirror-dropcursor";
import { gapCursor } from "prosemirror-gapcursor";
import { history, redo, redoDepth, undo, undoDepth } from "prosemirror-history";
import { InputRule, inputRules, textblockTypeInputRule, wrappingInputRule } from "prosemirror-inputrules";
import { keymap } from "prosemirror-keymap";
import { Fragment, type MarkType, type Node as PMNode, type NodeType } from "prosemirror-model";
import { liftListItem, sinkListItem, splitListItem, wrapInList } from "prosemirror-schema-list";
import { EditorState, NodeSelection, TextSelection, type Command, type Transaction } from "prosemirror-state";
import {
  addColumnAfter,
  addColumnBefore,
  addRowAfter,
  addRowBefore,
  columnResizing,
  deleteColumn,
  deleteRow,
  deleteTable,
  goToNextCell,
  isInTable,
  mergeCells,
  splitCell,
  tableEditing,
  toggleHeaderRow,
} from "prosemirror-tables";
import { EditorView, type NodeView } from "prosemirror-view";
import {
  writerLayout,
  writerPage,
  writerPictureData,
  type WriterLayout,
  type WriterOpened,
  type WriterPicture,
  type WriterSetup,
} from "../api";
import { cleanJson, schema, type Align, type Dir } from "./schema";

/** What the ribbon and status bar show. */
export interface WriterStatus {
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
  pages: number;
  words: number;
  /** Page the cursor is on (from 0). */
  page: number;
  marks: Set<string>;
  /** "paragraph", "h1" to "h3", or "" for a mixed selection. */
  block: string;
  align: Align;
  dir: Dir;
  list: "bullet" | "ordered" | null;
  inTable: boolean;
  picture: { width: number; align: Align; caption: string } | null;
  font: string;
  size: number | null;
  color: string | null;
  /** The last layout's time, and its error if it failed. */
  layoutMs: number;
  error: string;
}

const MM = 72 / 25.4; // points a millimetre
const CSS_PX = 96 / 72; // CSS pixels a point

/** Default first block, so a new document has a place for the cursor. */
const EMPTY = { type: "doc", content: [{ type: "paragraph" }] };

/** Shows a picture from the document's own store, by key. */
class PictureView implements NodeView {
  dom: HTMLElement;
  private img: HTMLImageElement;
  private cap: HTMLElement;

  constructor(
    private node: PMNode,
    private pictures: Map<string, WriterPicture>,
  ) {
    this.dom = document.createElement("figure");
    this.dom.className = "wpicture";
    this.img = document.createElement("img");
    this.img.draggable = false;
    this.cap = document.createElement("figcaption");
    this.dom.append(this.img, this.cap);
    this.render();
  }

  private render() {
    const a = this.node.attrs;
    const p = this.pictures.get(a.src);
    this.img.src = p?.url ?? "";
    this.img.alt = p?.name ?? "";
    this.img.style.width = `${a.width}%`;
    this.dom.dataset.align = a.align;
    this.cap.textContent = a.caption;
    this.cap.hidden = !a.caption;
    this.cap.dir = "auto";
  }

  update(node: PMNode) {
    if (node.type !== this.node.type) return false;
    this.node = node;
    this.render();
    return true;
  }

  stopEvent() {
    return false;
  }

  ignoreMutation() {
    return true;
  }
}

/** A page break shown as a dashed line across the editor. */
class BreakView implements NodeView {
  dom: HTMLElement;
  constructor(label: string) {
    this.dom = document.createElement("div");
    this.dom.className = "wbreak";
    this.dom.contentEditable = "false";
    const s = document.createElement("span");
    s.textContent = label;
    this.dom.append(s);
  }
  ignoreMutation() {
    return true;
  }
}

interface PageSlot {
  box: HTMLDivElement;
  canvas: HTMLCanvasElement;
  w: number;
  h: number;
  hash: string;
  /** What is drawn on the canvas now. */
  drawnHash: string;
  drawnScale: number;
  visible: boolean;
}

export class Writer {
  readonly id: number;
  setup: WriterSetup;
  onStatus: (s: WriterStatus) => void = () => {};
  /** Asked for a picture file to add; resolves to null when the reader cancels. */
  pickPicture: () => Promise<WriterPicture | null> = async () => null;
  onError: (e: string) => void = () => {};

  readonly root: HTMLDivElement;
  private editPane: HTMLDivElement;
  private paper: HTMLDivElement;
  private previewPane: HTMLDivElement;
  private pagesEl: HTMLDivElement;
  private cursorMark: HTMLDivElement;
  readonly view: EditorView;
  private pictures = new Map<string, WriterPicture>();

  private layout: WriterLayout | null = null;
  private slots: PageSlot[] = [];
  private pumping = false;
  private layoutWanted = true;
  private destroyed = false;
  private observer: IntersectionObserver;
  private resizeObs: ResizeObserver;
  private previewScale = 1;
  /** Zoom of the preview: 0 fits the page to the pane's width. */
  previewZoom = 0;

  private savedDoc: PMNode;
  private savedSetup: string;
  private layoutMs = 0;
  private layoutError = "";
  private cursorPage = 0;
  /** The words, counted only when the text changes. */
  private words = 0;

  constructor(
    host: HTMLElement,
    opened: WriterOpened,
    private labels: { pageBreak: string; preview: string; page: (n: number) => string },
  ) {
    this.id = opened.id;
    this.setup = opened.setup;
    for (const p of opened.pictures) this.pictures.set(p.key, p);

    this.root = document.createElement("div");
    this.root.className = "writer";
    this.editPane = document.createElement("div");
    this.editPane.className = "wedit";
    this.paper = document.createElement("div");
    this.paper.className = "wpaper";
    this.editPane.append(this.paper);
    this.previewPane = document.createElement("div");
    this.previewPane.className = "wpreview";
    this.previewPane.setAttribute("aria-label", labels.preview);
    this.pagesEl = document.createElement("div");
    this.pagesEl.className = "wpages";
    this.cursorMark = document.createElement("div");
    this.cursorMark.className = "wcursor";
    this.previewPane.append(this.pagesEl);
    this.root.append(this.editPane, this.previewPane);
    host.append(this.root);

    let doc: PMNode;
    try {
      doc = schema.nodeFromJSON(cleanJson(opened.content ?? EMPTY));
      doc.check();
    } catch {
      doc = schema.nodeFromJSON(EMPTY);
    }
    if (doc.childCount === 0) doc = schema.nodeFromJSON(EMPTY);
    this.savedDoc = doc;
    this.savedSetup = JSON.stringify(this.setup);
    this.words = countWords(doc);

    this.view = new EditorView(this.paper, {
      state: EditorState.create({ doc, plugins: this.plugins() }),
      nodeViews: {
        image: (node) => new PictureView(node, this.pictures),
        page_break: () => new BreakView(labels.pageBreak),
      },
      dispatchTransaction: (tr) => this.apply(tr),
      handlePaste: (_v, e) => this.pasteFiles(e.clipboardData?.files),
      handleDrop: (_v, e) => this.pasteFiles((e as DragEvent).dataTransfer?.files, e as DragEvent),
      attributes: { spellcheck: "true", class: "wdoc" },
    });

    this.observer = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          const s = this.slots.find((x) => x.box === e.target);
          if (s) s.visible = e.isIntersecting;
        }
        this.schedule();
      },
      { root: this.previewPane, rootMargin: "50% 0px" },
    );
    let resizeTimer = 0;
    this.resizeObs = new ResizeObserver(() => {
      clearTimeout(resizeTimer);
      resizeTimer = window.setTimeout(() => this.placePages(), 80);
    });
    this.resizeObs.observe(this.previewPane);
    this.previewPane.addEventListener("click", (e) => this.previewClick(e));

    this.styleEditor();
    this.schedule();
    this.report();
  }

  // ------------------------------------------------------------ editing

  private plugins() {
    const s = schema;
    const mod: Record<string, Command> = {
      "Mod-z": undo,
      "Mod-y": redo,
      "Mod-Shift-z": redo,
      "Mod-b": toggleMark(s.marks.strong),
      "Mod-i": toggleMark(s.marks.em),
      "Mod-u": toggleMark(s.marks.underline),
      "Mod-=": toggleMark(s.marks.sub),
      "Mod-Shift-=": toggleMark(s.marks.sup),
      "Mod-Enter": insertBreak,
      "Shift-Enter": insertHardBreak,
      "Mod-Alt-1": setBlockType(s.nodes.heading, { level: 1 }),
      "Mod-Alt-2": setBlockType(s.nodes.heading, { level: 2 }),
      "Mod-Alt-3": setBlockType(s.nodes.heading, { level: 3 }),
      "Mod-Alt-0": setBlockType(s.nodes.paragraph),
      "Mod-l": setAlign("left"),
      "Mod-e": setAlign("center"),
      "Mod-r": setAlign("right"),
      "Mod-j": setAlign("justify"),
      Enter: splitListItem(s.nodes.list_item),
      Tab: chainCommands(goToNextCell(1), sinkListItem(s.nodes.list_item)),
      "Shift-Tab": chainCommands(goToNextCell(-1), liftListItem(s.nodes.list_item)),
    };
    const rules = inputRules({
      rules: [
        wrappingInputRule(/^\s*([-+*•])\s$/, s.nodes.bullet_list),
        wrappingInputRule(
          /^(\d+)[.)]\s$/,
          s.nodes.ordered_list,
          (m) => ({ order: +m[1] }),
          (m, n) => n.childCount + n.attrs.order === +m[1],
        ),
        textblockTypeInputRule(/^(#{1,3})\s$/, s.nodes.heading, (m) => ({ level: m[1].length })),
        new InputRule(/--$/, "–"),
      ],
    });
    return [
      rules,
      keymap(mod),
      keymap(baseKeymap),
      history(),
      dropCursor({ color: "var(--accent)" }),
      gapCursor(),
      columnResizing({ cellMinWidth: 40 }),
      tableEditing(),
    ];
  }

  private apply(tr: Transaction) {
    if (this.destroyed) return;
    const state = this.view.state.apply(tr);
    this.view.updateState(state);
    if (tr.docChanged) {
      this.words = countWords(state.doc);
      this.layoutWanted = true;
      this.schedule();
    }
    if (tr.docChanged || tr.selectionSet) this.followCursor();
    this.report();
  }

  /** Runs an editor command; the ribbon's buttons call this. */
  run(cmd: Command): boolean {
    const ok = cmd(this.view.state, this.view.dispatch, this.view);
    this.view.focus();
    return ok;
  }

  toggle(mark: "strong" | "em" | "underline" | "strike" | "sup" | "sub") {
    this.run(toggleMark(schema.marks[mark]));
  }

  /** Sets a mark with attributes on the selection, or removes it with null. */
  setMark(mark: "font" | "size" | "color", value: string | number | null) {
    const type = schema.marks[mark];
    this.run((state, dispatch) => {
      const { from, to, empty } = state.selection;
      const attrs =
        mark === "font" ? { family: value } : mark === "size" ? { size: value } : { color: value };
      const markOf = value === null || value === "" ? null : type.create(attrs);
      if (dispatch) {
        if (empty) {
          const stored = (state.storedMarks ?? state.selection.$from.marks()).filter((m) => m.type !== type);
          dispatch(state.tr.setStoredMarks(markOf ? [...stored, markOf] : stored));
        } else {
          const tr = state.tr.removeMark(from, to, type);
          if (markOf) tr.addMark(from, to, markOf);
          dispatch(tr.scrollIntoView());
        }
      }
      return true;
    });
  }

  /** "paragraph" or "h1" to "h3". */
  setBlock(kind: string) {
    const s = schema.nodes;
    this.run(
      kind === "paragraph" ? setBlockType(s.paragraph) : setBlockType(s.heading, { level: +kind.slice(1) }),
    );
  }

  setAlign(align: Align) {
    this.run(setAlign(align));
  }

  setDir(dir: Dir) {
    this.run(setTextblockAttr("dir", dir));
  }

  toggleList(kind: "bullet" | "ordered") {
    const s = schema.nodes;
    const type = kind === "bullet" ? s.bullet_list : s.ordered_list;
    const cur = this.listOf(this.view.state);
    if (cur === kind) this.run(liftListItem(s.list_item));
    else if (cur) this.run(changeListType(type));
    else this.run(wrapInList(type));
  }

  indent(more: boolean) {
    const li = schema.nodes.list_item;
    this.run(more ? sinkListItem(li) : chainCommands(liftListItem(li), lift));
  }

  insertTable(rows: number, cols: number) {
    const s = schema.nodes;
    const cell = (header: boolean) => (header ? s.table_header : s.table_cell).createAndFill()!;
    const rowsN = Math.max(1, Math.min(rows, 100));
    const colsN = Math.max(1, Math.min(cols, 20));
    const list: PMNode[] = [];
    for (let r = 0; r < rowsN; r++) {
      const cells: PMNode[] = [];
      for (let c = 0; c < colsN; c++) cells.push(cell(r === 0));
      list.push(s.table_row.create(null, cells));
    }
    const table = s.table.create(null, list);
    this.run((state, dispatch) => {
      if (dispatch) {
        const tr = state.tr.replaceSelectionWith(table);
        // Into the first cell.
        const at = tr.mapping.map(state.selection.from, -1);
        const $p = tr.doc.resolve(Math.min(at + 3, tr.doc.content.size));
        tr.setSelection(TextSelection.near($p));
        dispatch(tr.scrollIntoView());
      }
      return true;
    });
  }

  table(
    op:
      | "rowBefore"
      | "rowAfter"
      | "colBefore"
      | "colAfter"
      | "delRow"
      | "delCol"
      | "delTable"
      | "header"
      | "merge"
      | "split",
  ) {
    const cmds: Record<string, Command> = {
      rowBefore: addRowBefore,
      rowAfter: addRowAfter,
      colBefore: addColumnBefore,
      colAfter: addColumnAfter,
      delRow: deleteRow,
      delCol: deleteColumn,
      delTable: deleteTable,
      header: toggleHeaderRow,
      merge: mergeCells,
      split: splitCell,
    };
    this.run(cmds[op]);
  }

  /** Asks for a picture file and puts it after the cursor's block. */
  async addPicture() {
    try {
      const p = await this.pickPicture();
      if (p) this.insertPicture(p);
    } catch (e) {
      this.onError(String(e));
    }
  }

  insertPicture(p: WriterPicture) {
    this.pictures.set(p.key, p);
    // Pictures start at their size at 150 dpi, at most the text's width.
    const textW = this.setup.page[0] - this.setup.margins[1] - this.setup.margins[3];
    const width = Math.round(Math.min(100, Math.max(10, ((p.w / 150) * 25.4 * 100) / textW)));
    const node = schema.nodes.image.create({ src: p.key, width });
    this.run((state, dispatch) => {
      if (!dispatch) return true;
      const tr = state.tr.replaceSelectionWith(node);
      // Chosen, so its width, alignment and caption are at hand.
      const $p = tr.doc.resolve(tr.selection.from);
      for (const $at of [$p, $p.depth > 0 ? tr.doc.resolve($p.before()) : $p]) {
        const before = $at.nodeBefore;
        if (before?.type === schema.nodes.image) {
          tr.setSelection(NodeSelection.create(tr.doc, $at.pos - before.nodeSize));
          break;
        }
      }
      dispatch(tr.scrollIntoView());
      return true;
    });
  }

  /** Changes the chosen picture. */
  setPicture(attrs: Partial<{ width: number; align: Align; caption: string }>) {
    this.run((state, dispatch) => {
      const sel = state.selection;
      if (!(sel instanceof NodeSelection) || sel.node.type !== schema.nodes.image) return false;
      if (dispatch) dispatch(state.tr.setNodeMarkup(sel.from, null, { ...sel.node.attrs, ...attrs }));
      return true;
    });
  }

  insertPageBreak() {
    this.run(insertBreak);
  }

  undo() {
    this.run(undo);
  }

  redo() {
    this.run(redo);
  }

  /** Changes the page setup; it is laid out again at once. */
  setSetup(patch: Partial<WriterSetup>) {
    this.setup = { ...this.setup, ...patch };
    this.styleEditor();
    this.layoutWanted = true;
    this.schedule();
    this.report();
  }

  /** The document as the file and export take it. */
  content(): unknown {
    return this.view.state.doc.toJSON();
  }

  /**
   * Replaces the whole document with `json` (ProseMirror JSON), one undo
   * step. Throws when it does not fit the schema.
   */
  setContent(json: unknown) {
    const node = schema.nodeFromJSON(json);
    node.check();
    if (node.type !== schema.topNodeType)
      throw new Error(`the top node must be "doc", not "${node.type.name}"`);
    const st = this.view.state;
    this.view.dispatch(st.tr.replaceWith(0, st.doc.content.size, node.content));
  }

  /** Records the current state as saved. */
  markSaved() {
    this.savedDoc = this.view.state.doc;
    this.savedSetup = JSON.stringify(this.setup);
    this.report();
  }

  get dirty(): boolean {
    return !this.view.state.doc.eq(this.savedDoc) || JSON.stringify(this.setup) !== this.savedSetup;
  }

  focus() {
    this.view.focus();
  }

  setActive(on: boolean) {
    if (on) {
      this.schedule();
      this.view.focus();
    }
  }

  destroy() {
    this.destroyed = true;
    this.observer.disconnect();
    this.resizeObs.disconnect();
    this.view.destroy();
    this.root.remove();
  }

  /** Pictures pasted or dropped as files go into the document's store. */
  private pasteFiles(files: FileList | undefined | null, drop?: DragEvent): boolean {
    const pics = [...(files ?? [])].filter((f) => /^image\/(png|jpeg|gif|webp)$/.test(f.type));
    if (!pics.length) return false;
    if (drop) {
      const at = this.view.posAtCoords({ left: drop.clientX, top: drop.clientY });
      if (at)
        this.view.dispatch(
          this.view.state.tr.setSelection(TextSelection.near(this.view.state.doc.resolve(at.pos))),
        );
    }
    void (async () => {
      for (const f of pics) {
        try {
          const url = await new Promise<string>((resolve, reject) => {
            const r = new FileReader();
            r.onload = () => resolve(String(r.result));
            r.onerror = () => reject(r.error);
            r.readAsDataURL(f);
          });
          this.insertPicture(await writerPictureData(this.id, url));
        } catch (e) {
          this.onError(String(e));
        }
      }
    })();
    return true;
  }

  /** The editor shows the page's text width, fonts and spacing. */
  private styleEditor() {
    const s = this.setup;
    const st = this.paper.style;
    st.setProperty("--w-text", `${(s.page[0] - s.margins[1] - s.margins[3]) * MM * CSS_PX}px`);
    st.setProperty("--w-pad", `${Math.min(s.margins[3], 20) * MM * CSS_PX}px`);
    st.fontFamily = `"${s.font}", "${s.arabic_font}", "IBM Plex Sans Arabic", sans-serif`;
    st.fontSize = `${s.size}pt`;
    st.lineHeight = String(Math.max(1, s.line_spacing * 1.2));
    this.paper.classList.toggle("numbered", s.number_headings);
  }

  // ------------------------------------------------------------ status

  private listOf(state: EditorState): "bullet" | "ordered" | null {
    const $f = state.selection.$from;
    for (let d = $f.depth; d > 0; d--) {
      const n = $f.node(d).type;
      if (n === schema.nodes.bullet_list) return "bullet";
      if (n === schema.nodes.ordered_list) return "ordered";
    }
    return null;
  }

  /** Nothing left to lay out or draw (tests time edits with this). */
  get idle(): boolean {
    return !this.pumping && !this.layoutWanted;
  }

  /** Sends the status again (when the tab is shown). */
  refreshStatus() {
    this.report();
  }

  private report() {
    const state = this.view.state;
    const sel = state.selection;
    const marks = new Set<string>();
    const active = (t: MarkType) =>
      sel.empty
        ? !!t.isInSet(state.storedMarks ?? sel.$from.marks())
        : state.doc.rangeHasMark(sel.from, sel.to, t);
    for (const m of ["strong", "em", "underline", "strike", "sup", "sub"])
      if (active(schema.marks[m])) marks.add(m);
    const here = state.storedMarks ?? sel.$from.marks();
    const attr = (name: string, key: string) => here.find((m) => m.type.name === name)?.attrs[key] ?? null;

    let block = "";
    let align: Align = "start";
    let dir: Dir = null;
    const blocks: PMNode[] = [];
    state.doc.nodesBetween(sel.from, sel.to, (n) => {
      if (n.isTextblock) blocks.push(n);
      return !n.isTextblock;
    });
    if (blocks.length) {
      const kind = (n: PMNode) => (n.type === schema.nodes.heading ? `h${n.attrs.level}` : "paragraph");
      block = blocks.every((b) => kind(b) === kind(blocks[0])) ? kind(blocks[0]) : "";
      align = blocks[0].attrs.align;
      dir = blocks[0].attrs.dir;
    }
    const picture =
      sel instanceof NodeSelection && sel.node.type === schema.nodes.image
        ? { width: sel.node.attrs.width, align: sel.node.attrs.align, caption: sel.node.attrs.caption }
        : null;
    this.onStatus({
      dirty: this.dirty,
      canUndo: undoDepth(state) > 0,
      canRedo: redoDepth(state) > 0,
      pages: this.layout?.pages.length ?? 0,
      words: this.words,
      page: this.cursorPage,
      marks,
      block,
      align,
      dir,
      list: this.listOf(state),
      inTable: isInTable(state),
      picture,
      font: attr("font", "family") ?? "",
      size: attr("size", "size"),
      color: attr("color", "color"),
      layoutMs: this.layoutMs,
      error: this.layoutError,
    });
  }

  // ------------------------------------------------------------ preview

  /** Lays out and draws whatever is out of date, one request at a time. */
  private schedule() {
    if (this.pumping || this.destroyed) return;
    this.pumping = true;
    void this.pump().finally(() => (this.pumping = false));
  }

  private async pump() {
    while (!this.destroyed) {
      if (this.layoutWanted) {
        this.layoutWanted = false;
        await this.runLayout();
        continue;
      }
      if (!this.root.isConnected || this.root.offsetParent === null) return;
      const s = this.nextToDraw();
      if (!s) return;
      await this.draw(s);
    }
  }

  private async runLayout() {
    try {
      const l = await writerLayout(this.id, this.setup, this.view.state.doc.toJSON());
      if (this.destroyed) return;
      this.layout = l;
      this.layoutMs = l.ms;
      this.layoutError = "";
      this.syncPages();
      this.followCursor();
    } catch (e) {
      // The last good pages stay; the reader sees why.
      this.layoutError = String(e);
    }
    this.report();
  }

  /** Makes one slot per page and sizes them. */
  private syncPages() {
    const pages = this.layout?.pages ?? [];
    while (this.slots.length > pages.length) {
      const s = this.slots.pop()!;
      this.observer.unobserve(s.box);
      s.box.remove();
    }
    for (let i = 0; i < pages.length; i++) {
      let s = this.slots[i];
      if (!s) {
        const box = document.createElement("div");
        box.className = "wpage";
        box.dataset.page = String(i);
        box.setAttribute("aria-label", this.labels.page(i + 1));
        const canvas = document.createElement("canvas");
        box.append(canvas);
        this.pagesEl.append(box);
        s = { box, canvas, w: 0, h: 0, hash: "", drawnHash: "", drawnScale: 0, visible: false };
        this.slots.push(s);
        this.observer.observe(box);
      }
      const p = pages[i];
      const resized = s.w !== p.w || s.h !== p.h;
      s.w = p.w;
      s.h = p.h;
      s.hash = p.hash;
      if (resized) this.sizeSlot(s);
    }
  }

  /** Sets the preview's scale from the pane's width and sizes every page. */
  private placePages() {
    for (const s of this.slots) this.sizeSlot(s);
    this.schedule();
  }

  private cssScale(): number {
    const widest = Math.max(1, ...this.slots.map((s) => s.w));
    const room = Math.max(120, this.previewPane.clientWidth - 32);
    return this.previewZoom > 0 ? this.previewZoom * CSS_PX : room / widest;
  }

  private sizeSlot(s: PageSlot) {
    const k = this.cssScale();
    this.previewScale = k;
    s.box.style.width = `${Math.round(s.w * k)}px`;
    s.box.style.height = `${Math.round(s.h * k)}px`;
  }

  private nextToDraw(): PageSlot | null {
    const scale = this.drawScale();
    const stale = (s: PageSlot) => s.drawnHash !== s.hash || Math.abs(s.drawnScale - scale) > 1e-3;
    const near = this.slots[this.cursorPage];
    if (near && near.visible && stale(near)) return near;
    return this.slots.find((s) => s.visible && stale(s)) ?? null;
  }

  private drawScale(): number {
    return Math.min(4, this.previewScale * (window.devicePixelRatio || 1));
  }

  private async draw(s: PageSlot) {
    const i = this.slots.indexOf(s);
    const hash = s.hash;
    const scale = this.drawScale();
    try {
      const tile = await writerPage(this.id, i, scale);
      if (this.destroyed) return tile.release?.();
      const c = s.canvas;
      if (c.width !== tile.w || c.height !== tile.h) {
        c.width = tile.w;
        c.height = tile.h;
      }
      c.getContext("2d")!.putImageData(new ImageData(tile.rgba, tile.w, tile.h), 0, 0);
      tile.release?.();
      s.drawnHash = hash;
      s.drawnScale = scale;
    } catch (e) {
      // Drawn again with the next layout.
      s.drawnHash = hash;
      s.drawnScale = scale;
      this.layoutError = String(e);
    }
  }

  /** Top-level block index of the cursor. */
  private cursorBlock(): number {
    return this.view.state.selection.$from.index(0);
  }

  /** Keeps the preview on the page the cursor is on, and marks its place. */
  private followCursor() {
    const blocks = this.layout?.blocks;
    if (!blocks?.length) return;
    let b = Math.min(this.cursorBlock(), blocks.length - 1);
    while (b > 0 && !blocks[b]) b--;
    const at = blocks[b];
    if (!at) return;
    const [page, y] = at;
    this.cursorPage = page;
    const s = this.slots[page];
    if (!s) return;
    const k = this.previewScale;
    s.box.append(this.cursorMark);
    this.cursorMark.style.top = `${Math.round(y * k)}px`;
    const pane = this.previewPane;
    const top = s.box.offsetTop + y * k;
    if (top < pane.scrollTop + 24 || top > pane.scrollTop + pane.clientHeight - 48)
      pane.scrollTop = Math.max(0, top - pane.clientHeight / 3);
  }

  /** A click on a preview page puts the cursor in the block printed there. */
  private previewClick(e: MouseEvent) {
    const box = (e.target as HTMLElement).closest(".wpage") as HTMLElement | null;
    const blocks = this.layout?.blocks;
    if (!box || !blocks) return;
    const page = +(box.dataset.page ?? 0);
    const y = (e.clientY - box.getBoundingClientRect().top) / this.previewScale;
    let best = -1;
    for (let i = 0; i < blocks.length; i++) {
      const b = blocks[i];
      if (!b) continue;
      if (b[0] < page || (b[0] === page && b[1] <= y + 2)) best = i;
      else break;
    }
    if (best < 0) best = 0;
    const doc = this.view.state.doc;
    let pos = 0;
    for (let i = 0; i < best && i < doc.childCount; i++) pos += doc.child(i).nodeSize;
    const sel = TextSelection.near(doc.resolve(Math.min(pos + 1, doc.content.size)));
    this.view.dispatch(this.view.state.tr.setSelection(sel).scrollIntoView());
    this.view.focus();
  }

  /** The preview's zoom as shown, in percent of actual size (fitted or not). */
  zoomPercent(): number {
    return Math.round((this.cssScale() / CSS_PX) * 100);
  }

  /** Sets the preview's zoom (1 is actual size); 0 fits the pane's width. */
  setPreviewZoom(z: number) {
    this.previewZoom = z > 0 ? Math.min(4, Math.max(0.25, z)) : 0;
    this.placePages();
    this.followCursor();
  }
}

// ------------------------------------------------------------ commands

function setAlign(align: Align): Command {
  return setTextblockAttr("align", align);
}

/** Sets an attribute on every paragraph and heading in the selection. */
function setTextblockAttr(key: "align" | "dir", value: unknown): Command {
  return (state, dispatch) => {
    const { from, to } = state.selection;
    const tr = state.tr;
    let any = false;
    state.doc.nodesBetween(from, to, (n, pos) => {
      if (n.isTextblock && key in n.attrs) {
        tr.setNodeMarkup(pos, null, { ...n.attrs, [key]: value });
        any = true;
        return false;
      }
      return true;
    });
    if (any && dispatch) dispatch(tr);
    return any;
  };
}

/** Changes the list around the cursor to another kind. */
function changeListType(type: NodeType): Command {
  return (state, dispatch) => {
    const $f = state.selection.$from;
    for (let d = $f.depth; d > 0; d--) {
      const n = $f.node(d);
      if (n.type === schema.nodes.bullet_list || n.type === schema.nodes.ordered_list) {
        if (dispatch)
          dispatch(
            state.tr.setNodeMarkup(
              $f.before(d),
              type,
              type === schema.nodes.ordered_list ? { order: 1 } : null,
            ),
          );
        return true;
      }
    }
    return false;
  };
}

const insertBreak: Command = (state, dispatch) => {
  if (dispatch) {
    const br = schema.nodes.page_break.create();
    const p = schema.nodes.paragraph.create();
    const $to = state.selection.$to;
    // After the top-level block the cursor is in.
    const after = $to.depth > 0 ? $to.after(1) : $to.pos;
    const tr = state.tr.insert(after, Fragment.from([br, p]));
    tr.setSelection(TextSelection.near(tr.doc.resolve(after + br.nodeSize + 1)));
    dispatch(tr.scrollIntoView());
  }
  return true;
};

const insertHardBreak: Command = (state, dispatch) => {
  if (dispatch) dispatch(state.tr.replaceSelectionWith(schema.nodes.hard_break.create()).scrollIntoView());
  return true;
};

function countWords(doc: PMNode): number {
  return (doc.textBetween(0, doc.content.size, " ", " ").match(/\S+/g) ?? []).length;
}
