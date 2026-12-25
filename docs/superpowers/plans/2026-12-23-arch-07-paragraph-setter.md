# Architecture Plan 07: The Paragraph Setter

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Unify paragraph placement, composition, and per-page caching across the own-font and installed-font paths, eliminate stringly-typed `%EditsPiece` comments and post-hoc text range re-searching, avoid building `SnippetBase` outside live preview, and split `session/text.rs` so no production file exceeds 1,000 lines — keeping PDF output byte-identical (except for the documented `reach` fix on one-line own-font blocks).

**Architecture:** `textedit/write.rs` produces typed `Vec<Chunk>` (`Ops(String)` or `Piece(Block)`) composed by one `write_text` helper shared by the page writer and the live snippet; `SetLines::Own { main, lines }` makes the own-font invariant unrepresentable to violate; `textedit/set.rs` owns `PageText` (shared by the writer, live editor, and agent layout reports, with `SnippetBase` built only by `open_live` for `live_set`), `plan` + `Measure` adapters (unifying box growth, `reach`, fixed-line local edits, and reflow across both paths), and `set_block`; `edits_text::Line` and `OwnLine`/`OwnWord` carry `range: Range<usize>` into `e.text` so `caret::find`/`match_at`/`empty_line_at` disappear; finally `session/text.rs` splits into `textedit/model.rs`, `textedit/set.rs`, and `session/content_write.rs`.

**Status (2026-12-24): done.** `Chunk` and `write_text` (`textedit/write.rs`), `SetLines::Own { main, lines }`, `PageText`, line `range`s, `plan` with `Measure` (`InstalledMeasure`, `OwnMeasure`) and the split of `session/text.rs` (now its tests and 24 production lines) into `textedit/model.rs`, `textedit/set.rs` and `session/content_write.rs` are in. Production lines: `set.rs` 582, `model.rs` 421, `breaks.rs` 902, `live.rs` 487, `content_write.rs` 139. Differences from the plan as written:
- `textedit/local.rs` is new: which of the file's lines a change keeps (`Diff`, `local_placed`, `Styled`), so `set.rs` stays small.
- The subset writer moved to `edits_text::subset`.
- Agents' layout reports use `Session::report_lay` over `PageText`, not the method shapes in the plan.
- On pages with both own-font and installed text, the pieces are written in the order of the edits, as before.
- `breaks.rs` keeps its split at spaces.
- On the own path, `SetBlock`'s width is now the planned box.

Checks, current code against the build before the plan (same machine): `rewrite-check`, `text-type`, `style-check`, `arabic-check`, `scripts-check` and `damage-check` pass on both; `arabic-forms-check`, `group-check` and `content-check` fail on both with the same lines. `own-check` passes every file it reaches on both and stops at the 40-minute limit on both; the one line that differed (`#02 Introduction to Data Science.pdf`, 17.7% against 17.2% of glyphs in place) varies between runs of the same build. `text-edit` on `ar-report-arial.pdf` and `latin-text-20p.pdf` writes byte-identical PDFs. `text-type` on an idle machine, two runs each (before the plan, current): typical p95 9.6 and 10.3, 9.4 and 11.6 ms (gate 50); largest p95 14.3 and 14.4, 13.2 and 14.0 ms (gate 100). UI `textedit*.json` (with `UI_SINGLE_INSTANCE=1`) pass on the release build; `textedit-font.json` failed once at its first step (no field found yet) and passed when run again, as it does on the build before Plan 09. Agent `spans.json` passes.

**Tech Stack:** Rust (`edits-text`, `edits-edit`), `edits-bench` check suite, UI/agent end-to-end scenarios.

**Spec:** `docs/superpowers/specs/2026-12-23-architecture-review.md` (Section D)

**Dependencies:** Independent of Plans 01–06 and 08.
- Seam note with Plan 06 (Page layers): if Plan 06 lands before Task 6, `session/content_write.rs` writes through `PageWriter`; otherwise it keeps `draw_content_edits(&self, pages: &[ContentEdits], out: &mut Out)` as today.
- Seam note with Plan 08 (Unicode script module): if Plan 08 lands first, `textedit/set.rs` and `textedit/caret.rs` import `edits_text::script::{MarkSet, fold_presentation, is_mark, mirror, reading_permutation}` instead of `crate::content::layout::*`.

## Bench & Check Gates

Run before Task 1 (baseline) and after Task 7 (final); every check must match baseline results (zero regressions):

```powershell
cargo run --release -p edits-bench -- rewrite-check
cargo run --release -p edits-bench -- own-check
cargo run --release -p edits-bench -- text-type          # p95 gates: <= 50 ms typical, <= 100 ms largest
cargo run --release -p edits-bench -- style-check
cargo run --release -p edits-bench -- arabic-check
cargo run --release -p edits-bench -- arabic-forms-check # record exact before/after (stage 5 gate status unchanged)
cargo run --release -p edits-bench -- scripts-check
cargo run --release -p edits-bench -- group-check
cargo run --release -p edits-bench -- content-check
cargo run --release -p edits-bench -- damage-check
cargo run --release -p edits-bench -- text-edit corpus/files/word/en-report-arial.pdf 1 0 "Sample edit." $env:TEMP\arch07-edit.pdf
```

Plus UI and agent regressions at the end:
- `UI_SINGLE_INSTANCE=1` with `tests/ui/textedit.json`, `textedit-live.json`, `textedit-font.json`, `textedit-fallback.json`, `textedit-style.json`, `textedit-select.json`
- `tests/agent/spans.json`

