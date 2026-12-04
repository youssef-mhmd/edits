//! Cutting a detected line out of the page, as RapidOCR 3.10.0's
//! `get_rotate_crop_image` does: a perspective warp of the box's four corners
//! to an upright rectangle (cv2.getPerspectiveTransform, cv2.warpPerspective
//! with INTER_CUBIC and BORDER_REPLICATE), turned a quarter left when it is
//! at least 1.5 times as tall as it is wide.
//!
//! The detector's boxes are rectangles before their corners are rounded to
//! whole pixels, so after rounding they are only nearly rectangles; a
//! three-point affine warp would sample other pixels than RapidOCR's, so the
//! full perspective warp is reproduced here with the arithmetic of OpenCV 5
//! (the version RapidOCR's environment has): float32 source positions and
//! float32 cubic weights, not the fixed-point tables of OpenCV 4.

use crate::detect::Quad;
use crate::image::Gray;

/// A 3x3 projective matrix, row-major: (x, y) maps to
/// ((m0 x + m1 y + m2) / w, (m3 x + m4 y + m5) / w) with w = m6 x + m7 y + m8.
pub type Homography = [f64; 9];

/// A line cut out of the page.
#[derive(Clone, Debug)]
pub struct Crop {
    pub image: Gray,
    /// Crop pixels (x right, y down, as the recogniser reads them) to page
    /// pixels.
    pub to_page: Homography,
}

impl Crop {
    /// A point of the crop in page pixels.
    pub fn page_point(&self, x: f64, y: f64) -> [f64; 2] {
        project(&self.to_page, x, y)
    }
}

pub fn project(m: &Homography, x: f64, y: f64) -> [f64; 2] {
    let w = m[6] * x + m[7] * y + m[8];
    let w = if w != 0.0 { 1.0 / w } else { 0.0 };
    [(m[0] * x + m[1] * y + m[2]) * w, (m[3] * x + m[4] * y + m[5]) * w]
}

/// `outer` after `inner`.
pub fn compose(outer: &Homography, inner: &Homography) -> Homography {
    let mut r = [0.0; 9];
    for i in 0..3 {
        for j in 0..3 {
            r[i * 3 + j] = (0..3).map(|k| outer[i * 3 + k] * inner[k * 3 + j]).sum();
        }
    }
    r
}

/// get_rotate_crop_image for a detector quad (TR, TL, BL, BR, page pixels).
pub fn crop(gray: &Gray, quad: &Quad) -> Crop {
    let [tr, tl, bl, br] = *quad;
    let pts = [tl, tr, br, bl];
    // np.linalg.norm of a float32 pair: float32 throughout, then int().
    let norm = |a: [f32; 2], b: [f32; 2]| {
        let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
        (dx * dx + dy * dy).sqrt()
    };
    let w = norm(pts[0], pts[1]).max(norm(pts[2], pts[3])) as usize;
    let h = norm(pts[0], pts[3]).max(norm(pts[1], pts[2])) as usize;
    if w == 0 || h == 0 || gray.width == 0 || gray.height == 0 {
        let [x, y] = tl.map(f64::from);
        return Crop { image: Gray::new(0, 0, 0), to_page: [1.0, 0.0, x, 0.0, 1.0, y, 0.0, 0.0, 1.0] };
    }
    let (wf, hf) = (w as f32, h as f32);
    let m = perspective_transform(pts, [[0.0, 0.0], [wf, 0.0], [wf, hf], [0.0, hf]]);
    let inv = invert3(&m);
    let image = warp_perspective_cubic(gray, &inv, w, h);
    if h as f64 / w as f64 >= 1.5 {
        // np.rot90: the crop turned a quarter left; a point (x, y) of the
        // turned image is (w - y, x) of the warped one.
        let turn = [0.0, -1.0, w as f64, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        return Crop { image: rot90(&image), to_page: compose(&inv, &turn) };
    }
    Crop { image, to_page: inv }
}

/// np.rot90 (a quarter turn to the left).
pub fn rot90(g: &Gray) -> Gray {
    let (w, h) = (g.width, g.height);
    let mut out = Gray::new(h, w, 0);
    for i in 0..w {
        for j in 0..h {
            out.data[i * h + j] = g.at(w - 1 - i, j);
        }
    }
    out
}

/// cv2.getPerspectiveTransform (DECOMP_LU): the matrix taking each `src`
/// point to its `dst` point.
pub fn perspective_transform(src: [[f32; 2]; 4], dst: [[f32; 2]; 4]) -> Homography {
    let mut a = [[0f64; 8]; 8];
    let mut b = [0f64; 8];
    for i in 0..4 {
        let (sx, sy, dx, dy) = (src[i][0], src[i][1], dst[i][0], dst[i][1]);
        a[i][0] = sx as f64;
        a[i + 4][3] = sx as f64;
        a[i][1] = sy as f64;
        a[i + 4][4] = sy as f64;
        a[i][2] = 1.0;
        a[i + 4][5] = 1.0;
        // Point2f products: float32.
        a[i][6] = (-sx * dx) as f64;
        a[i][7] = (-sy * dx) as f64;
        a[i + 4][6] = (-sx * dy) as f64;
        a[i + 4][7] = (-sy * dy) as f64;
        b[i] = dx as f64;
        b[i + 4] = dy as f64;
    }
    let x = lu_solve(a, b);
    [x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7], 1.0]
}

