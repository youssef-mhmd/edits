# Architecture Plan 14: Smaller Deepenings (`Session::shown`, Supervised Child Workers, Typed IPC)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Eliminate three pockets of shallow duplication across `edits-edit`, `edits-craft`, `edits-core`, `src-tauri`, and `ui/src`: (1) add `Session::shown()` and `Session::shown_bytes()` to replace five copies of "file + tail + password" in `edits-craft`; (2) share length-prefixed framing and process spawning across `edits-core::worker` and a single supervised-child module for `script_worker` and `xfa_worker`; (3) tighten the Rust <-> TypeScript IPC seam with generic `AgentHost.edit<C extends Changed>`, `Changed` split from `WithId<T>`, a structured `CmdError { code, message }`, and a gated licence/toolchain evaluation before adopting any bindings generator (`tauri-specta`).

**Architecture:**
1. **`Session::shown` / `shown_bytes` (`edits-edit` -> `edits-craft`):** `Session` already owns `path`, `tail`, and `password`, and `edits_edit::pdf::Layered` + `PdfFile::open_with_password` already live in `edits-edit`. Exposing `Session::shown(&self) -> Result<PdfFile<Layered>, EditError>` and `Session::shown_bytes(&self) -> Result<Vec<u8>, EditError>` lets `edits-craft`'s `lib.rs`, `sign.rs`, `script.rs`, and `export.rs` stop reassembling base+tail+password (and fixes `script.rs:500-507` omitting the password on user-password forms).
2. **Shared wire framing (`edits-edit::wire`) + supervised child (`edits-craft::child`):** Both `edits-core` and `edits-craft` already depend on `edits-edit` (and `serde`/`serde_json`), while neither depends on the other (`edits-craft` must not pull in `pdfium-render`). Placing the small framing/spawn helpers (`write_frame`, `read_frame`, `send_json`, `read_json`, `spawn_piped`) in `edits_edit::wire` lets `edits-core::worker` and `edits-craft::child` share one framing implementation with zero new crates or dependencies. `edits-craft::child` then provides the `sysinfo` memory/time supervision loop shared by `script_worker.rs` and `xfa_worker.rs`.
3. **Typed IPC (`src-tauri` + `ui/src`):** Splitting `id: Option<AnnotId>` off `Changed` into `WithId<T>` removes the duplicate JSON `"id"` key on `LinkChanged` and fixes `Changed & { id: string }` collapsing `id` to `never` in `ui/src/api.ts:105`. Making `AgentHost.edit` generic (`edit<C extends Changed>`) removes unsafe `as ItemsChanged` / `as ScriptChanged` casts in `agent-content.ts` and `agent-forms.ts`. Upgrading `CmdError` to `{ code, message }` replaces brittle substring error checks (`String(e).includes("needs a password")`, `String(e) === "cancelled"`).

**Status (2026-12-24): done.** `Session::shown()` (lazy `PdfFile<Layered>`) and `shown_bytes()` replace the copies in `edits-craft` (`lib.rs`, `sign.rs`, `script.rs`; `export.rs` builds its source with `ExportSource::of`). `edits_edit::wire` holds the framing and `spawn_piped` for all three workers, and `edits_craft::child` (`Supervised`, `Stop`, `serve_loop`, `serve_once`) starts and watches the script and XFA workers. `CmdError` goes out as `{ code, message }` (`ErrorCode`), `Changed` lost its `id`, and `WithId<T>` carries it for annotations, measurements and links (`LinkChanged` is `WithId<String>`). Differences from the plan as written:
- Plan 01 had already fixed the missing password in `script.rs`; Task 1 is consolidation only. `Session`'s private `shown(&Annot)` became `at_index`.
- `child` has no `run_once` or `Limits`: the XFA worker spawns a `Supervised` and makes one `call`. `serve_loop` returns whether a job ended the worker, so the script worker still exits at once when a script is stuck.
- `api.ts` throws a `CmdError` class whose `String(e)` is the message, so the 60 places that show `String(e)` are unchanged. Tile commands keep the raw `invoke` and their plain "cancelled". `open_doc` moved to `CmdError` so a password request has its code; `compare_files` still answers strings, so `needsPassword` keeps a wording fallback for errors without a code. Codes are given to the Word-tab refusal (`not_pdf`), the signed-file refusal (`signed`) and the open-paragraph refusal (`busy`). `ErrorCode` adds `other` for plain messages.
- `EditQueue.batch`'s step is generic as well, so `AgentHost.edit<C>` types flow through batches.
- Task 4, `tauri-specta`: **no-go**. The licence check passes (MIT, `cargo deny` clean in a scratch pilot), but rc.30 needs Tauri 2.13 (the app pins 2.11.6) and only the older rc.21 builds against it; the generated commands return `{ status, error }` results instead of throwing, unlike `api.ts` and `EditQueue`; channels come out typed `null`; and `u64` ids need a global number setting. Nothing was added to the workspace.

