# Architecture Plan 05: Unified Rewrite-Save Pipeline

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Unify protect, redact, clean, compress, and whole-file page rewrites behind one `Session::rewrite_to(target, Rewrite) -> Result<Rewritten, EditError>` pipeline, one atomic temp-and-rename helper (`write_atomic*`), one `Session::reopen` path, and one Tauri `rewrite_save` epilogue adapter—eliminating the intermediate unredacted/uncleaned/uncompressed save to `target` before rewriting.

**Architecture:** `crates/edits-edit/src/atomic.rs` provides the single atomic temp-file-sync-rename helper (`write_atomic_maybe`, `write_atomic_with`, `write_atomic`) used across `edits-edit` and `src-tauri`. `crates/edits-edit/src/session/rewrite.rs` implements `Session::rewrite_to(target, Rewrite) -> Result<Rewritten, EditError>`: it drops any open live block, rebuilds `tail`, opens `PdfFile<Layered>` once on `(base, tail)`, runs the feature pass (for redaction, `redact_objects` runs generically on `PdfFile<Layered>`, appends its update bytes to `tail`, and opens the combined `Layered` without writing anything to disk), runs one `copy::rewrite_with` through `write_atomic_maybe`, and calls one `Session::reopen`. Protect, redact, clean, and compress become thin option/pass builders. `src-tauri/src/edit.rs::rewrite_save` consolidates all six Tauri save/rewrite/sign epilogues.

**Tech Stack:** Rust (`edits-edit`, `edits-core`, `edits-craft`, `src-tauri`).

**Spec:** `docs/superpowers/specs/2026-12-23-architecture-review.md` (Section B; Confirmed defects row 1).

**Dependencies:**
- **Upstream:** None hard.
  - Plan 01's redaction-leak defect (`crates/edits-edit/src/session/redact.rs:68-85` saving the unredacted file to `target` before redacting) is structurally eliminated here (whether Plan 01 landed a point fix first or not).
  - Benefits from Plan 02: once Plan 02 lands, `Session::reopen` and `rewrite_save` have no `layout_changed`/`redraw` flags to set or drain. (If executed before Plan 02, keep `self.layout_changed = true` in the single `Session::reopen` and `s.take_layout_changed(); s.take_redraw();` in the single `rewrite_save` adapter; Plan 02 will delete those two lines.)
  - Benefits from Plan 03 (`CmdError` / per-doc lock), though `rewrite_save` works identically with today's `with_session` + `Result<R, String>` and adapts cleanly if Plan 03 runs before or after.
- **Downstream:** Plan 12 (`Engine::show`) can simplify the single engine reload call inside `rewrite_save`.

