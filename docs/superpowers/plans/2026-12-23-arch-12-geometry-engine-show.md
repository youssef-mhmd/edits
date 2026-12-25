# Architecture Plan 12: Public `PageMap` and Atomic `Engine::show`

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Unify the three duplicate affine page-geometry maps into one public `edits_core::PageMap` cached per document/overlay in `Engine::page_map(doc, page)` — eliminating ~22 render-thread geometry round trips and ~12 hand-written rect corner folds — and collapse `Engine::reopen` and its five wrappers into one atomic `Engine::show(doc, Show)` render-thread job.

**Architecture:** `crates/edits-core/src/geom.rs` exports `PageMap` (`to_user`, `to_frac`, `rect_to_user`, `rect_to_frac`, `quarter_turns`, plus `f64` point helpers for measuring and `affine_f32` for the live-editor wire contract), replacing the private `PageMap` in `edits-core/src/text.rs:37-80`, `Affine`/`affine_from`/`apply` in `edits-core/src/snippet.rs:58-68`, and `Affine` in `src-tauri/src/measure.rs:26-55`. `Engine` caches `PageMap` per `(DocId, page)` guarded by a per-document generation counter bumped on `open`, `show`, and `close`, so callers read geometry from memory without waking the render thread after the first lookup per overlay. `Engine::show(doc, Show)` runs file/overlay/password reload, worker-source update, page-map cache invalidation, text-index clearing, and optional `DocInfo` collection inside a single `Job::Call`, eliminating the two-job race in `set_overlay_text` (`engine.rs:740-757`) and `reload_with_password` (`engine.rs:791-802`) and removing `src-tauri`'s `LiveAffine` per-doc store.

**Status (2026-12-24): done.** `LiveAffine` and `edits-core/src/annots.rs` are gone; `Engine::show` and `edits_core::PageMap` (`geom.rs`) replace them. Benchmarks on latin-text-2000p.pdf, before the refactor against after: `edits-bench core` open to first sharp 53.8/46.8 against 48.7/47.7 ms, zoom p95 16.9/17.1 against 16.5/17.7 ms, scrolled page p95 16.1/15.2 against 10.7/11.3 ms. `edits-bench app`, 15 starts each in three alternating rounds: cold start median 504 against 515 ms, first page 668 against 678 ms (round-to-round noise 50 ms; both builds miss the 500/600 ms targets on this machine in some rounds); scroll p95 7.1 ms both; zoom p95 51 to 61 ms both.

**Tech Stack:** Rust (`edits-core`, `src-tauri`, `edits-bench`).

