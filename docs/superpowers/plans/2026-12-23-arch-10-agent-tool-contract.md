# Architecture Plan 10: Agent Tool Contract in Rust

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Establish Rust (`src-tauri/src/agent/`) as the single source of truth for the MCP agent tool contract: move `batchable` into the `tool!` catalog and delete the dead TS `BATCHABLE` list; move the 7 pass-through tools (`export`, `print_layout`, `comments_export`, `pages_extract`, `split`, `merge`, `images_to_pdf`) to `Route::Rust` with typed `Deserialize` argument structs; consolidate path resolution (`agent_path`), `find` text normalisation (with NFC), and `page_sizes` in Rust; route `pdfa_check` and `accessibility_check` through `json_of` + `to_points` + `compact`; and audit/tighten `to_points` key-name scaling.

**Architecture:**
- `src-tauri/src/agent/tools.rs` adds `pub batchable: bool` to `Tool` (set in `tool!`) and drops the separate `BATCHABLE` array; `ui/src/agent.ts` drops its dead `BATCHABLE` duplicate.
- New `src-tauri/src/agent/files.rs` (keeping `direct.rs` well under 1,000 production lines) owns `agent_path` / `check_overwrite`, shared page-size/paper tables, and the 7 `Route::Rust` file-output tools with `#[derive(Deserialize)]` argument structs. `export::run_export` accepts a progress callback + cancel flag so `export` streams MCP `notifications/progress` directly without a Tauri event round trip.
- New `src-tauri/src/agent/find.rs` owns the single NFC + lowercase + space-collapsed `norm_text` normaliser and `pick_by_text` matcher (fixing the confirmed NFC defect in `direct.rs:272-275`), exposed to TS via `agent_pick_text` and used by `direct.rs` (`paragraphs`) and `docx.rs` (`docx_paragraphs`).
- `host::page_sizes` returns a typed `PageSizesSummary` shared by `open_silent` and a new Tauri command `agent_page_sizes`, replacing `ui/src/agentgeom.ts`'s `pageSizes`.
- `direct.rs` replaces the hand-built JSON loops for `pdfa_check` and `accessibility_check` with `json_of` + `pages_from_one` / `to_points` + targeted field stripping/compaction, and restricts `to_points` scaling after auditing every key across all `Route::Rust` responses.

**Status (2026-12-24): done.** Differences from the plan as written:
- The seven tools read their arguments from JSON with helpers that keep the front end's error wording (`one_of`, `number_arg`, `page_indexes`, `agent_path`), not `#[derive(Deserialize)]` structs, whose messages differ. `export_options` still takes `format` through serde, so `markdown` is `md`.
- `export::run_export` registers its own stop flag in `ExportState`, so the reader's `export_cancel`, a close, and an agent going (`files::stop_when_gone` calls `ExportState::cancel`) all stop it; it takes no flag.
- `agent_pick_text` answers the index of the entry picked (not its id); `agent-util.ts` `pickByText` keeps its old signature, now async. `agentfind.ts` and its node test are gone; its tests are in `agent::find`.
- `host::page_sizes` stays a JSON builder; `agent_page_sizes` serves it to the front end. `agentgeom.ts` `pageSizes` and its node test are gone.
- `pdfa_check` and `accessibility_check` keep listing the fields they give (`direct::pdfa_answer`, `a11y_answer`), now pure functions with tests, rather than stripping fields from `json_of`: a field added to the reports later does not reach agents unasked. `to_points` gained a comment saying which views go through it, and a test.
- `batch`'s checks of an empty list, more than 100 edits and another tab moved to `check_args`; the front end's checks are gone.
- Release build: all 37 agent scenarios pass (`reader-typing.json` failed once on a timing step and passed on two reruns, as on the build before), `agent-fuzz` answers every call with no panic, and `bridge-pipe-check` passes. The fuzz run found `split` with `every` 2^53 cut to 0 by `as u32` (a `step_by(0)` panic); `split_parts` now caps `every` at the page count (one part), with a test.

**Tech Stack:** Rust (`edits-core`, `edits-edit`, `edits-craft`, `unicode-normalization`, `serde`, `serde_json`, `tokio`, Tauri v2), TypeScript (`ui/src/agent*.ts`, `ui/src/api.ts`).

**Spec:** `docs/superpowers/specs/2026-12-23-architecture-review.md` (Confirmed Defects: `src-tauri/src/agent/direct.rs:272-275` vs `ui/src/agentfind.ts:7-9` NFC drift, `crates/edits-craft/src/print.rs:78` `per_sheet` default; Structural Changes: Section G).

