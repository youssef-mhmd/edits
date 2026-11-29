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
use crate::content::{Element, PageContent, StreamId, page_content, rewrite::rewrite_page_with};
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

/// Installed fonts that stand in for Arabic fonts of each style, by the
/// words their names carry. The first class whose words a name has wins;
/// Naskh (the common book style) is the default.
const ARABIC_CLASSES: &[(&[&str], &[&str])] = &[
    // Nastaliq (Urdu, Persian).
    (&["nastaliq", "nastaleeq", "jameel", "urdu"], &["Urdu Typesetting"]),
    // Calligraphic: Ruqaa, Diwani, Thuluth.
    (
        &["ruqaa", "ruqa", "diwani", "thuluth", "thulth", "reem", "aldhabi", "andalus", "mohanad"],
        &["Aldhabi", "Andalus", "Arabic Typesetting"],
    ),
    // Kufi and sans: geometric, even strokes.
    (
        &[
            "kufi",
            "sans",
            "cairo",
            "tajawal",
            "almarai",
            "dubai",
            "din",
            "frutiger",
            "helvetica",
            "tahoma",
            "segoe",
            "plex",
            "gess",
            "hacen",
            "droid",
            "harmattan",
            "changa",
            "mada",
            "messiri",
            "lalezar",
            "rubik",
            "arial",
            "transparent",
            "neue",
            "myriad",
            "univers",
            "calibri",
            "verdana",
            "janna",
            "bahij",
            "vazir",
            "sahel",
            "shabnam",
            "samim",
            "estedad",
            "iransans",
            "yekan",
            "bukra",
            "greta",
            "ibm",
        ],
        &["Segoe UI", "Tahoma", "Arial", "IBM Plex Sans Arabic"],
    ),
    // Naskh: the book style (Noto Naskh, Amiri, Lotus, Adobe Arabic...).
    (&[], &["Sakkal Majalla", "Simplified Arabic", "Traditional Arabic", "Arabic Typesetting", "Times New Roman"]),
];

/// The installed family to set an Arabic paragraph in, for a PDF font name,
/// and whether it is the same family. The same family if it is installed
/// with Arabic letters; else, of the installed Arabic fonts of the name's
/// style, the one that sets `sample` (a line of the paragraph, `width`
/// points wide in the file at `size`) closest to that width; else the
/// bundled IBM Plex Sans Arabic.
pub(super) fn arabic_family(
    pdf_name: &str,
    bold: bool,
    italic: bool,
    sample: &str,
    size: f32,
    width: f32,
) -> (String, bool) {
    let faces = super::items::system_fonts();
    let base = pdf_name.split(['-', ',', '+']).next().unwrap_or(pdf_name);
    let squash = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    let mut want = squash(base);
    for suffix in ["psmt", "mt", "ps", "bold", "regular", "italic"] {
        if want.len() > suffix.len() + 2 && want.ends_with(suffix) {
            want.truncate(want.len() - suffix.len());
        }
    }
    if let Some(f) = faces.iter().find(|f| f.arabic && squash(&f.family) == want) {
        return (f.family.clone(), true);
    }
    // Arial's Arabic letters are Arabic Transparent's.
    if want == "arabictransparent" && faces.iter().any(|f| f.arabic && f.family == "Arial") {
        return ("Arial".into(), true);
    }
    let class = ARABIC_CLASSES
        .iter()
        .find(|(words, _)| words.is_empty() || words.iter().any(|w| want.contains(w)))
        .map_or(&[][..], |(_, fonts)| *fonts);
    // Of those installed, the one whose width for the sample is nearest.
    let mut best: Option<(f32, String)> = None;
    let sample = sample.trim();
    for family in class {
        let Some(face) = edits_text::system::pick(faces, family, bold, italic).filter(|f| f.arabic) else { continue };
        let Ok(font) = edits_text::load(&face.path, face.index) else { continue };
        let fit = if sample.is_empty() || width <= 0.0 {
            0.0
        } else {
            let style = edits_text::Style {
                font,
                size: size.clamp(1.0, 400.0),
                line_height: 1.2,
                align: edits_text::Align::Start,
                rtl: Some(true),
                indent: 0.0,
            };
            let lay = edits_text::layout_with(sample, &style, 1.0e6);
            let w: f32 = lay.lines.iter().map(|l| l.width).sum();
            if w <= 0.0 { f32::INFINITY } else { (width / w).ln().abs() }
        };
        if best.as_ref().is_none_or(|(b, _)| fit < *b) {
            best = Some((fit, face.family.clone()));
        }
    }
    match best {
        Some((_, family)) => (family, false),
        None => ("IBM Plex Sans Arabic".into(), false),
    }
}

