# Architecture Plan 13: One Document Registry

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Unify document opening and closing across tabs and agent silent documents behind one registry (`docs::open(app, path, pw, Mode::{Tab, Silent})` and `docs::close(app, doc)`), with a `PerDoc` trait implemented by every per-document store and registered once at start-up so `close_doc` and `close_silent` tear down every store identically (fixing the confirmed `ScriptState` leak on `close_silent` and uncancelled `ExportState`, `CompareState`, and `Searches` on close).

**Architecture:**
- Create `src-tauri/src/docs.rs` defining `Mode::{Tab, Silent}`, `Phase::{BeforeEngine, AfterEngine}`, `trait PerDoc: Send + Sync { fn closed(&self, doc: DocId); }`, `Registry`, `docs::open`, and `docs::close`.
- Convert the 10 per-document (`DocId`-keyed) stores to cheap-to-clone `Arc`-backed handles implementing `PerDoc`:
  - **Before `engine.close(doc)`** (cancel background work and drop sessions/caches): `OcrState`, `Searches` (already `Arc<Searches>`), `ExportState`, `CompareState`, `MeasureState`, `ScriptState`, `EditState`, `LiveAffine`.
  - **After `engine.close(doc)`** (delete backing temp files only after PDFium releases Windows file handles): `DocxState`, `XfaState` (promoted from module-level `static OPEN` to a managed `XfaState`).
- `EditState` records `silent: bool` per slot on `opened` vs `opened_silent` so `PerDoc::closed(doc)` removes recovery files for `Mode::Tab` documents and leaves recovery files untouched for `Mode::Silent` documents — one uniform `closed(doc)` signature with zero special-casing in `docs::close`.
- `lib.rs` registers each per-document store ONCE through `docs::manage_per_doc(builder, &mut registry, phase, store)`, which both calls `.manage(store.clone())` (preserving every existing `tauri::State<'_, T>` signature untouched) and registers `Arc<dyn PerDoc>` in `Registry`.
- `open_doc` (`lib.rs`) and `open_silent` (`agent/host.rs`) both call `docs::open`; `close_doc` (`lib.rs`) and `close_silent` (`agent/host.rs`) both call `docs::close`.
- Explicitly out of scope for `PerDoc` (documented in `docs.rs`): `textedit::Readers` (RAII `Drop`-guarded active reads), `print::OPEN` (ephemeral print-preview sheets closed by `print_close`), and `writer::WriterState` (keyed by `WriterId`, not `DocId`).

**Status (2026-12-24): done.** Differences from the plan as written:
- Nine stores, not ten: Plan 12 already removed `LiveAffine`.
- No `manage_per_doc`: `docs::Stores` holds the nine handles and both `Stores::manage` (hands each to Tauri, with the `Registry`) and `Stores::registry` take it apart field by field, so a new field does not compile until it is placed in both. The tests build the production registry with `Stores::default().registry()`.
- `EditState` keeps one map of `Open { slot, silent }`; `EditState::open(.., Mode)` replaces `opened` and `opened_silent`, and `PerDoc::closed` replaces `closed` and `closed_silent`.
- Handles share state through `Arc` fields (`OcrState` has `Arc<Mutex<Inner>>` and `Arc<Condvar>`); no `Tauri::State` signature changed.
- Tests share one recovery folder (`edit::test_recovery_dir`): the folder is set once per process, and a test that removed its own folder could take it from the others.
- Closing a silent document now also cancels its OCR, searches, export and compare runs and drops its measure cache, as a tab's close does.
- Release build: `tests/close.ps1` passes, as do the agent scenarios that open and close silent documents (`silent.json`, `closed-tab.json`, `documents.json`) and the UI scenarios that close tabs.

**Tech Stack:** Rust (`edits-core`, `edits-edit`, Tauri v2 managed state).

**Spec:** `docs/superpowers/specs/2026-12-23-architecture-review.md` (Confirmed Defects: `src-tauri/src/agent/host.rs:596-602` `ScriptState` leak on `close_silent`; Structural Changes: Section J).