## Global Constraints

- **Behaviour preserved:** every editing, live preview, caret, span, fallback, move, delete, and layout-report behaviour stays identical, except that a one-line own-font block now obeys `reach()` just like the installed path (the drift explicitly called out in Spec Section D).
- **Byte-identical `write_text`:** Task 1's `Chunk` + `write_text` produces byte-identical operator strings and subset fonts to today's `own_ops` / `block_ops` / `shift_pieces` / `place_pieces` for own-only, own-with-fallback, installed-only, empty-selection, and live-snippet output.
- **Line limit (<1,000 production lines per file):** no file passes 1,000 production lines (lines before `#[cfg(test)]`), and files already past it shrink:
  - `crates/edits-edit/src/session/text.rs`: 1,555 → ~300 production lines
  - `crates/edits-edit/src/textedit/breaks.rs`: 1,022 → ~900 production lines
  - `crates/edits-edit/src/session/live.rs`: 701 → ~450 production lines
  - `crates/edits-edit/src/textedit/model.rs`: ~460 production lines
  - `crates/edits-edit/src/textedit/set.rs`: ~560 production lines
  - `crates/edits-edit/src/session/content_write.rs`: ~220 production lines
  - `crates/edits-edit/src/textedit/write.rs`: 426 → ~410 production lines
  - `crates/edits-edit/src/textedit/caret.rs`: 442 → ~360 production lines
  - `crates/edits-text/src/lib.rs`: 988 → ~991 production lines (< 1,000)
- **Arabic & shaping rules:** Arabic is never written without shaping (rustybuzz or verified own-font `FormTable`); text stays in logical order; malformed PDFs never crash or hang.
- **No new `unsafe`**, **no GPL/AGPL** (`cargo deny check licenses`).
- **After every task:** `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` (and `npm run lint; npm run check` before final handoff).

## Review Focus

- **Byte-identical `write_text`:** own-font runs with leading, middle, and trailing fallback `Piece::Face` chunks emit the exact same `BT`/`ET`, `Tf`, paint, `Tz`, `Tm`, `TJ`, and subset font bytes as `own_ops` + `place_pieces` did, and skip `edits_text::pdf_text_blocks` completely when no `Chunk::Piece` is present (Task 1 test `write_text_is_byte_identical_across_chunk_shapes`).
- **No impossible `SetBlock` states:** `SetBlock::own` is gone and `block_ops` has an exhaustive two-arm match on `SetLines::{Own { main, lines }, Installed(lay)}` with no `_ =>` fallback (Task 2).
- **No `SnippetBase` outside live preview:** `Session::paragraph_box`, `Session::paragraph_report`, `Session::fallback_fonts`, and `draw_content_edits` go through `PageText` and never call `SnippetBase::new` (Task 3 test `reports_and_box_do_not_build_snippet_base`), while `open_live` still builds `SnippetBase` once so `text-type` p95 does not regress on keystroke 1.
- **Zero string re-searching for line ranges:** `caret::find`, `match_at`, and `empty_line_at` are deleted; multi-space lines (`"a  b\nc"`), empty lines (`"a \n\nb"`), break-added hyphens (`"well learn-"` with `start == end` cluster and `kept_stops` matching `'-'`), and fixed local-edit lines all derive exact byte ranges from `Line::range` / `OwnLine::range` (Task 4 tests `line_ranges_handle_spaces_empty_lines_and_hyphens` and `kept_line_with_break_hyphen_matches_stops`).
- **Unified `plan` + `reach`:** a one-line own-font block whose measured original line slightly exceeds its box stops widening when `reach()` reports a neighbour or border on the growing side, matching the installed path (Task 5 test `one_line_own_block_respects_reach`).
- **File size budget:** every file in `crates/edits-edit/src/textedit/`, `crates/edits-edit/src/session/{text,live,content_write}.rs`, and `crates/edits-text/src/lib.rs` is strictly under 1,000 production lines (Task 6 verification).

---

### Task 0: Baseline branch and gate numbers

- [x] **Step 1:** Create branch `git switch -c arch-07-paragraph-setter`.
- [x] **Step 2:** Record baseline production line counts (lines before `#[cfg(test)]`) of `crates/edits-edit/src/session/text.rs`, `session/live.rs`, `textedit/breaks.rs`, `textedit/write.rs`, `textedit/caret.rs`, and `crates/edits-text/src/lib.rs`.
- [x] **Step 3:** Run the baseline bench checks (`rewrite-check`, `own-check`, `text-type`, `style-check`, `arabic-check`, `arabic-forms-check`, `scripts-check`, `group-check`, `content-check`, `damage-check`) and record their summary lines and `text-type` p95 numbers in the task notes.

---

### Task 1: Typed `Chunk` stream and single `write_text` composer

Replaces `%EditsPiece N` string markers, `shift_pieces`, and `place_pieces` in `textedit/write.rs` (`lines 80-147`) and removes the duplicated composition loops in `session/text.rs:1431-1521` and `session/live.rs:298-306`.

**Files:**
- Modify: `crates/edits-edit/src/textedit/write.rs`
- Modify: `crates/edits-edit/src/session/text.rs`
- Modify: `crates/edits-edit/src/session/live.rs`