/// A paragraph's lines as one text: a word broken with a hyphen at a
/// line's end ("no-" then "tations") is one word again. A line marked as
/// ending in a forced break is followed by a line break.
fn join_lines<'a>(lines: impl Iterator<Item = (&'a str, bool)>) -> String {
    join_ranges(lines).0
}

/// As `join_lines`, with where each line is in the text: its first and
/// last character (not counting a line-end hyphen that was taken out), and
/// whether it had one. Empty lines have an empty range.
fn join_ranges<'a>(lines: impl Iterator<Item = (&'a str, bool)>) -> (String, Vec<(usize, usize, bool)>) {
    let mut text = String::new();
    let mut chars = 0;
    let mut forced = false;
    let mut ranges: Vec<(usize, usize, bool)> = Vec::new();
    for (line, ends) in lines {
        let line = line.trim();
        if line.is_empty() {
            ranges.push((chars, chars, false));
            continue;
        }
        let broken = !forced
            && text.ends_with('-')
            && text.chars().rev().nth(1).is_some_and(char::is_alphabetic)
            && line.chars().next().is_some_and(char::is_lowercase);
        if broken {
            text.pop();
            chars -= 1;
            if let Some(r) = ranges.iter_mut().rev().find(|r| r.1 > r.0) {
                r.1 -= 1;
                r.2 = true;
            }
        } else if !text.is_empty() {
            text.push(if forced { '\n' } else { ' ' });
            chars += 1;
        }
        let n = line.chars().count();
        ranges.push((chars, chars + n, false));
        text.push_str(line);
        chars += n;
        forced = ends;
    }
    (text, ranges)
}

/// The paragraph's lines with the new text, when the change stays inside
/// one line: that line's new text, the others as they were. None when the
/// change crosses lines (then the paragraph is broken into lines afresh).
fn local_lines(e: &TextEdit) -> Option<Vec<String>> {
    let (old, ranges) = join_ranges(e.lines.iter().map(|l| (l.text.as_str(), l.forced)));
    let old: Vec<char> = old.chars().collect();
    let new: Vec<char> = e.text.chars().collect();
    if old == new {
        return None;
    }
    let pre = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let max_suf = old.len().min(new.len()) - pre;
    let suf = old.iter().rev().zip(new.iter().rev()).take(max_suf).take_while(|(a, b)| a == b).count();
    let (a, b) = (pre, old.len() - suf);
    let k = ranges.iter().position(|r| r.0 <= a && b <= r.1 && r.1 > r.0)?;
    let delta = new.len() as isize - old.len() as isize;
    let end = (ranges[k].1 as isize + delta) as usize;
    let mid: String = new.get(ranges[k].0..end)?.iter().collect();
    if mid.contains('\n') || mid.trim().is_empty() {
        return None;
    }
    let piece = |r: &(usize, usize, bool), s: String| if r.2 { s + "-" } else { s };
    Some(
        ranges
            .iter()
            .enumerate()
            .map(|(j, r)| if j == k { piece(r, mid.clone()) } else { piece(r, old[r.0..r.1].iter().collect()) })
            .collect(),
    )
}

