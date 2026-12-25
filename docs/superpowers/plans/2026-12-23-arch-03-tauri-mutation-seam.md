# Architecture Plan 03: Tauri Mutation Seam & Per-Document Session Locks

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Eliminate the global session lock bottleneck (`src-tauri/src/edit.rs:28,383`) by locking per document (`HashMap<DocId, Arc<Mutex<Slot>>>`), introduce a typed `CmdError` that serialises identically to today's string wire format, and collapse the repetitive `with_session` + `changed` + `.map_err(|e| e.to_string())` boilerplate behind `mutate` and `show_effect`.

**Architecture:** `src-tauri/src/error.rs` defines `CmdError` (`From<EditError>`, `From<EngineError>`, `From<edits_craft::Error>`, `From<std::io::Error>`, `From<tokio::task::JoinError>`, `From<String>`, `From<&str>`) serialised via `Display` so the front end sees byte-for-byte identical error strings. `EditState` in `src-tauri/src/edit.rs` stores `Mutex<HashMap<DocId, Arc<Mutex<Slot>>>>` (holding the map lock only to insert, remove, or clone the `Arc`), matching the per-document locking already used in `docx.rs` and `writer.rs`. `edit::show_effect` replaces `edit::changed` on top of Plan 02's `edits_edit::Effect`, and `edit::mutate` / `edit::mutate_with_engine` cover the "one Session call, then show & persist" command shape across all 14 session-using command modules.

**Tech Stack:** Rust (`edits-core`, `edits-edit`, `edits-craft`, `thiserror`, `serde`, Tauri v2 commands).

**Spec:** `docs/superpowers/specs/2026-12-23-architecture-review.md` (Confirmed Defects: `src-tauri/src/edit.rs:28,383`; Structural Changes: Section A, Tauri side).

**Dependencies:**
- **Requires Plan 02 (`2026-12-23-arch-02-session-commit.md`):** Plan 02 introduces `edits_edit::Effect { pages, redraw, layout }` returned by `Session` mutators and retires `Session::take_layout_changed()` / `Session::take_redraw()`. Tasks 3–6 of this plan consume `edits_edit::Effect` directly in `show_effect` and `mutate`.
- *Seam note if Tasks 1–2 are cherry-picked ahead of Plan 02:* Task 1 (per-document `Arc<Mutex<Slot>>`) and Task 2 (`CmdError`) are self-contained and depend only on today's `Session` API; `changed(...)` sits at the exact seam that Task 3 converts to `show_effect(..., effect: Effect, ...)`.
- **Enables Plan 04 (front end queue/apply), Plan 05 (`rewrite_save` adapter), Plan 13 (`EditState` implements `PerDoc`), and Plan 14 (`CmdError` evolves to structured `{ code, message }`).**

## Bench & Check Gates

Run before Task 1 (baseline) and after the final task:
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `npm run lint` and `npm run check`
- Release build (`npx tauri build --no-bundle`) + `tests/close.ps1`
- Agent end-to-end scenarios (exercise every migrated command family):
  - `node scripts/agent-drive.mjs tests/agent/comment.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/pages.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/content.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/forms.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/document.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/exchange.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/measure.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/batch.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/sign-cert.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/pdfa.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/a11y.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/js.json <out>`
  - `node scripts/agent-drive.mjs tests/agent/reader-typing.json <out>`
- `node scripts/agent-fuzz.mjs <out>` (every tool answers cleanly, no panics or deadlocks)
- `edits-bench app` (5 runs on `latin-text-2000p.pdf`, release build): verify no startup/IPC regression from per-doc `Arc<Mutex<Slot>>` or `CmdError`.

## Global Constraints

