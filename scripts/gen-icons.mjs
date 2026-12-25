#!/usr/bin/env node
// Writes ui/src/icons.ts: every interface icon, drawn here for edits. Never
// edit icons.ts by hand; change the drawings below and run this again.
//
//   node scripts/gen-icons.mjs [--sheet OUT.html]
//
// --sheet also writes a contact sheet of every icon on the Paper and
// Graphite themes at 16, 20 and 24 px, for checking by eye.
//
// The set's rules (docs/brand.md): a 24 grid, one stroke of 1.75, square
// line ends and mitred corners, like the serifs of the cursor in the mark.
// Lines are the text colour. Two accents only: coral for a cursor or caret
// (--brand-cursor) and highlighter yellow (--hl-stroke). Small solid parts
// (a dot, a bullet, a redaction bar) are filled with the text colour. No
// masks and no references: masks cost 20 ms to the first page.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

// Lines in the text colour; a cursor in coral; the highlighter's stroke;
// a solid part.
const L = (d) => `<path d="${d}"/>`;
const CUR = (d) => `<path d="${d}" stroke="var(--brand-cursor)"/>`;
const HL = (d) => `<path d="${d}" stroke="var(--hl-stroke)" stroke-width="2.25"/>`;
const F = (d) => `<path d="${d}" fill="currentColor" stroke="none"/>`;
const O = (cx, cy, r) => `<circle cx="${cx}" cy="${cy}" r="${r}"/>`;
const DOT = (cx, cy, r = 1.1) => `<circle cx="${cx}" cy="${cy}" r="${r}" fill="currentColor" stroke="none"/>`;

// Shared parts.
const PAGE = "M5.5 3.5H14L18.5 8V20.5H5.5Z";
const FOLD = "M14 3.5V8H18.5";
const BUBBLE = "M3.5 4.5H20.5V16H11L6.5 20V16H3.5Z";
const IBEAM = (x, top, bottom) => `M${x - 2.5} ${top}H${x + 2.5}M${x - 2.5} ${bottom}H${x + 2.5}M${x} ${top}V${bottom}`;

