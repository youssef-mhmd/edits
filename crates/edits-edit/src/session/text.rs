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
use crate::content::layout::{Align, GlyphRef, Layout, layout};
use crate::content::{Element, PageContent, StreamId, page_content, rewrite::rewrite_page};
use crate::pdf::{Dict, Obj, Ref};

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
}

/// A line of a paragraph as the file has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrigLine {
    pub text: String,
    pub baseline: f32,
    /// Its glyphs: content stream, operator, glyph in the operator.
    pub glyphs: Vec<[u32; 3]>,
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
    pub edited: bool,
}

/// A block of set text: layout, left, top, width, colour (as `edits_text::Blocks`).
type Block = (edits_text::Layout, f32, f32, f32, [f32; 3]);
type BlockRef<'a> = (&'a edits_text::Layout, f32, f32, f32, [f32; 3]);

/// The resource-name prefix of fonts for edited text.
const FONT_RES: &str = "EditsE";

fn key(c: &PageContent, g: &GlyphRef) -> Option<[u32; 3]> {
    let Element::Text(run) = c.elements.get(g.el)? else { return None };
    let StreamId::Page(s) = run.src.stream else { return None };
    Some([s as u32, run.src.ops.start as u32, g.g as u32])
}

fn align_name(a: Align) -> &'static str {
    match a {
        Align::Left => "left",
        Align::Right => "right",
        Align::Center => "center",
        Align::Justify => "justify",
    }
}

/// The installed family for a PDF font name ("TimesNewRomanPS-BoldMT",
/// "Calibri,Bold", "CMR10"), and whether it is the same family.
pub(super) fn family_for(pdf_name: &str) -> (String, bool) {
    let faces = super::items::system_fonts();
    let base = pdf_name.split(['-', ',', '+']).next().unwrap_or(pdf_name);
    let squash = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    let mut want = squash(base);
    for suffix in ["psmt", "mt", "ps"] {
        if want.len() > suffix.len() + 2 && want.ends_with(suffix) {
            want.truncate(want.len() - suffix.len());
        }
    }
    if let Some(f) = faces.iter().find(|f| squash(&f.family) == want) {
        return (f.family.clone(), true);
    }
    // Known equivalents, then serif or sans by the name.
    let alias = match want.as_str() {
        "helvetica" | "arial" | "liberationsans" | "nimbussans" | "nimbussanl" => Some("Arial"),
        "times" | "timesroman" | "liberationserif" | "nimbusroman" | "nimbusromno9l" => Some("Times New Roman"),
        "courier" | "liberationmono" | "nimbusmono" => Some("Courier New"),
        _ => None,
    };
    if let Some(a) = alias {
        return (a.to_string(), true);
    }
    let serif =
        ["times", "roman", "serif", "cm", "lm", "georgia", "garamond", "minion", "book", "cambria", "nimbusrom"]
            .iter()
            .any(|k| want.starts_with(k) || want.contains("serif") && !want.contains("sans"));
    let mono = want.contains("mono") || want.contains("courier") || want.starts_with("cmtt");
    let fallback = if mono {
        "Courier New"
    } else if serif {
        "Times New Roman"
    } else {
        "Arial"
    };
    (fallback.to_string(), false)
}

/// A paragraph's lines as one text: a word broken with a hyphen at a
/// line's end ("no-" then "tations") is one word again.
fn join_lines<'a>(lines: impl Iterator<Item = &'a str>) -> String {
    let mut text = String::new();
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let broken = text.ends_with('-')
            && text.chars().rev().nth(1).is_some_and(char::is_alphabetic)
            && line.chars().next().is_some_and(char::is_lowercase);
        if broken {
            text.pop();
        } else if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(line);
    }
    text
}

