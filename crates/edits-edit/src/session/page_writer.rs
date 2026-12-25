//! Normalised page-dictionary writer (arch-06).
//!
//! Every page content/overlay writer (`draw_content_edits`, `draw_ocr`,
//! `draw_items`, `draw_decor`, `flatten_pages`, `redact_page`) appends streams
//! and resource entries to a [`PageWriter`] rather than mutating `/Contents`
//! and `/Resources` inline. [`PageWriter::finish`] wraps the page's original
//! `/Contents` in at most ONE shared `q\n` / `Q\n` pair (via [`WrapStreams`])
//! and merges all `/Font`, `/XObject`, and `/ExtGState` additions/removals in
//! one pass.

use std::collections::HashMap;

use super::pages::{Out, page_dict};
use crate::pdf::{Dict, Obj, PdfError, PdfFile, Ref, Source};

/// Lazily allocates at most one `q\n` stream and one `Q\n` stream in `Out` per
/// update, shared by every page that appends self-contained overlay streams.
#[derive(Default)]
pub(super) struct WrapStreams {
    pub(super) open: Option<Ref>,
    pub(super) close: Option<Ref>,
}

impl WrapStreams {
    fn open(&mut self, out: &mut Out) -> Ref {
        *self.open.get_or_insert_with(|| out.add(Obj::Stream(Dict::default(), b"q\n".to_vec())))
    }

    fn close(&mut self, out: &mut Out) -> Ref {
        *self.close.get_or_insert_with(|| out.add(Obj::Stream(Dict::default(), b"Q\n".to_vec())))
    }
}

/// Accumulates content-stream replacements, self-contained (`q\n...\nQ\n`)
/// overlay streams, and `/Resources` mutations for one normalised page dict.
pub(super) struct PageWriter {
    dict: Dict,
    overlays: Vec<Ref>,
    fonts: Vec<(Vec<u8>, Ref)>,
    xobjects: Vec<(Vec<u8>, Option<Ref>)>,
    ext_gstates: Vec<(Vec<u8>, Obj)>,
}

impl PageWriter {
    /// Opens a base page through [`page_dict`], guaranteeing inline `/Contents`
    /// array, `/MediaBox`, and inline `/Resources` sub-dictionaries.
    pub(super) fn from_base<S: Source>(f: &PdfFile<S>, page: Ref) -> Result<Self, PdfError> {
        Ok(Self::from_normalised(page_dict(f, page)?))
    }

    /// Wraps a page dictionary already normalised by `page_dict` or built
    /// synthetically (`Blank`, `Image`, `Foreign`).
    pub(super) fn from_normalised(dict: Dict) -> Self {
        Self { dict, overlays: Vec::new(), fonts: Vec::new(), xobjects: Vec::new(), ext_gstates: Vec::new() }
    }

    pub(super) fn dict(&self) -> &Dict {
        &self.dict
    }

    pub(super) fn dict_mut(&mut self) -> &mut Dict {
        &mut self.dict
    }

    /// Replaces stream references in `/Contents` according to `replaced`,
    /// preserving original order.
    pub(super) fn replace_streams(&mut self, replaced: &HashMap<Ref, Ref>) {
        if replaced.is_empty() {
            return;
        }
        let mut contents: Vec<Obj> = match self.dict.get(b"Contents") {
            Some(Obj::Array(a)) => a.clone(),
            Some(c @ Obj::Ref(_)) => vec![c.clone()],
            _ => Vec::new(),
        };
        for o in &mut contents {
            if let Some(r) = o.as_ref()
                && let Some(&new) = replaced.get(&r)
            {
                *o = Obj::Ref(new);
            }
        }
        self.dict.set(b"Contents", Obj::Array(contents));
    }

    /// Queues a self-contained (`q\n...\nQ\n`) overlay stream to be drawn after
    /// the page's wrapped original content.
    pub(super) fn append_overlay(&mut self, stream: Ref) {
        self.overlays.push(stream);
    }

    pub(super) fn add_font(&mut self, name: impl Into<Vec<u8>>, r: Ref) {
        self.fonts.push((name.into(), r));
    }

    pub(super) fn add_xobject(&mut self, name: impl Into<Vec<u8>>, r: Ref) {
        self.xobjects.push((name.into(), Some(r)));
    }

    pub(super) fn remove_xobject(&mut self, name: impl Into<Vec<u8>>) {
        self.xobjects.push((name.into(), None));
    }

