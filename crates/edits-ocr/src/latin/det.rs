//! PaddleOCR's DB text detector (PP-OCRv5 mobile), with the pre- and
//! post-processing of RapidOCR 3.10.0 (`ch_ppocr_det`: `DetPreProcess`,
//! `DBPostProcess`, `TextDetector.sorted_boxes`).
//!
//! The model paints, for every pixel, how likely it is to be text. Each
//! region above the threshold gives its smallest rotated rectangle; boxes
//! whose mean probability is high enough are grown by the DB "unclip"
//! offset and scaled back to the page.

use std::path::Path;

use ort::session::Session;
use ort::value::Tensor;

use crate::detect::{self, Detection};
use crate::image::{self, Gray, py_round, round_even};
use crate::{Error, Result, models};

/// Longest side of the image given to the model.
pub const LIMIT_SIDE: usize = 960;
pub const MEAN: [f64; 3] = [0.485, 0.456, 0.406];
pub const STD: [f64; 3] = [0.229, 0.224, 0.225];
/// Probability above which a pixel is text.
pub const THRESHOLD: f32 = 0.3;
/// Lowest mean probability of a kept box.
pub const BOX_THRESHOLD: f64 = 0.6;
pub const UNCLIP_RATIO: f64 = 1.5;
/// Boxes with a shorter side are dropped (min_size; after unclipping the
/// limit is MIN_SIZE + 2).
pub const MIN_SIZE: f32 = 3.0;
pub const MAX_CANDIDATES: usize = 1000;
/// Boxes whose tops are closer than this are on one line (sorted_boxes).
const SORT_Y_THRESHOLD: f32 = 10.0;

pub struct Detector {
    session: Session,
    shrink: ort::session::RunOptions,
}

impl Detector {
    /// The runtime must be loaded first (`models::init_runtime`).
    pub fn load(path: &Path, threads: usize) -> Result<Detector> {
        Ok(Detector { session: models::arena_session(path, threads)?, shrink: models::shrink_after_run()? })
    }

    /// Text boxes in page pixels, top to bottom then left to right. Quads are
    /// TR, TL, BL, BR like the Arabic detector's.
    pub fn detect(&mut self, gray: &Gray) -> Result<Vec<Detection>> {
        let Some((rw, rh)) = model_size(gray.width, gray.height) else {
            return Ok(Vec::new());
        };
        let small = resize_linear(gray, rw, rh);
        let input =
            Tensor::from_array(([1usize, 3, rh, rw], normalise(&small))).map_err(|e| Error::Model(e.to_string()))?;
        let out = self
            .session
            .run_with_options(ort::inputs![input], &self.shrink)
            .map_err(|e| Error::Model(e.to_string()))?;
        let (shape, data) = out[0].try_extract_tensor::<f32>().map_err(|e| Error::Model(e.to_string()))?;
        let (ph, pw) = (shape[shape.len() - 2] as usize, shape[shape.len() - 1] as usize);
        if ph * pw > data.len() || ph == 0 || pw == 0 {
            return Err(Error::Model(format!("detector output {shape:?}")));
        }
        Ok(boxes_from_map(&data[..ph * pw], pw, ph, gray.width, gray.height))
    }
}

/// The size the page is resized to (DetPreProcess.resize, limit type max,
/// each side at least 32), or None for an empty page.
pub fn model_size(w: usize, h: usize) -> Option<(usize, usize)> {
    if w == 0 || h == 0 {
        return None;
    }
    let ratio = if w.max(h) > LIMIT_SIDE {
        if h > w { LIMIT_SIDE as f64 / h as f64 } else { LIMIT_SIDE as f64 / w as f64 }
    } else {
        1.0
    };
    // At least 32, as PaddleOCR does (RapidOCR gives up on a side that
    // rounds to 0, which loses long thin pages and tiny crops).
    let to32 = |v: usize| (py_round((v as f64 * ratio).trunc() / 32.0) * 32).max(32) as usize;
    Some((to32(w), to32(h)))
}

/// The grey image as 3 identical channels, `(x / 255 - mean) / std`, NCHW.
fn normalise(g: &Gray) -> Vec<f32> {
    let n = g.width * g.height;
    let mut out = Vec::with_capacity(3 * n);
    for c in 0..3 {
        // float32 x * (1/255) as numpy does, then float64 arithmetic.
        let lut: Vec<f32> =
            (0..256).map(|v| (((v as f32 * (1.0 / 255.0) as f32) as f64 - MEAN[c]) / STD[c]) as f32).collect();
        out.extend(g.data.iter().map(|&v| lut[v as usize]));
    }
    out
}

