//! Editing text that is already on a page (M7).
//!
//! A paragraph is read with the content model (`crate::content`): its
//! glyphs, where its lines start and end, its size, spacing, alignment and
//! font. Editing it keeps the new text and that style; writing the page
//! removes the paragraph's glyphs from the operators that drew them (every
//! other glyph stays exactly where it was, see `content::rewrite`) and sets
//! the new text in their place, starting on the paragraph's first baseline,
//! reflowed within its width. A line whose text is unchanged keeps its own
//! glyphs, so fixing a typo redraws only the lines the change reaches. Text does not flow on to the next paragraph or
//! page. The font is the installed font of the same family; when there is
//! none, the nearest one, and the paragraph says so.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::pages::{Out, PageSrc};
use super::{EditError, Session, deflate, font_objects};
use crate::content::layout::{GlyphRef, layout};
use crate::content::{Element, StreamId, page_content, rewrite::rewrite_page_with};
use crate::pdf::{Dict, Obj, Ref};
use crate::textedit::breaks::{OwnLine, local_lines, own_layout};
use crate::textedit::fonts::own::OwnFonts;
use crate::textedit::read::read_paragraphs;
use crate::textedit::write::{FONT_RES, own_ops};

/// How a paragraph is set, in PDF user space of its page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParaStyle {
    /// Where lines start (the first line may be indented from here).
    pub x: f32,
    pub indent: f32,
    /// The first line's baseline.
    pub baseline: f32,
    /// From `x` to the right edge of the paragraph.
    pub width: f32,
    pub size: f32,
    /// Baseline to baseline.
    pub spacing: f32,
    /// "left", "right", "center" or "justify".
    pub align: String,
    pub color: [f32; 3],
    /// The installed family the text is set in, and its style.
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    /// The font the file used.
    pub pdf_font: String,
    /// The paragraph reads right to left (its lines start at the right).
    #[serde(default)]
    pub rtl: bool,
    /// A glyph drawn in that font (content stream, operator, glyph): the
    /// text is set in the file's own font when it can draw every character.
    #[serde(default)]
    pub own: Option<[u32; 3]>,
}

/// A line of a paragraph as the file has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrigLine {
    pub text: String,
    pub baseline: f32,
    /// Its glyphs: content stream, operator, glyph in the operator.
    pub glyphs: Vec<[u32; 3]>,
    /// It ends in a forced break (`forced_breaks`).
    #[serde(default)]
    pub forced: bool,
    /// Its box (left, bottom, right, top), user space.
    #[serde(default)]
    pub bbox: [f32; 4],
}

/// A paragraph's new text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextEdit {
    /// The paragraph, as `Paragraph::id` gives it.
    pub id: String,
    /// Its lines as the file has them.
    pub lines: Vec<OrigLine>,
    pub text: String,
    pub style: ParaStyle,
    /// The style the file has, when the paragraph was given another
    /// (`style` then sets every line again).
    #[serde(default)]
    pub orig_style: Option<ParaStyle>,
    /// Recognised text on a scan: what covers the old line (every line is
    /// written again over it).
    #[serde(default)]
    pub scan: Option<super::scan::ScanCover>,
}

/// A change of a paragraph's look; fields left out stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StylePatch {
    pub family: Option<String>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub size: Option<f32>,
    pub color: Option<[f32; 3]>,
    pub align: Option<String>,
}

impl TextEdit {
    /// The paragraph is set in a style other than the file's.
    fn restyled(&self) -> bool {
        self.orig_style.as_ref().is_some_and(|o| *o != self.style)
    }
}

impl ParaStyle {
    /// This style with `patch` applied. A new size scales the line spacing
    /// with it and keeps the top of the first line where it was.
    fn patched(&self, patch: &StylePatch) -> ParaStyle {
        let mut s = self.clone();
        if let Some(f) = &patch.family
            && !f.trim().is_empty()
        {
            s.family = f.trim().to_string();
        }
        if let Some(b) = patch.bold {
            s.bold = b;
        }
        if let Some(i) = patch.italic {
            s.italic = i;
        }
        if let Some(c) = patch.color {
            s.color = c.map(|v| v.clamp(0.0, 1.0));
        }
        if let Some(a) = &patch.align
            && ["left", "right", "center", "justify"].contains(&a.as_str())
        {
            s.align = a.clone();
        }
        if let Some(size) = patch.size
            && size.is_finite()
            && (size - self.size).abs() > 1e-3
        {
            let size = size.clamp(1.0, 400.0);
            let k = size / self.size.max(0.1);
            s.baseline -= (size - self.size) * ASCENT;
            s.spacing *= k;
            s.indent *= k;
            s.size = size;
        }
        s
    }
}

