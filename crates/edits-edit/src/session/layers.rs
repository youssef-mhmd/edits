//! What a page slot adds to its page (arch-06): the indexes a slot holds
//! (`Layers`) and the lists they index (`LayerStore`), one place for both.
//!
//! Both are flattened into their owners' JSON with the field names they had
//! before, so recovery files written by earlier versions load unchanged and
//! new ones read the same.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{Decor, EditError, Effect, Item, LinkEdit, ObjEdit, OcrLayer, Session, TextEdit, Viewport};
use crate::textedit::group::GroupOverride;

/// What a page slot adds to its page, as indexes into the session's
/// [`LayerStore`]. None (or empty) keeps what the page has.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Layers {
    /// Headers, footers and watermarks added (indexes into `decors`).
    #[serde(default)]
    pub decor: Vec<u32>,
    /// Recognised text added as an invisible layer.
    #[serde(default)]
    pub ocr: Option<u32>,
    /// The page's items as changed in this session.
    #[serde(default)]
    pub items: Option<u32>,
    /// Paragraphs given new text.
    #[serde(default)]
    pub text: Option<u32>,
    /// Images, form objects and paths moved, resized, replaced or deleted.
    #[serde(default)]
    pub objects: Option<u32>,
    /// Links added, changed or deleted.
    #[serde(default)]
    pub links: Option<u32>,
    /// Paragraph splits and joins the reader made. They change no content.
    #[serde(default)]
    pub groups: Option<u32>,
    /// Measurement viewports added (M23).
    #[serde(default)]
    pub scale: Option<u32>,
}

impl Layers {
    /// True if the slot adds nothing to the page's content (splits and
    /// joins are not content).
    pub fn is_content_empty(&self) -> bool {
        self.same_content(&Layers::default())
    }

    /// True if the slot adds nothing at all.
    pub fn is_empty(&self) -> bool {
        self.is_content_empty() && self.groups.is_none()
    }

    /// True if both add the same content (splits and joins aside).
    pub fn same_content(&self, other: &Layers) -> bool {
        self.decor == other.decor
            && self.ocr == other.ocr
            && self.items == other.items
            && self.text == other.text
            && self.objects == other.objects
            && self.links == other.links
            && self.scale == other.scale
    }
}

/// A list that only grows: each change makes a new value, and slots refer
/// to values by index, so every page list in the undo history stays valid.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct LayerArena<T>(Vec<Arc<T>>);

impl<T> Default for LayerArena<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> LayerArena<T> {
    /// Adds `v` and gives its index.
    pub(super) fn push(&mut self, v: T) -> u32 {
        self.0.push(Arc::new(v));
        self.0.len() as u32 - 1
    }

    /// Takes back the last value added (a change that failed).
    pub(super) fn pop(&mut self) {
        self.0.pop();
    }

    /// Takes back every value added after the first `len` (a change that
    /// failed).
    pub(super) fn truncate(&mut self, len: usize) {
        self.0.truncate(len);
    }

    /// The value a slot's index names, if it names one.
    pub(super) fn at(&self, k: Option<u32>) -> Option<&Arc<T>> {
        k.and_then(|k| self.0.get(k as usize))
    }
}

impl<T> std::ops::Deref for LayerArena<T> {
    type Target = [Arc<T>];
    fn deref(&self) -> &[Arc<T>] {
        &self.0
    }
}

impl<T: Clone + Default> LayerArena<T> {
    /// A copy of the value a slot's index names, or the empty value.
    pub(super) fn clone_at(&self, k: Option<u32>) -> T {
        self.at(k).map(|v| v.as_ref().clone()).unwrap_or_default()
    }
}

/// Every value page slots refer to. Field names are those recovery files
/// have always used.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct LayerStore {
    #[serde(default)]
    pub(super) decors: Vec<Decor>,
    #[serde(default)]
    pub(super) ocr: LayerArena<OcrLayer>,
    #[serde(default, rename = "item_lists")]
    pub(super) items: LayerArena<Vec<Item>>,
    #[serde(default, rename = "text_lists")]
    pub(super) text: LayerArena<Vec<TextEdit>>,
    #[serde(default, rename = "group_lists")]
    pub(super) groups: LayerArena<Vec<GroupOverride>>,
    #[serde(default, rename = "object_lists")]
    pub(super) objects: LayerArena<Vec<ObjEdit>>,
    #[serde(default, rename = "link_lists")]
    pub(super) links: LayerArena<Vec<LinkEdit>>,
    #[serde(default, rename = "scale_lists")]
    pub(super) scales: LayerArena<Vec<Viewport>>,
}

/// A kind of value a page slot holds one of.
pub(super) trait PageLayer: Sized {
    fn arena(store: &LayerStore) -> &LayerArena<Self>;
    fn arena_mut(store: &mut LayerStore) -> &mut LayerArena<Self>;
    fn slot(layers: &Layers) -> Option<u32>;
    fn slot_mut(layers: &mut Layers) -> &mut Option<u32>;
}

macro_rules! page_layer {
    ($t:ty, $store:ident, $slot:ident) => {
        impl PageLayer for $t {
            fn arena(store: &LayerStore) -> &LayerArena<Self> {
                &store.$store
            }
            fn arena_mut(store: &mut LayerStore) -> &mut LayerArena<Self> {
                &mut store.$store
            }
            fn slot(layers: &Layers) -> Option<u32> {
                layers.$slot
            }
            fn slot_mut(layers: &mut Layers) -> &mut Option<u32> {
                &mut layers.$slot
            }
        }
    };
}

