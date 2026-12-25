//! What a line of a scanned page looks like, for correcting recognised text
//! (M8): the paper's and the ink's colours, and where the letters are (the
//! recognised box is only roughly the line). The line is covered with the
//! paper's colour and written again in the ink's, on its baseline, as tall
//! as it was.

use serde::Serialize;

use crate::{DocId, Engine, EngineError, PageSize, RenderSpec};

/// A scanned line as rendered. Places are in user space.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct LineLook {
    /// Colours, 0 to 1.
    pub paper: [f32; 3],
    pub ink: [f32; 3],
    /// Where the ink is: left, bottom, right, top.
    pub ink_box: [f32; 4],
    /// The baseline (the row with the most ink: Arabic letters join on it).
    pub baseline: f32,
    /// How far the tall letters (alef, lam) reach above the baseline.
    pub tall: f32,
}

/// The line in `bbox` (user space: left, bottom, right, top) on `page`,
/// rendered with about 40 pixels for its height and measured.
pub fn look(engine: &Engine, doc: DocId, page: u32, size: PageSize, bbox: [f32; 4]) -> Result<LineLook, EngineError> {
    let h_pt = (bbox[3] - bbox[1]).abs().max(1.0);
    let m = 0.6 * h_pt;
    let map = engine.page_map(doc, page)?;
    let outer = map.rect_to_frac([bbox[0] - m, bbox[1] - m, bbox[2] + m, bbox[3] + m]);
    let inner = map.rect_to_frac(bbox);
    let scale = (40.0 / h_pt).clamp(0.5, 8.0);
    let (pw, ph) = ((size.w * scale).round().max(1.0) as u32, (size.h * scale).round().max(1.0) as u32);
    let px = |v: f32, side: u32| (v.clamp(0.0, 1.0) * side as f32) as u32;
    let (x0, x1) = (px(outer[0], pw), px(outer[2], pw));
    let (y0, y1) = (px(outer[1], ph), px(outer[3], ph));
    let (w, h) = ((x1 - x0).clamp(1, crate::MAX_TILE_SIDE), (y1 - y0).clamp(1, crate::MAX_TILE_SIDE));
    let tile = engine.render(RenderSpec { doc, page, page_w: pw, page_h: ph, x: x0, y: y0, w, h, rotation: 0 }, 0)?;
    let ix0 = px(inner[0], pw).saturating_sub(x0).min(tile.w);
    let ix1 = px(inner[2], pw).saturating_sub(x0).min(tile.w);
    let iy0 = px(inner[1], ph).saturating_sub(y0).min(tile.h);
    let iy1 = px(inner[3], ph).saturating_sub(y0).min(tile.h);
    let at = |x: u32, y: u32| {
        let i = ((y * tile.w + x) * 4) as usize;
        tile.rgba.get(i..i + 3).map(|p| [p[0], p[1], p[2]]).unwrap_or([255; 3])
    };
    let lum = |c: [u8; 3]| (c[0] as u32 * 3 + c[1] as u32 * 6 + c[2] as u32) / 10;
    // The paper: each channel's middle value around the line.
    let mut ring: Vec<[u8; 3]> = Vec::new();
    for y in 0..tile.h {
        for x in 0..tile.w {
            if !(x >= ix0 && x < ix1 && y >= iy0 && y < iy1) {
                ring.push(at(x, y));
            }
        }
    }
    let mid = |k: usize| {
        let mut ch: Vec<u8> = ring.iter().map(|c| c[k]).collect();
        ch.sort_unstable();
        ch.get(ch.len() / 2).copied().unwrap_or(255)
    };
    let paper = [mid(0), mid(1), mid(2)];
    // The ink: the darkest pixels inside the line.
    let mut inside: Vec<[u8; 3]> = Vec::new();
    for y in iy0..iy1 {
        for x in ix0..ix1 {
            inside.push(at(x, y));
        }
    }
    inside.sort_by_key(|c| lum(*c));
    let n = (inside.len() / 50).max(1).min(inside.len().max(1));
    let ink = if inside.is_empty() {
        [0; 3]
    } else {
        let s = inside[..n].iter().fold([0u32; 3], |a, c| [a[0] + c[0] as u32, a[1] + c[1] as u32, a[2] + c[2] as u32]);
        [(s[0] / n as u32) as u8, (s[1] / n as u32) as u8, (s[2] / n as u32) as u8]
    };
    // Dark: nearer the ink than the paper.
    let cut = (lum(paper) + lum(ink)) / 2;
    let mut rows = vec![0u32; tile.h as usize];
    let mut any = false;
    for y in iy0..iy1 {
        for x in ix0..ix1 {
            if lum(at(x, y)) < cut {
                rows[y as usize] += 1;
                any = true;
            }
        }
    }
    let to_user = |x: u32, y: u32| [(x0 + x) as f32 / pw as f32, (y0 + y) as f32 / ph as f32];
    let colour = |c: [u8; 3]| c.map(|v| v as f32 / 255.0);
    if !any {
        // No ink: the box as it is.
        return Ok(LineLook {
            paper: colour(paper),
            ink: colour(ink),
            ink_box: bbox,
            baseline: bbox[1] + 0.28 * h_pt,
            tall: 0.6 * h_pt,
        });
    }
    let base_row = (0..rows.len()).max_by_key(|&y| rows[y]).unwrap_or(0) as u32;
    // The line's own band of rows: from the baseline up and down to the
    // first gap of two empty rows (a recognised box often takes in the
    // tops and tails of the lines next to it).
    let empty = |y: u32| rows.get(y as usize).is_none_or(|&n| n == 0);
    let mut top = base_row;
    while top > iy0 && !(empty(top - 1) && (top < 2 || empty(top - 2))) {
        top -= 1;
    }
    let mut bottom = base_row + 1;
    while bottom < iy1 && !(empty(bottom) && empty(bottom + 1)) {
        bottom += 1;
    }
    let (mut left, mut right) = (u32::MAX, 0);
    for y in top..bottom {
        for x in ix0..ix1 {
            if lum(at(x, y)) < cut {
                left = left.min(x);
                right = right.max(x + 1);
            }
        }
    }
    if left == u32::MAX {
        (left, right) = (ix0, ix1);
    }
    // The tall letters' top: dark pixels above the baseline, all but the
    // highest few (dots and hamzas).
    let mut above: Vec<u32> = Vec::new();
    for y in top..base_row.min(iy1) {
        for x in ix0..ix1 {
            if lum(at(x, y)) < cut {
                above.push(base_row - y);
            }
        }
    }
    above.sort_unstable();
    let tall_px = above.get(above.len() * 95 / 100).copied().unwrap_or(base_row.saturating_sub(top));
    let u0 = map.to_user(to_user(left, bottom));
    let u1 = map.to_user(to_user(right, top));
    let u2 = map.to_user(to_user(left, base_row));
    let u3 = map.to_user(to_user(left, base_row.saturating_sub(tall_px)));
    Ok(LineLook {
        paper: colour(paper),
        ink: colour(ink),
        ink_box: [u0[0].min(u1[0]), u0[1].min(u1[1]), u0[0].max(u1[0]), u0[1].max(u1[1])],
        baseline: u2[1],
        tall: (u3[1] - u2[1]).abs(),
    })
}
