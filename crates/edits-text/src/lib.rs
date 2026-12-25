//! Text for writing into PDFs: shaping with rustybuzz (Arabic letters join
//! and take their contextual forms), the Unicode bidi algorithm for mixed
//! right-to-left and left-to-right text, line breaking, and the pieces a PDF
//! needs to show the result (a subset font per font used, glyph widths, and
//! a ToUnicode map so that copy and search work in other readers).
//!
//! Text is kept in logical order everywhere; only the glyphs placed on a
//! line are in visual order. Arabic is never written without shaping.
//!
//! Fonts: font 0 is the bundled IBM Plex Sans Arabic (and 1 its bold).
//! Other fonts (the system's, see [`system`]) are loaded with [`load`]. A
//! character a font does not have is drawn in Plex.

pub mod script;
mod subset;
pub mod system;
pub mod units;

pub use unicode_script::Script;
pub use units::{clusters, ignorable, joins, script_of, units};

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use rustybuzz::{Direction, Face, UnicodeBuffer};
use unicode_bidi::BidiInfo;

use subset::subset_font;

/// The bundled font: IBM Plex Sans Arabic (SIL Open Font License), which
/// covers Arabic and Latin.
pub static FONT_DATA: &[u8] = include_bytes!("../fonts/IBMPlexSansArabic-Regular.ttf");
pub static BOLD_DATA: &[u8] = include_bytes!("../fonts/IBMPlexSansArabic-Bold.ttf");
/// The name the font is embedded under.
pub const FONT_NAME: &str = "IBMPlexSansArabic";

/// A font in this process's registry.
pub type FontId = u16;
/// IBM Plex Sans Arabic, the default and the fallback.
pub const DEFAULT_FONT: FontId = 0;
/// IBM Plex Sans Arabic Bold.
pub const DEFAULT_BOLD: FontId = 1;

pub struct Font {
    face: Face<'static>,
    data: &'static [u8],
    /// Index in a font collection (.ttc), 0 otherwise.
    index: u32,
    /// The name it is embedded under: its family (letters and digits
    /// only) and style, as `TimesNewRoman-Bold` (`embedded_name`), so a
    /// reader finds the family again.
    pub name: String,
    pub units_per_em: f32,
    /// Ascent and descent in font units (descent is negative).
    pub ascent: f32,
    pub descent: f32,
    pub cap_height: f32,
    /// Font bounding box in font units.
    pub bbox: [f32; 4],
}

/// The name a face is embedded under: its family, letters and digits only
/// (the typographic family, else the family; English first), then `-Bold`,
/// `-Italic` or `-BoldItalic` as the face is. Without a family name, its
/// PostScript name (letters and digits only), else `fallback`.
fn embedded_name(face: &Face, fallback: &str) -> String {
    use ttf_parser::name_id::{FAMILY, POST_SCRIPT_NAME, TYPOGRAPHIC_FAMILY};
    let find = |id: u16| -> Option<String> {
        let names: Vec<_> = face.names().into_iter().filter(|n| n.name_id == id).collect();
        let english = names.iter().filter(|n| n.language_id == 0x0409).find_map(|n| n.to_string());
        english
            .or_else(|| names.iter().find_map(|n| n.to_string()))
            .map(|s| s.chars().filter(char::is_ascii_alphanumeric).collect::<String>())
            .filter(|s| !s.is_empty())
    };
    if let Some(family) = find(TYPOGRAPHIC_FAMILY).or_else(|| find(FAMILY)) {
        // Bold and italic as `system::fonts` reads them, so a face picked as bold
        // (Semibold, Black) reads back bold.
        let bold = face.is_bold() || face.weight().to_number() >= 600;
        let style = match (bold, face.is_italic() || face.is_oblique()) {
            (true, true) => "-BoldItalic",
            (true, false) => "-Bold",
            (false, true) => "-Italic",
            (false, false) => "",
        };
        return format!("{family}{style}");
    }
    find(POST_SCRIPT_NAME).unwrap_or_else(|| fallback.chars().filter(char::is_ascii_alphanumeric).collect())
}

impl Font {
    fn parse(data: &'static [u8], index: u32, fallback_name: &str) -> Result<Font, String> {
        let face = Face::from_slice(data, index).ok_or("not a font edits can read")?;
        if face.tables().glyf.is_none() {
            return Err("only TrueType fonts can be embedded".into());
        }
        let name = embedded_name(&face, fallback_name);
        let b = face.global_bounding_box();
        Ok(Font {
            units_per_em: face.units_per_em() as f32,
            ascent: face.ascender() as f32,
            descent: face.descender() as f32,
            cap_height: face.capital_height().unwrap_or(face.ascender()) as f32,
            bbox: [b.x_min as f32, b.y_min as f32, b.x_max as f32, b.y_max as f32],
            name: if name.is_empty() { "Font".into() } else { name },
            face,
            data,
            index,
        })
    }

    fn has(&self, c: char) -> bool {
        self.face.glyph_index(c).is_some_and(|g| g.0 != 0)
    }
}

struct Registry {
    fonts: Vec<&'static Font>,
    by_path: HashMap<(PathBuf, u32), FontId>,
}

fn registry() -> &'static Mutex<Registry> {
    static R: OnceLock<Mutex<Registry>> = OnceLock::new();
    R.get_or_init(|| {
        // Embedded under fixed names (the regular one as earlier versions did).
        let plex = |data: &'static [u8], name: &str| -> &'static Font {
            let mut f = Font::parse(data, 0, name).expect("bundled font parses");
            f.name = name.to_string();
            Box::leak(Box::new(f))
        };
        Mutex::new(Registry {
            fonts: vec![plex(FONT_DATA, FONT_NAME), plex(BOLD_DATA, "IBMPlexSansArabicBold")],
            by_path: HashMap::new(),
        })
    })
}

/// Whether font `id` has a glyph for `c`.
pub fn has(id: FontId, c: char) -> bool {
    get(id).has(c)
}

/// The height of lower-case letters as a share of the em: OS/2 sxHeight
/// when above 0, else the top of 'x', else 0.5.
pub fn x_height(id: FontId) -> f32 {
    let f = get(id);
    let em = f.units_per_em;
    if let Some(h) = f.face.x_height().filter(|h| *h > 0) {
        return h as f32 / em;
    }
    f.face
        .glyph_index('x')
        .filter(|g| g.0 != 0)
        .and_then(|g| f.face.glyph_bounding_box(g))
        .map(|b| b.y_max as f32 / em)
        .filter(|h| *h > 0.0)
        .unwrap_or(0.5)
}

/// The top of the alef (U+0627) as a share of the em, if the font has one.
pub fn alef_height(id: FontId) -> Option<f32> {
    let f = get(id);
    let g = f.face.glyph_index('\u{627}').filter(|g| g.0 != 0)?;
    f.face.glyph_bounding_box(g).map(|b| b.y_max as f32 / f.units_per_em)
}

/// The font's underline: the middle of the rule from the baseline (below
/// it is negative, as FreeType reads the post table) and its thickness, as
/// shares of the em; None when the font gives no usable values.
pub fn underline(id: FontId) -> Option<(f32, f32)> {
    let f = get(id);
    let m = f.face.underline_metrics()?;
    let (pos, thick) = (m.position as f32 / f.units_per_em, m.thickness as f32 / f.units_per_em);
    (pos < 0.0 && pos > -0.5 && thick > 0.0 && thick < 0.25).then_some((pos, thick))
}

