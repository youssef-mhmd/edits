//! Generic versioned document-wide values and mutation effects for [`Session`].
//!
//! `Effect` replaces the side-channel `layout_changed` and `redraw` flags:
//! every mutator returns what the renderer and UI must refresh.
//! `Versioned<T>` backs document-wide undoable values (`outline`, `props`,
//! `catalog_meta`) with one history representation and one `Command::Version`.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// What a [`super::Session`] mutation changed, in current page indexes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Effect {
    /// Page indexes whose annotations, form fields, or paragraph groupings
    /// changed (re-drawn from the existing page layout).
    pub pages: Vec<u32>,
    /// Page indexes whose underlying page content or live hole changed
    /// (overlay text index invalidated and tiles redrawn).
    pub redraw: Vec<u32>,
    /// Page count, order, rotation, crop, or flattened state changed
    /// (viewer must rebuild its page list via `set_overlay_pages`).
    pub layout: bool,
    /// Form fields or flattened state changed.
    pub fields: bool,
    /// Document outline (bookmarks) changed.
    pub outline: bool,
}

impl Effect {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn with_page(page: u32) -> Self {
        Self { pages: vec![page], ..Self::default() }
    }

    pub fn with_pages(mut pages: Vec<u32>) -> Self {
        pages.sort_unstable();
        pages.dedup();
        Self { pages, ..Self::default() }
    }

    pub fn with_redraw(mut redraw: Vec<u32>) -> Self {
        redraw.sort_unstable();
        redraw.dedup();
        Self { redraw, ..Self::default() }
    }

    pub fn layout() -> Self {
        Self { layout: true, ..Self::default() }
    }

    /// Merges `other` into `self`, sorting and deduplicating page lists.
    pub fn merge(&mut self, other: Effect) {
        self.pages.extend(other.pages);
        self.pages.sort_unstable();
        self.pages.dedup();
        self.redraw.extend(other.redraw);
        self.redraw.sort_unstable();
        self.redraw.dedup();
        self.layout |= other.layout;
        self.fields |= other.fields;
        self.outline |= other.outline;
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty() && self.redraw.is_empty() && !self.layout && !self.fields && !self.outline
    }
}

/// Internal page-keyed accumulation across multi-command batches, undo, and
/// redo. Resolved to page indexes once after every `Command::Pages` has run
/// and reindexed the slot table.
#[derive(Debug, Clone, Default)]
pub(super) struct KeyEffect {
    pub(super) page_keys: Vec<u32>,
    pub(super) redraw_keys: Vec<u32>,
    pub(super) layout: bool,
    pub(super) fields: bool,
    pub(super) outline: bool,
}

impl KeyEffect {
    pub(super) fn merge(&mut self, other: KeyEffect) {
        self.page_keys.extend(other.page_keys);
        self.redraw_keys.extend(other.redraw_keys);
        self.layout |= other.layout;
        self.fields |= other.fields;
        self.outline |= other.outline;
    }

    pub(super) fn resolve(self, index_of: impl Fn(u32) -> Option<u32>) -> Effect {
        let mut pages: Vec<u32> = self.page_keys.into_iter().filter_map(&index_of).collect();
        pages.sort_unstable();
        pages.dedup();
        let mut redraw: Vec<u32> = self.redraw_keys.into_iter().filter_map(index_of).collect();
        redraw.sort_unstable();
        redraw.dedup();
        Effect { pages, redraw, layout: self.layout, fields: self.fields, outline: self.outline }
    }
}

/// Which document-wide [`Versioned`] slot a `Command::Version` moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum SlotKind {
    Outline,
    Props,
    CatalogMeta,
}

/// Append-only history for a document-wide optional override (`None` means
/// keep what the base PDF holds).
#[derive(Debug, Clone)]
pub(super) struct Versioned<T> {
    pub(super) all: Vec<Arc<T>>,
    pub(super) at: Option<usize>,
}

impl<T> Default for Versioned<T> {
    fn default() -> Self {
        Self { all: Vec::new(), at: None }
    }
}

impl<T> Versioned<T> {
    pub(super) fn current(&self) -> Option<&Arc<T>> {
        self.at.and_then(|k| self.all.get(k))
    }

    /// Appends `value` without moving `at`, returning `(from, to)` for a
    /// `Command::Version` that `Session::commit` applies forward.
    pub(super) fn push(&mut self, value: T) -> (Option<usize>, Option<usize>) {
        let from = self.at;
        let to = Some(self.all.len());
        self.all.push(Arc::new(value));
        (from, to)
    }

    pub(super) fn set(&mut self, at: Option<usize>) {
        self.at = at;
    }

    /// Reverts the last [`Self::push`] on rollback.
    pub(super) fn pop_last(&mut self, from: Option<usize>) {
        self.all.pop();
        self.at = from;
    }

    pub(super) fn clamp(&mut self) {
        self.at = self.at.filter(|&k| k < self.all.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_merge_dedups_and_unions_layout() {
        let mut a = Effect { pages: vec![2, 0], redraw: vec![1], layout: false, fields: false, outline: true };
        let b = Effect { pages: vec![0, 1], redraw: vec![1, 3], layout: true, fields: true, outline: false };
        a.merge(b);
        assert_eq!(a, Effect { pages: vec![0, 1, 2], redraw: vec![1, 3], layout: true, fields: true, outline: true });
        assert!(!a.is_empty());
        assert!(Effect::none().is_empty());
    }

    #[test]
    fn versioned_push_set_and_pop_last() {
        let mut v: Versioned<String> = Versioned::default();
        assert!(v.current().is_none());
        let (f0, t0) = v.push("first".into());
        assert_eq!((f0, t0), (None, Some(0)));
        // push does not flip `at` until commit applies it.
        assert!(v.current().is_none());
        v.set(t0);
        assert_eq!(v.current().map(|s| s.as_str()), Some("first"));

        let (f1, t1) = v.push("second".into());
        assert_eq!((f1, t1), (Some(0), Some(1)));
        v.set(t1);
        assert_eq!(v.current().map(|s| s.as_str()), Some("second"));

        v.pop_last(f1);
        assert_eq!(v.all.len(), 1);
        assert_eq!(v.current().map(|s| s.as_str()), Some("first"));

        v.set(None);
        assert!(v.current().is_none());
    }
}
