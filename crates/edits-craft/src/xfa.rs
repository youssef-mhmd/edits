//! Dynamic XFA forms (M25): a PDF shell around an XML template that only
//! Adobe's apps lay out; every other reader shows a placeholder page.
//! [`convert`] lays the template out with PdfCraft's `pdfcraft-xfa` into
//! ordinary pages and AcroForm fields holding the data's values, takes the
//! XFA out (the copy is a plain form in every reader) and writes the whole
//! file anew. The original is never touched: the app opens the copy.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use pdfcraft_cos::{Dict, Document, ObjRef, Object, PdfString, SaveOptions, Stream};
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
    let fail = |e: xfa::XfaError| Error::Xfa(e.to_string());
    // A form that would be laid out but whose packets can't be read (too
    // large, say) is refused with the reason, not passed over in silence.
    if let Some(shape) = xfa::xfa_shape(doc)
        && !shape.laid_out
        && (shape.needs_rendering || !shape.has_fields)
    {
        xfa::read_packets(doc).map_err(fail)?;
    }
    if !xfa::is_dynamic(doc) {
        return Ok(None);
    }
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
    // The form's printed text the standard fonts can't draw (Arabic, say)
    // is taken out here and drawn by edits once the pages exist.
    let mut form = form;
    let lines = take_unlatin(&mut form);
    let written = xfa::pdf::write_form(doc, &form).map_err(fail)?;
    let pages = crate::pages(doc);
    for (i, page_lines) in lines.iter().enumerate() {
        if page_lines.is_empty() {
            continue;
        }
        let (Some(&page), Some(laid)) = (pages.get(i), form.pages.get(i)) else { continue };
        draw_lines(doc, page, laid.height, page_lines)?;
    }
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
    settle_appearances(doc, &mut redraw)?;
    let bytes = pdfcraft_cos::write_full(doc, &SaveOptions::default())?;
    let mut seen = std::collections::HashSet::new();
    warnings.retain(|w| seen.insert(w.clone()));
    warnings.truncate(MAX_WARNINGS);
    Ok(Some(Converted { bytes, pages: written.pages, fields: written.fields, warnings, redraw }))
}