/// cv2.resize(src, (width, height)) with INTER_LINEAR on 8-bit data: 11-bit
/// fixed-point weights, rows combined as OpenCV's SIMD path does. An exact
/// halving is INTER_AREA, as in OpenCV.
pub fn resize_linear(src: &Gray, width: usize, height: usize) -> Gray {
    let (sw, sh) = (src.width, src.height);
    if sw == width && sh == height {
        return src.clone();
    }
    if sw == width * 2 && sh == height * 2 {
        return image::resize_area(src, width, height);
    }
    let xt = linear_taps(sw, width, true);
    // Rows keep their weights at the edges; the row index is clamped instead.
    let yt = linear_taps(sh, height, false);
    let hrow = |y: usize| -> Vec<i32> {
        let row = src.row(y);
        xt.iter()
            .map(|&(s, w0, w1)| {
                let a = row[s as usize] as i32;
                let b = row[(s as usize + 1).min(sw - 1)] as i32;
                a * w0 + b * w1
            })
            .collect()
    };
    let mut out = Gray::new(width, height, 0);
    let mut cache: Vec<(usize, Vec<i32>)> = Vec::new();
    let clamp_row = |y: i64| y.clamp(0, sh as i64 - 1) as usize;
    for (dy, &(sy, b0, b1)) in yt.iter().enumerate() {
        let (r0, r1) = (clamp_row(sy), clamp_row(sy + 1));
        for r in [r0, r1] {
            if !cache.iter().any(|(y, _)| *y == r) {
                if cache.len() >= 4 {
                    cache.remove(0);
                }
                cache.push((r, hrow(r)));
            }
        }
        let get = |r: usize| &cache.iter().find(|(y, _)| *y == r).expect("cached").1;
        let (d0, d1) = (get(r0), get(r1));
        let dst = &mut out.data[dy * width..(dy + 1) * width];
        for x in 0..width {
            let v = (((b0 * (d0[x] >> 4)) >> 16) + ((b1 * (d1[x] >> 4)) >> 16) + 2) >> 2;
            dst[x] = v.clamp(0, 255) as u8;
        }
    }
    out
}

/// cv2.resize's linear taps for each output index: (first source index,
/// its weight, the next one's weight), weights scaled by 2048. With
/// `clamp_edges` (columns) an index outside the image becomes the edge with
/// all the weight.
fn linear_taps(ssize: usize, dsize: usize, clamp_edges: bool) -> Vec<(i64, i32, i32)> {
    let scale = ssize as f64 / dsize as f64;
    let weight = |v: f32| round_even(v as f64).clamp(-32768, 32767) as i32;
    (0..dsize)
        .map(|d| {
            let f = ((d as f64 + 0.5) * scale - 0.5) as f32;
            let mut s = f.floor() as i64;
            let mut f = f - s as f32;
            if clamp_edges && s < 0 {
                (s, f) = (0, 0.0);
            }
            if clamp_edges && s >= ssize as i64 - 1 {
                (s, f) = (ssize as i64 - 1, 0.0);
            }
            (s, weight((1.0 - f) * 2048.0), weight(f * 2048.0))
        })
        .collect()
}

/// A box (TL, TR, BR, BL) and its score.
type Scored = ([[f32; 2]; 4], f64);

/// DBPostProcess and filter_det_res on a probability map of `pw` x `ph`, for
/// a page of `page_w` x `page_h`; then sorted_boxes.
pub fn boxes_from_map(pred: &[f32], pw: usize, ph: usize, page_w: usize, page_h: usize) -> Vec<Detection> {
    let mask: Vec<bool> = pred.iter().map(|&p| p > THRESHOLD).collect();
    let regions = detect::regions(&mask, pw, ph);
    let mut found: Vec<Scored> = Vec::new();
    // OpenCV lists contours last found first.
    for r in regions.iter().rev().take(MAX_CANDIDATES) {
        let hull = detect::opencv_hull(r);
        let (points, sside) = mini_box(detect::min_area_rect(&hull));
        if sside < MIN_SIZE {
            continue;
        }
        let score = box_score_fast(pred, pw, ph, &points);
        if score < BOX_THRESHOLD {
            continue;
        }
        let grown = unclip(&points, UNCLIP_RATIO);
        let (mut b, sside) = mini_box(min_rect_of(&grown));
        if sside < MIN_SIZE + 2.0 {
            continue;
        }
        for p in &mut b {
            p[0] = (p[0] / pw as f32 * page_w as f32).round_ties_even().clamp(0.0, page_w as f32).trunc();
            p[1] = (p[1] / ph as f32 * page_h as f32).round_ties_even().clamp(0.0, page_h as f32).trunc();
        }
        // filter_det_res: order clockwise from top-left, clip to the page.
        let mut q = order_clockwise(b);
        for p in &mut q {
            p[0] = p[0].clamp(0.0, page_w as f32 - 1.0).trunc();
            p[1] = p[1].clamp(0.0, page_h as f32 - 1.0).trunc();
        }
        let len = |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]) as f64).hypot((a[1] - b[1]) as f64) as i64;
        if len(q[0], q[1]) <= 3 || len(q[0], q[3]) <= 3 {
            continue;
        }
        found.push((q, score));
    }
    sort_boxes(&mut found);
    found.into_iter().map(|([tl, tr, br, bl], score)| Detection { quad: [tr, tl, bl, br], score }).collect()
}

