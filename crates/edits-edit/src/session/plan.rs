//! The objects an update writes for a page list (arch-06): each page planned
//! (`plan_page`), its annotations written (`write_page_annots`), what the
//! session adds drawn through one [`PageWriter`] per page, and the catalog
//! changed only when something touches it ([`CatalogPatch`]).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use super::decor::{self, Decor};
use super::page_writer::{PageWriter, WrapStreams};
use super::pages::{Out, PageSlot, PageSrc, image_page_size, is_identity, page_dict};
use super::{Planned, Session, annot_dict, appearance, image_objects, reals};
use crate::model::AnnotId;
use crate::pdf::copy::place;
use crate::pdf::{Dict, Obj, PdfError, Ref};
use crate::textedit::write::block_refs;

/// Changes to the document catalog, made on a copy taken the first time
/// something changes it; nothing is written when nothing did.
pub(super) struct CatalogPatch {
    base: Option<Dict>,
    patched: Option<Dict>,
}

impl CatalogPatch {
    pub(super) fn new(base: Option<Dict>) -> Self {
        Self { base, patched: None }
    }

    /// The catalog as the file has it.
    pub(super) fn base(&self) -> Option<&Dict> {
        self.base.as_ref()
    }

    /// The catalog to change (a copy of the file's at first).
    pub(super) fn dict_mut(&mut self) -> &mut Dict {
        let base = &self.base;
        self.patched.get_or_insert_with(|| base.clone().unwrap_or_default())
    }

    pub(super) fn set(&mut self, key: &[u8], val: Obj) {
        self.dict_mut().set(key, val);
    }

    pub(super) fn remove(&mut self, key: &[u8]) {
        self.dict_mut().remove(key);
    }

    #[cfg(test)]
    pub(super) fn is_dirty(&self) -> bool {
        self.patched.is_some()
    }

    /// Writes the changed catalog at `catalog_ref`, if anything changed it.
    pub(super) fn finish(self, catalog_ref: Option<Ref>, out: &mut Out) {
        if let (Some(r), Some(c)) = (catalog_ref, self.patched) {
            out.objects.push((r, Obj::Dict(c)));
        }
    }
}

/// What the session adds to the pages written, drawn once every page has
/// its object. Each names its page by index in the update's page writers.
#[derive(Default)]
struct LayerWork {
    /// Headers and footers, laid out.
    decorated: Vec<(usize, decor::PageText)>,
    /// Recognised text layers.
    recognised: Vec<(usize, u32)>,
    /// Items.
    itemed: Vec<(usize, Arc<Vec<super::Item>>)>,
    /// Edited text and objects.
    edited: Vec<super::content_write::ContentEdits>,
    /// Links, written once every page has its object.
    linked: Vec<(Ref, Vec<(Ref, super::links::LinkEdit)>)>,
}

/// A page as the update starts it: its object, dictionary, annotations now,
/// and whether the update writes it.
struct PlannedPage {
    page_ref: Ref,
    dict: Dict,
    annots: Vec<Obj>,
    write: bool,
}

/// What every page of an update shares while it is planned.
struct PlanCtx<'a> {
    base_pages: &'a [Ref],
    structural: bool,
    root_ref: Option<Ref>,
    /// Pages (keys) whose annotations change.
    touched: BTreeSet<u32>,
    /// First object number of each other file's copied objects.
    starts: HashMap<u32, u32>,
    /// Pages of other files already placed once.
    foreign_seen: HashSet<(u32, u32)>,
}

