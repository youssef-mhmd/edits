//! Document writer: layout and PDF export (PRD 5.6, 8.6).
//!
//! The document ([`model::File`]) is written out as Typst markup
//! ([`markup`]) and laid out by Typst. [`Doc`] is the Typst `World` for one
//! document: one source, the bundled Plex fonts plus the installed families
//! the document names (read on first use), and its pictures in memory.
//! Typst keeps what it can from the last layout, so a change lays out again
//! in milliseconds.

pub mod markup;
pub mod model;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use edits_text::system::FontFace;
use serde::Serialize;
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Label, Selector, Value};
use typst::introspection::MetadataElem;
use typst::layout::PagedDocument;
use typst::syntax::{FileId, Source, VirtualPath};
use typst::text::{Font, FontBook, FontInfo};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};

pub use model::File;

/// A font the document may use, read on first use.
struct Slot {
    path: Option<PathBuf>,
    data: Option<&'static [u8]>,
    index: u32,
    font: OnceLock<Option<Font>>,
}

impl Slot {
    fn get(&self) -> Option<Font> {
        self.font
            .get_or_init(|| {
                let bytes = match (self.data, &self.path) {
                    (Some(d), _) => Bytes::new(d),
                    (None, Some(p)) => file_bytes(p)?,
                    _ => return None,
                };
                Font::new(bytes, self.index)
            })
            .clone()
    }
}

/// Font files read so far, shared by every document.
fn file_bytes(path: &PathBuf) -> Option<Bytes> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Bytes>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(b) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(path) {
        return Some(b.clone());
    }
    let b = Bytes::new(std::fs::read(path).ok()?);
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(path.clone(), b.clone());
    Some(b)
}

/// One laid-out page.
#[derive(Debug, Clone, Serialize)]
pub struct PageInfo {
    /// Size in points.
    pub w: f64,
    pub h: f64,
    /// Changes when anything on the page changes.
    pub hash: String,
}

/// A layout's result.
#[derive(Debug, Clone, Serialize)]
pub struct Layout {
    pub pages: Vec<PageInfo>,
    /// Where each top-level block starts: page (from 0) and y in points,
    /// or `None` for blocks without a place (page breaks).
    pub blocks: Vec<Option<(u32, f64)>>,
    pub warnings: Vec<String>,
}

/// One document being written.
pub struct Doc {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Slot>,
    /// Installed faces, and the families already looked for.
    installed: Arc<Vec<FontFace>>,
    looked: HashSet<String>,
    main: FileId,
    source: Source,
    files: HashMap<String, Bytes>,
    /// Picture keys Typst can read, by checking their header once.
    readable: HashMap<String, bool>,
    last: Option<PagedDocument>,
}

impl Doc {
    /// A document that may use the bundled fonts and these installed faces.
    pub fn new(installed: Arc<Vec<FontFace>>) -> Self {
        let mut book = FontBook::new();
        let mut fonts = Vec::new();
        for data in [edits_text::FONT_DATA, edits_text::BOLD_DATA] {
            if let Some(info) = FontInfo::new(data, 0) {
                book.push(info);
                fonts.push(Slot { path: None, data: Some(data), index: 0, font: OnceLock::new() });
            }
        }
        let main = FileId::new(None, VirtualPath::new("main.typ"));
        Doc {
            library: LazyHash::new(Library::default()),
            book: LazyHash::new(book),
            fonts,
            installed,
            looked: HashSet::new(),
            main,
            source: Source::new(main, String::new()),
            files: HashMap::new(),
            readable: HashMap::new(),
            last: None,
        }
    }

