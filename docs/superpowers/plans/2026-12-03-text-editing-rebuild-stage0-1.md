# Text editing rebuild, stages 0 and 1 (restructure, selection): implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Move existing-text editing into its own `textedit` module with no change in behaviour (stage 0). Then make choosing what to edit exact: stricter paragraph grouping measured against hand-marked pages, hit testing by line, outlines of the exact lines, and split and join that the user controls (stage 1).

**Architecture:** `crates/edits-edit/src/textedit/` takes the reading, font, breaking and writing code out of `session/text.rs`, which keeps only the `Session` methods. Grouping stays in `content/layout.rs` (it is also used by checks), gains a per-line font, stricter rules and a record of unsure joins. User overrides (split and join) are a per-page-slot list in the session, applied after grouping by `textedit/group.rs`, and kept in undo and recovery like text edits. The front end hit-tests and outlines lines rather than paragraph boxes.

**Tech Stack:** Rust 1.88 (edits-edit, edits-bench, src-tauri), Svelte 5 and TypeScript (ui), node UI driver (`scripts/ui-drive.mjs`).

**Spec:** `docs/superpowers/specs/2026-12-03-text-editing-rebuild-design.md` (sections 5.1, 5.2, 5.5 and 6, stages 0 and 1).

**Scope:** Only stages 0 and 1. Stages 2 to 6 each get their own plan once the stage before has landed, because their interfaces depend on what these stages produce. The font-source and shaper traits (spec 5.1) arrive with their first real use in stage 2. Stage 0 adds the folder only: a trait with one implementer that changes nothing is not worth a review gate.

## Global Constraints

- Speed first: run `edits-bench core` and `edits-bench app` (release build) before Task 1 and after Task 6, and record both sets of numbers in the M11 notes. A regression blocks.
- PDFium only on the render thread. Nothing in this plan calls PDFium outside `Engine`.
- `unsafe` stays denied. No GPL or AGPL dependencies; `cargo deny check licenses` passes. No new dependencies are expected.
- Malformed PDFs must never crash or hang the app. Every new reader path returns `Option` or `Result`, and is run over `corpus/files/fuzzed` by `group-check`.
- Arabic text stays in logical order. Right-to-left lines are compared with `layout::from_start`, as today.
- New serde fields are `#[serde(default)]`: recovery files from 1.0 must still load.
- Before each commit: `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` and, for UI tasks, `npm run lint; npm run check`.
- Docs and interface text use plain, short sentences. New interface strings go in `ui/src/i18n.svelte.ts`. The interface is English only from 2026-11-29 (`docs/edits-fixes-v3.md` section 0); if the Arabic table still exists when you get there, give it the same keys.
- Script-written files use `newline=''` (no CRLF). Build Unicode escapes in code, never as literal escapes in files.
- Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **Overrides pointing at lines that are no longer there.** Examples: after the page is redacted, after OCR, or after undoing past the edit that made the line. Expected: the override is skipped and no error is raised. Test: `overrides_for_missing_lines_are_ignored` (Task 4).
2. **Splitting or joining a block that already has a text edit.** Expected: refused with the message "Save or undo the edit to this paragraph first". Nothing changes. Test: `split_refused_on_an_edited_paragraph` (Task 4).
3. **Joining lines that are not neighbours** (another column, another direction, a line in between). Expected: refused with "These lines cannot be one paragraph". Test: `join_refused_across_columns` (Task 4).
4. **Right-to-left lines, and pages with /Rotate or a rotated view.** Expected: line outlines sit on the ink and hit testing picks the line under the pointer. Tests: `lines_cross_as_rotated_fractions` (Task 5) and the RTL and rotated steps of `tests/ui/textedit-select.json` (Task 6).
5. **Dense pages** (thousands of lines, `latin-text-2000p`, maths-heavy LaTeX). Expected: hover never lags. Hit testing is a linear scan of cached line rects with no IPC per move. Test: the `textedit-select.json` step that times 200 hover calls, which must take under 20 ms in total (Task 6).

---

### Task 1: Move text editing into `textedit/`, same behaviour (stage 0)

