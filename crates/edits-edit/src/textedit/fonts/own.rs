//! The file's own font for edited text, with the kerns and ligatures the
//! page uses.

use std::collections::HashMap;
use std::sync::Arc;

use super::forms::{self, FormTable};
use crate::content::layout::Line;
use crate::content::{PageContent, StreamId};
use crate::pdf::Ref;

/// The file's own font for edited text: its resource name on the page,
/// the characters it can draw with their codes, and the font.
pub(crate) struct OwnFont {
    pub(crate) key: Vec<u8>,
    pub(crate) font: Arc<crate::content::Font>,
    pub(crate) chars: HashMap<char, u32>,
    pub(crate) h_scale: f32,
    /// Kerning between two codes, as a share of the size, learned from how
    /// the page itself places them (TeX and Word kern; /Widths do not say).
    pub(crate) kerns: Kerns,
    /// Ligatures the page uses ("fi", "ffl"), longest first.
    pub(crate) ligatures: Ligatures,
    /// Heights of 'x' and of the alef, as shares of the em, when known:
    /// fallback faces are scaled to match them.
    pub(crate) x_height: Option<f32>,
    pub(crate) alef_height: Option<f32>,
    /// The Arabic letter forms the page draws in this font (None when it
    /// draws none).
    pub forms: Option<Arc<FormTable>>,
    /// Words shaped so far (`shape`), so each is shaped once while the font
    /// is in use (a block is set again on every key).
    pub(crate) shaped: ShapeCache,
    /// A code the font's map names a space that moves the pen and draws
    /// nothing (`program::Drawable::space`; a subset's space glyph has no
    /// outline, so `chars` often lacks it). Lines put in visual order write
    /// their spaces with it, so readers find the words; with none, their
    /// gaps are left blank. A code named a space that draws ink is never it.
    pub(crate) space: Option<u32>,
}

/// Shaped words by their text: None when the forms cannot set the word.
pub(crate) type ShapeCache = std::sync::Mutex<HashMap<String, Option<Arc<OwnShaped>>>>;

/// A word as `OwnFont::shape` sets it, and whether its codes read back as
/// its text (through the font's map, `letters` and reading order); one that
/// does not is written inside /ActualText.
#[derive(Debug)]
pub(crate) struct OwnShaped {
    pub(crate) shaped: forms::Shaped,
    pub(crate) reads_back: bool,
}

/// Words the cache keeps at most; past it, it starts again.
const SHAPED_MAX: usize = 4096;

/// Invisible direction marks (LRM, RLM, ALM): they draw nothing and take no
/// part in joining, so a word is shaped without them.
fn bidi_mark(c: char) -> bool {
    matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}')
}

/// The own font is used when it covers at least this share of the new
/// text's characters other than spaces; below it the block takes an
/// installed family, so a rewrite does not become a patchwork of faces.
pub(crate) const OWN_SHARE: f32 = 0.5;

/// Of `text`'s characters other than whitespace: how many there are, and
/// how many the own font sets (as `OwnSource` does: each word of a joining
/// script whole or not at all, when the font's forms answer for it).
pub(crate) fn own_count(own: &OwnFont, text: &str) -> (usize, usize) {
    let (mut all, mut set) = (0usize, 0usize);
    for u in edits_text::units(text) {
        let unit = &text[u];
        let n = unit.chars().filter(|c| !c.is_whitespace()).count();
        all += n;
        match own.covers_word(unit, super::script_of_unit(unit)) {
            Some(true) => set += n,
            Some(false) => {}
            None => set += unit.chars().filter(|&c| !c.is_whitespace() && own.covers(c)).count(),
        }
    }
    (all, set)
}

/// The share of `text`'s characters other than whitespace that the own
/// font can set (`own_count`); 1.0 for text with none.
pub(crate) fn own_share(own: &OwnFont, text: &str) -> f32 {
    let (all, set) = own_count(own, text);
    if all == 0 { 1.0 } else { set as f32 / all as f32 }
}

/// The file's own font as the first source of the fallback chain. It
/// answers for whole Arabic words from the forms the page shows
/// (`OwnFont::covers_word`).
pub(crate) struct OwnSource {
    pub(crate) own: Arc<OwnFont>,
}

impl super::FontSource for OwnSource {
    fn covers(&self, ch: char, _ctx: &super::Context) -> super::Coverage {
        if self.own.covers(ch) { super::Coverage::Covered } else { super::Coverage::Missing }
    }

    fn covers_word(&self, ctx: &super::Context) -> Option<super::Coverage> {
        let covered = self.own.covers_word(ctx.unit, ctx.script)?;
        Some(if covered { super::Coverage::Covered } else { super::Coverage::Missing })
    }

    fn face(&self) -> super::FaceRef {
        super::FaceRef::Own(self.own.clone())
    }
}

