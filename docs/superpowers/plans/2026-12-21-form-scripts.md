# M24 "Script": JavaScript in forms — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Form scripts (keystroke, validate, calculate, format, push buttons, document and open scripts) run in edits as in Acrobat, never hanging the app.

**Architecture:** Edits' own form reader reads the scripts; a runner in `edits-craft` computes each event: Acrobat's AF functions natively with `pdfcraft_forms::af`, everything else in boa through `pdfcraft_js::session::ScriptSession`. It works on a copy of the values and hands the session one batch of changes, applied as one undo step with one rebuild. The front end loads its script code only for documents with scripts.

**Tech Stack:** Rust (edits-edit, edits-craft, src-tauri, edits-bench), `pdfcraft-js` 0.23.1 (boa 0.22), `pdfcraft-forms` `af`, TypeScript/Svelte 5.

**Spec:** docs/superpowers/specs/2026-12-21-form-scripts-design.md

## Global Constraints

- Both crates come from `https://github.com/storytold/pdfcraft` at rev `80acbd07015bf99c396e170c260bbf323f1605fe` (workspace dependencies, never copied).
- Cargo.lock: ICU 2.4 → 2.3 via `cargo update -p icu_normalizer@2.4.0 --precise 2.3.0`; nothing else in the lock changes except the added crates.
- Every value a script sets goes through `Session`; one commit plus its calculations is one undo step.
- 1 s limit for each boa run (`run_with_limit`); 2 s for a whole commit's calculations, after which the rest are skipped and reported once.
- Errors are reported once per (field, event) per document.
- With scripts not allowed (setting off, internet file not yet answered or refused), no script runs, Acrobat's own formats included.
- Interface text in English and Arabic (`ui/src/i18n.svelte.ts`); no hard-coded colours; never edit `icons.ts` by hand.
- Files written from scripts with `newline=''`; fmt, clippy `-D warnings`, `cargo test --workspace`, `npm run lint`, `npm run check`, `cargo deny check licenses` pass.
- `edits-bench core` and `app` before and after; exe size before (103,386,112 bytes at M23) and after.

## Review Focus

- A field whose calculation reads itself or forms a loop: calculations run once each in order per commit, never repeat; test `calculations_run_once_each`.
- A script that loops forever or recurses deeply: the commit comes back within 1.5 s with the value as typed and one error; test `endless_script_is_stopped_once` and js-check's `bad.pdf`.
- Undo after a commit that changed calculated fields brings every value and shown text back in one step; test `commit_is_one_undo_step`.
- A date or number typed in a form the reader's own way ("1,234.5", "12/31/2026") is accepted as Acrobat accepts it, and something not a number is refused with the field's message; tests in Task 3.
- A malformed script (unbalanced braces, binary junk, 10 MB stream) never panics: it is that script's error; test `junk_scripts_are_errors` and the corpus run.

---

### Task 1: Dependencies

**Files:**
- Modify: `Cargo.toml`, `Cargo.lock`, `crates/edits-craft/Cargo.toml`, `NOTICE`

- [ ] **Step 1:** Build the release exe on main (`npx tauri build --no-bundle`) and run `edits-bench core` and `edits-bench app` (5 runs) as the base; note the numbers in the scratchpad.
- [ ] **Step 2:** Add `pdfcraft-js` and `pdfcraft-forms` to `[workspace.dependencies]` beside `pdfcraft-measure`, and `{ workspace = true }` to `crates/edits-craft/Cargo.toml`.
- [ ] **Step 3:** `cargo update -p icu_normalizer@2.4.0 --precise 2.3.0`; expect icu_normalizer, icu_properties and icu_segmenter (with their data crates) at 2.3.0.
- [ ] **Step 4:** `cargo deny check licenses` passes; `cargo build --workspace` passes.
- [ ] **Step 5:** NOTICE credits `pdfcraft-js` (MIT OR Apache-2.0) and boa (MIT OR Unlicense).
- [ ] **Step 6:** Commit "M24: pdfcraft-js and pdfcraft-forms; ICU 2.3 for boa".

### Task 2: Reading scripts (`crates/edits-edit/src/forms.rs`)

