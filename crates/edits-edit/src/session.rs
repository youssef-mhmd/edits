//! A document being edited (PRD 8.4): its file as last saved (the base),
//! the annotations edits knows about, and the undo history.
//!
//! Every change is a command. After each one the whole incremental update
//! (the bytes that saving will append to the base) is rebuilt; PDFium reads
//! base plus update, so what is on screen is exactly what will be saved.
//! Saving copies the base beside the target, appends the update, and
//! renames the copy over the target.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::content::layout::FieldBox;
use crate::model::{Annot, AnnotId};
use crate::pdf::object::encode_text;
use crate::pdf::{Dict, FileSource, Obj, PdfError, PdfFile, Ref, write};

mod bookmarks;
mod clean;
mod compress;
mod content_write;
mod decor;
mod fields;
mod flatten;
mod items;
mod layers;
mod links;
mod live;
mod objects;
mod ocr;
mod page_writer;
mod pages;
mod plan;
mod protect;
mod redact;
mod rewrite;
mod scales;
mod scan;
mod text;
mod versioned;
pub use crate::textedit::caret::{Caret, CaretLine};
pub(crate) use crate::textedit::model::{OrigLine, span_views};
pub use crate::textedit::model::{
    ParaLine, ParaStyle, Paragraph, SpanFormat, SpanView, StylePatch, Substitution, TextEdit,
};
pub use crate::textedit::spans::{LookPaint, RunLook, Span};
pub use bookmarks::{Bookmark, BookmarkOp};
pub use clean::{Clean, Cleaned, DocProperties, HiddenData, Properties};
pub use compress::{CompressLevel, Compressed};
pub use decor::Decor;
pub use fields::{FieldSet, FieldView, WidgetView};
pub use items::{Item, ItemKind, TableItem, TextItem, TextStyle, font_families, system_fonts};
use layers::LayerStore;
pub use layers::Layers;
pub use links::{LinkChange, LinkEdit, PageLink, Target};
pub use live::{LiveBlock, LiveSet, LiveStep};
pub use objects::{ObjChange, ObjEdit, PageObject};
pub use ocr::{OcrLayer, OcrWord};
pub(crate) use pages::page_dict;
#[cfg(test)]
pub(crate) use pages::tests::temp;
pub use pages::{PageSlot, PageSrc, blank_pdf, images_to_pdf};
pub use protect::{Protection, SecurityInfo};
pub use redact::Redacted;
pub use rewrite::{Rewrite, Rewritten};
pub use scales::Viewport;
pub use scan::ScanLook;
pub(crate) use scan::{ScanCover, scan_style};
#[cfg(test)]
pub(crate) use text::tests::{ar, bayt, own_lines, page_words, para, plex_page};
pub use versioned::Effect;
use versioned::{KeyEffect, SlotKind, Versioned};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Entry {
    /// Every version this annotation has had; `cur` is the one in effect.
    versions: Vec<Annot>,
    cur: usize,
    alive: bool,
    /// Its object in the base file and the version the base holds.
    base: Option<(Ref, usize)>,
    /// For a copy of an annotation from the file (a duplicated page): the
    /// original, whose dictionary the copy starts from.
    #[serde(default)]
    template: Option<Ref>,
}

impl Entry {
    fn annot(&self) -> &Annot {
        &self.versions[self.cur]
    }

    /// Differs from what the base file holds.
    fn changed(&self) -> bool {
        match (self.alive, self.base) {
            (true, None) | (false, Some(_)) => true,
            (true, Some((_, v))) => v != self.cur,
            (false, None) => false,
        }
    }
}

/// What an update writes, and the object each new annotation gets.
type Planned = (Vec<(Ref, Obj)>, HashMap<AnnotId, Ref>);

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(from = "CommandWire")]
enum Command {
    Add(AnnotId),
    Remove(AnnotId),
    Change {
        id: AnnotId,
        from: usize,
        to: usize,
    },
    /// A form field's value changed (indexes into its versions).
    Field {
        obj: Ref,
        from: usize,
        to: usize,
    },
    /// Annotations and fields drawn into the pages (or no longer).
    Flatten {
        on: bool,
    },
    /// The page list changed (indexes into `Session::orders`).
    Pages {
        from: usize,
        to: usize,
    },
    /// A document-wide versioned override changed (`outline`, `props`, `catalog_meta`).
    Version {
        kind: SlotKind,
        from: Option<usize>,
        to: Option<usize>,
    },
}

/// Wire deserialiser keeping compatibility with recovery files that wrote
/// `Outline`, `Props`, or `CatalogMeta` as distinct `Command` variants.
#[derive(serde::Deserialize)]
enum CommandWire {
    Add(AnnotId),
    Remove(AnnotId),
    Change { id: AnnotId, from: usize, to: usize },
    Field { obj: Ref, from: usize, to: usize },
    Flatten { on: bool },
    Pages { from: usize, to: usize },
    Version { kind: SlotKind, from: Option<usize>, to: Option<usize> },
    Outline { from: Option<usize>, to: Option<usize> },
    Props { from: Option<usize>, to: Option<usize> },
    CatalogMeta { from: Option<usize>, to: Option<usize> },
}

impl From<CommandWire> for Command {
    fn from(w: CommandWire) -> Self {
        match w {
            CommandWire::Add(id) => Command::Add(id),
            CommandWire::Remove(id) => Command::Remove(id),
            CommandWire::Change { id, from, to } => Command::Change { id, from, to },
            CommandWire::Field { obj, from, to } => Command::Field { obj, from, to },
            CommandWire::Flatten { on } => Command::Flatten { on },
            CommandWire::Pages { from, to } => Command::Pages { from, to },
            CommandWire::Version { kind, from, to } => Command::Version { kind, from, to },
            CommandWire::Outline { from, to } => Command::Version { kind: SlotKind::Outline, from, to },
            CommandWire::Props { from, to } => Command::Version { kind: SlotKind::Props, from, to },
            CommandWire::CatalogMeta { from, to } => Command::Version { kind: SlotKind::CatalogMeta, from, to },
        }
    }
}

/// Plain catalog accessibility overrides (M20): each `None` leaves the base
/// file's entry untouched.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct CatalogMeta {
    pub(super) lang: Option<String>,
    pub(super) display_doc_title: Option<bool>,
}

/// An annotation as the interface sees it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Listed {
    pub id: AnnotId,
    #[serde(flatten)]
    pub annot: Annot,
}

/// Undo and redo state, for the interface.
#[derive(Debug, Clone, Copy, serde::Serialize, PartialEq, Eq)]
pub struct Status {
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error(transparent)]
    Pdf(#[from] PdfError),
    #[error("could not write: {0}")]
    Io(#[from] std::io::Error),
    #[error("no annotation {0}")]
    Unknown(AnnotId),
    #[error("{0}")]
    Pages(String),
}

/// Unsaved work, written after every change so that it survives a crash
/// (PRD 8.4). Only valid for the file exactly as it was: `stamp`.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Recovery {
    pub path: PathBuf,
    /// File size and modification time (Unix ms) of the base.
    pub stamp: (u64, u128),
    /// When this was written (Unix ms).
    pub written: u128,
    entries: BTreeMap<AnnotId, Entry>,
    imported: HashSet<u32>,
    undo: Vec<(u64, Command)>,
    redo: Vec<(u64, Command)>,
    next_id: AnnotId,
    next_seq: u64,
    saved_at: u64,
    #[serde(default)]
    orders: Vec<Vec<PageSlot>>,
    #[serde(default)]
    order_at: usize,
    #[serde(default)]
    next_key: u32,
    #[serde(default)]
    images: Vec<Arc<crate::image::PdfImage>>,
    /// Other files pages were taken from, and the pages copied, in order.
    #[serde(default)]
    foreign: Vec<(PathBuf, Vec<u32>)>,
    #[serde(flatten)]
    layers: LayerStore,
    #[serde(default)]
    outlines: Vec<Arc<Vec<Bookmark>>>,
    #[serde(default)]
    outline_at: Option<usize>,
    #[serde(default)]
    next_item: u32,
    #[serde(default)]
    field_values: Vec<(Ref, fields::FieldEntry)>,
    #[serde(default)]
    flattened: bool,
    #[serde(default)]
    props: Vec<Arc<Properties>>,
    #[serde(default)]
    props_at: Option<usize>,
    #[serde(default)]
    catalog_meta: Vec<Arc<CatalogMeta>>,
    #[serde(default)]
    catalog_meta_at: Option<usize>,
}

fn stamp_of(path: &Path) -> Option<(u64, u128)> {
    let m = std::fs::metadata(path).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    Some((m.len(), t))
}

fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