Checks, against the build before the plan: workspace fmt, clippy, tests (762 pass), `cargo deny check licenses`, lint and svelte-check pass; `cargo deny check sources` fails on `storytold/winprint.rs`, a git source that came with M26's print work and is not in `allow-git`. Worker tests: the huge script is ended in 183 ms (189 before), the slow one in 1.07 s (1.08), the test process grows 1 MB and 0 MB. `craft-check`, `sign-check`, `js-check` and `xfa-check` give the same verdicts; `export-check` gives the same rows, and fails before and after on the two Indic files' text share (`bn-report-nirmala` 31.4%, `hi-report-nirmala` 59.0%). `tests/close.ps1`, agent `forms.json` and UI `links.json` pass. `edits-bench core`, 3 rounds interleaved (old, new medians): `latin-text-2000p` first sharp 52.5, 47.5 ms, zoom p95 19.6, 18.8 ms, scrolled page p95 12.5, 11.7 ms; `vector-heavy-5p` (render workers) first sharp 279.0, 286.2 ms (old rounds 278 to 332), zoom p95 77.5, 72.1 ms, scrolled page p95 88.1, 82.8 ms, tile p50 16.7, 16.5 ms.

**Tech Stack:** Rust (`edits-edit`, `edits-core`, `edits-craft`, `src-tauri`), TypeScript (`ui/src/api.ts`, `agent-util.ts`, `agent.ts`, `agent-content.ts`, `agent-forms.ts`, `objedit.ts`, `App.svelte`).

**Spec:** `docs/superpowers/specs/2026-12-23-architecture-review.md` (Section K: *Smaller deepenings*; also Confirmed Defect `crates/edits-craft/src/script.rs:500-507`).