/// Which lines end in a forced break: a line that stops short of the
/// paragraph's right edge by more than the next line's first word needs
/// could have held that word, so it was broken on purpose.
fn forced_breaks(lines: &[&crate::content::layout::Line], align: Align, right: f32) -> Vec<bool> {
    let mut out = vec![false; lines.len()];
    if !matches!(align, Align::Left | Align::Justify) {
        return out;
    }
    for k in 0..lines.len().saturating_sub(1) {
        let next = lines[k + 1];
        let chars = next.text.chars().filter(|c| !c.is_whitespace()).count().max(1);
        let per_char = (next.end - next.start) / next.text.chars().count().max(1) as f32;
        let word = next.text.split_whitespace().next().map_or(0, |w| w.chars().count());
        let need = per_char * (word as f32 + 1.0);
        out[k] = chars > 0 && right - lines[k].end > need.max(lines[k].size);
    }
    out
}

/// A picture lies under `bbox` (its middle is on one): the page is a scan.
fn over_picture(c: &PageContent, bbox: [f32; 4]) -> bool {
    let (x, y) = ((bbox[0] + bbox[2]) / 2.0, (bbox[1] + bbox[3]) / 2.0);
    c.elements.iter().any(
        |e| matches!(e, Element::Image(im) if x >= im.bbox[0] && x <= im.bbox[2] && y >= im.bbox[1] && y <= im.bbox[3]),
    )
}