/// Own fonts read from the base file, kept by the session across calls
/// (`OwnFonts::cached`): by base page, font object, resource name and
/// horizontal scale, which is all an `OwnFont` depends on. The base file
/// does not change between saves; the session starts it again when it does.
#[derive(Default)]
pub(crate) struct OwnCache {
    fonts: std::sync::Mutex<HashMap<OwnKey, Option<Arc<OwnFont>>>>,
}

/// An `OwnCache` entry's key: base page, font object, resource name and
/// horizontal scale (its bits).
type OwnKey = (u32, Ref, Vec<u8>, u32);

impl OwnCache {
    /// How many fonts are kept (for tests).
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.fonts.lock().map_or(0, |m| m.len())
    }
}

/// The page's fonts by the glyphs that were drawn in them, read once each,
/// and the page's lines (laid out once when a font draws Arabic). Forms are
/// always learned from the page's own layout (`layout(c).lines`), so a font
/// is the same whoever reads it first.
pub(crate) struct OwnFonts<'a> {
    pub(crate) c: &'a PageContent,
    pub(crate) read: HashMap<Ref, Option<Arc<OwnFont>>>,
    lines: Option<Vec<Line>>,
    /// The session's cache and the page's number in the base file.
    cache: Option<(&'a OwnCache, u32)>,
}

impl<'a> OwnFonts<'a> {
    /// The page's fonts read without the session's cache (for tests).
    #[cfg(test)]
    pub(crate) fn new(c: &'a PageContent) -> Self {
        OwnFonts { c, read: HashMap::new(), lines: None, cache: None }
    }

    /// As `new` for base page `page` (whose content `c` is), reading fonts
    /// through the session's `cache`: each is read and learned once.
    pub(crate) fn cached(c: &'a PageContent, cache: &'a OwnCache, page: u32) -> Self {
        OwnFonts { c, read: HashMap::new(), lines: None, cache: Some((cache, page)) }
    }

    /// The letter forms the page draws in font `r`; the page is laid out
    /// only for a font that draws Arabic.
    fn forms(&mut self, r: Ref) -> Option<Arc<FormTable>> {
        let arabic = self
            .c
            .runs()
            .filter(|run| run.font.dict == Some(r))
            .flat_map(|run| run.glyphs.iter())
            .any(|g| g.text.chars().any(|ch| forms::joining(ch) != forms::Joining::None));
        if !arabic {
            return None;
        }
        let c = self.c;
        let lines = self.lines.get_or_insert_with(|| crate::content::layout::layout(c).lines);
        FormTable::learn(c, lines, r).map(Arc::new)
    }

    /// The font of glyph `k`, when its program can be used.
    pub(crate) fn get<S: crate::pdf::Source>(
        &mut self,
        f: &crate::pdf::PdfFile<S>,
        k: [u32; 3],
    ) -> Option<Arc<OwnFont>> {
        let c = self.c;
        let run = c.runs().find(|r| {
            matches!(r.src.stream, StreamId::Page(s) if s as u32 == k[0]) && r.src.ops.start as u32 == k[1]
        })?;
        if run.font_key.is_empty() {
            return None;
        }
        let r = run.font.dict?;
        if let Some(o) = self.read.get(&r) {
            return o.clone();
        }
        let key = self.cache.map(|(_, page)| (page, r, run.font_key.clone(), (run.state.h_scale as f32).to_bits()));
        if let (Some((cache, _)), Some(key)) = (self.cache, &key)
            && let Some(o) = cache.fonts.lock().ok().and_then(|m| m.get(key).cloned())
        {
            self.read.insert(r, o.clone());
            return o;
        }
        let own = crate::content::program::drawable(f, &run.font).map(|d| {
            let chars = d.chars;
            let (kerns, ligatures) = learn_spacing(c, r);
            let forms = self.forms(r);
            Arc::new(OwnFont {
                key: run.font_key.clone(),
                font: run.font.clone(),
                chars,
                h_scale: run.state.h_scale as f32,
                kerns,
                ligatures,
                x_height: crate::content::program::x_height(f, &run.font)
                    .or_else(|| crate::content::base14::x_height(&run.font.name)),
                alef_height: crate::content::program::alef_height(f, &run.font),
                forms,
                shaped: Default::default(),
                space: d.space,
            })
        });
        if let (Some((cache, _)), Some(key)) = (self.cache, key)
            && let Ok(mut m) = cache.fonts.lock()
        {
            m.insert(key, own.clone());
        }
        self.read.insert(r, own.clone());
        own
    }
}

/// Kerning between pairs of codes, as a share of the size.
pub(crate) type Kerns = HashMap<(u32, u32), f32>;

/// Ligatures by the characters they stand for, longest first.
pub(crate) type Ligatures = Vec<(Vec<char>, u32)>;

