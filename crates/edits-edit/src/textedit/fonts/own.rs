//! The file's own font for edited text, with the kerns and ligatures the
//! page uses.

use std::collections::HashMap;
use std::sync::Arc;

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
}

/// The own font is used when it covers at least this share of the new
/// text's characters other than spaces; below it the block takes an
/// installed family, so a rewrite does not become a patchwork of faces.
pub(crate) const OWN_SHARE: f32 = 0.5;

/// The share of `text`'s characters other than whitespace that the own
/// font can set (`OwnSource`); 1.0 for text with none.
pub(crate) fn own_share(own: &OwnFont, text: &str) -> f32 {
    let (mut all, mut set) = (0usize, 0usize);
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        all += 1;
        if own.covers(c) {
            set += 1;
        }
    }
    if all == 0 { 1.0 } else { set as f32 / all as f32 }
}

/// The file's own font as the first source of the fallback chain.
pub(crate) struct OwnSource(pub(crate) Arc<OwnFont>);

impl super::FontSource for OwnSource {
    fn covers(&self, ch: char, _ctx: &super::Context) -> super::Coverage {
        if self.0.covers(ch) { super::Coverage::Covered } else { super::Coverage::Missing }
    }

    fn face(&self) -> super::FaceRef {
        super::FaceRef::Own(self.0.clone())
    }
}

/// The page's fonts by the glyphs that were drawn in them, read once each.
pub(crate) struct OwnFonts<'a> {
    pub(crate) c: &'a PageContent,
    pub(crate) read: HashMap<Ref, Option<Arc<OwnFont>>>,
}

impl<'a> OwnFonts<'a> {
    pub(crate) fn new(c: &'a PageContent) -> Self {
        OwnFonts { c, read: HashMap::new() }
    }

    /// The font of glyph `k`, when its program can be used.
    pub(crate) fn get<S: crate::pdf::Source>(
        &mut self,
        f: &crate::pdf::PdfFile<S>,
        k: [u32; 3],
    ) -> Option<Arc<OwnFont>> {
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
                    x_height: crate::content::program::x_height(f, &run.font)
                        .or_else(|| crate::content::base14::x_height(&run.font.name)),
                    alef_height: crate::content::program::alef_height(f, &run.font),
                }))
            })
            .clone()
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
    /// The own font draws `ch`. Letters of joining scripts are not taken
    /// until their forms are learned (stage 5).
    pub(crate) fn covers(&self, ch: char) -> bool {
        self.chars.contains_key(&ch) && !edits_text::joins(ch)
    }

    /// `text` can be set in this font: every character but spaces is in it.
    pub(crate) fn sets(&self, text: &str) -> bool {
        text.chars().all(|c| c.is_whitespace() || self.chars.contains_key(&c))
    }

    pub(crate) fn advance(&self, code: u32, size: f32) -> f32 {
        self.font.width(code) as f32 * size * self.h_scale
    }

    pub(crate) fn space(&self, size: f32) -> f32 {
        match self.chars.get(&' ') {
            Some(&c) if self.font.width(c) > 0.0 => self.advance(c, size),
            _ => 0.25 * size * self.h_scale,
        }
    }
}
