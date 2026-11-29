# edits: Fixes, missing features and design polish

Based on [milestones.md](milestones.md) as of 2026-11-29 (release 0.8). Tick boxes as items land. Sizes as in milestones.md: **S** about 1 week, **M** 2 to 3 weeks, **L** 4 to 6 weeks, **XL** 8 weeks or more.

---

## 0. English-only interface

Decision (owner, 2026-11-29): the interface is English only. This is about the app's own text and layout, not about documents: Arabic support in PDFs (text selection, search, shaping, OCR, Arabic text editing, Arabic fonts, right-to-left two-page view, Arabic-Indic digits in page numbers, Arabic input in form fields, Arabic in the writer) stays.

- [ ] Remove the Arabic interface language: translation files, the language setting, and the language switch in Settings *(S)*
- [ ] Remove the mirrored right-to-left interface layout and its CSS and code paths; the interface is always left to right *(S)*
- [ ] Installer: English only (remove the Arabic NSIS language) *(S)*
- [ ] Release notes, About, and any other interface text in English only *(S)*
- [ ] Keep Arabic in documents working: Arabic word stamps, Arabic search options, and the UI scenarios that type Arabic into pages and fields still pass *(S)*
- [ ] Record the decision in the PRD and update milestones.md (M1.5 "English and Arabic interface") *(S)*

## 1. Fix first (open items from earlier milestones)

- [ ] Create the public GitHub repository so CI runs for the first time (M0); fix whatever fails *(S)*
- [ ] Open files saved by 0.7 (text, objects, links, bookmarks) in Chrome, Edge and Acrobat Reader (milestone rule) *(S)*
- [ ] Open files saved by 0.8 (Arabic text edits, scanned-line corrections) in Chrome, Edge and Acrobat Reader *(S)*
- [ ] Memory: 236–568 MB above idle against a 200 MB target since M0. Either a plan to meet it (WebView2 GPU process, tile budget) or a new target recorded in the PRD *(M)*
- [ ] Benchmarks on a real reference-class laptop (4 cores, 8 GB), not an affinity mask (M1.4) *(S)*
- [ ] Heavy pages still slow: 107 MB Arabic textbook (page sharp 189 ms, zoom 133 ms), vector-heavy-5p (first page 730 ms) (M1.4) *(M)*
- [ ] Page labels are dropped when pages move (M3): keep and renumber them *(S)*
- [ ] Owner check: a searchable OCR'd PDF in Acrobat Reader and Chrome (M5) *(S)*
- [ ] OCR speed on the reference machine (M5) *(S)*
- [ ] Real-world test corpus still incomplete (M0); add Egyptian government and bank forms (M4) *(S)*
- [ ] Thumbnails shown unrotated when the view is rotated (M1.2) *(S)*

## 2. Missing features

### Big gaps

- [ ] Certificate-based digital signatures (PAdES): sign with a certificate, and show whether signatures in incoming files are valid *(L)*
- [ ] Form creation: add text fields, checkboxes, radio buttons, dropdowns and signature fields; detect fields on flat forms automatically *(L)*
- [ ] English and Latin OCR, and mixed Arabic and English pages (M5 covers Arabic, Persian and Urdu only) *(L)*
- [ ] Export PDF to Word (.docx) *(XL)*
- [ ] Find and replace in edit mode and in the writer *(M)*
- [ ] Spell check, Arabic and English (Hunspell dictionaries) *(M)*
- [ ] Compare two PDFs: side by side, differences highlighted *(L)*

### Reader and Windows shell

- [ ] Explorer thumbnail provider and preview-pane handler for PDFs *(M)*
- [ ] Taskbar jump list with recent files *(S)*
- [ ] Restore open tabs on start; drag a tab out to its own window *(S)*
- [ ] Full-screen reading mode and presentation mode *(S)*
- [ ] Page colour modes: dark, sepia, high contrast (pages, not only the interface) *(S)*
- [ ] Magnifier and marquee zoom *(S)*
- [ ] Attachments panel (embedded files) and layers panel (optional content) *(M)*
- [ ] Pen and touch: pinch zoom, touch scrolling, Windows Ink pen pressure for freehand *(M)*
- [ ] Read aloud with Windows voices, Arabic included *(M)*