/// About how far above the baseline a line's tallest letters reach, as a
/// share of the size: a new size keeps the paragraph's top in place.
const ASCENT: f32 = 0.75;

/// Text compared line by line: runs of white space as one space.
fn squash(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A paragraph as the interface shows it.
#[derive(Debug, Clone, Serialize)]
pub struct Paragraph {
    pub id: String,
    pub text: String,
    /// [x0, y0, x1, y1], user space.
    pub bbox: [f32; 4],
    pub style: ParaStyle,
    /// Why it cannot be edited ("form", "invisible", "rtl", "turned",
    /// "unknown"); None when it can.
    pub refused: Option<String>,
    /// The file's font (`style.pdf_font`) is not installed: the family the
    /// text is set in instead.
    pub substitute: Option<String>,
    /// The characters the file's own font can draw. Text made only of these
    /// (and spaces) is set in it; other text in `style.family`.
    pub own_chars: Option<String>,
    /// Parts are in another font or size; a line that changes is set in
    /// the paragraph's main style.
    pub mixed: bool,
    /// Recognised text on a scanned page: corrected by covering the line
    /// and writing it again (`Session::set_scan_text`).
    pub scan: bool,
    pub edited: bool,
}

/// A block of set text: layout, left, top, width, colour (as `edits_text::Blocks`).
type Block = (edits_text::Layout, f32, f32, f32, [f32; 3]);
type BlockRef<'a> = (&'a edits_text::Layout, f32, f32, f32, [f32; 3]);

/// A page's content edits: its dictionary in `Out::objects`, its base page,
/// its text edits and its object edits (indexes into the session's lists).
pub(super) type ContentEdits = (usize, u32, Option<u32>, Option<u32>);

impl ParaStyle {
    pub(super) fn text_style(&self) -> edits_text::Style {
        let plex = if self.bold { edits_text::DEFAULT_BOLD } else { edits_text::DEFAULT_FONT };
        let font = edits_text::system::pick(super::items::system_fonts(), &self.family, self.bold, self.italic)
            .and_then(|f| edits_text::load(&f.path, f.index).ok())
            .unwrap_or(plex);
        let size = self.size.clamp(1.0, 400.0);
        edits_text::Style {
            font,
            size,
            line_height: (self.spacing / size).clamp(0.5, 5.0),
            align: match self.align.as_str() {
                "right" => edits_text::Align::Right,
                "center" => edits_text::Align::Center,
                "justify" => edits_text::Align::Justify,
                _ => edits_text::Align::Left,
            },
            rtl: Some(self.rtl),
            indent: self.indent,
        }
    }
}

impl Session {
    fn base_page_of(&self, index: u32) -> Result<(u32, Option<u32>), EditError> {
        let slot = self
            .order()
            .get(index as usize)
            .ok_or_else(|| EditError::Pages(format!("there is no page {}", index + 1)))?;
        match slot.src {
            PageSrc::Base(n) => Ok((n, slot.text)),
            _ => Err(EditError::Pages("only pages of the file itself have text to edit".into())),
        }
    }

    /// The paragraphs on the page at `index`, with the text edited so far.
    pub fn paragraphs(&self, index: u32) -> Result<Vec<Paragraph>, EditError> {
        let (n, list) = self.base_page_of(index)?;
        let c = page_content(&self.base, n)?;
        let lay = layout(&c);
        let edits = list.and_then(|k| self.text_lists.get(k as usize)).cloned().unwrap_or_default();
        let mut fonts = OwnFonts::new(&c);
        let mut out: Vec<Paragraph> = read_paragraphs(&c, &lay)
            .into_iter()
            .map(|(mut p, _)| {
                p.own_chars = p.style.own.and_then(|k| fonts.get(&self.base, k)).map(|o| {
                    let mut v: Vec<char> = o.chars.keys().copied().collect();
                    v.sort_unstable();
                    v.into_iter().collect()
                });
                if let Some(e) = edits.iter().find(|e| e.id == p.id) {
                    if p.style.family != e.style.family {
                        p.substitute = None;
                    }
                    p.text = e.text.clone();
                    p.style = e.style.clone();
                    p.edited = true;
                }
                p
            })
            .collect();
        // Lines recognised in this session, and those already corrected.
        out.extend(self.ocr_paragraphs(index));
        for e in edits.iter().filter(|e| e.id.starts_with("ocr")) {
            let b = e.scan.as_ref().and_then(|s| s.rects.first().copied()).unwrap_or([0.0; 4]);
            out.push(Paragraph {
                id: e.id.clone(),
                text: e.text.clone(),
                bbox: b,
                style: e.style.clone(),
                refused: None,
                substitute: None,
                own_chars: None,
                mixed: false,
                scan: true,
                edited: true,
            });
        }
        Ok(out)
    }

