// The window's keys: which command a key press runs. Dialogs, prompts and
// the command palette handle their own keys (`modals.ts`).
import { anyOpen } from "./modals";
import type { Tool, Viewer } from "./viewer";
import type { Writer } from "./writer/writer";

/** What the keys act on: the shell's state and commands. */
export interface KeyHost {
  viewer: Viewer | null;
  writer: Writer | null;
  /** The page grid is shown: it handles its own keys but undo and redo. */
  organizing: boolean;
  tool: Tool;
  /** The scale dialog is waiting for a length to be drawn. */
  scaleDrawing: boolean;
  findOpen: boolean;
  findStep(dir: -1 | 1): void;
  togglePalette(): void;
  toggleRibbon(): void;
  openDialog(): void;
  openNew(): void;
  closeActiveTab(): void;
  cycleTab(dir: -1 | 1): void;
  toggleSidebar(): void;
  openFind(): void;
  openPrint(): void;
  saveActive(as: boolean): void;
  openSettings(): void;
  undo(): void;
  redo(): void;
  copySelection(v: Viewer): void;
  deleteSelected(): void;
  /** Escape while drawing a length for the scale dialog: back to it. */
  cancelScaleDraw(): void;
  /** Escape while drawing a signature box: back to the certificate dialog. */
  cancelCertDraw(): void;
  setTool(t: Tool): void;
  zoomBy(k: number): void;
  /** Ctrl+G: the status bar's page number. */
  focusPageInput(): void;
}

const isUndo = (e: KeyboardEvent) => e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === "z";
const isRedo = (e: KeyboardEvent) =>
  e.ctrlKey && (e.key.toLowerCase() === "y" || (e.shiftKey && e.key.toLowerCase() === "z"));

/** The action for a key press on the page view, or null to let the browser handle it. */
function viewerAction(e: KeyboardEvent, v: Viewer, h: KeyHost): (() => void) | null {
  const pageWise = v.mode !== "continuous";
  const turn = (forward: boolean) => () => (forward ? v.nextPage() : v.prevPage());
  const screen = (dir: number) => () => v.scroller.scrollBy({ top: dir * v.scroller.clientHeight * 0.9 });
  if (!e.altKey && !v.hasSelection && v.items.key(e, v.currentPage())) return () => {};
  if (!e.altKey && !e.ctrlKey && v.boxEdits?.key(e)) return () => {};
  if (!e.altKey && !e.ctrlKey && v.measure.key(e)) return () => {};
  if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === "c" && v.hasSelection)
    return () => h.copySelection(v);
  if (isUndo(e)) return () => h.undo();
  if (isRedo(e)) return () => h.redo();
  if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === "a")
    return () => void v.selectPage(v.currentPage());
  if (e.key === "Escape" && v.hasSelection) return () => v.clearSelection();
  if ((e.key === "Delete" || e.key === "Backspace") && v.selectedAnnot) return () => h.deleteSelected();
  if (e.key === "Escape" && v.selectedAnnot) return () => v.selectAnnot(null);
  if (e.key === "Escape" && h.tool === "mscale" && h.scaleDrawing) return () => h.cancelScaleDraw();
  if (e.key === "Escape" && h.tool === "certsign") return () => h.cancelCertDraw();
  if (e.key === "Escape" && h.tool !== "select") return () => h.setTool("select");
  if (e.altKey && e.key === "ArrowLeft") return () => v.goBack();
  if (e.altKey && e.key === "ArrowRight") return () => v.goForward();
  if (e.ctrlKey && e.shiftKey && e.code === "Equal") return () => v.rotate(1);
  if (e.ctrlKey && e.shiftKey && e.code === "Minus") return () => v.rotate(-1);
  if (e.ctrlKey) {
    switch (e.key.toLowerCase()) {
      case "=":
      case "+":
        return () => h.zoomBy(1.25);
      case "-":
        return () => h.zoomBy(0.8);
      case "0":
        return () => v.fitWidth();
      case "1":
        return () => v.setZoom(96 / 72);
      case "2":
        return () => v.fitPage();
      case "g":
        return () => h.focusPageInput();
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
function appAction(e: KeyboardEvent, h: KeyHost): (() => void) | null {
  const k = e.key.toLowerCase();
  const v = h.viewer;
  if (e.ctrlKey && k === "o") return () => h.openDialog();
  if (e.ctrlKey && k === "n") return () => h.openNew();
  if (e.ctrlKey && k === "w") return () => h.closeActiveTab();
  if (e.ctrlKey && e.key === "Tab") return () => h.cycleTab(e.shiftKey ? -1 : 1);
  if (e.ctrlKey && e.key === "PageDown") return () => h.cycleTab(1);
  if (e.ctrlKey && e.key === "PageUp") return () => h.cycleTab(-1);
  if (e.key === "F4") return () => h.toggleSidebar();
  if (v && e.ctrlKey && k === "f") return () => h.openFind();
  if (v && e.ctrlKey && k === "p") return () => h.openPrint();
  if ((v || h.writer) && e.ctrlKey && k === "s") return () => h.saveActive(e.shiftKey);
  if (e.ctrlKey && e.key === ",") return () => h.openSettings();
  if (v && e.key === "F3") return () => (h.findOpen ? h.findStep(e.shiftKey ? -1 : 1) : h.openFind());
  return null;
}

/** The window's keydown handler. */
export function handleKey(e: KeyboardEvent, h: KeyHost) {
  // The command palette and the ribbon's size work everywhere outside dialogs.
  if (!anyOpen()) {
    if (e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "k") {
      e.preventDefault();
      h.togglePalette();
      return;
    }
    if (e.ctrlKey && e.key === "F1") {
      e.preventDefault();
      h.toggleRibbon();
      return;
    }
  }
  // Dialogs, prompts and the palette handle their own keys.
  if (anyOpen()) return;
  const typing =
    e.target instanceof HTMLInputElement ||
    e.target instanceof HTMLSelectElement ||
    e.target instanceof HTMLTextAreaElement;
  const v = h.viewer;
  // The page grid handles its own keys; only undo and redo pass through.
  const undoRedo = (): (() => void) | null =>
    isUndo(e) ? () => h.undo() : isRedo(e) ? () => h.redo() : null;
  const action =
    appAction(e, h) ?? (v && !typing ? (h.organizing ? undoRedo() : viewerAction(e, v, h)) : null);
  if (action) {
    e.preventDefault();
    action();
  }
}
