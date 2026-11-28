//! Editing links (M7): the /Link annotations of a page, moved, resized,
//! given another target, deleted, or added.
//!
//! A link changed in this session keeps its object number and is written
//! again with its new box and target (a link whose target is not a web
//! address or a page keeps its own action unless given a new target). New
//! links are new objects. The page list holds the changes as a list per
//! page, kept for undo like the other edits. Destinations are shared with
//! bookmarks: `dest_of` reads one, `dest` writes one.

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::pages::PageSrc;
use super::{EditError, Session};
use crate::pdf::object::{decode_text, encode_text};
use crate::pdf::{Dict, Obj, PdfFile, Ref, Source};

/// Where a link or bookmark goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Target {
    /// A web address (http, https or mailto).
    Uri { uri: String },
    /// A page (by its key in the session's page list), and how far down:
    /// the top of the view in user space, or None for the whole page.
    Page { page: u32, top: Option<f32> },
    /// Something else the file does (a script, another file); kept as it is.
    Other { what: String },
}

/// A link changed in this session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkEdit {
    /// The link's object in the base file; None for a new link.
    pub obj: Option<Ref>,
    /// New links' number (unique in the session).
    pub new: u32,
    /// Its box (user space); None when it is deleted.
    pub rect: Option<[f32; 4]>,
    /// Its new target; None keeps the file's.
    pub target: Option<Target>,
}

/// A link as the interface shows it.
#[derive(Debug, Clone, Serialize)]
pub struct PageLink {
    /// "o<num>.<gen>" for the file's links, "n<number>" for new ones.
    pub id: String,
    /// User space.
    pub rect: [f32; 4],
    /// With `Page::page` as a page index (not a key).
    pub target: Target,
    pub edited: bool,
}

/// A change to a link.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LinkChange {
    pub rect: Option<[f32; 4]>,
    /// With `Page::page` as a page index.
    pub target: Option<Target>,
    #[serde(default)]
    pub delete: bool,
}

const MAX_NAME_DEPTH: usize = 32;

/// A page (its object) and the top of the view on it, user space.
pub(super) type PageDest = (Ref, Option<f32>);

/// What a link or bookmark goes to: a web address, a page, or the name of
/// another kind of action.
pub(super) type ReadTarget = (Option<String>, Option<PageDest>, String);

/// A named destination, from the catalog's /Dests or its /Names /Dests tree.
fn named<S: Source>(f: &PdfFile<S>, name: &[u8]) -> Option<Obj> {
    let root = f.resolve(f.trailer.get(b"Root")?).ok()?;
    let root = root.as_dict()?;
    if let Some(dests) = root.get(b"Dests").and_then(|o| f.resolve(o).ok())
        && let Some(d) = dests.as_dict().and_then(|d| d.get(name))
    {
        return f.resolve(d).ok();
    }
    let names = f.resolve(root.get(b"Names")?).ok()?;
    let tree = f.resolve(names.as_dict()?.get(b"Dests")?).ok()?;
    fn search<S: Source>(f: &PdfFile<S>, node: &Obj, name: &[u8], depth: usize) -> Option<Obj> {
        let d = node.as_dict()?;
        if depth > MAX_NAME_DEPTH {
            return None;
        }
        if let Some(Obj::Array(l)) = d.get(b"Limits").and_then(|o| f.resolve(o).ok())
            && let [Obj::Str(lo), Obj::Str(hi)] = l.as_slice()
            && (name < lo.as_slice() || name > hi.as_slice())
        {
            return None;
        }
        if let Some(Obj::Array(pairs)) = d.get(b"Names").and_then(|o| f.resolve(o).ok()) {
            for p in pairs.chunks(2) {
                if let [Obj::Str(k), v] = p
                    && k.as_slice() == name
                {
                    return f.resolve(v).ok();
                }
            }
        }
        if let Some(Obj::Array(kids)) = d.get(b"Kids").and_then(|o| f.resolve(o).ok()) {
            for k in kids {
                if let Some(o) = f.resolve(&k).ok().and_then(|k| search(f, &k, name, depth + 1)) {
                    return Some(o);
                }
            }
        }
        None
    }
    search(f, &tree, name, 0)
}