    /// Paragraph `id` of the page at `index` as the file has it, with its lines.
    pub(super) fn paragraph_lines(
        &self,
        index: u32,
        id: &str,
    ) -> Result<Option<(Paragraph, Vec<OrigLine>)>, EditError> {
        let (n, _) = self.base_page_of(index)?;
        let c = page_content(&self.base, n)?;
        let lay = layout(&c);
        Ok(read_paragraphs(&c, &lay).into_iter().find(|(p, _)| p.id == id))
    }

    /// Gives paragraph `id` on the page at `index` new text.
    pub fn set_paragraph_text(&mut self, index: u32, id: &str, text: &str) -> Result<(), EditError> {
        self.set_paragraph(index, id, Some(text), None)
    }

    /// Gives paragraph `id` on the page at `index` new text, a new look, or
    /// both (one undo step).
    pub fn set_paragraph(
        &mut self,
        index: u32,
        id: &str,
        text: Option<&str>,
        style: Option<&StylePatch>,
    ) -> Result<(), EditError> {
        self.checked(&[index])?;
        let (n, list) = self.base_page_of(index)?;
        let mut edits: Vec<TextEdit> =
            list.and_then(|k| self.text_lists.get(k as usize)).map(|l| l.as_ref().clone()).unwrap_or_default();
        let at = match edits.iter().position(|e| e.id == id) {
            Some(at) => at,
            None => {
                let c = page_content(&self.base, n)?;
                let lay = layout(&c);
                let (p, lines) = read_paragraphs(&c, &lay)
                    .into_iter()
                    .find(|(p, _)| p.id == id)
                    .ok_or_else(|| EditError::Pages("that paragraph is not on the page".into()))?;
                if let Some(why) = p.refused {
                    return Err(EditError::Pages(format!("this paragraph cannot be edited ({why})")));
                }
                if p.scan {
                    return Err(EditError::Pages("recognised text on a scan is corrected with set_scan_text".into()));
                }
                edits.push(TextEdit {
                    id: id.to_string(),
                    lines,
                    text: p.text,
                    style: p.style,
                    orig_style: None,
                    scan: None,
                });
                edits.len() - 1
            }
        };
        let e = &mut edits[at];
        let before = e.clone();
        if let Some(text) = text {
            e.text = text.replace("\r\n", "\n");
        }
        if let Some(patch) = style {
            let restyled = e.style.patched(patch);
            if restyled != e.style {
                e.orig_style.get_or_insert_with(|| before.style.clone());
                e.style = restyled;
            }
        }
        if *e == before {
            return Ok(());
        }
        self.text_lists.push(Arc::new(edits));
        let mut order = self.order().to_vec();
        order[index as usize].text = Some(self.text_lists.len() as u32 - 1);
        self.set_order(order)?;
        Ok(())
    }

