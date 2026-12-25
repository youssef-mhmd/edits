# Architecture review (2026-12-23): what to change and why

This is the spec for the architecture plans `docs/superpowers/plans/2026-12-23-arch-*.md`. It came from a whole-codebase review: five read-only explorers, one per region, then a check of the most serious claims by reading the code. The visual report was `architecture-review-20261223-2215.html` in the temp folder; this file is what lasts.

Words used as in that review: a **module** is anything with an interface and an implementation; it is **deep** when a small interface hides a lot, **shallow** when the interface is nearly the implementation. A **seam** is where one module meets another; an **adapter** sits on a seam. **Locality** is a fix landing in one place; **leverage** is one interface serving many callers.

## Rules every plan keeps

- Behaviour is kept unless this spec names a defect to fix. Output files stay byte for byte the same where a plan says "byte-identical".
- CLAUDE.md rules hold: speed first (`edits-bench core` and `edits-bench app` before and after anything that touches rendering, transfer, the viewer or the engine, numbers reported); no GPL/AGPL (`cargo deny check licenses`); Arabic never written unshaped, text in logical order; malformed PDFs never crash or hang; `unsafe` only where it is today.
- Each plan names the bench checks that gate it, run before and after, with the same results unless the plan says why they change.
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `npm run lint`, `npm run check` pass after every task.
- No file passes 1,000 lines of production code because of a plan (tests aside); files already past it shrink or stay.
- Plans are independent where they can be. Where one needs another first, its header says so.

## Confirmed defects (plan 01)

| Where | Defect | Expected |
|---|---|---|
| `crates/edits-edit/src/session/redact.rs:68-85` | Applying redactions to a new path first saves the unredacted file there (`self.save(target)?`); if anything after fails, an unredacted file stays under the redacted name. | Nothing is written to the target until the redacted file is complete; a failure leaves the target as it was. |
| `crates/edits-craft/src/print.rs:78` | `PrintOptions::default().per_sheet` is 2; the dialog (`PrintDialog.svelte`), the agent handler (`agent-document.ts:104`) and the schema text (`tools.rs:947`) say 4. | One default, 4. |
| `src-tauri/src/agent/direct.rs:272-275` vs `ui/src/agentfind.ts:7-9` | `find` is lower-cased and space-collapsed in Rust without NFC; TS applies NFC. The two say they "do the same". | Both apply NFC, lower case, one space, trimmed. |
| `ui/src/App.svelte` `applyRedactions` (about 2509-2548) | After applying redactions the ribbon reloads annotations but not form fields (redaction removes fields) nor the Audit panel. The agent path reloads fields and the outline. | Fields, outline and the Audit panel are refreshed, as after the agent's rewrite. |
| `crates/edits-edit/src/session/clean.rs:376-391`, `session.rs` `set_document_language`, `set_display_doc_title`, `session/fields.rs` setters | They push a `Command`, then `self.rebuild()?`; a failed rebuild leaves the step on the undo stack. `add`/`remove` roll back (`rolled_back`). | A failed rebuild leaves status and undo as before the call. |
| `crates/edits-craft/src/script.rs:500-507` | `shown_file` opens the shown bytes with `PdfFile::open`, no password: on a user-password form, document scripts, /CO order and the open action come back empty. | Opened with the session's password. |
| `src-tauri/src/agent/host.rs:596-602` (reported) | `close_silent` does not tell `ScriptState`, so its entry stays until exit. | Every per-document store forgets a closed silent document. |
| `crates/edits-core/src/engine.rs:740-757` (reported) | `set_overlay_text` reopens, then clears cached page text in a second job; a job queued between reads stale text. | One job does both. |
| `crates/edits-bench/src/check.rs:75-108` (reported) | `run_child` reads the child's pipes only after it exits; a child that fills a pipe blocks and is reported HANG. 5 of 9 callers ignore a child's WRONG line. | Pipes drained while the child runs; WRONG always fails. |
| `crates/edits-bench/src/content_check.rs:288` (reported) | The check's own `is_mark` counts U+06DD, U+06DE, U+06E5, U+06E6, U+06E9 as marks; the content model does not. | The check uses the content model's definition (plan 08). |
| `src-tauri/src/edit.rs:28, 383` | One `Mutex<HashMap<DocId, Slot>>` for all sessions, held through whole-file rewrites and PDFium round trips: compressing one tab blocks typing and agent reads in every other. | A lock per document (plan 03). |

## Structural changes

### A. One change seam from Session to screen (plans 02, 03, 04)

Today every Session mutator writes its own push, rebuild and rollback (some none); effects travel as `layout_changed` (set at 12 sites) and `redraw`, drained by hand with `take_layout_changed`/`take_redraw` (`src-tauri/src/edit.rs:410-424`). The Tauri layer has 74 `with_session` sites, 43 `changed(...)` calls and about 190 `.map_err(|e| e.to_string())`. The front end assigns `editQueue` in 10 places and decides what to refresh at 48 call sites; the copies have drifted (see defects).

