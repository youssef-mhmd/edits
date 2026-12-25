# Architecture Plan 11: `edits-bench` Check Harness and Command Table

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the duplicated child-process loops, ad-hoc string parsing, cross-check library imports, conflicting damaged-file rules, and 75-arm `main.rs` dispatch in `crates/edits-bench` with a shared `harness` module, dedicated `textcmp` and `fixture` helpers, and a self-documenting command table — while keeping every check's printed output and exit code unchanged (except fixing the `run_child` pipe deadlock and ensuring `WRONG` always fails).

**Architecture:** `crates/edits-bench/src/harness.rs` owns child-process isolation (`Verdict { Ok, Refused, Wrong, Crash, Hang }`, concurrent pipe draining while the child runs, one `--bench-child <check> <file>` dispatcher), typed key=value `Report` formatting/parsing, and `Corpus::select` with one `is_damaged` definition and centralised default folder paths. `crates/edits-bench/src/textcmp.rs` extracts `exact`, `squash`, `first_diff`, and `open_pdf` so `scripts_check` no longer imports `forms_check`. `crates/edits-bench/src/fixture.rs` extracts `Tally` and shared temp-file helpers duplicated across `js_check`, `measure_check`, and `xfa_check`. `crates/edits-bench/src/main.rs` replaces its 75 match arms and stale 5-command `USAGE` string with a `COMMANDS: &[Cmd]` table whose metadata generates usage output automatically.

**Status (2026-12-24): done.** Differences from the plan as written:
- `Filter`/`Corpus::select` were not needed: `harness::corpus_files` (non-empty) and `pdf_files` cover every caller. `harness::dirs` became one `CORPUS` constant plus a `DIR` constant in each fixture module.
- Two damaged-file rules stay, now defined once: `is_fuzzed` (`fuzzed/` or `-fuzz-N` names; the checks of results skip these) and `is_damaged` (fuzzed or `damaged-*`; only `print-check` may print those otherwise than the screen). Merging them would have moved gates.
- `Tally` lives in `harness.rs` (with `finish`); `fixture.rs`/`copy_to_temp` were not needed.
- `measure`, `js` and `xfa` print only failures in their own format, so they call `harness::isolated`; the others use `each_isolated`.

**Tech Stack:** Rust (`edits-bench`, `edits-core`, `edits-edit`, `edits-craft`).

**Spec:** `docs/superpowers/specs/2026-12-23-architecture-review.md` (Section H: *A check harness for edits-bench*; also Confirmed Defect `crates/edits-bench/src/check.rs:75-108`).

**Dependencies:**
- Independent of Plans 02–10 and 12–14.
- Relates to **Plan 01** (which fixes the immediate pipe-deadlock and ignored-`WRONG` defects in `check.rs:75-108`); Plan 11 supersedes `check::run_child` with `harness::each_isolated` / `harness::run_child`, so it can land after Plan 01 or absorb that fix directly if run before it.
- Relates to **Plan 08** (`scripts_check.rs:97` and `content_check.rs:288` define local `is_mark`); Plan 11 intentionally leaves `is_mark` untouched so Plan 08 remains cleanly orthogonal.

**Bench & Check Gates:**
- Run before (Task 0) and after (Task 5) with identical summary counts, output format, and exit codes (except any previously ignored `WRONG` line now failing as required):
  - `edits-bench check`
  - `edits-bench craft-check`
  - `edits-bench pdfa-check`
  - `edits-bench a11y-check`
  - `edits-bench audit-check`
  - `edits-bench xfdf-check`
  - `edits-bench measure-check`
  - `edits-bench js-check`
  - `edits-bench xfa-check`
  - `edits-bench print-check`
  - `edits-bench scripts-check`
  - `edits-bench arabic-forms-check`
- Does not touch `edits-core` rendering, transfer, or viewer; `edits-bench core`/`app` performance runs are not required.

## Global Constraints

- Behaviour is preserved: each check's printed lines, column alignment, summary wording, and exit codes stay the same (the sole intentional change is fixing `check.rs:75-108` so pipe-filling children never deadlock as `HANG` and `WRONG` always fails).
- `xfa-file FILE [OUT]` stays available as a documented user CLI command (referenced in `CLAUDE.md` and `main.rs` doc comments).
- No file passes 1,000 lines of production code because of this plan (existing files stay or shrink).
- No new dependencies, no GPL/AGPL (`cargo deny check licenses` stays green), no new `unsafe`.
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `npm run lint`, `npm run check` pass after every task.