**Dependencies:**
- **Tasks 1 and 2** are independent of Plans 02–13 (Task 1 also subsumes or complements Plan 01's `script.rs:500-507` password fix).
- **Task 3 (Typed IPC)** depends on **Plan 03** (which introduces `CmdError` serialised as a string in `src-tauri/src/edit.rs` and `mutate`) and **Plan 04** (which unifies front-end `apply(tabId, answer)`). Run Task 3 after Plans 03 and 04 so `CmdError` is upgraded in one place rather than hand-migrating ~190 `.map_err(|e| e.to_string())` sites twice.
- **Task 4 (`tauri-specta` gate)** depends on Task 3 and is a strict go/no-go check before any codegen is adopted.

**Bench & Check Gates:**
- Worker integration tests (before and after Task 2):
  - `cargo test -p edits-craft --test script_worker`
  - `cargo test -p edits-craft --test xfa_worker`
  - `cargo test -p edits-core`
- Bench checks (before and after):
  - `edits-bench craft-check`
  - `edits-bench sign-check`
  - `edits-bench js-check`
  - `edits-bench xfa-check`
  - `edits-bench export-check`
- UI & agent checks (after Task 3):
  - `node scripts/agent-drive.mjs tests/agent/forms.json $env:TEMP\arch14-forms`
  - `node scripts/ui-drive.mjs target/release/edits.exe tests/ui/links.json $env:TEMP\arch14-links` (or standard corpus fixture)
  - `tests/close.ps1`
- Task 2 touches `edits-core/src/worker.rs` framing (no rendering/transfer algorithm change), so verify `edits-bench core` after Task 2 to confirm worker offload latency is unchanged.

## Global Constraints

- Behaviour preserved: wire protocol for render, script, and XFA workers stays little-endian `u32` length-prefixed frames; exact user-facing worker error messages (`"the script used too much memory"`, `"the script ran out of time"`, `"the form used too much memory to lay out"`, `"the form took too long to lay out"`) stay unchanged.
- No file passes 1,000 lines of production code because of this plan.
- No GPL/AGPL dependencies (PRD 10.1): `cargo deny check licenses bans sources` MUST pass; any generated-bindings crate failing licence or Rust 1.95 toolchain checks is rejected.
- No new `unsafe`.
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `npm run lint`, `npm run check` pass after every task.

## Review Focus

- **User-password form scripts work:** `Session::shown()` decrypts with `self.password()`, so `edits_craft::script::Scripts::new` reads document scripts, `/CO` calculation order, and open actions on user-password forms (Task 1 test `shown_decrypts_user_password_form_scripts`).
- **One framing + supervision implementation:** `edits-core/src/worker.rs`, `edits-craft/src/script_worker.rs`, and `edits-craft/src/xfa_worker.rs` share `edits_edit::wire`; `script_worker` and `xfa_worker` share `edits_craft::child`; `script_worker` and `xfa_worker` integration tests still pass with memory growth < 50 MB / 100 MB and bounded kill times (Task 2).
- **No duplicate `"id"` key and no `never` intersection:** `LinkChanged` (`WithId<String>`) serialises with a single `"id"` JSON field; `WithId<AnnotId>` serialises `{ status, pages, info, id }`; zero `as ItemsChanged` / `as ScriptChanged` casts remain in `ui/src/` (Task 3 tests `with_id_serialises_single_id_key`, `cmd_error_serialises_code_and_message`).
- **Licence and toolchain gate enforced:** `tauri-specta` is only adopted if `cargo deny check licenses bans sources` passes cleanly on Rust 1.95 without forcing `specta::Type` onto incompatible external crates (Task 4).

---

### Task 0: Branch and baseline verification

- [x] **Step 1:** Create branch `git switch -c arch-14-smaller-deepenings`.
- [x] **Step 2:** Run baseline worker tests and craft checks:
  - `cargo test -p edits-craft --test script_worker`
  - `cargo test -p edits-craft --test xfa_worker`
  - `cargo test -p edits-core`
  - `edits-bench craft-check`, `edits-bench sign-check`, `edits-bench js-check`, `edits-bench xfa-check`, `edits-bench export-check`.

---

### Task 1: `Session::shown()` and `Session::shown_bytes()`

**Files:**
- Modify: `crates/edits-edit/src/session.rs` (near `path()`/`base_source()`/`tail()` at lines 394-412)
- Modify: `crates/edits-craft/src/lib.rs` (lines 87-94 `open_session`)
- Modify: `crates/edits-craft/src/sign.rs` (lines 150-161 `signatures`, delete private `shown_bytes`)
- Modify: `crates/edits-craft/src/script.rs` (lines 130, 500-507: replace `shown_file` with `s.shown().ok()`; note `edits_edit::forms::read_form_scripts<S: Source>` at `crates/edits-edit/src/forms.rs:475` is already generic over `Source`, so `PdfFile<Layered>` plugs in directly!)
- Modify: `crates/edits-craft/src/export.rs` (lines 285-290, 331-337, 437-443: extract one internal `source_from_session` helper or `build_pages_from_pdf` so `build_pages` and `export_session` don't repeat `path + tail + password + title`)

**Interfaces:**
- Produces (`edits_edit::Session`):
  - `pub fn shown_bytes(&self) -> Result<Vec<u8>, EditError>` — reads `self.path` and appends `self.tail` when present (single copy of the file+tail concatenation).
  - `pub fn shown(&self) -> Result<PdfFile<Layered>, EditError>` — opens `Layered::new(self.base_source()?, self.tail().unwrap_or_default())` with `PdfFile::open_with_password(..., self.password().as_bytes())` (lazy, zero whole-file copy, always decrypted with the session's password).
- Consumes (`edits-craft`):
  - `lib.rs::open_session(session)`: `open_bytes(Arc::new(session.shown_bytes()?), session.password())`
  - `sign.rs::signatures(session)`: `signatures_of(Arc::new(session.shown_bytes()?), session.password())`
  - `script.rs`: `s.shown().ok().map(|f| read_form_scripts(&f)).unwrap_or_default()` (deletes `shown_file`).
  - `export.rs`: `build_pages` and `export_session` share `ExportSource` construction via one helper (while `build_pages_from_source` keeps taking `ExportSource<'_>` for `src-tauri/src/export.rs`'s lock-free `ExportSnapshot`).

- [x] **Step 1: Write failing tests**
  - In `crates/edits-edit/src/session.rs`: `shown_and_shown_bytes_include_unsaved_tail_and_decrypt_with_password` (saves a protected PDF with user password `"pw"`, adds an unsaved annotation, asserts `s.shown()` opens decrypted and sees the new annotation on page 0, and `s.shown_bytes()` equals disk bytes + tail).
  - In `crates/edits-craft/src/script.rs`: `shown_decrypts_user_password_form_scripts` (takes `edits_edit::fixtures::script_form_pdf()`, saves it protected with user password `"pw"`, reopens with `Session::open_with_password(_, "pw")`, calls `Scripts::new(&mut s, "locked.pdf")`, and verifies `js.open(&mut s)` fires the document open-action alert `"hi"` and `tax` uses the document-level JS function).
- [x] **Step 2:** Run `cargo test -p edits-edit shown_and_shown_bytes` and `cargo test -p edits-craft shown_decrypts_user_password_form_scripts` -> FAIL.
- [x] **Step 3:** Implement `Session::shown` and `Session::shown_bytes`, and replace all five copies in `edits-craft/src/{lib,sign,script,export}.rs`.
- [x] **Step 4:** Run `cargo test -p edits-edit` and `cargo test -p edits-craft` -> PASS.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check` and commit `"arch-14: add Session::shown and Session::shown_bytes"`.

---

### Task 2: Shared wire framing (`edits-edit::wire`) and supervised child (`edits-craft::child`)

**Files:**
- Create: `crates/edits-edit/src/wire.rs`
- Modify: `crates/edits-edit/src/lib.rs` (`pub mod wire;`)
- Modify: `crates/edits-core/src/worker.rs` (lines 66-94, 202-215: replace local `write_frame`, `read_frame`, `send_json`, `read_json`, and `Command` spawn setup with `edits_edit::wire::*`)
- Create: `crates/edits-craft/src/child.rs`
- Modify: `crates/edits-craft/src/lib.rs` (`mod child;`)
- Modify: `crates/edits-craft/src/script_worker.rs` (lines 270-385: replace `Worker`, `spawn_self`, `process_memory`, `send_json`, `read_json`, `serve` loop boilerplate with `crate::child` and `edits_edit::wire`)
- Modify: `crates/edits-craft/src/xfa_worker.rs` (lines 60-146: replace `in_worker` and `serve` boilerplate with `crate::child::run_once` and `crate::child::serve_once`)

**Interfaces:**
- Produces (`edits_edit::wire`):
  - `pub fn write_frame(w: &mut impl Write, body: &[u8]) -> io::Result<()>` (uses `u32::try_from(body.len())` to avoid silent truncation)
  - `pub fn read_frame(r: &mut impl Read, max_frame: usize) -> io::Result<Vec<u8>>`
  - `pub fn send_json(w: &mut impl Write, v: &impl Serialize) -> io::Result<()>`
  - `pub fn read_json<T: DeserializeOwned>(r: &mut impl Read, max_frame: usize) -> io::Result<T>`
  - `pub fn spawn_piped(exe: &Path, args: &[&str], env: &[(&str, &OsStr)]) -> io::Result<Child>` (sets piped stdin/stdout, null stderr, and `CREATE_NO_WINDOW` on Windows)
- Produces (`edits_craft::child`):
  - `pub(crate) struct Limits { pub memory: u64, pub poll: Duration, pub max_frame: usize }`
  - `pub(crate) enum Stop { Memory, Timeout, Stopped(String) }`
  - `pub(crate) struct Supervised<Res>` (spawns current exe with `arg` via `edits_edit::wire::spawn_piped`, runs a named reader thread calling `edits_edit::wire::read_json`, owns `sysinfo::System`, `pub fn call<Req: Serialize>(&mut self, req: &Req, timeout: Duration) -> Result<Res, Stop>`, kills and waits on `Drop`)
  - `pub(crate) fn run_once<Req: Serialize, Res: DeserializeOwned + Send + 'static>(arg: &str, req: &Req, limits: Limits, timeout: Duration) -> Result<Res, Stop>` (used by `xfa_worker::in_worker`)
  - `pub(crate) fn serve_loop<Req: DeserializeOwned, Res: Serialize>(max_frame: usize, mut handle: impl FnMut(Req) -> (Res, bool))` (runs `catch_unwind` around each job; exits on I/O error or when `handle` returns `stuck == true`, used by `script_worker::serve`)
  - `pub(crate) fn serve_once<Req: DeserializeOwned, Res: Serialize>(max_frame: usize, handle: impl FnOnce(Req) -> Res)` (used by `xfa_worker::serve`)
  - `pub(crate) fn process_memory(sys: &mut sysinfo::System, pid: u32) -> u64`

- [x] **Step 1: Write failing unit tests in `crates/edits-edit/src/wire.rs`**
  - `frame_round_trip_and_max_frame_rejection`: tests `write_frame`/`read_frame`, rejects frames exceeding `max_frame` with `ErrorKind::InvalidData`, rejects truncated EOF with `ErrorKind::UnexpectedEof`.
  - `json_round_trip_and_invalid_json_error`: tests `send_json`/`read_json` on a struct and rejects malformed JSON body with `ErrorKind::InvalidData`.
- [x] **Step 2:** Run `cargo test -p edits-edit wire` -> FAIL.
- [x] **Step 3:** Implement `crates/edits-edit/src/wire.rs` and migrate `crates/edits-core/src/worker.rs` to use it. Run `cargo test -p edits-edit` and `cargo test -p edits-core` -> PASS.
- [x] **Step 4:** Implement `crates/edits-craft/src/child.rs` and refactor `script_worker.rs` and `xfa_worker.rs` onto `crate::child`, preserving all public constants (`SCRIPT_WORKER_ARG`, `XFA_WORKER_ARG`, `MEMORY_LIMIT`, `TIME_LIMIT`), public functions (`serve_if_requested`, `ScriptEngine::run`, `convert`), and exact error strings.
- [x] **Step 5:** Run worker integration tests and full gate:
  - `cargo test -p edits-craft --test script_worker` -> PASS
  - `cargo test -p edits-craft --test xfa_worker` -> PASS
  - `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`
  - Verify `edits-bench core` shows no worker offload regression.
  - Commit `"arch-14: share wire framing and supervised-child worker module"`.

---

### Task 3: Typed IPC (`WithId<T>`, `AgentHost.edit<C extends Changed>`, `CmdError { code, message }`)

> **Prerequisite:** Plans 03 and 04 must be landed first so `CmdError` already exists as the unified Tauri error type in `src-tauri/src/edit.rs` and front-end refresh logic lives in one `apply(tabId, answer)` function.

**Files:**
- Modify: `src-tauri/src/edit.rs` (split `id: Option<AnnotId>` out of `Changed` into `pub struct WithId<T> { #[serde(flatten)] pub changed: Changed, pub id: T }`; update `annot_add`, `annot_move`, `annot_resize`, `annot_style` to return `Result<WithId<AnnotId>, CmdError>`; upgrade `CmdError` `Serialize` impl to `{ code: ErrorCode, message: String }`)
- Modify: `src-tauri/src/measure.rs` (`measure_add` returns `Result<WithId<AnnotId>, CmdError>`)
- Modify: `src-tauri/src/linkedit.rs` (replace `LinkChanged` struct with `pub type LinkChanged = crate::edit::WithId<String>;` — eliminates the duplicate JSON `"id"` key)
- Modify: `src-tauri/src/lib.rs` / `src-tauri/src/docx.rs` / `src-tauri/src/document.rs` / `src-tauri/src/sign.rs` (map `EngineError::PasswordRequired`, `EngineError::Cancelled`, `docx::NOT_PDF`, signed-file refusal, and busy-editing refusal to explicit `ErrorCode` variants)
- Modify: `ui/src/api.ts`:
  - Remove `id: number | null` from `Changed` (`api.ts:273-280`).
  - Export `export type WithId<T> = Changed & { id: T };`.
  - Update `linkSet` (`api.ts:105`) to `invoke<WithId<string>>(...)` and `annotAdd`/`annotMove`/`annotResize`/`annotStyle`/`measureAdd` to `invoke<WithId<number>>(...)`.
  - Export `ErrorCode`, `CmdError { code: ErrorCode; message: string }`, `isCmdError(e)`, `errCode(e)`, `errMessage(e)`.
  - Update `needsPassword(e)` (`api.ts:59`) to check `errCode(e) === "password_required" || errCode(e) === "wrong_password"` (with fallback to `errMessage(e).includes("needs a password")` for any command outside `CmdError`), and update `viaShm`/`viaIpc` (`api.ts:148, 204`) to check `errCode(e) === "cancelled" || String(e) === "cancelled"`.
- Modify: `ui/src/agent-util.ts` (`AgentHost.edit` and `AgentHost.batch` inner `edit` become generic `<C extends Changed>`)
- Modify: `ui/src/agent.ts` (`batch` inner host and `callHost` forward `<C extends Changed>` cleanly; `run` formats `CmdError` via `errMessage(e)`)
- Modify: `ui/src/App.svelte` (update `agentHost.edit` and `agentHost.batch` implementations to preserve generic `C extends Changed`, and format displayed errors with `errMessage(e)`)
- Modify: `ui/src/agent-content.ts` (line 390: remove `as ItemsChanged`), `ui/src/agent-forms.ts` (lines 98, 116: remove `as ScriptChanged`), `ui/src/objedit.ts` (lines 33, 348: use `WithId<string>`, remove `as Changed & { id?: string }`).

**Interfaces:**
- Produces (`src-tauri/src/edit.rs`):
  ```rust
  #[derive(Serialize)]
  pub struct Changed {
      pub status: Status,
      pub pages: Vec<u32>,
      pub info: Option<edits_core::DocInfo>,
      #[serde(skip_serializing_if = "Option::is_none")]
      pub layout: Option<LayoutView>,
      #[serde(default, skip_serializing_if = "is_false")]
      pub fields: bool,
      #[serde(default, skip_serializing_if = "is_false")]
      pub outline: bool,
  }

  #[derive(Serialize)]
  pub struct WithId<T> {
      #[serde(flatten)]
      pub changed: Changed,
      pub id: T,
  }

  // Upgrade Plan 03's `src-tauri/src/error.rs::CmdError` enum in place:
  // add `ErrorCode`, `CmdError::code(&self) -> ErrorCode`, and structured
  // `Serialize` emitting `{ code, message }` (do NOT redefine a second
  // `CmdError` struct in `edit.rs`).
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
  #[serde(rename_all = "snake_case")]
  pub enum ErrorCode {
      PasswordRequired,
      WrongPassword,
      Cancelled,
      NotPdf,
      Signed,
      Busy,
      NotFound,
      Invalid,
      Io,
      Internal,
  }
  ```
- Produces (`ui/src/api.ts` & `ui/src/agent-util.ts`):
  ```ts
  export type WithId<T> = Changed & { id: T };
  export interface CmdError { code: ErrorCode; message: string; }
  export interface AgentHost {
    edit<C extends Changed>(id: number, fn: (doc: number) => Promise<C>, gate?: Gate): Promise<C>;
    batch<T>(
      id: number,
      run: (edit: <C extends Changed>(fn: (doc: number) => Promise<C>) => Promise<C>) => Promise<T>,
      gate?: Gate,
    ): Promise<T>;
    // ...
  }
  ```

- [x] **Step 1: Write failing Rust serde tests in `src-tauri/src/edit.rs`**
  - `with_id_serialises_single_id_key`: serialises `WithId<String>` (`LinkChanged`) and `WithId<AnnotId>` to `serde_json::to_string`, asserts `"id"` occurs **exactly once** in the raw JSON string and parses to the expected string/number alongside `status`, `pages`, `info`.
  - `changed_has_no_id_field`: serialises `Changed` and asserts `serde_json::to_value` has no `"id"` key.
  - `cmd_error_serialises_code_and_message`: asserts `CmdError::from(EngineError::PasswordRequired)` serialises `{"code":"password_required","message":"the document needs a password"}` and `CmdError::from(EngineError::Cancelled)` serialises `{"code":"cancelled","message":"cancelled"}`.
- [x] **Step 2:** Run `cargo test -p edits with_id_serialises_single_id_key` -> FAIL.
- [x] **Step 3:** Implement the Rust changes in `src-tauri/src/{edit,measure,linkedit,lib,docx,document,sign}.rs`. Run `cargo test -p edits` -> PASS.
- [x] **Step 4:** Implement the TypeScript changes in `ui/src/{api,agent-util,agent,agent-content,agent-forms,objedit}.ts` and `ui/src/App.svelte`. Verify `Select-String -Path "ui/src/*.ts" -Pattern "as (ItemsChanged|ScriptChanged)|Changed & \{ id:"` returns zero matches.
- [x] **Step 5:** Run `npm run lint; npm run check; cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`. Run `node scripts/agent-drive.mjs tests/agent/forms.json $env:TEMP\arch14-forms` and `tests/ui/links.json`. Commit `"arch-14: type AgentHost.edit, split WithId<T>, and serialise CmdError as {code, message}"`.

---

### Task 4: Licence & toolchain gate for generated bindings (`tauri-specta`)

**Files:**
- Temporary evaluation only in `Cargo.toml` / `src-tauri/Cargo.toml` (reverted if any gate fails; documented in commit/PR notes either way).

**Gate Criteria (ALL must pass to adopt generated bindings; if ANY fails, abort and keep hand-written `ui/src/api.ts`):**
1. **Licence gate (PRD 10.1):** Adding `tauri-specta` + `specta` + `specta-typescript` passes `cargo deny check licenses bans sources` with zero GPL/AGPL or disallowed licences and zero new wildcard/git-source exceptions in `deny.toml`.
2. **Toolchain gate:** Compiles cleanly under workspace `rust-version = "1.95"`, `edition = "2024"`, and the pinned `tauri` v2 version with `cargo clippy --workspace --all-targets -- -D warnings`.
3. **Ergonomics & boundary gate:** Handles edits' real command shapes (`tauri::ipc::Channel<SearchEvent>`, `tauri::ipc::Response`, `tauri::Webview`, `#[serde(flatten)]` on `WithId<T>` / `ItemsChanged`, and external types from `edits-core` / `edits-edit`) cleanly without requiring invasive `specta::Type` derives on PdfCraft/WordCraft crates or adding >5 s to incremental rebuilds.

- [x] **Step 1:** Check current `tauri-specta` / `specta` crates compatible with workspace `tauri` v2 in a scratch check (no committed changes yet).
- [x] **Step 2:** Run `cargo deny check licenses bans sources`. If disallowed licences appear, record the exact crate/licence, revert `Cargo.toml`/`Cargo.lock`, and **STOP (No-Go)**.
- [x] **Step 3:** Pilot exporting 3 representative commands (`annot_add` returning `WithId<AnnotId>`, `link_set` returning `WithId<String>`, `items_set` returning `ItemsChanged` with `CmdError`) to a scratch `.ts` file; check `cargo clippy --workspace --all-targets -- -D warnings` and compare generated types against `ui/src/api.ts`.
- [x] **Step 4:** Record the Go/No-Go decision:
  - If **No-Go**: revert temporary Cargo changes so `git diff` is clean; hand-written `ui/src/api.ts` (hardened in Task 3) remains the contract.
  - If **Go**: commit only the verified pilot or file a scoped follow-up plan migrating command groups incrementally while keeping `cargo deny check licenses` green.

---

### Task 5: Final end-to-end verification

- [x] **Step 1:** Run all Task 0 checks and compare results:
  - `cargo test -p edits-craft --test script_worker`
  - `cargo test -p edits-craft --test xfa_worker`
  - `cargo test -p edits-core`
  - `edits-bench craft-check`
  - `edits-bench sign-check`
  - `edits-bench js-check`
  - `edits-bench xfa-check`
  - `edits-bench export-check`
  - `tests/close.ps1`
- [x] **Step 2:** Run full workspace gate:
  `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo deny check licenses; npm run lint; npm run check`.
