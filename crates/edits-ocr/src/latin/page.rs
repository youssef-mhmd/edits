//! Whole pages in English, and Auto: English re-reads of the lines the
//! Arabic reader does poorly.

use crate::Result;
use crate::charset;
use crate::detect::{RotRect, quad_to_rect};
use crate::image::{Affine, Gray};
use crate::pipeline::{Block, Corners, Geometry, Line, PAD_X, PAD_Y, Page, Timings};

use super::crop::{Crop, Homography, compose, crop};
use super::det::Detector;
use super::rec::{LineRead, Recognizer, words};

/// Auto reads a line again in English when it has no Arabic letter, or when
/// the Arabic reader's confidence is below this.
///
/// Both confidences are compared as they are (no mapping): each is the mean
/// probability of the characters read. Tuned on the fixtures (the English
/// pages in corpus/files/ocr-en, 431 lines, scored against RapidOCR's text;
/// the Arabic pages in corpus/files/ocr and the mixed page, 322 lines). The
/// Arabic reader has no Latin letters, so it reads English as Arabic letters,
/// but with confidences from 0.65 to 0.9 (median 0.81), which is why a
/// threshold of 0.7 caught only a fifth of the English lines:
///
/// | AUTO_RETRY | AUTO_MARGIN | English CER | Arabic lines re-read | Arabic lines replaced |
/// |---|---|---|---|---|
/// | 0.7 | 0.0 | 95.3 % | 14 | 2 |
/// | 0.85 | 0.05 | 8.6 % | 26 | 1 |
/// | 0.9 | 0.05 | 0.45 % | 31 | 1 |
/// | **0.92** | **0.05** | **0.28 %** | **37** | **1** |
/// | 0.92 | 0.0 | 0.28 % | 37 | 3 |
/// | 0.92 | 0.1 | 2.28 % | 37 | 1 |
/// | 0.95 | 0.05 | 0.26 % | 69 | 1 |
///
/// The English reader alone gives 0.24 % on the same lines. With 0.92 and
/// 0.05, 425 of 431 English lines are read in English (the rest are short
/// numbers and labels, such as "Q1" or "3", that the Arabic reader reads as
/// well), and one Arabic line of 322 is replaced: a line of two punctuation
/// marks. Every line of the mixed page stays Arabic.
pub const AUTO_RETRY: f64 = 0.92;
/// The English text replaces the Arabic when its confidence is higher by
/// more than this (see `AUTO_RETRY`).
pub const AUTO_MARGIN: f64 = 0.05;

/// The English models, loaded once.
pub struct Latin {
    pub detector: Detector,
    pub recognizer: Recognizer,
    /// Lines read at the same time.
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

/// Whether Auto reads a line again in English.
pub fn needs_retry(line: &Line) -> bool {
    !has_arabic_letter(&line.text) || line.confidence < AUTO_RETRY
}

/// Whether the English reading (text, confidence) replaces the Arabic line.
pub fn english_wins(line: &Line, text: &str, confidence: f64) -> bool {
    !text.trim().is_empty() && confidence > line.confidence + AUTO_MARGIN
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
                let words = words(&text, confidence, &ranges, c);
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
    /// keeps its place and its box; its words come from the English reading.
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
            if english_wins(line, &text, confidence) {
                line.words = words(&text, confidence, &ranges, c);
                line.text = text.trim().to_string();
                line.confidence = confidence;
                line.rtl = false;
            }
        }
        page.timings.recognize += clock.elapsed().as_secs_f64();
        Ok(page)
    }
}

fn homography(m: &Affine) -> Homography {
    [m[0], m[1], m[2], m[3], m[4], m[5], 0.0, 0.0, 1.0]
}
