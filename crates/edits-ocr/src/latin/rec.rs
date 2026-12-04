//! PaddleOCR's CTC line recogniser (PP-OCRv5 mobile, English), run as
//! RapidOCR 3.10.0's `TextRecognizer` runs it: lines sorted by width,
//! batched, each batch resized to height 48 and padded to its widest line,
//! then greedy CTC decoding (`CTCLabelDecode`).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use ort::session::Session;
use ort::value::Tensor;

use super::crop::Crop;
use super::det::resize_linear;
use crate::image::Gray;
use crate::pipeline::Word;
use crate::{Error, Result, models};

/// Height of the model's input.
pub const HEIGHT: usize = 48;
/// Narrowest batch, as a width-to-height ratio (rec_img_shape 3 x 48 x 320).
pub const MIN_RATIO: f64 = 320.0 / 48.0;
/// Widest input, in model pixels: wider lines are squeezed to it.
pub const MAX_WIDTH: usize = 3200;
/// Lines per batch (rec_batch_num).
pub const BATCH: usize = 6;
/// Class 0, the CTC blank (RapidOCR's name for it).
pub const BLANK: &str = "blank";

/// One read line: its text, its mean confidence (0-1, rounded to 5 places as
/// RapidOCR does) and each character's x range in crop pixels.
pub type LineRead = (String, f64, Vec<(usize, usize)>);

/// The model's classes: the blank, the dictionary's characters, a space.
pub fn classes(dict: &Path) -> Result<Vec<String>> {
    let bytes = std::fs::read(dict).map_err(|e| Error::Model(format!("{}: {e}", dict.display())))?;
    let text = String::from_utf8(bytes).map_err(|e| Error::Model(format!("{}: {e}", dict.display())))?;
    Ok(class_list(text.split_inclusive('\n').map(|l| l.trim_matches(['\r', '\n']))))
}

fn class_list<'a>(chars: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut v = vec![BLANK.to_string()];
    v.extend(chars.map(str::to_string));
    v.push(" ".to_string());
    v
}

pub struct Recognizer {
    /// One session per worker thread, each using one thread.
    sessions: Vec<Mutex<Session>>,
    path: PathBuf,
    classes: Vec<String>,
}

impl Recognizer {
    /// The runtime must be loaded first (`models::init_runtime`). The
    /// dictionary must match the character list stored in the model.
    pub fn load(model: &Path, dict: &Path) -> Result<Recognizer> {
        let classes = classes(dict)?;
        let first = models::session(model, 1)?;
        let stored = first.metadata().ok().and_then(|m| m.custom("character"));
        if let Some(stored) = stored
            && class_list(stored.lines()) != classes
        {
            return Err(Error::Model(format!("{} does not match {}", dict.display(), model.display())));
        }
        Ok(Recognizer { sessions: vec![Mutex::new(first)], path: model.to_owned(), classes })
    }

    pub fn classes(&self) -> &[String] {
        &self.classes
    }

    fn ensure_workers(&mut self, workers: usize) -> Result<()> {
        while self.sessions.len() < workers.max(1) {
            self.sessions.push(Mutex::new(models::session(&self.path, 1)?));
        }
        Ok(())
    }

