//! Editing bookmarks (M7): added, renamed, given another page, moved
//! (up, down, in and out of other bookmarks) and deleted.
//!
//! Until the first change the file's outline stays as it is. The first
//! change reads it into a tree (`Bookmark`), and from then on the session
//! keeps one tree per change (for undo) and writes the current one as a
//! fresh /Outlines. Targets the session cannot express (a script, another
//! file) are kept: the bookmark's action is copied from the file.
//! Bookmarks are known to the interface by their path ("0.2.1"), which is
//! also how PDFium lists them.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::links::{Target, read_target, set_target, title, title_of};
use super::pages::{Out, PageSlot};
use super::{Command, EditError, Session};
use crate::pdf::{Dict, Obj, Ref};

/// A bookmark and the ones under it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    pub title: String,
    /// Pages by key; None goes nowhere.
    pub target: Option<Target>,
    /// The file's bookmark this one was read from (its action is kept for
    /// `Target::Other`).
    #[serde(default)]
    pub orig: Option<Ref>,
    /// Shown with its children open.
    #[serde(default)]
    pub open: bool,
    #[serde(default)]
    pub children: Vec<Bookmark>,
}

/// A change to the bookmarks. Paths are indexes from the top level down.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum BookmarkOp {
    /// A new bookmark at `at` (where it will be), to page index `page`.
    Add {
        at: Vec<usize>,
        title: String,
        page: u32,
        top: Option<f32>,
    },
    Rename {
        path: Vec<usize>,
        title: String,
    },
    /// Goes to page index `page` instead.
    Retarget {
        path: Vec<usize>,
        page: u32,
        top: Option<f32>,
    },
    /// With the bookmarks under it.
    Delete {
        path: Vec<usize>,
    },
    /// Taken out, then put in at `to` (a path in the tree without it).
    Move {
        path: Vec<usize>,
        to: Vec<usize>,
    },
}

/// Most bookmarks read or written, against hostile files.
const MAX_ITEMS: usize = 20_000;
const MAX_DEPTH: usize = 32;

/// The list a path's last index is in, and that index.
fn parent_mut<'a>(tree: &'a mut Vec<Bookmark>, path: &[usize]) -> Option<(&'a mut Vec<Bookmark>, usize)> {
    let (&last, up) = path.split_last()?;
    let mut list = tree;
    for &k in up {
        list = &mut list.get_mut(k)?.children;
    }
    Some((list, last))
}

fn node_mut<'a>(tree: &'a mut Vec<Bookmark>, path: &[usize]) -> Option<&'a mut Bookmark> {
    let (list, k) = parent_mut(tree, path)?;
    list.get_mut(k)
}

/// Applies `op` to `tree`.
fn apply(tree: &mut Vec<Bookmark>, op: BookmarkOp, key_of: &dyn Fn(u32) -> Option<u32>) -> Result<(), EditError> {
    let missing = || EditError::Pages("that bookmark is not there".into());
    let page = |p: u32| key_of(p).ok_or_else(|| EditError::Pages(format!("there is no page {}", p + 1)));
    match op {
        BookmarkOp::Add { at, title, page: p, top } => {
            let (list, k) = parent_mut(tree, &at).ok_or_else(missing)?;
            if k > list.len() {
                return Err(missing());
            }
            let target = Some(Target::Page { page: page(p)?, top });
            list.insert(
                k,
                Bookmark { title: title.trim().to_string(), target, orig: None, open: false, children: vec![] },
            );
        }
        BookmarkOp::Rename { path, title } => {
            node_mut(tree, &path).ok_or_else(missing)?.title = title.trim().to_string()
        }
        BookmarkOp::Retarget { path, page: p, top } => {
            let target = Some(Target::Page { page: page(p)?, top });
            node_mut(tree, &path).ok_or_else(missing)?.target = target;
        }
        BookmarkOp::Delete { path } => {
            let (list, k) = parent_mut(tree, &path).ok_or_else(missing)?;
            if k >= list.len() {
                return Err(missing());
            }
            list.remove(k);
        }
        BookmarkOp::Move { path, to } => {
            if to.len() > path.len() && to.starts_with(&path) {
                return Err(EditError::Pages("a bookmark cannot go under itself".into()));
            }
            let (list, k) = parent_mut(tree, &path).ok_or_else(missing)?;
            if k >= list.len() {
                return Err(missing());
            }
            let b = list.remove(k);
            let Some((list, k)) = parent_mut(tree, &to).filter(|(l, k)| *k <= l.len()) else {
                return Err(missing());
            };
            list.insert(k, b);
        }
    }
    Ok(())
}