**Dependencies:**
- **Independent of Plans 02–09 and 11–13**, with two soft touchpoints:
  - If Plan 01 (`2026-12-23-arch-01-confirmed-defects.md`) has already landed, `PrintOptions::default().per_sheet` is already `4` and `direct.rs:norm_text` already applies NFC; if not, Task 3 sets `per_sheet` default to `4` in `PrintLayoutArgs` and Task 4 replaces `norm_text` with NFC.
  - If Plan 03 (`CmdError`) has landed, new Tauri commands (`agent_page_sizes`, `agent_pick_text`) return `Result<_, CmdError>`; otherwise `Result<_, String>`.

## Bench & Check Gates

Run before Task 1 (baseline) and after the final task:
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `cargo deny check licenses` (because `src-tauri/Cargo.toml` adds `unicode-normalization`, already in workspace crates, MIT OR Apache-2.0)
- `npm run lint` and `npm run check`
- `node --test tests/agent/agentgeom.test.mjs` and `node --test tests/agent/writercheck.test.mjs`
- Release build (`npx tauri build --no-bundle`) + agent scenarios:
  - `node scripts/agent-drive.mjs tests/agent/batch.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/export-flow.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/print.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/exchange.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/pages.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/document.json <out>` (checks `export` progress notification!)
  - `node scripts/agent-drive.mjs tests/agent/find.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/docx.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/open-sizes.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/pdfa.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/a11y.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/silent.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/short.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/reading.json <out>`
- `node scripts/agent-fuzz.mjs <out>`
- `node scripts/bridge-pipe-check.mjs`

## Global Constraints

- **Wire compatibility:** Every MCP tool name, JSON schema, argument default, response JSON key, and error keyword tested by `tests/agent/*.json` stays identical. Specifically:
  - `export` still emits MCP `notifications/progress` (`tests/agent/document.json:12` asserts `"progress": 1`).
  - `pdfa_check` keeps `declared.pdfa: null` (NOT dropped by `compact`, asserted by `tests/agent/pdfa.json:14`) and `issue_count` and `fixable: false`.
  - `accessibility_check` keeps top-level `language: null` and `display_doc_title: false` while omitting null `fix`/`page`/`object` and empty `findings`.
  - `open` for tabs and silent documents produces byte-for-byte identical `page_size` / `sizes_vary` / `page_sizes` (`tests/agent/open-sizes.json:10`).
- **Line limit:** No file passes 1,000 production lines because of this plan. `tools.rs` (1,243 production lines) and `host.rs` (800+ production lines) shrink or stay flat; `direct.rs` (787 production lines) shrinks by extracting `files.rs` and `find.rs` and simplifying `pdfa_check` / `accessibility_check`.
- **No new `unsafe`:** `agent/handles.rs` remains untouched.
- **Per-task gate:** `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `npm run lint`, and `npm run check` pass after every task.

## Review Focus

- **Single `batchable` truth:** `Tool::batchable` in `tools.rs` is the ONLY list of batchable tools. Unit test verifies every `batchable` tool is `Route::Front && !long` and matches `batch`'s schema description; `BATCHABLE` does not exist anywhere in `ui/src/` (Task 1).
- **Zero Rust -> TS -> Rust round trips for the 7 tools:** `export`, `print_layout`, `comments_export`, `pages_extract`, `split`, `merge`, and `images_to_pdf` are all `Route::Rust` with `#[derive(Deserialize)]` structs; their TS handlers are deleted from `agent-document.ts` and `agent-pages.ts` (Tasks 2–3).
- **`export` progress & cancellation:** Running `export` over MCP still sends `notifications/progress` and stops promptly when `ctx.gone` becomes true (Task 3 + `tests/agent/document.json`).
- **Single NFC `find` normaliser:** Decomposed Unicode (e.g. `"e\u{0301}"` vs `"\u{00e9}"`, Arabic `"\u{0627}\u{0654}"` vs `"\u{0623}"`) matches identically in `paragraphs`, `paragraph_set`, `item_set`, `docx_paragraphs`, and `docx_set` (Task 4 tests `nfc_decomposed_matches_composed` and `pick_by_text_prefers_exact_match`).
- **`to_points` key-name scaling audit:** Every response routed through `to_points` is audited; page-number-only responses (`pdfa_check`, `accessibility_check`) use a dedicated `pages_from_one` pass that never touches geometry keys, and `to_points` is tested against key-name collisions (Task 6 tests `pdfa_check_preserves_null_declared_and_one_based_pages`, `a11y_check_omits_ui_fields_and_nulls`, `to_points_does_not_corrupt_non_geometry_keys`).

---

### Task 0: Branch and baseline

- [x] **Step 1:** `git switch -c arch-10-agent-tool-contract`.
- [x] **Step 2:** Run baseline checks:
  `cargo test --workspace; cargo clippy --workspace --all-targets -- -D warnings; npm run lint; npm run check; node --test tests/agent/agentgeom.test.mjs; node --test tests/agent/agentfind.test.mjs`

