# Word Documents (M15) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** edits opens, shows, fills, saves and exports Word (.docx) files, and agents do the same over MCP, built on WordCraft's own libraries.

**Architecture:** A new crate `edits-docx` wraps WordCraft's crates (MIT OR Apache-2.0): `wordcraft-docx` reads and writes .docx into a `wordcraft_doc::Document`, `wordcraft-pdf` lays it out and writes a PDF. The app keeps one `DocxDoc` per Word tab and shows it through the existing viewer as a generated PDF (a view file in the data dir, reopened after each change), so rendering, page text, search and page pictures need nothing new. The view is never edited as a PDF: Word tabs have no PDF editor, and agents change them with `docx_*` tools; undo is a snapshot history inside `DocxDoc`.

**Tech Stack:** Rust 1.95 (workspace pin raised from 1.88), `wordcraft-docx`, `wordcraft-doc`, `wordcraft-pdf` (git, pinned), PDFium for display, Tauri commands, Svelte shell, the M12 agent host.

**Spec:** this plan; the decision is in the conversation of 2026-12-13 and is written into PRD section 8.6 by Task 6. Sources: `D:\07_Projects\refs\wordcraft` (rev `7374341f4754ab27e21ed29d8810944c40e3990b`) and `D:\07_Projects\refs\craft-libs` (rev `823197fcff9ec689f6e09abca9d6976f64f06f84`, which wordcraft pins).

## Global Constraints

- WordCraft crates come in as git dependencies at rev `7374341f4754ab27e21ed29d8810944c40e3990b`, never copied into the tree; `cargo deny check licenses` must pass. Never PDFCraftTool/pdfcraft (AGPL).
- Attribution: WordCraft and craft-libs are named in `NOTICE`/`ATTRIBUTION` (MIT OR Apache-2.0, "WordCraft contributors").
- `rust-version = "1.95"` in the workspace; Tauri plugin versions stay as they are.
- Arabic is never written unshaped: WordCraft shapes with harfrust (HarfBuzz port); the CLAUDE.md rule names it for Word export.
- The interface never waits on layout: `DocxDoc` work runs on `spawn_blocking`, never on the render thread or the UI.
- Malformed .docx files never crash or hang: errors come back as messages; a file that hangs or panics goes into `corpus/files/docx/bad`.
- `edits-bench core` and `app` unchanged (PDF paths untouched); report numbers.
- Plain, short sentences in docs and UI text; English and Arabic strings for every new UI key.

## Review Focus

- A .docx that is password protected: asks for the password (WordCraft `read_with_password`), wrong password says so, never a panic.
- A big .docx (100+ pages): opening shows a "laying out" state and the UI stays responsive; layout time is reported by `docx-check`.
- Arabic and mixed paragraphs: text set through `docx_set` keeps logical order and reads back the same from the PDF view (`docx-check` round trip).
- Saving a Word tab over its own file while it is open, and Save As .pdf: the .docx is written through a temp file and rename; the view PDF is never what is saved as .docx.
- Editing tools on a Word tab (ribbon or agent `annotate`, `paragraph_set`, ...) are refused with "a Word document: use docx_* tools or save as PDF", never applied to the view file.

---

## File Structure

- `Cargo.toml` (workspace): rust-version, git deps.
- `crates/edits-docx/` (new): `src/lib.rs` (`DocxDoc`), `src/paras.rs` (paragraph ids, listing, set text), `src/fields.rs` (content controls), `src/history.rs` (snapshots), `tests/docx.rs`.
- `src-tauri/src/docx.rs` (new): state, commands, view files.
- `src-tauri/src/agent/tools.rs`, `ui/src/agent-docx.ts` (new), `ui/src/agent-docs.ts`, `ui/src/agent-util.ts`.
- `ui/src/api.ts`, `ui/src/App.svelte` (open, tab kind, no editor, save), `ui/src/i18n.svelte.ts`.
- `crates/edits-bench/src/docx.rs` (new): `docx-fixtures`, `docx-check`.
- `tests/agent/docx.json`, `tests/ui/docx.json`; docs.

---

### Task 1: Toolchain and the WordCraft libraries build in edits

**Files:**
- Modify: `Cargo.toml` (rust-version 1.95; `[workspace.dependencies]` wordcraft-docx, wordcraft-doc, wordcraft-pdf by git rev), `deny.toml` if new licences appear (only permissive ones may be added), `NOTICE`/attribution file.
- Create: `crates/edits-docx/Cargo.toml`, `crates/edits-docx/src/lib.rs`, `crates/edits-docx/tests/docx.rs`.

**Interfaces:**
- Produces: `edits_docx::DocxDoc::from_bytes(bytes: &[u8], password: Option<&str>) -> Result<DocxDoc, DocxError>`, `DocxDoc::to_pdf(&self) -> Result<Vec<u8>, DocxError>`, `DocxDoc::to_docx(&self) -> Result<Vec<u8>, DocxError>`, `DocxDoc::from_text(text: &str) -> DocxDoc` (tests and new files), `DocxError` (thiserror, `Read(String)`, `Write(String)`, `Password`, `Io`).