/// The page's paragraphs with their style, lines and whether they can be edited.
fn read_paragraphs(c: &PageContent, lay: &Layout) -> Vec<(Paragraph, Vec<OrigLine>)> {
    let mut out = Vec::new();
    // Recognised text on a scan is corrected line by line: each line is
    // measured on the page on its own.
    let mut paragraphs: Vec<crate::content::layout::Paragraph> = Vec::new();
    for p in &lay.paragraphs {
        let first = &lay.lines[p.lines[0]];
        if p.lines.len() > 1 && first.invisible && over_picture(c, p.bbox) {
            for &i in &p.lines {
                let l = &lay.lines[i];
                let align = if l.rtl { Align::Right } else { Align::Left };
                paragraphs.push(crate::content::layout::Paragraph {
                    lines: vec![i],
                    bbox: l.bbox,
                    align,
                    spacing: 0.0,
                });
            }
        } else {
            paragraphs.push(p.clone());
        }
    }
    for p in &paragraphs {
        let lines: Vec<&crate::content::layout::Line> = p.lines.iter().map(|&i| &lay.lines[i]).collect();
        let first = lines[0];
        let refs: Vec<GlyphRef> = lines.iter().flat_map(|l| l.glyphs.iter().copied()).collect();
        let keys: Vec<[u32; 3]> = refs.iter().filter_map(|g| key(c, g)).collect();
        let Some(id) = first.glyphs.first().and_then(|g| key(c, g)) else { continue };
        let id = format!("{}.{}.{}", id[0], id[1], id[2]);
        let refused = if keys.len() != refs.len() {
            Some("form")
        } else if first.invisible && !over_picture(c, p.bbox) {
            Some("invisible")
        } else if (first.dir[0] - 1.0).abs() > 1e-3 {
            Some("turned")
        } else if lines.iter().any(|l| l.text.contains('\u{FFFD}')) {
            Some("unknown")
        } else {
            None
        }
        .map(String::from);
        // The font most of the paragraph is in, and its colour.
        type Count = (usize, [f32; 3], Option<[u32; 3]>);
        let mut counts: HashMap<(String, bool, bool), Count> = HashMap::new();
        for g in &refs {
            if let Some(Element::Text(run)) = c.elements.get(g.el) {
                let e = counts.entry((run.font.name.clone(), run.font.bold, run.font.italic)).or_insert((
                    0,
                    run.fill,
                    key(c, g),
                ));
                e.0 += 1;
            }
        }
        // Text in another font or size: set in the main style when its line changes.
        let mixed = counts.len() > 1
            || refs.iter().any(|g| {
                matches!(c.elements.get(g.el), Some(Element::Text(run))
                    if (run.size - first.size).abs() > 0.08 * first.size && !run.glyphs[g.g].text.trim().is_empty())
            });
        let ((pdf_font, bold, italic), (_, color, own)) = counts
            .into_iter()
            .max_by_key(|(_, (n, _, _))| *n)
            .unwrap_or(((String::new(), false, false), (0, [0.0; 3], None)));
        let (family, same) = if first.rtl {
            // Matched by style, then by how wide the paragraph's longest line sets.
            let longest = lines.iter().max_by(|a, b| (a.end - a.start).total_cmp(&(b.end - b.start))).unwrap_or(&first);
            arabic_family(&pdf_font, bold, italic, &longest.logical, first.size, longest.end - longest.start)
        } else {
            family_for(&pdf_font)
        };
        let substitute = (!same).then(|| family.clone());
        // Where lines start and end, from where they start: a right-to-left
        // paragraph is measured mirrored (its lines start at the right) and
        // its box turned back after.
        let rtl = first.rtl;
        let views: Vec<crate::content::layout::Line> =
            lines.iter().map(|l| crate::content::layout::from_start(l)).collect();
        let full = lines;
        let lines: Vec<&crate::content::layout::Line> = views.iter().collect();
        let first = lines[0];
        let align = match (rtl, p.align) {
            (true, Align::Left) => Align::Right,
            (true, Align::Right) => Align::Left,
            (_, a) => a,
        };
        let body = if lines.len() > 1 { &lines[1..] } else { &lines[..] };
        let x = body.iter().map(|l| l.start).fold(f32::INFINITY, f32::min);
        let right = lines.iter().map(|l| l.end).fold(f32::NEG_INFINITY, f32::max);
        let (x, width) = match align {
            Align::Center => {
                let centre = lines.iter().map(|l| (l.start + l.end) / 2.0).sum::<f32>() / lines.len() as f32;
                let half = lines.iter().map(|l| (l.end - l.start) / 2.0).fold(0.0, f32::max);
                (centre - half, 2.0 * half)
            }
            _ => (x.min(first.start), right - x.min(first.start)),
        };
        let indent = if align == Align::Center || lines.len() == 1 { 0.0 } else { first.start - x };
        let x = if rtl { -(x + width) } else { x };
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
            own,
            rtl,
        };
        let forced = forced_breaks(&lines, align, right);
        let lines = full;
        let text = join_lines(lines.iter().map(|l| l.logical.as_str()).zip(forced.iter().copied()));
        let para = Paragraph {
            id,
            text,
            bbox: p.bbox,
            style,
            refused,
            substitute,
            own_chars: None,
            mixed,
            scan: first.invisible,
            edited: false,
        };
        let orig = lines
            .iter()
            .zip(&forced)
            .map(|(l, &f)| OrigLine {
                text: l.logical.clone(),
                baseline: l.baseline,
                glyphs: l.glyphs.iter().filter_map(|g| key(c, g)).collect(),
                forced: f,
                bbox: l.bbox,
            })
            .collect::<Vec<OrigLine>>();
        // On a scan the invisible text's size is its box's: the line's look
        // is estimated from the box instead (measured when it is corrected).
        let mut para = para;
        if para.scan {
            let boxes: Vec<[f32; 4]> = orig.iter().map(|l| l.bbox).collect();
            para.style = super::scan::scan_style(&boxes, &para.text, [0.0; 3], None);
            para.substitute = None;
        }
        out.push((para, orig));
    }
    out
}

