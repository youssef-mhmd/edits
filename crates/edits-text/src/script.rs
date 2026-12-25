//! Shared Unicode script, combining-mark, RTL, Arabic-letter, presentation-form
//! folding, and Bidi Rule L2 helpers.
//!
//! Single source of truth across `edits-text`, `edits-core`, `edits-edit`,
//! `edits-compare`, `edits-craft`, and `edits-bench`.

use unicode_bidi::{BidiInfo, Level};
use unicode_normalization::UnicodeNormalization;

/// Arabic tatweel (kashida): stretches a letter without breaking a word.
pub const TATWEEL: char = '\u{0640}';

/// Which combining-mark set to classify.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkSet {
    /// All supported nonspacing combining marks (Latin, Cyrillic, Hebrew,
    /// Arabic, Combining Diacritical Marks Supplement, Half Marks, plus
    /// Devanagari and Bengali nonspacing signs).
    All,
    /// Same as [`MarkSet::All`] without Indic nonspacing marks (used by
    /// `edits-core::reading` because PDFium spreads `/ActualText` evenly over
    /// its box so an Indic virama's slot does not match its ink).
    NoIndic,
}

const NO_INDIC_RANGES: &[(u32, u32)] = &[
    // Latin / General combining diacritical marks
    (0x0300, 0x036F),
    // Cyrillic combining marks
    (0x0483, 0x0489),
    // Hebrew points and cantillation marks
    (0x0591, 0x05BD),
    (0x05BF, 0x05BF),
    (0x05C1, 0x05C2),
    (0x05C4, 0x05C5),
    (0x05C7, 0x05C7),
    // Arabic marks (excluding U+06DD, U+06DE, U+06E5, U+06E6, U+06E9)
    (0x0610, 0x061A),
    (0x064B, 0x065F),
    (0x0670, 0x0670),
    (0x06D6, 0x06DC),
    (0x06DF, 0x06E4),
    (0x06E7, 0x06E8),
    (0x06EA, 0x06ED),
    (0x08D3, 0x08FF),
    // Combining Diacritical Marks Supplement
    (0x1DC0, 0x1DFF),
    // Combining Half Marks
    (0xFE20, 0xFE2F),
];

const ALL_RANGES: &[(u32, u32)] = &[
    (0x0300, 0x036F),
    (0x0483, 0x0489),
    (0x0591, 0x05BD),
    (0x05BF, 0x05BF),
    (0x05C1, 0x05C2),
    (0x05C4, 0x05C5),
    (0x05C7, 0x05C7),
    (0x0610, 0x061A),
    (0x064B, 0x065F),
    (0x0670, 0x0670),
    (0x06D6, 0x06DC),
    (0x06DF, 0x06E4),
    (0x06E7, 0x06E8),
    (0x06EA, 0x06ED),
    (0x08D3, 0x08FF),
    // Devanagari nonspacing signs (spacing vowel signs have advances of their own)
    (0x0900, 0x0902),
    (0x093A, 0x093A),
    (0x093C, 0x093C),
    (0x0941, 0x0948),
    (0x094D, 0x094D),
    (0x0951, 0x0957),
    (0x0962, 0x0963),
    // Bengali nonspacing signs
    (0x0981, 0x0981),
    (0x09BC, 0x09BC),
    (0x09C1, 0x09C4),
    (0x09CD, 0x09CD),
    (0x09E2, 0x09E3),
    (0x09FE, 0x09FE),
    (0x1DC0, 0x1DFF),
    (0xFE20, 0xFE2F),
];

/// Inclusive `(start, end)` Unicode scalar ranges for `set`.
pub fn mark_ranges(set: MarkSet) -> &'static [(u32, u32)] {
    match set {
        MarkSet::All => ALL_RANGES,
        MarkSet::NoIndic => NO_INDIC_RANGES,
    }
}

/// True when `c` is a nonspacing combining mark in `set`.
pub fn is_mark(c: char, set: MarkSet) -> bool {
    let u = c as u32;
    let common = matches!(
        u,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x08D3..=0x08FF
            | 0x1DC0..=0x1DFF
            | 0xFE20..=0xFE2F
    );
    if common {
        return true;
    }
    match set {
        MarkSet::NoIndic => false,
        MarkSet::All => matches!(
            u,
            0x0900..=0x0902
                | 0x093A
                | 0x093C
                | 0x0941..=0x0948
                | 0x094D
                | 0x0951..=0x0957
                | 0x0962..=0x0963
                | 0x0981
                | 0x09BC
                | 0x09C1..=0x09C4
                | 0x09CD
                | 0x09E2..=0x09E3
                | 0x09FE
        ),
    }
}