    /// Read line crops; results come back in the same order. Empty crops
    /// read as empty text.
    pub fn read_lines(&mut self, crops: &[Gray], workers: usize) -> Result<Vec<LineRead>> {
        // RapidOCR sorts by width-to-height ratio (np.argsort) and batches in
        // that order; padding to the batch's widest line changes the scores,
        // so the same lines must share a batch.
        let mut order: Vec<usize> = (0..crops.len()).filter(|&i| crops[i].width > 0 && crops[i].height > 0).collect();
        let ratio = |i: usize| crops[i].width as f64 / crops[i].height as f64;
        order.sort_by(|&a, &b| ratio(a).total_cmp(&ratio(b)));
        let batches: Vec<&[usize]> = order.chunks(BATCH).collect();
        let workers = workers.clamp(1, batches.len().max(1));
        self.ensure_workers(workers)?;
        let next = AtomicUsize::new(0);
        let results: Mutex<Vec<Option<LineRead>>> = Mutex::new(vec![None; crops.len()]);
        let failure: Mutex<Option<Error>> = Mutex::new(None);
        let classes = &self.classes;
        let run = |session: &Mutex<Session>, idx: &[usize]| -> Result<()> {
            let max_ratio = idx.iter().map(|&i| ratio(i)).fold(MIN_RATIO, f64::max);
            let width = ((HEIGHT as f64 * max_ratio) as usize).clamp(1, MAX_WIDTH);
            let plane = HEIGHT * width;
            let mut input = vec![0f32; idx.len() * 3 * plane];
            let mut resized = Vec::with_capacity(idx.len());
            for (k, &i) in idx.iter().enumerate() {
                let rw = ((HEIGHT as f64 * ratio(i)).ceil() as usize).clamp(1, width);
                let small = resize_linear(&crops[i], rw, HEIGHT);
                for c in 0..3 {
                    let base = (k * 3 + c) * plane;
                    for y in 0..HEIGHT {
                        let dst = &mut input[base + y * width..base + y * width + rw];
                        for (d, &v) in dst.iter_mut().zip(small.row(y)) {
                            *d = (v as f32 / 255.0 - 0.5) / 0.5;
                        }
                    }
                }
                resized.push(rw);
            }
            let tensor =
                Tensor::from_array(([idx.len(), 3, HEIGHT, width], input)).map_err(|e| Error::Model(e.to_string()))?;
            let mut s = session.lock().map_err(|_| Error::Model("recognizer poisoned".into()))?;
            let out = s.run(ort::inputs![tensor]).map_err(|e| Error::Model(e.to_string()))?;
            let (shape, data) = out[0].try_extract_tensor::<f32>().map_err(|e| Error::Model(e.to_string()))?;
            // (batch, steps, classes) probabilities.
            if shape.len() != 3 || shape[0] as usize != idx.len() || shape[2] as usize != classes.len() {
                return Err(Error::Model(format!("recogniser output {shape:?}, {} classes", classes.len())));
            }
            let (steps, nc) = (shape[1] as usize, shape[2] as usize);
            let mut res = results.lock().map_err(|_| Error::Model("results poisoned".into()))?;
            for (k, &i) in idx.iter().enumerate() {
                let probs = &data[k * steps * nc..(k + 1) * steps * nc];
                // Crop pixels per time step.
                let step = width as f64 / steps as f64 * crops[i].width as f64 / resized[k] as f64;
                res[i] = Some(decode(probs, steps, nc, classes, step, crops[i].width));
            }
            Ok(())
        };
        std::thread::scope(|scope| {
            for session in self.sessions.iter().take(workers) {
                let (batches, next, failure, run) = (&batches, &next, &failure, &run);
                scope.spawn(move || {
                    loop {
                        let j = next.fetch_add(1, Ordering::Relaxed);
                        let Some(idx) = batches.get(j) else { break };
                        if let Err(e) = run(session, idx)
                            && let Ok(mut f) = failure.lock()
                        {
                            f.get_or_insert(e);
                        }
                    }
                });
            }
        });
        if let Some(e) = failure.into_inner().ok().flatten() {
            return Err(e);
        }
        let empty = || (String::new(), 0.0, Vec::new());
        Ok(results.into_inner().unwrap_or_default().into_iter().map(|r| r.unwrap_or_else(empty)).collect())
    }
}

/// CTCLabelDecode: per step the most likely class (the first of equals);
/// repeats merged, blanks dropped. The confidence is the mean of the kept
/// steps' probabilities, each rounded to 5 places, the mean rounded to 5
/// places (0 for an empty line). Each character's x range reaches halfway to
/// its neighbours' steps (the first and last reach as far out as they reach
/// in), within the crop's width `crop_w`; `step` is crop pixels per step.
pub fn decode(probs: &[f32], steps: usize, nc: usize, classes: &[String], step: f64, crop_w: usize) -> LineRead {
    let mut text = String::new();
    let mut confs = Vec::new();
    let mut at = Vec::new(); // (step, characters in the class)
    let mut prev = usize::MAX;
    for t in 0..steps {
        let row = &probs[t * nc..(t + 1) * nc];
        let mut best = 0;
        for (c, &v) in row.iter().enumerate() {
            if v > row[best] {
                best = c;
            }
        }
        if best != prev && best != 0 {
            text.push_str(&classes[best]);
            confs.push(round5_exact(row[best] as f64));
            at.push((t, classes[best].chars().count()));
        }
        prev = best;
    }
    let conf = if confs.is_empty() { 0.0 } else { confs.iter().sum::<f64>() / confs.len() as f64 };
    let conf = (conf * 1e5).round_ties_even() / 1e5; // numpy's round(5)
    let cw = crop_w as f64;
    let centre: Vec<f64> = at.iter().map(|&(t, _)| (t as f64 + 0.5) * step).collect();
    let n = centre.len();
    let mut ranges = Vec::with_capacity(text.chars().count());
    for (k, &(_, len)) in at.iter().enumerate() {
        let (x0, x1) = if n == 1 {
            (0.0, cw)
        } else {
            let left =
                if k > 0 { (centre[k - 1] + centre[k]) / 2.0 } else { centre[0] - (centre[1] - centre[0]) / 2.0 };
            let right = if k + 1 < n {
                (centre[k] + centre[k + 1]) / 2.0
            } else {
                centre[k] + (centre[k] - centre[k - 1]) / 2.0
            };
            (left, right)
        };
        let x0 = x0.clamp(0.0, cw).round() as usize;
        let x1 = (x1.clamp(0.0, cw).round() as usize).max(x0);
        ranges.extend(std::iter::repeat_n((x0, x1), len));
    }
    (text, conf, ranges)
}