/// The page's paragraphs with their style, lines and whether they can be edited.
fn read_paragraphs(c: &PageContent, lay: &Layout) -> Vec<(Paragraph, Vec<OrigLine>)> {
    let mut out = Vec::new();
    for p in &lay.paragraphs {
        let lines: Vec<&crate::content::layout::Line> = p.lines.iter().map(|&i| &lay.lines[i]).collect();
        let first = lines[0];
        let refs: Vec<GlyphRef> = lines.iter().flat_map(|l| l.glyphs.iter().copied()).collect();
        let keys: Vec<[u32; 3]> = refs.iter().filter_map(|g| key(c, g)).collect();
        let Some(id) = first.glyphs.first().and_then(|g| key(c, g)) else { continue };
        let id = format!("{}.{}.{}", id[0], id[1], id[2]);
        let refused = if keys.len() != refs.len() {
            Some("form")
        } else if first.invisible {
            Some("invisible")
        } else if first.rtl {
            Some("rtl")
        } else if (first.dir[0] - 1.0).abs() > 1e-3 {
            Some("turned")
        } else if lines.iter().any(|l| l.text.contains('\u{FFFD}')) {
            Some("unknown")
        } else {
            None
        }
        .map(String::from);
        // The font most of the paragraph is in, and its colour.
        let mut counts: HashMap<(String, bool, bool), (usize, [f32; 3])> = HashMap::new();
        for g in &refs {
            if let Some(Element::Text(run)) = c.elements.get(g.el) {
                let e = counts.entry((run.font.name.clone(), run.font.bold, run.font.italic)).or_insert((0, run.fill));
                e.0 += 1;
            }
        }
        let ((pdf_font, bold, italic), (_, color)) =
            counts.into_iter().max_by_key(|(_, (n, _))| *n).unwrap_or(((String::new(), false, false), (0, [0.0; 3])));
        let (family, same) = family_for(&pdf_font);
        let substitute = (!same).then(|| family.clone());
        // Where lines start and end.
        let body = if lines.len() > 1 { &lines[1..] } else { &lines[..] };
        let x = body.iter().map(|l| l.start).fold(f32::INFINITY, f32::min);
        let right = lines.iter().map(|l| l.end).fold(f32::NEG_INFINITY, f32::max);
        let (x, width) = match p.align {
            Align::Center => {
                let centre = lines.iter().map(|l| (l.start + l.end) / 2.0).sum::<f32>() / lines.len() as f32;
                let half = lines.iter().map(|l| (l.end - l.start) / 2.0).fold(0.0, f32::max);
                (centre - half, 2.0 * half)
            }
            _ => (x.min(first.start), right - x.min(first.start)),
        };
        let indent = if p.align == Align::Center || lines.len() == 1 { 0.0 } else { first.start - x };
        let style = ParaStyle {
            x,
            indent,
            baseline: first.baseline,
            width,
            size: first.size,
            spacing: if p.spacing > 0.0 { p.spacing } else { first.size * 1.2 },
            align: align_name(p.align).to_string(),
            color,
            family,
            bold,
            italic,
            pdf_font,
        };
        let text = join_lines(lines.iter().map(|l| l.text.as_str()));
        let para = Paragraph { id, text, bbox: p.bbox, style, refused, substitute, edited: false };
        let orig = lines
            .iter()
            .map(|l| OrigLine {
                text: l.text.clone(),
                baseline: l.baseline,
                glyphs: l.glyphs.iter().filter_map(|g| key(c, g)).collect(),
            })
            .collect();
        out.push((para, orig));
    }
    out
}