**Interfaces — Produces:**
- `pub struct FieldScripts { pub keystroke: Option<String>, pub format: Option<String>, pub validate: Option<String>, pub calculate: Option<String> }` (Default, Serialize, Deserialize, Clone, PartialEq, Debug); `FieldScripts::is_empty(&self) -> bool`.
- `Field` gains `pub scripts: FieldScripts` (`#[serde(default)]`), `pub action: Option<String>` (`#[serde(default)]`, push buttons' JavaScript), `pub default: FieldValue` (`#[serde(default = ...)]` empty text).
- `FieldKind::Button` (serialised `"button"`): a push button (`Btn` with the PUSH flag). Other push-button handling stays (not fillable).
- `pub struct FormScripts { pub document: Vec<(String, String)>, pub open: Option<String>, pub order: Vec<Ref> }` and `pub fn read_form_scripts<S: Source>(f: &PdfFile<S>) -> FormScripts` (never fails: what it cannot read is left out).
- `pub fn has_scripts(fields: &[Field], form: &FormScripts) -> bool`.

- [ ] **Step 1: Failing tests** in the forms test module, on a new `script_form_pdf()` built like `form_pdf()`: fields `qty` (/AA /K and /F `AFNumber_*(0,...)`), `price` (/AA /F as a stream), `total` (/AA /C `AFSimple_Calculate("SUM", new Array("qty","price"))`, inheriting /AA /V from its parent), a push button `go` with `/A << /S /JavaScript /JS (this.getField("qty").value = 1;) >>`, catalog `/Names << /JavaScript << /Names [(lib) << /S /JavaScript /JS (function twice(x){return 2*x;}) >>] >> >>`, `/OpenAction << /S /JavaScript /JS (app.alert("hi");) >>`, `/AcroForm /CO [total]`. Tests:
  - `scripts_are_read`: `qty.scripts.keystroke` starts with `AFNumber_Keystroke`; `price.scripts.format` is the stream's text; `total.scripts.calculate` contains `AFSimple_Calculate`.
  - `button_action_is_read`: `go.kind == FieldKind::Button`, `go.action == Some("this.getField(\"qty\").value = 1;")`.
  - `form_scripts_are_read`: `document == [("lib", "function twice...")]`, `open == Some("app.alert(\"hi\");")`, `order == [total.obj]`.
  - `defaults_are_read`: a field with `/DV (5)` has `default == FieldValue::Text("5")`.
  - `junk_scripts_are_errors`: /JS as a number, a name, a 10 MB stream and a looping /Next chain read as no script (stream text over 64 KB is dropped), never a panic.
- [ ] **Step 2:** `cargo test -p edits-edit forms` fails (no `scripts`).
- [ ] **Step 3:** Implement. Scripts are JavaScript actions only (`/S /JavaScript`); /JS a string (`decode_text`) or a stream (decoded); 64 KB cap; /AA inherited along the tree like `DA` (field /AA, then the first widget's /AA for /K /F /V /C when the field has none). Name tree read to depth 16, at most 1,000 entries. `/CO` entries resolved to field refs. Update the `match` arms in `check.rs` (bench) and `edits-craft/src/xfdf.rs` that skip `FieldKind::Other` to skip `Button` too.
- [ ] **Step 4:** `cargo test -p edits-edit` passes; `cargo test -p edits-craft` passes.
- [ ] **Step 5:** Commit.

### Task 3: Shown text and batches in the session (`crates/edits-edit/src/session/fields.rs`)

**Interfaces — Produces:**
- `FieldEntry` gains `#[serde(default)] pub shown: Vec<Option<String>>` (same length as `versions` once touched; missing entries mean None).
- `FieldView` gains `pub shown: Option<String>`.
- `pub struct FieldSet { pub id: Ref, pub value: FieldValue, pub shown: Option<String> }`.
- `Session::set_fields(&mut self, sets: Vec<FieldSet>) -> Result<Vec<u32>, EditError>`: normalises each (read-only fields are allowed here: calculated totals are usually read-only), pushes one `Command::Field` per changed field inside one group, rebuilds once, returns pages.
- `Session::set_field` stays (it calls `set_fields` with `shown: None`, but keeps refusing read-only fields).
- `Session::reset_fields(&mut self, names: &[String]) -> Result<Vec<u32>, EditError>`: every named field (exact name or a dotted descendant; all when empty) back to its `default`, one step.
- The appearance writer draws `shown` when Some, else the value as today.

- [ ] **Step 1: Failing tests** (session tests, on `script_form_pdf()`):
  - `shown_text_is_drawn_and_kept`: `set_fields([qty → Text("1234.5"), shown "1,234.50"])`; `fields()` gives `shown == Some("1,234.50")`, value `"1234.5"`; the update's appearance stream for qty contains the shaped glyphs of "1,234.50" (check through `edits_text` the same way the existing appearance test does) and /V is `(1234.5)`.
  - `commit_is_one_undo_step`: `set_fields` of three fields then one `undo()` brings all three values and shown texts back.
  - `read_only_fields_take_calculated_values`: `set_fields` on a read-only field succeeds; `set_field` on it still errs.
  - `reset_goes_to_defaults`: `reset_fields(&[])` puts every field at its `/DV` (or empty), one undo step.
  - `old_recovery_loads`: a recovery JSON without `shown` loads.
- [ ] **Step 2:** `cargo test -p edits-edit fields` fails.
- [ ] **Step 3:** Implement as above. `Command::Field { obj, from, to }` already moves `cur`; `shown` follows `cur`.
- [ ] **Step 4:** `cargo test -p edits-edit` passes.
- [ ] **Step 5:** Commit.

### Task 4: The runner (`crates/edits-craft/src/script.rs`)

**Interfaces — Consumes:** Task 2's `Field`, `FieldScripts`, `FormScripts`, `read_form_scripts`; Task 3's `FieldSet`, `set_fields`, `reset_fields`, `fields()`.

**Produces:**
- `pub struct FormScripts` → named `Scripts` here to avoid a clash: `pub struct Scripts { … }` with `pub fn new(session: &mut Session, file_name: &str) -> Result<Option<Scripts>, String>` (None when the document has no scripts; nothing started).
- `pub struct Keystroke { pub rc: bool, pub value: String, pub message: Option<String> }`
- `pub struct Effects { pub alerts: Vec<String>, pub requests: Vec<Request>, pub errors: Vec<String> }` with `pub enum Request { Reset(Vec<String>), Print, GoToPage(u32), Focus(String) }` (Serialize, tag `"type"`).
- `pub struct Commit { pub ok: bool, pub message: Option<String>, pub pages: Vec<u32>, pub changed: Vec<(Ref, FieldValue, Option<String>)>, pub effects: Effects }`.
- `Scripts::keystroke(&mut self, s: &mut Session, id: Ref, value: &str, change: &str, sel: (usize, usize), will_commit: bool) -> Keystroke`.
- `Scripts::commit(&mut self, s: &mut Session, id: Ref, value: FieldValue) -> Result<Commit, String>`.
- `Scripts::button(&mut self, s: &mut Session, id: Ref) -> Result<Commit, String>`.
- `Scripts::open(&mut self, s: &mut Session) -> Result<Commit, String>` (runs `/OpenAction` once; later calls do nothing).
- `Scripts::shown(&mut self, s: &mut Session) -> Vec<(Ref, String)>`: the Format result for every field with a format script whose shown text the session doesn't hold yet (the base file's values on open), not written to the file.

Rules:
- Native first: `pdfcraft_forms::af::{parse_format, parse_validate, parse_calculate}` (and `parse_date_keystroke` / keystroke forms) recognise the script; `af::keystroke`, `af::format_value`, `af::validate`, `af::calculate` run it. Anything unrecognised goes to boa.
- boa: one `pdfcraft_js::session::ScriptSession` per `Scripts`, created on the first boa run; each `Job` carries the document scripts (`FormScripts::document` sources), a `FieldState` snapshot made from `Session::fields()` plus the working copy of this commit's values, `DocInfo { file_name, num_pages, … }`, and `calculations` empty. `run_with_limit(job, &[], 1 s)`. `Outcome::changed` values go into the working copy; `formatted` names get a Format run.
- Commit order: keystroke (will_commit) → validate → working copy gets the value → each field in calculation order (CO, then the other calculated fields in field order) with a calculate script runs once, its result into the working copy when different → Format for the committed field and every field the commit changed → `begin_group`, `set_fields(all changes)`, apply `Reset` requests with `reset_fields`, `end_group(true)`. A refused keystroke or validate returns `ok: false` with the message (the alert's text when there is one, else "The value does not fit this field's format.") and changes nothing.
- Errors: `Outcome::error` and `doc_errors` (and a timed out run) go to `effects.errors` the first time for each (field name, event); a timed-out or refused run leaves the working copy as it was.
- Alerts: `Outcome::alerts` texts into `effects.alerts` (at most 5 per commit). Requests: `Reset`, `Print`, `GoToPage`, `Focus`/`FocusField`; the rest dropped.
- Date names: English by default; `Scripts::set_arabic_dates(bool)` is not needed (left out: YAGNI).

- [ ] **Step 1: Failing tests** in `script.rs` on a fixture built with edits-edit's builder pattern (a local `pdf(objs)` helper, fields as in Task 2 plus `tax` with custom JS calc `event.value = twice(this.getField("total").value) / 10;`, `when` with `AFDate_FormatEx("mm/dd/yyyy")`, `pct` with `AFRange_Validate(true, 0, true, 100)`, `loop` with keystroke `while(true){}`, `boom` with validate `throw new Error("boom")`):
  - `number_keystroke_refuses_letters`: keystroke on qty with change "a" → `rc == false`; change "5" → true.
  - `commit_calculates_and_formats`: commit qty "2", price "1234.5" → total value "1236.5", shown "1,236.50" (the format in the fixture), tax "247.3" (document-level `twice` used) — all in `fields()`.
  - `calculations_run_once_each`: a calc script that increments a counter field records 1 after one commit.
  - `range_validation_refuses`: commit pct "150" → `ok == false`, message mentions 0 and 100 (the AF message), value unchanged.
  - `dates_format_as_acrobat`: commit when "2026-12-31"→ shown "12/31/2026"; "not a date" → refused.
  - `endless_script_is_stopped_once`: commit loop "x" returns within 1.5 s, value "x" kept, one error; a second commit gives no new error.
  - `throwing_script_reports_once`: same for boom.
  - `button_sets_fields_and_resets`: button go → qty "1"; a reset button → every field at its default; each one undo step.
  - `no_scripts_means_none`: `Scripts::new` on `form_pdf()` gives `Ok(None)` and starts no thread.
- [ ] **Step 2:** `cargo test -p edits-craft script` fails.
- [ ] **Step 3:** Implement `script.rs`; `pub mod script;` in `lib.rs`.
- [ ] **Step 4:** `cargo test -p edits-craft` passes; clippy clean.
- [ ] **Step 5:** Commit.

### Task 5: App commands (`src-tauri/src/scripts.rs`)

**Interfaces — Consumes:** Task 4. **Produces** (registered in `lib.rs`):
- State `ScriptState`: `Mutex<HashMap<DocId, DocScripts>>`, `DocScripts { allowed: Option<bool>, scripts: Option<edits_craft::script::Scripts>, read: bool }`; dropped when the document closes (where the other per-document states are dropped).
- `form_scripts(doc) -> { has_scripts: bool, internet: bool }`: reads scripts once; `internet` from `<path>:Zone.Identifier` (`ZoneId=3` or `4`).
- `form_scripts_allow(doc, yes: bool) -> Changed`: sets `allowed`; with yes runs `open` and gives its effects (`ScriptChanged`).
- `field_keystroke(doc, id, value, change, sel_start, sel_end, will_commit) -> Keystroke` (allowed false or no scripts → `rc: true`, value unchanged).
- `field_commit(doc, id, value) -> ScriptChanged { changed: Changed, ok, message, effects, shown: Vec<((u32,u16), String)> }`; not allowed → plain `set_field`.
- `field_button(doc, id) -> ScriptChanged`.
- `form_fields` gives `shown` (session's, else `Scripts::shown` when allowed) and `button` fields (kind `button`).

- [ ] **Step 1:** Write `scripts.rs` with the commands above, through `with_session` (the scripts state locked inside the closure, never across an await).
- [ ] **Step 2:** `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test -p edits` pass.
- [ ] **Step 3:** Commit.

### Task 6: Front end

**Files:** Create `ui/src/formscripts.ts`, `ui/src/ScriptAlert.svelte`. Modify `ui/src/api.ts`, `ui/src/viewer.ts`, `ui/src/App.svelte`, `ui/src/SettingsDialog.svelte`, `ui/src/recent.ts` (setting `scripts`, default true), `ui/src/i18n.svelte.ts`, `ui/src/app.css`.

**Interfaces — Consumes:** Task 5's commands (wrappers in `api.ts`: `formScripts`, `formScriptsAllow`, `fieldKeystroke`, `fieldCommit`, `fieldButton`). `FormField` gains `shown?: string | null`, kind `"button"`, `action?: string | null` (only its presence is used).

- [ ] **Step 1:** `viewer.ts`: after fields load, if any has scripts or `formScripts(doc).has_scripts`, `import("./formscripts")` and hand it the viewer (`ScriptHost`: `editor`, `doc`, `goTo(page)`, `focusField`, `reloadFields`, `print`, `notify(text, kind)`, `alert(text)`, `ask(): Promise<boolean>`). Text controls show `shown ?? value` when not focused and the value on focus. Push buttons with an action get a transparent `.fbutton` button over the widget (hover rule in `app.css`).
- [ ] **Step 2:** `formscripts.ts`: decides `allowed` (setting off → `formScriptsAllow(false)`; internet → `host.ask()`; else true), sends keystrokes on `beforeinput` for fields with a keystroke script (refused → previous text and caret restored), commits on change through `fieldCommit` (refused → the field gets its old text back and the message as a toast), buttons through `fieldButton`, and applies effects: alerts (one `ScriptAlert` dialog at a time, queued), reset (fields reload), print (the existing print dialog), go to page, focus, errors as one toast each.
- [ ] **Step 3:** Ask bar in App.svelte over the page view: "This form has scripts. Run them?" — Run / Don't run (`scripts.ask`, `scripts.run`, `scripts.dontRun`); Settings switch "Run form scripts" (`set.scriptsTitle`, `set.scripts`); toasts `scripts.error` ("A script in this form failed: {msg}"), `scripts.refused`. All keys in English and Arabic.
- [ ] **Step 4:** `npm run lint` and `npm run check` pass.
- [ ] **Step 5:** Commit.

### Task 7: Agents

**Files:** Modify `ui/src/agent-forms.ts`, `src-tauri/src/agent/tools.rs`, `src-tauri/src/agent/direct.rs` (fields listing gives `shown` when it differs from the value), `ui/src/agent.ts` (BATCHABLE gets `field_button`). Create `tests/agent/js.json`.

- [ ] **Step 1:** `field_set` uses `fieldCommit`: answers `{field, value, shown, ok, message, changed: [{field, value, shown}], alerts, errors, …status}`; a refused value is an `AgentError` with the message. New tool `field_button` (Front, `[TAB, field]`, "Presses a form's push button, running its script.") under 200 chars.
- [ ] **Step 2:** `tests/agent/js.json` on `corpus/files/js/calc.pdf`: fields lists `total` with no value; `field_set` qty 2, price 1234.5 → `changed` has total "1236.5" shown "1,236.50"; pct 150 refused; `field_button` reset → qty empty; undo; save copy and reopen silently: total's /V is "1236.5".
- [ ] **Step 3:** `cargo test -p edits` (catalog tests) and the scenario pass.
- [ ] **Step 4:** Commit.

### Task 8: Bench (`crates/edits-bench/src/js_check.rs`)

- [ ] **Step 1:** `js-fixtures [DIR]` writes, with lopdf, to `corpus/files/js`: `calc.pdf`, `format.pdf`, `bad.pdf` (endless loop, throw, recursion 100,000 deep, a 50 MB string build, a syntax error), `button.pdf`, and `internet.pdf` (a copy of calc.pdf with a `Zone.Identifier` stream `[ZoneTransfer]\r\nZoneId=3`).
- [ ] **Step 2:** `js-check [DIR [CORPUS]]`: on the fixtures, the values and shown texts of Task 4's tests through `Scripts`; saved appearances read back by PDFium page text (`1,236.50` on the page); each bad script's commit under 1.5 s and its error once; median and worst commit times; then every corpus PDF with scripts in its own process (`run_child(["js-file", f])`: open, `Scripts::shown`, commit every text field with its own value, run all calculations; 30 s cap), counting ran, refused cleanly, crashed, hung.
- [ ] **Step 3:** Run `js-fixtures` then `js-check`; PASS with 0 crashed and 0 hung.
- [ ] **Step 4:** Commit.

### Task 9: UI scenario, docs and the checks

- [ ] **Step 1:** `tests/ui/js.json` on `corpus/files/js/calc.pdf`: type "2" in qty and "1234.5" in price (Tab), total shows "1,236.50"; type "a" in qty → refused (value stays "2"); pct 150 → toast, value back; reset button clears; Ctrl+Z restores; Settings switch off → a new commit leaves total alone. Also `internet.pdf`: the ask bar shows, Don't run → total stays empty. Run with the UI driver; it passes. `tests/ui/design.json` passes (no control without hover).
- [ ] **Step 2:** Docs: tick M24's boxes in docs/milestones.md with notes and numbers; CLAUDE.md gains a "Form scripts (M24)" architecture note; NOTICE done in Task 1.
- [ ] **Step 3:** Full checks: fmt, clippy, `cargo test --workspace`, `cargo deny check licenses`, npm lint and check, `docx-check` (ICU change), `forms-check`, `xfdf-check`, `damage-check`, agent-fuzz, the forms UI and agent scenarios.
- [ ] **Step 4:** Release build; exe size; `edits-bench core` and `app` (5 runs) against Task 1's base: no regression.
- [ ] **Step 5:** Commit.
