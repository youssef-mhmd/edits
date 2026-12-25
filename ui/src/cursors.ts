// Pointer cursors that show the active tool: a crosshair with the tool's
// icon beside it, drawn from icons.ts. Cursor images cannot read CSS
// variables, so the icon's colours are written in (the light theme's,
// which read on both white pages and dark ones thanks to the white tile).

import { iconBody } from "./icons";
import type { Tool } from "./viewer";

const HUES: Record<string, string> = {
  blue: "#2563eb",
  green: "#16a34a",
  orange: "#ea580c",
  red: "#dc2626",
  purple: "#7c3aed",
  teal: "#0d9488",
  yellow: "#d97706",
};

/** The icon drawn for each tool that places or draws something. */
const TOOL_ICON: Partial<Record<Tool, string>> = {
  ink: "pen",
  line: "line",
  arrow: "arrow",
  square: "rect",
  circle: "ellipse",
  note: "note",
  text: "textbox",
  stamp: "stamp",
  image: "picture",
  tick: "tick",
  cross: "cross",
  sign: "sign",
  snip: "snip",
  redact: "redact",
  certsign: "seal",
  mdist: "measureDistance",
  mperim: "measurePerimeter",
  marea: "measureArea",
  mscale: "measureScale",
  itext: "itext",
  iimage: "picture",
  itable: "table",
  irect: "rect",
  iellipse: "ellipse",
  iline: "line",
  iarrow: "arrow",
};

const built = new Map<Tool, string>();

function paint(body: string): string {
  return body
    .replace(/var\(--hue-(\w+)\)/g, (_, h: string) => HUES[h] ?? "#1d1d22")
    .replace(/color-mix\([^)]*\)/g, "#8a8b92")
    .replace(/currentColor/g, "#1d1d22");
}

/** The CSS cursor for a tool ("" for the default arrow and text cursors). */
export function toolCursor(tool: Tool): string {
  if (tool === "select") return "";
  // Editing text, or marking it up as it is selected.
  if (
    tool === "etext" ||
    tool === "highlight" ||
    tool === "underline" ||
    tool === "strikeout" ||
    tool === "squiggly"
  )
    return "text";
  // Editing objects and links: the arrow; frames and handles show what moves.
  if (tool === "eobj" || tool === "elink") return "default";
  let css = built.get(tool);
  if (css === undefined) {
    const name = TOOL_ICON[tool];
    const body = name ? iconBody(name) : "";
    if (!body) {
      css = "crosshair";
    } else {
      // A 28 px image: the crosshair's centre at (7, 7), the icon on a white
      // tile at the lower right.
      const svg =
        '<svg xmlns="http://www.w3.org/2000/svg" width="28" height="28" viewBox="0 0 28 28">' +
        '<path d="M7 1v12M1 7h12" stroke="#fff" stroke-width="3" stroke-linecap="round"/>' +
        '<path d="M7 1.5v11M1.5 7h11" stroke="#1d1d22" stroke-width="1"/>' +
        '<rect x="12.5" y="12.5" width="15" height="15" rx="4" fill="#fff" stroke="#1d1d22" stroke-opacity="0.3"/>' +
        `<svg x="14" y="14" width="12" height="12" viewBox="0 0 24 24">${paint(body)}</svg>` +
        "</svg>";
      css = `url("data:image/svg+xml,${encodeURIComponent(svg)}") 7 7, crosshair`;
    }
    built.set(tool, css);
  }
  return css;
}