**Dependencies:**
- **Independent of Plans 02–12**, with two coordination notes:
  - **Plan 03 (`EditState`):** Both Plan 03 and Plan 13 touch `EditState` in `src-tauri/src/edit.rs`. If Plan 03 has already landed, `EditState` already uses `HashMap<DocId, Arc<Mutex<Slot>>>` and we store `silent: bool` beside `Slot` (inside the per-doc lock or a small `DocSlot { slot: Slot, silent: bool }`) and wrap `EditState` in `Arc<EditInner>`. If Plan 13 runs before Plan 03, `EditState` stores `DocSlot { slot: Slot, silent: bool }` in its existing map and Plan 03 wraps `DocSlot` in `Arc<Mutex<DocSlot>>`.
  - **Plan 12 (`LiveAffine`):** Plan 12 removes `textedit::LiveAffine` once `Engine::page_map` replaces it. If Plan 12 lands first, skip `LiveAffine` here (9 stores instead of 10); if Plan 13 lands first, Plan 12 drops `LiveAffine` from `Stores` in one line.

## Bench & Check Gates

Run before Task 1 (baseline) and after the final task:
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `npm run lint` and `npm run check`
- Release build (`npx tauri build --no-bundle`):
  - `powershell -ExecutionPolicy Bypass -File tests/close.ps1` (all 7 close scenarios: no file, one file, large file with index running, search running, agent connected, paragraph open, paragraph typed into)
  - `edits-bench app` (5 runs on `corpus/files/synthetic/latin-text-2000p.pdf`): verify launch `initial` pre-open overlap is completely preserved (no startup regression!)
  - Agent scenarios:
    - `node scripts/agent-drive.mjs tests/agent/silent.json <out>`
    - `node scripts/agent-drive.mjs tests/agent/xfa.json <out>`
    - `node scripts/agent-drive.mjs tests/agent/docx.json <out>`
    - `node scripts/agent-drive.mjs tests/agent/forms.json <out>`
    - `node scripts/agent-drive.mjs tests/agent/js.json <out>`
    - `node scripts/agent-drive.mjs tests/agent/compare.json <out>`
    - `node scripts/agent-drive.mjs tests/agent/export-flow.json <out>`
    - `node scripts/agent-drive.mjs tests/agent/measure.json <out>`
    - `node scripts/agent-drive.mjs tests/agent/closed-tab.json <out>`
    - `node scripts/agent-drive.mjs tests/agent/open-protected.json <out>`

## Global Constraints

