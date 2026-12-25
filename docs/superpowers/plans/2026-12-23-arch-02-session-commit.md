# Architecture Plan 02: Session Commit Seam, `Effect`, and `Versioned<T>`

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace every hand-written push/rebuild/rollback sequence and the `layout_changed`/`redraw` side-channel flags on `edits_edit::Session` with a single `Session::commit(Command) -> Result<Effect, EditError>` seam, a typed `Effect { pages, redraw, layout }` return value, and a generic `Versioned<T>` backing the three document-wide versioned values (`outlines`, `props`, `catalog_meta`).

**Architecture:** `crates/edits-edit/src/session/versioned.rs` defines `Effect`, `Versioned<T>`, and `SlotKind` (`Outline`, `Props`, `CatalogMeta`). `Session::commit` (and `commit_batch` for multi-command atomic steps such as `set_fields` and `redraw_fields`) drops any open live block, applies commands forward to compute `Effect`, rebuilds the incremental update, and only records the undo step (and clears `redo`) after `rebuild()` succeeds—on failure it reverts the command(s) and trims any newly pushed arena elements, leaving `undo`, `redo`, `status()`, and live-hole state intact. Every `Session` mutator returns `Effect` (or `(T, Effect)`); `src-tauri/src/edit.rs::changed` consumes `Effect` directly and `Session::take_layout_changed` / `Session::take_redraw` are deleted.

**Tech Stack:** Rust (`edits-edit`, `edits-craft`, `edits-bench`, `src-tauri`).

**Spec:** `docs/superpowers/specs/2026-12-23-architecture-review.md` (Section A, Session side; Confirmed defects row 5).

**Dependencies:**
- **Upstream:** None hard. Plan 01's confirmed-defect rollback fixes for `session/clean.rs:376-391`, `session.rs` (`set_document_language`, `set_display_doc_title`), and `session/fields.rs` (`set_fields`, `redraw_fields`) are superseded if Plan 01 landed first, or resolved automatically here if Plan 02 lands first.
- **Downstream:** Plan 03 (`src-tauri` per-doc locks, `mutate`, `CmdError`) consumes `Effect`; Plan 06 (`LayerStore` and `set_layer`) builds on `Versioned<T>` / `Effect`.