/// Python's round(x, 5): the nearest 5-place decimal.
fn round5_exact(x: f64) -> f64 {
    format!("{x:.5}").parse().unwrap_or(x)
}

/// A read line's words (split at spaces) with their corners on the page:
/// each word covers its characters' x ranges and the crop's full height,
/// mapped through the crop's perspective. Corners are TL, TR, BR, BL of the
/// word as read; every word has the line's confidence.
pub fn words(text: &str, confidence: f64, ranges: &[(usize, usize)], crop: &Crop) -> Vec<Word> {
    let h = crop.image.height as f64;
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut k = 0;
    while k < chars.len() {
        if chars[k] == ' ' {
            k += 1;
            continue;
        }
        let start = k;
        while k < chars.len() && chars[k] != ' ' {
            k += 1;
        }
        let (Some(first), Some(last)) = (ranges.get(start), ranges.get(k - 1)) else { break };
        let (x0, x1) = (first.0 as f64, last.1 as f64);
        let corners = [(x0, 0.0), (x1, 0.0), (x1, h), (x0, h)].map(|(x, y)| crop.page_point(x, y).map(|v| v as f32));
        out.push(Word { text: chars[start..k].iter().collect(), confidence, corners });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classes() -> Vec<String> {
        class_list(["a", "b", "c"].into_iter())
    }

    /// One-hot probability rows for the given class ids.
    fn rows(ids: &[usize], nc: usize) -> Vec<f32> {
        let mut v = vec![0.0f32; ids.len() * nc];
        for (t, &c) in ids.iter().enumerate() {
            v[t * nc + c] = 0.9;
            v[t * nc + (c + 1) % nc] = 0.1;
        }
        v
    }

    #[test]
    fn repeats_merge_and_blanks_split() {
        let c = classes(); // blank a b c space
        // a a blank a b space space c
        let ids = [1, 1, 0, 1, 2, 4, 4, 3];
        let (text, conf, ranges) = decode(&rows(&ids, 5), ids.len(), 5, &c, 10.0, 80);
        assert_eq!(text, "aab c");
        assert_eq!(conf, 0.9);
        assert_eq!(ranges.len(), 5);
        // Steps 0, 3, 4, 5, 7: centres 5, 35, 45, 55, 75.
        assert_eq!(ranges, vec![(0, 20), (20, 40), (40, 50), (50, 65), (65, 80)]);
    }

    #[test]
    fn empty_line_has_zero_confidence() {
        let c = classes();
        let (text, conf, ranges) = decode(&rows(&[0, 0, 0], 5), 3, 5, &c, 8.0, 24);
        assert!(text.is_empty() && ranges.is_empty());
        assert_eq!(conf, 0.0);
    }

    #[test]
    fn words_split_at_spaces() {
        let crop = Crop { image: Gray::new(100, 20, 255), to_page: [1.0, 0.0, 10.0, 0.0, 1.0, 50.0, 0.0, 0.0, 1.0] };
        let ranges = [(0, 10), (10, 20), (20, 30), (30, 40), (40, 50)];
        let w = words("ab cd", 0.5, &ranges, &crop);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].text, "ab");
        assert_eq!(w[0].corners, [[10.0, 50.0], [30.0, 50.0], [30.0, 70.0], [10.0, 70.0]]);
        assert_eq!(w[1].text, "cd");
        assert_eq!(w[1].corners[0], [40.0, 50.0]);
        assert_eq!(w[1].corners[1], [60.0, 50.0]);
        assert!(words("  ", 0.5, &ranges[..2], &crop).is_empty());
    }
}