**Interfaces:**
- Produces (in `crates/edits-edit/src/textedit/write.rs`):
  - `pub(crate) enum Chunk { Ops(String), Piece(Block) }`
  - `pub(crate) fn write_text(pages: &[&[Chunk]], prefix: &str) -> (Vec<String>, Vec<(String, edits_text::PdfFont)>)` — collects `Block`s per page in chunk order; when no page contains any `Chunk::Piece`, concatenates `Chunk::Ops` directly without calling `edits_text::pdf_text_blocks` (zero font-subsetting overhead on the fast path); otherwise runs one `edits_text::pdf_text_blocks(&refs, prefix)` call across all pages and splices each rendered block back at its exact `Chunk::Piece` position.
  - `pub(crate) fn block_ops(set: &SetBlock, only: &[usize], has_space: &dyn Fn(&str) -> bool) -> Vec<Chunk>`
  - `pub(crate) fn own_ops(lines: &[(&OwnLine, f32)], own: &OwnFont, set: &Looks, has_space: &dyn Fn(&str) -> bool) -> Vec<Chunk>`
- Removes: `PIECE`, `shift_pieces`, `place_pieces`, and `block_refs` (kept private inside `write.rs`).
- Consumes: `edits_text::pdf_text_blocks`.

- [x] **Step 1: Write failing tests in `crates/edits-edit/src/textedit/write.rs`**
  - `write_text_is_byte_identical_across_chunk_shapes`:
    1. Own-only chunks (`[Chunk::Ops("BT\n...ET\n")]`) → returns exact string and empty `fonts` vec (fast path).
    2. Mixed own + fallback `Piece::Face` (at start, middle, and end of an `OwnLine`) → `write_text(&[&chunks], "EditsE")` yields the exact bytes `BT\n...ET\n<piece0>BT\n...ET\n<piece1>BT\nET\n` (no `%EditsPiece` comments anywhere) and non-empty subset fonts with `EditsE` prefix.
    3. Multi-page composition (`&[&page0_chunks, &page1_chunks]`) → shared subset font list across both pages, per-page strings spliced in order, empty page (`&[]`) produces `""`.
    4. Empty `only: &[]` passed to `block_ops` → returns empty `Vec<Chunk>` and `""` from `write_text`.
- [x] **Step 2:** Run `cargo test -p edits-edit textedit::write` → FAIL (`Chunk`, `write_text` missing).
- [x] **Step 3: Implement `Chunk` and `write_text`**
  - In `own_ops`: keep accumulating into `ops: String` (opening with `"BT\n"` and initial `TextState`). On `Piece::Face`, push `"ET\n"` to `ops`, push `Chunk::Ops(std::mem::take(&mut ops))`, push `Chunk::Piece(block)`, push `"BT\n"` to `ops`, and reset `state`. After the loop, emit `"100 Tz\n"` if `(state.h_scale - 1.0).abs() > 1e-3`, push `"ET\n"`, and push `Chunk::Ops(ops)`.
  - In `block_ops`: return `Vec::new()` when `only` is empty; return `own_ops(...)` for own; return `only.iter().map(|&k| Chunk::Piece(...)).collect()` for installed.
  - Delete `PIECE`, `shift_pieces`, `place_pieces`.
  - Update `session/live.rs:298-306` (`live_set`):
    ```rust
    let chunks = block_ops(&set, &changed, &|k| cache.base.has_space(k));
    let (mut pages, fonts) = write_text(&[&chunks], &cache.base.font_prefix());
    let ops = pages.pop().unwrap_or_default();
    ```
  - Update `session/text.rs:1384-1535` (`draw_content_edits`): collect `texts: Vec<(usize, Vec<Chunk>, String)>` (extending `chunks` with `block_ops(...)` per edit), then compute `prefix` and run one `write_text(&slices, &prefix)` across all edited pages, formatting each page's stream as `format!("Q\nq\n{cover}{page_ops}Q\n")`.
- [x] **Step 4:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` → PASS.
- [x] **Step 5:** Commit `"arch-07: replace %EditsPiece strings with typed Chunk and write_text"`.

---

### Task 2: Collapse `SetBlock::own` into `SetLines::Own { main, lines }`

Eliminates the convention-only pairing between `SetBlock::own: Option<Arc<OwnFont>>` and `SetLines::Own(Vec<OwnLine>)`, removing the silent `_ =>` arm in `block_ops` (`textedit/write.rs:145`).

**Files:**
- Modify: `crates/edits-edit/src/textedit/write.rs`
- Modify: `crates/edits-edit/src/session/text.rs`
- Modify: `crates/edits-edit/src/session/live.rs`
- Modify: `crates/edits-edit/src/textedit/caret.rs`

**Interfaces:**
- Produces (in `crates/edits-edit/src/textedit/write.rs`):
  - `pub(crate) enum SetLines { Own { main: Arc<OwnFont>, lines: Vec<OwnLine> }, Installed(edits_text::Layout) }`
  - `impl SetBlock { pub(crate) fn is_own(&self) -> bool { matches!(self.lines, SetLines::Own { .. }) } }`
- Removes: `SetBlock::own: Option<Arc<OwnFont>>`.

- [x] **Step 1:** Update `SetLines::Own` to struct variant `{ main: Arc<OwnFont>, lines: Vec<OwnLine> }`, remove `SetBlock::own`, add `SetBlock::is_own(&self) -> bool`, and make `block_ops` match exhaustively on `&set.lines` (two arms: `SetLines::Own { main, lines }` and `SetLines::Installed(lay)` — no `_ =>` arm).
- [x] **Step 2:** Update all match/construction sites:
  - `session/text.rs`: `set_block` constructs `SetLines::Own { main: o, lines }` (moving `o` straight in); update `texts` match (`SetLines::Own { lines: own_lines, .. }`) and tests (`set.own.is_some()` → `set.is_own()`, `SetLines::Own(lines)` → `SetLines::Own { lines, .. }`, `own_lines` helper).
  - `session/live.rs`: `SetLines::Own { .. }` in `paragraph_report` (`line 466`) and test `line 1549` (`set.is_own()`).
  - `textedit/caret.rs`: `SetLines::Own { lines, .. }` (`line 82`, and test lines `467`, `645`).
- [x] **Step 3:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` → PASS.
- [x] **Step 4:** Commit `"arch-07: store main OwnFont inside SetLines::Own"`.

