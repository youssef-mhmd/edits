//! Whole pages in English, and Auto: English re-reads of the lines the
//! Arabic reader does poorly.

use crate::Result;
use crate::detect::{Quad, RotRect, quad_to_rect};
use crate::image::{Affine, Gray};
use crate::pipeline::{Block, Corners, Geometry, Line, PAD_X, PAD_Y, Page, Timings};
use crate::{charset, layout};

use super::crop::{Crop, Homography, compose, crop};
use super::det::Detector;
use super::rec::{LineRead, Recognizer, words};

/// Auto reads a line again in English when it has no Arabic letter, or when
/// the Arabic reader's confidence is below this.
///
/// The Arabic reader has no Latin letters, so it reads English as Arabic
/// letters, but with confidences from 0.65 to 0.9 (median 0.81); a threshold
/// of 0.7 caught only a fifth of the English lines.
///
/// The English reading then replaces the line when (`english_wins`):
/// - its confidence beats the Arabic one by more than `AUTO_MARGIN`, and
/// - if the Arabic reading has Arabic-Indic digits but no Arabic letter
///   (a page number, "- ۷ -"): never, since the English reader cannot read
///   those glyphs ("۷" alone was read "V" at 0.995, cover 1.0);
/// - if the Arabic reading has Arabic letters: it has a Latin letter, its
///   confidence is at least `AUTO_FLOOR`, and it has at least `AUTO_COVER`
///   times as many characters (spaces aside) as the Arabic one.
///
/// This is not a calibration of one confidence against the other. Each is
/// its recogniser's mean character probability, compared as it is, and the
/// margin alone does not separate them: the English recogniser reads Arabic
/// letters as blanks and gives the few characters it does emit a high
/// confidence (a degraded Arabic line ending in "۷", read at 0.90, was read
/// "V" at 0.995). The character count is what tells the cases apart: on
/// English lines the English reading has 0.57 to 1.19 times the Arabic
/// reading's characters (1st percentile 0.68); on Arabic lines its median is
/// 0.007 and its 90th percentile 0.48. Among Arabic-script lines that pass
/// the margin, the floor and the Latin-letter rule, the highest ratio is 0.5
/// ("۸۸" read as "M", twice), so the cover threshold of 0.6 has 0.1 to spare
/// on that side and 0.03 on the English side (one line at 0.57).
///
/// The Latin-letter rule keeps lines of Arabic-Indic digits as printed: the
/// English reader cannot read those glyphs, and a page number "۹۱" read as
/// "91" (cover 1.0, confidence 0.99) would undo the `Digits` option and break
/// search for the printed digits.
///
/// The floor is a guard that these pages never exercise: no line that passed
/// the other checks had an English confidence below 0.9 (English lines are
/// read at 0.70 or more, 2nd percentile 0.967). It is there so that a weak
/// English reading never replaces a weak Arabic one on pages unlike these.
///
/// Measured with a scratch harness (every Arabic line also read in English
/// from the Arabic crop):
/// - English: corpus/files/ocr-en, 431 lines, CER against RapidOCR's text
///   (the English reader alone gives 0.24 %);
/// - clean Arabic: corpus/files/ocr and the mixed page, 322 lines;
/// - Arabic scans: `edits-bench make-scan` copies of sample-ar,
///   data-science-ar and Arabic_language_prep2_t1 (pages 2, 4, 6 and 8) and
///   corpus/files/real/scan_original.pdf, rendered 1700 px wide (312 lines,
///   Arabic confidence 5th percentile 0.79) and 1000 px wide (304 lines,
///   lowest 0.56).
///
/// Replaced lines are given as all (those with Arabic script); "Latin" is the
/// Latin-letter rule:
///
/// | RETRY | MARGIN | FLOOR | COVER | Latin | English CER | English lines in English | clean Arabic replaced | 1700 px scans replaced | 1000 px scans replaced |
/// |---|---|---|---|---|---|---|---|---|---|
/// | 0.7 | 0.0 | - | - | no | 95.3 % | 91/431 | 2 | | |
/// | 0.85 | 0.05 | - | - | no | 8.6 % | 384/431 | 1 | | |
/// | 0.92 | 0.0 | - | - | no | 0.28 % | 425/431 | 3 (1) | 3 (2) | 9 (5) |
/// | 0.92 | 0.05 | - | - | no | 0.28 % | 425/431 | 1 (0) | 2 (1) | 5 (3) |
/// | 0.92 | 0.05 | 0.85 | - | no | 0.28 % | 425/431 | 1 (0) | 2 (1) | 5 (3) |
/// | 0.92 | 0.1 | - | - | no | 2.28 % | 409/431 | 1 (0) | 1 (1) | 2 (1) |
/// | 0.92 | 0.05 | 0.9 | 0.5 | no | 0.28 % | 425/431 | 1 (0) | 2 (1) | 4 (2) |
/// | 0.92 | 0.05 | 0.9 | 0.6 | no | 0.32 % | 424/431 | 1 (0) | 1 (0) | 3 (1) |
/// | 0.92 | 0.05 | - | - | yes | 0.30 % | 423/431 | 1 (0) | 2 (1) | 4 (2) |
/// | 0.92 | 0.05 | 0.9 | 0.5 | yes | 0.30 % | 423/431 | 1 (0) | 2 (1) | 3 (1) |
/// | **0.92** | **0.05** | **0.9** | **0.6** | **yes** | **0.34 %** | **422/431** | **1 (0)** | **1 (0)** | **2 (0)** |
/// | 0.92 | 0.05 | 0.9 | 0.75 | yes | 1.13 % | 415/431 | 1 (0) | 1 (0) | 2 (0) |
/// | 0.95 | 0.05 | - | - | no | 0.26 % | 426/431 | 1 (0) | | |
///
/// With the chosen values no line with Arabic script is replaced on any of
/// these pages. What is replaced: on clean pages a line of two punctuation
/// marks; on the scans Western-digit lines ("2" as "2", "45%" as "45%", "10"
/// as "10%"). Re-reading takes 37 of 322 clean Arabic lines, and 61 of 312
/// and 60 of 304 scanned ones. The English lines left in Arabic are short
/// numbers and labels ("Q1", "3", "1,350") that the Arabic reader reads as
/// well. Every line of the mixed page stays Arabic.
pub const AUTO_RETRY: f64 = 0.92;
/// See `AUTO_RETRY`.
pub const AUTO_MARGIN: f64 = 0.05;
/// See `AUTO_RETRY`.
pub const AUTO_FLOOR: f64 = 0.9;
/// See `AUTO_RETRY`.
pub const AUTO_COVER: f64 = 0.6;