/// The file's own font for edited text: its resource name on the page,
/// the characters it can draw with their codes, and the font.
struct OwnFont {
    key: Vec<u8>,
    font: Arc<crate::content::Font>,
    chars: HashMap<char, u32>,
    h_scale: f32,
    /// Kerning between two codes, as a share of the size, learned from how
    /// the page itself places them (TeX and Word kern; /Widths do not say).
    kerns: Kerns,
    /// Ligatures the page uses ("fi", "ffl"), longest first.
    ligatures: Ligatures,
}

/// The page's fonts by the glyphs that were drawn in them, read once each.
struct OwnFonts<'a> {
    c: &'a PageContent,
    read: HashMap<Ref, Option<Arc<OwnFont>>>,
}

impl<'a> OwnFonts<'a> {
    fn new(c: &'a PageContent) -> Self {
        OwnFonts { c, read: HashMap::new() }
    }

    /// The font of glyph `k`, when its program can be used.
    fn get<S: crate::pdf::Source>(&mut self, f: &crate::pdf::PdfFile<S>, k: [u32; 3]) -> Option<Arc<OwnFont>> {
        let run = self.c.runs().find(|r| {
            matches!(r.src.stream, StreamId::Page(s) if s as u32 == k[0]) && r.src.ops.start as u32 == k[1]
        })?;
        if run.font_key.is_empty() {
            return None;
        }
        let r = run.font.dict?;
        let c = self.c;
        self.read
            .entry(r)
            .or_insert_with(|| {
                let chars = crate::content::program::drawable(f, &run.font)?;
                let (kerns, ligatures) = learn_spacing(c, r);
                Some(Arc::new(OwnFont {
                    key: run.font_key.clone(),
                    font: run.font.clone(),
                    chars,
                    h_scale: run.state.h_scale as f32,
                    kerns,
                    ligatures,
                }))
            })
            .clone()
    }
}

/// Kerning between pairs of codes, as a share of the size.
type Kerns = HashMap<(u32, u32), f32>;
/// Ligatures by the characters they stand for, longest first.
type Ligatures = Vec<(Vec<char>, u32)>;

/// Kerning pairs and ligatures of font `r` as the page uses them. A pair's
/// kern is the most common gap between the two glyphs beyond the first's
/// advance, within one text operator, as a share of the size.
fn learn_spacing(c: &PageContent, r: Ref) -> (Kerns, Ligatures) {
    let mut seen: HashMap<(u32, u32), HashMap<i32, usize>> = HashMap::new();
    let mut ligatures: HashMap<Vec<char>, u32> = HashMap::new();
    for run in c.runs().filter(|run| run.font.dict == Some(r) && run.size > 0.0) {
        for g in &run.glyphs {
            let chars: Vec<char> = g.text.chars().collect();
            if (2..=3).contains(&chars.len()) && chars.iter().all(|c| c.is_alphabetic()) {
                ligatures.entry(chars).or_insert(g.code);
            }
        }
        for pair in run.glyphs.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if a.text.trim().is_empty() || b.text.trim().is_empty() || (a.y - b.y).abs() > 0.01 {
                continue;
            }
            let kern = (b.x - a.x - a.adv) / run.size;
            if kern.abs() < 0.5 {
                *seen.entry((a.code, b.code)).or_default().entry((kern * 10_000.0).round() as i32).or_default() += 1;
            }
        }
    }
    let kerns = seen
        .into_iter()
        .filter_map(|(pair, values)| {
            let (k, _) = values.into_iter().max_by_key(|&(k, n)| (n, -k.abs()))?;
            (k != 0).then_some((pair, k as f32 / 10_000.0))
        })
        .collect();
    let mut ligatures: Ligatures = ligatures.into_iter().collect();
    ligatures.sort_by_key(|(t, _)| std::cmp::Reverse(t.len()));
    (kerns, ligatures)
}

impl OwnFont {
    /// `text` can be set in this font: every character but spaces is in it.
    fn sets(&self, text: &str) -> bool {
        text.chars().all(|c| c.is_whitespace() || self.chars.contains_key(&c))
    }

