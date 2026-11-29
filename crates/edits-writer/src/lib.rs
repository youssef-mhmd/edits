//! Document writer: layout and PDF export (PRD 5.6, 8.6).
//!
//! Spike (M9): Typst as the layout engine. [`Doc`] is a Typst `World`
//! with one source file, fonts from edits' own set and pictures held in
//! memory.

use std::collections::HashMap;
use std::sync::OnceLock;

use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime};
use typst::layout::PagedDocument;
use typst::syntax::{FileId, Source, VirtualPath};
use typst::text::{Font, FontBook, FontInfo};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};

/// A font the document may use, read on first use.
struct Slot {
    path: Option<std::path::PathBuf>,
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
                    (None, Some(p)) => Bytes::new(std::fs::read(p).ok()?),
                    _ => return None,
                };
                Font::new(bytes, self.index)
            })
            .clone()
    }
}

/// One document: its source, fonts and files.
pub struct Doc {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Slot>,
    main: FileId,
    source: Source,
    files: HashMap<String, Bytes>,
}

impl Doc {
    /// A document with the bundled fonts and the installed fonts of these
    /// families (matched without case).
    pub fn new(text: String, families: &[&str]) -> Self {
        let mut book = FontBook::new();
        let mut fonts = Vec::new();
        for data in [edits_text::FONT_DATA, edits_text::BOLD_DATA] {
            if let Some(info) = FontInfo::new(data, 0) {
                book.push(info);
                fonts.push(Slot { path: None, data: Some(data), index: 0, font: OnceLock::new() });
            }
        }
        let want: Vec<String> = families.iter().map(|f| f.to_lowercase()).collect();
        for face in edits_text::system::fonts() {
            if !want.contains(&face.family.to_lowercase()) {
                continue;
            }
            let Ok(data) = std::fs::read(&face.path) else { continue };
            if let Some(info) = FontInfo::new(&data, face.index) {
                book.push(info);
                fonts.push(Slot {
                    path: Some(face.path.clone()),
                    data: None,
                    index: face.index,
                    font: OnceLock::new(),
                });
            }
        }
        let main = FileId::new(None, VirtualPath::new("main.typ"));
        Doc {
            library: LazyHash::new(Library::default()),
            book: LazyHash::new(book),
            fonts,
            main,
            source: Source::new(main, text),
            files: HashMap::new(),
        }
    }

    /// Adds a file (a picture) the source can refer to by `name`.
    pub fn add_file(&mut self, name: &str, data: Vec<u8>) {
        self.files.insert(name.to_owned(), Bytes::new(data));
    }

    /// Replaces the source text, keeping what Typst can reuse.
    pub fn set_text(&mut self, text: &str) {
        self.source.replace(text);
    }

    /// Replaces a byte range of the source.
    pub fn edit(&mut self, range: std::ops::Range<usize>, with: &str) {
        self.source.edit(range, with);
    }

    pub fn text(&self) -> &str {
        self.source.text()
    }

    /// Lays the document out into pages.
    pub fn layout(&self) -> Result<PagedDocument, String> {
        let out = typst::compile::<PagedDocument>(self);
        out.output.map_err(|errs| errs.iter().map(|e| e.message.to_string()).collect::<Vec<_>>().join("; "))
    }

    /// The laid-out pages as a PDF.
    pub fn pdf(doc: &PagedDocument) -> Result<Vec<u8>, String> {
        typst_pdf::pdf(doc, &typst_pdf::PdfOptions::default())
            .map_err(|errs| errs.iter().map(|e| e.message.to_string()).collect::<Vec<_>>().join("; "))
    }

    /// One page as RGBA pixels, `scale` pixels a point.
    pub fn render(doc: &PagedDocument, page: usize, scale: f32) -> Option<(u32, u32, Vec<u8>)> {
        let p = doc.pages.get(page)?;
        let pix = typst_render::render(p, scale);
        Some((pix.width(), pix.height(), pix.data().to_vec()))
    }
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