## Review Focus

- **Pipe deadlock eliminated:** a child that writes >128 KB to stdout and stderr before exiting completes cleanly with `Verdict::Ok`, never hanging until timeout (Task 1 test `drains_pipes_while_child_runs`).
- **`WRONG` always fails:** `harness::run_child` maps a child's `WRONG ...` line to `Verdict::Wrong` (`Verdict::is_failure() == true`) for every isolated check — none of the 10 callers can silently treat `WRONG` as `OK` (Task 1 test `wrong_line_maps_to_verdict_wrong`).
- **One damaged-file definition:** `harness::is_damaged` recognises both `fuzzed/` path components and `damaged*` filenames across `print_check`, `content_check`, `redact`, `squeeze`, `forms_check`, `style_check`, and `text_type` (Task 1 test `is_damaged_matches_fuzzed_and_damaged_names`).
- **No check imports another check as a library:** `scripts_check.rs` has zero `use crate::forms_check` imports; `forms_check.rs` has no `pub(crate)` helper exports (Task 2).
- **Usage text matches the command table:** every command in `COMMANDS` appears in generated usage, with unique names and non-empty descriptions; the 9 internal `*-file` match arms are replaced by one child dispatcher (Task 4 test `command_table_is_unique_and_documented`).

---

### Task 0: Branch and baseline output capture

- [x] **Step 1:** Create branch `git switch -c arch-11-bench-harness`.
- [x] **Step 2:** Run the baseline check gates against the corpus and save a short log of exit codes and summary lines to compare in Task 5:
  - `cargo run --release -p edits-bench -- check`
  - `cargo run --release -p edits-bench -- craft-check`
  - `cargo run --release -p edits-bench -- pdfa-check`
  - `cargo run --release -p edits-bench -- a11y-check`
  - `cargo run --release -p edits-bench -- audit-check`
  - `cargo run --release -p edits-bench -- xfdf-check`
  - `cargo run --release -p edits-bench -- measure-check`
  - `cargo run --release -p edits-bench -- js-check`
  - `cargo run --release -p edits-bench -- xfa-check`
  - `cargo run --release -p edits-bench -- print-check`
  - `cargo run --release -p edits-bench -- scripts-check`
  - `cargo run --release -p edits-bench -- arabic-forms-check`

---

### Task 1: Shared `harness` module (`crates/edits-bench/src/harness.rs`)

**Files:**
- Create: `crates/edits-bench/src/harness.rs`
- Modify: `crates/edits-bench/src/main.rs` (declare `mod harness;`, call `harness::serve_child_if_requested()` after the three worker `serve_if_requested()` checks)

