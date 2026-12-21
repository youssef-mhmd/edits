# M24 "Script": JavaScript in forms — design

Date: 2026-12-21. Milestone: docs/milestones.md, M24. Crates: `pdfcraft-js` (`../refs/pdfcraft/crates/js`, MIT OR Apache-2.0, boa 0.22) and the `af` module of `pdfcraft-forms` (already in the build through `pdfcraft-xfdf`), both at the rev the workspace pins (80acbd07).

## Intent

Real forms (tax returns, government and bank forms) carry JavaScript: totals that add themselves up, amounts shown as currency, dates checked as they are typed, ranges refused, buttons that clear or fill a section. In edits today these forms fill like plain ones: totals stay empty and anything can be typed anywhere. M24 makes them behave as they do in Acrobat, without ever letting a script hang or harm the app.

## Goals

- Field scripts run as Acrobat runs them:
  - Keystroke, as each key is typed (a number field refuses letters), and again on commit.
  - Validate on commit (leaving the field, Enter, Tab): a refused value goes back to what it was, with the script's message.
  - Calculate: after every committed change, every calculated field in the form's calculation order (/AcroForm /CO, then calculated fields not listed, in field order).
  - Format: the field shows the formatted text ("$1,234.50") while /V keeps the raw value ("1234.5"); the appearance written to the file shows the formatted text. Focusing the field shows the raw value.
