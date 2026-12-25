//! Affine map between PDF user space (points) and shown page fractions
//! (top-left origin, `/Rotate` and `CropBox` applied).

use pdfium_render::prelude::*;

/// Affine map between PDF user space (points) and shown page fractions
/// (top-left origin, `/Rotate` and `CropBox` applied).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageMap {
    /// Forward (user -> frac):
    /// `fx = m[0]*x + m[1]*y + m[2]`, `fy = m[3]*x + m[4]*y + m[5]`.
    m: [f64; 6],
    /// Inverse (frac -> user):
    /// `x = inv[0]*fx + inv[1]*fy + inv[2]`, `y = inv[3]*fx + inv[4]*fy + inv[5]`.
    inv: [f64; 6],
}

impl PageMap {
    /// Constructs a `PageMap` from the fraction images of user-space `(0, 0)`,
    /// `(1, 0)`, and `(0, 1)`. Returns `None` if the map is degenerate.
    pub fn from_points(o: [f64; 2], x1: [f64; 2], y1: [f64; 2]) -> Option<Self> {
        Self::from_basis(o, [x1[0] - o[0], x1[1] - o[1]], [y1[0] - o[0], y1[1] - o[1]])
    }

    fn from_basis(o: [f64; 2], dx: [f64; 2], dy: [f64; 2]) -> Option<Self> {
        let m = [dx[0], dy[0], o[0], dx[1], dy[1], o[1]];
        if !m.iter().all(|v| v.is_finite()) {
            return None;
        }
        let det = m[0] * m[4] - m[1] * m[3];
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let inv = [
            m[4] / det,
            -m[1] / det,
            (-m[4] * m[2] + m[1] * m[5]) / det,
            -m[3] / det,
            m[0] / det,
            (m[3] * m[2] - m[0] * m[5]) / det,
        ];
        if !inv.iter().all(|v| v.is_finite()) {
            return None;
        }
        Some(Self { m, inv })
    }

    /// Samples PDFium's page-to-device mapping at three far-apart points.
    pub(crate) fn from_page(page: &PdfPage) -> Option<Self> {
        const SIZE: f64 = 1_000_000.0;
        let config = PdfRenderConfig::new().set_fixed_size(SIZE as Pixels, SIZE as Pixels);
        // Probe far apart so whole-pixel results still give a precise mapping.
        let probe = |x: f32, y: f32| -> Option<[f64; 2]> {
            let (dx, dy) = page.points_to_pixels(PdfPoints::new(x), PdfPoints::new(y), &config).ok()?;
            Some([dx as f64 / SIZE, dy as f64 / SIZE])
        };
        let (o, ox, oy) = (probe(0.0, 0.0)?, probe(1000.0, 0.0)?, probe(0.0, 1000.0)?);
        Self::from_basis(
            o,
            [(ox[0] - o[0]) / 1000.0, (ox[1] - o[1]) / 1000.0],
            [(oy[0] - o[0]) / 1000.0, (oy[1] - o[1]) / 1000.0],
        )
    }

    /// PDF user space point `[x, y]` to unclamped page fractions `[fx, fy]`.
    pub fn to_frac(&self, p: [f32; 2]) -> [f32; 2] {
        self.to_frac_f64([p[0] as f64, p[1] as f64])
    }

    /// PDF user space `f64` point to unclamped page fractions `[fx, fy]`.
    pub fn to_frac_f64(&self, p: [f64; 2]) -> [f32; 2] {
        let m = &self.m;
        [(m[0] * p[0] + m[1] * p[1] + m[2]) as f32, (m[3] * p[0] + m[4] * p[1] + m[5]) as f32]
    }

    /// PDF user space point to page fractions clamped to `[0.0, 1.0]`.
    pub(crate) fn to_frac_clamped(self, x: f32, y: f32) -> (f32, f32) {
        let (x, y) = (x as f64, y as f64);
        let m = &self.m;
        let fx = (m[0] * x + m[1] * y + m[2]).clamp(0.0, 1.0);
        let fy = (m[3] * x + m[4] * y + m[5]).clamp(0.0, 1.0);
        (fx as f32, fy as f32)
    }

    /// Page fractions `[fx, fy]` to PDF user space `[x, y]`.
    pub fn to_user(&self, p: [f32; 2]) -> [f32; 2] {
        let u = self.to_user_f64(p);
        [u[0] as f32, u[1] as f32]
    }

    /// Page fractions `[fx, fy]` to PDF user space in `f64` precision.
    pub fn to_user_f64(&self, p: [f32; 2]) -> [f64; 2] {
        let (fx, fy) = (p[0] as f64, p[1] as f64);
        let inv = &self.inv;
        [inv[0] * fx + inv[1] * fy + inv[2], inv[3] * fx + inv[4] * fy + inv[5]]
    }

    /// User-space rectangle `[x0, y0, x1, y1]` to shown page fractions
    /// `[left, top, right, bottom]`, mapping all 4 corners (handles `/Rotate`).
    pub fn rect_to_frac(&self, r: [f32; 4]) -> [f32; 4] {
        let corners = [
            self.to_frac([r[0], r[1]]),
            self.to_frac([r[2], r[3]]),
            self.to_frac([r[0], r[3]]),
            self.to_frac([r[2], r[1]]),
        ];
        fold_rect(&corners)
    }

    /// Shown page-fraction rectangle `[left, top, right, bottom]` to ordered
    /// user-space `[min_x, min_y, max_x, max_y]`, mapping all 4 corners.
    pub fn rect_to_user(&self, r: [f32; 4]) -> [f32; 4] {
        let corners = [
            self.to_user([r[0], r[1]]),
            self.to_user([r[2], r[3]]),
            self.to_user([r[0], r[3]]),
            self.to_user([r[2], r[1]]),
        ];
        fold_rect(&corners)
    }

