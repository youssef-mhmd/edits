//! Form fields of a Word document: its content controls (`w:sdt`), named by
//! their tag, else their title. Filled with text, a check box state or a
//! list entry.

use crate::{DocxDoc, DocxError};
use wordcraft_doc::control::{ContentControl, ControlKind, ControlRange};
use wordcraft_doc::{Document, StoryRef};

/// A content control.
#[derive(Clone, Debug, serde::Serialize)]
pub struct DocxField {
    /// Its tag, else its title, else "field N" (from 1, in document order).
    pub name: String,
    /// text, rich_text, check_box, combo_box, drop_down, date or other.
    pub kind: String,
    /// Its text ("" while it shows its placeholder); "true" or "false" for a check box.
    pub value: String,
    /// What a list offers.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// Content that cannot be changed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
}

fn kind_name(k: &ControlKind) -> &'static str {
    match k {
        ControlKind::Text { .. } => "text",
        ControlKind::RichText => "rich_text",
        ControlKind::CheckBox { .. } => "check_box",
        ControlKind::ComboBox { .. } => "combo_box",
        ControlKind::DropDown { .. } => "drop_down",
        ControlKind::Date { .. } => "date",
        _ => "other",
    }
}

fn name_of(c: &ContentControl, n: usize) -> String {
    if !c.tag.trim().is_empty() {
        c.tag.clone()
    } else if !c.title.trim().is_empty() {
        c.title.clone()
    } else {
        format!("field {n}")
    }
}

/// The body's controls in document order (by where they start).
fn ranges(doc: &Document) -> Vec<ControlRange> {
    let mut r = doc.control_ranges(StoryRef::Body);
    r.sort_by(|a, b| (&a.start.path, a.start.off).cmp(&(&b.start.path, b.start.off)));
    r
}

impl DocxDoc {
    /// The body's content controls, in document order.
    pub fn fields(&self) -> Vec<DocxField> {
        ranges(&self.doc)
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let c = &r.control;
                let value = match &c.kind {
                    ControlKind::CheckBox { checked, .. } => checked.to_string(),
                    _ if c.showing_placeholder => String::new(),
                    _ => self.doc.control_text(r),
                };
                DocxField {
                    name: name_of(c, i + 1),
                    kind: kind_name(&c.kind).into(),
                    value,
                    choices: c.kind.items().map(|l| l.iter().map(|x| x.display.clone()).collect()).unwrap_or_default(),
                    locked: !c.lock.can_edit(),
                }
            })
            .collect()
    }

    /// Fills the content control `name` (tag, title or "field N"): text;
    /// "true" or "false" for a check box; for a drop-down list one of its
    /// entries (shown text or value). One undo step.
    pub fn set_field(&mut self, name: &str, value: &str) -> Result<(), DocxError> {
        self.change(|d| fill(d, name, value).map(|()| ((), true)))
    }

    /// Fills several fields, `(name, value)` each, as one undo step; when
    /// one cannot be filled, none is.
    pub fn set_fields(&mut self, values: &[(String, String)]) -> Result<(), DocxError> {
        if values.is_empty() {
            return Err(DocxError::Edit("no fields given".into()));
        }
        self.change(|d| {
            for (name, value) in values {
                fill(d, name, value)?;
            }
            Ok(((), true))
        })
    }
}

/// Fills field `name` of `d` with `value`.
fn fill(d: &mut Document, name: &str, value: &str) -> Result<(), DocxError> {
    let all = ranges(d);
    let r = all
        .iter()
        .enumerate()
        .find(|(i, r)| name_of(&r.control, i + 1) == name || r.control.tag == name || r.control.title == name)
        .map(|(_, r)| r.clone())
        .ok_or_else(|| {
            let names: Vec<String> = all.iter().enumerate().map(|(i, r)| name_of(&r.control, i + 1)).collect();
            DocxError::Edit(format!("no field `{name}`; the fields are: {}", names.join(", ")))
        })?;
    let c = &r.control;
    if !c.lock.can_edit() {
        return Err(DocxError::Edit(format!("field `{name}` is locked")));
    }
    let (text, checked) = match &c.kind {
        ControlKind::CheckBox { checked_char, unchecked_char, .. } => {
            let on = match value.trim().to_lowercase().as_str() {
                "true" | "yes" | "1" | "on" | "x" => true,
                "false" | "no" | "0" | "off" | "" => false,
                _ => return Err(DocxError::Edit(format!("field `{name}` is a check box: give true or false"))),
            };
            ((if on { *checked_char } else { *unchecked_char }).to_string(), Some(on))
        }
        ControlKind::DropDown { items, .. } => {
            let item = items.iter().find(|x| x.display == value || x.value() == value).ok_or_else(|| {
                let shown: Vec<&str> = items.iter().map(|x| x.display.as_str()).collect();
                DocxError::Edit(format!("field `{name}` takes one of: {}", shown.join(", ")))
            })?;
            (item.display.clone(), None)
        }
        _ => (value.to_owned(), None),
    };
    let a = r.content_start();
    let props = r
        .control
        .run_props
        .clone()
        .or_else(|| d.para(a.story, &a.path).map(|p| p.props_at(a.off).clone()))
        .unwrap_or_default();
    if !r.is_empty() {
        d.delete_range(&a, &r.end).map_err(|e| DocxError::Edit(e.to_string()))?;
    }
    d.insert_text(&a, &text, &props).map_err(|e| DocxError::Edit(e.to_string()))?;
    let c = d.control_mut(&r.start).ok_or_else(|| DocxError::Edit(format!("field `{name}` moved")))?;
    c.showing_placeholder = false;
    if let (ControlKind::CheckBox { checked, .. }, Some(on)) = (&mut c.kind, checked) {
        *checked = on;
    }
    Ok(())
}