- **Wire compatibility:** `open_doc`, `close_doc`, `docx_close`, and MCP `open` / `close` keep their exact command names, parameters, and return types.
- **Launch pre-open preserved:** `docs::open` for `Mode::Tab` with `path = None, password = None` MUST still consume `AppState::initial` so the background PDFium open overlaps WebView start-up (`edits-bench app` first-page latency unchanged).
- **XFA non-blocking open preserved:** `docs::open` with `Mode::Tab` does NOT run `xfa::prepare_here` (the front end still runs `xfa_open` after the first page so non-XFA opens never pay for catalog inspection). `open_silent` continues to call `xfa::prepare_here` before calling `docs::open(..., Mode::Silent)`.
- **Windows file-handle ordering:** `DocxState::closed` and `XfaState::closed` MUST run in `Phase::AfterEngine` (after `engine.close(doc)` returns) so PDFium has released handles to view/copy `.pdf` files before `std::fs::remove_file`.
- **Line limit:** No file passes 1,000 production lines (`src-tauri/src/docs.rs` will be ~160 production lines; `lib.rs` and `host.rs` shrink).
- **No new `unsafe`.**
- **Per-task gate:** `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `npm run lint`, and `npm run check` pass after every task.

## Review Focus

- **All 10 per-document stores torn down identically on `close_doc` AND `close_silent`:** Unit test populates every registered store (`OcrState`, `Searches`, `ExportState`, `CompareState`, `MeasureState`, `ScriptState`, `EditState`, `LiveAffine`, `DocxState`, `XfaState`) for both a `Mode::Tab` doc and a `Mode::Silent` doc, runs `Registry::close_with`, and asserts EVERY store is empty/cancelled afterward (Task 4 test `every_registered_store_is_cleaned_up_on_tab_and_silent_close`).
- **`ScriptState` leak on `close_silent` fixed (confirmed defect `host.rs:596-602`):** Reading form fields (`forms::form_fields` / `scripts::shown_texts`) on a silent document inserts a `ScriptState` entry; closing the silent document removes it (Task 4 test `silent_close_clears_script_state_and_keeps_recovery`).
- **Engine close ordering:** `BeforeEngine` stores run before the `engine.close(doc)` closure; `AfterEngine` stores (`DocxState`, `XfaState`) run strictly after it (Task 1 test `before_and_after_engine_phases_run_in_order`).
- **Silent recovery preservation:** Closing a `Mode::Silent` document removes its `EditState` slot without deleting an existing recovery file for the same path; closing a `Mode::Tab` document deletes the recovery file (Task 2 test `edit_state_per_doc_closed_respects_silent_mode`).
- **Shared XFA copy reference counting:** If both a tab and a silent open hold the same XFA copy path, closing one leaves the copy on disk; closing the second removes the copy and its `.json` report (Task 2 test `a_shared_copy_stays_until_its_last_document_closes` migrated to `XfaState`).

---

### Task 0: Branch and baseline

- [x] **Step 1:** `git switch -c arch-13-document-registry`.
- [x] **Step 2:** Run baseline checks:
  `cargo test --workspace; cargo clippy --workspace --all-targets -- -D warnings; npm run lint; npm run check`
- [x] **Step 3:** Build release exe (`npx tauri build --no-bundle`), run `tests/close.ps1`, and record baseline `edits-bench app` median (5 runs on `corpus/files/synthetic/latin-text-2000p.pdf`).

### Task 1: Create `src-tauri/src/docs.rs` with `PerDoc`, `Mode`, `Phase`, and `Registry`

**Files:**
- Create: `src-tauri/src/docs.rs`
- Modify: `src-tauri/src/lib.rs` (`mod docs;`)

**Interfaces:**
- Produces (in `crate::docs`):
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Mode { Tab, Silent }`
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Phase { BeforeEngine, AfterEngine }`
  - `pub trait PerDoc: Send + Sync { fn closed(&self, doc: DocId); }`
  - `#[derive(Default)] pub struct Registry { before: Vec<(&'static str, Arc<dyn PerDoc>)>, after: Vec<(&'static str, Arc<dyn PerDoc>)> }`
    - `pub fn register(&mut self, phase: Phase, name: &'static str, store: Arc<dyn PerDoc>)`
    - `pub fn names(&self) -> Vec<&'static str>` (for tests verifying registration completeness)
    - `pub fn close_with(&self, doc: DocId, close_engine: impl FnOnce())` — runs every `before` store's `closed(doc)`, calls `close_engine()`, then runs every `after` store's `closed(doc)`.
  - `pub fn manage_per_doc<R: tauri::Runtime, T>(builder: tauri::Builder<R>, registry: &mut Registry, phase: Phase, name: &'static str, store: T) -> tauri::Builder<R>` where `T: PerDoc + Clone + Send + Sync + 'static` — calls `registry.register(phase, name, Arc::new(store.clone()))` and `builder.manage(store)` in one call so a store cannot be managed through it without being registered.
  - Note for `Arc<text::Searches>` (which is managed as `Arc<Searches>`): `impl<T: PerDoc> PerDoc for Arc<T>` lets `manage_per_doc` accept `Arc<Searches>` directly with zero signature changes in `text.rs`!
- Consumes: `edits_core::{DocId, DocInfo, Engine, EngineError}`.

- [x] **Step 1: Add failing unit tests in `src-tauri/src/docs.rs`**
  - `before_and_after_engine_phases_run_in_order`: register two mock `PerDoc` stores in `BeforeEngine` and two in `AfterEngine`, call `reg.close_with(42, || log.push("engine"))`, assert `log == ["b1", "b2", "engine", "a1", "a2"]` and each received `doc == 42`.
  - `arc_per_doc_blanket_impl_forwards_closed`: verify `Arc<MockStore>` implements `PerDoc` and `Clone`.
