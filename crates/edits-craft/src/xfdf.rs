//! Comment and form data exchange (`pdfcraft-xfdf`, M22): export comments
//! (XFDF) and form data (XFDF, FDF, XML, CSV, tab-delimited text), and import
//! comments and/or form data into an `edits_edit::Session` as one undo step.

use std::collections::{BTreeSet, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};

use edits_edit::forms::{FieldKind, FieldValue};
use edits_edit::{Annot, Kind, Session};
use pdfcraft_cos::{Dict, Document, ObjRef, Object};
use serde::{Deserialize, Serialize};

use crate::{Error, open_session};

/// Form-data export format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DataFormat {
    Xfdf,
    Fdf,
    Xml,
    Csv,
    Txt,
}

/// Summary of an import into a session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ImportReport {
    pub comments: usize,
    pub fields: usize,
    pub rejected: Vec<String>,
    /// 0-based page indexes touched by the import.
    pub pages: Vec<u32>,
    /// Full session mutation effect (includes closed live-hole redraws).
    #[serde(skip)]
    pub effect: edits_edit::Effect,
}

fn file_name(session: &Session) -> String {
    session.path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "document.pdf".into())
}

/// Exports all comments on the document as shown on screen to XFDF (ISO 19444-1).
pub fn export_comments_xfdf(session: &Session) -> Result<String, Error> {
    let shown = open_session(session)?;
    let name = file_name(session);
    match catch_unwind(AssertUnwindSafe(|| pdfcraft_xfdf::export_xfdf(&shown, true, false, &name))) {
        Ok(xml) => Ok(xml),
        Err(_) => Err(Error::Panicked),
    }
}

/// Exports form data (or comments+fields for FDF/XFDF when `include_comments` is true)
/// on the document as shown on screen.
pub fn export_form_data(session: &Session, format: DataFormat, include_comments: bool) -> Result<Vec<u8>, Error> {
    let shown = open_session(session)?;
    let name = file_name(session);
    match catch_unwind(AssertUnwindSafe(|| match format {
        DataFormat::Xfdf => Ok(pdfcraft_xfdf::export_xfdf(&shown, include_comments, true, &name).into_bytes()),
        DataFormat::Fdf => {
            pdfcraft_xfdf::export_fdf(&shown, include_comments, true, &name).map_err(|e| Error::Xfdf(e.to_string()))
        }
        DataFormat::Xml => Ok(pdfcraft_xfdf::export_data(&shown, pdfcraft_xfdf::Format::Xml).into_bytes()),
        DataFormat::Csv => Ok(pdfcraft_xfdf::export_data(&shown, pdfcraft_xfdf::Format::Csv).into_bytes()),
        DataFormat::Txt => Ok(pdfcraft_xfdf::export_data(&shown, pdfcraft_xfdf::Format::Txt).into_bytes()),
    })) {
        Ok(res) => res,
        Err(_) => Err(Error::Panicked),
    }
}

/// Serializes a COS object to bytes for change comparison.
fn cos_bytes(o: &Object) -> Vec<u8> {
    let mut out = Vec::new();
    pdfcraft_cos::serialize(o, &mut out);
    out
}

fn cos_text(doc: &Document, d: &Dict, key: &[u8]) -> Option<String> {
    let o = doc.resolve(d.get(key)?);
    match o.as_ref() {
        Object::String(s) => Some(s.to_text()),
        Object::Name(n) => Some(String::from_utf8_lossy(n).into_owned()),
        _ => None,
    }
}

fn cos_nums(doc: &Document, o: Option<&Object>) -> Vec<f32> {
    let Some(o) = o else { return Vec::new() };
    let resolved = doc.resolve(o);
    let Some(arr) = resolved.as_array() else { return Vec::new() };
    arr.iter().filter_map(|x| doc.resolve(x).as_f64().map(|v| v as f32)).collect()
}

fn cos_color(doc: &Document, d: &Dict, key: &[u8]) -> Option<[f32; 3]> {
    let c = cos_nums(doc, d.get(key));
    match c.len() {
        1 => Some([c[0]; 3]),
        3 => Some([c[0], c[1], c[2]]),
        4 => Some([(1.0 - c[0]) * (1.0 - c[3]), (1.0 - c[1]) * (1.0 - c[3]), (1.0 - c[2]) * (1.0 - c[3])]),
        _ => None,
    }
}