/// True for right-to-left script code points (Hebrew, Arabic, Syriac, Thaana,
/// NKo, Samaritan, Mandaic, and Arabic/Hebrew presentation forms).
pub fn is_rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// True for alphabetic Arabic-script letters (excluding digits and marks).
pub fn is_arabic_letter(c: char) -> bool {
    c.is_alphabetic()
        && !is_mark(c, MarkSet::NoIndic)
        && matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Appends the folded form of one character into `out`.
///
/// Maps Arabic presentation forms (`U+FB50..=U+FDFF`, `U+FE70..=U+FEFF`) to
/// their base Arabic letters, with `U+FBFE`/`U+FBFF` (Persian yeh initial/medial)
/// folded to Arabic yeh (`ي`) and `U+FBAC`/`U+FBAD` (heh doachashmee) folded to
/// Arabic heh (`ه`). All other characters are pushed unchanged.
pub fn fold_presentation_into(c: char, out: &mut Vec<char>) {
    match c as u32 {
        0xFBFE | 0xFBFF => out.push('\u{064A}'),
        0xFBAC | 0xFBAD => out.push('\u{0647}'),
        0xFB50..=0xFDFF | 0xFE70..=0xFEFF => {
            let mut buf = [0u8; 4];
            out.extend(c.encode_utf8(&mut buf).nfkc());
        }
        _ => out.push(c),
    }
}

/// Folds Arabic presentation forms (`"ﻻ"` -> `"لا"`, `"ﺑ"` -> `"ب"`) to their
/// plain letters; other characters stay as they are.
pub fn fold_presentation(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c as u32 {
            0xFBFE | 0xFBFF => out.push('\u{064A}'),
            0xFBAC | 0xFBAD => out.push('\u{0647}'),
            0xFB50..=0xFDFF | 0xFE70..=0xFEFF => {
                let mut buf = [0u8; 4];
                out.extend(c.encode_utf8(&mut buf).nfkc());
            }
            _ => out.push(c),
        }
    }
    out
}

/// A bracket mirrored as it reads/draws inside a right-to-left run.
pub fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '\u{AB}' => '\u{BB}',
        '\u{BB}' => '\u{AB}',
        c => c,
    }
}

/// Unicode Bidi Rule L2 run reversal from the highest level down to the lowest
/// odd level. Returns the reordered index permutation `0..levels.len()`.
pub fn reorder_levels(levels: &[u8]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let max = levels.iter().copied().max().unwrap_or(0);
    let min_odd = levels.iter().copied().filter(|l| l % 2 == 1).min().unwrap_or(max + 1);
    let mut level = max;
    while level >= min_odd && level > 0 {
        let mut i = 0;
        while i < order.len() {
            if levels[order[i]] >= level {
                let start = i;
                while i < order.len() && levels[order[i]] >= level {
                    i += 1;
                }
                order[start..i].reverse();
            } else {
                i += 1;
            }
        }
        level -= 1;
    }
    order
}