- **Wire compatibility:** Every Tauri command keeps its exact name, parameter names/types, JSON success shape (`Changed`, `Saved`, `ItemsChanged`, `LinkChanged`, `Imported`, `ScriptChanged`, `ParaError`, etc.), and string error serialisation. The front end (`ui/src/**`) needs zero breaking changes.
- **Line limit:** No file passes 1,000 production lines (tests aside). `src-tauri/src/edit.rs` is currently 893 lines (865 production lines); putting `CmdError` in `src-tauri/src/error.rs` and replacing boilerplate with `mutate` shrinks `edit.rs`.
- **No new `unsafe`:** Workspace `unsafe_code = "deny"` remains intact.
- **Per-task gate:** `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `npm run lint`, and `npm run check` pass after every task.

## Review Focus

- **Per-document concurrency (confirmed defect `edit.rs:28,383`):** Holding tab A's session lock during a slow operation (rewrite, save, PDFium round trip) must never block tab B's `slot`, `export_snapshot`, `with_live`, or `with_session` (Task 1 test `slow_op_on_doc_a_does_not_block_doc_b`).
- **Lock ordering with `Readers` (`textedit.rs:41`):** `with_live(doc, f)` clones `doc`'s `Arc<Mutex<Slot>>` (releasing the map lock immediately), then locks only `doc`'s slot before calling `f(live)`. Lock order stays strictly `Slot(doc) -> Readers`, matching `para_open`, with zero cross-document contention (Task 1 test `with_live_only_locks_target_document`).
- **Silent-document recovery safety:** `closed_silent` removes the slot without touching recovery files, while `closed` removes the slot and deletes the recovery file (existing test `silent_documents_never_touch_recovery_files`, preserved and extended).
- **`CmdError` wire identity:** Serialising `CmdError::Edit(e)`, `CmdError::Engine(e)`, `CmdError::Craft(e)`, `CmdError::Io(e)`, and `CmdError::Msg(s)` produces the exact JSON string `Value::String(e.to_string())` that `Result<_, String>` produced before (Task 2 test `cmd_error_serializes_as_plain_string`).
- **Live-block affine cleanup on error and success:** `with_session` still clears `LiveAffine` whenever `s.live_page().is_none()` after running `f`, even if `f` returned `Err` after closing a live block (Task 3 test `live_affine_cleared_when_block_closes`).
- **Zero remaining `.map_err(|e| e.to_string())` / `.map_err(err)` noise in migrated session commands:** Verify by `Select-String` across all 14 session modules after Task 6.

---

### Task 0: Branch and baseline

- [ ] **Step 1:** `git switch -c arch-03-tauri-mutation-seam` (branched from the commit where Plan 02 has landed).
- [ ] **Step 2:** Run baseline checks:
  `cargo test --workspace; cargo clippy --workspace --all-targets -- -D warnings; npm run lint; npm run check`
- [ ] **Step 3:** Build release exe (`npx tauri build --no-bundle`) and record baseline `edits-bench app` median (5 runs on `corpus/files/synthetic/latin-text-2000p.pdf`).

### Task 1: Per-document session locks in `EditState`

**Files:**
- Modify: `src-tauri/src/edit.rs`

**Interfaces:**
- Produces (on `EditState`):
  - Internal storage changed from `EditState(Mutex<HashMap<DocId, Slot>>, Mutex<HashMap<DocId, edits_edit::Recovery>>)` to:
    ```rust
    #[derive(Default)]
    pub struct EditState {
        slots: Mutex<HashMap<DocId, Arc<Mutex<Slot>>>>,
        recovery: Mutex<HashMap<DocId, edits_edit::Recovery>>,
    }
    ```
  - `EditState::slot(&self, doc: DocId) -> Option<Arc<Mutex<Slot>>>` — locks `self.slots` ONLY long enough to `.get(&doc).cloned()`.
  - `EditState::opened`, `opened_silent`, `closed`, `closed_silent`, `with_live`, `export_snapshot` keep their public/crate signatures, but NEVER hold `self.slots` across `open_slot`, `Session` mutations, `forget_recovery`, or PDFium calls.
- Consumes: `edits_core::DocId`, `edits_edit::{Session, Recovery}`.

- [ ] **Step 1: Add failing concurrency tests in `src-tauri/src/edit.rs`**
  - `slow_op_on_doc_a_does_not_block_doc_b`: open two blank temp PDFs in `EditState` as doc `1` and doc `2`. Spawn a thread that clones doc `1`'s `Arc<Mutex<Slot>>`, locks it, signals `locked_tx`, and waits on `release_rx`. On the main thread (after `locked_rx.recv()`), assert that `export_snapshot(2)`, `with_live(2, |live| live)`, and locking doc `2`'s slot all complete within 100 ms while doc `1` is still locked. Then signal `release_tx` and join the thread.
  - `with_live_only_locks_target_document`: hold doc `1`'s slot lock on a background thread; assert `st.with_live(2, |live| { assert!(!live); 42 }) == 42` and `st.with_live(999, |live| live) == false` complete immediately without blocking.
  - `opened_runs_io_outside_map_lock`: hold doc `1`'s slot lock on a background thread; call `st.opened(2, pdf2, 1, "")` and `st.closed(2)` on the main thread; both complete immediately while doc `1` stays locked.
- [ ] **Step 2:** Run `cargo test -p edits slow_op_on_doc_a` → FAIL (does not compile / deadlocks or blocks with global lock).
- [ ] **Step 3:** Implement per-document `Arc<Mutex<Slot>>` in `src-tauri/src/edit.rs`:
  - Replace tuple fields with `slots` and `recovery` named fields.
  - Add `fn slots(&self)` and `fn recovery(&self)` lock helpers (poison-recovering via `.unwrap_or_else(|e| e.into_inner())`).
  - Add `pub(crate) fn slot(&self, doc: DocId) -> Option<Arc<Mutex<Slot>>>` that clones the `Arc` and immediately drops the map guard.
  - Update `opened` / `opened_silent`: construct `open_slot(&path, pages, password)` BEFORE taking `self.slots()`, then insert `Arc::new(Mutex::new(slot))`.
  - Update `closed`: remove from `self.recovery()`, remove the `Arc<Mutex<Slot>>` from `self.slots()` (releasing map lock), then lock the removed `Arc` to call `forget_recovery(s.path())`.
  - Update `closed_silent`: remove from `self.recovery()` and `self.slots()` without locking or touching recovery files.
  - Update `with_live`: clone the `Arc` via `self.slot(doc)` (releasing map lock); if `Some(slot)`, lock only that `slot` to inspect `s.live_page().is_some()` and call `f(live)`; if `None`, call `f(false)`.
  - Update `export_snapshot`, `with_session`, `recovery_discard`, `commit_ocr`, `page_keys` to fetch `let slot = edit.slot(doc).ok_or(...)?;` (dropping the map lock immediately), then lock only `slot`.
- [ ] **Step 4:** Run `cargo test -p edits` → PASS (all new concurrency tests + existing `silent_documents_never_touch_recovery_files` pass).
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`.
- [ ] **Step 6:** Commit `"arch-03: per-document session locks in EditState"`.