Decision:
- Session: `commit(Command) -> Result<Effect, EditError>` pushes, rebuilds and, on failure, undoes the command and pops the step. `Effect { pages: Vec<u32>, redraw: Vec<u32>, layout: bool }` replaces the flags. `Versioned<T> { all: Vec<Arc<T>>, at: Option<usize> }` replaces the three hand-written versioned values (outline, properties, catalog meta) and their three `Command` variants with one.
- Tauri: sessions in `HashMap<DocId, Arc<Mutex<Slot>>>` (map lock only to clone the `Arc`); `mutate(app, doc, |s| …) -> Result<Changed, CmdError>` for the "one Session call, then show" shape; `CmdError` with `From<EditError>` and `From<EngineError>` serialised as today's string (the front end sees no change).
- Front end: one per-tab queue `run(tabId, fn, opts)` and one `apply(tabId, answer)` that refreshes from the answer (status, info, pages, and flags for rewritten, fields, outline).

### B. One rewrite-save pipeline (plan 05)

Protect, redact, clean, compress (and the page rewrite `write_whole*`) each repeat: drop the live block, rebuild, save first if dirty, rewrite, temp file and rename, reopen. Six copies of the reopen, five of temp-and-rename (`session.rs:944-956, 1037-1056`, `pages.rs:692-705`, `compress.rs:270-288`, `src-tauri/edit.rs:53-55`), six of the Tauri save epilogue (`document.rs` ×4, `save_doc`, `sign.rs`).

Decision: `Session::rewrite_to(target, Rewrite) -> Result<Rewritten, EditError>` builds `Layered(base, tail)` once, applies the feature's filter or object pass on it (redaction runs on the layered file; `redact_objects` is generic over `Source`), runs one `copy::rewrite_with`, writes atomically through one helper, and reopens. No intermediate save. The four features become option builders. Tauri gets one `rewrite_save` adapter for the epilogue.

### C. Page layers (plan 06)

Seven per-slot features (items, text, objects, links, groups, scale, ocr/decor) each add a `*_lists` field on Session, a field on `Recovery` and lines in `open`/`recovery`/`restore`, a field on `PageSlot`, lines in `identity`/`is_identity`, the write gate and a write step in `objects_for` (380 lines, `pages.rs:717-1097`). Five copies wrap new content in `q … Q` and merge resources (`pages.rs:1104-1162`, `items.rs:621-640`, `flatten.rs:88-106`, `redact.rs:281-287, 501-513`), relying unstated on `page_dict` having run.