impl Session {
    /// The objects an update writes for the document with pages `order`.
    /// `export`: a new file of these pages only, without bookmarks.
    pub(super) fn objects_for(&self, order: &[PageSlot], export: bool) -> Result<Planned, PdfError> {
        let base_pages = self.base.pages()?;
        let structural = export || self.flattened || !is_identity(order, base_pages.len() as u32);
        let mut out = Out { objects: Vec::new(), next: self.base.size };
        let mut assigned = HashMap::new();
        let catalog_ref = self.base.trailer.get(b"Root").and_then(Obj::as_ref);
        let catalog = self.base.resolve(self.base.trailer.get(b"Root").unwrap_or(&Obj::Null))?;
        let root_ref = catalog.as_dict().and_then(|d| d.get(b"Pages")).and_then(Obj::as_ref);
        let starts = if structural { self.place_foreign(order, &mut out) } else { HashMap::new() };
        let mut ctx = PlanCtx {
            base_pages: &base_pages,
            structural,
            root_ref,
            touched: self.touched_pages(),
            starts,
            foreign_seen: HashSet::new(),
        };

        let mut kids = Vec::with_capacity(order.len());
        let mut page_refs: HashMap<u32, Ref> = HashMap::new();
        let mut writers: Vec<(Ref, PageWriter)> = Vec::new();
        let mut work = LayerWork::default();
        for s in order {
            let PlannedPage { page_ref, mut dict, annots: mut list, write } = self.plan_page(s, &mut ctx, &mut out)?;
            page_refs.insert(s.key, page_ref);
            kids.push(Obj::Ref(page_ref));
            if !write {
                continue;
            }
            if let Some(k) = s.layers.scale {
                self.write_scales(k, &mut dict)?;
            }
            if let Some(k) = s.layers.links {
                let planned = self.plan_links(k, &mut list, &mut out);
                if !planned.is_empty() {
                    work.linked.push((page_ref, planned));
                }
            }
            self.write_page_annots(page_ref, s.key, &mut list, &mut assigned, &mut out)?;
            if !list.is_empty() || dict.get(b"Annots").is_some() {
                dict.set(b"Annots", Obj::Array(list));
            }
            if structural {
                place_in_tree(&mut dict, s, root_ref);
                self.collect_layers(s, &mut dict, writers.len(), (kids.len() - 1, order.len()), &mut work);
            }
            writers.push((page_ref, PageWriter::from_normalised(dict)));
        }
        self.draw_layers(&work, &page_refs, &mut writers, &mut out)?;

        let mut cat = CatalogPatch::new(catalog.as_dict().cloned());
        if structural && let Some(root) = root_ref {
            self.write_page_tree(root, kids, order.len(), &mut out)?;
            if export {
                // A new file of some pages: no bookmarks or document-wide structure.
                for k in [&b"Outlines"[..], b"StructTreeRoot", b"MarkInfo", b"PageLabels", b"OpenAction", b"PageMode"] {
                    cat.remove(k);
                }
            } else if self.outline.at.is_none() {
                self.retarget_outline(order, &base_pages, &page_refs, &mut out)?;
                // Page labels are given by position: after pages move they
                // would name the wrong pages, so readers number pages plainly.
                let moved = order.len() != base_pages.len()
                    || order.iter().enumerate().any(|(i, s)| s.key != i as u32 || !s.owner());
                if moved && cat.base().is_some_and(|c| c.get(b"PageLabels").is_some()) {
                    cat.remove(b"PageLabels");
                }
            }
        }
        // Bookmarks changed in this session: written afresh.
        if !export && let Some(outline) = self.write_outline(&page_refs, &mut out) {
            cat.set(b"Outlines", Obj::Ref(outline));
        }
        self.field_objects(&mut out, &mut cat)?;
        if self.flattened {
            self.flatten_pages(&mut out, &mut writers)?;
            // No fields are left to fill.
            if cat.base().is_some_and(|c| c.get(b"AcroForm").is_some()) {
                cat.remove(b"AcroForm");
            }
        }
        let mut wrap = WrapStreams::default();
        for (page_ref, pw) in writers {
            let dict = pw.finish(&mut out, &mut wrap);
            out.objects.push((page_ref, Obj::Dict(dict)));
        }
        self.patch_catalog_meta(&mut cat);
        cat.finish(catalog_ref, &mut out);
        Ok((out.objects, assigned))
    }

    /// Pages (keys) whose annotations change, including pages annotations
    /// moved away from.
    fn touched_pages(&self) -> BTreeSet<u32> {
        let mut touched: BTreeSet<u32> =
            self.entries.values().filter(|e| e.changed()).map(|e| e.annot().page).collect();
        for e in self.entries.values() {
            if let Some((_, v)) = e.base
                && e.versions[v].page != e.annot().page
            {
                touched.insert(e.versions[v].page);
            }
        }
        touched
    }