const DRAW = {
  // Title bar and files.
  save: L("M4.5 4.5H16L19.5 8V19.5H4.5Z") + L("M8 4.5V9H15V4.5") + L("M8 19.5V14H16V19.5"),
  // Save as: the disk, with a pencil over its corner.
  saveAs: L("M10.5 19.5H4.5V4.5H15L18.5 8V10.5") + L("M8 4.5V9H14V4.5") + L("M13 20.5L13.5 17.5L18.5 12.5L21 15L16 20Z"),
  // Drawing order: the chosen square (solid) in front of or behind the other.
  bringFront: L("M3.5 9.5V20.5H14.5V14.5M3.5 9.5H9.5") + F("M9.5 3.5H20.5V14.5H9.5Z"),
  sendBack: F("M9.5 3.5H20.5V14.5H14.5V9.5H9.5Z") + L("M3.5 9.5H14.5V20.5H3.5Z"),
  undo: L("M9 5.5L4.5 10L9 14.5") + L("M4.5 10H14.5A4.75 4.75 0 0 1 14.5 19.5H11"),
  redo: L("M15 5.5L19.5 10L15 14.5") + L("M19.5 10H9.5A4.75 4.75 0 0 0 9.5 19.5H13"),
  print: L("M7 9V3.5H17V9") + L("M7 17H4.5V9H19.5V17H17") + L("M7 14H17V20.5H7Z") + DOT(16.5, 11.75, 0.9),
  settings: L("M3.5 7H12M17.5 7H20.5M3.5 17H6.5M11.5 17H20.5") + L("M12.5 4.5H17.5V9.5H12.5Z") + L("M6.5 14.5H11.5V19.5H6.5Z"),
  open: L("M3.5 19.5V5H9.5L11.5 7H18.5V10") + L("M3.5 19.5L6.5 10H21L18 19.5Z"),
  folder: L("M3.5 5H9.5L11.5 7H20.5V19H3.5Z"),
  newDoc: L(PAGE) + L(FOLD) + L("M12 11.5V17.5M9 14.5H15"),
  writeDoc: L("M13.5 3.5H5.5V20.5H18.5V12") + L("M10.5 14.5L11 11.5L18 4.5L20.5 7L13.5 14Z"),
  exportPdf: L("M18.5 11V8L14 3.5H5.5V20.5H18.5V19") + L(FOLD) + L("M11 15H20.5M17.5 12L20.5 15L17.5 18"),
  exportImage: L("M20.5 11V4.5H3.5V19.5H11") + L("M3.5 15.5L8 11L11.5 14.5") + DOT(14.5, 8.5) + L("M17.5 13V20.5M14.5 17.5L17.5 20.5L20.5 17.5"),
  exportText: L(PAGE) + L(FOLD) + L("M8.5 11.5H15.5M8.5 14.5H15.5M8.5 17.5H12.5"),
  merge: L("M7 3.5V9L12 14V20.5M17 3.5V9L12 14") + L("M9 17.5L12 20.5L15 17.5"),
  pictures: L("M7 3.5H20.5V17") + L("M3.5 7H17V20.5H3.5Z") + L("M3.5 17L8 12.5L12.5 17") + DOT(12.5, 11),
  lock: L("M5.5 10.5H18.5V20.5H5.5Z") + L("M8.5 10.5V7.5A3.5 3.5 0 0 1 15.5 7.5V10.5") + L("M12 14V17"),
  seal: O(12, 9.5, 5.5) + L("M9.5 9.5L11.25 11.25L14.75 7.75") + L("M8.5 14L7 21L12 18.5L17 21L15.5 14"),
  archive: L("M3.5 5H20.5V9H3.5Z") + L("M5 9V19.5H19V9") + L("M9.5 14L11.25 15.75L14.75 12.25"),
  accessibility:
    O(12, 12, 9) + DOT(12, 7.25, 1.25) + L("M7.5 10.5H16.5M12 10.5V14.5M12 14.5L9.5 18M12 14.5L14.5 18"),
  properties: O(12, 12, 8.5) + L("M12 11V16.5") + DOT(12, 7.9),
  compress:
    L("M4 4L9.5 9.5M9.5 5V9.5H5") + L("M20 4L14.5 9.5M14.5 5V9.5H19") + L("M4 20L9.5 14.5M5 14.5H9.5V19") + L("M20 20L14.5 14.5M14.5 19V14.5H19"),
  clean: L("M16 3L12.5 10.5") + L("M7.5 10.5H16.5L19 20.5H5Z") + L("M9.5 15V20.5M14 15V20.5"),

  // Edit history and small controls.
  back: L("M10 5.5L3.5 12L10 18.5M3.5 12H20.5"),
  forward: L("M14 5.5L20.5 12L14 18.5M20.5 12H3.5"),
  minus: L("M5 12H19"),
  plus: L("M12 5V19M5 12H19"),
  close: L("M7 7L17 17M17 7L7 17"),
  dismiss: L("M6.5 6.5L17.5 17.5M17.5 6.5L6.5 17.5"),
  chevron: L("M7 10L12 15L17 10"),
  chevronRight: L("M10 7L15 12L10 17"),
  chevronUp: L("M7 14L12 9L17 14"),
  collapse: L("M7 12L12 7L17 12M7 18L12 13L17 18"),
  arrowUp: L("M12 20V4.5M5.5 11L12 4.5L18.5 11"),
  arrowDown: L("M12 4V19.5M5.5 13L12 19.5L18.5 13"),
  tick: L("M4.5 12.5L9.5 17.5L19.5 7"),
  cross: L("M6 6L18 18M18 6L6 18"),
  delete: L("M4 6.5H20M9 6.5V3.5H15V6.5") + L("M6 6.5L7 20.5H17L18 6.5") + L("M10 10.5V16.5M14 10.5V16.5"),
  copy: L("M8.5 8.5H20.5V20.5H8.5Z") + L("M15.5 8.5V3.5H3.5V15.5H8.5"),
  refresh: L("M19.5 3.5V8.5H14.5") + L("M19 8.5A7.75 7.75 0 0 0 4.4 10.5") + L("M4.5 20.5V15.5H9.5") + L("M5 15.5A7.75 7.75 0 0 0 19.6 13.5"),
  // More commands: three dots.
  more: DOT(5.5, 12, 1.4) + DOT(12, 12, 1.4) + DOT(18.5, 12, 1.4),
  target: O(12, 12, 6.5) + L("M12 2.5V5.5M12 18.5V21.5M2.5 12H5.5M18.5 12H21.5") + DOT(12, 12, 1.75),

  // View.
  fitWidth: L("M3.5 5V19M20.5 5V19") + L("M7 12H17M10 9L7 12L10 15M14 9L17 12L14 15"),
  fitPage: L("M3.5 8.5V3.5H8.5M15.5 3.5H20.5V8.5M20.5 15.5V20.5H15.5M8.5 20.5H3.5V15.5"),
  panel: L("M3.5 4.5H20.5V19.5H3.5Z") + L("M9.5 4.5V19.5") + L("M5.75 8H7.25M5.75 11H7.25"),
  pages: L("M4.5 3.5H10.5V10.5H4.5Z") + L("M13.5 3.5H19.5V10.5H13.5Z") + L("M4.5 13.5H10.5V20.5H4.5Z") + L("M13.5 13.5H19.5V20.5H13.5Z"),
  continuous: L("M6.5 2.5V8.5H17.5V2.5") + L("M9 5.5H15") + L("M6.5 21.5V11.5H17.5V21.5") + L("M9 14.5H15M9 17.5H15"),
  single: L("M6.5 3.5H17.5V20.5H6.5Z") + L("M9.5 8H14.5M9.5 11.5H14.5"),
  // The mark's open book: two pages bound at a spine.
  twoPage: L("M12 6.5C10 4.8 7 4.3 3.5 4.8V18.5C7 18 10 18.5 12 20.2") + L("M12 6.5C14 4.8 17 4.3 20.5 4.8V18.5C17 18 14 18.5 12 20.2") + L("M12 6.5V20.2"),
  rtl: L("M10.5 3.5V14.5M14.5 3.5V14.5M17 3.5H9.75A2.75 2.75 0 0 0 9.75 9H10.5") + L("M19 19H5.5M8 16.5L5.5 19L8 21.5"),
  rotateLeft: L("M4.5 3.5V8.5H9.5") + L("M4.75 8.6A8 8 0 1 1 6.34 17.66"),
  rotateRight: L("M19.5 3.5V8.5H14.5") + L("M19.25 8.6A8 8 0 1 0 17.66 17.66"),
  find: O(10.5, 10.5, 6.5) + L("M15.5 15.5L20.5 20.5"),
  monitor: L("M3.5 4.5H20.5V16H3.5Z") + L("M8.5 20H15.5M12 16V20"),
  sun: O(12, 12, 3.5) + L("M12 3V5M12 19V21M3 12H5M19 12H21M5.6 5.6L7 7M17 17L18.4 18.4M5.6 18.4L7 17M17 7L18.4 5.6"),
  moon: L("M19.5 14.5A8 8 0 1 1 9.5 4.5A6.5 6.5 0 0 0 19.5 14.5Z"),
  globe: O(12, 12, 8.5) + L("M3.5 12H20.5") + L("M12 3.5C9.25 6 9.25 18 12 20.5M12 3.5C14.75 6 14.75 18 12 20.5"),
  person: O(12, 8, 3.5) + L("M4.5 20.5C5.5 16 8.5 14 12 14S18.5 16 19.5 20.5"),
  language: L("M3.5 5.5H11.5M7.5 3.5V5.5M10 5.5C9 9 6.5 12 3.5 13.5M5.5 8.5C6.5 10.5 8.5 12.5 11 13.5") + L("M12.5 20.5L16.5 10.5L20.5 20.5M14 17H19"),
  keyboard: L("M2.5 6.5H21.5V17.5H2.5Z") + L("M6 10H7M9.5 10H10.5M13 10H14M16.5 10H17.5M8 14H16"),
  command: L("M9 9V6.5A2.5 2.5 0 1 0 6.5 9H17.5A2.5 2.5 0 1 0 15 6.5V17.5A2.5 2.5 0 1 0 17.5 15H6.5A2.5 2.5 0 1 0 9 17.5Z"),
  tip: L("M9 17.5H15M10 20.5H14") + L("M9 17.5V15C6.75 13.5 5.5 11.75 5.5 9.5A6.5 6.5 0 0 1 18.5 9.5C18.5 11.75 17.25 13.5 15 15V17.5"),
  help: O(12, 12, 8.5) + L("M9.5 9.5A2.5 2.5 0 1 1 13 11.8C12.3 12.2 12 12.7 12 13.5V14") + DOT(12, 17.1),

  // Tools: selection, marking up, drawing.
  select: L("M6 3.5V18L10 14.5L12.5 20.5L15 19.5L12.5 13.5H18Z"),
  snip: O(6.5, 17.5, 2.5) + O(17.5, 17.5, 2.5) + L("M8.3 15.7L17.5 4M15.7 15.7L6.5 4"),
  pen: L("M4 20L5 15.5L15.5 5L19 8.5L8.5 19Z") + L("M13 7.5L16.5 11"),
  line: L("M5 19L19 5"),
  arrow: L("M5 19L18.5 5.5") + L("M10.5 5H19V13.5"),
  rect: L("M4.5 5.5H19.5V18.5H4.5Z"),
  ellipse: `<ellipse cx="12" cy="12" rx="8.5" ry="7"/>`,
  // Measuring (M23): a dimension line with end bars; connected lines with
  // ticks at their corners; a shape with hatching; a ruler for the scale.
  measureDistance: L("M4.5 12H19.5") + L("M4.5 8V16M19.5 8V16") + L("M9.5 10.5V13.5M14.5 10.5V13.5"),
  measurePerimeter: L("M4.5 18.5L8.5 6.5L15.5 9.5L19.5 17.5") + L("M3 17.5L6 19.5M7 6L10 7M15 8L16 11M18 18.5L21 16.5"),
  measureArea: L("M4.5 19.5L6.5 5.5L18.5 7.5L19.5 18.5Z") + L("M7 14L12 9M8 18L16 10M12.5 18.5L18.75 12.25"),
  measureScale: L("M3.5 8.5H20.5V15.5H3.5Z") + L("M7 8.5V11.5M10.5 8.5V12.5M14 8.5V11.5M17.5 8.5V12.5"),
  note: L("M4.5 4.5H19.5V14L14 19.5H4.5Z") + L("M14 19.5V14H19.5"),
  comment: L(BUBBLE),
  commentAdd: L(BUBBLE) + L("M12 7V13.5M8.75 10.25H15.25"),
  highlight: L("M14 3L20 9L11 18H5V12Z") + HL("M4 21H20"),
  // The highlighter alone, over a colour bar drawn by the interface.
  marker: L("M14 3L20 9L11 18H5V12Z") + L("M9.5 7.5L15.5 13.5"),
  stamp: L("M9 3.5H15V9L18 12V15.5H6V12L9 9Z") + L("M5 20H19"),
  picture: L("M3.5 4.5H20.5V19.5H3.5Z") + L("M3.5 16.5L9 11L14 16M13 15L16 12L20.5 16.5") + DOT(15.5, 8.5, 1.4),
  sign: L("M3.5 16C6 10 8 7.5 9 9.5S8 16.5 10.5 15.5 13 11.5 14 12.5 15 15.5 17.5 14.5L20.5 13") + L("M3.5 20.5H20.5"),
  table: L("M3.5 4.5H20.5V19.5H3.5Z") + L("M3.5 9.5H20.5M3.5 14.5H20.5M10 9.5V19.5"),
  textbox: L("M3.5 6H20.5V18H3.5Z") + L("M6.5 9H12M9.25 9V15") + CUR("M15.5 8.5V15.5"),
  flatten: L("M12 4L20.5 8.5L12 13L3.5 8.5Z") + L("M3.5 12.5L12 17L20.5 12.5"),
  ocr: L("M3.5 8V3.5H8M16 3.5H20.5V8M20.5 16V20.5H16M8 20.5H3.5V16") + L("M8 9H16M8 12H16M8 15H13"),
  link: L("M10 14L14 10") + L("M11 6.5L13 4.5A4.6 4.6 0 0 1 19.5 11L17.5 13") + L("M13 17.5L11 19.5A4.6 4.6 0 0 1 4.5 13L6.5 11"),
  editObject:
    L("M12 3V21M3 12H21") + L("M9.5 5.5L12 3L14.5 5.5M9.5 18.5L12 21L14.5 18.5M5.5 9.5L3 12L5.5 14.5M18.5 9.5L21 12L18.5 14.5"),

  // Text: the cursor is coral, as in the mark.
  itext: L("M4 5.5H14M9 5.5V19") + CUR(IBEAM(18.5, 9, 19)),
  editText: L("M3.5 7H11M3.5 12H9M3.5 17H11") + CUR(IBEAM(16.5, 4, 20)),
  rename: L("M3.5 7.5H20.5V16.5H3.5Z") + L("M6.5 12H10.5") + CUR(IBEAM(14, 5, 19)),

  // Paragraph formatting.
  alignLeft: L("M4 6H20M4 10H14M4 14H20M4 18H14"),
  alignCenter: L("M4 6H20M7 10H17M4 14H20M7 18H17"),
  alignRight: L("M4 6H20M10 10H20M4 14H20M10 18H20"),
  alignJustify: L("M4 6H20M4 10H20M4 14H20M4 18H20"),
  listBullet: F("M4 5.5H6.5V8H4Z") + F("M4 10.75H6.5V13.25H4Z") + F("M4 16H6.5V18.5H4Z") + L("M10 6.75H20M10 12H20M10 17.25H20"),
  listNumber: L("M4.5 4.5L6 4V9.5") + L("M4.25 14C4.75 12.75 7.25 13 7 14.75L4.25 19.5H7.5") + L("M10.5 7H20M10.5 17H20"),
  indentMore: L("M4 6H20M11 10H20M11 14H20M4 18H20") + L("M4 9.5L7 12L4 14.5"),
  indentLess: L("M4 6H20M11 10H20M11 14H20M4 18H20") + L("M7 9.5L4 12L7 14.5"),

  // Pages and layout.
  pageBreak: L("M5.5 3.5V8H18.5V3.5") + L("M5.5 20.5V16H18.5V20.5") + L("M3.5 12H5M8 12H10.5M13.5 12H16M19 12H20.5"),
  pageSetup: L(PAGE) + L(FOLD) + L("M8.5 12H15.5M8.5 16H15.5") + L("M11 10.5V13.5M13.5 14.5V17.5"),
  header: L("M5.5 3.5H18.5V20.5H5.5Z") + L("M5.5 8.5H18.5") + L("M8.5 6H15.5"),
  footer: L("M5.5 3.5H18.5V20.5H5.5Z") + L("M5.5 15.5H18.5") + L("M8.5 18H15.5"),
  pageNumber: L("M9.5 4L8 20M16 4L14.5 20M4.5 9H20M4 15H19.5"),
  orientation: L("M3.5 6.5H16L20.5 11V18.5H3.5Z") + L("M16 6.5V11H20.5"),
  bookmark: L("M6.5 3.5H17.5V20.5L12 16.5L6.5 20.5Z"),
  bookmarkAdd: L("M6.5 3.5H17.5V20.5L12 16.5L6.5 20.5Z") + L("M12 7V12.5M9.25 9.75H14.75"),

  // Protecting and redacting.
  redact: L("M3.5 6.5H20.5") + F("M3.5 10H20.5V14H3.5Z") + L("M3.5 17.5H13"),
  applyRedact: L("M12 3.5L19.5 6.5V12C19.5 16.5 16 19.5 12 20.5C8 19.5 4.5 16.5 4.5 12V6.5Z") + L("M8.5 12L11 14.5L15.5 10"),
};