- [ ] **Step 1:** Test `a_written_document_reads_back_and_lays_out`: `DocxDoc::from_text("Hello\nمرحبا بالعالم")`, `to_docx`, `from_bytes`, `to_pdf`; assert the PDF starts with `%PDF`, and that `edits_core` opens it with 1 page whose text contains `Hello` and `مرحبا بالعالم` (logical order).
- [ ] **Step 2:** Run `cargo test -p edits-docx`: fails (crate empty).
- [ ] **Step 3:** Add the deps and implement the four functions over `wordcraft_docx::read_with_password`, `write`, `wordcraft_pdf::export(doc, &PdfOptions::default())`, `wordcraft_doc::edit::Fragment::from_text(..).to_document()`. Font setup is whatever `wordcraft-pdf` needs on Windows (system fonts); record it in the crate docs.
- [ ] **Step 4:** Pass; `cargo deny check licenses` passes; `cargo clippy --workspace --all-targets -- -D warnings`; release build size and clean build time noted for the milestone entry.
- [ ] **Step 5:** Commit "M15: WordCraft libraries; Rust 1.95".

### Task 2: Paragraphs, replace, fields and history in `DocxDoc`

**Files:**
- Create: `crates/edits-docx/src/paras.rs`, `src/fields.rs`, `src/history.rs`; Test: `crates/edits-docx/tests/docx.rs`.

**Interfaces:**
- Consumes: Task 1.
- Produces:
  - `DocxPara { id: String, text: String, style: Option<String>, in_table: bool }`; ids are body paths, `"3"` for the fourth body block, `"5.t1.2.0"` for paragraph 0 of cell (row 1, column 2) of table block 5; stable while the document is not changed above them.
  - `DocxDoc::paragraphs(&self) -> Vec<DocxPara>` (body, tables in order; headers and footers not in this milestone).
  - `DocxDoc::set_paragraph(&mut self, id: &str, text: &str) -> Result<(), DocxError>`: new text in the look of the paragraph's first character; `""` empties it.
  - `DocxDoc::replace(&mut self, find: &str, with: &str, all: bool, match_case: bool) -> Result<usize, DocxError>`: within paragraphs, keeps each match's first character's look.
  - `DocxField { name: String, kind: String, value: String }`, `DocxDoc::fields(&self)` (content controls by tag, else title), `DocxDoc::set_field(&mut self, name: &str, value: &str) -> Result<(), DocxError>` (plain-text and rich-text controls, check boxes "true"/"false", drop-downs by item text).
  - `DocxDoc::undo(&mut self) -> bool`, `redo(&mut self) -> bool`, `dirty(&self) -> bool`, `mark_saved(&mut self)`, `can_undo`, `can_redo`; every change is one step (snapshot of `Document`, at most 100 kept).

- [ ] **Step 1:** Tests: `paragraphs_list_body_and_table_cells` (a document with two paragraphs and a 2x2 table built through `wordcraft_doc` gives ids `0`, `1`, `2.t0.0.0` ...); `set_paragraph_keeps_the_look` (bold first run stays bold after `set_paragraph`, read back through `to_docx`/`from_bytes`); `replace_counts_and_keeps_arabic_order` ("الاسم: ____" replaced by "الاسم: علي", count 1, logical text read back); `fields_fill_content_controls` (a text control tagged `name` set to `Ada`, written and read back); `one_change_one_undo_step` (set, replace, undo twice restores the original text; redo; `dirty` false after `mark_saved`).
- [ ] **Step 2:** Run: fail.
- [ ] **Step 3:** Implement with `Document::plain_text`, `delete_range`, `insert_text`, `walk_controls`, `Pos::new(StoryRef::Body, path, off)`.
- [ ] **Step 4:** Pass; clippy.
- [ ] **Step 5:** Commit "M15: paragraphs, replace, fields and undo in Word documents".

### Task 3: Word tabs in the app (Rust)

**Files:**
- Create: `src-tauri/src/docx.rs`; Modify: `src-tauri/src/lib.rs`.

**Interfaces:**
- Consumes: Task 2.
- Produces (Tauri commands, all `spawn_blocking`):
  - `docx_open(path: String, password: Option<String>) -> DocxOpened { info: DocInfo, status: DocxStatus }`: reads the file, writes the view PDF to `<data dir>/docx-view/<hash of path>-<n>.pdf`, opens it on the engine (the `DocId` keys `DocxState`).
  - `docx_paragraphs(doc)`, `docx_set(doc, id, text)`, `docx_replace(doc, find, with, all, match_case) -> usize`, `docx_fields(doc)`, `docx_field_set(doc, name, value)`, `docx_undo(doc)`, `docx_redo(doc)`: each change writes a new view file and `Engine::reload(doc, Some(view))`, deletes the old one, and answers `DocxChanged { status: DocxStatus, info: DocInfo }`.
  - `docx_save(doc, path: Option<String>, pdf: bool) -> DocxStatus`: .docx through temp file and rename (`edits_edit::temp_path_for`); `pdf: true` copies the current view to `path`.
  - `docx_close(doc)`: drops state and view file. `DocxStatus { path, dirty, can_undo, can_redo, pages }`.