/// A font by id (the bundled font for an id never handed out).
pub fn get(id: FontId) -> &'static Font {
    let r = registry().lock().unwrap_or_else(|e| e.into_inner());
    r.fonts.get(id as usize).copied().unwrap_or(r.fonts[0])
}

/// The advance of glyph `glyph` of font `id`, a share of the em.
pub fn advance(id: FontId, glyph: u16) -> f32 {
    let f = get(id);
    f.face.glyph_hor_advance(ttf_parser::GlyphId(glyph)).unwrap_or(0) as f32 / f.units_per_em
}

/// The bundled font.
pub fn font() -> &'static Font {
    get(DEFAULT_FONT)
}

/// Loads font `index` of the file at `path` (once per process) and returns
/// its id. Fails for files that are not TrueType fonts and for fonts whose
/// licence does not allow embedding.
pub fn load(path: &Path, index: u32) -> Result<FontId, String> {
    let key = (path.to_path_buf(), index);
    if let Some(id) = registry().lock().unwrap_or_else(|e| e.into_inner()).by_path.get(&key) {
        return Ok(*id);
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let face = ttf_parser::Face::parse(&bytes, index).map_err(|e| format!("{}: {e}", path.display()))?;
    if !system::embeddable(&face) {
        return Err(format!("{} may not be embedded in documents", path.display()));
    }
    let data: &'static [u8] = Box::leak(bytes.into_boxed_slice());
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let f: &'static Font = Box::leak(Box::new(Font::parse(data, index, &stem)?));
    let mut r = registry().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(id) = r.by_path.get(&key) {
        return Ok(*id);
    }
    let id = r.fonts.len() as FontId;
    r.fonts.push(f);
    r.by_path.insert(key, id);
    Ok(id)
}

/// A glyph placed on a line.
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    /// Glyph id in its font.
    pub id: u16,
    pub font: FontId,
    /// Pen position, points from the line's left edge and baseline.
    pub x: f32,
    pub y: f32,
    /// The text this glyph stands for (for ToUnicode); empty for the
    /// second and later glyphs of a cluster.
    pub text: String,
    /// The glyph is drawn at the layout's size times this (a [`FontSpan`]'s
    /// scale; 1 elsewhere).
    pub scale: f32,
    /// Byte offset, in the text given to shaping or layout, of the cluster
    /// the glyph belongs to.
    pub cluster: usize,
    /// The paint of the [`FontSpan`] that set the glyph (0 elsewhere).
    pub look: u16,
    /// Its horizontal scale (a [`FontSpan`]'s; 1 elsewhere): its advance
    /// and `x` already include it.
    pub h_scale: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// In visual order, left to right.
    pub glyphs: Vec<Glyph>,
    pub width: f32,
    /// The line's bytes in the text laid out (its trailing spaces
    /// included, its line break not).
    pub range: std::ops::Range<usize>,
    /// The paragraph reads right to left (the line is right-aligned).
    pub rtl: bool,
    /// The first line of a paragraph (it takes the indent).
    pub first: bool,
    /// The last line of a paragraph (justified text leaves it as it is).
    pub last: bool,
}

/// How lines sit in the width they are given.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Align {
    /// At the start of the paragraph: left for left-to-right, right for right-to-left.
    #[default]
    Start,
    Left,
    Center,
    Right,
    /// Lines fill the width by widening their spaces, but a paragraph's last
    /// line, which sits at the start.
    Justify,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub lines: Vec<Line>,
    pub size: f32,
    /// Distance between baselines.
    pub leading: f32,
    /// Widest line.
    pub width: f32,
    /// The font the text was set in (line height comes from it).
    pub font: FontId,
    pub align: Align,
    /// How far each paragraph's first line is indented.
    pub indent: f32,
}

impl Layout {
    /// Height of all lines, from the first line's top to the last's bottom.
    pub fn height(&self) -> f32 {
        let f = get(self.font);
        let asc = f.ascent / f.units_per_em * self.size;
        let desc = -f.descent / f.units_per_em * self.size;
        if self.lines.is_empty() { 0.0 } else { asc + desc + self.leading * (self.lines.len() - 1) as f32 }
    }

    /// The box the glyphs' outlines cover on a one-line layout: left, bottom,
    /// right, top, in points from the line's start and baseline. None if no
    /// glyph has ink.
    pub fn ink(&self) -> Option<[f32; 4]> {
        let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for g in self.lines.first()?.glyphs.iter() {
            let f = get(g.font);
            let k = self.size * g.scale / f.units_per_em;
            let Some(b) = f.face.glyph_bounding_box(ttf_parser::GlyphId(g.id)) else { continue };
            r[0] = r[0].min(g.x + b.x_min as f32 * k);
            r[1] = r[1].min(g.y + b.y_min as f32 * k);
            r[2] = r[2].max(g.x + b.x_max as f32 * k);
            r[3] = r[3].max(g.y + b.y_max as f32 * k);
        }
        (r[0] <= r[2]).then_some(r)
    }

    /// From the top of the text to the first baseline.
    pub fn first_baseline(&self) -> f32 {
        let f = get(self.font);
        f.ascent / f.units_per_em * self.size
    }

    /// Where `line` starts in a box `width` wide.
    pub fn line_x(&self, line: &Line, width: f32) -> f32 {
        let right = match self.align {
            Align::Start | Align::Justify => line.rtl,
            Align::Right => true,
            Align::Left | Align::Center => false,
        };
        let indent = if line.first { self.indent } else { 0.0 };
        if self.align == Align::Center {
            (width - line.width) / 2.0
        } else if right {
            width - line.width - indent
        } else {
            indent
        }
    }

    /// Extra space each space of `line` gets so that the line fills `width`
    /// (justified text); 0 when the line is set as it is.
    pub fn space_stretch(&self, line: &Line, width: f32) -> f32 {
        if self.align != Align::Justify || line.last {
            return 0.0;
        }
        let spaces = line.glyphs.iter().filter(|g| g.text == " ").count();
        let indent = if line.first { self.indent } else { 0.0 };
        let extra = width - indent - line.width;
        if spaces == 0 || extra <= 0.0 { 0.0 } else { extra / spaces as f32 }
    }
}

/// Characters drawn with the letter before them (combining marks, joiners,
/// spacing Indic vowel signs).
fn follows(c: char) -> bool {
    script::is_mark(c, script::MarkSet::All)
        || matches!(
            c as u32,
            0x200C
                | 0x200D
                | 0xFE00..=0xFE0F
                // Spacing Devanagari and Bengali vowel signs, visarga, length mark.
                | 0x0903
                | 0x093B
                | 0x093E..=0x0940
                | 0x0949..=0x094C
                | 0x094E..=0x094F
                | 0x0982..=0x0983
                | 0x09BE..=0x09C0
                | 0x09C7..=0x09C8
                | 0x09CB..=0x09CC
                | 0x09D7
        )
}

/// A piece of text set in a font of its own, at the style's size times
/// `scale`. `range` is in bytes of the text laid out.
#[derive(Debug, Clone, PartialEq)]
pub struct FontSpan {
    pub range: std::ops::Range<usize>,
    pub font: FontId,
    pub scale: f32,
    /// How far the span's glyphs are lifted above the baseline (points).
    pub rise: f32,
    /// Which paint the span is written in (an index into a block's paints).
    pub look: u16,
    /// Horizontal scale of its glyphs (`Tz` / 100; 1 for none).
    pub h_scale: f32,
}