/// Converts a COS annotation dictionary on 0-based `page` into an `edits_edit::Annot`.
fn cos_dict_to_annot(doc: &Document, page: u32, d: &Dict, ref_to_nm: &HashMap<ObjRef, String>) -> Option<Annot> {
    let sub = d.name(b"Subtype")?;
    if edits_edit::model::is_structural(sub) {
        return None;
    }
    let kind = Kind::from_subtype(sub);
    let rect = cos_nums(doc, d.get(b"Rect"));
    if rect.len() != 4 {
        return None;
    }
    let rect = [rect[0].min(rect[2]), rect[1].min(rect[3]), rect[0].max(rect[2]), rect[1].max(rect[3])];
    let width = d
        .get(b"BS")
        .map(|b| doc.resolve(b))
        .and_then(|b| b.as_dict()?.get(b"W").and_then(|w| doc.resolve(w).as_f64()))
        .or_else(|| cos_nums(doc, d.get(b"Border")).get(2).copied().map(f64::from))
        .unwrap_or(1.0) as f32;

    let mut a = Annot::new(page, kind);
    a.subtype = String::from_utf8_lossy(sub).into_owned();
    a.rect = rect;
    a.color = cos_color(doc, d, b"C").unwrap_or([0.0; 3]);
    a.fill = cos_color(doc, d, b"IC");
    a.opacity = d.get(b"CA").and_then(|o| doc.resolve(o).as_f64()).unwrap_or(1.0).clamp(0.0, 1.0) as f32;
    a.width = width.clamp(0.0, 100.0);
    a.contents = cos_text(doc, d, b"Contents").unwrap_or_default();
    a.author = cos_text(doc, d, b"T").unwrap_or_default();
    a.modified = cos_text(doc, d, b"M").unwrap_or_default();
    a.created = cos_text(doc, d, b"CreationDate").unwrap_or_default();
    a.nm = cos_text(doc, d, b"NM").unwrap_or_default();
    a.reply_type = d.get(b"RT").and_then(|o| doc.resolve(o).as_name().map(|n| String::from_utf8_lossy(n).into_owned()));
    a.stamp_name = d
        .get(b"Name")
        .and_then(|o| doc.resolve(o).as_name().map(|n| String::from_utf8_lossy(n).into_owned()))
        .unwrap_or_default();
    if let Some(parent_ref) = d.get(b"IRT").and_then(Object::as_ref) {
        a.in_reply_to = ref_to_nm.get(&parent_ref).cloned();
    }

    if kind == Kind::Stamp {
        a.label = cos_text(doc, d, b"EditsLabel").unwrap_or_default();
        if a.label.is_empty() && !a.stamp_name.is_empty() {
            // Standard Acrobat stamp names (e.g. Approved, Draft) are kept in stamp_name.
            a.own_ap = false;
        }
    }
    if kind == Kind::FreeText {
        a.fill = cos_color(doc, d, b"C");
        let da = cos_text(doc, d, b"DA").unwrap_or_default();
        let words: Vec<&str> = da.split_whitespace().collect();
        if let Some(i) = words.iter().position(|w| *w == "Tf")
            && let Some(size) = i.checked_sub(1).and_then(|k| words[k].parse::<f32>().ok())
        {
            a.font_size = size.clamp(1.0, 200.0);
        }
        if let Some(i) = words.iter().position(|w| *w == "rg")
            && i >= 3
            && let (Ok(r), Ok(g), Ok(b)) = (words[i - 3].parse(), words[i - 2].parse(), words[i - 1].parse())
        {
            a.color = [r, g, b];
        }
        a.width = d
            .get(b"BS")
            .map(|b| doc.resolve(b))
            .and_then(|b| b.as_dict()?.get(b"W").and_then(|w| doc.resolve(w).as_f64()))
            .unwrap_or(0.0) as f32;
    }
    if kind.is_markup() {
        let q = cos_nums(doc, d.get(b"QuadPoints"));
        a.quads = q.as_chunks::<8>().0.to_vec();
    }
    if kind == Kind::Ink {
        a.ink = d
            .get(b"InkList")
            .map(|o| doc.resolve(o))
            .and_then(|o| o.as_array().cloned())
            .map(|strokes| strokes.iter().map(|s| cos_nums(doc, Some(s)).as_chunks::<2>().0.to_vec()).collect())
            .unwrap_or_default();
    }
    if kind == Kind::Line {
        let l = cos_nums(doc, d.get(b"L"));
        if l.len() == 4 {
            a.line = Some([l[0], l[1], l[2], l[3]]);
        }
        a.arrow = d
            .get(b"LE")
            .map(|o| doc.resolve(o))
            .and_then(|o| o.as_array().cloned())
            .and_then(|le| le.get(1).cloned())
            .is_some_and(|e| doc.resolve(&e).as_name().is_some_and(|n| n != b"None"));
    }
    Some(a)
}