    /// Places the objects copied from other files (all but their pages),
    /// giving each file's first object number.
    fn place_foreign(&self, order: &[PageSlot], out: &mut Out) -> HashMap<u32, u32> {
        let mut starts: HashMap<u32, u32> = HashMap::new();
        for s in order {
            let PageSrc::Foreign { file, .. } = s.src else { continue };
            if starts.contains_key(&file) {
                continue;
            }
            let f = &self.foreign[file as usize];
            let start = out.next;
            out.next += f.copier.objects.len() as u32;
            starts.insert(file, start);
            let page_objs: HashSet<u32> = f.pages.values().map(|r| r.0).collect();
            for (i, o) in f.copier.objects.iter().enumerate() {
                if page_objs.contains(&(i as u32)) {
                    continue;
                }
                let mut o = o.clone();
                place(&mut o, start);
                out.objects.push(((start + i as u32, 0), o));
            }
        }
        starts
    }

    /// Starts page slot `s`: its object, dictionary, annotations now, and
    /// whether the update writes it.
    fn plan_page(&self, s: &PageSlot, ctx: &mut PlanCtx, out: &mut Out) -> Result<PlannedPage, PdfError> {
        let page = |page_ref, dict, annots, write| PlannedPage { page_ref, dict, annots, write };
        let base_ref =
            |i: u32| ctx.base_pages.get(i as usize).copied().ok_or(PdfError::Damaged(format!("no page {i}")));
        Ok(match &s.src {
            PageSrc::Base(i) if s.owner() => {
                let r = base_ref(*i)?;
                let (_, raw, annots) = self.base.page_annots(*i)?;
                let leaving: HashSet<Ref> = self
                    .entries
                    .values()
                    .filter_map(|e| {
                        let (r, _) = e.base?;
                        (!e.alive || e.annot().page != s.key).then_some(r)
                    })
                    .collect();
                let list: Vec<Obj> = annots
                    .into_iter()
                    .filter(|o| !o.as_ref().is_some_and(|r| leaving.contains(&r) || self.removes_popup(r, &leaving)))
                    .collect();
                if !ctx.structural {
                    page(r, raw, list, ctx.touched.contains(&s.key))
                } else {
                    let under_root = raw.get(b"Parent").and_then(Obj::as_ref) == ctx.root_ref;
                    let write = !under_root
                        || s.turn != 0
                        || s.crop.is_some()
                        || !s.layers.is_content_empty()
                        || self.flattened
                        || ctx.touched.contains(&s.key);
                    let dict = if write { page_dict(&self.base, r)? } else { raw };
                    page(r, dict, list, write)
                }
            }
            PageSrc::Base(i) => {
                // A copy of a page: its comments come as copied entries;
                // its links are copied here.
                let r = base_ref(*i)?;
                let mut d = page_dict(&self.base, r)?;
                let annots = match d.get(b"Annots") {
                    Some(a) => self.base.resolve(a)?.as_array().map(<[Obj]>::to_vec).unwrap_or_default(),
                    None => Vec::new(),
                };
                d.remove(b"Annots");
                d.remove(b"StructParents");
                let me = out.reserve();
                let mut links = Vec::new();
                for a in annots {
                    let Ok(Obj::Dict(mut l)) = self.base.resolve(&a) else { continue };
                    if l.name(b"Subtype") != Some(b"Link") {
                        continue;
                    }
                    l.set(b"P", Obj::Ref(me));
                    l.remove(b"StructParent");
                    links.push(Obj::Ref(out.add(Obj::Dict(l))));
                }
                page(me, d, links, true)
            }
            PageSrc::Blank { w, h } => {
                let mut d = Dict::default();
                d.set(b"Type", Obj::name("Page"));
                d.set(b"MediaBox", reals(&[0.0, 0.0, *w, *h]));
                d.set(b"Resources", Obj::Dict(Dict::default()));
                page(out.reserve(), d, Vec::new(), true)
            }
            PageSrc::Image(n) | PageSrc::ImageOn { n, .. } => {
                let img = self.images.get(*n as usize).ok_or(PdfError::Damaged("picture missing".into()))?;
                let (pw, ph) = match s.src {
                    PageSrc::ImageOn { w, h, .. } => (w, h),
                    _ => image_page_size(img),
                };
                // The picture as large as fits, centred.
                let k = (pw / img.width.max(1) as f32).min(ph / img.height.max(1) as f32);
                let (w, h) = (img.width.max(1) as f32 * k, img.height.max(1) as f32 * k);
                let (x, y) = ((pw - w) / 2.0, (ph - h) / 2.0);
                let im = image_objects(img, &mut |o| out.add(o));
                let mut xo = Dict::default();
                xo.set(b"Im0", Obj::Ref(im));
                let mut res = Dict::default();
                res.set(b"XObject", Obj::Dict(xo));
                let r = |v: f32| crate::pdf::object::real(v as f64);
                let ops = format!("q {} 0 0 {} {} {} cm /Im0 Do Q", r(w), r(h), r(x), r(y));
                let content = out.add(Obj::Stream(Dict::default(), ops.into_bytes()));
                let mut d = Dict::default();
                d.set(b"Type", Obj::name("Page"));
                d.set(b"MediaBox", reals(&[0.0, 0.0, pw, ph]));
                d.set(b"Resources", Obj::Dict(res));
                d.set(b"Contents", Obj::Ref(content));
                page(out.reserve(), d, Vec::new(), true)
            }
            PageSrc::Foreign { file, page: n } => {
                let f = &self.foreign[*file as usize];
                let local = *f.pages.get(n).ok_or(PdfError::Damaged("copied page missing".into()))?;
                let start = ctx.starts[file];
                let mut d = f.copier.objects[local.0 as usize].clone();
                place(&mut d, start);
                let mut d = d.as_dict().cloned().unwrap_or_default();
                let mut list = match d.get(b"Annots") {
                    Some(Obj::Array(a)) => a.clone(),
                    _ => Vec::new(),
                };
                let first = ctx.foreign_seen.insert((*file, *n));
                let r = if first { (start + local.0, 0) } else { out.reserve() };
                if !first {
                    // A second copy of the same page gets no annotations of its own.
                    list.clear();
                }
                d.remove(b"Annots");
                page(r, d, list, true)
            }
        })
    }