- [x] **Step 2:** Run `cargo test -p edits docs::tests` → FAIL (module missing).
- [x] **Step 3:** Create `src-tauri/src/docs.rs` with `Mode`, `Phase`, `PerDoc`, `impl<T: PerDoc> PerDoc for Arc<T>`, `Registry`, and `manage_per_doc`; add `mod docs;` in `src-tauri/src/lib.rs`.
- [x] **Step 4:** Run `cargo test -p edits docs::tests` → PASS.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`.
- [x] **Step 6:** Commit `"arch-13: add docs::Registry and PerDoc trait"`.

### Task 2: Implement `PerDoc` on `EditState` (preserving silent recovery semantics) and `XfaState`

**Files:**
- Modify: `src-tauri/src/edit.rs`
- Modify: `src-tauri/src/xfa.rs`

**Interfaces:**
- Produces (`crate::edit::EditState`):
  - `#[derive(Clone, Default)] pub struct EditState(Arc<EditInner>)` (cheap clone for `manage_per_doc`, zero change to `tauri::State<'_, EditState>` callers).
  - Each open entry tracks `silent: bool` (set `false` by `opened`, `true` by `opened_silent` — or unified `pub fn open(&self, doc: DocId, path: PathBuf, pages: u32, password: &str, mode: crate::docs::Mode)`).
  - `impl PerDoc for EditState`: `closed(&self, doc: DocId)` removes pending recovery for `doc`, removes the slot, and calls `forget_recovery(s.path())` ONLY when `!silent`.
  - Keep `pub fn has_doc(&self, doc: DocId) -> bool` (`#[cfg(test)]`) for Task 4's integration test.
- Produces (`crate::xfa::XfaState`):
  - Replace module-level `static OPEN: Mutex<Option<HashMap<DocId, PathBuf>>>` with managed `#[derive(Clone, Default)] pub struct XfaState(Arc<Mutex<HashMap<DocId, PathBuf>>>)`.
  - `XfaState::opened(&self, doc: DocId, path: &Path)` — records `doc -> path` when `path.parent() == Some(dir().as_path())`.
  - `impl PerDoc for XfaState` — `closed(&self, doc: DocId)` removes `doc`, and deletes the copy + `.json` report only if no other open `DocId` still references that copy path.
  - Keep `#[cfg(test)] pub fn is_tracking(&self, doc: DocId) -> bool` for Task 4's test.

- [x] **Step 1: Add failing unit tests in `edit.rs` and `xfa.rs`**
  - In `edit.rs`: `edit_state_per_doc_closed_respects_silent_mode`: open doc `1` with `Mode::Silent` and doc `2` with `Mode::Tab` on a PDF that has a recovery file; call `PerDoc::closed(&st, 1)` -> slot `1` gone, recovery file STILL exists with original bytes; call `PerDoc::closed(&st, 2)` -> slot `2` gone, recovery file REMOVED.
  - In `xfa.rs`: migrate `a_shared_copy_stays_until_its_last_document_closes` to instantiate a fresh `XfaState::default()` and invoke `PerDoc::closed(&st, 9001)` / `PerDoc::closed(&st, 9002)`.
- [x] **Step 2:** Run `cargo test -p edits edit::tests; cargo test -p edits xfa::tests` → FAIL.
- [x] **Step 3:** Implement `Arc`-backed `EditState` + `PerDoc` in `src-tauri/src/edit.rs` and `XfaState` + `PerDoc` in `src-tauri/src/xfa.rs`. Update temporary call sites in `lib.rs` and `agent/host.rs` so the workspace compiles cleanly (Task 4 will unify them through `docs::open` / `docs::close`).
- [x] **Step 4:** Run `cargo test -p edits` → PASS.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`.
- [x] **Step 6:** Commit `"arch-13: implement PerDoc on EditState and managed XfaState"`.

### Task 3: Implement `PerDoc` on the remaining 8 per-document stores

**Files:**
- Modify: `src-tauri/src/ocr.rs` (`OcrState`)
- Modify: `src-tauri/src/text.rs` (`Searches`)
- Modify: `src-tauri/src/export.rs` (`ExportState`)
- Modify: `src-tauri/src/compare.rs` (`CompareState`)
- Modify: `src-tauri/src/measure.rs` (`MeasureState`)
- Modify: `src-tauri/src/scripts.rs` (`ScriptState`)
- Modify: `src-tauri/src/textedit.rs` (`LiveAffine`)
- Modify: `src-tauri/src/docx.rs` (`DocxState`)

**Interfaces:**
- Produces (`#[derive(Clone, Default)]` `Arc`-backed handle + `impl PerDoc` on each):
  - `OcrState`: `closed(doc)` -> `self.cancel(doc)`.
  - `Searches`: add `pub fn cancel_doc(&self, doc: DocId)` (sets stop flag for every entry whose `(d, _)` equals `doc`); `impl PerDoc for Searches` calls `self.cancel_doc(doc)`.
  - `ExportState`: add `pub fn cancel(&self, doc: DocId)` (reused by `export_cancel`); `impl PerDoc for ExportState` calls `self.cancel(doc)`.
  - `CompareState`: `impl PerDoc for CompareState` calls `self.cancel(doc)`.
  - `MeasureState`: `impl PerDoc for MeasureState` calls `self.closed(doc)`.
  - `ScriptState`: `impl PerDoc for ScriptState` calls `self.closed(doc)`.
  - `LiveAffine`: `impl PerDoc for LiveAffine` calls `self.forget(doc)`.
  - `DocxState`: `impl PerDoc for DocxState` calls `self.closed(doc)` (registered in `Phase::AfterEngine`).