    fn advance(&self, code: u32, size: f32) -> f32 {
        self.font.width(code) as f32 * size * self.h_scale
    }

    fn space(&self, size: f32) -> f32 {
        match self.chars.get(&' ') {
            Some(&c) if self.font.width(c) > 0.0 => self.advance(c, size),
            _ => 0.25 * size * self.h_scale,
        }
    }
}

/// A line set in the file's own font: its words with where they start.
struct OwnLine {
    text: String,
    words: Vec<(f32, Vec<(u32, f32)>)>,
}

/// Breaks `text` into lines within the paragraph's width and lines them up
/// as it is aligned. Words are placed one by one, so nothing depends on the
/// font's space or on kerning.
fn own_layout(
    text: &str,
    style: &ParaStyle,
    own: &OwnFont,
    orig: &[OrigLine],
    fixed: Option<&[String]>,
) -> Option<Vec<OwnLine>> {
    let space = own.space(style.size);
    let justify = style.align == "justify";
    // The file's own lines must fit again: measured with the font's widths
    // (which producers round), one can come out a little wider than the
    // room it took.
    let mut wider = style.clone();
    if !justify {
        for (k, line) in orig.iter().enumerate() {
            if !own.sets(&line.text) {
                continue;
            }
            let words: Vec<OwnWord> = line.text.split_whitespace().map(|w| OwnWord::new(w, own, style.size)).collect();
            let natural = words.iter().map(|w| w.width).sum::<f32>() + space * words.len().saturating_sub(1) as f32;
            let indent = if k == 0 { style.indent } else { 0.0 };
            wider.width = wider.width.max(natural + indent);
        }
        // Grown on the side the text is not lined up on.
        let extra = wider.width - style.width;
        match style.align.as_str() {
            "right" => wider.x -= extra,
            "center" => wider.x -= extra / 2.0,
            _ => {}
        }
    }
    let style = &wider;
    // Justified lines may squeeze their spaces as far as the file's own
    // lines did (Word and TeX both do), so unchanged lines break where they did.
    let tightest = if justify { tightest_space(orig, style, own, space) } else { space };
    let mut lines = match fixed {
        // The file's lines, one changed: each must fit as it is.
        Some(fixed) => {
            let mut out = Vec::new();
            for (k, t) in fixed.iter().enumerate() {
                let words: Vec<OwnWord> = t.split_whitespace().map(|w| OwnWord::new(w, own, style.size)).collect();
                let first = k == 0 || orig.get(k - 1).is_some_and(|o| o.forced);
                let need = words.iter().map(|w| w.width).sum::<f32>() + tightest * words.len().saturating_sub(1) as f32;
                let room = style.width.max(1.0) - if first { style.indent } else { 0.0 };
                if need > room + 0.01 {
                    return None;
                }
                let last = k + 1 == fixed.len() || orig.get(k).is_some_and(|o| o.forced);
                out.push((words, first, last));
            }
            out
        }
        None => own_break(text, style, own, orig, tightest),
    };
    // A line more than the file had would run into what follows: squeeze
    // harder if that saves it.
    if fixed.is_none() && justify && !orig.is_empty() && lines.len() > orig.len() {
        let tight = own_break(text, style, own, orig, space * SQUEEZE);
        if tight.len() < lines.len() {
            lines = tight;
        }
    }
    let width = style.width.max(1.0);
    let mut out = Vec::new();
    for (line, first, last) in lines {
        let indent = if first && style.align != "center" { style.indent } else { 0.0 };
        let room = width - indent;
        let gaps = line.len().saturating_sub(1) as f32;
        let natural: f32 = line.iter().map(|w| w.width).sum::<f32>() + space * gaps;
        let (start, gap) = match style.align.as_str() {
            "right" => (style.x + width - natural, space),
            "center" => (style.x + (width - natural) / 2.0, space),
            "justify" if gaps > 0.0 && (!last || natural > room) => (style.x + indent, space + (room - natural) / gaps),
            _ => (style.x + indent, space),
        };
        let mut x = start;
        let mut placed = Vec::new();
        for w in &line {
            placed.push((x, w.codes.clone()));
            x += w.width + gap;
        }
        let text = line.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        out.push(OwnLine { text, words: placed });
    }
    Some(out)
}

