# Text editing rebuild, stage 4 (styled spans): implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A paragraph keeps every run's look (font, size, colour, colour space, rise) through editing. Formatting applies to the selected text. Superscripts and subscripts keep their rise when lines reflow.

**Architecture:**
- Reading cuts each paragraph's logical text into `Span`s, each with a `RunLook` taken from the glyphs that drew it. To do that, `content::layout` keeps which glyphs made which bytes of `Line::logical`.
- A `TextEdit` carries its spans. Text changes move them (`spans::follow`), and formatting patches a range of them (`spans::format`).
- Writing resolves fonts per look and places each piece with its own `Tf`, paint and rise, on both the own-font path and the installed path. A line is kept only when its text *and* its looks are unchanged.
- The live editor keeps the spans in the session. The front end sends steps (text, plus a format on a range), and gets the spans back to show the selection's look in `ParaBar`.

**Tech Stack:** Rust 1.88 (edits-edit, edits-text, edits-bench, src-tauri), Svelte 5 and TypeScript (ui), the node UI and agent drivers.

**Spec:** `docs/superpowers/specs/2026-12-03-text-editing-rebuild-design.md`. The relevant parts are 2, 3, 5.2 (`Span`, `RunLook`, rise), 5.4 (formatting on the selection), 5.7, and the stage 4 row of 6. Earlier plan: `docs/superpowers/plans/2026-12-05-text-editing-stage3.md`.

**Scope:** Stage 4 only. Arabic in the file's own font is stage 5: right-to-left blocks stay on the installed path, but now per span. Line height does not grow for a larger span; baselines stay as stage 3 sets them. Underline is not a run look (PDF draws it as a path), so it is not kept on changed lines.

## Rulings on the spec

