# Text editing rebuild, stage 3 (the engine-drawn editor): implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** While a paragraph is edited, the engine draws it. A hidden textarea takes the keys, and each change is laid out by stages 3 to 5 alone and rendered as a small snippet over a page that has a hole where the block was. The caret and the selection come from the same layout. Commit stays one undo step.

**Architecture:** The session gains a *live block*: opening one rebuilds the update with the block's glyphs removed (the hole), outside the undo history. Each change runs `Session::live_set`, which sets the block with the code the page writer uses (`set_block`, taken out of `draw_content_edits`). It writes a one-page in-memory PDF (the snippet) with the page's boxes, copies of the fonts it names, and only the block's operators. It also returns caret stops, the tinted overlaps and the font note. The render thread renders the snippet on a transparent bitmap at high priority (`Engine::render_snippet`). `src-tauri` posts the pixels over the WebView2 shared buffer, and `textedit.ts` draws them over the hole, with the caret, the selection and the red tint, keeping one request in flight.

**Tech Stack:** Rust 1.88 (edits-edit, edits-text, edits-core, edits-bench, src-tauri), PDFium through pdfium-render, WebView2 shared buffers, Svelte 5 and TypeScript (ui), node UI driver (`scripts/ui-drive.mjs`).

**Spec:** `docs/superpowers/specs/2026-12-03-text-editing-rebuild-design.md` (2, 3, 5.4, 5.6, the stage 3 row of 6, and 8). Earlier plan: `docs/superpowers/plans/2026-12-04-text-editing-stage1-2.md`.