- Note: Wrap each struct's inner `Mutex` (or `Inner` + `Condvar` + `models` for `OcrState`) in `Arc` so cloning shares the exact same state without changing any `tauri::State<'_, T>` command signature.

- [x] **Step 1: Add failing unit tests for newly covered stores**
  - In `text.rs`: `searches_per_doc_closed_cancels_only_target_doc` — insert stop flags for doc `1` (two searches) and doc `2` (one search); call `PerDoc::closed(&searches, 1)` -> both doc `1` flags are `true`, doc `2` flag stays `false`.
  - In `export.rs`: `export_state_per_doc_closed_sets_stop_flag` — insert stop flags for doc `1` and doc `2`; call `PerDoc::closed(&st, 1)` -> doc `1` stopped, doc `2` untouched.
  - In `scripts.rs`: `script_state_per_doc_closed_removes_entry` — insert via `st.with(7, ...)`; call `PerDoc::closed(&st, 7)` -> entry removed.
- [x] **Step 2:** Run `cargo test -p edits` → FAIL.
- [x] **Step 3:** Add `Arc` backing + `Clone` + `impl PerDoc` to all 8 stores above. Add `#[cfg(test)]` inspection helpers where needed so Task 4 can verify every store is empty/cancelled after `Registry::close_with`.
- [x] **Step 4:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`.
- [x] **Step 5:** Commit `"arch-13: implement PerDoc on all remaining per-document stores"`.

### Task 4: Wire `docs::open`, `docs::close`, and single-point registration in `lib.rs` and `agent/host.rs`

**Files:**
- Modify: `src-tauri/src/docs.rs` (add `docs::open`, `docs::close`, `docs::register_stores`)
- Modify: `src-tauri/src/lib.rs` (use `docs::manage_per_doc` / `docs::register_stores`, `open_doc` -> `docs::open`, `close_doc` -> `docs::close`)
- Modify: `src-tauri/src/agent/host.rs` (`open_silent` -> `docs::open`, `close_silent` -> `docs::close`)

**Interfaces:**
- Produces (in `src-tauri/src/docs.rs`):
  - `pub async fn open(app: &tauri::AppHandle, path: Option<PathBuf>, password: Option<String>, mode: Mode) -> Result<DocInfo, EngineError>`:
    - For `Mode::Tab` with `path = None, password = None`: consumes `AppState::initial` pre-open receiver (preserving startup overlap).
    - For `Mode::Tab` with `path = None, password = Some(pw)`: opens `AppState::args.file` with `password`.
    - For `path = Some(p)` (both `Mode::Tab` and `Mode::Silent`): opens `p` with `password` on `spawn_blocking`.
    - After engine open succeeds:
      - If `mode == Mode::Tab`: starts background text indexing (`text::start_index(engine, info.doc)`).
      - If `opened_path` is `Some(p)`: calls `app.state::<XfaState>().opened(info.doc, &p)` and `app.state::<EditState>().open(info.doc, p, info.page_count, pw, mode)`.
    - Returns `Ok(info)`.
  - `pub fn close(app: &tauri::AppHandle, doc: DocId)`:
    - Calls `app.state::<Registry>().close_with(doc, || app.state::<AppState>().engine.close(doc))`.
  - `pub fn register_all(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry>` (or a helper taking the 10 store instances and returning `Registry`, so unit tests can build the EXACT same `Registry` without a `tauri::Builder`!):
    ```rust
    pub struct Stores {
        pub searches: Arc<text::Searches>,
        pub edits: edit::EditState,
        pub measures: measure::MeasureState,
        pub scripts: scripts::ScriptState,
        pub live: textedit::LiveAffine,
        pub ocr: ocr::OcrState,
        pub export: export::ExportState,
        pub compare: compare::CompareState,
        pub docx: docx::DocxState,
        pub xfa: xfa::XfaState,
    }
    impl Stores {
        pub fn registry(&self) -> Registry { /* registers all 8 BeforeEngine + 2 AfterEngine */ }
        pub fn manage<R: tauri::Runtime>(self, builder: tauri::Builder<R>) -> tauri::Builder<R> { ... }
    }
    ```
    Look at the leverage of `Stores`: `lib.rs` calls `Stores::default().manage(builder)` ONCE, and unit tests construct `Stores::default()` and call `stores.registry()` to test the exact production registration!
- Simplifies:
  - `lib.rs::open_doc` becomes a 3-line wrapper calling `docs::open(&app, path.map(PathBuf::from), password, docs::Mode::Tab).await`.
  - `lib.rs::close_doc` loses its `#[allow(clippy::too_many_arguments)]` and 7 state parameters, becoming:
    ```rust
    #[tauri::command]
    fn close_doc(app: tauri::AppHandle, doc: DocId) {
        docs::close(&app, doc);
    }
    ```
  - `agent/host.rs::open_silent` keeps its non-PDF refusal + `xfa::prepare_here` step, then calls `docs::open(app, Some(path), password, docs::Mode::Silent).await` (removing duplicated `engine.open`, `edits.opened_silent`, `xfa::opened`).
  - `agent/host.rs::close_silent` becomes a 1-line delegation to `crate::docs::close(app, doc)` (or callers call `crate::docs::close` directly).

- [x] **Step 1: Add failing end-to-end registry unit tests in `src-tauri/src/docs.rs`**
  - `every_registered_store_is_cleaned_up_on_tab_and_silent_close`:
    - Construct `stores = Stores::default()` and `reg = stores.registry()`.
    - Assert `reg.names()` contains all 10 stores (`ocr`, `searches`, `export`, `compare`, `measure`, `scripts`, `edits`, `live`, `docx`, `xfa`).
    - Populate EVERY ONE of the 10 stores for doc `101` (`Mode::Tab`) and for doc `102` (`Mode::Silent`, including a `ScriptState` entry as `form_fields`/`shown_texts` creates, plus a recovery file on disk for doc `102`'s path).
    - Call `reg.close_with(101, || ...)` and `reg.close_with(102, || ...)`.
    - Assert EVERY ONE of the 10 stores has torn down / cancelled doc `101` AND doc `102`, that `BeforeEngine` ran before `engine.close` and `AfterEngine` (`docx`, `xfa`) ran after `engine.close`, that doc `101`'s recovery file was deleted, and that doc `102`'s recovery file was preserved!
  - `silent_close_clears_script_state_and_keeps_recovery`: focused regression test for confirmed defect `host.rs:596-602`.
- [x] **Step 2:** Run `cargo test -p edits docs::tests` → FAIL.
- [x] **Step 3:** Implement `Stores`, `docs::open`, and `docs::close` in `src-tauri/src/docs.rs`; wire `lib.rs` and `agent/host.rs`; verify `docx_close` (still exposed in `lib.rs` for any caller) and `print_close` remain untouched and functional.
- [x] **Step 4:** Run `cargo test -p edits` → PASS.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`.
- [x] **Step 6:** Commit `"arch-13: unify open/close and register all per-doc stores in docs::Registry"`.

### Task 5: Whole-suite verification, `tests/close.ps1`, agent scenarios, and bench check

**Files:** None (verification only).

- [x] **Step 1:** Run full workspace checks:
  `cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`
- [x] **Step 2:** Build release exe (`npx tauri build --no-bundle`).
- [x] **Step 3:** Run `powershell -ExecutionPolicy Bypass -File tests/close.ps1` → all 7 close tests PASS (especially `search running`, `agent connected`, `paragraph open`, `paragraph typed into`).
- [x] **Step 4:** Run the 10 agent scenarios listed in **Bench & Check Gates** (`silent.json`, `xfa.json`, `docx.json`, `forms.json`, `js.json`, `compare.json`, `export-flow.json`, `measure.json`, `closed-tab.json`, `open-protected.json`) → all PASS.
- [x] **Step 5:** Run `edits-bench app` (5 runs on `corpus/files/synthetic/latin-text-2000p.pdf`) and compare medians against Task 0 baseline (confirm `initial` launch pre-open overlap is intact with zero regression).