    /// Writes the annotations that change on the page with key `key` (object
    /// `page_ref`) and adds new ones to its list. Objects are reserved first
    /// so that a reply's /IRT can name a parent added in the same update.
    fn write_page_annots(
        &self,
        page_ref: Ref,
        key: u32,
        list: &mut Vec<Obj>,
        assigned: &mut HashMap<AnnotId, Ref>,
        out: &mut Out,
    ) -> Result<(), PdfError> {
        let mut nm_refs: HashMap<String, Ref> = HashMap::new();
        for o in list.iter() {
            if let Some(r) = o.as_ref()
                && let Ok(Obj::Dict(d)) = self.base.get(r)
                && let Some(nm) = d.get(b"NM").and_then(Obj::text).filter(|s| !s.is_empty())
            {
                nm_refs.insert(nm, r);
            }
        }
        let mut pending = Vec::new();
        for (id, e) in &self.entries {
            let a = e.annot();
            if !e.alive || a.page != key {
                continue;
            }
            if !e.changed() {
                if let Some((r, _)) = e.base
                    && !a.nm.is_empty()
                {
                    nm_refs.insert(a.nm.clone(), r);
                }
                continue;
            }
            let (r, base_dict) = match (e.base, e.template) {
                (Some((r, _)), _) => (r, self.base.get(r)?.as_dict().cloned()),
                (None, t) => {
                    let r = out.reserve();
                    assigned.insert(*id, r);
                    let d = match t {
                        Some(t) => self.base.get(t)?.as_dict().cloned().map(|mut d| {
                            for k in [&b"Popup"[..], b"Parent", b"NM", b"StructParent"] {
                                d.remove(k);
                            }
                            d
                        }),
                        None => None,
                    };
                    (r, d)
                }
            };
            if !a.nm.is_empty() {
                nm_refs.insert(a.nm.clone(), r);
            }
            if !list.iter().any(|o| o.as_ref() == Some(r)) {
                list.push(Obj::Ref(r));
            }
            pending.push((e, r, base_dict));
        }
        for (e, r, base_dict) in pending {
            let a = e.annot();
            let ap = if a.own_ap && a.drawable() {
                let form = appearance(a, &mut |o| out.add(o));
                Some(out.add(form))
            } else {
                None
            };
            let irt = a.in_reply_to.as_deref().and_then(|parent_nm| nm_refs.get(parent_nm).copied());
            out.objects.push((r, Obj::Dict(annot_dict(a, base_dict, page_ref, ap, irt))));
        }
        Ok(())
    }