**Bench & Check Gates:**
Run before Task 1 and after the final task (expect identical pass/fail results):
- `edits-bench pdf-check`
- `edits-bench pages-check`
- `edits-bench forms-check`
- `edits-bench damage-check`
- `edits-bench a11y-check`
- `edits-bench js-check`
- `edits-bench xfdf-check`
- Workspace checks after every task: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo deny check licenses`, `npm run lint`, `npm run check`.

## Global Constraints

- Behaviour is preserved (the one intentional fix is rollback on failed `rebuild()`: previously `set_properties`, `set_document_language`, `set_display_doc_title`, `set_fields`, and `redraw_fields` left the step on `undo`, and all callers cleared `redo` before `rebuild()`).
- Output PDF bytes for every edit, undo, redo, save, and export remain byte-identical.
- Recovery JSON backwards compatibility is preserved: existing `RECOVERY_1_0` (`crates/edits-edit/src/session/text.rs:1940-1966`) and pre-Plan-02 recovery files with `outlines`/`outline_at`, `props`/`props_at`, `catalog_meta`/`catalog_meta_at`, and `Command::{Outline, Props, CatalogMeta}` load cleanly through `Session::restore`.
- No file passes 1,000 production lines because of this plan; `crates/edits-edit/src/session.rs` (~1,200 prod lines) shrinks by extracting `versioned.rs` and deleting duplicated rollback code.
- No GPL/AGPL dependencies (`cargo deny check licenses`), no new `unsafe`.
- The whole workspace compiles and passes `cargo test --workspace` after every task.

## Review Focus

- **Atomic rollback on rebuild failure:** A failed `rebuild()` in `add`, `remove`, `change`, `flatten`, `set_order`, `set_properties`, `edit_bookmarks`, `set_document_language`, `set_display_doc_title`, `set_fields`, or `redraw_fields` leaves `status()` (`dirty`, `can_undo`, `can_redo`), `undo`, `redo`, and the document state identical to before the call (Task 2 tests `commit_rolls_back_on_rebuild_failure` and `commit_preserves_redo_stack_on_failure`).
- **Live block closure effect:** Committing any mutation while a live paragraph is open closes the live block and includes its page index in `Effect::redraw` (Task 3 test `commit_while_live_open_reports_live_page_in_redraw`).
- **Multi-page group effect accumulation:** `measure_set_scale` (`src-tauri/src/measure.rs:530-541`) and `set_display_doc_title` (`session.rs:840-873`) merge every inner mutation's `Effect` instead of relying on hidden `Session::redraw` accumulation (Task 4 test `display_doc_title_and_scale_group_merge_effects`).
- **Legacy recovery JSON:** `recovery_from_1_0_still_loads`, `a_stage3_recovery_without_spans_loads`, and a new test with legacy `Outline`/`Props`/`CatalogMeta` commands and fields deserialize and restore without error (Task 1 test `legacy_versioned_recovery_json_loads`).
- **OCR invisible layer:** `commit_ocr` (`src-tauri/src/edit.rs:846-849`) continues passing `effect.redraw` only to `engine.set_overlay_text` without forcing unnecessary page tile redraws.

---

### Task 1: Introduce `Effect`, `Versioned<T>`, and unified `Command::Version`

**Files:**
- Create: `crates/edits-edit/src/session/versioned.rs`
- Modify: `crates/edits-edit/src/session.rs` (declare `mod versioned;`, export `Effect`, replace `outlines`/`outline_at`, `props`/`props_at`, `catalog_meta`/`catalog_meta_at` with `Versioned<T>`, unify `Command::{Outline, Props, CatalogMeta}` into `Command::Version`, keep legacy `Recovery` & `Command` serde compatibility)
- Modify: `crates/edits-edit/src/lib.rs` (re-export `Effect`)
- Modify: `crates/edits-edit/src/session/bookmarks.rs`, `crates/edits-edit/src/session/clean.rs`, `crates/edits-edit/src/session/pages.rs` (read/write via `Versioned<T>` methods)

**Interfaces:**
- Produces:
  - `edits_edit::Effect { pub pages: Vec<u32>, pub redraw: Vec<u32>, pub layout: bool }` with:
    - `Effect::none() -> Self`
    - `Effect::with_page(page: u32) -> Self`
    - `Effect::with_pages(pages: Vec<u32>) -> Self`
    - `Effect::with_redraw(redraw: Vec<u32>) -> Self`
    - `Effect::layout() -> Self`
    - `Effect::merge(&mut self, other: Effect)` (sorts + dedups `pages` and `redraw`, ORs `layout`)
    - `Effect::is_empty(&self) -> bool`
  - `pub(super) struct Versioned<T> { pub(super) all: Vec<Arc<T>>, pub(super) at: Option<usize> }` with:
    - `current(&self) -> Option<&Arc<T>>`
    - `push(&mut self, value: T) -> (Option<usize>, Option<usize>)`
    - `set(&mut self, at: Option<usize>)`
    - `pop_last(&mut self, from: Option<usize>)`
    - `clamp(&mut self)`
  - `pub(super) enum SlotKind { Outline, Props, CatalogMeta }`
  - `Command::Version { kind: SlotKind, from: Option<usize>, to: Option<usize> }` with custom `Deserialize` (or wire enum) that also accepts legacy `{"Outline": ...}`, `{"Props": ...}`, `{"CatalogMeta": ...}`.
  - `Session::versioned_mut(&mut self, kind: SlotKind, at: Option<usize>)` (internal dispatch helper for `apply` and rollback).

- [ ] **Step 1: Write failing unit tests in `crates/edits-edit/src/session/versioned.rs` and `crates/edits-edit/src/session.rs`**
  - `effect_merge_dedups_and_unions_layout`: merging `{ pages: [2, 0], redraw: [1], layout: false }` with `{ pages: [0, 1], redraw: [1, 3], layout: true }` yields `{ pages: [0, 1, 2], redraw: [1, 3], layout: true }`.
  - `versioned_push_set_and_pop_last`: pushing two values tracks `from`/`to`, `set(None)` returns `current() == None`, `pop_last(from)` trims `all` and restores `at`.
  - `legacy_versioned_recovery_json_loads`: deserializes a recovery JSON containing legacy `"outlines"`, `"outline_at": 0`, `"props"`, `"props_at": 0`, `"catalog_meta"`, `"catalog_meta_at": 0`, and legacy undo entries `{"Outline": {"from": null, "to": 0}}`, `{"Props": {"from": null, "to": 0}}`, `{"CatalogMeta": {"from": null, "to": 0}}`, restores into a `Session`, verifies properties/bookmarks/catalog meta apply and undo cleanly.
- [ ] **Step 2:** Run `cargo test -p edits-edit versioned` → FAIL (`versioned` module does not exist).
- [ ] **Step 3:** Implement `crates/edits-edit/src/session/versioned.rs`. Replace the six fields on `Session` (`outlines`/`outline_at`, `props`/`props_at`, `catalog_meta`/`catalog_meta_at`) with `outline: Versioned<Vec<Bookmark>>`, `props: Versioned<Properties>`, `catalog_meta: Versioned<CatalogMeta>`. Replace `Command::{Outline, Props, CatalogMeta}` with `Command::Version { kind, from, to }` plus a `CommandWire` serde helper so legacy recovery JSON still deserializes. Keep `Recovery` serializing/deserializing both legacy flat fields and new `Versioned` fields (using `Recovery` wire shim so `RECOVERY_1_0` and `a_stage3_recovery_without_spans_loads` pass untouched). Update `bookmarks.rs`, `clean.rs`, `pages.rs`, and `session.rs` to use `Versioned<T>`.
- [ ] **Step 4:** Run `cargo test -p edits-edit` → PASS (including `recovery_from_1_0_still_loads`, `a_stage3_recovery_without_spans_loads`, `bookmarks_are_added_moved_renamed_and_deleted`, `properties_change_undo_and_save`).
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` → PASS. Commit `"arch-02: add Effect, Versioned<T>, and unified Command::Version"`.

