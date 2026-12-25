import { measureSetScale, type ScaleSpec } from "./api";
import type { DocOps } from "./docops.svelte";
import { fromChanged } from "./editqueue";
import type { Tool } from "./viewer";

/** The scale dialog (M23): its page, whether the page had none, a length drawn for it, the tool to go back to. */
export interface ScaleAsk {
  page: number;
  missing: boolean;
  drawn: { from: number[]; to: number[] } | null;
  back: Tool;
  hidden: boolean;
}

/** Setting a page's scale for measuring (`ScaleAsk.svelte`). */
export class Scaling {
  ask: ScaleAsk | null = $state(null);

  constructor(
    private ops: DocOps,
    private shell: { tool(): Tool; setTool(t: Tool): void },
  ) {}

  /** Opens the scale dialog for `page`; `missing` when measuring found no scale there. */
  open = (page = this.ops.viewer?.currentPage() ?? 0, missing = false) => {
    if (this.ops.refuse(this.ops.active)) return;
    const tool = this.shell.tool();
    const back: Tool = tool === "mscale" ? "select" : tool;
    this.ask = { page, missing, drawn: null, back, hidden: false };
  };

  /** Sets the scale of `pages` as one undo step; the dialog shows an error. */
  apply = async (pages: number[], spec: ScaleSpec) => {
    const tab = this.ops.active;
    if (!tab?.viewer || this.ops.refuse(tab)) return;
    const id = tab.id;
    const edits = this.ops.queue;
    await edits.run(
      id,
      async (doc) => {
        edits.apply(id, fromChanged(await measureSetScale(doc, pages, spec)));
      },
      { onEditing: "finish" },
    );
    // Measure on with the tool the reader had.
    if (this.ask && this.ask.back !== this.shell.tool()) this.shell.setTool(this.ask.back);
  };

  /** The dialog hides while a known length is drawn on the page. */
  draw = () => {
    if (!this.ask) return;
    this.ask = { ...this.ask, hidden: true, drawn: null };
    this.shell.setTool("mscale");
  };

  /** A length was drawn on page `p`: back to the dialog with it. */
  calibrated = (p: number, from: number[], to: number[]) => {
    if (!this.ask) return;
    const back = this.ask.back;
    this.ask = { ...this.ask, page: p, drawn: { from, to }, hidden: false };
    this.shell.setTool(back);
  };

  /** Escape while drawing: back to the dialog with nothing drawn. */
  cancelDraw = () => {
    this.shell.setTool(this.ask?.back ?? "select");
    if (this.ask) this.ask = { ...this.ask, hidden: false };
  };

  close = () => {
    if (this.ask && !this.ask.hidden) this.ask = null;
  };
}
