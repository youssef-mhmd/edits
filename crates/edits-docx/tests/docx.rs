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