pub struct Session {
    path: PathBuf,
    base: PdfFile<Arc<FileSource>>,
    entries: BTreeMap<AnnotId, Entry>,
    imported: HashSet<u32>,
    undo: Vec<(u64, Command)>,
    redo: Vec<(u64, Command)>,
    next_id: AnnotId,
    next_seq: u64,
    saved_at: u64,
    /// An open group of changes that undo as one step (agents' batch, M14):
    /// `Some(None)` before its first change, then the step's number.
    group: Option<Option<u64>>,
    /// Objects new annotations got in the last update built.
    assigned: HashMap<AnnotId, Ref>,
    /// The update to append to the base; None when there is nothing to save.
    tail: Option<Arc<Vec<u8>>>,
    /// The base file's page count.
    base_pages: u32,
    /// The password the file was opened with (to read it again after saving).
    password: String,
    /// Every page list the document has had; `orders[order_at]` is now.
    orders: Vec<Vec<PageSlot>>,
    order_at: usize,
    /// Page key -> index now.
    pos: HashMap<u32, u32>,
    next_key: u32,
    /// Pictures of inserted picture pages.
    images: Vec<Arc<crate::image::PdfImage>>,
    foreign: Vec<pages::Foreign>,
    /// Everything page slots add to their pages.
    layers: LayerStore,
    /// Bookmark trees, one per change (None: the file's own outline).
    outline: Versioned<Vec<Bookmark>>,
    /// Document properties, one per change (None: the file's own).
    props: Versioned<Properties>,
    /// Catalog accessibility metadata (`/Lang`, `/ViewerPreferences /DisplayDocTitle`, M20).
    catalog_meta: Versioned<CatalogMeta>,
    /// Items saved in the base file, by base page, read when first asked for.
    saved: HashMap<u32, Option<Vec<Item>>>,
    next_item: u32,
    /// The OCR run whose pages the last undo step holds, and that step.
    ocr_run: Option<(u64, u64)>,
    /// Form fields as read from the base file (read when first asked for).
    fields: Option<Vec<crate::forms::Field>>,
    /// The fields' widget boxes by base page, for grouping text (read when
    /// first asked for).
    field_boxes_cache: std::sync::OnceLock<HashMap<u32, Vec<FieldBox>>>,
    /// The file's own fonts and the forms learned for them, by base page
    /// (read when first asked for; `OwnFonts::cached`).
    own_cache: crate::textedit::fonts::own::OwnCache,
    /// Values given to fields, with their history.
    field_values: BTreeMap<Ref, fields::FieldEntry>,
    /// Annotations and form fields are drawn into the pages.
    flattened: bool,
    /// The block open for typing, outside the undo history and recovery.
    live: Option<live::Live>,
    /// Test hook: forces the next `rebuild()` call to return an error.
    #[cfg(test)]
    fail_next_rebuild: bool,
}

/// Opens the base file; a protected one with `password` (empty for files
/// that only restrict permissions).
fn open_base(path: &Path, password: &[u8]) -> Result<PdfFile<Arc<FileSource>>, PdfError> {
    PdfFile::open_with_password(Arc::new(FileSource::open(path)?), password)
}

impl Session {
    /// Opens `path` for editing. Fails for encrypted files and for files
    /// whose structure edits cannot read.
    pub fn open(path: &Path) -> Result<Self, PdfError> {
        Self::open_with_password(path, "")
    }