    pub(super) fn add_ext_gstate(&mut self, name: impl Into<Vec<u8>>, obj: Obj) {
        self.ext_gstates.push((name.into(), obj));
    }

    /// All `/Font` resource names already on the page plus any queued so far
    /// (used to pick collision-free font prefixes).
    pub(super) fn font_names(&self) -> Vec<Vec<u8>> {
        let mut names: Vec<Vec<u8>> = self
            .dict
            .get(b"Resources")
            .and_then(Obj::as_dict)
            .and_then(|r| r.get(b"Font"))
            .and_then(Obj::as_dict)
            .map(|fd| fd.0.iter().map(|(k, _)| k.clone()).collect())
            .unwrap_or_default();
        for (k, _) in &self.fonts {
            names.push(k.clone());
        }
        names
    }

    /// Emits at most one `q\n` / `Q\n` wrap around existing `/Contents` when
    /// overlays are queued, merges queued `/Resources` entries once, and
    /// returns the final page dictionary.
    pub(super) fn finish(mut self, out: &mut Out, wrap: &mut WrapStreams) -> Dict {
        if !self.overlays.is_empty() {
            let mut contents = Vec::new();
            let has_orig = match self.dict.get(b"Contents") {
                Some(Obj::Array(a)) => !a.is_empty(),
                Some(Obj::Ref(_)) => true,
                _ => false,
            };
            if has_orig {
                contents.push(Obj::Ref(wrap.open(out)));
                match self.dict.get(b"Contents") {
                    Some(Obj::Array(a)) => contents.extend(a.iter().cloned()),
                    Some(c @ Obj::Ref(_)) => contents.push(c.clone()),
                    _ => {}
                }
                contents.push(Obj::Ref(wrap.close(out)));
            }
            for stream in self.overlays {
                contents.push(Obj::Ref(stream));
            }
            self.dict.set(b"Contents", Obj::Array(contents));
        }

        if !self.fonts.is_empty() || !self.xobjects.is_empty() || !self.ext_gstates.is_empty() {
            let mut res = self.dict.get(b"Resources").and_then(Obj::as_dict).cloned().unwrap_or_default();
            if !self.fonts.is_empty() {
                let mut fd = res.get(b"Font").and_then(Obj::as_dict).cloned().unwrap_or_default();
                for (name, r) in self.fonts {
                    fd.set(&name, Obj::Ref(r));
                }
                res.set(b"Font", Obj::Dict(fd));
            }
            if !self.xobjects.is_empty() {
                let mut xd = res.get(b"XObject").and_then(Obj::as_dict).cloned().unwrap_or_default();
                for (name, r) in self.xobjects {
                    match r {
                        Some(r) => xd.set(&name, Obj::Ref(r)),
                        None => xd.remove(&name),
                    }
                }
                res.set(b"XObject", Obj::Dict(xd));
            }
            if !self.ext_gstates.is_empty() {
                let mut gs = res.get(b"ExtGState").and_then(Obj::as_dict).cloned().unwrap_or_default();
                for (name, obj) in self.ext_gstates {
                    gs.set(&name, obj);
                }
                res.set(b"ExtGState", Obj::Dict(gs));
            }
            self.dict.set(b"Resources", Obj::Dict(res));
        }

        self.dict
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn indirect_pdf() -> Vec<u8> {
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources 7 0 R >>",
            "[5 0 R 6 0 R]",
            "<< /Length 2 >>\nstream\nq\n\nendstream",
            "<< /Length 2 >>\nstream\nQ\n\nendstream",
            "<< /Font 8 0 R /XObject 9 0 R >>",
            "<< /F1 10 0 R >>",
            "<< /ImOld 11 0 R /ImDrop 12 0 R >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
            "<< /Length 0 >>\nstream\n\nendstream",
            "<< /Length 0 >>\nstream\n\nendstream",
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", i + 1, o).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes(),
        );
        out
    }

