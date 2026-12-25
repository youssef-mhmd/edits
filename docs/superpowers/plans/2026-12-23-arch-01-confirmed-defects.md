# Architecture Plan 01: Confirmed Defects Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix all nine standalone confirmed defects uncovered by the 2026-12-23 architecture review — preventing unredacted data leaks on redaction failure, unifying print defaults and `find` normalization, refreshing UI state after redaction, rolling back undo entries when `rebuild()` fails, decrypting user-password forms in script evaluation, cleaning up silent-doc script state, closing the `set_overlay_text` race window, and eliminating pipe deadlocks and ignored `WRONG` verdicts in `edits-bench`.

**Architecture:** Each defect is fixed in place at its owning seam with a targeted regression test before any wider structural refactoring lands. The two remaining rows of the spec's defect table are explicitly scheduled by the spec in their owning structural plans: `edits-bench/src/content_check.rs:288` (`is_mark` drift) in Plan 08 (`2026-12-23-arch-08-unicode-script-module.md`) and `src-tauri/src/edit.rs:28,383` (global session lock) in Plan 03 (`2026-12-23-arch-03-tauri-mutation-seam.md`).

**Tech Stack:** Rust (`edits-edit`, `edits-craft`, `edits-core`, `edits-bench`, `src-tauri` + `unicode-normalization`), Svelte/TypeScript (`ui/src/App.svelte`).

**Spec:** `docs/superpowers/specs/2026-12-23-architecture-review.md` ("Confirmed defects (plan 01)")

**Dependencies:** None — independent. Recommended to land first so every structural plan starts from a defect-free baseline.

**Bench & Check Gates:**
- Before & after Task 8 (`edits-core/src/engine.rs`): `edits-bench core` and `edits-bench app` (5 runs on `latin-text-2000p.pdf`, medians reported, no regression).
- After relevant tasks and at plan end: `edits-bench redact-check`, `edits-bench print-check`, `edits-bench js-check`, `edits-bench audit-check`, `edits-bench xfdf-check`, `edits-bench measure-check`, `edits-bench xfa-check`, `edits-bench ocr-pdf`; UI scenario `tests/ui/redact.json`; agent scenarios `tests/agent/print.json`, `tests/agent/forms.json`.
- After every task: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `npm run lint`, `npm run check`.

## Global Constraints

- Behaviour outside the named defects is preserved verbatim.
- No GPL/AGPL dependencies (`cargo deny check licenses`); `unicode-normalization` (`0.1.26`, MIT/Apache-2.0) is already used across four workspace crates.
- No new `unsafe`; no file passes 1,000 production lines because of this plan (`session/redact.rs` is 994 lines including tests — keep net production-line growth minimal).
- Malformed PDFs must never crash or hang; `edits-bench` child processes must never deadlock on pipe buffers.

## Review Focus

- **Redaction atomicity (Task 1):** Applying redactions to a new `target` when `marks == 0` or when `write_whole_as` fails must never create `target` or modify an existing file at `target`, and must leave `self` dirty/unchanged (`apply_redactions_does_not_write_unredacted_copy_on_failure`).
- **Print default consistency (Task 2):** `PrintOptions::default().per_sheet` equals `4`, matching `PrintDialog.svelte`, `ui/src/agent-document.ts:104`, and `src-tauri/src/agent/tools.rs:947` (`default_per_sheet_is_four`).
- **NFC `find` parity (Task 3):** Decomposed (NFD) vs precomposed (NFC) Latin/Arabic strings match identically in `direct::norm_text` and `ui/src/agentfind.ts` (`norm_text_normalizes_nfc`).
- **Undo rollback on rebuild failure (Task 5):** `set_properties`, `set_document_language`, `set_display_doc_title`, `set_fields`, and `redraw_fields` leave `status().dirty`, `can_undo`, and the mutated fields unchanged if `rebuild()` returns `Err` (`setters_roll_back_undo_on_rebuild_error`).
- **Encrypted form scripts (Task 6):** A user-password-protected PDF with document-level JS, `/CO` calculation order, and `/OpenAction` returns non-empty scripts from `edits_craft::script::shown_file` (`shown_file_opens_user_password_form`).
- **No stale text race (Task 8):** `Engine::set_overlay_text` (and `reload_with_password`) performs reload and text-cache invalidation inside a single render-thread `Job::Call` (`set_overlay_text_clears_text_atomically`).
- **No pipe deadlock & no silent `WRONG` (Task 9):** A child writing >128 KB to stdout/stderr never triggers `HANG`, and a child printing `WRONG ...` with exit status 0 returns `"WRONG"` and fails the parent check (`run_child_drains_large_output_and_reports_wrong`).