**Scope:** Only stage 3. Formatting on the selection (5.4's ParaBar part) is stage 4: in this stage ParaBar still changes the whole block, as today, and the live editor shows it at once. The bidi order of several Arabic words inside one left-to-right own-font line stays parked for stage 5. The caret follows the glyphs as they are drawn, so it is right wherever the drawing is right.

## Rulings on the spec

- **The hole.** Opening a block removes *all* of its lines from the page (one rebuild, as a commit costs). The snippet then draws every line of the block. Lines whose text is unchanged (`kept`) are copied glyph by glyph from the content model, with their own font, matrix and colour (`kept_ops`). Changed lines are written as the commit writes them. So the snippet shows exactly what the commit will write, and the hole is drawn once per open, not when the set of changed lines moves.
- **Resource borrowing (8).** The snippet *copies* what it needs. When a block opens, `pdf::copy::Copier` copies the page's `/Font` entries that the block's runs and its own font name. They are serialised once into a `SnippetBase` and reused for every change. Each change appends only the fallback subsets, the content stream, the page, the page tree and the catalog. Streams in the snippet are not compressed. A reference into the overlay file was rejected: PDFium would read the base file's cross-reference data and the update for every keystroke, and the update would need its own page tree. The snippet is built from decrypted objects, lives only in memory and is never written to disk.
- **The snippet page.** It has the page's `/MediaBox`, `/CropBox`, `/Rotate` and `/UserUnit` (inherited values resolved). The engine renders it with the viewer's page size in device pixels, so the crop is the viewer's tile arithmetic. Content is in default user space, as `draw_content_edits` writes it.
- **Transparency.** The snippet is rendered on a BGRA bitmap cleared to transparent, with straight (not premultiplied) alpha, which is what `ImageData` expects.
- **Caret-stop wire format (8).** `para_open` returns `to_frac`, an affine map from user space to page fractions (top-left origin, /Rotate applied). Every live answer carries `Caret { rtl, lines }` in **user space**. Each `CaretLine { top, bottom, x, start, end, clusters }` has `x` (where an empty line's caret sits) and `clusters: Vec<[f32; 5]>` = `[start, end, x0, x1, level]`, in visual order. Offsets are **UTF-16 code units** into the text as sent (the textarea's units). `x0 < x1` are the cluster's left and right edges, and `level` is its bidi level. The front end maps points through `to_frac`, so rotated pages need nothing more.
- **Caret rules.**
  - The caret at offset `o` sits at the leading edge of the cluster that starts at `o`: `x0` at an even level, `x1` at an odd level. At a line's end it sits at the trailing edge of the cluster that ends there.
  - Left and Right move **visually**. A step crosses one cluster, and the new offset is the boundary of the cluster just crossed, on the side the caret now stands. The caret keeps the x it was moved to, so an offset with two places in mixed text is drawn where the move put it.
  - At a line's visual end, Left and Right go to the next or previous line in the paragraph's direction.
  - Up and Down keep the x.
  - Home and End go to the line's logical start and end, without its trailing space.
  - Ctrl+Left and Ctrl+Right move by word in logical order (`Intl.Segmenter`, word granularity), mirrored in right-to-left paragraphs.
  - Shift extends the selection. The selection is a logical range, drawn as the boxes of its clusters (it may be split on screen in mixed text).
  - Backspace, Delete, typing, paste and IME stay with the native textarea.
- **Newest state only.** The front end keeps at most one `para_live` in flight per editor. Changes made meanwhile mark it dirty, and the newest text is sent when the answer arrives, as in `writer.ts`. No engine cancel is needed. On the Rust side, `para_live` lays out under the session lock and renders after releasing it.
- **Where live state lives.** The live block is session state, outside undo and recovery. `push` (any new command), `undo`, `redo` and `save` drop it before they rebuild. The front end commits the editor before it runs any of these, so this only guards agents and races. A crash while typing loses the uncommitted text, as it does today.
- **The font note** comes with every live answer (`subs`). The `paragraph_fallback` command and its `api.ts` wrapper are removed. `Session::fallback_fonts` stays: live answers use the same filter (`subs_of`).
- **Recognised text on scans** keeps today's visible textarea and `scan_set`. Covering and rewriting a scan line has its own look measured on the page, and the live editor is not built for it in this stage.
- **Shared buffers only.** The live editor needs WebView2 shared buffers, as the app ships for Windows only. A binary fallback, like `writer_page`'s, comes with the macOS and Linux builds.
- **Growth tint (5.6).** Over-runs are computed against the content model's elements, minus the block's own glyphs:
  - text runs (by glyph box), pictures, form objects and paths, but not shadings, clip-only paths, or paths and pictures covering more than half the page (backgrounds);
  - an element whose box holds the block's old box (a cell or frame) counts only by its edges, as 1 pt strips;
  - only the parts of new lines below the old block's bottom are compared.
- **Agents** are unchanged. `paragraph_set` still commits directly, and `agent-content.ts` already refuses while `textEdits.busy`. No new ribbon feature, so no new tool.
- **Bench scale.** `text-type` renders at 2 device pixels per point (150% zoom on a 133% screen).
- **Task order (8).** The Rust pieces come first (set, caret, hole, snippet, engine), then the speed gate (Task 6), then the tint and the interface. A design too slow for 50 ms is caught before any UI work.

## Global Constraints

- **Speed first.** Run `edits-bench core` and `edits-bench app` on a release build at the start of Task 1, after Task 6 and in Task 11. Record the numbers in the M11 notes. A regression blocks. `edits-bench app` must be unchanged (spec 6). On this machine `app` misses the PRD's absolute targets even at baseline, so the gate is "no worse than the Task 1 baseline beyond run-to-run noise".
  - `target/release/edits-bench.exe core corpus/files/synthetic/latin-text-2000p.pdf corpus/files/synthetic/vector-heavy-5p.pdf`, two runs.
  - `target/release/edits-bench.exe app --exe target/release/edits.exe corpus/files/synthetic/latin-text-2000p.pdf`, three runs, interleaved with the baseline copies that Task 1 saves.
- **Typing speed (5.4).** `edits-bench text-type`: edit-to-snippet p95 under 50 ms on typical blocks, under 100 ms on the largest block in the corpus. A layout that falls behind never blocks typing.
- PDFium only on the render thread. The snippet is loaded and rendered there (`Job::Snippet`); nothing else in this plan calls PDFium.
- The interface never waits on PDFium: snippets are asked for asynchronously, and the last snippet stays shown until a newer one arrives.
- `unsafe` stays denied; `shm.rs` stays the only WebView2 exception and gains no new `unsafe`. No GPL or AGPL code. `cargo deny check licenses` passes. No new dependencies.
- Arabic is never written without shaping, and text stays in logical order. The textarea's value is the block's logical text.
- Malformed PDFs never crash or hang. A snippet that PDFium cannot load is an `EngineError`, never a panic, and the editor keeps the last snippet.
- The undo model stays (3): one `set_paragraph` per committed edit, then `rebuild`. Opening, typing and Escape add no undo step. New serde fields are `#[serde(default)]` or `#[serde(skip)]`. Recovery JSON from 1.0 (tag `v1.0.0`) still loads.
- **Anti-goals (2):**
  - `damage-check` stays at zero changes outside edits.
  - `own-check`, `rewrite-check`, `text-edit`, `content-check`, `arabic-check`, `text-check` and `group-check` give no worse result than the Task 1 baseline.
- Nothing animates while a document opens. The caret's blink runs only while a block is open and stops under `prefers-reduced-motion`. No `:has()` selectors. Colours are CSS variables.
- Before each commit, run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`. For UI tasks, also run `npm run lint; npm run check`.
- UI changes come with a scenario under `tests/ui`, run with `node scripts/ui-drive.mjs FILE tests/ui/<scenario>.json OUTDIR` on the release build (`npx tauri build --no-bundle`).
- Interface strings go in `ui/src/i18n.svelte.ts`, with the same keys in the English and Arabic tables. Plain, short sentences.
- Build Unicode escapes in code, never as literal escapes in files, and check new files with `od -c`. Script-written files use `newline=''`. Write content with backslashes using the editor tool, not shell heredocs.
- **Commit hygiene.**
  - The tree may hold unrelated changes, such as `docs/superpowers/plans/2026-12-04-english-ocr.md`. Stage files by name only, and never use `git add -A` or `git add .`.
  - Commit messages start with `M11 stage 3: ` and end with the line `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **Another change while a block is open**: the ribbon's Undo, Save, an agent's tool, or a page moved. Expected: the hole is never saved or left on the page, no undo step is lost, and the editor closes without losing what was typed. Tests: `another_change_closes_the_block` and `saving_while_a_block_is_open_keeps_its_text` (Task 3), and step 9 of `textedit-live.json` (Task 9).
2. **Fast typing, or a key held down.** Expected: at most one request in flight, the final snippet and caret match the final text, and the textarea never waits. Tests: step 5 of `textedit-live.json` (Task 9), and `text-type`'s p95 (Task 6).
3. **Pages that are not plain**: /Rotate 90, a MediaBox that does not start at 0 0, or a kept line whose font comes from an ExtGState (no font name). Expected: the snippet lands exactly over the hole, and a line it cannot copy is set again rather than lost. Tests: `the_snippet_has_the_pages_boxes` and `a_kept_line_without_a_font_name_is_set_again` (Task 4), and `crop_follows_the_affine` (Task 5).
4. **A protected (encrypted) file.** Expected: the live editor works, and nothing unencrypted reaches the disk. Test: `the_snippet_of_a_protected_file_opens` (Task 4).
5. **All the text deleted, or text that shrinks.** Expected: no PDFium error and no stale pixels; the hole shows, and the caret sits at the block's start. Tests: `an_empty_block_has_one_caret_stop` (Task 2), `live_set_with_no_text_draws_nothing` (Task 4), and step 7 of `textedit-live.json` (Task 9).

---

### Task 1: Baselines, and one function that sets a block's lines

`draw_content_edits` sets each edit's lines inline. The snippet must write exactly what the page writer writes, so the per-edit part moves into one function that both use. This is a refactor with no change in output.

**Files:**
- Modify: `crates/edits-edit/src/session/text.rs` (`draw_content_edits`, the new `set_block`, `resolver_with`, tests), `crates/edits-edit/src/textedit/write.rs` (`SetBlock`, `SetLines`, `block_ops`)

**Interfaces:**
- Produces:
  ```rust
  // textedit/write.rs
  pub(crate) enum SetLines { Own(Vec<OwnLine>), Installed(edits_text::Layout) }
  pub(crate) struct SetBlock {
      pub(crate) lines: SetLines,
      pub(crate) texts: Vec<String>,     // each line's text, reading order
      pub(crate) baselines: Vec<f32>,
      pub(crate) kept: Vec<bool>,        // line k is left as the file has it
      pub(crate) x: f32, pub(crate) width: f32, // the installed path's box
      pub(crate) own: Option<Arc<OwnFont>>,
      pub(crate) fonts: FontResolver,
  }
  /// Content for lines `only` of `set`: own-font operators, and blocks for
  /// `edits_text::pdf_text_fonts` (installed lines and fallback pieces).
  pub(crate) fn block_ops(set: &SetBlock, style: &ParaStyle, only: &[usize]) -> (String, Vec<Block>);
  // session/text.rs
  fn set_block(&self, c: &PageContent, e: &TextEdit, own: Option<Arc<OwnFont>>, reach: &mut dyn FnMut() -> [bool; 2]) -> SetBlock;
  fn resolver_with(&self, own: Option<Arc<OwnFont>>, e: &TextEdit) -> (FontResolver, Option<Arc<OwnFont>>);
  ```
  - `resolver_with` takes the edit's own font already read and applies today's filters (same face, not `rtl`, not a scan, `own_share >= OWN_SHARE`). `resolver_for` becomes `resolver_with(e.style.own.filter(..).and_then(|k| own_fonts.get(..)), e)` and stays the only place that chooses.
  - `reach` gives the one-line block's `Reach::stopped`. It is called only when the block would grow, as today's `grouped` closure is.
  - `draw_content_edits` keeps the scan covers and the removal loop. For each edit it calls `set_block`, then `block_ops(&set, &e.style, &changed)`, where `changed` is the lines with `!set.kept[k]`.

- [ ] **Step 1: Record the baseline.**
  1. Build: `npx tauri build --no-bundle` and `cargo build --release -p edits-bench`.
  2. Copy `target/release/edits.exe` to `edits-base.exe`, and `edits-bench.exe` to `edits-bench-base.exe`.
  3. Run `core` and `app` (see Global Constraints), saving the output to `$env:TEMP\edits-m11-s3\baseline\`.
  4. Run `own-check`, `rewrite-check`, `damage-check`, `content-check`, `arabic-check`, `text-check` and `group-check`, saving each output.
  5. Run `edits-bench text-edit` on `corpus/files/word/report-calibri.pdf` and `corpus/files/word/ar-report-arial.pdf`: one body paragraph each, one word changed. Keep the after pictures.
  6. Run the UI scenarios `textedit.json`, `textedit-font.json`, `textedit-ar.json`, `textedit-select.json` and `textedit-fallback.json`, keeping their logs.
- [ ] **Step 2: Write the failing test** `set_block_marks_kept_lines`. Use the two-line Helvetica paragraph from `the_files_own_font_when_it_has_the_characters`, and change "lazy" to "sleepy" in line 2. Expect `kept == [true, false]`, `baselines == [700.0, 688.0]` and `SetLines::Own`.
- [ ] **Step 3: Run** `cargo test -p edits-edit set_block_marks`. Expected: FAIL to compile (no `set_block`).
- [ ] **Step 4: Implement** as specified. Move code; do not change it.
- [ ] **Step 5: Run the tests and checks.**
  - `cargo test --workspace` passes.
  - `damage-check` reports zero.
  - `own-check`, `rewrite-check` and `content-check` print the same summaries as the baseline.
  - Both `text-edit` after pictures are identical, byte for byte.
- [ ] **Step 6: Commit** the two files by name. Message: `M11 stage 3: one function sets a block's lines, for the page and the editor`.

### Task 2: Caret stops from the layout

**Files:**
- Modify:
  - `crates/edits-text/src/lib.rs` (`Glyph::cluster`; every `Glyph { .. }` literal in the workspace gains it)
  - `crates/edits-edit/src/textedit/breaks.rs` (`OwnWord::edges`), `crates/edits-edit/src/textedit/mod.rs` (`pub(crate) mod caret;`)
  - `crates/edits-edit/src/session.rs` (re-export `Caret`, `CaretLine`), `crates/edits-edit/src/lib.rs`
- Create: `crates/edits-edit/src/textedit/caret.rs`

**Interfaces:**
- Consumes: `SetBlock`, `SetLines` (Task 1).
- Produces:
  ```rust
  // edits-text
  pub struct Glyph { /* .. */ pub cluster: usize } // byte offset, in the text given to shaping or layout, of the cluster the glyph belongs to
  // breaks.rs
  pub(crate) struct OwnWord { /* .. */ pub(crate) edges: Vec<(usize, f32)> } // (byte offset in `text`, x from the word's start) at each cluster boundary, the word's end included
  // caret.rs
  #[derive(Debug, Clone, PartialEq, Default, Serialize)]
  pub struct CaretLine { pub top: f32, pub bottom: f32, pub x: f32, pub start: u32, pub end: u32, pub clusters: Vec<[f32; 5]> }
  #[derive(Debug, Clone, PartialEq, Default, Serialize)]
  pub struct Caret { pub rtl: bool, pub lines: Vec<CaretLine> }
  pub(crate) fn caret_of(set: &SetBlock, e: &TextEdit) -> Caret;
  ```
- **The format.** It is as ruled: user space; offsets in UTF-16 units into `e.text`; clusters in visual order, `[start, end, x0, x1, level]`. `top = baseline + 0.8 * size` and `bottom = baseline - 0.2 * size`, with the style's size. `x` is the line's start: its left edge, or its right edge in a right-to-left paragraph.
- **Mapping lines to the text.** Each set line's text is found in `e.text` by a forward search from the previous line's end.
  - A run of whitespace matches any run of whitespace.
  - A hyphen that a break added (`hyphen_points`) matches nothing, and its cluster has `start == end`.
- **Clusters.**
  - Own lines: `OwnWord::edges`. Inside a ligature, the boundaries split its width evenly. `Face` pieces use their glyphs' `cluster`.
  - Installed lines: the glyphs' `cluster`. A cluster's edges are the min and max of its glyphs' pen positions and advances.
- **Levels** come from `unicode_bidi::BidiInfo::new(&e.text, Some(level))`, where the paragraph level is `e.style.rtl`. A cluster's level is the level at its first byte.

- [ ] **Step 1: Write the failing tests** in `caret.rs`, setting blocks through `Session::set_block` on small pages built with `pdf_with`:
  - `caret_stops_cover_every_cluster_in_order`: "The quick fox" in Helvetica (own path) gives one line. Its clusters' starts are 0 to 12 in order, `x0` increases, and the first `x0` equals `style.x` (±0.01). The last `end` is 13, and every level is 0.
  - `caret_in_mixed_arabic_and_english`: text `"abc " + A + " def"`, with `A = "\u{633}\u{644}\u{627}\u{645}"`, left to right, on the installed path (the style patched to family "Arial").
    - The four Arabic clusters have level 1, and their `x0` decreases as `start` increases.
    - The Arabic clusters lie between "c" and "d".
    - The same text on the own path (the Arabic word as a `Face` piece, as in `an_arabic_word_in_a_latin_line_is_set_right_to_left`) gives the same starts in the same visual order.
  - `caret_in_a_right_to_left_paragraph`: the text `"\u{645}\u{631}\u{62D}\u{628}\u{627} abc"` with `rtl`.
    - `caret.rtl` is true.
    - The cluster with `start == 0` has `x1` at the line's right edge (±0.5).
    - The clusters of "abc" have level 2.
  - `an_empty_block_has_one_caret_stop`: the text "" gives one line, with no clusters, `start == end == 0`, and `x == style.x`.
  - `offsets_count_utf16_units`: "a\u{1F600}b" gives cluster starts [0, 1, 3].
  - In edits-text, `glyphs_carry_their_cluster`: in `layout_runs("ab \u{644}\u{627}", ..)` every glyph's `cluster` is a char boundary of the text, and the lam-alef ligature's glyph has `cluster == 3`.
- [ ] **Step 2: Run** `cargo test -p edits-edit textedit::caret; cargo test -p edits-text glyphs_carry`. Expected: FAIL to compile.
- [ ] **Step 3: Implement** as specified. `shape_one` sets `cluster = at + info.cluster`, where `at` is the byte offset `Setter::shape` already receives.
- [ ] **Step 4: Run** `cargo test --workspace` (PASS). `own-check` and `rewrite-check` are unchanged; the new field changes no output.
- [ ] **Step 5: Commit** the files above by name. Message: `M11 stage 3: caret stops for every cluster, with their bidi levels`.

### Task 3: The live block and its hole

**Files:**
- Create: `crates/edits-edit/src/session/live.rs` (`mod live;` in `session.rs`)
- Modify:
  - `crates/edits-edit/src/session.rs` (the `live` field; `push`, `undo`, `redo` and `save` drop it; `rebuild` uses the live order; re-exports)
  - `crates/edits-edit/src/session/text.rs` (`TextEdit::hole`, `TextEdit::with`, `text_list`, the hole in `draw_content_edits`)
  - `crates/edits-edit/src/session/pages.rs` (`objects_for` reads text lists through `text_list`)

**Interfaces:**
- Produces:
  ```rust
  // session/text.rs
  pub struct TextEdit { /* .. */ #[serde(skip)] pub(super) hole: bool }
  impl TextEdit { pub(super) fn with(&self, text: Option<&str>, style: Option<&StylePatch>) -> TextEdit; } // edit_of's change step, moved
  pub(super) const LIVE_LIST: u32 = u32::MAX;
  fn text_list(&self, k: Option<u32>) -> Arc<Vec<TextEdit>>; // LIVE_LIST gives the live list
  // session/live.rs
  pub(super) struct Live { pub(super) index: u32, pub(super) key: u32, pub(super) id: String, pub(super) list: Arc<Vec<TextEdit>>, pub(super) at: usize, pub(super) base: TextEdit }
  #[derive(Debug, Clone, Serialize)]
  pub struct LiveBlock { pub page: u32, pub id: String, pub text: String, pub rtl: bool, pub bbox: [f32; 4] }
  impl Session {
      pub fn open_live(&mut self, index: u32, id: &str) -> Result<LiveBlock, EditError>;
      pub fn commit_live(&mut self, text: Option<&str>, style: Option<&StylePatch>) -> Result<(), EditError>;
      pub fn cancel_live(&mut self) -> Result<(), EditError>;
      pub fn live_page(&self) -> Option<u32>;
  }
  ```
- **`open_live`.**
  - It refuses as `set_paragraph` does: refused or scan paragraphs, and pages not of the file itself. It first closes any live block.
  - It builds the page's edit list through `edit_of(index, id, None, None)`, and marks the edit `hole: true`. `base` is that edit without the mark.
  - It rebuilds the update from an order whose live slot has `text: Some(LIVE_LIST)`. `rebuild` always uses that order while `live` is set.
  - In `draw_content_edits`, a `hole` edit removes every one of its lines' glyphs and draws nothing.
  - `LiveBlock::text` is the edit's text. `bbox` is the union of its lines' boxes, in user space.
- **`commit_live`.** It takes the live block and calls `set_paragraph(index, id, text, style)` (one undo step). When that changes nothing, it rebuilds without the hole. With no live block it is an error: "no paragraph is open".
- **`cancel_live`** drops the live block and rebuilds.
- **Dropped.** `push`, `undo`, `redo` and `save` set `live = None` first. `recovery()` never sees it, and `status()` is not changed by it.

- [ ] **Step 1: Write the failing tests** in `live.rs`, on the page of `a_paragraph_gets_new_text_and_the_rest_stays`:
  - `an_open_block_leaves_a_hole`: after `open_live`, the page read from base + `tail()` has none of the paragraph's glyphs. The heading's glyphs are unchanged, `status()` equals the status before, and `recovery()` is None.
  - `escape_restores_the_page`: `open_live`, then `cancel_live`. `tail()` is None, and the page reads as before.
  - `commit_is_one_undo_step`: `open_live`, then `commit_live(Some("The quick red fox."), None)`. The paragraphs show the text, one `undo()` gives the original, and `can_undo` is then false.
  - `committing_unchanged_text_adds_nothing`: commit with the same text. `can_undo` is false, and `tail()` is None.
  - `saving_while_a_block_is_open_keeps_its_text`: `open_live`, then `save` to a new path. The saved page has every original glyph, and `live_page()` is None.
  - `another_change_closes_the_block`: `open_live`, then `add` a highlight. `live_page()` is None, the paragraph's glyphs are back in the page, and the highlight is there.
  - `a_scan_line_is_not_opened_live`: an OCR paragraph gives `Err`.
- [ ] **Step 2: Run** `cargo test -p edits-edit session::live`. Expected: FAIL to compile.
- [ ] **Step 3: Implement** as specified. `edit_of` uses `TextEdit::with`.
- [ ] **Step 4: Run** `cargo test --workspace` (PASS) and `damage-check` (zero).
- [ ] **Step 5: Commit** the files above by name. Message: `M11 stage 3: a block opened for typing leaves a hole, outside the undo history`.

### Task 4: The snippet

**Files:**
- Create: `crates/edits-edit/src/textedit/preview.rs` (`pub(crate) mod preview;`)
- Modify:
  - `crates/edits-edit/src/session/live.rs` (`LiveCache`, `live_set`, `LiveSet`)
  - `crates/edits-edit/src/session.rs` (`font_objects` gains `compress: bool`, `pub(crate)`; re-export `LiveSet`)
  - `crates/edits-edit/src/session/text.rs` (`subs_of`, shared with `fallback_fonts`)

**Interfaces:**
- Consumes: `set_block`, `block_ops`, `resolver_with` (Task 1), `caret_of`, `Caret` (Task 2), `Live`, `TextEdit::with` (Task 3).
- Produces:
  ```rust
  // textedit/preview.rs
  pub(crate) struct SnippetBase { /* serialised copied objects and their offsets, font names to local refs, the page's box keys */ }
  impl SnippetBase {
      /// Copies the /Font entries named `keys` from base page `page`'s resources, and the page's boxes.
      pub(crate) fn new<S: Source>(f: &PdfFile<S>, page: u32, keys: &[Vec<u8>]) -> Result<SnippetBase, PdfError>;
  }
  /// Kept lines, glyph by glyph: `BT /key 1 Tf r g b rg <Tr> <Tz> a b c d x y Tm <code> Tj ET`, matrix from the run (size included) at each glyph's origin.
  pub(crate) fn kept_ops(c: &PageContent, glyphs: &[GlyphRef]) -> String;
  /// A one-page PDF: base objects, `fonts` (fallback subsets), `content` (uncompressed), the page with the base's boxes, the tree and the catalog.
  pub(crate) fn snippet_pdf(base: &SnippetBase, content: &str, fonts: &[(String, edits_text::PdfFont)]) -> Vec<u8>;
  // session/live.rs
  pub(super) struct LiveCache { content: PageContent, base: SnippetBase, own: Option<Arc<OwnFont>>, reach: Option<[bool; 2]>, by_key: HashMap<[u32; 3], GlyphRef> }
  #[derive(Debug, Clone, Default)]
  pub struct LiveSet {
      pub pdf: Option<Arc<Vec<u8>>>, // None when there is nothing to draw
      pub area: [f32; 4],            // user space l, b, r, t: what to render
      pub caret: Caret,
      pub over: Vec<[f32; 4]>,       // Task 7; empty until then
      pub subs: Vec<Substitution>,
      pub set_us: u64, pub write_us: u64,
  }
  impl Session { pub fn live_set(&mut self, text: &str, style: Option<&StylePatch>) -> Result<LiveSet, EditError>; }
  // session/text.rs
  fn subs_of(fonts: &FontResolver, own: &Option<Arc<OwnFont>>, e: &TextEdit) -> Vec<Substitution>;
  ```
- **The cache** is built in `open_live`, so typing never reads the page again. It holds:
  - the page content;
  - the own font, read once;
  - `reach`, filled on first use;
  - the glyph-key map;
  - a `SnippetBase` holding the own font's key and the `font_key` of every run with a glyph in the block.
- **`live_set`.**
  1. `e = live.base.with(Some(text), style)`.
  2. Set the block with `set_block(&cache.content, &e, cache.own.clone(), ..)`.
  3. Content: `kept_ops` for the glyphs of the kept lines, plus `block_ops(&set, &e.style, &changed)`. Blocks go through `pdf_text_fonts(.., FONT_RES)`.
  4. `snippet_pdf`.
  5. `area` is the union of the caret lines' boxes (`clusters`' x range, `top`, `bottom`; an empty line's `x`), padded by `0.25 * size`. When there are no clusters, `pdf` is None.
  6. Times are measured with `Instant`.
- **Kept runs with an empty `font_key`** (a font set by an ExtGState): that line's glyphs are not copied. The line is drawn with `block_ops` as if changed. The snippet only differs from the commit there, and the test names the case.

- [ ] **Step 1: Write the failing tests** in `live.rs`. `snip(&LiveSet) -> PageContent` reads the snippet with `page_content(&PdfFile::open(bytes), 0)`.
  - `the_snippet_draws_what_the_commit_writes`, in three cases:
    - a one-word change in line 2 of the Helvetica paragraph;
    - a reflowing change with U+015F (a fallback piece);
    - the Arabic paragraph of `an_arabic_word_in_a_latin_line_is_set_right_to_left`.

    In each case, `commit_live` with the same text and save. Every glyph of the snippet (text, x, y, size, ±0.01) is found in the saved page, and every glyph of the saved page inside `area` is found in the snippet.
  - `caret_edges_sit_on_the_glyphs`: for each non-space glyph of the snippet, a cluster whose `start` maps to that glyph's character has `x0` (or `x1` at an odd level) within 0.5 pt of the glyph's x. This includes kept lines.
  - `the_snippet_has_the_pages_boxes`: a page with `/MediaBox [10 20 622 812]`, `/CropBox [10 20 600 800]` and `/Rotate 90` inherited from the page tree. The snippet's page has the same three values.
  - `a_kept_line_without_a_font_name_is_set_again`: a page whose line 1 sets its font by `/GS1 gs`, where GS1 has `/Font [5 0 R 10]`. A change in line 2 gives a snippet that still has line 1's text, with no panic.
  - `the_snippet_of_a_protected_file_opens`: on a file protected with `Session::save_protected`. The snippet bytes contain no `/Encrypt`, and `snip` reads the new text.
  - `live_set_with_no_text_draws_nothing`: `live_set("")` gives `pdf == None` and one caret line.
  - `live_set_reads_the_page_once`: after `open_live`, 50 calls of `live_set` with growing text take under 2 s in total in a debug build. This guards against reading the page per keystroke.
- [ ] **Step 2: Run** `cargo test -p edits-edit session::live`. Expected: the new tests FAIL to compile.
- [ ] **Step 3: Implement** as specified. `fallback_fonts` calls `subs_of`.
- [ ] **Step 4: Run** `cargo test --workspace` (PASS) and `damage-check` (zero).
- [ ] **Step 5: Commit** the files above by name. Message: `M11 stage 3: the snippet, a one-page PDF of the block as the commit will write it`.

### Task 5: The engine renders snippets

**Files:**
- Create: `crates/edits-core/src/snippet.rs` (`pub mod snippet;`)
- Modify: `crates/edits-core/src/engine.rs` (`Job::Snippet`, `render_snippet_with`, `render_snippet`), `crates/edits-core/src/docs.rs` (`render_snippet` on the render thread), `crates/edits-core/src/lib.rs`
- Test: `crates/edits-core/tests/engine.rs`

**Interfaces:**
- Produces:
  ```rust
  // snippet.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
  pub struct SnippetSpec { pub page_w: u32, pub page_h: u32, pub x: u32, pub y: u32, pub w: u32, pub h: u32 }
  #[derive(Debug)]
  pub struct Snippet { pub w: u32, pub h: u32, pub rgba: Vec<u8>, pub render_us: u64, pub queued_us: u64 } // straight alpha
  pub type Affine = [f32; 6]; // fx = a x + c y + e, fy = b x + d y + f
  pub fn affine_from(o: [f32; 2], x1: [f32; 2], y1: [f32; 2]) -> Affine; // images of (0,0), (1,0), (0,1)
  pub fn apply(a: &Affine, p: [f32; 2]) -> [f32; 2];
  /// The device-pixel crop of user-space `area` on a page of `page_w` x `page_h` px, grown by `pad` px, clamped to the page and to MAX_TILE_SIDE; None when empty.
  pub fn crop(a: &Affine, area: [f32; 4], page_w: u32, page_h: u32, pad: u32) -> Option<SnippetSpec>;
  pub const SNIPPET_PRIORITY: Priority = Priority::MAX - 2;
  // engine.rs
  impl Engine {
      pub fn render_snippet_with(&self, pdf: Arc<Vec<u8>>, spec: SnippetSpec, reply: impl FnOnce(Result<Snippet, EngineError>) + Send + 'static) -> Ticket;
      pub fn render_snippet(&self, pdf: Arc<Vec<u8>>, spec: SnippetSpec) -> Result<Snippet, EngineError>;
  }
  ```
- **On the render thread:**
  - Load with `load_pdf_from_byte_vec`, render page 0 as `Docs::render` does, then drop the document.
  - The bitmap is BGRA with the byte order reversed. The config clears to `PdfColor::new(255, 255, 255, 0)`.
  - If PDFium still leaves the page opaque, render with `clear_before_rendering(false)` into a bitmap filled with zeros.
  - Specs are validated as `RenderSpec::validate` does. `Job::fail` covers the new job.

- [ ] **Step 1: Write the failing tests.**
  - In `tests/engine.rs` (with `lopdf`, as `make_pdf` does):
    - `a_snippet_is_transparent_around_its_ink`: a 200×200 pt page drawing a red 50×50 square at (0, 150). At 400×400 px, crop (0, 0, 200, 200): pixel (20, 20) is [255, 0, 0, 255] and pixel (150, 150) has alpha 0.
    - `snippet_pixels_are_straight_alpha`: the same page with a red circle. Some pixel has an alpha strictly between 0 and 255, and every such pixel has R ≥ 250.
    - `a_damaged_snippet_is_an_error`: the bytes `b"%PDF-1.7 garbage"` give `Err`. The engine then still renders a normal tile.
  - In `snippet.rs`:
    - `crop_follows_the_affine`: on a 600×800 pt page at 1200×1600 px, the identity-like affine `affine_from([0, 1], [1/600, 1], [0, 1 - 1/800])` turns the area [100, 700, 200, 750] into x 200, y 100, w 200, h 100, before padding. A /Rotate 90 affine swaps the axes, and the area outside the page is clamped.
    - `an_empty_area_has_no_crop`: a zero-width area gives None.
- [ ] **Step 2: Run** `cargo test -p edits-core`. Expected: FAIL to compile.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run** `cargo test -p edits-core` (PASS).
- [ ] **Step 5: Commit** the files above by name. Message: `M11 stage 3: the engine renders snippets on transparent bitmaps`.

### Task 6: `edits-bench text-type`, the speed gate

**Files:**
- Create: `crates/edits-bench/src/text_type.rs`
- Modify: `crates/edits-bench/src/main.rs` (the command and its usage line)

**Interfaces:**
- Consumes: `Session::{open_live, live_set, cancel_live}` (Tasks 3 and 4), `Engine::render_snippet`, `snippet::{affine_from, crop}` (Task 5).
- Produces:
  - `pub fn text_type(dirs: &[PathBuf]) -> Res<bool>`, with no argument meaning `corpus/files/{word,latex,real,forms}`.
  - `const SCALE: f32 = 2.0;` (device px per point), `const TYPICAL_P95_MS: f64 = 50.0;`, `const WORST_P95_MS: f64 = 100.0;`
  - `fn sentence(rtl: bool) -> String`: `" and the results were checked again"`, or for right-to-left blocks an Arabic sentence of the same length built from `\u{..}` escapes in code.
  - `fn typing_point(text: &str) -> usize`: the first word boundary at or after the middle of the text.
- **The procedure.**
  - **Typical blocks:** up to 3 pages per file, and up to 2 blocks per page, that are editable, not scans and have 2 to 8 lines.
  - **The worst case:** the editable block with the most characters in the corpus.
  - For each block:
    1. Time `open_live` (the hole).
    2. Get the affine from three `engine.to_fractions` points (the file is open in the engine).
    3. Type the sentence one character at a time at `typing_point`. Each keystroke is `live_set` plus `render_snippet` of `crop(.., page_w, page_h, 2)`, where page size = points × `SCALE`.
    4. `cancel_live`.
- **Output lines.**
  - `typical: B blocks, K keys, p50 X ms, p95 Y ms (set S, write W, render R at p95; gate 50)`.
  - `largest: FILE p. N, C chars, p95 Y ms (gate 100)`.
  - `open (hole): p50, p95` (reported, not gated).
  - The check fails when a gate is missed. It also fails on any error other than a refused block, and on any panic (run under `catch_unwind`).

- [ ] **Step 1: Write the failing tests** in `text_type.rs`:
  - `typing_point_is_a_word_boundary`: `typing_point("one two three four") == 8`, and `typing_point("x") == 1`.
  - `the_arabic_sentence_is_arabic`: every letter of `sentence(true)` has `script_of == Arabic`, and its length is within 5 characters of the English one.
- [ ] **Step 2: Run** `cargo test -p edits-bench text_type`. Expected: FAIL (no module).
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run the gate.**
  - Run `cargo build --release -p edits-bench`, then `target/release/edits-bench.exe text-type`, three times.
  - **Done when** every run passes both gates. Record the three outputs in the M11 notes.
  - **If a gate is missed**, use the set, write and render split to find the cost before changing anything. Likely costs, in order:
    - subsetting installed faces on every keystroke: cache the subset per glyph set in `LiveCache`;
    - PDFium parsing a large copied font program: copy the font once more as a trimmed subset of the glyphs the page uses;
    - `pdf_text_fonts` for unchanged lines.

    If 50 ms cannot be reached, stop. Report the split to the controller and do not start Task 8.
  - Run `core` and `app`, interleaved with the base copies. No regression (nothing in the viewer has changed yet).
- [ ] **Step 5: Commit** `text_type.rs` and `main.rs`. Message: `M11 stage 3: text-type measures edit-to-snippet (p95 X ms typical, Y ms largest)`.

### Task 7: The red tint where grown text runs over the page

**Files:**
- Modify: `crates/edits-edit/src/session/live.rs` (`LiveCache::others`, `over_runs`, `LiveSet::over`)

**Interfaces:**
- Produces:
  - `LiveCache::others: Vec<Other>`, built at open, with `pub(super) struct Other { rect: [f32; 4], frame: bool }`.
  - `fn over_runs(others: &[Other], lines: &[[f32; 4]], old_bottom: f32) -> Vec<[f32; 4]>`. `lines` are the caret lines' boxes. Each line part below `old_bottom` is intersected with each `Other`. A `frame` counts only by its four edges, as 1 pt strips. The result is the non-empty intersections, merged where they touch on the same line.
- **`others`.** Follow the growth-tint ruling:
  - Glyph boxes of runs, without the block's own glyphs; neighbouring glyphs of one run on one line are joined into one rect.
  - Pictures and form objects.
  - Paths that stroke or fill.
  - Leave out shadings, clip-only paths, and paths and pictures covering more than half the page's area.
  - `frame` is set when the rect holds the block's old `bbox`.
- `old_bottom` is the old block's bbox bottom.

- [ ] **Step 1: Write the failing tests** in `live.rs`:
  - `text_that_grows_over_a_heading_is_tinted`: on the page with "Heading below" at 640, `live_set` with text three times as long. `over` is not empty. Every rect lies inside the heading's glyph box (±0.5), and below the paragraph's old bottom.
  - `text_that_fits_has_no_tint`: one word changed gives an empty `over`.
  - `a_frame_around_the_block_tints_only_its_edge`: the paragraph inside a stroked box `60 600 400 120 re S`, grown past y 600. Every `over` rect is at most 1 pt tall and lies on y 600 (±1).
  - `a_page_background_is_not_tinted`: a filled rect covering the whole page under the text, then growth. `over` is empty.
- [ ] **Step 2: Run** `cargo test -p edits-edit session::live`. Expected: the four tests FAIL.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run** `cargo test --workspace` (PASS) and `text-type` (both gates still pass).
- [ ] **Step 5: Commit** `live.rs`. Message: `M11 stage 3: where grown text runs over the page, the editor is told where`.

### Task 8: Commands and the front end's API

**Files:**
- Modify:
  - `src-tauri/src/textedit.rs` (`para_open`, `para_live`, `para_commit`, `para_cancel`, `LiveAffine`, views and tests), `src-tauri/src/lib.rs` (register; manage `LiveAffine`)
  - `ui/src/api.ts` (types and wrappers)

**Interfaces:**
- Consumes: `Session::{open_live, live_set, commit_live, cancel_live}`, `LiveBlock`, `LiveSet`, `Caret` (Tasks 2 to 4, 7), and `snippet::{affine_from, apply, crop, SNIPPET_PRIORITY}` and `Engine::render_snippet_with` (Task 5).
- Produces:
  ```rust
  #[derive(Default)] pub struct LiveAffine(Mutex<HashMap<DocId, (u32, Affine)>>); // the open block's page and map
  #[derive(Serialize)] pub struct LiveOpenView { pub changed: Changed, pub text: String, pub rtl: bool, pub to_frac: Affine }
  #[derive(Serialize)] pub struct LiveView {
      pub area: [u32; 4],     // x, y, w, h device px within page_w x page_h; w == 0: nothing drawn
      pub caret: Caret,       // user space
      pub over: Vec<[f32; 4]>, // page fractions l, t, r, b
      pub subs: Vec<Substitution>,
      pub msg: u64,           // the shared buffer's id; 0 when no pixels come
      pub set_ms: f64, pub render_ms: f64,
  }
  #[tauri::command] pub async fn para_open(app, doc: DocId, page: u32, id: String) -> Result<LiveOpenView, String>;
  #[tauri::command] pub async fn para_live(app, webview: tauri::Webview, doc: DocId, text: String, style: Option<StylePatch>, page_w: u32, page_h: u32, msg: u64) -> Result<LiveView, String>;
  #[tauri::command] pub async fn para_commit(app, doc: DocId, text: Option<String>, style: Option<StylePatch>) -> Result<Changed, String>;
  #[tauri::command] pub async fn para_cancel(app, doc: DocId) -> Result<Changed, String>;
  ```
  ```ts
  export interface CaretLine { top: number; bottom: number; x: number; start: number; end: number; clusters: number[][] }
  export interface Caret { rtl: boolean; lines: CaretLine[] }
  export interface LiveOpen { changed: Changed; text: string; rtl: boolean; to_frac: number[] }
  export interface LiveView { area: number[]; caret: Caret; over: number[][]; subs: Substitution[]; msg: number; set_ms: number; render_ms: number }
  export const paraOpen = (doc: number, page: number, id: string) => invoke<LiveOpen>("para_open", { doc, page, id });
  /** Lays the open block out with `text`; its pixels come as a shared buffer (`tile`, null when nothing is drawn). */
  export async function paraLive(doc: number, text: string, style: ParaStylePatch | null, pageW: number, pageH: number): Promise<{ view: LiveView; tile: Promise<TileData> | null }>;
  export const paraCommit = (doc: number, text: string | null, style: ParaStylePatch | null) => invoke<Changed>("para_commit", { doc, text, style });
  export const paraCancel = (doc: number) => invoke<Changed>("para_cancel", { doc });
  ```
- **`para_open`.**
  - It runs `open_live`, and builds `to_frac` with `affine_from` over `engine.to_fractions(doc, page, [[0,0],[1,0],[0,1]])`.
  - It keeps `(page, to_frac)` in `LiveAffine`, and answers with `changed(engine, doc, s, vec![page], None)`. The page is drawn again with its hole.
- **`para_live`.**
  1. Under `with_session`, it runs `live_set`.
  2. Outside the session lock, it crops with `LiveAffine`'s map and pad 2. When there is a crop and a PDF, it renders at `SNIPPET_PRIORITY` and posts with `shm::post_rgba`, with meta `{"id":msg,"w","h","render_us","queued_us"}`. Otherwise `msg` is 0.
  3. `over` goes through `apply` into fractions.
  4. With no live block, it errors with "no paragraph is open".
- **`para_commit` and `para_cancel`** answer `changed(..)` for the live page, and clear `LiveAffine` for the document.
- **`paraLive`** registers `msg` in `pendingShm` before invoking, as `writerPage` does. When `view.msg` is 0, it deletes the entry and returns `tile: null`.

- [ ] **Step 1: Write the failing tests** in `src-tauri/src/textedit.rs`:
  - `over_rects_become_fractions`: a helper `fn to_fracs(a: &Affine, r: [f32; 4]) -> [f32; 4]` gives l < r and t < b, for the identity-like map and for a /Rotate 90 map.
- [ ] **Step 2: Run** `cargo test -p edits over_rects` (the src-tauri crate). Expected: FAIL to compile.
- [ ] **Step 3: Implement** as specified. `paragraph_fallback` and `paragraphFallback` stay until Task 9, which removes their last use.
- [ ] **Step 4: Run** `cargo test --workspace`, `npm run lint` and `npm run check`. All pass.
- [ ] **Step 5: Commit** the files above by name. Message: `M11 stage 3: commands to open, lay out, commit and cancel a live block`.

### Task 9: The live editor: typing over the hole

**Files:**
- Modify:
  - `ui/src/textedit.ts` (`openLive`, `LiveLoop`, `drawSnippet`, `finish`, `cancel`, `liveStats`; scans keep `open`; `fontNote` reads `subs`)
  - `ui/src/viewer.ts` (host `pagePixels`; after a zoom, `textEdits.rezoom()`)
  - `ui/src/api.ts` (remove `paragraphFallback`), `src-tauri/src/textedit.rs` and `src-tauri/src/lib.rs` (remove `paragraph_fallback`), `ui/src/app.css` (`.tedit.live`, `.tsnip`), `ui/src/i18n.svelte.ts` (`etext.live`)
- Create: `tests/ui/textedit-live.json` (steps 1 to 9)

**Interfaces:**
- Consumes: `paraOpen`, `paraLive`, `paraCommit`, `paraCancel`, `LiveView`, `Caret` (Task 8).
- Produces:
  - `TextEditHost.pagePixels(i: number): { w: number; h: number } | null`: the page box's device pixels (`pw`, `ph`).
  - On `TextEdits`:
    - `rezoom(): void`
    - `liveStats(): { sent: number; drawn: number; p50: number; p95: number; stale: number }`. These are times from a change to the drawing of a snippet at least that new, in ms. `stale` counts snippets drawn for text older than the textarea's.
    - `get caret(): Caret | null`, and `get toFrac(): number[] | null`, for Task 10 and the scenarios.
    - `get lastDrawn(): string | null`: the text of the snippet drawn last (a test hook).
- **`openLive(page, p)`.**
  1. `paraOpen`, then `host.changed(open.changed)`, which draws the hole.
  2. Create the hidden `textarea.tedit.live`, with `aria-label` `t("etext.live")`, `dir` from `rtl`, value `open.text`, opacity 0, 1 px wide, `caret-color: transparent`, and no resize. Focus it.
  3. Create `canvas.tsnip` in the page's layer, with pointer events off.
  4. Send the first state at once.
- **`LiveLoop`.**
  - `input`, `compositionupdate` and ParaBar's `restyle` mark a change.
  - When no request is out, send `paraLive(doc, value, style, w, h)`. Otherwise set `dirty`.
  - On the answer, if the editor is still the same:
    - Draw the tile with `putImageData`, into a canvas sized `w × h`, placed at `area / page px` as percentages. Then `release()` the tile.
    - When `tile` is null, clear and hide the canvas.
    - Keep the caret and `over`, and refresh the note from `subs`.
    - If `dirty`, send the newest value.
  - Errors keep the last snippet. "no paragraph is open" closes the editor without committing.
- **`finish()`** (blur outside `.parabar`, Ctrl+Enter, or another tool). Remove the editor, then `paraCommit(doc, changed text or null, changed style or null)`, then `forget` and `host.changed`. The text and style rules are today's.
- **Escape.** `paraCancel`, then `host.changed`, then close.
- **Strings.** `etext.live`: "Edit text". Arabic: "تعديل النص".

- [ ] **Step 1: Write the scenario** `tests/ui/textedit-live.json` on `corpus/files/word/report-calibri.pdf`, in the style of `textedit-fallback.json`. Use `__p`, the first body paragraph that is not refused or mixed, with 2 or more lines.
  1. Click `__p`. Log `[!!document.querySelector('.tedit.live'), getComputedStyle(document.querySelector('.tedit.live')).opacity, !!document.querySelector('.tsnip')]`, which is `[true, "0", true]`.
  2. Wait 800 ms. Screenshot `live-1-open`. Log the snippet canvas's width, which is greater than 0.
  3. Type " and more" at the end, by setting `value` and dispatching `input`, one character every 60 ms. Wait 400 ms. Log `liveStats()`: `drawn ≥ 1`, `stale == 0` and `p95 < 100`. Screenshot `live-2-typed`.
  4. Log `document.querySelector('.tedit').value.endsWith(' and more')`, which is true.
  5. Set the value 30 times with no wait, ending with the final text plus "!". Wait 600 ms. `liveStats().stale == 0`, and the last drawn text equals the textarea's (`__viewer.textEdits.lastDrawn === value`, a test hook).
  6. Press Escape and wait 1,200 ms. No `.tedit` and no `.tsnip` remain, `textEdits.busy` is false, and `paragraphs(0)` shows `__p` not edited. Screenshot `live-3-escaped`; in review it matches the page before step 1.
  7. Open again, select all and delete, then wait 400 ms. The snippet canvas is hidden, and the caret line count is 1. Press Escape.
  8. Open again, type " edited", press Ctrl+Enter and wait 2,500 ms. `__p`'s text ends with " edited". Undo once, and no paragraph is `edited`.
  9. Open again, type " x", and click the title bar's Save button. Wait 2,500 ms. The editor is closed, the saved paragraph ends with " x", and `can_undo` is true.
- [ ] **Step 2: Run** `node scripts/ui-drive.mjs corpus/files/word/report-calibri.pdf tests/ui/textedit-live.json OUT` on the current release build. Expected: FAIL at step 1 (there is no live editor).
- [ ] **Step 3: Implement** as specified. Remove `paragraphFallback` from `api.ts`.
- [ ] **Step 4: Run the UI tests.**
  - `textedit-live.json` steps 1 to 9 pass.
  - Look at `live-2-typed`: the new words sit on the line, in the paragraph's font, with no doubled text.
  - `textedit.json`, `textedit-font.json`, `textedit-ar.json`, `textedit-select.json` and `textedit-fallback.json` give logs as in the baseline. Update only steps that read the old visible textarea's look or size, and say which in the commit message.
  - `scan-edit.json` is unchanged.
  - `design.json` lists no new control without a hover rule.
- [ ] **Step 5: Commit** the files above by name. Message: `M11 stage 3: the engine draws the paragraph while it is typed`.

### Task 10: Caret, selection, keys and the red tint

**Files:**
- Create: `ui/src/caret.ts`
- Modify: `ui/src/textedit.ts` (draw `.tcaret`, `.tsel` and `.tover`; keys; clicks inside the block), `ui/src/app.css`, `ui/src/i18n.svelte.ts` (`etext.over`), `tests/ui/textedit-live.json` (steps 10 to 15)

**Interfaces:**
- Consumes: `Caret`, `CaretLine`, `toFrac`, `LiveView.over` (Tasks 8 and 9).
- Produces, in `caret.ts` (pure functions; offsets in UTF-16 units; x in user space):
  ```ts
  export interface Place { offset: number; x: number; line: number }
  export function placeOf(c: Caret, offset: number, prefer?: number): Place; // `prefer`: an x to choose between an offset's two places
  export function moveVisual(c: Caret, from: Place, dir: -1 | 1): Place;
  export function moveLine(c: Caret, from: Place, dir: -1 | 1): Place;
  export function lineEdge(c: Caret, from: Place, end: boolean): Place;
  export function moveWord(text: string, offset: number, forward: boolean): number;
  export function offsetAt(c: Caret, x: number, y: number): Place; // a point in user space
  export function selectionBoxes(c: Caret, a: number, b: number): number[][]; // [x0, bottom, x1, top] per cluster run
  export function frac(m: number[], x: number, y: number): [number, number];
  ```
- **Drawing.**
  - `.tcaret` is a 1.5 px line from `(x, bottom)` to `(x, top)` mapped through `toFrac`, in `--text`.
  - `.tsel` boxes use `color-mix(in srgb, var(--accent) 30%, transparent)`.
  - `.tover` rects use `color-mix(in srgb, var(--error) 30%, transparent)`, with `title` `t("etext.over")`.
  - The caret blinks with a 1 s step animation, stopped under reduced motion. The hidden textarea moves to the caret, so the IME window opens beside it.
- **Keys** (in the textarea's keydown, with `preventDefault`):
  - ArrowLeft and ArrowRight, with Ctrl for words (mirrored in right-to-left paragraphs).
  - ArrowUp and ArrowDown.
  - Home and End.
  - Each with Shift to extend.

  Each sets `setSelectionRange` and redraws. Other keys stay native.
- **Clicks.** A mousedown inside the open block's caret lines sets the caret with `offsetAt`. A drag extends the selection. Outside the block, the click finishes as today.
- **Strings.** `etext.over`: "The text runs over other content here. Shorten it or make it smaller." Arabic: "النص يتداخل مع محتوى آخر هنا. اختصره أو صغّر حجمه."
- **Stale maps.** While a layout is pending, the last caret map is used. Offsets past its end are clamped to the last stop.

- [ ] **Step 1: Write the scenario steps** 10 to 15 in `textedit-live.json`.
  - First, an `eval` step builds the test text: `"abc " + A + " def"` from `String.fromCharCode` (A as in Task 2). It opens a body paragraph of `corpus/files/word/report-calibri.pdf` and sets that text as its value.
  10. Set the selection to 3 and wait 400 ms. Press Right 6 times, logging `selectionStart` after each. Expect `[4, 7, 6, 5, 4, 9]`, and caret x (from `.tcaret`'s left) strictly increasing.
  11. Press Left 6 times from 9. Expect `[8, 5, 6, 7, 8, 3]`, with caret x strictly decreasing.
  12. Press Home, then End. `selectionStart` is 0, then 12. The caret's left is within 1 px of the snippet's leftmost and rightmost ink columns (read from the canvas pixels).
  13. Press Shift+Right from 3 three times. `[selectionStart, selectionEnd]` is `[3, 6]`. There are 2 `.tsel` boxes: the space, and the Arabic word's two rightmost letters.
  14. Type a long text, five times the paragraph's length. Wait 600 ms. `.tover` count ≥ 1 when the page has content below the paragraph (log the count). Screenshot `live-4-over`.
  15. Press Escape.
  - Use `corpus/files/word/ar-report-arial.pdf` for an added step 16: a right-to-left paragraph, where Home puts the caret within 1 px of the snippet's rightmost ink column.
- [ ] **Step 2: Run** the scenario. Expected: FAIL at step 10 (the arrows move the hidden textarea natively).
- [ ] **Step 3: Implement** `caret.ts` and the drawing, keys and clicks as specified.
- [ ] **Step 4: Run the UI tests.**
  - `textedit-live.json` passes all steps.
  - Look at `live-4-over`: the tint covers only content below the old paragraph.
  - The other text-edit scenarios still pass, as at Task 9.
  - `design.json` lists no new control without a hover rule.
  - `npm run lint` and `npm run check` pass.
- [ ] **Step 5: Commit** the files above by name. Message: `M11 stage 3: caret and selection from the engine's stops, in mixed Arabic and English`.

### Task 11: Checks, benchmarks and docs; stage 3 done

**Files:**
- Modify: `docs/milestones.md`, `CLAUDE.md`, `docs/user-guide.md` (Edit text section)

- [ ] **Step 1: Run all checks.**
  - `cargo test --workspace`, `npm run lint`, `npm run check` and `cargo deny check licenses` pass.
  - `damage-check` reports zero.
  - `own-check`, `rewrite-check`, `content-check`, `arabic-check`, `text-check` and `group-check` are not worse than the Task 1 baseline.
  - `text-edit` on the two Task 1 files gives identical after pictures.
  - `text-type`, three runs: both gates pass.
  - `check` over `corpus/files/fuzzed` shows no crash. Then run `text-type corpus/files/fuzzed`: errors are allowed, panics are not.
  - `tests/close.ps1` passes. The live state holds no background thread, but shutdown with an open block must not wait.
- [ ] **Step 2: Run the benchmarks.** Run `core` and `app`, interleaved with `edits-base.exe` and `edits-bench-base.exe`. Neither may regress beyond run-to-run noise. `app` must be unchanged.
- [ ] **Step 3: Run the UI tests.**
  - `textedit-live.json` passes.
  - `textedit.json`, `textedit-font.json`, `textedit-ar.json`, `textedit-select.json`, `textedit-fallback.json`, `scan-edit.json`, `design.json` and `agent.json` give logs as at Task 10.
- [ ] **Step 4: Docs.**
  - **User guide:** one short paragraph. The page shows the text as it will be saved while you type. Red marks where the text runs over other content. Escape puts the paragraph back.
  - **Milestones:** tick M11 stage 3. In a note, give:
    - the `text-type` numbers (typical and largest p95, the set, write and render split, and the hole's cost);
    - the benchmarks;
    - the UI tests run;
    - the rulings in brief: copied fonts, the kept lines copied glyph by glyph, the caret format and rules, scans unchanged.
  - **`CLAUDE.md`,** content-model note:
    - the live block (`session/live.rs`: `open_live`, `live_set`, `commit_live`, `cancel_live`; the hole outside undo; dropped by `push`, `undo`, `redo` and `save`);
    - `textedit/preview.rs` (the snippet: `SnippetBase`, `kept_ops`, `snippet_pdf`) and `textedit/caret.rs` (the wire format);
    - `edits_core::snippet` and `Engine::render_snippet` (transparent, straight alpha, `SNIPPET_PRIORITY`);
    - the commands `para_open`, `para_live`, `para_commit` and `para_cancel`;
    - `ui/src/caret.ts`;
    - `edits-bench text-type`;
    - `tests/ui/textedit-live.json`.

    Remove the mention of `paragraph_fallback`.
- [ ] **Step 5: Commit** the three docs by name. Message: `M11 stage 3: the engine-drawn editor done (text-type p95 X ms typical, Y ms largest)`.