- **Where offsets live.**
  - In Rust, a span ends at a **byte** offset into `TextEdit::text`.
  - On every wire (commands, live answers, the agent's tools), ranges are **UTF-16 code units** into the text as sent. This matches the caret.
  - Conversion happens only at the boundary (`spans::utf16_to_byte`, `spans::byte_to_utf16`).
- **Who owns the spans while typing.** The session does. The front end sends *steps*: `LiveStep { text, format: Option<SpanFormat> }`. A format is applied to the text of the step it travels with.
  - The front end keeps at most one `para_live` in flight, as in stage 3. Steps made meanwhile are queued.
  - Consecutive text-only steps collapse to the newest one. A step with a format never collapses.
  - Rust applies the steps in order and lays out once, at the end.
- **How spans follow a text change** (`spans::follow(old, new)`, a pure function):
  - The common prefix and suffix (by chars) keep their looks.
  - Removed text takes its looks with it.
  - Inserted text takes the look of the character before it. At offset 0 it takes the look of the first character.
  - An empty text keeps one empty span with the first look, so typing into an emptied block keeps its look.
  - Adjacent spans with equal looks merge.
- **Formatting with no selection** sets a *typing look* at the caret (`Live::typing`). The next insertion exactly at that offset takes the patched look. Any other change, or a caret move (sent as a format with an empty patch), clears it.
- **`RunLook` fields** (spec 5.2, adapted):
  - `pdf_font: String`
  - `own: Option<[u32; 3]>`: a glyph key in this run, used to find the font object (`OwnFonts::get`)
  - `family: String`, `bold`, `italic`
  - `size`
  - `color: [f32; 3]`, plus `paint: Option<LookPaint>`, the file's colour space and operands
  - `rise`: points above the line's baseline
  - `h_scale`
  - `LookPaint { space: String, args: Vec<f32> }` is kept only for DeviceGray, DeviceRGB, DeviceCMYK and named /ColorSpace resources whose operands are numbers. Patterns are kept as `None` (RGB), as today.
- **Rise is read from the drawing, not from `Ts`.** A glyph's rise is its baseline minus the line's baseline (upright lines only). It counts only when `|rise| >= 0.15 × the line's size`, so Word's raised-by-`Tm` superscripts and `Ts` ones read the same. Rotated lines read rise 0. `TextState` still gains `rise` for the record. Nothing in this stage writes `Ts`: a piece's rise moves its `Tm` y.
- **Superscript and subscript buttons** set `size = 0.65 × main` and `rise = +0.35 × main` (superscript) or `−0.15 × main` (subscript). `main` is the block's `ParaStyle::size`. "Normal" sets `size = main` and `rise = 0`. These are the `StylePatch::script` values `"super"`, `"sub"` and `"none"`.
- **Own fonts per span.**
  - The own path or the installed path is chosen once per block, as today (`resolver_for`, `OWN_SHARE`, measured on the block's main look).
  - On the own path, each look gets a resolver whose source 0 is *that look's* own font, when `may_own_look` allows it. It is refused when the face differs from the look's original (family, bold, italic) or the block is a scan. Otherwise the look gets no own source.
  - On the installed path, each look gets the installed chain for its family, bold and italic. So bold words in right-to-left blocks survive too.
  - Resolvers are cached per look within one `set_block`.
- **Kept lines** need the same text *and* the same sequence of looks over that line (`OrigLine::looks`). A format change re-sets only the lines it touches.
- **Old data.** `TextEdit::spans` and `OrigLine::looks` are `#[serde(default)]`.
  - An edit with no spans is treated as one span with the `ParaStyle`'s look, which is stage 3's behaviour.
  - Recovery JSON from 1.0 still loads and draws as before.
  - A whole-block `StylePatch` (ParaBar's family, size, colour on a whole block, or an agent's `paragraph_set` without a range) applies to every span *and* to `ParaStyle`, so old callers keep working. Size patches scale every span by the same ratio, rise included.
- **`Paragraph::mixed`** stays in the JSON for old clients. It is now true only when spans hold more than one look. The "mixed" font note ("a line that changes is set in the main style") goes, because it is no longer true.
- **The stage's checks** (spec 6, stage 4 row):
  - "Retyping unchanged gives the same pixels" is checked with *every line forced to be set again* (`TextEdit::force`, serde-skipped, test and bench only). An unforced retype keeps its lines and is trivially equal.
  - The gate, over every paragraph with more than one look in `word`, `latex` and `real`: at least 95% of paragraphs have no pixel above `SMOOTHING` inside their box, rendered at 2 px/pt. All of them must keep their looks when read back from the saved file.
  - "Bold words survive a sentence rewrite": in each mixed paragraph, replace the text of the longest run of single-look text that no other look touches, then save and read back. Every other span's text must still carry its look (family, bold, italic, size within 2%, colour within 0.02, rise within 0.5 pt).
- **Agents.** `paragraph_set` gains optional `start` and `end` (UTF-16 into the paragraph's new text) and `script`, which format a range. `paragraphs` answers gain `spans`. The ribbon gains no new tool, only these arguments, plus an agent scenario.
- **Task order (spec 8):** the layout map, then the model and reading, then the span operations, then writing (edits-text, then edits-edit), then the gate, then the live editor and commands, then the interface.

## Global Constraints

- **Speed first.** Run `edits-bench core` and `edits-bench app` on a release build at the start of Task 1, after Task 6 and in Task 9. Record the numbers in the M11 notes. A regression blocks. The gate is "no worse than the Task 1 baseline beyond run-to-run noise":
  - `target/release/edits-bench.exe core corpus/files/synthetic/latin-text-2000p.pdf corpus/files/synthetic/vector-heavy-5p.pdf`, two runs.
  - `target/release/edits-bench.exe app --exe target/release/edits.exe corpus/files/synthetic/latin-text-2000p.pdf`, three runs, interleaved with Task 1's `edits-base.exe`.
- **Typing speed (5.4):** `edits-bench text-type` p95 stays under 50 ms typical and under 100 ms on the largest block. It must stay within 20% of the Task 1 baseline.
- PDFium only on the render thread. Nothing in this plan adds a PDFium call outside `Engine`.
- `unsafe` stays denied. No GPL or AGPL code; `cargo deny check licenses` passes. No new dependencies.
- Arabic is never written without shaping, and text stays in logical order. Spans cut logical text, never visual text.
- Malformed PDFs never crash or hang. Span reading must survive glyphs with no text, marks with no base letter, U+FFFD, zero-size runs and NaN positions. Spans must always cover the text exactly; `spans::check` asserts this in debug and tests.
- Undo stays as it is (spec 3): one `set_paragraph` per committed edit, formatting included, then `rebuild`. Opening, typing, formatting and Escape add no undo step.
- New serde fields are `#[serde(default)]` or `#[serde(skip)]`. `recovery_from_1_0_still_loads` keeps passing, and a new test loads stage 3's recovery JSON (no spans).
- **Anti-goals (2):**
  - `damage-check` stays at zero changes outside edits.
  - `own-check`, `rewrite-check`, `text-edit`, `content-check`, `arabic-check`, `text-check` and `group-check` are no worse than the Task 1 baseline.
  - Run own-check on `target/own-corpus` (junctions without `synthetic/vector-heavy-5p.pdf`).
- UI scenarios run on copies of corpus files in their output folder, never on the corpus file itself. `report-calibri.pdf` was once damaged this way.
- Nothing animates while a document opens. No `:has()` selectors. Colours are CSS variables. Icons come from `scripts/gen-icons.mjs` (never edit `icons.ts` by hand). Interface strings go in `ui/src/i18n.svelte.ts`, with keys in English and Arabic.
- Before each commit, run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`. UI tasks also run `npm run lint; npm run check`.
- Build Unicode escapes in code, and check new files with `od -c`. Script-written files use `newline=''`. Content with backslashes goes through the editor tool, not shell heredocs.
- **Commit hygiene.** Stage files by name, never `git add -A` or `git add .`. The tree holds unrelated untracked plan files. Messages start with `M11 stage 4: ` and end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **Typing and deleting across a span edge.**
   - Expected: typing right after a bold word continues bold, and typing at a paragraph's start takes the first look.
   - Deleting a whole bold word leaves no empty span.
   - Deleting everything and typing keeps the block's first look.
   - Tests: `follow_*` in Task 3.
2. **Old edits.** A recovery file from 1.0, or one from stage 3 with no spans, must load and draw exactly as before.
   - Tests: `recovery_from_1_0_still_loads`, and `a_stage3_edit_without_spans_draws_as_before` (Task 2 and Task 5).
3. **A right-to-left paragraph with a bold word.**
   - Expected: the bold word stays bold on the installed path, Arabic stays shaped, and the text stays in logical order.
   - Test: `a_bold_arabic_word_stays_bold` (Task 5).
4. **A span whose own font lacks a typed letter, or whose face was changed.**
   - Expected: only that span's cluster or word falls back, sized to that span's size, not the block's.
   - Tests: `a_fallback_in_a_small_span_takes_its_size` and `a_span_set_bold_leaves_its_own_font` (Task 5).
5. **A superscript at a line's end that reflows to the next line, and a format range across a line break.**
   - Expected: the rise is kept relative to the new line's baseline, and both lines are set again.
   - Tests: `a_superscript_keeps_its_rise_on_a_new_line` and `a_format_across_lines_sets_both` (Task 5).

---

### Task 1: Baselines, and which glyphs made which logical bytes

**Files:**
- Modify:
  - `crates/edits-edit/src/content/layout.rs` (`Line::units`, `make_line`)
  - `crates/edits-edit/src/content/mod.rs` (`TextState::rise`), `crates/edits-edit/src/content/interp.rs` (store the rise)

**Interfaces:**
- Produces:
  ```rust
  // content/layout.rs
  pub struct Unit { pub range: std::ops::Range<usize>, pub glyphs: Vec<usize> } // bytes of `logical`; indexes into `Line::glyphs`
  pub struct Line { /* existing fields */ pub units: Vec<Unit> } // in logical order; inserted spaces have no glyphs
  // content/mod.rs
  pub struct TextState { /* existing */ pub rise: f32 }
  ```
  - Each `Unit::range` lies inside `logical` after its `.trim()`. Units cut away by the trim are dropped. Ranges do not overlap, and they cover every non-space byte.
  - Marks belong to the unit of their letter. A `part` glyph or a repeated fake-bold glyph belongs to the unit it duplicates or continues.

- [ ] **Step 1: Record the baseline.**
  1. Build with `npx tauri build --no-bundle` and `cargo build --release -p edits-bench`.
  2. Copy `edits.exe` and `edits-bench.exe` to `edits-base.exe` and `edits-bench-base.exe` in the SDD workspace's `baseline/` folder.
  3. Run `core` and `app` (Global Constraints) and save the output there.
  4. Also save the output of `own-check target/own-corpus`, `rewrite-check`, `damage-check`, `content-check`, `arabic-check`, `text-check`, `group-check` and `text-type`.
- [ ] **Step 2: Write the failing tests** in `layout.rs`:
  - `units_map_latin_glyphs_to_bytes`: "Hello world" in Helvetica gives 10 one-glyph units plus one glyphless space unit. Each glyph's unit range covers its letter.
  - `units_keep_marks_with_their_letter`: an Arabic line with a shadda gives the letter and the mark in one unit. Ranges are in logical order, so the first unit's range starts at 0.
  - `units_cover_logical_after_trim`: joining every unit's slice gives `logical` with its spaces.
- [ ] **Step 3: Run** `cargo test -p edits-edit units_`. Expected: FAIL to compile.
- [ ] **Step 4: Implement.** `make_line` already builds units and `reading_permutation`; keep the glyph indexes and permutation instead of dropping them. Compute byte ranges while concatenating in reading order, then shift them for the trim. Set `TextState::rise` from `gs.rise` at the run's creation.
- [ ] **Step 5: Run** `cargo test --workspace`, `content-check` and `text-check`. Expected: pass, with the same summaries as the baseline.
- [ ] **Step 6: Commit** by name. Message: `M11 stage 4: lines know which glyphs made which logical text`.

### Task 2: Spans and looks, read from the page

**Files:**
- Create: `crates/edits-edit/src/textedit/spans.rs` (types, `check`, `utf16_to_byte`, `byte_to_utf16`)
- Modify:
  - `crates/edits-edit/src/textedit/mod.rs`, `crates/edits-edit/src/textedit/read.rs` (spans per paragraph)
  - `crates/edits-edit/src/session/text.rs` (`TextEdit::spans`, `OrigLine::looks`, `Paragraph::spans`, `mixed`, `edit_of`)
  - `crates/edits-edit/src/session.rs` (re-exports)

**Interfaces:**
- Consumes: `Line::units` (Task 1).
- Produces:
  ```rust
  // textedit/spans.rs (re-exported from session as RunLook, Span, LookPaint)
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct LookPaint { pub space: String, pub args: Vec<f32> }
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct RunLook {
      pub pdf_font: String, #[serde(default)] pub own: Option<[u32; 3]>,
      pub family: String, pub bold: bool, pub italic: bool,
      pub size: f32, pub color: [f32; 3], #[serde(default)] pub paint: Option<LookPaint>,
      #[serde(default)] pub rise: f32, #[serde(default = "one")] pub h_scale: f32,
  }
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct Span { pub end: usize, pub look: RunLook } // bytes; each span starts where the previous ends
  pub fn check(text: &str, spans: &[Span]) -> bool;     // non-empty unless text is empty; ends rise; last end == text.len(); on char boundaries
  pub fn utf16_to_byte(text: &str, u: u32) -> usize;   // clamps to text.len(), never splits a char
  pub fn byte_to_utf16(text: &str, b: usize) -> u32;
  pub(crate) fn look_of_style(s: &ParaStyle) -> RunLook; // the old single look
  // session/text.rs
  pub struct TextEdit { /* existing */ #[serde(default)] pub spans: Vec<Span> }
  pub struct OrigLine { /* existing */ #[serde(default)] pub looks: Vec<RunLook> } // the line's looks in logical order, adjacent equal merged
  pub struct Paragraph { /* existing */ pub spans: Vec<SpanView> }
  #[derive(Serialize)] pub struct SpanView { pub start: u32, pub end: u32, pub look: RunLook } // UTF-16
  impl TextEdit { pub fn spans_or_style(&self) -> std::borrow::Cow<'_, [Span]>; } // empty -> one span of look_of_style(&self.style)
  ```
  - In `read_paragraphs`, each glyph's look comes from its run: `font.name` → `pdf_font`, the run's own key, and `family` by the same `family_for`/`arabic_family` call the block uses.
  - `size` is the run's size. `color` is `run.fill`. `paint` is from `run.paint`, filtered as the rulings say. `rise` is the glyph's y minus the line's baseline, zeroed below `0.15 × line size` and on rotated lines. `h_scale` is `state.h_scale`.
  - A unit takes the look of its first glyph. Glyphless units (inserted spaces) take the look of the unit before them, or after them at the start.
  - Line joins (a space, a newline, or nothing after a hyphen, per `join_ranges`) take the look of the line's last unit.
  - `ParaStyle` stays the block's look, from the most-used look as today. Its `color` is now that look's colour, not the first glyph's.

- [ ] **Step 1: Write the failing tests** (`spans.rs` and `text.rs`). Build PDFs with `content::tests::pdf_with_fonts`.
  - `a_bold_word_reads_as_its_own_span`: `BT /F1 12 Tf 72 700 Td (A ) Tj /F2 12 Tf (bold) Tj /F1 12 Tf ( word) Tj ET`, with F1 Helvetica and F2 Helvetica-Bold. Expect three spans. The middle span's text is "bold", with `bold == true`. The paragraph is `mixed`.
  - `a_raised_small_run_reads_as_a_superscript`: "m" at 12 pt, then "2" at 7 pt with `Ts 4`. Expect the "2" span with `rise` between 3.5 and 4.5 and size 7.
  - `a_spot_colour_is_kept_in_the_look`: a run painted `/CS0 cs 1 scn` (a Separation in /ColorSpace). Its look's `paint` is `Some(LookPaint { space: "CS0", args: [1.0] })`.
  - `a_colour_change_inside_one_font_is_a_new_span`: a red word in black Helvetica gives three spans.
  - `spans_cover_the_text`: `check` holds for every paragraph on the corpus-free fixtures above, and on an Arabic line with marks.
  - `utf16_offsets_round_trip`: for `"a😀ب"`, the UTF-16 offsets 0, 1, 3 and 4 give bytes 0, 1, 5 and 7, and back. An offset inside the surrogate pair (2) gives byte 1.
  - `a_stage3_recovery_without_spans_loads`: stage 3's JSON (an edit with `orig_style`, no `spans`) loads, and `spans_or_style()` is one span over the whole text with the style's look.
- [ ] **Step 2: Run** `cargo test -p edits-edit spans`. Expected: FAIL to compile.
- [ ] **Step 3: Implement** as specified. `edit_of` fills `TextEdit::spans` and `OrigLine::looks` from the read.
- [ ] **Step 4: Run** `cargo test --workspace` (with `recovery_from_1_0_still_loads`), `text-edit`, `own-check` and `damage-check`. Nothing writes spans yet, so the outputs equal the baseline.
- [ ] **Step 5: Commit** by name. Message: `M11 stage 4: paragraphs read as spans with each run's look`.

### Task 3: Moving spans with the text, and formatting a range

**Files:**
- Modify:
  - `crates/edits-edit/src/textedit/spans.rs` (`follow`, `format`, `merge`)
  - `crates/edits-edit/src/session/text.rs` (`StylePatch::script`, `TextEdit::with`)

**Interfaces:**
- Consumes: `Span`, `RunLook`, `check` (Task 2).
- Produces:
  ```rust
  // spans.rs
  pub(crate) fn follow(old: &str, spans: &[Span], new: &str, typing: Option<(usize, &RunLook)>) -> Vec<Span>;
  pub(crate) fn format(text: &str, spans: &[Span], range: Range<usize>, patch: &StylePatch, main: f32) -> Vec<Span>;
  pub(crate) fn patch_look(look: &RunLook, patch: &StylePatch, main: f32) -> RunLook;
  pub(crate) fn merge(spans: Vec<Span>) -> Vec<Span>;
  // session/text.rs
  pub struct StylePatch { /* existing */ #[serde(default)] pub script: Option<String> } // "super" | "sub" | "none"
  #[derive(Debug, Clone, Serialize, Deserialize)]
  pub struct SpanFormat { pub start: u32, pub end: u32, pub patch: StylePatch } // UTF-16 into the step's text
  impl TextEdit {
      pub fn with(&self, text: Option<&str>, style: Option<&StylePatch>) -> TextEdit; // whole block, as today; also patches every span
      pub fn formatted(&self, f: &SpanFormat) -> TextEdit;                            // one range; ParaStyle unchanged
  }
  ```
  - `patch_look` behaves as follows:
    - Family, bold or italic set `own = None`. The own font cannot draw another face.
    - A colour sets `paint = None`.
    - `size` sets the size. In a whole-block `with`, it scales every span's size and rise by `new / old main`.
    - `script` sets size and rise as the rulings say.
  - `with(text)` runs `follow` from the edit's current text and spans.
  - `format` with an empty range returns the spans unchanged. The live session keeps the typing look (Task 7).

- [ ] **Step 1: Write the failing tests** in `spans.rs`. Use two looks, R (regular) and B (bold).
  - `follow_typing_after_a_bold_word_continues_bold`: text "a BOLD b", spans R..2, B..6, R..8. Insert "X" at byte 6. The new text is "a BOLDX b", and B ends at 7.
  - `follow_typing_at_the_start_takes_the_first_look`.
  - `follow_deleting_a_bold_word_leaves_no_empty_span`: delete "BOLD". The result is one R span, merged.
  - `follow_emptying_keeps_one_look`: new text "" gives one span with end 0 and look R. Typing "x" then gives R.
  - `follow_typing_look_applies_at_its_offset_only`: a typing look at byte 2 (B) applies to an insert at 2, and not to one at 3.
  - `format_bolds_a_range_inside_one_span`: R becomes R, B, R, with exact ends.
  - `format_across_spans_keeps_their_other_fields`: setting the colour over R..B keeps B's bold.
  - `superscript_sets_size_and_rise`: main 12 gives size 7.8 and rise 4.2. "none" gives back 12 and 0.
  - `a_whole_block_size_patch_scales_spans_and_rise`: 12 → 18 turns a span of 7.8 with rise 4.2 into 11.7 with rise 6.3.
  - `check_holds_after_every_operation`: run a fixed sequence of 200 random follows and formats (seeded `fastrand`-free LCG in the test), and `check` holds after each.
- [ ] **Step 2: Run** `cargo test -p edits-edit spans::`. Expected: FAIL.
- [ ] **Step 3: Implement** as specified. `follow` diffs by chars, prefix then suffix, as `breaks::local_lines` does.
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: pass.
- [ ] **Step 5: Commit** by name. Message: `M11 stage 4: spans follow text changes and take formats on a range`.

### Task 4: edits-text sets runs with their own paint and rise

**Files:**
- Modify: `crates/edits-text/src/lib.rs` (`FontSpan`, `Glyph`, `set_line`, the `Blocks` type, `pdf_text_fonts`), and every caller in the workspace (`edits-edit` write paths, items, writer if it uses them)

**Interfaces:**
- Produces:
  ```rust
  pub struct FontSpan { pub range: Range<usize>, pub font: FontId, pub scale: f32, pub rise: f32, pub look: u16 } // rise in points
  pub struct Glyph { /* existing */ pub look: u16 } // y includes the span's rise
  pub type Blocks<'a> = [(&'a Layout, f32, f32, f32, &'a [String])]; // last: paint operators per look index
  ```
  - `layout_runs` gives text outside every span `look 0` and rise 0.
  - `pdf_text_fonts` writes a look's paint string when the look changes within a block, starting with look 0's. It writes nothing else new.
  - Callers that have one colour pass `&[format!("{r} {g} {b} rg")]`, using the same number format as today, so their output stays byte-identical.

- [ ] **Step 1: Write the failing tests** in `edits-text`:
  - `a_span_rise_lifts_its_glyphs`: a span with rise 4 gives glyph y = the line's y + 4 for its glyphs only.
  - `paints_switch_per_look`: a block with looks 0 and 1 writes `0 0 0 rg`, then `1 0 0 rg` before the first look-1 glyph, then `0 0 0 rg` after it.
  - `one_paint_blocks_write_the_same_bytes`: a single-paint block's operators equal the pre-change output (a string fixed in the test from today's output).
- [ ] **Step 2: Run** `cargo test -p edits-text`. Expected: FAIL.
- [ ] **Step 3: Implement**, then update every caller.
- [ ] **Step 4: Run** `cargo test --workspace`, `damage-check` and `items-demo`. Item and writer output is unchanged.
- [ ] **Step 5: Commit** by name. Message: `M11 stage 4: set text carries a paint and a rise per run`.

### Task 5: Writing blocks span by span

**Files:**
- Modify:
  - `crates/edits-edit/src/session/text.rs` (`set_block`, `resolver_with`, `may_own_look`, kept rule, `TextEdit::force`, `draw_content_edits`)
  - `crates/edits-edit/src/textedit/breaks.rs` (`OwnWord::new` and `own_layout` per span)
  - `crates/edits-edit/src/textedit/write.rs` (`own_ops`, `block_ops`, `paint_ops` moved here from `preview.rs`)
  - `crates/edits-edit/src/textedit/fonts/mod.rs` (`FontResolver::for_look`)
  - `crates/edits-edit/src/textedit/preview.rs` (uses the moved `paint_ops`)

**Interfaces:**
- Consumes: Tasks 2–4.
- Produces:
  ```rust
  // fonts/mod.rs
  impl FontResolver { pub(crate) fn for_look(own: Option<Arc<OwnFont>>, look: &RunLook, rtl: bool, text: &str) -> FontResolver; } // for_block becomes for_look(own, &look_of_style(style), ..)
  // write.rs
  pub(crate) fn paint_ops(look: &RunLook, has_space: &dyn Fn(&str) -> bool) -> String; // the look's paint if its space resource exists, else RGB
  pub(crate) struct SetBlock { /* existing */ pub(crate) spans: Vec<Span>, pub(crate) looks: Vec<RunLook> } // looks indexed as FontSpan::look / Piece look
  // breaks.rs
  pub(crate) enum Piece { Own { codes: Vec<(u32, f32)>, look: u16 }, Face { font: FontId, size: f32, glyphs: Vec<edits_text::Glyph>, width: f32, rtl: bool, look: u16 } }
  // session/text.rs
  pub struct TextEdit { /* existing */ #[serde(skip)] pub force: bool } // set every line again (tests, bench)
  ```
  - On the own path, each word is cut by span, then by font run. Each piece is placed at its look's size and moved up by its rise.
  - `own_ops` writes a new `Tf` (the look's own key, or the edit font's), the paint and `Tz` only when they change from the last piece. Its output for a one-look block is byte-identical to today's.
  - A look without an own font draws its pieces through its own resolver's chain (fallback `Piece::Face`).
  - On the installed path, `FontSpan`s come from each look's resolver runs. `scale` is `look.size / style.size × match_scale`, and `rise` and `look` come from the look.
  - Kept line `k`: `!force && !restyled && squash(texts) equal && orig.looks == the looks of the new spans over line k` (merged, compared with `==`).

- [ ] **Step 1: Write the failing tests** in `text.rs`, on `pdf_with_fonts` fixtures, saving and reading back with `read_paragraphs`:
  - `a_bold_word_survives_a_sentence_rewrite`: in "A bold word here. Plain end.", replace "Plain end." with "New plain ending text." Read back: "bold" is still a bold span (Helvetica-Bold), and the rest is regular.
  - `a_spot_colour_survives_on_a_changed_line`: the changed line's operators contain `/CS0 cs 1 scn`, not `rg`.
  - `a_superscript_keeps_its_rise_on_a_new_line`: a long paragraph whose "2" superscript moves to the next line after an insert. Read back: its rise is still within 0.5 pt of 4.
  - `a_format_across_lines_sets_both`: making the last word of line 1 and the first of line 2 italic gives `kept == [false, false, true]` on a three-line block.
  - `a_fallback_in_a_small_span_takes_its_size`: typing "ş" (not in a WinAnsi Helvetica subset) inside a 7 pt span gives a `Piece::Face` at 7 × the match scale, not 12.
  - `a_span_set_bold_leaves_its_own_font`: a span patched bold uses the installed bold family, while the rest stays on the own font.
  - `a_bold_arabic_word_stays_bold`: an rtl block (installed path) with one bold run comes back after a rewrite with that word's glyphs in the bold installed face, in logical order.
  - `a_stage3_edit_without_spans_draws_as_before`: the same text change made with empty `spans`, and with one span of `look_of_style(&style)`, writes byte-identical page operators. Both read back with the style's look.
  - `forced_unchanged_text_sets_every_line`: `force` gives all `kept == false`, and the read-back spans equal the originals.
- [ ] **Step 2: Run** `cargo test -p edits-edit`. Expected: the new tests FAIL.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run** the checks:
  - `cargo test --workspace` passes.
  - `damage-check` reports zero.
  - `own-check target/own-corpus`, `rewrite-check`, `content-check` and `arabic-check` are no worse than the baseline.
  - `text-edit` on `corpus/files/word/report-calibri.pdf` page 1, paragraph `0.464.0`, with one word changed: the after picture keeps the bold and italic words. Look at it.
  - `text-type` is within 20% of the baseline.
- [ ] **Step 5: Commit** by name. Message: `M11 stage 4: each span is written in its own look`.

### Task 6: `edits-bench style-check`, the stage gate

**Files:**
- Create: `crates/edits-bench/src/style_check.rs`
- Modify: `crates/edits-bench/src/main.rs` (command and usage line)

**Interfaces:**
- Consumes: `TextEdit::force` (Task 5); `render_page`, `compare_at` and `SMOOTHING` from `content_check.rs`.
- Produces: `edits-bench style-check [DIR...]` (default dirs `corpus/files/word`, `corpus/files/latex`, `corpus/files/real`).
  - For every paragraph with more than one look, it runs two tests:
    1. **retype:** force every line, save to a temp file, render the page before and after at 2 px/pt, and count pixels above `SMOOTHING` inside the paragraph's box.
    2. **rewrite:** the "bold words survive" check from the rulings.
  - It prints one line per paragraph (`file page id looks retype_px rewrite ok|LOST <what>`), then a summary.
  - It exits non-zero unless `retype_px == 0` for at least 95% of paragraphs and no rewrite lost a look.
  - It uses a session test hook that is not `cfg(test)`: a `pub fn set_paragraph_forced(&mut self, index, id) -> Result<(), EditError>` in `session/text.rs`, documented "for checks only".

- [ ] **Step 1: Write the command and a unit test for its counting.** The test `retype_counts_pixels_inside_the_box_only` uses two small fixed bitmaps. The gate is absolute: before this stage there are no spans to read back, so no baseline run is possible.
- [ ] **Step 2: Run it on HEAD.** Expected:
  - at least 95% zero-pixel retypes;
  - no lost looks;
  - at least 20 mixed paragraphs in total across the three dirs. If fewer, add Word-exported files with bold, italic, coloured and superscript runs to `corpus/files/word` (with their source `.txt`) until there are.
- [ ] **Step 3: Fix the failures it finds** in the Task 5 code. Every paragraph it fails is either fixed, or recorded in the report with its reason (for example, PDFium smoothing differs on a changed `Tf`). The 95% gate holds either way.
- [ ] **Step 4: Run** `core` and `app` (Global Constraints). They must show no regression. Then run `text-type`.
- [ ] **Step 5: Commit** by name. Message: `M11 stage 4: style-check: retyped paragraphs keep their pixels and looks`.

**This task is a hard stop:** Tasks 7 and 8 do not start until it passes.

### Task 7: Live steps, span answers, commands and the agent

**Files:**
- Modify:
  - `crates/edits-edit/src/session/live.rs` (`live_set`, `commit_live`, `Live::typing`, `LiveSet::spans`)
  - `src-tauri/src/textedit.rs` (`para_live`, `para_commit`, `ParagraphView::spans`, `paragraph_set` range)
  - `src-tauri/src/agent/tools.rs` (`paragraph_set` schema), `ui/src/agent-content.ts`, `ui/src/api.ts`
  - `crates/edits-bench/src/text_type.rs` (new signature)
- Create: `tests/agent/spans.json`

**Interfaces:**
- Consumes: `SpanFormat`, `TextEdit::formatted`, `follow` (Tasks 2–5).
- Produces:
  ```rust
  // live.rs
  #[derive(Debug, Clone, Deserialize)] pub struct LiveStep { pub text: String, #[serde(default)] pub format: Option<SpanFormat> }
  pub fn live_set(&mut self, steps: &[LiveStep]) -> Result<LiveSet, EditError>; // empty steps = lay out the current state
  pub fn commit_live(&mut self, steps: &[LiveStep]) -> Result<(), EditError>;
  pub struct LiveSet { /* existing */ pub spans: Vec<SpanView> }
  ```
  ```ts
  // api.ts
  export interface SpanView { start: number; end: number; look: RunLook }
  export interface LiveStep { text: string; format?: { start: number; end: number; patch: ParaStylePatch } }
  paraLive(doc, steps: LiveStep[], pageW, pageH, seq): Promise<LiveView>   // LiveView gains spans
  paraCommit(doc, steps: LiveStep[], redraw): Promise<Changed>
  paragraphSet(doc, page, id, text, style, range?: [number, number])
  ```
  - A whole-block patch (`align`, or a ParaBar change with nothing selected while the block is empty) travels as a format covering the whole text with `start == 0 && end == len`. `live_set` applies `align` to `ParaStyle`, and the rest to spans as `with` does.
  - A format with `start == end` sets `Live::typing` and changes no span.
  - Agent `paragraph_set` gains:
    - `start` and `end` (integers, UTF-16 into the new text), which apply the style fields to that range only. Without them it formats the whole paragraph, as today.
    - `script` (enum `super`, `sub`, `none`).
  - `paragraphs` answers carry `spans` (UTF-16 ranges and looks).

- [ ] **Step 1: Write the failing tests** in `live.rs`:
  - `steps_apply_in_order`: one step with text "a b", then one with a format bold [2,3) on "a b", then one with text "a bX". The final spans have "bX" bold.
  - `a_caret_format_sets_the_typing_look`: a step with format [1,1) bold, then text with "Z" inserted at 1. "Z" is bold.
  - `commit_writes_the_spans`: after a commit and a save, reading back gives the bold span.
  - `live_spans_answer_in_utf16`: with "😀 x" and "x" bold, the answer's span for "x" is [3,4).
- [ ] **Step 2: Run** them. Expected: FAIL.
- [ ] **Step 3: Implement the Rust side, the commands and `api.ts`.** Keep `text-type` compiling: it sends one text step per character.
- [ ] **Step 4: Write `tests/agent/spans.json`.**
  1. Open a copy of `corpus/files/word/report-calibri.pdf`.
  2. Read `paragraphs` on page 1 and expect `0.464.0` to have more than one look.
  3. Call `paragraph_set` with `start`/`end` over one word and `bold: true`.
  4. Read `paragraphs` again: that word's span is bold and the others are unchanged.
  5. Call `paragraph_set` with `script: "super"` on one character, and save.
  6. Run it: `node scripts/agent-drive.mjs tests/agent/spans.json OUTDIR`.
- [ ] **Step 5: Run** `cargo test --workspace`, `npm run lint; npm run check`, `text-type`, and the stage 3 UI scenarios `textedit-live.json` and `textedit.json`. The front end still sends steps that hold only text, so they must pass unchanged.
- [ ] **Step 6: Commit** by name. Message: `M11 stage 4: the live editor takes steps with formats and answers its spans`.

### Task 8: Formatting the selection in ParaBar

**Files:**
- Modify:
  - `ui/src/textedit.ts` (the step queue, `restyle` on the selection, the typing look, the spans from answers, the removed mixed note)
  - `ui/src/ParaBar.svelte` (state from the selection, superscript and subscript buttons)
  - `ui/src/i18n.svelte.ts` (`para.super`, `para.sub`, both languages; remove `etext.mixed`)
  - `scripts/gen-icons.mjs` (two icons, if Kubai has them; otherwise text buttons `x²`/`x₂` built in code)
- Create: `tests/ui/textedit-style.json`

**Interfaces:**
- Consumes: `paraLive(doc, steps, …)`, `LiveView.spans` (Task 7).
- Produces: in `textedit.ts`, `restyle(patch: ParaStylePatch)` changes the selection (`[selectionStart, selectionEnd)`), or sets the typing look when nothing is selected. `align` always applies to the block. `selectionLook(): Partial<RunLook> & { mixed: string[] }`: the common look over the selection, naming the fields that differ. ParaBar reads it.
  - Toggles take their state from `selectionLook()`. Bold shows pressed when the whole selection is bold. Clicking it then sets `bold: false`; otherwise it sets `true`.
  - The size field shows the common size, or is empty when sizes differ. The family select works the same way.
  - Superscript and subscript are toggles: pressed when the selection is all super or all sub. Clicking a pressed one sends `script: "none"`.
  - Every change keeps focus in the hidden textarea and keeps the selection, as ParaBar controls do today (`.parabar`).

- [ ] **Step 1: Write the scenario** `tests/ui/textedit-style.json`. It runs on a copy of `report-calibri.pdf`.
  1. Open paragraph `0.464.0`.
  2. Select the word "emphasised" with Shift+Ctrl+Right, then press ParaBar's Bold.
  3. Check that `__viewer`'s live answer has that range bold and the others unchanged.
  4. Press Escape. The page is unchanged (screenshot).
  5. Reopen. Select one character and press Superscript. Type a character after it: the new character is superscript too.
  6. Click away (commit), then Undo: one step back restores the paragraph.
  7. Redo, then save.
  8. Read back with the `paragraphs` tool, or `__viewer`'s paragraph view: the superscript span is present.
  9. ParaBar state: with the caret inside "important" (bold in the file), Bold shows pressed.
- [ ] **Step 2: Run** it on the release build. Expected: FAIL.
- [ ] **Step 3: Implement** as specified. Text-only changes collapse in the queue; format steps never do. Answers older than the newest `seq` are dropped, as in stage 3.
- [ ] **Step 4: Run** `npm run lint; npm run check`, the new scenario, and `textedit.json`, `textedit-live.json`, `textedit-font.json`, `textedit-fallback.json`, `textedit-select.json` and `design.json`. All pass. Run them with `UI_SINGLE_INSTANCE=1` where CLAUDE.md says so.
- [ ] **Step 5: Commit** by name. Message: `M11 stage 4: ParaBar formats the selected text, with superscript and subscript`.

### Task 9: Checks, benchmarks and docs; stage 4 done

**Files:**
- Modify: `docs/milestones.md` (tick stage 4, notes with numbers), `CLAUDE.md` (content-model note: spans, `style-check`, `textedit-style.json`, `tests/agent/spans.json`; one "Check with" list, plain short sentences)

- [ ] **Step 1: Run every check on a release build**, compared with Task 1's baseline:
  - `core` (2 runs) and `app` (3 runs, interleaved with the base build).
  - `text-type`, `style-check`, `own-check target/own-corpus`, `rewrite-check`, `damage-check`, `content-check`, `arabic-check`, `text-check` and `group-check`.
  - `tests/close.ps1`.
  - Every `tests/ui/textedit*.json`, and `tests/agent/spans.json` and `content.json`.

  Expected: no regression, and the gates hold.
- [ ] **Step 2: Update the docs.** In `docs/milestones.md`, tick stage 4 and add one notes paragraph with the numbers, in the style of stage 3's. Update `CLAUDE.md` as listed.
- [ ] **Step 3: Commit** by name. Message: `M11 stage 4: checks, benchmarks and docs; stage 4 done`.