**Bench & Check Gates:**
Run before Task 1 and after the final task (expect identical pass/fail results):
- `edits-bench protect-check`
- `edits-bench redact-check`
- `edits-bench audit-check`
- `edits-bench clean-check`
- `edits-bench compress-check`
- `edits-bench sign-check`
- `edits-bench pages-check`
- `edits-bench pdf-check`
- Workspace checks after every task: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo deny check licenses`, `npm run lint`, `npm run check`.

## Global Constraints

- Behaviour is preserved, with the confirmed defect fixed: a failed `apply_redactions`, `save_cleaned`, `save_compressed`, or `save_protected` (including "no redaction marks to apply" on a dirty session) NEVER writes anything to `target` and leaves `target` and the session untouched.
- Output PDFs for protect, clean, compress, redact, save, save_copy, and export keep exact content, encryption, and compression semantics (including protected files never leaking unencrypted objects, `compress` keeping the original when not smaller and clean, and `save_doc` keeping `Engine::reload` without dropping the text index).
- No file passes 1,000 production lines because of this plan; `session.rs`, `pages.rs`, `protect.rs`, `redact.rs`, `clean.rs`, `compress.rs`, `document.rs`, and `sign.rs` all shrink.
- No GPL/AGPL dependencies (`cargo deny check licenses`), no new `unsafe`.
- The whole workspace compiles and passes `cargo test --workspace` after every task.

## Review Focus

- **No unredacted write on failure or zero marks:** Dirty session with unsaved edits (and/or a new target path) calling `apply_redactions(new_target)` when there are no marks or when redaction fails: `new_target` MUST NOT exist, and the session stays dirty on its original path with its undo history intact (Task 3 test `failed_or_empty_redaction_never_writes_target`).
- **Dirty session redaction without intermediate save:** Dirty session with an unsaved paragraph/annotation edit AND a newly added Redact mark over it, plus a deleted page, calling `apply_redactions(new_target)` directly: `new_target` contains the redacted result, the original file on disk is untouched, and no intermediate file was written to `new_target` (Task 3 test `dirty_session_redacts_on_layered_without_touching_source`).
- **Protected dirty session redaction/clean/compress:** Password-protected file with unsaved edits redacted/cleaned/compressed to a new path stays encrypted with the same password and contains zero plaintext secret bytes (Task 3 test `protected_dirty_session_redacts_and_stays_encrypted`).
- **Compress keep-if-not-smaller invariant:** Already-optimal clean file compressed to the same path or a new path returns `Compressed { before, after: before, pictures: 0, streams: 0 }` and leaves no `.edits-saving` / `.edits-compress` temp file behind (Task 3 test `compress_not_smaller_leaves_no_temp_and_keeps_original`).
- **Clean dirty `/Info` count:** Dirty session where `set_properties` added `/Info` to a file that had none, then `save_cleaned(&out, &Clean { metadata: true, .. })`: `/Info` is stripped and `rep.metadata >= 1` (Task 3 test `clean_strips_unsaved_properties_without_intermediate_save`).
- **Atomic temp cleanup:** Simulated write error inside `write_atomic_with` removes `temp_path_for(target)` and leaves any existing `target` untouched (Task 1 test `write_atomic_cleans_up_temp_on_error`).

---

### Task 1: Single atomic temp-and-rename helper (`edits_edit::atomic`)

**Files:**
- Create: `crates/edits-edit/src/atomic.rs`
- Modify: `crates/edits-edit/src/lib.rs` (declare `pub mod atomic;`, re-export `write_atomic`, `write_atomic_with`, `write_atomic_maybe`, `AtomicOutcome`, keep `temp_path_for` re-exported)
- Modify: `crates/edits-edit/src/session.rs` (move `temp_path_for` to `atomic.rs`, re-export; route `save_through` and `append_tail` through `write_atomic_with`)
- Modify: `crates/edits-edit/src/session/pages.rs` (`write_whole_with` routes through `write_atomic_with`)
- Modify: `src-tauri/src/edit.rs` (`persist` recovery JSON uses `edits_edit::write_atomic`)
- Modify: `src-tauri/src/docx.rs` (`write_through_temp` replaced by `edits_edit::write_atomic`), `src-tauri/src/items.rs` (`new_document` uses `edits_edit::write_atomic`), `src-tauri/src/writer.rs` (`write_atomic` replaced by `edits_edit::write_atomic`)

**Interfaces:**
- Produces:
  - `edits_edit::atomic::temp_path_for(path: &Path) -> PathBuf` (unchanged naming `.{name}.edits-saving` so existing tests such as `docx.rs:425` and `pages.rs:1646` keep passing)
  - `edits_edit::atomic::AtomicOutcome<T> { Commit(T), Abort(T) }`
  - `edits_edit::atomic::write_atomic_maybe<T, E: From<std::io::Error>>(target: &Path, f: impl FnOnce(&mut std::fs::File) -> Result<AtomicOutcome<T>, E>) -> Result<T, E>` (creates `temp_path_for(target)`, runs `f`, on `Commit` calls `sync_all()`, drops file, `rename(&tmp, target)`; on `Abort` or `Err` drops file and removes `&tmp`)
  - `edits_edit::atomic::write_atomic_with<T, E: From<std::io::Error>>(target: &Path, f: impl FnOnce(&mut std::fs::File) -> Result<T, E>) -> Result<T, E>`
  - `edits_edit::atomic::write_atomic(target: &Path, bytes: &[u8]) -> std::io::Result<()>`

- [ ] **Step 1: Write failing unit tests in `crates/edits-edit/src/atomic.rs`**
  - `write_atomic_replaces_existing_file_and_leaves_no_temp`: writes v1, overwrites with v2, asserts contents == v2 and `!temp_path_for(&p).exists()`.
  - `write_atomic_cleans_up_temp_on_error`: writes v1, calls `write_atomic_with` returning `Err(io::Error::other("boom"))`, asserts v1 is untouched and `!temp_path_for(&p).exists()`.
  - `write_atomic_maybe_abort_keeps_target_and_removes_temp`: writes v1, calls `write_atomic_maybe` writing bytes then returning `Ok(AtomicOutcome::Abort(42))`, asserts return == `42`, v1 is untouched, and `!temp_path_for(&p).exists()`.
- [ ] **Step 2:** Run `cargo test -p edits-edit atomic` → FAIL (module missing).
- [ ] **Step 3:** Implement `crates/edits-edit/src/atomic.rs` and replace all five spec-listed temp-and-rename copies (`session.rs:944-956`, `session.rs:1037-1056`, `pages.rs:692-705`, `src-tauri/src/edit.rs:53-55`; `compress.rs:270-288` moves in Task 3) plus the three Tauri byte-write copies (`docx.rs:325-331`, `items.rs:234-236`, `writer.rs:246-252`). For `append_tail`, stream `File::open(&self.path)` via `std::io::copy` into the temp file, write `tail`, and return the final length via `file.metadata()?.len()`.
- [ ] **Step 4:** Run `cargo test --workspace` → PASS.
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` → PASS. Commit `"arch-05: unify atomic temp-and-rename writes in edits_edit::atomic"`.