    /// Opens a password-protected file for editing.
    pub fn open_with_password(path: &Path, password: &str) -> Result<Self, PdfError> {
        let base = open_base(path, password.as_bytes())?;
        let n = base.pages()?.len() as u32;
        let mut s = Session {
            path: path.to_path_buf(),
            base,
            entries: BTreeMap::new(),
            imported: HashSet::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            next_id: 0,
            next_seq: 0,
            saved_at: 0,
            group: None,
            assigned: HashMap::new(),
            tail: None,
            base_pages: n,
            password: password.to_string(),
            orders: vec![pages::identity(n)],
            order_at: 0,
            pos: HashMap::new(),
            next_key: n,
            images: Vec::new(),
            foreign: Vec::new(),
            layers: LayerStore::default(),
            outline: Versioned::default(),
            props: Versioned::default(),
            catalog_meta: Versioned::default(),
            saved: HashMap::new(),
            next_item: 0,
            ocr_run: None,
            fields: None,
            field_boxes_cache: std::sync::OnceLock::new(),
            own_cache: Default::default(),
            field_values: BTreeMap::new(),
            flattened: false,
            live: None,
            #[cfg(test)]
            fail_next_rebuild: false,
        };
        s.reindex();
        Ok(s)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The document's page count now (at first the base file's, to check
    /// against the renderer's).
    pub fn page_count(&self) -> Result<u32, PdfError> {
        Ok(self.order().len() as u32)
    }

    /// The base file, shared for reading by the renderer.
    pub fn base_source(&self) -> Result<Arc<FileSource>, PdfError> {
        Ok(Arc::new(FileSource::open(&self.path)?))
    }

    /// The update to show on top of the base; None when there is none.
    pub fn tail(&self) -> Option<Arc<Vec<u8>>> {
        self.tail.clone()
    }

    fn at(&self) -> u64 {
        self.undo.last().map_or(0, |(s, _)| *s)
    }

    pub fn status(&self) -> Status {
        Status { dirty: self.at() != self.saved_at, can_undo: !self.undo.is_empty(), can_redo: !self.redo.is_empty() }
    }

    /// The unsaved work, for a recovery file; None when there is none.
    pub fn recovery(&self) -> Option<Recovery> {
        if !self.status().dirty {
            return None;
        }
        Some(Recovery {
            path: self.path.clone(),
            stamp: stamp_of(&self.path)?,
            written: now_ms(),
            entries: self.entries.clone(),
            imported: self.imported.clone(),
            undo: self.undo.clone(),
            redo: self.redo.clone(),
            next_id: self.next_id,
            next_seq: self.next_seq,
            saved_at: self.saved_at,
            orders: self.orders.clone(),
            order_at: self.order_at,
            next_key: self.next_key,
            images: self.images.clone(),
            foreign: self.foreign.iter().map(|f| (f.path.clone(), f.copied.clone())).collect(),
            layers: self.layers.clone(),
            outlines: self.outline.all.clone(),
            outline_at: self.outline.at,
            next_item: self.next_item,
            field_values: fields::to_list(&self.field_values),
            flattened: self.flattened,
            props: self.props.all.clone(),
            props_at: self.props.at,
            catalog_meta: self.catalog_meta.all.clone(),
            catalog_meta_at: self.catalog_meta.at,
        })
    }

    /// True if `r` was written for this file as it is now.
    pub fn can_restore(&self, r: &Recovery) -> bool {
        stamp_of(&self.path) == Some(r.stamp)
    }

    /// Takes back unsaved work from a recovery file. Returns what changed.
    pub fn restore(&mut self, r: Recovery) -> Result<Effect, EditError> {
        if !self.can_restore(&r) {
            return Err(EditError::Io(std::io::Error::other("the file has changed since")));
        }
        // A block open for typing belongs to the work being replaced.
        let live_key = self.drop_live_key();
        self.group = None;
        self.ocr_run = None;
        self.entries = r.entries;
        self.imported = r.imported;
        self.undo = r.undo;
        self.redo = r.redo;
        self.next_id = r.next_id;
        self.next_seq = r.next_seq;
        self.saved_at = r.saved_at;
        self.field_values = fields::from_list(r.field_values);
        self.flattened = r.flattened;
        self.props = Versioned { all: r.props, at: r.props_at };
        self.props.clamp();
        self.catalog_meta = Versioned { all: r.catalog_meta, at: r.catalog_meta_at };
        self.catalog_meta.clamp();
        let mut layout = self.flattened;
        if !self.field_values.is_empty() {
            self.base_fields()?;
        }
        if !r.orders.is_empty() {
            // Pages from other files are copied again, in the same order, so
            // they get the same numbers.
            let mut foreign = Vec::new();
            for (path, copied) in &r.foreign {
                let mut f = pages::Foreign::open(path)?;
                for p in copied {
                    f.copy_page(*p)?;
                }
                foreign.push(f);
            }
            self.foreign = foreign;
            self.orders = r.orders;
            self.order_at = r.order_at.min(self.orders.len() - 1);
            self.next_key = r.next_key;
            self.images = r.images;
            self.layers = r.layers;
            self.outline = Versioned { all: r.outlines, at: r.outline_at };
            self.outline.clamp();
            self.next_item = r.next_item;
            self.reindex();
            layout = true;
        }
        self.rebuild()?;
        let pages: BTreeSet<u32> =
            self.entries.values().flat_map(|e| e.versions.iter().filter_map(|a| self.index_of(a.page))).collect();
        let redraw = if layout { Vec::new() } else { live_key.and_then(|k| self.index_of(k)).into_iter().collect() };
        Ok(Effect {
            pages: pages.into_iter().collect(),
            redraw,
            layout,
            fields: self.flattened || !self.field_values.is_empty(),
            outline: self.outline.at.is_some(),
        })
    }

    /// Reads the annotations of the page at `page` from the base file, once.
    /// (Pages inserted from elsewhere have none to read.)
    pub fn import(&mut self, page: u32) -> Result<(), PdfError> {
        let Some(slot) = self.order().get(page as usize) else {
            return Err(PdfError::Damaged(format!("no page {page}")));
        };
        let key = slot.key;
        if slot.src != PageSrc::Base(key) || !self.imported.insert(key) {
            return Ok(());
        }
        let (_, _, annots) = self.base.page_annots(key)?;
        let mut ref_to_nm: HashMap<Ref, String> = HashMap::new();
        let mut parsed: Vec<(Ref, Annot, Option<Ref>)> = Vec::new();
        for o in annots {
            let Some(r) = o.as_ref() else { continue };
            let Ok(obj) = self.base.get(r) else { continue };
            let Some(d) = obj.as_dict() else { continue };
            if let Some(nm) = d.get(b"NM").and_then(Obj::text).filter(|s| !s.is_empty()) {
                ref_to_nm.insert(r, nm);
            }
            let Some(a) = Annot::from_dict(key, d) else { continue };
            let irt = d.get(b"IRT").and_then(Obj::as_ref);
            parsed.push((r, a, irt));
        }
        for (r, mut a, irt) in parsed {
            if let Some(parent) = irt.and_then(|pr| ref_to_nm.get(&pr)) {
                a.in_reply_to = Some(parent.clone());
            }
            self.next_id += 1;
            self.entries.insert(
                self.next_id,
                Entry { versions: vec![a], cur: 0, alive: true, base: Some((r, 0)), template: None },
            );
        }
        Ok(())
    }

    /// `a` with its page given as the index it is at now.
    fn at_index(&self, a: &Annot) -> Option<Annot> {
        let mut a = a.clone();
        a.page = self.index_of(a.page)?;
        Some(a)
    }

    /// Draws every annotation and form field into its page (undoable until saved).
    pub fn flatten(&mut self) -> Result<Effect, EditError> {
        if self.flattened {
            return Ok(Effect::none());
        }
        self.commit(Command::Flatten { on: true })
    }

    pub fn is_flattened(&self) -> bool {
        self.flattened
    }

    /// The annotations on the page at `page` now (import it first).
    pub fn list(&self, page: u32) -> Vec<Listed> {
        if self.flattened {
            return Vec::new();
        }
        let Some(key) = self.key_of(page) else { return Vec::new() };
        self.entries
            .iter()
            .filter(|(_, e)| e.alive && e.annot().page == key)
            .filter_map(|(id, e)| Some(Listed { id: *id, annot: self.at_index(e.annot())? }))
            .collect()
    }

    /// An annotation, with its page as an index.
    pub fn get(&self, id: AnnotId) -> Option<Annot> {
        self.entries.get(&id).filter(|e| e.alive).and_then(|e| self.at_index(e.annot()))
    }

    fn keyed(&self, mut a: Annot) -> Result<Annot, EditError> {
        a.page = self.key_of(a.page).ok_or(EditError::Pages(format!("there is no page {}", a.page + 1)))?;
        Ok(a)
    }

    /// Applies `cmd` forward, rebuilds the incremental update, and records
    /// the undo step only on success. On failure, reverts state and newly
    /// appended arena entries so `undo`, `redo`, and `status()` are unchanged.
    fn commit(&mut self, cmd: Command) -> Result<Effect, EditError> {
        self.commit_batch(vec![cmd])
    }

    /// Like [`Self::commit`], for an atomic multi-command step (e.g.
    /// `set_fields`, `redraw_fields`, `set_display_doc_title`).
    fn commit_batch(&mut self, cmds: Vec<Command>) -> Result<Effect, EditError> {
        if cmds.is_empty() {
            return Ok(Effect::none());
        }
        let live_key = self.drop_live_key();
        let mut ke = KeyEffect::default();
        for &cmd in &cmds {
            ke.merge(self.apply(cmd, false));
        }
        if let Err(e) = self.rebuild() {
            for &cmd in cmds.iter().rev() {
                let _ = self.apply(cmd, true);
                self.rollback_arena(cmd);
            }
            if live_key.is_some() {
                // Rebuild without the dropped live hole so it never lingers.
                let _ = self.rebuild();
            }
            return Err(e.into());
        }
        self.record_batch(&cmds);
        if let Some(k) = live_key {
            ke.redraw_keys.push(k);
        }
        Ok(ke.resolve(|k| self.index_of(k)))
    }

    /// Records `cmds` as one undo step (or appends them to the open group)
    /// and clears the redo stack. Called only after `rebuild()` succeeds.
    fn record_batch(&mut self, cmds: &[Command]) {
        let seq = match self.group {
            Some(Some(seq)) if self.undo.last().is_some_and(|u| u.0 == seq) => seq,
            _ => {
                self.next_seq += 1;
                if let Some(g) = &mut self.group {
                    *g = Some(self.next_seq);
                }
                self.next_seq
            }
        };
        for &c in cmds {
            self.undo.push((seq, c));
        }
        self.redo.clear();
    }

    /// Trims arena items appended for `c` before a failed `rebuild()`.
    fn rollback_arena(&mut self, c: Command) {
        match c {
            Command::Add(id) => {
                self.entries.remove(&id);
            }
            Command::Change { id, from, .. } => {
                if let Some(e) = self.entries.get_mut(&id) {
                    e.versions.pop();
                    e.cur = from;
                }
            }
            Command::Field { obj, from, .. } => {
                if let Some(e) = self.field_values.get_mut(&obj) {
                    e.versions.pop();
                    e.shown.truncate(e.versions.len());
                    e.cur = from;
                }
            }
            Command::Pages { .. } => {
                self.orders.pop();
            }
            Command::Version { kind, from, .. } => match kind {
                SlotKind::Outline => self.outline.pop_last(from),
                SlotKind::Props => self.props.pop_last(from),
                SlotKind::CatalogMeta => self.catalog_meta.pop_last(from),
            },
            Command::Remove(_) | Command::Flatten { .. } => {}
        }
    }

    /// Starts a group: the changes until `end_group` are one undo step
    /// (agents' batch, M14).
    pub fn begin_group(&mut self) {
        self.group = Some(None);
    }

    /// Whether a group is open (changes go into its undo step).
    pub fn in_group(&self) -> bool {
        self.group.is_some()
    }

    /// Ends the group `begin_group` started. With `keep` false its changes
    /// are taken back and cannot be redone (a batch that failed part way);
    /// returns what changed.
    pub fn end_group(&mut self, keep: bool) -> Result<Effect, EditError> {
        let Some(Some(seq)) = self.group.take() else { return Ok(Effect::none()) };
        if keep || self.undo.last().is_none_or(|u| u.0 != seq) {
            return Ok(Effect::none());
        }
        let effect = self.undo()?;
        self.redo.retain(|r| r.0 != seq);
        Ok(effect)
    }

    /// Adds an annotation; returns its id and what changed.
    pub fn add(&mut self, a: Annot) -> Result<(AnnotId, Effect), EditError> {
        let a = self.keyed(a)?;
        self.next_id += 1;
        let id = self.next_id;
        self.entries.insert(id, Entry { versions: vec![a], cur: 0, alive: false, base: None, template: None });
        let effect = self.commit(Command::Add(id))?;
        Ok((id, effect))
    }

    /// Deletes an annotation; returns what changed.
    pub fn remove(&mut self, id: AnnotId) -> Result<Effect, EditError> {
        self.entries.get(&id).filter(|e| e.alive).ok_or(EditError::Unknown(id))?;
        self.commit(Command::Remove(id))
    }

    /// Replaces an annotation with a changed version; returns what changed
    /// (it may have moved between pages).
    pub fn change(&mut self, id: AnnotId, a: Annot) -> Result<Effect, EditError> {
        let a = self.keyed(a)?;
        let e = self.entries.get_mut(&id).filter(|e| e.alive).ok_or(EditError::Unknown(id))?;
        if *e.annot() == a {
            return Ok(Effect::none());
        }
        let from = e.cur;
        let to = e.versions.len();
        e.versions.push(a);
        self.commit(Command::Change { id, from, to })
    }

    /// Undoes the last command; returns what changed.
    /// A step is every command with the same number (a group's are many).
    pub fn undo(&mut self) -> Result<Effect, EditError> {
        let Some(&(seq, _)) = self.undo.last() else { return self.closed_live() };
        let live_key = self.drop_live_key();
        let mut ke = KeyEffect::default();
        while let Some(&(s, c)) = self.undo.last()
            && s == seq
        {
            self.undo.pop();
            self.redo.push((s, c));
            ke.merge(self.apply(c, true));
        }
        self.rebuild()?;
        if let Some(k) = live_key {
            ke.redraw_keys.push(k);
        }
        Ok(ke.resolve(|k| self.index_of(k)))
    }

    pub fn redo(&mut self) -> Result<Effect, EditError> {
        let Some(&(seq, _)) = self.redo.last() else { return self.closed_live() };
        let live_key = self.drop_live_key();
        let mut ke = KeyEffect::default();
        while let Some(&(s, c)) = self.redo.last()
            && s == seq
        {
            self.redo.pop();
            self.undo.push((s, c));
            ke.merge(self.apply(c, false));
        }
        self.rebuild()?;
        if let Some(k) = live_key {
            ke.redraw_keys.push(k);
        }
        Ok(ke.resolve(|k| self.index_of(k)))
    }

    /// Applies or reverts `c`; returns page-keyed effects (resolved to
    /// indexes after every command in the step has run and reindexed).
    fn apply(&mut self, c: Command, backwards: bool) -> KeyEffect {
        match c {
            Command::Field { obj, from, to } => {
                let Some(e) = self.field_values.get_mut(&obj) else { return KeyEffect::default() };
                e.cur = if backwards { from } else { to };
                // Keys of base pages are their indexes in the base file.
                let page_keys = self
                    .fields
                    .iter()
                    .flatten()
                    .filter(|f| f.obj == obj)
                    .flat_map(|f| f.widgets.iter().map(|w| w.page))
                    .collect();
                KeyEffect { page_keys, fields: true, ..KeyEffect::default() }
            }
            Command::Version { kind, from, to } => {
                let at = if backwards { from } else { to };
                match kind {
                    SlotKind::Outline => {
                        self.outline.set(at);
                        KeyEffect { outline: true, ..KeyEffect::default() }
                    }
                    SlotKind::Props => {
                        self.props.set(at);
                        KeyEffect::default()
                    }
                    SlotKind::CatalogMeta => {
                        self.catalog_meta.set(at);
                        KeyEffect::default()
                    }
                }
            }
            Command::Flatten { on } => {
                self.flattened = on != backwards;
                KeyEffect { layout: true, fields: true, ..KeyEffect::default() }
            }
            Command::Pages { from, to } => {
                let (a, b) = if backwards { (to, from) } else { (from, to) };
                let ke = pages::diff_order_keys(&self.orders[a], &self.orders[b]);
                self.order_at = b;
                self.reindex();
                ke
            }
            Command::Add(id) | Command::Remove(id) => {
                let adding = matches!(c, Command::Add(_)) != backwards;
                let Some(e) = self.entries.get_mut(&id) else { return KeyEffect::default() };
                e.alive = adding;
                KeyEffect { page_keys: vec![e.annot().page], ..KeyEffect::default() }
            }
            Command::Change { id, from, to } => {
                let Some(e) = self.entries.get_mut(&id) else { return KeyEffect::default() };
                let before = e.annot().page;
                e.cur = if backwards { from } else { to };
                KeyEffect { page_keys: pages_of(&[before, e.annot().page]), ..KeyEffect::default() }
            }
        }
    }

    /// Sets the document's primary language (catalog `/Lang`, BCP 47 tag such
    /// as `"en"` or `"ar"`), as one undoable step (M20). Nothing else changes.
    pub fn set_document_language(&mut self, lang: &str) -> Result<Effect, EditError> {
        let lang = lang.trim();
        if lang.is_empty() {
            return Err(EditError::Pages("document language cannot be empty".into()));
        }
        let mut next = self.catalog_meta.current().map(|m| (**m).clone()).unwrap_or_default();
        if next.lang.as_deref() == Some(lang) {
            return Ok(Effect::none());
        }
        next.lang = Some(lang.to_string());
        let (from, to) = self.catalog_meta.push(next);
        self.commit(Command::Version { kind: SlotKind::CatalogMeta, from, to })
    }

    /// Shows the document title in the window title bar (catalog
    /// `/ViewerPreferences /DisplayDocTitle true`) and optionally sets the
    /// document's title when given, all as one undoable step (M20).
    pub fn set_display_doc_title(&mut self, title: Option<&str>) -> Result<Effect, EditError> {
        let new_title = title.map(str::trim).filter(|s| !s.is_empty());
        let need_title = new_title.is_some_and(|t| t != self.properties().props.title);
        let mut next = self.catalog_meta.current().map(|m| (**m).clone()).unwrap_or_default();
        let need_vp = next.display_doc_title != Some(true);
        if !need_title && !need_vp {
            return Ok(Effect::none());
        }
        let mut cmds = Vec::new();
        if let Some(t) = new_title
            && need_title
        {
            let mut p = self.properties().props;
            p.title = t.to_string();
            let (from, to) = self.props.push(p);
            cmds.push(Command::Version { kind: SlotKind::Props, from, to });
        }
        if need_vp {
            next.display_doc_title = Some(true);
            let (from, to) = self.catalog_meta.push(next);
            cmds.push(Command::Version { kind: SlotKind::CatalogMeta, from, to });
        }
        self.commit_batch(cmds)
    }

    /// Rebuilds the update from the current state.
    fn rebuild(&mut self) -> Result<(), PdfError> {
        #[cfg(test)]
        if std::mem::take(&mut self.fail_next_rebuild) {
            return Err(PdfError::Damaged("injected rebuild failure".into()));
        }
        let (mut objects, assigned) = self.objects()?;
        let info = self.info_objects(&mut objects);
        self.assigned = assigned;
        self.tail =
            if objects.is_empty() { None } else { Some(Arc::new(write::update_with_info(&self.base, &objects, info))) };
        Ok(())
    }

    /// The objects an update must write, and the objects new annotations
    /// get. While a block is open for typing, its page has the live list.
    fn objects(&self) -> Result<Planned, PdfError> {
        match self.live_order() {
            Some(order) => self.objects_for(&order, false),
            None => self.objects_for(self.order(), false),
        }
    }

    /// True if `r` is the pop-up window of an annotation that is leaving.
    fn removes_popup(&self, r: Ref, leaving: &HashSet<Ref>) -> bool {
        if leaving.is_empty() {
            return false;
        }
        self.base
            .get(r)
            .ok()
            .and_then(|o| o.as_dict().cloned())
            .filter(|d| d.name(b"Subtype") == Some(b"Popup"))
            .and_then(|d| d.get(b"Parent").and_then(Obj::as_ref))
            .is_some_and(|p| leaving.contains(&p))
    }

    /// Writes the document to `target` (its own file, or a new one for
    /// Save As) and makes that the base. Returns the bytes written.
    pub fn save(&mut self, target: &Path) -> Result<u64, EditError> {
        self.save_with(target, true)
    }

    /// Saves as `save` does, but always appends the update, even when pages
    /// were deleted: a signed file keeps its signed bytes (M18). What the
    /// deleted pages showed stays in the file's earlier version.
    pub fn save_appending(&mut self, target: &Path) -> Result<u64, EditError> {
        self.save_with(target, false)
    }

    /// True if `save` would write the whole file anew (pages of the base
    /// file were deleted), which breaks any signature in it.
    pub fn save_rewrites(&self) -> bool {
        self.pages_changed() && self.drops_base_pages()
    }

    /// Writes the document as it would be saved (the base file and the
    /// update, a paragraph open for typing left out) through `finish`, which
    /// returns the bytes to write to `target`: signing (M18) appends its own
    /// update. The result becomes the base, as after a save that wrote the
    /// file anew. Nothing is written when `finish` fails.
    pub fn save_through<E: std::fmt::Display>(
        &mut self,
        target: &Path,
        finish: impl FnOnce(Vec<u8>) -> Result<Vec<u8>, E>,
    ) -> Result<u64, EditError> {
        self.drop_live();
        self.rebuild()?;
        let mut data = std::fs::read(&self.path)?;
        if let Some(t) = &self.tail {
            data.extend_from_slice(t);
        }
        let out = finish(data).map_err(|e| EditError::Pages(e.to_string()))?;
        crate::atomic::write_atomic(target, &out)?;
        let len = out.len() as u64;
        let pw = self.password.clone();
        self.reopen(target, &pw)?;
        Ok(len)
    }

    fn save_with(&mut self, target: &Path, may_rewrite: bool) -> Result<u64, EditError> {
        self.drop_live();
        self.rebuild()?;
        if self.pages_changed() {
            // Deleted pages: the whole file is written anew so that what
            // they showed is really gone. Otherwise the update is appended.
            // A damaged file that cannot be written anew is appended to.
            let whole = if may_rewrite && self.drops_base_pages() {
                self.write_whole(self.tail.clone().unwrap_or_default(), target).ok()
            } else {
                None
            };
            let len = match whole {
                Some(len) => len,
                None => self.append_to(target)?,
            };
            // Page keys, objects and history all refer to the old file:
            // start again from the saved one.
            let pw = self.password.clone();
            self.reopen(target, &pw)?;
            return Ok(len);
        }
        let len = self.append_to(target)?;
        self.base = open_base(target, self.password.as_bytes())?;
        self.field_boxes_cache = std::sync::OnceLock::new();
        self.own_cache = Default::default();
        self.path = target.to_path_buf();
        for (id, e) in &mut self.entries {
            if e.alive {
                let r = self.assigned.get(id).copied().or(e.base.map(|b| b.0));
                e.base = r.map(|r| (r, e.cur));
                e.template = None;
            } else {
                e.base = None;
            }
        }
        self.assigned.clear();
        for e in self.field_values.values_mut() {
            e.saved = e.cur;
        }
        self.tail = None;
        self.saved_at = self.at();
        Ok(len)
    }

    /// Writes the document as it is now to `target`, a file other than its
    /// own, and goes on working on its own file (Save a copy, agents M14):
    /// the session, its history and what is unsaved are unchanged. A
    /// paragraph open for typing is left out, as a save would. Returns the
    /// bytes written.
    pub fn save_copy(&self, target: &Path) -> Result<u64, EditError> {
        if same_file(target, &self.path) {
            return Err(EditError::Pages("a copy cannot replace the document's own file: save it instead".into()));
        }
        let (mut objects, _) = self.objects_for(self.order(), false)?;
        let info = self.info_objects(&mut objects);
        let tail =
            if objects.is_empty() { None } else { Some(Arc::new(write::update_with_info(&self.base, &objects, info))) };
        if self.pages_changed()
            && self.drops_base_pages()
            && let Ok(len) = self.write_whole(tail.clone().unwrap_or_default(), target)
        {
            return Ok(len);
        }
        self.append_tail(tail.as_deref().map(Vec::as_slice), target)
    }

    /// Writes base plus update to `target` through a temporary file.
    fn append_to(&self, target: &Path) -> Result<u64, EditError> {
        self.append_tail(self.tail.as_deref().map(Vec::as_slice), target)
    }

    /// Writes base plus `tail` to `target` through a temporary file.
    fn append_tail(&self, tail: Option<&[u8]>, target: &Path) -> Result<u64, EditError> {
        crate::atomic::write_atomic_with(target, |f| -> Result<u64, EditError> {
            let mut src = std::fs::File::open(&self.path)?;
            std::io::copy(&mut src, f)?;
            if let Some(t) = tail {
                f.write_all(t)?;
            }
            Ok(f.metadata()?.len())
        })
    }
}

fn pages_of(p: &[u32]) -> Vec<u32> {
    let mut v = p.to_vec();
    v.sort_unstable();
    v.dedup();
    v
}

/// True if `a` and `b` name the same file (either may not exist yet).
fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

pub use crate::atomic::temp_path_for;

fn reals(v: &[f32]) -> Obj {
    Obj::Array(v.iter().map(|x| Obj::Real(*x as f64)).collect())
}

fn deflate(d: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = z.write_all(d);
    z.finish().unwrap_or_default()
}

/// The objects of an embedded subset font; returns the Type0 font. The
/// program is compressed when `compress` says so.
#[doc(hidden)]
pub fn font_objects(f: &edits_text::PdfFont, compress: bool, alloc: &mut dyn FnMut(Obj) -> Ref) -> Ref {
    let mut file = Dict::default();
    file.set(b"Length1", Obj::Int(f.program.len() as i64));
    let program = if compress {
        file.set(b"Filter", Obj::name("FlateDecode"));
        deflate(&f.program)
    } else {
        f.program.clone()
    };
    let file = alloc(Obj::Stream(file, program));
    let base = Obj::name(&f.base_font);
    let mut desc = Dict::default();
    desc.set(b"Type", Obj::name("FontDescriptor"));
    desc.set(b"FontName", base.clone());
    desc.set(b"Flags", Obj::Int(4));
    desc.set(b"FontBBox", reals(&f.bbox));
    desc.set(b"ItalicAngle", Obj::Int(0));
    desc.set(b"Ascent", Obj::Real(f.ascent as f64));
    desc.set(b"Descent", Obj::Real(f.descent as f64));
    desc.set(b"CapHeight", Obj::Real(f.cap_height as f64));
    desc.set(b"StemV", Obj::Int(80));
    desc.set(b"FontFile2", Obj::Ref(file));
    let desc = alloc(Obj::Dict(desc));
    let mut info = Dict::default();
    info.set(b"Registry", Obj::Str(b"Adobe".to_vec()));
    info.set(b"Ordering", Obj::Str(b"Identity".to_vec()));
    info.set(b"Supplement", Obj::Int(0));
    let mut w = Vec::new();
    for (g, width) in &f.widths {
        w.push(Obj::Int(*g as i64));
        w.push(Obj::Array(vec![Obj::Real(*width as f64)]));
    }
    let mut cid = Dict::default();
    cid.set(b"Type", Obj::name("Font"));
    cid.set(b"Subtype", Obj::name("CIDFontType2"));
    cid.set(b"BaseFont", base.clone());
    cid.set(b"CIDSystemInfo", Obj::Dict(info));
    cid.set(b"FontDescriptor", Obj::Ref(desc));
    cid.set(b"W", Obj::Array(w));
    cid.set(b"DW", Obj::Int(1000));
    cid.set(b"CIDToGIDMap", Obj::name("Identity"));
    let cid = alloc(Obj::Dict(cid));
    let tu = alloc(Obj::Stream(Dict::default(), f.to_unicode.clone()));
    let mut t0 = Dict::default();
    t0.set(b"Type", Obj::name("Font"));
    t0.set(b"Subtype", Obj::name("Type0"));
    t0.set(b"BaseFont", base);
    t0.set(b"Encoding", Obj::name("Identity-H"));
    t0.set(b"DescendantFonts", Obj::Array(vec![Obj::Ref(cid)]));
    t0.set(b"ToUnicode", Obj::Ref(tu));
    alloc(Obj::Dict(t0))
}

/// An image XObject (and its soft mask); returns the image.
fn image_objects(img: &crate::image::PdfImage, alloc: &mut dyn FnMut(Obj) -> Ref) -> Ref {
    let mut d = Dict::default();
    d.set(b"Type", Obj::name("XObject"));
    d.set(b"Subtype", Obj::name("Image"));
    d.set(b"Width", Obj::Int(img.width as i64));
    d.set(b"Height", Obj::Int(img.height as i64));
    d.set(b"BitsPerComponent", Obj::Int(8));
    if let Some(alpha) = &img.alpha {
        let mut m = d.clone();
        m.set(b"ColorSpace", Obj::name("DeviceGray"));
        m.set(b"Filter", Obj::name("FlateDecode"));
        let mask = alloc(Obj::Stream(m, alpha.clone()));
        d.set(b"SMask", Obj::Ref(mask));
    }
    d.set(b"ColorSpace", Obj::name(&img.color_space));
    d.set(b"Filter", Obj::name(&img.filter));
    alloc(Obj::Stream(d, img.data.clone()))
}

/// The appearance stream of `a`, as edits draws it. Fonts and pictures it
/// uses are added through `alloc`, which returns their object references.
fn appearance(a: &Annot, alloc: &mut dyn FnMut(Obj) -> Ref) -> Obj {
    use crate::model::{Kind, TEXT_PAD};
    let mut gs = Dict::default();
    gs.set(b"Type", Obj::name("ExtGState"));
    for (k, v) in crate::ap::graphics_state(a) {
        gs.set(
            k.as_bytes(),
            match v {
                crate::ap::GsValue::Num(x) => Obj::Real(x as f64),
                crate::ap::GsValue::Name(n) => Obj::name(n),
            },
        );
    }
    let mut ext = Dict::default();
    ext.set(b"GS0", Obj::Dict(gs));
    let mut res = Dict::default();
    res.set(b"ExtGState", Obj::Dict(ext));
    let mut content = crate::ap::content(a);
    let [l, b, r, t] = a.rect;
    // Text: a text box's contents, or a stamp's word scaled to its frame.
    let text = match a.kind {
        Kind::FreeText if !a.contents.trim().is_empty() => {
            let lay = a.text_layout();
            Some((lay, l + TEXT_PAD, t - TEXT_PAD, r - l - 2.0 * TEXT_PAD))
        }
        Kind::Stamp if a.image.is_none() && !a.label.is_empty() => {
            // Fit the ink (not the font's line box) inside the frame, centred.
            let one = edits_text::layout(&a.label.replace('\n', " "), 10.0, 0.0);
            one.ink().map(|ink| {
                let pad = (t - b) * crate::model::STAMP_PAD;
                let (iw, ih) = ((ink[2] - ink[0]).max(0.1), (ink[3] - ink[1]).max(0.1));
                let k = ((r - l - 2.0 * pad) / iw).min((t - b - 2.0 * pad) / ih);
                let lay = edits_text::layout(&a.label.replace('\n', " "), (10.0 * k).max(0.5), 0.0);
                // Line start and baseline that put the scaled ink box in the middle.
                let x = (l + r) / 2.0 - (ink[0] + ink[2]) / 2.0 * k;
                let baseline = (b + t) / 2.0 - (ink[1] + ink[3]) / 2.0 * k;
                let top = baseline + lay.first_baseline();
                let w = lay.lines.first().map_or(0.0, |x| x.width);
                (lay, x, top, w)
            })
        }
        Kind::Line | Kind::PolyLine | Kind::Polygon => a.caption().map(|(lay, x, baseline)| {
            let top = baseline + lay.first_baseline();
            let w = lay.lines.first().map_or(0.0, |x| x.width);
            (lay, x, top, w)
        }),
        _ => None,
    };
    if let Some((lay, left, top, width)) = text {
        let pt = edits_text::pdf_text(&[(&lay, left, top, width, &[edits_text::paint(a.color)])], "F0");
        let font = font_objects(&pt.font, true, alloc);
        let mut fonts = Dict::default();
        fonts.set(b"F0", Obj::Ref(font));
        res.set(b"Font", Obj::Dict(fonts));
        content += &format!(
            "q {} {} {} {} re W n\n{}Q\n",
            crate::pdf::object::real(l as f64),
            crate::pdf::object::real(b as f64),
            crate::pdf::object::real((r - l) as f64),
            crate::pdf::object::real((t - b) as f64),
            pt.ops
        );
    }
    if let Some(img) = a.image.as_deref().filter(|_| a.kind == Kind::Stamp) {
        let im = image_objects(img, alloc);
        let mut xo = Dict::default();
        xo.set(b"Im0", Obj::Ref(im));
        res.set(b"XObject", Obj::Dict(xo));
        content += &format!(
            "q {} 0 0 {} {} {} cm /Im0 Do Q\n",
            crate::pdf::object::real((r - l) as f64),
            crate::pdf::object::real((t - b) as f64),
            crate::pdf::object::real(l as f64),
            crate::pdf::object::real(b as f64)
        );
    }
    let mut form = Dict::default();
    form.set(b"Type", Obj::name("XObject"));
    form.set(b"Subtype", Obj::name("Form"));
    form.set(b"BBox", reals(&a.rect));
    form.set(b"Resources", Obj::Dict(res));
    Obj::Stream(form, content.into_bytes())
}

/// The annotation dictionary for `a`: the file's own dictionary with the
/// fields edits manages replaced (so keys edits does not know survive), or
/// a new one.
fn annot_dict(a: &Annot, base: Option<Dict>, page: Ref, ap: Option<Ref>, irt: Option<Ref>) -> Dict {
    let had_base = base.is_some();
    let mut d = base.unwrap_or_default();
    d.set(b"Type", Obj::name("Annot"));
    if a.kind.drawable() {
        d.set(b"Subtype", Obj::name(a.kind.subtype()));
    }
    d.set(b"Rect", reals(&a.rect));
    d.set(b"P", Obj::Ref(page));
    if !had_base {
        // Print (bit 3), as other readers do for comments.
        d.set(b"F", Obj::Int(4));
    }
    match a.kind {
        // A text box's /C is its background; its text colour is in /DA.
        crate::model::Kind::FreeText => {
            match a.fill {
                Some(f) => d.set(b"C", reals(&f)),
                None => d.remove(b"C"),
            }
            let [r, g, b] = a.color;
            let da = format!(
                "/Helv {} Tf {} {} {} rg",
                crate::pdf::object::real(a.font_size as f64),
                crate::pdf::object::real(r as f64),
                crate::pdf::object::real(g as f64),
                crate::pdf::object::real(b as f64)
            );
            d.set(b"DA", Obj::Str(da.into_bytes()));
            let rtl = a.text_layout().lines.first().is_some_and(|l| l.rtl);
            d.set(b"Q", Obj::Int(if rtl { 2 } else { 0 }));
            d.set(b"CA", Obj::Real(a.opacity as f64));
        }
        k if k.drawable() => {
            d.set(b"C", reals(&a.color));
            d.set(b"CA", Obj::Real(a.opacity as f64));
        }
        _ => {}
    }
    match a.kind {
        crate::model::Kind::Note => {
            let name = if a.stamp_name.is_empty() { "Comment" } else { a.stamp_name.as_str() };
            d.set(b"Name", Obj::name(name));
            if d.get(b"Open").is_none() {
                d.set(b"Open", Obj::Bool(false));
            }
        }
        crate::model::Kind::Stamp if !a.label.is_empty() => {
            // Kept so that edits can draw the stamp again after reopening.
            d.set(b"EditsLabel", encode_text(&a.label));
            d.set(b"Name", Obj::name(if a.stamp_name.is_empty() { "Draft" } else { a.stamp_name.as_str() }));
        }
        crate::model::Kind::Stamp if a.image.is_some() => d.set(b"Name", Obj::name("Image")),
        crate::model::Kind::Stamp if !a.stamp_name.is_empty() => d.set(b"Name", Obj::name(&a.stamp_name)),
        _ => {}
    }
    if !a.nm.is_empty() {
        d.set(b"NM", encode_text(&a.nm));
    }
    if let Some(parent) = irt {
        d.set(b"IRT", Obj::Ref(parent));
        d.set(b"RT", Obj::name(a.reply_type.as_deref().unwrap_or("R")));
    }
    if !a.created.is_empty() {
        d.set(b"CreationDate", Obj::Str(a.created.as_bytes().to_vec()));
    }
    if !a.modified.is_empty() {
        d.set(b"M", Obj::Str(a.modified.as_bytes().to_vec()));
        if !had_base && a.created.is_empty() {
            d.set(b"CreationDate", Obj::Str(a.modified.as_bytes().to_vec()));
        }
    }
    match a.author.as_str() {
        "" => d.remove(b"T"),
        t => d.set(b"T", encode_text(t)),
    }
    let old_contents = d.get(b"Contents").and_then(Obj::text).unwrap_or_default();
    if old_contents != a.contents {
        // Rich text would now say something else.
        d.remove(b"RC");
    }
    match a.contents.as_str() {
        "" => d.remove(b"Contents"),
        c => d.set(b"Contents", encode_text(c)),
    }
    if a.kind.is_markup() {
        d.set(b"QuadPoints", reals(&a.quads.concat()));
    }
    if a.kind == crate::model::Kind::Ink {
        d.set(b"InkList", Obj::Array(a.ink.iter().map(|s| reals(&s.concat())).collect()));
    }
    if matches!(a.kind, crate::model::Kind::PolyLine | crate::model::Kind::Polygon) {
        d.set(b"Vertices", reals(&a.vertices.concat()));
    }
    if a.kind == crate::model::Kind::Polygon {
        match a.fill {
            Some(f) => d.set(b"IC", reals(&f)),
            None => d.remove(b"IC"),
        }
    }
    if let Some(m) = &a.measure {
        d.set(b"IT", Obj::name(m.kind.intent()));
        if let Ok(o) = crate::pdf::object::parse(&m.dict, &mut 0) {
            d.set(b"Measure", o);
        }
    }
    if let Some(l) = a.line {
        d.set(b"L", reals(&l));
        let end = match (a.arrow, a.measure.is_some()) {
            (true, _) => "ClosedArrow",
            (false, true) => "Butt",
            (false, false) => "None",
        };
        let start = if a.measure.is_some() { "Butt" } else { "None" };
        d.set(b"LE", Obj::Array(vec![Obj::name(start), Obj::name(end)]));
        if a.arrow {
            d.set(b"IC", reals(&a.color));
        }
    }
    if matches!(a.kind, crate::model::Kind::Square | crate::model::Kind::Circle) {
        match a.fill {
            Some(f) => d.set(b"IC", reals(&f)),
            None => d.remove(b"IC"),
        }
    }
    if a.kind.drawable()
        && !a.kind.is_markup()
        && !matches!(a.kind, crate::model::Kind::Note | crate::model::Kind::Stamp)
    {
        let mut bs = Dict::default();
        bs.set(b"W", Obj::Real(a.width as f64));
        d.set(b"BS", Obj::Dict(bs));
        d.remove(b"Border");
    }
    match ap {
        Some(r) => {
            let mut apd = Dict::default();
            apd.set(b"N", Obj::Ref(r));
            d.set(b"AP", Obj::Dict(apd));
            d.remove(b"AS");
        }
        // Kept appearance from another app: it follows /Rect when moved.
        None if a.own_ap => d.remove(b"AP"),
        None => {}
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;

    fn temp_pdf(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("edits-session-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, crate::pdf::write::tiny_pdf()).unwrap();
        p
    }

    /// The annotations PDF readers would see in base plus update.
    fn seen(s: &Session) -> Vec<Annot> {
        let mut bytes = std::fs::read(s.path()).unwrap();
        if let Some(t) = s.tail() {
            bytes.extend_from_slice(&t);
        }
        let f = PdfFile::open(bytes).unwrap();
        let (_, _, annots) = f.page_annots(0).unwrap();
        annots.iter().filter_map(|o| Annot::from_dict(0, f.resolve(o).unwrap().as_dict()?)).collect()
    }

    fn highlight() -> Annot {
        let mut a = Annot::new(0, Kind::Highlight);
        a.quads = vec![[10.0, 90.0, 60.0, 90.0, 10.0, 80.0, 60.0, 80.0]];
        a.fit_rect();
        a.color = [1.0, 1.0, 0.0];
        a
    }

    #[test]
    fn edits_build_an_update_that_readers_see() {
        let path = temp_pdf("a.pdf");
        let original = std::fs::read(&path).unwrap();
        let mut s = Session::open(&path).unwrap();
        s.import(0).unwrap();
        let listed = s.list(0);
        assert_eq!(listed.len(), 1);
        let square = listed[0].id;
        assert_eq!(listed[0].annot.kind, Kind::Square);
        assert!(!listed[0].annot.own_ap);
        assert!(s.tail().is_none() && !s.status().dirty);

        let (hl, eff) = s.add(highlight()).unwrap();
        assert_eq!(eff.pages, vec![0]);
        assert_eq!(seen(&s).len(), 2);

        // Move the square from the file: same object, new place.
        let mut moved = s.get(square).unwrap().clone();
        moved.translate(100.0, 0.0);
        s.change(square, moved).unwrap();
        let now = seen(&s);
        assert!(now.iter().any(|a| a.kind == Kind::Square && a.rect[0] == 110.0));

        s.remove(hl).unwrap();
        assert_eq!(seen(&s).len(), 1);
        s.undo().unwrap();
        assert_eq!(seen(&s).len(), 2);
        s.undo().unwrap(); // the move
        assert!(seen(&s).iter().any(|a| a.kind == Kind::Square && a.rect[0] == 10.0));
        s.redo().unwrap();

        // Save: the original bytes are kept and the result reads back.
        s.save(&path).unwrap();
        assert!(!s.status().dirty);
        assert!(s.tail().is_none());
        let saved = std::fs::read(&path).unwrap();
        assert!(saved.starts_with(&original));
        assert_eq!(seen(&s).len(), 2);

        // Undo after saving deletes the saved highlight in the next update.
        s.undo().unwrap(); // the move again
        s.undo().unwrap(); // the remove of hl: hl comes back (it is saved already)
        s.undo().unwrap(); // the add of hl: hl goes
        assert_eq!(seen(&s).len(), 1);
        s.save(&path).unwrap();
        let mut s2 = Session::open(&path).unwrap();
        s2.import(0).unwrap();
        assert_eq!(s2.list(0).len(), 1);
        assert_eq!(s2.list(0)[0].annot.rect[0], 10.0);
    }

    #[test]
    fn a_group_is_one_undo_step_and_a_failed_one_leaves_nothing() {
        let path = temp_pdf("group.pdf");
        let mut s = Session::open(&path).unwrap();
        let (before, _) = s.add(highlight()).unwrap();
        s.begin_group();
        let (a, _) = s.add(highlight()).unwrap();
        let mut moved = s.get(a).unwrap().clone();
        moved.translate(5.0, 0.0);
        s.change(a, moved).unwrap();
        s.duplicate_pages(&[0]).unwrap();
        s.end_group(true).unwrap();
        // The file's own square and two highlights.
        assert_eq!(s.page_keys().len(), 2);
        assert_eq!(seen(&s).len(), 3);
        // One undo takes the whole group; the change before it stays.
        s.undo().unwrap();
        assert_eq!(s.page_keys().len(), 1);
        assert_eq!(seen(&s).len(), 2);
        assert!(s.get(before).is_some() && s.status().can_undo);
        // One redo brings all of it back, in order.
        s.redo().unwrap();
        assert_eq!(s.page_keys().len(), 2);
        let x0 = highlight().rect[0] + 5.0;
        assert!(seen(&s).iter().any(|x| (x.rect[0] - x0).abs() < 1e-3), "the move came back");
        assert!(!s.status().can_redo);
        // A change after the group is its own step.
        s.add(highlight()).unwrap();
        s.undo().unwrap();
        assert_eq!(s.page_keys().len(), 2);
        // A group given up: its changes go, and redo cannot bring them back.
        let at = s.status();
        s.begin_group();
        s.add(highlight()).unwrap();
        s.delete_pages(&[1]).unwrap();
        let pages = s.end_group(false).unwrap();
        assert!(!pages.is_empty());
        assert_eq!(s.page_keys().len(), 2);
        assert!(!s.status().can_redo && s.status().can_undo == at.can_undo);
        // An empty group changes nothing.
        s.begin_group();
        assert!(s.end_group(false).unwrap().is_empty());
        assert_eq!(s.page_keys().len(), 2);
    }

    #[test]
    fn a_copy_leaves_the_session_on_its_own_file() {
        let path = temp_pdf("copy-src.pdf");
        let copy = path.with_file_name("copy-out.pdf");
        let _ = std::fs::remove_file(&copy);
        let original = std::fs::read(&path).unwrap();
        let mut s = Session::open(&path).unwrap();
        s.add(highlight()).unwrap();
        let before = s.status();
        s.save_copy(&copy).unwrap();
        // The copy has the change; the session and its own file do not move.
        let c = Session::open(&copy).unwrap();
        assert_eq!(seen(&c).len(), 2, "the copy has the highlight");
        assert_eq!(s.path(), path.as_path());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let after = s.status();
        assert!(after.dirty && after.can_undo == before.can_undo);
        assert_eq!(seen(&s).len(), 2);
        // Its own file is refused.
        assert!(s.save_copy(&path).is_err());
        // Deleted pages: the copy is written whole and has one page fewer.
        let two = path.with_file_name("copy-two.pdf");
        let mut src = Session::open(&path).unwrap();
        src.duplicate_pages(&[0]).unwrap();
        src.save(&two).unwrap();
        let mut t = Session::open(&two).unwrap();
        t.delete_pages(&[0]).unwrap();
        let out = two.with_file_name("copy-one.pdf");
        t.save_copy(&out).unwrap();
        assert_eq!(PdfFile::open(std::fs::read(&out).unwrap()).unwrap().pages().unwrap().len(), 1);
        assert_eq!(PdfFile::open(std::fs::read(&two).unwrap()).unwrap().pages().unwrap().len(), 2);
    }

    #[test]
    fn broken_protection_is_refused() {
        let path = temp_pdf("enc.pdf");
        let mut b = std::fs::read(&path).unwrap();
        let t = b.windows(7).rposition(|w| w == b"/Root 1").unwrap();
        b.splice(t..t, b"/Encrypt 9 0 R ".iter().copied());
        std::fs::write(&path, b).unwrap();
        assert!(Session::open(&path).is_err());
    }

    #[test]
    fn text_boxes_stamps_notes_and_pictures_embed_what_they_need() {
        let path = temp_pdf("text.pdf");
        let mut s = Session::open(&path).unwrap();
        let mut tb = Annot::new(0, Kind::FreeText);
        tb.rect = [10.0, 0.0, 150.0, 90.0];
        tb.contents = "مرحبا بالعالم
Hello"
            .into();
        tb.font_size = 10.0;
        tb.width = 0.0;
        tb.fit_text();
        assert!(tb.rect[1] > 40.0 && tb.rect[1] < 85.0, "two lines high: {:?}", tb.rect);
        s.add(tb).unwrap();
        let mut st = Annot::new(0, Kind::Stamp);
        st.label = "معتمد APPROVED".into();
        st.font_size = 16.0;
        st.color = [0.8, 0.0, 0.0];
        st.fit_label(20.0, 60.0);
        s.add(st).unwrap();
        let mut note = Annot::new(0, Kind::Note);
        note.rect = [150.0, 70.0, 170.0, 90.0];
        note.contents = "a note".into();
        s.add(note).unwrap();
        let mut png = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png, 1, 1);
            e.set_color(png::ColorType::Rgb);
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[0, 128, 255]).unwrap();
        }
        let mut pic = Annot::new(0, Kind::Stamp);
        pic.rect = [100.0, 10.0, 140.0, 30.0];
        pic.image = Some(std::sync::Arc::new(crate::image::PdfImage::from_bytes(&png).unwrap()));
        s.add(pic).unwrap();

        let mut bytes = std::fs::read(s.path()).unwrap();
        bytes.extend_from_slice(&s.tail().unwrap());
        let f = PdfFile::open(bytes).unwrap();
        let (_, _, annots) = f.page_annots(0).unwrap();
        assert_eq!(annots.len(), 5);
        let kinds: Vec<Kind> = annots
            .iter()
            .filter_map(|o| Annot::from_dict(0, f.resolve(o).unwrap().as_dict()?))
            .map(|a| a.kind)
            .collect();
        assert_eq!(kinds, [Kind::Square, Kind::FreeText, Kind::Stamp, Kind::Note, Kind::Stamp]);
        // The text box's appearance uses an embedded subset font with a ToUnicode map.
        let tb = f.resolve(&annots[1]).unwrap();
        let ap = f.resolve(tb.as_dict().unwrap().get(b"AP").unwrap()).unwrap();
        let n = f.resolve(ap.as_dict().unwrap().get(b"N").unwrap()).unwrap();
        let fonts = n.as_dict().unwrap().get(b"Resources").unwrap().as_dict().unwrap().get(b"Font").unwrap();
        let t0 = f.resolve(fonts.as_dict().unwrap().get(b"F0").unwrap()).unwrap();
        let t0 = t0.as_dict().unwrap();
        assert_eq!(t0.name(b"Subtype"), Some(&b"Type0"[..]));
        assert!(t0.get(b"ToUnicode").is_some());
        let stamp = Annot::from_dict(0, f.resolve(&annots[2]).unwrap().as_dict().unwrap()).unwrap();
        assert_eq!(stamp.label, "معتمد APPROVED", "the label survives for redrawing");
    }