    /// Writes the text and object edits of the pages in `pages` (where each
    /// page dictionary is in `out.objects`, its base page, its text edits and
    /// its object edits).
    pub(super) fn draw_content_edits(&self, pages: &[ContentEdits], out: &mut Out) -> Result<(), EditError> {
        use std::fmt::Write as _;
        let mut texts: Vec<(usize, Vec<Block>, String, String)> = Vec::new();
        for &(at, n, tk, ok) in pages {
            let edits = tk.and_then(|k| self.text_lists.get(k as usize)).cloned().unwrap_or_default();
            let objects = ok.and_then(|k| self.object_lists.get(k as usize)).cloned().unwrap_or_default();
            if edits.is_empty() && objects.is_empty() {
                continue;
            }
            let c = page_content(&self.base, n)?;
            // Glyph keys back to the model's glyphs.
            let mut by_key: HashMap<[u32; 3], GlyphRef> = HashMap::new();
            for (el, e) in c.elements.iter().enumerate() {
                if let Element::Text(run) = e
                    && let StreamId::Page(s) = run.src.stream
                {
                    for g in 0..run.glyphs.len() {
                        by_key.insert([s as u32, run.src.ops.start as u32, g as u32], GlyphRef { el, g });
                    }
                }
            }
            // Each edit's new lines; original lines whose text is unchanged
            // stay as they are and are not drawn again.
            let mut blocks = Vec::new();
            let mut remove = Vec::new();
            let mut own_text = String::new();
            // Rectangles covering corrected lines of a scan (drawn first).
            let mut cover = String::new();
            let mut own_fonts = OwnFonts::new(&c);
            for e in edits.iter() {
                // On a scan every line is written again, over its cover.
                let restyled = e.restyled() || e.scan.is_some();
                if let Some(sc) = &e.scan {
                    let [r, g, b] = sc.background;
                    let _ = writeln!(cover, "{r} {g} {b} rg");
                    for c in &sc.rects {
                        let _ = writeln!(cover, "{} {} {} {} re f", c[0], c[1], c[2] - c[0], c[3] - c[1]);
                    }
                }
                // The file's own font, unless another face was chosen or the
                // text has characters it cannot draw.
                let same_face = e
                    .orig_style
                    .as_ref()
                    .is_none_or(|o| o.family == e.style.family && o.bold == e.style.bold && o.italic == e.style.italic);
                let own = e
                    .style
                    .own
                    // Right to left, letters join by shaping: a file's subset
                    // has no shaping rules, and its map often names one letter
                    // for all its forms. The installed font is used.
                    .filter(|_| same_face && !e.style.rtl && e.scan.is_none())
                    .and_then(|k| own_fonts.get(&self.base, k))
                    .filter(|o| o.sets(&e.text));
                let width = e.style.width.max(1.0);
                // A change inside one line keeps the file's line breaks (and
                // so every other line), when that line still fits.
                let fixed = if restyled { None } else { local_lines(e) };
                let installed = |fixed: Option<&[String]>| {
                    let style = e.style.text_style();
                    if let Some(fx) = fixed {
                        let mut lay = edits_text::layout_with(&fx.join("\n"), &style, width);
                        if lay.lines.len() == fx.len() {
                            for (k, line) in lay.lines.iter_mut().enumerate() {
                                line.first = k == 0 || e.lines.get(k - 1).is_some_and(|o| o.forced);
                                line.last = k + 1 == fx.len() || e.lines.get(k).is_some_and(|o| o.forced);
                            }
                            return lay;
                        }
                    }
                    edits_text::layout_with(&e.text, &style, width)
                };
                let (own_lines, lay) = match &own {
                    Some(o) => {
                        match fixed.as_deref().and_then(|fx| own_layout(&e.text, &e.style, o, &e.lines, Some(fx))) {
                            Some(lines) => (lines, None),
                            None => (own_layout(&e.text, &e.style, o, &e.lines, None).unwrap_or_default(), None),
                        }
                    }
                    None => (Vec::new(), Some(installed(fixed.as_deref()))),
                };
                let texts: Vec<String> = match &lay {
                    // In reading order (glyphs are in visual order).
                    Some(lay) => lay
                        .lines
                        .iter()
                        .map(|l| {
                            let units: Vec<String> =
                                l.glyphs.iter().filter(|g| !g.text.is_empty()).map(|g| g.text.clone()).collect();
                            crate::content::layout::reading_order(&units)
                        })
                        .collect(),
                    None => own_lines.iter().map(|l| l.text.clone()).collect(),
                };
                let kept = |k: usize| {
                    !restyled && e.lines.get(k).zip(texts.get(k)).is_some_and(|(o, t)| squash(&o.text) == squash(t))
                };
                // Each changed line on the original line's baseline; with a
                // new size, every line from the first.
                let resized =
                    e.scan.is_some() || e.orig_style.as_ref().is_some_and(|o| (o.size - e.style.size).abs() > 1e-3);
                let baseline = |k: usize| match e.lines.get(k) {
                    _ if resized => e.style.baseline - k as f32 * e.style.spacing,
                    Some(o) => o.baseline,
                    None => {
                        let last = e.lines.last().map_or(e.style.baseline, |o| o.baseline);
                        last - (k + 1 - e.lines.len()) as f32 * e.style.spacing
                    }
                };
                let changed: Vec<usize> = (0..texts.len()).filter(|&k| !kept(k)).collect();
                match (&own, &lay) {
                    (Some(o), _) => {
                        let set: Vec<(&OwnLine, f32)> = changed.iter().map(|&k| (&own_lines[k], baseline(k))).collect();
                        if !set.is_empty() {
                            own_text.push_str(&own_ops(&set, o, &e.style));
                        }
                    }
                    (None, Some(lay)) => {
                        for &k in &changed {
                            let one = edits_text::Layout { lines: vec![lay.lines[k].clone()], ..lay.clone() };
                            let top = baseline(k) + one.first_baseline();
                            blocks.push((one, e.style.x, top, width, e.style.color));
                        }
                    }
                    _ => {}
                }
                for (k, o) in e.lines.iter().enumerate() {
                    if !kept(k) {
                        remove.extend(o.glyphs.iter().filter_map(|k| by_key.get(k).copied()));
                    }
                }
            }
            let (splices, pictures) = self.object_splices(&c, &objects);
            if remove.is_empty() && blocks.is_empty() && own_text.is_empty() && splices.is_empty() && cover.is_empty() {
                continue;
            }
            let unique: BTreeSet<(usize, usize)> = remove.iter().map(|g| (g.el, g.g)).collect();
            let remove: Vec<GlyphRef> = unique.into_iter().map(|(el, g)| GlyphRef { el, g }).collect();
            let new_streams = rewrite_page_with(&c, &remove, &splices).map_err(EditError::Pages)?;
            let mut replaced: HashMap<Ref, Ref> = HashMap::new();
            for (s, bytes) in new_streams {
                let Some(Some(old)) = c.streams.get(s) else { continue };
                let mut sd = Dict::default();
                sd.set(b"Filter", Obj::name("FlateDecode"));
                replaced.insert(*old, out.add(Obj::Stream(sd, deflate(&bytes))));
            }
            let Obj::Dict(dict) = &mut out.objects[at].1 else { continue };
            let mut contents: Vec<Obj> = match dict.get(b"Contents") {
                Some(Obj::Array(a)) => a.clone(),
                Some(c @ Obj::Ref(_)) => vec![c.clone()],
                _ => Vec::new(),
            };
            for o in &mut contents {
                if let Some(r) = o.as_ref()
                    && let Some(new) = replaced.get(&r)
                {
                    *o = Obj::Ref(*new);
                }
            }
            dict.set(b"Contents", Obj::Array(contents));
            if !pictures.is_empty() {
                let refs: Vec<(String, Ref)> = pictures
                    .iter()
                    .filter_map(|(name, n)| {
                        let img = self.images.get(*n as usize)?;
                        Some((name.clone(), super::image_objects(img, &mut |o| out.add(o))))
                    })
                    .collect();
                let Obj::Dict(dict) = &mut out.objects[at].1 else { continue };
                let mut res = dict.get(b"Resources").and_then(Obj::as_dict).cloned().unwrap_or_default();
                let mut xd = match res.get(b"XObject") {
                    Some(Obj::Dict(d)) => d.clone(),
                    Some(o) => self.base.resolve(o).ok().and_then(|o| o.as_dict().cloned()).unwrap_or_default(),
                    None => Dict::default(),
                };
                for (name, r) in refs {
                    xd.set(name.as_bytes(), Obj::Ref(r));
                }
                res.set(b"XObject", Obj::Dict(xd));
                dict.set(b"Resources", Obj::Dict(res));
            }
            if !blocks.is_empty() || !own_text.is_empty() || !cover.is_empty() {
                // The covers go first, in their own q/Q, under the text.
                if !cover.is_empty() {
                    cover = format!("q\n{cover}Q\n");
                }
                texts.push((at, blocks, own_text, cover));
            }
        }
        if texts.is_empty() {
            return Ok(());
        }
        let parts: Vec<Vec<BlockRef>> =
            texts.iter().map(|(_, b, _, _)| b.iter().map(|(l, x, t, w, c)| (l, *x, *t, *w, *c)).collect()).collect();
        let refs: Vec<&edits_text::Blocks> = parts.iter().map(|p| p.as_slice()).collect();
        let (ops, fonts) = edits_text::pdf_text_fonts(&refs, FONT_RES);
        let fonts: Vec<(String, Ref)> =
            fonts.iter().map(|(name, f)| (name.clone(), font_objects(f, &mut |o| out.add(o)))).collect();
        let mut open = Dict::default();
        open.set(b"EditsOpen", Obj::Bool(true));
        let open = out.add(Obj::Stream(open, b"q\n".to_vec()));
        for ((at, _, own, cover), ops) in texts.iter().zip(ops) {
            let content = format!("Q\nq\n{cover}{ops}{own}Q\n");
            let mut sd = Dict::default();
            sd.set(b"EditsText", Obj::Bool(true));
            sd.set(b"Filter", Obj::name("FlateDecode"));
            let stream = out.add(Obj::Stream(sd, deflate(content.as_bytes())));
            let Obj::Dict(dict) = &mut out.objects[*at].1 else { continue };
            let mut contents = vec![Obj::Ref(open)];
            if let Some(Obj::Array(a)) = dict.get(b"Contents") {
                contents.extend(a.iter().cloned());
            }
            contents.push(Obj::Ref(stream));
            dict.set(b"Contents", Obj::Array(contents));
            let mut res = dict.get(b"Resources").and_then(Obj::as_dict).cloned().unwrap_or_default();
            let mut fd = res.get(b"Font").and_then(Obj::as_dict).cloned().unwrap_or_default();
            for (name, r) in &fonts {
                fd.set(name.as_bytes(), Obj::Ref(*r));
            }
            res.set(b"Font", Obj::Dict(fd));
            dict.set(b"Resources", Obj::Dict(res));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::tests::{HELV, pdf_with};
    use crate::pdf::{FileSource, PdfFile};
    use crate::session::pages::tests::temp;
    use crate::textedit::fonts::installed::{ARABIC_CLASSES, arabic_family, family_for};
    use crate::textedit::read::join_lines;

    fn glyphs_of(path: &std::path::Path) -> Vec<(String, f32, f32)> {
        let f = PdfFile::open(FileSource::open(path).unwrap()).unwrap();
        let c = page_content(&f, 0).unwrap();
        c.runs().flat_map(|r| r.glyphs.iter().map(|g| (g.text.clone(), g.x, g.y))).collect()
    }

    #[test]
    fn a_paragraph_gets_new_text_and_the_rest_stays() {
        // Two paragraphs: a justified one of three lines and a heading below.
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog and runs away from) Tj T* (the farm.) Tj ET \
            BT /F1 14 Tf 72 640 Td (Heading below) Tj ET";
        let path = temp("text-edit.pdf", &pdf_with(src, HELV));
        let before = glyphs_of(&path);
        let mut s = crate::Session::open(&path).unwrap();
        let paras = s.paragraphs(0).unwrap();
        assert_eq!(paras.len(), 2, "{:?}", paras.iter().map(|p| &p.text).collect::<Vec<_>>());
        let p = paras.iter().find(|p| p.text.starts_with("The quick")).unwrap();
        assert!(p.refused.is_none());
        assert_eq!(p.style.baseline, 700.0);
        assert_eq!(p.style.x, 72.0);
        assert_eq!(p.style.spacing, 12.0);
        assert_eq!(p.style.family, "Arial", "Helvetica is set in Arial");
        s.set_paragraph_text(0, &p.id.clone(), "The quick red fox jumps over the lazy dog.").unwrap();
        let shown = s.paragraphs(0).unwrap();
        assert!(shown.iter().any(|q| q.edited && q.text == "The quick red fox jumps over the lazy dog."));
        let out = path.with_file_name("text-edit-saved.pdf");
        s.save(&out).unwrap();

        let after = glyphs_of(&out);
        let text: String = after.iter().map(|g| g.0.as_str()).collect();
        assert!(text.contains("red fox"), "{text}");
        assert!(!text.contains("brown"), "the old words are gone: {text}");
        // The heading's glyphs are exactly where they were.
        let heading = |gs: &[(String, f32, f32)]| gs.iter().filter(|g| g.2 == 640.0).cloned().collect::<Vec<_>>();
        assert_eq!(heading(&before), heading(&after));
        // The new text starts on the old first baseline at the old start.
        let first = after.iter().find(|g| g.0 == "T" && g.2 > 650.0).unwrap();
        assert!((first.1 - 72.0).abs() < 0.01 && (first.2 - 700.0).abs() < 0.01, "{first:?}");

        // Undo brings the old text back.
        s.undo().unwrap();
        assert!(s.paragraphs(0).unwrap().iter().all(|q| !q.edited));
    }

    /// The fonts the page's text is drawn in, by resource name.
    fn fonts_of(path: &std::path::Path) -> Vec<(String, String)> {
        let f = PdfFile::open(FileSource::open(path).unwrap()).unwrap();
        let c = page_content(&f, 0).unwrap();
        c.runs()
            .map(|r| {
                (String::from_utf8_lossy(&r.font_key).into_owned(), r.glyphs.iter().map(|g| g.text.as_str()).collect())
            })
            .collect()
    }

    #[test]
    fn the_files_own_font_when_it_has_the_characters() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog.) Tj ET";
        let path = temp("text-own.pdf", &pdf_with(src, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().remove(0);
        let own = p.own_chars.clone().unwrap();
        assert!(own.contains('q') && own.contains('\u{e9}'), "WinAnsi text: {own}");
        s.set_paragraph_text(0, &p.id, "The quick red fox jumps over the lazy caf\u{e9} dog.").unwrap();
        let out = path.with_file_name("text-own-saved.pdf");
        s.save(&out).unwrap();
        let runs = fonts_of(&out);
        assert!(runs.iter().all(|(k, _)| k == "F1"), "set in the file's font: {runs:?}");
        let text: String = runs.iter().map(|r| r.1.as_str()).collect();
        assert!(text.contains("red") && text.contains("caf\u{e9}"), "{text}");
        let after = glyphs_of(&out);
        let first = after.iter().find(|g| g.0 == "T").unwrap();
        assert!((first.1 - 72.0).abs() < 0.01 && (first.2 - 700.0).abs() < 0.01, "{first:?}");

        // A character Helvetica's encoding does not have: the installed font.
        let mut s = crate::Session::open(&path).unwrap();
        s.set_paragraph_text(0, &p.id, "The quick fox \u{2192} the lazy dog.").unwrap();
        let out = path.with_file_name("text-own-arrow.pdf");
        s.save(&out).unwrap();
        let runs = fonts_of(&out);
        assert!(runs.iter().any(|(k, _)| k.starts_with(FONT_RES)), "{runs:?}");
    }

    #[test]
    fn a_paragraph_gets_a_new_look() {
        let src = b"BT /F1 10 Tf 12 TL 72 700 Td (The quick brown fox jumps over) Tj T* (the lazy dog.) Tj ET             BT /F1 14 Tf 72 640 Td (Heading below) Tj ET";
        let path = temp("text-style.pdf", &pdf_with(src, HELV));
        let before = glyphs_of(&path);
        let mut s = crate::Session::open(&path).unwrap();
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with("The quick")).unwrap();
        // Nothing changes: no undo step.
        s.set_paragraph(0, &p.id, None, Some(&StylePatch::default())).unwrap();
        assert!(!s.status().can_undo);
        let patch =
            StylePatch { size: Some(12.0), color: Some([1.0, 0.0, 0.0]), bold: Some(true), ..Default::default() };
        s.set_paragraph(0, &p.id, None, Some(&patch)).unwrap();
        let q = s.paragraphs(0).unwrap().into_iter().find(|q| q.id == p.id).unwrap();
        assert!(q.edited && q.style.bold && q.style.size == 12.0);
        assert!((q.style.spacing - 14.4).abs() < 1e-3, "spacing scales with the size");
        assert!((q.style.baseline - 698.5).abs() < 1e-3, "the top stays: {}", q.style.baseline);
        assert_eq!(q.text, p.text);
        let out = path.with_file_name("text-style-saved.pdf");
        s.save(&out).unwrap();
        let after = glyphs_of(&out);
        let text: String = after.iter().map(|g| g.0.as_str()).collect();
        assert!(text.contains("quick") && text.contains("lazy"), "{text}");
        // Every line of the paragraph is set again (none of its old glyphs
        // left at 700 or 688); the heading is where it was.
        assert!(!after.iter().any(|g| g.2 == 700.0 || g.2 == 688.0), "{after:?}");
        let heading = |gs: &[(String, f32, f32)]| gs.iter().filter(|g| g.2 == 640.0).cloned().collect::<Vec<_>>();
        assert_eq!(heading(&before), heading(&after));
        // Text and look together, then undo goes back one step (the saved
        // file is the base now, so its paragraphs are read again).
        let p = s.paragraphs(0).unwrap().into_iter().find(|p| p.text.starts_with("The quick")).unwrap();
        assert!(p.style.bold && !p.style.italic && (p.style.size - 12.0).abs() < 0.01, "{:?}", p.style);
        let italic = StylePatch { italic: Some(true), ..Default::default() };
        s.set_paragraph(0, &p.id, Some("The quick dog."), Some(&italic)).unwrap();
        let q = s.paragraphs(0).unwrap().into_iter().find(|q| q.id == p.id).unwrap();
        assert!(q.style.italic && q.style.bold && q.text == "The quick dog.");
        s.undo().unwrap();
        let q = s.paragraphs(0).unwrap().into_iter().find(|q| q.id == p.id).unwrap();
        assert!(!q.edited && q.text == p.text);
    }