---

### Task 2: Single `Session::reopen` and `Session::layered_file`

**Files:**
- Create: `crates/edits-edit/src/session/rewrite.rs` (initial scaffold: `layered_file`, `write_whole*`, `reopen`)
- Modify: `crates/edits-edit/src/session.rs` (declare `mod rewrite;`; route `save_through` and `save_with` through `self.reopen`)
- Modify: `crates/edits-edit/src/session/pages.rs` (move `write_whole`, `write_whole_as`, `write_whole_with` into `rewrite.rs` or delegate to it)
- Modify: `crates/edits-edit/src/session/protect.rs`, `redact.rs`, `clean.rs`, `compress.rs` (replace inline `*self = Session::open_with_password(...)` with `self.reopen(target, &pw)?`)

**Interfaces:**
- Produces:
  - `Session::reopen(&mut self, target: &Path, password: &str) -> Result<(), EditError>` — single reopen path replacing all 6 copies.
  - `Session::layered_file(&self, tail: Arc<Vec<u8>>) -> Result<PdfFile<Layered>, EditError>` — opens `PdfFile::open_with_password(Layered::new(Arc::new(FileSource::open(&self.path)?), tail), self.password.as_bytes())`.
  - `Session::write_whole_file<S: Source>(f: &PdfFile<S>, target: &Path, opts: &mut copy::Options) -> Result<u64, EditError>` — runs `copy::rewrite_with` inside `write_atomic_with` with a `BufWriter`.

- [ ] **Step 1: Write failing unit tests in `crates/edits-edit/src/session/rewrite.rs`**
  - `layered_file_reads_unsaved_tail_objects`: opens a session, adds an annotation, calls `s.layered_file(s.tail().unwrap())`, verifies `page_annots(0)` sees the new annotation without saving to disk.
  - `layered_file_opens_protected_session_with_unsaved_edit`: protects a file with password `"pw"`, adds an annotation without saving, calls `s.layered_file(s.tail().unwrap())`, verifies it decrypts and sees the new annotation.