    #[test]
    fn unsaved_work_survives_through_a_recovery_file() {
        let path = temp_pdf("recover.pdf");
        let mut s = Session::open(&path).unwrap();
        assert!(s.recovery().is_none(), "nothing to recover when clean");
        s.add(highlight()).unwrap();
        let json = serde_json::to_string(&s.recovery().unwrap()).unwrap();
        let tail = s.tail().unwrap();

        let mut s2 = Session::open(&path).unwrap();
        let r: Recovery = serde_json::from_str(&json).unwrap();
        assert_eq!(s2.restore(r).unwrap().pages, vec![0]);
        assert_eq!(s2.tail().unwrap(), tail);
        assert!(s2.status().dirty && s2.status().can_undo);
        s2.undo().unwrap();
        assert!(s2.tail().is_none());

        // A file changed since cannot take the old work.
        let r: Recovery = serde_json::from_str(&json).unwrap();
        std::fs::write(&path, [crate::pdf::write::tiny_pdf(), b"\n".to_vec()].concat()).unwrap();
        let mut s3 = Session::open(&path).unwrap();
        assert!(!s3.can_restore(&r));
        assert!(s3.restore(r).is_err());
    }

    fn measurement(kind: crate::model::MeasureKind, pts: &[[f32; 2]]) -> Annot {
        use crate::model::{Measure, MeasureKind};
        let mut a = Annot::new(0, kind.annot_kind());
        match kind {
            MeasureKind::Distance => a.line = Some([pts[0][0], pts[0][1], pts[1][0], pts[1][1]]),
            _ => a.vertices = pts.to_vec(),
        }
        a.color = [0.8, 0.1, 0.1];
        a.measure = Some(Measure {
            kind,
            dict: b"<< /Type /Measure /Subtype /RL /R (1 cm = 1 m) /X [<< /U (m) /C 0.0352778 /D 100 >>] \
/D [<< /U (m) /C 1 /D 100 >>] /A [<< /U (m\xb2) /C 1 /D 100 >>] >>"
                .to_vec(),
            label: "1.23 m".into(),
        });
        a.contents = "1.23 m".into();
        a.fit_rect();
        a
    }