/// OpenCV's LUImpl (partial pivoting, the pivot's reciprocal kept for the
/// back substitution). A singular system gives zeros, as cv::solve leaves it.
fn lu_solve(mut a: [[f64; 8]; 8], mut b: [f64; 8]) -> [f64; 8] {
    let m = 8;
    for i in 0..m {
        let mut k = i;
        for j in i + 1..m {
            if a[j][i].abs() > a[k][i].abs() {
                k = j;
            }
        }
        if a[k][i].abs() < f64::EPSILON * 100.0 {
            return [0.0; 8];
        }
        if k != i {
            a.swap(i, k);
            b.swap(i, k);
        }
        let d = -1.0 / a[i][i];
        for j in i + 1..m {
            let alpha = a[j][i] * d;
            for c in i + 1..m {
                a[j][c] += alpha * a[i][c];
            }
            b[j] += alpha * b[i];
        }
        a[i][i] = -d;
    }
    for i in (0..m).rev() {
        let mut s = b[i];
        for c in i + 1..m {
            s -= a[i][c] * b[c];
        }
        b[i] = s * a[i][i];
    }
    b
}

/// cv::invert of a 3x3 double matrix (its direct formula).
pub fn invert3(s: &Homography) -> Homography {
    let m = |r: usize, c: usize| s[r * 3 + c];
    let d = m(0, 0) * (m(1, 1) * m(2, 2) - m(1, 2) * m(2, 1)) - m(0, 1) * (m(1, 0) * m(2, 2) - m(1, 2) * m(2, 0))
        + m(0, 2) * (m(1, 0) * m(2, 1) - m(1, 1) * m(2, 0));
    if d == 0.0 {
        return [0.0; 9];
    }
    let d = 1.0 / d;
    [
        (m(1, 1) * m(2, 2) - m(1, 2) * m(2, 1)) * d,
        (m(0, 2) * m(2, 1) - m(0, 1) * m(2, 2)) * d,
        (m(0, 1) * m(1, 2) - m(0, 2) * m(1, 1)) * d,
        (m(1, 2) * m(2, 0) - m(1, 0) * m(2, 2)) * d,
        (m(0, 0) * m(2, 2) - m(0, 2) * m(2, 0)) * d,
        (m(0, 2) * m(1, 0) - m(0, 0) * m(1, 2)) * d,
        (m(1, 0) * m(2, 1) - m(1, 1) * m(2, 0)) * d,
        (m(0, 1) * m(2, 0) - m(0, 0) * m(2, 1)) * d,
        (m(0, 0) * m(1, 1) - m(0, 1) * m(1, 0)) * d,
    ]
}

/// The bicubic weights of a fraction (OpenCV 5's vector bicubicWeights,
/// A = -0.75, with fused multiply-adds).
fn cubic_weights(alpha: f32) -> [f32; 4] {
    const A: f32 = -0.75;
    let a2 = alpha * alpha;
    let b = 1.0 - alpha;
    let b2 = b * b;
    let w0 = A * (alpha * b2);
    let w3 = A * (a2 * b);
    let w1 = a2.mul_add((A + 2.0).mul_add(alpha, -(A + 3.0)), 1.0);
    let w2 = 1.0 - w0 - w1 - w3;
    [w0, w1, w2, w3]
}