- [ ] **Step 2:** Run `cargo test -p edits-edit rewrite` → FAIL (`rewrite` module missing).
- [ ] **Step 3:** Implement `crates/edits-edit/src/session/rewrite.rs` with `reopen`, `layered_file`, `write_whole_file`, and the `write_whole` / `write_whole_as` / `write_whole_with` wrappers. Replace all 6 inline `*self = Session::open_with_password(...)` reopen blocks in `session.rs`, `protect.rs`, `redact.rs`, `clean.rs`, and `compress.rs` with `self.reopen(...)`.
- [ ] **Step 4:** Run `cargo test --workspace` → PASS.
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` → PASS. Commit `"arch-05: centralize Session::reopen and Layered whole-file rewriting"`.

---

### Task 3: `Session::rewrite_to(target, Rewrite)` eliminating intermediate saves

**Files:**
- Modify: `crates/edits-edit/src/session/rewrite.rs` (`Rewrite`, `Rewritten`, `Session::rewrite_to`)
- Modify: `crates/edits-edit/src/session/protect.rs` (extract `pub(super) fn build_security(&Protection) -> Result<(Security, String), EditError>`; `save_protected` delegates to `self.rewrite_to`)
- Modify: `crates/edits-edit/src/session/redact.rs` (make `pub(super) fn redact_objects<S: Source>(f: &PdfFile<S>)` callable from `rewrite.rs`; `apply_redactions` delegates to `self.rewrite_to`)
- Modify: `crates/edits-edit/src/session/clean.rs` (make `pub(super) fn clean_obj(...)` and `has_info<S: Source>(f: &PdfFile<S>) -> bool` callable from `rewrite.rs`; `save_cleaned` delegates to `self.rewrite_to`)
- Modify: `crates/edits-edit/src/session/compress.rs` (make `pub(super) fn compress_obj(...)` and `pub(super) fn is_pdfa1<S: Source>(f: &PdfFile<S>) -> bool` callable from `rewrite.rs`; `save_compressed` delegates to `self.rewrite_to`)
- Modify: `crates/edits-edit/src/session.rs`, `crates/edits-edit/src/lib.rs` (export `Rewrite`, `Rewritten`)

**Interfaces:**
- Produces:
  - `edits_edit::Rewrite<'a>`:
    ```rust
    pub enum Rewrite<'a> {
        Protect(&'a Protection),
        Redact,
        Clean(&'a Clean),
        Compress(CompressLevel),
    }
    ```
  - `edits_edit::Rewritten`:
    ```rust
    #[derive(Debug)]
    pub enum Rewritten {
        Protected(u64),
        Redacted(Redacted),
        Cleaned(Cleaned),
        Compressed(Compressed),
    }
    ```
  - `Session::rewrite_to(&mut self, target: &Path, rewrite: Rewrite<'_>) -> Result<Rewritten, EditError>`
  - Existing `save_protected`, `apply_redactions`, `save_cleaned`, `save_compressed` remain public, delegating to `rewrite_to` so all callers stay source-compatible.
- Consumes: `write_atomic_maybe`, `write_atomic_with`, `layered_file`, `reopen` from Tasks 1–2; `pdf::copy::rewrite_with`; `pdf::write::update`.

- [ ] **Step 1: Write failing tests in `crates/edits-edit/src/session/rewrite.rs`**
  - `failed_or_empty_redaction_never_writes_target`: opens a PDF, makes an unsaved annotation edit (NOT a Redact mark), calls `s.apply_redactions(&new_target)` → asserts `Err`, `!new_target.exists()`, `s.path() == orig`, `s.status().dirty`, and `s.status().can_undo`.
  - `dirty_session_redacts_on_layered_without_touching_source`: opens a 2-page PDF, deletes page 1, adds a Redact mark over `"Secret"` on page 0 (never saving!), calls `s.apply_redactions(&out)` → asserts `orig` bytes are unchanged on disk, `out` has 1 page, `"Secret"` is absent from `out`'s raw bytes, `"Public"` remains, and `s.path() == out`.
  - `protected_dirty_session_redacts_and_stays_encrypted`: protects a PDF with user password `"pw"`, adds a Redact mark over `"Secret"` without saving, calls `s.apply_redactions(&out)` → asserts `Session::open(&out)` fails with `Encrypted`, `Session::open_with_password(&out, "pw")` succeeds, `"Secret"` is absent from decoded page content and raw bytes.
  - `clean_strips_unsaved_properties_without_intermediate_save`: opens a PDF without `/Info`, sets `set_properties(Properties { title: "Secret".into(), .. })` without saving, calls `s.save_cleaned(&out, &Clean { metadata: true, .. })` → asserts `orig` untouched, `rep.metadata >= 1`, `out` has no `/Info` and no `"Secret"` bytes.
  - `compress_not_smaller_leaves_no_temp_and_keeps_original`: compresses a minimal already-packed PDF to a new path and to its own path; asserts `Compressed { before, after: before, pictures: 0, streams: 0 }`, no `.edits-saving` or `.edits-compress` temp file exists, and target bytes equal original.