// Every name the interface asks for (the set before this one, 2026-12-14):
// a drawing must not go missing.
const NAMES =
  "save undo redo print settings back forward minus plus fitWidth fitPage panel pages continuous single twoPage rtl rotateLeft rotateRight select snip find pen line arrow rect ellipse measureDistance measurePerimeter measureArea measureScale note textbox stamp picture tick cross sign flatten ocr itext table open newDoc merge pictures chevron close delete editText link editObject monitor sun moon globe person refresh comment writeDoc exportPdf alignLeft alignCenter alignRight alignJustify listBullet listNumber indentMore indentLess pageBreak pageSetup header footer pageNumber orientation lock seal archive accessibility redact applyRedact clean properties compress exportImage exportText dismiss chevronRight chevronUp arrowUp arrowDown bookmarkAdd bookmark rename target copy highlight commentAdd command keyboard collapse tip help folder language saveAs bringFront sendBack more marker".split(
    " ",
  );

const missing = NAMES.filter((n) => !(n in DRAW));
if (missing.length) throw new Error(`No drawing for ${missing.join(", ")}.`);

const out = {};
for (const name of NAMES) {
  const body = `<g fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="square" stroke-linejoin="miter">${DRAW[name]}</g>`;
  if (/[^\x20-\x7e]/.test(body)) throw new Error(`Non-ASCII text in ${name}.`);
  if (/mask|url\(#/.test(body)) throw new Error(`${name} uses a mask or a reference.`);
  out[name] = body;
}
const extra = Object.keys(DRAW).filter((n) => !NAMES.includes(n));
if (extra.length) throw new Error(`Drawings no name asks for: ${extra.join(", ")}. Add them to NAMES.`);

const lines = [
  "// Generated by scripts/gen-icons.mjs: edits' own icons (24 grid, stroke",
  "// 1.75, square ends). Do not edit by hand.",
  "",
  "const BODY: Record<string, string> = {",
  ...Object.entries(out).map(([k, v]) => `  ${k}: ${JSON.stringify(v)},`),
  "};",
  "",
  "/** Names of every icon. */",
  "export const ICON_NAMES = Object.keys(BODY);",
  "",
  "/** An icon's drawing on the 24 grid, without the <svg> around it. */",
  "export function iconBody(name: string): string {",
  '  return BODY[name] ?? "";',
  "}",
  "",
  "const built = new Map<string, string>();",
  "",
  "/** The icon as SVG markup at `size` CSS px (empty for an unknown name). */",
  "export function iconSvg(name: string, size: number): string {",
  "  const body = BODY[name];",
  '  if (body === undefined) return "";',
  "  const key = `${name}/${size}`;",
  "  let svg = built.get(key);",
  "  if (svg === undefined) {",
  '    svg = `<svg width="${size}" height="${size}" viewBox="0 0 24 24">${body}</svg>`;',
  "    built.set(key, svg);",
  "  }",
  "  return svg;",
  "}",
  "",
];
const target = path.join(root, "ui/src/icons.ts");
fs.writeFileSync(target, lines.join("\n"));
// Formatted as lint expects.
execFileSync(process.execPath, [path.join(root, "node_modules/prettier/bin/prettier.cjs"), "--write", "--log-level", "warn", target]);
console.log(`${NAMES.length} icons written to ui/src/icons.ts`);

const s = process.argv.indexOf("--sheet");
if (s >= 0) {
  const svg = (n, size) => `<svg width="${size}" height="${size}" viewBox="0 0 24 24">${out[n]}</svg>`;
  const cells = (theme) =>
    NAMES.map(
      (n) =>
        `<div class="c"><div class="row">${svg(n, 16)}${svg(n, 20)}${svg(n, 24)}</div><div class="big">${svg(n, 48)}</div><span>${n}</span></div>`,
    ).join("");
  const html = `<style>
.sheet{display:grid;grid-template-columns:repeat(auto-fill,minmax(118px,1fr));gap:8px;padding:14px;border-radius:10px;margin:0 0 18px}
.sheet .c{display:flex;flex-direction:column;align-items:center;gap:6px;padding:10px 4px 8px;border-radius:8px}
.sheet .row{display:flex;align-items:center;gap:10px}
.sheet span{font:11px "Segoe UI",sans-serif}
.paper{background:#F6F4F0;color:#141A33;--brand-cursor:#FF6A3D;--hl-stroke:#F2C200}
.paper .c{background:#FBFAF7;box-shadow:0 0 0 1px #E7E3DB}.paper span{color:#858A9C}
.graphite{background:#161513;color:#EDEBE6;--brand-cursor:#FF6A3D;--hl-stroke:#FFD43B}
.graphite .c{background:#1C1B19;box-shadow:0 0 0 1px #312F2C}.graphite span{color:#8F8C85}
</style>
<h2>The edits icon set</h2>
<p class="subtitle">${NAMES.length} icons, drawn for edits: one 1.75 stroke on a 24 grid, square ends and sharp corners like the cursor's serifs in the mark. Coral only where there is a cursor; yellow only on the highlighter. Each shows at 16, 20 and 24 px, then large.</p>
<h3>Paper</h3><div class="sheet paper">${cells("paper")}</div>
<h3>Graphite</h3><div class="sheet graphite">${cells("graphite")}</div>`;
  fs.writeFileSync(process.argv[s + 1], html);
  console.log(`Sheet written to ${process.argv[s + 1]}`);
}
