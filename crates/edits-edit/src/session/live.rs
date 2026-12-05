//! A paragraph open for typing (M11 stage 3): the live block.
//!
//! Opening a block rebuilds the update with its lines taken off the page
//! (the hole), so the editor can draw the block over it. The live block is
//! outside the undo history and recovery: nothing is kept until the commit,
//! which is one `set_paragraph`. Any other change, undo, redo or save
//! closes it first, so the hole is never saved.

use std::sync::Arc;

use serde::Serialize;

use super::pages::PageSlot;
use super::text::{LIVE_LIST, StylePatch, TextEdit};
use super::{EditError, Session};

/// The block open for typing.
pub(super) struct Live {
    /// Its page's index and key when it was opened.
    pub(super) index: u32,
    pub(super) key: u32,
    /// The paragraph, as `Paragraph::id` gives it.
    pub(super) id: String,
    /// The page's text edits, the open one marked `hole`.
    pub(super) list: Arc<Vec<TextEdit>>,
    /// The open edit's place in `list`.
    pub(super) at: usize,
    /// The open edit without the mark.
    pub(super) base: TextEdit,
}

/// A block opened for typing, as the interface gets it.
#[derive(Debug, Clone, Serialize)]
pub struct LiveBlock {
    pub page: u32,
    pub id: String,
    /// Its text, in logical order.
    pub text: String,
    pub rtl: bool,
    /// The union of its lines' boxes, user space.
    pub bbox: [f32; 4],
}