/// cv2.boxPoints of a [cx, cy, w, h, angle] rectangle.
fn box_points(r: [f32; 5]) -> [[f32; 2]; 4] {
    let a = (r[4] as f64).to_radians();
    let b = a.cos() as f32 * 0.5;
    let s = a.sin() as f32 * 0.5;
    let (cx, cy, w, h) = (r[0], r[1], r[2], r[3]);
    let p0 = [cx - s * h - b * w, cy + b * h - s * w];
    let p1 = [cx + s * h - b * w, cy - b * h - s * w];
    [p0, p1, [2.0 * cx - p0[0], 2.0 * cy - p0[1]], [2.0 * cx - p1[0], 2.0 * cy - p1[1]]]
}

/// get_mini_boxes: the rectangle's corners as TL, TR, BR, BL, and its
/// shorter side.
fn mini_box(r: [f32; 5]) -> ([[f32; 2]; 4], f32) {
    let mut p = box_points(r).to_vec();
    p.sort_by(|a, b| a[0].total_cmp(&b[0])); // stable, as Python's sorted
    let (i1, i4) = if p[1][1] > p[0][1] { (0, 1) } else { (1, 0) };
    let (i2, i3) = if p[3][1] > p[2][1] { (2, 3) } else { (3, 2) };
    ([p[i1], p[i2], p[i3], p[i4]], r[2].min(r[3]))
}

/// cv2.minAreaRect of a set of integer points.
fn min_rect_of(points: &[(i64, i64)]) -> [f32; 5] {
    let mut hull = detect::convex_hull(points.to_vec());
    let area2: i64 = (0..hull.len())
        .map(|i| {
            let (p, q) = (hull[i], hull[(i + 1) % hull.len()]);
            p.0 * q.1 - q.0 * p.1
        })
        .sum();
    if area2 < 0 {
        hull.reverse();
    }
    let pts: Vec<[f32; 2]> = hull.into_iter().map(|(x, y)| [x as f32, y as f32]).collect();
    detect::min_area_rect(&pts)
}

/// box_score_fast: mean probability inside the box, as cv2.fillPoly fills
/// it (its outline included).
fn box_score_fast(pred: &[f32], w: usize, h: usize, quad: &[[f32; 2]; 4]) -> f64 {
    let clip = |v: f32, n: usize| (v as i64).clamp(0, n as i64 - 1);
    let min = |k: usize| quad.iter().map(|p| p[k]).fold(f32::MAX, f32::min);
    let max = |k: usize| quad.iter().map(|p| p[k]).fold(f32::MIN, f32::max);
    let (x0, x1) = (clip(min(0).floor(), w), clip(max(0).ceil(), w));
    let (y0, y1) = (clip(min(1).floor(), h), clip(max(1).ceil(), h));
    let (bw, bh) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
    // Vertices relative to the box, truncated as numpy's astype(int32).
    let v: Vec<(i64, i64)> = quad.iter().map(|p| ((p[0] - x0 as f32) as i64, (p[1] - y0 as f32) as i64)).collect();
    let mut mask = vec![false; bw * bh];
    fill_poly(&mut mask, bw, bh, &v);
    let (mut sum, mut n) = (0f64, 0usize);
    for y in 0..bh {
        for x in 0..bw {
            if mask[y * bw + x] {
                sum += pred[(y0 as usize + y) * w + x0 as usize + x] as f64;
                n += 1;
            }
        }
    }
    if n == 0 { 0.0 } else { sum / n as f64 }
}