/// The page a destination goes to and the top of its view (user space).
pub(super) fn dest_of<S: Source>(f: &PdfFile<S>, d: &Obj) -> Option<(Ref, Option<f32>)> {
    let d = f.resolve(d).ok()?;
    match &d {
        Obj::Array(a) => {
            let page = a.first()?.as_ref()?;
            let num = |k: usize| a.get(k).and_then(|o| f.resolve(o).ok()).and_then(|o| o.as_f32());
            let top = match a.get(1) {
                Some(Obj::Name(n)) if n.as_slice() == b"XYZ" => num(3),
                Some(Obj::Name(n)) if matches!(n.as_slice(), b"FitH" | b"FitBH") => num(2),
                Some(Obj::Name(n)) if n.as_slice() == b"FitR" => num(5),
                _ => None,
            };
            Some((page, top))
        }
        Obj::Name(n) => dest_of(f, &named(f, n)?),
        Obj::Str(s) => dest_of(f, &named(f, s)?),
        Obj::Dict(dd) => dest_of(f, dd.get(b"D")?),
        _ => None,
    }
}

/// A destination: the top of `page` at `top`, or the whole page.
pub(super) fn dest(page: Ref, top: Option<f32>) -> Obj {
    match top {
        Some(t) => Obj::Array(vec![Obj::Ref(page), Obj::name("XYZ"), Obj::Null, Obj::Real(t as f64), Obj::Null]),
        None => Obj::Array(vec![Obj::Ref(page), Obj::name("Fit")]),
    }
}

/// What a link or bookmark dictionary (/A or /Dest) goes to; pages as the
/// base file's page objects.
pub(super) fn read_target<S: Source>(f: &PdfFile<S>, d: &Dict) -> Option<ReadTarget> {
    if let Some(x) = d.get(b"Dest") {
        return Some((None, dest_of(f, x), String::new()));
    }
    let a = f.resolve(d.get(b"A")?).ok()?;
    let a = a.as_dict()?;
    match a.name(b"S") {
        Some(b"URI") => {
            let uri = f.resolve(a.get(b"URI")?).ok()?;
            let Obj::Str(b) = uri else { return None };
            Some((Some(String::from_utf8_lossy(&b).into_owned()), None, String::new()))
        }
        Some(b"GoTo") => Some((None, dest_of(f, a.get(b"D")?), String::new())),
        Some(s) => Some((None, None, String::from_utf8_lossy(s).into_owned())),
        None => None,
    }
}

/// A link's /A or /Dest for `target` (pages by key, through `page_ref`).
pub(super) fn set_target(d: &mut Dict, target: &Target, page_ref: &dyn Fn(u32) -> Option<Ref>) {
    match target {
        Target::Uri { uri } => {
            d.remove(b"Dest");
            let mut a = Dict::default();
            a.set(b"S", Obj::name("URI"));
            a.set(b"URI", Obj::Str(uri.as_bytes().to_vec()));
            d.set(b"A", Obj::Dict(a));
        }
        Target::Page { page, top } => {
            if let Some(r) = page_ref(*page) {
                d.remove(b"A");
                d.set(b"Dest", dest(r, *top));
            }
        }
        Target::Other { .. } => {}
    }
}

/// Web addresses links may have.
fn checked_uri(uri: &str) -> Result<String, EditError> {
    let u = uri.trim();
    let lower = u.to_ascii_lowercase();
    if ["http://", "https://", "mailto:"].iter().any(|p| lower.starts_with(p)) && u.len() > 7 && u.is_ascii() {
        Ok(u.to_string())
    } else {
        Err(EditError::Pages("a link goes to an http, https or mailto address".into()))
    }
}

/// The base file's links on page `n`: object, box, and target (pages by base page object).
fn base_links<S: Source>(f: &PdfFile<S>, n: u32) -> Vec<(Ref, [f32; 4], Target, Option<PageDest>)> {
    let Ok((_, _, annots)) = f.page_annots(n) else { return Vec::new() };
    let mut out = Vec::new();
    for a in annots {
        let Some(r) = a.as_ref() else { continue };
        let Ok(Obj::Dict(d)) = f.get(r) else { continue };
        if d.name(b"Subtype") != Some(b"Link") {
            continue;
        }
        let Some(rect) = d.get(b"Rect").and_then(Obj::numbers).filter(|v| v.len() == 4) else { continue };
        let rect = [rect[0].min(rect[2]), rect[1].min(rect[3]), rect[0].max(rect[2]), rect[1].max(rect[3])];
        let (target, page) = match read_target(f, &d) {
            Some((Some(uri), _, _)) => (Target::Uri { uri }, None),
            Some((None, Some(p), _)) => (Target::Other { what: String::new() }, Some(p)),
            Some((None, None, what)) => (Target::Other { what }, None),
            None => (Target::Other { what: String::new() }, None),
        };
        out.push((r, rect, target, page));
    }
    out
}

