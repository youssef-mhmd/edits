//! Greedy CTC decoding of the recognizer's per-slice scores (arabic-ocr ctc.py).

use crate::bidi::logical_order;
use crate::charset;

#[derive(Clone, Debug, Default)]
pub struct Decoded {
    /// Logical Unicode order.
    pub text: String,
    /// 0-1: mean probability of the emitted symbols.
    pub confidence: f64,
    /// Symbol ids in reading order (right to left).
    pub ids: Vec<usize>,
    pub probs: Vec<f64>,
    /// Slice where each id was emitted (slice 0 is the right edge).
    pub frames: Vec<usize>,
}

/// The best path of one line: per step the most likely class (the first of
/// equals, as numpy's argmax), repeats merged and `blank` dropped. Returns
/// the kept class ids, their raw scores and the steps where they were
/// emitted. Row t is at `scores[t * stride ..][..classes]`.
pub fn best_path(
    scores: &[f32],
    steps: usize,
    stride: usize,
    classes: usize,
    blank: usize,
) -> (Vec<usize>, Vec<f32>, Vec<usize>) {
    let (mut ids, mut raw, mut frames) = (Vec::new(), Vec::new(), Vec::new());
    let mut prev = usize::MAX;
    for t in 0..steps {
        let row = &scores[t * stride..t * stride + classes];
        let mut best = 0;
        for (i, &v) in row.iter().enumerate() {
            if v > row[best] {
                best = i;
            }
        }
        if best != prev && best != blank {
            ids.push(best);
            raw.push(row[best]);
            frames.push(t);
        }
        prev = best;
    }
    (ids, raw, frames)
}

/// Decode one line: `scores` holds `steps` rows of `classes` log-probabilities;
/// row t of the line is at `scores[t * stride ..][..classes]`.
pub fn greedy_decode(scores: &[f32], steps: usize, stride: usize, classes: usize) -> Decoded {
    let (ids, raw, frames) = best_path(scores, steps, stride, classes, charset::BLANK_ID);
    let probs: Vec<f64> = raw.iter().map(|v| v.exp() as f64).collect(); // np.exp of a float32
    let text = logical_order(&charset::decode(&ids));
    let confidence = mean(&probs);
    Decoded { text, confidence, ids, probs, frames }
}

pub fn mean(v: &[f64]) -> f64 {
    // numpy's pairwise summation differs from a plain sum only in the last
    // bits; confidences are compared with a tolerance.
    if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 }
}