    #[test]
    fn measurements_are_written_and_read_back_with_their_scale() {
        use crate::model::MeasureKind;
        let path = temp_pdf("measure.pdf");
        let mut s = Session::open(&path).unwrap();
        s.import(0).unwrap();
        let d = measurement(MeasureKind::Distance, &[[50.0, 50.0], [150.0, 50.0]]);
        let caption = d.caption_box().unwrap();
        assert!(d.rect[3] >= caption[3] && caption[1] > 50.0, "the caption sits above the line, inside /Rect");
        s.add(d).unwrap();
        s.add(measurement(MeasureKind::Perimeter, &[[20.0, 20.0], [80.0, 20.0], [80.0, 60.0]])).unwrap();
        let (area, _) =
            s.add(measurement(MeasureKind::Area, &[[100.0, 100.0], [180.0, 100.0], [180.0, 160.0]])).unwrap();
        let now = seen(&s);
        let kinds: Vec<_> = now.iter().filter_map(|a| a.measure.as_ref().map(|m| (a.kind, m.kind))).collect();
        assert_eq!(
            kinds,
            [
                (Kind::Line, MeasureKind::Distance),
                (Kind::PolyLine, MeasureKind::Perimeter),
                (Kind::Polygon, MeasureKind::Area)
            ]
        );
        let poly = now.iter().find(|a| a.kind == Kind::Polygon).unwrap();
        assert_eq!(poly.vertices, [[100.0, 100.0], [180.0, 100.0], [180.0, 160.0]]);
        let m = crate::pdf::object::parse(&poly.measure.as_ref().unwrap().dict, &mut 0).unwrap();
        assert_eq!(m.as_dict().and_then(|d| d.name(b"Subtype")), Some(&b"RL"[..]));
        assert_eq!(poly.contents, "1.23 m");

        // Moving keeps the shape (and so the value).
        let mut moved = s.get(area).unwrap().clone();
        moved.translate(10.0, -5.0);
        s.change(area, moved).unwrap();
        let poly = seen(&s).into_iter().find(|a| a.kind == Kind::Polygon).unwrap();
        assert_eq!(poly.vertices[0], [110.0, 95.0]);
        assert!(poly.measure.is_some());
    }