fn link_id(obj: Option<Ref>, new: u32) -> String {
    match obj {
        Some(r) => format!("o{}.{}", r.0, r.1),
        None => format!("n{new}"),
    }
}

impl Session {
    fn link_page(&self, index: u32) -> Result<(u32, Option<u32>), EditError> {
        let slot = self
            .order()
            .get(index as usize)
            .ok_or_else(|| EditError::Pages(format!("there is no page {}", index + 1)))?;
        match slot.src {
            PageSrc::Base(n) if n == slot.key => Ok((n, slot.links)),
            PageSrc::Base(_) => Err(EditError::Pages("links on copies of pages cannot be edited".into())),
            _ => Ok((u32::MAX, slot.links)),
        }
    }

    /// The page index showing base page object `r`, if any.
    fn index_of_base_page(&self, r: Ref) -> Option<u32> {
        let i = self.base.pages().ok()?.iter().position(|p| *p == r)? as u32;
        self.order().iter().position(|s| s.src == PageSrc::Base(i) && s.key == i).map(|k| k as u32)
    }

    fn key_at(&self, index: u32) -> Option<u32> {
        self.order().get(index as usize).map(|s| s.key)
    }

    fn index_of_key(&self, key: u32) -> Option<u32> {
        self.order().iter().position(|s| s.key == key).map(|k| k as u32)
    }

    /// The links on the page at `index`, as edited so far.
    pub fn page_links(&self, index: u32) -> Result<Vec<PageLink>, EditError> {
        let (n, list) = self.link_page(index)?;
        let edits: Vec<LinkEdit> =
            list.and_then(|k| self.link_lists.get(k as usize)).map(|l| l.as_ref().clone()).unwrap_or_default();
        let by_obj: HashMap<Ref, &LinkEdit> = edits.iter().filter_map(|e| Some((e.obj?, e))).collect();
        let mut out = Vec::new();
        if n != u32::MAX {
            for (r, rect, target, page) in base_links(&self.base, n) {
                let e = by_obj.get(&r);
                let rect = match e {
                    Some(e) => match e.rect {
                        Some(r) => r,
                        None => continue,
                    },
                    None => rect,
                };
                let target = match (e.and_then(|e| e.target.clone()), page) {
                    (Some(t), _) => self.target_for_interface(t),
                    (None, Some((p, top))) => match self.index_of_base_page(p) {
                        Some(i) => Target::Page { page: i, top },
                        None => Target::Other { what: "a page no longer in the document".into() },
                    },
                    (None, None) => target,
                };
                out.push(PageLink { id: link_id(Some(r), 0), rect, target, edited: e.is_some() });
            }
        }
        for e in edits.iter().filter(|e| e.obj.is_none()) {
            let (Some(rect), Some(t)) = (e.rect, e.target.clone()) else { continue };
            out.push(PageLink { id: link_id(None, e.new), rect, target: self.target_for_interface(t), edited: true });
        }
        Ok(out)
    }

    /// A target with its page given as an index.
    fn target_for_interface(&self, t: Target) -> Target {
        match t {
            Target::Page { page, top } => match self.index_of_key(page) {
                Some(i) => Target::Page { page: i, top },
                None => Target::Other { what: "a page no longer in the document".into() },
            },
            t => t,
        }
    }

    /// A target from the interface (page as index) as the session keeps it (page as key).
    pub(super) fn target_from_interface(&self, t: Target) -> Result<Target, EditError> {
        Ok(match t {
            Target::Page { page, top } => Target::Page {
                page: self.key_at(page).ok_or_else(|| EditError::Pages(format!("there is no page {}", page + 1)))?,
                top,
            },
            Target::Uri { uri } => Target::Uri { uri: checked_uri(&uri)? },
            Target::Other { .. } => return Err(EditError::Pages("a link goes to a page or a web address".into())),
        })
    }