/// cv2.warpPerspective(src, M, (width, height), INTER_CUBIC,
/// BORDER_REPLICATE) as OpenCV 5 runs it, with `inv` the inverse of M
/// (destination to source): each pixel's source position in float32 (the
/// matrix rounded to float32, the division in double), then float32 bicubic
/// weights and sums with fused multiply-adds, rounded half to even.
pub fn warp_perspective_cubic(src: &Gray, inv: &Homography, width: usize, height: usize) -> Gray {
    let mut out = Gray::new(width, height, 0);
    if width == 0 || height == 0 || src.width == 0 || src.height == 0 {
        return out;
    }
    let m = inv.map(|v| v as f32);
    let (sw, sh) = (src.width as i64, src.height as i64);
    let (bigw, bigh) = (src.width.max(16) as f32, src.height.max(16) as f32);
    for y in 0..height {
        let yf = y as f32;
        let mx = (yf * m[1] + m[2]) as f64;
        let my = (yf * m[4] + m[5]) as f64;
        let mz = (yf * m[7] + m[8]) as f64;
        for x in 0..width {
            let xf = x as f64;
            let invz = 1.0 / (mz + m[6] as f64 * xf);
            let sx = ((mx + m[0] as f64 * xf) * invz) as f32;
            let sy = ((my + m[3] as f64 * xf) * invz) as f32;
            let (vx, vy) = (sx.clamp(-bigw, 2.0 * bigw), sy.clamp(-bigh, 2.0 * bigh));
            let (fx, fy) = (vx.floor(), vy.floor());
            let wx = cubic_weights(vx - fx);
            let wy = cubic_weights(vy - fy);
            let (x0, y0) = (fx as i64 - 1, fy as i64 - 1);
            let mut acc = 0f32;
            for (i, &wyi) in wy.iter().enumerate() {
                let row = (y0 + i as i64).clamp(0, sh - 1) as usize * src.width;
                let px = |j: i64| src.data[row + (x0 + j).clamp(0, sw - 1) as usize] as f32;
                let mut s = px(1).mul_add(wx[1], px(0) * wx[0]);
                s = px(2).mul_add(wx[2], s);
                s = px(3).mul_add(wx[3], s);
                acc = s.mul_add(wyi, acc);
            }
            out.data[y * width + x] = acc.round_ties_even().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(w: usize, h: usize) -> Gray {
        Gray::from_vec(w, h, (0..w * h).map(|i| ((i * 37) % 251) as u8).collect())
    }

    #[test]
    fn upright_box_is_copied() {
        let page = ramp(40, 30);
        // TR, TL, BL, BR of x 5..25, y 4..14.
        let quad = [[25.0, 4.0], [5.0, 4.0], [5.0, 14.0], [25.0, 14.0]];
        let c = crop(&page, &quad);
        assert_eq!((c.image.width, c.image.height), (20, 10));
        for y in 0..10 {
            for x in 0..20 {
                assert_eq!(c.image.at(x, y), page.at(x + 5, y + 4), "{x},{y}");
            }
        }
        let p = c.page_point(20.0, 10.0);
        assert!((p[0] - 25.0).abs() < 1e-9 && (p[1] - 14.0).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn tall_box_is_turned_left() {
        let page = ramp(40, 50);
        // x 10..20, y 5..35: 10 wide, 30 tall.
        let quad = [[20.0, 5.0], [10.0, 5.0], [10.0, 35.0], [20.0, 35.0]];
        let c = crop(&page, &quad);
        assert_eq!((c.image.width, c.image.height), (30, 10));
        // The turned image's top-left pixel is the box's top-right one.
        assert_eq!(c.image.at(0, 0), page.at(19, 5));
        assert_eq!(c.image.at(29, 0), page.at(19, 34));
        assert_eq!(c.image.at(0, 9), page.at(10, 5));
        // Its corners go back to the box's.
        let p = c.page_point(0.0, 0.0);
        assert!((p[0] - 20.0).abs() < 1e-9 && (p[1] - 5.0).abs() < 1e-9, "{p:?}");
        let p = c.page_point(30.0, 10.0);
        assert!((p[0] - 10.0).abs() < 1e-9 && (p[1] - 35.0).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn transform_maps_the_corners() {
        let src = [[136.0, 117.0], [332.0, 123.0], [330.0, 189.0], [133.0, 182.0]];
        let dst = [[0.0, 0.0], [196.0, 0.0], [196.0, 66.0], [0.0, 66.0]];
        let m = perspective_transform(src, dst);
        for (s, d) in src.iter().zip(&dst) {
            let p = project(&m, s[0] as f64, s[1] as f64);
            assert!((p[0] - d[0] as f64).abs() < 1e-6 && (p[1] - d[1] as f64).abs() < 1e-6, "{p:?} {d:?}");
        }
        let back = invert3(&m);
        let p = project(&back, 196.0, 66.0);
        assert!((p[0] - 330.0).abs() < 1e-6 && (p[1] - 189.0).abs() < 1e-6, "{p:?}");
    }

    #[test]
    fn degenerate_boxes_give_empty_crops() {
        let page = ramp(10, 10);
        let c = crop(&page, &[[3.0, 3.0]; 4]);
        assert_eq!(c.image.data.len(), 0);
        let c = crop(&Gray::new(0, 0, 0), &[[5.0, 0.0], [0.0, 0.0], [0.0, 5.0], [5.0, 5.0]]);
        assert_eq!(c.image.data.len(), 0);
    }
}
