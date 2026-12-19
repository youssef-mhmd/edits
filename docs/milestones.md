# edits: Milestones

Requirements: [PRD.md](PRD.md). Work on the current milestone only, and tick boxes as items land.

Rules for every milestone:
- It ends with an installable Windows build that can be used for real work.
- The benchmark suite (PRD section 7) passes. A speed regression blocks the milestone.
- The test corpus opens without crashes, and files saved by edits open in Chrome, Edge and Acrobat Reader.

Sizes are rough: **S** about 1 week, **M** 2 to 3 weeks, **L** 4 to 6 weeks, **XL** 8 weeks or more, for one person working with Claude Code.

| # | Milestone | Size | Release |
|---|---|---|---|
| M0 | Foundation and speed spike | S | none |
| M1 | Reader (M1.1 to M1.5) | L | 0.1 |
| M2 | Annotate and mark up | M | 0.2 |
| M3 | Organize pages | M | 0.3 |
| M4 | Forms and signing | M | 0.4 |
| M5 | OCR and PDFs from scans | L | 0.5 |
| M6 | Blank canvas editor | M | 0.6 |
| M7 | Edit existing content | XL | 0.7 |
| M8 | Arabic text editing | L | 0.8 |
| M9 | Document writer | XL | 0.9 |
| M10 | Protect, clean, export, release | M | 1.0 |

---

## M0: Foundation and speed spike

Goal: prove the architecture reaches the speed targets before building features.

- [x] Git repository, Cargo workspace, Tauri 2 app, Svelte 5 + Vite front end, CLAUDE.md
- Open items moved to [old-miles.md](old-miles.md).
- [x] PDFium bundled and loaded through `pdfium-render`
- [x] Prototype: open a PDF, render tiles on a backend thread, show them in the WebView with scroll and zoom
- [x] Tile transfer through a custom URL protocol; measure against PRD section 7 *(plus IPC and WebView2 shared buffers; see m0-results.md)*
- [x] Render queue with priorities and cancellation
- [x] `edits-bench`: automated start, open, scroll, zoom measurements
- [x] Check `lopdf` for encryption, cleanup and object-level edits on the corpus
- [x] **Decision recorded in the PRD:** WebView tiles, or native GPU surface for the page area *(WebView tiles through WebView2 shared buffers)*

Done when: the prototype meets the start, open, scroll and zoom targets on the corpus, or the fallback is chosen and meets them.

Status 2026-11-26: open, scroll and zoom targets pass. Cold start (470 ms vs 400) and memory (350–380 MB vs 200) do not; both are WebView2 baseline costs (PRD open questions 5 and 6). Results: [m0-results.md](m0-results.md).

## M1: Reader (release 0.1)

Split into five parts. Each part ends with an installable build that is better than the last; release 0.1 ships at the end of M1.5.

Done when: it can replace the current default PDF reader for daily use, and all PRD section 7 reader targets pass.

### M1.1: Open and view (S)