/// The English models, loaded once.
pub struct Latin {
    pub detector: Detector,
    pub recognizer: Recognizer,
    /// Threads for reading lines.
    pub workers: usize,
}

/// The crop's own rectangle on the page.
fn crop_corners(c: &Crop) -> Corners {
    let (w, h) = (c.image.width as f64, c.image.height as f64);
    [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|(x, y)| c.page_point(x, y).map(|v| v as f32))
}

fn read_crops(rec: &mut Recognizer, crops: &[Crop], workers: usize) -> Result<Vec<LineRead>> {
    let images: Vec<Gray> = crops.iter().map(|c| c.image.clone()).collect();
    rec.read_lines(&images, workers)
}

/// Whether a line has a letter of the Arabic reader's charset (all of them
/// are Arabic-script letters).
pub fn has_arabic_letter(text: &str) -> bool {
    text.chars().any(|c| charset::category(c) == b'L')
}

/// Whether a line has Arabic script: a letter of the Arabic reader's charset
/// or an Arabic-Indic digit (which the English reader cannot read).
pub fn has_arabic_script(text: &str) -> bool {
    has_arabic_letter(text) || text.chars().any(|c| matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}'))
}

/// Whether Auto reads a line again in English.
pub fn needs_retry(line: &Line) -> bool {
    !has_arabic_letter(&line.text) || line.confidence < AUTO_RETRY
}