**Interfaces:**
- Produces:
  - `harness::CHILD_ARG: &str = "--bench-child"` and `harness::serve_child_if_requested() -> Option<ExitCode>` — single child dispatcher mapping check name (`"render"`, `"craft"`, `"pdfa"`, `"a11y"`, `"print"`, `"audit"`, `"xfdf"`, `"measure"`, `"js"`, `"xfa"`, plus a test-only self-test hook or unit test) to its `file(&Path) -> Res<bool>` handler.
  - `harness::Verdict`:
    ```rust
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Verdict { Ok, Refused, Wrong, Crash, Hang }
    ```
    with `Verdict::as_str(&self) -> &'static str` (`"OK"`, `"REFUSED"`, `"WRONG"`, `"CRASH"`, `"HANG"`), `Display`, and `Verdict::is_failure(&self) -> bool` (`matches!(self, Self::Wrong | Self::Crash | Self::Hang)`).
  - `harness::Report`:
    - Formatting (child side): `Report::ok()`, `Report::refused(msg)`, `Report::wrong(msg)`, `.flag(&str)`, `.kv(&str, impl Display)`, `.note(impl Display)`, `.to_line() -> String` (sanitises `\r`/`\n` via `one_line`).
    - Parsing (parent side): `Report::parse(line: &str) -> (Verdict, Report)` (recognises leading `"OK"`, `"REFUSED"`, `"WRONG"` tokens; preserves `raw: String` for exact verbatim printing), `.raw() -> &str`, `.get(&self, key: &str) -> Option<&str>`, `.get_f64(&self, key: &str) -> Option<f64>`, `.get_usize(&self, key: &str) -> Option<usize>`, `.get_bool(&self, key: &str) -> Option<bool>`, `.has_token(&self, token: &str) -> bool`.
  - `harness::Corpus`:
    - `Corpus::select(dir: &Path, filter: Filter) -> Res<Vec<PathBuf>>` where `Filter { All, EditableOnly, ExcludeDamaged }` (sorted recursively as `check::pdf_files` does today; returns `Err("no PDF files under ...")` helper `select_non_empty`).
    - `harness::is_damaged(path: &Path) -> bool`: true when any path component equals `"fuzzed"` (case-insensitive on Windows or exact match) OR file name starts with `"damaged"`.
    - `harness::password_for(path: &Path) -> Option<String>` (moved from `check.rs:19-22`).
    - `harness::one_line(s: impl ToString) -> String`.
    - `harness::dirs`: single home for default folder paths (`CORPUS = "corpus/files"`, `DOCX = "corpus/files/docx"`, `COMPARE = "corpus/files/compare"`, `SIGN = "corpus/files/sign-check"`, `WORD = "corpus/files/word"`, `MEASURE = "corpus/files/measure"`, `JS = "corpus/files/js"`, `XFA = "corpus/files/xfa"`, `OCR_TESTS = "tests/ocr"`, `OCR_IMAGES = "corpus/files/ocr"`, `OCR_EN_TESTS = "tests/ocr-en"`, `OCR_EN_IMAGES = "corpus/files/ocr-en"`, `TEXT_TESTS = "tests/text"`).
  - `harness::run_child(args: &[&str], timeout: Duration) -> (Verdict, Report)`:
    - Spawns `current_exe()` with `Stdio::piped()` stdout/stderr.
    - Immediately spawns two scoped/joined reader threads reading `stdout` and `stderr` to `String` **concurrently while the child runs** so full OS pipe buffers never block the child.
    - Polls `child.try_wait()` every 20 ms until exit or `timeout` (default `DEFAULT_TIMEOUT = Duration::from_secs(120)`).
    - On timeout: `let _ = child.kill(); let _ = child.wait();` **drop** the reader handles without calling `.join()` (on Windows, a grandchild process inheriting pipes would block `.join()` forever), returning `(Verdict::Hang, Report::raw_only(format!("killed after {}s", timeout.as_secs())))`.
    - On non-zero exit: joins readers, returns `(Verdict::Crash, Report::raw_only(format!("{status} {}", err.trim())))`.
    - On zero exit: joins readers, takes `out.lines().last().unwrap_or("")`, and returns `Report::parse(line)` — guaranteeing `WRONG ...` becomes `Verdict::Wrong`.
    - On spawn error: returns `(Verdict::Crash, Report::raw_only(e.to_string()))`.
  - `harness::each_isolated(check: &str, files: &[PathBuf], on_file: impl FnMut(&Path, Verdict, &Report))` — runs `run_child(&[CHILD_ARG, check, path], DEFAULT_TIMEOUT)` for each file and invokes `on_file`.

- [x] **Step 1: Write failing unit tests in `crates/edits-bench/src/harness.rs`**
  - `report_round_trips_key_value_pairs`: `Report::ok().kv("pages", 12).kv("worst_ms", 4.5).kv("passed", true).to_line()` parses back with `Verdict::Ok`, `get_usize("pages") == Some(12)`, `get_f64("worst_ms") == Some(4.5)`, `get_bool("passed") == Some(true)`.
  - `wrong_line_maps_to_verdict_wrong`: `Report::parse("WRONG unexpected rule count: 31")` returns `(Verdict::Wrong, _)` with `verdict.is_failure() == true`; `Report::parse("REFUSED open: damaged")` returns `(Verdict::Refused, _)` with `verdict.is_failure() == false`.
  - `is_damaged_matches_fuzzed_and_damaged_names`: true for `corpus/files/fuzzed/a.pdf`, `fuzzed/sub/b.pdf`, `corpus/files/generated/damaged-truncated.pdf`; false for `corpus/files/word/ar-report-arial.pdf`, `corpus/files/real/scan.pdf`.
  - `drains_pipes_while_child_runs`: spawns a child process (using `cmd /C` on Windows or a tiny helper flag in `harness`) that writes >256 KB to stdout and >64 KB to stderr ending with `OK pages=1`, and asserts `run_child` returns `(Verdict::Ok, report)` with `report.get_usize("pages") == Some(1)` within 5 s (never `Verdict::Hang`).
  - `hang_is_killed_after_timeout`: spawns a child that sleeps longer than a 200 ms timeout and asserts `(Verdict::Hang, _)`.
  - `nonzero_exit_maps_to_crash`: spawns a child that exits with code 1 and stderr `"boom"` and asserts `(Verdict::Crash, report)` with `report.raw().contains("boom")`.