    /// Notes what slot `s` adds to its page (`at` in the update's writers;
    /// `(index, count)` its place in the document, for page numbers). Items
    /// saved in a base page are taken out of `dict` first.
    fn collect_layers(&self, s: &PageSlot, dict: &mut Dict, at: usize, place: (usize, usize), work: &mut LayerWork) {
        if !s.layers.decor.is_empty() {
            let num = |k: &[u8]| dict.get(k).and_then(Obj::numbers).filter(|b| b.len() == 4);
            let b = s.crop.map(|c| c.to_vec()).or_else(|| num(b"CropBox")).or_else(|| num(b"MediaBox"));
            if let Some(b) = b {
                let frame = decor::Frame {
                    bx: [b[0].min(b[2]), b[1].min(b[3]), b[0].max(b[2]), b[1].max(b[3])],
                    rotate: dict.get(b"Rotate").and_then(Obj::as_int).unwrap_or(0).rem_euclid(360),
                };
                let ds: Vec<(usize, &Decor)> = s
                    .layers
                    .decor
                    .iter()
                    .filter_map(|k| self.layers.decors.get(*k as usize).map(|d| (*k as usize, d)))
                    .collect();
                work.decorated.push((at, decor::lay_out(&ds, frame, place.0, place.1)));
            }
        }
        if (s.layers.text.is_some() || s.layers.objects.is_some())
            && let PageSrc::Base(n) = s.src
        {
            work.edited.push((at, n, s.layers.text, s.layers.objects, s.layers.groups));
        }
        if let Some(k) = s.layers.ocr {
            work.recognised.push((at, k));
        }
        if let Some(k) = s.layers.items {
            if matches!(s.src, PageSrc::Base(_)) {
                super::items::strip_saved(&self.base, dict);
            }
            if let Some(list) = self.layers.items.at(Some(k)).filter(|l| !l.is_empty()) {
                work.itemed.push((at, list.clone()));
            }
        }
    }

    /// Draws what the session adds onto the pages' writers: links, then
    /// edited text (it rewrites the page's own content streams), recognised
    /// text, items, and headers and footers.
    fn draw_layers(
        &self,
        work: &LayerWork,
        page_refs: &HashMap<u32, Ref>,
        writers: &mut [(Ref, PageWriter)],
        out: &mut Out,
    ) -> Result<(), PdfError> {
        for (page, links) in &work.linked {
            self.write_links(*page, links, &|key| page_refs.get(&key).copied(), out);
        }
        if !work.edited.is_empty() {
            self.draw_content_edits(&work.edited, writers, out).map_err(|e| PdfError::Damaged(e.to_string()))?;
        }
        if !work.recognised.is_empty() {
            self.draw_ocr(&work.recognised, writers, out);
        }
        if !work.itemed.is_empty() {
            self.draw_items(&work.itemed, writers, out);
        }
        if !work.decorated.is_empty() {
            self.draw_decor(&work.decorated, writers, out);
        }
        Ok(())
    }

    /// Writes the page tree's top node with a flat list of `kids`.
    fn write_page_tree(&self, root: Ref, kids: Vec<Obj>, count: usize, out: &mut Out) -> Result<(), PdfError> {
        let mut d = self.base.get(root)?.as_dict().cloned().unwrap_or_default();
        d.set(b"Type", Obj::name("Pages"));
        d.set(b"Kids", Obj::Array(kids));
        d.set(b"Count", Obj::Int(count as i64));
        d.remove(b"Parent");
        out.objects.push((root, Obj::Dict(d)));
        Ok(())
    }

    /// The document language and title display set in this session (M20).
    fn patch_catalog_meta(&self, cat: &mut CatalogPatch) {
        let Some(meta) = self.catalog_meta.current() else { return };
        if let Some(lang) = &meta.lang {
            cat.set(b"Lang", crate::pdf::object::encode_text(lang));
        }
        if let Some(show) = meta.display_doc_title {
            let mut vp = cat
                .dict_mut()
                .get(b"ViewerPreferences")
                .and_then(|v| self.base.resolve(v).ok())
                .and_then(|v| v.as_dict().cloned())
                .unwrap_or_default();
            vp.set(b"DisplayDocTitle", Obj::Bool(show));
            cat.set(b"ViewerPreferences", Obj::Dict(vp));
        }
    }

