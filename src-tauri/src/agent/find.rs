//! Finding paragraphs and items by their text (agents, M14): paragraph ids
//! change when a file is saved, and text does not. The one normaliser:
//! `paragraphs` and `docx_paragraphs` filter with it here, and the front
//! end's `paragraph_set`, `item_set` and `docx_set` pick with it through
//! `agent_pick_text`.

use serde::Deserialize;
use serde_json::Value;

/// Text as compared: Unicode NFC, lower case, runs of space made one, trimmed.
pub fn norm_text(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let nfc: String = s.nfc().collect();
    nfc.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether `haystack` has `find` in it, as `find` compares text.
pub fn matches_text(haystack: &str, find: &str) -> bool {
    norm_text(haystack).contains(&norm_text(find))
}

/// One entry to pick from: its id (shown when the pick is ambiguous) and text.
#[derive(Debug, Deserialize)]
pub struct Candidate {
    pub id: Value,
    pub text: String,
}

/// The first 40 characters of `s`, spaces made one.
fn head(s: &str) -> String {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > 40 { format!("{}…", t.chars().take(40).collect::<String>()) } else { t }
}

fn shown_id(id: &Value) -> String {
    match id {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

/// The index of the entry of `list` whose text is `find`: the one whose
/// text is exactly that (spaces and case aside), else the one that contains
/// it. With `occurrence` (from 1), that one of all that contain it, in list
/// order. Fails when none is found, or when several are and none is exact.
pub fn pick_by_text(list: &[Candidate], find: &str, what: &str, occurrence: Option<&Value>) -> Result<usize, String> {
    let want = norm_text(find);
    if want.is_empty() {
        return Err("`find` is empty".into());
    }
    let normed: Vec<String> = list.iter().map(|c| norm_text(&c.text)).collect();
    let hits: Vec<usize> = (0..list.len()).filter(|&i| normed[i].contains(&want)).collect();
    if hits.is_empty() {
        return Err(format!("no {what} has the text \"{find}\""));
    }
    if let Some(o) = occurrence.filter(|o| !o.is_null()) {
        return match o.as_u64() {
            Some(k) if k >= 1 && k as usize <= hits.len() => Ok(hits[k as usize - 1]),
            _ => Err(format!("`occurrence` {o}: {} {what}(s) have \"{find}\"", hits.len())),
        };
    }
    if let [one] = hits[..] {
        return Ok(one);
    }
    let exact: Vec<usize> = hits.iter().copied().filter(|&i| normed[i] == want).collect();
    if let [one] = exact[..] {
        return Ok(one);
    }
    let shown: Vec<String> =
        hits.iter().take(5).map(|&i| format!("{} \"{}\"", shown_id(&list[i].id), head(&list[i].text))).collect();
    let more = if hits.len() > 5 { ", …" } else { "" };
    Err(format!(
        "{} {what}s have \"{find}\": {}{more}. Give more of the text, `occurrence`, or `id`",
        hits.len(),
        shown.join(", ")
    ))
}

/// [`pick_by_text`] for the front end: the index of the entry picked.
#[tauri::command]
pub fn agent_pick_text(
    list: Vec<Candidate>,
    find: String,
    what: String,
    occurrence: Option<Value>,
) -> Result<usize, String> {
    pick_by_text(&list, &find, &what, occurrence.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn paras() -> Vec<Candidate> {
        [
            ("0.1", "Quarterly  Report"),
            ("0.2", "The report covers the quarter."),
            ("0.3", "Summary"),
            ("0.4", "summary"),
        ]
        .iter()
        .map(|(id, text)| Candidate { id: json!(id), text: (*text).into() })
        .collect()
    }

    fn pick(find: &str, occ: Option<Value>) -> Result<String, String> {
        let list = paras();
        pick_by_text(&list, find, "paragraph", occ.as_ref()).map(|i| shown_id(&list[i].id))
    }

    #[test]
    fn text_compared_without_case_and_extra_spaces() {
        assert_eq!(norm_text("  A\n b  C "), "a b c");
        assert_eq!(pick("quarterly report", None).unwrap(), "0.1");
        assert_eq!(pick("covers", None).unwrap(), "0.2");
    }

    #[test]
    fn exact_match_wins_over_substring() {
        let e = pick("report", None).unwrap_err();
        assert!(e.starts_with("2 paragraphs have \"report\": 0.1 \"Quarterly Report\", 0.2"), "{e}");
        assert_eq!(pick("report", Some(json!(2))).unwrap(), "0.2");
        // "Summary" is exactly two paragraphs (case aside): still ambiguous.
        assert!(pick("Summary", None).unwrap_err().contains("2 paragraphs"));
        assert_eq!(pick("Quarterly Report", None).unwrap(), "0.1");
    }

    #[test]
    fn nothing_found_and_bad_occurrence_messages() {
        assert_eq!(pick("zzz", None).unwrap_err(), "no paragraph has the text \"zzz\"");
        assert!(pick("report", Some(json!(3))).unwrap_err().starts_with("`occurrence` 3: 2 paragraph"));
        assert!(pick("report", Some(json!(1.5))).unwrap_err().starts_with("`occurrence` 1.5"));
        assert!(pick("  ", None).unwrap_err().contains("empty"));
    }

    #[test]
    fn arabic_text_is_found() {
        let list = vec![
            Candidate { id: json!(1), text: "مرحبا بالعالم".into() },
            Candidate { id: json!(2), text: "نص آخر".into() },
        ];
        assert_eq!(pick_by_text(&list, "بالعالم", "item", None).unwrap(), 0);
    }

    #[test]
    fn nfc_decomposed_matches_composed() {
        assert_eq!(norm_text("Cafe\u{0301}"), norm_text("caf\u{00e9}"));
        let list = vec![Candidate { id: json!(1), text: "Caf\u{00e9} menu".into() }];
        assert_eq!(pick_by_text(&list, "cafe\u{0301}", "item", None).unwrap(), 0);
        let alef = "\u{0627}\u{0654}\u{062d}\u{0645}\u{062f}";
        assert!(matches_text("\u{0623}\u{062d}\u{0645}\u{062f}", alef));
        assert_eq!(norm_text("  \u{0627}\u{0653}  "), norm_text("\u{0622}"));
    }
}