    /// Changes link `id` on the page at `index`, or adds one when `id` is
    /// None (it needs a box and a target). One undo step; returns the link's id.
    pub fn set_link(&mut self, index: u32, id: Option<&str>, change: LinkChange) -> Result<String, EditError> {
        self.checked(&[index])?;
        let (n, list) = self.link_page(index)?;
        let mut edits: Vec<LinkEdit> =
            list.and_then(|k| self.link_lists.get(k as usize)).map(|l| l.as_ref().clone()).unwrap_or_default();
        let target = change.target.map(|t| self.target_from_interface(t)).transpose()?;
        let rect = change.rect.map(|r| [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])]);
        if rect.is_some_and(|r| !r.iter().all(|v| v.is_finite()) || r[2] - r[0] < 1.0 || r[3] - r[1] < 1.0) {
            return Err(EditError::Pages("a link needs a box at least a point wide".into()));
        }
        let at = match id {
            None => {
                let (Some(rect), Some(target)) = (rect, target.clone()) else {
                    return Err(EditError::Pages("a new link needs a box and a target".into()));
                };
                let new = self.link_lists.iter().flat_map(|l| l.iter().map(|e| e.new)).max().unwrap_or(0) + 1;
                edits.push(LinkEdit { obj: None, new, rect: Some(rect), target: Some(target) });
                edits.len() - 1
            }
            Some(id) => {
                let pos = if let Some(num) = id.strip_prefix('n') {
                    let num: u32 = num.parse().map_err(|_| EditError::Pages("no such link".into()))?;
                    edits.iter().position(|e| e.obj.is_none() && e.new == num)
                } else {
                    let (a, b) = id.strip_prefix('o').and_then(|r| r.split_once('.')).unwrap_or(("", ""));
                    let r: Ref = (
                        a.parse().map_err(|_| EditError::Pages("no such link".into()))?,
                        b.parse().map_err(|_| EditError::Pages("no such link".into()))?,
                    );
                    match edits.iter().position(|e| e.obj == Some(r)) {
                        Some(p) => Some(p),
                        None => {
                            let Some((_, rect, _, _)) = base_links(&self.base, n).into_iter().find(|(lr, ..)| *lr == r)
                            else {
                                return Err(EditError::Pages("that link is not on the page".into()));
                            };
                            edits.push(LinkEdit { obj: Some(r), new: 0, rect: Some(rect), target: None });
                            Some(edits.len() - 1)
                        }
                    }
                };
                let p = pos.ok_or_else(|| EditError::Pages("no such link".into()))?;
                let e = &mut edits[p];
                if e.rect.is_none() {
                    return Err(EditError::Pages("that link was deleted".into()));
                }
                if let Some(r) = rect {
                    e.rect = Some(r);
                }
                if target.is_some() {
                    e.target = target;
                }
                p
            }
        };
        if change.delete {
            if edits[at].obj.is_none() {
                edits.remove(at);
            } else {
                edits[at].rect = None;
            }
        }
        let id = link_id(edits.get(at).and_then(|e| e.obj), edits.get(at).map_or(0, |e| e.new));
        self.link_lists.push(Arc::new(edits));
        let mut order = self.order().to_vec();
        order[index as usize].links = Some(self.link_lists.len() as u32 - 1);
        self.set_order(order)?;
        Ok(id)
    }

    /// Applies page slot links list `k` to a page's annotation list: drops
    /// deleted links, keeps changed ones, reserves new ones; returns the
    /// link objects to write once every page has its object.
    pub(super) fn plan_links(&self, k: u32, list: &mut Vec<Obj>, out: &mut super::pages::Out) -> Vec<(Ref, LinkEdit)> {
        let Some(edits) = self.link_lists.get(k as usize) else { return Vec::new() };
        let mut write = Vec::new();
        for e in edits.iter() {
            match (e.obj, e.rect) {
                (Some(r), None) => list.retain(|o| o.as_ref() != Some(r)),
                (Some(r), Some(_)) => write.push((r, e.clone())),
                (None, Some(_)) => {
                    let r = out.reserve();
                    list.push(Obj::Ref(r));
                    write.push((r, e.clone()));
                }
                (None, None) => {}
            }
        }
        write
    }

    /// The link objects planned by `plan_links`, on page object `page`.
    pub(super) fn write_links(
        &self,
        page: Ref,
        links: &[(Ref, LinkEdit)],
        page_ref: &dyn Fn(u32) -> Option<Ref>,
        out: &mut super::pages::Out,
    ) {
        for (r, e) in links {
            let Some(rect) = e.rect else { continue };
            let mut d = match e.obj.and_then(|o| self.base.get(o).ok()) {
                Some(Obj::Dict(d)) => d,
                _ => {
                    let mut d = Dict::default();
                    d.set(b"Type", Obj::name("Annot"));
                    d.set(b"Subtype", Obj::name("Link"));
                    d.set(b"Border", Obj::Array(vec![Obj::Int(0), Obj::Int(0), Obj::Int(0)]));
                    d
                }
            };
            d.set(b"Rect", Obj::Array(rect.iter().map(|v| Obj::Real(*v as f64)).collect()));
            d.set(b"P", Obj::Ref(page));
            if let Some(t) = &e.target {
                set_target(&mut d, t, page_ref);
            }
            out.objects.push((*r, Obj::Dict(d)));
        }
    }
}