/// The union of boxes that are not empty.
fn union(boxes: impl Iterator<Item = [f32; 4]>) -> Option<[f32; 4]> {
    boxes
        .filter(|b| b[2] > b[0] || b[3] > b[1])
        .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

impl Session {
    /// Opens paragraph `id` on the page at `index` for typing: the page is
    /// drawn without it until `commit_live` or `cancel_live`. Any block
    /// already open is closed first.
    pub fn open_live(&mut self, index: u32, id: &str) -> Result<LiveBlock, EditError> {
        let had = self.drop_live();
        let opened = self.live_of(index, id);
        let (live, block) = match opened {
            Ok(v) => v,
            Err(e) => {
                if had {
                    self.rebuild()?;
                }
                return Err(e);
            }
        };
        self.redraw.insert(live.key);
        self.live = Some(live);
        if let Err(e) = self.rebuild() {
            self.live = None;
            self.rebuild()?;
            return Err(e.into());
        }
        Ok(block)
    }

    /// The live block for paragraph `id` on the page at `index`, refused as
    /// `set_paragraph` refuses.
    fn live_of(&self, index: u32, id: &str) -> Result<(Live, LiveBlock), EditError> {
        self.checked(&[index])?;
        let (mut edits, at, base) = self.edit_of(index, id, None, None)?;
        if base.scan.is_some() {
            return Err(EditError::Pages("recognised text on a scan is corrected with set_scan_text".into()));
        }
        let key = self.key_of(index).ok_or_else(|| EditError::Pages(format!("there is no page {}", index + 1)))?;
        edits[at].hole = true;
        let bbox = match union(base.lines.iter().map(|l| l.bbox)) {
            Some(b) => b,
            // Lines kept by an older version have no boxes: the paragraph's.
            None => self.paragraph_lines(index, id)?.map_or([0.0; 4], |(p, _)| p.bbox),
        };
        let block = LiveBlock { page: index, id: id.to_string(), text: base.text.clone(), rtl: base.style.rtl, bbox };
        Ok((Live { index, key, id: id.to_string(), list: Arc::new(edits), at, base }, block))
    }

    /// Closes the open block with `text` and `style` (left out: as they
    /// are): one undo step, none when nothing changed.
    pub fn commit_live(&mut self, text: Option<&str>, style: Option<&StylePatch>) -> Result<(), EditError> {
        let Some(live) = self.live.take() else {
            return Err(EditError::Pages("no paragraph is open".into()));
        };
        debug_assert!(live.list.get(live.at).is_some_and(|e| e.hole && e.id == live.base.id));
        self.redraw.insert(live.key);
        let seq = self.next_seq;
        let r = self.set_paragraph(live.index, &live.id, text, style);
        // Nothing pushed: the page is built again without the hole.
        if r.is_err() || self.next_seq == seq {
            self.rebuild()?;
        }
        r
    }

    /// Closes the open block without a change.
    pub fn cancel_live(&mut self) -> Result<(), EditError> {
        self.drop_live();
        self.rebuild()?;
        Ok(())
    }

    /// The page (index) of the block open for typing.
    pub fn live_page(&self) -> Option<u32> {
        self.live.as_ref().and_then(|l| self.index_of(l.key))
    }

    /// The page list with the open block's page given the live list.
    pub(super) fn live_order(&self) -> Option<Vec<PageSlot>> {
        let l = self.live.as_ref()?;
        let i = self.index_of(l.key)? as usize;
        let mut order = self.order().to_vec();
        order[i].text = Some(LIVE_LIST);
        Some(order)
    }

    /// Forgets the open block (the caller rebuilds); its page is drawn
    /// again. True if there was one.
    pub(super) fn drop_live(&mut self) -> bool {
        match self.live.take() {
            Some(l) => {
                self.redraw.insert(l.key);
                true
            }
            None => false,
        }
    }

    /// Closes the open block when there is nothing else to do (undo or redo
    /// with an empty history).
    pub(super) fn closed_live(&mut self) -> Result<Vec<u32>, EditError> {
        if self.drop_live() {
            self.rebuild()?;
        }
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use crate::content::page_content;
    use crate::content::tests::{HELV, pdf_with};
    use crate::model::{Annot, Kind};
    use crate::pdf::PdfFile;
    use crate::session::pages::tests::{pages_pdf, temp};
    use crate::session::{OcrLayer, OcrWord, ScanLook, Session};

    /// The page of `a_paragraph_gets_new_text_and_the_rest_stays`: a
    /// paragraph of three lines (baselines 700, 688, 676) and a heading at 640.
    const SRC: &[u8] = b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog and runs away from) Tj T* (the farm.) Tj ET \
        BT /F1 14 Tf 72 640 Td (Heading below) Tj ET";

    type G = (String, f32, f32);

    fn glyphs_in(bytes: Vec<u8>) -> Vec<G> {
        let f = PdfFile::open(bytes).unwrap();
        let c = page_content(&f, 0).unwrap();
        c.runs().flat_map(|r| r.glyphs.iter().map(|g| (g.text.clone(), g.x, g.y))).collect()
    }

    /// The page's glyphs as readers see it: base plus update.
    fn glyphs(s: &Session) -> Vec<G> {
        let mut bytes = std::fs::read(s.path()).unwrap();
        if let Some(t) = s.tail() {
            bytes.extend_from_slice(&t);
        }
        glyphs_in(bytes)
    }

    fn heading(gs: &[G]) -> Vec<G> {
        gs.iter().filter(|g| g.2 == 640.0).cloned().collect()
    }

    /// The session on a fresh copy of the page, and the paragraph's id and text.
    fn open(name: &str) -> (Session, String, String) {
        let path = temp(&format!("{name}.pdf"), &pdf_with(SRC, HELV));
        let s = Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with("The quick")).unwrap();
        (s, p.id, p.text)
    }

    #[test]
    fn an_open_block_leaves_a_hole() {
        let (mut s, id, text) = open("live-hole");
        let before = glyphs(&s);
        let status = s.status();
        let live = s.open_live(0, &id).unwrap();
        assert_eq!((live.page, live.id.as_str(), live.text.as_str(), live.rtl), (0, id.as_str(), text.as_str(), false));
        let [x0, y0, x1, y1] = live.bbox;
        assert!(x0 <= 72.5 && x1 > 150.0 && y0 < 676.0 && y1 > 700.0, "the block's lines: {:?}", live.bbox);
        assert_eq!(s.live_page(), Some(0));
        let after = glyphs(&s);
        assert!(after.iter().all(|g| g.2 < 650.0), "none of the paragraph's glyphs: {after:?}");
        assert_eq!(heading(&before), heading(&after), "the heading stays");
        assert_eq!(s.status(), status, "nothing to undo or save");
        assert!(s.recovery().is_none(), "nothing for recovery");
    }

    #[test]
    fn escape_restores_the_page() {
        let (mut s, id, _) = open("live-escape");
        let before = glyphs(&s);
        s.open_live(0, &id).unwrap();
        s.cancel_live().unwrap();
        assert!(s.tail().is_none());
        assert_eq!(s.live_page(), None);
        assert_eq!(glyphs(&s), before);
    }

    #[test]
    fn commit_is_one_undo_step() {
        let (mut s, id, text) = open("live-commit");
        s.open_live(0, &id).unwrap();
        s.commit_live(Some("The quick red fox."), None).unwrap();
        assert_eq!(s.live_page(), None);
        assert!(s.paragraphs(0).unwrap().iter().any(|p| p.edited && p.text == "The quick red fox."));
        assert!(glyphs(&s).iter().any(|g| g.0 == "r" && g.2 == 700.0), "the new text is drawn");
        s.undo().unwrap();
        assert!(s.paragraphs(0).unwrap().iter().any(|p| !p.edited && p.text == text));
        assert!(!s.status().can_undo);
    }

    #[test]
    fn committing_unchanged_text_adds_nothing() {
        let (mut s, id, text) = open("live-unchanged");
        s.open_live(0, &id).unwrap();
        s.commit_live(Some(&text), None).unwrap();
        assert!(!s.status().can_undo);
        assert!(s.tail().is_none(), "no hole left");
        assert_eq!(s.live_page(), None);
    }

    #[test]
    fn a_commit_without_an_open_block_is_an_error() {
        let (mut s, ..) = open("live-none");
        let e = s.commit_live(Some("x"), None).unwrap_err();
        assert_eq!(e.to_string(), "no paragraph is open");
    }

    #[test]
    fn saving_while_a_block_is_open_keeps_its_text() {
        let (mut s, id, _) = open("live-save");
        let before = glyphs(&s);
        s.open_live(0, &id).unwrap();
        let out = s.path().with_file_name("live-save-saved.pdf");
        s.save(&out).unwrap();
        assert_eq!(s.live_page(), None);
        assert_eq!(glyphs_in(std::fs::read(&out).unwrap()), before, "every glyph saved");
    }

    #[test]
    fn a_whole_file_save_never_writes_the_hole() {
        let (mut s, id, _) = open("live-rewrite");
        let before = glyphs(&s);
        s.open_live(0, &id).unwrap();
        let out = s.path().with_file_name("live-rewrite-saved.pdf");
        s.save_protected(&out, &crate::session::Protection::Remove).unwrap();
        assert_eq!(s.live_page(), None);
        assert_eq!(glyphs_in(std::fs::read(&out).unwrap()), before, "every glyph saved");
    }

    #[test]
    fn another_change_closes_the_block() {
        let (mut s, id, _) = open("live-other");
        let before = glyphs(&s);
        s.open_live(0, &id).unwrap();
        s.take_redraw();
        let mut a = Annot::new(0, Kind::Highlight);
        a.quads = vec![[72.0, 650.0, 150.0, 650.0, 72.0, 636.0, 150.0, 636.0]];
        a.fit_rect();
        s.add(a).unwrap();
        assert_eq!(s.live_page(), None);
        assert_eq!(s.take_redraw(), vec![0], "the page with the hole is drawn again");
        assert_eq!(glyphs(&s), before, "the paragraph is back");
        let mut bytes = std::fs::read(s.path()).unwrap();
        bytes.extend_from_slice(&s.tail().unwrap());
        let f = PdfFile::open(bytes).unwrap();
        let (_, _, annots) = f.page_annots(0).unwrap();
        let kinds: Vec<Kind> =
            annots.iter().filter_map(|o| Annot::from_dict(0, f.resolve(o).ok()?.as_dict()?)).map(|a| a.kind).collect();
        assert_eq!(kinds, vec![Kind::Highlight]);
        // Undo and redo close it too.
        s.open_live(0, &id).unwrap();
        s.undo().unwrap();
        assert_eq!(s.live_page(), None);
        assert_eq!(glyphs(&s), before);
    }

    #[test]
    fn a_scan_line_is_not_opened_live() {
        let path = temp("live-scan.pdf", &pages_pdf(1));
        let mut s = Session::open(&path).unwrap();
        let word = |x0: f32, x1: f32, y0: f32, y1: f32, shown: &str| OcrWord {
            quad: [[x0, y1], [x1, y1], [x1, y0], [x0, y0]],
            shown: shown.into(),
        };
        let layer =
            OcrLayer { words: vec![word(60.0, 100.0, 50.0, 70.0, "abc "), word(60.0, 90.0, 20.0, 40.0, "de ")] };
        s.set_page_text(1, vec![(0, layer)]).unwrap();
        let lines: Vec<_> = s.paragraphs(0).unwrap().into_iter().filter(|p| p.scan).collect();
        assert_eq!(lines.len(), 2);
        assert!(s.open_live(0, &lines[0].id).is_err(), "a recognised line");
        let look =
            ScanLook { paper: [1.0; 3], ink: [0.0; 3], ink_box: [62.0, 52.0, 99.0, 68.0], baseline: 56.0, tall: 9.0 };
        s.set_scan_text(0, &lines[0].id, "abd", &look).unwrap();
        let fixed = s.paragraphs(0).unwrap().into_iter().find(|p| p.scan && p.edited).unwrap();
        assert!(s.open_live(0, &fixed.id).is_err(), "a corrected line");
        assert_eq!(s.live_page(), None);
    }
}
