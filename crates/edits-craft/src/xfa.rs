//! Dynamic XFA forms (M25): a PDF shell around an XML template that only
//! Adobe's apps lay out; every other reader shows a placeholder page.
//! [`convert`] lays the template out with PdfCraft's `pdfcraft-xfa` into
//! ordinary pages and AcroForm fields holding the data's values, takes the
//! XFA out (the copy is a plain form in every reader) and writes the whole
//! file anew. The original is never touched: the app opens the copy.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use pdfcraft_cos::{Document, SaveOptions};
use pdfcraft_xfa as xfa;

use crate::{Error, open_bytes};

/// Most warnings kept from one conversion.
const MAX_WARNINGS: usize = 50;

/// A converted form.
#[derive(Debug)]
pub struct Converted {
    /// The whole new file.
    pub bytes: Vec<u8>,
    pub pages: usize,
    pub fields: usize,
    /// What PdfCraft approximated or left out.
    pub warnings: Vec<String>,
    /// Full names of the fields whose value the standard fonts can't draw:
    /// edits draws them again.
    pub redraw: Vec<String>,
}

/// Converts a dynamic XFA form (`data`, the whole file, opened with
/// `password`). `Ok(None)`: not a dynamic XFA form (no XFA, a static XFA
/// form with fields of its own, or a signed one). A panic inside PdfCraft
/// is [`Error::Panicked`].
pub fn convert(data: Arc<Vec<u8>>, password: &str) -> Result<Option<Converted>, Error> {
    let mut doc = open_bytes(data, password)?.doc;
    match catch_unwind(AssertUnwindSafe(move || convert_doc(&mut doc))) {
        Ok(r) => r,
        Err(_) => Err(Error::Panicked),
    }
}

fn convert_doc(doc: &mut Document) -> Result<Option<Converted>, Error> {
    if !xfa::is_dynamic(doc) {
        return Ok(None);
    }
    let fail = |e: xfa::XfaError| Error::Xfa(e.to_string());
    let packets =
        xfa::read_packets(doc).map_err(fail)?.ok_or_else(|| Error::Xfa("the form has no XFA packets".into()))?;
    if packets.xdp.trim().is_empty() {
        return Err(Error::Xfa("the XFA packets hold no template".into()));
    }
    // As `pdfcraft_xfa::render_into` lays a form out, step by step, so the
    // laid-out form can be looked at before it is written.
    let (mut tpl, mut warnings) = xfa::parse(&packets.xdp).map_err(fail)?;
    warnings.extend(xfa::linked_images::resolve(&mut tpl, doc));
    let data = xfa::parse_datasets(&packets.xdp);
    let ov = xfa::overrides(doc);
    let laid = xfa::apply_overrides(&tpl, &ov);
    let form = xfa::layout::layout_with_overrides(&laid, data.as_ref(), &ov).map_err(fail)?;
    if form.pages.is_empty() || form.pages.iter().all(|p| p.items.is_empty()) {
        return Err(Error::Xfa("the template laid out to no pages".into()));
    }
    warnings.extend(form.warnings.iter().cloned());
    let written = xfa::pdf::write_form(doc, &form).map_err(fail)?;
    warnings.extend(written.warnings);
    if written.usage_rights {
        warnings.push("Adobe Reader's usage rights were taken off: laying the form out voids them.".into());
    }
    xfa::strip(doc).map_err(fail)?;
    // PdfCraft draws every widget; values its standard fonts can't hold
    // (Arabic, say) are drawn again by edits.
    let mut redraw = Vec::new();
    for f in pdfcraft_forms::fields(doc) {
        if f.value.iter().any(|v| pdfcraft_fonts::first_undrawable(v).is_some()) {
            redraw.push(f.name.clone());
        }
        if let Err(e) = pdfcraft_forms::redraw_field(doc, &f.name) {
            warnings.push(format!("{}: {e}", f.name));
        }
    }
    let bytes = pdfcraft_cos::write_full(doc, &SaveOptions::default())?;
    let mut seen = std::collections::HashSet::new();
    warnings.retain(|w| seen.insert(w.clone()));
    warnings.truncate(MAX_WARNINGS);
    Ok(Some(Converted { bytes, pages: written.pages, fields: written.fields, warnings, redraw }))
}

/// Forms for tests and `edits-bench xfa-fixtures`.
#[doc(hidden)]
pub mod samples {
    /// A dynamic XFA shell (one placeholder page, `/NeedsRendering`) around `xdp`.
    pub fn shell(xdp: &str) -> Vec<u8> {
        pdfcraft_xfa::fixtures::shell(xdp)
    }

    /// A static XFA form: AcroForm fields of its own beside the template.
    pub fn static_form() -> Vec<u8> {
        pdfcraft_xfa::fixtures::static_shell("<form1><page1><name>Static</name></page1></form1>")
    }

    /// A one-page form: a title, a text field, a check box and a drop-down,
    /// filled from its data.
    pub fn fields_xdp() -> String {
        xdp(
            r#"<draw name="title" w="7in" h="0.4in"><value><text>Application</text></value><font typeface="Arial" size="14pt"/></draw>
  <field name="name" w="4in" h="0.4in"><ui><textEdit/></ui><caption placement="left" reserve="1in"><value><text>Name</text></value></caption></field>
  <field name="agree" w="3in" h="0.3in"><ui><checkButton/></ui><items><integer>1</integer><integer>0</integer></items><caption placement="right" reserve="2in"><value><text>I agree</text></value></caption></field>
  <field name="country" w="4in" h="0.4in"><ui><choiceList/></ui><caption placement="left" reserve="1in"><value><text>Country</text></value></caption><items><text>Canada</text><text>France</text></items></field>"#,
            "<name>Ada Lovelace</name><agree>1</agree><country>France</country>",
        )
    }