/// Whether the English reading (text, confidence) replaces the Arabic line.
/// `raw` is the Arabic reader's text before the options (`Geometry::raw`):
/// the script and the character count are taken from it, so that
/// `Digits::Western` does not hide Arabic-Indic digits from the guard.
pub fn english_wins(line: &Line, raw: &str, text: &str, confidence: f64) -> bool {
    if text.trim().is_empty() || confidence <= line.confidence + AUTO_MARGIN {
        return false;
    }
    if !has_arabic_script(raw) {
        return true;
    }
    // Arabic-Indic digits with no Arabic letter (a page number, "- ۷ -"):
    // the Arabic reader has no Latin letters, so the line is digits and
    // punctuation the English reader cannot read, and any reading is wrong.
    if !has_arabic_letter(raw) {
        return false;
    }
    let count = |t: &str| t.chars().filter(|c| !c.is_whitespace()).count() as f64;
    text.chars().any(|c| c.is_ascii_alphabetic()) && confidence >= AUTO_FLOOR && count(text) >= AUTO_COVER * count(raw)
}

/// A page whose lines are all left to right after Auto: the reading order
/// found again on the line boxes mirrored (x' = width - x), so columns and
/// the cells of a row go left to right. A page with any right-to-left line
/// keeps the Arabic reader's order. `quads` are the lines' boxes in page
/// order (`Geometry::quads`), `width` the width of the page they are on.
fn order_left_to_right(page: Page, quads: &[Quad], width: f64) -> Page {
    let n = page.lines().count();
    if n == 0 || quads.len() != n || page.lines().any(|l| l.rtl) {
        return page;
    }
    let boxes: Vec<layout::Box4> = quads
        .iter()
        .map(|q| {
            let min = |v: [f32; 4]| v.into_iter().fold(f32::INFINITY, f32::min) as f64;
            let max = |v: [f32; 4]| v.into_iter().fold(f32::NEG_INFINITY, f32::max) as f64;
            let (xs, ys) = (q.map(|p| p[0]), q.map(|p| p[1]));
            [width - max(xs), min(ys), width - min(xs), max(ys)]
        })
        .collect();
    let Page { width: w, height, angle, blocks, timings } = page;
    let mut slots: Vec<Option<Line>> = blocks.into_iter().flat_map(|b| b.lines).map(Some).collect();
    let blocks = layout::reading_order(&boxes)
        .into_iter()
        .map(|blk| Block { lines: blk.into_iter().filter_map(|j| slots[j].take()).collect() })
        .filter(|b| !b.lines.is_empty())
        .collect();
    Page { width: w, height, angle, blocks, timings }
}

impl Latin {
    /// An English page: the detector's lines in its reading order (top to
    /// bottom, then left to right), one block per line. The text is as read:
    /// the Arabic options (diacritics, digits, tatweel, word correction,
    /// noise) do not apply; empty lines are dropped, as RapidOCR does.
    pub fn read(&mut self, gray: &Gray) -> Result<Page> {
        let clock = std::time::Instant::now();
        let mut timings = Timings::default();
        let found = self.detector.detect(gray)?;
        let crops: Vec<Crop> = found.iter().map(|d| crop(gray, &d.quad)).collect();
        timings.detect = clock.elapsed().as_secs_f64();
        let read = read_crops(&mut self.recognizer, &crops, self.workers)?;
        timings.recognize = clock.elapsed().as_secs_f64() - timings.detect;
        let blocks = crops
            .iter()
            .zip(read)
            .filter(|(_, (text, _, _))| !text.trim().is_empty())
            .map(|(c, (text, confidence, ranges))| {
                // Words are placed by the untrimmed text's characters.
                let words = words(&text, confidence, &ranges, c);
                let text = text.trim().to_string();
                Block { lines: vec![Line { text, confidence, corners: crop_corners(c), words, rtl: false }] }
            })
            .collect();
        Ok(Page { width: gray.width, height: gray.height, angle: 0.0, blocks, timings })
    }