---

### Task 3: Shared `PageText` per page; build `SnippetBase` only for `live_set`

Introduces `PageText` in a new `crates/edits-edit/src/textedit/set.rs` module (so `session/text.rs` shrinks immediately rather than growing past 1,555 lines). `draw_content_edits`, `Live` (`open_live`/`live_set`), `paragraph_box`, `paragraph_report`, and `fallback_fonts` all share `PageText`. `SnippetBase` moves strictly onto `Live` (built once by `open_live` for `live_set`), so agent layout reports (`paragraph_report`, `paragraph_box`) never copy PDF font objects into memory.

**Files:**
- Create: `crates/edits-edit/src/textedit/set.rs`
- Modify: `crates/edits-edit/src/textedit/mod.rs` (`pub(crate) mod set;`)
- Modify: `crates/edits-edit/src/session/live.rs`
- Modify: `crates/edits-edit/src/session/text.rs`

**Interfaces:**
- Produces (in `crates/edits-edit/src/textedit/set.rs`):
  - `pub(crate) struct PageText` holding:
    - `pub(crate) base_page: u32`
    - `pub(crate) groups: Option<u32>`
    - `pub(crate) content: PageContent`
    - `pub(crate) by_key: HashMap<[u32; 3], GlyphRef>`
    - `grouped: Option<Layout>` (computed lazily at most once per `PageText` when a one-line block asks `reach`)
  - `pub(crate) struct Laid { pub(crate) set: SetBlock, pub(crate) kept: Vec<GlyphRef>, pub(crate) changed: Vec<usize>, pub(crate) caret: Caret }`
  - `pub(crate) struct Other { pub(crate) rect: [f32; 4], pub(crate) frame: bool }`
  - `impl PageText`:
    - `pub(crate) fn new(base: &PdfFile<FileSource>, base_page: u32, groups: Option<u32>) -> Result<PageText, EditError>`
    - `pub(crate) fn owns_for(&self, base: &PdfFile<FileSource>, cache: &OwnCache, e: &TextEdit, all_styles: bool) -> OwnMap`
    - `pub(crate) fn reach_of(&mut self, e: &TextEdit, group_layout: impl FnOnce(&PageContent) -> Layout) -> [bool; 2]`
    - `pub(crate) fn set(&mut self, e: &TextEdit, owns: &OwnMap, group_layout: impl FnOnce(&PageContent) -> Layout) -> SetBlock`
    - `pub(crate) fn lay(&mut self, e: &TextEdit, owns: &OwnMap, group_layout: impl FnOnce(&PageContent) -> Layout, can_keep: impl Fn(&GlyphRef) -> bool) -> Laid`
    - `pub(crate) fn others(&self, e: &TextEdit, old_bbox: [f32; 4], page_area: f32) -> Vec<Other>`
    - `pub(crate) fn snippet_base(&self, base: &PdfFile<FileSource>, e: &TextEdit, owns: &OwnMap) -> Result<SnippetBase, EditError>`
  - `pub(crate) fn line_boxes(caret: &Caret) -> Vec<[f32; 4]>`
  - `pub(crate) fn over_runs(others: &[Other], lines: &[[f32; 4]], old_bottom: f32) -> Vec<[f32; 4]>`
  - `pub(crate) fn glyph_keys(c: &PageContent) -> HashMap<[u32; 3], GlyphRef>`
- Produces (on `Session`, in `session/text.rs`):
  - `pub(super) fn page_text(&self, index: u32) -> Result<PageText, EditError>`
  - `pub(super) fn page_text_for(&self, base_page: u32, groups: Option<u32>) -> Result<PageText, EditError>`
- Consumes: `textedit::caret::caret_with`, `textedit::preview::SnippetBase`, `textedit::group::line_of`, `textedit::read::reach`.

- [x] **Step 1: Write failing tests in `crates/edits-edit/src/session/live.rs`**
  - `reports_and_box_match_live_without_snippet_base`: on a multi-line Helvetica paragraph (and an Arabic Plex paragraph), verify `paragraph_box` and `paragraph_report` (normal, grown, moved, deleted) return the exact expected boxes, line counts, `wrapped`, `overflow`, and `runs_over` directly via `PageText::lay` with `|_| true` — and that `PageText` never constructs a `SnippetBase`.
  - `open_live_caches_reach_across_keystrokes`: typing multiple steps on a one-line block queries `grouped` at most once per `PageText`.
