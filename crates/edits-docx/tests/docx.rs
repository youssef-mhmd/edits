//! Word documents through WordCraft's libraries (M15).

use edits_docx::DocxDoc;

fn temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("edits-docx-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

#[test]
fn a_written_document_reads_back_and_lays_out() {
    let doc = DocxDoc::from_text("Hello\nمرحبا بالعالم");
    let bytes = doc.to_docx().unwrap();
    assert!(bytes.starts_with(b"PK"), "a .docx is a zip package");
    let back = DocxDoc::from_bytes(&bytes, None).unwrap();
    let pdf = back.to_pdf().unwrap();
    assert!(pdf.starts_with(b"%PDF"));
    // PDFium reads it: one page, both lines in logical order.
    let path = temp("hello.pdf", &pdf);
    let engine = edits_core::Engine::start().unwrap();
    let info = engine.open(path, None).unwrap();
    assert_eq!(info.page_count, 1);
    let text = engine.page_text(info.doc, 0, 0).unwrap().text;
    assert!(text.contains("Hello"), "{text}");
    assert!(text.contains("مرحبا بالعالم"), "{text}");
}

#[test]
fn garbage_is_an_error_not_a_panic() {
    assert!(DocxDoc::from_bytes(b"not a zip", None).is_err());
    assert!(DocxDoc::from_bytes(b"PK\x03\x04broken", None).is_err());
}

use edits_docx::model::control::{ContentControl, ControlKind};
use edits_docx::model::para::{InlineObject, Paragraph};
use edits_docx::model::props::CharProps;
use edits_docx::model::table::{Cell, Row, Table};
use edits_docx::model::{Block, Document};
use std::sync::Arc;

fn para(text: &str, bold: bool) -> Arc<Block> {
    Arc::new(Block::Para(Paragraph::with_text(text, CharProps { bold: Some(bold), ..Default::default() })))
}

/// Two paragraphs, a 2x2 table, and a paragraph with a text control tagged `name`.
fn sample() -> DocxDoc {
    let mut d = Document::new();
    let cell = |t: &str| Cell { blocks: vec![para(t, false)], ..Default::default() };
    let table = Table {
        grid: vec![100.0, 100.0],
        rows: vec![
            Row { cells: vec![cell("Name"), cell("Grade")], ..Default::default() },
            Row { cells: vec![cell("Ali"), cell("A")], ..Default::default() },
        ],
        ..Default::default()
    };
    let mut form = Paragraph::with_text("Student: ", CharProps::default());
    let mut cc = ContentControl::new(ControlKind::Text { multi_line: false });
    cc.tag = "name".into();
    cc.title = "Student name".into();
    let n = form.text.len();
    form.insert_object(n, InlineObject::ControlStart { control: Box::new(cc) }, &CharProps::default()).unwrap();
    form.insert_object(form.text.len(), InlineObject::ControlEnd, &CharProps::default()).unwrap();
    d.body = vec![
        para("Report title", true),
        para("الاسم: ____", false),
        Arc::new(Block::Table(table)),
        Arc::new(Block::Para(form)),
    ];
    DocxDoc::from_document(d)
}

/// Written and read again, as saving and opening would.
fn round(d: &DocxDoc) -> DocxDoc {
    DocxDoc::from_bytes(&d.to_docx().unwrap(), None).unwrap()
}

#[test]
fn paragraphs_list_body_and_table_cells() {
    let d = sample();
    let p = d.paragraphs();
    let ids: Vec<&str> = p.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["0", "1", "2.0.0.0", "2.0.1.0", "2.1.0.0", "2.1.1.0", "3"]);
    assert_eq!(p[0].text, "Report title");
    assert!(!p[0].in_table && p[3].in_table);
    assert_eq!(p[5].text, "A");
}

#[test]
fn set_paragraph_keeps_the_look() {
    let mut d = sample();
    d.set_paragraph("0", "New title").unwrap();
    let back = round(&d);
    let p = back.document().para(edits_docx::model::StoryRef::Body, &edits_docx::model::Path::top(0)).unwrap();
    assert_eq!(p.plain_text(), "New title");
    assert_eq!(p.props_at(0).bold, Some(true), "the first character's look stays");
    d.set_paragraph("2.1.1.0", "B").unwrap();
    assert_eq!(d.paragraphs()[5].text, "B");
    assert!(d.set_paragraph("9", "x").is_err());
    assert!(d.set_paragraph("a.b", "x").is_err());
}

#[test]
fn replace_counts_and_keeps_arabic_order() {
    let mut d = sample();
    assert_eq!(d.replace("____", "علي", true, false).unwrap(), 1);
    assert_eq!(round(&d).paragraphs()[1].text, "الاسم: علي");
    assert_eq!(d.replace("ali", "Omar", true, false).unwrap(), 1, "case aside");
    assert_eq!(d.replace("ali", "Omar", true, true).unwrap(), 0, "case kept");
    assert_eq!(d.replace("zzz", "y", true, false).unwrap(), 0);
    assert!(d.replace("", "y", true, false).is_err());
}