/// Collects each page's indirect annotations and their serialized bytes.
fn snapshot_annots(doc: &Document) -> HashMap<(usize, ObjRef), Vec<u8>> {
    let mut map = HashMap::new();
    for (pi, page_ref) in crate::pages(doc).into_iter().enumerate() {
        let page = doc.get(page_ref);
        let Some(annots) = page.as_dict().and_then(|d| d.get(b"Annots")) else { continue };
        let resolved = doc.resolve(annots);
        let Some(arr) = resolved.as_array() else { continue };
        for item in arr {
            let Some(r) = item.as_ref() else { continue };
            let obj = doc.get(r);
            map.insert((pi, r), cos_bytes(&obj));
        }
    }
    map
}

/// Reads all field values from `doc` as `(field_name, values)` via `pdfcraft-xfdf`.
fn snapshot_fields(doc: &Document) -> HashMap<String, Vec<String>> {
    let xfdf = pdfcraft_xfdf::export_xfdf(doc, false, true, "");
    pdfcraft_xfdf::data_values(xfdf.as_bytes()).unwrap_or_default().into_iter().collect()
}

/// Imports comments and/or form data (XFDF, FDF, XML, CSV, or tab-delimited text;
/// detected automatically from content) into `session` as **one undo step**.
pub fn import_session(session: &mut Session, bytes: &[u8]) -> Result<ImportReport, Error> {
    let shown = open_session(session)?;
    let mut doc: Document = (*shown).clone();
    let before_annots = snapshot_annots(&doc);
    let before_fields = snapshot_fields(&doc);

    let report = match catch_unwind(AssertUnwindSafe(|| pdfcraft_xfdf::import(&mut doc, bytes))) {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => return Err(Error::Xfdf(e.to_string())),
        Err(_) => return Err(Error::Panicked),
    };

    // Extract newly added or updated comments per page.
    let mut imported_annots: Vec<(u32, Annot)> = Vec::new();
    for (pi, page_ref) in crate::pages(&doc).into_iter().enumerate() {
        let page = doc.get(page_ref);
        let Some(annots) = page.as_dict().and_then(|d| d.get(b"Annots")) else { continue };
        let resolved = doc.resolve(annots);
        let Some(arr) = resolved.as_array() else { continue };

        // Map every annotation ObjRef on this page to its /NM so /IRT replies resolve cleanly.
        let mut ref_to_nm: HashMap<ObjRef, String> = HashMap::new();
        for item in arr {
            let Some(r) = item.as_ref() else { continue };
            if let Some(d) = doc.get(r).as_dict()
                && let Some(nm) = cos_text(&doc, d, b"NM").filter(|s| !s.is_empty())
            {
                ref_to_nm.insert(r, nm);
            }
        }

        for item in arr {
            let Some(r) = item.as_ref() else { continue };
            let obj = doc.get(r);
            let now = cos_bytes(&obj);
            if before_annots.get(&(pi, r)).is_some_and(|prev| *prev == now) {
                continue;
            }
            let Some(d) = obj.as_dict() else { continue };
            if let Some(annot) = cos_dict_to_annot(&doc, pi as u32, d, &ref_to_nm) {
                imported_annots.push((pi as u32, annot));
            }
        }
    }

    // Extract changed form field values.
    let after_fields = snapshot_fields(&doc);
    let changed_fields: Vec<(String, Vec<String>)> =
        after_fields.into_iter().filter(|(name, vals)| before_fields.get(name) != Some(vals)).collect();

    // Apply all comment and field changes inside one undo group.
    let mut touched_pages: BTreeSet<u32> = BTreeSet::new();
    let mut applied_comments = 0usize;
    let mut applied_fields = 0usize;
    let mut rejected = report.rejected;

    // Import base annotations on every page we will touch so /NM matching works cleanly.
    let comment_pages: BTreeSet<u32> = imported_annots.iter().map(|(p, _)| *p).collect();
    for p in comment_pages {
        let _ = session.import(p);
    }

    let existing_fields = session.fields().unwrap_or_default();
    let mut effect = edits_edit::Effect::none();
    session.begin_group();
    let apply_res = (|| -> Result<(), Error> {
        for (page, annot) in imported_annots {
            let existing = if !annot.nm.is_empty() {
                session.list(page).into_iter().find(|l| l.annot.nm == annot.nm).map(|l| l.id)
            } else {
                None
            };
            match existing {
                Some(id) => {
                    let eff = session.change(id, annot)?;
                    touched_pages.extend(eff.pages.iter().copied());
                    effect.merge(eff);
                }
                None => {
                    let (_, eff) = session.add(annot)?;
                    touched_pages.insert(page);
                    effect.merge(eff);
                }
            }
            applied_comments += 1;
        }

        for (name, vals) in changed_fields {
            let Some(fv) = existing_fields.iter().find(|f| f.field.name == name) else { continue };
            let first = vals.first().cloned().unwrap_or_default();
            let val = match fv.field.kind {
                FieldKind::Text => FieldValue::Text(first),
                FieldKind::Check => FieldValue::State((!first.is_empty() && first != "Off").then_some(first)),
                FieldKind::Radio => FieldValue::State((!first.is_empty() && first != "Off").then_some(first)),
                FieldKind::Combo | FieldKind::List => {
                    FieldValue::Choice(vals.into_iter().filter(|s| !s.is_empty()).collect())
                }
                FieldKind::Other | FieldKind::Button => continue,
            };
            match session.set_field(fv.id, val) {
                Ok(eff) => {
                    touched_pages.extend(eff.pages.iter().copied());
                    effect.merge(eff);
                    applied_fields += 1;
                }
                Err(_) => {
                    if !rejected.contains(&name) {
                        rejected.push(name);
                    }
                }
            }
        }
        Ok(())
    })();

    let ended = session.end_group(apply_res.is_ok())?;
    touched_pages.extend(ended.pages.iter().copied());
    effect.merge(ended);
    apply_res?;

    Ok(ImportReport {
        comments: applied_comments,
        fields: applied_fields,
        rejected,
        pages: touched_pages.into_iter().collect(),
        effect,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use edits_edit::blank_pdf;

    #[test]
    fn round_trips_edits_comments_and_acrobat_replies_with_one_undo_step() {
        let dir = std::env::temp_dir().join(format!("edits-craft-xfdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src_path = dir.join("src.pdf");
        let dst_path = dir.join("dst.pdf");
        std::fs::write(&src_path, blank_pdf(595.0, 842.0, 1, None)).unwrap();
        std::fs::write(&dst_path, blank_pdf(595.0, 842.0, 1, None)).unwrap();

        // Build a document with several edits comment kinds and a reply thread.
        let mut s1 = Session::open(&src_path).unwrap();
        let mut note = Annot::new(0, Kind::Note);
        note.rect = [100.0, 700.0, 120.0, 720.0];
        note.color = [1.0, 0.8, 0.0];
        note.author = "Alice".into();
        note.contents = "Please review this paragraph.".into();
        note.modified = "D:20261219120000Z".into();
        note.created = "D:20261219110000Z".into();
        note.nm = "note-root-1".into();
        s1.add(note).unwrap();

        let mut reply = Annot::new(0, Kind::Note);
        reply.rect = [100.0, 700.0, 120.0, 720.0];
        reply.color = [1.0, 0.8, 0.0];
        reply.author = "Bob".into();
        reply.contents = "Looks good to me!".into();
        reply.modified = "D:20261219123000Z".into();
        reply.nm = "note-reply-1".into();
        reply.in_reply_to = Some("note-root-1".into());
        reply.reply_type = Some("R".into());
        s1.add(reply).unwrap();

        let mut hl = Annot::new(0, Kind::Highlight);
        hl.quads = vec![[72.0, 680.0, 220.0, 680.0, 72.0, 668.0, 220.0, 668.0]];
        hl.fit_rect();
        hl.color = [1.0, 1.0, 0.0];
        hl.author = "Alice".into();
        hl.nm = "hl-1".into();
        s1.add(hl).unwrap();

        let mut sq = Annot::new(0, Kind::Square);
        sq.rect = [250.0, 500.0, 350.0, 580.0];
        sq.color = [0.8, 0.1, 0.1];
        sq.fill = Some([0.9, 0.9, 0.2]);
        sq.width = 2.0;
        sq.nm = "sq-1".into();
        s1.add(sq).unwrap();

        // Export comments to XFDF.
        let xfdf = export_comments_xfdf(&s1).unwrap();
        assert!(xfdf.contains("inreplyto=\"note-root-1\""), "{xfdf}");
        assert!(xfdf.contains("Please review this paragraph."), "{xfdf}");
        assert!(xfdf.contains("Looks good to me!"), "{xfdf}");

        // Import into a clean document in ONE undo step.
        let mut s2 = Session::open(&dst_path).unwrap();
        let rep = import_session(&mut s2, xfdf.as_bytes()).unwrap();
        assert_eq!(rep.comments, 4, "{rep:?}");
        assert_eq!(s2.list(0).len(), 4);

        // Re-export and check geometry, authors, dates, colours and reply links survived.
        let xfdf2 = export_comments_xfdf(&s2).unwrap();
        assert!(xfdf2.contains("inreplyto=\"note-root-1\""), "{xfdf2}");
        assert!(xfdf2.contains("title=\"Alice\"") && xfdf2.contains("title=\"Bob\""), "{xfdf2}");
        assert!(xfdf2.contains("D:20261219120000Z"), "{xfdf2}");
        assert!(xfdf2.contains("Looks good to me!"), "{xfdf2}");
        assert!(xfdf2.contains("<highlight") && xfdf2.contains("<square"), "{xfdf2}");

        // One Ctrl+Z undoes the entire import.
        s2.undo().unwrap();
        assert!(s2.list(0).is_empty(), "single undo removes all imported comments");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn imports_acrobat_xfdf_comments_with_replies() {
        let dir = std::env::temp_dir().join(format!("edits-craft-acrobat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("blank.pdf");
        std::fs::write(&path, blank_pdf(595.0, 842.0, 1, None)).unwrap();

        let acrobat_xfdf = r##"<?xml version="1.0" encoding="UTF-8"?>
<xfdf xmlns="http://ns.adobe.com/xfdf/" xml:space="preserve">
  <annots>
    <text page="0" rect="72,700,92,720" color="#FFCC00" title="Reviewer" name="acro-1" date="D:20260501100000Z" creationdate="D:20260501090000Z" icon="Comment">
      <contents>Check totals on page 1.</contents>
    </text>
    <text page="0" rect="72,700,92,720" color="#FFCC00" title="Author" name="acro-2" inreplyto="acro-1" replyType="R" date="D:20260501110000Z">
      <contents>Fixed, thanks!</contents>
    </text>
    <line page="0" rect="100,600,300,620" start="100,610" end="300,610" tail="ClosedArrow" color="#CC0000" width="2" name="acro-3" title="Reviewer"/>
  </annots>
</xfdf>"##;

        let mut s = Session::open(&path).unwrap();
        let rep = import_session(&mut s, acrobat_xfdf.as_bytes()).unwrap();
        assert_eq!(rep.comments, 3, "{rep:?}");
        let list = s.list(0);
        let root = list.iter().find(|l| l.annot.nm == "acro-1").unwrap();
        assert_eq!(root.annot.author, "Reviewer");
        assert_eq!(root.annot.created, "D:20260501090000Z");
        assert_eq!(root.annot.modified, "D:20260501100000Z");
        assert_eq!(root.annot.contents, "Check totals on page 1.");
        let rep_annot = list.iter().find(|l| l.annot.nm == "acro-2").unwrap();
        assert_eq!(rep_annot.annot.in_reply_to.as_deref(), Some("acro-1"));
        let arrow = list.iter().find(|l| l.annot.nm == "acro-3").unwrap();
        assert_eq!(arrow.annot.kind, Kind::Line);
        assert!(arrow.annot.arrow);

        // Re-exporting preserves the reply link.
        let back = export_comments_xfdf(&s).unwrap();
        assert!(back.contains("inreplyto=\"acro-1\""), "{back}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
