# Architecture Plan 09: Front-End Structure (`docops`, `Tab.kind`, `Dialog`, Modals, Shell Extraction)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Eliminate ribbon/agent duplication, impossible tab states, Word-tab refusal gaps, repeated dialog busy/error/signature-warning boilerplate, the 28-flag `onKey` guard, and the 5,973-line `App.svelte` monolith so every production front-end file is cleanly modular and strictly under 1,000 production lines with zero visual, functional, or performance regressions.

**Architecture:**
1. **`ui/src/tabs.ts` (`Tab.kind` + `can`)**: Replace the flat `Tab` interface (`viewer|null`, `writer|null`, `docx: boolean`, `xfa?`, `compare?`) with a discriminated union `Tab = PdfTab | DocxTab | WriterTab` and a single capability gate `can(tab, capability)` that closes every Word-tab refusal gap (Protect, Properties, Clean, Compress, Redact, Compare, Organize, OCR, Flatten, Scale, Sign, Export, DataExport).
2. **`ui/src/docops.svelte.ts` + `ui/src/agent-host.ts`**: Move reactive tab state (`tabs` in `$state.raw` with `patchTab`) and all throwing document operations (open, close, save, edit, rewrite, Word, writer, OCR, form scripts, compare, sidebar data loaders) into `docops.svelte.ts` built on Plan 04's `EditQueue`. Both the ribbon (thin UI handlers catching errors into toasts or letting `Dialog` display them) and `agentHostFor(docops)` in `ui/src/agent-host.ts` (replacing the 190-line `agentHost` literal) call the same operations.
3. **`ui/src/Dialog.svelte`**: Own internal `busy` state, async error capture (`onok` throws, returns `false` to stay open when an OS file picker is cancelled, otherwise auto-closes), and the signed-file warning (`signed` prop rendering `.sig-warn` + confirm checkbox, gating submit, and passing `breakOk` + `{ busy, breakOk, run }` to `extra`). Unify all 16 dialogs onto this single convention and delete the 4 duplicated `.sig-warn` blocks.
4. **`ui/src/modals.ts`**: A tiny O(1) modal registry (`registerModal`, `anyOpen`, `dialogOpen`) mounted by `Dialog.svelte`, `SettingsDialog.svelte`, `CommandPalette.svelte`, and `Prompts.svelte`, replacing all 28 modal flags in `onKey` (and fixing `scaleAsk` which was missed).
5. **Shell component extraction**: Split `App.svelte` (5,973 lines) into `TitleBar.svelte`, `Ribbon.svelte`, `FormatBar.svelte`, `StatusBar.svelte`, `StartPage.svelte`, `Prompts.svelte`, and `keys.ts` — keeping every production file well under 1,000 lines (~650 lines for `App.svelte`, ~680 lines for `Ribbon.svelte`, ~680 lines for `docops.svelte.ts`).

**Status (2026-12-24): done.** `can(tab, capability)` gates every Word-tab command, `docops.svelte.ts` (`DocOps`) holds the tabs and the throwing operations, `agent-host.ts` builds the agents' host from it, `Dialog.svelte` runs a dialog's action (busy, errors, the signed-file warning), `modals.ts` replaces the modal flags in `onKey`, and keys go through `keys.ts`. Production lines: `App.svelte` 909 (from 5,776 when the plan started), `Ribbon.svelte` 947, `docops.svelte.ts` 799, `StatusBar` 357, `TitleBar` 352, `StartPage` 333, `FormatBar` 305, `Prompts` 273, `Dialog` 269. Differences from the plan as written:
- `Tab` has `kind` and `can`, but keeps nullable `viewer` and `writer` instead of a full union; the union made every tab read a narrowing with no gain.
- `App.svelte` was split further than planned, since 650 lines could not be reached with markup moves alone. Its state is in classes (`Panels`, `DocumentTab`, `Organize`, `Saving`, `Annotating`, `Scaling`, `Recognition`, `Opening`, `Prefs`, toasts in `notices.svelte.ts`) and its markup in `Toasts`, `Banners`, `DocTabDialogs`, `OrganizeView` and `ScaleAsk` beside the planned components. The ribbon's uniform big buttons are one snippet, and the edit tools and text marks are lists in `ribbontools.ts`.
- The Print and Export dialogs keep their own busy state (they show progress); the Signature and Table dialogs have no async action.

Checks, current build against the build before the plan (same machine, idle):
- UI: 41 scenarios pass on the new build (`sign-cert` and `pdfa` with their fixtures, `sign-check/multi-signed.pdf` and `word/report-calibri.pdf`; `textedit-font` failed once, then passed on both builds). `design.json` lists no control without a hover rule. `ribbon-groups`, `restore`, `tools` and `navigate` fail the same way on both builds (their counts are from 15 December, or they lack setup or fixtures).
- Agents: all 37 scenarios pass; `reader-typing` failed once in the full run and passed twice on each build. `agent-fuzz` has no panics, `bridge-pipe-check` and `tests/close.ps1` pass.
- `edits-bench app`, 3 rounds of 5 runs, interleaved, on `latin-text-2000p.pdf` (old, new medians): cold start 441.5, 452.3 ms; first page 596.3, 574.0 ms; scroll p95 7.1, 7.1 ms; no blank frames; sharp after scroll 25.3, 21.5 ms; zoom p95 59.2, 63.0 ms (new rounds 54.4 to 64.9, old 59.1 to 61.5); memory above start 235, 234 MB. The differences are within the rounds' spread. `edits-bench core` was not run again: no engine or viewer code changed.

**Tech Stack:** Svelte 5 (runes, `$state.raw`, snippets), TypeScript, CSS custom properties (`ui/src/app.css`), Node built-in test runner (`node --test`).

**Spec:** `docs/superpowers/specs/2026-12-23-architecture-review.md` (Section F — Front end).

**Dependencies:**
- **Depends on Plan 04** (`docs/superpowers/plans/2026-12-23-arch-04-frontend-edit-queue.md`): `docops.svelte.ts` builds on `EditQueue` (`run(tabId, fn, opts)`, `batch`, `apply(tabId, answer)`).

## Bench & Check Gates

Run before starting (Task 0) and after finishing (Task 7); record numbers and require zero regressions:

- **Static checks:** `npm run lint` (`eslint ui && prettier --check ui`), `npm run check` (`svelte-check --tsconfig ./tsconfig.json --fail-on-warnings`).
- **Front-end unit tests:** `node --test tests/agent/tabs.test.mjs tests/agent/modals.test.mjs tests/agent/editqueue.test.mjs tests/agent/agentgeom.test.mjs tests/agent/writercheck.test.mjs`.
- **Line-count gate:** Verify every new/refactored file in `ui/src` (including `App.svelte`, `Ribbon.svelte`, `docops.svelte.ts`) is **< 1,000 production lines** (exact target budget below; pre-existing large files `viewer.ts`, `i18n.svelte.ts`, `api.ts`, `textedit.ts`, `app.css` do not grow).
- **Performance benchmark (`edits-bench app`):** Release build (`npx tauri build --no-bundle`) vs base exe, 5 interleaved runs on `corpus/files/real/latin-text-2000p.pdf` — first-page and scroll-sharp medians unchanged.
- **UI scenarios (`node scripts/ui-drive.mjs FILE tests/ui/<scenario>.json OUTDIR`):**
  - Core shell & design: `shell.json`, `design.json` (must report 0 hoverless visible controls across all 5 ribbon tabs!), `ribbon-groups.json`, `a11y.json`.
  - Document types & flows: `docx.json` (extended to assert refusal on Protect/Properties/Clean/Compress/Redact/Compare), `redact.json`, `protect.json`, `document.json`, `sign-cert.json`, `print.json`, `agent.json`, `organize.json`, `writer.json`, `compare.json`, `xfa.json`, `password.json`, `restore.json`, `js-internet.json`, `annotate.json`, `items.json`, `forms.json`, `measure.json`, `a11y-check.json`, `pdfa.json`.
- **Window close test:** `tests/close.ps1`.
- **Agent scenarios (`node scripts/agent-drive.mjs tests/agent/<scenario>.json OUTDIR`):**
  - `documents.json`, `docx.json`, `document.json`, `batch.json`, `reader-typing.json`, `writer.json`, `compare.json`, `print.json`, `sign-cert.json`, `pages.json`, `comment.json`, `content.json`, `forms.json`, `xfa.json`.
- **Agent fuzz:** `node scripts/agent-fuzz.mjs OUTDIR`.

## Global Constraints