---

### Task 2: Add `Session::commit` / `commit_batch` with atomic rollback

**Files:**
- Modify: `crates/edits-edit/src/session.rs` (`commit`, `commit_batch`, `record`, `apply -> Effect`, `rollback_arena`, delete `push` and `rolled_back`)
- Modify: `crates/edits-edit/src/session/pages.rs` (`diff_order(&old, &new) -> Effect` replacing `note_change`; `set_order` calls `self.commit(Command::Pages { from, to })`; `replace_order` returns `Result<Effect, EditError>`)
- Modify: `crates/edits-edit/src/session/bookmarks.rs` (`edit_bookmarks` uses `commit`)
- Modify: `crates/edits-edit/src/session/clean.rs` (`set_properties` uses `commit`)
- Modify: `crates/edits-edit/src/session/fields.rs` (`set_fields` and `redraw_fields` use `commit_batch`)

**Interfaces:**
- Produces:
  - `Session::commit(&mut self, cmd: Command) -> Result<Effect, EditError>`
  - `Session::commit_batch(&mut self, cmds: Vec<Command>) -> Result<Effect, EditError>`
  - `Session::apply(&mut self, cmd: Command, backwards: bool) -> Effect` (pure state transition + `Effect`, no longer mutating `self.layout_changed` or `self.redraw` except keeping the temporary shim until Task 4 deletes those fields)
  - `pages::diff_order(old: &[PageSlot], new: &[PageSlot], index_of: &dyn Fn(u32) -> Option<u32>) -> Effect`
- Consumes: `Effect`, `Versioned<T>`, `Command::Version` from Task 1.

- [ ] **Step 1: Write failing tests in `crates/edits-edit/src/session.rs`**
  - `commit_rolls_back_on_rebuild_failure`: simulate a rebuild failure (e.g., a `#[cfg(test)]` hook `fail_next_rebuild: bool` on `Session`, or an invalid base page ref) and verify that `add`, `remove`, `change`, `flatten`, `set_properties`, `edit_bookmarks`, `set_document_language`, `set_fields`, `redraw_fields`, and `rotate_pages` all return `Err`, leave `s.status()` unchanged, leave `s.undo.len()` unchanged, and leave the observable state (`list`, `properties`, `is_flattened`, `page_count`, `fields`) identical to before the call.
  - `commit_preserves_redo_stack_on_failure`: perform two edits, `undo()` one (so `status().can_redo == true`), trigger a rebuild failure on a third edit, and assert `status().can_redo` is STILL `true` and `redo()` brings back the undone edit.
  - `commit_while_live_open_reports_live_page_in_redraw`: open a live paragraph on page 0 (`open_live`), then `add` an annotation on page 0 (or call `set_properties`); assert the live block is closed, no hole remains in the tail, and the returned `Effect` includes page 0 in `redraw`.