/// A word set in the file's own font.
#[derive(Clone)]
struct OwnWord {
    text: String,
    /// Codes, each with the kern after it (a share of the size).
    codes: Vec<(u32, f32)>,
    width: f32,
}

impl OwnWord {
    /// A word in codes: the page's ligatures where they fit, then the
    /// characters one by one, kerned as the page kerns them.
    fn new(text: &str, own: &OwnFont, size: f32) -> OwnWord {
        let chars: Vec<char> = text.chars().collect();
        let mut codes: Vec<(u32, f32)> = Vec::with_capacity(chars.len());
        let mut i = 0;
        while i < chars.len() {
            if let Some((lig, code)) = own.ligatures.iter().find(|(l, _)| chars[i..].starts_with(l)) {
                codes.push((*code, 0.0));
                i += lig.len();
                continue;
            }
            if let Some(&code) = own.chars.get(&chars[i]) {
                codes.push((code, 0.0));
            }
            i += 1;
        }
        for k in 1..codes.len() {
            codes[k - 1].1 = own.kerns.get(&(codes[k - 1].0, codes[k].0)).copied().unwrap_or(0.0);
        }
        let width = codes.iter().map(|&(c, kern)| own.advance(c, size) + kern * size).sum();
        OwnWord { text: text.to_string(), codes, width }
    }
}

/// A line's words, whether it starts a paragraph and whether it ends one.
type BrokenLine = (Vec<OwnWord>, bool, bool);

/// Greedy line breaking with spaces of at least `tightest`; the first line
/// is shorter by the indent. A word the file broke with a hyphen at a
/// line's end may be broken at the same place again.
fn own_break(text: &str, style: &ParaStyle, own: &OwnFont, orig: &[OrigLine], tightest: f32) -> Vec<BrokenLine> {
    let size = style.size;
    let width = style.width.max(1.0);
    let breaks = hyphen_points(orig);
    let hyphen = own.chars.contains_key(&'-');
    let mut out: Vec<BrokenLine> = Vec::new();
    for para in text.split('\n') {
        let mut queue: std::collections::VecDeque<OwnWord> =
            para.split_whitespace().map(|w| OwnWord::new(w, own, size)).collect();
        let mut cur: Vec<OwnWord> = Vec::new();
        let mut used = 0.0;
        let mut first = true;
        while let Some(w) = queue.pop_front() {
            let room = width - if first { style.indent } else { 0.0 };
            let need = if cur.is_empty() { w.width } else { used + tightest + w.width };
            if cur.is_empty() || need <= room + 0.01 {
                used = need;
                cur.push(w);
                continue;
            }
            // Broken where the file broke it, if the first part fits.
            if hyphen && let Some(&at) = breaks.get(&w.text) {
                let head: String = w.text.chars().take(at).chain(['-']).collect();
                let tail: String = w.text.chars().skip(at).collect();
                let head = OwnWord::new(&head, own, size);
                if used + tightest + head.width <= room + 0.01 {
                    cur.push(head);
                    queue.push_front(OwnWord::new(&tail, own, size));
                    out.push((std::mem::take(&mut cur), first, false));
                    first = false;
                    used = 0.0;
                    continue;
                }
            }
            out.push((std::mem::take(&mut cur), first, false));
            first = false;
            used = w.width;
            cur.push(w);
        }
        out.push((cur, first, true));
    }
    out
}