- [x] Open by dialog, drag and drop, command line, and `.pdf` file association *(offered in "Open with" and Default apps; never takes over the user's default)*
- [x] Continuous, single-page and two-page views; fit width, fit page, custom zoom; rotate view *(two-page view has a right-to-left option for Arabic books)*
- [x] Go to page; keyboard navigation (Page Up/Down, Home/End)
- [x] Two-level cache: low-resolution previews and sharp tiles, bounded by memory *(previews for the whole document, filled in the background and kept as WebP; PDFium's own caches bounded by reopening the document over a memory limit)*
- [x] Password-protected files
- [x] Per-page error display for damaged files; no crash on any corpus file *(synthetic corpus; real-world files come in M1.4)*

Notes: a second double-click opens a second window until tabs arrive in M1.2. Jumping far into a long document before its previews are filled in shows the page blank for about 40 ms; afterwards about one frame.

### M1.2: Navigate (M)

- [x] Thumbnails panel, bookmarks panel *(F4; thumbnails reuse the background previews; bookmark tree marks the current section)*
- [x] Links, internal and web *(web links: http, https and mailto only, opened in the default browser; Back and Forward with Alt ← / Alt →)*
- [x] Tabs; a second launch opens its file as a tab in the running window
- [x] Recent files, restore last position *(page, position on the page, zoom, layout and rotation)*

Notes: thumbnails are shown unrotated when the view is rotated.

### M1.3: Text (M)

- [x] Text selection and copy, correct for right-to-left text *(drag, double-click word, triple-click line, Ctrl A page, Ctrl C; reading order rebuilt from glyph positions because PDFium's order reverses many Arabic words)*
- [x] Search with highlighted matches; Arabic normalization options *(Ctrl F, F3; diacritics and tatweel, letter variants and Arabic-Indic digits, case, whole words; results stream in from the current page)*
- [x] Background text index *(starts 1.5 s after opening, two pages per job at the lowest priority)*

Notes:
- Known limits of the reading-order rebuild, for M8: fully vowelled text from some producers (Chrome) can get spaces inside words; a number written as one left-to-right unit inside Arabic (a phone number with spaces) comes out with its groups reversed, because the PDF does not record the grouping; a lam-alef with tanween from Chrome can split. Regression check: `edits-bench text-check` against `tests/text`.
- Search: with the index built, 2,000 dense pages search in about 1 s (first result 4 ms). Before the index is built, text extraction costs about 3.6 ms per dense page, mostly in PDFium, so a cold search of 500 dense pages takes about 2 s; render worker processes (M1.4) would let indexing run in parallel.
- Benchmarks during M1.3 were noisy (the M1.2 build measured slower than before on the same day); rerun on a quiet machine in M1.4.

### M1.4: Speed and memory (S)

- [x] Heavy pages: render worker processes in parallel, progressive rendering that can be cancelled, larger tiles for slow pages *(up to three workers for pages over 40 ms; a render no longer wanted is stopped by ending its worker, since PDFium's pause-based progressive API needs unsafe FFI; 1024 px tiles for slow pages)*
- Open items moved to [old-miles.md](old-miles.md).
- [x] Real-world files in the corpus; no crash on any of them *(28 files, 104 damaged copies; 149 files with the synthetic ones, none crashes or hangs)*

Notes: results and what was tried in [m1-results.md](m1-results.md). Still failing: memory; heavy pages (the real 107 MB Arabic textbook: page sharp 189 ms, zoom 133 ms; vector-heavy-5p: first page 730 ms, page sharp 132 ms); on 4 cores, cold start 557 ms and opening a 10 MB file 666 ms.

### M1.5: Shell and release 0.1 (M)

- [x] Print *(Ctrl P: all, current page or a range, 150 or 300 dpi, then the WebView2 print dialog)*
- [x] Light and dark theme; settings *(theme follows Windows by default; Ctrl ,)*
- [x] English and Arabic interface with mirrored layout *(page view keeps left-to-right geometry)*
- [x] Windows installer and auto-update *(signed NSIS installer, 6.4 MB, English and Arabic; updater reads latest.json from GitHub releases. The update itself is first exercised when 0.2 is published)*
- [x] Release 0.1 *(published 2026-11-27: https://github.com/youssef-mhmd/edits/releases/tag/v0.1.0; notes in [release-notes.md](release-notes.md))*

Notes: M1 ships with the open M1.4 items above (memory over target, heavy pages, reference machine); the owner chose to release and continue with M2.

## M2: Annotate and mark up (release 0.2)

- [x] Command history with undo and redo (used by every later milestone) *(`edits-edit`; Ctrl Z, Ctrl Y)*
- [x] Save, Save As, incremental save, safe write through a temporary file *(Ctrl S, Ctrl Shift S; changes are appended to the original bytes; encrypted files are rewritten whole by PDFium; asks before closing a tab or the window with unsaved changes)*
- [x] Autosave recovery file *(written after every change; reopening after a crash offers to restore, only if the file is unchanged)*
- [x] Highlight, underline, strikethrough, squiggly *(from the text selection, five colours, with appearance streams)*
- [x] Freehand, line, arrow, rectangle, ellipse *(pen, line, arrow, rectangle, ellipse tools; colour, width, fill)*
- [x] Sticky notes and text boxes, with Arabic shaping (`edits-text`: rustybuzz, bidi, font embedding and subsetting) *(IBM Plex Sans Arabic, OFL; subset embedded with ToUnicode; double-click to edit)*
- [x] Stamps and images *(word stamps in Arabic and English; JPEG and PNG pictures, PNG transparency kept)*
- [x] Select, move, resize, restyle, delete; annotation list panel *(click to select, drag to move, handles to resize, Delete; colour, width, fill, note; Comments tab in the side panel)*
- [x] Annotations made in other apps display and can be edited *(moved, resized, deleted and given notes keeping their own look; recoloured when edits can draw the kind; links and form fields are left alone)*

Done when: annotations saved by edits show correctly in Chrome, Edge and Acrobat Reader, and saving takes ≤ 200 ms.

Notes so far:
- Design: edits reads files with its own lazy reader (`edits-bench pdf-check`: all 73 intact corpus files match PDFium) and writes incremental updates itself; PDFium shows file + update, so the screen is what will be saved.
- Save (`edits-bench save FILE`): 12 ms (0.1 MB), 19 ms (1.4 MB, 2,000 pages), 21 ms (10 MB), 96 ms (107 MB book); 380 ms for 506 MB (copying the file). An edit shows in 1-16 ms. PDFium's own full rewrite takes 252 ms for 10 MB and 12 s for 506 MB.
- Encrypted files cannot be annotated yet (M10); damaged files only after Save As. *(Encrypted files: done in M4.)*
- Status 2026-11-27: every item is in. Save is 13 ms (0.1 MB), 29 ms (10 MB), 95 ms (107 MB): the ≤ 200 ms target passes for these; a 506 MB file takes 380 ms (copying it). Benchmarks unchanged from M1 (memory still over target, see m1-results.md). UI scenarios: tests/ui/annotate.json, draw.json, tools.json, then restore.json for crash recovery. Remaining for "done when": the owner checks `edits-bench annot-demo` output in Acrobat Reader, Chrome and Edge.
- Saved files checked with a second, independent renderer (MuPDF, local check only): shapes, ink and arrows draw from edits' appearance streams.
- Done 2026-11-27: the owner checked the `annot-demo` sample in Acrobat Reader, Chrome and Edge; every annotation shows correctly. M2 is complete.

## M3: Organize pages (release 0.3)

- [x] Page grid view with drag reorder and multi-select *("Pages" button; click, Ctrl-click, Shift-click, Ctrl+A; drag, or Ctrl+arrow to move)*
- [x] Rotate, delete, duplicate, extract *(copies keep their annotations and links; Extract saves the chosen pages as a new PDF)*
- [x] Insert from another PDF, blank pages, images *(Insert menu in the grid, or drop files on it; pictures get a page of their own shape, at most A4)*
- [x] Merge files; new PDF from pages of several files *("Combine PDFs" on the start screen; or insert pages from other files, then Save As or Extract)*
- [x] Split by range, every N pages, bookmarks
- [x] Crop pages *(margins in mm, chosen or all pages; Remove crop)*
- [x] Page numbers, headers, footers, watermarks *(drawn into the page content with the bundled Arabic font, upright on turned pages; Arabic-Indic digits optional)*
- [x] Bookmarks and links stay correct after page changes *(pages keep their objects, so bookmarks and links follow them; bookmarks to deleted pages go to the nearest page left; links to deleted pages lead nowhere; page labels are dropped when pages move)*

Done when: a 1,000-page file can be reordered and saved without the interface freezing.

Notes:
- Design: the session keeps the page list (`crates/edits-edit/src/session/pages.rs`) and rewrites the page tree's top node in the same incremental update as annotations, so undo, crash recovery and the overlay shown on screen work as for annotations. Pages from other files are copied in with what they use (`pdf/copy.rs`). Saving after a deletion writes the whole file anew with only the objects still in use (`copy::rewrite`), so deleted pages' content is gone; a damaged file that cannot be rewritten is appended to instead. After a save that changed pages, undo history starts again.
- Done 2026-11-27: on the 1,000-page, 506 MB file the grid opens with a longest frame of 42 ms; moving pages 21 ms; saving 7 ms (the work runs off the interface thread). `tests/ui/organize-large.json`.
- `edits-bench pages-check`: on every editable corpus file (72), move, turn, copy, delete and insert, then check the result as shown and as saved (page count, sizes, text, every page renders). All pass; exporting pages of the 5 damaged fuzzed files is refused rather than done badly. 1,000 pages: 52 ms for the five steps, 0.8 s to write 506 MB anew.
- Benchmarks unchanged from M2 (`edits-bench app`: images-10mb and large-1000p-500mb pass everything but memory, as before).
- Owner check done 2026-11-27: the `edits-bench pages-demo` sample shows correctly in Acrobat Reader, Chrome and Edge. M3 is complete.

## M4: Forms and signing (release 0.4)

- [x] Fill text fields, checkboxes, radio buttons, dropdowns, lists; tab order *(fields shown tinted over the page; Tab and Shift+Tab follow the file's order, page by page; undo, recovery and save as for annotations)*
- [x] Arabic input in fields *(typed in the page; the field's appearance is drawn by edits with shaped Arabic in the bundled font; right-to-left text aligns right)*
- [x] Fill and sign on flat forms: type anywhere, tick and cross marks *(text tool; ✓ and ✗ tools; click, or drag for the size)*
- [x] Signature by drawing, typing or image; saved signatures *(a transparent PNG trimmed to the ink, placed as a picture stamp; up to 12 kept on this computer in signatures.json)*
- [x] Flatten forms and annotations *(every appearance drawn into its page; links kept; undoable until saved)*

Done when: a set of real government and bank forms from the corpus can be filled, signed, saved and reopened in Acrobat Reader with values intact.

Notes:
- Forms corpus (corpus/files/forms, downloaded blank public forms): IRS W-9, W-4, 1040, SS-4, 8822; USCIS I-9, AR-11, G-1145 (AR-11 and G-1145 are protected with AES-128 and permissions); US Treasury savings bond forms SAV 1048 and SAV 5336 (radio buttons). No Egyptian forms yet: to add when the owner has blank ones.
- Protected files: edits' reader and writers now handle the standard security handler (RC4, AES-128, AES-256; `pdf/crypt.rs`, crates aes, md-5 and sha2, already in the tree through lopdf). Files that open without a password (permissions only), and files opened with their password, can be annotated, organised and filled; updates and whole-file rewrites keep the same protection. This also does part of M10 (editing protected files); setting or removing a password is still M10.
- Field appearances: edits draws text, combo box and list appearances itself (one font subset shared by all fields in an update), honouring /DA size and colour, /Q, /MaxLen comb cells, multiline, /MK background and border, /MK /R rotation. Boxes without "on" appearances get a drawn tick or dot. XFA is removed from a form once a field changes. Field formatting and calculation scripts are not run.
- `edits-bench forms-check [DIR] [KEEP]`: fills every field of every corpus form (Arabic and Latin text, ticks, last radio button, first choice), saves a copy, reads it back (values must match), renders every page in PDFium, then flattens and checks again. All 11 forms pass; a second, independent reader agrees on the values. Filling 199 fields of the 1040 takes 0.8 s in all (about 4 ms each).
- UI: `tests/ui/forms.json` (W-9: type Arabic, Tab, tick, undo, redo, save), `tests/ui/sign.json` (tick, cross, drawn signature, flatten, save), `tests/ui/password.json` (now also annotates and saves a password-protected file).
- Benchmarks: no change from 0.3 when built and measured alternately on the same day (10 MB file: first page 530 ms vs 537–545 ms; zoom p95 56 ms vs 62–73 ms). Memory still over target as before.
- Owner check done 2026-11-27: the filled, protected, flattened and signed samples show correctly in Acrobat Reader. M4 is complete.
- Also in 0.4: the window draws its own title bar (tabs beside the window buttons, as in Windows Terminal) and the toolbars are flat.

## M5: OCR and PDFs from scans (release 0.5)

- [x] `edits-ocr` crate: ONNX Runtime through `ort`, models loaded on first use *(ort 2.0.0-rc.13 with load-dynamic: onnxruntime.dll 1.31.1, the same build arabic-ocr runs, is loaded on the first read; `scripts/fetch-ocr.ps1` puts it and the models in vendor/ocr)*
- [x] Port from arabic-ocr: preprocess, detector post-processing, line cropping, recognizer and CTC decoding, layout and reading order, bidi, lexicon correction *(page mode; photo mode is not needed for PDFs)*
- [x] `charset` generated from arabic-ocr's Python source *(`scripts/gen-charset.py`, with each symbol's bidi class and category)*
- Open items moved to [old-miles.md](old-miles.md).
- [x] CER on arabic-ocr's test sets matches its published numbers *(`scripts/ocr-cer.py`, all 394 pages of the 8 real sets, scored by arabic-ocr's own eval code: the same as arabic-ocr run on the same pages in every set, to 0.01%; see notes)*
- [x] Invisible text layer written to the PDF (searchable PDF) *(`session/ocr.rs`: per page, like headers and footers; one undo step per OCR run; saved as part of the file)*
- [x] Background OCR: visible pages first, progress, cancel, page range *(`src-tauri/src/ocr.rs`: one OCR thread, pages rendered at 300 dpi at a priority below tiles, results added in batches; the pages on screen move to the front as the reader scrolls)*
- [x] Offer OCR when a page has no text *(once per document, a bar above the page)*
- [x] Options: diacritics, digit style *(and leave pages that already have text; kept in the settings)*
- [x] Snip a region and copy its text *(the ⬚ tool: drag a box; read at 300 dpi and copied)*
- [x] Create PDF from images: order, page size, optional OCR *(start screen, "PDF from pictures…": JPEG and PNG, A4, Letter, A5 or each picture's shape; the new file opens and its text is recognised in the background)*
- [x] Model attribution in About and licenses *(NOTICE, licenses/ocr-models.txt, Settings > Third-party software; the runtime and models are bundled in `ocr/` next to edits.exe)*

Done when: a scanned Arabic book becomes searchable, selection and copy give correct logical-order text, and OCR never blocks scrolling.

Notes:
- Parity method: `scripts/ocr-golden.py` (run in arabic-ocr's environment) stores, for 14 real test pages from 8 sets, the grayscale page (corpus/files/ocr) and each step's result (tests/ocr): deskew angle, line boxes, symbols read, final page. The image operations are checked one by one against OpenCV's own output (`scripts/ocr-cv-fixtures.py`, tests/ocr/cv, 407 cases, `cargo test -p edits-ocr`).
- arabic-ocr runs OpenCV 5.0 with Intel IPP. Warps, area resize, morphology, Otsu, gray conversion and minAreaRect (float32 rotating calipers over OpenCV's hull order) match byte for byte; the Gaussian adaptive threshold within a few pixels. Cubic resize (line images under 64 px tall) is done by IPP, which is closed: a float64 version matches it on all but about 5 pixels in a million, by one level. That is the one remaining difference: 2 of 324 lines read one character differently (0.006% of characters). Deskew, line boxes (0.00 px) and every crop are identical.
- Speed: 0.9 s per page on this machine (Python 0.55 s).
- CER (no diacritics; edits-ocr = arabic-ocr on every set): printed Arabic 1.40% (1.50% with diacritics), UI screenshots 0.85%, Persian modern scans 3.07% (`--only modern=true`), Persian digital 0.18%, Urdu digital 0.27%. These are arabic-ocr's published numbers. Other sets: screens 2.96%, screens_v2 3.53% (3.54% in edits: the cubic-resize difference), all Persian scans 16.15%, all Urdu scans 39.70%.
- Text layer (`session/ocr.rs`): words in display order with brackets mirrored (PDFium mirrors them back for right-to-left text), glyphless font, render mode 3. `edits-bench ocr-pdf SRC OUT` reads pages at 300 dpi, writes the layer, and reads the text back: on scan_original.pdf 0.19% of characters differ, all from `%` beside numbers (arabic-ocr's reduced bidi writes `%8`, the reader's UAX #9 gives `8%`, which is what a person types).
- Diacritics in the text layer have no advance and sit over the middle of their letter (`shown_codes`), so readers that place marks by position (edits' own `reading.rs`) find them; the stream order stays what PDFium expects. `reading.rs` now prefers a letter on the mark's own line when one on the next line is as near (OCR boxes are tall and lines close). On three pages of a fully voweled school book (Arabic_language_prep2_t1.pdf, pages 10 to 12), the text read back matches the recognised text word for word on pages 10 and 11 (after Unicode normalisation; 7 of 306 words differ on page 10, dotted answer lines and single letters). Known limit: on page 12, a poster-like title page, a large title and the smaller line just under it are read as one line.
- OCR never blocks scrolling (`tests/ui/ocr-scroll.json`, a 15-page scan): scroll frame interval p95 7.1 ms while reading text (7.2 ms without), longest frame 11.6 ms. Pages read at about 1.8 s each with 4 threads. Benchmarks after the change: images-10mb and large-1000p-500mb pass everything but memory, as before (cold start 423 ms, first page 554 ms, sharp after scroll p95 20 ms, zoom p95 57 ms; engine numbers unchanged).
- Still open: parity is 12 of 14 pages identical (the closed IPP cubic resize, see above), so its box stays unticked; the reference-machine check of OCR speed; checking a searchable PDF in Acrobat Reader and Chrome (owner check).

## M6: Blank canvas editor (release 0.6)

- [x] New document: page size, orientation, margins *(start screen or Ctrl N: A4, A5, A3, Letter, Legal or custom, portrait or landscape, margins kept in the file for the guides, number of pages)*
- [x] Place text boxes, images, shapes, lines as real page content (not annotations) *(`session/items.rs`: drawn in one content stream per page; saved with the list in /PieceInfo so they are items again when the file is reopened)*
- [x] Text box formatting: font, size, colour, alignment, direction *(installed Windows fonts that may be embedded, plus IBM Plex Sans Arabic regular and bold; bold, italic; characters a font lacks come from Plex)*
- [x] Simple tables *(rows grow to fit; heading row; right-to-left tables; edited in a dialog)*
- [x] Alignment guides, snapping, grouping, z-order *(snaps to page edges and middle, margins and other items; Alt turns it off; Ctrl G, Ctrl ] and [ with Shift for front and back; line up; arrows nudge)*
- [x] Same tools work on pages of existing PDFs (add content)

Done when: a one-page flyer and a simple invoice can be made from scratch in Arabic and English.

Notes:
- Fonts (`edits-text`): a registry of fonts (Plex regular and bold built in, installed TrueType fonts loaded on first use, `system.rs` lists the ones whose licence allows embedding); text records each glyph's font, and PDF output embeds a subset per font. CFF-based OpenType fonts are not offered yet.
- Content changes (headers, recognised text, items) no longer show the document anew: the session reports the pages to draw again (`take_redraw`) and the engine reads their text again. Undo of a page-list change that only changes content works the same way.
- `edits-bench items-demo OUT` writes a flyer and an invoice made only of items, in Arabic and English with four fonts, a picture, shapes, an arrow and a right-to-left table, saves, and checks the items come back on reopening. UI: `tests/ui/items.json` (text box, rectangle, arrow, table through its dialog, moving with snapping, undo).
- Checks: `pages-check` and `forms-check` pass on the corpus; UI scenarios organize, annotate, forms, tools, ocr and items pass. `edits-bench app`: scroll, sharpness and zoom unchanged (scroll p95 7.1 ms, sharp p95 18.5 ms, zoom p95 48 ms); start-up and memory were measured with the user's installed edits open, which shares WebView2, so they are not comparable this time.
- Known limits: edits' own text reading decides a line's direction by its majority of letters, so a line mixing a short Arabic word with longer English reads back in English order (the page shows it correctly). Items on a page turned with /Rotate are drawn upright but have not been tried in the interface yet.
- New look before 0.6: a ribbon with Home, Insert, Comment and View tabs (and Format while page items are chosen), icons with labels, a coloured title bar with quick Save, Undo and Redo, a status bar with the page number, layout and a zoom slider, and a start page with cards and a recent files list. `edits-bench app` on latin-text-2000p, 5 runs, against the old interface: cold start 430 vs 427 ms, first page 564 vs 574 ms, scroll p95 7.1 vs 7.1 ms, sharp p95 22.5 vs 22.7 ms, zoom p95 64 vs 62 ms; memory at end 295 vs 274 MB above the no-file start (already over target before). UI scenarios items, draw, tools, annotate, text, navigation, navigate, shell, forms, sign, organize, organize-large, password and ocr pass.
- Done when checked by the owner (2026-11-28): a flyer and an invoice made by hand in the app, and `items-demo` output in Acrobat Reader and Chrome.
- Release 0.6 published 2026-11-28 (notes in [release-notes.md](release-notes.md)).

## M7: Edit existing content (release 0.7)

- [x] Content model: parse page content into text runs, images and paths, with positions *(`edits_edit::content`: operators with their operands and byte spans; fonts (simple, Type0 with CMaps, Type3), ToUnicode, encodings and glyph names, the standard fonts' widths; text runs glyph by glyph, images, form objects, paths and shadings, each with the operators that drew it)*
- [x] Group runs into lines and paragraphs *(`content::layout`: lines by direction and baseline, superscripts and subscripts joined, columns split at wide gaps, spaces where the gaps are, fake bold read once; paragraphs by steady spacing, size and line-up (indented first line, centred, right-aligned), ended by list markers and by table borders; alignment and line spacing kept for reflow)*
- [x] Edit Latin text in place: insert, delete, restyle; reflow inside the paragraph *("Edit text" on the Home tab opens a paragraph in place; while it is open the Format tab sets its font, size, bold, italic, colour and alignment, saved with its text as one undo step)*
- [x] Font handling: use the embedded or installed font, otherwise the nearest match with a notice *(the file's own font when it can draw every character, embedded (TrueType, CFF, Type 1, subsets included) or a standard font; else the installed family; else the nearest, with a note that names the missing characters)*
- [x] Move, resize, replace, delete images and objects *("Edit objects" on the Home tab: pictures, form objects and paths; drag to move, corners to resize, Delete, arrow keys; Replace picture in the Format tab)*
- [x] Edit links and bookmarks *(Insert > Links: draw, move, resize, retarget (page or web address) and delete links; the bookmarks panel adds, renames, retargets, moves, indents, outdents and deletes)*
- [x] Edits do not damage the rest of the page (visual comparison tests on the corpus) *(`edits-bench damage-check`: 576 edits on 146 corpus pages, none changes anything outside the edit)*

Done when: a typo can be fixed and a sentence rewritten in typical Word-exported and LaTeX PDFs, with the result visually clean.

Release 0.7 published 2026-11-28 (notes in [release-notes.md](release-notes.md)). Files saved with the new edits (objects, links, bookmarks) were not opened in Chrome, Edge or Acrobat Reader before the release (the owner was away); check them.

Status 2026-11-28: done. Every item is ticked; typo fixes and rewritten sentences in the Word and LaTeX corpus redraw only their lines, in the file's own font where it has the characters (`text-edit`, `own-check`), and `damage-check` passes on the whole corpus.

Notes:
- `edits-bench content-check` compares the content model with PDFium on every corpus page (2026-11-28: 1,263 pages, 3.4 ms a page). 99.81% of the model's glyphs sit on a PDFium character, and 98.7% of those with text have PDFium's text there. Text differs where PDFium reads a ToUnicode map its own way, and in Arabic files that build letters from dotless shapes and separate dots (M8). Combining marks are not scored: without the glyph outlines their ink's place is not known. `edits-bench content FILE PAGE` prints one page's model.
- The standard fonts' widths (for files that use Helvetica, Times or Courier without /Widths) are in `content/base14.rs`, made by `scripts/gen-base14.py` from Arial and Times New Roman. Embedded Type 1 fonts without /Encoding use the encoding in their program (TeX's maths fonts).
- Corpus for M7: `scripts/gen-word-corpus.ps1` has Word lay out and export five documents (reports in Calibri, Times New Roman and Cambria with justified text, a footnote, sub- and superscripts, a list and a table; two columns; a letter) to `corpus/files/word`; two arXiv papers made with pdfTeX are in `corpus/files/latex`. Both pass `content-check` (glyphs 100% on PDFium's characters).
- Editing text (2026-11-28): `content::rewrite` removes a paragraph's glyphs by writing each operator that drew them again as a TJ array whose numbers stand in for exactly their advance, so nothing else moves; `edits-bench rewrite-check` removed every other paragraph on 407 corpus pages (466,518 glyphs) and the other 652,313 glyphs stayed exactly in place. The new text is set (`session/text.rs`) in the installed font of the paragraph's family, on the original lines' baselines, within its width, with its spacing, first-line indent and alignment (`edits-text` gained indents and justified lines). Lines whose text is unchanged keep their own glyphs, so changing "12%" to "13%" in a Word paragraph redraws one line; `edits-bench text-edit FILE PAGE N TEXT OUT` renders before, after and the difference, and on the Word corpus nothing outside the edited paragraph changes. A word broken with a hyphen at a line's end is one word in the paragraph's text. UI: `tests/ui/textedit.json`. Refused for now, with the reason shown: text inside form objects, recognised (invisible) text, right-to-left text (M8), turned text, and text with glyphs whose characters are not known (maths). `edits-bench app` unchanged (scroll p95 7.1 ms, sharp p95 21.5 ms, zoom p95 64 ms).
- Restyling (2026-11-28): `Session::set_paragraph` takes new text, a `StylePatch`, or both. A paragraph with a new look is set again line by line from its first baseline; a new size scales the line spacing and indent with it and keeps the top of the first line in place. Text still does not flow on, so a larger size can run into what follows. `edits-bench text-edit FILE PAGE N TEXT OUT '{"size":12,"bold":true}'` checks it. UI: `tests/ui/textedit.json` (bold, 12 pt, red, then Ctrl Enter). `edits-bench core` (latin-text-2000p) and `app` unchanged: scroll p95 7.1 ms, sharp p95 22.2 ms, zoom p95 57.5 ms. Cold start measured 503–557 ms this afternoon, but the previous commit's build measured the same (536–562 ms) in interleaved runs, so the machine was slower, not the app.
- Fonts (2026-11-28): `content::program` reads the embedded program (TrueType and OpenType with ttf-parser, bare CFF, Type 1 by decrypting its charstrings) to see which glyphs a subset really has, and which code draws each character. Edited text made only of those characters is set in the file's font under the page's own resource name, word by word, with the kerning pairs and ligatures learned from how the page itself places that font's glyphs. Justified lines squeeze their spaces as far as the paragraph's own lines did, a word the file hyphenated may break at the same place, the width grows to fit the file's own lines (producers round /Widths), and a paragraph that would gain a line squeezes harder first. A line that ends well short of the edge is a forced break and stays one (`\n` in the paragraph's text). Otherwise the text is set in the installed family as before; the editor's note says which characters the file's font lacks. A changed face (family, bold, italic) always uses an installed font. "Demi" fonts count as bold. `edits-bench own-check [DIR]` recolours every paragraph the file's font can set (so every line is set again) and compares the new glyphs with the old: in the file's font for 86% of Word, 78% of LaTeX, 94% of forms and 87% of real-file paragraphs; glyphs within 2 pt of where they were: Word 95%, LaTeX 60%, forms 60%, real files 63% (the rest: TeX's wider spaces after full stops, and lines that break differently). A typo fix in a Word or LaTeX paragraph still redraws only its line (`text-edit ... s/OLD/NEW/`). UI: `tests/ui/textedit-font.json` (on corpus/files/forms/fw4.pdf). Not yet: a superscript in reflowed text comes back as ordinary text; a paragraph with maths falls back to the installed font as a whole. `edits-bench app`: scroll p95 7.1 ms, sharp p95 21.6 ms, zoom p95 50.6 ms (start-up and memory not comparable: the installed edits was open).
- Objects (2026-11-28): `session/objects.rs` lists a page's images (XObjects and inline), form objects and paths with the matrix in force at their operators, and writes a change as a splice of those operators (`content::rewrite::Splice`, in the same pass as text edits): `q M cm ... Q` with M = C·U·C⁻¹ to move or resize, nothing to delete, `q M cm /EditsR<n> Do Q` with a session picture fitted to the box to replace. Paths that also clip are refused (what follows depends on the clip). The interface (`ui/src/objedit.ts`, `BoxEdits`, shared with links) measures drags on screen from the press, so the ribbon switching to the Format tab under a pressed button moves nothing (it did: the page shifted under the pointer). UI: `tests/ui/objedit.json` (on corpus/files/real/Lec4.pdf).
- Links and bookmarks (2026-11-28): `session/links.rs` reads /Link annotations and their targets (URI, GoTo, /Dest, named destinations through /Dests and the /Names tree); a changed link keeps its object number, a new one is a new object, a target that is not a page or web address is kept unless replaced; only http, https and mailto. `session/bookmarks.rs` reads the outline into a tree on the first change, keeps a tree per change (undo command `Outline`) and writes it as a fresh /Outlines; bookmarks are known by path, as PDFium lists them. The viewer's link areas follow links only with Select, so other tools can work on the page under a link. UI: `tests/ui/links.json` (on corpus/files/synthetic/navigation-60p.pdf).
- Damage check (2026-11-28): `edits-bench damage-check [DIR] [OUT]` makes five edits on up to three pages of every corpus file (a word reversed, an object moved, an object deleted, a link added, a bookmark added), each on the original file, and compares the saved page with the original at 700 px: nothing may change outside the edit (links and bookmarks: nowhere). Differences of smoothing up to a quarter of full scale are not counted (a page written again is smoothed slightly differently: up to 56 of 255 on a few pixels; a letter or line that appears or goes changes pixels by far more). It found two bugs, both fixed: pages whose /Contents was a reference to an array lost all their content when edited (the array went inside another array; page items and recognised text had the same gap), and a change inside one line of a paragraph whose breaks cannot be reproduced (mid-word breaks) reflowed it past its end. Now a change that stays inside one line keeps the file's line breaks when that line still fits, so only that line is set again. A paragraph mixing fonts or sizes is marked (`Paragraph::mixed`) and the editor says that a changed line takes the main style; damage-check leaves those out (a known limit).
- Paragraphs (2026-11-28): a line whose first word would have fitted at the end of the line above starts a new paragraph (two headings close together, a paragraph ending on a nearly full line), and so does a line that starts half an em or more in from, or out from, the lines of a paragraph (an indented first line at the usual spacing, the next entry of a reference list with hanging indents). No LaTeX paragraph reads as right-aligned any more; content-check unchanged, 16,949 paragraphs (was 15,325).
- Lines (2026-11-28): 97.5% of 25,355 left-to-right lines are in PDFium's page text (hyphens at line ends and Arabic left aside); what differs is mostly maths, whose superscripts, radicals and fractions PDFium orders as separate pieces. Layout takes 0.36 ms a page. `edits-bench content FILE PAGE OUT.png` draws the lines (orange) and paragraphs (blue) over the page; `EDITS_SHOW_MISSES=1` lists the lines `content-check` did not find.

## M8: Arabic text editing (release 0.8)

- [x] Rebuild logical-order Arabic text from stored glyphs (presentation forms, ligatures, missing Unicode maps) *(`Line::logical`: bidi reading order, marks on their letter, presentation forms and lam-alef as letters; /ActualText spans; text from the embedded font program where the file's map says nothing)*
- [x] Edit Arabic and mixed-direction paragraphs with correct shaping and cursor movement *("Edit text" opens right-to-left paragraphs right to left; the new text is shaped by rustybuzz in an installed font, with bidi for English and numbers inside; the browser moves the caret through mixed text as it shows it)*
- [x] Font matching for common Arabic fonts *(the same family when installed with Arabic letters; else, of the installed Arabic fonts of the name's style (Naskh, Kufi and sans, Ruqaa and Diwani, Nastaliq), the one that sets the paragraph's longest line closest to its width in the file; else the bundled IBM Plex Sans Arabic; the editor says which)*
- [x] Edit scanned text: OCR the line, edit, cover the original and write new text in a matching font and size *("Edit text" on a scan recognises the page if it has no text yet, then opens a recognised line; the line is measured on the page (paper and ink colours, baseline, letters' height, ink width), covered with the paper's colour and written again in the ink's, in the installed font and size that match)*

Done when: the M7 test passes for Arabic PDFs from Word and from common Arabic publishing tools, and a line in a scanned page can be corrected.

Release 0.8 published 2026-11-29 (notes in [release-notes.md](release-notes.md)). As for 0.7, files saved with the new edits were not opened in Chrome, Edge or Acrobat Reader before the release; check them.

Status 2026-11-29: done. Every item is ticked: Arabic paragraphs in Word documents and in Chrome-made files (Noto Naskh, letters drawn in parts) are edited in place with only the changed lines drawn again, and a line on a scanned page is corrected (tests/ui/scan-edit.json).

Notes:
- Arabic text from glyphs (2026-11-29): each line of the content model has `logical`, its text in reading order. Letters and spaces are units in visual order; combining marks join the letter their ink is over (marks' ink read from the embedded font: they have no advance and sit to one side of their origin); units are turned round with the bidirectional algorithm, as the reader does. Presentation forms are read as letters (NFKC; the initial and medial forms of Persian yeh and heh doachashmee as Arabic yeh and heh, as PDFium does), lam-alef as two letters. Right-to-left lines are ordered by glyphs' right edges (Simplified Arabic kerns an alef under the reh before it), drawn spaces that sit on a letter are left out (Word draws a run's end space where the run starts), punctuation drawn with no advance keeps its width, and marks on a raised baseline of their own join the line they sit over. Paragraph text is the lines' `logical`.
- Editing Arabic (2026-11-29): paragraphs that read right to left are no longer refused. Paragraph grouping, alignment, indents and forced breaks read a right-to-left line from its start (mirrored, `layout::from_start`), so a justified Arabic paragraph is justified with its first-line indent on the right. The new text is set in the installed font of the paragraph's family (shaped; never the file's own subset, which has no shaping rules and often one map entry for all of a letter's forms), lines kept as they were when the change stays inside one line (compared in reading order). Dots drawn apart from their letters join their line, so no empty paragraphs are left. `damage-check`: 618 edits (30 of them on Arabic paragraphs), none changes anything outside the edit. UI: `tests/ui/textedit-ar.json` (on corpus/files/word/ar-report-arial.pdf). Known: a paragraph of one full line and a short one cannot be told from a right-aligned one, so it is not stretched to the full width again (as for English); a font that is not installed is replaced by a sans one until Arabic font matching (next item).
- Scanned text (2026-11-29): `session/scan.rs`. A scan's recognised text is either edits' layer from this session (words grouped into lines, `ocr<layer>.<line>`) or invisible text in the file over a picture (one paragraph a line). A line is corrected with `Session::set_scan_text` and a `ScanLook` measured on a render of the line (`edits_core::sample::look`): the paper's colour (the middle of the pixels around it), the ink's (the darkest 2% inside), the line's own band of rows (from the densest row, which is the baseline in Arabic, to the first gaps above and below: recognised boxes take in the next lines' tops), the tall letters' height above the baseline and the ink's width. The font is the installed one (Naskh before sans for Arabic) that, sized so its alef is as tall as the scan's, sets the old text closest to the ink's width; the size is then fitted to that width within 8%. The ink's box (with a little margin) is covered with the paper's colour and the new text written on the baseline; the line's recognised words leave the text layer, so search finds the new text; one undo step. Reading order from display order now mirrors brackets in right-to-left runs (")١٥(" was read for "(١٥)"); the reader's comparison rose a little (arabic-check 60.4%). With "Edit text", a press on a page with no text recognises it first. Known: a corrected line is not stretched to the full width of a justified book line; marks over letters in the scan come back only as the recognised text has them.
- Arabic fonts (2026-11-29): `session/text.rs` `arabic_family`. Names are read without subset tags and style suffixes ("NotoNaskhArabic-Bold" is "notonaskharabic"); Arabic Transparent is Arial. Classes by words in the name: Nastaliq (Urdu Typesetting), calligraphic (Aldhabi, Andalus, Arabic Typesetting), Kufi and sans (Cairo, Tajawal, Janna, Dubai, DIN, Helvetica, Vazir... to Segoe UI, Tahoma, Arial, Plex), and Naskh for the rest (Noto Naskh, Amiri, Lotus, Adobe Arabic... to Sakkal Majalla, Simplified Arabic, Traditional Arabic, Arabic Typesetting, Times New Roman). Within a class the width of the paragraph's longest line decides, since Arabic fonts differ much in width at one size. On the corpus: Noto Naskh is set in Simplified Arabic or Times New Roman, Cairo in Tahoma, Janna LT in a sans.
- Missing Unicode maps: marked content with /ActualText gives the text of what it draws (Chrome draws Noto Naskh letters as a dotless body and dots, each mapped to nothing, inside /Span /ActualText); the widest glyph takes the text and the rest become parts of it (`Glyph::part`). Where a map gives nothing (empty, control or private-use characters), the embedded TrueType or OpenType program is read (`content::program::recover`): its character map backwards, then its substitutions (contextual forms, ligatures, a glyph made of several) followed back to letters. Subsets made by Word and Chrome keep no substitutions, so this helps only with full fonts.
- Checks: `edits-bench arabic-check [DIR]` compares the right-to-left lines with the text a file was made from (FILE.txt beside it) or else with the reader's page text. The corpus now has six Arabic Word documents (`scripts/gen-word-corpus.py`: Arial, Times New Roman, Simplified Arabic, Traditional Arabic, Sakkal Majalla, Tahoma; justified and right-aligned, a list, Latin words, Arabic-Indic and Western digits, one vowelled line) with their source text: 59 of 69 lines exact (Arial and Tahoma all). The rest is lost in the files themselves, and the reader shows the same: Word maps Traditional Arabic's "في" and "حتى" ligatures to their first letter, draws some letter-and-mark pairs as one glyph mapped to the letter alone (Times New Roman's damma and tanween), and leaves no gap after "تقرير" in Sakkal Majalla. On the other Arabic files the reader's own text is often the worse one (it splits lam-alef words: "الإس المية"), so their scores against it (60%) understate. content-check: glyphs placed 99.14% (was 98.76%), lines in PDFium's text 98.70% (was 97.47%), glyphs without text 34,195 (was 43,865). Latin results unchanged (own-check, damage-check, text-edit).

## M9: Document writer (release 0.9)

- [x] Spike: Typst as layout engine or own layout (PRD 8.6); decision recorded *(Typst 0.14 as a library: a word changed in a 20-page Arabic and English report is laid out and its page drawn again in 13 ms, 40 ms at 100 pages; decision and numbers in PRD 8.6)*
- [x] Rich text editor: paragraphs, headings, bold, italic, underline, lists, alignment, direction *(ProseMirror; also strikethrough, superscript, subscript, font, size and colour)*
- [x] Tables and images *(header rows, merged cells, column widths; pictures from files, pasted or dropped, with width, alignment and caption)*
- [x] Page setup, page breaks, headers, footers, page numbers *(size, orientation, margins, body and Arabic fonts, line spacing, numbered headings, no header on a title page)*
- [x] Live paginated preview *(a key press to the changed page drawn: 39 ms median, 43 ms p95 on a 21-page report)*
- [x] Export to PDF with embedded fonts and bookmarks from headings
- [x] Editable source file format; reopen and continue *(`.edoc`: JSON with the pictures inside)*

Done when: a 20-page Arabic and English report with headings, tables and images can be written and exported.

Release 0.9 published 2026-11-29 (notes in [release-notes.md](release-notes.md)). PDFs made by the writer were checked with PDFium only, not opened in Chrome, Edge or Acrobat Reader before the release; check them.

Notes:
- Spike (2026-11-29): `crates/edits-writer` holds a Typst `World` (`Doc`: one source, the bundled Plex fonts and installed families read on first use, pictures in memory) with layout, PDF export and page render.
- Writer (2026-11-29): the document is the editor's own JSON (`edits_writer::model`, ProseMirror node and mark names), written out as Typst markup by `markup.rs` (text only ever as string literals; each top-level block gets an invisible `metadata` marker, so a layout says on which page and how far down every block starts). `.edoc` files hold the setup, the content and the pictures (base64); pictures no block uses are dropped on save, and nodes or marks from a newer edits are skipped. App: `src-tauri/src/writer.rs` (commands `writer_*`; pages reach the preview through WebView2 shared buffers), `ui/src/writer/` (`schema.ts`, `writer.ts` with the editor and preview, `WriterBar.svelte` with Home, Insert and Layout). The editor loads only when a document is written (`import()`), so start-up is unchanged. Start page card "Write a document"; Open, drag and drop, the command line and the recent list take `.edoc`, and the installer registers it. The preview follows the cursor (an orange mark where its block starts) and a click on a page puts the cursor there. Captions read as written (no "Figure 1:"). Not yet: crash recovery for documents being written, footnotes, a table of contents.
- Checks: `edits-bench writer OUT [SECTIONS]` builds a 20-section Arabic and English report (title page, headings, justified paragraphs, lists, tables, a chart picture with captions, header, footer, page numbers), saves and rereads the `.edoc`, times 30 one-word changes (fails over 100 ms p95), exports, and checks the PDF with PDFium: 21 pages, 20 top-level bookmarks with 20 under them, English and Arabic text found. Today: cold layout 113 ms, one word changed 17 ms median, 18 ms p95, with the page drawn 21 ms median, 29 ms p95, export 14 ms (349 KB). UI: `tests/ui/writer.json` (writes, formats, adds a table, picture and page break, turns the page, undoes, saves, exports and reads the file back) and `tests/ui/writer-report.json` (opens the bench's `report.edoc` from the command line and times 20 key presses to the preview drawn).
- Benchmarks: `edits-bench app` on latin-text-2000p against the installed 0.8.0, 5 runs each: cold start 455 vs 471 ms, first page 583 vs 598 ms, scroll p95 7.1 vs 7.1 ms, sharp p95 18.1 vs 17.9 ms, zoom p95 58.5 vs 60.1 ms, memory at end 539 vs 535 MB (over target before, as in earlier milestones). `edits-bench core` passes (latin-text-2000p, vector-heavy-5p). Installer 45.3 MiB with the OCR models (was 38 MB).

## M10: Protect, clean, export, release (release 1.0)

- [x] Encrypt with password and permissions (AES-256); remove a known password *(R6 with SASLprep passwords; the whole file written anew and encrypted)*
- [x] Redaction that removes the underlying content *(glyphs, paths, inline images and picture pixels under each mark; touching comments and form fields removed)*
- [x] Remove metadata and hidden data; document properties editor *(metadata, attachments, scripts and comments chosen separately; properties are an undo step written as Info and XMP)*
- [x] Compress *(three levels; the corpus went from 770 MB to 408 MB; nothing damaged written again)*
- [x] Export pages as PNG/JPEG and text as TXT
- [x] Accessibility and keyboard pass over the whole interface *(every control has a name; dialogs are announced as modal, keep Tab inside and give focus back on close; arrow keys, Home and End move between ribbon tabs; `tests/ui/a11y.json`)*
- [x] User guide, website page, release notes *([user-guide.md](user-guide.md); `docs/site`, published by `.github/workflows/pages.yml` once on main; 1.0.0 in [release-notes.md](release-notes.md))*
- [x] Code signing decision carried out *(stay unsigned; the SmartScreen warning is explained in the user guide and on the website)*
- Open items moved to [old-miles.md](old-miles.md).

Done when: every v1.0 feature in PRD section 5 works and every PRD section 7 target passes.

Release 1.0 published 2026-11-29 (notes in [release-notes.md](release-notes.md)), with the design polish from [edits-fixes-v3.md](edits-fixes-v3.md) section 3. Not done before the release: the manual pass (install, update from 0.9, protected, redacted, cleaned and compressed files opened in Chrome, Edge and Acrobat Reader) and a decision on the memory target. Checks run on the release build: cargo test, clippy, `cargo deny check licenses`, lint and type check; `edits-bench core` passes; `edits-bench app` on latin-text-2000p against 0.9.0, eight sets of 5 runs, first page median 604 vs 598 ms (both builds at the 600 ms target, as before), memory above start 273–286 vs 273–274 MB; `tests/ui/protect.json`, `redact.json`, `document.json`, `a11y.json`, `design.json` and `tests/close.ps1` pass.

Notes:
- Whole-file writing (2026-11-29): protect, apply redactions, remove hidden data and compress write the file anew with `pdf::copy::rewrite_with` (per-object filter, /Info kept or not, objects packed into object streams with an xref stream, encrypted object streams in protected files) and reopen the session from the saved file.
- Checks: `protect-check`, `redact-check`, `clean-check` and `compress-check` pass on the corpus (97 files, the 10 fuzzed damaged ones refused). Compress takes the corpus from 770 MB to 408 MB (large-1000p 506 to 182 MB in 14 s). `damage-check`: 618 edits, none changed the page outside the edit. `content-check` places 99.16% of glyphs. `text-check`, `pages-check`, `forms-check` and `pdf-check` pass (pdf-check's failures are the fuzzed files, as before). `tests/close.ps1` passes. `cargo deny check licenses` passes with the `image` crate added.
- UI: `tests/ui/document.json` (properties with an Arabic title, hidden data, compress, export to PNG and TXT), `protect.json`, `redact.json` and `a11y.json` pass.
- Benchmarks: `edits-bench core` passes (latin-text-2000p: first sharp 46 ms, zoom p95 17 ms; vector-heavy-5p: first sharp 257 ms, zoom p95 67 ms). `edits-bench app` on latin-text-2000p against the installed 0.9.0, three sets of 5 runs: cold start 457, 451, 469 vs 451, 459, 465 ms; first page 601, 586, 589 vs 574, 587, 587 ms (target 600: both builds sit just under it and one set went 1 ms over, so start-up has little room left); scroll p95 7.1 vs 7.1 ms; sharp p95 19.5 vs 21.0 ms; zoom p95 69.8 vs 67.2 ms; memory above the no-file start 270 vs 274 MB (over the 200 MB target, as in every milestone since it was set).
- Still to do for the last box: a manual pass (install, update from 0.9, open protected, redacted, cleaned and compressed files in Chrome, Edge and Acrobat Reader), and a decision on the memory target, which no release has met.

---

## M11 "Quill": Text editing rebuild (release 1.1)

Editing existing text rebuilt so it keeps the file's look, edits exactly what the reader meant, and works in any script. Design: [superpowers/specs/2026-12-03-text-editing-rebuild-design.md](superpowers/specs/2026-12-03-text-editing-rebuild-design.md).

- [x] Stage 0: text editing in its own module (`crates/edits-edit/src/textedit`), with the same behaviour *(every existing check gives the same results)*
- [x] Stage 1: choose exactly what to edit: stricter grouping, hit testing by line, line outlines, split and join *(done when `edits-bench group-check` passes 97% on 40 hand-marked pages, and no block crosses a column or takes in a heading)*
- [x] Stage 2: fonts per character: the file's font, then the same family installed, then a font with the same widths, then the nearest for the script *(done when, after one letter the subset lacks is typed, at least 95% of glyphs stay in the file's font)*
- [x] Stage 3: the editor drawn by the engine while typing *(done when edit-to-preview p95 is under 50 ms typical and under 100 ms worst, the caret is right in mixed Arabic and English, and `edits-bench app` is unchanged)*
- [x] Stage 4: styled spans; formatting on the selection; superscripts and subscripts kept *(done when retyping a mixed paragraph's text unchanged gives the same pixels, and bold words survive a sentence rewrite)*
- [x] Stage 5: Arabic in the file's own font, with the letter forms learned from the page *(done when at least 80% of edited Arabic words in the Arabic Word corpus and Chrome-made files are set in the file's font; built and ticked, but this gate is not met: see the notes, 21.1%)*
- [ ] Stage 6: more scripts: Hebrew, Greek and Cyrillic, then Devanagari and Bengali *(done when a sentence rewrite in each is shaped right and kept in logical order)*

Done when: every stage is ticked, and editing text keeps the file's look in Word, LaTeX, Arabic and real-world files.

Notes:
- Paragraph grouping check (2026-12-03): `edits-bench group-check` compares `content::layout` paragraphs with 40 hand-marked pages in `tests/groups` (6 Arabic Word, 5 Word, 8 LaTeX, 13 real files, 8 forms; see its README). Before stage 1: 841 of 1,060 blocks exact (79.3%). Most misses are table cells without rules merged down a column (LaTeX tables, Transformer page 9: 42 of 105), figure labels joined to each other or to a caption, labels on forms that wrap, and an Arabic line starting with a dash taken for a list item.
- Stage 1 (2026-12-03): built, not ticked: `group-check` is 1,012 of 1,071 blocks exact (94.5%; Word 99.1%, LaTeX 98.8%, real files 100%, forms 87.6%). Documents pass 97%; forms do not. Labels and checkbox options without rules sit like table rows, and telling them apart needs the form's fields. The check gates document folders at 97% and forms at an 87% floor until then. Grouping now ends a block at a size change over 10%, a whole line in another font under a narrower line, table cells (short lines with a neighbour on their baseline that fill under 60% of the way to it; prose in narrow columns fills its column), and footnote and numbered-heading markers; a dash inside a sentence and a hanging indent after a short label keep their paragraph. The Edit text tool picks by line, outlines the paragraph's lines, and splits or joins with Alt+click or the mark on an unsure join (one undo step each, kept in crash recovery). content-, damage-, text- and arabic-check unchanged; rewrite-check moves no glyphs; own-check 75.8% of paragraphs in the file's font (was 73.1%). `edits-bench app` (latin-text-2000p, three runs each, the same machine, with and without stage 1's interface): cold start 457-472 against 463-489 ms, first page 600-607 against 597-606 ms, sharp after scroll 22-28 against 22-26 ms, zoom 59-69 against 67-68 ms; `core` within its noise. UI: `textedit-select.json` (all seven steps), `textedit.json`, `textedit-font.json`, `textedit-ar.json` (logs as before), `scan-edit.json`, `design.json` (no control without a hover rule).
- Stage 1 on the reader's own files (2026-12-03): lecture slides, a seating list, a survey and Arabic notes showed blocks that crossed table cells and joined header lines. Grouping now reads cell borders from stroked boxes (an edge counts only where two boxes meet side by side; fill-only shading and checkboxes do not cut lines), keeps drawn bullets as list marks, treats "Label:" with a blank after it as a field like "Label: value" (aligned by start or centre), and splits a stack of centred lines when the next line's first word would have fitted beside the line above (as wide as the nearest text or wall allows). The seating list's pages go from 84 to 169 blocks (cells, rows, the five header lines and the footer rows apart). `group-check` 1,030 of 1,087 exact (94.8%; Word 99.1%, LaTeX 98.9%, real files 100%, forms 88.3%); marks updated where cells are now split (fw4, fss4, i-9, Transformer p9, ResNet p7) and for the Arabic sample's cover subtitle, two phrases. content-, damage-, rewrite-, text- and arabic-check pass; own-check 85.6% of paragraphs in the file's font. Scanned files with no text layer still need OCR first.
- Stage 1 done (2026-12-05): grouping reads the form's widget boxes (`layout_with`, `forms::field_boxes`; the session reads them once per file). A line with a check box just before it (or inside it) is an option of its own; a text field between two lines, or over a line (a blank to fill in), parts them; a line naming the field below it does not join a line above that names another, unless it goes on from it (no capital) over the field, which is a label that wraps and is one block however its lines line up. Outside forms, a centred line in another typeface under a line on its own stands apart (an affiliation and its e-mail). `group-check` before and after: overall 1,030 to 1,060 of 1,087 (94.8% to 97.5%); forms 393 to 419 of 445 (88.3% to 94.2%), LaTeX 346 to 350 of 350, real files 177 of 177, Word 114 of 115. Over-joins: 4 headings taken in before (2 on the Transformer's title page, ar-11, sav1048), none now; none cross a column. The forms gate rose from 87% to 94%; a pass over every page of `corpus/files/fuzzed` (492 pages) groups with fields and no panic. damage-, rewrite-, arabic- and text-check unchanged; content-check unchanged but for 2 more paragraphs on the Transformer paper (the e-mails); own-check better or the same on all files but f8822, whose wrapped labels are now one block each and are set again with new breaks. `edits-bench app` (latin-text-2000p, three sets of 5, interleaved with the stage's base build): cold start 569, 573, 567 vs 559, 567, 572 ms; first page 705, 674, 703 vs 685, 689, 700 ms (over target on this machine before too); scroll p95 7.1 vs 7.1 ms; sharp p95 22.5, 21.9, 20.1 vs 22.5, 19.5, 24.9 ms; zoom p95 52.3, 54.9, 54.9 vs 51.8, 53.9, 60.3 ms; memory 271, 303, 281 vs 316, 298, 291 MB. `core`, two runs: latin first sharp 45.7, 47.0 vs 46.6, 44.1 ms; vector-heavy first sharp 265.4, 267.1 vs 278.3, 278.8 ms, zoom p95 68.1, 67.6 vs 68.7, 69.1 ms. No regression. UI: `textedit-select.json` (all seven steps) and `textedit.json` (the same log as the base build).
- Stage 2 done (2026-12-05): fonts per character. A chain of sources sets each cluster (each word in joining scripts): the file's own font, the paragraph's family installed, a family with the same widths, the nearest installed font for the script, then Plex. The widths table pairs Helvetica, Arial and Liberation Sans; Times and Times New Roman; Courier and Courier New; Calibri, Cambria, Georgia, Segoe UI, Palatino, Bookman and Century Schoolbook with their installed faces. The script table gives serif, sans and mono choices for Latin, Greek and Cyrillic, Hebrew, Arabic, the Indic scripts, Thai and CJK. A fallback letter is sized to the run's x-height (alef height in joining scripts), kept between 0.8 and 1.25. The file's font is used when it sets at least half the new text; then only the letters it lacks fall back, as embedded subsets. The installed path uses the same chain. The editor's note names each substitution ("2 letters set in Calibri: ş ğ"), asked 150 ms after typing stops, one request at a time. own-check, one missing letter typed into each paragraph: 0.0% of glyphs stayed in the file's font before (the whole paragraph went to the installed family), 99.3% after (gate 95%). First pass unchanged: 78.0% of paragraphs in the file's font, 60.9% of glyphs in place (own-check on the corpus without synthetic/vector-heavy-5p.pdf, which takes over an hour). rewrite-, content-, arabic-, text- and group-check give the same results as before the stage; damage-check 624 edits, none outside the edit. `edits-bench app` (latin-text-2000p, three sets of 5, interleaved with the stage's base build): cold start 558, 559, 557 vs 569, 559, 557 ms; first page 699, 683, 677 vs 691, 685, 702 ms (over target on this machine before too); scroll p95 7.1 vs 7.1 ms; sharp p95 22.2, 21.0, 22.4 vs 21.5, 22.8, 22.0 ms; zoom p95 52.9, 57.7, 51.1 vs 50.8, 53.8, 55.1 ms; memory 311, 316, 285 vs 309, 314, 275 MB. `core`, two runs: latin first sharp 47.3, 44.2 vs 44.3, 45.8 ms; vector-heavy first sharp 261.5, 257.2 vs 264.2, 264.7 ms, zoom p95 68.9, 70.1 vs 70.3, 71.0 ms. No regression. UI: `textedit-fallback.json` (all steps, with 20 changes in a row), `textedit.json`, `textedit-select.json`, `textedit-ar.json` (logs as before), `textedit-font.json` (as before but the note's new wording), `design.json` (no control without a hover rule). Known limits, for later stages: several Arabic words inside one left-to-right line in the file's font are not put in bidi order (stage 5); private-use letters draw as an empty box.
- Stage 3 speed gate (2026-12-05): `edits-bench text-type` opens blocks live on corpus/files/{word,latex,real,forms} and types a sentence into each, one character at a time; each key is `live_set` plus the engine's snippet render at 2 px per point. Three runs: typical 149 blocks, 5,125 keys, p50 1.9 ms, p95 14.0, 14.3, 14.3 ms (set 11.4-11.6, write 0.5, render 3.1 at p95; gate 50); largest block sav1048.pdf p. 2, 1,443 characters, p95 9.3, 9.4, 10.3 ms (gate 100); opening (the hole) p50 11.4-11.7, p95 80-81 ms. The cost is setting, not writing or rendering: Arabic Word blocks in installed faces reach p95 17-24 ms, and Sakkal Majalla 48 ms (set 44 ms). No snippet render took over 1 s. `edits-bench app` (latin-text-2000p, five sets of 5, interleaved with the stage's base build): cold start 250-255 vs 251-258 ms, first page 347-352 vs 350-362 ms, scroll p95 7.1 vs 7.1 ms, sharp p95 19.5-22.2 vs 18.8-22.5 ms, zoom p95 53.0-56.7 vs 48.0-51.7 ms (about 4 ms worse in every pair), memory 19-20 vs 18-19 MB. The zoom shift was traced with a build of the engine before stage 3's snippet commit (8bd3e66): 50.0-54.5 ms, with the current build 55.1-56.7 ms. That commit adds nothing to the zoom path (a job kind, a match arm and the snippet render). The numbers are inside the Task 1 baseline's range (53.9-58.3 ms). Zoom is measured again at the end of stage 3. `core`, two runs: latin first sharp 46.1, 46.3 vs 47.6, 47.2 ms, zoom p95 16.5, 17.9 vs 16.5, 17.0 ms; vector-heavy first sharp 265.3, 268.1 vs 272.6, 269.6 ms, zoom p95 71.8, 67.4 vs 69.5, 61.8 ms.
- Stage 3 done (2026-12-05): the engine draws the paragraph while it is typed. Opening a paragraph takes its lines off the page (the hole, outside undo); each change sets the block with the page writer's code, writes it as a one-page snippet PDF and renders it on a transparent bitmap over the hole, with the caret, the selection and a red tint where the text runs over other content. Escape puts the paragraph back; the commit is one undo step. `edits-bench text-type`, three runs: typical 149 blocks, 5,125 keys, p50 2.0-2.1 ms, p95 14.4, 14.3, 14.1 ms (set 11.4-11.6, write 0.5-0.6, render 3.3 at p95; gate 50); largest block sav1048.pdf p. 2, 1,443 characters, p95 10.9, 9.9, 9.9 ms (set 2.6-2.7, write 2.0-2.2, render 5.3-6.3; gate 100); no key without a snippet. The hole costs one rebuild when a paragraph opens: p50 11.3-11.8 ms, p95 77-80 ms. The slowest file is ar-report-sakkalmajalla (installed Arabic face): p95 48-51 ms, of which setting 44-47 ms. On corpus/files/fuzzed `text-type` gives 66 blocks, p95 10.1 ms, no panic; 68 damaged files the session cannot open are reported as errors. Benchmarks, interleaved with the stage's base build (a16d860): `edits-bench app` (latin-text-2000p, four sets of 5): cold start 525-538 vs 526-572 ms, first page 659-664 vs 654-689 ms, scroll p95 7.1 vs 7.1 ms, no blank frames, sharp p95 19.8-22.4 vs 20.8-23.4 ms, zoom p95 54.9, 55.0, 60.7, 60.2 vs 54.2, 62.1, 55.7, 57.8 ms, memory 279-310 vs 264-298 MB. The 4 ms zoom shift seen after the speed gate is gone (the snippet job does not make the engine's job type larger, so it was not boxed). `edits-bench core`, three runs: latin first sharp 46.9, 45.0, 45.0 vs 45.4, 45.5, 46.8 ms, zoom p95 17.5, 17.2, 16.9 vs 18.3, 16.6, 16.4 ms; vector-heavy first sharp 263.4, 260.4, 269.2 vs 275.5, 271.7, 261.7 ms, zoom p95 67.2, 69.2, 70.8 vs 68.3, 68.0, 69.1 ms. No regression. Checks against the stage's start: `damage-check` 0 of 624 edits changed the page outside the edit; `rewrite-check`, `content-check`, `arabic-check`, `text-check` and `group-check` unchanged; `text-edit` after pictures byte for byte the same on eight edits; `own-check` 5,436 vs 5,435 paragraphs in the file's font, 60.91% vs 60.90% in place (i-9.pdf moves between 226 and 229 run to run on both builds). UI tests: `textedit-live.json` (steps 1 to 17), `textedit.json`, `textedit-font.json`, `textedit-ar.json`, `textedit-select.json`, `textedit-fallback.json`, `scan-edit.json`, `design.json` and `agent.json` pass, with the same logs as before the stage apart from timings; `tests/close.ps1` passes, and the app also closes in 73 ms with a paragraph open and typed into. Rulings: the snippet copies the page's fonts that the block names once per open, and never refers into the open file; unchanged lines are copied glyph by glyph with their own font, matrix and colour, so the snippet shows exactly what the commit writes; caret stops go to the front end as user-space lines with clusters `[start, end, x0, x1, level]` in visual order and UTF-16 offsets; Left and Right move visually and keep the x they reach, Up and Down keep the x, Home and End are logical, Ctrl+arrows move by word; recognised text on scans keeps the visible text box and `scan_set`.
- Known limits (stage 3): a long Arabic paragraph in an installed face can pass 50 ms per key (Sakkal Majalla 48-51 ms), all in shaping each line twice; changed lines are written in RGB, so a spot colour is lost on them (stage 4 spans); the snippet stays a fixed 400 ms after a commit rather than until the page is redrawn.
- Stage 4 done (2026-12-07): styled spans. A paragraph keeps each character's look: font, family, bold, italic, size, colour in the file's colour space, rise and horizontal scale. Rise is read from where glyphs sit, so superscripts raised by `Tm` and by `Ts` read the same. Typing follows the look of the character before; formatting with no selection sets the look of the next letters typed. ParaBar formats the selection, with superscript and subscript; agents format a range with `paragraph_set`'s `start`, `end` and `script`, and `paragraphs` gives `spans`. A line is kept when its text and its looks per character are unchanged. On the own path each look is set in its own file font where its face allows; on the installed path each look gets the chain for its family and face, so bold words in Arabic paragraphs stay bold. Old edits without spans draw as before. A face or colour formatted back to the file's takes the file's font and paint again (`RunLook::file`), so a toggle clicked twice is no change; a size given to all the text sets every span on the baseline; a look that starts or ends inside a joined word keeps the joins (runs that differ only in colour are shaped together, others with the text around them as context); `Tz` is set back to 100 after an own-font block. `edits-bench style-check` (1,509 paragraphs with more than one look in word, latex and real): a retype through the live editor gives no pixel above smoothing in 1,504 (99.7%, gate 99%); with every line forced to be set again, 1,472 (97.5%, gate 95%) keep every look after saving and reading back; a sentence rewrite loses a look in 18 (1.2%, at most 2%), each listed with its reason (Arabic families guessed by width, bold edges in joined Arabic, code cells that reflow, single lowered symbols). A line set again now also takes out the space Word draws after a paragraph's last letter (`Line::trail`): before, a word made bold before a period read back as "underlined ." `edits-bench text-type`, three runs interleaved with the stage's base build: typical p95 17.9, 18.1, 17.8 vs 17.7, 17.2, 17.3 ms (gate 50); largest block (sav1048.pdf p. 2) p95 12.5, 13.5, 14.9 vs 12.9, 12.4, 12.6 ms (gate 100, within 20% of the base on average); opening (the hole) p50 16.7-17.2 vs 14.2-14.5 ms. `edits-bench app` (latin-text-2000p, three sets of 5, interleaved): cold start 248, 246, 243 vs 248, 255, 255 ms; first page 343, 345, 338 vs 354, 351, 338 ms; scroll p95 7.0 vs 7.0 ms; no blank frames; sharp p95 19.0, 23.1, 20.2 vs 22.1, 22.2, 19.7 ms; zoom p95 78.2, 61.6, 75.2 vs 64.0, 76.1, 81.0 ms; memory 19.3-19.5 vs 18.7-19.5 MB. `core`, two runs: latin first sharp 46.4, 50.2 vs 48.0, 50.2 ms, zoom p95 17.8, 17.4 vs 17.5, 17.7 ms; vector-heavy first sharp 272.2, 274.0 vs 273.5, 274.7 ms, zoom p95 70.4, 69.9 vs 75.4, 71.7 ms. No regression. Checks against the stage's start: `damage-check` 0 of 624 edits changed the page outside the edit; `rewrite-check`, `content-check`, `arabic-check`, `text-check` and `group-check` unchanged; `own-check` 5,435 vs 5,433 paragraphs in the file's font, 61.41% vs 60.90% of glyphs in place, one missing letter 99.4% vs 99.3%. UI: `textedit.json`, `textedit-live.json`, `textedit-font.json`, `textedit-fallback.json`, `textedit-ar.json`, `textedit-style.json` and `textedit-select.json` pass; the last ran with its second launch replaced by the same open in the running app, because the reader's own edits was running, so the single-instance hand-off was not run. Agent: `tests/agent/spans.json` and `content.json` pass. `tests/close.ps1` passes.
- Known limits (stage 4): the retype gate (a) keeps every unchanged line by the kept-line rule, so it measures that rule; lines set again by a format change still move by the own layout's drift (with every line forced, 5.9% of mixed paragraphs are pixel-equal, reported for information). A long Arabic paragraph in Sakkal Majalla runs about 51-52 ms p95 per key, over the 50 ms typical gate for that one face; each look's font chain is built again on every key. Opening a paragraph (the hole) is about 20% slower at p50 than at the stage's start (about 14 vs 11-12 ms; not gated).
- Stage 5 done, gate not met (2026-12-07): Arabic paragraphs are edited in the file's own font from letter forms learned on the page. `textedit/fonts/forms.rs` gives each letter its joining type and form (isolated, initial, medial, final) by the Unicode joining rules over a word, skipping marks. `FormTable::learn` reads, per font and page, which code draws each (letter, form), lam-alef ligatures, each mark and its offset on its base, from the glyphs the page already shows; `shape` sets a word in visual order from them. A word the table cannot shape falls back whole to the installed chain (rustybuzz), so Arabic is never written unshaped. `OwnSource` decides for whole words (`covers_word`), and right-to-left paragraphs take the own path (`may_own` no longer refuses them, except right-to-left edits made before stage 5, `TextEdit::rtl_own` false, which stay installed until they are changed; `Paragraph::own_words` tells the front end). Right-to-left own lines are placed from the right edge, broken in logical order and put in visual order with the bidi algorithm, which also fixes the stage 2 limit (several Arabic words in one left-to-right line). A word whose written codes read back different from its text is wrapped in `/ActualText`. An own font's space is a code that maps to a space and draws no ink. The caret runs right to left over own lines (`OwnWord::edges` carry a direction; spaces use their visual place). The owner stopped the stage after the caret and live editor work (Task 6), so the gate work (Task 7) was not done. `edits-bench arabic-forms-check` (six `ar-report-*` Word files and the Chrome-made `arabic-mixed.pdf`, 56 right-to-left paragraphs, new command; `forms-check` is still the M5 form-fields check): own-font coverage 21.1% of inserted Arabic words (71 of 336; gate 80%, 0.0% at the stage's start), fidelity 89.8% (668 of 744 words that reached the own path; gate 95%), 86.3% of the 862 Arabic words reach the own path (0 at the start), round trip 66.1% of paragraphs by text (37 of 56; gate 99%, 41.1% at the start) and 89.3% by PDFium (50 of 56; gate 99%, 83.9%). All four fail. Per file, coverage is 18.8-25.0% in the Word files and 23.6% in `arabic-mixed.pdf`; every word on these pages shapes from learned forms (767 of 767), so the gap is words the own path hands to the installed chain: the check inserts one fixed sentence of six words per paragraph, and about 1 in 5 reaches the file's font (the Task 7 work, to find which forms are missing, was not done). On `corpus/files/real` (information only): 773 paragraphs, own words 21.2%, fidelity 53.3%, round trip 43.3% by text. `edits-bench text-type`, three runs interleaved with the stage's base build: typical p95 6.4, 6.4, 6.4 vs 14.8, 14.8, 14.9 ms (gate 50; less setting work after the own path took over); largest block (sav1048.pdf p. 2) p95 11.0, 11.7, 11.1 vs 10.5, 10.6, 11.1 ms (gate 100; +5%, limit 20%); opening a block (the hole) p50 14.3-14.5 vs 14.0-14.2 ms but p95 278-282 vs 81-84 ms at first. The final review found the cause: the family guess for Arabic fonts not installed laid all of a page's words out on one line with a huge max width, which tries every character for a break (quadratic, seconds on dense pages), and own fonts with their forms were read again with a full page layout on every open and every rebuild. Now the words are set on one unbounded line (the same widths), at most 200 of a font are measured, and the session keeps own fonts by base page until the base file changes. After the fixes, three runs interleaved with the base build: opening a block p50 12.9, 12.7, 12.9 vs 14.2, 14.1, 14.1 ms, p95 32.3, 31.3, 30.7 vs 82.7, 81.7, 81.3 ms; typing typical p95 6.6, 6.4, 6.5 vs 14.8, 14.6, 14.7 ms; largest p95 12.3, 11.0, 10.8 vs 11.0, 10.3, 10.7 ms (within 20%). Families read are unchanged (`style-check`, `arabic-check`), and every other check is as before. A two-line paragraph flush on both sides now reads as justified (`alignment_ltr`). `edits-bench app` (latin-text-2000p, three sets of 5, interleaved with the base build): cold start 583, 545, 547 vs 546, 543, 566 ms; first page 731, 681, 677 vs 684, 673, 668 ms (both over target on this machine with the reader's own edits running, as at the start); scroll p95 7.0 vs 7.0 ms; no blank frames; sharp p95 21.6, 22.4, 19.3 vs 21.2, 22.0, 24.0 ms; zoom p95 55.1, 54.1, 55.4 vs 59.1, 56.5, 56.5 ms; memory 286, 286, 291 vs 284, 288, 277 MB. `core`, two runs: latin first sharp 48.9, 45.0 vs 58.7, 47.1 ms, zoom p95 17.8, 16.8 vs 17.2, 17.2 ms; vector-heavy first sharp 264.3, 265.9 vs 282.4, 281.7 ms, zoom p95 74.5, 70.1 vs 72.6, 71.1 ms. No regression. Checks against the stage's start: `damage-check` 0 of 624 edits changed the page outside the edit; `rewrite-check`, `content-check`, `arabic-check` (987 of 1,609 lines), `text-check` and `group-check` (97.5%) unchanged; `forms-check` passes; `style-check` retype 1,504 (99.7%), looks kept 1,494 (99.0%, was 97.5%), rewrite loses 11 (0.7%, was 1.2%). `own-check` (on the corpus without synthetic/vector-heavy-5p.pdf) 4,956 paragraphs in the file's font (71.1%) vs 5,435 (78.0%), 61.18% vs 61.41% of glyphs in place, one missing letter 99.4% as before: the drop is expected, because a right-to-left paragraph now takes the own path only when the page's words shape, and the rest are set in the installed family. UI: `textedit.json`, `textedit-live.json`, `textedit-fallback.json`, `textedit-style.json` and `textedit-ar.json` pass; `textedit-font.json` on forms/fw4.pdf passes; `textedit-select.json` ran with its hand-off launch step left out (the reader's own edits was running): steps 1 to 5 on report-calibri.pdf and the Arabic steps 6 and 7 on ar-report-arial.pdf pass. Agent: `tests/agent/spans.json` and `content.json` pass. `tests/close.ps1` passes.
- Known limits (stage 5): the embedded font's own GSUB is not used, only forms learned from the page, so a letter form the page never drew (a subset keeps only the letters the page used) sends its word to the installed fallback; this is the main reason `arabic-forms-check` coverage is 21.1%, below its 80% gate. Fidelity (89.8% vs 95%) and the round trip (text 66.1%, PDFium 89.3% vs 99%) are also below their gates. In the installed fallback a letter followed by a mark gives its text to the mark glyph, so the letter reads back as U+FFFD (the `ال�مِللْم` misses). Other round-trip misses: a shadda or fatha typed on a letter (`المعدّل`, `محللَين`) read back with the letter doubled or changed, PDFium lacking a word in ar-report-traditionalarabic, and a Chrome paragraph that is not found again after saving (arabic-mixed.pdf). 3 Cairo-Bold words are not learned in the real files. In ar-report-simplifiedarabic a justified two-line paragraph with a short last line reads as right-aligned (from its lines alone it cannot be told from a ragged one), so edited lines come out shorter. Stage 6 is not started.
- Known limits (stages 1 and 2): the form caption rule (`goes_on`, a lower line that does not start with a capital) has no effect in caseless scripts such as Arabic forms; it waits for stage 6.
- Known limits: the O(n²) wall search in `content::layout` makes `own-check` on synthetic/vector-heavy-5p.pdf take over an hour, so that file is left out of `own-check` until the search is fixed.

---

## M12 "Courier": Agent control (release 1.1)

AI agents (Claude Code, Claude Desktop, any MCP client) use edits' features in the reader's running window, sharing its undo history and saves, through `edits.exe --mcp`. Design: [superpowers/specs/2026-12-04-agent-control-mcp-design.md](superpowers/specs/2026-12-04-agent-control-mcp-design.md); plan: [superpowers/plans/2026-12-04-agent-control-mcp.md](superpowers/plans/2026-12-04-agent-control-mcp.md).

- [x] MCP over JSON-RPC: initialize, tools/list, tools/call, ping, progress *(unit tests in `agent::rpc`)*
- [x] The bridge: `edits.exe --mcp` connects to the app's pipe, starts the app when none runs, reconnects after the app restarts *(unit tests in `agent::bridge`; `tests/agent/documents.json`)*
- [x] The host in the app: per-user local pipe, calls on their own tasks, front-end calls with time limits and progress *(unit tests in `agent::host`)*
- [x] Tool catalog and argument checks *(unit tests in `agent::tools`)*
- [x] Documents: open, new, close, save, undo, redo, tabs, go to *(`tests/agent/documents.json`, `busy-call.json`, `closed-tab.json`, `open-protected.json`)*
- [x] Reading: info, text, search, outline, links, page pictures, annotations, fields, paragraphs, objects, items, fonts, properties, hidden data, security, signatures *(`tests/agent/reading.json`)*
- [x] Comments *(`tests/agent/comment.json`)*
- [x] Pages, forms and signing *(`tests/agent/pages.json`, `forms.json`)*
- [x] Editing content: paragraphs, scans, objects, links, bookmarks, page items *(`tests/agent/content.json`; `edits-bench damage-check`)*
- [x] OCR and the Document tab: redact, protect, properties, clean, compress, export *(`tests/agent/document.json`, `ocr.json`)*
- [x] Writing documents *(`tests/agent/writer.json`)*
- [x] The reader stays in control: title-bar marker with recent calls and Disconnect, the setting *(`tests/ui/agent.json`, `design.json`)*
- [x] Robustness: every tool with random arguments, no hang and no panic *(`scripts/agent-fuzz.mjs`)*
- [x] Silent open: agents read files with no tab and no change to the window; closed when the agent disconnects *(`tests/agent/silent.json`)*

Done when: an agent can do through MCP everything the ribbon does, the reader sees it and can undo it, and `edits-bench core` and `app` are unchanged.

Notes:
- 69 tools (2026-12-04). Reading tools run in Rust on the engine; the rest run in the window through the ribbon's own functions, so the reader sees every change and Ctrl Z takes it back. Paths are relative to the agent's folder; files are replaced only with `overwrite`. Tests: 12 scenarios in `tests/agent` and `tests/ui/agent.json` pass; `agent-fuzz` (69 tools x 30 random calls, seed 7) answers every call with no panic; `tests/close.ps1` passes twice, with a new "agent connected" case. `damage-check` unchanged (618 edits, none outside the edit). fmt, clippy, `cargo test --workspace`, `cargo deny check licenses`, lint and check pass.
- Bugs found on the way: after applying redactions (or any whole-file rewrite) search still found the removed words, from the engine's text index and the viewer's text cache (`reload_with_password` drops the index now); a NUL in a password or file name panicked inside pdfium-render and ended the render thread (opening refuses it now); the viewer's viewport changes cancelled page renders an agent was waiting for. `tests/close.ps1` now gives the app its own WebView2 folder (with the reader's edits open, "search running" could not reach the debugging port).
- Benchmarks against the branch's base (M11 stage 1 with the same uncommitted M11 files), interleaved on the same machine with the installed edits open. `edits-bench app` on latin-text-2000p, three sets of 5: cold start 491, 483, 482 vs 482, 476, 484 ms; first page 639, 636, 635 vs 640, 637, 645 ms (both over the 600 ms target on this machine today); scroll p95 7.1 vs 7.1 ms; sharp p95 19.6, 23.0, 21.6 vs 22.4, 22.0, 22.7 ms; zoom p95 55.7, 47.6, 54.3 vs 56.1, 55.9, 52.8 ms; memory above the no-file start 295, 285, 282 vs 301, 297, 292 MB. `edits-bench core`, two runs each: latin first sharp 45.7, 50.5 vs 47.8, 48.2 ms, zoom p95 18.1, 18.9 vs 18.8, 17.2 ms; vector-heavy first sharp 268.6, 259.2 vs 266.6, 257.0 ms, zoom p95 63.3, 70.9 vs 70.7, 70.1 ms. No regression. The agent server never starts in bench mode and otherwise starts 1 s after the first page.
- The pipe is open to its owner only (2026-12-07, `agent/handles.rs`): its DACL names the user the app runs as and SYSTEM. Before, it had Windows' default DACL, and another signed-in user could connect read-only. Deferred: on a shared machine another user could still create the pipe name first, and the bridge does not check who serves it; link and bookmark targets on rotated pages or pages with an offset MediaBox; page setup of written documents.

---

## M13 "Lantern": English OCR (release 1.1)

English (Latin-script) OCR next to the Arabic OCR, with PaddleOCR PP-OCRv5 mobile ONNX models on the ONNX Runtime the app already uses. Plan: [superpowers/plans/2026-12-04-english-ocr.md](superpowers/plans/2026-12-04-english-ocr.md).

- [x] Task 0: choose and pin the English model files in `fetch-ocr.ps1`, record the milestone *(RapidOCR's PP-OCRv5 mobile detector and English recogniser, Apache-2.0)*
- [x] Task 1: reference outputs from RapidOCR
- [x] Task 2: Paddle DB detector
- [x] Task 3: English recogniser and words
- [x] Task 4: language option, direction per line, Auto
- [x] Task 5: the app, the dialog and the agent tool
- [x] Task 6: installer, benchmarks, docs *(speed and installer size accepted by the owner, 2026-12-07)*
  - Accepted: English OCR misses PRD 7's 1.5 s per page. At 300 dpi on 4 threads it takes 1.88 s per page (Arabic 1.81 s) on 10 clean pages, and up to 4.5 s on dense pages; the cost is the recogniser model itself (as fast as RapidOCR). Checked with `edits-bench ocr-speed --threads 4`.
  - Auto, the default, costs about the sum of both readers on English pages: it reads every line in Arabic, then reads again in English the lines Arabic is not sure of, which is nearly every line of an English page. On the 20-page Latin scan at 300 dpi on 4 threads, Auto takes 7.2 s per page, English 4.0 s and Arabic 2.9 s. On Arabic pages Auto costs about 5 % more than Arabic. The user guide tells readers to choose English for all-English documents (about twice as fast); the dialog remembers the last language chosen. Auto stays the default.
  - Installer: 59.99 MB (59,994,721 bytes, decimal MB; built 2026-12-07 from the branch with M11 stages 1-5) against PRD 7's 60 MB cap, so only 5,279 bytes of headroom are left (59.67 MB on 2026-12-04). The owner accepted going over the cap (2026-12-07), so no build checks it; `build-installer.ps1` prints the size.

Done when: English and mixed pages are recognised, Arabic results are unchanged (`cargo test -p edits-ocr`, `edits-bench ocr-parity`), and `edits-bench core` and `app` are unchanged.

---

## M14 "Relay": Agent tools from real tasks

Agents' MCP tools made to fit the work agents did with them in real tasks: fewer calls, shorter answers, and reports of what was drawn. From the owner's feedback of six real tasks (2026-12-07). Old calls keep working; new arguments are optional. The one change agents see is that listings are short by default (`full: true` gives 1.1's answers).

- [x] Short output by default: listings leave out rarely needed fields; `full: true` gives everything *(`tests/agent/short.json`; unit tests in `agent::direct`)*
- [x] Read many pages in one call: `page_text` takes a page range *(`tests/agent/page-range.json`; unit tests in `agent::direct`)*
- [x] `open` gives each page's size *(`tests/agent/open-sizes.json`; `agentgeom.test.mjs`, unit tests in `agent::host`)*
- [x] Stage 2: layout reports. `item_add`, `items_set`, `annotate` (text boxes) and `paragraph_set` say what was drawn: the box after layout, line count, wrapped, overflow, and for paragraphs what the new lines run over; `fit` grow or shrink for text boxes, tables and notes *(`tests/agent/layout-report.json`; unit tests in `report`, `session::items`, `session::live`, `model`; `agentgeom.test.mjs`)*
- [x] Move or change one item, or move a paragraph, without sending its contents again: `item_set` (`rect` or `move`), `paragraph_set` `move`; `object_set` already moved and resized and now says so *(`tests/agent/move.json`; unit tests in `session::text`)*
- [x] Several edits in one call, as one undo step: `batch` takes up to 100 edits of one tab (comments, paragraphs, items, objects, links, fields, scan lines, bookmarks, properties, signatures) and runs them in one turn of the edit queue; if one fails, those before it are taken back (`Session::begin_group`, `end_group`; undo and redo take every command of a step) *(`tests/agent/batch.json`; unit tests in `session`, `agent::tools`)*
- [x] Find paragraphs and items by their text, since paragraph ids change on saving: `find` (and `occurrence`) on `paragraph_set` and `item_set`, which answer with the id; `paragraphs` `find` lists only those with the text *(`tests/agent/find.json`; `agentfind.test.mjs`, unit test in `agent::direct`)*
- [x] Delete actions for text and items: `paragraph_set` `delete` (text "" still works), `item_set` `delete`; objects, links and comments already had theirs *(`tests/agent/delete.json`; unit test in `session::text`)*
- [x] Centre text boxes, items and paragraphs on the page or between the margins: `center: "page"` or `"margins"` on `item_add`, `item_set`, `annotate`, `annotation_update` and `paragraph_set` (margins: the document's /EditsMargins, else 72 pt) *(`tests/agent/center.json`; `agentgeom.test.mjs`, unit test in `session::text`)*
- [x] Highlights: one annotation per box: `annotate` `each` with `rects` *(`tests/agent/comment.json`)*
- [x] Writer: the allowed node and mark names in the descriptions and errors: `writer_set` names unknown nodes and marks with the allowed ones and answers `ignored` for attributes the editor drops; `writer_get` gives `nodes` and `marks` *(`tests/agent/writer.json`; `writercheck.test.mjs`)*
- [x] Tool descriptions say text is taken literally (text arguments, and the server's instructions)
- [x] Save a copy: the tab stays on its own file: `save` `copy` with `path` (`Session::save_copy`) *(`tests/agent/save-copy.json`; unit test in `session`)*
- [x] `open` takes PNG and JPEG pictures: made a one-page PDF beside the picture (or at `pdf_path`) and opened, answered as `made`; `new_document` answers with page sizes as `open` does *(`tests/agent/open-sizes.json`)*

Later (not in M14):
- Open, fill and export Word (.docx) files.
- Math layout (fractions, subscripts), and math text read in order.
- Tables on the page: find columns, add or remove one.
- Fill along lines: spread text over the dotted lines under a heading.
- Fill a form from a template: one copy per set of values.
- Find blanks on forms with no fields ("Name: ....").
- Writer: code blocks, cell backgrounds, keep together and keep with next, edits of one part of a document.
- OCR on silent documents.
- `page_text` falls back to OCR on scanned pages.
- Group questions with their options.
- Flatten annotations on saving.

---

## M15 "Ledger": Word documents

Open, read, fill, change, save and export Word (.docx) files, for readers and agents, built on WordCraft's own libraries (PRD 8.6). A Word tab shows the document laid out by WordCraft, through the PDF viewer; it is changed by the document's own commands, never as a PDF.

- [x] WordCraft's libraries in edits: `crates/edits-docx` (`wordcraft-docx`, `wordcraft-doc`, `wordcraft-pdf`, MIT OR Apache-2.0, pinned by rev), Rust 1.95; `cargo deny` passes (IJG allowed for jpeg-encoder, both storytold repos allowed), NOTICE credits them *(unit tests in `edits-docx`)*
- [x] Paragraphs (ids from WordCraft's paths, tables' cells too), new text in the first letter's look, removal, replace with or without case, content controls (text, check box, list) one or several in one step, undo as snapshots *(`crates/edits-docx/tests/docx.rs`: 10 tests, a protected file among them)*
- [x] Word tabs: a view PDF per change (`<data dir>/docx-view`, old views removed), no edit session, Ctrl+Z and Ctrl+Y on the document's history, Save writes the .docx through a temp file, Save As .docx or PDF, the ribbon's edit tools say "a Word document", a laying-out notice while opening, password prompt *(`tests/ui/docx.json`; unit tests in `docx`; `tests/close.ps1`)*
- [x] Agents: `docx_paragraphs`, `docx_set`, `docx_replace`, `docx_fields`, `docx_field_set`; `open`, `save` (.docx, copy, .pdf), `undo`, `redo` route Word tabs; every PDF edit and `batch` refused on them *(`tests/agent/docx.json`; unit test in `agent::tools`; `agent-fuzz`: every call answered)*
- [x] `edits-bench docx-fixtures` (the corpus's Word .rtf sources through WordCraft's RTF reader, a form, an 89-page report, a protected copy, broken files) and `docx-check`: read 3–8 ms and layout 6–93 ms a page-long file, 36 ms and 315 ms for the 89-page report; every file the same after a write and a read; broken files refused with a message, none over 30 s
- [x] Lam-alef and other ligatures read back in order from right-to-left runs PDFium reversed: the letters one glyph maps to share its box exactly, and come reversed when the run around them does (`reading.rs`); `text-check` unchanged. Before, the Arabic sources' words found in the view were 58–91%.
- [x] Words of the Arabic sources found in the view, at least 95% in every font: Arial 100%, Times New Roman 97.5%, Simplified Arabic 97.5%, Tahoma 96.3%, Traditional Arabic 95.8%, Sakkal Majalla 95.4% (were 91.5% and 87.3% for Simplified and Traditional Arabic). Four fixes in edits' reader (`reading.rs`), none in WordCraft's files: a lam-alef's neighbour tells the run's direction only when it sits beside it (a line's first lam-alef can come after the whole line); separate glyphs whose boxes overlap, as a small alef inside a ra, read right to left by their right edges, and a cluster's box covers all its letters; a word-wide space drawn in the gap is a word break even under a kaf's tail; a glyph PDFium could not place (a box far shorter than its font, squeezed against its left edge) hides only the gap on its right. `text-check`: one line of arabic-mixed.p1 (a vowelled line) reads better and its golden was updated: two spaces inside words gone, none lost. What is left on vowelled lines is marks put on the next letter ("الجهَْلُ").
- Speed: `edits-bench core` and `app` unchanged against release 1.1.0 run in turn on the same machine (cold start 443–452 ms against 453 ms; first page 598–614 ms against 597–604 ms; memory 280–288 MB above start against 283–289 MB: both builds miss these two gates on this machine today). The exe grew from 58.7 MB to 87.3 MB.

Later (not in M15):
- Edit a Word document's text in place, with the caret, and its styles.
- Headers, footers, text boxes and comments of Word documents for agents.
- Open .doc, .odt and .rtf (WordCraft reads them).
- Search in a Word tab finds what the view's text holds; when the reader's ligature gaps above are fixed, Arabic search finds every word.

---

## M16 "Margin": Compare two PDFs

The reader compares the open PDF with an older version and sees what changed: words added, removed and replaced, marked on the pages, listed and stepped through. Agents get the same list. The first PdfCraft import (PRD 6, item 4): its `pdfcraft-compare` diff over edits' own words, so Arabic compares by real words in reading order. Design: `docs/superpowers/specs/2026-12-14-compare-design.md`.

- [x] `crates/edits-compare`: words with boxes from edits' page text, tatweel ignored, diff by `pdfcraft-compare` (git dependency, MIT OR Apache-2.0, no further dependencies; NOTICE credits it). Two 89-page documents with nothing in common diff in 0.03 s, every other word different in 0.05 s (release), so no cap is needed *(7 unit tests in `edits-compare`)*
- [x] Command `compare_files`: the older file read beside the open one off the interface thread, with progress (`compare-progress`) and cancel (`compare_cancel`); a protected older file answers "needs a password" *(4 unit tests in `compare`, on the engine)*
- [x] Marks on the newer document's pages (green added, red removed, amber changed; a removed passage is a bar between the words around it), the Changes panel (list, previous and next, counts, close) and Swap (the other file in its own tab, with the same marks seen from it) *(`tests/ui/compare.json`, 8 checks, rotation included; `design.json` finds no control without a hover rule)*. Compare's code and panel load on first use: `edits-bench app` on latin-text-2000p against M15, four interleaved sets of 5, first page median 610 vs 622 ms, cold start 464 vs 467 ms (both builds over the 600 ms first-page target on this machine, as before)
- [x] Agent tool `compare` (`old` and `new`: tabs or silent documents; boxes in points, pages from 1; at most 500 changes listed, `more` names the rest; an unsaved edit is compared) *(`tests/agent/compare.json`; `agent-fuzz`: all calls answered, no panics)*
- [x] `edits-bench compare-fixtures` and `compare-check`: seven pairs with known changes, all ok. Release, read and diff: `long` (89 pages, one word) 809 + 12 ms, `unrelated` (62 pages each, nothing in common) 184 + 10 ms, `cmp` (the UI pair) 32 + 0.5 ms; the 10 s limit is far off
- [x] Speed: `edits-bench core` and `app` unchanged. `edits-core` has no change; `core` on latin-text-2000p passes (open to first page sharp 62 ms, zoom p95 23 ms, scrolled page p95 12 ms). `app` on latin-text-2000p, final build against M15 in turn: cold start 427, 443 vs 424, 430 ms; first page 564, 569 vs 559, 565 ms; scroll p95 7.1 vs 7.1 ms; memory above start over its target on both, as before. Full checks: fmt, clippy, `cargo test --workspace` (589 passed), `cargo deny check licenses`, lint, type check, release build, all 28 agent scenarios, `tests/ui/compare.json`, `design.json`, `agent.json`, `tests/close.ps1`, `text-check`. `agent::host::tests::disconnect_ends_connections_and_stop_closes_the_pipe` failed about once in ten runs: the test disconnected before the ping was answered, and checked the pipe once although its last instance closes a moment after the host stops. The test now waits for both; 0 failures in 60 runs


## PdfCraft imports (M17 to M26)

The rest of storytold's PdfCraft (`../refs/pdfcraft`, MIT OR Apache-2.0), one crate per milestone, in the order agreed after M16. Each comes in as M16's compare did: a git dependency pinned by revision, never copied into the tree; edits' own reader and session stay the source of truth; a ribbon command, an agent tool, a UI scenario, an agent scenario and an `edits-bench` check; English and Arabic interface text; `cargo deny check licenses`, `edits-bench core` and `app` before and after, with the exe size noted. A crate whose work needs a change to the file goes through the session (undo, recovery, the screen showing what will be saved), never around it. NOTICE credits each.

Eight of the ten (`sign`, `preflight`, `a11y`, `xfdf`, `audit`, `measure`, `xfa`, `print`) are built on PdfCraft's object layer, `pdfcraft-cos`, and need M17 first. `export` and `js` are not, and can be done before it if wanted.

## M17 "Common ground": one craft-libs for WordCraft and PdfCraft

`pdfcraft-cos` needs hayro-syntax patched from craft-libs at rev 9888a585; edits' Word support (M15) needs krilla patched from craft-libs at rev 823197fc. Cargo takes one patch per crate for the whole workspace, so the two cannot both build.

- [x] Find one craft-libs revision that both WordCraft (at the rev M15 pins) and PdfCraft (at the rev in `../refs/pdfcraft`) build against, or newer revisions of both that share one; ask storytold if none does. Never fork or copy craft-libs into the tree. *823197fc, the rev WordCraft pins: 9888a585 is a 12-commit side branch whose only vendored change (an accent fix) 823197fc also has, and both hold PdfCraft's hayro-syntax patch. `pdfcraft-cos` and the seven crates built on it (sign, preflight, a11y, xfdf, audit, measure, xfa) pass `cargo check` against it. Newer revisions don't share one either: PdfCraft's newest pins 3d597d24, on a third branch. craft-libs' own crates (`craft-pdf` and six others) still come in at both revs, because Cargo can't repoint a git source; they don't clash and cost only size, and storytold could put both apps on one line. Notes: docs/m17-craft-libs.md*
- [x] `cargo tree -d` shows one krilla and one hayro-syntax *(krilla 0.8.2 and hayro-syntax 0.7.2, both from 823197fc; Typst 0.14's krilla 0.5 and hayro 0.4 are other versions. Only krilla is patched today: the first PdfCraft crate that reads content adds hayro-syntax and hayro-jbig2 at the same rev, or `craft-pdf` fails on crates.io's hayro-syntax, which was the clash)*
- [x] A bridge crate `edits-craft`: the document as on screen (base file plus the session's update, protected files decrypted with the session's key) opened as a `pdfcraft_cos` document, read only, with a test on the corpus (every file opens or fails cleanly, never panics or hangs) *(`open_session`, `Shown`, a panic in the reader comes back as an error; 4 unit tests. `edits-bench craft-check`, one process per file: of 187 corpus files, 177 open and 10 are refused cleanly, none crash or hang. In all 113 that edits can edit, PdfCraft sees an unsaved square added on page 1 and the same pages. The 500 MB file opens in 360 ms, others under 80 ms)*
- [x] M15 unchanged: `docx-check` (every font at 95% or more), `tests/ui/docx.json`, `tests/agent/docx.json`; `edits-bench core` and `app` unchanged *(no existing `Cargo.lock` entry changed and the app doesn't link `edits-craft`; exe 87,606,272 bytes before and after. `docx-check` gives M15's figures (Arial 100% to Sakkal Majalla 95.4%), and both scenarios pass. `core` on latin-text-2000p passes. `app` against bf21dad, three sets in turn: cold start median 505 vs 545 ms, first page 672 vs 647 ms, scroll p95 7.1 vs 7.1 ms. Cold start, first page and memory are over target on both builds on this machine today. fmt, clippy, `cargo test --workspace` (596 passed) and `cargo deny check licenses` all pass)*

Found for later: `pdfcraft-print` (M26) and `pdfcraft-js` (M24) don't resolve beside edits today. craft-libs' `craft-i18n` and boa ask for ICU ~2.3, and edits' lock has 2.4.

## M18 "Seal": certificate signatures (`pdfcraft-sign`)

PRD 6 item 3. Sign with a certificate (PAdES B-B, `ETSI.CAdES.detached`, from a .pfx/.p12 file) and check the signatures a file already has. Today edits only places signature pictures (M5).

- [x] Signature fields listed with who signed, when, and whether each is valid, intact and covers the whole file (changes after signing named) *(`edits-craft::sign::signatures`, `src-tauri/src/sign.rs` `signatures_check`; inspects the document as on screen including unsaved edits, reports status, intact, whole, named changes and whether permitted, issuer, date, reason, location and PdfCraft's details)*
- [x] Sign: pick a certificate file and its password, a field or a box to draw; the signature is an incremental save after the session's update, so nothing signed is written again. The appearance can carry the signer's picture from `signatures.json` *(`Session::save_through`, `edits-craft::sign::sign_session`, `SignCertDialog.svelte`, `viewer.ts` `certsign` box-drag tool; picture decoded to straight RGBA for `Graphic::Image`; non-Latin text falls back cleanly without breaking signing)*
- [x] A signed file is never rewritten by protect, redact, clean or compress without saying that the signatures will break *(backend guard in `document.rs` refuses rewriting signed files unless `allow_break_signatures: true`; Protect, Clean, Compress and Apply Redactions dialogs check `doc_is_signed` and require an explicit confirmation checkbox; plain `save_doc` uses `Session::save_appending` when pages were deleted from a signed file)*
- [x] Sidebar or Document tab: a Signatures panel; agent tools `signatures_check` and `sign_certificate` *(`SignaturesPanel.svelte` lazy-loaded in the sidebar with `seal` icon; Document tab Security group adds `Certify…` and `Signatures`; agent tools `signatures_check` in `direct.rs` and `sign_certificate` plus `break_signatures` guards in `agent-document.ts`; `tests/ui/sign-cert.json`, `tests/ui/protect.json`, `tests/ui/design.json` and `tests/agent/sign-cert.json` pass)*
- [x] RSA through aws-lc-rs: check its licence (`cargo deny`) and the build on Windows; the exe size noted *(`aws-lc-rs` 1.20.0 / `aws-lc-sys` 0.48.0, Apache-2.0 / ISC / MIT-0; `cargo deny check licenses bans sources` passes; builds cleanly on Windows; `hayro-syntax` and `hayro-jbig2` patched at 823197fc as noted in M17; release `edits.exe` is 92,345,344 bytes / 88.1 MiB, +4.5 MiB over M17's 87,606,272 bytes; `edits-bench app` on latin-text-2000p: cold start 459.7 ms, first page 582.4 ms, scroll p95 9.1 ms, sharp p95 23.8 ms, zoom p95 56.5 ms; 598 workspace tests pass)*
- [x] `edits-bench sign-check`: test certificates made by the bench, signed files opened in Acrobat Reader by hand once *(`edits-bench sign-check` passes all 14 checks in 2.2 s — RSA-2048, ECDSA P-256 with picture appearance, multi-signer incremental updates, existing unsigned field, AES-256 protected file, tampering, wrong password, Arabic signer fallback — and writes sample PDFs to `corpus/files/sign-check`; checked by hand)*

## M19 "Archive": PDF/A checks (`pdfcraft-preflight`)

PRD 6 item 5, first half. Check a file against PDF/A-2b and PDF/A-3b and list what fails, in plain words.

- [ ] Document tab: PDF/A check with the level; the issues listed with their pages, in English and Arabic (the crate's wording goes through `i18n`, not shown raw)
- [ ] Agent tool `pdfa_check`
- [ ] `edits-bench pdfa-check` on the corpus: files that declare PDF/A, files that do not, damaged files (no panics)
- [ ] Not in this milestone: converting to PDF/A (a later milestone if wanted)

## M20 "Reach": accessibility check (`pdfcraft-a11y`)

PRD 6 item 5, second half. The 32 rules of Acrobat's Accessibility Checker in its seven categories: passed, failed, needs a manual check, or skipped, with the pages and elements at fault, and the report as HTML.

- [ ] Document tab: Accessibility check; results grouped by category in a panel, each finding taking the reader to its page
- [ ] The fixes that are plain changes (document language, title shown in the title bar) offered as session edits with undo; nothing else changed
- [ ] Arabic documents: right-to-left reading order and language checked the same way; a hand-checked Arabic Word export in the corpus as the test file
- [ ] Agent tool `accessibility_check`; `edits-bench a11y-check` on the corpus

## M21 "Flow": export to Word, HTML, RTF and Markdown (`pdfcraft-export`)

PRD 6 item 6, first half. Not built on `pdfcraft-cos`: its input is pages of paragraphs (text, box, size, bold, italic) and pictures in reading order, which edits makes from its own content model (M7, M11) as it made words for compare. May be done before M17.

- [ ] Pages from edits' paragraphs (`Line::logical` for Arabic, so text stays in logical order), pictures from the content model
- [ ] Export dialog: Word (.docx), HTML, RTF, Markdown beside the PNG, JPEG and text it has
- [ ] The .docx opens in edits' own Word view (M15) and in Word; Arabic paragraphs are right to left
- [ ] Its craft-libs crates (docx, html, rtf, xml, zip and others) at PdfCraft's revision build beside WordCraft's; if they clash, this milestone waits for M17
- [ ] Agent tool `export` gains the formats; `edits-bench export-check`: the Arabic and English Word sources in `corpus/files/word` round-tripped, words found in the export

## M22 "Exchange": comments and form data in and out, and the redaction audit (`pdfcraft-xfdf`, `pdfcraft-audit`)

Comments and form data to and from other apps (XFDF, FDF, XML, CSV), and a check that redaction really removed what it covers.

- [ ] Export comments (XFDF) and form data (XFDF, FDF, XML, CSV); import them as session changes with one undo step
- [ ] Comments from Acrobat keep their geometry, colours, authors, dates and replies; edits' own comment kinds round-trip
- [ ] Redaction audit: covered text still there under a filled box, and redaction marks never applied, listed with pages; offered before saving a file with marks, and as a Document tab command
- [ ] Agent tools `comments_export`, `comments_import`, `redaction_audit`
- [ ] `edits-bench xfdf-check` (round trip on the corpus) and `audit-check` (files redacted by edits pass; a box drawn over text fails)

## M23 "Rule": measuring (`pdfcraft-measure`)

Calibrated distance, perimeter and area on drawings, saved as standard measurement annotations other readers show.

- [ ] Comment tab: Distance, Perimeter and Area tools; a scale per page (for example 1 cm = 1 m) read from the file or set by the reader
- [ ] Results shown while drawing and kept as line, polyline and polygon annotations with /Measure, in the session with undo
- [ ] Agent tool `measure`; UI scenario on a drawing from the corpus

## M24 "Script": JavaScript in forms (`pdfcraft-js`)

Field scripts (format, keystroke, validate, calculate), button actions and document scripts, in boa (a JavaScript engine in Rust). Not built on `pdfcraft-cos`; may be done before M17.

- [ ] Scripts run off the interface thread with a time limit; a script that loops or fails never hangs the app, and its error is shown once
- [ ] Calculated fields update as the reader types; formats (dates, numbers, currency) and validation as Acrobat does them
- [ ] A setting turns scripts off; files from the internet ask first
- [ ] boa's licence checked, and its size: the exe size before and after noted, and `edits-bench app` start-up unchanged (the engine loads only when a file has scripts)
- [ ] `edits-bench js-check` on forms with scripts in the corpus

## M25 "Template": XFA forms (`pdfcraft-xfa`)

Dynamic XFA forms show a "requires Adobe Reader" page in most readers. This crate lays out the XML template as ordinary pages and fields.

- [ ] An XFA form opens as its real pages and fields (shown as a converted copy: the reader is told, and saving writes a new file, never over the original without asking)
- [ ] Fields fill and save with edits' own form code (M5)
- [ ] `edits-bench xfa-check` on XFA files added to the corpus (static and dynamic), damaged ones included

## M26 "Press": print layouts (`pdfcraft-print`)

Print as Acrobat's Print dialog lays out sheets: fit, actual size, shrink, custom scale, several pages per sheet, booklets, posters.

- [ ] The print dialog gains page sizing, pages per sheet and booklet; the sheets are made by `impose` and printed as edits prints now (`print.ts`), or sent to the printer as PDF if that proves better
- [ ] Previews of the sheets before printing
- [ ] `edits-bench print-check`: sheets for each layout on the corpus, checked for page count and placement

---

## Paper: the interface in the brand

Design: docs/superpowers/specs/2026-12-14-ui-redesign-design.md. Plan: docs/superpowers/plans/2026-12-14-ui-redesign.md.

- [x] Our own icon set in place of Kubai: 98 icons on a 24 grid, one 1.75 stroke, square ends; coral only for a cursor, yellow only on the highlighter (`scripts/gen-icons.mjs`, `--sheet` for a contact sheet)
- [x] Themes Paper (light) and Graphite (dark); IBM Plex Sans Arabic as the interface's type, preloaded *(found only at layout it cost the first page 10 ms; preloaded, `edits-bench app` on latin-text-2000p against M16, four interleaved sets of 5: first page median 316 vs 324 ms, cold start 225 vs 232 ms, sharp after scroll, zoom and memory unchanged)*
- [x] Title bar, ribbon, sidebar, status bar and floating bars restyled; the caret is coral *(`tests/ui/look.json` shoots both themes in English and Arabic; design, shell, annotate, navigate, compare, docx, textedit, organize, items and agent scenarios pass; `design.json` finds no control without a hover rule)*
- [x] Graphite one step darker (bars `#1C1B19` on `#161513`); spacing and surfaces evened out: Settings and dialogs on raised cards with 12 px corners and no gradients, the tool hint on the status bar instead of a loose ribbon row, status bar edges in line with the ribbon, thin scrollbars in the theme's colour
- [x] Home page rebuilt: a greeting and one line, opening a file as the large panel, four ways to make something new with a line each, recent files as a quiet list with a one-line empty state *(`writer.json` and the recent list's hooks kept; `edits-bench app` against M16, three interleaved sets: first page 583 vs 590 ms, cold start 445 vs 453 ms, the rest unchanged)*
- [x] Named groups under the ribbon's commands (Mark up, Approve...): 19 groups on Home, Comment, Insert, Document and View, names in English and Arabic under each run; as the ribbon narrows, tool labels fold first, then every label, and the names last (they mostly add height) *(`tests/ui/ribbon-groups.json`; design, look, annotate, document, items, sign and redact pass; `edits-bench app` on latin-text-2000p against the build before, three interleaved sets: first page median 563 vs 571 ms, cold start 436 vs 437 ms, sharp after scroll 22.7 vs 24.9 ms, zoom unchanged; the memory target, 240 MB over 200, fails on both builds)*

## After 1.0

See PRD section 6. First in line: macOS (Apple Silicon) and Linux builds.