### Task 1: Move `batchable` into `tool!` table and delete dead TS `BATCHABLE`

**Files:**
- Modify: `src-tauri/src/agent/tools.rs`, `ui/src/agent.ts`

**Interfaces:**
- Produces (in `src-tauri/src/agent/tools.rs`):
  - `Tool::batchable: bool` field on `Tool`.
  - `tool!` macro supports an optional `batchable` keyword (or explicit flag):
    ```rust
    macro_rules! tool {
        ($name:literal, $route:ident, $long:literal, batchable, $desc:literal, [$($arg:expr),* $(,)?]) => {
            Tool { name: $name, description: $desc, schema: || schema(&[$($arg),*]), route: Route::$route, long: $long, batchable: true }
        };
        ($name:literal, $route:ident, $long:literal, $desc:literal, [$($arg:expr),* $(,)?]) => {
            Tool { name: $name, description: $desc, schema: || schema(&[$($arg),*]), route: Route::$route, long: $long, batchable: false }
        };
    }
    ```
  - `pub fn batchable_names() -> Vec<&'static str>` derived from `CATALOG.iter().filter(|t| t.batchable).map(|t| t.name).collect()`.
  - `check_args` for `batch` also validates: `edits` non-empty, `edits.len() <= 100`, and if `e["args"]["tab"]` is present it equals `args["tab"]` (replacing the dead TS checks).
- Removes: `pub const BATCHABLE` in `tools.rs`, `export const BATCHABLE` and `BATCHABLE.includes(...)` check in `ui/src/agent.ts`.

- [x] **Step 1: Add/update failing tests in `src-tauri/src/agent/tools.rs`**
  - Update `word_tools_run_in_the_front_end_and_check_their_arguments` to assert `!t.batchable`.
  - Update `a_batch_checks_each_edit_against_its_own_tool` to:
    - Assert every `t` with `t.batchable` has `t.route == Route::Front && !t.long`.
    - Assert the 16 batchable tool names are all mentioned in `find("batch").unwrap().schema()`'s `edits` description (prevents schema text drift).
    - Assert `batch` with empty `edits`, >100 `edits`, or mismatched inner `tab` fails in `check_args`.
- [x] **Step 2:** Run `cargo test -p edits agent::tools::tests` → FAIL (`batchable` field missing).
- [x] **Step 3:** Implement `Tool::batchable`, mark the 16 batchable tools (`annotate`, `annotation_update`, `annotation_remove`, `paragraph_set`, `item_add`, `item_set`, `items_set`, `object_set`, `link_set`, `field_set`, `field_button`, `scan_set`, `bookmark_edit`, `properties_set`, `sign`, `measure`) with `batchable` in `CATALOG`, remove `pub const BATCHABLE`, and update `check_args`.
- [x] **Step 4:** Remove `export const BATCHABLE` and the `BATCHABLE.includes(...)` guard from `ui/src/agent.ts` (keep the `handlersFor(inner)[e.tool]` existence check as a defensive fallback if a tool name ever lacked a handler).
- [x] **Step 5:** Verify `Select-String -Path ui\src\* -Pattern 'BATCHABLE'` returns zero hits.
- [x] **Step 6:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`.
- [x] **Step 7:** Commit `"arch-10: move batchable into tool! catalog and remove dead TS BATCHABLE"`.

### Task 2: Single Rust `agent_path` helper and move `pages_extract`, `split`, `merge`, `images_to_pdf` to `Route::Rust`

**Files:**
- Create: `src-tauri/src/agent/files.rs`
- Modify: `src-tauri/src/agent/mod.rs` (`pub mod files;`), `src-tauri/src/agent/host.rs` (`AgentState::doc_and_path`, `open_silent` uses `agent_path`), `src-tauri/src/agent/tools.rs` (4 tools `Route::Front` -> `Route::Rust`), `src-tauri/src/agent/direct.rs` (dispatch to `files::run`), `ui/src/agent-pages.ts` (delete the 4 TS handlers).

**Interfaces:**
- Produces (in `src-tauri/src/agent/files.rs`):
  - `pub(crate) fn agent_path(raw: &str, cwd: Option<&Path>, key: &str) -> Result<PathBuf, String>` — rejects empty strings (`missing argument \`{key}\``), accepts absolute Windows (`C:\...`, `\\...`) and leading `/` paths, joins relative paths against `cwd` (failing with `` `{key}` must be an absolute path `` when `cwd` is `None`), normalises redundant separators without breaking leading UNC `\\`.
  - `pub(crate) fn check_overwrite(path: &Path, overwrite: bool) -> Result<(), String>` — fails with `"{path} exists: pass \`overwrite: true\` to replace it"` when `!overwrite && path.exists()`.
  - `pub(crate) fn named_page_size(name: &str) -> Option<[f32; 2]>` — single table for `a4`, `a5`, `a3`, `letter`, `legal` in points (`MM = 72.0 / 25.4`).
  - `#[derive(Deserialize)]` structs:
    - `PagesExtractArgs { tab: u32, pages: Vec<u32>, path: String, #[serde(default)] overwrite: bool }`
    - `SplitArgs { tab: u32, folder: String, every: Option<u32>, ranges: Option<Vec<Vec<u32>>>, #[serde(default)] overwrite: bool }`
    - `MergeArgs { paths: Vec<String>, path: String, #[serde(default)] overwrite: bool }`
    - `ImagesToPdfArgs { paths: Vec<String>, path: String, size: Option<String>, #[serde(default)] overwrite: bool }`
  - `pub(crate) async fn run_no_tab(app: &tauri::AppHandle, name: &str, args: Value, ctx: &CallCtx) -> Option<Result<Content, String>>` (handles `merge`, `images_to_pdf` before `tab` lookup).
  - `pub(crate) async fn run_with_tab(app: &tauri::AppHandle, name: &str, doc: DocId, stem: &str, page_count: u32, args: Value, ctx: &CallCtx) -> Option<Result<Content, String>>` (handles `pages_extract`, `split`, and in Task 3: `export`, `print_layout`, `comments_export`).
