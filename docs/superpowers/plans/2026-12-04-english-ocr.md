# English OCR Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** edits recognises English (Latin-script) text on scanned pages, as well as Arabic, and writes it into the invisible text layer in the right order.

**Architecture:** Add PaddleOCR's PP-OCRv5 English models (ONNX, Apache-2.0) to `crates/edits-ocr` as a second pipeline: a DB text detector and a CTC line recogniser. They run on the ONNX Runtime edits already ships (`ort =2.0.0-rc.13`, `onnxruntime.dll` 1.31.1, loaded at run time), so there is no new inference engine and no new Rust dependency. A `Language` option (Auto, Arabic, English) picks the pipeline. Auto keeps today's Arabic output exactly and re-reads lines that are not Arabic with the English recogniser.

**Tech Stack:** Rust, `ort` (already in use), PaddleOCR PP-OCRv5 mobile models in ONNX form, RapidOCR (Python, Apache-2.0) only to make the reference outputs the port is checked against.

**Spec:** No separate spec. The binding decisions are in "Decisions" below; PRD 8.5 (OCR) and 10.1 (licences) still apply.

## Decisions

- **Why PaddleOCR.** Its models are ONNX and Apache-2.0, and edits already runs ONNX. Rejected:
  - **Tesseract** (Apache-2.0) is a C++ build with Leptonica to vendor on Windows, and less accurate on photographed slides.
  - **ocrs** (MIT/Apache, pure Rust) adds a second inference engine (RTen), and its authors call it an early preview.
  - **oar-ocr** (Rust, wraps PaddleOCR) pins its own `ort` version, which clashes with edits' exact pin. It also brings far more than OCR (layout, VLMs).
  - **Surya** is GPL: banned (PRD 10.1). **MuPDF:** never.
- **Models.** PP-OCRv5 *mobile* detection (about 5 MB) plus the English PP-OCRv5 *mobile* recogniser (about 7.5 MB) and its character list. The *server* detector (about 84 MB) is not used.
- **The port is checked against RapidOCR**, just as the Arabic port is checked against arabic-ocr: same model files, same images, then compare boxes and text.
- **Arabic results do not change.** `edits-bench ocr-parity` must still pass exactly. Language "Arabic" is today's pipeline, untouched.
- **Auto is the default.** Auto runs the Arabic pipeline as today. Then each line that contains no Arabic letter, or whose Arabic confidence is below a threshold, is read again from the same crop by the English recogniser. The result with the higher calibrated confidence wins (threshold tuned in Task 5). For a page that is all English, "English" runs the Paddle detector too and gives the best boxes.
- **Direction is per line.** `Line` gains `rtl: bool`. `layer_words` reverses and mirrors only right-to-left lines. Today it reverses everything, so English words would be written backwards even with a perfect model.
- **Not in scope:** handwriting, formulas, other Latin languages (the English character list covers basic Latin and punctuation), and GPU.

## Global Constraints

- No GPL/AGPL code or models. `cargo deny check licenses` passes. Model licences and attribution are recorded beside onnxruntime's in `vendor/ocr` and in the installer's `licenses` folder.
- `ort` stays at `=2.0.0-rc.13` with `load-dynamic`. onnxruntime stays at 1.31.1. No new Rust dependency, and no `unsafe`.
- The Arabic path is unchanged: `cargo test -p edits-ocr` and `edits-bench ocr-parity` pass without regenerating any reference.
- Model files are fetched by `scripts/fetch-ocr.ps1`, each checked by SHA-256, into `vendor/ocr`. The installer puts them in `ocr/` next to edits.exe. `EDITS_OCR_DIR` still overrides.
- If the English files are missing, OCR still works in Arabic. Asking for English or Auto then says the English models are not installed; it never crashes.
- All interface text goes in `ui/src/i18n.svelte.ts`, English and Arabic.
- OCR stays on its own thread (`src-tauri/src/ocr.rs`); the interface never waits on it.
- Run `edits-bench core` and `edits-bench app` before and after, and report the numbers (CLAUDE.md). OCR is not on the render path, so they must not move.
- Malformed or odd images never crash or hang: empty pages, 1×1 crops, huge pages.