    #[test]
    fn a_change_inside_one_line_keeps_the_lines() {
        let edit = |lines: &[&str], text: &str| {
            let lines: Vec<OrigLine> = lines
                .iter()
                .map(|t| OrigLine { text: t.to_string(), baseline: 0.0, glyphs: vec![], forced: false, bbox: [0.0; 4] })
                .collect();
            let style = ParaStyle {
                x: 0.0,
                indent: 0.0,
                baseline: 0.0,
                width: 100.0,
                size: 10.0,
                spacing: 12.0,
                align: "left".into(),
                color: [0.0; 3],
                family: String::new(),
                bold: false,
                italic: false,
                pdf_font: String::new(),
                rtl: false,
                own: None,
            };
            local_lines(&TextEdit { id: String::new(), lines, text: text.into(), style, orig_style: None, scan: None })
        };
        let lines = ["The quick brown fox", "jumps over the", "lazy dog."];
        assert_eq!(
            edit(&lines, "The quick brown fox jumps under the lazy dog."),
            Some(vec!["The quick brown fox".into(), "jumps under the".into(), "lazy dog.".into()])
        );
        assert_eq!(
            edit(&lines, "The quick brown fox jumps over the lazy cat."),
            Some(vec!["The quick brown fox".into(), "jumps over the".into(), "lazy cat.".into()])
        );
        assert_eq!(edit(&lines, "The quick brown wolf jumps over a lazy dog."), None, "two lines change");
        // A word broken with a hyphen keeps its break.
        let lines = ["simplifying no-", "tations here"];
        assert_eq!(
            edit(&lines, "simplifying notations there"),
            Some(vec!["simplifying no-".into(), "tations there".into()])
        );
    }