- Produces (in `src-tauri/src/agent/host.rs`):
  - `AgentState::doc_and_path(&self, tab: u32) -> Result<(edits_core::DocId, PathBuf), String>` — resolves both open tabs (`TabRef`) and silent documents, returning `(doc, path)` so `export` and `split` derive `stem` / `base` in Rust without asking the front end.

- [x] **Step 1: Add failing unit tests in `src-tauri/src/agent/files.rs`**
  - `agent_path_resolves_relative_and_keeps_absolute_and_unc`: tests relative path + `cwd`, relative path with `cwd = None` (error), `C:/a//b.pdf`, `\\server\share\a.pdf`, empty string (error).
  - `check_overwrite_refuses_existing_without_flag`: temp file exists -> error contains `"overwrite"`; `overwrite = true` -> `Ok(())`; non-existent file -> `Ok(())`.
  - `page_indexes_validates_sorts_and_dedups`: 1-based `[3, 1, 3]` on 5-page doc -> `[0, 2]`; `[0]` or `[6]` -> error containing `"out of range"`; empty -> error.
  - `split_parts_from_every_and_ranges`: `every = 10` on 21-page doc produces 3 parts (`1-10`, `11-20`, `21-21`); `ranges = [[1, 2], [5]]` produces 2 parts; neither produces error.
  - `deserialize_merge_and_images_args`: verifies valid and invalid JSON payloads deserialize cleanly with clear error messages.
- [x] **Step 2:** Run `cargo test -p edits agent::files::tests` → FAIL (module missing).
- [x] **Step 3:** Implement `src-tauri/src/agent/files.rs`, add `AgentState::doc_and_path` in `host.rs`, switch `open_silent` in `host.rs` to use `agent_path`, switch `pages_extract`, `split`, `merge`, `images_to_pdf` to `Route::Rust` in `tools.rs`, wire dispatch in `direct.rs` (remembering `merge` and `images_to_pdf` have no `tab` and run before `tab` extraction!).
  - Preserve exact error messages: `merge` requires `>= 2` paths and verifies each input exists (`"{p} does not exist"`); `split` checks overwrite on `folder.join(format!("{part_name}.pdf"))` for every part when `!overwrite`; `images_to_pdf` accepts `"fit"` or `named_page_size`.