**Spec:** `docs/superpowers/specs/2026-12-23-architecture-review.md` (Section I: *Geometry and the engine's reopen*; also Confirmed Defect `crates/edits-core/src/engine.rs:740-757`).

**Dependencies:**
- Independent of Plans 02–11 and 14.
- Relates to **Plan 01** (which fixes `engine.rs:740-757` `set_overlay_text` atomic text clearing); Plan 12 replaces `reopen` with `Engine::show`, cleanly absorbing or extending Plan 01's fix.
- Relates to **Plan 03** (`src-tauri/src/edit.rs` `mutate` / `changed` calls `engine.set_overlay*`); keeping the five thin wrapper methods (`set_overlay`, `set_overlay_text`, `set_overlay_pages`, `reload`, `reload_with_password`) on `Engine` delegating to `Engine::show` ensures Plans 03 and 12 merge cleanly in either order.
- Helps **Plan 13** (One document registry): removing `LiveAffine` from `src-tauri/src/textedit.rs` and `src-tauri/src/lib.rs` eliminates one of the nine per-document stores ahead of Plan 13.
- Note on `crates/edits-craft/src/export.rs:55`: `export.rs` defines an internal `PageMap` built purely from PDF `CropBox` + `/Rotate` without PDFium (`edits-craft` does not depend on `edits-core` and must stay PDFium-free), so it intentionally stays local to `edits-craft`.

**Bench & Check Gates:**
- **Touches `edits-core::Engine`:** MUST run `edits-bench core` and `edits-bench app` (5 runs on `latin-text-2000p.pdf`, release exe, interleaved with the base exe) before (Task 0) and after (Task 4), and report numbers; any regression blocks merge.
- Run before and after:
  - `edits-bench text-check`
  - `edits-bench pages-check`
  - `edits-bench forms-check`
  - `edits-bench redact-check`
  - `edits-bench damage-check`
  - `edits-bench measure-check`
  - `edits-bench text-type`
  - `edits-bench sign-check`
  - `tests/close.ps1`

## Global Constraints

- Behaviour preserved: wire JSON formats (`LiveOpenView.to_frac` 6-element column-major `[f32; 6]`, all fraction/user rect conventions `[left, top, right, bottom]` vs `[left, bottom, right, top]`, `/Rotate` 0/90/180/270 handling) remain identical.
- All PDFium calls stay on the single render thread in `edits-core`.
- No file passes 1,000 lines of production code because of this plan (`crates/edits-core/src/engine.rs` shrinks; existing files over 1,000 lines only shrink).
- No new dependencies, no GPL/AGPL (`cargo deny check licenses`), no new `unsafe`.
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `npm run lint`, `npm run check` pass after every task.

## Review Focus

- **All four page rotations (`0°`, `90°`, `180°`, `270°`) and non-zero CropBox origins:** `to_user` / `to_frac`, `rect_to_user` / `rect_to_frac`, `quarter_turns`, `shown_width_pt`, and `affine_f32` match existing geometry within float tolerance (Task 1 tests `round_trip_all_rotations_and_crop_offset`, `quarter_turns_matches_all_rotations`).
- **Cache invalidation on overlay/page change:** `Engine::page_map(doc, page)` hits cache on repeat calls without queuing a render-thread job, and returns the fresh map after `Engine::show` rotates or crops the page; a stale in-flight `page_map` call never overwrites a newer generation (Task 2 test `page_map_cached_and_invalidated_on_show`).
- **Atomic `Engine::show`:** `set_overlay_text` and `reload_with_password` reopen and clear cached page text in ONE `Job::Call` so no intervening `page_text`/`search_pages` job can read stale text; `set_overlay_pages` with `tail: None` restores the worker `DocSource` (Task 2 tests `show_clears_text_atomically`, `show_pages_without_tail_restores_worker_source`).
- **Zero remaining `to_user_space`/`to_fractions` round trips or duplicate `Affine` types:** `crates/edits-core/src/annots.rs`, `snippet::Affine`/`affine_from`/`apply`, `measure::Affine`, and `textedit::LiveAffine` are deleted (Task 3).
- **Speed gates:** `edits-bench core` and `edits-bench app` medians do not regress (Task 4).

---

### Task 0: Branch, base release exe, and baseline numbers

- [x] **Step 1:** Create branch `git switch -c arch-12-geometry-show`.
- [x] **Step 2:** Build release exe (`npx tauri build --no-bundle`) and copy `target/release/edits.exe` to `$env:TEMP\arch12base\edits.exe`.
- [x] **Step 3:** Run `edits-bench core` and `edits-bench app --exe $env:TEMP\arch12base\edits.exe --runs 5 corpus/files/generated/latin-text-2000p.pdf`; record median numbers.
- [x] **Step 4:** Run baseline geometry checks: `edits-bench text-check`, `edits-bench pages-check`, `edits-bench measure-check`, `edits-bench text-type`.

---

### Task 1: Public `PageMap` in `crates/edits-core/src/geom.rs`

**Files:**
- Create: `crates/edits-core/src/geom.rs`
- Modify: `crates/edits-core/src/lib.rs` (add `mod geom; pub use geom::PageMap;`)
- Modify: `crates/edits-core/src/text.rs` (lines 37-115: remove private `PageMap`; use `crate::geom::PageMap`)
- Modify: `crates/edits-core/src/snippet.rs` (lines 57-140 and tests: remove `Affine`, `affine_from`, `apply`; change `crop` and `crop_fit` to accept `&PageMap`)

**Interfaces:**
- Produces (`edits_core::PageMap`):
  ```rust
  /// Affine map between PDF user space (points) and shown page fractions
  /// (top-left origin, /Rotate and CropBox applied).
  #[derive(Debug, Clone, Copy, PartialEq)]
  pub struct PageMap {
      // Forward (user -> frac): fx = m[0]*x + m[1]*y + m[2], fy = m[3]*x + m[4]*y + m[5]
      m: [f64; 6],
      // Inverse (frac -> user): x = inv[0]*fx + inv[1]*fy + inv[2], y = inv[3]*fx + inv[4]*fy + inv[5]
      inv: [f64; 6],
  }
  ```
  - `pub(crate) fn from_page(page: &PdfPage) -> Option<Self>` — probes `(0, 0)`, `(1000, 0)`, `(0, 1000)` at `SIZE = 1_000_000.0` (exact same probe as `text.rs:43-55`), validates `det.abs() >= 1e-12`, and precomputes `inv`.
  - `pub fn from_points(o: [f64; 2], x1: [f64; 2], y1: [f64; 2]) -> Option<Self>` — constructs from the fraction images of user `(0, 0)`, `(1, 0)`, `(0, 1)` (useful in unit tests without PDFium).
  - `pub fn to_frac(&self, p: [f32; 2]) -> [f32; 2]` — unclamped user -> frac.
  - `pub(crate) fn to_frac_clamped(&self, x: f32, y: f32) -> (f32, f32)` — clamped `[0.0, 1.0]` for `text::page_text`.
  - `pub fn to_user(&self, p: [f32; 2]) -> [f32; 2]` — frac -> user.
  - `pub fn to_user_f64(&self, p: [f32; 2]) -> [f64; 2]` and `pub fn to_frac_f64(&self, p: [f64; 2]) -> [f32; 2]` — preserves `f64` precision for `src-tauri/src/measure.rs`.
  - `pub fn rect_to_frac(&self, r: [f32; 4]) -> [f32; 4]` — maps all 4 corners of user `[x0, y0, x1, y1]` and folds to `[min_x, min_y, max_x, max_y]`.
  - `pub fn rect_to_user(&self, r: [f32; 4]) -> [f32; 4]` — maps all 4 corners of frac `[l, t, r, b]` and folds to `[min_x, min_y, max_x, max_y]`.
  - `pub fn quarter_turns(&self) -> u8` — clockwise quarter turns (`0..=3`) of shown x-axis in user space (matches `items.rs:40-50` `turn_of`).
  - `pub fn shown_width_pt(&self) -> f64` — `inv[0].hypot(inv[3])`, shown page width in user points (matches `measure.rs:51` `Affine::width`).
  - `pub fn affine_f32(&self) -> [f32; 6]` — column-major `[m[0], m[3], m[1], m[4], m[2], m[5]] as f32` matching `LiveOpenView.to_frac` expected by `ui/src/textedit.ts:856`.
  - `pub(crate) fn scale_px_per_pt(&self, page_w: f32, page_h: f32) -> f32` — `(m[0] as f32 * page_w).hypot(m[3] as f32 * page_h).max((m[1] as f32 * page_w).hypot(m[4] as f32 * page_h))` for `snippet::crop_fit`.
- Updates (`crates/edits-core/src/snippet.rs`):
  - `pub fn crop(map: &PageMap, area: [f32; 4], page_w: u32, page_h: u32, pad: u32) -> Option<SnippetSpec>`
  - `pub fn crop_fit(map: &PageMap, area: [f32; 4], page_w: u32, page_h: u32, pad: u32) -> Option<SnippetSpec>`

- [x] **Step 1: Write failing unit tests in `crates/edits-core/src/geom.rs`**
  - `round_trip_all_rotations_and_crop_offset`: tests 600×800 pt page at 0°, 90°, 180°, 270° and with CropBox offset `(36, 72)`: `to_user(to_frac(p)) ≈ p`, `rect_to_user(rect_to_frac(r)) ≈ r`, and corners are always ordered `[min_x, min_y, max_x, max_y]`.
  - `quarter_turns_matches_all_rotations`: asserts `0`, `1`, `2`, `3` for 0°, 90°, 180°, 270° maps (matching `items.rs::turn_of`).
  - `degenerate_matrix_returns_none`: collinear probe points return `None`.
  - `affine_f32_matches_column_major_wire_layout`: asserts `fx = a[0]*x + a[2]*y + a[4]` and `fy = a[1]*x + a[3]*y + a[5]` match `to_frac([x, y])`.
  - `shown_width_pt_returns_page_width_for_portrait_and_rotated`: asserts 600.0 for 0°/180° and 800.0 for 90°/270° on a 600×800 page.
- [x] **Step 2:** Run `cargo test -p edits-core geom` -> FAIL.
- [x] **Step 3:** Implement `crates/edits-core/src/geom.rs`, export `PageMap` from `lib.rs`, switch `text.rs` to `crate::geom::PageMap`, and update `snippet.rs` (`crop`/`crop_fit` + its unit tests) to take `&PageMap` (keeping `src-tauri/src/textedit.rs` compiling temporarily or updating `textedit.rs` in the same step if `snippet::Affine` is removed here — note: if `textedit.rs` imports `snippet::{Affine, affine_from, apply, crop_fit}`, either keep deprecated `#[doc(hidden)]` aliases until Task 3 or migrate `textedit.rs` in Task 3 before deleting the old symbols so every commit builds and passes `cargo test --workspace`!).
  - **Clean commit boundary:** Keep `snippet::crop` / `crop_fit` taking `&PageMap` AND migrate `src-tauri/src/textedit.rs` in Task 3 — or keep `pub fn crop_map` / `crop_fit_map` during Task 1 and rename to `crop` / `crop_fit` when deleting `Affine` in Task 3 so Task 1 stays strictly inside `edits-core` and passes `cargo clippy --workspace --all-targets -- -D warnings`.
- [x] **Step 4:** Run `cargo test -p edits-core` -> PASS.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check` and commit `"arch-12: add public edits_core::PageMap"`.

---

### Task 2: Atomic `Engine::show(doc, Show)` and cached `Engine::page_map(doc, page)`

**Files:**
- Modify: `crates/edits-core/src/engine.rs` (lines 228-246 `State`, lines 580-610 `open`/`close`, lines 720-845 `reopen` & wrappers, lines 1060-1080 `RenderThread::open`)
- Modify: `crates/edits-core/src/lib.rs` (re-export `Show`, `TextIndex`)

**Interfaces:**
- Produces (`edits_core`):
  ```rust
  /// Which cached page-text entries [`Engine::show`] invalidates.
  #[derive(Debug, Clone, Default)]
  pub enum TextIndex {
      #[default]
      Keep,
      ClearPages(Vec<u32>),
      ClearAll,
  }

  /// What [`Engine::show`] changes on an open document in a single render-thread job.
  #[derive(Debug, Clone, Default)]
  pub struct Show {
      /// Replace the file path on disk (e.g. Save As or Word view reload).
      pub path: Option<PathBuf>,
      /// Replace the incremental update overlay (`Some(None)` drops the overlay).
      pub tail: Option<Option<Arc<Vec<u8>>>>,
      /// Replace the open password (`Some(None)` clears it).
      pub password: Option<Option<String>>,
      /// Which cached page-text entries to drop atomically with the reload.
      pub text: TextIndex,
      /// Also read and return updated [`DocInfo`] (page count and sizes).
      pub info: bool,
  }
  ```
  - `Engine::show(&self, doc: DocId, show: Show) -> Result<Option<DocInfo>, EngineError>`:
    - Runs in **one** `self.call(doc, CONTROL_PRIORITY, ...)` job:
      1. Before submitting: lock `self.shared`, remove `doc` from `sources` if `matches!(show.tail, Some(Some(_)))`, increment `doc_gen[doc]`, and drop all `(d, _)` entries for `d == doc` from `page_maps`.
      2. Inside the render-thread job: apply `path`, `tail`, `password`; call `od.reload()?`; apply `show.text` (`ClearAll` clears `od.texts` and resizes to `od.page_count` with `None`; `ClearPages(ps)` clears each in-bounds `od.texts[p as usize] = None`); re-bump `doc_gen[doc]` and drop `(d, _)` from `page_maps` (defends against any `page_map` call that completed between submit and job execution); if `od.tail.is_none()`, insert fresh `DocSource` into `shared.sources` with `next_generation()`; if `show.info`, return `Ok(Some(DocInfo { ... }))` else `Ok(None)`.
  - Clean thin wrappers preserved (1–3 lines each, calling `self.show`):
    - `set_overlay(&self, doc, tail) -> Result<(), EngineError>`
    - `set_overlay_text(&self, doc, tail, pages) -> Result<(), EngineError>`
    - `set_overlay_pages(&self, doc, tail) -> Result<DocInfo, EngineError>`
    - `reload(&self, doc, path) -> Result<(), EngineError>`
    - `reload_with_password(&self, doc, path, password) -> Result<(), EngineError>`
    - Delete `fn reopen(...)`.
  - `Engine::page_map(&self, doc: DocId, page: u32) -> Result<PageMap, EngineError>`:
    - Locks `self.shared`: reads `gen = st.doc_gen.get(&doc).copied().unwrap_or(0)` and checks `st.page_maps.get(&(doc, page)).copied()`. On hit, returns `Ok(map)` immediately (zero render-thread round trip!).
    - On miss: releases lock, runs `self.call(doc, CONTROL_PRIORITY - 1, move |od| PageMap::from_page(od.page(page)?).ok_or_else(|| EngineError::Render("the page has no usable size".into())))`, then locks `self.shared` and inserts `((doc, page), map)` only if `st.doc_gen.get(&doc).copied().unwrap_or(0) == gen` and `st.open_docs` / generation still valid (`close` removes `doc_gen` and `page_maps`).
  - `Engine::close(&self, doc)`: also removes `doc` from `st.doc_gen` and retains `st.page_maps` where `d != doc`.

- [x] **Step 1: Write failing integration/unit tests in `crates/edits-core/src/engine.rs`** (or `crates/edits-core/tests/` alongside existing engine tests):
  - `page_map_cached_and_invalidated_on_show`: opens a blank PDF, calls `engine.page_map(doc, 0)` twice (asserts equal `PageMap` and second call hits cache without render-thread lookup via an internal `#[cfg(test)]` cache-hit counter or `page_map_cached` helper), then rotates page 0 via `Session::rotate_pages(&[0], 1)` and `engine.set_overlay_pages(doc, s.tail())`, and asserts `engine.page_map(doc, 0)` now reports `quarter_turns() == 1`.
  - `show_clears_text_atomically`: indexes page 0 text, calls `engine.set_overlay_text(doc, tail, vec![0])`, and verifies the text cache entry for page 0 is cleared inside the same job (no second job submitted; reading `page_text` immediately returns updated text).
  - `show_pages_without_tail_restores_worker_source`: calls `set_overlay_pages(doc, Some(tail))` (removes `sources[doc]`), then `set_overlay_pages(doc, None)` and asserts `sources.contains_key(&doc)` is restored.
  - `close_clears_cached_page_maps`: opens, caches `page_map`, closes, and asserts no entries for `doc` remain in `page_maps`.
- [x] **Step 2:** Run `cargo test -p edits-core` -> FAIL.
- [x] **Step 3:** Implement `Show`, `TextIndex`, `Engine::show`, `Engine::page_map` cache in `State`, and rewrite the five wrappers on top of `Engine::show`. Delete `Engine::reopen`.
- [x] **Step 4:** Run `cargo test -p edits-core` -> PASS.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check` and commit `"arch-12: unify Engine::show in one job and cache Engine::page_map"`.

---

### Task 3: Migrate all geometry callers and delete duplicate maps and round trips

**Files:**
- Delete: `crates/edits-core/src/annots.rs`
- Modify: `crates/edits-core/src/lib.rs` (remove `mod annots;`)
- Modify: `crates/edits-core/src/engine.rs` (delete `to_user_space` and `to_fractions`, lines 721-728)
- Modify: `crates/edits-core/src/snippet.rs` (delete `Affine`, `affine_from`, `apply`; rename `crop_map`/`crop_fit_map` -> `crop`/`crop_fit` taking `&PageMap`)
- Modify: `crates/edits-core/src/sample.rs` (lines 28-33, 142-154: single `let map = engine.page_map(doc, page)?;` replaces both `to_fractions` and `to_user_space`)
- Modify: `src-tauri/src/edit.rs` (lines 183-208, 321-350, 388-392, 434-700: replace `fraction_rect`, `user`, `user_rect`, `view`, `annots_page`, `annots_all`, `annot_add`/`move`/`resize` round trips and 4-corner `fold(f32::MAX, ...)` loops with `engine.page_map(doc, page)?` + `map.rect_to_frac` / `map.rect_to_user` / `map.to_frac` / `map.to_user`; remove `LiveAffine` cleanup at line 389)
- Modify: `src-tauri/src/items.rs` (lines 38-85, 118-195: delete `turn_of`; fetch `let map = engine.page_map(doc, page)?;` once per command; use `map.quarter_turns()`, `map.rect_to_user`, `map.rect_to_frac`)
- Modify: `src-tauri/src/forms.rs` (lines 39-50: use `engine.page_map(doc, w.page)?.rect_to_frac(w.rect)`)
- Modify: `src-tauri/src/linkedit.rs` (lines 40-85: use `let map = engine.page_map(doc, page)?;` + `map.rect_to_frac` / `map.rect_to_user`)
- Modify: `src-tauri/src/objedit.rs` (lines 35-80: use `let map = engine.page_map(doc, page)?;` + `map.rect_to_frac` / `map.rect_to_user`)
- Modify: `src-tauri/src/textedit.rs` (lines 10-35, 108-120, 170-290, 305-460, 595-612: delete `LiveAffine`, `to_fracs`, `rect_from_corners`; use `engine.page_map(doc, page)?`, `map.rect_to_frac`, `map.to_user`, `map.affine_f32()`, `snippet::crop_fit(&map, ...)`; update unit tests)
- Modify: `src-tauri/src/lib.rs` (lines 154, 273: remove `LiveAffine` state management and `close_doc` parameter)
- Modify: `src-tauri/src/measure.rs` (lines 24-66, 170-175, 200-220, 490-530: delete private `Affine` struct and `affine()` helper; store `edits_core::PageMap` in `PageMeasure`; use `map.to_user_f64`, `map.to_frac_f64`, `map.shown_width_pt()`, and `map.rect_to_user([0.0, 0.0, 1.0, 1.0])` in `measure_set_scale`, deleting lines 515-518's `fold(f32::MAX, ...)`)
- Modify: `src-tauri/src/pages.rs` (line 147 `pages_crop`: use `engine.page_map(doc, c.page)?.rect_to_user([l, t, 1.0 - r, 1.0 - b])` — note: check whether `s.crop_pages` expects `[x0, y0, x1, y1]` ordered min..max; `rect_to_user` returns ordered `[min_x, min_y, max_x, max_y]`, matching `crop_pages`)
- Modify: `src-tauri/src/sign.rs` (lines 43-59 `to_out`, lines 186-198 `sign_certificate`: use `engine.page_map(doc, page)` + `map.rect_to_frac` / `map.rect_to_user`, deleting the 4-corner `fold(f32::MAX, ...)`)
- Modify: `src-tauri/src/ocr.rs` (line 174: `let map = engine.page_map(doc, page)?;` + `map.to_user(...)`)
- Modify: `crates/edits-bench/src/core_bench.rs` (line 374), `crates/edits-bench/src/ocr.rs` (line 713), `crates/edits-bench/src/redact.rs` (line 60): switch to `engine.page_map`.

**Interfaces:**
- Consumes: `edits_core::PageMap`, `Engine::page_map`, `edits_core::snippet::{crop, crop_fit}`.
- Deletes: `edits_core::annots`, `Engine::to_user_space`, `Engine::to_fractions`, `edits_core::snippet::{Affine, affine_from, apply}`, `src-tauri::measure::Affine`, `src-tauri::textedit::LiveAffine`.

- [x] **Step 1:** Update `crates/edits-core/src/sample.rs` and `crates/edits-bench/src/{core_bench,ocr,redact}.rs` to use `engine.page_map`.
- [x] **Step 2:** Migrate `src-tauri/src/{edit,items,forms,linkedit,objedit,textedit,lib,measure,pages,sign,ocr}.rs` to `engine.page_map` and `PageMap` methods; delete `LiveAffine`, `measure::Affine`, `turn_of`, `to_fracs`, `rect_from_corners`, and the 4-corner `fold(f32::MAX, ...)` loops.
- [x] **Step 3:** Delete `crates/edits-core/src/annots.rs`, remove `Engine::to_user_space` / `Engine::to_fractions`, and delete `snippet::{Affine, affine_from, apply}`.
- [x] **Step 4:** Verify zero matches for `to_user_space|to_fractions|affine_from|LiveAffine` across `crates/` and `src-tauri/`.
- [x] **Step 5:** Update unit tests in `src-tauri/src/textedit.rs` and run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`. Commit `"arch-12: migrate all geometry callers to cached PageMap"`.

---

### Task 4: Benchmarks, check gates, and verification

- [x] **Step 1:** Build the new release exe (`npx tauri build --no-bundle`).
- [x] **Step 2:** Run `edits-bench core` and `edits-bench app` (5 runs, interleaved with `$env:TEMP\arch12base\edits.exe` on `corpus/files/generated/latin-text-2000p.pdf`) and record before/after medians. Confirm zero regression.
- [x] **Step 3:** Run every geometry/engine check gate:
  - `edits-bench text-check`
  - `edits-bench pages-check`
  - `edits-bench forms-check`
  - `edits-bench redact-check`
  - `edits-bench damage-check`
  - `edits-bench measure-check`
  - `edits-bench text-type`
  - `edits-bench sign-check`
  - `tests/close.ps1`
- [x] **Step 4:** Run full workspace gate:
  `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo deny check licenses; npm run lint; npm run check`.
