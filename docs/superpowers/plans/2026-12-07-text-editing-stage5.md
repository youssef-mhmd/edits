# Text editing rebuild, stage 5 (Arabic in the file's own font): implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Edited Arabic is set in the file's own embedded font, with each letter in the form the page already shows for it. Only words that need a form the page never shows fall back, whole.

**Architecture:**
- For each own font on a page, a **form table** is learned from the page's own lines. It maps (letter, form) to the glyphs that drew it, with their offsets. It also holds lam-alef ligatures and where marks sit on their letters (`textedit/fonts/forms.rs`).
- The font chain asks a source about a **whole word** for joining scripts. The own source answers yes only when the table has every form the word needs.
- The three places that keep right-to-left text off the own path go: `may_own`, `FontResolver::for_look` and `OwnFont::covers`.
- The own-path layout learns right to left: lines start at the right, words and runs follow bidi order, and an Arabic word's glyphs are drawn in visual order at their learned offsets.
- `own_ops` wraps a word in `/ActualText` when its codes would not read back as its text.

**Tech Stack:** Rust 1.88 (edits-edit, edits-text, edits-bench), unicode-bidi (already a dependency), Svelte 5 and TypeScript (one front-end line), and the node UI driver.

**Spec:** `docs/superpowers/specs/2026-12-03-text-editing-rebuild-design.md`. The relevant parts are 2, 3, 5.3 ("Arabic in the file's own font"), 5.7 (`/ActualText`) and the stage 5 row of 6. Earlier plan: `docs/superpowers/plans/2026-12-06-text-editing-stage4.md`. The code map for this stage is in the controller's scratchpad; the briefs carry what each task needs.

**Scope:** Stage 5 only. Hebrew, Syriac and the Indic scripts are stage 6. They keep their current path; only Arabic-script words (U+0600–06FF, 0750–077F, 08A0–08FF, FB50–FDFF, FE70–FEFF) get forms. Extending a subset with new glyphs is not in this project (spec 7).

## Rulings on the spec

- **Joining types** are a fixed table in `forms.rs`, not a new dependency.
  - Right-joining: U+0622–0625, 0627, 0629, 062F–0632, 0648, 0671–0673, 0675–0677, 0688–0699, 06C0, 06C3–06CB, 06CD, 06CF, 06D2, 06D3, 06D5, 06EE, 06EF.
  - Non-joining: U+0621, 0674, digits and punctuation, and every character outside the Arabic blocks.
  - Join-causing: U+0640 (tatweel) and U+200D.
  - Transparent: every mark (`content::layout::is_mark`) and U+200C is *not* transparent but non-joining.
  - Dual-joining: every other letter in U+0620–06FF, 0750–077F and 08A0–08FF.
- **Forms** follow the Unicode joining rules over a word, skipping transparent marks.
  - A letter joins the previous letter when that letter is dual-joining or join-causing.
  - It joins the next letter when it is itself dual-joining or join-causing, and the next is dual, right-joining or join-causing.
  - Joined both ways gives medial, only the previous gives final, only the next gives initial, and neither gives isolated.
- **Learning** (`FormTable::learn`), per font object (`Ref`) per page:
  - Walk the page's layout lines. Take each `Line::units` entry whose glyphs all come from this font.
  - Its base letter is the first non-mark char of `letters(logical[unit.range])`. Its form comes from its neighbours in the same word of the logical text, by the rule above.
  - When the base glyph's own text is a presentation form (U+FB50–FDFF, U+FE70–FEFF), that form wins over the neighbours.
  - The entry is the unit's non-mark glyphs (the body, plus Chrome's `part` dots). Each glyph has its code and its offset (dx, dy) from the first glyph's origin, as a share of the run's size. The entry's advance is the font's width of the widest glyph.
  - When the page draws one (letter, form) with different entries, the most common one is kept; a tie keeps the first seen.
  - **Lam-alef:** a unit whose letters are lam then an alef (U+0622, 0623, 0625 or 0627) and whose body is one glyph is a ligature entry `(alef, Isolated|Final)`. Final when the lam joins the letter before it.
  - **Marks:** a mark glyph in a unit is learned as `(mark char) → code`, and its offset from the unit's first body glyph as `(base letter, base form, mark char) → (dx, dy)`, most common kept.
  - Fonts with no program, Type3 fonts and vertical fonts learn no table. That is `drawable` returning `None`.