/// One run of text set the same way: its font, scale, rise and look.
#[derive(Clone, Copy, PartialEq)]
struct RunFace {
    font: FontId,
    scale: f32,
    rise: f32,
    look: u16,
    h_scale: f32,
}

/// Text cut into the runs of one face: byte ranges in logical order.
type FontRuns = Vec<(usize, usize, RunFace)>;

/// `text`, which starts at byte `base` of the text `spans` refer to, cut
/// where the font that draws it changes: a span's font inside a span;
/// elsewhere `font` where it has the character, Plex where only Plex has it.
fn font_runs(text: &str, base: usize, spans: &[FontSpan], font: FontId) -> FontRuns {
    let primary = get(font);
    let plex = get(DEFAULT_FONT);
    let mut out: FontRuns = Vec::new();
    // Whether the last run is a span's: text outside spans does not join it.
    let mut in_span = false;
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        let span = spans.iter().find(|s| s.range.contains(&(base + i)));
        let want = match (span, out.last()) {
            (Some(s), _) => RunFace { font: s.font, scale: s.scale, rise: s.rise, look: s.look, h_scale: s.h_scale },
            (None, Some(&(_, _, f))) if !in_span && (follows(c) || c == ' ') => f,
            _ if font != DEFAULT_FONT && !primary.has(c) && plex.has(c) => {
                RunFace { font: DEFAULT_FONT, scale: 1.0, rise: 0.0, look: 0, h_scale: 1.0 }
            }
            _ => RunFace { font, scale: 1.0, rise: 0.0, look: 0, h_scale: 1.0 },
        };
        in_span = span.is_some();
        match out.last_mut() {
            Some(last) if last.2 == want => last.1 = end,
            _ => out.push((i, end, want)),
        }
    }
    out
}

/// Shapes `text` (one direction) in `font`; glyphs have x offsets from 0 in visual order, with the total advance.
pub fn shape_text(text: &str, rtl: bool, size: f32, font: FontId) -> (Vec<Glyph>, f32) {
    shape_spans(text, 0, &[], rtl, size, font)
}

/// Like [`shape_text`] with spans (see [`font_runs`]).
///
/// Runs that differ only in their look (a colour) are shaped together, so
/// joins, ligatures and kerns go across the change; the others are shaped
/// with the text around them as context, so joining letters at a cut keep
/// their forms.
fn shape_spans(text: &str, base: usize, spans: &[FontSpan], rtl: bool, size: f32, font: FontId) -> (Vec<Glyph>, f32) {
    let runs = font_runs(text, base, spans, font);
    let same = |a: RunFace, b: RunFace| RunFace { look: 0, ..a } == RunFace { look: 0, ..b };
    let mut groups: FontRuns = Vec::with_capacity(runs.len());
    for &(s, e, f) in &runs {
        match groups.last_mut() {
            Some(g) if g.1 == s && same(g.2, f) => g.1 = e,
            _ => groups.push((s, e, f)),
        }
    }
    if rtl {
        groups.reverse();
    }
    let look_at = |i: usize| runs.iter().find(|r| r.0 <= i && i < r.1).map_or(0, |r| r.2.look);
    let mut glyphs = Vec::new();
    let mut x = 0.0;
    for (s, e, f) in groups {
        let (gs, w) = shape_one(&text[s..e], (&text[..s], &text[e..]), base + s, rtl, size * f.scale, f.font);
        glyphs.extend(gs.into_iter().map(|mut g| {
            g.x = x + g.x * f.h_scale;
            g.y += f.rise;
            g.scale = f.scale;
            g.look = look_at(g.cluster - base);
            g.h_scale = f.h_scale;
            g
        }));
        x += w * f.h_scale;
    }
    (glyphs, x)
}

/// `at` is where `text` starts in the text laid out (for [`Glyph::cluster`]);
/// `context` is the text before and after it, which shapes it but is not set.
fn shape_one(text: &str, context: (&str, &str), at: usize, rtl: bool, size: f32, font: FontId) -> (Vec<Glyph>, f32) {
    let f = get(font);
    let scale = size / f.units_per_em;
    let mut buf = UnicodeBuffer::new();
    buf.push_str(text);
    buf.set_pre_context(context.0);
    buf.set_post_context(context.1);
    buf.set_direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight });
    buf.guess_segment_properties();
    let out = rustybuzz::shape(&f.face, &[], buf);
    let infos = out.glyph_infos();
    let pos = out.glyph_positions();
    // Cluster starts in logical order, to cut the text of each cluster.
    let mut starts: Vec<usize> = infos.iter().map(|i| i.cluster as usize).collect();
    starts.sort_unstable();
    starts.dedup();
    let next = |c: usize| starts.iter().copied().find(|&s| s > c).unwrap_or(text.len());
    let mut x = 0.0;
    let mut glyphs = Vec::with_capacity(infos.len());
    let mut seen = std::collections::HashSet::new();
    for (i, p) in infos.iter().zip(pos) {
        let c = i.cluster as usize;
        let t = if seen.insert(c) { text.get(c..next(c)).unwrap_or("").to_string() } else { String::new() };
        glyphs.push(Glyph {
            id: i.glyph_id as u16,
            font,
            x: x + p.x_offset as f32 * scale,
            y: p.y_offset as f32 * scale,
            text: t,
            scale: 1.0,
            cluster: at + c,
            look: 0,
            h_scale: 1.0,
        });
        x += p.x_advance as f32 * scale;
    }
    (glyphs, x)
}

/// How the pieces of a text are shaped: the spans, and the size and font
/// of the text outside them.
struct Setter<'a> {
    spans: &'a [FontSpan],
    size: f32,
    font: FontId,
}

impl Setter<'_> {
    /// `text`, at byte `at` of the text laid out, set in one direction.
    fn shape(&self, text: &str, at: usize, rtl: bool) -> (Vec<Glyph>, f32) {
        shape_spans(text, at, self.spans, rtl, self.size, self.font)
    }

    /// Width of `text` (at byte `at`) set in one direction.
    fn measure(&self, text: &str, at: usize, rtl: bool) -> f32 {
        self.shape(text, at, rtl).1
    }
}

/// Lays out `text` in the bundled font at `size` points in lines no wider
/// than `max_width` (or unbounded if it is 0). Paragraphs break at '\n';
/// lines break at spaces, or inside a word longer than the line.
pub fn layout(text: &str, size: f32, max_width: f32) -> Layout {
    layout_with(text, &Style { size, ..Style::default() }, max_width)
}

/// How text is set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub font: FontId,
    pub size: f32,
    /// Distance between baselines as a multiple of the size.
    pub line_height: f32,
    pub align: Align,
    /// The paragraph direction: None from the text itself, Some(true) right to left.
    pub rtl: Option<bool>,
    /// How far each paragraph's first line is indented (points).
    pub indent: f32,
}

impl Default for Style {
    fn default() -> Self {
        Style { font: DEFAULT_FONT, size: 12.0, line_height: 1.3, align: Align::Start, rtl: None, indent: 0.0 }
    }
}

