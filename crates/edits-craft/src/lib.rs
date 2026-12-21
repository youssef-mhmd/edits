//! The document as edits shows it, opened by PdfCraft's object layer
//! (`pdfcraft-cos`, M17), for the PdfCraft imports M18 to M26.
//!
//! What is on screen is the base file (as last saved) with the session's
//! incremental update appended: the bytes PDFium reads through
//! `pdf::Layered`. A paragraph open for typing is on screen as a hole, and is
//! here too; saving never writes it. Protected files are opened with the
//! session's password, so objects come back decrypted.
//!
//! The document is read only: [`Shown`] gives `&cos::Document` and nothing
//! that changes or saves it. Changes to the file go through the session.
//! PdfCraft's reader is never trusted not to panic on a hostile file: a panic
//! while opening is an error, not a crash.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use edits_edit::Session;
pub use pdfcraft_cos as cos;
use pdfcraft_cos::{CosError, Document, ObjRef, Object};

pub mod a11y;
pub mod audit;
pub mod export;
pub mod measure;
pub mod pdfa;
pub mod script;
pub mod script_worker;
pub mod sign;
pub mod xfa;
pub mod xfa_worker;
pub mod xfdf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read the file: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Cos(#[from] CosError),
    #[error(transparent)]
    Edit(#[from] edits_edit::EditError),
    #[error("the password is incorrect")]
    WrongPassword,
    #[error("{0}")]
    Sign(String),
    #[error("{0}")]
    Export(String),
    #[error("{0}")]
    Xfdf(String),
    #[error("{0}")]
    Audit(String),
    #[error("{0}")]
    Measure(String),
    #[error("{0}")]
    Xfa(String),
    #[error("PdfCraft's reader failed on this file")]
    Panicked,
}

/// A document opened by `pdfcraft-cos`, for reading only.
pub struct Shown {
    doc: Document,
}

impl std::ops::Deref for Shown {
    type Target = Document;
    fn deref(&self) -> &Document {
        &self.doc
    }
}

/// Opens `data` (a whole file) with `password` (an empty one is no
/// password).
pub fn open_bytes(data: Arc<Vec<u8>>, password: &str) -> Result<Shown, Error> {
    let password = (!password.is_empty()).then_some(password);
    match catch_unwind(AssertUnwindSafe(|| Document::open_with_password(data, password))) {
        Ok(Ok(doc)) => Ok(Shown { doc }),
        Ok(Err(e)) => Err(e.into()),
        Err(_) => Err(Error::Panicked),
    }
}

/// The session's document as on screen: its file with the update appended,
/// opened with its password.
pub fn open_session(session: &Session) -> Result<Shown, Error> {
    let mut data = std::fs::read(session.path())?;
    if let Some(tail) = session.tail() {
        data.extend_from_slice(&tail);
    }
    open_bytes(Arc::new(data), session.password())
}

/// Deepest page tree read; real files nest a few levels.
const MAX_DEPTH: usize = 64;

/// The page objects in order, by the page tree from the catalog's /Pages.
/// Loops and nodes that are not dictionaries are skipped, as viewers skip
/// them. A panic in the reader gives an empty list.
pub fn pages(doc: &Document) -> Vec<ObjRef> {
    catch_unwind(AssertUnwindSafe(|| {
        let mut out = Vec::new();
        let Some(root) = doc.root() else { return out };
        let catalog = doc.get(root);
        let Some(top) = catalog.as_dict().and_then(|d| d.get(b"Pages")).and_then(Object::as_ref) else {
            return out;
        };
        let mut seen = std::collections::HashSet::new();
        // Depth-first, children pushed in reverse so they come out in order.
        let mut stack = vec![(top, 0usize)];
        while let Some((r, depth)) = stack.pop() {
            if depth > MAX_DEPTH || !seen.insert(r) {
                continue;
            }
            let node = doc.get(r);
            let Some(d) = node.as_dict() else { continue };
            match d.get(b"Kids").and_then(Object::as_array) {
                Some(kids) if d.name(b"Type") != Some(b"Page") => {
                    stack.extend(kids.iter().rev().filter_map(Object::as_ref).map(|k| (k, depth + 1)));
                }
                _ => out.push(r),
            }
        }
        out
    }))
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use edits_edit::pdf::crypt::Permissions;
    use edits_edit::{Annot, Kind, Protection, blank_pdf};
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("edits-craft-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn annot_count(doc: &Document, page: ObjRef) -> usize {
        let p = doc.get(page);
        let Some(annots) = p.as_dict().and_then(|d| d.get(b"Annots")) else { return 0 };
        match annots {
            Object::Array(a) => a.len(),
            Object::Ref(r) => doc.get(*r).as_array().map_or(0, Vec::len),
            _ => 0,
        }
    }

    #[test]
    fn shows_the_update_as_the_screen_does() {
        let dir = temp_dir("update");
        let path = dir.join("three.pdf");
        std::fs::write(&path, blank_pdf(595.0, 842.0, 3, None)).unwrap();
        let mut s = Session::open(&path).unwrap();
        let before = open_session(&s).unwrap();
        let p = pages(&before);
        assert_eq!(p.len(), 3);
        assert_eq!(annot_count(&before, p[1]), 0);

        let mut a = Annot::new(1, Kind::Square);
        a.rect = [100.0, 100.0, 200.0, 200.0];
        s.add(a).unwrap();
        let after = open_session(&s).unwrap();
        let p = pages(&after);
        assert_eq!(p.len(), 3);
        assert_eq!(annot_count(&after, p[1]), 1, "the unsaved square is on page 2");
        // The file on disk is unchanged.
        let base = open_bytes(Arc::new(std::fs::read(&path).unwrap()), "").unwrap();
        assert_eq!(annot_count(&base, pages(&base)[1]), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opens_protected_files_with_the_sessions_password() {
        let dir = temp_dir("protected");
        let path = dir.join("plain.pdf");
        std::fs::write(&path, blank_pdf(595.0, 842.0, 2, None)).unwrap();
        let locked = dir.join("locked.pdf");
        let mut s = Session::open(&path).unwrap();
        let set = Protection::Set { user: "abc".into(), owner: "".into(), permissions: Permissions::default() };
        s.save_protected(&locked, &set).unwrap();
        assert_eq!(s.password(), "abc");

        let bytes = Arc::new(std::fs::read(&locked).unwrap());
        assert!(matches!(open_bytes(bytes.clone(), ""), Err(Error::Cos(CosError::NeedsPassword))));
        assert!(matches!(open_bytes(bytes, "wrong"), Err(Error::Cos(CosError::WrongPassword))));

        let mut a = Annot::new(0, Kind::Note);
        a.rect = [50.0, 700.0, 70.0, 720.0];
        a.contents = "سلام".into();
        s.add(a).unwrap();
        let doc = open_session(&s).unwrap();
        assert!(doc.security().is_some());
        let p = pages(&doc);
        assert_eq!(p.len(), 2);
        assert_eq!(annot_count(&doc, p[0]), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_what_is_not_a_pdf() {
        assert!(matches!(open_bytes(Arc::new(b"hello".to_vec()), ""), Err(Error::Cos(CosError::NotPdf))));
        assert!(matches!(open_bytes(Arc::new(Vec::new()), ""), Err(Error::Cos(CosError::NotPdf))));
    }

    #[test]
    fn page_tree_loops_end() {
        // Pages 2 0 R lists itself among its kids, after one real page.
        let pdf = b"%PDF-1.7\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
2 0 obj<</Type/Pages/Kids[3 0 R 2 0 R]/Count 1>>endobj\n\
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]>>endobj\n\
trailer<</Root 1 0 R/Size 4>>\n%%EOF\n";
        let doc = open_bytes(Arc::new(pdf.to_vec()), "").unwrap();
        assert_eq!(pages(&doc).len(), 1);
    }
}
