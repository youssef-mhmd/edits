//! Editing text that is already on a page: reading paragraphs with their
//! style (`read`), the fonts to set new text in (`fonts`), breaking it into
//! lines (`breaks`) and writing it as content operators (`write`). The
//! `Session` methods are in `session/text.rs`.

pub(crate) mod breaks;
pub(crate) mod fonts;
pub(crate) mod read;
pub(crate) mod write;