    /// An Arabic form: an Arabic heading set right to left and a text field
    /// whose data is Arabic.
    pub fn arabic_xdp() -> String {
        xdp(
            r#"<draw name="title" w="7in" h="0.4in"><value><text>الاسم الكامل</text></value><font typeface="Arial" size="14pt"/><para hAlign="right"/></draw>
  <field name="name" w="4in" h="0.4in"><ui><textEdit/></ui><caption placement="left" reserve="1in"><value><text>Name</text></value></caption></field>"#,
            "<name>محمد</name>",
        )
    }

    /// A template with nothing to lay out.
    pub fn empty_xdp() -> String {
        r#"<xdp:xdp xmlns:xdp="http://ns.adobe.com/xdp/"><template xmlns="http://www.xfa.org/schema/xfa-template/3.3/"></template></xdp:xdp>"#.into()
    }

    /// `body` inside `form1.page1` on a letter page, with `data` under
    /// `form1/page1` in the datasets.
    pub fn xdp(body: &str, data: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<xdp:xdp xmlns:xdp="http://ns.adobe.com/xdp/">
<template xmlns="http://www.xfa.org/schema/xfa-template/3.3/">
<subform name="form1" layout="tb">
 <pageSet><pageArea name="p"><contentArea x="0.5in" y="0.5in" w="7.5in" h="10in"/><medium short="8.5in" long="11in"/></pageArea></pageSet>
 <subform name="page1" layout="tb">
  {body}
 </subform>
</subform>
</template>
<xfa:datasets xmlns:xfa="http://www.xfa.org/schema/xfa-data/1.0/"><xfa:data><form1><page1>{data}</page1></form1></xfa:data></xfa:datasets>
</xdp:xdp>
"#
        )
    }
}

#[cfg(test)]
mod tests {
    use super::samples::*;
    use super::*;
    use edits_edit::Session;
    use edits_edit::forms::{FieldValue, has_xfa};
    use edits_edit::pdf::PdfFile;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("edits-xfa-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn converted(xdp: &str) -> Converted {
        convert(Arc::new(shell(xdp)), "").unwrap().expect("a dynamic form")
    }

    fn value(s: &mut Session, name: &str) -> FieldValue {
        let all = s.fields().unwrap();
        let names: Vec<String> = all.iter().map(|f| format!("{}={:?}", f.field.name, f.field.value)).collect();
        let f = all.into_iter().find(|f| f.field.name.ends_with(name)).unwrap_or_else(|| panic!("{name} in {names:?}"));
        f.field.value
    }

    #[test]
    fn dynamic_form_converts() {
        let c = converted(&fields_xdp());
        assert!(c.pages >= 1, "{c:?}");
        assert!(c.fields >= 3, "{} fields", c.fields);
        let file = PdfFile::open(c.bytes.clone()).unwrap();
        assert!(!has_xfa(&file), "the copy has no XFA");
        assert!(!String::from_utf8_lossy(&c.bytes).contains("NeedsRendering"));
        let dir = temp_dir("dynamic");
        let path = dir.join("copy.pdf");
        std::fs::write(&path, &c.bytes).unwrap();
        let mut s = Session::open(&path).unwrap();
        assert_eq!(value(&mut s, "name"), FieldValue::Text("Ada Lovelace".into()));
        assert!(matches!(value(&mut s, "agree"), FieldValue::State(Some(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn static_form_is_not_converted() {
        assert!(convert(Arc::new(static_form()), "").unwrap().is_none());
    }

    #[test]
    fn not_a_form_is_not_converted() {
        let blank = edits_edit::blank_pdf(595.0, 842.0, 1, None);
        assert!(convert(Arc::new(blank), "").unwrap().is_none());
    }

    #[test]
    fn empty_template_is_refused() {
        assert!(convert(Arc::new(shell(&empty_xdp())), "").is_err());
    }

    #[test]
    fn garbage_template_is_refused() {
        let x = fields_xdp();
        assert!(convert(Arc::new(shell(&x[..x.len() / 2])), "").is_err());
    }

    #[test]
    fn protected_form_stays_encrypted() {
        use edits_edit::Protection;
        use edits_edit::pdf::crypt::Permissions;
        let dir = temp_dir("protected");
        let plain = dir.join("plain.pdf");
        std::fs::write(&plain, shell(&fields_xdp())).unwrap();
        let locked = dir.join("locked.pdf");
        let mut s = Session::open(&plain).unwrap();
        let set = Protection::Set { user: "pw".into(), owner: "".into(), permissions: Permissions::default() };
        s.save_protected(&locked, &set).unwrap();
        let c = convert(Arc::new(std::fs::read(&locked).unwrap()), "pw").unwrap().expect("converted");
        assert!(String::from_utf8_lossy(&c.bytes).contains("/Encrypt"));
        assert!(open_bytes(Arc::new(c.bytes.clone()), "").is_err(), "needs the password");
        let copy = dir.join("copy.pdf");
        std::fs::write(&copy, &c.bytes).unwrap();
        let mut s = Session::open_with_password(&copy, "pw").unwrap();
        assert_eq!(value(&mut s, "name"), FieldValue::Text("Ada Lovelace".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
