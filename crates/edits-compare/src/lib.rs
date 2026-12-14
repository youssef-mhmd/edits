//! Compares two PDFs word by word.
//!
//! Words come from edits' own page text (reading order rebuilt by
//! `edits_core`'s reader, so Arabic and mixed lines give real words in
//! logical order), each with the union of its characters' boxes in page
//! fractions from the top-left. The diff is PdfCraft's (`pdfcraft-compare`):
//! Myers over the words, grouped into inserted, deleted and replaced changes.

use edits_core::PageText;
use pdfcraft_compare::Word;
pub use pdfcraft_compare::{Change, Comparison, Kind, Side};

/// Tatweel only stretches a letter: it never makes another word.
const TATWEEL: char = '\u{0640}';

/// A comparison and the pages with no words on either side (0-based).
pub struct Report {
    pub comparison: Comparison,
    pub no_text_old: Vec<usize>,
    pub no_text_new: Vec<usize>,
}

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

/// Compares the pages of an older and a newer document.
pub fn compare_pages(old: &[PageText], new: &[PageText]) -> Report {
    let side = |pages: &[PageText]| -> (Vec<Word>, Vec<usize>) {
        let mut all = Vec::new();
        let mut empty = Vec::new();
        for (p, t) in pages.iter().enumerate() {
            let w = words(p, t);
            if w.is_empty() {
                empty.push(p);
            }
            all.extend(w);
        }
        (all, empty)
    };
    let (a, no_text_old) = side(old);
    let (b, no_text_new) = side(new);
    let comparison = pdfcraft_compare::compare(&a, &b);
    Report { comparison, no_text_old, no_text_new }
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
        let r = compare_pages(&[pt("السـلام عليكم")], &[pt("السلام عليكم")]);
        assert!(r.comparison.identical());
    }

    #[test]
    fn one_word_replaced() {
        let r = compare_pages(&[pt("the quick fox")], &[pt("the slow fox")]);
        let c = &r.comparison.changes;
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].kind, Kind::Replaced);
        assert_eq!(c[0].old.text, "quick");
        assert_eq!(c[0].new.text, "slow");
    }

    #[test]
    fn arabic_word_inserted() {
        let r = compare_pages(&[pt("راجعت اللجنة التقرير")], &[pt("راجعت اللجنة التقرير السنوي")]);
        let c = &r.comparison.changes;
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].kind, Kind::Inserted);
        assert_eq!(c[0].new.text, "السنوي");
    }

    #[test]
    fn pages_without_text_are_named() {
        let r = compare_pages(&[pt("a b"), pt("")], &[pt("a b"), pt("c")]);
        assert_eq!(r.no_text_old, vec![1]);
        assert!(r.no_text_new.is_empty());
        let c = &r.comparison.changes;
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].kind, Kind::Inserted);
        assert_eq!(c[0].new.page, 1);
    }

    /// 89 pages of 400 words each, nothing in common: must finish.
    #[test]
    #[cfg_attr(debug_assertions, ignore = "timed: run in release")]
    fn unrelated_documents_finish() {
        let page = |side: &str, p: usize| -> PageText {
            pt(&(0..400).map(|i| format!("{side}{p}w{i}")).collect::<Vec<_>>().join(" "))
        };
        let old: Vec<PageText> = (0..89).map(|p| page("a", p)).collect();
        let new: Vec<PageText> = (0..89).map(|p| page("b", p)).collect();
        let t = std::time::Instant::now();
        let r = compare_pages(&old, &new);
        let secs = t.elapsed().as_secs_f64();
        assert!(secs < 10.0, "took {secs:.1} s");
        assert!(!r.comparison.changes.is_empty());
    }

    /// 89 pages where every other word differs: the diff's hardest case.
    #[test]
    #[cfg_attr(debug_assertions, ignore = "timed: run in release")]
    fn interleaved_differences_finish() {
        let page = |side: &str, p: usize| -> PageText {
            let w: Vec<String> =
                (0..400).map(|i| if i % 2 == 0 { format!("p{p}w{i}") } else { format!("{side}{p}w{i}") }).collect();
            pt(&w.join(" "))
        };
        let old: Vec<PageText> = (0..89).map(|p| page("a", p)).collect();
        let new: Vec<PageText> = (0..89).map(|p| page("b", p)).collect();
        let t = std::time::Instant::now();
        let r = compare_pages(&old, &new);
        let secs = t.elapsed().as_secs_f64();
        assert!(secs < 10.0, "took {secs:.1} s");
        assert!(r.comparison.changes.len() > 1000);
    }
}
