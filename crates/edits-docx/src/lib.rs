//! Word documents for edits (M15): read, fill, write and lay out `.docx` files
//! through WordCraft's own libraries (MIT OR Apache-2.0,
//! <https://github.com/storytold/wordcraft>): `wordcraft-docx` reads and
//! writes the package into a `wordcraft_doc::Document`, and `wordcraft-pdf`
//! lays the document out and writes it as a PDF, which edits shows with its
//! own viewer. WordCraft finds fonts installed on the system by itself;
//! Arabic is shaped by its layout (harfrust, a HarfBuzz port).
//!
//! Nothing here panics on a hostile file: WordCraft's readers are bounded and
//! answer errors, and a panic inside them is caught and answered as one.

use std::panic::{AssertUnwindSafe, catch_unwind};

mod fields;
mod history;
mod paras;

pub use fields::DocxField;
pub use paras::DocxPara;
/// WordCraft's document model, for building documents in tests and tools.
pub use wordcraft_doc as model;
pub use wordcraft_doc::Document;

/// Why a Word document could not be read, written or laid out.
#[derive(Debug, thiserror::Error)]
pub enum DocxError {
    #[error("could not read the Word document: {0}")]
    Read(String),
    #[error("could not write the Word document: {0}")]
    Write(String),
    #[error("could not lay out the Word document: {0}")]
    Layout(String),
    #[error("the Word document needs a password, or the password is wrong")]
    Password,
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// A change that cannot be made: a paragraph or field that is not there, a value refused.
    #[error("{0}")]
    Edit(String),
}

/// A Word document open in edits.
#[derive(Clone)]
pub struct DocxDoc {
    pub(crate) doc: Document,
    pub(crate) history: history::History,
}

/// Runs `f`, answering a panic inside WordCraft as an error.
fn guarded<T>(what: fn(String) -> DocxError, f: impl FnOnce() -> Result<T, DocxError>) -> Result<T, DocxError> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let msg = p
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "internal error".into());
        Err(what(msg))
    })
}

impl DocxDoc {
    /// Reads a `.docx` package; `password` for a protected one.
    pub fn from_bytes(bytes: &[u8], password: Option<&str>) -> Result<DocxDoc, DocxError> {
        if wordcraft_docx::is_encrypted(bytes) && password.is_none() {
            return Err(DocxError::Password);
        }
        guarded(DocxError::Read, || {
            let doc = wordcraft_docx::read_with_password(bytes, password).map_err(|e| {
                if wordcraft_docx::is_encrypted(bytes) { DocxError::Password } else { DocxError::Read(e.to_string()) }
            })?;
            Ok(DocxDoc::from_document(doc))
        })
    }

    /// A new document of plain paragraphs, one per line of `text`.
    pub fn from_text(text: &str) -> DocxDoc {
        DocxDoc::from_document(wordcraft_doc::edit::Fragment::from_text(text).to_document())
    }

    /// A document from WordCraft's model, as if just opened (nothing to undo, not changed).
    pub fn from_document(doc: Document) -> DocxDoc {
        DocxDoc { doc, history: history::History::default() }
    }

    /// The document as a `.docx` package.
    pub fn to_docx(&self) -> Result<Vec<u8>, DocxError> {
        guarded(DocxError::Write, || wordcraft_docx::write(&self.doc).map_err(|e| DocxError::Write(e.to_string())))
    }

    /// The document laid out as a PDF.
    pub fn to_pdf(&self) -> Result<Vec<u8>, DocxError> {
        guarded(DocxError::Layout, || {
            wordcraft_pdf::export(&self.doc, &wordcraft_pdf::PdfOptions::default())
                .map_err(|e| DocxError::Layout(e.to_string()))
        })
    }

    /// WordCraft's model of the document.
    pub fn document(&self) -> &Document {
        &self.doc
    }
}