- Acrobat's own functions (`AFNumber_*`, `AFPercent_*`, `AFDate_*`, `AFTime_*`, `AFSpecial_*`, `AFRange_Validate`, `AFSimple_Calculate`, simplified field notation) run natively with `pdfcraft_forms::af`; any other script runs in boa through `pdfcraft_js::session::ScriptSession`, one realm per document, with the document-level scripts (/Names /JavaScript) loaded first.
- Push buttons with a JavaScript action (/A or /AA /U) are clickable and run it. The document's open action (/OpenAction JavaScript) runs once when the form loads.
- What scripts ask for: `app.alert` is shown as a message dialog (non-blocking; scripts get the safe default answer); `resetForm` resets fields to their defaults (/DV); `print()` opens the print dialog; `pageNum = n` goes to the page; `setFocus` focuses the field. Everything else (URLs, mail, submit, opening files, templates, menus) is ignored.
- One commit and all the calculations it causes are one undo step (`begin_group`/`end_group`). Undo brings values and shown text back together.
- Scripts never hang the app: each run has a 1 s limit on the document's worker thread (`run_with_limit`; boa's loop and recursion limits too); a script that times out, loops or throws is stopped, the value stays as typed, and its error is shown once per document (a toast), never again for the same script.
- Settings: "Run form scripts" (on by default). Off: no script runs (Acrobat's own formats too), forms fill as today.
- A file with Windows' downloaded-from-internet mark (Zone.Identifier stream, ZoneId 3 or 4) asks first: a bar "This form has scripts. Run them?" with Run and Don't run; the answer lasts while the tab is open. Until answered, no script runs.
- Agents: `field_set` goes through the same path and answers with the fields calculations changed, the shown text, alerts and errors; `fields` gives `shown` when it differs from the value. New agent tool `field_button` (press a push button).
- Start-up unchanged: nothing script-related runs until the form's fields load (400 ms after open, as today), and the boa worker thread starts only on the first script of a document that has scripts. Exe size before and after noted.
- `edits-bench js-fixtures` and `js-check`; UI scenario `tests/ui/js.json`; agent scenario `tests/agent/js.json`. English and Arabic interface text. NOTICE credits `pdfcraft-js` and boa.

## Non-goals

- Script changes to field properties other than values (hidden, read-only, colours, captions, items, actions). Values only; the rest is ignored and listed for a later milestone.
- Answering `app.alert` / `app.response` while the script waits: scripts get the safe default answer.
- Mouse enter/exit, focus/blur, page open/close and will-save/will-print scripts; timers (`setTimeOut`, `setInterval`); XFA scripts (M25); a JavaScript console.
- Non-JavaScript actions on buttons (submit, reset-form and named actions) beyond what scripts ask for.
- Authoring or editing scripts.

## Anti-goals

- A script hanging, crashing or slowing the interface; a script reaching files, the network or the clipboard.
- Changing the file around the session: every value a script sets goes through `Session::set_field`.
- A value shown on screen that differs from what is saved, or from what Acrobat shows.
- Any cost to opening a file without scripts, or to `edits-bench core` and `app`.

## Constraints

- `pdfcraft-js` needs ICU 2.3 (boa pins `~2.3`); Cargo.lock goes from ICU 2.4 to 2.3 (`cargo update -p icu_normalizer --precise 2.3.0`, which takes `icu_properties` and `icu_segmenter` along). Checked: it resolves and builds. Typst, url/idna and WordCraft must still pass their checks.
- `cargo deny check licenses` passes (boa: MIT OR Unlicense; its dependencies checked).
- PRD 7 speed targets; `edits-bench core` and `app` before and after.
- Malformed files and hostile scripts never crash or hang: reading scripts is bounded; boa runs under the crate's `catch_unwind` on its own thread.

## Approaches

1. **Edits drives the events; `pdfcraft_forms::af` for Acrobat's functions, `pdfcraft-js` for the rest (chosen).** Edits' own form reader reads the scripts and the session applies every value; the PdfCraft crates only compute. Matches how PdfCraft's engine splits the work.
2. **`pdfcraft-js` alone, with Acrobat's functions written as a JavaScript prelude.** One path, but `AFNumber_Format` and the date functions would be written again in JavaScript, and every formatted field would pay for boa. Rejected.
3. **PdfCraft's `pdfcraft-forms` field model and its `Scripts` hook end to end.** Least new code, but it fills a `pdfcraft_cos` document, not edits' session: a second form model and the screen no longer the file. Ruled out by the M17 rule.

## Design

### Reading scripts (`crates/edits-edit/src/forms.rs`)

`Field` gains `scripts: FieldScripts { keystroke, format, validate, calculate: Option<String> }` (from the field's /AA /K /F /V /C, inherited along the tree as edits reads other attributes), `action: Option<String>` (push buttons: /A or the widget's /AA /U JavaScript) and `default: FieldValue` (/DV). Script text is decoded from strings and streams, at most 64 KB each. New `read_form_scripts(f) -> FormScripts { document: Vec<(String, String)>, open: Option<String>, order: Vec<Ref> }` reads /Names /JavaScript (name tree, bounded), /OpenAction JavaScript and /AcroForm /CO. Push buttons with an action become `FieldKind::Button` (other `Other` fields stay as they are).

### The session (`crates/edits-edit/src/session/fields.rs`)

`FieldEntry` gains `shown: Vec<Option<String>>` parallel to `versions` (serde default, so old recovery files load). `set_field_shown(id, value, shown)` sets both; `set_field` keeps working (shown None). The appearance writer draws `shown` when there is one. `FieldView` carries `shown`. `reset_fields(names)` sets each named field (all when empty) to its default.

### The runner (`crates/edits-craft/src/script.rs`)

`FormScripts` per document: the `ScriptSession` (created on first need), the read scripts, the reported errors (a set of (field, event)), and the date names. Functions, all on `&mut Session`:

- `keystroke(s, id, value, change, sel, will_commit) -> Keystroke { rc, value, change }` — native for `AF*_Keystroke`, else boa.
- `commit(s, id, value) -> Commit { ok, message, changed: Vec<(Ref, FieldValue, Option<String>)>, alerts, requests, errors }`: keystroke with will_commit, validate, then inside one undo group `set_field_shown` for the field, then calculations in order (native `af::calculate` for `AFSimple_Calculate` and notation, else boa with `event.name = "Calculate"`), each changed value set, then format for every changed field to get its shown text.
- `button(s, id)`, `open(s)` (document open action).
- Each boa run: `Job` with a fresh `FieldState` snapshot from `Session::fields()`, `run_with_limit(1 s)`; values from `Outcome::changed` applied through the session; `Outcome::error` and `doc_errors` reported once.

### The app (`src-tauri/src/scripts.rs`)

Per-document state beside the session: `allowed: Allowed { Yes, No, Ask }` from the setting and the file's zone. Commands: `form_scripts(doc) -> { has_scripts, ask }`, `form_scripts_allow(doc, yes)`, `field_keystroke`, `field_commit` (replaces `field_set` when scripts are allowed; `field_set` stays for plain fills), `field_button`, `form_open_scripts`. `form_fields` adds `shown`, `has_keystroke` and `button`. The setting goes to Rust with the others (`settings.scripts`).

### The front end (`ui/src/viewer.ts`, `ui/src/formscripts.ts`)

`formscripts.ts` (loaded with `import()` only when a document has scripts) handles keystrokes (send `field_keystroke` on each `beforeinput`; if refused, put the text and caret back), commit, buttons, and the effects: an alert dialog (`ScriptAlert.svelte`), reset, print, go to page, focus, and the error toast once. Text controls show `shown` when not focused. The ask bar sits over the page view like the other notice bars.

### Checks

- `edits-bench js-fixtures` (lopdf, as measure fixtures): `calc.pdf` (quantity × price per row, a sum, a custom JS tax line, a document-level function), `format.pdf` (currency, percent, date, phone, a range check), `bad.pdf` (an endless loop, a throwing script, a deep recursion, a huge string), `button.pdf` (a button that fills fields and one that resets), `internet.pdf` (copied with a Zone.Identifier).
- `edits-bench js-check`: values, shown text and the saved appearance (PDFium's page text), undo, the 1 s limit held (bad.pdf commits back in under 1.5 s, the error once), times per commit, and every corpus form with scripts in its own process (all calculations and formats run, no crash or hang).
- `tests/ui/js.json`, `tests/agent/js.json`, `tests/ui/design.json`.

## Left to the builder

Exact names, the dialog's look within the design values, how many date-name languages to pass (English and Arabic), and the per-commit time budget for a whole form's calculations (2 s suggested).
