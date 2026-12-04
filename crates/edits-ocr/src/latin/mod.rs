//! English (Latin-script) OCR with PaddleOCR's PP-OCRv5 mobile models, as
//! RapidOCR 3.10.0 runs them (references in tests/ocr-en, written by
//! scripts/ocr-en-golden.py).

pub mod crop;
pub mod det;
pub mod page;
pub mod rec;

pub use crop::{Crop, crop};
pub use det::Detector;
pub use page::{AUTO_COVER, AUTO_FLOOR, AUTO_MARGIN, AUTO_RETRY, Latin};
pub use rec::{Recognizer, words};