impl Session {
    /// The bookmarks as the session has them: its own tree after a change,
    /// else the file's, read (pages as keys).
    fn bookmark_tree(&self) -> Vec<Bookmark> {
        if let Some(at) = self.outline_at {
            return self.outlines.get(at).map(|t| t.as_ref().clone()).unwrap_or_default();
        }
        self.read_outline()
    }

    /// The file's outline as a tree.
    fn read_outline(&self) -> Vec<Bookmark> {
        let f = &self.base;
        let Some(first) = f
            .trailer
            .get(b"Root")
            .and_then(|r| f.resolve(r).ok())
            .and_then(|c| c.as_dict().and_then(|d| d.get(b"Outlines")).cloned())
            .and_then(|o| f.resolve(&o).ok())
            .and_then(|o| o.as_dict().and_then(|d| d.get(b"First")).and_then(Obj::as_ref))
        else {
            return Vec::new();
        };
        let pages: HashMap<Ref, u32> = f.pages().unwrap_or_default().into_iter().zip(0..).collect();
        let mut seen = HashSet::new();
        let mut budget = MAX_ITEMS;
        self.read_level(first, 0, &pages, &mut seen, &mut budget)
    }

    fn read_level(
        &self,
        first: Ref,
        depth: usize,
        pages: &HashMap<Ref, u32>,
        seen: &mut HashSet<Ref>,
        budget: &mut usize,
    ) -> Vec<Bookmark> {
        let f = &self.base;
        let mut out = Vec::new();
        let mut next = Some(first);
        while let Some(r) = next {
            if *budget == 0 || !seen.insert(r) {
                break;
            }
            *budget -= 1;
            let Ok(Obj::Dict(d)) = f.get(r) else { break };
            next = d.get(b"Next").and_then(Obj::as_ref);
            let target = match read_target(f, &d) {
                Some((Some(uri), _, _)) => Some(Target::Uri { uri }),
                // Base page i has key i while it is in the document.
                Some((None, Some((p, top)), _)) => pages
                    .get(&p)
                    .filter(|i| self.order().iter().any(|s| s.key == **i))
                    .map(|&i| Target::Page { page: i, top }),
                Some((None, None, what)) if !what.is_empty() => Some(Target::Other { what }),
                _ => None,
            };
            let children = match d.get(b"First").and_then(Obj::as_ref) {
                Some(c) if depth < MAX_DEPTH => self.read_level(c, depth + 1, pages, seen, budget),
                _ => Vec::new(),
            };
            let open = d.get(b"Count").and_then(Obj::as_int).is_some_and(|c| c > 0);
            let title =
                d.get(b"Title").map(|t| f.resolve(t).map(|t| title_of(&t)).unwrap_or_default()).unwrap_or_default();
            out.push(Bookmark { title, target, orig: Some(r), open, children });
        }
        out
    }

    /// Changes the bookmarks (one undo step).
    pub fn edit_bookmarks(&mut self, op: BookmarkOp) -> Result<(), EditError> {
        let mut tree = self.bookmark_tree();
        let order = self.order().to_vec();
        apply(&mut tree, op, &|i| order.get(i as usize).map(|s: &PageSlot| s.key))?;
        let from = self.outline_at;
        self.outlines.push(Arc::new(tree));
        self.outline_at = Some(self.outlines.len() - 1);
        self.push(Command::Outline { from, to: self.outline_at });
        if let Err(e) = self.rebuild() {
            self.undo.pop();
            self.outline_at = from;
            self.outlines.pop();
            return Err(e.into());
        }
        Ok(())
    }

    /// Writes the session's bookmarks, when it has its own, as a fresh
    /// outline; returns its root object for the catalog.
    pub(super) fn write_outline(&self, page_refs: &HashMap<u32, Ref>, out: &mut Out) -> Option<Ref> {
        let tree = self.outlines.get(self.outline_at?)?;
        let root = out.reserve();
        let page_ref = |k: u32| page_refs.get(&k).copied();
        let mut budget = MAX_ITEMS;
        let (first, last, count) = self.write_level(tree, root, 0, &page_ref, out, &mut budget);
        let mut d = Dict::default();
        d.set(b"Type", Obj::name("Outlines"));
        if let (Some(a), Some(b)) = (first, last) {
            d.set(b"First", Obj::Ref(a));
            d.set(b"Last", Obj::Ref(b));
            d.set(b"Count", Obj::Int(count as i64));
        }
        out.objects.push((root, Obj::Dict(d)));
        Some(root)
    }

