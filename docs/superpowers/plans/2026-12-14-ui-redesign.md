# Interface redesign (Paper) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Restyle the edits shell as "Paper" (light) and "Graphite" (dark), set it in IBM Plex Sans Arabic, and replace the Kubai icons with our own set.

**Architecture:** Token-driven restyle (spec approach 1). The colour tokens in `ui/src/app.css` change value, and the shell's CSS in `App.svelte`, `Sidebar.svelte` and the bars follows. The title bar's quick tray moves after the tabs. `scripts/gen-icons.mjs` draws the icons itself and writes `ui/src/icons.ts` with the same interface.

**Tech Stack:** Svelte 5, plain CSS custom properties, Node generator script, Tauri 2 / WebView2.

**Spec:** docs/superpowers/specs/2026-12-14-ui-redesign-design.md

## Global Constraints

- Every icon name in today's `ui/src/icons.ts` keeps existing; `ICON_NAMES`, `iconBody(name)`, `iconSvg(name, size)` keep their signatures.
- Icons: 24 grid, stroke 1.75, `stroke-linecap="square"`, `stroke-linejoin="miter"`, `currentColor`; accents only coral `var(--brand-cursor)` (cursor/caret) and `var(--hl-stroke)` (highlighter). No masks, no `url(#`, ASCII only.
- Colours only through CSS variables; no `:has()`; nothing animates while a document opens.
- Command names, `data-tab` panels and button order unchanged (UI tests and the palette depend on them).
- `edits-bench app --exe EXE --runs 5 corpus/files/synthetic/latin-text-2000p.pdf`: no regression against the M16 build (`../m16-compare/target/release/edits-base.exe`), interleaved sets.

## Review Focus

- Arabic interface (`dir="rtl"`): the coral tab cursor and the segmented sidebar switch must sit on the leading edge.
- Disabled buttons in both themes must stay legible but plainly off.
- High zoom of icons at 14 px (tab close, small bars): square ends must not blur into blobs.
- `ribbon-single` mode and folded ribbon labels (ribbonfit) with the new spacing.
- Writer and Word tabs: their own bars use the same tokens and must not keep the old greys.

---

### Task 1: Our own icon set

**Files:** Modify `scripts/gen-icons.mjs`; regenerate `ui/src/icons.ts`; Create `scripts/icon-sheet.html` (generated, committed for review).

- [ ] Step 1: Replace the Kubai import and TABLE with an own table `DRAW: Record<name, body>` covering every current name; the generator throws when a name from the previous set is missing (list kept in the script), and on masks, `url(#` or non-ASCII.
- [ ] Step 2: Run `node scripts/gen-icons.mjs`. Expected: `98 icons written`, plus the sheet.
- [ ] Step 3: Look at the sheet (both themes, 16/20/24 px); fix any icon that reads badly.
- [ ] Step 4: `npm run lint; npm run check`. Expected: pass. Commit.

### Task 2: Font and tokens

**Files:** Create `ui/src/fonts/` (Plex Regular and Bold, WOFF2 if smaller); Modify `ui/src/app.css`.

- [ ] Step 1: `@font-face` for "IBM Plex Sans Arabic" 400/700 from bundled files; `:root` font-family Plex, then Segoe UI.
- [ ] Step 2: Light and dark token values from the spec table; remaining tokens moved onto the same base; `--title-bg` flat.
- [ ] Step 3: Release build, `edits-bench app` interleaved against the baseline; choose `font-display` by the numbers. Commit.

### Task 3: Title bar

**Files:** Modify `ui/src/App.svelte` (markup order and styles), `ui/src/i18n.svelte.ts` if a label is added.

- [ ] Step 1: Brand with the word always; tabs as chips with type badge, name without extension, accent dot, coral leading cursor on the active one; quick tray after the tabs; flat bar.
- [ ] Step 2: `node scripts/ui-drive.mjs … tests/ui/design.json`. Expected: pass, hoverless `[]`. Commit.

### Task 4: Ribbon, sidebar, status bar, overlays

**Files:** Modify `ui/src/App.svelte`, `ui/src/Sidebar.svelte`, `ui/src/SelectionBar.svelte`, `ui/src/Dialog.svelte`, `ui/src/app.css`.

- [ ] Step 1: Ribbon tabs underlined; palette button as a search field with a key cap; chosen tool soft accent.
- [ ] Step 2: Sidebar segmented switch; thumbnail ring and page pill.
- [ ] Step 3: Status bar page box, view buttons, zoom slider knob.
- [ ] Step 4: Selection bar, menus, dialogs, paragraph editor outline.
- [ ] Step 5: UI scenarios `design`, `textedit`, `compare`, `organize`, `items`, `forms`, `agent`. Expected: all pass. Commit.

### Task 5: Checks and docs

- [ ] Step 1: Screenshots of both themes, English and Arabic, compared with the prototype.
- [ ] Step 2: `edits-bench app` final interleaved sets; numbers in docs/milestones.md under a "Paper" entry.
- [ ] Step 3: CLAUDE.md icon note (own set, no Kubai) and docs/brand.md interface section. Commit.
