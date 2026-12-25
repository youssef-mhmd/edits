// The ribbon's tables: its tabs, the tools it offers with their icons
// (icons.ts) and labels, the markup colours and the stamp words.
import type { MarkupKind } from "./api";
import type { Key } from "./i18n.svelte";
import type { Tool, ViewMode } from "./viewer";

export type RibbonTab = "home" | "insert" | "comment" | "view" | "document" | "format";
export const RIBBON_TABS: RibbonTab[] = ["home", "comment", "insert", "view", "document", "format"];

export const STAMP_WORDS = ["معتمد", "مسودة", "سري", "APPROVED", "DRAFT", "CONFIDENTIAL", "RECEIVED"];

/** Home's editing tools: tool, icon and short label (the title is `tool.<tool>`). */
export const EDIT_TOOLS: [Tool, string, Key][] = [
  ["select", "select", "rib.select"],
  ["snip", "snip", "rib.snip"],
  ["etext", "editText", "rib.etext"],
  ["eobj", "editObject", "rib.eobj"],
];
/** Text markup besides highlighting, with the class that draws its sample. */
export const TEXT_MARKS: [MarkupKind, string][] = [
  ["underline", "ul"],
  ["strikeout", "so"],
  ["squiggly", "sq"],
];

// Ribbon commands: tool, icon (icons.ts) and short label (or none).
export const TOOLS: [Tool, string, Key | null][] = [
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
export const MEASURE_TOOLS: [Tool, string, Key][] = [
  ["mdist", "measureDistance", "tool.mdist"],
  ["mperim", "measurePerimeter", "tool.mperim"],
  ["marea", "measureArea", "tool.marea"],
];
/** Tools that add page content (not annotations). */
export const ITEM_TOOLS: [Tool, string, Key][] = [
  ["itext", "itext", "tool.text"],
  ["iimage", "picture", "tool.image"],
  ["itable", "table", "rib.table"],
  ["irect", "rect", "tool.square"],
  ["iellipse", "ellipse", "tool.circle"],
  ["iline", "line", "tool.line"],
  ["iarrow", "arrow", "tool.arrow"],
];
export const isItemTool = (tool: Tool) => ITEM_TOOLS.some(([id]) => id === tool);

export const MODES: [ViewMode, string, Key][] = [
  ["continuous", "continuous", "bar.continuous"],
  ["single", "single", "bar.single"],
  ["two-page", "twoPage", "bar.twoPage"],
];

// Drawing colours (pen, shapes, notes), with their names' keys.
export const DRAW_COLORS: number[][] = [
  [0.9, 0.12, 0.1],
  [0.12, 0.35, 0.9],
  [0.1, 0.6, 0.25],
  [1, 0.92, 0.23],
  [0, 0, 0],
];
export const DRAW_NAMES: Key[] = ["color.red", "color.blue", "color.green", "color.yellow", "color.black"];

export const MARKUP_COLORS: { rgb: number[]; css: string }[] = [
  { rgb: [1, 0.92, 0.23], css: "#ffeb3b" },
  { rgb: [0.55, 0.9, 0.4], css: "#8ce666" },
  { rgb: [0.4, 0.75, 1], css: "#66bfff" },
  { rgb: [1, 0.55, 0.78], css: "#ff8cc7" },
  { rgb: [0.95, 0.3, 0.25], css: "#f24d40" },
];