- [ ] **Step 1:** Unit tests in `docx.rs` for view file naming and cleanup (`view_path`, old view removed after a change).
- [ ] **Step 2–4:** Implement; test; clippy. A Word tab never gets an `edit.rs` session (`with_session` refuses its `DocId`: "a Word document").
- [ ] **Step 5:** Commit "M15: Word tabs in the app".

### Task 4: Word tabs in the front end

**Files:**
- Modify: `ui/src/api.ts`, `ui/src/App.svelte`, `ui/src/i18n.svelte.ts`; Create: `tests/ui/docx.json`.

**Interfaces:**
- Consumes: Task 3.
- Produces: `Tab.docx: true`; `openDocx(path)` in App, used by the open dialog (filter adds `docx`), drag and drop, `open-files`, recent files. `makeViewer(id, info, { editable: false })` leaves `v.editor` null. Ctrl+Z/Ctrl+Y call `docx_undo`/`docx_redo` on Word tabs; Save writes the .docx; Save As offers .docx and .pdf. The ribbon's editing commands show "a Word document" notice instead of acting. New i18n keys `docx.readonly`, `docx.saveAsPdf`, `docx.layingOut` in English and Arabic.
- [ ] **Step 1:** `tests/ui/docx.json` on a fixture from Task 6 (Task 6's generator runs first in this task): opens it, page count, text of page 1 via `__viewer`, the Comment tab's highlight shows the notice, Save As PDF writes a file.
- [ ] **Step 2–4:** Implement; `npm run lint`, `npm run check`; run the UI test; `tests/close.ps1`.
- [ ] **Step 5:** Commit "M15: Word tabs in the front end".

### Task 5: Agent tools for Word documents

**Files:**
- Create: `ui/src/agent-docx.ts`, `tests/agent/docx.json`; Modify: `src-tauri/src/agent/tools.rs`, `ui/src/agent.ts`, `ui/src/agent-docs.ts`, `ui/src/agent-util.ts`.

**Interfaces:**
- Consumes: Tasks 3–4.
- Produces tools: `open` accepts `.docx` (answers `docx: true`); `docx_paragraphs {tab, find?}`, `docx_set {tab, id | find, occurrence?, text | delete}`, `docx_replace {tab, find, with, all?, match_case?}` → `{count}`, `docx_fields {tab}`, `docx_field_set {tab, field, value}` (or `values: {name: value}` for many in one step); `undo`, `redo`, `save` (with `path` ending .pdf: a PDF copy; `copy`) route to Word tabs; `page_text`, `page_image`, `search`, `info` work on the view as for PDFs; every PDF editing tool and `batch` answer "tab N is a Word document: use docx_set, docx_replace or docx_field_set". `agentFind`'s `pickByText` serves `docx_set` `find`.
- [ ] **Step 1:** `tests/agent/docx.json`: open fixture; `docx_paragraphs`; `docx_set` by find; `page_text` shows the new text; `docx_replace` count; `docx_field_set` on the form fixture; `annotate` refused; undo restores; `save` .docx and reopen shows the change; `save` to `out.pdf` writes a PDF that `open` reads.
- [ ] **Step 2–4:** Implement; run the scenario, `agent-fuzz` (no panic, every call answered), unit tests in `agent::tools`.
- [ ] **Step 5:** Commit "M15: agent tools for Word documents".

### Task 6: Fixtures, checks and docs

**Files:**
- Create: `crates/edits-bench/src/docx.rs`; Modify: `crates/edits-bench/src/main.rs`, `docs/milestones.md` (M15 section), `docs/PRD.md` 8.6, `docs/user-guide.md`, `CLAUDE.md`.

**Interfaces:**
- Produces: `edits-bench docx-fixtures` writes `corpus/files/docx/` (the six `ar-report-*` and `report-*` Word sources from their `.rtf` through WordCraft's RTF reader and docx writer, a form with content controls, a 120-page generated report, a protected copy `report-user-1234.docx`); `edits-bench docx-check` reports per file: read ms, layout ms, pages, text of the view against the `.txt` source (share of words found, gate 95%), round trip (read, write, read: same paragraph texts, gate 100%), and that no file panics or takes over 30 s.
- [ ] **Step 1:** Run `docx-fixtures`, then `docx-check`: record numbers.
- [ ] **Step 2:** `edits-bench core` and `app` on this branch and on `m14-mcp-feedback`, interleaved (no change expected).
- [ ] **Step 3:** Docs: M15 checklist with results; PRD decision (WordCraft libraries, Rust 1.95); CLAUDE.md architecture note (Word tabs, `edits-docx`, view files, harfrust rule); user guide section "Word documents".
- [ ] **Step 4:** Full checks: fmt, clippy, `cargo test --workspace`, `cargo deny check licenses`, lint, check, all agent scenarios, `tests/close.ps1`.
- [ ] **Step 5:** Commit "M15: Word document checks and docs".