/// Like [`layout`], with a font, line height, alignment and direction.
pub fn layout_with(text: &str, style: &Style, max_width: f32) -> Layout {
    layout_runs(text, &[], style, max_width)
}

/// Like [`layout_with`], with pieces of `text` set in fonts of their own:
/// text inside a span is shaped in its font at the style's size times its
/// scale; text outside every span in `style.font`, then Plex. Breaking,
/// bidi and alignment are as in [`layout_with`].
pub fn layout_runs(text: &str, spans: &[FontSpan], style: &Style, max_width: f32) -> Layout {
    let size = style.size.clamp(1.0, 500.0);
    let font = style.font;
    let leading = size * style.line_height.clamp(0.5, 5.0);
    let setter = Setter { spans, size, font };
    let mut lines = Vec::new();
    // Where each paragraph starts in `text`.
    let mut at = 0;
    for raw in text.split('\n') {
        let base = at;
        at += raw.len() + 1;
        let para = raw.trim_end_matches('\r');
        let level = style.rtl.map(|r| if r { unicode_bidi::Level::rtl() } else { unicode_bidi::Level::ltr() });
        let info = BidiInfo::new(para, level);
        let rtl = match style.rtl {
            Some(r) => r,
            None => info.paragraphs.first().is_some_and(|p| p.level.is_rtl()),
        };
        // Break into lines, in logical order; the first line is shorter by the indent.
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        let mut start = 0;
        let mut last_space: Option<usize> = None;
        let mut i = 0;
        while i < para.len() {
            let ch = para[i..].chars().next().expect("in range");
            let end = i + ch.len_utf8();
            if ch == ' ' {
                last_space = Some(i);
            }
            let room = if ranges.is_empty() { max_width - style.indent } else { max_width };
            if max_width > 0.0
                && ch != ' '
                && setter.measure(para[start..end].trim_end(), base + start, rtl) > room
                && end - start > ch.len_utf8()
            {
                match last_space.filter(|s| *s > start) {
                    Some(s) => {
                        ranges.push((start, s));
                        start = s + 1;
                    }
                    None => {
                        // A word longer than the line: break inside it.
                        ranges.push((start, i));
                        start = i;
                    }
                }
                last_space = None;
                continue;
            }
            i = end;
        }
        ranges.push((start, para.len()));
        let n = ranges.len();
        for (k, (s, e)) in ranges.into_iter().enumerate() {
            let mut line = set_line(&info, para, base, s, e, rtl, &setter);
            line.first = k == 0;
            line.last = k + 1 == n;
            lines.push(line);
        }
    }
    let width = lines.iter().map(|l: &Line| l.width + if l.first { style.indent } else { 0.0 }).fold(0.0, f32::max);
    Layout { lines, size, leading, width, font, align: style.align, indent: style.indent }
}

/// Places the line `para[s..e]` in visual order (`para` starts at byte
/// `base` of the text laid out).
fn set_line(info: &BidiInfo, para: &str, base: usize, s: usize, e: usize, rtl: bool, setter: &Setter) -> Line {
    let mut glyphs = Vec::new();
    let mut x = 0.0;
    if s < e && !info.paragraphs.is_empty() {
        let p = &info.paragraphs[0];
        let (levels, runs) = info.visual_runs(p, s..e);
        for run in runs {
            let run_rtl = levels[run.start].is_rtl();
            let (gs, w) = setter.shape(&para[run.clone()], base + run.start, run_rtl);
            glyphs.extend(gs.into_iter().map(|mut g| {
                g.x += x;
                g
            }));
            x += w;
        }
    }
    // Trailing spaces do not count towards the width (for alignment).
    let trimmed = para[s..e].trim_end_matches(' ');
    let width = if trimmed.len() == e - s {
        x
    } else {
        x - setter.measure(&para[s + trimmed.len()..e], base + s + trimmed.len(), rtl)
    };
    Line { glyphs, width: width.max(0.0), range: base + s..base + e, rtl, first: false, last: false }
}

/// What a PDF needs to show laid-out text in one font.
pub struct PdfFont {
    /// The subset font program (for /FontFile2).
    pub program: Vec<u8>,
    /// Glyph widths in thousandths of an em, by new glyph id.
    pub widths: Vec<(u16, f32)>,
    /// The ToUnicode CMap.
    pub to_unicode: Vec<u8>,
    /// Subset tag and name, e.g. "ABCDEF+IBMPlexSansArabic".
    pub base_font: String,
    /// Ascent, descent and cap height in thousandths of an em.
    pub ascent: f32,
    pub descent: f32,
    pub cap_height: f32,
    /// Bounding box in thousandths of an em.
    pub bbox: [f32; 4],
}

/// Content-stream operators that draw `layouts` (each with its top-left
/// corner, in user space) with font resource `res`, and the subset font
/// they need.
pub struct PdfText {
    pub ops: String,
    pub font: PdfFont,
}

/// Prepares text in the bundled font for a PDF: `blocks` are (layout, left,
/// top, width, paints; see [`Blocks`]); each line is aligned within `width`.
pub fn pdf_text(blocks: &Blocks, res: &str) -> PdfText {
    let (mut ops, font) = pdf_text_parts(&[blocks], res);
    PdfText { ops: ops.pop().unwrap_or_default(), font }
}

/// Text blocks: (layout, left, top, width, paints). `paints` are the
/// content-stream operators that set each look's colour, by look index; a
/// block opens with look 0's.
pub type Blocks<'a> = [BlockRef<'a>];

/// One block of [`Blocks`].
pub type BlockRef<'a> = (&'a Layout, f32, f32, f32, &'a [String]);

/// The paint operators of one colour, as blocks write them.
pub fn paint(color: [f32; 3]) -> String {
    format!("{} {} {} rg", n(color[0]), n(color[1]), n(color[2]))
}

/// Like [`pdf_text`] for several content streams (pages) that share one
/// font: the operators of each part, and the font they all use. For text in
/// the bundled font only; see [`pdf_text_fonts`].
pub fn pdf_text_parts(parts: &[&Blocks], res: &str) -> (Vec<String>, PdfFont) {
    let (ops, mut fonts) = pdf_text_fonts(parts, res);
    let font = match fonts.iter().position(|(n, _)| n == res) {
        Some(i) => fonts.swap_remove(i).1,
        None => subset_font(DEFAULT_FONT, &subsetter::GlyphRemapper::new(), &BTreeMap::new()),
    };
    (ops, font)
}

/// The resource name of font `id` in text written with resource prefix `res`.
pub fn font_res(res: &str, id: FontId) -> String {
    if id == DEFAULT_FONT { res.to_string() } else { format!("{res}_{id}") }
}

/// Text in any fonts for several content streams: the operators of each
/// part, and each font used with its resource name ([`font_res`]).
///
/// A glyph's text in the ToUnicode map is the first it is given; a cluster
/// whose glyphs do not read back as its text through that map (a vowel
/// sign drawn before its consonant, a split vowel, a letter with its marks,
/// a glyph mapped first for another cluster) is written inside /ActualText.
pub fn pdf_text_fonts(parts: &[&Blocks], res: &str) -> (Vec<String>, Vec<(String, PdfFont)>) {
    let (each, fonts) = pdf_text_blocks(parts, res);
    (each.into_iter().map(|b| b.concat()).collect(), fonts)
}

