# Text editing rebuild, stage 1 finished and stage 2 (fonts per character): implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Finish M11 stage 1, so `group-check` reaches 97% overall with the form's fields telling labels from fields. Then build stage 2: each character keeps the file's font when that font can draw it, and only the missing letters fall back through a chain of fonts.

**Architecture:** Stage 1 takes over the uncommitted "room beside one-line blocks" work. It adds an overall gate and an over-join report to `group-check`, and feeds widget boxes from `forms.rs` into `content::layout` grouping as a new border kind. Stage 2 adds `textedit/fonts/` sources behind a `FontSource` trait, in this order: own, the paragraph's family, the metric table, the nearest font for the script, then Plex. A `FontResolver` cuts text into fallback units: clusters, or words in joining scripts. The own-font path then writes several font runs per line: the file's codes, plus fallback pieces embedded as Type0/CIDFontType2 subsets through `edits_text::pdf_text_fonts`. The installed path gets the same chain through a new `edits_text::layout_runs`. A small note in the editor names each substitution.

**Tech Stack:** Rust 1.88 (edits-edit, edits-text, edits-bench, src-tauri), rustybuzz and ttf-parser, Svelte 5 and TypeScript (ui), node UI driver (`scripts/ui-drive.mjs`).

**Spec:** `docs/superpowers/specs/2026-12-03-text-editing-rebuild-design.md` (5.1, 5.2, 5.3, 5.7 and 6, stages 1 and 2). Earlier plan: `docs/superpowers/plans/2026-12-03-text-editing-rebuild-stage0-1.md`.