**Files:**
- Create: `crates/edits-edit/src/textedit/mod.rs`, `read.rs`, `fonts/mod.rs`, `fonts/own.rs`, `fonts/installed.rs`, `breaks.rs`, `write.rs`
- Modify: `crates/edits-edit/src/lib.rs` (add `mod textedit;`), `crates/edits-edit/src/session/text.rs` (keep the types, `impl Session`, `draw_content_edits` orchestration and tests), `docs/milestones.md` (add M11)

**Interfaces:**
- Produces (all `pub(crate)` unless already `pub`):
  - `textedit::read::read_paragraphs(c: &PageContent, lay: &Layout) -> Vec<(Paragraph, Vec<OrigLine>)>` (moved from text.rs:478, unchanged)
  - `textedit::read::{key, forced_breaks, over_picture, join_lines, join_ranges, align_name}`
  - `textedit::fonts::installed::{family_for, arabic_family, squash}`
  - `textedit::fonts::own::{OwnFont, OwnFonts, learn_spacing, Kerns, Ligatures}`
  - `textedit::breaks::{own_layout, own_break, hyphen_points, tightest_space, local_lines, OwnLine, OwnWord, BrokenLine}`
  - `textedit::write::{own_ops, pdf_name, FONT_RES}`
- The public types `ParaStyle`, `Paragraph`, `OrigLine`, `TextEdit` and `StylePatch` stay in `session/text.rs`. Their paths are re-exported from `session.rs:48` and must not change.

