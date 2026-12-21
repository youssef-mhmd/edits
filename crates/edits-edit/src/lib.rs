//! Editing: annotations as data, the undo history, appearance streams, and
//! a small PDF reader and incremental-update writer. No PDFium here: PDFium
//! renders the base file with the update this crate builds on top.

pub mod ap;
pub mod content;
#[doc(hidden)]
pub mod fixtures;
pub mod forms;
pub mod image;
pub mod model;
pub mod pdf;
pub mod report;
pub mod session;
mod textedit;

pub use model::{Annot, AnnotId, Kind, Measure, MeasureKind, pdf_date_now};
pub use report::{Excess, Fit, LayoutReport};
pub use session::{
    BookmarkOp, Caret, CaretLine, Clean, Cleaned, CompressLevel, Compressed, Decor, DocProperties, EditError,
    HiddenData, Item, ItemKind, LinkChange, Listed, LiveStep, ObjChange, OcrLayer, OcrWord, Properties, Protection,
    Recovery, Redacted, ScanLook, SecurityInfo, Session, SpanFormat, SpanView, Status, StylePatch, Substitution,
    TableItem, Target, TextItem, TextStyle, Viewport, blank_pdf, font_families, images_to_pdf, system_fonts,
    temp_path_for,
};
pub use textedit::write::is_edit_font;