- [x] **Step 2:** Run `cargo test -p edits-bench harness` -> FAIL (`harness` module missing).
- [x] **Step 3:** Implement `crates/edits-bench/src/harness.rs` and wire `mod harness;` + `harness::serve_child_if_requested()` into `crates/edits-bench/src/main.rs`.
- [x] **Step 4:** Run `cargo test -p edits-bench harness` -> PASS.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` and commit `"arch-11: add edits-bench harness with pipe-draining isolation and Report"`.

---

### Task 2: Extract `textcmp` and `fixture` helpers; unify `is_damaged`

**Files:**
- Create: `crates/edits-bench/src/textcmp.rs`, `crates/edits-bench/src/fixture.rs`
- Modify: `crates/edits-bench/src/main.rs` (`mod textcmp; mod fixture;`)
- Modify: `crates/edits-bench/src/forms_check.rs` (lines 42-44, 150-230, 457: remove `pub(crate)` exports `exact`, `squash`, `first_diff`, `read`; make `paragraph_at` private; use `crate::textcmp` and `crate::harness::is_damaged`)
- Modify: `crates/edits-bench/src/scripts_check.rs` (line 44: replace `use crate::forms_check::{exact, first_diff, read, squash};` with `use crate::textcmp::{exact, first_diff, open_pdf, squash};`)
- Modify: `crates/edits-bench/src/js_check.rs` (lines 41-65: use `fixture::Tally::ok_fail()` and `fixture::temp_dir`)
- Modify: `crates/edits-bench/src/measure_check.rs` (lines 204-216: use `fixture::Tally::pass_fail()` and `fixture::temp_dir`)
- Modify: `crates/edits-bench/src/xfa_check.rs` (lines 62-78: use `fixture::Tally::ok_fail()` and `fixture::temp_dir`)
- Modify: `crates/edits-bench/src/content_check.rs` (lines 203, 428, 741, 842, 940, 1122), `crates/edits-bench/src/redact.rs` (line 55), `crates/edits-bench/src/squeeze.rs` (line 125), `crates/edits-bench/src/style_check.rs` (line 70), `crates/edits-bench/src/text_type.rs` (line 261), `crates/edits-bench/src/print_check.rs` (line 820): replace local `name.starts_with("fuzzed")` / `name.contains("fuzz")` / component checks with `crate::harness::is_damaged(path)`.

**Interfaces:**
- Produces (`textcmp.rs`):
  - `pub fn exact(s: &str) -> String` (presentation forms via `edits_edit::content::layout::letters`, whitespace collapsed to one space)
  - `pub fn squash(s: &str) -> String` (`letters(s).nfkc()` with whitespace removed)
  - `pub fn first_diff(got: &str, want: &str) -> String`
  - `pub fn open_pdf(path: &Path, pw: &str) -> Res<PdfFile<FileSource>>`
- Produces (`fixture.rs`):
  - `pub struct Tally` with `Tally::ok_fail()` (prints `"  ok   {what}"` / `"  FAIL {what}"`, matching `js_check` & `xfa_check`), `Tally::pass_fail()` (prints `"  PASS {what}"` / `"  FAIL {what}"`, matching `measure_check`), `check(&mut self, ok: bool, what: impl Display)`, `failed(&self) -> usize`, `passed(&self) -> bool`, `finish(&self, name: &str) -> bool` (prints `\n{name}: PASS` or `\n{name}: {n} FAILED`).
  - `pub fn temp_dir(tag: &str) -> Res<PathBuf>` (`std::env::temp_dir().join(format!("edits-{tag}-{}", std::process::id()))`, creates dir).
  - `pub fn copy_to_temp(src: &Path, tag: &str) -> Res<PathBuf>` (unique copy in temp dir, replacing `js_check::session_of` boilerplate).

- [x] **Step 1: Failing unit tests in `textcmp.rs` and `fixture.rs`**
  - `textcmp::tests::exact_folds_presentation_forms_and_spaces`
  - `textcmp::tests::squash_removes_whitespace_and_normalises_nfkc`
  - `textcmp::tests::first_diff_reports_char_index_and_context`
  - `fixture::tests::tally_tracks_failures_and_labels`
- [x] **Step 2:** Run `cargo test -p edits-bench textcmp` and `cargo test -p edits-bench fixture` -> FAIL.
- [x] **Step 3:** Implement `textcmp.rs` and `fixture.rs`, migrate `forms_check.rs`, `scripts_check.rs`, `js_check.rs`, `measure_check.rs`, `xfa_check.rs`, and all damaged-file call sites. Verify `Select-String -Path "crates/edits-bench/src/*.rs" -Pattern "forms_check::"` returns zero matches.
- [x] **Step 4:** Run `cargo test -p edits-bench` -> PASS.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check` and commit `"arch-11: extract textcmp and fixture helpers and unify is_damaged"`.