- [x] **Step 2:** Run `cargo test -p edits-edit session::live` → FAIL (`PageText` missing).
- [x] **Step 3: Implement `PageText` in `textedit/set.rs` and wire all four callers**
  - Move `glyph_keys` from `session/text.rs` and `Laid`, `Other`, `others_of`, `over_runs`, `kept_glyph`, `line_boxes`, `touch`, `valid` from `session/live.rs` into `textedit/set.rs`.
  - In `session/live.rs`:
    - `LiveCache` becomes `{ page: PageText, snippet: SnippetBase, owns: OwnMap, reach: Option<[bool; 2]>, others: Vec<Other>, old_bottom: f32 }` (with `snippet` constructed ONLY in `live_cache`, called ONLY from `open_live`!).
    - `live_set` calls `live.cache.page.lay(...)` passing `|g| matches!(content.elements.get(g.el), Some(Element::Text(r)) if snippet.has_font(&r.font_key))`, caching `reach` on `LiveCache` (or inside `PageText::grouped`, which already caches the `Layout` once per open!).
    - `paragraph_box` and `paragraph_report` no longer call `self.live_of(index, id)`! Instead they load `(edits, at, base) = self.edit_of(...)`, refuse `base.scan.is_some()` (preserving existing behaviour), compute `bbox`, build `let mut page = self.page_text(index)?;`, read `owns = page.owns_for(&self.base, &self.own_cache, &e, false)`, and call `page.lay(&e, &owns, |c| self.grouped(index, c), |_| true)` — zero `SnippetBase`, zero font copying, zero `hole` cloning!
  - In `session/text.rs`:
    - `draw_content_edits` uses `let mut page = self.page_text_for(n, gk)?;`, `page.owns_for(&self.base, &self.own_cache, e, false)`, and `page.set(e, &owns, |c| self.grouped_by(gk, Some(n), c))`.
    - `fallback_fonts` uses `let mut page = self.page_text(index)?;`, `page.owns_for(...)`, and `page.set(...)`.