/// Words the file broke with a hyphen at a line's end, joined, with the
/// length of their first part ("learning" → 5 for "learn-" "ing").
fn hyphen_points(orig: &[OrigLine]) -> HashMap<String, usize> {
    let mut out = HashMap::new();
    for pair in orig.windows(2) {
        let (a, b) = (pair[0].text.trim_end(), pair[1].text.trim_start());
        let broken = a.ends_with('-')
            && a.chars().rev().nth(1).is_some_and(char::is_alphabetic)
            && b.chars().next().is_some_and(char::is_lowercase);
        if let (true, Some(head), Some(tail)) = (broken, a.split_whitespace().last(), b.split_whitespace().next()) {
            let head = head.trim_end_matches('-');
            out.insert(format!("{head}{tail}"), head.chars().count());
        }
    }
    out
}

/// How far a justified line's spaces may shrink to keep the file's line
/// breaks, at most, as a share of a space.
const SHRINK: f32 = 0.75;

/// How far they may shrink to keep the paragraph from gaining a line.
const SQUEEZE: f32 = 0.6;

/// The narrowest space between words in the paragraph's own justified
/// lines (all but the last), measured in this font; a normal space when
/// none was narrower.
fn tightest_space(orig: &[OrigLine], style: &ParaStyle, own: &OwnFont, space: f32) -> f32 {
    let mut tightest = space;
    for (k, line) in orig.iter().enumerate().take(orig.len().saturating_sub(1)) {
        let words: Vec<&str> = line.text.split_whitespace().collect();
        if words.len() < 2 || !own.sets(&line.text) {
            continue;
        }
        let ink: f32 = words
            .iter()
            .flat_map(|w| w.chars())
            .filter_map(|c| own.chars.get(&c))
            .map(|&c| own.advance(c, style.size))
            .sum();
        let room = style.width - if k == 0 { style.indent } else { 0.0 };
        let gap = (room - ink) / (words.len() - 1) as f32;
        tightest = tightest.min(gap - 0.01);
    }
    tightest.max(space * SHRINK)
}

/// A PDF name, with the characters names cannot hold written as #xx.
fn pdf_name(n: &[u8]) -> String {
    let mut s = String::from("/");
    for &b in n {
        if b.is_ascii_graphic() && !b"()<>[]{}/%#".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("#{b:02X}"));
        }
    }
    s
}

/// Content operators for lines set in the file's own font, each with its baseline.
fn own_ops(lines: &[(&OwnLine, f32)], own: &OwnFont, style: &ParaStyle) -> String {
    use std::fmt::Write;
    let [r, g, b] = style.color;
    let mut ops = format!("BT\n{} {} Tf\n{r} {g} {b} rg\n", pdf_name(&own.key), style.size);
    if (own.h_scale - 1.0).abs() > 1e-3 {
        let _ = writeln!(ops, "{} Tz", own.h_scale * 100.0);
    }
    let space = own.chars.get(&' ').map(|&c| own.font.code_bytes(c));
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02X}")).collect::<String>();
    for (line, baseline) in lines {
        for (k, (x, codes)) in line.words.iter().enumerate() {
            // Runs of codes between kerns; a kern is a TJ number, in
            // thousandths of the size, the other way round.
            let mut parts = String::new();
            let mut bytes: Vec<u8> = Vec::new();
            for &(code, kern) in codes {
                bytes.extend(own.font.code_bytes(code));
                if kern.abs() > 1e-5 {
                    let _ = write!(parts, "<{}> {} ", hex(&bytes), -kern * 1000.0 / own.h_scale);
                    bytes.clear();
                }
            }
            // A space after the word (the next word is placed by itself), so
            // other readers find the words when they read the text.
            if k + 1 < line.words.len()
                && let Some(sp) = &space
            {
                bytes.extend(sp);
            }
            if !bytes.is_empty() {
                let _ = write!(parts, "<{}>", hex(&bytes));
            }
            let _ = writeln!(ops, "1 0 0 1 {x:.3} {baseline:.3} Tm [{}] TJ", parts.trim_end());
        }
    }
    ops.push_str("ET\n");
    ops
}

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
