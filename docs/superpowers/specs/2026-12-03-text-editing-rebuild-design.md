# Text editing rebuild: design

Date: 2026-12-03. Status: approved by the owner, 2026-12-03.

## 1. Why

Editing existing text (M7, M8) works on the test files but feels wrong on real ones. The owner's words: editing "feels wacky", text "changes to a generic font when editing", and it ends up "picking items that [are] not selected". The goal is near-perfect editing of existing text in Arabic, English and other languages, built so it can keep being improved stage by stage.

What causes each symptom today:

| Symptom | Cause in the code |
|---|---|
| Generic font while typing | The editor is a browser `<textarea>` (`ui/src/textedit.ts` `open`, `look`) styled with CSS `font-family: "<installed family>", serif`. The file's own font is never on screen while typing. If the family is not installed, the browser shows its default serif. |
| Generic font after saving the edit | `session/text.rs` `draw_content_edits` uses the file's font only if it can draw every character of the whole paragraph (`OwnFont::sets`). One new letter that the embedded subset lacks sends the whole paragraph to the installed family. Right-to-left text always uses an installed font. A changed face always does too. In a paragraph that mixes fonts, every changed line takes the main style. |
| Wacky | The textarea breaks lines its own way, then the engine breaks them its own way. The page then redraws in a different font, and the text jumps. The textarea has no idea of mixed styles, kerns, ligatures or the paragraph's real line breaks. |
| Picks what was not selected | Paragraphs are guessed from line spacing (`content/layout.rs` `paragraphs`). A wrong guess pulls in a heading, a caption or the next column. Hit testing takes the smallest bounding box under the pointer (`textedit.ts` `at`), with a margin, so overlapping boxes pick the wrong paragraph. Nothing shows exactly which lines will change before the edit starts. |

## 2. Goals, non-goals, anti-goals

Goals:
- What you see while typing is what gets saved: the file's own font, its line breaks, kerns and ligatures, drawn by the engine.
- Each character keeps the paragraph's font when the font can draw it. Only characters the font lacks change face. A missing letter never changes a whole paragraph.
- Bold words, italics, mixed fonts, sizes and colours inside a paragraph survive editing. Formatting applies to selected text, not only to the whole paragraph.
- Exactly the lines the user meant are edited. They are shown before editing starts, and the user can correct the choice.
- Arabic is set in the file's own font when the page shows how that font draws each letter form.
- Any script with a shaping engine works the same way: Latin, Arabic, Hebrew, Greek and Cyrillic first, then Indic scripts. CJK is not out of reach.
- Built as separate stages behind stable interfaces, so each can be improved or swapped without touching the others.

Non-goals (this project):
- Turning the page into flowing, Word-like text. An edit must still leave the rest of the page untouched.
- Text that flows from one paragraph into the next, or across pages.
- Vertical CJK text, maths and turned text. These stay refused, with a reason.
- Editing text inside form XObjects. It stays refused for now, but the reader stage is built so it can be added.

Anti-goals (failure even if it "works"):
- Any change outside the edited lines (`damage-check` must stay at zero).
- Typing that lags. The editor must keep up with fast typing on a 2,000-page file.
- Arabic written without shaping, or text stored out of logical order (CLAUDE.md rules).
- A worse result than 1.0 on any file that edits well today.

## 3. Constraints

- PDFium only on the render thread (`Engine`). Nothing waits on it.
- `edits-bench core` and `edits-bench app` before and after each stage, with the numbers reported. A regression blocks.
- No GPL or AGPL code. Shaping stays rustybuzz, font reading stays ttf-parser.
- Malformed PDFs must never crash or hang. Every new reader path gets fuzzed corpus files.
- The undo model stays as it is: one command per committed paragraph edit, `Session::rebuild` after it.
- Recovery files from 1.0 hold `TextEdit` JSON. New fields are `#[serde(default)]`; an old edit still loads and is drawn as before.
- Embedding: installed fonts are embedded only when their licence bits allow it (`system::embeddable`).

## 4. Approaches considered

