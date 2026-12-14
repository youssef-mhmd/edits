//! Compares two PDFs word by word.
//!
//! Words come from edits' own page text (reading order rebuilt by
//! `edits_core`'s reader, so Arabic and mixed lines give real words in
//! logical order), each with the union of its characters' boxes in page
//! fractions from the top-left. The diff is PdfCraft's (`pdfcraft-compare`):
//! Myers over the words, grouped into inserted, deleted and replaced changes.

use edits_core::PageText;
pub use pdfcraft_compare::Kind;
use pdfcraft_compare::Side;
use pdfcraft_compare::Word;

/// Tatweel only stretches a letter: it never makes another word.
const TATWEEL: char = '\u{0640}';

/// One page to compare: its text (boxes in page fractions from the
/// top-left) and its size in points.
#[derive(Clone)]
pub struct Page {
    pub text: PageText,
    pub width: f32,
    pub height: f32,
}

/// A box on a page (0-based), in page fractions [left, top, right, bottom].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectOn {
    pub page: usize,
    pub rect: [f32; 4],
}

/// One side of a change: its words, the pages it runs over, and its boxes
/// (merged per line), each on its own page.
#[derive(Clone, Debug)]
pub struct SideRects {
    pub text: String,
    pub page: usize,
    pub last_page: usize,
    pub rects: Vec<RectOn>,
    /// For a side with no words: the box of the word beside where they would be.
    pub near: Option<RectOn>,
    /// `near` is the word before them (the change is at the end), not the word after.
    pub near_before: bool,
}

#[derive(Clone, Debug)]
pub struct Diff {
    pub kind: Kind,
    pub old: SideRects,
    pub new: SideRects,
}

/// The changes from old to new, and the pages with no words (0-based).
pub struct Report {
    pub changes: Vec<Diff>,
    pub inserted: usize,
    pub deleted: usize,
    pub replaced: usize,
    pub old_words: usize,
    pub new_words: usize,
    pub no_text_old: Vec<usize>,
    pub no_text_new: Vec<usize>,
}

/// `pdfcraft-compare` merges a change's boxes per line with thresholds in
/// points, and its boxes carry no page. So words go to it in points, each
/// page moved this far down: boxes of two pages never merge, and the page
/// comes back from where a box is.
const PAGE_STRIDE: f64 = 1.0e6;

/// The words of one page (0-based), with tatweel removed.
pub fn words(page: usize, text: &PageText) -> Vec<Word> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut rect: Option<[f64; 4]> = None;
    let mut flush = |cur: &mut String, rect: &mut Option<[f64; 4]>| {
        if !cur.is_empty() {
            out.push(Word { text: std::mem::take(cur), page, rect: rect.take().unwrap_or([0.0; 4]) });
        }
        *rect = None;
    };
    for (i, c) in text.text.chars().enumerate() {
        if c.is_whitespace() {
            flush(&mut cur, &mut rect);
            continue;
        }
        if c == TATWEEL {
            continue;
        }
        cur.push(c);
        let b = text.boxes.get(i * 4..i * 4 + 4).map(|b| [b[0] as f64, b[1] as f64, b[2] as f64, b[3] as f64]);
        if let Some(b) = b.filter(|b| b.iter().any(|v| *v != 0.0)) {
            rect = Some(match rect {
                None => b,
                Some(r) => [r[0].min(b[0]), r[1].min(b[1]), r[2].max(b[2]), r[3].max(b[3])],
            });
        }
    }
    flush(&mut cur, &mut rect);
    out
}

/// The words of `pages`, in points, each page moved down by `PAGE_STRIDE`,
/// and the pages with none.
fn placed(pages: &[Page]) -> (Vec<Word>, Vec<usize>) {
    let mut all = Vec::new();
    let mut empty = Vec::new();
    for (p, pg) in pages.iter().enumerate() {
        let (w, h, dy) = (pg.width as f64, pg.height as f64, p as f64 * PAGE_STRIDE);
        let ws = words(p, &pg.text);
        if ws.is_empty() {
            empty.push(p);
        }
        all.extend(ws.into_iter().map(|mut x| {
            let r = x.rect;
            x.rect = [r[0] * w, r[1] * h + dy, r[2] * w, r[3] * h + dy];
            x
        }));
    }
    (all, empty)
}