---

### Task 3: Migrate all 10 isolated checks to `harness`

**Files:**
- Modify:
  - `crates/edits-bench/src/check.rs` (migrate `run_all` and `render_file` to `harness::each_isolated` & `Report`; delete `run_child`, `TIMEOUT`; migrate `pdf_files`/`password_for` callers to `harness` and remove duplicates from `check.rs`)
  - `crates/edits-bench/src/craft.rs` (`run` and `file`: use `harness::each_isolated("craft", ...)` and `Report`, delete local `one_line`)
  - `crates/edits-bench/src/pdfa_check.rs` (`run` and `file`: use `harness::each_isolated("pdfa", ...)` and `Report`, delete local `one_line`)
  - `crates/edits-bench/src/a11y_check.rs` (`run` and `file`: use `harness::each_isolated("a11y", ...)` and `Report`, delete local `one_line`)
  - `crates/edits-bench/src/print_check.rs` (`run` and `file`: use `harness::each_isolated("print", ...)` and `Report`; replace manual `detail.split("all_ms=")` parsing with `report.get_f64("all_ms")`)
  - `crates/edits-bench/src/audit_check.rs` (`run` and `file`: use `harness::each_isolated("audit", ...)` and `Report`; `report.get_bool("passed") == Some(true)`)
  - `crates/edits-bench/src/xfdf_check.rs` (`run` and `file`: use `harness::each_isolated("xfdf", ...)` and `Report`; `report.get_usize("comments")`, `report.get_usize("fields")`)
  - `crates/edits-bench/src/measure_check.rs` (`check` and `file`: use `harness::each_isolated("measure", ...)` and `Report`; delete local `field()`)
  - `crates/edits-bench/src/js_check.rs` (`check` and `file`: use `harness::each_isolated("js", ...)` and `Report`; delete local `field()`)
  - `crates/edits-bench/src/xfa_check.rs` (`check` and `file`: use `harness::run_child` / `harness::each_isolated("xfa", ...)` and `Report`; delete local `number()`; keep `xfa_check::file(path, keep: Option<&Path>)` so `xfa-file FILE [OUT]` stays intact)
  - Update remaining `crate::check::{password_for, pdf_files}` imports across `content_check.rs`, `forms_check.rs`, `group_check.rs`, `protect.rs`, `redact.rs`, `squeeze.rs`, `style_check.rs`, `text_type.rs` to `crate::harness`.

**Interfaces:**
- Consumes: `harness::{Corpus, Filter, Report, Verdict, each_isolated, run_child, CHILD_ARG, DEFAULT_TIMEOUT, is_damaged, password_for, one_line}`.
- Child wire contract preserved verbatim: each child's final stdout line keeps the exact fields and formatting expected by human readers (e.g. `OK pages=12 rendered=12 page_errors=0 ms=42`, `OK tagged=yes lang=ar-SA pass=...`, `OK declared=PDF/A-2b 2b=pass 3b=pass ms=10`, etc.), while `Verdict::Wrong` is automatically recognised by `harness` and counted in `bad` / `broke` everywhere.

- [x] **Step 1: Add failing test in `harness.rs`** asserting that `CHILD_DISPATCH` contains all 10 isolated check keys (`render`, `craft`, `pdfa`, `a11y`, `print`, `audit`, `xfdf`, `measure`, `js`, `xfa`) and that no `run_child` remains in `check.rs`.
- [x] **Step 2:** Migrate the 10 check modules in two clean batches:
  1. `check.rs`, `craft.rs`, `pdfa_check.rs`, `a11y_check.rs`, `print_check.rs`
  2. `audit_check.rs`, `xfdf_check.rs`, `measure_check.rs`, `js_check.rs`, `xfa_check.rs` + remaining `password_for`/`pdf_files` imports.