impl ParaStyle {
    fn text_style(&self) -> edits_text::Style {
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
            rtl: Some(false),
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
        Ok(read_paragraphs(&c, &lay)
            .into_iter()
            .map(|(mut p, _)| {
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
            .collect())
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
                edits.push(TextEdit { id: id.to_string(), lines, text: p.text, style: p.style, orig_style: None });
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

    /// Writes the text edits of the pages in `pages` (where each page
    /// dictionary is in `out.objects`, its base page, and its edits).
    pub(super) fn draw_text_edits(&self, pages: &[(usize, u32, u32)], out: &mut Out) -> Result<(), EditError> {
        let mut texts: Vec<(usize, Vec<Block>)> = Vec::new();
        for &(at, n, k) in pages {
            let Some(edits) = self.text_lists.get(k as usize).filter(|e| !e.is_empty()) else { continue };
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
            for e in edits.iter() {
                let restyled = e.restyled();
                let style = e.style.text_style();
                let width = e.style.width.max(1.0);
                let lay = edits_text::layout_with(&e.text, &style, width);
                for (k, line) in lay.lines.iter().enumerate() {
                    let text: String = line.glyphs.iter().map(|g| g.text.as_str()).collect();
                    let same = !restyled && e.lines.get(k).is_some_and(|o| squash(&o.text) == squash(&text));
                    if same {
                        continue;
                    }
                    // One line as its own block, on the original line's
                    // baseline; restyled, every line from the first.
                    let baseline = match e.lines.get(k) {
                        _ if restyled => e.style.baseline - k as f32 * e.style.spacing,
                        Some(o) => o.baseline,
                        None => {
                            let last = e.lines.last().map_or(e.style.baseline, |o| o.baseline);
                            last - (k + 1 - e.lines.len()) as f32 * e.style.spacing
                        }
                    };
                    let one = edits_text::Layout { lines: vec![line.clone()], ..lay.clone() };
                    let top = baseline + one.first_baseline();
                    blocks.push((one, e.style.x, top, width, e.style.color));
                }
                for (k, o) in e.lines.iter().enumerate() {
                    let kept = !restyled
                        && lay.lines.get(k).is_some_and(|line| {
                            let text: String = line.glyphs.iter().map(|g| g.text.as_str()).collect();
                            squash(&o.text) == squash(&text)
                        });
                    if !kept {
                        remove.extend(o.glyphs.iter().filter_map(|k| by_key.get(k).copied()));
                    }
                }
            }
            if remove.is_empty() && blocks.is_empty() {
                continue;
            }
            let unique: BTreeSet<(usize, usize)> = remove.iter().map(|g| (g.el, g.g)).collect();
            let remove: Vec<GlyphRef> = unique.into_iter().map(|(el, g)| GlyphRef { el, g }).collect();
            let new_streams = rewrite_page(&c, &remove).map_err(EditError::Pages)?;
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
            texts.push((at, blocks));
        }
        if texts.is_empty() {
            return Ok(());
        }
        let parts: Vec<Vec<BlockRef>> =
            texts.iter().map(|(_, b)| b.iter().map(|(l, x, t, w, c)| (l, *x, *t, *w, *c)).collect()).collect();
        let refs: Vec<&edits_text::Blocks> = parts.iter().map(|p| p.as_slice()).collect();
        let (ops, fonts) = edits_text::pdf_text_fonts(&refs, FONT_RES);
        let fonts: Vec<(String, Ref)> =
            fonts.iter().map(|(name, f)| (name.clone(), font_objects(f, &mut |o| out.add(o)))).collect();
        let mut open = Dict::default();
        open.set(b"EditsOpen", Obj::Bool(true));
        let open = out.add(Obj::Stream(open, b"q\n".to_vec()));
        for ((at, _), ops) in texts.iter().zip(ops) {
            let content = format!("Q\nq\n{ops}Q\n");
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
    fn hyphenated_breaks_join() {
        assert_eq!(join_lines(["simplifying no-", "tations. The"].into_iter()), "simplifying notations. The");
        assert_eq!(
            join_lines(["the end-", "To-do list"].into_iter()),
            "the end- To-do list",
            "a capital follows: kept"
        );
        assert_eq!(
            join_lines(["costs fell -", "slightly"].into_iter()),
            "costs fell - slightly",
            "a dash, not a break"
        );
        assert_eq!(join_lines(["one", "", "two"].into_iter()), "one two");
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
    }
}
