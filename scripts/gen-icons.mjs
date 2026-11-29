#!/usr/bin/env node
// Writes ui/src/icons.ts: every interface icon, drawn from the Kubai line
// icons (two-tone "line-duo" variant, stroke 2 on a 24 grid) by the
// kubai-icons skill. Never edit icons.ts by hand; change the table here and
// run this again.
//
//   node scripts/gen-icons.mjs [--kit DIR]
//
// DIR is the skill's line style folder; it defaults to
// ~/.claude/skills/kubai-icons/styles/line (KUBAI_LINE overrides it).
//
// Colours: lines are the text colour. The light parts take the icon's hue
// (a CSS variable in app.css) or, for icons without one, the text colour at
// 42%, so it follows every background and hover state. Light parts sit under
// the dark lines.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const i = args.indexOf("--kit");
const kit =
  i >= 0
    ? args[i + 1]
    : process.env.KUBAI_LINE || path.join(os.homedir(), ".claude/skills/kubai-icons/styles/line");
const { render } = await import(pathToFileURL(path.join(kit, "kit.mjs")).href);
const { ALL } = await import(pathToFileURL(path.join(kit, "icons.mjs")).href);

// App name: [Kubai line icon, hue, "flip" to turn it upside down]. A name starting with "=" is drawn here
// instead (no Kubai icon fits).
const TABLE = {
  save: ["save", "purple"],
  undo: ["undo"],
  redo: ["redo"],
  print: ["printer", "blue"],
  settings: ["settings"],
  back: ["arrow-left"],
  forward: ["arrow-right"],
  minus: ["minus"],
  plus: ["plus"],
  fitWidth: ["move-horizontal", "teal"],
  fitPage: ["maximize", "teal"],
  panel: ["sidebar", "blue"],
  pages: ["layout-grid", "blue"],
  continuous: ["gallery-vertical"],
  single: ["file"],
  twoPage: ["book-open"],
  rtl: ["pilcrow-left", "teal"],
  rotateLeft: ["rotate-ccw", "orange"],
  rotateRight: ["rotate-cw", "orange"],
  select: ["text-select"],
  snip: ["scissors", "teal"],
  find: ["search", "blue"],
  pen: ["pencil", "blue"],
  line: ["=line", "blue"],
  arrow: ["arrow-up-right", "blue"],
  rect: ["square", "blue"],
  ellipse: ["circle", "blue"],
  note: ["sticky-note", "yellow"],
  textbox: ["text-cursor-input", "orange"],
  stamp: ["stamp", "red"],
  picture: ["image", "green"],
  tick: ["check", "green"],
  cross: ["x", "red"],
  sign: ["signature", "purple"],
  flatten: ["layers", "purple"],
  ocr: ["scan-text", "teal"],
  itext: ["type", "orange"],
  table: ["table", "green"],
  open: ["folder-open", "yellow"],
  newDoc: ["file-plus", "blue"],
  merge: ["merge", "purple"],
  pictures: ["images", "green"],
  chevron: ["chevron-down"],
  close: ["x"],
  delete: ["trash", "red"],
  editText: ["text-cursor", "blue"],
  link: ["link", "blue"],
  editObject: ["move", "orange"],
  monitor: ["monitor", "teal"],
  sun: ["sun", "yellow"],
  moon: ["moon", "purple"],
  globe: ["globe", "blue"],
  person: ["user", "green"],
  refresh: ["rotate-cw", "teal"],
  comment: ["message-square", "yellow"],
  writeDoc: ["square-pen", "blue"],
  exportPdf: ["file-output", "red"],
  alignLeft: ["align-left"],
  alignCenter: ["align-center"],
  alignRight: ["align-right"],
  alignJustify: ["align-justify"],
  listBullet: ["list", "blue"],
  listNumber: ["list-ordered", "blue"],
  indentMore: ["indent", "blue"],
  indentLess: ["outdent", "blue"],
  pageBreak: ["separator-horizontal", "teal"],
  pageSetup: ["file-sliders", "teal"],
  header: ["panel-bottom", "teal", "flip"],
  footer: ["panel-bottom", "teal"],
  pageNumber: ["hash", "teal"],
  orientation: ["rectangle-horizontal", "teal"],
  lock: ["lock", "orange"],
  redact: ["eye-off", "red"],
  applyRedact: ["shield-check", "red"],
  clean: ["broom-sparkles", "teal"],
  properties: ["info", "blue"],
  compress: ["shrink", "green"],
  exportImage: ["image-down", "purple"],
  exportText: ["file-text", "purple"],
  // Panels, bars and small controls.
  dismiss: ["x"],
  chevronRight: ["chevron-right"],
  chevronUp: ["chevron-up"],
  arrowUp: ["arrow-up"],
  arrowDown: ["arrow-down"],
  bookmarkAdd: ["bookmark-plus", "blue"],
  bookmark: ["bookmark", "blue"],
  rename: ["pencil-line"],
  target: ["locate-fixed", "teal"],
  // Selection toolbar, command palette, ribbon and tips.
  copy: ["copy"],
  highlight: ["highlighter", "yellow"],
  commentAdd: ["message-square-plus", "yellow"],
  command: ["command"],
  keyboard: ["keyboard"],
  collapse: ["chevrons-up"],
  tip: ["lightbulb", "yellow"],
  help: ["circle-help", "blue"],
  folder: ["folder", "yellow"],
  language: ["languages", "blue"],
  monitor: ["monitor"],
};

// Drawn here: a straight line corner to corner, one part, stroke 2.
const OWN = {
  line: '<path d="M5 19L19 5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>',
};

const ID = "@ID@";
const out = {};
for (const [name, [src, hue, how]] of Object.entries(TABLE)) {
  let body;
  if (src.startsWith("=")) {
    body = OWN[src.slice(1)];
  } else {
    const icon = ALL[src];
    if (!icon) throw new Error(`No Kubai line icon named ${src} (for ${name}).`);
    const light = hue ? `var(--hue-${hue})` : "color-mix(in srgb, currentColor 42%, transparent)";
    const svg = render(icon, {
      s: 2,
      variant: "line-duo",
      color: "currentColor",
      tones: { dark: "currentColor", light },
      size: 24,
      id: ID,
    });
    const m = svg.match(/^<svg[^>]*>([\s\S]*)<\/svg>$/);
    if (!m) throw new Error(`Unexpected markup for ${src}.`);
    // The kit masks each light part away from under the dark lines. Those
    // masks cost about 20 ms to the first page and 30 MB (edits-bench app,
    // 2026-11-29), so the light parts are drawn whole under the dark lines.
    body = m[1].replace(/<defs>[\s\S]*?<\/defs>/g, "").replace(/ mask="url\(#[^)]*\)"/g, "");
    if (body.includes("url(#")) throw new Error(`${src} still refers to a definition.`);
    // "flip": turned upside down (the header is the footer's mirror image).
    if (how === "flip") body = `<g transform="matrix(1 0 0 -1 0 24)">${body}</g>`;
  }
  if (/[^\x20-\x7e]/.test(body)) throw new Error(`Non-ASCII text in ${name}.`);
  out[name] = body;
}

const lines = [
  "// Generated by scripts/gen-icons.mjs from the Kubai line icons (line-duo,",
  "// stroke 2, 24 grid). Do not edit by hand.",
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
fs.writeFileSync(path.join(root, "ui/src/icons.ts"), lines.join("\n"));
console.log(`${Object.keys(out).length} icons written to ui/src/icons.ts`);