- [x] **Step 3:** Verify `Select-String -Path "crates/edits-bench/src/*.rs" -Pattern "crate::check::run_child"` returns zero matches and `Select-String -Path "crates/edits-bench/src/*.rs" -Pattern 'fn (one_line|field|number)\('` returns zero duplicate parsers across the migrated checks.
- [x] **Step 4:** Run `cargo test -p edits-bench` -> PASS.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check` and commit `"arch-11: migrate isolated corpus checks to harness"`.

---

### Task 4: Command table and unified default folders in `crates/edits-bench/src/main.rs`

**Files:**
- Modify: `crates/edits-bench/src/main.rs` (replace 75-arm `match cmd.as_str()` and stale `USAGE` const with `COMMANDS: &[Cmd]` table + generated `usage()` + `harness::dirs` defaults; remove the 9 internal `*-file` match arms now served by `harness::serve_child_if_requested()`)
- Modify: `crates/edits-bench/src/print_check.rs`, `crates/edits-bench/src/measure_check.rs`, `crates/edits-bench/src/xfa_check.rs`, `crates/edits-bench/src/js_check.rs` (remove redundant `pub fn default_dir() -> PathBuf` functions; use `harness::dirs::*`)

**Interfaces:**
- Produces (`main.rs`):
  ```rust
  struct Cmd {
      name: &'static str,
      args: &'static str,
      summary: &'static str,
      run: fn(&mut Vec<String>) -> Res<bool>,
  }
  const COMMANDS: &[Cmd] = &[ ... ]; // every user-facing command (66 entries, including `xfa-file FILE [OUT]`)
  fn format_usage() -> String // renders every Cmd in COMMANDS in aligned columns
  ```
- Consumes: `harness::dirs::*`, `harness::serve_child_if_requested()`.

- [x] **Step 1: Failing unit tests in `crates/edits-bench/src/main.rs`**
  - `command_table_is_unique_and_documented`: asserts no duplicate `Cmd::name`, every `summary` is non-empty, `format_usage()` contains every `Cmd::name` (zero missing commands), none of the 9 internal `*-file` names (`render-file`, `print-file`, `craft-file`, `js-file`, `measure-file`, `pdfa-file`, `a11y-file`, `xfdf-file`, `audit-file`) appear in `COMMANDS`, and `xfa-file` IS present in `COMMANDS`.
  - `unknown_command_prints_full_usage`: verifies `format_usage()` lists previously missing commands (`pages-check`, `forms-check`, `protect-check`, `redact-check`, `compress-check`, `clean-check`, `group-check`, `docx-check`, `compare-check`, `render-png`, etc.).
- [x] **Step 2:** Run `cargo test -p edits-bench command_table` -> FAIL.
- [x] **Step 3:** Implement `COMMANDS`, `format_usage()`, small typed arg-parsing helpers (`dir_or(args, harness::dirs::CORPUS)`, `arg_or`, `req2`), wire `harness::serve_child_if_requested()` before command lookup, remove the 4 `default_dir()` functions, and delete the obsolete hardcoded `USAGE` string.
- [x] **Step 4:** Run `cargo test -p edits-bench` -> PASS; verify `cargo run -p edits-bench` (no args) exits with code 2 and prints the complete usage table.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check` and commit `"arch-11: replace edits-bench match dispatch with command table and unified defaults"`.

---

### Task 5: End-to-end verification against Task 0 baseline

- [x] **Step 1:** Re-run every check from Task 0 (`check`, `craft-check`, `pdfa-check`, `a11y-check`, `audit-check`, `xfdf-check`, `measure-check`, `js-check`, `xfa-check`, `print-check`, `scripts-check`, `arabic-forms-check`) plus `edits-bench xfa-file corpus/files/xfa/fields.pdf`. Compare printed summaries and exit codes against Task 0.
- [x] **Step 2:** Verify production line counts (`harness.rs`, `textcmp.rs`, `fixture.rs`, `main.rs`, `check.rs` all well under 1,000 production lines).
- [x] **Step 3:** Run full workspace gate:
  `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo deny check licenses; npm run lint; npm run check`.