---

### Task 0: Baseline Benchmarks

- [ ] **Step 1:** Record baseline medians before touching `edits-core` (for Task 8):
  ```powershell
  npx tauri build --no-bundle
  cargo run --release -p edits-bench -- core
  cargo run --release -p edits-bench -- app
  ```
- [ ] **Step 2:** Record baseline pass/fail results for `redact-check`, `print-check`, `js-check`, `audit-check`.

---

### Task 1: Atomic Redaction Without Premature Unredacted Save

**Files:**
- Modify: `crates/edits-edit/src/session/redact.rs` (`Session::apply_redactions`, lines 68–85; unit tests)

**Interfaces:**
- Unchanged public signature: `pub fn apply_redactions(&mut self, target: &Path) -> Result<Redacted, EditError>`
- Internal flow: open `shown = PdfFile::open_with_password(Layered::new(Arc::new(FileSource::open(&self.path)?), self.tail.clone().unwrap_or_default()), self.password.as_bytes())?`; run `redact_objects(&shown)?` (already generic over `S: Source`); refuse if `report.marks == 0`; compute `redact_tail = write::update(&shown, &objects)`; append `redact_tail` onto a copy of `self.tail` into `combined`; call `self.write_whole_as(Arc::new(combined), target, &Security::Keep)?`; reopen `*self = Session::open_with_password(target, &password)?`.

- [ ] **Step 1: Write failing tests** in `crates/edits-edit/src/session/redact.rs` (`mod tests`):
  - `apply_redactions_does_not_write_unredacted_copy_on_no_marks`: open a temp PDF, add a non-redact highlight annotation (so `status().dirty` is true, 0 redact marks), call `s.apply_redactions(&new_target)` where `new_target` does not exist -> assert `Err(_)`, assert `!new_target.exists()`, and assert `s.status().dirty` is still `true`.
  - `apply_redactions_preserves_existing_target_on_failure`: pre-create `existing` with sentinel bytes `b"sentinel"`, open a dirty PDF with 0 redact marks, call `s.apply_redactions(&existing)` -> assert `Err(_)` and `std::fs::read(&existing).unwrap() == b"sentinel"`.
  - `apply_redactions_with_dirty_session_redacts_unsaved_marks_and_edits`: add a highlight + a redact mark without saving first, call `s.apply_redactions(&out)` -> assert `Ok(r)` with `r.marks == 1`, secret text absent from `out` raw bytes, public text preserved, and `!s.status().dirty`.
- [ ] **Step 2:** Run `cargo test -p edits-edit apply_redactions_does_not_write_unredacted_copy` -> **FAIL** (`new_target.exists()` is true because `self.save(target)?` ran before `redact_objects`).
- [ ] **Step 3:** Replace `Session::apply_redactions` in `crates/edits-edit/src/session/redact.rs` (lines 68–85):
  - Remove `if self.status().dirty || self.pages_changed() { self.save(target)?; }`.
  - Build `Layered::new(Arc::new(FileSource::open(&self.path)?), self.tail.clone().unwrap_or_default())` and open `shown` with `PdfFile::open_with_password(src, self.password.as_bytes())?`.
  - Call `let (objects, report) = redact_objects(&shown)?;` and return `Err(EditError::Pages("there are no redaction marks to apply".into()))` if `report.marks == 0`.
  - Build `let redact_tail = write::update(&shown, &objects);` and append it to `let mut combined = self.tail.as_deref().cloned().unwrap_or_default(); combined.extend_from_slice(&redact_tail);`.
  - Call `self.write_whole_as(Arc::new(combined), target, &Security::Keep)?;` (which rewrites via temp file + atomic rename).
  - Reopen `*self = Session::open_with_password(target, &password)?; self.layout_changed = true; Ok(report)`.