/// A bookmark or link title for writing.
pub(super) fn title(s: &str) -> Obj {
    encode_text(s)
}

/// A title read from a file.
pub(super) fn title_of(o: &Obj) -> String {
    match o {
        Obj::Str(b) => decode_text(b),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::pages::tests::{pages_pdf, temp};

    #[test]
    fn links_are_added_changed_and_deleted() {
        let path = temp("link-edits.pdf", &pages_pdf(3));
        let mut s = crate::Session::open(&path).unwrap();
        let before = s.page_links(0).unwrap();
        // A web link and a link to page 3, near its top.
        let web = s
            .set_link(
                0,
                None,
                LinkChange {
                    rect: Some([10.0, 10.0, 60.0, 30.0]),
                    target: Some(Target::Uri { uri: "https://example.com/a".into() }),
                    delete: false,
                },
            )
            .unwrap();
        let to3 = s
            .set_link(
                0,
                None,
                LinkChange {
                    rect: Some([10.0, 40.0, 60.0, 60.0]),
                    target: Some(Target::Page { page: 2, top: Some(80.0) }),
                    delete: false,
                },
            )
            .unwrap();
        assert!(s.set_link(0, None, LinkChange { rect: Some([0.0, 0.0, 5.0, 5.0]), ..Default::default() }).is_err());
        assert!(
            s.set_link(
                0,
                None,
                LinkChange {
                    rect: Some([0.0, 0.0, 5.0, 5.0]),
                    target: Some(Target::Uri { uri: "javascript:alert(1)".into() }),
                    delete: false
                }
            )
            .is_err(),
            "only web addresses"
        );
        s.set_link(0, Some(&web), LinkChange { rect: Some([20.0, 10.0, 70.0, 30.0]), ..Default::default() }).unwrap();
        let now = s.page_links(0).unwrap();
        assert_eq!(now.len(), before.len() + 2);
        assert!(now.iter().any(|l| l.id == web && l.rect == [20.0, 10.0, 70.0, 30.0]));
        assert!(now.iter().any(|l| l.id == to3 && l.target == Target::Page { page: 2, top: Some(80.0) }));

        // Saved, read back by a fresh session.
        let out = path.with_file_name("links-saved.pdf");
        s.save(&out).unwrap();
        let t = crate::Session::open(&out).unwrap();
        let back = t.page_links(0).unwrap();
        assert!(
            back.iter().any(|l| l.target == Target::Uri { uri: "https://example.com/a".into() }
                && l.rect == [20.0, 10.0, 70.0, 30.0])
        );
        assert!(back.iter().any(|l| l.target == Target::Page { page: 2, top: Some(80.0) }), "{back:?}");

        // Delete one (of the file's links now), and undo.
        let mut t = t;
        let id = back.iter().find(|l| matches!(l.target, Target::Uri { .. })).unwrap().id.clone();
        t.set_link(0, Some(&id), LinkChange { delete: true, ..Default::default() }).unwrap();
        assert_eq!(t.page_links(0).unwrap().len(), back.len() - 1);
        t.undo().unwrap();
        assert_eq!(t.page_links(0).unwrap().len(), back.len());
    }
}