/// cv2.fillPoly of one polygon with integer vertices: scanlines between the
/// edges (rounded half up, the last row left to the outline) and the
/// 8-connected outline.
fn fill_poly(mask: &mut [bool], w: usize, h: usize, v: &[(i64, i64)]) {
    let mut set = |x: i64, y: i64| {
        if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
            mask[y as usize * w + x as usize] = true;
        }
    };
    let n = v.len();
    let ymin = v.iter().map(|p| p.1).min().unwrap_or(0);
    let ymax = v.iter().map(|p| p.1).max().unwrap_or(0);
    for y in ymin..ymax {
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for i in 0..n {
            let (a, b) = (v[i], v[(i + 1) % n]);
            let (top, bot) = if a.1 <= b.1 { (a, b) } else { (b, a) };
            if top.1 == bot.1 || y < top.1 || y >= bot.1 {
                continue;
            }
            let x = top.0 as f64 + (y - top.1) as f64 * (bot.0 - top.0) as f64 / (bot.1 - top.1) as f64;
            lo = lo.min(x);
            hi = hi.max(x);
        }
        if lo <= hi {
            for x in (lo + 0.5).floor() as i64..=(hi + 0.5).floor() as i64 {
                set(x, y);
            }
        }
    }
    for i in 0..n {
        let (a, b) = (v[i], v[(i + 1) % n]);
        // Bresenham, 8-connected.
        let (dx, dy) = ((b.0 - a.0).abs(), -(b.1 - a.1).abs());
        let (sx, sy) = ((b.0 - a.0).signum(), (b.1 - a.1).signum());
        let (mut x, mut y, mut err) = (a.0, a.1, dx + dy);
        loop {
            set(x, y);
            if x == b.0 && y == b.1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }
}

/// unclip: grow the box by area * ratio / perimeter (shapely), as pyclipper's
/// round-joined offset of the box with its corners truncated to integers.
/// Returns the offset polygon's points.
fn unclip(quad: &[[f32; 2]; 4], ratio: f64) -> Vec<(i64, i64)> {
    let p: Vec<(f64, f64)> = quad.iter().map(|q| (q[0] as f64, q[1] as f64)).collect();
    let mut area2 = 0.0;
    let mut length = 0.0;
    for i in 0..4 {
        let (a, b) = (p[i], p[(i + 1) % 4]);
        area2 += a.0 * b.1 - b.0 * a.1;
        length += (b.0 - a.0).hypot(b.1 - a.1);
    }
    if length <= 0.0 {
        return Vec::new();
    }
    let delta = (area2 / 2.0).abs() * ratio / length;
    // pyclipper converts the float corners to integers by truncation.
    let mut src: Vec<(i64, i64)> = quad.iter().map(|q| (q[0] as i64, q[1] as i64)).collect();
    src.dedup();
    while src.len() > 1 && src.first() == src.last() {
        src.pop();
    }
    if src.len() < 3 {
        return src;
    }
    clipper_round_offset(&src, delta)
}

/// Clipper's half-away-from-zero rounding.
fn cround(v: f64) -> i64 {
    if v < 0.0 { (v - 0.5) as i64 } else { (v + 0.5) as i64 }
}

/// ClipperOffset (Clipper 6.4) of one closed polygon with round joins and
/// the default arc tolerance 0.25, before the final union (which only drops
/// points inside or on the outline, so leaves the hull as it is).
fn clipper_round_offset(poly: &[(i64, i64)], delta: f64) -> Vec<(i64, i64)> {
    // Orientation(): Clipper wants a positive area (FixOrientations).
    let area2: i128 = (0..poly.len())
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            a.0 as i128 * b.1 as i128 - b.0 as i128 * a.1 as i128
        })
        .sum();
    let mut src = poly.to_vec();
    if area2 < 0 {
        src.reverse();
    }
    let n = src.len();
    let arc_tol = if 0.25 > delta.abs() * 0.25 { delta.abs() * 0.25 } else { 0.25 };
    let mut steps = std::f64::consts::PI / (1.0 - arc_tol / delta.abs()).acos();
    if steps > delta.abs() * std::f64::consts::PI {
        steps = delta.abs() * std::f64::consts::PI;
    }
    let two_pi = 2.0 * std::f64::consts::PI;
    let (mut sin, cos) = ((two_pi / steps).sin(), (two_pi / steps).cos());
    let steps_per_rad = steps / two_pi;
    if delta < 0.0 {
        sin = -sin;
    }
    let normal = |a: (i64, i64), b: (i64, i64)| {
        let (dx, dy) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
        if dx == 0.0 && dy == 0.0 {
            return (0.0, 0.0);
        }
        let f = 1.0 / (dx * dx + dy * dy).sqrt();
        (dy * f, -dx * f)
    };
    let normals: Vec<(f64, f64)> = (0..n).map(|j| normal(src[j], src[(j + 1) % n])).collect();
    let mut out = Vec::new();
    let at =
        |j: usize, nm: (f64, f64)| (cround(src[j].0 as f64 + nm.0 * delta), cround(src[j].1 as f64 + nm.1 * delta));
    let mut k = n - 1;
    for j in 0..n {
        let (nk, nj) = (normals[k], normals[j]);
        let mut sin_a = nk.0 * nj.1 - nj.0 * nk.1;
        let cos_a = nk.0 * nj.0 + nj.1 * nk.1;
        if (sin_a * delta).abs() < 1.0 {
            if cos_a > 0.0 {
                out.push(at(j, nk));
                k = j;
                continue;
            }
        } else {
            sin_a = sin_a.clamp(-1.0, 1.0);
        }
        if sin_a * delta < 0.0 {
            out.push(at(j, nk));
            out.push(src[j]);
            out.push(at(j, nj));
        } else {
            // DoRound
            let a = sin_a.atan2(cos_a);
            let count = (cround(steps_per_rad * a.abs()) as i32).max(1);
            let (mut x, mut y) = nk;
            for _ in 0..count {
                out.push((cround(src[j].0 as f64 + x * delta), cround(src[j].1 as f64 + y * delta)));
                let x2 = x;
                x = x * cos - sin * y;
                y = x2 * sin + y * cos;
            }
            out.push(at(j, nj));
        }
        k = j;
    }
    out
}

