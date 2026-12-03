//! Paragraph grouping the reader changed: a block split at a line, or two
//! blocks joined. Kept per page slot (`PageSlot::groups`) and applied to
//! the layout wherever a page's paragraphs are read.

use serde::{Deserialize, Serialize};

use super::read::key;
use crate::content::PageContent;
use crate::content::layout::{Layout, Paragraph, paragraph};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroupOverride {
    /// The line whose first glyph is this key starts a new block.
    Split { line: [u32; 3] },
    /// The block starting with `lower` joins the block ending with `upper`.
    Join { upper: [u32; 3], lower: [u32; 3] },
}

/// The key of line `i`'s first glyph.
pub(crate) fn line_key(c: &PageContent, lay: &Layout, i: usize) -> Option<[u32; 3]> {
    lay.lines.get(i)?.glyphs.first().and_then(|g| key(c, g))
}

/// The line whose first glyph has this key.
pub(crate) fn line_of(c: &PageContent, lay: &Layout, k: [u32; 3]) -> Option<usize> {
    (0..lay.lines.len()).find(|&i| line_key(c, lay, i) == Some(k))
}

/// Applies the overrides in order. One whose lines are not on the page, or
/// no longer at a block's edge, changes nothing.
pub(crate) fn apply(c: &PageContent, lay: &mut Layout, ov: &[GroupOverride]) {
    for o in ov {
        match *o {
            GroupOverride::Split { line } => {
                let Some(l) = line_of(c, lay, line) else { continue };
                let Some((p, at)) = lay
                    .paragraphs
                    .iter()
                    .enumerate()
                    .find_map(|(p, para)| para.lines.iter().position(|&x| x == l).map(|at| (p, at)))
                else {
                    continue;
                };
                if at == 0 {
                    continue;
                }
                let old = lay.paragraphs[p].clone();
                let upper = Paragraph {
                    unsure: old.unsure.iter().copied().filter(|&u| u < at).collect(),
                    ..paragraph(&lay.lines, old.lines[..at].to_vec())
                };
                let lower = Paragraph {
                    unsure: old.unsure.iter().filter(|&&u| u > at).map(|&u| u - at).collect(),
                    ..paragraph(&lay.lines, old.lines[at..].to_vec())
                };
                lay.paragraphs[p] = upper;
                lay.paragraphs.insert(p + 1, lower);
            }
            GroupOverride::Join { upper, lower } => {
                let (Some(u), Some(l)) = (line_of(c, lay, upper), line_of(c, lay, lower)) else { continue };
                let a = lay.paragraphs.iter().position(|p| p.lines.last() == Some(&u));
                let b = lay.paragraphs.iter().position(|p| p.lines.first() == Some(&l));
                let (Some(a), Some(b)) = (a, b) else { continue };
                if a == b {
                    continue;
                }
                let (pa, pb) = (lay.paragraphs[a].clone(), lay.paragraphs[b].clone());
                let n = pa.lines.len();
                let mut ids = pa.lines.clone();
                ids.extend(&pb.lines);
                let mut unsure = pa.unsure.clone();
                unsure.extend(pb.unsure.iter().map(|u| u + n));
                lay.paragraphs[a] = Paragraph { unsure, ..paragraph(&lay.lines, ids) };
                lay.paragraphs.remove(b);
            }
        }
    }
}

/// True if line `lower` is the next line below line `upper`: the same
/// direction, overlapping along the baseline, and no other line between
/// them where they overlap.
pub(crate) fn can_join(lay: &Layout, upper: usize, lower: usize) -> bool {
    let (Some(u), Some(l)) = (lay.lines.get(upper), lay.lines.get(lower)) else { return false };
    if u.dir[0] * l.dir[0] + u.dir[1] * l.dir[1] < 0.999 || l.baseline >= u.baseline {
        return false;
    }
    let (from, to) = (u.start.max(l.start), u.end.min(l.end));
    if to <= from {
        return false;
    }
    !lay.lines.iter().enumerate().any(|(i, m)| {
        i != upper
            && i != lower
            && m.baseline < u.baseline
            && m.baseline > l.baseline
            && m.start.max(from) < m.end.min(to)
    })
}