    /// Adds the invisible text layers: one font for all of them, pushed onto
    /// each page's [`PageWriter`].
    fn draw_ocr(
        &self,
        recognised: &[(usize, u32)],
        writers: &mut [(Ref, super::page_writer::PageWriter)],
        out: &mut Out,
    ) {
        let font = super::ocr::font_objects(out);
        for (at, k) in recognised {
            let Some(layer) = self.layers.ocr.at(Some(*k)) else { continue };
            let content = out.add(Obj::Stream(Dict::default(), super::ocr::content(layer)));
            let pw = &mut writers[*at].1;
            pw.append_overlay(content);
            pw.add_font(super::ocr::FONT.as_bytes(), font);
        }
    }

    /// Adds the header and footer text to the pages in `decorated`: one font
    /// for all of them, pushed onto each page's [`PageWriter`].
    fn draw_decor(
        &self,
        decorated: &[(usize, decor::PageText)],
        writers: &mut [(Ref, super::page_writer::PageWriter)],
        out: &mut Out,
    ) {
        let mut parts = Vec::new();
        for (_, p) in decorated {
            parts.push(block_refs(&p.plain));
            for (b, _, _) in &p.marks {
                parts.push(block_refs(std::slice::from_ref(b)));
            }
        }
        let refs: Vec<&edits_text::Blocks> = parts.iter().map(|p| p.as_slice()).collect();
        let (ops, font) = edits_text::pdf_text_parts(&refs, "EditsF0");
        let font = super::font_objects(&font, true, &mut |o| out.add(o));
        let mut ops = ops.into_iter();
        for (at, p) in decorated {
            let n = 1 + p.marks.len();
            let mine: Vec<String> = ops.by_ref().take(n).collect();
            let content = out.add(Obj::Stream(Dict::default(), decor::content(p, mine.into_iter())));
            let pw = &mut writers[*at].1;
            pw.append_overlay(content);
            pw.add_font(b"EditsF0", font);
            for (_, _, k) in &p.marks {
                let op = self.layers.decors[*k].watermark_opacity;
                pw.add_ext_gstate(format!("EditsGS{k}").into_bytes(), Obj::Dict(decor::opacity_state(op)));
            }
        }
    }

    /// Bookmarks to pages that were deleted go to the nearest page left.
    fn retarget_outline(
        &self,
        order: &[PageSlot],
        base_pages: &[Ref],
        page_refs: &HashMap<u32, Ref>,
        out: &mut Out,
    ) -> Result<(), PdfError> {
        let kept: BTreeSet<u32> = order.iter().filter(|s| s.owner()).map(|s| s.key).collect();
        if kept.len() == base_pages.len() {
            return Ok(());
        }
        let dead: HashMap<u32, u32> = base_pages
            .iter()
            .enumerate()
            .filter(|(i, _)| !kept.contains(&(*i as u32)))
            .map(|(i, r)| (r.0, i as u32))
            .collect();
        let survivor = |i: u32| -> Option<Ref> {
            let key = kept.range(i..).next().or_else(|| kept.range(..i).next_back()).copied();
            match key {
                Some(k) => page_refs.get(&k).copied(),
                None => order.first().and_then(|s| page_refs.get(&s.key)).copied(),
            }
        };
        let catalog = self.base.resolve(self.base.trailer.get(b"Root").unwrap_or(&Obj::Null))?;
        let Some(first) = catalog
            .as_dict()
            .and_then(|d| d.get(b"Outlines"))
            .map(|o| self.base.resolve(o))
            .transpose()?
            .and_then(|o| o.as_dict().and_then(|d| d.get(b"First")).and_then(Obj::as_ref))
        else {
            return Ok(());
        };
        let mut stack = vec![first];
        let mut seen = HashSet::new();
        while let Some(r) = stack.pop() {
            if !seen.insert(r.0) || seen.len() > 100_000 {
                continue;
            }
            let item = self.base.get(r)?;
            let Some(d) = item.as_dict() else { continue };
            for k in [&b"Next"[..], b"First"] {
                if let Some(n) = d.get(k).and_then(Obj::as_ref) {
                    stack.push(n);
                }
            }
            let action = match d.get(b"A") {
                Some(a) => self.base.resolve(a)?.as_dict().cloned(),
                None => None,
            };
            let dest = match (d.get(b"Dest"), &action) {
                (Some(x), _) => Some(self.base.resolve(x)?),
                (None, Some(a)) if a.name(b"S") == Some(b"GoTo") => {
                    a.get(b"D").map(|x| self.base.resolve(x)).transpose()?
                }
                _ => None,
            };
            let target = dest.as_ref().and_then(Obj::as_array).and_then(|a| a.first()).and_then(Obj::as_ref);
            let Some(gone) = target.and_then(|t| dead.get(&t.0)) else { continue };
            let Some(to) = survivor(*gone) else { continue };
            let mut d = d.clone();
            d.remove(b"A");
            d.set(b"Dest", Obj::Array(vec![Obj::Ref(to), Obj::name("Fit")]));
            out.objects.push((r, Obj::Dict(d)));
        }
        Ok(())
    }
}