    /// Quarter turns clockwise (`0..=3`) of the page as shown, from where its
    /// shown x-axis points in user space.
    pub fn quarter_turns(&self) -> u8 {
        let (dx, dy) = (self.inv[0], self.inv[3]);
        if dx.abs() >= dy.abs() {
            if dx >= 0.0 { 0 } else { 2 }
        } else if dy >= 0.0 {
            1
        } else {
            3
        }
    }

    /// The page's shown width in user-space points.
    pub fn shown_width_pt(&self) -> f64 {
        self.inv[0].hypot(self.inv[3])
    }

    /// Column-major 6-element `[f32; 6]` affine (`fx = a[0]*x + a[2]*y + a[4]`,
    /// `fy = a[1]*x + a[3]*y + a[5]`) matching the front-end wire format.
    pub fn affine_f32(&self) -> [f32; 6] {
        let m = &self.m;
        [m[0] as f32, m[3] as f32, m[1] as f32, m[4] as f32, m[2] as f32, m[5] as f32]
    }

    /// Maximum device pixels per user point along user x and user y.
    pub(crate) fn scale_px_per_pt(&self, page_w: f32, page_h: f32) -> f32 {
        let m = &self.m;
        (m[0] as f32 * page_w).hypot(m[3] as f32 * page_h).max((m[1] as f32 * page_w).hypot(m[4] as f32 * page_h))
    }
}

fn fold_rect(corners: &[[f32; 2]; 4]) -> [f32; 4] {
    let mut lo = [f32::INFINITY; 2];
    let mut hi = [f32::NEG_INFINITY; 2];
    for p in corners {
        lo[0] = lo[0].min(p[0]);
        lo[1] = lo[1].min(p[1]);
        hi[0] = hi[0].max(p[0]);
        hi[1] = hi[1].max(p[1]);
    }
    [lo[0], lo[1], hi[0], hi[1]]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4, "{a} != {b}");
    }

    fn rot_maps() -> [(u8, PageMap); 4] {
        // 600 x 800 pt page with CropBox origin offset (36, 72)
        let (ox, oy, w, h) = (36.0, 72.0, 600.0, 800.0);
        // 0°: fx = (x - ox)/w, fy = 1 - (y - oy)/h
        let m0 = PageMap::from_points(
            [-ox / w, 1.0 + oy / h],
            [(1.0 - ox) / w, 1.0 + oy / h],
            [-ox / w, 1.0 + (oy - 1.0) / h],
        )
        .unwrap();
        // 90° CW: shown 800 x 600; fx = (y - oy)/h, fy = (x - ox)/w
        let m90 =
            PageMap::from_points([-oy / h, -ox / w], [-oy / h, (1.0 - ox) / w], [(1.0 - oy) / h, -ox / w]).unwrap();
        // 180°: fx = 1 - (x - ox)/w, fy = (y - oy)/h
        let m180 = PageMap::from_points(
            [1.0 + ox / w, -oy / h],
            [1.0 + (ox - 1.0) / w, -oy / h],
            [1.0 + ox / w, (1.0 - oy) / h],
        )
        .unwrap();
        // 270° CW: shown 800 x 600; fx = 1 - (y - oy)/h, fy = 1 - (x - ox)/w
        let m270 = PageMap::from_points(
            [1.0 + oy / h, 1.0 + ox / w],
            [1.0 + oy / h, 1.0 + (ox - 1.0) / w],
            [1.0 + (oy - 1.0) / h, 1.0 + ox / w],
        )
        .unwrap();
        [(0, m0), (1, m90), (2, m180), (3, m270)]
    }

    #[test]
    fn round_trip_all_rotations_and_crop_offset() {
        for (turns, map) in rot_maps() {
            let pt = [150.0, 320.0];
            let fr = map.to_frac(pt);
            let back = map.to_user(fr);
            approx(back[0], pt[0]);
            approx(back[1], pt[1]);

            let r = [100.0, 200.0, 250.0, 450.0];
            let fr_r = map.rect_to_frac(r);
            assert!(fr_r[0] < fr_r[2] && fr_r[1] < fr_r[3], "turns={turns}: {fr_r:?}");
            let back_r = map.rect_to_user(fr_r);
            for i in 0..4 {
                approx(back_r[i], r[i]);
            }
        }
    }

    #[test]
    fn quarter_turns_matches_all_rotations() {
        for (turns, map) in rot_maps() {
            assert_eq!(map.quarter_turns(), turns);
        }
    }

    #[test]
    fn degenerate_matrix_returns_none() {
        assert!(PageMap::from_points([0.0, 0.0], [1.0, 0.0], [2.0, 0.0]).is_none());
        assert!(PageMap::from_points([f64::NAN, 0.0], [1.0, 0.0], [0.0, 1.0]).is_none());
    }

    #[test]
    fn affine_f32_matches_column_major_wire_layout() {
        for (_, map) in rot_maps() {
            let a = map.affine_f32();
            let p = [123.5f32, 456.25f32];
            let got = [a[0] * p[0] + a[2] * p[1] + a[4], a[1] * p[0] + a[3] * p[1] + a[5]];
            let want = map.to_frac(p);
            approx(got[0], want[0]);
            approx(got[1], want[1]);
        }
    }

    #[test]
    fn shown_width_pt_returns_page_width_for_portrait_and_rotated() {
        for (turns, map) in rot_maps() {
            let want = if turns % 2 == 0 { 600.0 } else { 800.0 };
            assert!((map.shown_width_pt() - want).abs() < 1e-6, "turns={turns}: {}", map.shown_width_pt());
        }
    }
}