/// Kerning pairs and ligatures of font `r` as the page uses them. A pair's
/// kern is the most common gap between the two glyphs beyond the first's
/// advance, within one text operator, as a share of the size.
pub(crate) fn learn_spacing(c: &PageContent, r: Ref) -> (Kerns, Ligatures) {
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
    /// The own font draws `ch`. Letters of joining scripts are never taken
    /// one by one: they take their forms from their word
    /// (`covers_word`).
    pub(crate) fn covers(&self, ch: char) -> bool {
        self.chars.contains_key(&ch) && !edits_text::joins(ch)
    }

    /// Whether the forms the page shows set `word`, a word of joining
    /// letters in `script` (its first script, `script_of_unit`), whole
    /// (`FormTable::shape`). None when the font learned no forms, or the
    /// word is not Arabic: it has no joining letter, or one of another
    /// script (the forms say nothing of those).
    pub(crate) fn covers_word(&self, word: &str, script: edits_text::Script) -> Option<bool> {
        if self.forms.is_none() || script != edits_text::Script::Arabic {
            return None;
        }
        let mut joining = word.chars().filter(|&c| edits_text::joins(c)).peekable();
        joining.peek()?;
        if !joining.all(|c| edits_text::script_of(c) == edits_text::Script::Arabic) {
            return None;
        }
        Some(self.shape(word).is_some())
    }

    /// `word` as the forms the page shows draw it in this font
    /// (`FormTable::shape`): None when the font learned no forms or one
    /// piece is missing. Direction marks in the word draw nothing (the
    /// edges keep the word's own byte offsets). Each word is shaped once.
    pub(crate) fn shape(&self, word: &str) -> Option<Arc<OwnShaped>> {
        let forms = self.forms.as_ref()?;
        if let Ok(cache) = self.shaped.lock()
            && let Some(hit) = cache.get(word)
        {
            return hit.clone();
        }
        let widths = |code: u32| self.font.width(code) as f32;
        let ink = |code: u32| self.font.mark_ink.get(&code).copied();
        let out = if word.chars().any(bidi_mark) {
            // The word without its marks, and each kept byte's place in it.
            let mut bare = String::with_capacity(word.len());
            let mut at: Vec<usize> = Vec::with_capacity(word.len() + 1);
            for (b, c) in word.char_indices().filter(|&(_, c)| !bidi_mark(c)) {
                at.extend(b..b + c.len_utf8());
                bare.push(c);
            }
            at.push(word.len());
            forms.shape(&bare, &self.chars, &widths, &ink).map(|mut s| {
                for e in &mut s.edges {
                    e.0 = at.get(e.0).copied().unwrap_or(word.len());
                }
                s
            })
        } else {
            forms.shape(word, &self.chars, &widths, &ink)
        };
        let out = out.map(|shaped| {
            let reads_back = self.reads_back(&shaped, word);
            Arc::new(OwnShaped { shaped, reads_back })
        });
        if let Ok(mut cache) = self.shaped.lock() {
            if cache.len() >= SHAPED_MAX {
                cache.clear();
            }
            cache.insert(word.to_string(), out.clone());
        }
        out
    }

    /// The codes of `s` read back as `word`: each body glyph's text through
    /// the font's map (presentation forms as letters) with the text of the
    /// glyphs that ride on it, put in reading order as the reader does,
    /// in a right-to-left run (the word's own, as it was shaped).
    fn reads_back(&self, s: &forms::Shaped, word: &str) -> bool {
        use edits_text::script::{fold_presentation as letters, mirror};
        use unicode_bidi::{BidiInfo, Level};
        let mut units: Vec<String> = Vec::with_capacity(s.glyphs.len());
        for g in &s.glyphs {
            let t = letters(&self.font.text(g.code).unwrap_or_default());
            match units.last_mut() {
                Some(u) if !g.body => u.push_str(&t),
                _ => units.push(t),
            }
        }
        let joined = units.concat();
        let info = BidiInfo::new(&joined, Some(Level::rtl()));
        let mut at = 0;
        let levels: Vec<Level> = units
            .iter()
            .map(|u| {
                let l = info.levels.get(at).copied().unwrap_or(Level::rtl());
                at += u.len();
                l
            })
            .collect();
        let read: String = BidiInfo::reorder_visual(&levels)
            .into_iter()
            .map(|i| if levels[i].is_rtl() { units[i].chars().map(mirror).collect() } else { units[i].clone() })
            .collect();
        read == word
    }

    pub(crate) fn advance(&self, code: u32, size: f32) -> f32 {
        self.font.width(code) as f32 * size * self.h_scale
    }

    /// A space at `size`: its code's width, else a quarter of the size.
    /// `blank`: a space glyph with no outline counts (`OwnFont::space`), as
    /// lines in visual order write it.
    pub(crate) fn space(&self, size: f32, blank: bool) -> f32 {
        match self.space_code(blank) {
            Some(c) => self.advance(c, size),
            None => 0.25 * size * self.h_scale,
        }
    }

    /// The code a space is measured by (see `space`).
    pub(crate) fn space_code(&self, blank: bool) -> Option<u32> {
        let drawn = self.chars.get(&' ').copied().filter(|&c| self.font.width(c) > 0.0);
        drawn.or(if blank { self.space } else { None })
    }
}