- [x] **Step 4:** Delete `pages_extract`, `split`, `merge`, `images_to_pdf` handlers (and unused imports `imagesToPdf`, `mergeFiles`, `pagesExport`, `pagesSplit`, `checkOverwrite` if unused) from `ui/src/agent-pages.ts`.
- [x] **Step 5:** Run `cargo test -p edits` → PASS; run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`.
- [x] **Step 6:** Commit `"arch-10: add agent_path and move pages_extract/split/merge/images_to_pdf to Route::Rust"`.

### Task 3: Move `export`, `print_layout`, and `comments_export` to `Route::Rust`

**Files:**
- Modify: `src-tauri/src/export.rs` (extract `pub(crate) async fn run_export` accepting progress callback + cancel flag; make `page_file` `pub(crate)`)
- Modify: `src-tauri/src/agent/files.rs` (add `ExportArgs`, `PrintLayoutArgs`, `CommentsExportArgs` and their Rust handlers)
- Modify: `src-tauri/src/agent/tools.rs` (`export`, `print_layout`, `comments_export` `Route::Front` -> `Route::Rust`)
- Modify: `ui/src/agent-document.ts` (delete `export`, `print_layout`, `comments_export`, `printOptions`, `oneOf`, `numberArg`, `PAPERS` import)

**Interfaces:**
- Produces (in `src-tauri/src/export.rs`):
  - `pub(crate) fn page_file(dir: &Path, stem: &str, i: u32, n: u32, ext: &str) -> PathBuf`
  - `pub(crate) async fn run_export(app: tauri::AppHandle, doc: DocId, target: String, stem: String, options: ExportOptions, stop: Arc<AtomicBool>, on_progress: impl Fn(u32, u32) + Send + Sync + 'static) -> Result<Exported, String>` (or `CmdError` if Plan 03 landed). `export_doc` becomes a thin wrapper registering `stop` in `ExportState` and emitting `"export-progress"`.
- Produces (in `src-tauri/src/agent/files.rs`):
  - `#[derive(Deserialize)] struct ExportArgs { tab: u32, format: crate::export::Format, pages: Option<Vec<u32>>, #[serde(default = "d150")] dpi: f64, #[serde(default = "d90")] quality: u8, folder: Option<String>, path: Option<String>, #[serde(default)] overwrite: bool }`
    - Validates `dpi` in `36.0..=600.0`; for `Png | Jpeg`, resolves `folder`, checks overwrite against `export::page_file(&folder, stem, first_page, page_count, ext)` when `!overwrite`; for `Txt | Docx | Html | Rtf | Md`, resolves `path` and checks overwrite.
    - Wires `ctx.progress.report(done as u64, total as u64, &format!("page {done}"))` into `run_export`, and spawns a `ctx.gone` watcher that flips `stop` on disconnect (aborted when `run_export` returns, just like `direct::compare`).
  - `#[derive(Deserialize)] struct PrintLayoutArgs { ... }` with exact defaults (`layout = "size"`, `size = "fit"`, `scale = 200.0` if poster else `100.0`, `per_sheet = 4`, `order = "horizontal"`, `border = false`, `subset = "both"`, `binding = "left"`, `creep = 0.0`, `overlap = 18.0`, `cut_marks = true`, `paper = "a4"`, `orientation = "auto"`, `content = "document-and-markups"`), paper size table (`a4`, `a3`, `a5`, `letter`, `legal`, `tabloid`), validation (`path` ends in `.pdf`, `cols`/`rows` paired in `1..=99`, `scale` in `1.0..=1000.0`, `per_sheet` in `2..=64`, `creep` in `0.0..=10.0`, `overlap` in `0.0..=144.0`, `paper_size` in `72.0..=14400.0`), calls `crate::print::print_save`, formats `{ path, sheets, sheet_list: ..200, more? }`.
  - `#[derive(Deserialize)] struct CommentsExportArgs { tab: u32, path: String, format: Option<String>, scope: Option<String>, #[serde(default)] overwrite: bool }`
    - Infers `format` from `path` extension (`xfdf|fdf|xml|csv|txt`, else `xfdf`); infers `scope` (`comments` for `xfdf`, else `forms`); calls `crate::exchange::comments_export` or `crate::exchange::form_data_export`; returns `{ path, format, scope }`.

- [x] **Step 1: Add failing unit tests in `src-tauri/src/agent/files.rs`**
  - `print_layout_args_validation_and_defaults`:
    - Default `layout = "size"` gives `scale = 100.0`, `per_sheet = 4`, `paper = [595.28, 841.89]`, `cut_marks = true`, `content = "document-and-markups"`.
    - `layout = "poster"` with omitted `scale` gives `scale = 200.0`.
    - `scale = 0` -> error containing `"scale"`; `cols = 3` without `rows` -> error containing `"cols"`; `path = "x.txt"` -> error containing `".pdf"`; `paper = "letter"` -> `[612.0, 792.0]`.
  - `comments_export_infers_format_and_scope_from_extension`: `a.xfdf` -> `(xfdf, comments)`, `a.csv` -> `(csv, forms)`, `a.dat` -> `(xfdf, comments)`, explicit `scope: "both"` on `fdf` -> `(fdf, both)`.
  - `export_args_accepts_markdown_alias_and_checks_dpi`: `"markdown"` deserializes as `Format::Md`; `dpi = 10` or `dpi = 900` fails with `"dpi"`.
- [x] **Step 2:** Run `cargo test -p edits agent::files::tests` → FAIL.
- [x] **Step 3:** Refactor `export::export_doc` -> `export::run_export` in `src-tauri/src/export.rs`, implement the 3 handlers in `src-tauri/src/agent/files.rs`, switch `export`, `print_layout`, `comments_export` to `Route::Rust` in `src-tauri/src/agent/tools.rs`.
  - *Check re-entrancy:* `direct::run` holds `_reading = begin_reading(app, doc)` before calling `files::run_with_tab`; `export::run_export` and `print::source` also call `begin_reading` / `reading`, which is ref-counted and safe for nested calls on the same doc. Verify `print_layout` works on Word tabs too (`print::source` checks `DocxState::view_of` before `EditState`, and `textedit::reading` sees `live = false` on Word tabs because they have no `EditState` slot!).
- [x] **Step 4:** Remove `export`, `print_layout`, `comments_export`, `printOptions`, `oneOf`, `numberArg`, and the `PAPERS` / `commentsExport` / `exportDoc` / `formDataExport` / `printSave` imports from `ui/src/agent-document.ts`.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`.
- [x] **Step 6:** Commit `"arch-10: move export, print_layout, comments_export to Route::Rust"`.

### Task 4: One NFC `find` normaliser in Rust

**Files:**
- Create: `src-tauri/src/agent/find.rs`
- Modify: `src-tauri/Cargo.toml` (add `unicode-normalization = "0.1.26"` — already in workspace crates `edits-core`, `edits-edit`, `edits-text`, `edits-bench`), `src-tauri/src/agent/mod.rs` (`pub mod find;`), `src-tauri/src/agent/direct.rs` (use `find::norm_text` / `find::keep_with_text`), `src-tauri/src/docx.rs` (`docx_paragraphs` accepts optional `find: Option<String>` using `agent::find::matches_text`), `src-tauri/src/lib.rs` (register `agent::find::agent_pick_text`)
- Modify: `ui/src/api.ts` (add `agentPickText`; optional `find` on `docxParagraphs`), `ui/src/agent-content.ts` (use `agentPickText`), `ui/src/agent-docx.ts` (use `docxParagraphs(doc, find)` and `agentPickText`), `ui/src/agentfind.ts` (remove `normText` and `pickByText`, keeping only `itemText` — or inline `itemText` into `agent-content.ts` and remove `ui/src/agentfind.ts` + `tests/agent/agentfind.test.mjs`, whose assertions are ported 1:1 to `src-tauri/src/agent/find.rs` tests!)

**Interfaces:**
- Produces (in `src-tauri/src/agent/find.rs`):
  - `pub fn norm_text(s: &str) -> String` — `s.nfc().collect::<String>().to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")`.
  - `pub fn matches_text(haystack: &str, find: &str) -> bool` — `norm_text(haystack).contains(&norm_text(find))`.
  - `#[derive(Deserialize)] pub struct Candidate { pub id: String, pub text: String }`
  - `pub fn pick_by_text(list: &[Candidate], find: &str, what: &str, occurrence: Option<usize>) -> Result<String, String>` — exact same semantics and error wording as `agentfind.ts` `pickByText` (exact match wins over substring matches; ambiguous error lists first 5 `id "head"` entries; empty `find` -> `` `find` is empty ``; out-of-range `occurrence` -> `` `occurrence` {n}: {len} {what}(s) have "{find}" ``).
  - `#[tauri::command] pub fn agent_pick_text(list: Vec<Candidate>, find: String, what: String, occurrence: Option<usize>) -> Result<String, String>` (or `CmdError`).

- [x] **Step 1: Add failing unit tests in `src-tauri/src/agent/find.rs`**
  - Port every assertion from `tests/agent/agentfind.test.mjs`:
    - `text_compared_without_case_and_extra_spaces` (`"  A\n b  C "` -> `"a b c"`)
    - `exact_match_wins_over_substring` (ambiguous substring error format, `occurrence`, ambiguous exact match, unique exact match)
    - `nothing_found_and_bad_occurrence_messages`
    - `arabic_text_is_found`
  - Add new NFC regression test `nfc_decomposed_matches_composed`:
    - Latin `"Cafe\u{0301}"` (NFD) matches `"caf\u{00e9}"` (NFC) in both `norm_text` and `pick_by_text`.
    - Arabic `"\u{0627}\u{0654}\u{062d}\u{0645}\u{062f}"` (alef + hamza above, NFD) matches `"\u{0623}\u{062d}\u{0645}\u{062f}"` (NFC).
- [x] **Step 2:** Run `cargo test -p edits agent::find::tests` → FAIL.
- [x] **Step 3:** Add `unicode-normalization = "0.1.26"` to `src-tauri/Cargo.toml`, implement `src-tauri/src/agent/find.rs`, register `agent::find::agent_pick_text` in `src-tauri/src/lib.rs`, replace `direct.rs::norm_text` / `keep_with_text` with `super::find`, and add optional `find: Option<String>` parameter to `docx::docx_paragraphs`.
- [x] **Step 4:** Update `ui/src/api.ts`, `ui/src/agent-content.ts`, `ui/src/agent-docx.ts` to call `agentPickText` / `docxParagraphs(doc, find)`. Move `itemText` into `ui/src/agent-content.ts` (it has only 1 caller) and delete `ui/src/agentfind.ts` and `tests/agent/agentfind.test.mjs` so only ONE normaliser exists in the repository.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo deny check licenses; npm run lint; npm run check`.
- [x] **Step 6:** Commit `"arch-10: unify agent find normalisation with NFC in Rust"`.

### Task 5: Provide `page_sizes` to TS from Rust and delete TS duplicate

**Files:**
- Modify: `src-tauri/src/agent/host.rs` (typed `PageSizesSummary` + `#[tauri::command] pub fn agent_page_sizes`), `src-tauri/src/lib.rs` (register `agent::host::agent_page_sizes`)
- Modify: `ui/src/api.ts` (`agentPageSizes`), `ui/src/agent-docs.ts` (`open` and `new_document` call `agentPageSizes(t.viewer.info.doc)`), `ui/src/agentgeom.ts` (delete `pageSizes`), `tests/agent/agentgeom.test.mjs` (remove `pageSizes` test; already covered by `host::tests::open_gives_page_sizes`).

**Interfaces:**
- Produces (in `src-tauri/src/agent/host.rs`):
  ```rust
  #[derive(Debug, Clone, Serialize, PartialEq)]
  pub struct SizePt { pub width: f64, pub height: f64 }

  #[derive(Debug, Clone, Serialize, PartialEq)]
  pub struct PageSizeRun { pub pages: String, pub width: f64, pub height: f64 }

  #[derive(Debug, Clone, Serialize, PartialEq)]
  pub struct PageSizesSummary {
      pub page_size: Option<SizePt>,
      pub sizes_vary: bool,
      #[serde(skip_serializing_if = "Option::is_none")]
      pub page_sizes: Option<Vec<PageSizeRun>>,
  }
  ```
  - `pub fn page_sizes(pages: &[edits_core::PageSize]) -> PageSizesSummary`
  - `#[tauri::command] pub async fn agent_page_sizes(app: tauri::AppHandle, doc: edits_core::DocId) -> Result<PageSizesSummary, String>` (runs `engine.info(doc)` on `spawn_blocking` and returns `page_sizes(&info.pages)`).
- Consumes: `edits_core::Engine::info`, `edits_core::PageSize`.

- [x] **Step 1: Extend unit test `open_gives_page_sizes` in `src-tauri/src/agent/host.rs`**
  - Add fractional-rounding assertion `[{ w: 595.2756, h: 841.8898 }]` -> `width: 595.28, height: 841.89` (ported from `tests/agent/agentgeom.test.mjs:53-56`) and verify JSON serialization via `serde_json::to_value(page_sizes(...))`.
- [x] **Step 2:** Implement `PageSizesSummary` and `agent_page_sizes`, register in `lib.rs`, and update `open_silent` in `host.rs` to serialize `page_sizes(&info.pages)`.
- [x] **Step 3:** Wire `agentPageSizes(doc)` in `ui/src/api.ts` and `ui/src/agent-docs.ts` (`open` and `new_document`), delete `pageSizes` from `ui/src/agentgeom.ts`, and remove the `pageSizes` test block from `tests/agent/agentgeom.test.mjs`.
- [x] **Step 4:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check; node --test tests/agent/agentgeom.test.mjs`.
- [x] **Step 5:** Commit `"arch-10: provide page_sizes to TS from Rust"`.

### Task 6: Route `pdfa_check` and `accessibility_check` through `json_of` + `pages_from_one` + `compact`, and audit `to_points`

**Files:**
- Modify: `src-tauri/src/agent/direct.rs`

**Interfaces:**
- Produces (in `src-tauri/src/agent/direct.rs`):
  - `pub fn pages_from_one(v: &mut Value)` — converts only `"page": u64` fields from 0-based to 1-based without touching any geometry keys (`rect`, `line`, `box`, `rects`, `boxes`, `ink`, `indent`, `y`). Used by `pdfa_check` and `accessibility_check` (which have page indices and zero fractional geometry).
  - `compact_nulls(o: &mut serde_json::Map<String, Value>)` — drops only `Value::Null` (so `pdfa_check` issues keep explicit `fixable: false` while dropping `page: null` and `object: null`).
  - `to_points` audited and documented with an explicit comment listing every Rust view struct passed to it (`OutlineItem`, `LinkView`, `View`, `FieldOut`, `ParagraphView`, `ObjectView`, `ItemView`, `SignatureOut`, `AuditFindingView`) and tightened:
    - `"indent"` only scales finite floats (never objects/arrays/strings) and only on `ParagraphView`-shaped objects (where `indent` is a fraction).
    - `"y"` only scales when `own.is_some()` AND the value is a float in `[0.0, 1.0]`-compatible `Target` (not arbitrary integers or already-in-points fields).
    - `"rect" | "line" | "box" | "rects" | "boxes"` only scales 4-number arrays (or arrays of 4-number arrays / objects containing `rect`, like `FieldOut::boxes`), never scalar numbers (e.g., if a future struct has `"line": 42`, `scale_rects` leaves scalars untouched — already true today, now locked in by a unit test!).
  - `pdfa_check` handler becomes:
    - `let mut v = json_of(&report)?;`
    - `pages_from_one(&mut v);`
    - Add `"issue_count": report.issues.len()`.
    - Strip UI-only `["pattern", "value", "values"]` and `compact_nulls` on each issue object (leaving `declared.pdfa: null` untouched!).
  - `accessibility_check` handler becomes:
    - `let mut v = json_of(&report)?;`
    - `pages_from_one(&mut v);`
    - On each rule in `categories[*].rules[*]`: remove UI-only `["category", "description", "explanation"]`, strip `["pattern", "values"]` and `compact` on each finding, then `compact` the rule (drops `fix: null`, `findings: []`, `page: null`, `object: null`, while keeping top-level `language: null` and `display_doc_title: false`!).
    - Attach `"html"` when requested.

- [x] **Step 1: Add failing unit tests in `src-tauri/src/agent/direct.rs`**
  - `pdfa_check_preserves_null_declared_and_one_based_pages`: feed a synthetic `PdfaReport` (with `declared.pdfa: None`, one issue with `page: Some(0), object: None, fixable: false, pattern: "x", value: Some("v"), values: vec![("k", "v".into())]`, and one with `page: None, object: Some("4 0 R".into()), fixable: true`) through the formatter helper `format_pdfa_report(report)` -> assert `declared.pdfa` is `Value::Null`, `issue_count == 2`, `issues[0]` has `page == 1`, `fixable == false`, no `object`/`pattern`/`value`/`values`, and `issues[1]` has `object == "4 0 R"`, no `page`.
  - `a11y_check_omits_ui_fields_and_nulls`: feed a synthetic `A11yReport` (with `language: None`, `display_doc_title: false`, a passed rule with `fix: None, findings: []`, and a failed rule with `fix: Some("title"), findings: [{ page: Some(0), object: None, message: "m", pattern: "p", values: [] }]`) through `format_a11y_report(report)` -> assert top-level `language` is `Value::Null`, `display_doc_title == false`, passed rule has no `fix`/`findings`/`category`/`description`/`explanation`, failed finding has `page == 1`, `message == "m"`, no `object`/`pattern`/`values`.
  - `to_points_does_not_corrupt_non_geometry_keys`: verify `to_points` leaves scalar `"line": 42`, `"box": "MediaBox"`, `"rect": null`, and `"y": 100.0` (without sibling `"page"`) untouched; verify `pages_from_one` increments `"page": 0 -> 1` while leaving `"rect": [0.1, 0.2, 0.3, 0.4]` and `"indent": 0.5` untouched.
- [x] **Step 2:** Run `cargo test -p edits agent::direct::tests` → FAIL.
- [x] **Step 3:** Implement `pages_from_one`, `compact_nulls`, `format_pdfa_report`, `format_a11y_report`, and the `to_points` audit comment + guardrails in `src-tauri/src/agent/direct.rs`. Confirm `direct.rs` production line count shrunk well below 1,000.
- [x] **Step 4:** Run `cargo test -p edits agent::direct::tests` → PASS.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`.
- [x] **Step 6:** Commit `"arch-10: route pdfa/a11y through json_of + compact and audit to_points"`.

### Task 7: End-to-end verification, agent scenarios, and fuzzing

**Files:** None (verification only).

- [x] **Step 1:** Run full workspace checks:
  `cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo deny check licenses; npm run lint; npm run check; node --test tests/agent/agentgeom.test.mjs; node --test tests/agent/writercheck.test.mjs`
- [x] **Step 2:** Build release exe (`npx tauri build --no-bundle`).
- [x] **Step 3:** Run every agent scenario listed in **Bench & Check Gates** (`batch.json`, `export-flow.json`, `print.json`, `exchange.json`, `pages.json`, `document.json`, `find.json`, `docx.json`, `open-sizes.json`, `pdfa.json`, `a11y.json`, `silent.json`, `short.json`, `reading.json`) → all PASS.
- [x] **Step 4:** Run `node scripts/agent-fuzz.mjs <out>` and `node scripts/bridge-pipe-check.mjs` → PASS.
- [x] **Step 5:** Verify production line counts of `tools.rs`, `host.rs`, `direct.rs`, `files.rs`, `find.rs` meet the Global Constraints.
