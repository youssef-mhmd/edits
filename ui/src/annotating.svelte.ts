import { open as pickFile } from "@tauri-apps/plugin-dialog";
import {
  annotAdd,
  annotRemove,
  annotStyle,
  saveSignatures,
  type AnnotStyle,
  type AnnotView,
  type MarkupKind,
} from "./api";
import type { DocOps } from "./docops.svelte";
import { fromChanged } from "./editqueue";
import { t } from "./i18n.svelte";
import { toasts } from "./notices.svelte";
import type { NoteEdit } from "./Prompts.svelte";
import { updateSettings } from "./recent";
import { MARKUP_COLORS, STAMP_WORDS } from "./ribbontools";
import type { Tab } from "./tabs";
import { isMarkTool, type Tool, type Viewer } from "./viewer";

/** What annotating needs from the shell. */
export interface AnnotatingShell {
  selAnnot(): AnnotView | null;
  tool(): Tool;
  setTool(t: Tool): void;
  /** Edits the active tab, after the edits already asked for. */
  edit(fn: (tab: Tab, v: Viewer) => Promise<void>): void;
}

/** Comments and drawings: the colours, widths and words they are made with, signatures, and placing them. */
export class Annotating {
  constructor(
    private ops: DocOps,
    private shell: AnnotatingShell,
  ) {}

  markupColor: number[] = $state(MARKUP_COLORS[0].rgb);
  author = $state("");
  defaultAuthor = $state("");
  drawColor: number[] = $state([0.9, 0.12, 0.1]);
  drawWidth = $state(2);
  drawFill = $state(false);
  /** The text dialog (`Prompts.svelte`): a note or text box being written. */
  noteEdit: NoteEdit | null = $state(null);
  textSize = $state(12);
  stampWord = $state(STAMP_WORDS[0]);
  // Signatures kept on this computer (PNG data URLs) and the one being placed.
  signatures: string[] = $state.raw([]);
  signature: string | null = $state(null);
  signDialog = $state(false);

  markup = (kind: MarkupKind) => {
    this.shell.edit(async (tab, v) => {
      const parts = await v.selectionRects();
      for (const { page, rects } of parts) {
        this.ops.queue.apply(
          tab.id,
          fromChanged(
            await annotAdd(v.info.doc, {
              page,
              kind,
              rects,
              color: this.markupColor,
              opacity: 1,
              author: this.author || this.defaultAuthor,
            }),
          ),
        );
      }
      v.clearSelection();
    });
  };

  syncDrawStyle = () => {
    if (this.ops.viewer)
      this.ops.viewer.drawStyle = {
        width: this.drawWidth,
        fill: this.drawFill ? this.drawColor : null,
        color: this.drawColor,
      };
  };

  /** Restyles the selected annotation, or sets the style for drawing. */
  restyle = (style: AnnotStyle) => {
    const a = this.shell.selAnnot();
    if (a && this.ops.viewer) {
      const id = this.ops.active!.id;
      void this.ops.runEdit(id, (doc) => annotStyle(doc, a.id, style));
    }
  };

  /** True when a drawing or placing tool is on (not selecting or marking up text). */
  private drawing = () => {
    const tl = this.shell.tool();
    return tl !== "select" && !isMarkTool(tl);
  };

  /** The colour the swatches show: the selected annotation's, the drawing tool's, or text markup's. */
  currentColor = $derived.by(() => {
    const a = this.shell.selAnnot();
    return a ? a.color : this.drawing() ? this.drawColor : this.markupColor;
  });

  /** The mark-up colour button: a chosen highlight takes it, else the next mark-up does. */
  pickMarkupColor = (c: number[]) => {
    const a = this.shell.selAnnot();
    if (a && ["highlight", "underline", "strikeout", "squiggly"].includes(a.kind)) this.restyle({ color: c });
    this.markupColor = c;
    updateSettings({ markupColor: c });
  };

  pickColor = (c: number[]) => {
    const a = this.shell.selAnnot();
    if (a) {
      this.restyle({ color: c, ...(a.fill ? { fill: c } : {}) });
      if (a.kind === "highlight" || a.kind === "underline" || a.kind === "strikeout" || a.kind === "squiggly")
        this.markupColor = c;
      else this.drawColor = c;
    } else if (this.drawing()) {
      this.drawColor = c;
    } else {
      this.markupColor = c;
      updateSettings({ markupColor: c });
    }
    this.syncDrawStyle();
  };

  pickWidth = (w: number) => {
    this.drawWidth = w;
    this.syncDrawStyle();
    const a = this.shell.selAnnot();
    if (a && a.kind !== "other") this.restyle({ width: w });
  };