    #[test]
    fn from_base_normalises_indirect_contents_and_resources() {
        let f = PdfFile::open(indirect_pdf()).unwrap();
        let page = f.pages().unwrap()[0];
        let mut out = Out { objects: Vec::new(), next: f.size };
        let mut wrap = WrapStreams::default();
        let mut pw = PageWriter::from_base(&f, page).unwrap();
        let ov = out.add(Obj::Stream(Dict::default(), b"q\nQ\n".to_vec()));
        pw.add_font(b"EditsF0", (99, 0));
        pw.append_overlay(ov);
        let d = pw.finish(&mut out, &mut wrap);

        let contents = d.get(b"Contents").and_then(Obj::as_array).unwrap();
        assert_eq!(contents.len(), 5);
        assert_eq!(contents[0].as_ref(), wrap.open);
        assert_eq!(contents[1].as_ref(), Some((5, 0)));
        assert_eq!(contents[2].as_ref(), Some((6, 0)));
        assert_eq!(contents[3].as_ref(), wrap.close);
        assert_eq!(contents[4].as_ref(), Some(ov));

        let res = d.get(b"Resources").and_then(Obj::as_dict).unwrap();
        let fonts = res.get(b"Font").and_then(Obj::as_dict).unwrap();
        assert_eq!(fonts.get(b"F1").and_then(Obj::as_ref), Some((10, 0)));
        assert_eq!(fonts.get(b"EditsF0").and_then(Obj::as_ref), Some((99, 0)));
    }

    #[test]
    fn stacked_layers_emit_one_q_wrap_and_merge_resources_once() {
        let f = PdfFile::open(indirect_pdf()).unwrap();
        let page = f.pages().unwrap()[0];
        let mut out = Out { objects: Vec::new(), next: f.size };
        let mut wrap = WrapStreams::default();
        let mut pw = PageWriter::from_base(&f, page).unwrap();
        let ov1 = out.add(Obj::Stream(Dict::default(), b"q\n%1\nQ\n".to_vec()));
        let ov2 = out.add(Obj::Stream(Dict::default(), b"q\n%2\nQ\n".to_vec()));
        let ov3 = out.add(Obj::Stream(Dict::default(), b"q\n%3\nQ\n".to_vec()));
        pw.append_overlay(ov1);
        pw.append_overlay(ov2);
        pw.append_overlay(ov3);
        pw.add_font(b"F2", (20, 0));
        pw.add_font(b"F3", (21, 0));
        pw.add_xobject(b"ImNew1", (30, 0));
        pw.add_xobject(b"ImNew2", (31, 0));
        pw.remove_xobject(b"ImDrop");
        pw.add_ext_gstate(b"GS0", Obj::Dict(Dict::default()));
        let d = pw.finish(&mut out, &mut wrap);

        let contents = d.get(b"Contents").and_then(Obj::as_array).unwrap();
        assert_eq!(contents.len(), 7);
        assert_eq!(contents[0].as_ref(), wrap.open);
        assert_eq!(contents[3].as_ref(), wrap.close);
        assert_eq!(contents[4].as_ref(), Some(ov1));
        assert_eq!(contents[5].as_ref(), Some(ov2));
        assert_eq!(contents[6].as_ref(), Some(ov3));
        assert_eq!(contents.iter().filter(|o| o.as_ref() == wrap.open).count(), 1);
        assert_eq!(contents.iter().filter(|o| o.as_ref() == wrap.close).count(), 1);

        let res = d.get(b"Resources").and_then(Obj::as_dict).unwrap();
        let xo = res.get(b"XObject").and_then(Obj::as_dict).unwrap();
        assert_eq!(xo.get(b"ImOld").and_then(Obj::as_ref), Some((11, 0)));
        assert!(xo.get(b"ImDrop").is_none());
        assert_eq!(xo.get(b"ImNew1").and_then(Obj::as_ref), Some((30, 0)));
        assert_eq!(xo.get(b"ImNew2").and_then(Obj::as_ref), Some((31, 0)));
        assert!(res.get(b"ExtGState").and_then(Obj::as_dict).unwrap().get(b"GS0").is_some());
    }

    #[test]
    fn no_overlays_skips_q_wrap_allocation() {
        let f = PdfFile::open(indirect_pdf()).unwrap();
        let page = f.pages().unwrap()[0];
        let mut out = Out { objects: Vec::new(), next: f.size };
        let mut wrap = WrapStreams::default();
        let pw = PageWriter::from_base(&f, page).unwrap();
        let d = pw.finish(&mut out, &mut wrap);
        assert!(wrap.open.is_none() && wrap.close.is_none());
        let contents = d.get(b"Contents").and_then(Obj::as_array).unwrap();
        assert_eq!(contents.len(), 2);
    }
}