/// A box from `placed` back on its page, in fractions.
fn unplaced(pages: &[Page], r: [f64; 4]) -> RectOn {
    let page = ((r[1] / PAGE_STRIDE).floor().max(0.0) as usize).min(pages.len().saturating_sub(1));
    let (w, h) = pages.get(page).map_or((1.0, 1.0), |p| (p.width.max(1.0) as f64, p.height.max(1.0) as f64));
    let dy = page as f64 * PAGE_STRIDE;
    RectOn { page, rect: [r[0] / w, (r[1] - dy) / h, r[2] / w, (r[3] - dy) / h].map(|v| v as f32) }
}

/// Whether `other` (the other side of a change) holds the last of `words`:
/// then nothing follows the change, and its empty side's neighbour is the
/// word before it.
fn reaches_end(other: &Side, words: &[Word]) -> bool {
    let (Some(r), Some(w)) = (other.rects.last(), words.last()) else { return false };
    let w = w.rect;
    r[0] <= w[0] + 0.01 && r[1] <= w[1] + 0.01 && r[2] >= w[2] - 0.01 && r[3] >= w[3] - 0.01
}

fn side_of(pages: &[Page], s: &Side, other: &Side, other_words: &[Word]) -> SideRects {
    SideRects {
        near_before: s.rects.is_empty() && s.near.is_some() && reaches_end(other, other_words),
        text: s.text.clone(),
        page: s.page,
        last_page: s.last_page,
        rects: s.rects.iter().map(|r| unplaced(pages, *r)).collect(),
        near: s.near.map(|r| unplaced(pages, r)),
    }
}