### Annotate and review

- [ ] Comment replies and status (accepted, rejected, done); author name in settings *(M)*
- [ ] Filter comments by type, author and colour *(S)*
- [ ] Export a comment summary; import and export FDF and XFDF *(M)*
- [ ] Cloud, polygon and callout shapes *(S)*
- [ ] Eraser for ink *(S)*
- [ ] Copy and paste annotations between pages and documents *(S)*

### Scans

- [ ] Scan from a scanner (WIA) straight into a PDF *(M)*
- [ ] Scan cleanup: deskew, despeckle, auto-crop, remove dark borders *(M)*

### Writer

- [ ] Footnotes *(M)*
- [ ] Table of contents *(S)*
- [ ] Crash recovery for documents being written *(S)*
- [ ] Templates (report, letter, CV, invoice) *(S)*
- [ ] Import from .docx and Markdown *(L)*

### Everyday pro features

- [ ] Batch actions on a folder: OCR, compress, watermark, convert *(M)*
- [ ] "Print to edits" virtual printer *(M)*
- [ ] PDF/A conversion and validation *(M)*
- [ ] Redaction by pattern (phone numbers, national ID numbers, emails), together with M10 redaction *(S)*
- [ ] Customisable keyboard shortcuts *(S)*

## 3. Design polish

Screenshots of the current interface are still needed for a specific review; the items below are general.

### Structure

- [x] Command palette (Ctrl K): every command and setting searchable by name *(M)* *(`CommandPalette.svelte`: reads the ribbon and title-bar buttons on screen and presses the chosen one after showing its tab; theme, language, ribbon and tips as extra commands)*
- [x] Floating toolbar on text selection: highlight, copy, comment, edit text *(S)* *(`SelectionBar.svelte`; Comment is a highlight with the words as its contents; shown after the drag ends, follows scrolling)*
- [x] Collapsible ribbon with a single-line mode, like Office's simplified ribbon *(S)* *(Ctrl+F1, double-click a tab, or the button by Commands; icons only, 130 to 86 px; kept in settings)*
- [x] Toasts instead of dialogs for confirmations that need no decision *(S)* *(notices go after 6 s, 10 s with Show file, wait while pointed at or focused; work in progress stays)*
- [x] Real empty states (no file, no comments, no bookmarks, no search results) *(S)* *(`EmptyState.svelte`; search names the options that may hide matches)*
- [x] First-run tour or tips for the main tools *(S)* *(`TipsCard.svelte`: six tips in a corner card, never modal, never in bench mode; back from the palette)*

### Look (Fluent)

- [ ] ~~Mica window backdrop (Tauri window effects)~~ *(S)* *(tried and dropped: the look was not wanted. The window is opaque again: `transparent` showed the desktop at start-up and only hid a first-page cost that came from `:has()` selectors, now replaced)*
- [x] One icon set across the whole interface: use the kubai icons skill to choose and add the icons; replace every existing icon so ribbon, toolbars, panels, menus and the start page match *(S)* *(Kubai line icons, two-tone, stroke 2, made into `ui/src/icons.ts` by `scripts/gen-icons.mjs`; drawn without the kit's masks, which cost about 20 ms to the first page and 30 MB. `edits-bench app`: first page 587 ms, as 0.9.0)*
- [x] Spacing on a 4 px grid; corner rounding 4 px for controls, 8 px for panels and dialogs *(S)* *(`--r-control`, `--r-panel`)*
- [x] Short, consistent motion: 150–250 ms, one easing curve, respecting Windows "reduce animations" *(S)* *(`--dur-fast`, `--dur`, `--dur-slow`, `--ease`; `prefers-reduced-motion` stops them)*
- [x] Clear focus rings for keyboard use, hover and pressed states on every control *(S)* *(global focus ring and pressed veil in `app.css`; `tests/ui/design.json` lists visible controls with no hover rule: none)*
- [x] Cursor shows the active tool *(S)* *(`cursors.ts`: crosshair with the tool's icon)*
- [x] Page area: consistent page shadow, gutter and canvas colour in light and dark themes *(S)* *(`--canvas`, `--page-elev`; 12 px gaps in viewer, page grid and writer)*