- [ ] **Step 1: Record the baseline.** Build the release app (`npx tauri build --no-bundle`), then run and save the output to `C:\Users\jousef\AppData\Local\Temp\claude\s\502522479429\scratchpad\baseline\`:
  - `edits-bench core` and `edits-bench app`
  - `rewrite-check`, `own-check`, `content-check`, `damage-check`, `arabic-check` and `text-check`
  - `tests/ui/textedit.json`, `textedit-font.json` and `textedit-ar.json`, each into its own output folder
- [ ] **Step 2: Move the code.** Move each function and type listed under Produces to its file, without changing any body. Widen visibility only as far as `pub(crate)`. `session/text.rs` imports from `crate::textedit`.
- [ ] **Step 3: Verify identical behaviour.** Run `cargo test --workspace` (every existing test passes untouched). Rerun the six checks from Step 1; each output must match the baseline line for line, apart from timings. Rerun the three UI scenarios; their logs must match.
- [ ] **Step 4: Add M11 to `docs/milestones.md`.** Put it before "After 1.0", titled "M11: Text editing rebuild", with one box per spec stage 0 to 6, the spec's "Done when" for each, and a link to the spec. Tick stage 0.
- [ ] **Step 5: Commit.** Message: `M11 stage 0: text editing code in its own module`.

### Task 2: `edits-bench group-check` and hand-marked pages

**Files:**
- Create: `crates/edits-bench/src/group_check.rs`, `tests/groups/*.json` (one per page), `tests/groups/README.md`
- Modify: `crates/edits-bench/src/main.rs` (commands `group-check` and `group-mark`)

**Interfaces:**
- Consumes: `edits_edit::content::{page_content, layout::layout}`.
- Produces:
  - `group-mark FILE PAGE OUT` writes `OUT.json` (the current grouping in the golden format) and `OUT.png` (the existing `content FILE PAGE OUT.png` drawing).
  - `group-check [DIR]` scores every `tests/groups/*.json`, prints one line per page (`file page exact/total`) and a total, and exits 1 under 97%.
- Golden format. Lines are given by their `logical` text and listed top to bottom; a block's lines are listed first line first:
  ```json
  {"file": "word/report-calibri.pdf", "page": 0,
   "blocks": [["Quarterly report"], ["Sales rose by 12% in the", "third quarter, led by ..."]]}
  ```
- Scoring: match each golden line to the page's lines by equal `logical` text, taking the first unused match in top-to-bottom order. A golden block is **exact** when one found paragraph has exactly its lines. If a golden line is not found, the page is reported as stale rather than scored.

- [ ] **Step 1: Write the unit test** `golden_scoring_counts_exact_blocks` in `group_check.rs`. Use a `Layout` built from `pdf_with` (the `content::tests` helper) with two paragraphs, against a golden that has one block right and one split wrongly. Assert the score is `(1, 2)`.
- [ ] **Step 2: Run it** with `cargo test -p edits-bench golden_scoring`. Expected: FAIL (no function).
- [ ] **Step 3: Implement** `fn score(lay: &Layout, golden: &Golden) -> Result<(usize, usize), Stale>`, plus the two commands.
- [ ] **Step 4: Run** `cargo test -p edits-bench golden_scoring`. Expected: PASS.
- [ ] **Step 5: Mark 40 pages.** For each page, run `group-mark`, look at the PNG, and correct the JSON by hand so blocks are what a reader would call paragraphs: headings, captions, list items and table cells each on their own. Take:
  - 12 from `corpus/files/word`, including all six Arabic Word documents
  - 8 from `corpus/files/latex`
  - 12 from `corpus/files/real`
  - 8 from `corpus/files/forms`

  Write `tests/groups/README.md`: what a block is, how to add a page, and the 97% gate.
- [ ] **Step 6: Run `group-check` on today's grouping** and put the score in the M11 notes as the stage 1 baseline. A score under 97% is expected here; Task 3 raises it.
- [ ] **Step 7: Commit.** Message: `M11: group-check with 40 hand-marked pages`.

### Task 3: Stricter grouping, with unsure joins recorded

**Files:**
- Modify: `crates/edits-edit/src/content/layout.rs` (`Line`, `Paragraph`, `layout`, `paragraphs`, tests)

**Interfaces:**
- Produces:
  - `Line::font: String`: the `/BaseFont` name (subset tag removed, as `Font::name`) of the run that most of the line's non-blank glyphs are in, with `",Bold"` appended when that font is bold. Set in `layout()` after the lines are made.
  - `Paragraph::unsure: Vec<usize>`: positions `k` in `Paragraph::lines` (with `k >= 1`) where joining line `k` to line `k-1` was unsure.
  - `pub(crate) fn paragraph(lines: &[Line], ids: Vec<usize>) -> Paragraph`, so Task 4 can rebuild split and joined blocks.
- The rules, added to the candidate loop in `paragraphs`:
  - **Size:** a size difference over `0.10 * em` rejects the join (was 0.15).
  - **Font:** when both lines have more than 3 characters and `l.font != last.font`, the join is rejected. This is a heading in the body size.
  - **Spacing:** when `para.len() >= 2` and `gap > 1.5 * spacing`, the join is rejected. This keeps the existing steady-spacing test.
- A join is **unsure** when any of these holds:
  - `para.len() == 1` (no spacing known yet) and `gap > 1.4 * em`
  - the join was accepted only by `centres` or `ends`, not `starts` or `indented_first`
  - `|gap - spacing|` is between `0.08 * em` and the `0.15 * em` limit

- [ ] **Step 1: Write the failing tests** in `layout.rs`, using the `lay()` helper:
  - `a_heading_in_the_body_size_and_another_font_stands_apart`: `F1` (Helvetica) at 10 pt, a line "Results" drawn in `F2` (Helvetica-Bold) at 10 pt, then two body lines in `F1` at 12 pt leading. Expect 2 paragraphs. Add `F2` to the test resources next to `HELV`.
  - `a_small_size_change_ends_a_paragraph`: lines at 10 and 11 pt with steady 12 pt leading. Expect 2 paragraphs.
  - `loose_first_joins_are_marked_unsure`: two lines at 10 pt, 15 pt apart. Expect 1 paragraph with `unsure == vec![1]`.
- [ ] **Step 2: Run** `cargo test -p edits-edit layout::tests`. Expected: the three new tests FAIL and the existing ones pass.
- [ ] **Step 3: Implement** `Line::font`, the three rules and `unsure` as specified above.
- [ ] **Step 4: Run all checks.** Run `cargo test --workspace`; all tests pass, including `session::text` tests unchanged. Then run:
  - `edits-bench group-check`: at least 97%
  - `content-check`: glyphs placed at least the baseline's 99.16%, and lines in PDFium's text not lower
  - `damage-check`: zero changes outside edits
  - `rewrite-check` and `own-check`: not lower than the baseline

  If `group-check` is under 97%, tune the thresholds, never the goldens. A golden may change only if it was marked wrong, with the reason given in the commit message.
- [ ] **Step 5: Commit.** Message: `M11 stage 1: stricter paragraph grouping (group-check N%)`.

### Task 4: Split and join that the user controls, in the session

**Files:**
- Create: `crates/edits-edit/src/textedit/group.rs`
- Modify:
  - `crates/edits-edit/src/session/pages.rs` (`PageSlot::groups`, `same_layout` and `content_keys`)
  - `crates/edits-edit/src/session.rs` (`group_lists` in `Session`, in the recovery struct at :245 and in restore at :445)
  - `crates/edits-edit/src/session/text.rs` (apply the overrides wherever `layout(&c)` feeds `read_paragraphs`: `paragraphs`, `paragraph_lines`, `set_paragraph` and `draw_content_edits`)
  - `crates/edits-edit/src/session/scan.rs`, if it reads paragraphs

**Interfaces:**
- Produces:
  ```rust
  // textedit/group.rs
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub enum GroupOverride {
      /// The line whose first glyph is this key starts a new block.
      Split { line: [u32; 3] },
      /// The block starting with `lower` joins the block ending with `upper`.
      Join { upper: [u32; 3], lower: [u32; 3] },
  }
  pub(crate) fn apply(c: &PageContent, lay: &mut Layout, ov: &[GroupOverride]);
  ```
  - `PageSlot::groups: Option<u32>` (`#[serde(default)]`): an index into `Session::group_lists: Vec<Arc<Vec<GroupOverride>>>`.
  - `Session::split_paragraph(&mut self, index: u32, line: &str) -> Result<(), EditError>`. `line` is a line key `"s.o.g"`, the same form as `Paragraph::id`.
  - `Session::join_paragraphs(&mut self, index: u32, upper: &str, lower: &str) -> Result<(), EditError>`. `upper` and `lower` are the two blocks' ids; the join links the upper block's last line to the lower block's first line.
  - `Paragraph::lines: Vec<ParaLine>` and `Paragraph::unsure: Vec<usize>`, both `#[serde(default)]`, where `pub struct ParaLine { pub key: String, pub bbox: [f32; 4] }` (user space).
- Rules:
  - Each call pushes a new list and changes the slot through `set_order`, so it is one undo step through `Command::Pages`.
  - A slot that differs only in `groups` is not a layout change, and `content_keys` does not list it: nothing is redrawn.
  - `apply` skips an override whose key matches no line.
  - A join is valid only when `lower`'s first line is the next line below `upper`'s last line, in the same direction, with an overlap along the baseline greater than 0, and with no other line between them in that overlap. Otherwise it fails with `EditError::Pages("These lines cannot be one paragraph")`.
  - Either call fails with `EditError::Pages("Save or undo the edit to this paragraph first")` when any block involved has a `TextEdit` in the slot's text list.
  - Rebuilt blocks use `layout::paragraph`, and `unsure` is cleared at the split or join point.

- [ ] **Step 1: Write the failing tests** in `session/text.rs`, with `pdf_with` and `temp` as the existing tests do:
  - `a_split_makes_two_paragraphs_and_undo_restores_one`: a 4-line paragraph, then split at line 3. Expect 2 paragraphs with first texts "line one" and "line three". After `s.undo()`, expect 1.
  - `a_join_makes_one_and_survives_recovery`: a heading and a body, then join. Expect 1 paragraph. Round-trip `s.recovery()` into a new session; still 1.
  - `split_refused_on_an_edited_paragraph`: `set_paragraph_text`, then split. Expect `Err` with the message above, and the paragraph count unchanged.
  - `join_refused_across_columns`: the two-column source from `columns_split_and_paragraphs_form`; join left to right. Expect `Err("These lines cannot be one paragraph")`.
  - `overrides_for_missing_lines_are_ignored`: call `group::apply` with `Split { line: [9, 9, 9] }`. Expect the paragraphs equal to having no overrides.
  - `paragraphs_list_their_lines`: a 3-line paragraph has `lines.len() == 3`, each `bbox` inside the paragraph's `bbox`, and `lines[0].key == id`.
- [ ] **Step 2: Run** `cargo test -p edits-edit session::text`. Expected: the new tests FAIL.
- [ ] **Step 3: Implement** as specified under Interfaces.
- [ ] **Step 4: Run the checks.** `cargo test --workspace` passes. `damage-check` and `rewrite-check` give the same results as after Task 3.
- [ ] **Step 5: Commit.** Message: `M11 stage 1: split and join paragraphs (undo, recovery)`.

### Task 5: Lines, unsure joins, split and join across the IPC

**Files:**
- Modify: `src-tauri/src/textedit.rs`, `src-tauri/src/lib.rs` (register the commands at :302), `ui/src/api.ts` (:646-697)

**Interfaces:**
- Consumes: `Session::{split_paragraph, join_paragraphs}`, `Paragraph::{lines, unsure}` (Task 4).
- Produces:
  - Rust: `ParagraphView::lines: Vec<LineView>` with `pub struct LineView { pub key: String, pub rect: [f32; 4] }` (page fractions: left, top, right, bottom, /Rotate applied, converted with `engine.to_fractions` as `rect` is today), and `ParagraphView::unsure: Vec<usize>`.
  - Commands: `paragraph_split(doc, page, line: String) -> Changed` and `paragraph_join(doc, page, upper: String, lower: String) -> Changed`. Both return through `changed(engine, doc, s, vec![page], None)`.
  - TypeScript: `LineView { key: string; rect: [number, number, number, number] }`, `ParagraphView.lines: LineView[]`, `ParagraphView.unsure: number[]`, `paragraphSplit(doc, page, line)` and `paragraphJoin(doc, page, upper, lower)`.

- [ ] **Step 1: Write the failing test** `lines_cross_as_rotated_fractions` in `src-tauri/src/textedit.rs`. It covers the pure helper `fn rect_from_corners(a: [f32; 2], b: [f32; 2]) -> [f32; 4]`, which takes two opposite corners already converted by `engine.to_fractions` and returns left, top, right, bottom. Under /Rotate 90 or 270 the corners arrive swapped, so assert `rect_from_corners([0.9, 0.1], [0.7, 0.3]) == [0.7, 0.1, 0.9, 0.3]`. (Rotation itself is the engine's and already tested in `edits-core`; `PageMap` is crate-private there.)
- [ ] **Step 2: Run** `cargo test -p edits textedit`. Expected: FAIL.
- [ ] **Step 3: Implement.** Add `rect_from_corners` and use it for the paragraph and line rects (one `to_fractions` call per paragraph, with all its line corners in the same vector). Add the two commands and their TypeScript wrappers.
- [ ] **Step 4: Run the checks.** `cargo test --workspace; npm run lint; npm run check`, all passing. Then `node scripts/ui-drive.mjs corpus/files/word/report-calibri.pdf tests/ui/textedit.json OUT` gives the same log as the baseline.
- [ ] **Step 5: Commit.** Message: `M11 stage 1: paragraph lines and split/join commands`.

### Task 6: Hit testing by line, line outlines, Alt+click split and join, unsure marks

**Files:**
- Modify: `ui/src/textedit.ts` (`at`, `hover`, `down`, plus the new helpers), `ui/src/app.css` (`.tline`, `.tline.unsure-gap`, `.tsplit`), `ui/src/i18n.svelte.ts`, `docs/user-guide.md` (Edit text section), `docs/milestones.md` (tick stage 1, write the notes)
- Create: `tests/ui/textedit-select.json`

**Interfaces:**
- Consumes: `ParagraphView.lines` and `ParagraphView.unsure`, `paragraphSplit` and `paragraphJoin` (Task 5).
- Behaviour:
  - **`at(page, fx, fy)`** returns the paragraph of the nearest line whose rect, grown by `0.004` on each side, contains the point. Nearest means the smallest distance from the point to the rect's centre line (its vertical middle). It returns `null` when there is no such line. Paragraph areas no longer decide.
  - **Hover** draws one `.tline` box per line of the hovered paragraph, in place of the single `.tpara` box. `.tpara` is removed from the code and from `app.css`. Refused paragraphs keep the `refused` class on each box.
  - **Unsure marks.** For each index in `unsure`, a `.tsplit` button sits at the gap above that line, at the left edge (the right edge for `rtl`). Its `aria-label` is `t("etext.split")` = "Split the paragraph here". Clicking it calls `paragraphSplit` with that line's key.
  - **Alt+click with the Edit text tool**, before or while a paragraph is open:
    - On a line of the open (or hovered) paragraph that is not its first line, it splits there.
    - On the first line of the paragraph directly below it, it joins that paragraph to this one: `paragraphJoin(upper.id, lower.id)`.
    - Otherwise it does nothing.

    After either, the code calls `forget([page])` and `host.changed(c)`. An error message from Rust is shown through `host.error`.
  - **No IPC on mouse moves.** Hover uses the cached `paragraphs(page)` promise.
- Interface strings:
  - `etext.split`: "Split the paragraph here"
  - `etext.tip.alt`: "Alt+click a line to split or join paragraphs"
  - Show the `etext.tip.alt` tip once, through the existing tips mechanism.

- [ ] **Step 1: Write the UI scenario** `tests/ui/textedit-select.json` in the style of `textedit.json`, run on `corpus/files/word/report-calibri.pdf`. Each step logs and must give the stated result:
  1. Hover the middle of paragraph 2's second line. The number of `.tline` elements equals `__p[2].lines.length`.
  2. Hover a point inside paragraph 1's box but outside every line, if the page has one; otherwise the gap between two paragraphs. No `.tline` is shown.
  3. Alt+click paragraph 2's third line. The paragraph count goes up by 1, and `Undo` brings it back.
  4. Alt+click the first line of the paragraph below a heading. The heading and paragraph become one, and `Undo` restores them.
  5. Time 200 calls of `__viewer.textEdits.hover(0, fx, fy)` over a grid. Total under 20 ms.
  6. Open `corpus/files/word/ar-report-arial.pdf` (`{"launch": FILE}`). Hover an Arabic line. The `.tline` boxes cover the line's ink (screenshot `select-rtl`).
  7. Rotate the view 90° (the View tab's rotate button). Hover a line; it is outlined on its ink (screenshot `select-rotated`).
- [ ] **Step 2: Run it** with `node scripts/ui-drive.mjs corpus/files/word/report-calibri.pdf tests/ui/textedit-select.json OUT`. Expected: steps 1 to 4 fail (no `.tline`, no Alt handling).
- [ ] **Step 3: Implement** the behaviour, styles and strings above. Colours come from existing CSS variables, sizes follow the 4 px grid, and there are no `:has()` selectors or animations.
- [ ] **Step 4: Run the UI tests.** Run `textedit-select.json` (all seven steps as stated; look at both screenshots). Run `textedit.json`, `textedit-font.json` and `textedit-ar.json`, which must match the baseline except for hover boxes in their screenshots. Run `tests/ui/design.json`, which must list no new control without a hover rule.
- [ ] **Step 5: Benchmarks and checks.** Run `edits-bench core` and `edits-bench app` on the release build and compare with the Task 1 baseline. Neither may regress beyond run-to-run noise; use three sets of 5 runs, as the M10 notes do. Run `group-check` (at least 97%), `damage-check` (zero) and `cargo deny check licenses`.
- [ ] **Step 6: Update the docs.**
  - **User guide:** a short section on choosing what to edit (line outlines, Alt+click, the split mark).
  - **Milestones:** tick M11 stage 1, with notes giving the `group-check` before and after, the benchmark numbers and the UI tests run.
  - **`CLAUDE.md`:** in the "Content model (M7)" note, add the `textedit/` folder, `group-check`, and `tests/ui/textedit-select.json`.
- [ ] **Step 7: Commit.** Message: `M11 stage 1: choose exactly what to edit (line outlines, split and join)`.
