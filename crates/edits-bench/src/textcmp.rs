//! Comparing text read back from a PDF with the text written (arch-11),
//! shared by the checks that set text and read it again.

use std::path::Path;

use edits_edit::pdf::{FileSource, PdfFile};
use edits_text::script::fold_presentation as letters;
use unicode_normalization::UnicodeNormalization;

use crate::Res;

/// Text as the edits round trip compares it: presentation forms as letters,
/// runs of white space as one space. Nothing else is folded: marks keep their
/// order and words keep their spaces.
pub fn exact(s: &str) -> String {
    letters(s).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Text as PDFium's is compared: presentation forms as letters, no white space.
pub fn squash(s: &str) -> String {
    letters(s).nfkc().filter(|c| !c.is_whitespace()).collect()
}

/// Where `got` first differs from `want` (both as `exact` gives them), as a short note.
pub fn first_diff(got: &str, want: &str) -> String {
    let (g, w): (Vec<char>, Vec<char>) = (got.chars().collect(), want.chars().collect());
    let at = g.iter().zip(&w).take_while(|(a, b)| a == b).count();
    let cut = |v: &[char]| v[at.saturating_sub(6).min(v.len())..(at + 10).min(v.len())].iter().collect::<String>();
    format!("at letter {at} of {}: read {} / set {}", w.len(), cut(&g), cut(&w))
}

/// Opens `path` with edits' own reader.
pub fn open_pdf(path: &Path, pw: &str) -> Res<PdfFile<FileSource>> {
    let f = FileSource::open(path).map_err(|e| e.to_string())?;
    Ok(PdfFile::open_with_password(f, pw.as_bytes()).map_err(|e| e.to_string())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_folds_presentation_forms_and_spaces() {
        // Arabic letter beh in its initial presentation form, then spaces.
        let beh_initial = char::from_u32(0xFE91).unwrap().to_string();
        assert_eq!(exact(&format!("{beh_initial}  a\n b")), "\u{0628} a b");
    }

    #[test]
    fn squash_removes_whitespace_and_normalises_nfkc() {
        assert_eq!(squash("a b\u{FB01}"), "abfi");
    }

    #[test]
    fn first_diff_reports_the_letter_and_its_context() {
        assert_eq!(first_diff("abcX", "abcd"), "at letter 3 of 4: read abcX / set abcd");
    }
}