- **Shaping a word** (`FormTable::shape`):
  - It gives glyphs in **visual order** (right to left for the Arabic letters), each with its code and its position within the word. It also gives the word's advance and the byte start of each cluster, for caret edges.
  - Lam followed by an alef uses the ligature entry when learned. Otherwise it uses lam's form and the alef's final form, when both are learned.
  - A mark uses its learned offset for its base's (letter, form) when there is one. Otherwise the centre of its ink (`Font::mark_ink`) goes over the centre of the base's advance, with dy 0.
  - A char outside the Arabic letters (a digit, punctuation, a Latin letter inside the word) takes its code from `OwnFont::chars`. Brackets in a right-to-left run are mirrored: they take the code of the mirrored char.
  - Any (letter, form), ligature-or-letters or char the table cannot give makes `shape` return `None`, so the whole word falls back.
  - `shape` *is* the shaping for the own path. Arabic is never written unshaped: a word whose forms are not all known goes to the installed chain, which shapes with rustybuzz.
- **The embedded program's own GSUB** (spec 5.3, last sentence) is not used in this stage. Word and Chrome subsets drop their layout tables. Shaping an embedded program would need edits-text to take font bytes and map glyph ids back to PDF codes. Learned forms serve both producers in the gate. If a full embed with GSUB turns up in the corpus, the stage 5 notes record it as a known limit.
- **Choosing the path.**
  - `FontSource` gains `fn covers_word(&self, ctx: &Context) -> Option<Coverage> { None }`. `FontResolver::runs` asks it first, for a unit that holds a joining char. A source that answers `Some` decides for the whole word; `None` falls through to the per-char `covers`.
  - `OwnSource` answers `Some(Covered)` when its font's table shapes the word. It answers `Some(Missing)` when there is a table that cannot shape it, and `None` when there is no table.
  - `OwnFont::covers` still refuses joining chars one by one, so a joining char is reached only through words.
  - `may_own` drops `!e.style.rtl`. `FontResolver::for_look` adds the own source for right-to-left looks too.
  - The share rule stays (`OWN_SHARE` = 0.5, over non-space chars). A char in an Arabic word counts as covered when its word is.
  - `Session::paragraphs` keeps `own_chars` for left-to-right paragraphs. For right-to-left ones it is empty. Instead `Paragraph` gains `own_words: bool`: true when the main look's own font has a form table. The front end's `own` test (`textedit.ts`, `sameFace && !ed.para.rtl`) becomes `sameFace && (ed.para.rtl ? ed.para.own_words : true)`, and it only chooses how the editor's note reads.
- **Right-to-left own lines.**
  - A right-to-left paragraph's lines are placed from the right edge: `style.x + width − indent`, with the stage 3 justify rules mirrored.
  - Words are broken in logical order, as on the left-to-right path. Each line is then put in visual order with `unicode_bidi` at the paragraph's level, so a Latin word or a number inside keeps its own order.
  - The same bidi pass fixes the stage 2 limit: several Arabic words in a left-to-right own-font line come out in bidi order.
  - Word spaces use the own font's space code and width, as today.