- [ ] **Step 4:** Verify `cargo test -p edits-edit redact` passes, including protected-file redaction (`save_protected` then `apply_redactions`), and run `cargo run --release -p edits-bench -- redact-check`.
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` and commit: `"Fix: apply redactions over layered state without saving unredacted copy to target"`.

---

### Task 2: Align `PrintOptions::default().per_sheet` to `4`

**Files:**
- Modify: `crates/edits-craft/src/print.rs` (`PrintOptions::default`, line 78; unit tests)

**Interfaces:**
- `PrintOptions::default().per_sheet == 4` (matches `PrintDialog.svelte`, `ui/src/agent-document.ts:104`, and `src-tauri/src/agent/tools.rs:947`).

- [ ] **Step 1: Write failing test** `default_per_sheet_is_four` in `crates/edits-craft/src/print.rs`:
  - Assert `PrintOptions::default().per_sheet == 4`.
  - Verify whether any existing test in `crates/edits-craft/src/print.rs` or `crates/edits-bench/src/print_check.rs` relied on the old default of `2` (update only if it implicitly assumed default=2 without setting `per_sheet`).
- [ ] **Step 2:** Run `cargo test -p edits-craft default_per_sheet_is_four` -> **FAIL** (left: `2`, right: `4`).
- [ ] **Step 3:** Change `per_sheet: 2` to `per_sheet: 4` in `PrintOptions::default()` (`crates/edits-craft/src/print.rs:78`).
- [ ] **Step 4:** Run `cargo test -p edits-craft print` -> **PASS**; run `cargo run --release -p edits-bench -- print-check` -> **PASS**.
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` and commit: `"Fix: align PrintOptions::default().per_sheet to 4"`.

---

### Task 3: Add Unicode NFC Normalization to Rust Agent `find`

**Files:**
- Modify: `src-tauri/Cargo.toml` (add `unicode-normalization = "0.1.26"`)
- Modify: `src-tauri/src/agent/direct.rs` (`norm_text`, lines 270–276; unit tests)

**Interfaces:**
- `direct::norm_text(s: &str) -> String` applies NFC (`UnicodeNormalization::nfc`), lowercases, splits ASCII/Unicode whitespace, joins with `" "` (trimmed) — matching `ui/src/agentfind.ts:7-9` (`s.normalize("NFC").toLowerCase().replace(/\s+/g, " ").trim()`).

- [ ] **Step 1: Write failing unit test** `norm_text_normalizes_nfc` in `src-tauri/src/agent/direct.rs`:
  - Assert `norm_text("Caf\u{0065}\u{0301}  \t  World") == norm_text("Caf\u{00E9} world")`.
  - Assert `norm_text("  \u{0627}\u{0653}  ") == norm_text("\u{0622}")` (Arabic alef + madda above vs precomposed alef with madda).
- [ ] **Step 2:** Run `cargo test -p edits norm_text_normalizes_nfc` -> **FAIL**.
- [ ] **Step 3:** Add `unicode-normalization = "0.1.26"` to `src-tauri/Cargo.toml`. Update `norm_text` in `src-tauri/src/agent/direct.rs`:
  ```rust
  use unicode_normalization::UnicodeNormalization;

  fn norm_text(s: &str) -> String {
      let nfc: String = s.nfc().collect();
      nfc.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
  }
  ```
  Update the doc comment on `norm_text` to state both Rust and `agentfind.ts` apply NFC.