- **A. Fix the current pipeline where it breaks.** Stricter grouping, better font matches, better hit testing. About 3 to 4 weeks, low risk. But it keeps the textarea and the rule that one missing letter sends the whole paragraph to another font, and mixed styles still collapse. It improves things without reaching the goal.
- **B. Rebuild the text-editing core around styled runs, per-character font fallback and an engine-drawn editor.** About 8 to 10 weeks in stages. It replaces most of `session/text.rs` and `textedit.ts` and adds a font-resolution layer. **Chosen by the owner** ("rebuild it and make it flexible to be enhanced").
- **C. Turn the whole page into flowing editable text**, like Word or Acrobat's "edit PDF". Dropped: it breaks the "rest of the page unchanged" rule and is the largest of the three.

## 5. Design

### 5.1 Pipeline and module layout

Editing becomes five stages. Each sits behind a small interface and has its own check in `edits-bench`:

```
  page content ──► 1 Read ──► 2 Group ──► TextBlock (runs with styles)
                                              │  user edits text and styles
                                              ▼
                       3 Resolve fonts ──► 4 Shape and break ──► 5 Write
                       (per character)     (per script)          (operators)
```

New layout, replacing `session/text.rs` (1,600 lines) with a folder:

```
crates/edits-edit/src/
  content/                  (stays: lex, font, interp, layout, program, rewrite)
  textedit/
    mod.rs                  TextBlock, Span, Selection, the public API used by Session
    read.rs                 stage 1: lines and runs from the content model, with styles
    group.rs                stage 2: lines → blocks; user overrides
    fonts/
      mod.rs                FontResolver: an ordered list of FontSource
      own.rs                the file's embedded font (today's OwnFont + learned kerns and ligatures)
      own_forms.rs          Arabic and other joining forms learned from the page
      installed.rs          the same family installed (family_for, arabic_family)
      metric.rs             fonts with the same widths (Arial for Helvetica, Liberation, Carlito for Calibri, ...)
      script.rs             nearest installed font for a script, then bundled Plex
    shape.rs                stage 4: shaping per font run (rustybuzz, or learned codes for own fonts)
    breaks.rs               stage 4: line breaking within the block, keeping the file's breaks where it can
    write.rs                stage 5: content operators for the new lines; removal via content::rewrite
    preview.rs              the snippet the editor shows while typing (5.4)
  session/text.rs           thin: Session methods, undo command, recovery
```

Extension points are traits, so a later improvement adds a type rather than editing the pipeline:
- `trait FontSource { fn covers(&self, ch: char, ctx: &Context) -> Coverage; fn face(&self) -> FaceRef; }`. Resolution order is a list built per block, so adding "extend the file's subset with glyphs from the installed font" later is one new source.
- `trait Shaper` per script group (rustybuzz for installed faces, the learned-codes shaper for own fonts). A new script adds data (its fallback fonts, its joining rules), not a new code path.
- `group.rs` returns blocks plus the evidence for each join (spacing, indent, size, alignment). Better heuristics plug in there, and the evidence is what `edits-bench` reports when grouping is wrong.

### 5.2 The block model (stages 1 and 2)

```rust
struct TextBlock {        // was Paragraph + ParaStyle + OrigLine
    id: String,
    lines: Vec<OrigLine>, // as now: baseline, glyph keys, bbox, forced break
    spans: Vec<Span>,     // the text in logical order, cut where the style changes
    para: ParaLook,       // x, indent, first baseline, width, spacing, align, rtl
    refused: Option<Refusal>,
}
struct Span { text: String, look: RunLook }
struct RunLook {          // what the file used for this run
    pdf_font: FontRef,    // the font object, not only its name
    size: f32, color: [f32; 3], rise: f32, // rise: super- and subscripts
    bold: bool, italic: bool, h_scale: f32,
}
```

- `read.rs` builds spans from the content model's runs. A paragraph that mixes fonts is no longer `mixed: true`: it keeps each run's look.
- Superscripts and subscripts keep their `rise`, so they survive reflow. This fixes a known M7 gap.
- `group.rs` keeps today's rules as its starting point, made stricter:
  - A size change of more than 10% ends a block.
  - So does a font change on a whole line (a heading in the same size).
  - So does a ruled border, and a gap larger than 1.5 times the block's own spacing.
- Every join that the rules were unsure of is recorded, so the interface can offer to split there.
- User overrides (split a block here, join these two) are kept in the session per page slot. They are part of the undo history and of recovery, and they are applied after grouping, so a page read again gives the same blocks.