- [x] **Step 4:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` → PASS.
- [x] **Step 5:** Commit `"arch-07: share PageText across writer, live editor and reports; build SnippetBase only for live_set"`.

---

### Task 4: Set lines carry `range: Range<usize>`; remove `caret::find`, `match_at`, `empty_line_at`

Tracks each line's (and word's) exact byte range in `e.text` from the moment lines are broken, eliminating string re-searching in both `set_block` (`session/text.rs:1299-1310`) and `caret_with` (`textedit/caret.rs:94-230`).

**Files:**
- Modify: `crates/edits-text/src/lib.rs` (`Line::range`)
- Modify: `crates/edits-edit/src/textedit/breaks.rs` (`FixedLine`, `OwnWord::range`/`synthetic_hyphen`, `OwnLine::range`)
- Modify: `crates/edits-edit/src/textedit/write.rs` (`Piece::Face` `edits_text::Line` literal)
- Modify: `crates/edits-edit/src/textedit/caret.rs` (delete `find`, `match_at`, `empty_line_at`; `Stop` uses `e.text` offsets directly)
- Modify: `crates/edits-edit/src/session/text.rs` (`set_block`'s `new_looks` reads line ranges directly; installed fixed-line remapping)

**Interfaces:**
- Produces (in `crates/edits-text/src/lib.rs`):
  - `pub struct Line { pub glyphs: Vec<Glyph>, pub width: f32, pub range: std::ops::Range<usize>, pub rtl: bool, pub first: bool, pub last: bool }` — populated in `set_line` as `base + s .. base + e`.
- Produces (in `crates/edits-edit/src/textedit/breaks.rs`):
  - `pub(crate) struct FixedLine { pub(crate) styled: Styled, pub(crate) range: Range<usize>, pub(crate) hyphen: bool }` (returned by `local_placed` instead of bare `PlacedLine`, recording each fixed line's exact byte range in `e.text` and whether `r.2` appended a break-added `'-'`).
  - `OwnWord`: adds `pub(crate) range: Range<usize>` (byte range in `e.text`) and `pub(crate) synthetic_hyphen: bool` (true on a hyphenated head word whose trailing `'-'` is not in `e.text`).
  - `OwnLine`: adds `pub(crate) range: Range<usize>` (for non-empty lines `first_word.range.start..last_word.range.end`; for empty lines `base..base`, already past the preceding `\n`).
- Produces (in `crates/edits-edit/src/textedit/caret.rs`):
  - `Stop { start: usize, end: usize, x0: f32, x1: f32, hyphen: bool }` where `start..end` are byte offsets directly into `e.text` (for a synthetic hyphen, `start == end == word.range.end` and `hyphen == true`, so `kept_stops` matches `"-"` against the file's drawn hyphen glyph while `CaretLine::clusters` emits `[u16_at[ts], u16_at[ts], ...]`).
- Removes: `caret::find`, `caret::match_at`, `caret::empty_line_at`.

- [x] **Step 1: Write failing tests**
  - In `crates/edits-text/src/lib.rs`: `layout_lines_carry_byte_ranges` (multi-paragraph, wrapped lines, trailing spaces, empty line `"a \n\nb"` → ranges `0..2`, `3..3`, `4..5` or trimmed consistently, CRLF `"a\r\nb"` → `0..1`, `3..4`).
  - In `crates/edits-edit/src/textedit/caret.rs`:
    - `line_ranges_handle_spaces_empty_lines_and_hyphens`: tests `"a  b\nc"`, `"a \n\nb"`, and a hyphen-wrapped word (`"well learning it"` breaking at `"well learn-"` on both own and installed paths), verifying `CaretLine::start`/`end` and `clusters` (the break-added `'-'` has `start == end`, and consecutive spaces map to the exact range `1..3`).
    - `kept_line_with_break_hyphen_matches_stops`: verifies `kept_stops` aligns glyphs on a kept hyphenated line when `Stop::hyphen == true`.
- [x] **Step 2:** Run `cargo test -p edits-text layout_lines_carry_byte_ranges` and `cargo test -p edits-edit caret` → FAIL (`Line::range` missing).
- [x] **Step 3: Implement line ranges across `edits-text`, `breaks.rs`, `session/text.rs`, and `caret.rs`**
  - `edits-text/src/lib.rs`: add `pub range: std::ops::Range<usize>` to `Line`; in `set_line`, set `range: base + s..base + e`. Update `textedit/write.rs:367` (`range: 0..0` for one-line fallback `Piece::Face` layout).
  - `breaks.rs`:
    - Compute byte offsets alongside char offsets in `Diff::of` (`char_bytes: Vec<usize>` for `e.text`), so `local_placed` returns `Option<Vec<FixedLine>>` with exact `range: Range<usize>` in `e.text` and `hyphen: bool`.
    - In `OwnWord::of(text, r, base_range, set)`: set `range` to byte range in `e.text`. In `own_break`: track `base` for each `\n`-split paragraph; for normal words `range = base + r.start..base + r.end`; for a hyphen split at byte `cut`, `head` gets `range = w.range.start..w.range.start + cut`, `synthetic_hyphen = true`, and `tail` gets `range = w.range.start + cut..w.range.end`; for an empty line (`cur.is_empty()`), `OwnLine::range = base..base`.
    - In `bidi_line`: when splitting trailing punctuation at `t`, `head.range = w.range.start..w.range.start + t`, `rest.range = w.range.start + t..w.range.end` (preserving `rest.synthetic_hyphen = w.synthetic_hyphen`).
    - In `own_layout` for `fixed`: pass each `FixedLine`'s `range` and `hyphen` through to its words (if `fx.hyphen`, the last word's `range.end` stops before the trailing `'-'` and `synthetic_hyphen = true`; empty fixed line gets `fx.range.clone()`).
  - `session/text.rs`:
    - In the installed `fixed` path: after `layout_runs(&joined.text, ...)`, remap each line `k`'s `line.range = fx[k].range.clone()` and remap every `g.cluster` from `joined` byte offset to `e.text` byte offset (`fx[k].range.start + (g.cluster - line_j_start).min(fx[k].range.len())`, marking the trailing synthetic hyphen glyph if `fx[k].hyphen` and `g.cluster - line_j_start == fx[k].range.len()`).
    - In `new_looks`: read `range` directly from `SetLines::Own { lines, .. }` (`lines[k].range`) or `SetLines::Installed(lay)` (`lay.lines[k].range`), slicing `e.text.get(range)` with zero calls to `caret::find`!
  - `caret.rs`:
    - `own_stops`: emit `Stop`s directly in `e.text` byte coordinates using each `word.range` (for a space between `prev` and `word`, `start = prev.range.end`, `end = word.range.start`; inside a word, cluster `(b0, b1)` maps to `word.range.start + b0.min(word.range.len()) .. word.range.start + b1.min(word.range.len())`, with `hyphen = word.synthetic_hyphen && b0 >= word.range.len()`). Return `(line.range.clone(), stops, x)`.
    - `installed_stops`: emit `Stop`s directly in `e.text` byte coordinates using `g.cluster` (for a cluster at `c` with text `t`, if `hyphen && c == line.range.end && t == "-"` emit `Stop { start: c, end: c, x0, x1, hyphen: true }`, else `Stop { start: c, end: (c + t.len()).min(line.range.end), x0, x1, hyphen: false }`). Return `(line.range.clone(), stops, x)`.
    - `kept_stops`: take `text: &str` (`e.text`) instead of `line_text`, iterating `"-".chars()` when `s.hyphen` else `letters(text.get(s.start..s.end)?).chars()`.
    - `caret_with`: remove `find`/`match_at`/`empty_line_at` completely; `CaretLine::start = u16_at[range.start]`, `CaretLine::end = u16_at[range.end]`.
    - Replace the two unit tests of the deleted `find` (`lines_are_found_in_the_text`, `a_line_is_found_only_after_whitespace`) and the three direct `empty_line_at(...)` calls with the new range/caret tests from Step 1 (keeping the `caret_for("caret-empty-line", "a \n\nb", ...)` test intact).
- [x] **Step 4:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` → PASS.
- [x] **Step 5:** Commit `"arch-07: carry text byte ranges on set lines and remove caret::find"`.

---

### Task 5: One `plan` step with two `Measure` adapters

Unifies the placement policy currently duplicated between `textedit/breaks.rs:288-390` (`own_layout`) and `session/text.rs:1184-1250` (`set_block`), fixing the drift where only the installed path asked `reach()` whether a one-line block may grow, and bringing `textedit/breaks.rs` under 1,000 production lines.

**Files:**
- Modify: `crates/edits-edit/src/textedit/set.rs` (`BoxPlan`, `Measure`, `plan`, `InstalledMeasure`)
- Modify: `crates/edits-edit/src/textedit/breaks.rs` (`OwnMeasure`, remove duplicated policy from `own_layout`)
- Modify: `crates/edits-edit/src/session/text.rs` (call `plan` in `set_block`)