- [ ] **Step 4:** Run `cargo test -p edits norm_text_normalizes_nfc` -> **PASS**; run `cargo deny check licenses` -> **PASS**.
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` and commit: `"Fix: apply Unicode NFC normalization in Rust agent find"`.

---

### Task 4: Refresh Form Fields, Outline, and Audit Panel After `applyRedactions`

**Files:**
- Modify: `ui/src/App.svelte` (`applyRedactions`, lines 2509–2548; `agentHost.rewrite`, lines 1445–1464)
- Modify: `tests/ui/redact.json` (or verify/extend coverage for form field and audit refresh after applying redactions)

**Interfaces:**
- After `redactApply(...)` succeeds in `applyRedactions`:
  - `v.reloadFields()`
  - `reloadOutline(tab.id)`
  - `if (tab.id === activeId && auditState !== null) void refreshAudit()`
- In `agentHost.rewrite`: also add `if (id === activeId && auditState !== null) void refreshAudit()`.

- [ ] **Step 1:** Inspect `tests/ui/redact.json` to see what assertions it currently runs; add a check (or a new step on a form/audit fixture if clean) verifying fields/audit refresh when redactions are applied from the ribbon.
- [ ] **Step 2:** Edit `applyRedactions` in `ui/src/App.svelte` (after `v.items.reload(all);` around line 2529) to call:
  ```ts
  v.reloadFields();
  reloadOutline(tab.id);
  ```
  and after `if (certSigs !== null) void loadCertSigs();` add:
  ```ts
  if (tab.id === activeId && auditState !== null) void refreshAudit();
  ```
  Add the same `if (id === activeId && auditState !== null) void refreshAudit();` line at the end of `agentHost.rewrite` (around line 1462).
- [ ] **Step 3:** Run `npm run lint` and `npm run check` -> **PASS**.
- [ ] **Step 4:** Rebuild release exe if running UI tests (`npx tauri build --no-bundle`) and run `node scripts/ui-drive.mjs <fixture> tests/ui/redact.json $TEMP/ui-redact-out` -> **PASS**.
- [ ] **Step 5:** Commit: `"Fix: reload form fields, outline, and audit panel after applying redactions"`.

---

### Task 5: Roll Back Undo History When `rebuild()` Fails in Metadata and Field Setters

**Files:**
- Modify: `crates/edits-edit/src/session/clean.rs` (`Session::set_properties`, lines 376–391)
- Modify: `crates/edits-edit/src/session.rs` (`Session::set_document_language`, lines 818–835; `Session::set_display_doc_title`, lines 840–875; expose `pub(super) fn rolled_back` or a small rollback helper if needed)
- Modify: `crates/edits-edit/src/session/fields.rs` (`Session::redraw_fields`, lines 129–157; `Session::set_fields`, lines 159–205)

**Interfaces:**
- All five mutators restore mutated state (`props_at`, `catalog_meta_at`, `field_values[id].cur`) AND pop the pushed undo step(s) (rebuilding the previous valid tail via `self.rolled_back(e)`) when `self.rebuild()` fails.
- Note: Plan 02 (`2026-12-23-arch-02-session-commit.md`) will later unify all mutators behind `Session::commit(Command) -> Result<Effect, EditError>`; this task closes the bug immediately using the existing `rolled_back` / `end_group(false)` mechanisms without waiting for Plan 02.

- [ ] **Step 1: Add a test-only rebuild failure trigger and failing tests** in `crates/edits-edit/src/session.rs` (e.g., `#[cfg(test)] pub(super) fail_next_rebuild: bool` checked at the top of `rebuild()` returning `Err(PdfError::Format("injected rebuild failure"))`):
  - `set_properties_rolls_back_on_rebuild_error`: mutate properties with `fail_next_rebuild = true` -> assert `Err(_)`, `!s.status().dirty`, `!s.status().can_undo`, `s.properties().props == before`.
  - `set_document_language_rolls_back_on_rebuild_error`: assert `Err(_)`, `!s.status().dirty`, `!s.status().can_undo`, `s.catalog_meta_at == before`.
  - `set_display_doc_title_rolls_back_on_rebuild_error`: both with `title: None` and `title: Some("Title")` (testing the grouped two-step case!) -> assert `Err(_)`, `!s.status().dirty`, `!s.status().can_undo`, properties and catalog meta restored.
  - `set_fields_rolls_back_on_rebuild_error`: set two fields on `crate::forms::tests::form_pdf()` with `fail_next_rebuild = true` -> assert `Err(_)`, `!s.status().dirty`, `!s.status().can_undo`, field values unchanged.
  - `redraw_fields_rolls_back_on_rebuild_error`: call `redraw_fields` with `fail_next_rebuild = true` -> assert `Err(_)`, `!s.status().dirty`, `!s.status().can_undo`.
