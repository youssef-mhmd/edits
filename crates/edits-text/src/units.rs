//! Cutting text into pieces that fall back together: grapheme clusters, and
//! whole words in scripts whose letters join.

use std::ops::Range;

use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

/// The script of `c`.
pub fn script_of(c: char) -> Script {
    c.script()
}

/// A character that draws nothing and that fonts need not have: zero-width
/// spaces and joiners, direction marks, invisible operators, variation
/// selectors, the byte order mark, the soft hyphen, the grapheme joiner and
/// the Arabic letter mark.
pub fn ignorable(c: char) -> bool {
    matches!(c as u32,
        0x00AD | 0x034F | 0x061C | 0x200B..=0x200F | 0x2060..=0x2064 | 0xFE00..=0xFE0F | 0xFEFF)
}

/// True for scripts whose letters change shape with their neighbours, so a
/// word must stay in one font.
pub fn joins(c: char) -> bool {
    matches!(
        script_of(c),
        Script::Arabic
            | Script::Syriac
            | Script::Nko
            | Script::Mongolian
            | Script::Mandaic
            | Script::Devanagari
            | Script::Bengali
            | Script::Gurmukhi
            | Script::Gujarati
            | Script::Oriya
            | Script::Tamil
            | Script::Telugu
            | Script::Kannada
            | Script::Malayalam
            | Script::Sinhala
    )
}

/// Extended grapheme clusters of `text` as contiguous byte ranges.
pub fn clusters(text: &str) -> Vec<Range<usize>> {
    text.grapheme_indices(true).map(|(i, g)| i..i + g.len()).collect()
}

fn blank(s: &str) -> bool {
    s.chars().all(char::is_whitespace)
}

/// The fallback units of `text`: each whitespace cluster alone, each
/// whitespace-delimited word with a joining character whole, every other
/// cluster alone.
pub fn units(text: &str) -> Vec<Range<usize>> {
    let cs = clusters(text);
    let mut out = Vec::with_capacity(cs.len());
    let mut i = 0;
    while i < cs.len() {
        if blank(&text[cs[i].clone()]) {
            out.push(cs[i].clone());
            i += 1;
            continue;
        }
        let mut j = i;
        while j < cs.len() && !blank(&text[cs[j].clone()]) {
            j += 1;
        }
        let word = cs[i].start..cs[j - 1].end;
        if text[word.clone()].chars().any(joins) {
            out.push(word);
        } else {
            out.extend(cs[i..j].iter().cloned());
        }
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clusters_keep_marks_with_their_letter() {
        assert_eq!(clusters("e\u{301}x"), vec![0..3, 3..4]);
    }

    #[test]
    fn joining_words_are_one_unit_other_letters_one_each() {
        assert_eq!(units("ab \u{633}\u{644}\u{627}\u{645}"), vec![0..1, 1..2, 2..3, 3..11]);
    }

    #[test]
    fn devanagari_conjuncts_stay_whole() {
        assert_eq!(units("\u{915}\u{94D}\u{937}").len(), 1);
    }
}