    /// Writes one level; returns its first and last objects and how many
    /// bookmarks show when it is open.
    fn write_level(
        &self,
        items: &[Bookmark],
        parent: Ref,
        depth: usize,
        page_ref: &dyn Fn(u32) -> Option<Ref>,
        out: &mut Out,
        budget: &mut usize,
    ) -> (Option<Ref>, Option<Ref>, usize) {
        let items = &items[..items.len().min(*budget)];
        *budget -= items.len();
        let refs: Vec<Ref> = items.iter().map(|_| out.reserve()).collect();
        let mut visible = items.len();
        for (k, b) in items.iter().enumerate() {
            let mut d = Dict::default();
            d.set(b"Title", title(&b.title));
            d.set(b"Parent", Obj::Ref(parent));
            if k > 0 {
                d.set(b"Prev", Obj::Ref(refs[k - 1]));
            }
            if let Some(n) = refs.get(k + 1) {
                d.set(b"Next", Obj::Ref(*n));
            }
            match &b.target {
                Some(Target::Other { .. }) => {
                    if let Some(Obj::Dict(o)) = b.orig.and_then(|r| self.base.get(r).ok()) {
                        for key in [&b"A"[..], b"Dest"] {
                            if let Some(v) = o.get(key) {
                                d.set(key, v.clone());
                            }
                        }
                    }
                }
                Some(t) => set_target(&mut d, t, page_ref),
                None => {}
            }
            if !b.children.is_empty() && depth < MAX_DEPTH {
                let (first, last, count) = self.write_level(&b.children, refs[k], depth + 1, page_ref, out, budget);
                if let (Some(a), Some(z)) = (first, last) {
                    d.set(b"First", Obj::Ref(a));
                    d.set(b"Last", Obj::Ref(z));
                    d.set(b"Count", Obj::Int(if b.open { count as i64 } else { -(count as i64) }));
                    if b.open {
                        visible += count;
                    }
                }
            }
            out.objects.push((refs[k], Obj::Dict(d)));
        }
        (refs.first().copied(), refs.last().copied(), visible)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::pages::tests::{pages_pdf, temp};

    fn titles(t: &[Bookmark]) -> String {
        t.iter()
            .map(
                |b| {
                    if b.children.is_empty() {
                        b.title.clone()
                    } else {
                        format!("{}({})", b.title, titles(&b.children))
                    }
                },
            )
            .collect::<Vec<_>>()
            .join(",")
    }

    #[test]
    fn bookmarks_are_added_moved_renamed_and_deleted() {
        let path = temp("bookmarks.pdf", &pages_pdf(4));
        let mut s = crate::Session::open(&path).unwrap();
        let before = s.bookmark_tree();
        assert_eq!(before.len(), 4, "one per page: {}", titles(&before));
        let t0 = before[0].title.clone();
        s.edit_bookmarks(BookmarkOp::Add { at: vec![1], title: " New ".into(), page: 2, top: Some(50.0) }).unwrap();
        s.edit_bookmarks(BookmarkOp::Move { path: vec![2], to: vec![1, 0] }).unwrap();
        s.edit_bookmarks(BookmarkOp::Rename { path: vec![0], title: "First".into() }).unwrap();
        s.edit_bookmarks(BookmarkOp::Delete { path: vec![3] }).unwrap();
        assert!(s.edit_bookmarks(BookmarkOp::Move { path: vec![1], to: vec![1, 0] }).is_err(), "not under itself");
        let tree = s.bookmark_tree();
        assert_eq!(tree.len(), 3);
        assert_eq!(tree[0].title, "First");
        assert_eq!(tree[1].title, "New");
        assert_eq!(tree[1].children.len(), 1);
        assert_eq!(tree[1].target, Some(Target::Page { page: 2, top: Some(50.0) }));

        // Saved and read back.
        let out = path.with_file_name("bookmarks-saved.pdf");
        s.save(&out).unwrap();
        let t = crate::Session::open(&out).unwrap();
        let back = t.bookmark_tree();
        assert_eq!(titles(&back), titles(&tree));
        assert_eq!(back[1].target, Some(Target::Page { page: 2, top: Some(50.0) }));
        // Undo all four: the file's own again (the saved file is the base now).
        for _ in 0..4 {
            s.undo().unwrap();
        }
        assert!(s.outline_at.is_none());
        assert_eq!(titles(&s.bookmark_tree()), titles(&tree));

        // Before saving, undo brings back the original.
        let mut u = crate::Session::open(&path).unwrap();
        u.edit_bookmarks(BookmarkOp::Delete { path: vec![0] }).unwrap();
        assert_ne!(u.bookmark_tree()[0].title, t0);
        u.undo().unwrap();
        assert_eq!(u.bookmark_tree()[0].title, t0);
    }
}