/// Like [`pdf_text_fonts`], with each block's operators (one text object)
/// on their own, so a writer can put them among its own.
pub fn pdf_text_blocks(parts: &[&Blocks], res: &str) -> (Vec<Vec<String>>, Vec<(String, PdfFont)>) {
    let mut used: BTreeMap<FontId, (subsetter::GlyphRemapper, BTreeMap<u16, String>)> = BTreeMap::new();
    // Every glyph's text first, so a cluster knows how it reads back.
    for blocks in parts {
        for (layout, ..) in blocks.iter() {
            for line in &layout.lines {
                for (g, text) in line.glyphs.iter().zip(glyph_texts(&line.glyphs)) {
                    let (remap, to_uni) = used.entry(g.font).or_default();
                    let new = remap.remap(g.id);
                    if !text.is_empty() {
                        to_uni.entry(new).or_insert(text);
                    }
                }
            }
        }
    }
    let mut all = Vec::with_capacity(parts.len());
    for blocks in parts {
        let mut each = Vec::with_capacity(blocks.len());
        for (layout, left, top, width, paints) in blocks.iter() {
            let mut ops = String::new();
            debug_assert!(!paints.is_empty(), "a block has at least one paint");
            let paint_of = |look: u16| paints.get(look as usize).or(paints.first()).map(String::as_str).unwrap_or("");
            ops += &format!("BT\n{}\n", paint_of(0));
            let mut look = 0u16;
            // The font and scale the last Tf set.
            let mut current: Option<(FontId, f32)> = None;
            // The horizontal scale the last Tz set.
            let mut h_scale = 1.0f32;
            let mut baseline = top - layout.first_baseline();
            for line in &layout.lines {
                let stretch = layout.space_stretch(line, *width);
                // A stretched line fills the width from the indent.
                let x0 = if stretch > 0.0 {
                    left + if line.rtl || !line.first { 0.0 } else { layout.indent }
                } else {
                    left + layout.line_x(line, *width)
                };
                let mut spaces = 0.0;
                let spans = actual_spans(&line.glyphs, &mut used);
                let mut i = 0;
                while i < line.glyphs.len() {
                    let g = &line.glyphs[i];
                    let span = spans.iter().find(|s| s.0 == i);
                    if let Some((_, _, text)) = span {
                        let units: String = text.encode_utf16().map(|u| format!("{u:04X}")).collect();
                        ops += &format!("/Span <</ActualText <FEFF{units}>>> BDC\n");
                    }
                    // PDFium gives /ActualText the box of the span's first
                    // text object and says it again for later ones out of
                    // order: a span drawn alike on one baseline is one TJ.
                    let one = span.map(|s| &line.glyphs[s.0..=s.1]).filter(|run| {
                        run.len() > 1
                            && run.iter().all(|h| {
                                h.text != " "
                                    && (h.font, h.look) == (g.font, g.look)
                                    && (h.scale - g.scale).abs() < 1e-4
                                    && (h.h_scale - g.h_scale).abs() < 1e-4
                                    && (h.y - g.y).abs() < 1e-3
                            })
                    });
                    if g.text == " " {
                        // The space itself keeps its place; what follows moves on.
                        spaces += 1.0;
                    }
                    if current != Some((g.font, g.scale)) {
                        ops += &format!("/{} {} Tf\n", font_res(res, g.font), n(layout.size * g.scale));
                        current = Some((g.font, g.scale));
                    }
                    if g.look != look {
                        ops += &format!("{}\n", paint_of(g.look));
                        look = g.look;
                    }
                    if (g.h_scale - h_scale).abs() > 1e-4 {
                        ops += &format!("{} Tz\n", n(g.h_scale * 100.0));
                        h_scale = g.h_scale;
                    }
                    let shift = if g.text == " " { (spaces - 1.0) * stretch } else { spaces * stretch };
                    let at = |h: &Glyph| (n(x0 + h.x + shift), n(baseline + h.y));
                    if let Some(run) = one {
                        // Each number takes the pen from where the glyph
                        // before leaves it to the next glyph's place.
                        let em = layout.size * g.scale * g.h_scale;
                        let mut tj = String::new();
                        for (k, h) in run.iter().enumerate() {
                            if k > 0 {
                                let prev = &run[k - 1];
                                let pen = prev.x + advance(prev.font, prev.id) * em;
                                tj += &format!(" {} ", n(-(h.x - pen) * 1000.0 / em));
                            }
                            tj += &format!("<{:04X}>", used.entry(h.font).or_default().0.remap(h.id));
                        }
                        let (x, y) = at(g);
                        ops += &format!("1 0 0 1 {x} {y} Tm [{tj}] TJ\n");
                        i += run.len();
                    } else {
                        let new = used.entry(g.font).or_default().0.remap(g.id);
                        let (x, y) = at(g);
                        ops += &format!("1 0 0 1 {x} {y} Tm <{new:04X}> Tj\n");
                        i += 1;
                    }
                    if spans.iter().any(|s| s.1 == i - 1) {
                        ops += "EMC\n";
                    }
                }
                baseline -= layout.leading;
            }
            // Tz outlives the text object: put back.
            if (h_scale - 1.0).abs() > 1e-4 {
                ops += "100 Tz\n";
            }
            ops += "ET\n";
            each.push(ops);
        }
        all.push(each);
    }
    let fonts =
        used.iter().map(|(id, (remap, to_uni))| (font_res(res, *id), subset_font(*id, remap, to_uni))).collect();
    (all, fonts)
}

/// Each glyph's text for the ToUnicode map. A cluster of several glyphs
/// shares its text out by the font's own map: a glyph takes the characters
/// that map to it (a letter, a point, a vowel sign), and what is left goes
/// to the first glyph that took nothing (a ligature, a reph), else to the
/// one that took the cluster's first character. Right to left, a point
/// drawn before its letter so maps to the point, not to the whole cluster.
fn glyph_texts(glyphs: &[Glyph]) -> Vec<String> {
    let mut out: Vec<String> = glyphs.iter().map(|g| g.text.clone()).collect();
    let mut i = 0;
    while i < glyphs.len() {
        let mut j = i + 1;
        while j < glyphs.len() && glyphs[j].cluster == glyphs[i].cluster {
            j += 1;
        }
        let text: String = glyphs[i..j].iter().map(|g| g.text.as_str()).collect();
        if j - i > 1 && text.chars().count() > 1 {
            let mut took: Vec<Vec<usize>> = vec![Vec::new(); j - i];
            let mut taken = vec![false; text.chars().count()];
            for (k, g) in glyphs[i..j].iter().enumerate() {
                let face = &get(g.font).face;
                let hit = text
                    .chars()
                    .enumerate()
                    .find(|&(c, ch)| !taken[c] && face.glyph_index(ch) == Some(ttf_parser::GlyphId(g.id)));
                if let Some((c, _)) = hit {
                    taken[c] = true;
                    took[k].push(c);
                }
            }
            if taken.iter().any(|&t| t) {
                let home = took.iter().position(Vec::is_empty).or_else(|| took.iter().position(|t| t.contains(&0)));
                let home = home.unwrap_or(0);
                for (c, t) in taken.iter().enumerate() {
                    if !t {
                        took[home].push(c);
                    }
                }
                let chars: Vec<char> = text.chars().collect();
                for (k, t) in took.iter_mut().enumerate() {
                    t.sort_unstable();
                    out[i + k] = t.iter().map(|&c| chars[c]).collect();
                }
            }
        }
        i = j;
    }
    out
}