- [ ] **Step 2:** Run `cargo test -p edits-edit commit_rolls_back` → FAIL (rollback currently corrupts `undo`/`redo` for `set_properties`, `set_document_language`, `set_fields`, `redraw_fields`, and clears `redo` before `rebuild()` for all others).
- [ ] **Step 3:** Implement `Session::commit_batch` and `Session::commit`:
  1. Empty batch -> `Ok(Effect::none())`.
  2. `let live_key = self.drop_live_key();` (returns `Option<u32>` without touching `self.redraw`).
  3. Apply each `cmd` forward via `self.apply(cmd, false)` and merge into `effect`.
  4. Run `self.rebuild()`.
  5. On `Err(e)`: iterate `cmds.iter().rev()`, run `self.apply(*c, true)` and `self.rollback_arena(*c)` (popping newly appended `Entry` for `Add`, `e.versions.pop()` for `Change`, `field.versions.pop()` for `Field`, `orders.pop()` for `Pages`, `Versioned::pop_last` for `Version`), rebuild if `live_key.is_some()` so the dropped live hole does not linger, and return `Err(e.into())`. (`undo`, `redo`, `next_seq`, `group` are never touched.)
  6. On `Ok(())`: call `self.record_batch(&cmds)` (allocates one `seq` or reuses open `self.group`, pushes `(seq, cmd)` for each `cmd`, clears `self.redo`). If `live_key` is `Some(k)`, merge `self.index_of(k)` into `effect.redraw`. Return `Ok(effect)`.
  - Migrate `add`, `remove`, `change`, `flatten`, `set_document_language`, `set_display_doc_title`, `edit_bookmarks`, `set_properties`, `set_fields`, `redraw_fields`, and `set_order` to `commit` / `commit_batch`. Delete `push` and `rolled_back`.
  - Keep `self.layout_changed` / `self.redraw` updated from `effect` at the outer mutators ONLY as a temporary compatibility bridge until Tasks 3-4 convert public return types and callers.