/// Every field PdfCraft drew with `?` (its mark on a widget) goes to
/// `redraw`, for edits to draw again, and the marks come off. So does the
/// form's /NeedAppearances that PdfCraft set for them: with it on, readers
/// build their own appearance (PDFium's has no shaping) over edits' one.
fn settle_appearances(doc: &mut Document, redraw: &mut Vec<String>) -> Result<(), Error> {
    for f in pdfcraft_forms::fields(doc) {
        for w in &f.widgets {
            if doc.get(w.obj).as_dict().is_some_and(|d| pdfcraft_fonts::undrawn_mark(d).is_some()) {
                if !redraw.contains(&f.name) {
                    redraw.push(f.name.clone());
                }
                doc.update_dict(w.obj, |d| pdfcraft_fonts::set_undrawn_mark(d, None))?;
            }
        }
    }
    let Some(root) = doc.root() else { return Ok(()) };
    match doc.get(root).as_dict().and_then(|c| c.get(b"AcroForm").cloned()) {
        Some(Object::Ref(r)) => doc.update_dict(r, |d| {
            d.remove(b"NeedAppearances");
        })?,
        Some(Object::Dict(mut af)) => {
            if af.remove(b"NeedAppearances").is_some() {
                doc.update_dict(root, |c| c.set(b"AcroForm".to_vec(), Object::Dict(af)))?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// What converting a form to a file gave.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Report {
    pub pages: usize,
    pub fields: usize,
    pub warnings: Vec<String>,
}

/// Converts the dynamic XFA form at `src` into a file at `out`, written
/// through `out.part` and renamed, with the values PdfCraft's fonts can't
/// draw drawn again by edits. `Ok(None)`: not a dynamic XFA form, nothing
/// written. `src` is only read.
pub fn convert_file(src: &std::path::Path, password: &str, out: &std::path::Path) -> Result<Option<Report>, Error> {
    let data = Arc::new(std::fs::read(src)?);
    let Some(c) = convert(data, password)? else { return Ok(None) };
    let mut part = out.as_os_str().to_owned();
    part.push(".part");
    let part = std::path::PathBuf::from(part);
    let done = (|| -> Result<(), Error> {
        std::fs::write(&part, &c.bytes)?;
        if c.redraw.is_empty() {
            std::fs::rename(&part, out)?;
            return Ok(());
        }
        let pdf = |e: edits_edit::pdf::PdfError| Error::Xfa(e.to_string());
        let mut s = if password.is_empty() {
            edits_edit::Session::open(&part).map_err(pdf)?
        } else {
            edits_edit::Session::open_with_password(&part, password).map_err(pdf)?
        };
        let ids: Vec<_> = s
            .fields()
            .map_err(pdf)?
            .into_iter()
            .filter(|f| c.redraw.contains(&f.field.name))
            .map(|f| f.field.obj)
            .collect();
        s.redraw_fields(&ids)?;
        s.save(out)?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&part);
    if done.is_err() {
        let _ = std::fs::remove_file(out);
    }
    done?;
    Ok(Some(Report { pages: c.pages, fields: c.fields, warnings: c.warnings }))
}

/// A line of the form's printed text that the standard fonts can't draw,
/// in PdfCraft's page coordinates (points, y down from the top).
#[derive(Debug, Clone, PartialEq)]
pub struct UnLine {
    /// Left of the first span and right of the last, as PdfCraft measured them.
    pub x0: f64,
    pub x1: f64,
    pub baseline: f64,
    /// The spans joined in reading order (PdfCraft places words in logical order).
    pub text: String,
    pub size: f64,
    pub color: [f64; 3],
    pub bold: bool,
}

/// Takes out of `form` every line of text with a character the standard
/// fonts can't draw, page by page. A line is a run of text items one after
/// another on one baseline, each starting near where the last ended.
pub fn take_unlatin(form: &mut xfa::Form) -> Vec<Vec<UnLine>> {
    let mut out = Vec::with_capacity(form.pages.len());
    for page in &mut form.pages {
        let mut lines = Vec::new();
        let mut drop = vec![false; page.items.len()];
        let mut run: Vec<usize> = Vec::new();
        let flush = |run: &mut Vec<usize>, items: &[xfa::Item], drop: &mut Vec<bool>, lines: &mut Vec<UnLine>| {
            let spans: Vec<&xfa::text::Span> = run
                .iter()
                .filter_map(|&i| match &items[i] {
                    xfa::Item::Text(s) => Some(s),
                    _ => None,
                })
                .collect();
            if spans.iter().any(|s| pdfcraft_fonts::first_undrawable(&s.text).is_some()) {
                lines.push(line_of(&spans));
                for &i in run.iter() {
                    drop[i] = true;
                }
            }
            run.clear();
        };
        for (i, item) in page.items.iter().enumerate() {
            let xfa::Item::Text(s) = item else {
                flush(&mut run, &page.items, &mut drop, &mut lines);
                continue;
            };
            let follows = run.last().is_some_and(|&j| match &page.items[j] {
                xfa::Item::Text(p) => {
                    let end = p.x + span_width(p);
                    (p.baseline - s.baseline).abs() < 0.5 && s.x >= p.x && s.x - end < 1.5 * s.face.size
                }
                _ => false,
            });
            if !follows {
                flush(&mut run, &page.items, &mut drop, &mut lines);
            }
            run.push(i);
        }
        flush(&mut run, &page.items, &mut drop, &mut lines);
        let mut k = 0;
        page.items.retain(|_| {
            k += 1;
            !drop[k - 1]
        });
        out.push(lines);
    }
    out
}

fn span_width(s: &xfa::text::Span) -> f64 {
    pdfcraft_fonts::helvetica_width(&s.text, s.face.size) * s.face.h_scale
}

fn line_of(spans: &[&xfa::text::Span]) -> UnLine {
    let mut text = String::new();
    let mut end: Option<f64> = None;
    for s in spans {
        if let Some(e) = end
            && s.x - e > 0.15 * s.face.size
            && !text.ends_with(' ')
            && !s.text.starts_with(' ')
        {
            text.push(' ');
        }
        text.push_str(&s.text);
        end = Some(s.x + span_width(s));
    }
    let first = spans[0];
    UnLine {
        x0: first.x,
        x1: end.unwrap_or(first.x),
        baseline: first.baseline,
        text: text.trim().to_string(),
        size: first.face.size,
        color: first.face.color,
        bold: first.face.bold,
    }
}

/// Draws `lines` on `page` (PdfCraft's height `h` turns its y round) in
/// edits' own type: shaped, right to left where the text is, in IBM Plex
/// Sans Arabic (bold where the form says so). Each line sits on its
/// baseline, from its left edge, or ending at its right edge when it reads
/// right to left.
pub fn draw_lines(doc: &mut Document, page: ObjRef, h: f64, lines: &[UnLine]) -> Result<(), Error> {
    use edits_text::{DEFAULT_BOLD, DEFAULT_FONT, Style, layout_with, paint, pdf_text_fonts};
    let layouts: Vec<edits_text::Layout> = lines
        .iter()
        .map(|l| {
            let style = Style {
                font: if l.bold { DEFAULT_BOLD } else { DEFAULT_FONT },
                size: l.size as f32,
                ..Style::default()
            };
            // Start: from the left edge, or to the right edge for right to left.
            layout_with(&l.text, &style, 0.0)
        })
        .collect();
    let paints: Vec<[String; 1]> =
        lines.iter().map(|l| [paint([l.color[0] as f32, l.color[1] as f32, l.color[2] as f32])]).collect();
    let blocks: Vec<edits_text::BlockRef> = lines
        .iter()
        .zip(&layouts)
        .zip(&paints)
        .map(|((l, lay), p)| {
            let top = (h - l.baseline) as f32 + lay.first_baseline();
            (lay, l.x0 as f32, top, (l.x1 - l.x0).max(0.0) as f32, p.as_slice())
        })
        .collect();
    let (ops, fonts) = pdf_text_fonts(&[blocks.as_slice()], "EditsX");
    let ops = ops.into_iter().next().unwrap_or_default();
    let mut font_dict = Dict::new();
    for (res, f) in &fonts {
        let r = edits_edit::session::font_objects(f, true, &mut |o| {
            let r = doc.add(to_cos(o));
            (r.num, r.generation)
        });
        font_dict.set(res.as_bytes().to_vec(), Object::Ref(ObjRef::new(r.0, r.1)));
    }
    let content = doc.add(Object::Stream(Stream::from_raw(Dict::new(), format!("q\n{ops}Q\n").into_bytes())));
    let page_dict =
        doc.get(page).as_dict().cloned().ok_or_else(|| Error::Xfa("a laid-out page is not a dictionary".into()))?;
    // The page's fonts with edits' added, written into the page itself.
    let mut res =
        page_dict.get(b"Resources").map(|r| doc.resolve(r)).and_then(|r| r.as_dict().cloned()).unwrap_or_default();
    let mut page_fonts =
        res.get(b"Font").map(|f| doc.resolve(f)).and_then(|f| f.as_dict().cloned()).unwrap_or_default();
    for (k, v) in font_dict.iter() {
        page_fonts.set(k.clone(), v.clone());
    }
    res.set(b"Font".to_vec(), Object::Dict(page_fonts));
    let contents = match page_dict.get(b"Contents") {
        Some(Object::Array(a)) => {
            let mut a = a.clone();
            a.push(Object::Ref(content));
            a
        }
        Some(c @ Object::Ref(_)) => match &*doc.resolve(c) {
            Object::Array(a) => {
                let mut a = a.clone();
                a.push(Object::Ref(content));
                a
            }
            _ => vec![c.clone(), Object::Ref(content)],
        },
        _ => vec![Object::Ref(content)],
    };
    doc.update_dict(page, |d| {
        d.set(b"Resources".to_vec(), Object::Dict(res));
        d.set(b"Contents".to_vec(), Object::Array(contents));
    })?;
    Ok(())
}

/// An object of edits' writer as PdfCraft's.
fn to_cos(o: edits_edit::pdf::object::Obj) -> Object {
    use edits_edit::pdf::object::Obj;
    let dict = |d: edits_edit::pdf::object::Dict| {
        let mut out = Dict::new();
        for (k, v) in d.0 {
            out.set(k, to_cos(v));
        }
        out
    };
    match o {
        Obj::Null => Object::Null,
        Obj::Bool(b) => Object::Bool(b),
        Obj::Int(i) => Object::Int(i),
        Obj::Real(r) => Object::Real(r),
        Obj::Name(n) => Object::Name(n),
        Obj::Str(s) => Object::String(PdfString::literal(s)),
        Obj::Array(a) => Object::Array(a.into_iter().map(to_cos).collect()),
        Obj::Dict(d) => Object::Dict(dict(d)),
        Obj::Stream(d, data) => Object::Stream(Stream::from_raw(dict(d), data)),
        Obj::Ref((n, g)) => Object::Ref(ObjRef::new(n, g)),
    }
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

    /// PdfCraft's own sample of every field kind (choice lists, password,
    /// signature, image, barcode, a calculated field).
    pub fn kinds_xdp() -> String {
        pdfcraft_xfa::fixtures::fields_template("")
    }

    /// PdfCraft's sample form with a table of `rows` rows that runs onto
    /// more pages, its header repeated.
    pub fn rows_xdp(rows: usize) -> String {
        pdfcraft_xfa::fixtures::template(rows)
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
    fn arabic_captions_are_drawn() {
        let c = converted(&arabic_xdp());
        let dir = temp_dir("arabic");
        let path = dir.join("copy.pdf");
        std::fs::write(&path, &c.bytes).unwrap();
        let s = Session::open(&path).unwrap();
        let text: Vec<String> = s.paragraphs(0).unwrap().into_iter().map(|p| p.text).collect();
        assert!(text.iter().any(|t| t.contains("الاسم الكامل")), "{text:?}");
        assert!(!text.iter().any(|t| t.contains('?')), "{text:?}");
        assert!(c.redraw.iter().any(|n| n.ends_with("name")), "{:?}", c.redraw);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn arabic_value_gets_edits_appearance() {
        let dir = temp_dir("value");
        let src = dir.join("form.pdf");
        let original = shell(&arabic_xdp());
        std::fs::write(&src, &original).unwrap();
        let out = dir.join("copy.pdf");
        let r = convert_file(&src, "", &out).unwrap().expect("converted");
        assert!(r.fields >= 1);
        assert_eq!(std::fs::read(&src).unwrap(), original, "the original is untouched");
        assert!(!dir.join("copy.pdf.part").exists());
        let mut s = Session::open(&out).unwrap();
        assert_eq!(value(&mut s, "name"), FieldValue::Text("محمد".into()));
        let f = PdfFile::open(std::fs::read(&out).unwrap()).unwrap();
        let field = edits_edit::forms::read_fields(&f).unwrap().into_iter().find(|x| x.name.ends_with("name")).unwrap();
        let w = f.get(field.widgets[0].obj).unwrap();
        let ap = f.resolve(w.as_dict().unwrap().get(b"AP").unwrap()).unwrap();
        let n = f.resolve(ap.as_dict().unwrap().get(b"N").unwrap()).unwrap();
        let edits_edit::pdf::Obj::Stream(d, _) = n else { panic!("no appearance stream") };
        let res = f.resolve(d.get(b"Resources").unwrap()).unwrap();
        let fonts = f.resolve(res.as_dict().unwrap().get(b"Font").unwrap()).unwrap();
        assert!(fonts.as_dict().unwrap().get(b"EditsF0").is_some(), "drawn by edits");
        // Readers must keep edits' appearance, not build their own unshaped one.
        let root = f.resolve(f.trailer.get(b"Root").unwrap()).unwrap();
        let acro = f.resolve(root.as_dict().unwrap().get(b"AcroForm").unwrap()).unwrap();
        let need = acro.as_dict().unwrap().get(b"NeedAppearances").map(|o| f.resolve(o).unwrap());
        assert!(!matches!(need, Some(edits_edit::pdf::Obj::Bool(true))), "NeedAppearances left on");
        assert!(w.as_dict().unwrap().get(b"PCUndrawn").is_none(), "PdfCraft's mark left in the copy");
        assert!(convert_file(&dir.join("missing.pdf"), "", &dir.join("x.pdf")).is_err());
        let blank = dir.join("blank.pdf");
        std::fs::write(&blank, edits_edit::blank_pdf(595.0, 842.0, 1, None)).unwrap();
        assert!(convert_file(&blank, "", &dir.join("y.pdf")).unwrap().is_none());
        assert!(!dir.join("y.pdf").exists());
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
    fn oversized_packet_is_refused_with_a_reason() {
        let huge = format!("<!--{}-->", "x".repeat(65 << 20));
        let e = convert(Arc::new(shell(&xdp(&huge, ""))), "").unwrap_err();
        assert!(e.to_string().contains("limit"), "{e}");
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