/// The clusters of a line (glyphs next to each other with one cluster
/// offset) whose glyphs do not read back as their text (NFC) through the
/// ToUnicode maps in `used`: first glyph, last glyph and the text. A reader
/// takes a right-to-left cluster's glyphs from the right.
fn actual_spans(
    glyphs: &[Glyph],
    used: &mut BTreeMap<FontId, (subsetter::GlyphRemapper, BTreeMap<u16, String>)>,
) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < glyphs.len() {
        let mut j = i + 1;
        while j < glyphs.len() && glyphs[j].cluster == glyphs[i].cluster {
            j += 1;
        }
        let text: String = glyphs[i..j].iter().map(|g| g.text.as_str()).collect();
        let mapped: Vec<String> = glyphs[i..j]
            .iter()
            .map(|g| {
                let (remap, to_uni) = used.entry(g.font).or_default();
                // A glyph with no entry reads as U+FFFD.
                to_uni.get(&remap.remap(g.id)).cloned().unwrap_or_else(|| "\u{FFFD}".into())
            })
            .collect();
        let rtl = text.chars().find_map(|c| match unicode_bidi::bidi_class(c) {
            unicode_bidi::BidiClass::R | unicode_bidi::BidiClass::AL => Some(true),
            unicode_bidi::BidiClass::L => Some(false),
            _ => None,
        });
        let reads: String = if rtl == Some(true) { mapped.iter().rev().cloned().collect() } else { mapped.concat() };
        // Marks read back in another order are the same text (a letter
        // with its point drawn as one glyph, another point after it).
        let same = || {
            use unicode_normalization::UnicodeNormalization;
            reads.nfc().eq(text.nfc())
        };
        if !text.trim().is_empty() && reads != text && !same() {
            out.push((i, j - 1, text));
        }
        i = j;
    }
    out
}

fn n(v: f32) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() { "0".into() } else { s.into() }
}

#[cfg(test)]
mod tests {

    #[test]
    fn layout_lines_carry_byte_ranges() {
        let style = Style { size: 10.0, ..Style::default() };
        let ranges = |text: &str, width: f32| -> Vec<std::ops::Range<usize>> {
            layout_with(text, &style, width).lines.into_iter().map(|l| l.range).collect()
        };
        // Paragraphs, an empty line and a trailing space: the break is no line's.
        assert_eq!(ranges("a \n\nb", 0.0), vec![0..2, 3..3, 4..5]);
        assert_eq!(ranges("a\r\nb", 0.0), vec![0..1, 3..4]);
        // A wrapped line ends before the space it was broken at.
        let wrapped = ranges("one two three four five six", 40.0);
        assert!(wrapped.len() > 1, "{wrapped:?}");
        assert_eq!(wrapped[0].start, 0);
        assert!(wrapped.windows(2).all(|w| w[0].end + 1 == w[1].start), "{wrapped:?}");
        assert_eq!(wrapped.last().unwrap().end, 27);
    }
    #[test]
    fn indent_and_justify() {
        let style = Style { size: 10.0, align: Align::Justify, indent: 20.0, ..Style::default() };
        let text = "one two three four five six seven eight nine ten eleven twelve";
        let lay = layout_with(text, &style, 120.0);
        assert!(lay.lines.len() >= 3);
        assert!(lay.lines[0].first && !lay.lines[0].last);
        assert!(lay.lines.last().unwrap().last && !lay.lines[1].first);
        // The first line has 20 points less room.
        assert!(lay.lines[0].width <= 100.0 + 0.01, "{}", lay.lines[0].width);
        assert_eq!(lay.line_x(&lay.lines[0], 120.0), 20.0);
        // Lines but the last are stretched to the width; the last is not.
        for line in &lay.lines[..lay.lines.len() - 1] {
            let spaces = line.glyphs.iter().filter(|g| g.text == " ").count() as f32;
            let indent = if line.first { 20.0 } else { 0.0 };
            let filled = indent + line.width + spaces * lay.space_stretch(line, 120.0);
            assert!((filled - 120.0).abs() < 0.01, "{filled}");
        }
        assert_eq!(lay.space_stretch(lay.lines.last().unwrap(), 120.0), 0.0);
    }
    use super::*;

    #[test]
    fn plex_metrics_are_read() {
        let x = x_height(DEFAULT_FONT);
        assert!(x > 0.4 && x < 0.6, "{x}");
        let h = alef_height(DEFAULT_FONT).expect("plex has alef");
        assert!(h > 0.5 && h < 0.9, "{h}");
        assert!(has(DEFAULT_FONT, 'x') && !has(DEFAULT_FONT, '\u{4E2D}'));
    }

    #[test]
    fn arabic_is_shaped_and_reads_right_to_left() {
        let l = layout("مرحبا", 12.0, 0.0);
        assert_eq!(l.lines.len(), 1);
        let line = &l.lines[0];
        assert!(line.rtl);
        // Joined forms: the first letter (mim) is drawn last, at the right,
        // and its glyph differs from the isolated form.
        let isolated = shape_text("م", true, 12.0, DEFAULT_FONT).0[0].id;
        let rightmost = line.glyphs.iter().max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        assert_eq!(rightmost.text, "م");
        assert_ne!(rightmost.id, isolated, "initial form, not isolated");
    }

    #[test]
    fn mixed_text_keeps_latin_left_to_right() {
        let l = layout("نص PDF هنا", 12.0, 0.0);
        let line = &l.lines[0];
        assert!(line.rtl);
        // "PDF" stays in reading order P, D, F from left to right.
        let pos = |t: &str| line.glyphs.iter().find(|g| g.text == t).unwrap().x;
        assert!(pos("P") < pos("D") && pos("D") < pos("F"));
        // The first Arabic word is to the right of the Latin.
        assert!(pos("ص") > pos("F"), "first word (ending in sad) is right of the Latin");
        assert!(pos("ه") < pos("P"), "last word (starting with heh) is left of the Latin");
    }

    #[test]
    fn wraps_at_spaces_and_inside_long_words() {
        let l = layout("one two three four five", 10.0, 40.0);
        assert!(l.lines.len() > 2);
        assert!(
            l.lines.iter().all(|line| line.width <= 40.5),
            "{:?}",
            l.lines.iter().map(|x| x.width).collect::<Vec<_>>()
        );
        let long = layout("abcdefghijklmnopqrstuvwxyz", 10.0, 30.0);
        assert!(long.lines.len() > 3);
        let paras = layout("a\nb\n\nc", 10.0, 0.0);
        assert_eq!(paras.lines.len(), 4);
    }

    #[test]
    fn pdf_text_subsets_and_maps_back_to_unicode() {
        let l = layout("سلام hi", 14.0, 0.0);
        let t = pdf_text(&[(&l, 10.0, 100.0, 200.0, &[paint([0.0; 3])])], "F0");
        assert!(t.ops.contains("/F0 14 Tf") && t.ops.contains("Tj"));
        assert!(t.font.program.len() < FONT_DATA.len() / 4, "subset is small: {}", t.font.program.len());
        let cmap = String::from_utf8(t.font.to_unicode.clone()).unwrap();
        assert!(cmap.contains("<0068>"), "h maps back");
        assert!(cmap.contains("<0633>"), "seen maps back");
        assert!(t.font.base_font.ends_with("+IBMPlexSansArabic"));
        assert_eq!(t.font.widths[0].0, 0);
    }