- [ ] **Step 4:** Run `cargo test -p edits-edit` → PASS.
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` → PASS. Commit `"arch-02: route all Session mutations through atomic commit/commit_batch"`.

---

### Task 3: Return `Effect` from every `Session` mutator and delete `layout_changed` / `redraw` flags

**Files:**
- Modify: `crates/edits-edit/src/session.rs` (`add`, `remove`, `change`, `undo`, `redo`, `end_group`, `restore`, `flatten`, `set_document_language`, `set_display_doc_title`, remove `layout_changed: bool` and `redraw: BTreeSet<u32>`)
- Modify: `crates/edits-edit/src/session/pages.rs` (`move_pages`, `rotate_pages`, `delete_pages`, `duplicate_pages`, `insert_blank`, `insert_images`, `insert_images_on`, `insert_pdf`, `crop_pages`, `decorate_pages`, `undecorate_pages`; delete `take_layout_changed`, `take_redraw`, `note_change`)
- Modify: `crates/edits-edit/src/session/bookmarks.rs`, `clean.rs`, `fields.rs`, `items.rs`, `links.rs`, `objects.rs`, `ocr.rs`, `scales.rs`, `scan.rs`, `text.rs`, `live.rs` (`open_live`, `commit_live`, `cancel_live`, `drop_live`, `closed_live`)
- Modify: `crates/edits-edit/src/session/protect.rs`, `redact.rs`, `compress.rs` (remove dead `self.layout_changed = true;` lines after reopen)
- Modify: `crates/edits-craft/src/script.rs` (`s.set_fields` -> `effect.pages`)
- Modify: `src-tauri/src/edit.rs` (`changed` takes `effect: Effect` instead of `pages: Vec<u32>`; `commit_ocr` uses `effect.redraw`; remove dead `s.take_layout_changed(); s.take_redraw();`)
- Modify: `src-tauri/src/a11y.rs`, `document.rs`, `forms.rs`, `items.rs`, `linkedit.rs`, `measure.rs`, `objedit.rs`, `pages.rs`, `scripts.rs`, `sign.rs`, `textedit.rs` (pass `Effect` into `changed`; remove dead `take_layout_changed`/`take_redraw`)
- Modify: `crates/edits-bench/src/` (any test/check calling `add`/`set_field`/`undo` that destructures the return value, e.g., `check.rs`, `core_bench.rs`)

**Interfaces:**
- Produces:
  - Every `Session` mutator returns `Result<Effect, EditError>` or `Result<(T, Effect), EditError>`:
    - `add -> Result<(AnnotId, Effect), EditError>`
    - `insert_pdf -> Result<(u32, Effect), EditError>`
    - `set_items -> Result<(Vec<Item>, Effect), EditError>`
    - `set_link -> Result<(String, Effect), EditError>`
    - `open_live -> Result<(LiveBlock, Effect), EditError>`
    - All other mutators (`remove`, `change`, `undo`, `redo`, `end_group`, `restore`, `flatten`, `set_document_language`, `set_display_doc_title`, `set_properties`, `edit_bookmarks`, `set_field`, `set_fields`, `redraw_fields`, `move_pages`, `rotate_pages`, `delete_pages`, `duplicate_pages`, `insert_blank`, `insert_images`, `insert_images_on`, `crop_pages`, `decorate_pages`, `undecorate_pages`, `set_page_text`, `remove_page_text`, `set_page_object`, `add_page_scale`, `set_scan_text`, `split_paragraph`, `join_paragraphs`, `set_paragraph*`, `commit_live`, `cancel_live`) -> `Result<Effect, EditError>`.
  - `src-tauri/src/edit.rs::changed(engine: &Engine, doc: DocId, s: &Session, effect: Effect, id: Option<AnnotId>) -> Result<Changed, String>` (note `s: &Session`, no `&mut` needed because no flags are drained!).
- Consumes: `Session::commit`, `Session::commit_batch` from Task 2.

- [ ] **Step 1: Write/update tests asserting exact `Effect` values in `crates/edits-edit/src/`**
  - Update existing assertions on `s.take_layout_changed()` / `s.take_redraw()` in `session.rs:1748` (`a_page_scale_is_one_undo_step_and_kept_after_the_pages_own`), `pages.rs:1382, 1598`, `items.rs:923-924, 961-962`, `fields.rs:780`, `live.rs:831, 837` to assert directly on the returned `Effect` (`!effect.layout`, `effect.redraw == vec![1]`, `effect.layout`, etc.).
  - Add `display_doc_title_and_scale_group_merge_effects`: verifies `set_display_doc_title(Some("Title"))` merges both steps cleanly, and a `begin_group` + multiple `add_page_scale` calls + `end_group(false)` produces an `Effect` containing all rolled-back pages in `redraw`.
- [ ] **Step 2:** Run `cargo test -p edits-edit` → FAIL (methods do not yet return `Effect`).
- [ ] **Step 3:**
  - Change all `Session` mutators to return `Result<Effect, EditError>` / `Result<(T, Effect), EditError>`.
  - Delete `layout_changed: bool`, `redraw: BTreeSet<u32>`, `take_layout_changed`, `take_redraw`, and `note_change`.
  - Update `open_live` to return `(block, Effect::with_redraw(...))` (including any previously open live block's page index), `cancel_live` to return `Effect::with_redraw(page)` (or `Effect::none()` when none open), `commit_live` to merge the closed live page into the `change_paragraph` `Effect`, and `closed_live` (called when `undo`/`redo` has empty history) to return `Effect::with_redraw(page)` if a live block was dropped.
  - Update `src-tauri/src/edit.rs::changed` to take `effect: Effect` (with `s: &Session`):
    - If `effect.layout`: `engine.set_overlay_pages(doc, s.tail())` -> `info = Some(info)`.
    - Else if `!effect.redraw.is_empty()`: `engine.set_overlay_text(doc, s.tail(), effect.redraw.clone())`, merge `effect.redraw` into `effect.pages`.
    - Else: `show(engine, doc, s)`.
  - Update `src-tauri/src/measure.rs::measure_set_scale` to accumulate `let mut effect = Effect::none();` across the `add_page_scale` loop and merge `end_group`'s `Effect`.
  - Update `src-tauri/src/edit.rs::commit_ocr` to use `let effect = s.set_page_text(run, layers)?;` and pass `pages` to `engine.set_overlay_text` (ignoring `effect.redraw` for tiles because OCR is invisible).
  - Update all remaining `src-tauri/src/*.rs`, `crates/edits-craft/src/script.rs`, and `crates/edits-bench/src/*.rs` callers.
  - Note on `src-tauri/src/textedit.rs`: `para_open` uses the `Effect` returned by `open_live` (and on error passes `Effect::with_redraw(vec![p])` when a previous block was closed); `para_commit` merges `Effect::with_redraw(vec![page])` when `commit_live` errors so the closed hole is redrawn; `paragraph_split` / `paragraph_join` return `effect` whose `pages` already contains `vec![page]` from `regrouped_keys`!
- [ ] **Step 4:** Run `cargo test --workspace` → PASS.
- [ ] **Step 5:** Run full verification & bench gates:
  - `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo deny check licenses; npm run lint; npm run check`
  - `edits-bench pdf-check`, `pages-check`, `forms-check`, `damage-check`, `a11y-check`, `js-check`, `xfdf-check` — verify identical pass counts vs baseline.
  - Verify `crates/edits-edit/src/session.rs` shrank compared to before Task 1.
  - Commit `"arch-02: return Effect from all Session mutators and remove layout_changed/redraw flags"`.