- [ ] **Step 2:** Run `cargo test -p edits-edit rewrite::tests` → FAIL (`failed_or_empty_redaction_never_writes_target` fails because `redact.rs:71` currently calls `self.save(target)?` before checking `report.marks == 0`, writing the unredacted file to `new_target`!).
- [ ] **Step 3:** Implement `Session::rewrite_to`:
  1. Validate/prepare feature options up front BEFORE mutating live/disk (e.g., `protect::build_security` rejects empty password or invalid SASLprep before dropping live).
  2. Record `let before = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);` and `let dirty = self.status().dirty || self.pages_changed();`.
  3. `self.drop_live(); self.rebuild()?;`
  4. `let tail = self.tail.clone().unwrap_or_default();`
  5. Open `let f = self.layered_file(tail.clone())?;`
  6. Dispatch on `rewrite`:
     - `Rewrite::Protect(p)`: `(security, new_pw) = protect::build_security(p)?`; `let n = Self::write_whole_file(&f, target, &mut Options { security: &security, filter: None, info: true, pack: false })?;`; `self.reopen(target, &new_pw)?;`; return `Ok(Rewritten::Protected(n))`.
     - `Rewrite::Redact`:
       - `(objects, report) = redact::redact_objects(&f)?;`
       - If `report.marks == 0`: return `Err(EditError::Pages("there are no redaction marks to apply".into()))` (nothing written to disk; live/tail rebuilt cleanly!).
       - `let tail2 = write::update(&f, &objects);`
       - `let mut combined = (*tail).clone(); combined.extend_from_slice(&tail2);`
       - `let f2 = self.layered_file(Arc::new(combined))?;`
       - `Self::write_whole_file(&f2, target, &mut Options { security: &Security::Keep, filter: None, info: true, pack: false })?;`
       - `let pw = self.password.clone(); self.reopen(target, &pw)?;`
       - return `Ok(Rewritten::Redacted(report))`.
     - `Rewrite::Clean(c)`:
       - `let mut rep = Cleaned::default();`
       - `let mut filter = |_: Ref, o: &mut Obj, resolve: &dyn Fn(&Obj) -> Option<Obj>| clean::clean_obj(c, o, resolve, &mut rep);`
       - `let mut opts = Options { security: &Security::Keep, filter: Some(&mut filter), info: !c.metadata, pack: false };`
       - `Self::write_whole_file(&f, target, &mut opts)?;`
       - If `c.metadata && clean::has_info(&f)`: `rep.metadata += 1;`
       - `let pw = self.password.clone(); self.reopen(target, &pw)?;`
       - return `Ok(Rewritten::Cleaned(rep))`.
     - `Rewrite::Compress(level)`:
       - `let mut rep = Compressed { before, ..Default::default() };`
       - `let pack = !compress::is_pdfa1(&f);`
       - `let mut filter = |_: Ref, o: &mut Obj, resolve: &dyn Fn(&Obj) -> Option<Obj>| compress::compress_obj(level, o, resolve, &mut rep);`
       - `let mut opts = Options { security: &Security::Keep, filter: Some(&mut filter), info: true, pack };`
       - Use `write_atomic_maybe(target, |file| { let mut w = BufWriter::new(file); let after = copy::rewrite_with(&f, &mut w, &mut opts)?; w.flush()?; if !dirty && after >= before { Ok(AtomicOutcome::Abort(None)) } else { Ok(AtomicOutcome::Commit(Some(after))) } })?`:
         - If `None` (aborted because `!dirty && after >= before`): if `target != self.path` copy `self.path` atomically to `target` via `write_atomic_with`; `rep = Compressed { before, after: before, ..Default::default() };`.
         - If `Some(after)`: `rep.after = after;`.
       - `let pw = self.password.clone(); self.reopen(target, &pw)?;`
       - return `Ok(Rewritten::Compressed(rep))`.
  7. Simplify `save_protected`, `apply_redactions`, `save_cleaned`, `save_compressed` to delegate to `self.rewrite_to`.