- [ ] **Step 2:** Run `cargo test -p edits-edit rolls_back_on_rebuild_error` -> **FAIL** (`can_undo` is `true` and `props_at`/`catalog_meta_at`/`field_values` remain modified).
- [ ] **Step 3:** Fix each setter:
  - `set_properties` (`session/clean.rs`): if `let Err(e) = self.rebuild()`, restore `self.props_at = from;` and return `Err(self.rolled_back(e))`.
  - `set_document_language` (`session.rs`): if `let Err(e) = self.rebuild()`, restore `self.catalog_meta_at = from;` and return `Err(self.rolled_back(e))`.
  - `set_display_doc_title` (`session.rs`): in the `if need_vp` branch, if `let Err(e) = self.rebuild()`, restore `self.catalog_meta_at = from;` and return `Err(self.rolled_back(e))` (so the enclosing `if grouped { let _ = self.end_group(res.is_ok()); }` also unwinds the `set_properties` step if `need_title` ran!).
  - `set_fields` and `redraw_fields` (`session/fields.rs`): wrap the push + rebuild inside the group (call `self.rebuild()` *before* `self.end_group(true)` when `own_group` is true, or on `Err(e)` call `self.end_group(false)` if `own_group`, or apply reverse + pop for the pushed commands when nested in an outer group) so every pushed `Command::Field` is reverted and popped on rebuild failure.
- [ ] **Step 4:** Run `cargo test -p edits-edit` -> **PASS**.
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` and commit: `"Fix: roll back undo state when rebuild fails in metadata and field setters"`.

---

### Task 6: Pass Session Password When Reading Scripts From `shown_file`

**Files:**
- Modify: `crates/edits-craft/src/script.rs` (`shown_file`, lines 500–507; unit tests)

**Interfaces:**
- `shown_file(s: &Session) -> Option<PdfFile<Vec<u8>>>` calls `PdfFile::open_with_password(bytes, s.password().as_bytes()).ok()` (using the existing `Session::password(&self) -> &str` from `crates/edits-edit/src/session/protect.rs:120`).

- [ ] **Step 1: Write failing test** `shown_file_opens_user_password_form` in `crates/edits-craft/src/script.rs`:
  - Build a form PDF with a document-level JavaScript (`/Names /JavaScript`), `/AcroForm /CO`, and `/OpenAction` (reusing existing test fixture builders in `crates/edits-craft/src/script.rs`).
  - Save it protected with a user password (`Session::save_protected(&protected_path, &Protection::Set { user: "pw".into(), owner: "owner".into(), permissions: Permissions::default() })`).
  - Reopen with `Session::open_with_password(&protected_path, "pw")`.
  - Assert `shown_file(&session).is_some()` and that `ScriptSession::open` / `load_doc_scripts` reads the document script and `/CO` order (non-empty).
- [ ] **Step 2:** Run `cargo test -p edits-craft shown_file_opens_user_password_form` -> **FAIL** (`shown_file` returns `None`).
- [ ] **Step 3:** Update `shown_file` in `crates/edits-craft/src/script.rs:500-507` to call `PdfFile::open_with_password(bytes, s.password().as_bytes()).ok()`.
- [ ] **Step 4:** Run `cargo test -p edits-craft script` -> **PASS**; run `cargo run --release -p edits-bench -- js-check` -> **PASS**.
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` and commit: `"Fix: pass session password when opening shown_file for form scripts"`.

---

### Task 7: Release `ScriptState` When Closing a Silent Document

**Files:**
- Modify: `src-tauri/src/agent/host.rs` (`close_silent`, lines 596–602)
- Modify: `src-tauri/src/scripts.rs` (add small unit test helper or verify `ScriptState::closed` removes entry if needed)

**Interfaces:**
- `host::close_silent(app: &tauri::AppHandle, doc: edits_core::DocId)` additionally calls `app.state::<crate::scripts::ScriptState>().closed(doc);` (matching `close_doc` in `src-tauri/src/lib.rs:163`).
- Note: Plan 13 (`2026-12-23-arch-13-document-registry.md`) will later unify all 9 per-document stores behind `PerDoc::closed(doc)` so `close_doc` and `close_silent` cannot diverge again.

