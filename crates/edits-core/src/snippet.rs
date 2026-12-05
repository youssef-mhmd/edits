//! Snippets: small one-page PDFs, written while a paragraph is edited, that
//! hold only the block being typed. The render thread draws them on a
//! transparent bitmap, to be laid over the page's hole for the block.

use serde::{Deserialize, Serialize};

use crate::engine::{EngineError, MAX_PAGE_SIDE, MAX_TILE_SIDE};
use crate::queue::Priority;

/// Snippets go before tiles and previews, after opening and closing.
pub const SNIPPET_PRIORITY: Priority = Priority::MAX - 2;

/// The part of a snippet's page to draw: the page is rendered as if it were
/// `page_w` x `page_h` device pixels (its /Rotate applied), and the rectangle
/// `x, y, w, h` (device pixels, from the top-left) is returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetSpec {
    pub page_w: u32,
    pub page_h: u32,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl SnippetSpec {
    /// The same checks as a tile's.
    pub(crate) fn validate(&self) -> Result<(), EngineError> {
        if self.w == 0 || self.h == 0 || self.page_w == 0 || self.page_h == 0 {
            return Err(EngineError::InvalidSpec("empty size"));
        }
        if self.w > MAX_TILE_SIDE || self.h > MAX_TILE_SIDE {
            return Err(EngineError::InvalidSpec("tile too large"));
        }
        if self.page_w > MAX_PAGE_SIDE || self.page_h > MAX_PAGE_SIDE {
            return Err(EngineError::InvalidSpec("page too large"));
        }
        if self.x >= self.page_w || self.y >= self.page_h {
            return Err(EngineError::InvalidSpec("tile outside page"));
        }
        Ok(())
    }
}

/// A rendered snippet: tightly packed RGBA, `w * h * 4` bytes, with straight
/// (not premultiplied) alpha. Where nothing is drawn, alpha is 0.
#[derive(Debug)]
pub struct Snippet {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    /// Time spent loading and drawing the snippet.
    pub render_us: u64,
    /// Time from submit until the render thread picked the job up.
    pub queued_us: u64,
}

/// An affine map: `fx = a x + c y + e`, `fy = b x + d y + f`.
pub type Affine = [f32; 6];

/// The affine map that sends (0, 0), (1, 0) and (0, 1) to `o`, `x1` and `y1`.
pub fn affine_from(o: [f32; 2], x1: [f32; 2], y1: [f32; 2]) -> Affine {
    [x1[0] - o[0], x1[1] - o[1], y1[0] - o[0], y1[1] - o[1], o[0], o[1]]
}

pub fn apply(a: &Affine, p: [f32; 2]) -> [f32; 2] {
    [a[0] * p[0] + a[2] * p[1] + a[4], a[1] * p[0] + a[3] * p[1] + a[5]]
}

/// Slack in device pixels for float error, so an edge on a whole pixel
/// stays on it. An f32 affine built from page fractions is off by up to
/// about 0.06 px on a 1600 px page; the crop's padding covers the rest.
const EPS: f32 = 0.1;

/// The device-pixel crop of user-space `area` on a page of `page_w` x `page_h` px, grown by `pad` px, clamped to the page and to MAX_TILE_SIDE; None when empty.
pub fn crop(a: &Affine, area: [f32; 4], page_w: u32, page_h: u32, pad: u32) -> Option<SnippetSpec> {
    let [x0, y0, x1, y1] = area;
    if !(x1 > x0 && y1 > y0) || page_w == 0 || page_h == 0 {
        return None;
    }
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in [[x0, y0], [x1, y0], [x0, y1], [x1, y1]] {
        let f = apply(a, p);
        let d = [f[0] * page_w as f32, f[1] * page_h as f32];
        for i in 0..2 {
            lo[i] = lo[i].min(d[i]);
            hi[i] = hi[i].max(d[i]);
        }
    }
    if !(lo.iter().chain(&hi).all(|v| v.is_finite())) {
        return None;
    }
    let pad = pad as f32;
    let left = ((lo[0] + EPS).floor() - pad).max(0.0);
    let top = ((lo[1] + EPS).floor() - pad).max(0.0);
    let right = ((hi[0] - EPS).ceil() + pad).min(page_w as f32);
    let bottom = ((hi[1] - EPS).ceil() + pad).min(page_h as f32);
    if right <= left || bottom <= top {
        return None;
    }
    let (x, y) = (left as u32, top as u32);
    let w = (right as u32 - x).min(MAX_TILE_SIDE);
    let h = (bottom as u32 - y).min(MAX_TILE_SIDE);
    Some(SnippetSpec { page_w, page_h, x, y, w, h })
}

/// Snippets are drawn at most this many device pixels per point: at higher
/// zoom the view stretches them (a 400% view would otherwise send tens of
/// megabytes per key).
pub const MAX_SNIPPET_SCALE: f32 = 3.0;