**Scope:** Only stage 1, finished, and stage 2. Stages 3 to 6 (the engine-drawn editor, styled spans, Arabic in the file's own font, more scripts) get their own plans later. Spec files that belong to those stages are not created here: `shape.rs` and the `Shaper` trait come with stage 5's learned-codes shaper, `own_forms.rs` with stage 5, and `preview.rs` with stage 3.

## Rulings on the spec

- **Forms gate.** The spec's bar is 97% of blocks exact overall. The current scores are documents at 637 of 642 and forms at 393 of 445. Reaching 1,055 of 1,087 needs forms at 418 of 445, which is 94%. The forms gate rises to at least 94%. If forms reach 97%, they are gated like every other folder. 97% on forms alone is not required.
- **The own font and joining scripts in stage 2.** Step 1 of the chain covers no letters of joining scripts until stage 5 learns their forms. Right-to-left paragraphs keep the installed path, as today.
- **"The same family, installed."** Source 1 is `ParaStyle::family`, which `family_for` and `arabic_family` choose as they do today. `family_for`'s alias list moves into the metric table, and both use that table.
- **Size matching.** The reference is source 0's x-height, or its alef height for joining-script units. The scale is clamped to between 0.8 and 1.25. When either height is unknown, the scale is 1.0.
- **When the own path is used.** It is used when the own font covers at least 50% of the new text's non-space characters (`OWN_SHARE`). Below that, the block takes the installed path, as today. This keeps a rewrite from becoming a ransom note in a tiny subset.
- **/ActualText (5.7).** It is not needed in stage 2. Fallback glyphs map one to one through their ToUnicode, and own ligatures map through the file's own map. It comes with stage 5's learned forms.

## Global Constraints

- **Speed first.** Run `edits-bench core` and `edits-bench app` on a release build at the start of Task 1, after Task 3 and after Task 9. Record the numbers in the M11 notes. A regression blocks.
  - `target/release/edits-bench.exe core corpus/files/synthetic/latin-text-2000p.pdf corpus/files/synthetic/vector-heavy-5p.pdf`, two runs.
  - `target/release/edits-bench.exe app --exe target/release/edits.exe corpus/files/synthetic/latin-text-2000p.pdf`, three runs, interleaved with the baseline copies that Task 1 saves.
- PDFium only on the render thread. Nothing in this plan calls PDFium outside `Engine`.
- `unsafe` stays denied. No GPL or AGPL code. Shaping stays rustybuzz and font reading stays ttf-parser. `cargo deny check licenses` passes. The only new direct dependencies are `unicode-segmentation = "1"` and `unicode-script = "0.5"` in edits-text. Both are already in `Cargo.lock` and are MIT/Apache.
- Installed fonts are embedded only when `edits_text::system::embeddable` allows it. `edits_text::load` already refuses others. A source whose face does not load is left out of the chain.
- Arabic is never written without shaping, and text stays in logical order.
- Malformed PDFs never crash or hang. Every new reader path returns `Option`, `Result` or an empty list, and is run over `corpus/files/fuzzed`.
- New serde fields are `#[serde(default)]`. Recovery JSON from 1.0 (tag `v1.0.0`) still loads.
- **Anti-goals:**
  - `damage-check` stays at zero changes outside edits.
  - `own-check`, `rewrite-check`, `text-edit`, `content-check` and `arabic-check` give no worse result than the Task 1 baseline.
- Before each commit, run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`. For UI tasks, also run `npm run lint; npm run check`.
- UI changes come with a scenario under `tests/ui`, run with `node scripts/ui-drive.mjs FILE tests/ui/<scenario>.json OUTDIR` on the release build.
- Interface strings go in `ui/src/i18n.svelte.ts`, with the same keys in the English and Arabic tables. Plain, short sentences.
- Build Unicode escapes in code, never as literal escapes in files, and check new files with `od -c`. Script-written files use `newline=''`. Write content with backslashes using the editor tool, not shell heredocs.
- **Commit hygiene.**
  - The tree may hold unrelated changes, such as `docs/superpowers/plans/2026-12-04-english-ocr.md`. Stage files by name only, and never use `git add -A` or `git add .`.
  - Commit messages start with `M11: ` and end with the line `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **A letter no installed font has**, such as a CJK character on a machine without CJK fonts, or a private-use character. Expected: the chain ends at Plex, the save works, nothing panics, and the note names Plex. Tests: `unknown_letters_go_to_the_last_source` (Task 6) and `a_letter_no_font_has_still_saves` (Task 7).
2. **An installed same-family font whose licence forbids embedding**, or a family that is not installed. Expected: that source is skipped, the next one draws the letter, and nothing restricted is embedded. Test: `a_source_that_cannot_load_is_left_out` (Task 6).
3. **A broken /AcroForm**: widgets without /Rect, a /Rect of three numbers, or widgets naming another page. Expected: grouping falls back to no fields, with no panic and no error shown. Tests: `field_boxes_of_a_broken_form_are_empty` (Task 3) and the fuzzed-corpus pass in `group-check` (Task 3).
4. **A fallback letter typed into a justified line, or one that makes the line overflow.** Expected: the line breaks again inside the block's width and nothing outside the block changes. Test: `a_fallback_letter_in_a_justified_line_keeps_the_width` (Task 7), plus `damage-check`.
5. **Fast typing while the note is fetched.** Expected: the note always matches the final text, with at most one request in flight and no stale note left. Test: step 4 of `tests/ui/textedit-fallback.json` (Task 9).

---

### Task 1: Take over the "room beside one-line blocks" work

The tree holds unfinished stage 1 work, uncommitted, in four files:
- `content/layout.rs` gains `Layout::walls`.
- `textedit/read.rs` gains `reach`, and one-line blocks grow into the room beside them.
- `session/text.rs` widens the box when the installed face sets wider. It has two new tests.
- `edits-bench/src/content_check.rs` allows that x range in `damage-check`.

This task checks that work, closes one gap, tests it and commits it. Do not discard it.

**Files:**
- Modify: `crates/edits-edit/src/textedit/read.rs` (`reach`, tests), `crates/edits-edit/src/session/text.rs` (`draw_content_edits` widening, tests), `crates/edits-edit/src/content/layout.rs`, `crates/edits-bench/src/content_check.rs`

**Interfaces:**
- Produces:
  - `pub(crate) struct Reach { pub(crate) left: f32, pub(crate) right: f32, pub(crate) stopped: [bool; 2] }` in `textedit/read.rs`. `stopped[0]` is true when other text or a wall limits the left side, and `stopped[1]` the right.
  - `pub(crate) fn reach(lay: &Layout, line: &Line) -> Reach` replaces today's `(f32, f32)` return. `read_paragraphs` uses `left` and `right` as now.
  - `Layout::walls: Vec<[f32; 3]>` (x, bottom, top), as in the diff.
- **Widening rule.** In `draw_content_edits`, the installed-face widening of a one-line block may pass `e.style.width` only on a side where `reach` is not stopped. On a stopped side, the line wraps downwards (spec 5.6). To find the reach at draw time, look up the edit's first line in `self.grouped(index, &c)` by its first glyph key (`group::line_of`).

- [ ] **Step 1: Record the baseline.**
  1. Build the tree as it is: `npx tauri build --no-bundle` and `cargo build --release -p edits-bench`.
  2. Copy `target/release/edits.exe` to `target/release/edits-base.exe`, and `edits-bench.exe` to `edits-bench-base.exe`, for interleaved runs later.
  3. Run `core` and `app` (see Global Constraints) and save the output to `$env:TEMP\edits-m11-s12\baseline\`.
  4. Take the checks' baseline from HEAD without the four files. Run `git stash push -- crates/edits-edit/src/content/layout.rs crates/edits-edit/src/textedit/read.rs crates/edits-edit/src/session/text.rs crates/edits-bench/src/content_check.rs`, then `cargo build --release -p edits-bench`.
  5. Run `group-check`, `own-check`, `rewrite-check`, `damage-check`, `content-check`, `arabic-check` and `text-check`, saving each output.
  6. Then run `git stash pop` and confirm that `git status` shows the four files modified again.
- [ ] **Step 2: Write the failing tests.**
  - In a new `#[cfg(test)] mod tests` in `read.rs`, write `reach_stops_at_text_and_walls`:
    - The page: two stroked boxes side by side (`70 690 180 20 re S 250 690 180 20 re S`), "Name:" at (72, 695) and other text at (300, 695), both in `/F1 10 Tf`.
    - For the "Name:" line, assert `(r.right - 248.0).abs() < 0.5` (the wall at 250, less 0.2 em), `r.stopped == [false, true]` and `r.left == line.start`.
  - In `session/text.rs`, write `a_label_grows_only_to_its_wall`, on the same page:
    - Make two edits. The first sets "Name:" to "Name and surname of the applicant" (own font). The second sets it to "Name and surname of the applicant \u{2192}" (installed path).
    - After each save, every glyph of the edited block has `x < 250`, and the glyphs at x ≥ 300 are unchanged.
- [ ] **Step 3: Run** `cargo test -p edits-edit -- reach_stops_at_text_and_walls a_label_grows_only_to_its_wall`. Expected: both FAIL. The first fails to compile because there is no `Reach`. The second fails on the installed edit, which runs past the wall.
- [ ] **Step 4: Implement** `Reach` and the widening rule above. Check the diff while you are in it:
  - `reach` mirrors right-to-left lines (`(-r, -l)`) and is not applied to invisible lines.
  - `damage-check`'s allowance stays inside the block's own reach, and is never the whole page width.
- [ ] **Step 5: Run the tests and checks.**
  - `cargo test --workspace` passes, including `a_title_grows_into_the_room_beside_it` and `a_word_set_in_a_wider_font_is_not_broken`.
  - `damage-check` reports zero changes outside edits.
  - `rewrite-check`, `own-check`, `content-check` and `arabic-check` are not worse than the Step 1 baseline.
  - `group-check` is unchanged (1,030 of 1,087).
- [ ] **Step 6: Commit** the four files and the tests by name. Message: `M11: one-line blocks grow into the room beside them, up to text or a border`.

### Task 2: `group-check` gates the overall share and reports over-joins

**Files:**
- Modify: `crates/edits-bench/src/group_check.rs`, `tests/groups/README.md`

**Interfaces:**
- Produces:
  - `pub struct FoundLine { pub text: String, pub para: usize, pub start: f32, pub end: f32, pub size: f32, pub font: String }`. `Found::lines` becomes `Vec<FoundLine>`, and `start` and `end` come from `Line::start` and `Line::end` on the page, unmirrored.
  - `#[derive(Debug, PartialEq, Default)] pub struct Score { pub exact: usize, pub total: usize, pub crossing: usize, pub headings: usize }`.
  - `pub fn score(found: &Found, golden: &Golden) -> Result<Score, Stale>`.
  - `const OVERALL: f64 = 0.97`.
  - `fn passes(folders: &BTreeMap<String, (usize, usize)>, overall: (usize, usize), crossing: usize, headings: usize) -> bool`.
- **Over-joins.** A found paragraph that holds lines of two or more marked blocks is an over-join. Each over-join is counted once, in each class it falls in:
  - **crossing:** two of its lines from different marked blocks do not overlap along x (`a.end <= b.start || b.end <= a.start`).
  - **headings:** one of the marked blocks it touches has one line, and that line's `size` is at least 1.1 times the median size of the other lines it touches, or its `font` is not empty and differs from every other non-empty `font` it touches.
- **Output.** Keep today's lines. Add `overall: E/T (P%, gate 97%)` and `over-joins: N cross a column, M take in a heading`. The check fails when the overall share is under 97%, when any document folder is under 97%, when forms are under their floor, or when `crossing` or `headings` is above 0.

- [ ] **Step 1: Write the failing tests** in `group_check.rs`:
  - Update `golden_scoring_counts_exact_blocks` to expect `Score { exact: 1, total: 3, crossing: 0, headings: 0 }`.
  - `a_block_across_columns_is_counted`: found lines "a" (start 72, end 250) and "b" (start 300, end 500) in one paragraph. The marked blocks are `[["a"], ["b"]]`. Expect `crossing == 1` and `headings == 0`.
  - `a_block_that_takes_in_a_heading_is_counted`: "Results" at size 14 and "body one" and "body two" at size 10, all in one paragraph. The marked blocks are `[["Results"], ["body one", "body two"]]`. Expect `headings == 1`.
  - `the_overall_share_is_gated`: `passes` with word 100/100, forms 88/100 and overall (188, 200) is false. With overall (194, 200) it is true. Any `crossing > 0` makes it false.
- [ ] **Step 2: Run** `cargo test -p edits-bench group_check`. Expected: FAIL, because `Score` and `FoundLine` do not exist.
- [ ] **Step 3: Implement** the types, the scoring and the gates as specified. In the README, add the overall 97% gate and the two over-join rules.
- [ ] **Step 4: Run** `cargo test -p edits-bench group_check` (PASS), then `target/release/edits-bench.exe group-check`.
  - Expected: `overall: 1030/1087 (94.8%, gate 97%)` and exit 1. That failure is expected until Task 3.
  - Write down the `over-joins` counts. Any crossing or heading over-join is fixed in Task 3.
- [ ] **Step 5: Commit** `group_check.rs` and `tests/groups/README.md`. Message: `M11: group-check gates 97% overall and counts blocks that cross a column or take in a heading`.

### Task 3: The form's fields in grouping; stage 1 done

**Files:**
- Modify:
  - `crates/edits-edit/src/content/layout.rs` (`FieldBox`, `layout_with`, `Borders::fields`, rules and tests)
  - `crates/edits-edit/src/forms.rs` (`field_boxes`)
  - `crates/edits-edit/src/session.rs` (the cache field, reset at :716 where `self.base` is replaced)
  - `crates/edits-edit/src/session/text.rs` (`grouped` uses the fields)
  - `crates/edits-bench/src/group_check.rs` (fields in `page_layout` and `mark`, the fuzzed pass, the forms gate)
  - `docs/milestones.md`, `CLAUDE.md`

**Interfaces:**
- Produces:
  - `#[derive(Debug, Clone, Copy, PartialEq)] pub struct FieldBox { pub rect: [f32; 4], pub check: bool }` in `content::layout`. `rect` is left, bottom, right, top in user space. `check` is true for check boxes and radio buttons.
  - `pub fn layout_with(content: &PageContent, fields: &[FieldBox]) -> Layout`. `layout(c)` becomes `layout_with(c, &[])` and gives exactly today's result on pages without fields.
  - `pub fn field_boxes<S: Source>(f: &PdfFile<S>, page: u32) -> Vec<FieldBox>` in `forms.rs`. It returns every widget with `w.page == page`, with `check = kind ∈ {Check, Radio}`. Rects that are not finite, or narrower or shorter than 1 pt, are skipped. Any read error gives an empty list.
  - `Session::field_boxes_cache: std::sync::OnceLock<HashMap<u32, Vec<FieldBox>>>`, filled on first use from `read_fields(&self.base)`, and `fn page_fields(&self, base_page: u32) -> Vec<FieldBox>`. The cache is replaced with an empty `OnceLock` wherever `self.base` is replaced.
  - `Session::grouped` calls `layout_with(c, &self.page_fields(n))`.
- **Rules.** Fields apply to horizontal text, as rules and walls do. Thresholds are the builder's (spec 8); these are the starting values:
  - **F1, check-box options.** A line with a check box whose right edge is 0 to 2 em before the line's start (after its end for right-to-left), overlapping at least half the line's height, starts an item. It is not joined to the line above. Drawn bullets keep their own rule (`bulleted`), whose 0.8 em size limit check boxes miss.
  - **F2, a field between lines.** A non-check field whose vertical middle lies between two lines' boxes, overlapping both along x, parts them, as `ruled_between` does.
  - **F3, captions.** A line's caption field is the nearest non-check field below it: its top within 1.5 em of the line's bottom, overlapping the line along x, with no other line between them. A line that captions a field does not join a line above whose caption differs, unless that upper line lies within the field's x range widened by 0.5 em, which is a label that wraps.
  - Every rule uses field boxes only. A rule change that does not use them needs its own unit test, and must keep each document folder at 97% or more.
- **Gate.** Set `FORMS_FLOOR` to the forms share reached, rounded down to a whole percent, and never below 0.94. If forms reach 97%, remove `FORMS_FLOOR` and gate forms with `GOOD`.

- [ ] **Step 1: Write the failing tests** in `layout.rs`, using the `lay()` helper extended to take fields:
  - `check_box_options_are_blocks_of_their_own`: "Corporation (enter form number)" at 700 and "Personal service corporation" at 688, both at x 84, with check boxes at [72, 699, 80, 707] and [72, 687, 80, 695]. Expect 2 paragraphs. Without fields, expect 1.
  - `a_field_between_two_lines_parts_them`: two lines 24 pt apart in the body leading, with a text field [70, 680, 300, 692] between them. Expect 2 paragraphs.
  - `a_caption_above_a_field_stands_apart_from_the_heading_above`: "Present Physical Address" at 700, "Street Number and Name" at 688, and a field [72, 670, 300, 684]. Expect 2 paragraphs.
  - `a_label_that_wraps_above_one_field_stays_one_block`: "Name of applicant (legal name)" at 700 and "(see instructions)" at 690, at x 72, with a field [72, 670, 400, 686]. Expect 1 paragraph.
  - In `forms.rs`, `field_boxes_of_a_broken_form_are_empty`: a form whose widgets lack /Rect, and one whose /Rect has three numbers, give no boxes and no panic. Reuse `form_pdf()` with edited bytes.
- [ ] **Step 2: Run** `cargo test -p edits-edit -- layout::tests forms::tests`. Expected: the five new tests FAIL. The existing tests pass.
- [ ] **Step 3: Implement** `FieldBox`, `layout_with`, `field_boxes`, the session cache and rules F1 to F3.
  - In `group_check.rs`, `page_layout` and `mark` read `field_boxes(&f, page)`.
  - `run` gains a pass over `corpus/files/fuzzed`: every page of every file goes through `layout_with(&c, &field_boxes(&f, p))` under `catch_unwind`, printing `fuzzed: N pages, no panic`. A panic fails the check.
- [ ] **Step 4: Tune against `group-check`.** Rerun it until it passes. Never change a mark to pass; a mark changes only if it was marked wrong, with the reason in the commit message.
  - **Known misses to look at:** "Step N:" labels over-split (fw4); stacked check-box options (fss4); captions joined to section headings (ar-11); "Is there a minor named on the bonds? Yes" joined to item 4 (sav1048); wrapped "9b ..." and "15 ..." labels (fss4).
  - **Done when:**
    - The overall share is at least 97%, which is at least 1,055 of 1,087 with today's marks.
    - Each document folder is at 97% or more.
    - `crossing` and `headings` are 0, and no page is stale.
    - The fuzzed pass has no panic.
  - If the overall 97% cannot be reached with rules that use fields, stop. Report the per-page misses to the controller and do not tick stage 1.
- [ ] **Step 5: Raise the forms gate** as specified, and update `each_folder_is_gated_on_its_own` to the new floor.
- [ ] **Step 6: Run all checks.**
  - `cargo test --workspace` passes.
  - `damage-check` reports zero.
  - `rewrite-check`, `own-check`, `content-check`, `arabic-check` and `text-check` are not worse than the Task 1 baseline.
  - UI: `textedit-select.json` (all seven steps) and `textedit.json` (log as in the baseline).
  - `core` and `app`, interleaved with `edits-base.exe`.
- [ ] **Step 7: Docs.**
  - Tick M11 stage 1 in `docs/milestones.md`. In a note, give `group-check` before and after per folder, the forms gate, the over-join counts, the benchmarks and the UI tests run.
  - In `CLAUDE.md`'s content-model note, add that grouping reads the form's widget boxes (`layout_with`, `forms::field_boxes`).
- [ ] **Step 8: Commit** the files listed above by name. Message: `M11 stage 1: form fields tell labels from fields (group-check N% overall, forms M%)`.

### Task 4: `own-check` measures one missing letter (stage 2 baseline)

**Files:**
- Modify: `crates/edits-bench/src/content_check.rs` (`own_check` and helpers), `crates/edits-bench/src/main.rs` (usage line)

**Interfaces:**
- Produces, in `content_check.rs`:
  - `const MISSING: [char; 7]`, holding U+015F ş, U+011F ğ, U+0142 ł, U+0151 ő, U+0167 ŧ, U+014B ŋ and U+20AC €, written as `'\u{..}'` escapes.
  - `fn missing_letter(own_chars: &str) -> Option<char>`: the first of `MISSING` that is not in `own_chars`.
  - `fn with_letter(text: &str, ch: char) -> Option<String>`: inserts `ch` after the first character of the first word with three or more letters, or None when there is no such word.
  - `const ONE_MISSING_GATE: f64 = 0.95`. It is defined here and enforced from Task 7.
- **The second pass.** It runs after today's pass, on a fresh session per file, on the same sampled pages.
  - For each paragraph with `own_chars`, not refused, not `rtl`, not `scan`, and with a missing letter: `set_paragraph(page, id, Some(with_letter), Some(MARK colour patch))`.
  - After saving, count the non-blank glyphs drawn in `MARK`. A glyph counts as own when its run's `font_key` does not start with `FONT_RES` ("EditsE").
  - It prints `one missing letter: P paragraphs, G glyphs, X% in the file's font`.

- [ ] **Step 1: Write the failing tests** in `content_check.rs`:
  - `with_letter_types_inside_the_first_word`: `with_letter("The quick fox", '\u{15F}') == Some("T\u{15F}he quick fox")` and `with_letter("a b", 'x') == None`.
  - `missing_letter_skips_letters_the_font_has`: with `own_chars` holding U+015F, expect U+011F.
- [ ] **Step 2: Run** `cargo test -p edits-bench -- with_letter missing_letter`. Expected: FAIL (no functions).
- [ ] **Step 3: Implement** the helpers and the second pass. Do not change the first pass's numbers or output lines.
- [ ] **Step 4: Run** the tests (PASS), then `target/release/edits-bench.exe own-check`.
  - Expected: the first pass gives the same summary as the Task 1 baseline, and `one missing letter: ...` shows a share near 0%.
  - Record the share in the M11 notes as the stage 2 baseline.
- [ ] **Step 5: Commit** `content_check.rs` and `main.rs`. Message: `M11: own-check measures how much stays in the file's font after one missing letter`.

### Task 5: Clusters, scripts and face metrics in `edits-text`

**Files:**
- Modify: `crates/edits-text/Cargo.toml` (`unicode-segmentation = "1"`, `unicode-script = "0.5"`), `crates/edits-text/src/lib.rs`
- Create: `crates/edits-text/src/units.rs` (`pub mod units;`, re-exported from the crate root)

**Interfaces:**
- Produces (all `pub`, at the crate root):
  - `pub use unicode_script::Script;` and `pub fn script_of(c: char) -> Script`.
  - `pub fn joins(c: char) -> bool`: true for Arabic, Syriac, Nko, Mongolian, Mandaic, Devanagari, Bengali, Gurmukhi, Gujarati, Oriya, Tamil, Telugu, Kannada, Malayalam and Sinhala.
  - `pub fn clusters(text: &str) -> Vec<std::ops::Range<usize>>`: extended grapheme clusters (byte ranges, contiguous, covering `text`).
  - `pub fn units(text: &str) -> Vec<std::ops::Range<usize>>`: the fallback units. Each whitespace cluster is its own unit. A whitespace-delimited word with any `joins` character is one unit. Every other cluster is a unit of its own. The units are contiguous and cover `text`.
  - `pub fn has(id: FontId, c: char) -> bool`: the private `Font::has`, made public.
  - `pub fn x_height(id: FontId) -> f32`: a share of the em. OS/2 sxHeight when above 0, else the 'x' glyph's top, else 0.5.
  - `pub fn alef_height(id: FontId) -> Option<f32>`: the top of U+0627's glyph as a share of the em.
  - `pub fn shape_text(text: &str, rtl: bool, size: f32, font: FontId) -> (Vec<Glyph>, f32)`: the private `shape`, made public, unchanged.

- [ ] **Step 1: Write the failing tests** in `units.rs` and `lib.rs`:
  - `clusters_keep_marks_with_their_letter`: `clusters("e\u{301}x") == [0..3, 3..4]`.
  - `joining_words_are_one_unit_other_letters_one_each`: `units("ab \u{633}\u{644}\u{627}\u{645}") == [0..1, 1..2, 2..3, 3..11]`.
  - `devanagari_conjuncts_stay_whole`: `units("\u{915}\u{94D}\u{937}")` has length 1.
  - `plex_metrics_are_read`: `x_height(DEFAULT_FONT)` is in (0.4, 0.6), and `alef_height(DEFAULT_FONT)` is `Some(h)` with h in (0.5, 0.9).
- [ ] **Step 2: Run** `cargo test -p edits-text`. Expected: the new tests FAIL; the existing ones pass.
- [ ] **Step 3: Implement** as specified. `font_runs` and `follows` stay as they are.
- [ ] **Step 4: Run** `cargo test -p edits-text` (PASS) and `cargo deny check licenses` (pass).
- [ ] **Step 5: Commit** `Cargo.toml`, `Cargo.lock`, `lib.rs` and `units.rs`. Message: `M11: edits-text gives clusters, fallback units, scripts and face heights`.

### Task 6: Font sources and the resolver

**Files:**
- Modify:
  - `crates/edits-edit/src/textedit/fonts/mod.rs` (trait, types, resolver, tests)
  - `crates/edits-edit/src/textedit/fonts/own.rs` (`OwnSource`, `OwnFont::{x_height, alef_height}`, `OWN_SHARE`)
  - `crates/edits-edit/src/textedit/fonts/installed.rs` (`FamilySource`, `class_of`; `family_for` reads its aliases from `metric`)
  - `crates/edits-edit/src/content/program.rs` (`x_height`), `crates/edits-edit/src/content/base14.rs` (`x_height`)
  - `crates/edits-edit/src/session/text.rs` (`Substitution`)
  - `crates/edits-edit/src/session.rs` (re-export `Substitution` next to `Paragraph`)
- Create: `crates/edits-edit/src/textedit/fonts/metric.rs`, `crates/edits-edit/src/textedit/fonts/script.rs`

**Interfaces:**
- Consumes: `edits_text::{units, script_of, joins, has, x_height, alef_height, Script, FontId, load, system::pick}` (Task 5).
- Produces:
  ```rust
  // textedit/fonts/mod.rs
  pub(crate) enum Coverage { Covered, Missing }
  pub(crate) struct Context<'a> { pub(crate) unit: &'a str, pub(crate) script: edits_text::Script, pub(crate) bold: bool, pub(crate) italic: bool }
  #[derive(Clone)]
  pub(crate) enum FaceRef { Own(Arc<OwnFont>), Face { id: edits_text::FontId, family: String } }
  pub(crate) trait FontSource { fn covers(&self, ch: char, ctx: &Context) -> Coverage; fn face(&self) -> FaceRef; }
  pub(crate) struct FontRun { pub(crate) range: std::ops::Range<usize>, pub(crate) source: usize, pub(crate) scale: f32 }
  pub(crate) struct FontResolver { /* sources, bold, italic, reference heights */ }
  impl FontResolver {
      pub(crate) fn new(sources: Vec<Box<dyn FontSource>>, bold: bool, italic: bool) -> FontResolver;
      pub(crate) fn for_block(own: Option<Arc<OwnFont>>, style: &ParaStyle, text: &str) -> FontResolver;
      pub(crate) fn runs(&self, text: &str) -> Vec<FontRun>;
      pub(crate) fn face(&self, source: usize) -> FaceRef;
      pub(crate) fn substitutions(&self, text: &str) -> Vec<Substitution>;
  }
  pub(crate) fn match_scale(want: Option<f32>, have: Option<f32>) -> f32; // clamp 0.8..=1.25; 1.0 when either is None
  // session/text.rs
  #[derive(Debug, Clone, PartialEq, Serialize)]
  pub struct Substitution { pub family: String, pub chars: String }
  ```
  - `OwnSource(Arc<OwnFont>)`: covers `ch` when `own.chars` has it and `!edits_text::joins(ch)`. `OwnFont` gains `x_height: Option<f32>` and `alef_height: Option<f32>`, both shares of the em.
  - `pub(crate) const OWN_SHARE: f32 = 0.5` in `own.rs`, with `pub(crate) fn own_share(own: &OwnFont, text: &str) -> f32`: the share of non-whitespace characters `OwnSource` covers.
  - `FamilySource { id, family }`, built by `FamilySource::new(family: &str, bold: bool, italic: bool) -> Option<FamilySource>` through `system::pick` and `edits_text::load`. It is None when the family is not installed or its face does not load.
  - `pub(crate) fn class_of(pdf_name: &str) -> Class`, with `pub(crate) enum Class { Serif, Sans, Mono }`, taken out of `family_for`'s serif and mono tests.
  - `metric.rs`: `pub(crate) const METRIC: &[(&[&str], &[&str])]` (squashed PDF names, then families in order) and `pub(crate) fn metric_families(pdf_name: &str) -> &'static [&'static str]`. `family_for`'s alias match uses this table, and the `fonts_by_family` test stays unchanged.
  - `script.rs`: `pub(crate) fn nearest(script: Script, class: Class, sample: &str, size: f32, width: f32) -> Option<(FontId, String)>`. For Arabic it calls `arabic_family`. For other scripts it takes the installed candidates of the script and class. When `width > 0`, it keeps the one whose width for `sample` is nearest by `|ln(width / w)|`, as `arabic_family` does; otherwise the first that loads.
  - `content::program::x_height(f, font) -> Option<f32>` reads the FontDescriptor's /XHeight when above 0, else a FontFile2 program's OS/2 sxHeight or 'x' glyph. `content::base14::x_height(name) -> Option<f32>` gives the standard fonts' AFM values.
- **`for_block` order** (spec 5.3):
  1. `OwnSource`, when `own` is given.
  2. `FamilySource` for `style.family` (bold and italic from the style).
  3. A `FamilySource` for each family in `metric_families(&style.pdf_font)` that differs from `style.family`.
  4. A source per script in `text` (not Common or Inherited, first seen first) from `script::nearest`.
  5. Plex: `DEFAULT_BOLD` when bold, else `DEFAULT_FONT`. Plex has no italic, so it is set upright.

  A source whose face matches an earlier one is left out.
- **`runs`.** Units come from `edits_text::units`.
  - A whitespace unit takes the source of the run before it (the next one at the start).
  - Any other unit takes the first source whose `covers` gives `Covered` for every character. Plex takes a unit that no source covers.
  - Neighbouring units with the same source merge.
  - `scale = match_scale(reference, face height)`. The reference is source 0's `x_height`, or its `alef_height` for units with a `joins` character. It is 1.0 for source 0 itself.
- **`substitutions`.** One entry per source other than 0 that `runs` uses, in source order, with its family (`"IBM Plex Sans Arabic"` for Plex) and its distinct non-whitespace characters in order of first use.
- **Metric table (decided):**

  | PDF names (squashed) | Families, in order |
  |---|---|
  | helvetica, arial, arialmt, liberationsans, nimbussans, nimbussanl, arimo | Arial, Liberation Sans, Arimo |
  | helveticanarrow, arialnarrow | Arial Narrow, Liberation Sans Narrow |
  | times, timesroman, timesnewroman, liberationserif, nimbusroman, nimbusromno9l, tinos | Times New Roman, Liberation Serif, Tinos |
  | courier, couriernew, liberationmono, nimbusmono, cousine | Courier New, Liberation Mono, Cousine |
  | calibri, carlito | Calibri, Carlito |
  | cambria, caladea | Cambria, Caladea |
  | georgia, gelasio | Georgia, Gelasio |
  | segoeui, selawik | Segoe UI, Selawik |
  | palatino, palatinolinotype, bookantiqua, p052 | Palatino Linotype, Book Antiqua, P052 |
  | bookman, bookmanoldstyle, urwbookman | Bookman Old Style, URW Bookman |
  | centuryschoolbook, c059 | Century Schoolbook, C059 |

- **Script table (decided):** when the script has no listed class, use its Sans list.

  | Script | Serif | Sans | Mono |
  |---|---|---|---|
  | Latin, Greek, Cyrillic | Times New Roman, Cambria, Georgia | Arial, Segoe UI, Calibri | Courier New, Consolas |
  | Hebrew | Times New Roman, David | Arial, Segoe UI | Courier New |
  | Arabic | `arabic_family` | `arabic_family` | `arabic_family` |
  | Devanagari, Bengali, other Indic | Nirmala UI, Mangal, Vrinda | Nirmala UI | Nirmala UI |
  | Thai | Leelawadee UI, Tahoma | Leelawadee UI, Tahoma | Tahoma |
  | Han, Hiragana, Katakana, Hangul | Microsoft YaHei, Yu Gothic, Malgun Gothic, SimSun | the same | the same |
  | Any other | Segoe UI, Arial | Segoe UI, Arial | Segoe UI, Arial |

- [ ] **Step 1: Write the failing tests** in `fonts/mod.rs`. Use a test-only `struct Fake { name: &'static str, has: &'static str }` implementing `FontSource`, with `FaceRef::Face { id: 0, family: name }`:
  - `the_first_source_that_covers_a_letter_wins`: with sources A ("abc") and B ("abcx"), `runs("abxc")` gives sources [0, 1, 0] over [0..2, 2..3, 3..4].
  - `a_letter_keeps_its_marks`: A covers "e" but not U+0301, and B covers both. `"e\u{301}"` is one run with source 1.
  - `a_joining_word_falls_back_whole`: A covers U+0628 only, and B covers U+0628, U+0627 and U+0645. The Arabic word goes to source 1 whole.
  - `spaces_stay_with_the_run_before`: `"ab x"` with A ("ab") and B ("x") gives the space to source 0.
  - `unknown_letters_go_to_the_last_source`: a letter that no source covers goes to the last source.
  - `substitutions_name_each_fallback_face`: with A ("abc") and B ("\u{15F}\u{11F}"), `substitutions("a\u{15F}b\u{11F}\u{15F}")` equals `[Substitution { family: "B".into(), chars: "\u{15F}\u{11F}".into() }]`.
  - `match_scale_clamps`: `match_scale(Some(0.5), Some(0.4)) == 1.25`, `match_scale(Some(0.523), Some(0.519))` is in (1.0, 1.01), `match_scale(None, Some(0.5)) == 1.0`, and `match_scale(Some(0.3), Some(0.5)) == 0.8`.
  - `a_source_that_cannot_load_is_left_out`: `FamilySource::new("No Such Font", false, false)` is None. `for_block(None, &style_with_family("No Such Font"), "abc")` still ends with Plex and resolves every unit.
  - In `metric.rs`, `metric_families_by_name`: "Calibri-Bold" gives a list containing "Carlito", "ArialMT" gives one containing "Liberation Sans", and "Helvetica" gives one starting with "Arial".
  - In `base14.rs`, `standard_x_heights`: `x_height("Helvetica") == Some(0.523)` and `x_height("Times-Roman") == Some(0.450)`.
- [ ] **Step 2: Run** `cargo test -p edits-edit -- textedit::fonts content::base14`. Expected: the new tests FAIL to compile.
- [ ] **Step 3: Implement** as specified. Nothing calls the resolver yet; drawing is unchanged.
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS, including `fonts_by_family` unchanged.
- [ ] **Step 5: Commit** the files above by name. Message: `M11 stage 2: font sources, the metric and script tables, and the resolver`.

### Task 7: Lines in the file's font with fallback pieces

**Files:**
- Modify:
  - `crates/edits-edit/src/textedit/breaks.rs` (`Piece`, `OwnWord`, `OwnLine`, `own_layout`, `own_break`)
  - `crates/edits-edit/src/textedit/write.rs` (`own_ops`, `Block`)
  - `crates/edits-edit/src/textedit/fonts/own.rs` (fill `x_height` and `alef_height` in `OwnFonts::get`)
  - `crates/edits-edit/src/session/text.rs` (`resolver_for`, the own-path choice, tests)
  - `crates/edits-bench/src/content_check.rs` (enable `ONE_MISSING_GATE`)

**Interfaces:**
- Consumes: `FontResolver::{for_block, runs, face}`, `FaceRef`, `OWN_SHARE`, `own_share` (Task 6) and `edits_text::shape_text` (Task 5).
- Produces:
  ```rust
  // breaks.rs
  pub(crate) enum Piece {
      /// Codes in the file's own font, each with the kern after it (a share of the size).
      Own(Vec<(u32, f32)>),
      /// Glyphs shaped in another face at `size` points; x from the piece's start.
      Face { font: edits_text::FontId, size: f32, glyphs: Vec<edits_text::Glyph>, width: f32 },
  }
  pub(crate) struct OwnWord { pub(crate) text: String, pub(crate) pieces: Vec<(f32, Piece)>, pub(crate) width: f32 }
  impl OwnWord { pub(crate) fn new(text: &str, fonts: &FontResolver, own: &OwnFont, size: f32) -> OwnWord; }
  pub(crate) struct OwnLine { pub(crate) text: String, pub(crate) words: Vec<(f32, OwnWord)> }
  pub(crate) fn own_layout(text: &str, style: &ParaStyle, own: &OwnFont, fonts: &FontResolver, orig: &[OrigLine], fixed: Option<&[String]>) -> Option<Vec<OwnLine>>;
  pub(crate) fn own_break(text: &str, style: &ParaStyle, own: &OwnFont, fonts: &FontResolver, orig: &[OrigLine], tightest: f32) -> Vec<BrokenLine>;
  // write.rs
  pub(crate) type Block = (edits_text::Layout, f32, f32, f32, [f32; 3]); // moved from session/text.rs
  pub(crate) fn own_ops(lines: &[(&OwnLine, f32)], own: &OwnFont, style: &ParaStyle) -> (String, Vec<Block>);
  // session/text.rs
  fn resolver_for(&self, own_fonts: &mut OwnFonts, e: &TextEdit) -> (FontResolver, Option<Arc<OwnFont>>);
  ```
- **Words.** Ligatures and learned kerns apply inside an `Own` piece only. There is no kern across a piece boundary. A `Face` piece is shaped with `shape_text` at `style.size * run.scale`.
- **`own_ops`.** It writes `Own` pieces as today. Each word still gets the own space code after it. Each `Face` piece becomes a one-line `Block`:
  - `Layout { lines: vec![Line { glyphs, width, rtl: false, first: true, last: true }], size, leading: size, width, font, align: Align::Left, indent: 0.0 }`
  - placed at left x, top `baseline + layout.first_baseline()`, its own width and the style's colour.

  `draw_content_edits` adds these blocks to the page's `blocks`, so `pdf_text_fonts` embeds each face as a Type0/CIDFontType2 subset with ToUnicode, as for installed text today.
- **The own path** is used when the own font exists, the face is the same, the block is not `rtl`, it is not a scan, and `own_share(own, &e.text) >= OWN_SHARE`. Otherwise the installed path runs, unchanged until Task 8. `resolver_for` is the only place that makes this choice. Task 9's note uses it too.

- [ ] **Step 1: Write the failing tests** in `session/text.rs`:
  - `one_missing_letter_keeps_the_rest_in_the_files_font`:
    - Use the two-line Helvetica paragraph from `the_files_own_font_when_it_has_the_characters`, with U+015F inserted after "dog"'s "d".
    - After saving, every non-blank glyph but U+015F is in runs keyed `F1`, and U+015F is in one run keyed with `FONT_RES`.
  - `a_fallback_letter_sits_on_the_line_in_the_runs_size`:
    - The U+015F glyph's y equals its line's baseline (±0.01), and its x lies between its neighbours' x.
    - Its run's size divided by 10 is in [0.8, 1.25].
  - `fallback_faces_are_embedded_as_subsets_with_to_unicode`:
    - In the saved file, the `FONT_RES` font is `/Type0` and its descendant is `/CIDFontType2` with a `/FontFile2`.
    - Its `/ToUnicode` exists, `/BaseFont` matches `^[A-Z]{6}\+`, and `page_content` reads U+015F back as that glyph's text.
  - `a_fallback_letter_in_a_justified_line_keeps_the_width`: a justified three-line paragraph with U+015F typed into line 1. Every glyph of the block lies within [style.x − 0.5, style.x + style.width + 0.5].
  - `a_letter_no_font_has_still_saves`: insert U+E000 (private use). `save` succeeds and the other letters stay in `F1`.
  - `recovery_from_1_0_still_loads`:
    - Build a recovery JSON with one `TextEdit`, using only the fields `v1.0.0` wrote. Take them from `git show v1.0.0:crates/edits-edit/src/session/text.rs` and `v1.0.0:crates/edits-edit/src/session.rs`, and put the JSON in the test as a string constant.
    - `Session::restore` accepts it, and the saved page shows the edit's text.
- [ ] **Step 2: Run** `cargo test -p edits-edit session::text`. Expected: the first four tests FAIL, because the whole paragraph moves to the installed face. The last two may already pass; they guard.
- [ ] **Step 3: Implement** as specified. In `content_check.rs`, `own_check` returns false when the one-missing-letter share is under `ONE_MISSING_GATE`.
- [ ] **Step 4: Run all checks.**
  - `cargo test --workspace` passes.
  - `own-check`: the first pass is not worse than the baseline, both in paragraphs in the file's font (85.6% or more) and in glyphs in place. `one missing letter` is at 95% or more.
  - `damage-check` reports zero, and `rewrite-check` is not worse.
  - Spot check: `edits-bench text-edit corpus/files/word/report-calibri.pdf` on a body paragraph with U+015F typed into a word. In the diff picture, only the edited line changes.
- [ ] **Step 5: Commit** the files above by name. Message: `M11 stage 2: missing letters fall back alone; the rest stays in the file's font (own-check N%)`.

### Task 8: The installed path through the same chain

**Files:**
- Modify: `crates/edits-text/src/lib.rs` (`FontSpan`, `layout_runs`; `layout_with` built on it), `crates/edits-edit/src/session/text.rs` (the `installed` closure in `draw_content_edits`)

**Interfaces:**
- Consumes: `FontResolver::for_block(None, &e.style, &text)` (Task 6), with source 0 being the paragraph's family face.
- Produces:
  - `#[derive(Debug, Clone, PartialEq)] pub struct FontSpan { pub range: std::ops::Range<usize>, pub font: FontId, pub scale: f32 }`.
  - `pub fn layout_runs(text: &str, spans: &[FontSpan], style: &Style, max_width: f32) -> Layout`. Text inside a span is shaped in its font at `style.size * scale`; text outside every span goes through today's `font_runs` (`style.font`, then Plex). Breaking, bidi and alignment are as in `layout_with`, which becomes `layout_runs(text, &[], style, max_width)`.
- In `draw_content_edits`, the installed path passes the resolver's runs as `FontSpan`s; source 0 runs need no span. Both `layout_with` calls in the `installed` closure become `layout_runs`.

- [ ] **Step 1: Write the failing tests.**
  - In edits-text:
    - `layout_runs_without_spans_is_layout_with`: equal `Layout` for an English, an Arabic and a mixed sample, at widths 0 and 120.
    - `a_span_is_shaped_in_its_font_and_scale`: a span over one word in `DEFAULT_BOLD` at scale 1.1 gives that word's glyphs `font == DEFAULT_BOLD`, and the line is wider than with no span.
  - In `session/text.rs`, `a_letter_the_family_lacks_comes_from_the_next_font`. It runs on Windows when Nirmala UI is installed, and returns early otherwise.
    - Restyle the Helvetica paragraph to family "Courier New" and set text with U+0915 in it.
    - After saving, the U+0915 glyph's font is not Courier New's (read `/BaseFont` of its run), and the other letters are in Courier New's.
- [ ] **Step 2: Run** `cargo test -p edits-text -- layout_runs a_span; cargo test -p edits-edit a_letter_the_family_lacks`. Expected: FAIL.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run all checks.**
  - `cargo test --workspace` passes. `damage-check` reports zero.
  - `arabic-check` and `text-check` match the baseline.
  - `edits-bench text-edit` on `corpus/files/word/ar-report-arial.pdf`, editing one Arabic paragraph with the same text and arguments as the Task 1 baseline run (rerun the baseline with `edits-bench-base.exe` if it was not taken). The after picture is identical, byte for byte.
  - `tests/ui/textedit-ar.json`: the log is as in the baseline.
- [ ] **Step 5: Commit** `lib.rs` and `session/text.rs` by name. Message: `M11 stage 2: installed text falls back through the same chain`.

### Task 9: The editor names each substitution; stage 2 done

**Files:**
- Modify:
  - `crates/edits-edit/src/session/text.rs` (`fallback_fonts`)
  - `src-tauri/src/textedit.rs` (`paragraph_fallback`), `src-tauri/src/lib.rs` (register it)
  - `ui/src/api.ts`, `ui/src/textedit.ts` (`fontNote`), `ui/src/i18n.svelte.ts`
  - `tests/ui/textedit-font.json` (new note wording), `docs/user-guide.md` (Edit text section), `docs/milestones.md`, `CLAUDE.md`
- Create: `tests/ui/textedit-fallback.json`

**Interfaces:**
- Consumes: `resolver_for`, `FontResolver::substitutions`, `Substitution` (Tasks 6 and 7).
- Produces:
  - `pub fn fallback_fonts(&self, index: u32, id: &str, text: &str, style: Option<&StylePatch>) -> Result<Vec<Substitution>, EditError>` on `Session`. It builds the `TextEdit` that `set_paragraph` would, without pushing it, and returns `resolver_for`'s substitutions. It returns an empty list when the installed path is taken and the family is the paragraph's own choice. That case keeps today's `etext.substitute` note.
  - The command `paragraph_fallback(app, doc: DocId, page: u32, id: String, text: String, style: Option<StylePatch>) -> Result<Vec<Substitution>, String>`, which reads only.
  - TypeScript: `export interface Substitution { family: string; chars: string }` and `export const paragraphFallback = (doc: number, page: number, id: string, text: string, style: ParaStylePatch | null) => invoke<Substitution[]>("paragraph_fallback", { doc, page, id, text, style })`.
- **`fontNote`.**
  - On each input it waits 150 ms after the last keystroke. At most one request is in flight, and only the newest text is asked for. An answer for older text is dropped.
  - Each substitution reads `t("etext.fallback.one" | "etext.fallback.many", { n, family, chars })`. `n` is the number of distinct characters, and `chars` is at most 6 of them, joined by spaces. Several substitutions are joined with " · ".
  - The `substitute`, `mixed` and `scan` parts stay as they are. The `etext.missing` key is removed from both tables.
- **Strings:**
  - `etext.fallback.one`: "1 letter set in {family}: {chars}". Arabic: "حرف واحد كُتب بخط {family}: {chars}".
  - `etext.fallback.many`: "{n} letters set in {family}: {chars}". Arabic: "{n} حروف كُتبت بخط {family}: {chars}".

- [ ] **Step 1: Write the failing tests.**
  - Rust, `fallback_fonts_names_the_face_and_letters`: on the Helvetica paragraph, text with U+015F and U+011F gives one `Substitution` whose `chars` is "\u{15F}\u{11F}" and whose family is not empty.
  - Scenario `tests/ui/textedit-fallback.json`, on `corpus/files/word/report-calibri.pdf`, in the style of `textedit-font.json`:
    1. Open the first body paragraph whose `own_chars` lacks U+015F. Log `.tnote` as hidden.
    2. Type U+015F inside its first word and wait 400 ms. Log the note, which matches `^1 letter set in .+: \u{15F}$`.
    3. Type U+011F too. The note matches `^2 letters set in .+: \u{15F} \u{11F}$`.
    4. Set the text 20 times in a row with no wait, ending with U+011F removed, then wait 400 ms. The note matches the step 2 pattern.
    5. Press Ctrl+Enter and wait 2,500 ms. The edited paragraph's text contains U+015F. Screenshot `fallback-saved`.
    6. Undo. No paragraph is `edited`.
- [ ] **Step 2: Run** `cargo test -p edits-edit fallback_fonts_names` and `node scripts/ui-drive.mjs corpus/files/word/report-calibri.pdf tests/ui/textedit-fallback.json OUT`. Expected: FAIL, because there is no method or command and the note shows the old wording.
- [ ] **Step 3: Implement** as specified. In `textedit-font.json`, update only the note text its missing-character step expects.
- [ ] **Step 4: Run the UI tests.**
  - `textedit-fallback.json` passes all six steps. Look at the screenshot: the new letter sits on the line, in size.
  - `textedit.json`, `textedit-font.json`, `textedit-ar.json` and `textedit-select.json` give logs as in the baseline, apart from the note wording.
  - `design.json` lists no new control without a hover rule.
- [ ] **Step 5: Run the benchmarks and checks.**
  - `core` and `app`, interleaved with `edits-base.exe` and `edits-bench-base.exe`. Neither may regress beyond run-to-run noise.
  - `own-check`: one missing letter at 95% or more, and the first pass not worse.
  - `rewrite-check`, `content-check`, `arabic-check` and `text-check` match the baseline. `damage-check` reports zero, and `group-check` passes.
  - `cargo deny check licenses` passes.
- [ ] **Step 6: Docs.**
  - User guide: one short paragraph on the note.
  - Milestones: tick M11 stage 2. In a note, give the one-missing-letter share before (Task 4) and after, own-check's first pass, the two tables in brief, the benchmarks and the UI tests run.
  - `CLAUDE.md`, content-model note: the `textedit/fonts` chain (`FontSource`, `FontResolver`, `metric.rs`, `script.rs`, `OWN_SHARE`), fallback pieces in `own_ops`, `edits_text::layout_runs`, `paragraph_fallback`, and `tests/ui/textedit-fallback.json`.
- [ ] **Step 7: Commit** the files above by name. Message: `M11 stage 2: the editor names each substitution; fonts per character done`.