- [ ] **Step 1:** Inspect `src-tauri/src/scripts.rs` around `ScriptState::closed` and `src-tauri/src/agent/host.rs:596-602` (`close_silent`) to confirm lock ordering (note `lib.rs:162-169` closes `scripts` before `edits` and `engine.close(doc)`).
- [ ] **Step 2:** Update `close_silent` in `src-tauri/src/agent/host.rs`:
  ```rust
  pub fn close_silent(app: &tauri::AppHandle, doc: edits_core::DocId) {
      use tauri::Manager;
      app.state::<crate::scripts::ScriptState>().closed(doc);
      app.state::<crate::edit::EditState>().closed_silent(doc);
      app.state::<crate::AppState>().engine.close(doc);
      crate::xfa::closed(doc);
  }
  ```
- [ ] **Step 3:** Add a unit test in `src-tauri/src/scripts.rs` verifying `ScriptState::closed(doc)` removes an existing entry and is idempotent on missing entries.
- [ ] **Step 4:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` and `node scripts/agent-drive.mjs tests/agent/forms.json $TEMP/agent-forms-out` -> **PASS**.
- [ ] **Step 5:** Commit: `"Fix: clean up ScriptState when closing a silent agent document"`.

---

### Task 8: Make `Engine::set_overlay_text` (and `reload_with_password`) Atomic on the Render Thread

**Files:**
- Modify: `crates/edits-core/src/engine.rs` (`set_overlay_text`, lines 740–757; `reload_with_password`, lines 790–802; `reopen`, lines 804–845)

**Interfaces:**
- Internal helper `reopen_and_clear(&self, doc, path, tail, password, clear: ClearText) -> Result<(), EngineError>` where `enum ClearText { None, All, Pages(Vec<u32>) }` executes `od.reload()?`, updates `od.texts`, and refreshes `shared.sources` all inside a **single** `self.call(doc, CONTROL_PRIORITY, ...)` job.
- Public signatures of `set_overlay`, `set_overlay_text`, `reload`, `reload_with_password` remain unchanged (Plan 12 will later replace the internal `reopen` with `Engine::show`).

- [ ] **Step 1: Write a regression test** `set_overlay_text_clears_text_atomically` in `crates/edits-core/src/engine.rs`:
  - Open a one-page blank PDF via `Engine::start()`, extract page 0 text so `od.texts[0]` is populated, then call `set_overlay_text` with an updated tail containing new text on page 0 (or verify that an immediately following `page_text` job submitted right after `set_overlay_text` never observes the pre-overlay cached text, and verify via code/test that `set_overlay_text` submits only one `Job::Call`).
- [ ] **Step 2:** Refactor `reopen` in `crates/edits-core/src/engine.rs` to accept `clear: ClearText` (`None`, `All`, `Pages(Vec<u32>)`):
  - Inside the single `self.call(doc, CONTROL_PRIORITY, move |od| { ... })` closure, immediately after `od.reload()?`:
    - `ClearText::None => {}`
    - `ClearText::All => od.texts.iter_mut().for_each(|t| *t = None),`
    - `ClearText::Pages(pages) => for p in pages { if let Some(t) = od.texts.get_mut(p as usize) { *t = None; } }`
  - Update `set_overlay_text` and `reload_with_password` to pass `ClearText::Pages(pages)` and `ClearText::All` respectively instead of issuing a second `self.call(...)`.
- [ ] **Step 3:** Run `cargo test -p edits-core` -> **PASS**.
- [ ] **Step 4:** Rebuild release exe and run `edits-bench core` and `edits-bench app` (5 runs); verify medians match or beat Task 0 baseline. Run `edits-bench ocr-pdf` on a sample scan to verify OCR overlay text invalidation.
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` and commit: `"Fix: reload overlay and clear cached page text in one render-thread job"`.

---

### Task 9: Drain Child Pipes Concurrently in `edits-bench::check::run_child` and Always Fail on `WRONG`