### 5.3 Fonts (stage 3)

For each character, the first source that covers it wins. The order:

1. **The file's own font for that run.** Its subset's glyphs, as today (`content::program::drawable`). For joining scripts, the forms learned from the page (below).
2. **The same family, installed** (`family_for`, `arabic_family`, unchanged).
3. **A font with the same widths**, from a table: Helvetica and Arial, Times and Times New Roman, Calibri and Carlito, Cambria and Caladea, Courier and Courier New, and so on. Used only when installed.
4. **The nearest installed font for the script**: by class (serif, sans, mono; Naskh, Kufi, Nastaliq) and by width, as `arabic_family` does now for Arabic, generalised to every script.
5. **Bundled IBM Plex Sans (Arabic)** as the last resort.

Rules:
- **The fallback unit is a cluster.** A base letter with its marks always goes together. Joining scripts (Arabic, Syriac, N'Ko, and Indic conjuncts) fall back by **word**, because letters in different fonts do not join. Latin, Greek, Cyrillic and Hebrew fall back per cluster.
- **Fallback runs are matched to the run they sit in.** Size is matched by x-height or alef height, weight and slant by the run's bold and italic, and the colour is the run's own.
- **Choosing another face sets the whole selection in it.** That is the user's choice, not a fallback.
- **The editor names the substitution in a small note** ("2 letters set in Arial: ş ğ"). There is no modal warning.

**Arabic in the file's own font** (`own_forms.rs`): the page already draws many words in that font. For each glyph code drawn, read its letter from ToUnicode or the program and its form from its neighbours in the line (isolated, initial, medial, final). This gives a table of (letter, form) to code, and lam-alef ligatures to codes. A word is set in the own font only if every (letter, form) it needs is in the table. Otherwise that word falls back (rule above). Marks are placed by the offsets learned from the page, as kerns are today. If the font program has its own GSUB (rare in subsets, common in full embeds), rustybuzz shapes with it directly, which is better than learned forms.

### 5.4 The editor: engine-drawn, typing in place

The textarea goes. The browser no longer draws the text.

- **Input.** A hidden, focused `<textarea>` still receives keys, IME composition, paste and the system's Arabic keyboard. Its value is the block's plain text. It is never shown.
- **Opening a block.** One `Session` step draws the page **without** the block's glyphs (today's removal path). This is the "hole" image the user edits over, and it costs what one commit costs today. The viewer shows the hole page for the edited page.
- **Each change.** The front end sends the text, the cursor and the span changes. The engine runs stages 3 to 5 on the block alone and renders a **snippet**: a one-page in-memory PDF holding only the new block's operators, with the page's resources and the page's matrix, cropped to the block's box at screen scale. It renders on the render thread at high priority and goes to the viewer over the shared-buffer path (`shm::post_rgba`), as the writer's preview does. Only the newest state is laid out; older ones are dropped, as in `writer.ts`. The snippet is drawn transparent over the hole.
- **Caret and selection.** The engine returns caret stops for every cluster boundary, in page fractions with their direction, from the same layout that drew the snippet. The front end draws the caret and the selection from them. Arrow keys, Home and End, and word moves follow logical order, with visual movement in mixed text as text editors do, from the bidi levels the engine returns.
- **Committing.** Leaving the block (or Ctrl+Enter) sends one `set_block` command, giving one undo step and a `rebuild` as now. Escape restores the block and the page.
- **Speed target.** Edit-to-snippet p95 under 50 ms on a typical paragraph, and under 100 ms on the largest block in the corpus (the writer's target). A layout that falls behind shows the last snippet plus the caret and never blocks typing. A new `edits-bench text-type` measures this by typing a sentence into blocks across the corpus.

**Formatting (`ParaBar`) now works on the selection:**
- Font, size, bold, italic and colour change the spans the selection covers.
- Alignment and spacing change the block.
- With no selection, the look applies to what is typed next.

### 5.5 Selection: showing and correcting what will change

- **Hit testing works by line, not by bounding box.** The pointer is matched to the nearest line whose box (with a small margin) contains it, then to that line's block. Overlapping blocks no longer compete by area.
- **Hovering outlines the block's lines exactly**, as line boxes rather than one rectangle, so the user sees what will be edited before clicking.
- **The open block can be corrected:**
  - Alt+click on a line outside the block joins it, when the line is next to the block.
  - Alt+click on a line inside it splits the block there.
  - These are the group overrides from 5.2.
- **Unsure joins are marked.** A thin mark between two lines offers "split here" in one click.

### 5.6 What happens when text grows

**Decided by the owner (2026-12-03):** the block keeps its width and grows downwards. While typing, wherever the new lines run over other content on the page (glyphs, pictures or paths from the content model below the block's old bottom), that area is tinted red in the editor so the user can shorten or shrink the text. Nothing else on the page moves. Moving the content below down was considered and rejected: it moves text the user did not edit and risks `damage-check`.

### 5.7 Writing (stage 5)

- Removal stays `content::rewrite` (TJ numbers of the same advance; untouched lines keep their own glyphs).
- New lines are written per span and per font run. The own font goes under the page's own resource name, as now. Fallback fonts are embedded as subsets: Type0/CIDFontType2 with ToUnicode, as `edits-text` does for Plex today, generalised to any installed face.
- `/ActualText` wraps any run whose glyphs do not map one to one to its text (learned Arabic forms, ligatures), so other readers extract the right text.
- Each line is placed with `Tm`, as now.

## 6. Stages

Each stage ships on its own, passes every check, and leaves the app better than before.

| # | Stage | Size | Done when |
|---|---|---|---|
| 0 | Restructure: the `textedit/` folder and the traits, the same behaviour | S | Every existing check gives identical results (`rewrite-check`, `own-check`, `text-edit`, `content-check`, `damage-check`, `arabic-check`, `tests/ui/textedit*.json`) |
| 1 | Selection: stricter grouping, line hit testing, exact hover outlines, split and join | M | New `edits-bench group-check` against hand-marked blocks on 40 corpus pages (Word, LaTeX, Arabic Word, real files): at least 97% of blocks exact; no block crosses a column or takes in a heading |
| 2 | Per-character font fallback chain (5.3) and the metric-compatible table | M | `own-check` extended: after typing one letter the subset lacks, at least 95% of glyphs stay in the file's font (today 0% for that paragraph) |
| 3 | Engine-drawn editor (5.4) | L | `text-type` p95 under 50 ms typical, under 100 ms worst; the caret is correct in mixed Arabic and English; `edits-bench app` unchanged; new `tests/ui/textedit-live.json` |
| 4 | Styled spans; formatting on the selection; super- and subscripts | M | Retyping a mixed paragraph's text unchanged gives the same pixels (render difference zero outside smoothing); bold words survive a sentence rewrite |
| 5 | Arabic in the file's own font (`own_forms`) | M | On the Arabic Word corpus and the Chrome-made files, at least 80% of edited Arabic words are set in the file's font; `arabic-check` unchanged or better |
| 6 | More scripts: Hebrew, Greek and Cyrillic, then Devanagari and Bengali; fallback fonts per script | M | New corpus files for each script (Word export plus source .txt); a sentence rewrite is shaped correctly and kept in logical order |

Before and after each stage: `edits-bench core` and `edits-bench app`, with the numbers in the milestone notes. This work becomes a new milestone, **M11: Text editing rebuild**, in `docs/milestones.md`, with these stages as its boxes.

## 7. Calls made in this design (the owner may overrule)

- The editor is engine-drawn (5.4) rather than a textarea in a downloaded web font. Web fonts made from subsets lack the new letters, and the browser would still break lines its own way.
- Fallback is per cluster, and per word for joining scripts (5.3).
- Group overrides are stored in the session and in undo, not in the saved PDF.
- Recovery files from 1.0 still load; new fields default.
- The script order in stage 6: Hebrew, Greek, Cyrillic, then Indic.
- Extending the file's own subset with new glyphs is not in this project. It is a later `FontSource`, which the design leaves room for.

## 8. Left to the builder

- Exact grouping thresholds, tuned against `group-check`.
- The contents of the metric-compatible table.
- How the snippet PDF borrows the page's resources (a copy of the resource dictionary or a reference into the overlay file).
- The caret-stop wire format.
- The order of tasks within each stage.