/// Reorders visual-order units into reading order using majority strong
/// alphabetic direction, `BidiInfo`, and Rule L2. Returns `(order, levels)`.
pub fn reading_permutation(units: &[String]) -> (Vec<usize>, Vec<u8>) {
    let joined: String = units.concat();
    let rtl = joined.chars().filter(|c| is_rtl(*c) && c.is_alphabetic()).count();
    let ltr = joined.chars().filter(|c| c.is_alphabetic() && !is_rtl(*c)).count();
    let para = if rtl > ltr { Level::rtl() } else { Level::ltr() };
    let info = BidiInfo::new(&joined, Some(para));
    let mut levels = Vec::with_capacity(units.len());
    let mut byte = 0;
    for t in units {
        levels.push(info.levels.get(byte).map(Level::number).unwrap_or(para.number()));
        byte += t.len();
    }
    let order = reorder_levels(&levels);
    (order, levels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_mark_excludes_arabic_non_marks() {
        for ch in ['\u{06DD}', '\u{06DE}', '\u{06E5}', '\u{06E6}', '\u{06E9}'] {
            assert!(!is_mark(ch, MarkSet::All), "U+{:04X} must not be a mark in All", ch as u32);
            assert!(!is_mark(ch, MarkSet::NoIndic), "U+{:04X} must not be a mark in NoIndic", ch as u32);
        }
        for ch in [
            '\u{064E}', '\u{0651}', '\u{0670}', '\u{06DC}', '\u{06DF}', '\u{06E7}', '\u{06EA}', '\u{08D3}', '\u{1DC0}',
            '\u{0483}', '\u{05B0}',
        ] {
            assert!(is_mark(ch, MarkSet::All), "U+{:04X} must be a mark in All", ch as u32);
            assert!(is_mark(ch, MarkSet::NoIndic), "U+{:04X} must be a mark in NoIndic", ch as u32);
        }
    }

    #[test]
    fn is_mark_indic_difference() {
        for ch in ['\u{0901}', '\u{094D}', '\u{09CD}', '\u{09FE}'] {
            assert!(is_mark(ch, MarkSet::All));
            assert!(!is_mark(ch, MarkSet::NoIndic));
        }
        for ch in ['\u{093E}', '\u{09BE}'] {
            assert!(!is_mark(ch, MarkSet::All));
            assert!(!is_mark(ch, MarkSet::NoIndic));
        }
    }

    #[test]
    fn is_mark_and_mark_ranges_agree_for_all_bmp() {
        for set in [MarkSet::All, MarkSet::NoIndic] {
            let ranges = mark_ranges(set);
            for u in 0u32..=0xFFFF {
                let Some(c) = char::from_u32(u) else { continue };
                let in_ranges = ranges.iter().any(|&(a, b)| (a..=b).contains(&u));
                assert_eq!(is_mark(c, set), in_ranges, "mismatch at U+{u:04X} for {set:?}");
            }
        }
    }

    #[test]
    fn is_rtl_and_is_arabic_letter_boundaries() {
        assert!(is_rtl('א') && !is_arabic_letter('א'));
        assert!(is_rtl('ب') && is_arabic_letter('ب'));
        assert!(is_rtl('٥') && !is_arabic_letter('٥'));
        assert!(is_rtl('\u{064E}') && !is_arabic_letter('\u{064E}'));
        assert!(!is_rtl('a') && !is_arabic_letter('a'));
    }

    #[test]
    fn fold_presentation_handles_persian_yeh_and_heh_doachashmee() {
        assert_eq!(fold_presentation("\u{FBFE}\u{FBAC}\u{FBFF}\u{FBAD}"), "يهيه");
        assert_eq!(fold_presentation("\u{FEFB}"), "لا");
        // Latin ligatures are left for search normalization, not Arabic presentation folding.
        assert_eq!(fold_presentation("\u{FB01}"), "\u{FB01}");
    }

    #[test]
    fn reading_permutation_and_reorder_levels() {
        assert_eq!(reorder_levels(&[]), Vec::<usize>::new());
        assert_eq!(reorder_levels(&[0, 0]), vec![0, 1]);
        assert_eq!(reorder_levels(&[2, 2]), vec![0, 1]);
        assert_eq!(reorder_levels(&[1, 2, 2, 1]), vec![3, 1, 2, 0]);

        let (empty_order, empty_levels) = reading_permutation(&[]);
        assert!(empty_order.is_empty() && empty_levels.is_empty());

        // Visual left-to-right of an Arabic line "مرحبا 2026 عالم":
        // visually ["عالم", " ", "2026", " ", "مرحبا"] -> reading ["مرحبا", " ", "2026", " ", "عالم"]
        let units: Vec<String> = ["عالم", " ", "2026", " ", "مرحبا"].into_iter().map(String::from).collect();
        let (order, _) = reading_permutation(&units);
        let read: String = order.into_iter().map(|i| units[i].as_str()).collect();
        assert_eq!(read, "مرحبا 2026 عالم");

        // LTR majority with embedded Arabic
        let units2: Vec<String> = ["Hello", " ", "عالم", " ", "world"].into_iter().map(String::from).collect();
        let (order2, _) = reading_permutation(&units2);
        let read2: String = order2.into_iter().map(|i| units2[i].as_str()).collect();
        assert_eq!(read2, "Hello عالم world");
    }
}