**Files:**
- Modify: `crates/edits-bench/src/check.rs` (`run_child`, lines 75–108; unit tests)
- Modify (audit & simplify): `crates/edits-bench/src/a11y_check.rs`, `audit_check.rs`, `craft.rs`, `js_check.rs`, `measure_check.rs`, `pdfa_check.rs`, `print_check.rs`, `xfa_check.rs`, `xfdf_check.rs`

**Interfaces:**
- `pub fn run_child(args: &[&str]) -> (String, String)`:
  - Immediately takes `child.stdout` and `child.stderr` and spawns two short-lived reader threads (`std::thread::spawn`) that drain them to `String` concurrently while the parent polls `child.try_wait()` against `TIMEOUT`.
  - On timeout, kills the child (`let _ = child.kill(); let _ = child.wait();`), joins both reader threads, and returns `("HANG", ...)`.
  - On `status.success()`, joins both reader threads, extracts `line = out.lines().last().unwrap_or("")`, and returns:
    - `"REFUSED"` if `line.starts_with("REFUSED")`
    - `"WRONG"` if `line.starts_with("WRONG")`
    - `"OK"` otherwise.
- Every caller treats `"WRONG"` as a failure (`bad += 1` / failed check), and the 4 callers that had manual `"OK" if detail.starts_with("WRONG") => "WRONG"` workarounds (`a11y_check.rs`, `craft.rs`, `pdfa_check.rs`, `print_check.rs`) can match `"WRONG"` directly.
- Note: Plan 11 (`2026-12-23-arch-11-bench-check-harness.md`) will later replace `run_child` with the shared `harness::each_isolated` and typed `Verdict` enum; this fix eliminates the deadlock and silent-`WRONG` bug immediately.

- [ ] **Step 1: Write failing unit tests** in `crates/edits-bench/src/check.rs` (testing helper `run_command_with_timeout(cmd, timeout)` called by `run_child`):
  - `run_child_drains_large_output_without_deadlock`: spawn a subprocess (`cmd /C` or `powershell` or a self-invoked helper, e.g. via `std::process::Command` printing >256 KB to stdout and >128 KB to stderr, ending with `OK done`) with a 5 s timeout -> assert verdict is `"OK"` (does NOT hit `"HANG"`).
  - `run_child_reports_wrong_on_zero_exit`: spawn a subprocess printing `WRONG bad layout` with exit code 0 -> assert verdict is `"WRONG"` and detail is `"WRONG bad layout"`.
  - `run_child_reports_refused_and_crash`: verify `"REFUSED"` on `REFUSED ...` exit 0 and `"CRASH"` on non-zero exit.
- [ ] **Step 2:** Run `cargo test -p edits-bench run_child_` -> **FAIL** (large output blocks until timeout -> `"HANG"`; `WRONG` returns `"OK"`).
- [ ] **Step 3:** Implement concurrent pipe draining in `crates/edits-bench/src/check.rs` (`run_command_with_timeout` + `run_child`) and classify `line.starts_with("WRONG")` as `"WRONG"`.
- [ ] **Step 4:** Audit all 9 callers (`a11y_check.rs`, `audit_check.rs`, `craft.rs`, `js_check.rs`, `measure_check.rs`, `pdfa_check.rs`, `print_check.rs`, `xfa_check.rs`, `xfdf_check.rs`, plus `check.rs::run_all`) to verify every single one fails the check when `verdict == "WRONG"` (note `check.rs::run_all` currently checks `verdict == "CRASH" || verdict == "HANG" || verdict == "ERROR"` — add `|| verdict == "WRONG"`!).
- [ ] **Step 5:** Run `cargo test -p edits-bench` -> **PASS**; run `cargo run --release -p edits-bench -- audit-check` and `xfdf-check` to confirm existing checks still pass.
- [ ] **Step 6:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check` and commit: `"Fix: drain child pipes concurrently in edits-bench run_child and always fail on WRONG"`.

---

### Final Verification

- [ ] Run full workspace checks:
  ```powershell
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  cargo deny check licenses
  npm run lint
  npm run check
  ```
- [ ] Verify all bench gates (`redact-check`, `print-check`, `js-check`, `audit-check`, `xfdf-check`, `measure-check`, `xfa-check`) and compare `edits-bench core` / `edits-bench app` medians against Task 0.