#[test]
fn fields_fill_content_controls() {
    let mut d = sample();
    let f = d.fields();
    assert_eq!(f.len(), 1);
    assert_eq!((f[0].name.as_str(), f[0].kind.as_str()), ("name", "text"));
    d.set_field("name", "Ada").unwrap();
    let back = round(&d);
    assert_eq!(back.fields()[0].value, "Ada");
    assert_eq!(back.paragraphs()[6].text, "Student: Ada");
    // By title too; unknown names say so.
    d.set_field("Student name", "Grace").unwrap();
    assert_eq!(d.fields()[0].value, "Grace");
    assert!(d.set_field("nope", "x").unwrap_err().to_string().contains("nope"));
}

#[test]
fn one_change_one_undo_step() {
    let mut d = sample();
    assert!(!d.dirty() && !d.can_undo());
    d.set_paragraph("0", "One").unwrap();
    d.replace("Ali", "Omar", true, true).unwrap();
    assert!(d.dirty() && d.can_undo());
    assert!(d.undo());
    assert_eq!(d.paragraphs()[4].text, "Ali");
    assert!(d.undo());
    assert_eq!(d.paragraphs()[0].text, "Report title");
    assert!(!d.undo() && !d.dirty());
    assert!(d.redo());
    assert_eq!(d.paragraphs()[0].text, "One");
    d.mark_saved();
    assert!(!d.dirty() && d.can_undo());
    // A change after undo drops what could be redone.
    d.undo();
    d.set_paragraph("1", "x").unwrap();
    assert!(!d.can_redo());
    // A change that fails is no step.
    let at = d.can_undo();
    assert!(d.set_paragraph("99", "x").is_err());
    assert_eq!(d.can_undo(), at);
}

#[test]
fn a_protected_document_needs_its_password() {
    let plain = DocxDoc::from_text("Secret").to_docx().unwrap();
    let locked = wordcraft_docx::encrypt(&plain, "1234").unwrap();
    assert!(matches!(DocxDoc::from_bytes(&locked, None), Err(edits_docx::DocxError::Password)));
    assert!(matches!(DocxDoc::from_bytes(&locked, Some("nope")), Err(edits_docx::DocxError::Password)));
    let d = DocxDoc::from_bytes(&locked, Some("1234")).unwrap();
    assert_eq!(d.paragraphs()[0].text, "Secret");
}

#[test]
fn a_paragraph_is_removed_or_emptied_when_it_is_a_cells_only_one() {
    let mut d = sample();
    d.delete_paragraph("1").unwrap();
    let ids: Vec<String> = d.paragraphs().iter().map(|p| p.text.clone()).collect();
    assert_eq!(ids[0], "Report title");
    assert_eq!(ids[1], "Name", "the table moved up");
    // A cell keeps a paragraph: it is emptied.
    d.delete_paragraph("1.0.0.0").unwrap();
    assert_eq!(d.paragraphs()[1].text, "");
    assert_eq!(d.paragraphs()[1].id, "1.0.0.0");
    assert!(d.undo() && d.undo());
    assert_eq!(d.paragraphs()[1].text, "الاسم: ____");
}

#[test]
fn several_fields_are_one_step_and_none_change_when_one_fails() {
    let d = sample();
    // A second field: a check box.
    let mut cc = ContentControl::new(ControlKind::check_box());
    cc.tag = "agree".into();
    let mut p = Paragraph::with_text("Agreed: ", CharProps::default());
    let n = p.text.len();
    p.insert_object(n, InlineObject::ControlStart { control: Box::new(cc) }, &CharProps::default()).unwrap();
    p.insert_text(p.text.len(), "\u{2610}", &CharProps::default()).unwrap();
    p.insert_object(p.text.len(), InlineObject::ControlEnd, &CharProps::default()).unwrap();
    let mut doc = d.document().clone();
    doc.body.push(Arc::new(Block::Para(p)));
    let mut d = DocxDoc::from_document(doc);
    let pairs = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
    assert!(d.set_fields(&pairs(&[("name", "Ada"), ("agree", "maybe")])).is_err());
    assert!(!d.can_undo(), "nothing changed");
    assert_eq!(d.fields()[0].value, "");
    d.set_fields(&pairs(&[("name", "Ada"), ("agree", "true")])).unwrap();
    let back = round(&d);
    let f = back.fields();
    assert_eq!((f[0].value.as_str(), f[1].value.as_str()), ("Ada", "true"));
    assert!(back.paragraphs()[7].text.contains('\u{2612}'), "{}", back.paragraphs()[7].text);
    assert!(d.undo());
    assert_eq!(d.fields()[0].value, "");
    assert!(!d.can_undo(), "one step");
}
