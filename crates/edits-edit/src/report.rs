//! What was drawn, for agents (M14): the box an item, a text box or an
//! edited paragraph took after layout, its lines, whether a line was broken
//! by width, and how far it went past the box it was given. One shape for
//! page items, free-text annotations and paragraphs.

use serde::{Deserialize, Serialize};

/// The smallest text size `Fit::Shrink` goes down to, in points (or the
/// text's own size when that is smaller).
pub const SHRINK_FLOOR: f32 = 6.0;

/// The largest text size items take, in points.
const MAX_SIZE: f32 = 400.0;

/// Differences under this many points are not reported (rounding).
const EPS: f32 = 0.05;

/// How text that does not fit its box is made to fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// The box grows to fit (what it does anyway); the growth is reported
    /// as `grew`, not as `overflow`.
    Grow,
    /// The text gets smaller, down to `SHRINK_FLOOR`, until it fits the box.
    Shrink,
}

/// How far something went past its box, in points (as shown).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Excess {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
}

impl Excess {
    /// `got` past `asked` (width, height); None when it is within.
    pub fn of(asked: (f32, f32), got: (f32, f32)) -> Option<Excess> {
        let d = |a: f32, g: f32| (g - a > EPS).then(|| round1(g - a));
        let e = Excess { width: d(asked.0, got.0), height: d(asked.1, got.1) };
        (e.width.is_some() || e.height.is_some()).then_some(e)
    }
}

/// What was drawn. `rect` and `runs_over` are in user space (left, bottom,
/// right, top); the app turns them into the agent's points.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LayoutReport {
    #[serde(skip)]
    pub rect: [f32; 4],
    /// Lines the text took.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<usize>,
    /// A line was broken because of the width, not at a line break of the text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrapped: Option<bool>,
    /// Tables: [row, column] of each cell whose text wrapped, from 1.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub wrapped_cells: Vec<[usize; 2]>,
    /// How far the text or the item went past the box it was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overflow: Option<Excess>,
    /// With `fit: "grow"`: how much the box grew to fit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grew: Option<Excess>,
    /// With `fit: "shrink"`: the text size used, in points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    /// Edited paragraphs: where new lines run over other content on the page.
    #[serde(skip)]
    pub runs_over: Vec<[f32; 4]>,
}

impl LayoutReport {
    /// A report of a box asked for as `asked` and drawn as `got` (width,
    /// height as shown): past it is `grew` when `fit` is grow, else `overflow`.
    pub fn sized(rect: [f32; 4], asked: (f32, f32), got: (f32, f32), fit: Option<Fit>) -> LayoutReport {
        let past = Excess::of(asked, got);
        let (overflow, grew) = if fit == Some(Fit::Grow) { (None, past) } else { (past, None) };
        LayoutReport { rect, overflow, grew, ..LayoutReport::default() }
    }

    /// With the lines of `lay` (whose text is the text laid out).
    pub fn with_lines(mut self, lay: &edits_text::Layout) -> LayoutReport {
        self.lines = Some(lay.lines.len());
        self.wrapped = Some(wrapped(lay));
        self
    }
}

/// Whether a line of `lay` ends where its text has no line break.
pub fn wrapped(lay: &edits_text::Layout) -> bool {
    lay.lines.iter().any(|l| !l.last)
}

/// `v` to a tenth.
pub fn round1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

/// The largest text size from `floor` to `size` (to a tenth of a point,
/// rounded down) whose height `height_at` gives is at most `room`; when even
/// `floor`'s is taller, the largest size as short as `floor`'s (the text is
/// then not what makes it taller). `size` itself when it fits already.
pub fn shrink_size(size: f32, room: f32, mut height_at: impl FnMut(f32) -> f32) -> f32 {
    // Sizes as text styles take them; nothing to search with no room.
    if !size.is_finite() {
        return if size > 0.0 { MAX_SIZE } else { SHRINK_FLOOR };
    }
    let size = size.clamp(1.0, MAX_SIZE);
    if !room.is_finite() {
        return size;
    }
    let floor = SHRINK_FLOOR.min(size);
    if height_at(size) <= room + EPS {
        return size;
    }
    let target = room.max(height_at(floor));
    let (mut lo, mut hi) = (floor, size);
    while hi - lo > 0.05 {
        let mid = (lo + hi) / 2.0;
        if height_at(mid) <= target + EPS {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    ((lo * 10.0).floor() / 10.0).max(floor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excess_only_past_the_box() {
        assert_eq!(Excess::of((100.0, 50.0), (100.0, 50.02)), None);
        let e = Excess::of((100.0, 50.0), (99.0, 66.04)).unwrap();
        assert_eq!(e, Excess { width: None, height: Some(16.0) });
        let e = Excess::of((100.0, 50.0), (130.0, 70.0)).unwrap();
        assert_eq!(e, Excess { width: Some(30.0), height: Some(20.0) });
    }

    #[test]
    fn grow_reports_growth_not_overflow() {
        let r = LayoutReport::sized([0.0; 4], (100.0, 20.0), (100.0, 40.0), None);
        assert_eq!(r.overflow.and_then(|e| e.height), Some(20.0));
        assert!(r.grew.is_none());
        let r = LayoutReport::sized([0.0; 4], (100.0, 20.0), (100.0, 40.0), Some(Fit::Grow));
        assert!(r.overflow.is_none());
        assert_eq!(r.grew.and_then(|e| e.height), Some(20.0));
        let json = serde_json::to_string(&r).unwrap();
        assert_eq!(json, r#"{"grew":{"height":20.0}}"#);
    }

    #[test]
    fn shrink_finds_the_largest_size_that_fits() {
        // Height 2 points per point of size.
        let s = shrink_size(12.0, 15.0, |z| 2.0 * z);
        assert!((7.4..=7.5).contains(&s), "{s}");
        assert_eq!(shrink_size(12.0, 30.0, |z| 2.0 * z), 12.0, "fits already");
        // Never below the floor.
        assert_eq!(shrink_size(12.0, 1.0, |z| 2.0 * z), SHRINK_FLOOR);
        // A box the text cannot make shorter (rows at least 20 high):
        // the largest size still at that height.
        let s = shrink_size(12.0, 10.0, |z| (2.0 * z).max(20.0));
        assert!((9.9..=10.0).contains(&s), "{s}");
        // Sizes that are not numbers end at once.
        assert_eq!(shrink_size(f32::NAN, 10.0, |z| 2.0 * z), SHRINK_FLOOR);
        assert_eq!(shrink_size(f32::INFINITY, 10.0, |z| 2.0 * z), 400.0);
        assert_eq!(shrink_size(12.0, f32::NAN, |z| 2.0 * z), 12.0);
        // Text already smaller than the floor stays.
        assert_eq!(shrink_size(4.0, 1.0, |z| 2.0 * z), 4.0);
    }

    #[test]
    fn wrapped_lines_are_told_from_line_breaks() {
        let lay = edits_text::layout("one\ntwo", 12.0, 500.0);
        assert!(!wrapped(&lay));
        let lay = edits_text::layout("a long line of words that will not fit", 12.0, 60.0);
        assert!(lay.lines.len() > 1 && wrapped(&lay));
    }
}