    /// Auto: read again in English the lines of an Arabic page that
    /// `needs_retry`, from the straightened page the Arabic detector saw (the
    /// line's box with the Arabic crop's margins, cut upright as RapidOCR
    /// cuts its own boxes), and
    /// keep the English text where `english_wins`. A line read in English
    /// keeps its box; its words come from the English reading. When every
    /// line ends up in English the page is ordered left to right
    /// (`order_left_to_right`); otherwise each line keeps its place.
    pub fn reread(&mut self, mut page: Page, geometry: &Geometry) -> Result<Page> {
        let clock = std::time::Instant::now();
        let to_original = homography(&geometry.to_original);
        let mut which = Vec::new();
        let mut crops = Vec::new();
        for (k, line) in page.blocks.iter().flat_map(|b| &b.lines).enumerate() {
            let Some(quad) = geometry.quads.get(k) else { break };
            if needs_retry(line) {
                // With the margins the Arabic reader's crop has.
                let r = quad_to_rect(quad);
                let padded = RotRect { w: r.w + 2.0 * PAD_X * r.h, h: r.h * (1.0 + 2.0 * PAD_Y), ..r };
                let c = crop(&geometry.image, &padded.quad());
                crops.push(Crop { to_page: compose(&to_original, &c.to_page), image: c.image });
                which.push(k);
            }
        }
        if crops.is_empty() {
            return Ok(page);
        }
        let read = read_crops(&mut self.recognizer, &crops, self.workers)?;
        let mut lines: Vec<&mut Line> = page.blocks.iter_mut().flat_map(|b| &mut b.lines).collect();
        for ((&k, c), (text, confidence, ranges)) in which.iter().zip(&crops).zip(read) {
            let line = &mut *lines[k];
            let raw = geometry.raw.get(k).map_or(line.text.as_str(), String::as_str);
            if english_wins(line, raw, &text, confidence) {
                // Words are placed by the untrimmed text's characters.
                line.words = words(&text, confidence, &ranges, c);
                line.text = text.trim().to_string();
                line.confidence = confidence;
                line.rtl = false;
            }
        }
        page.timings.recognize += clock.elapsed().as_secs_f64();
        Ok(order_left_to_right(page, &geometry.quads, geometry.image.width as f64))
    }
}

