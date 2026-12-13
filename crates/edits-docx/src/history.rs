//! Undo for Word documents: every change is one step, kept as the document
//! before it (WordCraft's model shares unchanged blocks, so a copy is cheap).

use crate::{DocxDoc, DocxError};
use wordcraft_doc::Document;

/// Most steps kept to undo.
pub const MAX_STEPS: usize = 100;

#[derive(Clone, Default)]
pub(crate) struct History {
    /// Documents before each change, with their generation; newest last.
    undo: Vec<(Document, u64)>,
    redo: Vec<(Document, u64)>,
    /// The generation of the document as it is now: every change makes a new one.
    generation: u64,
    next: u64,
    saved: u64,
}

impl DocxDoc {
    /// Makes a change as one undo step. `f` works on a copy and answers its
    /// result and whether it changed anything: an error or no change leaves
    /// the document and its history as they were.
    pub(crate) fn change<T>(
        &mut self,
        f: impl FnOnce(&mut Document) -> Result<(T, bool), DocxError>,
    ) -> Result<T, DocxError> {
        let mut copy = self.doc.clone();
        let (out, changed) = crate::guarded(DocxError::Edit, || f(&mut copy))?;
        if changed {
            let h = &mut self.history;
            let before = std::mem::replace(&mut self.doc, copy);
            h.undo.push((before, h.generation));
            if h.undo.len() > MAX_STEPS {
                h.undo.remove(0);
            }
            h.redo.clear();
            h.next += 1;
            h.generation = h.next;
        }
        Ok(out)
    }

    /// Takes back the last change; false when there is none.
    pub fn undo(&mut self) -> bool {
        let h = &mut self.history;
        let Some((doc, generation)) = h.undo.pop() else { return false };
        let now = std::mem::replace(&mut self.doc, doc);
        h.redo.push((now, h.generation));
        h.generation = generation;
        true
    }

    /// Makes the last undone change again; false when there is none.
    pub fn redo(&mut self) -> bool {
        let h = &mut self.history;
        let Some((doc, generation)) = h.redo.pop() else { return false };
        let now = std::mem::replace(&mut self.doc, doc);
        h.undo.push((now, h.generation));
        h.generation = generation;
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.history.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.history.redo.is_empty()
    }

    /// Whether the document differs from the one last saved (or opened).
    pub fn dirty(&self) -> bool {
        self.history.generation != self.history.saved
    }

    /// A number that changes with every change, undo and redo: equal numbers, same document.
    pub fn generation(&self) -> u64 {
        self.history.generation
    }

    /// The document as it is now has been saved.
    pub fn mark_saved(&mut self) {
        self.history.saved = self.history.generation;
    }
}
