//! Editing text that is already on a page: the edit's data (`model`),
//! reading paragraphs with their style (`read`), the fonts to set new text
//! in (`fonts`), breaking it into lines (`breaks`), setting a block
//! (`set`), the reader's own splits and joins (`group`) and writing it as
//! content operators (`write`). The `Session` methods are in
//! `session/text.rs` and `session/live.rs`.

pub(crate) mod breaks;
pub(crate) mod caret;
pub(crate) mod fonts;
pub(crate) mod group;
pub(crate) mod local;
pub(crate) mod model;
pub(crate) mod preview;
pub(crate) mod read;
pub(crate) mod set;
pub(crate) mod spans;
pub(crate) mod write;