    /// Makes the installed faces of these families available.
    fn want_families<'a>(&mut self, families: impl IntoIterator<Item = &'a str>) {
        let mut book: Option<FontBook> = None;
        for fam in families {
            let key = fam.trim().to_lowercase();
            if key.is_empty() || !self.looked.insert(key.clone()) {
                continue;
            }
            let faces: Vec<FontFace> =
                self.installed.iter().filter(|f| f.family.to_lowercase() == key).cloned().collect();
            for face in faces {
                let Some(bytes) = file_bytes(&face.path) else { continue };
                if let Some(info) = FontInfo::new(&bytes, face.index) {
                    book.get_or_insert_with(|| (*self.book).clone()).push(info);
                    self.fonts.push(Slot {
                        path: Some(face.path),
                        data: None,
                        index: face.index,
                        font: OnceLock::new(),
                    });
                }
            }
        }
        if let Some(b) = book {
            self.book = LazyHash::new(b);
        }
    }

    /// Adds or replaces a picture.
    pub fn set_picture(&mut self, key: &str, data: Vec<u8>) {
        self.readable.insert(key.to_owned(), picture_size(&data).is_some());
        self.files.insert(format!("img/{key}"), Bytes::new(data));
    }

    /// Whether a picture key is known and readable.
    pub fn picture_ok(&self, key: &str) -> bool {
        self.readable.get(key).copied().unwrap_or(false)
    }

    /// Sets the document to lay out next: its setup and content (its
    /// pictures are set with [`Doc::set_picture`]).
    pub fn set_content(&mut self, setup: &model::Setup, content: &model::Node) {
        let mut fams: Vec<String> = vec![setup.font.clone(), setup.arabic_font.clone()];
        fams.extend(content.font_families());
        self.want_families(fams.iter().map(|s| s.as_str()));
        let file = File { setup: setup.clone(), content: content.clone(), images: Default::default() };
        let text = markup::to_typst(&file, &|k| self.picture_ok(k));
        if text != self.source.text() {
            self.source.replace(&text);
        }
    }

    /// Sets a whole file: setup, content and pictures.
    pub fn set_file(&mut self, file: &File) {
        for (k, p) in &file.images {
            self.set_picture(k, p.data.clone());
        }
        self.set_content(&file.setup, &file.content);
    }

    /// The Typst source as it is now.
    pub fn source_text(&self) -> &str {
        self.source.text()
    }

    /// Lays the document out. The pages are kept for [`Doc::page_pixels`]
    /// and [`Doc::pdf`].
    pub fn layout(&mut self) -> Result<Layout, String> {
        let out = typst::compile::<PagedDocument>(&*self);
        // Typst remembers earlier layouts to reuse their parts; keep only recent ones.
        comemo::evict(8);
        let warnings = out.warnings.iter().map(|w| w.message.to_string()).collect();
        let doc =
            out.output.map_err(|errs| errs.iter().map(|e| e.message.to_string()).collect::<Vec<_>>().join("; "))?;
        let pages = doc
            .pages
            .iter()
            .map(|p| {
                let s = p.frame.size();
                PageInfo { w: s.x.to_pt(), h: s.y.to_pt(), hash: format!("{:032x}", typst::utils::hash128(p)) }
            })
            .collect();
        let mut blocks: Vec<Option<(u32, f64)>> = Vec::new();
        if let Some(label) = Label::new(typst::utils::PicoStr::intern(markup::BLOCK_LABEL)) {
            for elem in doc.introspector.query(&Selector::Label(label)).iter() {
                let (Some(m), Some(loc)) = (elem.to_packed::<MetadataElem>(), elem.location()) else { continue };
                let Value::Int(i) = m.value else { continue };
                let Ok(i) = usize::try_from(i) else { continue };
                let pos = doc.introspector.position(loc);
                if blocks.len() <= i {
                    blocks.resize(i + 1, None);
                }
                blocks[i] = Some((pos.page.get() as u32 - 1, pos.point.y.to_pt()));
            }
        }
        self.last = Some(doc);
        Ok(Layout { pages, blocks, warnings })
    }

    /// Page `i` of the last layout as RGBA pixels, `scale` pixels a point.
    pub fn page_pixels(&self, i: usize, scale: f32) -> Option<(u32, u32, Vec<u8>)> {
        let p = self.last.as_ref()?.pages.get(i)?;
        let pix = typst_render::render(p, scale);
        Some((pix.width(), pix.height(), pix.data().to_vec()))
    }

    /// The last layout as a PDF, with bookmarks from the headings.
    pub fn pdf(&self) -> Result<Vec<u8>, String> {
        let doc = self.last.as_ref().ok_or("not laid out")?;
        typst_pdf::pdf(doc, &typst_pdf::PdfOptions::default())
            .map_err(|errs| errs.iter().map(|e| e.message.to_string()).collect::<Vec<_>>().join("; "))
    }

    /// Number of pages in the last layout.
    pub fn page_count(&self) -> usize {
        self.last.as_ref().map(|d| d.pages.len()).unwrap_or(0)
    }
}

/// A picture's size in pixels, if it is a PNG, JPEG, GIF or WebP that can be read.
pub fn picture_size(data: &[u8]) -> Option<(u32, u32)> {
    let r = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().ok()?;
    if !matches!(
        r.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::Gif | image::ImageFormat::WebP)
    ) {
        return None;
    }
    r.into_dimensions().ok()
}

impl World for Doc {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }
    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }
    fn main(&self) -> FileId {
        self.main
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main {
            Ok(self.source.clone())
        } else {
            Err(FileError::NotFound(id.vpath().as_rootless_path().into()))
        }
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        let p = id.vpath().as_rootless_path().to_string_lossy().replace('\\', "/");
        self.files.get(&p).cloned().ok_or_else(|| FileError::NotFound(p.into()))
    }
    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index)?.get()
    }
    fn today(&self, _offset: Option<i64>) -> Option<Datetime> {
        None
    }
}

#[cfg(test)]
mod tests;