    #[test]
    fn bold_is_its_own_font_and_alignment_and_direction_hold() {
        let style = Style { font: DEFAULT_BOLD, size: 12.0, align: Align::Center, ..Style::default() };
        let l = layout_with("Hello", &style, 0.0);
        assert!(l.lines[0].glyphs.iter().all(|g| g.font == DEFAULT_BOLD));
        let (ops, fonts) = pdf_text_fonts(&[&[(&l, 0.0, 100.0, 100.0, &[paint([0.0; 3])])]], "F");
        assert_eq!(fonts.len(), 1);
        assert_eq!(fonts[0].0, "F_1");
        assert!(fonts[0].1.base_font.ends_with("+IBMPlexSansArabicBold"), "{}", fonts[0].1.base_font);
        // Centred: the first glyph starts at half the spare width.
        let x0 = (100.0 - l.lines[0].width) / 2.0;
        assert!(ops[0].contains(&format!("1 0 0 1 {} ", n(x0))), "{}", ops[0]);
        // A Latin word set right to left on purpose keeps its letters in order
        // but the line is right-aligned.
        let rtl = layout_with("abc", &Style { rtl: Some(true), ..Style::default() }, 0.0);
        assert!(rtl.lines[0].rtl);
    }

    #[test]
    fn layout_runs_without_spans_is_layout_with() {
        let samples = [
            "The quick brown fox jumps over the lazy dog",
            "مرحبا بالعالم كيف حالك اليوم",
            "نص PDF هنا and more words",
        ];
        for text in samples {
            for width in [0.0, 120.0] {
                let style = Style { size: 11.0, ..Style::default() };
                assert_eq!(
                    layout_runs(text, &[], &style, width),
                    layout_with(text, &style, width),
                    "{text} at {width}"
                );
            }
        }
    }

    #[test]
    fn a_span_is_shaped_in_its_font_and_scale() {
        let text = "one two three";
        let style = Style { size: 10.0, ..Style::default() };
        let plain = layout_runs(text, &[], &style, 0.0);
        let span = FontSpan { range: 4..7, font: DEFAULT_BOLD, scale: 1.1, rise: 0.0, look: 0, h_scale: 1.0 };
        let l = layout_runs(text, &[span], &style, 0.0);
        let line = &l.lines[0];
        let bold: String = line.glyphs.iter().filter(|g| g.font == DEFAULT_BOLD).map(|g| g.text.as_str()).collect();
        assert_eq!(bold, "two");
        assert!(line.glyphs.iter().filter(|g| g.font == DEFAULT_BOLD).all(|g| (g.scale - 1.1).abs() < 1e-6));
        assert!(line.width > plain.lines[0].width, "{} > {}", line.width, plain.lines[0].width);
        // Written at the span's size.
        let (ops, _) = pdf_text_fonts(&[&[(&l, 0.0, 100.0, 200.0, &[paint([0.0; 3])])]], "F");
        assert!(ops[0].contains("/F_1 11 Tf") && ops[0].contains("/F 10 Tf"), "{}", ops[0]);
    }

    #[test]
    fn a_look_cut_inside_an_arabic_word_keeps_its_joins() {
        // يكتب with its middle letters in a look of their own.
        let text = "\u{64A}\u{643}\u{62A}\u{628}";
        let mid = 2..6;
        let style = Style { size: 10.0, ..Style::default() };
        let ids = |l: &Layout| l.lines[0].glyphs.iter().map(|g| g.id).collect::<Vec<u16>>();
        let plain = layout_runs(text, &[], &style, 0.0);
        // A colour only: the same glyphs, the middle ones in look 1.
        let colour = FontSpan { range: mid.clone(), font: DEFAULT_FONT, scale: 1.0, rise: 0.0, look: 1, h_scale: 1.0 };
        let l = layout_runs(text, &[colour], &style, 0.0);
        assert_eq!(ids(&l), ids(&plain));
        for g in &l.lines[0].glyphs {
            assert_eq!(g.look == 1, mid.contains(&g.cluster), "{g:?}");
        }
        // Another size: shaped apart, but with the letters around as context.
        let small = FontSpan { range: mid, font: DEFAULT_FONT, scale: 0.65, rise: 0.0, look: 1, h_scale: 1.0 };
        let l = layout_runs(text, &[small], &style, 0.0);
        assert_eq!(ids(&l), ids(&plain));
    }

    #[test]
    fn a_span_rise_lifts_its_glyphs() {
        let style = Style { size: 10.0, ..Style::default() };
        let plain = layout_runs("one two three", &[], &style, 0.0);
        let span = FontSpan { range: 4..7, font: DEFAULT_FONT, scale: 1.0, rise: 4.0, look: 0, h_scale: 1.0 };
        let l = layout_runs("one two three", &[span], &style, 0.0);
        for (a, b) in l.lines[0].glyphs.iter().zip(&plain.lines[0].glyphs) {
            let inside = (4..7).contains(&a.cluster);
            let want = b.y + if inside { 4.0 } else { 0.0 };
            assert!((a.y - want).abs() < 1e-4, "{} {} {}", a.text, a.y, want);
        }
    }

    #[test]
    fn a_span_scale_narrows_its_glyphs_and_writes_tz() {
        let style = Style { size: 10.0, ..Style::default() };
        let plain = layout_runs("one two three", &[], &style, 0.0);
        let span = FontSpan { range: 4..7, font: DEFAULT_FONT, scale: 1.0, rise: 0.0, look: 0, h_scale: 0.8 };
        let l = layout_runs("one two three", &[span], &style, 0.0);
        let x = |lay: &Layout, c: usize| lay.lines[0].glyphs.iter().find(|g| g.cluster == c).unwrap().x;
        // "two" is 0.8 as wide: what follows moves left by a fifth of it.
        let two = x(&plain, 7) - x(&plain, 4);
        assert!((x(&l, 7) - x(&l, 4) - 0.8 * two).abs() < 1e-3);
        assert!((x(&l, 8) - (x(&plain, 8) - 0.2 * two)).abs() < 1e-3);
        let paints = [paint([0.0; 3])];
        let (ops, _) = pdf_text_fonts(&[&[(&l, 0.0, 100.0, 200.0, &paints[..])]], "F");
        let lines: Vec<&str> = ops[0].lines().collect();
        let tz: Vec<&&str> = lines.iter().filter(|x| x.ends_with("Tz")).collect();
        assert_eq!(tz, [&"80 Tz", &"100 Tz"], "{}", ops[0]);
        // No scale, no Tz.
        let (ops, _) = pdf_text_fonts(&[&[(&plain, 0.0, 100.0, 200.0, &paints[..])]], "F");
        assert!(!ops[0].contains("Tz"));
    }