- **Speed first (`edits-bench app` parity):** No regression to first-page or scroll-sharp times. Do NOT import `Writer`, `compare.ts`, or `ScaleDialog.svelte` eagerly (keep dynamic `import()` lazy loading).
- **No `:has()` selectors** anywhere in component or global CSS (cost ~15 ms on first page). Mark elements with classes/attributes (`ribbonfit.ts`'s `data-ic`).
- **No animation on document open:** Preserve `class:switched={ribbonSwitched}` on `.ctxbar` so `.panel` animates only after a user switches ribbon tabs, never on initial document open.
- **All ribbon panels stay in the DOM:** Every `.panel[data-tab]` stays mounted with `hidden={ribbon !== id}`, and `.panel[data-tab="comment"]` MUST stay before `.panel[data-tab="insert"]` in DOM order so UI tests find annotation tools first by label.
- **CommandPalette compatibility (`CommandPalette.svelte`):** `.ribbon`, `.rtab[data-tab]`, `.panel[data-tab]`, `button.swatch`, and `header button[title], header button[aria-label]` (with `.tabbar` carrying `role="tablist"`) MUST keep the exact classes, attributes, and DOM ancestry `CommandPalette.collect()` queries.
- **Viewer stays plain DOM:** `ui/src/viewer.ts` remains plain DOM, never converted to Svelte.
- **Tabs stay `$state.raw` with `patchTab`:** Never mutate a `Tab` object in place.
- **Strict < 1,000 production lines per file:** Target line budget for all touched/created files:
  | File | Estimated lines | Role |
  |---|---|---|
  | `ui/src/tabs.ts` | ~95 | `Tab` union (`PdfTab \| DocxTab \| WriterTab`), `Capability`, `can()`, `viewerOf()`, path helpers |
  | `ui/src/modals.ts` | ~45 | Modal counter/registry (`registerModal`, `anyOpen`, `dialogOpen`) |
  | `ui/src/docops.svelte.ts` | ~680 | `$state.raw` tabs, `patchTab`, throwing doc/edit/rewrite/docx/writer/ocr/scripts/compare ops |
  | `ui/src/agent-host.ts` | ~140 | Thin `AgentHost` adapter over `docops` (replaces 190-line literal) |
  | `ui/src/Dialog.svelte` | ~260 | Owns `busy`, throwing `onok`, auto-close, `signed` warning & confirm checkbox, `registerModal` |
  | `ui/src/TitleBar.svelte` | ~320 | Brand, `.tabbar`, QAT (Save/Undo/Redo), `AgentMarker`, Settings, window controls + CSS |
  | `ui/src/Ribbon.svelte` | ~680 | `.ribbon`, `.rtabs`, `.ctxbar` (`use:fitRibbon`), Home/Comment/Insert/Document/View panels + CSS |
  | `ui/src/FormatBar.svelte` | ~200 | Format panel (`ItemBar`, `ParaBar`, `objbar`, `linkbar`) & selected-annotation/tool contextual controls |
  | `ui/src/StatusBar.svelte` | ~290 | PDF/Word and Writer `<footer>` (page input, hints, measure status, OCR progress, layout, zoom) + CSS |
  | `ui/src/StartPage.svelte` | ~310 | Greeting, Open/New/Merge/Pictures cards, Recent files list + CSS |
  | `ui/src/Prompts.svelte` | ~240 | `pwPrompt`, `restoreOffer`, `xfaReplace`, `scriptAsk`, `scriptAlerts`, `noteEdit`, `unsavedPrompt` + CSS |
  | `ui/src/keys.ts` | ~150 | `keyAction`, `appKeyAction`, `handleKey` using `modals.anyOpen()` / `modals.dialogOpen()` |
  | `ui/src/App.svelte` | ~650 | Thin shell composition, dialog open-state wiring, ribbon adapters, `onMount` |
- **i18n:** Reuses existing keys (`docx.readonly`, `csig.breakWarn`, `csig.breakConfirm`, etc.). Any new user-facing string added during implementation must be added to both English and Arabic maps in `ui/src/i18n.svelte.ts`.
- **Never edit `ui/src/icons.ts` or `ui/src/logo.ts` by hand.**

## Review Focus

- **Word-tab refusal completeness:** Opening a `.docx` tab and clicking `Protect…`, `Properties…`, `Remove hidden data…`, `Compress…`, `Apply redactions`, `Compare…`, `Organise pages`, `Flatten…`, `Export…`, `Export data…`, or `Scale` MUST show the `docx.readonly` toast and MUST NOT open a dialog or raise an unhandled Rust `NOT_PDF` error (Task 1 unit test `can_matrix_for_all_tab_kinds`; Task 2 extended `tests/ui/docx.json`; `tests/agent/docx.json`).
- **Signed-file dialog gate (single source of truth):** On a signed PDF, Protect, Remove hidden data, Compress, and Apply redactions all render `.sig-warn` from `Dialog.svelte` alone and keep `[role=dialog] button.primary` (and Protect's "Remove protection") disabled until the confirm checkbox is ticked (`tests/ui/sign-cert.json`). Zero `.sig-warn` rules remain outside `Dialog.svelte`.
- **Dialog error + picker-cancel semantics:** Throwing from `onok` keeps the dialog open and shows `.error[role=alert]` with `busy` cleared; returning `false` (cancelled OS file picker in `SplitDialog`, `MergeDialog`, `NewDocDialog`, `PicturesDialog`, `DataExportDialog`) keeps the dialog open with no error; returning `void`/`true` closes the dialog (`tests/ui/protect.json`, `tests/ui/document.json`, `tests/ui/organize.json`).
- **Modal registry completeness:** Opening ANY dialog or prompt (`SettingsDialog`, `PrintDialog`, `ScaleDialog`, `ProtectDialog`, `CommandPalette`, `pwPrompt`, `noteEdit`, `restoreOffer`, `xfaReplace`, `scriptAsk`, `scriptAlerts`, `unsavedPrompt`) increments `modals` so window shortcuts in `onKey` never leak through — including `ScaleDialog`, which was previously missed; unmounting restores the counter to 0 (Task 4 unit test `modal_registry_nest_and_cleanup`; `tests/ui/a11y.json`, `tests/ui/password.json`, `tests/ui/js-internet.json`).
- **CSS scoping & hover rules across extracted components:** Extracting `TitleBar`, `Ribbon`, `FormatBar`, `StatusBar`, `StartPage`, and `Prompts` must preserve every hover rule (`tests/ui/design.json` `__hoverless()` returns `[]` across all 5 ribbon tabs), `ribbonfit.ts` folding (`tests/ui/ribbon-groups.json` expects exact group/button counts and `fit1`/`fit2`/`fitn` classes), single-line ribbon height (`76` px), and `CommandPalette` command count (`57` non-OCR commands in `tests/ui/ribbon-groups.json`).
- **No `App.svelte` or extracted file > 1,000 lines:** Checked explicitly via PowerShell line-count script in Task 7.

---

### Task 0: Branch and base numbers

- [x] **Step 1:** Branch from Plan 04's landed commit: `git switch -c arch-09-frontend-structure`.
- [x] **Step 2:** Verify clean baseline: `npm run lint; npm run check; node --test tests/agent/editqueue.test.mjs`.
- [x] **Step 3:** Build release exe (`npx tauri build --no-bundle`), copy `target/release/edits.exe` to `$TEMP/arch09base/edits.exe`, and run `edits-bench app` (5 runs on `corpus/files/real/latin-text-2000p.pdf`). Record baseline medians.

---

### Task 1: Discriminated `Tab` union and `can(tab, capability)` (`ui/src/tabs.ts`)

**Files:**
- Create: `ui/src/tabs.ts` (~95 lines, pure TypeScript).
- Create: `tests/agent/tabs.test.mjs` (unit tests for `can()`, `viewerOf()`, `normalizePath()`, `nameOf()`, `samePath()`).
- Modify: `ui/src/agent-util.ts` (`AgentTab` updated to carry `kind: "pdf" | "docx" | "writer"` or remain structurally compatible with `Tab` — note: keeping `kind` on `AgentTab` lets `agent-docs.ts`, `agent-docx.ts`, `agent-writer.ts`, and `agent.ts` switch on `t.kind` instead of `t.docx` / `t.writer`!).
- Modify: `ui/src/agent.ts`, `ui/src/agent-docs.ts`, `ui/src/agent-docx.ts`, `ui/src/agent-writer.ts` (use `tab.kind` and `can(tab, ...)`).

**Interfaces:**
- Produces (`ui/src/tabs.ts`):
  ```ts
  import type { OutlineItem } from "./api";
  import type { Compared } from "./compare";
  import type { Viewer } from "./viewer";
  import type { Writer } from "./writer/writer";

  export interface TabCompare {
    other: string;
    otherPw: string | null;
    side: "old" | "new";
    result: Compared;
    current: number;
  }

  export interface TabXfa {
    original: string;
    copy: string;
    warnings: string[];
  }

  export interface TabOcr {
    run: number;
    done: number;
    total: number;
  }

  export interface TabBase {
    id: number;
    path: string;
    name: string;
    dirty: boolean;
    canUndo: boolean;
    canRedo: boolean;
  }

  export interface PdfTab extends TabBase {
    kind: "pdf";
    viewer: Viewer | null;
    outline: OutlineItem[] | null;
    organize: boolean;
    ocr: TabOcr | null;
    ocrOffered: boolean;
    xfa: TabXfa | null;
    compare: TabCompare | null;
  }

  export interface DocxTab extends TabBase {
    kind: "docx";
    viewer: Viewer | null;
    outline: OutlineItem[] | null;
  }

  export interface WriterTab extends TabBase {
    kind: "writer";
    writer: Writer | null;
  }

  export type Tab = PdfTab | DocxTab | WriterTab;

  export type Capability =
    | "pdfEdit"
    | "pdfDocument"
    | "export"
    | "print"
    | "find"
    | "docxEdit"
    | "writerEdit";

  export function can(tab: Pick<Tab, "kind"> | null | undefined, cap: Capability): boolean;
  export function viewerOfTab(tab: Tab | null | undefined): Viewer | null;
  export function writerOfTab(tab: Tab | null | undefined): Writer | null;
  export const nameOf: (path: string) => string;
  export const baseName: (path: string) => string;
  export const samePath: (a: string, b: string) => boolean;
  export const normalizePath: (p: string, onWindows?: boolean) => string;
  export const isWriterFile: (p: string) => boolean;
  ```
- Consumes: `ui/src/api.ts`, `ui/src/compare.ts`, `ui/src/viewer.ts`, `ui/src/writer/writer.ts` (type-only imports).

- [x] **Step 1: Failing unit tests in `tests/agent/tabs.test.mjs`**
  - `can_matrix_for_all_tab_kinds`:
    - `pdf` → `pdfEdit`, `pdfDocument`, `export`, `print`, `find` = `true`; `docxEdit`, `writerEdit` = `false`.
    - `docx` → `print`, `find`, `docxEdit` = `true`; `pdfEdit`, `pdfDocument`, `export`, `writerEdit` = `false`.
    - `writer` → `writerEdit` = `true`; all other capabilities = `false`.
    - `null` / `undefined` → all `false`.
  - `path_helpers`: `nameOf`, `baseName`, `samePath` (case-insensitive), `normalizePath` (Windows forward-to-back slash), `isWriterFile`.
- [x] **Step 2:** Run `node --test tests/agent/tabs.test.mjs` → FAIL.
- [x] **Step 3:** Implement `ui/src/tabs.ts`. Update `AgentTab` in `ui/src/agent-util.ts` and `agent.ts` / `agent-docs.ts` / `agent-docx.ts` / `agent-writer.ts` to narrow on `kind` and `can(tab, ...)`. Update `ui/src/editqueue.ts`'s `QueueTab` to accept `kind: "pdf" | "docx" | "writer"` (instead of `docx: boolean`).
- [x] **Step 4:** Run `node --test tests/agent/tabs.test.mjs tests/agent/editqueue.test.mjs` → PASS.
- [x] **Step 5:** Commit `"arch-09: add Tab discriminated union and can(tab, capability)"`.

---

### Task 2: `docops.svelte.ts` (throwing operations) and thin ribbon + agent adapters (`ui/src/agent-host.ts`)

**Files:**
- Create: `ui/src/docops.svelte.ts` (~680 lines).
- Create: `ui/src/agent-host.ts` (~140 lines).
- Modify: `ui/src/App.svelte` (replace tab state, 190-line `agentHost` literal, and duplicated open/close/save/edit/rewrite/docx/writer/ocr/scripts/compare logic with calls to `docops` and `agentHostFor(docops)`).
- Modify: `tests/ui/docx.json` (add checks verifying Protect, Properties, Remove hidden data, Compress, Apply redactions, and Compare all refuse on a Word tab with the `docx.readonly` notice and open no dialog).

**Interfaces:**
- Produces (`ui/src/docops.svelte.ts`):
  ```ts
  export interface DocOpsCallbacks {
    /** Called when viewer state refreshes (page, zoom, fit, mode, rtl, nav). */
    onViewerRefresh(tabId: number, v: Viewer): void;
    onSelection(tabId: number, has: boolean): void;
    onAnnotSelect(tabId: number, a: AnnotView | null): void;
    onAnnotOpen(a: AnnotView): void;
    onItemSelection(tabId: number, items: ItemView[]): void;
    onParagraph(tabId: number, p: ParagraphView | null): void;
    onObject(tabId: number, o: { page: number; obj: ObjectView } | null): void;
    onLink(tabId: number, o: { page: number; obj: LinkView } | null): void;
    onMeasure(tabId: number, st: MeasureStatus | null): void;
    onNoScale(tabId: number, page: number): void;
    onCalibrated(tabId: number, page: number, from: number[], to: number[]): void;
    onSnip(v: Viewer, page: number, rect: number[]): void;
    onCertSignBox(tabId: number, page: number, rect: [number, number, number, number]): void;
    onEditTable(page: number, item: ItemView): void;
    onPlace(tabId: number, tool: Tool, page: number, rect: number[]): void;
    onNoText(tabId: number, page: number): void;
    onLostText(text: string): void;
    onRestoreOffer(offer: { tabId: number; name: string; when: number }): void;
    onScriptAsk(ask: { tabId: number; name: string }): void;
    onScriptAlerts(alerts: string[]): void;
    onScriptPrint(): void;
    onNotice(n: Notice | null): void;
    onError(msg: string): void;
    onTabActivated(tab: Tab): void;
    onAllTabsClosed(): void;
    onCompareShown(tabId: number): void;
    onCompareEnded(tabId: number): void;
    /** Current shell settings/state read by viewers and edits. */
    getTool(): Tool;
    getDrawStyle(): { width: number; fill: number[] | null; color: number[] };
    getItemDefaults(): ItemDefaults;
    getAuthor(): string;
    getColors(): { markup: number[]; draw: number[] };
    getOcrOptions(): { options: OcrOptions; skipText: boolean; installed: boolean };
    getScriptsOn(): boolean;
    isBench(): boolean;
    getTransport(): Transport;
    pickPicture(): Promise<string | null>;
    loadFonts(): void;
    /** Sidebar panel hooks for `EditQueue.apply`. */
    refreshPanels(tabId: number, opts: { audit: boolean; rewritten: boolean }): void;
  }

  export class DocOps {
    tabs: Tab[];              // $state.raw<Tab[]>([])
    activeId: number;         // $state(0)
    hosts: Record<number, HTMLDivElement>; // $state({})
    wstatus: WriterStatus | null;          // $state.raw
    readonly active: Tab | null;           // $derived
    readonly viewer: Viewer | null;        // $derived
    readonly writer: Writer | null;        // $derived
    readonly queue: EditQueue;

    constructor(cb: DocOpsCallbacks);
    tab(id: number): Tab | null;
    patchTab<T extends Tab>(id: number, patch: Partial<T>): void;
    /** Checks capability; on Word tab with `ui: true` shows `docx.readonly` notice and returns false. */
    requireCap(tab: Tab | null | undefined, cap: Capability, mode: "ui" | "throw"): boolean;

    // --- Throwing lifecycle operations ---
    openPdf(path: string | null, realPath: string, pw: string | null, xfaWaitMs: number): Promise<{ id: number; v: Viewer }>;
    openDocx(path: string, pw: string | null): Promise<{ id: number; v: Viewer }>;
    openWriter(path: string | null): Promise<{ id: number; w: Writer }>;
    newPdf(path: string, size: number[], pages: number, margins: number[]): Promise<{ id: number; v: Viewer }>;
    activate(id: number): Promise<void>;
    closeTabNow(id: number): void;
    replaceViewer(tabId: number, info: DocInfo): void;

    // --- Throwing queued mutations (all go through `this.queue`) ---
    edit(tabId: number, fn: (doc: number) => Promise<Changed>, opts?: RunOpts & { flags?: Partial<ApplyAnswer> }): Promise<Changed>;
    scriptEdit(tabId: number, fn: (doc: number) => Promise<ScriptChanged>, opts?: RunOpts): Promise<ScriptChanged>;
    batch<T>(tabId: number, run: (step: (op: (doc: number) => Promise<Changed>, flags?: Partial<ApplyAnswer>) => Promise<Changed>) => Promise<T>, opts?: RunOpts): Promise<T>;
    rewrite<R extends Saved>(tabId: number, fn: (doc: number) => Promise<R>, opts?: RunOpts): Promise<R>;
    savePdf(tabId: number, path: string | null, opts?: RunOpts): Promise<Saved>;
    saveCopy(tabId: number, path: string, opts?: RunOpts): Promise<Saved>;
    docxEdit<R>(tabId: number, fn: (doc: number) => Promise<DocxAnswer<R>>, opts?: RunOpts): Promise<DocxAnswer<R>>;
    saveDocx(tabId: number, path: string | null, how: "docx" | "copy" | "pdf", opts?: RunOpts): Promise<DocxSaved>;
    saveWriter(tabId: number, path: string): Promise<void>;
    exportWriter(tabId: number, path: string): Promise<string>;
    undo(tabId: number, opts?: RunOpts): Promise<Changed | DocxAnswer<boolean> | void>;
    redo(tabId: number, opts?: RunOpts): Promise<Changed | DocxAnswer<boolean> | void>;
    setProperties(tabId: number, props: Properties, opts?: RunOpts): Promise<Changed>;
    setScale(tabId: number, pages: number[], spec: ScaleSpec, opts?: RunOpts): Promise<Changed>;
    protect(tabId: number, protection: Protection, path: string | null, allowBreakSignatures: boolean, opts?: RunOpts): Promise<Saved>;
    clean(tabId: number, clean: Clean, path: string | null, allowBreakSignatures: boolean, opts?: RunOpts): Promise<Saved & { cleaned: Cleaned }>;
    compress(tabId: number, level: CompressLevel, path: string | null, allowBreakSignatures: boolean, opts?: RunOpts): Promise<Saved & { compressed: Compressed }>;
    applyRedactions(tabId: number, path: string | null, allowBreakSignatures: boolean, opts?: RunOpts): Promise<Saved & { redacted: Redacted }>;
    signCert(tabId: number, req: SignCertRequest, opts?: RunOpts): Promise<Saved & SignCertResult>;
    startOcr(tabId: number, pages: number[], options: Partial<OcrOptions>, skipText: boolean): Promise<number>;
    stopOcr(tabId: number): void;
    onOcrProgress(p: OcrProgress): void;
    decideScripts(tabId: number, doc: number): Promise<void>;
    allowScripts(tabId: number, yes: boolean): Promise<void>;
    setScriptsOn(on: boolean): void;
    reloadOutline(tabId: number): void;
    compareWith(tabId: number, older: string, pw: string | null): Promise<Compared | null>;
    endCompare(tabId: number): void;
    pickChange(tabId: number, i: number): void;
    swapCompare(tabId: number): Promise<void>;
  }
  ```
- Produces (`ui/src/agent-host.ts`):
  ```ts
  export function agentHostFor(ops: DocOps, shell: {
    author(): string;
    colors(): { markup: number[]; draw: number[] };
    ocrInstalled(): boolean;
  }): AgentHost;
  ```
  - Maps `needsPassword(e)` into `AgentError("the file needs a password: pass `password`" | "wrong password")`.
  - Passes `{ gate, onEditing: "refuse", requireOpen: true }` into `ops.edit`, `ops.batch`, `ops.rewrite`, `ops.savePdf`, `ops.saveCopy`, `ops.docxEdit`, `ops.saveDocx`.
  - Calls `ops.openPdf(realPath, realPath, pw, 0)` (no 400 ms delay for XFA conversion, preserving M25 agent semantics).

- [x] **Step 1:** Create `ui/src/docops.svelte.ts` moving tab state (`tabs`, `activeId`, `hosts`, `wstatus`, `patchTab`) and all throwing document operations out of `App.svelte`. Keep `compare.ts` lazy-loaded (`import("./compare")`) and `writer/writer.ts` lazy-loaded (`import("./writer/writer")`).
- [x] **Step 2:** Create `ui/src/agent-host.ts` replacing the 190-line `agentHost` literal in `App.svelte`.
- [x] **Step 3:** Wire `App.svelte` ribbon handlers through `ops.requireCap(active, ..., "ui")` and `ops.*` — specifically fixing Word-tab refusal on `openProtect`, `openProperties`, `openClean`, `openCompress`, `openRedactAsk`, `openCompare`, `setOrganize`, `ocrOpen`, `flattenAsk`, `openScale`, `signMenu`/`signDialog`, `exportOpen`, `dataExportOpen`.
- [x] **Step 4:** Extend `tests/ui/docx.json` with checks clicking `Protect…`, `Properties…`, `Remove hidden data…`, `Compress…`, `Apply redactions`, and `Compare…` on `hello.docx`: each must show `.toast.notice` containing `"Word document"` and must leave `document.querySelector('.dlg')` null.
- [x] **Step 5:** Run `npm run lint; npm run check; node --test tests/agent/tabs.test.mjs tests/agent/editqueue.test.mjs`.
- [x] **Step 6:** Commit `"arch-09: extract throwing docops.svelte.ts, thin agent-host.ts, and close Word-tab refusal gaps"`.

---

### Task 3: `Dialog.svelte` owns `busy`, throwing `onok` errors, and the signed-file warning

**Files:**
- Modify: `ui/src/Dialog.svelte`.
- Modify (remove duplicated `busy`/`error`/`try-catch`, convert `Promise<string | null>` → throwing `Promise<void>`, remove duplicated `.sig-warn` & `breakOk`):
  - `ui/src/ProtectDialog.svelte`
  - `ui/src/PropertiesDialog.svelte`
  - `ui/src/CleanDialog.svelte`
  - `ui/src/CompressDialog.svelte`
  - `ui/src/SignCertDialog.svelte`
  - `ui/src/CropDialog.svelte`
  - `ui/src/HeaderDialog.svelte`
  - `ui/src/ScaleDialog.svelte`
  - `ui/src/OcrDialog.svelte`
  - `ui/src/SplitDialog.svelte`
  - `ui/src/MergeDialog.svelte`
  - `ui/src/NewDocDialog.svelte`
  - `ui/src/PicturesDialog.svelte`
  - `ui/src/DataExportDialog.svelte`
  - `ui/src/PrintDialog.svelte` (change `onok={() => void submit()}` to `onok={submit}` returning `Promise<boolean>` — returning `false` when cancelled/staying open — so `Dialog`'s `void` auto-close never calls `cancel()` prematurely!)
  - `ui/src/ExportDialog.svelte` (ensure `onok` returns `Promise<boolean>` or `false` while its custom progress/cancel loop owns closing)
  - `ui/src/App.svelte` (inline `redactAsk` `<Dialog signed={dialogSigned} ...>`, delete `.sig-warn` CSS and `redactBreakOk` state, update `applyProtection`/`applyProperties`/`applyClean`/`applyCompress`/`applyCertSign` callbacks to throw directly instead of returning `string | null`).
- Verify untouched-contract dialogs still work seamlessly: `ui/src/SignatureDialog.svelte`, `ui/src/TableDialog.svelte`.

**Interfaces:**
- Produces (`ui/src/Dialog.svelte`):
  ```ts
  export interface DialogExtraCtx {
    busy: boolean;
    breakOk: boolean;
    /** Runs a secondary action (e.g. "Remove protection", "Remove crop") with Dialog's busy/error/auto-close lifecycle. */
    run: (fn: () => void | boolean | Promise<void | boolean>) => Promise<void>;
  }

  interface Props {
    title: string;
    ok: string;
    canOk?: boolean;
    /** External busy flag (e.g. ExportDialog/PrintDialog progress); combined with Dialog's internal `running` state. */
    busy?: boolean;
    /** External validation error (e.g. password mismatch); shown when no submit error is active. */
    error?: string;
    /** When true, renders `.sig-warn` and the confirmation checkbox, gating submit until checked. */
    signed?: boolean;
    /**
     * Primary submit handler. Receives `allowBreakSignatures` (`true` when `signed` is checked).
     * - Resolves `void` or `true`: calls `oncancel()` (closes dialog).
     * - Resolves `false`: stays open with no error (e.g. cancelled OS file picker).
     * - Throws: catches error, displays it in `<p class="error" role="alert">`, clears `busy`, stays open.
     */
    onok: (allowBreakSignatures: boolean) => void | boolean | Promise<void | boolean>;
    oncancel: () => void;
    children: Snippet;
    extra?: Snippet<[DialogExtraCtx]>;
    wide?: boolean;
    xwide?: boolean;
    titleId?: string;
  }
  ```
  - Note on `onok` auto-close: sync dialogs (`TableDialog`, `SignatureDialog`, `flattenAsk`, `saveAuditAsk`) that previously called `onclose()` themselves simply drop their redundant `onclose()` call (or `Dialog` guards against double-close via `let alive = true` cleared in `onDestroy`, so calling `oncancel()` twice is harmless).
  - Note on `ExportDialog` / `PrintDialog`: pass `busy={done >= 0}` and return `false` if their custom cancel/progress loop handles closing, or return `void` to let `Dialog` close on completion.
  - `.sig-warn` styling lives once in `Dialog.svelte`.

- [x] **Step 1:** Update `ui/src/Dialog.svelte` to own `running`, `runError`, `breakOk`, `.sig-warn` markup & CSS, `run(fn)` helper, and `extra` snippet context `{ busy, breakOk, run }`.
- [x] **Step 2:** Migrate the 5 `Promise<string | null>` dialogs (`ProtectDialog`, `PropertiesDialog`, `CleanDialog`, `CompressDialog`, `SignCertDialog`) + `App.svelte`'s `redactAsk` to throwing `onapply` and `<Dialog signed={signed} ...>`. Delete `.sig-warn` from `ProtectDialog`, `CleanDialog`, `CompressDialog`, and `App.svelte`.
- [x] **Step 3:** Migrate the 9 throwing dialogs (`CropDialog`, `HeaderDialog`, `ScaleDialog`, `OcrDialog`, `SplitDialog`, `MergeDialog`, `NewDocDialog`, `PicturesDialog`, `DataExportDialog`) to drop their local `busy`/`error`/`try-catch` wrappers and use `Dialog`'s `onok` / `extra` `run()`.
- [x] **Step 4:** Verify `Select-String -Path ui/src/*.svelte -Pattern 'sig-warn'` matches ONLY `Dialog.svelte`, and `Select-String -Path ui/src/*Dialog.svelte -Pattern 'Promise<string \| null>'` returns 0 matches.
- [x] **Step 5:** Run `npm run lint; npm run check`.
- [x] **Step 6:** Commit `"arch-09: move busy, error handling, and signed-file warning into Dialog.svelte"`.

---

### Task 4: Modal registry (`ui/src/modals.ts`) and keyboard router (`ui/src/keys.ts`)

**Files:**
- Create: `ui/src/modals.ts` (~45 lines, pure TypeScript).
- Create: `tests/agent/modals.test.mjs` (unit tests for `registerModal`, `anyOpen`, `dialogOpen`, nested modals, double-release idempotency).
- Create: `ui/src/keys.ts` (~150 lines: `keyAction`, `appKeyAction`, `handleKey` extracted from `App.svelte:2914-3081`).
- Modify: `ui/src/Dialog.svelte` (`onMount` registers `registerModal("dialog")`).
- Modify: `ui/src/SettingsDialog.svelte` (`onMount` registers `registerModal("dialog")`).
- Modify: `ui/src/CommandPalette.svelte` (`onMount` registers `registerModal("palette")`).
- Modify: `ui/src/App.svelte` (delete the 28-flag check in `onKey` and wire `<svelte:window onkeydown={...} />` to `handleKey` in `keys.ts`; inline prompts register via `Prompts.svelte` in Task 6, or a temporary Svelte action `use:modal` until Task 6 moves them).

**Interfaces:**
- Produces (`ui/src/modals.ts`):
  ```ts
  export type ModalKind = "dialog" | "palette";

  /** Registers an open modal; call the returned function on unmount (idempotent). */
  export function registerModal(kind: ModalKind = "dialog"): () => void;
  /** Svelte action for modal containers that aren't `<Dialog>` (e.g. Prompts overlays). */
  export function modal(node: HTMLElement, kind?: ModalKind): { destroy(): void };
  /** True when any dialog, prompt, or the command palette is open. */
  export function anyOpen(): boolean;
  /** True when a dialog or prompt (other than the command palette) is open. */
  export function dialogOpen(): boolean;
  ```
- Produces (`ui/src/keys.ts`):
  ```ts
  export interface KeyHost {
    viewer: Viewer | null;
    writer: Writer | null;
    organizing: boolean;
    tool: Tool;
    scaleHidden: boolean;
    hasCertDraft: boolean;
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
    cancelScaleDraw(): void;
    cancelCertDraw(): void;
    setTool(t: Tool): void;
    zoomBy(k: number): void;
    focusPageInput(): void;
  }

  export function handleKey(e: KeyboardEvent, h: KeyHost): void;
  ```
  - In `handleKey`:
    - When `!dialogOpen()`: `Ctrl+K` toggles palette; when `!anyOpen()`: `Ctrl+F1` toggles single-line ribbon.
    - When `anyOpen()`: returns immediately (no 28-flag list; `ScaleDialog` is automatically covered when visible, and when `scaleAsk.hidden` is true during calibration draw, `ScaleDialog` is unmounted so `Escape` cleanly cancels `mscale`!).

- [x] **Step 1: Failing unit tests in `tests/agent/modals.test.mjs`**
  - `empty_initially`: `anyOpen() === false`, `dialogOpen() === false`.
  - `palette_vs_dialog`: `registerModal("palette")` makes `anyOpen() === true` and `dialogOpen() === false`; `registerModal("dialog")` makes both `true`.
  - `nested_and_idempotent_release`: opening two dialogs and calling the first release twice decrements only once (`dialogOpen()` stays `true` until the second releases).
- [x] **Step 2:** Run `node --test tests/agent/modals.test.mjs` → FAIL.
- [x] **Step 3:** Implement `ui/src/modals.ts` and `ui/src/keys.ts`. Wire `registerModal` into `Dialog.svelte`, `SettingsDialog.svelte`, `CommandPalette.svelte`, and `use:modal` on the inline prompt overlays in `App.svelte`. Replace `keyAction`/`appKeyAction`/`onKey` in `App.svelte` with `handleKey`.
- [x] **Step 4:** Run `node --test tests/agent/modals.test.mjs` → PASS; `npm run lint; npm run check` → PASS.
- [x] **Step 5:** Commit `"arch-09: replace 28 modal flags in onKey with modal registry and keys.ts"`.

---

### Task 5: Extract `TitleBar.svelte`, `Ribbon.svelte`, and `FormatBar.svelte`

**Files:**
- Create: `ui/src/TitleBar.svelte` (~320 lines: brand, `.tabbar`, QAT Save/Undo/Redo, `AgentMarker`, Settings button, window minimize/maximize/close + scoped CSS from `App.svelte:4925-5125`).
- Create: `ui/src/FormatBar.svelte` (~200 lines: Format panel hosting `ItemBar`, `ParaBar`, `.objbar` for `editObj` and `editLink`, plus the selected-annotation/drawing-tool contextual controls `ctx-kind`, `ctx-width`, `ctx-fill`, `ctx-size`, `ctx-stampWord`, Note/Delete + scoped CSS).
- Create: `ui/src/Ribbon.svelte` (~680 lines: `.ribbon`, `.rtabs`, `.ctxbar` with `use:fitRibbon`, organize-mode bar, Home / Comment / Insert / Document / View panels, `<FormatBar />`, `TOOLS`/`MEASURE_TOOLS`/`ITEM_TOOLS`/`MODES`/`RIBBON_TABS`/`MARKUP_COLORS`/`STAMP_WORDS`, `ribbonKey`, `signMenu` + scoped CSS from `App.svelte:5126-5480`).
- Modify: `ui/src/App.svelte` (replace lines 3284–4094 markup and ~480 lines of CSS with `<TitleBar ... />` and `<Ribbon ... />`).

**Interfaces:**
- Produces (`ui/src/TitleBar.svelte`):
  ```ts
  interface Props {
    tabs: Tab[];
    activeId: number;
    hasDoc: boolean;
    canSave: boolean;
    canUndo: boolean;
    canRedo: boolean;
    maximized: boolean;
    onactivate: (id: number) => void;
    oncloseTab: (id: number) => void;
    onopen: () => void;
    onsave: () => void;
    onundo: () => void;
    onredo: () => void;
    onsettings: () => void;
    onminimize: () => void;
    ontoggleMax: () => void;
    oncloseWin: () => void;
  }
  ```
- Produces (`ui/src/Ribbon.svelte`):
  ```ts
  export type RibbonTab = "home" | "insert" | "comment" | "view" | "document" | "format";

  interface Props {
    viewer: Viewer;
    active: Tab;
    ribbon: RibbonTab;
    onribbon: (r: RibbonTab) => void;
    ribbonSingle: boolean;
    ontoggleRibbon: () => void;
    onpalette: () => void;
    sidebarOpen: boolean;
    ontoggleSidebar: () => void;
    tool: Tool;
    onsetTool: (t: Tool) => void;
    hasSel: boolean;
    markupColor: number[];
    drawColor: number[];
    drawWidth: number;
    drawFill: boolean;
    textSize: number;
    stampWord: string;
    onstampWord: (w: string) => void;
    selAnnot: AnnotView | null;
    selItems: ItemView[];
    editPara: ParagraphView | null;
    editObj: { page: number; obj: ObjectView } | null;
    editLink: { page: number; obj: LinkView } | null;
    fonts: [string, boolean][];
    fit: FitMode;
    mode: ViewMode;
    rtl: boolean;
    canBack: boolean;
    canForward: boolean;
    ocrInstalled: boolean;
    signatures: string[];
    // Actions
    onsetOrganize: (on: boolean, page?: number) => void;
    onfind: () => void;
    onpickColor: (rgb: number[]) => void;
    onmarkup: (k: MarkupKind) => void;
    onocr: () => void;
    onprint: () => void;
    onsave: () => void;
    onscale: () => void;
    onchooseSig: (png: string) => void;
    onforgetSig: (png: string) => void;
    onnewSig: () => void;
    onflatten: () => void;
    onprotect: () => void;
    oncertSign: () => void;
    onsignaturesPanel: () => void;
    onredactApply: () => void;
    onaudit: () => void;
    onproperties: () => void;
    onclean: () => void;
    oncompress: () => void;
    oncompare: () => void;
    onpdfa: () => void;
    ona11y: () => void;
    onexport: () => void;
    ondataExport: () => void;
    onimportData: () => void;
    onpickWidth: (w: number) => void;
    ontoggleFill: () => void;
    onpickTextSize: (sz: number) => void;
    oneditNote: (a: AnnotView) => void;
    ondeleteAnnot: () => void;
    onitemStyle: (st: Partial<TextStyle>) => void;
    oneditTable: (it: ItemView) => void;
    onreplaceObject: () => void;
    onretargetLink: (target: EditTarget) => void;
  }
  ```
- Critical DOM & CSS invariants preserved:
  - `.panel[data-tab="comment"]` MUST precede `.panel[data-tab="insert"]`.
  - Every panel stays mounted with `hidden={ribbon !== id}`.
  - `.ctxbar` keeps `use:fitRibbon` and `class:switched={ribbonSwitched}` (no animation on document open!).
  - No `:has()` selectors anywhere.
  - Hover rules on `.ctxbar :global(button:not(.primary):not(.swatch)):hover:not(:disabled)` and `select:hover` apply to `FormatBar` buttons too (verified by `tests/ui/design.json` `__hoverless()`).
  - Exact group & button counts on Home (4 groups, 19 non-OCR buttons), Comment (5 groups in DOM — wait: `ribbon-groups.json` checks `[4, true, 13]` or exact current count — DO NOT change a single group or button!).

- [x] **Step 1:** Create `ui/src/TitleBar.svelte`, `ui/src/FormatBar.svelte`, and `ui/src/Ribbon.svelte`.
- [x] **Step 2:** Wire them into `<header>` in `ui/src/App.svelte`, removing the extracted markup, constants, `ribbonKey`, `signMenu`, and CSS.
- [x] **Step 3:** Verify line counts of `TitleBar.svelte`, `Ribbon.svelte`, `FormatBar.svelte` are all well under 1,000 lines.
- [x] **Step 4:** Run `npm run lint; npm run check`.
- [x] **Step 5:** Commit `"arch-09: extract TitleBar.svelte, Ribbon.svelte, and FormatBar.svelte"`.

---

### Task 6: Extract `StatusBar.svelte`, `StartPage.svelte`, and `Prompts.svelte`

**Files:**
- Create: `ui/src/StatusBar.svelte` (~290 lines: PDF/Word `<footer>` + Writer `<footer>`, zoom slider log scale helpers `zoomToSlider`/`sliderToZoom`, page input `#page-input`, tool hints, `measureStatus`, OCR progress bar + scoped CSS from `App.svelte:5500-5590`).
- Create: `ui/src/StartPage.svelte` (~310 lines: greeting, Open/Write/New/Merge/Pictures cards, Recent files list with `describeRecent` + scoped CSS from `App.svelte:5740-5964`).
- Create: `ui/src/Prompts.svelte` (~240 lines: `pwPrompt`, `restoreOffer`, `xfaReplace`, `scriptAsk`, `scriptAlerts`, `noteEdit`, `unsavedPrompt` — each mounted with `use:modal("dialog")` and proper `role="dialog"` / `role="alertdialog"` + `aria-modal="true"` while keeping exact selectors `form.password`, `#restore-title`, `#xfa-title`, `.xfa-replace`, `.xfa-cancel`, `#scripts-title`, `.scripts-run`, `.scripts-dont`, `.script-alert`, `#unsaved-title` + scoped CSS `.overlay`, `.password`, `.actions`, `textarea`).
- Modify: `ui/src/App.svelte` (replace markup & CSS with `<StartPage />`, `<Prompts />`, `<StatusBar />`).

**Interfaces:**
- Produces (`ui/src/StatusBar.svelte`):
  ```ts
  interface Props {
    viewer: Viewer | null;
    writer: Writer | null;
    wstatus: WriterStatus | null;
    dirty: boolean;
    ocr: TabOcr | null;
    page: number;
    pageInput: string;
    editingPage: boolean;
    zoomPct: number;
    mode: ViewMode;
    tool: Tool;
    selAnnot: AnnotView | null;
    measureStatus: MeasureStatus | null;
    onpageInput: (v: string) => void;
    oneditingPage: (on: boolean) => void;
    ongoToTyped: () => void;
    onopenScale: (page: number) => void;
    onstopOcr: () => void;
    onsetMode: (m: ViewMode) => void;
    onzoomBy: (k: number) => void;
    onsetZoomPct: (pct: number) => void;
    onfitWidth: () => void;
  }
  ```
- Produces (`ui/src/StartPage.svelte`):
  ```ts
  interface Props {
    recent: RecentEntry[];
    onopenDialog: () => void;
    onopenPath: (path: string) => void;
    onforget: (path: string) => void;
    onnewWriter: () => void;
    onnewPdf: () => void;
    onmerge: () => void;
    onpictures: () => void;
  }
  ```
- Produces (`ui/src/Prompts.svelte`):
  ```ts
  export type NoteEdit = {
    a?: AnnotView;
    create?: { kind: "note" | "freetext"; page: number; rect: number[] };
    marks?: { page: number; rects: number[][] }[];
    text: string;
  };

  interface Props {
    pwPrompt: { path: string | null; wrong: boolean; then?: (pw: string) => void } | null;
    initialPath: string | null;
    onsubmitPw: (pw: string) => void;
    oncancelPw: () => void;
    restoreOffer: { tabId: number; name: string; when: number } | null;
    onanswerRestore: (keep: boolean) => void;
    xfaReplace: { name: string; resolve: (yes: boolean) => void } | null;
    onclearXfaReplace: () => void;
    scriptAsk: { tabId: number; name: string } | null;
    onanswerScripts: (tabId: number, yes: boolean) => void;
    scriptAlerts: string[];
    ondismissAlert: () => void;
    noteEdit: NoteEdit | null;
    onsaveNote: (n: NoteEdit) => void;
    oncancelNote: () => void;
    unsavedPrompt: { tab: Tab; resolve: (r: "save" | "discard" | "cancel") => void } | null;
    onanswerUnsaved: (r: "save" | "discard" | "cancel") => void;
  }
  ```

- [x] **Step 1:** Create `ui/src/StatusBar.svelte`, `ui/src/StartPage.svelte`, and `ui/src/Prompts.svelte`. Ensure every button inside them has hover styles (inheriting global `:where(button:hover)` or scoped `:hover`, never broken by specificity) and zero `:has()` selectors.
- [x] **Step 2:** Wire `<StartPage />`, `<Prompts />`, and `<StatusBar />` into `ui/src/App.svelte`, removing extracted markup, helpers (`greeting`, `zoomToSlider`, `sliderToZoom`, `describeRecent`, `password`/`pwField` local state), and CSS.
- [x] **Step 3:** Run line-count check across all files created/modified in Plan 09 — confirm `App.svelte` and every other extracted file is **< 1,000 production lines** (if any file exceeds 950 lines, trim/split cleanly now).
- [x] **Step 4:** Run `npm run lint; npm run check`.
- [x] **Step 5:** Commit `"arch-09: extract StatusBar.svelte, StartPage.svelte, and Prompts.svelte"`.

---

### Task 7: Final polish, line-count audit, full test suite, and `edits-bench app` parity

**Files:**
- Verify only (fix any selector, hover rule, or lint issue discovered during testing).

- [x] **Step 1: Verify production line counts and CSS invariants**
  ```powershell
  Get-ChildItem ui/src -File | ForEach-Object { [pscustomobject]@{ Name = $_.Name; Lines = (Get-Content $_.FullName | Measure-Object -Line).Lines } } | Sort-Object Lines -Descending | Format-Table -AutoSize
  Select-String -Path ui/src/*.svelte, ui/src/*.css -Pattern ':has\('
  ```
  - Assert `App.svelte`, `Ribbon.svelte`, `FormatBar.svelte`, `TitleBar.svelte`, `StatusBar.svelte`, `StartPage.svelte`, `Prompts.svelte`, `docops.svelte.ts`, `agent-host.ts`, `tabs.ts`, `modals.ts`, `keys.ts`, `Dialog.svelte` are all **< 1,000 lines**.
  - Assert `:has(` has **0 matches**.
- [x] **Step 2:** Run `npm run lint; npm run check; node --test tests/agent/tabs.test.mjs tests/agent/modals.test.mjs tests/agent/editqueue.test.mjs tests/agent/agentgeom.test.mjs tests/agent/writercheck.test.mjs`.
- [x] **Step 3:** Build release exe (`npx tauri build --no-bundle`).
- [x] **Step 4:** Run UI scenarios (`node scripts/ui-drive.mjs`):
  - `shell.json`, `design.json` (confirm `hoverless` is `[]` on doc and across all 5 ribbon tabs!), `ribbon-groups.json` (confirm exact group/button counts, folding tiers, and 57 palette items), `a11y.json`.
  - `docx.json` (including the 6 newly guarded Document-tab actions!), `redact.json`, `protect.json`, `document.json`, `sign-cert.json`, `print.json`, `agent.json`, `organize.json`, `writer.json`, `compare.json`, `xfa.json`, `password.json`, `restore.json`, `js-internet.json`, `annotate.json`, `items.json`, `forms.json`, `measure.json`, `a11y-check.json`, `pdfa.json`.
- [x] **Step 5:** Run `tests/close.ps1`.
- [x] **Step 6:** Run Agent scenarios (`node scripts/agent-drive.mjs`):
  - `documents.json`, `docx.json`, `document.json`, `batch.json`, `reader-typing.json`, `writer.json`, `compare.json`, `print.json`, `sign-cert.json`, `pages.json`, `comment.json`, `content.json`, `forms.json`, `xfa.json`.
  - Run `node scripts/agent-fuzz.mjs $TEMP/arch09-fuzz` → 0 hangs, every tool answers.
- [x] **Step 7:** Run `edits-bench app` (5 interleaved runs on `corpus/files/real/latin-text-2000p.pdf` against `$TEMP/arch09base/edits.exe`). Verify first-page and scroll-sharp medians show no regression.
- [x] **Step 8:** Run full workspace check: `cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo deny check licenses; npm run lint; npm run check`.
- [x] **Step 9:** Commit any verification fixes and record benchmark results.