/// order_points_clockwise: TL, TR, BR, BL from the two leftmost and the two
/// rightmost points.
fn order_clockwise(p: [[f32; 2]; 4]) -> [[f32; 2]; 4] {
    let mut s = p;
    s.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut left = [s[0], s[1]];
    let mut right = [s[2], s[3]];
    left.sort_by(|a, b| a[1].total_cmp(&b[1]));
    right.sort_by(|a, b| a[1].total_cmp(&b[1]));
    [left[0], right[0], right[1], left[1]]
}

/// TextDetector.sorted_boxes: stable sort by the top-left corner's y; tops
/// less than 10 px apart (from the previous box) share a line; then by line
/// and x.
fn sort_boxes(boxes: &mut Vec<Scored>) {
    boxes.sort_by(|a, b| a.0[0][1].total_cmp(&b.0[0][1]));
    let mut line = 0usize;
    let mut keyed: Vec<(usize, f32, Scored)> = Vec::with_capacity(boxes.len());
    for (i, b) in boxes.drain(..).enumerate() {
        if i > 0 && b.0[0][1] - keyed[i - 1].2.0[0][1] >= SORT_Y_THRESHOLD {
            line += 1;
        }
        keyed.push((line, b.0[0][0], b));
    }
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    boxes.extend(keyed.into_iter().map(|(_, _, b)| b));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_round_to_32() {
        assert_eq!(model_size(1700, 2200), Some((736, 960)));
        assert_eq!(model_size(1, 1), Some((32, 32)));
        assert_eq!(model_size(12000, 200), Some((960, 32)));
        assert_eq!(model_size(200, 12000), Some((32, 960)));
        assert_eq!(model_size(500, 300), Some((512, 288)));
        assert_eq!(model_size(0, 10), None);
    }

    #[test]
    fn offset_of_a_rectangle() {
        // pyclipper: [[12,-1],[12,5],[11,7],[0,7],[-2,6],[-2,0],[-1,-2],[10,-2]]
        let pts = clipper_round_offset(&[(0, 0), (10, 0), (10, 5), (0, 5)], 2.0);
        let r = min_rect_of(&pts);
        let (w, h) = (r[2].max(r[3]), r[2].min(r[3]));
        assert_eq!((w, h), (14.0, 9.0), "{pts:?}");
        for p in [(12, -1), (11, 7), (-2, 6), (-1, -2)] {
            assert!(pts.contains(&p), "{p:?} not in {pts:?}");
        }
    }

    #[test]
    fn rectangle_found_and_grown() {
        let (w, h) = (64, 32);
        let mut pred = vec![0f32; w * h];
        for y in 10..20 {
            for x in 8..50 {
                pred[y * w + x] = 0.9;
            }
        }
        let d = boxes_from_map(&pred, w, h, w * 2, h * 2);
        assert_eq!(d.len(), 1);
        let r = detect::quad_to_rect(&d[0].quad);
        assert!(r.angle.abs() < 1e-6, "{r:?}");
        assert!((d[0].score - 0.9).abs() < 1e-6);
        // 41 x 9 core, offset by 41*9*1.5/100 = 5.5: about 52 x 20, doubled.
        assert!((r.w - 104.0).abs() <= 4.0 && (r.h - 40.0).abs() <= 4.0, "{r:?}");
    }
}