### Task 2: Introduce `CmdError` with wire-identical string serialisation

**Files:**
- Create: `src-tauri/src/error.rs`
- Modify: `src-tauri/src/lib.rs` (`mod error;`), `src-tauri/src/textedit.rs` (`impl From<CmdError> for ParaError`)

**Interfaces:**
- Produces (`crate::error::CmdError`):
  ```rust
  #[derive(Debug, thiserror::Error)]
  pub enum CmdError {
      #[error(transparent)]
      Edit(#[from] edits_edit::EditError),
      #[error(transparent)]
      Engine(#[from] edits_core::EngineError),
      #[error(transparent)]
      Craft(#[from] edits_craft::Error),
      #[error(transparent)]
      Io(#[from] std::io::Error),
      #[error("{0}")]
      Msg(String),
  }
  ```
  - `impl Serialize for CmdError` — calls `s.serialize_str(&self.to_string())`.
  - `impl From<String> for CmdError`, `impl From<&str> for CmdError`, `impl From<tokio::task::JoinError> for CmdError`.
  - `impl From<CmdError> for String` — `e.to_string()` so `agent/direct.rs` (and any `Result<_, String>` caller) can use `?` directly on commands returning `Result<_, CmdError>`.
  - `impl From<CmdError> for ParaError` in `src-tauri/src/textedit.rs` so `para_session` interoperates seamlessly.
