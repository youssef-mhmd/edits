//! Installed families with the same metrics as common PDF fonts: the
//! widths match, so a stand-in keeps the lines where they were.

/// PDF font names (squashed: letters and digits, lower case, without "MT"
/// or "PS" endings), then the families that match them, best first.
pub(crate) const METRIC: &[(&[&str], &[&str])] = &[
    (
        &["helvetica", "arial", "arialmt", "liberationsans", "nimbussans", "nimbussanl", "arimo"],
        &["Arial", "Liberation Sans", "Arimo"],
    ),
    (&["helveticanarrow", "arialnarrow"], &["Arial Narrow", "Liberation Sans Narrow"]),
    (
        &["times", "timesroman", "timesnewroman", "liberationserif", "nimbusroman", "nimbusromno9l", "tinos"],
        &["Times New Roman", "Liberation Serif", "Tinos"],
    ),
    (
        &["courier", "couriernew", "liberationmono", "nimbusmono", "cousine"],
        &["Courier New", "Liberation Mono", "Cousine"],
    ),
    (&["calibri", "carlito"], &["Calibri", "Carlito"]),
    (&["cambria", "caladea"], &["Cambria", "Caladea"]),
    (&["georgia", "gelasio"], &["Georgia", "Gelasio"]),
    (&["segoeui", "selawik"], &["Segoe UI", "Selawik"]),
    (&["palatino", "palatinolinotype", "bookantiqua", "p052"], &["Palatino Linotype", "Book Antiqua", "P052"]),
    (&["bookman", "bookmanoldstyle", "urwbookman"], &["Bookman Old Style", "URW Bookman"]),
    (&["centuryschoolbook", "c059"], &["Century Schoolbook", "C059"]),
];

/// A PDF font name's family part, squashed: "TimesNewRomanPS-BoldMT" is
/// "timesnewroman", "Calibri,Bold" is "calibri".
pub(crate) fn squashed(pdf_name: &str) -> String {
    let name = match pdf_name.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.chars().all(|c| c.is_ascii_uppercase()) => rest,
        _ => pdf_name,
    };
    let base = name.split(['-', ',', '+']).next().unwrap_or(name);
    let mut want: String = base.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    for suffix in ["psmt", "mt", "ps"] {
        if want.len() > suffix.len() + 2 && want.ends_with(suffix) {
            want.truncate(want.len() - suffix.len());
        }
    }
    want
}

/// The families with the same metrics as `pdf_name`, best first (empty
/// when the table does not know it).
pub(crate) fn metric_families(pdf_name: &str) -> &'static [&'static str] {
    let want = squashed(pdf_name);
    METRIC.iter().find(|(names, _)| names.contains(&want.as_str())).map_or(&[], |(_, families)| *families)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metric_families_by_name() {
        assert!(metric_families("Calibri-Bold").contains(&"Carlito"));
        assert!(metric_families("ArialMT").contains(&"Liberation Sans"));
        assert_eq!(metric_families("Helvetica").first(), Some(&"Arial"));
    }
}
