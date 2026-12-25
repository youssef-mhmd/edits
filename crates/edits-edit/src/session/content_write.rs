//! Writing a page's text and object edits: the glyphs and objects edited
//! taken out of the page's own streams, and the new text in one stream after
//! them.

use std::collections::{BTreeSet, HashMap};

use super::pages::Out;
use super::{EditError, Session, deflate, font_objects};
use crate::content::layout::GlyphRef;
use crate::content::rewrite::rewrite_page_with;
use crate::pdf::{Dict, Obj, Ref};
use crate::textedit::write::{Chunk, block_ops, font_prefix, write_text};

/// A page's content edits: its dictionary in `Out::objects`, its base page,
/// its text edits, its object edits and its splits and joins (indexes into
/// the session's lists).
pub(super) type ContentEdits = (usize, u32, Option<u32>, Option<u32>, Option<u32>);

impl Session {
    /// Writes the text and object edits of the pages in `pages` (index into
    /// `writers`, base page index, text edits, object edits, group overrides).
    pub(super) fn draw_content_edits(
        &self,
        pages: &[ContentEdits],
        writers: &mut [(Ref, super::page_writer::PageWriter)],
        out: &mut Out,
    ) -> Result<(), EditError> {
        use std::fmt::Write as _;
        let mut texts: Vec<(usize, Vec<Chunk>, String)> = Vec::new();
        for &(at, n, tk, ok, gk) in pages {
            let edits = self.text_list(tk);
            let objects = self.layers.objects.at(ok).cloned().unwrap_or_default();
            if edits.is_empty() && objects.is_empty() {
                continue;
            }
            let mut page = self.page_text_for(n, gk)?;
            let layout = self.group_layout(&page);
            // Each edit's new lines; original lines whose text is unchanged
            // stay as they are and are not drawn again.
            let mut chunks: Vec<Chunk> = Vec::new();
            let mut remove = Vec::new();
            // Rectangles covering corrected lines of a scan (drawn first).
            let mut cover = String::new();
            // The page's /ColorSpace resources: a look's paint in one of them
            // is set again as it is.
            let spaces = self.color_spaces(writers[at].1.dict());
            for e in edits.iter() {
                if e.hole {
                    // Open for typing: every line leaves the page.
                    let by_key = &page.by_key;
                    remove.extend(e.lines.iter().flat_map(|o| o.glyphs.iter().filter_map(|k| by_key.get(k).copied())));
                    continue;
                }
                if let Some(sc) = &e.scan {
                    let [r, g, b] = sc.background;
                    let _ = writeln!(cover, "{r} {g} {b} rg");
                    for c in &sc.rects {
                        let _ = writeln!(cover, "{} {} {} {} re f", c[0], c[1], c[2] - c[0], c[3] - c[1]);
                    }
                }
                let owns = page.owns_for(&self.base, &self.own_cache, e, false);
                let set = page.set(e, &owns, &layout);
                let changed: Vec<usize> = (0..set.kept.len()).filter(|&k| !set.kept[k]).collect();
                chunks.extend(block_ops(&set, &changed, &|k| spaces.iter().any(|s| s == k.as_bytes())));
                for (k, o) in e.lines.iter().enumerate() {
                    if !set.kept.get(k).copied().unwrap_or(false) {
                        remove.extend(o.glyphs.iter().filter_map(|k| page.by_key.get(k).copied()));
                    }
                }
            }
            let c = &page.content;
            let (splices, pictures) = self.object_splices(c, &objects);
            if remove.is_empty() && chunks.is_empty() && splices.is_empty() && cover.is_empty() {
                continue;
            }
            let unique: BTreeSet<(usize, usize)> = remove.iter().map(|g| (g.el, g.g)).collect();
            let remove: Vec<GlyphRef> = unique.into_iter().map(|(el, g)| GlyphRef { el, g }).collect();
            let new_streams = rewrite_page_with(c, &remove, &splices).map_err(EditError::Pages)?;
            let mut replaced: HashMap<Ref, Ref> = HashMap::new();
            for (s, bytes) in new_streams {
                let Some(Some(old)) = c.streams.get(s) else { continue };
                let mut sd = Dict::default();
                sd.set(b"Filter", Obj::name("FlateDecode"));
                replaced.insert(*old, out.add(Obj::Stream(sd, deflate(&bytes))));
            }
            let pw = &mut writers[at].1;
            pw.replace_streams(&replaced);
            if !pictures.is_empty() {
                for (name, n) in &pictures {
                    if let Some(img) = self.images.get(*n as usize) {
                        let r = super::image_objects(img, &mut |o| out.add(o));
                        pw.add_xobject(name.as_bytes(), r);
                    }
                }
            }
            if !chunks.is_empty() || !cover.is_empty() {
                // The covers go first, in their own q/Q, under the text.
                if !cover.is_empty() {
                    cover = format!("q\n{cover}Q\n");
                }
                texts.push((at, chunks, cover));
            }
        }
        if texts.is_empty() {
            return Ok(());
        }
        // Names free on every page written: a page saved with edited text
        // already has fonts of the first prefix.
        let taken: Vec<Vec<u8>> = texts.iter().flat_map(|(at, ..)| writers[*at].1.font_names()).collect();
        let prefix = font_prefix(taken.iter().map(Vec::as_slice));
        let parts: Vec<&[Chunk]> = texts.iter().map(|(_, c, _)| c.as_slice()).collect();
        let (ops, fonts) = write_text(&parts, &prefix);
        let fonts: Vec<(String, Ref)> =
            fonts.iter().map(|(name, f)| (name.clone(), font_objects(f, true, &mut |o| out.add(o)))).collect();
        for ((at, _, cover), ops) in texts.iter().zip(ops) {
            let content = format!("q\n{cover}{ops}Q\n");
            let mut sd = Dict::default();
            sd.set(b"EditsText", Obj::Bool(true));
            sd.set(b"Filter", Obj::name("FlateDecode"));
            let stream = out.add(Obj::Stream(sd, deflate(content.as_bytes())));
            let pw = &mut writers[*at].1;
            pw.append_overlay(stream);
            for (name, r) in &fonts {
                pw.add_font(name.as_bytes(), *r);
            }
        }
        Ok(())
    }

    /// The names of the /ColorSpace resources of page dictionary `page`.
    pub(super) fn color_spaces(&self, page: &Dict) -> Vec<Vec<u8>> {
        let dict = |o: &Obj| self.base.resolve(o).ok().and_then(|o| o.as_dict().cloned());
        page.get(b"Resources")
            .and_then(dict)
            .and_then(|res| res.get(b"ColorSpace").and_then(dict))
            .map(|cs| cs.0.iter().map(|(k, _)| k.clone()).collect())
            .unwrap_or_default()
    }
}