**Interfaces:**
- Produces (in `crates/edits-edit/src/textedit/set.rs`):
  - `#[derive(Clone, Copy, Debug)] pub(crate) struct BoxPlan { pub(crate) x: f32, pub(crate) width: f32 }`
  - `pub(crate) trait Measure`:
    - `type Output;`
    - `fn orig_natural_width(&self, k: usize, orig: &Styled) -> Option<f32>;`
    - `fn try_fixed(&self, fixed: &[FixedLine], box_plan: BoxPlan, orig: &[OrigLine], as_file: &dyn Fn(usize) -> bool) -> Option<Self::Output>;`
    - `fn reflow(&self, text: &Styled, box_plan: BoxPlan, orig: &[OrigLine]) -> Self::Output;`
  - `pub(crate) fn plan<M: Measure>(e: &TextEdit, text: &Styled, orig_looks: &[Styled], fixed: Option<&[FixedLine]>, reach: &mut dyn FnMut() -> [bool; 2], measure: &M) -> (BoxPlan, M::Output)`
    1. Starts at `base_w = e.style.width.max(1.0)`, widens `width` across `orig_looks` using `measure.orig_natural_width(k, o)` (+ `indent` on line 0).
    2. Checks `grows` (`right` → `[true, false]`, `center` → `[true, true]`, else → `[false, true]`) and `stopped = extra > 0.0 && e.lines.len() == 1 && { let s = reach(); (grows[0] && s[0]) || (grows[1] && s[1]) }`.
    3. Computes `BoxPlan { x, width }` once (and stores it on `SetBlock::x` / `SetBlock::width` for BOTH paths!).
    4. When `fixed` is `Some(fx)`, tries `measure.try_fixed(fx, box_plan, &e.lines, &as_file)`; falls back to `measure.reflow(text, box_plan, &e.lines)`.
- Produces (in `crates/edits-edit/src/textedit/breaks.rs`):
  - `pub(crate) struct OwnMeasure<'a>` implementing `Measure<Output = Vec<OwnLine>>`:
    - `orig_natural_width`: returns `None` if `style.align == "justify"` or `!sets(orig, set)`, else `words.width + spaced(1.0)`.
    - `try_fixed`: checks each fixed line against `room + 0.01` (with `tightest.min(SQUEEZE)` for justify) or `as_file(k)`, then positions lines.
    - `reflow`: runs `own_break` (with the `SQUEEZE` retry if justified and line count grew past `orig.len()`), then positions lines.
- Produces (in `crates/edits-edit/src/textedit/set.rs`):
  - `struct InstalledMeasure<'a>` implementing `Measure<Output = edits_text::Layout>`:
    - `orig_natural_width`: `Some(edits_text::layout_runs(&orig.trimmed().text, &font_spans(&orig.trimmed(), true), &style, 0.0).width)`.
    - `try_fixed`: lays out `Styled::join(fixed)` at `1.0e6`, checks `l.width <= box_plan.width + 0.01 || as_file(k)`, sets `first`/`last`, remaps ranges and glyph clusters to `e.text`.
    - `reflow`: `edits_text::layout_runs(&e.text, &font_spans(text, false), &style, box_plan.width)`.

- [x] **Step 1: Write failing tests in `crates/edits-edit/src/textedit/set.rs`**
  - `one_line_own_block_respects_reach`: construct a one-line own-font edit whose measured original line slightly exceeds `e.style.width` (e.g., `e.style.width` reduced by 2 pt so `extra > 0.0`); verify:
    - When `reach` returns `[false, true]` (stopped on the right for a left-aligned block), `plan` keeps `box_plan.width == e.style.width` (does NOT widen past the stop) and wraps added text below instead — matching `InstalledMeasure`.
    - When `reach` returns `[false, false]` (unstopped), `plan` widens `box_plan.width` and updates `SetBlock::width` identically on both paths.
  - `plan_keeps_fixed_breaks_for_moved_only_and_reflows_when_overflowing`: tests both `OwnMeasure` and `InstalledMeasure` through `plan` (local change that fits stays fixed; local change that overflows falls back to `reflow`).
- [x] **Step 2:** Run `cargo test -p edits-edit textedit::set` → FAIL (`plan` / `Measure` missing).
- [x] **Step 3: Implement `plan`, `Measure`, `InstalledMeasure`, and `OwnMeasure`**
  - Move the shared widening / `reach` / fixed-vs-reflow policy into `textedit/set.rs::plan`.
  - Refactor `textedit/breaks.rs::own_layout` into `OwnMeasure` + private `place_own_lines(...)` helper (eliminating ~100 lines of duplicated policy from `breaks.rs`, bringing `breaks.rs` below 1,000 production lines!).
  - Replace the two separate placement blocks in `session/text.rs::set_block` with a single `let (box_plan, lines) = match own { Some(main) => ..., None => ... }` calling `plan(...)`.
- [x] **Step 4:** Verify `breaks.rs` production line count is `< 1,000`. Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` → PASS.
- [x] **Step 5:** Commit `"arch-07: unify own and installed placement behind plan and Measure"`.

---

### Task 6: Split `session/text.rs` into `textedit/model.rs`, `textedit/set.rs`, and `session/content_write.rs`

Completes the structural split so `session/text.rs` shrinks from 1,555 production lines to ~300 lines and every file in the paragraph-editing subsystem is strictly under 1,000 production lines.

**Files:**
- Create: `crates/edits-edit/src/textedit/model.rs` (~460 production lines)
- Create: `crates/edits-edit/src/session/content_write.rs` (~220 production lines)
- Modify: `crates/edits-edit/src/textedit/mod.rs` (`pub(crate) mod model;`)
- Modify: `crates/edits-edit/src/textedit/set.rs` (add `OwnMap`, `may_own`, `may_own_look`, `main_own`, `page_words_shape`, `looks_share`, `squash`, `subs_of`, `set_block`; ~560 production lines total)
- Modify: `crates/edits-edit/src/session/text.rs` (thin `Session` paragraph & grouping facade + `pub use crate::textedit::model::*;` + existing `#[cfg(test)] pub(crate) mod tests`; ~300 production lines)
- Modify: `crates/edits-edit/src/session.rs` (`mod content_write;`, keep all existing `pub use` re-exports intact)
- Modify: `crates/edits-edit/src/session/pages.rs` (`super::content_write::ContentEdits`)
- Modify: `crates/edits-edit/src/session/live.rs`, `crates/edits-edit/src/session/scan.rs` (update internal `super::text` imports if needed)