    #[test]
    fn hyphenated_breaks_join() {
        let join = |l: &[&str]| join_lines(l.iter().map(|t| (*t, false)));
        assert_eq!(join(&["simplifying no-", "tations. The"]), "simplifying notations. The");
        assert_eq!(join(&["the end-", "To-do list"]), "the end- To-do list", "a capital follows: kept");
        assert_eq!(join(&["costs fell -", "slightly"]), "costs fell - slightly", "a dash, not a break");
        assert_eq!(join(&["one", "", "two"]), "one two");
        assert_eq!(join_lines([("the invoice.", true), ("The new", false)].into_iter()), "the invoice.\nThe new");
    }

    #[test]
    fn fonts_by_family() {
        if !cfg!(windows) {
            return;
        }
        assert_eq!(family_for("TimesNewRomanPS-BoldMT"), ("Times New Roman".to_string(), true));
        assert_eq!(family_for("Calibri-Bold"), ("Calibri".to_string(), true));
        assert_eq!(family_for("ArialMT"), ("Arial".to_string(), true));
        assert_eq!(family_for("Helvetica"), ("Arial".to_string(), true));
        assert_eq!(family_for("CMR10"), ("Times New Roman".to_string(), false));
        assert_eq!(family_for("CMTT10"), ("Courier New".to_string(), false));
        // Arabic: the same family when installed, else one of the style.
        // Simplified Arabic comes with Office, which build machines lack.
        if super::super::items::system_fonts().iter().any(|f| f.family == "Simplified Arabic") {
            assert_eq!(arabic_family("SimplifiedArabic-Bold", true, false, "", 12.0, 0.0).0, "Simplified Arabic");
        }
        assert_eq!(arabic_family("ArabicTransparent", false, false, "", 12.0, 0.0), ("Arial".to_string(), true));
        let naskh = arabic_family("NotoNaskhArabic-Bold", true, false, "سلام عليكم", 12.0, 50.0);
        assert!(!naskh.1 && ARABIC_CLASSES[3].1.contains(&naskh.0.as_str()), "{naskh:?}");
        let kufi = arabic_family("NotoKufiArabic", false, false, "سلام عليكم", 12.0, 50.0);
        assert!(["Segoe UI", "Tahoma", "Arial"].contains(&kufi.0.as_str()), "{kufi:?}");
    }

}