/// Compares the pages of an older and a newer document.
pub fn compare_pages(old: &[Page], new: &[Page]) -> Report {
    let (a, no_text_old) = placed(old);
    let (b, no_text_new) = placed(new);
    let c = pdfcraft_compare::compare(&a, &b);
    Report {
        inserted: c.count(Kind::Inserted),
        deleted: c.count(Kind::Deleted),
        replaced: c.count(Kind::Replaced),
        old_words: c.old_words,
        new_words: c.new_words,
        changes: c
            .changes
            .iter()
            .map(|ch| Diff {
                kind: ch.kind,
                old: side_of(old, &ch.old, &ch.new, &b),
                new: side_of(new, &ch.new, &ch.old, &a),
            })
            .collect(),
        no_text_old,
        no_text_new,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use edits_core::PageText;

    /// Page text whose character `i` has the box [i·0.01, 0.1, i·0.01 + 0.009, 0.12].
    fn pt(s: &str) -> PageText {
        let mut boxes = Vec::new();
        for i in 0..s.chars().count() {
            let x = i as f32 * 0.01;
            boxes.extend([x, 0.1, x + 0.009, 0.12]);
        }
        PageText { text: s.to_string(), boxes }
    }

    /// A 600 × 800 pt page of `s`.
    fn pg(s: &str) -> Page {
        Page { text: pt(s), width: 600.0, height: 800.0 }
    }

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
    }

    #[test]
    fn words_have_the_union_of_their_letters() {
        let w = words(0, &pt("ab cd"));
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].text, "ab");
        assert_eq!(w[0].page, 0);
        let want = [0.0, 0.1, 0.019, 0.12];
        for (g, e) in w[0].rect.iter().zip(want) {
            assert!((g - e).abs() < 1e-6, "{:?}", w[0].rect);
        }
    }

    #[test]
    fn tatweel_does_not_count() {
        let r = compare_pages(&[pg("السـلام عليكم")], &[pg("السلام عليكم")]);
        assert!(r.changes.is_empty());
    }

    #[test]
    fn one_word_replaced() {
        let r = compare_pages(&[pg("the quick fox")], &[pg("the slow fox")]);
        let c = &r.changes;
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].kind, Kind::Replaced);
        assert_eq!(c[0].old.text, "quick");
        assert_eq!(c[0].new.text, "slow");
    }

    #[test]
    fn arabic_word_inserted() {
        let r = compare_pages(&[pg("راجعت اللجنة التقرير")], &[pg("راجعت اللجنة التقرير السنوي")]);
        let c = &r.changes;
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].kind, Kind::Inserted);
        assert_eq!(c[0].new.text, "السنوي");
    }

    #[test]
    fn pages_without_text_are_named() {
        let r = compare_pages(&[pg("a b"), pg("")], &[pg("a b"), pg("c")]);
        assert_eq!(r.no_text_old, vec![1]);
        assert!(r.no_text_new.is_empty());
        let c = &r.changes;
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].kind, Kind::Inserted);
        assert_eq!(c[0].new.page, 1);
    }

    #[test]
    fn a_removal_at_the_end_is_placed_after_the_last_word() {
        let r = compare_pages(&[pg("a b c d")], &[pg("a b")]);
        assert_eq!(r.changes.len(), 1);
        let n = &r.changes[0].new;
        assert!(n.rects.is_empty());
        assert!(n.near_before, "the word beside it is before it");
        // In the middle, the neighbour is the word after.
        let r = compare_pages(&[pg("a b c d")], &[pg("a d")]);
        assert!(!r.changes[0].new.near_before);
        // At the start too.
        let r = compare_pages(&[pg("a b c d")], &[pg("c d")]);
        assert!(!r.changes[0].new.near_before);
        // An insertion at the end, seen from the old file.
        let r = compare_pages(&[pg("a b")], &[pg("a b c")]);
        assert!(r.changes[0].old.near_before);
    }

    #[test]
    fn a_change_across_a_page_break_keeps_each_box_on_its_page() {
        // "b c" on page 1 and "d" on page 2 replaced: one change, boxes on both pages.
        let r = compare_pages(&[pg("a b c"), pg("d e")], &[pg("a X Y"), pg("Z e")]);
        assert_eq!(r.changes.len(), 1);
        let n = &r.changes[0].new;
        assert_eq!((n.page, n.last_page), (0, 1));
        let pages: Vec<usize> = n.rects.iter().map(|x| x.page).collect();
        assert_eq!(pages, vec![0, 1]);
        assert!(close(n.rects[0].rect, [0.02, 0.1, 0.049, 0.12]), "{:?}", n.rects[0].rect);
        assert!(close(n.rects[1].rect, [0.0, 0.1, 0.009, 0.12]), "{:?}", n.rects[1].rect);
    }

    #[test]
    fn words_on_two_lines_give_two_boxes() {
        // Two lines, 0.4 of the page apart: never one box.
        let mut two = pt("a b c d");
        for k in 4..7 {
            two.boxes[k * 4 + 1] = 0.5;
            two.boxes[k * 4 + 3] = 0.52;
        }
        let old = Page { text: two.clone(), width: 600.0, height: 800.0 };
        let mut t = two;
        t.text = "w x y z".into();
        let new = Page { text: t, width: 600.0, height: 800.0 };
        let r = compare_pages(&[old], &[new]);
        assert_eq!(r.changes.len(), 1);
        assert_eq!(r.changes[0].new.rects.len(), 2, "{:?}", r.changes[0].new.rects);
    }

    /// 89 pages of 400 words each, nothing in common: must finish.
    #[test]
    #[cfg_attr(debug_assertions, ignore = "timed: run in release")]
    fn unrelated_documents_finish() {
        let page = |side: &str, p: usize| -> Page {
            pg(&(0..400).map(|i| format!("{side}{p}w{i}")).collect::<Vec<_>>().join(" "))
        };
        let old: Vec<Page> = (0..89).map(|p| page("a", p)).collect();
        let new: Vec<Page> = (0..89).map(|p| page("b", p)).collect();
        let t = std::time::Instant::now();
        let r = compare_pages(&old, &new);
        let secs = t.elapsed().as_secs_f64();
        assert!(secs < 10.0, "took {secs:.1} s");
        assert!(!r.changes.is_empty());
    }

    /// 89 pages where every other word differs: the diff's hardest case.
    #[test]
    #[cfg_attr(debug_assertions, ignore = "timed: run in release")]
    fn interleaved_differences_finish() {
        let page = |side: &str, p: usize| -> Page {
            let w: Vec<String> =
                (0..400).map(|i| if i % 2 == 0 { format!("p{p}w{i}") } else { format!("{side}{p}w{i}") }).collect();
            pg(&w.join(" "))
        };
        let old: Vec<Page> = (0..89).map(|p| page("a", p)).collect();
        let new: Vec<Page> = (0..89).map(|p| page("b", p)).collect();
        let t = std::time::Instant::now();
        let r = compare_pages(&old, &new);
        let secs = t.elapsed().as_secs_f64();
        assert!(secs < 10.0, "took {secs:.1} s");
        assert!(r.changes.len() > 1000);
    }
}