    #[test]
    fn a_page_scale_is_one_undo_step_and_kept_after_the_pages_own() {
        let path = temp_pdf("scale.pdf");
        let mut s = Session::open(&path).unwrap();
        let vp = |name: &str| Viewport {
            bbox: [0.0, 0.0, 200.0, 200.0],
            name: name.into(),
            measure: b"<< /Type /Measure /Subtype /RL /R (1:50) /X [<< /U (m) /C 0.0176389 >>] \
/D [<< /U (m) /C 1 >>] /A [<< /U (sq m) /C 1 >>] >>"
                .to_vec(),
        };
        let vps = |s: &Session| -> Vec<String> {
            let mut bytes = std::fs::read(s.path()).unwrap();
            if let Some(t) = s.tail() {
                bytes.extend_from_slice(&t);
            }
            let f = PdfFile::open(bytes).unwrap();
            let r = f.pages().unwrap()[0];
            let page = f.get(r).unwrap();
            let Some(list) = page.as_dict().and_then(|d| d.get(b"VP")) else { return Vec::new() };
            list.as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_dict().and_then(|d| d.get(b"Name")).and_then(Obj::text).unwrap_or_default())
                .collect()
        };
        assert!(vps(&s).is_empty());
        let eff = s.add_page_scale(0, vp("Plan")).unwrap();
        assert_eq!(vps(&s), ["Plan"]);
        assert!(!eff.layout, "a scale changes no page layout");
        assert_eq!(eff.redraw, vec![0]);
        s.add_page_scale(0, vp("Detail")).unwrap();
        assert_eq!(vps(&s), ["Plan", "Detail"]);
        assert_eq!(s.page_scales(0).len(), 2);
        s.undo().unwrap();
        assert_eq!(vps(&s), ["Plan"]);
        s.undo().unwrap();
        assert!(vps(&s).is_empty());
        s.redo().unwrap();
        s.save(&path).unwrap();
        let s2 = Session::open(&path).unwrap();
        assert_eq!(vps(&s2), ["Plan"]);
        let bad = Viewport { measure: b"(not a dict)".to_vec(), ..vp("x") };
        assert!(s.add_page_scale(0, bad).is_err());
        assert!(s.add_page_scale(9, vp("x")).is_err());
    }

    #[test]
    fn commit_rolls_back_on_rebuild_failure() {
        let path = temp("rollback-all.pdf", &crate::forms::tests::form_pdf());
        let mut s = Session::open(&path).unwrap();
        let field_id = s.fields().unwrap()[0].field.obj;
        let before_props = s.properties().props;

        // add
        s.fail_next_rebuild = true;
        assert!(s.add(Annot::new(0, crate::model::Kind::Note)).is_err());
        assert_eq!(s.status(), Status { dirty: false, can_undo: false, can_redo: false });
        assert!(s.list(0).is_empty());

        // set_properties
        s.fail_next_rebuild = true;
        assert!(s.set_properties(Properties { title: "Bad".into(), ..Default::default() }).is_err());
        assert_eq!(s.status(), Status { dirty: false, can_undo: false, can_redo: false });
        assert_eq!(s.properties().props, before_props);

        // set_document_language
        s.fail_next_rebuild = true;
        assert!(s.set_document_language("ar").is_err());
        assert_eq!(s.status(), Status { dirty: false, can_undo: false, can_redo: false });
        assert!(s.catalog_meta.current().is_none());

        // set_display_doc_title (two-command atomic batch)
        s.fail_next_rebuild = true;
        assert!(s.set_display_doc_title(Some("Title")).is_err());
        assert_eq!(s.status(), Status { dirty: false, can_undo: false, can_redo: false });
        assert_eq!(s.properties().props, before_props);
        assert!(s.catalog_meta.current().is_none());

        // edit_bookmarks
        s.fail_next_rebuild = true;
        assert!(s.edit_bookmarks(BookmarkOp::Add { at: vec![0], title: "Ch 1".into(), page: 0, top: None }).is_err());
        assert_eq!(s.status(), Status { dirty: false, can_undo: false, can_redo: false });
        assert!(s.outline.current().is_none());

        // flatten
        s.fail_next_rebuild = true;
        assert!(s.flatten().is_err());
        assert!(!s.is_flattened());
        assert_eq!(s.status(), Status { dirty: false, can_undo: false, can_redo: false });

        // set_fields (verifies both versions and shown truncate cleanly)
        s.fail_next_rebuild = true;
        assert!(
            s.set_fields(vec![FieldSet {
                id: field_id,
                value: crate::forms::FieldValue::Text("hello".into()),
                shown: Some("HELLO".into()),
            }])
            .is_err()
        );
        assert_eq!(s.status(), Status { dirty: false, can_undo: false, can_redo: false });
        if let Some(entry) = s.field_values.get(&field_id) {
            assert_eq!(entry.versions.len(), 1);
            assert!(entry.shown.len() <= entry.versions.len());
            assert_eq!(entry.cur, 0);
        }

        // rotate_pages (set_order)
        s.fail_next_rebuild = true;
        assert!(s.rotate_pages(&[0], 1).is_err());
        assert_eq!(s.status(), Status { dirty: false, can_undo: false, can_redo: false });
        assert_eq!(s.orders.len(), 1);
        assert_eq!(s.order_at, 0);
    }

    #[test]
    fn commit_preserves_redo_stack_on_failure() {
        let path = temp("redo-keep.pdf", &blank_pdf(595.0, 842.0, 1, None));
        let mut s = Session::open(&path).unwrap();
        s.set_properties(Properties { title: "One".into(), ..Default::default() }).unwrap();
        s.set_properties(Properties { title: "Two".into(), ..Default::default() }).unwrap();
        s.undo().unwrap();
        assert_eq!(s.properties().props.title, "One");
        assert!(s.status().can_redo);

        s.fail_next_rebuild = true;
        assert!(s.set_properties(Properties { title: "Fail".into(), ..Default::default() }).is_err());
        assert_eq!(s.properties().props.title, "One");
        assert!(s.status().can_redo, "failed rebuild must not clear redo stack");
        s.redo().unwrap();
        assert_eq!(s.properties().props.title, "Two");
    }

    #[test]
    fn legacy_versioned_recovery_json_loads() {
        let path = temp("legacy-ver.pdf", &blank_pdf(595.0, 842.0, 1, None));
        let mut s = Session::open(&path).unwrap();
        s.set_properties(Properties { title: "Legacy".into(), ..Default::default() }).unwrap();
        s.set_document_language("en").unwrap();
        s.edit_bookmarks(BookmarkOp::Add { at: vec![0], title: "Start".into(), page: 0, top: None }).unwrap();
        let rec = s.recovery().unwrap();
        let mut v = serde_json::to_value(&rec).unwrap();
        // Rewrite the new `Version` wire shape back to legacy `Props`/`CatalogMeta`/`Outline`.
        v["undo"] = serde_json::json!([
            [1, {"Props": {"from": null, "to": 0}}],
            [2, {"CatalogMeta": {"from": null, "to": 0}}],
            [3, {"Outline": {"from": null, "to": 0}}]
        ]);
        let legacy: Recovery = serde_json::from_value(v).unwrap();
        let mut s2 = Session::open(&path).unwrap();
        let eff = s2.restore(legacy).unwrap();
        assert!(eff.outline);
        assert_eq!(s2.properties().props.title, "Legacy");
        assert_eq!(s2.catalog_meta.current().and_then(|m| m.lang.as_deref()), Some("en"));
        assert!(s2.outline.current().is_some());
        let u1 = s2.undo().unwrap();
        assert!(u1.outline);
        assert!(s2.outline.current().is_none());
        s2.undo().unwrap();
        assert!(s2.catalog_meta.current().is_none());
        s2.undo().unwrap();
        assert_eq!(s2.properties().props.title, "");
    }

    #[test]
    fn display_doc_title_and_scale_group_merge_effects() {
        let path = temp("merge-eff.pdf", &blank_pdf(595.0, 842.0, 2, None));
        let mut s = Session::open(&path).unwrap();
        s.set_display_doc_title(Some("Annual Report")).unwrap();
        assert_eq!(s.properties().props.title, "Annual Report");
        assert_eq!(s.catalog_meta.current().and_then(|m| m.display_doc_title), Some(true));
        // Undoing once reverts both title and DisplayDocTitle together.
        s.undo().unwrap();
        assert_eq!(s.properties().props.title, "");
        assert!(s.catalog_meta.current().is_none());

        let vp = Viewport {
            bbox: [0.0, 0.0, 100.0, 100.0],
            name: "1:50".into(),
            measure: b"<< /Type /Measure /Subtype /RL /R (1:50) >>".to_vec(),
        };
        s.begin_group();
        let mut eff = Effect::none();
        eff.merge(s.add_page_scale(0, vp.clone()).unwrap());
        eff.merge(s.add_page_scale(1, vp).unwrap());
        assert_eq!(eff.redraw, vec![0, 1]);
        let rolled = s.end_group(false).unwrap();
        assert_eq!(rolled.redraw, vec![0, 1]);
        assert!(s.page_scales(0).is_empty() && s.page_scales(1).is_empty());
    }
}