fn homography(m: &Affine) -> Homography {
    [m[0], m[1], m[2], m[3], m[4], m[5], 0.0, 0.0, 1.0]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, confidence: f64) -> Line {
        Line { text: text.to_string(), confidence, corners: [[0.0; 2]; 4], words: Vec::new(), rtl: true }
    }

    #[test]
    fn short_english_reading_does_not_replace_arabic() {
        // A degraded scan's line: the English reader skips the Arabic letters
        // and reads only the digit, with a high confidence.
        let ar = "\u{0645}\u{0631}\u{0627}\u{062C}\u{0639}\u{0629} \u{0639}\u{0627}\u{0645}\u{0629} \u{0644} \u{06F7}";
        assert!(!english_wins(&line(ar, 0.899), ar, "V", 0.995));
        // Arabic-Indic digits are Arabic script too.
        assert!(!english_wins(&line("\u{06F8}\u{06F8}", 0.83), "\u{06F8}\u{06F8}", "M", 0.995));
    }

    #[test]
    fn arabic_indic_digits_stay_as_printed() {
        // The English reader cannot read them; "91" would undo the Digits
        // option and break search for the printed digits.
        assert!(!english_wins(&line("\u{06F9}\u{06F1}", 0.85), "\u{06F9}\u{06F1}", "91", 0.99));
    }

    #[test]
    fn lone_arabic_indic_digit_is_never_read_as_a_letter() {
        // A page number alone: "V" covers it fully and has a Latin letter,
        // but the English reader cannot read the glyph.
        for raw in ["\u{06F7}", "\u{0667}", "- \u{06F7} -", "\u{06F1}\u{06F2}/\u{06F7}", "\u{06F7}."] {
            assert!(!english_wins(&line(raw, 0.80), raw, "V", 0.995), "{raw}");
            assert!(!english_wins(&line(raw, 0.80), raw, "Vs", 0.995), "{raw}");
        }
    }

    /// A page as the Arabic reader orders it: `reading_order` on the boxes,
    /// one line per box named by its index, all left to right unless `rtl`.
    fn arabic_ordered(boxes: &[layout::Box4], rtl: &[usize]) -> (Page, Vec<Quad>) {
        let mut quads = Vec::new();
        let blocks = layout::reading_order(boxes)
            .into_iter()
            .map(|blk| Block {
                lines: blk
                    .into_iter()
                    .map(|j| {
                        let [x0, y0, x1, y1] = boxes[j].map(|v| v as f32);
                        quads.push([[x1, y0], [x0, y0], [x0, y1], [x1, y1]]);
                        Line { rtl: rtl.contains(&j), ..line(&j.to_string(), 0.99) }
                    })
                    .collect(),
            })
            .collect();
        (Page { width: 1000, height: 1000, angle: 0.0, blocks, timings: Timings::default() }, quads)
    }

    fn names(page: &Page) -> Vec<usize> {
        page.lines().map(|l| l.text.parse().expect("index")).collect()
    }

    #[test]
    fn english_page_reads_left_to_right() {
        // Two columns of six lines (left: even indexes).
        let mut boxes = Vec::new();
        for r in 0..6 {
            let y = r as f64 * 30.0;
            boxes.push([0.0, y, 400.0, y + 20.0]);
            boxes.push([500.0, y, 900.0, y + 20.0]);
        }
        let (page, quads) = arabic_ordered(&boxes, &[]);
        assert_eq!(&names(&page)[..6], &[1, 3, 5, 7, 9, 11], "the Arabic order starts with the right column");
        let page = order_left_to_right(page, &quads, 1000.0);
        assert_eq!(names(&page), [0, 2, 4, 6, 8, 10, 1, 3, 5, 7, 9, 11]);

        // Short cells sharing rows (too narrow to make columns): "Name Date".
        let mut boxes = Vec::new();
        for r in 0..3 {
            let y = r as f64 * 30.0;
            boxes.push([0.0, y, 30.0, y + 20.0]);
            boxes.push([300.0, y, 330.0, y + 20.0]);
        }
        let (page, quads) = arabic_ordered(&boxes, &[]);
        assert_eq!(&names(&page)[..2], &[1, 0], "the Arabic order reads a row right to left");
        let page = order_left_to_right(page, &quads, 1000.0);
        assert_eq!(names(&page), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn page_with_an_arabic_line_keeps_its_order() {
        let boxes = [[0.0, 0.0, 400.0, 20.0], [500.0, 0.0, 900.0, 20.0], [0.0, 30.0, 400.0, 50.0]];
        let (page, quads) = arabic_ordered(&boxes, &[1]);
        let before = names(&page);
        assert_eq!(names(&order_left_to_right(page, &quads, 1000.0)), before);
    }

    #[test]
    fn western_digits_option_keeps_the_guard() {
        // With Digits::Western the line's text has Western digits by the
        // time Auto looks at it; the script is decided on the raw reading.
        let o = crate::Options { digits: crate::Digits::Western, ..Default::default() };
        for (raw, english) in [("\u{06F8}\u{06F8}", "M"), ("\u{06F9}\u{06F1}", "91")] {
            let shown = crate::pipeline::postprocess(raw, &o);
            assert!(shown.chars().all(|c| c.is_ascii_digit()), "{shown}");
            let keep = line(raw, 0.85);
            let western = line(&shown, 0.85);
            assert!(!english_wins(&keep, raw, english, 0.995), "{raw} -> {english}");
            assert!(!english_wins(&western, raw, english, 0.995), "{shown} -> {english}");
        }
    }

    #[test]
    fn weak_english_reading_does_not_replace_arabic() {
        let ar = "\u{0628}\u{0627}\u{0628} \u{0628}\u{0627}\u{0628}";
        assert!(!english_wins(&line(ar, 0.6), ar, "bab bab", 0.75));
    }

    #[test]
    fn english_read_as_arabic_is_replaced() {
        let ar = "\u{0628}\u{0627}\u{0628}\u{0627} \u{0628}\u{0627}\u{0628}\u{0627}\u{0628}";
        assert!(english_wins(&line(ar, 0.81), ar, "Queue items", 0.98));
        // No Arabic script at all: the margin alone decides.
        assert!(english_wins(&line("- 4 -", 0.80), "- 4 -", "-4-", 0.9));
        assert!(!english_wins(&line("- 4 -", 0.90), "- 4 -", "-4-", 0.92));
    }
}