  toggleFill = () => {
    this.drawFill = !this.drawFill;
    this.syncDrawStyle();
    const a = this.shell.selAnnot();
    if (a && (a.kind === "square" || a.kind === "circle")) this.restyle({ fill: a.fill ? null : a.color });
  };

  deleteSelected = () => {
    const a = this.shell.selAnnot();
    if (!a || !this.ops.active) return;
    this.ops.viewer?.selectAnnot(null);
    void this.ops.runEdit(this.ops.active.id, (doc) => annotRemove(doc, a.id));
  };

  /** A placing tool was used on tab `tabId`'s page `page`. */
  place = async (tabId: number, tl: Tool, page: number, rect: number[]) => {
    const author_ = this.author || this.defaultAuthor;
    if (tl === "note") this.noteEdit = { create: { kind: "note", page, rect }, text: "" };
    else if (tl === "text") this.noteEdit = { create: { kind: "freetext", page, rect }, text: "" };
    else if (tl === "stamp")
      await this.ops.runEdit(tabId, (doc) =>
        annotAdd(doc, {
          page,
          kind: "stamp",
          rect,
          label: this.stampWord,
          font_size: 20,
          color: this.drawColor,
          author: author_,
        }),
      );
    else if (tl === "tick" || tl === "cross") {
      // A mark 12 points across (or the box dragged), drawn as ink.
      const v = this.ops.tabs.find((t) => t.id === tabId)?.viewer;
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
      await this.ops.runEdit(tabId, (doc) =>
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
      const png = this.signature;
      if (!png) {
        this.signDialog = true;
        return;
      }
      await this.ops.runEdit(tabId, (doc) =>
        annotAdd(doc, { page, kind: "stamp", rect, image_data: png, color: [0, 0, 0], author: author_ }),
      );
    } else if (tl === "image") {
      const path = await pickFile({
        filters: [{ name: t("tool.image"), extensions: ["png", "jpg", "jpeg"] }],
      });
      if (typeof path !== "string") return;
      await this.ops.runEdit(tabId, (doc) =>
        annotAdd(doc, {
          page,
          kind: "stamp",
          rect,
          image_path: path,
          color: this.drawColor,
          author: author_,
        }),
      );
    }
  };

  pickTextSize = (size: number) => {
    this.textSize = size;
    const a = this.shell.selAnnot();
    if (a && (a.kind === "freetext" || (a.kind === "stamp" && a.label))) this.restyle({ font_size: size });
  };

  chooseSignature = (png: string) => {
    this.signature = png;
    this.shell.setTool("sign");
  };

  addSignature = (png: string, keep: boolean) => {
    if (keep) {
      this.signatures = [png, ...this.signatures.filter((s) => s !== png)].slice(0, 12);
      void saveSignatures(this.signatures).catch((e) => (toasts.error = String(e)));
    }
    this.chooseSignature(png);
  };

  forgetSignature = (png: string) => {
    this.signatures = this.signatures.filter((s) => s !== png);
    if (this.signature === png) this.signature = null;
    void saveSignatures(this.signatures).catch((e) => (toasts.error = String(e)));
  };

  saveNote = () => {
    const n = this.noteEdit;
    this.noteEdit = null;
    if (n?.marks && this.ops.active && n.text.trim()) {
      const tabId = this.ops.active.id;
      for (const { page, rects } of n.marks)
        void this.ops.runEdit(tabId, (doc) =>
          annotAdd(doc, {
            page,
            kind: "highlight",
            rects,
            color: this.markupColor,
            opacity: 1,
            contents: n.text,
            author: this.author || this.defaultAuthor,
          }),
        );
      this.ops.viewer?.clearSelection();
      this.ops.viewer?.scroller.focus();
      return;
    }
    const c = n?.create;
    if (n && c && this.ops.active && n.text.trim()) {
      const tabId = this.ops.active.id;
      void this.ops.runEdit(tabId, (doc) =>
        annotAdd(doc, {
          page: c.page,
          kind: c.kind,
          rect: c.rect,
          contents: n.text,
          font_size: this.textSize,
          color: c.kind === "note" ? [1, 0.85, 0.2] : this.drawColor,
          author: this.author || this.defaultAuthor,
        }),
      );
      this.ops.viewer?.scroller.focus();
      return;
    }
    if (!n?.a) return;
    const a = n.a;
    if (this.ops.active)
      void this.ops.runEdit(this.ops.active.id, (doc) => annotStyle(doc, a.id, { contents: n.text }));
    this.ops.viewer?.scroller.focus();
  };

  /** The selection toolbar's Comment: asks for the words, then highlights. */
  commentSelection = async (v: Viewer) => {
    const marks = await v.selectionRects();
    if (marks.length) this.noteEdit = { marks, text: "" };
  };

  /** Who comments are by: the name in Settings, else the user's. */
  by() {
    return this.author || this.defaultAuthor;
  }
}