    #[test]
    fn paints_switch_per_look() {
        let style = Style { size: 10.0, ..Style::default() };
        let span = FontSpan { range: 3..6, font: DEFAULT_FONT, scale: 1.0, rise: 0.0, look: 1, h_scale: 1.0 };
        let l = layout_runs("abcdefg", &[span], &style, 0.0);
        let paints = [paint([0.0; 3]), paint([1.0, 0.0, 0.0])];
        let (ops, _) = pdf_text_fonts(&[&[(&l, 0.0, 100.0, 200.0, &paints[..])]], "F");
        let lines: Vec<&str> = ops[0].lines().collect();
        let at = |p: &str| lines.iter().position(|x| *x == p).unwrap();
        assert_eq!(lines[1], "0 0 0 rg");
        assert_eq!(lines.iter().filter(|x| **x == "1 0 0 rg").count(), 1);
        // Three Tj before the red paint, three after the second black one.
        let tj = |a: usize, b: usize| lines[a..b].iter().filter(|x| x.ends_with("Tj")).count();
        let red = at("1 0 0 rg");
        let back = lines.iter().rposition(|x| *x == "0 0 0 rg").unwrap();
        assert!(back > red);
        assert_eq!((tj(0, red), tj(red, back), tj(back, lines.len())), (3, 3, 1));
    }

    #[test]
    fn one_paint_blocks_write_the_same_bytes() {
        let l = layout("Hi a", 10.0, 0.0);
        let paints = [paint([0.1, 0.0, 1.0])];
        let (ops, _) = pdf_text_fonts(&[&[(&l, 5.0, 100.0, 200.0, &paints[..])]], "F");
        let want = concat!(
            "BT|0.1 0 1 rg|/F 10 Tf|1 0 0 1 5 89.15 Tm <0001> Tj|1 0 0 1 12.07 89.15 Tm <0002> Tj|",
            "1 0 0 1 14.57 89.15 Tm <0003> Tj|1 0 0 1 16.93 89.15 Tm <0004> Tj|ET|"
        );
        assert_eq!(ops[0].replace('\n', "|"), want);
    }

    #[test]
    fn glyphs_carry_their_cluster() {
        let text = "ab \u{644}\u{627}";
        let l = layout_runs(text, &[], &Style::default(), 0.0);
        let glyphs = &l.lines[0].glyphs;
        assert!(glyphs.iter().all(|g| text.is_char_boundary(g.cluster) && g.cluster < text.len()), "{glyphs:?}");
        // Lam and alef are drawn as one glyph, the cluster of the lam.
        let lig: Vec<&Glyph> = glyphs.iter().filter(|g| g.text == "\u{644}\u{627}").collect();
        assert_eq!(lig.len(), 1, "{glyphs:?}");
        assert_eq!(lig[0].cluster, 3);
    }

    #[test]
    fn an_installed_face_is_embedded_under_its_family_and_style() {
        // Every installed face read as bold (Semibold and Black too): the
        // subset's name is its family, then -Bold.
        let faces = system::fonts();
        for face in faces.iter().filter(|f| f.bold && !f.italic) {
            let Ok(id) = load(&face.path, face.index) else { continue };
            let l = layout_with("ab", &Style { font: id, ..Style::default() }, 0.0);
            let (_, pdf) = pdf_text_fonts(&[&[(&l, 0.0, 100.0, 100.0, &[paint([0.0; 3])])]], "F");
            let family: String = face.family.chars().filter(char::is_ascii_alphanumeric).collect();
            let base = &pdf.iter().find(|(r, _)| *r == font_res("F", id)).unwrap().1.base_font;
            let (tag, name) = base.split_once('+').unwrap();
            assert_eq!(tag.len(), 6);
            assert!(name.ends_with("-Bold") || name.ends_with("-BoldItalic"), "{base} for {:?}", face.path);
            assert!(name.to_ascii_lowercase().starts_with(&family.to_ascii_lowercase()), "{base} for {}", face.family);
        }
        // The bundled font keeps the name earlier versions wrote.
        assert_eq!(get(DEFAULT_FONT).name, FONT_NAME);
    }

    #[test]
    fn a_clusters_text_is_shared_out_by_the_fonts_map() {
        let face = &get(DEFAULT_FONT).face;
        let id = |c: char| face.glyph_index(c).unwrap().0;
        let glyph = |id: u16, text: &str, x: f32| Glyph {
            id,
            font: DEFAULT_FONT,
            x,
            y: 0.0,
            text: text.into(),
            scale: 1.0,
            cluster: 0,
            look: 0,
            h_scale: 1.0,
        };
        // Right to left the mark is drawn first and the shaper gives it the
        // whole cluster; the map gives each glyph its own letter.
        let (beh, fatha) = ('\u{628}', '\u{64E}');
        let cluster = [glyph(id(fatha), &format!("{beh}{fatha}"), 0.0), glyph(id(beh), "", 0.0)];
        assert_eq!(glyph_texts(&cluster), [fatha.to_string(), beh.to_string()]);
        // Through that map it reads back as its text: no /ActualText.
        let mut used: BTreeMap<FontId, (subsetter::GlyphRemapper, BTreeMap<u16, String>)> = BTreeMap::new();
        for (g, t) in cluster.iter().zip(glyph_texts(&cluster)) {
            let (remap, to_uni) = used.entry(g.font).or_default();
            let new = remap.remap(g.id);
            to_uni.insert(new, t);
        }
        assert!(actual_spans(&cluster, &mut used).is_empty());
        // A glyph that maps to none of the letters (a ligature) takes what is left.
        let lig = [glyph(0, "abc", 0.0), glyph(id('c'), "", 5.0)];
        assert_eq!(glyph_texts(&lig), ["ab".to_string(), "c".to_string()]);
    }

    #[test]
    fn a_span_is_one_text_object() {
        // A vowel sign drawn before its consonant (as Devanagari's i) reads
        // back otherwise: one /ActualText span, written as one TJ so PDFium
        // gives the text the whole cluster's box, once.
        let face = &get(DEFAULT_FONT).face;
        let id = |c: char| face.glyph_index(c).unwrap().0;
        let mut l = layout_with("ab", &Style::default(), 0.0);
        let g = l.lines[0].glyphs.clone();
        l.lines[0].glyphs = vec![
            Glyph { id: id('b'), text: "ab".into(), ..g[0].clone() },
            Glyph { id: id('a'), text: String::new(), x: g[1].x, ..g[0].clone() },
        ];
        let (ops, _) = pdf_text_fonts(&[&[(&l, 0.0, 100.0, 100.0, &[paint([0.0; 3])])]], "F");
        assert!(ops[0].contains("/Span <</ActualText <FEFF00610062>>> BDC\n"), "{}", ops[0]);
        assert_eq!(ops[0].matches(" TJ\n").count(), 1, "{}", ops[0]);
        assert_eq!(ops[0].matches(" Tj\n").count(), 0, "{}", ops[0]);
    }

    #[test]
    fn characters_a_font_lacks_come_from_plex() {
        // Arial has Arabic; a Latin-only system font shows the fallback. Use
        // whatever Latin-only TrueType font this machine has.
        let Some(face) = system::fonts().into_iter().find(|f| !f.arabic) else { return };
        let Ok(id) = load(&face.path, face.index) else { return };
        let l = layout_with("ab سلام", &Style { font: id, ..Style::default() }, 0.0);
        let fonts: std::collections::BTreeSet<FontId> = l.lines[0].glyphs.iter().map(|g| g.font).collect();
        assert!(fonts.contains(&id) && fonts.contains(&DEFAULT_FONT), "{fonts:?}");
        let (_, pdf) = pdf_text_fonts(&[&[(&l, 0.0, 100.0, 100.0, &[paint([0.0; 3])])]], "F");
        assert_eq!(pdf.len(), 2);
    }
}