## Review Focus

1. **A page mixing Arabic and English** (common in the reader's lecture slides). Expect Arabic lines as today, English lines readable and left to right, and the order of lines unchanged.
2. **A skewed or rotated English scan.** Expect Paddle's boxes to follow the text. Words in the layer cover their ink, so selecting them in edits highlights the right place.
3. **Extreme page sizes:** very small, very large, and very long and thin. The detector input is resized to a multiple of 32, with the longest side capped. Expect no crash and no out-of-memory.
4. **English models missing** while the Arabic ones are present. Expect Arabic OCR to work, and a clear message for English and Auto, in the OCR dialog and in the agent `ocr` tool.
5. **A page with no text** (a photo or blank page). Expect an empty layer, no error, and a run that finishes.

---

### Task 0: Choose and pin the model files; record the milestone

**Files:**
- Modify: `docs/milestones.md` (new section "M13: English OCR" with one box per task below)
- Modify: `scripts/fetch-ocr.ps1`
- Create: `vendor/ocr/paddleocr-LICENSE.txt` (fetched with the models)

- [ ] **Step 1: Find the files.** Look in PaddlePaddle's official Hugging Face repos first (`PaddlePaddle/PP-OCRv5_mobile_det`, `PaddlePaddle/en_PP-OCRv5_mobile_rec`). If they only offer Paddle format there, use RapidOCR's model list. You need: detection ONNX, English recognition ONNX, and the English character list (`en_dict.txt` or the dictionary inside the ONNX metadata). Record each URL, size and SHA-256.
- [ ] **Step 2: Check the licences.** Read the model cards and RapidOCR's README model section. Expected: Apache-2.0, with copyright held by Baidu/PaddleOCR. If anything says "research use only", stop and choose a file that does not.
- [ ] **Step 3: Extend `fetch-ocr.ps1`.** Add the three files and the licence to the hash table. Name them `latin-det-v5.onnx`, `latin-rec-v5-en.onnx` and `latin-dict-en.txt`.
- [ ] **Step 4: Verify.**
  Run: `./scripts/fetch-ocr.ps1` twice.
  Expected: the first run downloads and verifies; the second finds everything in place and downloads nothing.
- [ ] **Step 5: Commit** `scripts/fetch-ocr.ps1` and `docs/milestones.md`.

### Task 1: Reference outputs from RapidOCR

**Files:**
- Create: `scripts/ocr-en-golden.py` (run with `uv run --with rapidocr-onnxruntime python -I scripts/ocr-en-golden.py IMAGES OUT`)
- Create: `tests/ocr-en/*.json` (one per image: boxes as 4 corners, line text, line score)
- Create: fixture images in `corpus/files/ocr-en/` (git-ignored, made by the next step)

**Interfaces:**
- Produces: JSON `{ "width", "height", "lines": [{ "corners": [[x,y]×4], "text", "score" }] }`. Tasks 2 to 4 read it.

- [ ] **Step 1: Make the fixtures.** Render 10 corpus pages with Latin text at 200 dpi. Run `edits-bench make-scan` on two of them, so there are skewed and noisy cases. Add one Arabic+English mixed page and one blank page.
- [ ] **Step 2: Point RapidOCR at the Task 0 model files** (not its bundled defaults). Pin `rapidocr-onnxruntime` to one version in the script's header.
- [ ] **Step 3: Write the references.**
  Run: the command above.
  Expected: 14 JSON files. The clean pages are near-perfect when read by eye.
- [ ] **Step 4: Commit** the script and `tests/ocr-en`.

### Task 2: Paddle DB detector

**Files:**
- Create: `crates/edits-ocr/src/latin/mod.rs`, `crates/edits-ocr/src/latin/det.rs`
- Modify: `crates/edits-ocr/src/lib.rs` (add `pub mod latin;`)
- Test: `crates/edits-ocr/tests/latin.rs`

**Interfaces:**
- Consumes: `models::init_runtime`, `image::Gray`, `detect::RotRect` and `detect::quad_to_rect` (reuse them for min-area rectangles).
- Produces:
  - `latin::Detector::load(path: &Path, threads: usize) -> Result<Detector>`
  - `Detector::detect(&mut self, gray: &Gray) -> Result<Vec<detect::Detection>>`, boxes in page pixels, top-to-bottom then left-to-right.

- [ ] **Step 1: Write the failing test.** `latin_boxes_match_rapidocr`: for every `tests/ocr-en` file, each reference box has a detected box with IoU ≥ 0.85, and the counts are within ±5 %. Also `blank_page_has_no_boxes` and `tiny_and_huge_pages_do_not_fail` (a 1×1 image and a 12000×200 image).
- [ ] **Step 2: Run it.** `cargo test -p edits-ocr --test latin`. Expected: FAIL (module missing).
- [ ] **Step 3: Implement `det.rs`** with PaddleOCR's DB settings:
  - **Preprocessing:** longest side limited to 960, both sides rounded to a multiple of 32, RGB normalised with mean (0.485, 0.456, 0.406) and std (0.229, 0.224, 0.225), NCHW layout.
  - **Postprocessing:** threshold 0.3, box score ≥ 0.6, unclip ratio 1.5 (offset distance = area × ratio ÷ perimeter), minimum side 3, coordinates scaled back to the page.
  - **Reference:** RapidOCR's `ch_ppocr_det` postprocess is the code to read.
- [ ] **Step 4: Run it.** Expected: PASS.
- [ ] **Step 5: Commit.**

### Task 3: English recogniser and words

**Files:**
- Create: `crates/edits-ocr/src/latin/rec.rs`
- Test: `crates/edits-ocr/tests/latin.rs`

**Interfaces:**
- Consumes: `ctc::greedy_decode`, `ctc::Decoded`, `pipeline::Word`, and the Task 2 crops.
- Produces:
  - `latin::Recognizer::load(model: &Path, dict: &Path) -> Result<Recognizer>`
  - `Recognizer::read_lines(&mut self, crops: &[Gray], workers: usize) -> Result<Vec<(String, f64, Vec<(usize, usize)>)>>`: text, mean confidence, and per-character x ranges in crop pixels.

- [ ] **Step 1: Write the failing tests.**
  - `latin_text_matches_rapidocr`: run Task 2 boxes through this recogniser. Character error rate against the reference text ≤ 1 % over all fixtures, and exact on the clean synthetic pages.
  - `dictionary_has_blank_and_space`: class 0 is blank and the last class is a space.
- [ ] **Step 2: Run it.** Expected: FAIL.
- [ ] **Step 3: Implement `rec.rs`.**
  - **Input:** crop height 48, width from the aspect ratio (at most 3200 px), pixels as (x/255 − 0.5)/0.5 in 3 channels. Batch by similar width.
  - **Decoding:** greedy CTC with the dictionary, merge repeats, drop blanks.
  - **Character positions:** each kept timestep × the crop width ÷ number of timesteps. Words come from splitting at spaces; each word's box is its characters' x range inside the line's rotated rectangle.
- [ ] **Step 4: Run it.** Expected: PASS.
- [ ] **Step 5: Commit.**

### Task 4: Language option, direction per line, Auto

**Files:**
- Modify: `crates/edits-ocr/src/pipeline.rs` (`Options.language`, `Line.rtl`, `layer_words`)
- Modify: `crates/edits-ocr/src/lib.rs` (`Paths::latin_available()`; `Engine` loads the Latin models on first use)
- Test: `crates/edits-ocr/tests/latin.rs`, and the existing `pipeline` unit tests

**Interfaces:**
- Produces:
  - `pub enum Language { Auto, Arabic, English }` (serde lowercase, default `Auto`) in `Options`.
  - `Line { rtl: bool, .. }`: true for every line from the Arabic pipeline.
  - `Error::LatinMissing`, raised when English or Auto is asked for and the files are absent.

- [ ] **Step 1: Write the failing tests.**
  - `english_layer_words_are_not_reversed`: an English line gives `shown == "Queue "`, not `" eueuQ"`.
  - `arabic_layer_words_unchanged`: the existing expectation.
  - `auto_reads_mixed_page`: the mixed fixture. Arabic lines are equal to the Arabic-only output; English lines have CER ≤ 2 %.
  - `english_mode_without_models_errors`: points `Paths` at a folder with the Arabic files only.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.**
  - **English:** Latin detector, then the Latin recogniser.
  - **Arabic:** today's code path, unchanged.
  - **Auto:** the Arabic pipeline, then a re-read of lines with no Arabic letter or with confidence below `AUTO_RETRY` (start at 0.7). Keep the English text when its confidence beats the Arabic one by `AUTO_MARGIN`. Tune both constants on the fixtures and write the chosen values and accuracy in a comment.
- [ ] **Step 4: Run everything.** `cargo test -p edits-ocr`, then `edits-bench ocr-parity`. Expected: PASS, with parity unchanged.
- [ ] **Step 5: Commit.**

### Task 5: The app, the dialog and the agent tool

**Files:**
- Modify: `src-tauri/src/ocr.rs` (`OcrOptions.language`, passed through to `Options`)
- Modify: the OCR dialog component in `ui/src` (a Language list: Auto, Arabic, English; remembered with the other OCR options)
- Modify: `ui/src/i18n.svelte.ts` (labels in both languages, plus "English OCR models are not installed")
- Modify: `src-tauri/src/agent/tools.rs` and `ui/src/agent-document.ts` (`ocr` gains `language`; the description stays under 200 characters; the tool says which language it read)
- Create: `tests/agent/ocr-en.json`
- Modify: `tests/ui/ocr.json`

- [ ] **Step 1: Write the failing scenario.** `tests/agent/ocr-en.json`:
  1. Make an English scan with `edits-bench make-scan` from `corpus/files/synthetic/latin-text-20p.pdf`.
  2. `open` it, then `ocr` with `language: "english"`.
  3. `page_text` page 1 contains `quick brown fox`.
  4. `search` for `lazy dog` finds at least one match per page.
  5. `ocr` with `language: "klingon"` fails, naming the choices.
- [ ] **Step 2: Run it.** `node scripts/agent-drive.mjs tests/agent/ocr-en.json OUT`. Expected: FAIL.
- [ ] **Step 3: Implement the wiring.**
- [ ] **Step 4: Run the checks.**
  - `ocr-en.json`, `ocr.json` (agent), `tests/ui/ocr.json` and `tests/ui/design.json`: all PASS.
  - `node scripts/agent-fuzz.mjs OUT`: clean.
- [ ] **Step 5: Commit.**

### Task 6: Installer, benchmarks, docs

**Files:**
- Modify: `src-tauri/tauri.conf.json` (bundle the three new files and the licence into `ocr/`)
- Modify: `crates/edits-bench` (`ocr-en-check`: CER and seconds per page on `tests/ocr-en`)
- Modify: `docs/user-guide.md` (the Language choice), `CLAUDE.md` (the OCR bullet: two pipelines, where the reference comes from, which checks to run), `docs/milestones.md` (tick the boxes)

- [ ] **Step 1: Build the installer.** Run `npx tauri build --no-bundle`, then the full build. Expected: `ocr/` in the installed folder holds the new files. The installer grows by about 13 MB.
- [ ] **Step 2: Measure.**
  - Run `edits-bench ocr-en-check`. Expected: CER ≤ 1 % on the clean pages and ≤ 3 % on the scans.
  - Record seconds per page next to the Arabic pipeline's (`edits-bench ocr-pdf` on the same pages). English should not be slower than Arabic.
- [ ] **Step 3: Run the speed benchmarks.** `edits-bench core` and `edits-bench app`. Expected: no change beyond noise.
- [ ] **Step 4: Run the full suite.** fmt, clippy, `cargo test --workspace`, `cargo deny check licenses`, `npm run lint`, `npm run check`, `tests/close.ps1`. All pass.
- [ ] **Step 5: Commit.**