/// [`crop`] on the page drawn no finer than [`MAX_SNIPPET_SCALE`] and small
/// enough that the crop fits in MAX_TILE_SIDE. The page may be drawn smaller
/// than `page_w` x `page_h`; the spec's `page_w` and `page_h` say how large.
pub fn crop_fit(a: &Affine, area: [f32; 4], page_w: u32, page_h: u32, pad: u32) -> Option<SnippetSpec> {
    let [x0, y0, x1, y1] = area;
    if !(x1 > x0 && y1 > y0) || page_w == 0 || page_h == 0 {
        return None;
    }
    let (pw, ph) = (page_w as f32, page_h as f32);
    // Device pixels per point along user x and user y.
    let scale = (a[0] * pw).hypot(a[1] * ph).max((a[2] * pw).hypot(a[3] * ph));
    let mut k: f32 = 1.0;
    if scale.is_finite() && scale > MAX_SNIPPET_SCALE {
        k = MAX_SNIPPET_SCALE / scale;
    }
    // The area's extent on the page, as fractions clamped to it.
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in [[x0, y0], [x1, y0], [x0, y1], [x1, y1]] {
        let f = apply(a, p);
        for i in 0..2 {
            lo[i] = lo[i].min(f[i].clamp(0.0, 1.0));
            hi[i] = hi[i].max(f[i].clamp(0.0, 1.0));
        }
    }
    let ext = ((hi[0] - lo[0]) * pw).max((hi[1] - lo[1]) * ph);
    // Room for the padding and the rounding out to whole pixels.
    let room = MAX_TILE_SIDE as f32 - 2.0 * pad as f32 - 4.0;
    if ext.is_finite() && ext * k > room && room > 0.0 {
        k = room / ext;
    }
    let side = |v: f32| ((v * k).round() as u32).clamp(1, MAX_PAGE_SIDE);
    crop(a, area, side(pw), side(ph), pad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_follows_the_affine() {
        // 600 x 800 pt at 1200 x 1600 px; user space up, fractions down.
        let id = affine_from([0.0, 1.0], [1.0 / 600.0, 1.0], [0.0, 1.0 - 1.0 / 800.0]);
        let area = [100.0, 700.0, 200.0, 750.0];
        assert_eq!(
            crop(&id, area, 1200, 1600, 0),
            Some(SnippetSpec { page_w: 1200, page_h: 1600, x: 200, y: 100, w: 200, h: 100 })
        );
        assert_eq!(
            crop(&id, area, 1200, 1600, 4),
            Some(SnippetSpec { page_w: 1200, page_h: 1600, x: 196, y: 96, w: 208, h: 108 })
        );

        // /Rotate 90: shown 800 x 600 pt, at 1600 x 1200 px; x goes down, y goes right.
        let r90 = affine_from([0.0, 0.0], [0.0, 1.0 / 600.0], [1.0 / 800.0, 0.0]);
        assert_eq!(
            crop(&r90, area, 1600, 1200, 0),
            Some(SnippetSpec { page_w: 1600, page_h: 1200, x: 1400, y: 200, w: 100, h: 200 })
        );

        // Outside the page: clamped to it.
        assert_eq!(
            crop(&id, [-50.0, -50.0, 100.0, 100.0], 1200, 1600, 0),
            Some(SnippetSpec { page_w: 1200, page_h: 1600, x: 0, y: 1400, w: 200, h: 200 })
        );
        assert_eq!(crop(&id, [700.0, 0.0, 800.0, 100.0], 1200, 1600, 0), None);
        // Larger than a tile: clamped to MAX_TILE_SIDE.
        let big = crop(&id, [0.0, 0.0, 600.0, 800.0], 12000, 16000, 0).unwrap();
        assert_eq!((big.w, big.h), (MAX_TILE_SIDE, MAX_TILE_SIDE));
        assert_eq!(apply(&r90, [600.0, 800.0]), [1.0, 1.0]);
    }

    #[test]
    fn crop_fit_caps_the_scale_and_the_side() {
        let id = affine_from([0.0, 1.0], [1.0 / 600.0, 1.0], [0.0, 1.0 - 1.0 / 800.0]);
        let area = [100.0, 700.0, 200.0, 750.0];
        // 2 px/pt: as `crop`.
        assert_eq!(crop_fit(&id, area, 1200, 1600, 2), crop(&id, area, 1200, 1600, 2));
        // 8 px/pt: drawn at 3 px/pt, on a page of 1800 x 2400.
        let s = crop_fit(&id, area, 4800, 6400, 2).unwrap();
        assert_eq!((s.page_w, s.page_h), (1800, 2400));
        assert_eq!((s.x, s.y, s.w, s.h), (298, 148, 304, 154));
        // A full-width block at 8 px/pt fits, and covers the same fractions.
        let wide = [0.0, 0.0, 600.0, 800.0];
        let s = crop_fit(&id, wide, 4800, 6400, 2).unwrap();
        assert!(s.w <= MAX_TILE_SIDE && s.h <= MAX_TILE_SIDE, "{s:?}");
        assert_eq!((s.w, s.h), (s.page_w, s.page_h));
        // A large page at 3 px/pt still fits a tile.
        let big = affine_from([0.0, 1.0], [1.0 / 3000.0, 1.0], [0.0, 1.0 - 1.0 / 3000.0]);
        let s = crop_fit(&big, [0.0, 0.0, 3000.0, 3000.0], 9000, 9000, 2).unwrap();
        assert!(s.w <= MAX_TILE_SIDE && s.h <= MAX_TILE_SIDE, "{s:?}");
        assert_eq!(crop_fit(&id, [100.0, 700.0, 100.0, 750.0], 1200, 1600, 2), None);
    }

    #[test]
    fn an_empty_area_has_no_crop() {
        let id = affine_from([0.0, 1.0], [1.0 / 600.0, 1.0], [0.0, 1.0 - 1.0 / 800.0]);
        assert_eq!(crop(&id, [100.0, 700.0, 100.0, 750.0], 1200, 1600, 4), None);
        assert_eq!(crop(&id, [100.0, 700.0, 200.0, 700.0], 1200, 1600, 4), None);
    }
}