- **`/ActualText`.** For each own-path word, read its written codes back through `Font::text` and `letters`, in logical order. If that differs from the word's text, the word's glyphs are wrapped in `/Span << /ActualText <FEFF…> >> BDC … EMC`, with the text as UTF-16BE hex. Words that read back right get no wrapper. The reader already keeps such text (`Interp::actual_text`).
- **The gate** (spec 6, stage 5 row) is `edits-bench forms-check`. It covers the six `corpus/files/word/ar-report-*.pdf` files and `corpus/files/generated/arabic-mixed.pdf` (the Chrome-made file). It runs on every editable right-to-left paragraph with at least three Arabic words, on at most 10 pages per file:
  1. **Coverage (the spec's 80%).** Insert the fixed Arabic sentence (`text_type::sentence(true)`) at the paragraph's typing point (`text_type::typing_point`), save, and read back. An inserted Arabic word counts as set in the file's font when every glyph that drew it is in a run whose font `Ref` is the paragraph's own font. Gate: **at least 80%** of inserted Arabic words over all paragraphs.
  2. **Fidelity.** Force every line of the paragraph to be set again (`set_paragraph_forced`), save, and read back. Each Arabic word set on the own path must draw the same codes, in the same visual order, as the file did. Gate: **at least 95%** of such words.
  3. **Round trip.** The read-back logical text of each edited paragraph equals the text that was set. PDFium's page text (`Engine::page_text`, `letters` and whitespace squashed) contains each inserted Arabic word. Gate: **at least 99%** of paragraphs for both, with every miss listed and given a reason.
  - It prints one line per paragraph (`file page id words own/total fidelity ok|DIFF roundtrip ok|MISS`), the totals per file, the totals over all, and the same counts for the Arabic files in `corpus/files/real` (for information, not gated). It exits non-zero when a gate fails.
- **Task order (spec 8):** baselines and the gate's measurement first (it fails), then joining and learning, shaping, the path choice, layout and writing, then the caret and the live editor, then the gate, then the docs.

## Global Constraints

- **Speed first.** Run `edits-bench core` and `edits-bench app` on a release build at the start of Task 1, after Task 7 and in Task 8. Record the numbers in the M11 notes. A regression blocks. The gate is "no worse than the Task 1 baseline beyond run-to-run noise":
  - `target/release/edits-bench.exe core corpus/files/synthetic/latin-text-2000p.pdf corpus/files/synthetic/vector-heavy-5p.pdf`, two runs.
  - `target/release/edits-bench.exe app --exe target/release/edits.exe corpus/files/synthetic/latin-text-2000p.pdf`, three runs, interleaved with Task 1's `edits-base.exe`.
- **Typing speed (5.4):** `edits-bench text-type` p95 stays under 50 ms typical and under 100 ms on the largest block. It must stay within 20% of the Task 1 baseline, measured in pairs interleaved with Task 1's `edits-bench-base.exe`. Learning a page's form table happens once per open (cached with the own font), never per key.
- PDFium only on the render thread. Nothing in this plan adds a PDFium call outside `Engine`.
- `unsafe` stays denied. No GPL or AGPL code; `cargo deny check licenses` passes. **No new dependencies.**
- Arabic is never written without shaping, and text stays in logical order (CLAUDE.md). Learned forms are the own path's shaping; a word they cannot shape falls back whole to the installed chain (rustybuzz).
- Malformed PDFs never crash or hang. Learning must survive glyphs with no text, marks with no base letter, U+FFFD, codes that map to several letters, two codes for one (letter, form), zero-size runs and NaN positions.
- Undo stays as it is (spec 3): one `set_paragraph` per committed edit, then `rebuild`.
- New serde fields are `#[serde(default)]` or `#[serde(skip)]`. Recovery files from 1.0 and from stages 3 and 4 still load. An old right-to-left edit is set again on the own path only when the edit is changed; loading alone redraws it as it was saved.
- **Anti-goals (2):**
  - `damage-check` stays at zero changes outside edits.
  - `arabic-check` is unchanged or better (spec 6).
  - `own-check`, `rewrite-check`, `text-edit`, `content-check`, `text-check`, `group-check` and `style-check` (its three gates) are no worse than the Task 1 baseline.
  - Run own-check on `target/own-corpus` (junctions without `synthetic/vector-heavy-5p.pdf`).
- UI scenarios run on copies of corpus files in their output folder, never on the corpus file itself. **Never set `UI_SINGLE_INSTANCE`** while the owner's installed edits.exe is running (`Get-Process edits`): a launch step would be handed to their app. A scenario's launch step is replaced by a normal open in a scratch copy, and the report says so.
- Interface strings go in `ui/src/i18n.svelte.ts`, with keys in English and Arabic. No `:has()` selectors. Colours are CSS variables.
- Before each commit, run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`. Tasks that touch `ui/` also run `npm run lint; npm run check`.
- Build Unicode escapes in code (Arabic test strings as `\u{…}` escapes or `char::from_u32`), and check new files with `od -c`. Script-written files use `newline=''`. Content with backslashes goes through the editor tool, not shell heredocs.
- **Commit hygiene.** Stage files by name, never `git add -A` or `git add .`. The tree holds unrelated untracked plan files. Messages start with `M11 stage 5: ` and end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **A word that needs a form the page never shows.**
   - Expected: the whole word falls back to the installed chain, shaped and joined, sized to the alef height. Its neighbours stay in the file's font.
   - Test: `a_word_with_an_unseen_form_falls_back_whole` (Task 4).
2. **Lam-alef and stacked marks** (shadda with fatha, tanween, a hamza above or below).
   - Expected: the ligature is used when the page has it, and marks sit where the page puts them on that letter form.
   - Tests: `lam_alef_uses_the_learned_ligature`, `lam_alef_without_a_ligature_uses_two_forms` and `stacked_marks_keep_their_learned_offsets` (Task 3).
3. **An Arabic line with an English word, a number and brackets.**
   - Expected: the English word and the number keep left-to-right order inside the right-to-left line, the brackets are mirrored, and the logical text reads back unchanged.
   - Tests: `a_latin_word_and_digits_in_an_arabic_line_keep_their_order` and `brackets_in_an_arabic_line_are_mirrored` (Task 5).
4. **Typing in the middle of an own-font Arabic word.**
   - Expected: the letters next to the caret change form (final to medial, isolated to initial), and the word is set again. The caret sits between the right clusters.
   - Tests: `typing_inside_a_word_changes_its_neighbours_forms` (Task 5) and `caret_stops_in_an_own_arabic_line_run_right_to_left` (Task 6).
5. **A font whose page data conflicts or says nothing.**
   - Expected: two codes for one (letter, form) keep the more common. Codes with no text are skipped. A Type3 or programless Arabic font learns no table, and its paragraphs stay on the installed path as before.
   - Tests: `a_conflicting_form_keeps_the_most_common_code` and `a_font_without_a_program_learns_no_forms` (Task 2).

---

### Task 1: Baselines, and the gate's measurement

**Files:**
- Create: `crates/edits-bench/src/forms_check.rs`
- Modify: `crates/edits-bench/src/main.rs` (command and usage line), `crates/edits-bench/src/text_type.rs` (make `sentence` and `typing_point` `pub(crate)` if they are not)

**Interfaces:**
- Consumes: `Session::set_paragraph_forced` (stage 4), `Session::paragraphs`, `content::layout`, `write::is_edit_font`, and `Engine::page_text`.
- Produces: `edits-bench forms-check [FILE|DIR...]`. The defaults are the six `word/ar-report-*.pdf` files, `generated/arabic-mixed.pdf`, and `real` for information. It measures and prints as the rulings say, and exits non-zero when a gate fails.

- [ ] **Step 1: Record the baseline.**
  1. Build with `npx tauri build --no-bundle` and `cargo build --release -p edits-bench`.
  2. Copy `edits.exe` and `edits-bench.exe` to `edits-base.exe` and `edits-bench-base.exe` in the SDD workspace's `baseline/` folder.
  3. Run `core` and `app` (Global Constraints) and save their output there.
  4. Also save the output of `own-check target/own-corpus`, `rewrite-check`, `damage-check`, `content-check`, `arabic-check`, `text-check`, `group-check`, `style-check` and `text-type`.
- [ ] **Step 2: Write the unit tests** in `forms_check.rs`:
  - `arabic_words_skip_latin_and_digits`: the word splitter over "كتب Word ٢٠٢٤ قلم" gives the two Arabic words only.
  - `a_word_counts_as_own_only_when_every_glyph_is_in_the_own_font`: a word drawn by three glyphs, one of them in an `EditsE` font, does not count.
- [ ] **Step 3: Implement the command.** Run it on HEAD with the default arguments. Expected:
  - coverage close to 0%, because right-to-left text never takes the own path yet;
  - a non-zero exit;
  - at least 40 gated paragraphs across the seven files. If there are fewer, report it: the gate needs a larger Arabic corpus first.
- [ ] **Step 4: Save its output** in `baseline/forms-check.txt`.
- [ ] **Step 5: Commit** by name. Message: `M11 stage 5: forms-check measures Arabic words set in the file's font`.

### Task 2: Joining types and the learned form table

**Files:**
- Create: `crates/edits-edit/src/textedit/fonts/forms.rs`
- Modify: `crates/edits-edit/src/textedit/fonts/mod.rs` (`mod forms;`), `crates/edits-edit/src/textedit/fonts/own.rs` (`OwnFont::forms`, filled in `OwnFonts::get`)

**Interfaces:**
- Consumes: `PageContent::runs()`, `content::layout::{layout, Line, Unit, letters, is_mark}`, `Font::text`, `Font::mark_ink`.
- Produces:
  ```rust
  // textedit/fonts/forms.rs
  #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub enum Joining { Dual, Right, Causing, Transparent, None }
  pub fn joining(ch: char) -> Joining;
  #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub enum Form { Isolated, Initial, Medial, Final }
  pub fn forms(word: &[char]) -> Vec<Option<Form>>;            // None for chars that are not joining letters
  #[derive(Clone, Debug, PartialEq)] pub struct FormGlyph { pub code: u32, pub dx: f32, pub dy: f32 } // share of size, from the entry's first glyph
  #[derive(Clone, Debug, PartialEq)] pub struct FormEntry { pub glyphs: Vec<FormGlyph>, pub advance: f32 } // advance: share of size
  pub struct FormTable { /* letters, lam_alef, marks, mark_offsets */ }
  impl FormTable {
      pub fn learn(c: &PageContent, lines: &[Line], font: Ref) -> Option<FormTable>; // None when nothing was learned
      pub fn entry(&self, letter: char, form: Form) -> Option<&FormEntry>;
      pub fn lam_alef(&self, alef: char, form: Form) -> Option<&FormEntry>;
      pub fn mark(&self, mark: char) -> Option<u32>;
      pub fn mark_offset(&self, letter: char, form: Form, mark: char) -> Option<(f32, f32)>;
  }
  // textedit/fonts/own.rs
  pub(crate) struct OwnFont { /* existing */ pub forms: Option<Arc<FormTable>> }
  ```
  - `OwnFonts` computes the page's layout once and caches it with the fonts. A font whose `drawable` is `None` gets `forms: None`.

- [ ] **Step 1: Write the failing tests** in `forms.rs`. Build the pages with the existing Arabic test helpers in `content/layout.rs` tests.
  - `joining_types_follow_the_table`: alef `Right`, beh `Dual`, hamza `None`, tatweel `Causing`, fatha `Transparent`, Latin `a` `None`.
  - `forms_of_a_word`: "بيت" gives Initial, Medial, Final. "دار" gives Isolated, Final, Isolated. "بَيت" (fatha after beh) gives Initial, None, Medial, Final.
  - `a_page_teaches_each_letter_form`: a line drawn in one font with codes chosen per form gives each (letter, form) its code.
  - `a_presentation_form_names_its_own_form`: a glyph whose text is U+FEE0 (lam medial) learns (lam, Medial), whatever its neighbours say.
  - `a_conflicting_form_keeps_the_most_common_code`: (beh, Initial) drawn twice with code 10 and once with code 11 keeps 10.
  - `chromes_dotted_parts_join_their_letter_entry`: a letter drawn as body plus a `part` dot (ActualText) learns a two-glyph entry with the dot's offset.
  - `lam_alef_is_learned_as_a_ligature`: a unit "لا" drawn by one glyph learns `lam_alef('ا', Isolated)`.
  - `marks_learn_their_code_and_offset`: a shadda over a medial seen learns its code and its (dx, dy).
  - `a_font_without_a_program_learns_no_forms`: a Type3 Arabic font gives `None`.
  - `learning_survives_bad_glyphs`: glyphs with empty text, U+FFFD, NaN x and a mark with no letter learn nothing from those glyphs and do not panic.
- [ ] **Step 2: Run** `cargo test -p edits-edit forms`. Expected: FAIL to compile.
- [ ] **Step 3: Implement** as the rulings say. `OwnFonts::get` fills `OwnFont::forms` once per font per page.
- [ ] **Step 4: Run** the tests, then `cargo test --workspace`. Expected: pass, with no change to any bench, since nothing reads the table yet.
- [ ] **Step 5: Commit** by name. Message: `M11 stage 5: each own font learns its Arabic letter forms from the page`.

### Task 3: Shaping a word from the learned forms

**Files:**
- Modify: `crates/edits-edit/src/textedit/fonts/forms.rs`

**Interfaces:**
- Consumes: `FormTable` (Task 2), `OwnFont::chars`, `Font::mark_ink`.
- Produces:
  ```rust
  #[derive(Clone, Debug, PartialEq)] pub struct ShapedGlyph { pub code: u32, pub x: f32, pub y: f32 } // share of size, from the word's left edge, baseline 0
  #[derive(Clone, Debug, PartialEq)] pub struct Shaped {
      pub glyphs: Vec<ShapedGlyph>,     // visual order, left to right
      pub advance: f32,                 // share of size
      pub edges: Vec<(usize, f32, f32)>,// per cluster: byte start in the word, x0, x1 (share of size)
  }
  impl FormTable { pub fn shape(&self, word: &str, chars: &HashMap<char, u32>, widths: &dyn Fn(u32) -> f32, mark_ink: &dyn Fn(u32) -> Option<(f32, f32)>) -> Option<Shaped>; }
  ```
  - `widths(code)` is the font's width as a share of size; `OwnWord` passes `h_scale` and size on top.
  - Kerns are not applied here. `OwnWord` applies `OwnFont::kerns` between adjacent body glyphs in visual order, as it does for left-to-right words.

- [ ] **Step 1: Write the failing tests:**
  - `a_learned_word_shapes_right_to_left`: with (beh, Initial), (yeh, Medial) and (teh, Final) learned, "بيت" gives three glyphs, teh's leftmost and beh's rightmost. Each sits at the sum of the advances to its right.
  - `an_unseen_form_returns_none`: with (beh, Final) unknown, "كتب" returns `None`.
  - `lam_alef_uses_the_learned_ligature` and `lam_alef_without_a_ligature_uses_two_forms`.
  - `stacked_marks_keep_their_learned_offsets`: shadda then fatha on a medial letter take their learned offsets. A mark with no learned offset is centred on its base by its ink.
  - `a_digit_inside_an_arabic_word_uses_the_fonts_code`: "ب٢" uses `chars['٢']`.
  - `brackets_in_an_arabic_word_are_mirrored`: "(بيت)" draws the code of ")" at the right end, which reads as "(".
  - `edges_cover_each_cluster_once`: the edges of "بَيت" are three clusters (beh with its fatha), and their byte starts are 0, 4 and 6.
- [ ] **Step 2: Run** `cargo test -p edits-edit forms`. Expected: FAIL.
- [ ] **Step 3: Implement** `shape` as the rulings say.
- [ ] **Step 4: Run** the tests. Expected: pass.
- [ ] **Step 5: Commit** by name. Message: `M11 stage 5: Arabic words are shaped from the forms the page shows`.

### Task 4: The own font takes whole Arabic words

**Files:**
- Modify:
  - `crates/edits-edit/src/textedit/fonts/mod.rs` (`FontSource::covers_word`, `FontResolver::runs`, `for_look`)
  - `crates/edits-edit/src/textedit/fonts/own.rs` (`OwnSource::covers_word`, `own_share`)
  - `crates/edits-edit/src/session/text.rs` (`may_own`, `looks_share`, `Paragraph::own_words`)
  - `ui/src/api.ts` (`Paragraph.own_words`), `ui/src/textedit.ts` (the `own` test)

**Interfaces:**
- Consumes: `FormTable::shape` (Task 3).
- Produces: `FontSource::covers_word(&self, ctx: &Context) -> Option<Coverage>` (default `None`). `Context` loses its `#[allow(dead_code)]`. `Paragraph { /* existing */ #[serde(default)] pub own_words: bool }`.

- [ ] **Step 1: Write the failing tests:**
  - In `fonts/mod.rs`: `a_word_source_decides_the_whole_word` (with a `Fake` source answering `covers_word`) and `a_word_source_that_says_nothing_falls_through_to_chars`.
  - In `session/text.rs`:
    - `an_arabic_paragraph_whose_forms_are_all_on_the_page_takes_the_own_path`: the paragraph, re-set with forms learned from its own words, has `main_own` set.
    - `a_word_with_an_unseen_form_falls_back_whole`: the fallback piece holds the whole word, sized by alef height, and its neighbours stay `FaceRef::Own`.
    - `an_arabic_paragraph_with_few_known_words_stays_installed`: with fewer than half its chars covered, it takes the installed path.
    - `a_programless_arabic_font_stays_installed`.
- [ ] **Step 2: Run** them. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - Drop the three right-to-left exclusions as the rulings say, keeping their comments' reasons where they still hold.
  - Count shares by words.
  - Fill `own_words`, and change the one front-end test.
  - The own-path layout is not right to left yet (Task 5). Until then, keep `main_own` returning `None` for right-to-left blocks behind one `const RTL_OWN_LAYOUT: bool = false`, so this commit changes no output. The resolver-level tests above call the resolver directly.
- [ ] **Step 4: Run** `cargo test --workspace`, `npm run lint; npm run check`, `arabic-check` and `style-check`. Expected: same results as the baseline.
- [ ] **Step 5: Commit** by name. Message: `M11 stage 5: the file's font answers for whole Arabic words`.

### Task 5: Right-to-left own lines, written with ActualText

**Files:**
- Modify:
  - `crates/edits-edit/src/textedit/breaks.rs` (`own_layout`, `OwnWord::new`, `Piece::Own`)
  - `crates/edits-edit/src/textedit/write.rs` (`own_ops`)
  - `crates/edits-edit/src/session/text.rs` (remove `RTL_OWN_LAYOUT`)

**Interfaces:**
- Consumes: `FormTable::shape` and `Shaped` (Task 3), `covers_word` (Task 4).
- Produces:
  - `Piece::Own` carries positioned glyphs: `glyphs: Vec<(u32, f32, f32)>` (code, x, y from the piece's start in points), replacing `codes: Vec<(u32, f32)>`. Left-to-right pieces get y 0 and x from advances plus kerns, so their output is byte-identical to before.
  - It also carries `actual: Option<String>`, the text to wrap the piece in when its codes do not read back.
  - `OwnLine` gains `rtl: bool`.
  - `OwnWord::edges` stays as `(byte, x)` pairs in visual order. For right-to-left clusters they come from `Shaped::edges`.

- [ ] **Step 1: Write the failing tests** in `session/text.rs`, on Arabic pages built with the test helpers:
  - `an_arabic_paragraph_re_set_draws_the_files_codes`: forced, every word draws its original codes in their original visual order.
  - `an_own_arabic_edit_reads_back_its_text`: an inserted sentence made of letters the page shows reads back as the logical text.
  - `typing_inside_a_word_changes_its_neighbours_forms`: inserting a letter in the middle of "بيت" re-sets the word with beh Initial, the new letter Medial and teh Final.
  - `a_latin_word_and_digits_in_an_arabic_line_keep_their_order`, and `brackets_in_an_arabic_line_are_mirrored`.
  - `several_arabic_words_in_a_latin_own_line_are_in_bidi_order` (the stage 2 limit).
  - `actual_text_wraps_only_words_that_would_read_wrong`: a word whose codes read back right gets no `BDC`; a lam-alef word whose ligature's ToUnicode says only "ل" gets `/ActualText` with "لا".
  - `right_to_left_lines_start_at_the_right_edge`: the first word of each line ends at `x + width − indent`.
- [ ] **Step 2: Run** them. Expected: FAIL.
- [ ] **Step 3: Implement.** Write each positioned glyph with its own `Tm` when its y or its x is not where the previous advance left it. Otherwise keep `TJ` runs with kern numbers.
- [ ] **Step 4: Run** `cargo test --workspace`. Then run `damage-check`, `own-check target/own-corpus`, `rewrite-check`, `arabic-check`, `style-check` and `forms-check`. Expected:
  - damage 0;
  - the left-to-right checks the same as the baseline;
  - arabic-check the same or better;
  - forms-check coverage now well above 0. Record its numbers; it is not gated yet.
- [ ] **Step 5: Commit** by name. Message: `M11 stage 5: Arabic lines are set right to left in the file's font`.

### Task 6: The caret and the live editor on own Arabic lines

**Files:**
- Modify: `crates/edits-edit/src/textedit/caret.rs` (`own_stops`), `crates/edits-edit/src/session/live.rs` (only if the snippet needs the ActualText marked-content operators to be allowed), `tests/ui/textedit-ar.json`

**Interfaces:**
- Consumes: `OwnLine::rtl`, the right-to-left `OwnWord::edges` (Task 5).
- Produces: caret stops for right-to-left own lines. Clusters are `[start, end, x0, x1, level]` in visual order, with level 1 for Arabic clusters and 2 for a Latin word or a number inside, as the installed path gives today.

- [ ] **Step 1: Write the failing tests** in `caret.rs`:
  - `caret_stops_in_an_own_arabic_line_run_right_to_left`: the stops of "بيت كتب" go right to left, and each cluster's [x0, x1] lies inside its word.
  - `a_number_in_an_own_arabic_line_has_a_left_to_right_level`.
  - `own_and_installed_arabic_stops_agree_in_order`: for the same text, the own path's stops are in the same logical-to-visual order as the installed path's.
- [ ] **Step 2: Run** them. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace` and `text-type`, interleaved with the base build for 2 pairs; typical and largest p95 must stay within the gates.
  - Run the UI scenario `tests/ui/textedit-ar.json` on a copy of `corpus/files/word/ar-report-simplifiedarabic.pdf`. Update its expectations only where the font note changed: the note no longer names an installed Arabic family when every word is in the file's font. Never set `UI_SINGLE_INSTANCE`.
  - Run `textedit-live.json` and `textedit-style.json`.
- [ ] **Step 5: Commit** by name. Message: `M11 stage 5: the caret runs right to left over Arabic set in the file's font`.

### Task 7: `forms-check` gates the stage

**Files:**
- Modify: whatever the failures point at, in `forms.rs`, `breaks.rs`, `write.rs` or the check's own matching (only to fix a real measurement error, never to loosen a gate)

**Interfaces:**
- Consumes: everything above.
- Produces: `forms-check` passing its three gates on the seven gated files.

- [ ] **Step 1: Run** `forms-check` on HEAD. For each gate miss, find the cause:
  - a form the page shows that was not learned;
  - a code read back wrongly;
  - a word that fell back although its forms were known;
  - an ActualText that PDFium does not read.
- [ ] **Step 2: Fix each cause** with a unit test that fails first. If a miss is the corpus's (for example, a letter form that appears nowhere on the page), it stays a miss and the report lists it with its reason.
- [ ] **Step 3: Run** `forms-check`. Expected: coverage at least 80%, fidelity at least 95%, and round trip at least 99% for both the logical text and PDFium's text, with every miss listed.
- [ ] **Step 4: Run** `core` and `app` (Global Constraints; no regression), `text-type` (interleaved, 2 pairs), `damage-check` (0), `arabic-check` (same or better) and `style-check` (its three gates).
- [ ] **Step 5: Commit** by name. Message: `M11 stage 5: forms-check: edited Arabic words stay in the file's font`.

**This task is a hard stop:** Task 8 does not start until it passes.

### Task 8: Checks, benchmarks and docs; stage 5 done

**Files:**
- Modify: `docs/milestones.md` (tick stage 5; one notes paragraph with numbers; known limits), `CLAUDE.md` (the content-model note: `forms.rs`, learned forms, right-to-left own lines, ActualText, `forms-check`; one "Check with" list; plain short sentences)

- [ ] **Step 1: Run every check on a release build**, against Task 1's baseline:
  - `core` (2 runs) and `app` (3 runs, interleaved with the base build);
  - `text-type` (interleaved, 3 pairs), `forms-check`, `style-check`, `own-check target/own-corpus`, `rewrite-check`, `damage-check`, `content-check`, `arabic-check`, `text-check` and `group-check`;
  - `tests/close.ps1`;
  - every `tests/ui/textedit*.json`, with no `UI_SINGLE_INSTANCE` and launch steps replaced as the Global Constraints say, and `tests/agent/spans.json` and `content.json`.

  Expected: no regression, and the gates hold.
- [ ] **Step 2: Update the docs.** In `docs/milestones.md`, tick stage 5 and add one notes paragraph with the numbers, in the style of stage 4's. Add a "Known limits (stage 5)" line, which names at least the embedded GSUB path not taken, and any corpus misses. Update `CLAUDE.md` as listed.
- [ ] **Step 3: Commit** by name. Message: `M11 stage 5: checks, benchmarks and docs; stage 5 done`.