- [ ] **Step 4:** Run `cargo test -p edits-edit` → PASS.
- [ ] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` → PASS. Commit `"arch-05: unify protect/redact/clean/compress in Session::rewrite_to without intermediate saves"`.

---

### Task 4: Single Tauri `rewrite_save` epilogue adapter

**Files:**
- Modify: `src-tauri/src/edit.rs` (add `pub(crate) fn rewrite_save`; simplify `save_doc` to call it)
- Modify: `src-tauri/src/document.rs` (simplify `protect_doc`, `redact_apply`, `clean_doc`, `compress_doc` to call `crate::edit::rewrite_save`)
- Modify: `src-tauri/src/sign.rs` (simplify `sign_certificate` to call `crate::edit::rewrite_save`)

**Interfaces:**
- Produces:
  ```rust
  /// Runs a save/rewrite/sign closure on `s` targeting `path` (or `s.path()`),
  /// updates recovery files, reloads the engine (dropping the text cache and
  /// updating the password when `rewrote` is true), and returns `Saved` with
  /// the closure's payload.
  pub(crate) fn rewrite_save<T>(
      engine: &Engine,
      doc: DocId,
      s: &mut Session,
      path: Option<String>,
      rewrote: bool,
      f: impl FnOnce(&mut Session, &std::path::Path) -> Result<T, String>,
  ) -> Result<(Saved, T), String>
  ```
- Consumes: `Session::rewrite_to` (or `save_protected`/`apply_redactions`/`save_cleaned`/`save_compressed`), `Session::save`/`save_appending`, `edits_craft::sign::sign_session`.

- [ ] **Step 1: Write a unit test in `src-tauri/src/edit.rs`**
  - `rewrite_save_cleans_old_recovery_and_preserves_target_path`: verifies `saved_elsewhere` removes the old path's recovery file on Save As and `rewrite_save` returns `Saved { status: clean, path: target, ms >= 0.0 }` without leaking recovery files. (Or test the path/recovery logic directly alongside existing `silent_documents_never_touch_recovery_files`.)
- [ ] **Step 2:** Implement `rewrite_save` in `src-tauri/src/edit.rs`:
  - `let t = std::time::Instant::now();`
  - `let target = path.map(PathBuf::from).unwrap_or_else(|| s.path().to_path_buf());`
  - `let before = s.path().to_path_buf();`
  - `let value = f(s, &target)?;`
  - (If Plan 02 has not landed yet: `s.take_layout_changed(); s.take_redraw();` — omitted once Plan 02 is in.)
  - `saved_elsewhere(&before, s);`
  - If `rewrote`: `let pw = Some(s.password().to_string()).filter(|p| !p.is_empty()); engine.reload_with_password(doc, Some(target.clone()), pw).map_err(|e| e.to_string())?;`
  - Else (`save_doc`): `engine.reload(doc, Some(target.clone())).map_err(|e| e.to_string())?;`
  - `Ok((Saved { status: s.status(), path: target.display().to_string(), ms: t.elapsed().as_secs_f64() * 1000.0 }, value))`
  - Refactor all 6 call sites (`edit.rs::save_doc` with `rewrote = false`; `document.rs::{protect_doc, redact_apply, clean_doc, compress_doc}` and `sign.rs::sign_certificate` with `rewrote = true`) to call `rewrite_save`.
- [ ] **Step 3:** Run `cargo test --workspace` → PASS.
- [ ] **Step 4:** Run full verification & bench gates:
  - `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo deny check licenses; npm run lint; npm run check`
  - `edits-bench protect-check`, `redact-check`, `audit-check`, `clean-check`, `compress-check`, `sign-check`, `pages-check`, `pdf-check` — verify identical pass counts vs baseline.
  - Commit `"arch-05: unify all six Tauri save/rewrite/sign epilogues in rewrite_save"`.