/// Puts a page written by a structural update under the page tree's top
/// node, with the slot's turn and crop box.
fn place_in_tree(dict: &mut Dict, s: &PageSlot, root_ref: Option<Ref>) {
    if let Some(root) = root_ref {
        dict.set(b"Parent", Obj::Ref(root));
    }
    let own = dict.get(b"Rotate").and_then(Obj::as_int).unwrap_or(0);
    dict.set(b"Rotate", Obj::Int((own + 90 * s.turn as i64).rem_euclid(360)));
    match s.crop {
        Some(c) => dict.set(b"CropBox", reals(&c)),
        // New pages must not take a crop box from the tree they join.
        None if dict.get(b"CropBox").is_none() => {
            if let Some(m) = dict.get(b"MediaBox").cloned() {
                dict.set(b"CropBox", m);
            }
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Annot, Kind};
    use crate::session::pages::tests::{pages_pdf, temp};

    fn base_catalog() -> Dict {
        let mut d = Dict::default();
        d.set(b"Type", Obj::name("Catalog"));
        d.set(b"PageLabels", Obj::Int(1));
        d
    }

    #[test]
    fn catalog_patch_skips_object_when_clean() {
        let cat = CatalogPatch::new(Some(base_catalog()));
        assert!(!cat.is_dirty());
        let mut out = Out { objects: Vec::new(), next: 10 };
        cat.finish(Some((1, 0)), &mut out);
        assert!(out.objects.is_empty());
    }

    #[test]
    fn catalog_patch_emits_once_when_mutated() {
        let mut cat = CatalogPatch::new(Some(base_catalog()));
        cat.set(b"Lang", Obj::Int(7));
        cat.remove(b"PageLabels");
        assert!(cat.base().unwrap().get(b"PageLabels").is_some(), "the file's catalog stays as read");
        let mut out = Out { objects: Vec::new(), next: 10 };
        cat.finish(Some((1, 0)), &mut out);
        assert_eq!(out.objects.len(), 1);
        let (r, o) = &out.objects[0];
        assert_eq!(*r, (1, 0));
        let d = o.as_dict().unwrap();
        assert_eq!(d.name(b"Type"), Some(&b"Catalog"[..]));
        assert_eq!(d.get(b"Lang").and_then(Obj::as_int), Some(7));
        assert!(d.get(b"PageLabels").is_none());
    }

    #[test]
    fn write_page_annots_resolves_reply_irt_to_same_update_parent() {
        let p = temp("plan-irt.pdf", &pages_pdf(1));
        let mut s = Session::open(&p).unwrap();
        let mut parent = Annot::new(0, Kind::Note);
        parent.rect = [10.0, 10.0, 30.0, 30.0];
        parent.nm = "p1".into();
        let (pid, _) = s.add(parent).unwrap();
        let mut reply = Annot::new(0, Kind::Note);
        reply.rect = [10.0, 10.0, 30.0, 30.0];
        reply.nm = "r1".into();
        reply.in_reply_to = Some("p1".into());
        let (rid, _) = s.add(reply).unwrap();
        let order = s.order().to_vec();
        let (objects, assigned) = s.objects_for(&order, false).unwrap();
        let (pref, rref) = (assigned[&pid], assigned[&rid]);
        let reply_dict = objects.iter().find(|(r, _)| *r == rref).and_then(|(_, o)| o.as_dict()).unwrap();
        assert_eq!(reply_dict.get(b"IRT").and_then(Obj::as_ref), Some(pref));
    }
}
