//! Paragraphs of a Word document: listed with ids, given new text, and
//! searched and replaced. Ids are WordCraft's paths joined by dots: `"3"` is
//! the fourth block of the body, `"5.1.2.0"` the first paragraph of the cell
//! in row 1, column 2 of the table that is block 5. They hold while nothing
//! above them is added or removed.

use crate::{DocxDoc, DocxError};
use wordcraft_doc::{Document, Path, Pos, StoryRef};

/// A paragraph of the body (table cells included), in document order.
#[derive(Clone, Debug, serde::Serialize)]
pub struct DocxPara {
    pub id: String,
    pub text: String,
    /// The paragraph style's id, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    pub in_table: bool,
}

pub(crate) fn id_of(p: &Path) -> String {
    p.0.iter().map(u32::to_string).collect::<Vec<_>>().join(".")
}

/// The path an id names, if it is a paragraph of the body.
pub(crate) fn path_of(doc: &Document, id: &str) -> Result<Path, DocxError> {
    let path = id
        .split('.')
        .map(|n| n.parse::<u32>().ok())
        .collect::<Option<Vec<_>>>()
        .map(Path)
        .ok_or_else(|| DocxError::Edit(format!("`{id}` is not a paragraph id: see the paragraph list")))?;
    if doc.para(StoryRef::Body, &path).is_none() {
        return Err(DocxError::Edit(format!("there is no paragraph {id}: see the paragraph list")));
    }
    Ok(path)
}

/// Byte ranges of `find` in `text`, not overlapping, in order.
fn matches(text: &str, find: &str, match_case: bool) -> Vec<(usize, usize)> {
    let want: Vec<char> = find.chars().collect();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let same = |a: char, b: char| a == b || (!match_case && a.to_lowercase().eq(b.to_lowercase()));
    let mut out = Vec::new();
    let mut i = 0;
    while i + want.len() <= chars.len() {
        if want.iter().enumerate().all(|(k, w)| same(chars[i + k].1, *w)) {
            let end = chars.get(i + want.len()).map_or(text.len(), |c| c.0);
            out.push((chars[i].0, end));
            i += want.len();
        } else {
            i += 1;
        }
    }
    out
}

impl DocxDoc {
    /// Every paragraph of the body, tables descended (headers, footers and
    /// text boxes are not listed).
    pub fn paragraphs(&self) -> Vec<DocxPara> {
        let d = &self.doc;
        d.para_paths(StoryRef::Body)
            .into_iter()
            .filter_map(|path| {
                let p = d.para(StoryRef::Body, &path)?;
                Some(DocxPara {
                    id: id_of(&path),
                    text: p.plain_text(),
                    style: p.props.style.clone(),
                    in_table: path.0.len() > 1,
                })
            })
            .collect()
    }

    /// Gives paragraph `id` new text, in the look of its first character;
    /// `""` empties it. A `\n` in `text` is a line break. One undo step.
    pub fn set_paragraph(&mut self, id: &str, text: &str) -> Result<(), DocxError> {
        let path = path_of(&self.doc, id)?;
        self.change(|d| {
            let p = d.para(StoryRef::Body, &path).ok_or_else(|| DocxError::Edit(format!("no paragraph {id}")))?;
            if p.plain_text() == text {
                return Ok(((), false));
            }
            let props = p.props_at(0).clone();
            let len = p.text.len();
            let at = Pos::new(StoryRef::Body, path.clone(), 0);
            let start = d
                .delete_range(&at, &Pos::new(StoryRef::Body, path.clone(), len))
                .map_err(|e| DocxError::Edit(e.to_string()))?;
            d.insert_text(&start, text, &props).map_err(|e| DocxError::Edit(e.to_string()))?;
            Ok(((), true))
        })
    }

    /// Removes paragraph `id`; the only paragraph of a table cell, of the
    /// body, or one that ends a section is emptied instead (Word keeps it).
    /// One undo step.
    pub fn delete_paragraph(&mut self, id: &str) -> Result<(), DocxError> {
        let path = path_of(&self.doc, id)?;
        self.change(|d| {
            let alone = d.container(StoryRef::Body, &path).is_none_or(|bl| bl.len() < 2);
            let ends_section = d.para(StoryRef::Body, &path).is_some_and(|p| p.section.is_some());
            if alone || ends_section {
                let len = d.para(StoryRef::Body, &path).map_or(0, |p| p.text.len());
                if len == 0 {
                    return Ok(((), false));
                }
                let a = Pos::new(StoryRef::Body, path.clone(), 0);
                d.delete_range(&a, &Pos::new(StoryRef::Body, path.clone(), len))
                    .map_err(|e| DocxError::Edit(e.to_string()))?;
            } else {
                d.remove_block(StoryRef::Body, &path).map_err(|e| DocxError::Edit(e.to_string()))?;
            }
            Ok(((), true))
        })
    }

    /// Replaces `find` with `with` inside paragraphs of the body; `all` for
    /// every match, else the first. Each replacement takes the look of the
    /// match's first character. Answers how many; one undo step (none when 0).
    pub fn replace(&mut self, find: &str, with: &str, all: bool, match_case: bool) -> Result<usize, DocxError> {
        if find.is_empty() {
            return Err(DocxError::Edit("`find` is empty".into()));
        }
        self.change(|d| {
            let mut count = 0;
            for path in d.para_paths(StoryRef::Body) {
                let Some(p) = d.para(StoryRef::Body, &path) else { continue };
                let mut found = matches(&p.text, find, match_case);
                if !all {
                    found.truncate(1usize.saturating_sub(count));
                }
                // From the end, so earlier offsets hold.
                for &(a, b) in found.iter().rev() {
                    let props = d.para(StoryRef::Body, &path).map(|p| p.props_of_char(a).clone()).unwrap_or_default();
                    let at = Pos::new(StoryRef::Body, path.clone(), a);
                    let start = d
                        .delete_range(&at, &Pos::new(StoryRef::Body, path.clone(), b))
                        .map_err(|e| DocxError::Edit(e.to_string()))?;
                    d.insert_text(&start, with, &props).map_err(|e| DocxError::Edit(e.to_string()))?;
                }
                count += found.len();
                if !all && count > 0 {
                    break;
                }
            }
            Ok((count, count > 0))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn matches_by_chars_with_or_without_case() {
        assert_eq!(matches("Ali and ali", "ali", false), [(0, 3), (8, 11)]);
        assert_eq!(matches("Ali and ali", "ali", true), [(8, 11)]);
        assert_eq!(matches("aaaa", "aa", true), [(0, 2), (2, 4)]);
        // Arabic: byte ranges of whole characters.
        let t = "الاسم: ____";
        let m = matches(t, "____", true);
        assert_eq!(&t[m[0].0..m[0].1], "____");
        assert!(matches("İ", "i", false).is_empty() || matches("İ", "i", false).len() == 1);
    }
}