- Consumes: `edits_edit::EditError`, `edits_core::EngineError`, `edits_craft::Error`, `thiserror::Error` (verify `thiserror.workspace = true` is added to `src-tauri/Cargo.toml` — `thiserror = "2"` is already in root `Cargo.toml` workspace dependencies, Apache-2.0/MIT).

- [ ] **Step 1: Add failing unit tests in `src-tauri/src/error.rs`**
  - `cmd_error_serializes_as_plain_string`: assert `serde_json::to_value(CmdError::from(EngineError::UnknownDoc(7))) == json!("no open document with id 7")`, `CmdError::from(EditError::Unknown(3)) == json!("no annotation 3")`, `CmdError::from(EditError::Pages("bad".into())) == json!("bad")`, `CmdError::from("custom") == json!("custom")`, and `String::from(CmdError::from("x")) == "x"`.
  - `cmd_error_wraps_io_and_craft`: assert `CmdError::from(std::io::Error::new(io::ErrorKind::NotFound, "missing"))` and `CmdError::from(edits_craft::Error::Panicked)` serialize to their exact `Display` strings.
- [ ] **Step 2:** Run `cargo test -p edits error::tests` → FAIL (module missing).
- [ ] **Step 3:** Add `thiserror.workspace = true` to `src-tauri/Cargo.toml` (already in workspace deps; MIT OR Apache-2.0), create `src-tauri/src/error.rs`, register `mod error;` in `src-tauri/src/lib.rs`, and add `From<CmdError> for ParaError` in `src-tauri/src/textedit.rs`.
- [ ] **Step 4:** Run `cargo test -p edits error::tests` → PASS.
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo deny check licenses; npm run lint; npm run check`.
- [ ] **Step 6:** Commit `"arch-03: add CmdError serializing identically to String"`.

### Task 3: Add `show_effect`, `mutate`, and `mutate_with_engine` in `src-tauri/src/edit.rs` and migrate `edit.rs` commands

**Files:**
- Modify: `src-tauri/src/edit.rs`

**Interfaces:**
- Produces (in `crate::edit`):
  - `pub(crate) async fn with_session<R: Send + 'static>(app: tauri::AppHandle, doc: DocId, f: impl FnOnce(&Engine, &mut Session) -> Result<R, CmdError> + Send + 'static) -> Result<R, CmdError>`
  - `pub(crate) fn show_effect(engine: &Engine, doc: DocId, s: &Session, effect: edits_edit::Effect, id: Option<AnnotId>) -> Result<Changed, CmdError>` — applies `effect.layout` (`set_overlay_pages`), else `!effect.redraw.is_empty()` (`set_overlay_text` + merges/dedups `effect.redraw` into `effect.pages`), else `set_overlay`; calls `persist(s)`; returns `Changed { status: s.status(), pages, id, info, layout: None }`.
  - `pub(crate) async fn mutate(app: tauri::AppHandle, doc: DocId, f: impl FnOnce(&mut Session) -> Result<edits_edit::Effect, CmdError> + Send + 'static) -> Result<Changed, CmdError>` — the one-Session-call-then-show helper.
  - `pub(crate) async fn mutate_with_engine(app: tauri::AppHandle, doc: DocId, f: impl FnOnce(&Engine, &mut Session) -> Result<(edits_edit::Effect, Option<AnnotId>, Option<LayoutView>), CmdError> + Send + 'static) -> Result<Changed, CmdError>` — for commands needing `&Engine` geometry conversion or returning `id`/`layout`.
  - Updates `fraction_rect`, `layout_view`, `user`, `user_rect`, `view`, `commit_ocr`, `page_keys`, `export_snapshot` to return `Result<_, CmdError>`.
- Consumes: `crate::error::CmdError`, `edits_edit::Effect` (from Plan 02).

- [ ] **Step 1: Add failing unit tests in `src-tauri/src/edit.rs`**
  - `show_effect_merges_and_dedups_pages_and_redraw`: test a pure helper `merge_pages(pages: Vec<u32>, redraw: &[u32]) -> Vec<u32>` used by `show_effect` (e.g., `pages = [2, 0]`, `redraw = [0, 1]` -> `[0, 1, 2]`).
  - `live_affine_cleared_when_block_closes`: verify that a helper `sync_live_affine(app, doc, s)` forgets `LiveAffine` when `s.live_page().is_none()` and preserves it when `s.live_page().is_some()`.
- [ ] **Step 2:** Run `cargo test -p edits edit::tests` → FAIL.
- [ ] **Step 3:** Implement `show_effect`, `mutate`, `mutate_with_engine`, update `with_session` to `Result<R, CmdError>`, and migrate all 15 `with_session` commands in `src-tauri/src/edit.rs`:
  - `mutate`: `annot_remove`, `edit_undo`, `edit_group_end`, `edit_redo`, `recovery_restore`, `flatten_doc`.
  - `mutate_with_engine`: `annot_add`, `annot_move`, `annot_resize`, `annot_style`.
  - `with_session` returning `Result<_, CmdError>`: `annots_page`, `annots_all`, `edit_group_begin`, `save_doc`, `save_copy`, `edit_status`.
  - Update `changed` temporarily as a thin deprecated wrapper ONLY while Tasks 4–6 migrate sibling modules, OR update all callers cleanly in Tasks 4–6 before removing `changed` (keep the workspace compiling after every task! So keep a thin `pub(crate) fn changed(...)` delegating to `show_effect` until Task 6 removes it).
- [ ] **Step 4:** Run `cargo test -p edits` → PASS.
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`.
- [ ] **Step 6:** Commit `"arch-03: add mutate/show_effect and migrate edit.rs to CmdError"`.

### Task 4: Migrate `pages.rs`, `document.rs`, `forms.rs`, `a11y.rs`, `pdfa.rs`

**Files:**
- Modify: `src-tauri/src/pages.rs` (12 `with_session` sites, 10 `changed` sites, 14 `map_err(err)`)
- Modify: `src-tauri/src/document.rs` (8 `with_session` sites, 1 `changed` site, 5 `map_err`)
- Modify: `src-tauri/src/forms.rs` (2 `with_session` sites, 1 `changed` site, 3 `map_err`)
- Modify: `src-tauri/src/a11y.rs` (5 `with_session` sites, 2 `changed` sites, 5 `map_err`)
- Modify: `src-tauri/src/pdfa.rs` (1 `with_session` site, 2 `map_err`)

**Interfaces:**
- Consumes: `crate::edit::{mutate, mutate_with_engine, show_effect, with_session}`, `crate::error::CmdError`.
- Produces: All 28 commands in these 5 modules return `Result<_, CmdError>` (wire-identical string errors).

- [ ] **Step 1:** Migrate `src-tauri/src/pages.rs`:
  - Convert `pages_move`, `pages_rotate`, `pages_delete`, `pages_duplicate`, `pages_insert_blank`, `pages_insert_images`, `pages_insert_pdf`, `pages_decorate`, `pages_undecorate` (9 commands) to `mutate(app, doc, move |s| Ok(s.move_pages(&pages, before)?))` (keeping `describe(&path, e)` for `pages_insert_pdf` and `export_error` for `pages_export`/`pages_split`/`merge_files`/`images_to_pdf` so custom user-facing messages stay identical!).
  - Convert `pages_crop` to `mutate_with_engine`.
  - Convert `pages_export`, `pages_split`, `merge_files`, `images_to_pdf` to `Result<_, CmdError>` and delete the local `fn err(...) -> String` helper.
- [ ] **Step 2:** Migrate `src-tauri/src/document.rs`:
  - Convert `props_set` to `mutate`.
  - Convert `security_info`, `protect_doc`, `redact_apply`, `doc_properties`, `hidden_data`, `clean_doc`, `compress_doc` to `Result<_, CmdError>`, preserving `guard_signed` and `format!("could not save/redact {}: {e}", ...)` error wording (Plan 05 will later deduplicate the 4 rewrite epilogues).
- [ ] **Step 3:** Migrate `src-tauri/src/forms.rs`:
  - Convert `field_set` to `mutate`.
  - Convert `form_fields` to `Result<Vec<FieldOut>, CmdError>`.
- [ ] **Step 4:** Migrate `src-tauri/src/a11y.rs` and `src-tauri/src/pdfa.rs`:
  - Convert `a11y_fix_language` and `a11y_fix_title` to `mutate`.
  - Convert `a11y_check`, `a11y_save_report`, `report_html`, `pdfa_check` to `Result<_, CmdError>`.
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`.
- [ ] **Step 6:** Commit `"arch-03: migrate pages, document, forms, a11y, pdfa to mutate and CmdError"`.

### Task 5: Migrate `items.rs`, `textedit.rs`, `objedit.rs`, `linkedit.rs`

**Files:**
- Modify: `src-tauri/src/items.rs` (5 `with_session`, 3 `changed`, 8 `map_err`)
- Modify: `src-tauri/src/textedit.rs` (8 `with_session`, 8 `changed`, 19 `map_err`)
- Modify: `src-tauri/src/objedit.rs` (2 `with_session`, 1 `changed`, 4 `map_err`)
- Modify: `src-tauri/src/linkedit.rs` (3 `with_session`, 2 `changed`, 5 `map_err`)

**Interfaces:**
- Consumes: `crate::edit::{mutate, mutate_with_engine, show_effect, with_session}`, `crate::error::CmdError`.
- Produces: All commands in these 4 modules return `Result<_, CmdError>` (except `para_open` and `para_commit`, which retain `Result<_, ParaError>`).

- [ ] **Step 1:** Migrate `src-tauri/src/items.rs`:
  - Change internal helpers `turn_of`, `to_view`, `views` and commands `items_page`, `items_set`, `item_set`, `item_picture`, `new_document`, `doc_margins` to `Result<_, CmdError>`.
  - Replace `changed(engine, doc, s, vec![page], None)` in `items_set` and `item_set` with `show_effect(engine, doc, s, effect, None)?`.
- [ ] **Step 2:** Migrate `src-tauri/src/objedit.rs` and `src-tauri/src/linkedit.rs`:
  - `objedit::object_set` -> `mutate_with_engine`; `objedit::objects_page` -> `Result<Vec<ObjectView>, CmdError>`.
  - `linkedit::bookmark_edit` -> `mutate`; `linkedit::links_page` and `linkedit::link_set` -> `Result<_, CmdError>` using `show_effect`.
- [ ] **Step 3:** Migrate `src-tauri/src/textedit.rs`:
  - Convert `paragraph_split` and `paragraph_join` to `mutate`.
  - Convert `scan_set`, `paragraph_set`, `para_cancel` to `mutate_with_engine` (note `para_cancel` returns early with empty `Changed` when `s.live_page().is_none()` — keep `with_session` + `show_effect` so no-op cancel avoids unnecessary `set_overlay` / `persist`!).
  - Convert `paragraphs_page`, `para_live`, `reading`, `begin_reading` to `Result<_, CmdError>`.
  - Update `para_session` to take `FnOnce(&Engine, &mut Session) -> Result<Result<R, ParaError>, CmdError>`, and update `para_open` / `para_commit` to use `show_effect` while preserving `ParaError`'s exact JSON shape (`{ message, changed }`).
- [ ] **Step 4:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`.
- [ ] **Step 5:** Commit `"arch-03: migrate items, textedit, objedit, linkedit to mutate and CmdError"`.

### Task 6: Migrate `exchange.rs`, `sign.rs`, `scripts.rs`, `measure.rs` and remove legacy `changed`

**Files:**
- Modify: `src-tauri/src/exchange.rs` (5 `with_session`, 1 `changed`, 8 `map_err`)
- Modify: `src-tauri/src/sign.rs` (3 `with_session`, 6 `map_err`)
- Modify: `src-tauri/src/scripts.rs` (5 `with_session`, 2 `changed`, 1 `map_err`)
- Modify: `src-tauri/src/measure.rs` (2 `with_session`, 2 `changed`, 16 `map_err`)
- Modify: `src-tauri/src/edit.rs` (remove deprecated `changed` wrapper)

**Interfaces:**
- Consumes: `crate::edit::{mutate, show_effect, with_session}`, `crate::error::CmdError`.
- Produces: All 14 session modules migrated; legacy `edit::changed` removed.

- [ ] **Step 1:** Migrate `src-tauri/src/exchange.rs`:
  - Convert `write_atomic`, `comments_export`, `form_data_export`, `data_import` (using `show_effect`), `redaction_audit`, `has_redact_marks` to `Result<_, CmdError>`.
- [ ] **Step 2:** Migrate `src-tauri/src/sign.rs`:
  - Convert `signatures_check`, `doc_is_signed`, `decode_graphic`, `sign_certificate` to `Result<_, CmdError>` (preserving custom `format!("could not sign {}: {e}", ...)` and `format!("cannot read {p}: {e}")` messages).
- [ ] **Step 3:** Migrate `src-tauri/src/scripts.rs`:
  - Convert `DocScripts::running`, `read_scripts`, `done`, `form_scripts`, `form_scripts_allow`, `field_keystroke`, `field_commit`, `field_button` to `Result<_, CmdError>`, using `show_effect` in `done` and `field_commit`.
- [ ] **Step 4:** Migrate `src-tauri/src/measure.rs`:
  - Convert `affine`, `prepare`, `measure_page`, `scale_for`, `measure_track`, `build`, `measure_add`, `scale_of`, `measure_set_scale`, `measure_list`, `measure_read` to `Result<_, CmdError>`.
  - `measure_add` uses `mutate_with_engine` (or `with_session` + `show_effect`), `measure_set_scale` accumulates `Effect` across its `add_page_scale` loop and merges `end_group`'s `Effect` before calling `show_effect` (never passing only `end_group`'s empty `Effect`).
- [ ] **Step 5:** Delete the transitional `crate::edit::changed` function from `src-tauri/src/edit.rs`.
- [ ] **Step 6:** Audit with `Select-String` across the 14 session files that zero bare `.map_err(|e| e.to_string())` or `changed(` calls remain, and confirm every modified file is under 1,000 production lines.
- [ ] **Step 7:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`.
- [ ] **Step 8:** Commit `"arch-03: migrate exchange, sign, scripts, measure and remove legacy changed"`.

### Task 7: Whole-suite verification, agent scenarios, close test, and bench comparison

**Files:** None (verification only).

- [ ] **Step 1:** Run full Rust and TS checks:
  `cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo deny check licenses; npm run lint; npm run check`
- [ ] **Step 2:** Build release exe (`npx tauri build --no-bundle`).
- [ ] **Step 3:** Run `powershell -ExecutionPolicy Bypass -File tests/close.ps1` → all 7 cases PASS.
- [ ] **Step 4:** Run the 13 `scripts/agent-drive.mjs` scenarios listed in **Bench & Check Gates** + `node scripts/agent-fuzz.mjs <out>` → all PASS.
- [ ] **Step 5:** Run `edits-bench app` (5 runs on `corpus/files/synthetic/latin-text-2000p.pdf`) and compare medians against Task 0 baseline (no regression).
