//! English (Latin-script) OCR with PaddleOCR's PP-OCRv5 mobile models, as
//! RapidOCR 3.10.0 runs them (references in tests/ocr-en, written by
//! scripts/ocr-en-golden.py).

pub mod det;

pub use det::Detector;