page_layer!(OcrLayer, ocr, ocr);
page_layer!(Vec<Item>, items, items);
page_layer!(Vec<TextEdit>, text, text);
page_layer!(Vec<GroupOverride>, groups, groups);
page_layer!(Vec<ObjEdit>, objects, objects);
page_layer!(Vec<LinkEdit>, links, links);
page_layer!(Vec<Viewport>, scales, scale);

impl Session {
    /// The value of kind `L` the page at `index` has in this session.
    pub(super) fn layer_of<L: PageLayer>(&self, index: u32) -> Option<&Arc<L>> {
        let slot = self.order().get(index as usize)?;
        L::arena(&self.layers).at(L::slot(&slot.layers))
    }

    /// A copy of the page's value of kind `L`, or the empty one.
    pub(super) fn layer_clone<L: PageLayer + Clone + Default>(&self, index: u32) -> L {
        self.layer_of::<L>(index).map(|v| v.as_ref().clone()).unwrap_or_default()
    }

    /// Gives the page at `index` a new value of kind `L` (one undo step).
    /// If the change fails, the value is taken back out of the store.
    pub(super) fn set_layer<L: PageLayer>(&mut self, index: u32, value: L) -> Result<Effect, EditError> {
        self.checked(&[index])?;
        let k = L::arena_mut(&mut self.layers).push(value);
        let mut order = self.order().to_vec();
        *L::slot_mut(&mut order[index as usize].layers) = Some(k);
        self.set_order(order).inspect_err(|_| L::arena_mut(&mut self.layers).pop())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::pages::tests::{pages_pdf, temp};

    #[test]
    fn groups_override_does_not_mark_page_content_dirty() {
        let l = Layers { groups: Some(0), ..Layers::default() };
        assert!(l.is_content_empty());
        assert!(!l.is_empty());
        assert!(l.same_content(&Layers::default()));
        let t = Layers { text: Some(0), ..Layers::default() };
        assert!(!t.is_content_empty());
        assert!(!t.same_content(&l));
    }

    #[test]
    fn legacy_flat_store_json_loads() {
        let json = r#"{"decors": [], "ocr": [], "item_lists": [[]], "text_lists": [], "group_lists": [[]],
            "object_lists": [], "link_lists": [[], []], "scale_lists": []}"#;
        let s: LayerStore = serde_json::from_str(json).unwrap();
        assert_eq!(s.items.len(), 1);
        assert_eq!(s.groups.len(), 1);
        assert_eq!(s.links.len(), 2);
        let back = serde_json::to_value(&s).unwrap();
        for key in
            ["decors", "ocr", "item_lists", "text_lists", "group_lists", "object_lists", "link_lists", "scale_lists"]
        {
            assert!(back.get(key).is_some(), "{key} keeps its name");
        }
    }

    #[test]
    fn a_slot_reads_as_before() {
        let json = r#"{"key": 3, "src": {"Base": 3}, "turn": 1, "items": 2, "groups": 0, "decor": [1]}"#;
        let slot: super::super::PageSlot = serde_json::from_str(json).unwrap();
        assert_eq!(slot.key, 3);
        assert_eq!(slot.layers.items, Some(2));
        assert_eq!(slot.layers.groups, Some(0));
        assert_eq!(slot.layers.decor, vec![1]);
        let back = serde_json::to_value(&slot).unwrap();
        assert_eq!(back.get("items"), Some(&serde_json::json!(2)));
        assert!(back.get("layers").is_none(), "layers stay flat in the slot");
    }

    #[test]
    fn set_layer_updates_slot_and_supports_undo_redo() {
        let p = temp("layers-undo.pdf", &pages_pdf(2));
        let mut s = Session::open(&p).unwrap();
        let vp =
            Viewport { bbox: [0.0, 0.0, 100.0, 100.0], measure: b"<< /Type /Measure >>".to_vec(), name: String::new() };
        s.set_layer(0, vec![vp.clone()]).unwrap();
        assert_eq!(s.layer_of::<Vec<Viewport>>(0).map(|l| l.len()), Some(1));
        s.undo().unwrap();
        assert!(s.layer_of::<Vec<Viewport>>(0).is_none());
        s.redo().unwrap();
        assert_eq!(s.layer_of::<Vec<Viewport>>(0).map(|l| l[0].bbox), Some(vp.bbox));
    }

    #[test]
    fn set_layer_pops_arena_on_commit_failure() {
        let p = temp("layers-fail.pdf", &pages_pdf(2));
        let mut s = Session::open(&p).unwrap();
        let before = s.layers.scales.len();
        s.fail_next_rebuild = true;
        let vp =
            Viewport { bbox: [0.0, 0.0, 100.0, 100.0], measure: b"<< /Type /Measure >>".to_vec(), name: String::new() };
        assert!(s.set_layer(0, vec![vp]).is_err());
        assert_eq!(s.layers.scales.len(), before);
        assert!(s.layer_of::<Vec<Viewport>>(0).is_none());
        assert!(!s.status().can_undo);
    }

    #[test]
    fn set_layer_refuses_a_page_that_is_not_there() {
        let p = temp("layers-missing.pdf", &pages_pdf(2));
        let mut s = Session::open(&p).unwrap();
        assert!(s.set_layer(5, Vec::<Viewport>::new()).is_err());
        assert_eq!(s.layers.scales.len(), 0);
    }
}