**Interfaces:**
- Public API of `edits_edit` and `edits_edit::session` is **100% unchanged** (every type previously exported from `session/text.rs` — `ParaStyle`, `OrigLine`, `HELD`, `TextEdit`, `StylePatch`, `SpanFormat`, `Substitution`, `Paragraph`, `SpanView`, `ParaLine` — is defined in `textedit/model.rs` and re-exported by `session/text.rs` and `session.rs`).
- Produces:
  - `textedit/model.rs`: pure paragraph data model (`ParaStyle`, `OrigLine`, `HELD`, `HELD_MSG`, `held_by_edit`, `TextEdit`, `StylePatch`, `SpanFormat`, `split_align`, `Substitution`, `Paragraph`, `SpanView`, `span_views`, `spans_of_views`, `ParaLine`).
  - `textedit/set.rs`: pure block setter & per-page setting cache (`OwnMap`, `may_own`, `may_own_look`, `main_own`, `subs_of`, `BoxPlan`, `Measure`, `plan`, `set_block`, `PageText`, `Laid`, `Other`, `line_boxes`, `over_runs`, `glyph_keys`).
  - `session/content_write.rs`: `ContentEdits`, `Session::draw_content_edits`, `Session::color_spaces`.
  - `session/text.rs`: `Session` paragraph/grouping commands (`paragraphs`, `paragraph_lines`, `page_word_shapes`, `split_paragraph`, `join_paragraphs`, `set_paragraph*`, `fallback_fonts`, `edit_of`, `page_text`, `page_text_for`, `grouped`, `grouped_by`, `page_fields`, `own_fonts`).

- [x] **Step 1:** Move model types and their methods from `session/text.rs` into `crates/edits-edit/src/textedit/model.rs`; register `pub(crate) mod model;` in `textedit/mod.rs`; re-export `pub use crate::textedit::model::*;` in `session/text.rs`.
- [x] **Step 2:** Move `OwnMap`, `may_own`, `may_own_look`, `main_own`, `page_words_shape`, `looks_share`, `squash`, `subs_of`, and `set_block` from `session/text.rs` into `crates/edits-edit/src/textedit/set.rs` (`set_block` becomes a free function `pub(crate) fn set_block(e: &TextEdit, owns: &OwnMap, reach: &mut dyn FnMut() -> [bool; 2]) -> SetBlock`, dropping the unused `&self` and `_c` parameters).
- [x] **Step 3:** Move `ContentEdits`, `Session::draw_content_edits`, and `Session::color_spaces` from `session/text.rs` into `crates/edits-edit/src/session/content_write.rs`; register `mod content_write;` in `session.rs` and update `session/pages.rs:770`.
- [x] **Step 4:** Verify production line counts of every touched file (must all be `< 1,000`):
  ```powershell
  foreach ($f in @(
    'crates/edits-edit/src/textedit/model.rs',
    'crates/edits-edit/src/textedit/set.rs',
    'crates/edits-edit/src/textedit/breaks.rs',
    'crates/edits-edit/src/textedit/write.rs',
    'crates/edits-edit/src/textedit/caret.rs',
    'crates/edits-edit/src/textedit/preview.rs',
    'crates/edits-edit/src/session/text.rs',
    'crates/edits-edit/src/session/live.rs',
    'crates/edits-edit/src/session/content_write.rs',
    'crates/edits-text/src/lib.rs'
  )) {
    $lines = Get-Content $f
    $idx = ($lines | Select-String -Pattern '^#\[cfg\(test\)\]' | Select-Object -First 1).LineNumber
    $prod = if ($idx) { $idx - 1 } else { $lines.Count }
    "$prod`t$f"
  }
  ```
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` → PASS.
- [x] **Step 6:** Commit `"arch-07: split session/text.rs into textedit/model, textedit/set and session/content_write"`.

---

### Task 7: Full gate verification and numbers

- [x] **Step 1:** Run workspace lint, typecheck, tests, and license check:
  ```powershell
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  cargo deny check licenses
  npm run lint
  npm run check
  ```
- [x] **Step 2:** Run every bench gate and compare against Task 0 baseline:
  - `edits-bench rewrite-check`
  - `edits-bench own-check`
  - `edits-bench text-type` (verify p95 <= 50 ms typical and <= 100 ms largest, no regression vs baseline)
  - `edits-bench style-check`
  - `edits-bench arabic-check`
  - `edits-bench arabic-forms-check`
  - `edits-bench scripts-check`
  - `edits-bench group-check`
  - `edits-bench content-check`
  - `edits-bench damage-check`
  - `edits-bench text-edit` smoke check
- [x] **Step 3:** Build release exe (`npx tauri build --no-bundle`) and run the UI and agent text-editing scenarios:
  - `UI_SINGLE_INSTANCE=1`: `tests/ui/textedit.json`, `textedit-live.json`, `textedit-font.json`, `textedit-fallback.json`, `textedit-style.json`, `textedit-select.json`
  - `node scripts/agent-drive.mjs tests/agent/spans.json $env:TEMP\arch07-agent`
- [x] **Step 4:** Record before/after bench results and production line counts in the PR/handoff summary.