Decision: `PageWriter` over a page dict normalised by `page_dict` (one `q`/`Q` per page, resources merged once); `Layers` on the slot with one `is_empty`; a `LayerStore` of `Versioned` lists serialised as one recovery value (with a shim reading today's recovery JSON); the setter idiom ("push list, clone order, set index, `set_order`") as one generic `set_layer`. `objects_for` split into page planning, annotation writing and a `CatalogPatch`.

### D. The paragraph setter (plan 07)

The own path (`textedit/breaks.rs:288-390`) and the installed path (`session/text.rs:1184-1250`) implement the same placement policy separately and have drifted (only the installed path asks `reach` whether a one-line block may grow). Fallback pieces travel as `%EditsPiece N` comment lines inside operator strings, parsed twice (`textedit/write.rs`), and the page writer (`session/text.rs:1431-1521`) and the live snippet (`session/live.rs:298-306`) repeat the compose steps. Set lines forget the text range they came from, so `caret::find`, `match_at` and `empty_line_at` search for it again. `SetBlock::own: Option<Arc<OwnFont>>` and `SetLines::Own` must agree by convention; `block_ops` has a silent empty arm. Agent layout reports build a `SnippetBase` (copying fonts into PDF bytes) through `live_of`.

Decision, in order: a typed `Chunk { Ops(String) | Piece(Block) }` list composed by one `write_text` (byte-identical output); `SetLines::Own { main, lines }`; a `PageText` per page shared by the writer, the live editor and reports, with `SnippetBase` built only for `live_set`; lines carry `range: Range<usize>`; one `plan` step with two `Measure` adapters; then `session/text.rs` split into `textedit/model.rs`, `textedit/set.rs` and `session/content_write.rs`.

### E. One Unicode script module (plan 08)

`is_mark` exists 7 times with 3 code-point sets (`edits-core/src/reading.rs:43`, `edits-edit/src/content/layout.rs:179`, `session/ocr.rs:60-79`, `session/scan.rs:68`, `edits-bench/src/content_check.rs:288`, `scripts_check.rs:97`, `edits-core/src/text.rs:153`); `is_rtl` 4 times; the bidi visual-to-logical step 3 times (`reading.rs:326-362`, `layout.rs:310-345`, `textedit/fonts/forms.rs:606`); tatweel 4 times; presentation-form folding twice with different results for U+FBAC/U+FBAD.

Decision: `edits_text::script` (edits-text is the bottom of the crate graph) with `is_mark(c, MarkSet)` where `MarkSet::{All, NoIndic}` names the one intended difference (`reading.rs` leaves Indic signs out because PDFium spreads /ActualText evenly), `is_rtl`, `is_arabic_letter`, `TATWEEL`, `fold_presentation` (today's `layout::letters`), `reading_permutation`. Every crate and every bench check uses it.

### F. Front end (plan 09)

`App.svelte` is 5,973 lines (1,060 CSS, 705 ribbon markup, 540 Document-tab logic, a 190-line `agentHost` literal). Most commands exist twice (ribbon and agent) and differ already. `Tab` has `viewer|null`, `writer|null`, `docx: boolean`, `xfa?`, `compare?`: impossible states are expressible, and Word-tab refusal is applied at some commands and not others (Protect, Properties, Clean, Compress, Redact and Compare open on Word tabs). 16 dialogs repeat busy/error handling in two conventions; the signature-break warning is copied 4 times; `onKey` keeps 28 modal flags.

Decision: `docops.svelte.ts` (throwing operations; ribbon and agent adapters), `Tab.kind` as a discriminated union with `can(tab, capability)`, `Dialog` owns busy, errors (`onok` throws) and the signed-file warning, then `Ribbon.svelte`, `StatusBar.svelte`, `StartPage.svelte`, `Prompts.svelte` extracted. The viewer stays plain DOM; tabs stay `$state.raw` with `patchTab`.

### G. The agent tool contract in Rust (plan 10)

`BATCHABLE` is listed in Rust and TS (the TS check is dead for agents); seven front tools (`export`, `print_layout`, `comments_export`, `pages_extract`, `split`, `merge`, `images_to_pdf`) only resolve a document and call one Rust command through a Rust → TS → Rust round trip; enums and defaults are written up to five times; `page_sizes` and `find` normalisation exist in both languages; `to_points` scales any key named `rect`, `line`, `box`, `rects`, `boxes`, `ink`, `indent`, `y`.

Decision: `batchable` in the `tool!` table, the TS list deleted; those seven tools move to `Route::Rust` with `Deserialize` argument structs; one Rust `agent_path`; one normaliser; `page_sizes` given to TS from Rust; pdfa/a11y answers through the generic `json_of` + `to_points` + `compact` path.

### H. A check harness for edits-bench (plan 11)

About ten checks repeat the per-file loop around `run_child` (`check.rs:75-111`) and parse their children's lines by string search; `forms_check` serves as a library to `scripts_check`; "damaged corpus file" has two definitions; `main.rs` has 75 match arms, a usage text missing 29 commands, and three ways to name default folders.

Decision: `harness` (`Verdict { Ok, Refused, Wrong, Crash, Hang }`, a key=value `Report`, `Corpus::select`, `each_isolated` draining pipes, one child dispatcher), `textcmp` and `fixture` helper modules, a command table in `main.rs`. Each check's printed output and exit code stay the same.

### I. Geometry and the engine's reopen (plan 12)

Three affine page maps (`edits-core/src/text.rs:37-80` `PageMap`, `snippet.rs:58-68`, `src-tauri/src/measure.rs:26-55`), about 22 render-thread round trips for geometry, about 12 rect folds in two styles; `Engine::reopen(doc, Option<PathBuf>, Option<Option<tail>>, Option<Option<String>>)` behind five wrappers.

Decision: `PageMap` public (`to_user`, `to_frac`, `rect_to_user`, `rect_to_frac`, `quarter_turns`) from `Engine::page_map(doc, page)`, cached per overlay; one `Engine::show(doc, Show {..})` run in one job.

### J. One document registry (plan 13)

Per-document state lives in nine stores; `close_doc` tears down 8, `close_silent` 3. Decision: `docs::open(app, path, pw, Mode::{Tab, Silent})` and `docs::close(app, doc)`; every store implements `PerDoc::closed(doc)` and registers once.

### K. Smaller deepenings (plan 14)

- `Session::shown()` and `shown_bytes()`: "file + tail + password" is written five times (`edits-craft/src/lib.rs:87-93`, `sign.rs:154-160`, `script.rs:500-507`, `export.rs:286, 331-337, 437-443`).
- One supervised-child module for the script and XFA workers (`script_worker.rs:291-370`, `xfa_worker.rs:101-146`) sharing framing with the render worker (`edits-core/src/worker.rs:66-94, 202-215`).
- Typed IPC: `AgentHost.edit<C extends Changed>`, `Changed` split from `WithId<T>`, a serialisable `CmdError { code, message }`; generated bindings (tauri-specta) only after a licence and toolchain check.
