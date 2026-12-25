//! Fonts for edited text: the file's own (`own`), installed ones
//! (`installed`, `metric`, `script`), and the chain that picks one for each
//! piece of new text (`FontResolver`, spec 5.3).

pub(crate) mod forms;
pub(crate) mod installed;
pub(crate) mod metric;
pub(crate) mod own;
pub(crate) mod script;

use std::ops::Range;
use std::sync::Arc;

use edits_text::Script;

use self::installed::{Class, FamilySource, class_of};
use self::metric::metric_families;
use self::own::{OwnFont, OwnSource};
use super::spans::RunLook;
use crate::session::Substitution;

/// Whether a source can draw a character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Coverage {
    Covered,
    Missing,
}

/// What a source is asked about: the unit the character is in (a cluster,
/// or a whole word of a joining script), its script and the style.
pub(crate) struct Context<'a> {
    pub(crate) unit: &'a str,
    pub(crate) script: Script,
    // No source reads the style yet: faces are chosen per style already.
    #[allow(dead_code)]
    pub(crate) bold: bool,
    #[allow(dead_code)]
    pub(crate) italic: bool,
}

/// The face a source sets its letters in.
#[derive(Clone)]
pub(crate) enum FaceRef {
    Own(Arc<OwnFont>),
    Face { id: edits_text::FontId, family: String },
}

impl FaceRef {
    fn same(&self, other: &FaceRef) -> bool {
        match (self, other) {
            (FaceRef::Own(a), FaceRef::Own(b)) => Arc::ptr_eq(a, b),
            (FaceRef::Face { id: a, .. }, FaceRef::Face { id: b, .. }) => a == b,
            _ => false,
        }
    }

    /// The family the interface names (Plex's source names Plex).
    fn family(&self) -> String {
        match self {
            FaceRef::Own(own) => own.font.name.clone(),
            FaceRef::Face { family, .. } => family.clone(),
        }
    }

    /// Heights of 'x' and of the alef, as shares of the em.
    fn heights(&self) -> (Option<f32>, Option<f32>) {
        match self {
            FaceRef::Own(own) => (own.x_height, own.alef_height),
            FaceRef::Face { id, .. } => (Some(edits_text::x_height(*id)), edits_text::alef_height(*id)),
        }
    }
}

/// One link of the fallback chain.
pub(crate) trait FontSource {
    fn covers(&self, ch: char, ctx: &Context) -> Coverage;
    /// Whether the source sets `ctx.unit`, a word holding letters of a
    /// joining script, as a whole (from the letter forms it knows). None
    /// when it does not say: its characters are then asked one by one.
    fn covers_word(&self, _ctx: &Context) -> Option<Coverage> {
        None
    }
    fn face(&self) -> FaceRef;
}

/// A piece of text set in one source: byte range, the source's index, and
/// the scale that matches its letters to source 0's.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FontRun {
    pub(crate) range: Range<usize>,
    pub(crate) source: usize,
    pub(crate) scale: f32,
}

/// The fallback chain of a block: each unit of new text goes to the first
/// source that draws all of it, the last one (Plex) when none does.
pub(crate) struct FontResolver {
    sources: Vec<Box<dyn FontSource>>,
    faces: Vec<FaceRef>,
    /// Each source's heights of 'x' and of the alef.
    heights: Vec<(Option<f32>, Option<f32>)>,
    bold: bool,
    italic: bool,
}

/// The scale that brings a face whose height is `have` to `want`, kept
/// between 0.8 and 1.25; 1.0 when either is unknown.
pub(crate) fn match_scale(want: Option<f32>, have: Option<f32>) -> f32 {
    match (want, have) {
        (Some(w), Some(h)) if w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite() => (w / h).clamp(0.8, 1.25),
        _ => 1.0,
    }
}

/// `c` is a letter whose size reads by its x-height: a letter of an
/// alphabet, not an ideograph or syllable of the CJK scripts.
fn has_x_height(c: char) -> bool {
    c.is_alphabetic()
        && !matches!(edits_text::script_of(c), Script::Han | Script::Hiragana | Script::Katakana | Script::Hangul)
}

/// A unit's source and scale.
type Pick = (usize, f32);

/// The script a unit is in: its first letter's that is neither Common nor
/// Inherited.
pub(crate) fn script_of_unit(unit: &str) -> Script {
    unit.chars()
        .map(edits_text::script_of)
        .find(|s| !matches!(s, Script::Common | Script::Inherited))
        .unwrap_or(Script::Common)
}

impl FontResolver {
    /// A resolver over `sources`, in order. The last source takes what no
    /// source covers; with no sources, that is Plex.
    pub(crate) fn new(mut sources: Vec<Box<dyn FontSource>>, bold: bool, italic: bool) -> FontResolver {
        if sources.is_empty() {
            sources.push(Box::new(FamilySource::plex(bold)));
        }
        let faces: Vec<FaceRef> = sources.iter().map(|s| s.face()).collect();
        let heights = faces.iter().map(FaceRef::heights).collect();
        FontResolver { sources, faces, heights, bold, italic }
    }

    /// The chain for text in `look` (spec 5.3): the file's own font, the
    /// look's family, families with the same metrics, the nearest installed
    /// font for each script of `text`, then Plex. Sources that are not
    /// installed or may not be embedded are left out, and so is a face
    /// already in the chain. The own font sets whole words of a joining
    /// script from the forms the page shows (`OwnSource`).
    pub(crate) fn for_look(own: Option<Arc<OwnFont>>, look: &RunLook, text: &str) -> FontResolver {
        let (bold, italic) = (look.bold, look.italic);
        let mut sources: Vec<Box<dyn FontSource>> = Vec::new();
        let mut faces: Vec<FaceRef> = Vec::new();
        let mut add = |source: Box<dyn FontSource>| {
            let face = source.face();
            if !faces.iter().any(|f| f.same(&face)) {
                faces.push(face);
                sources.push(source);
            }
        };
        if let Some(own) = own {
            add(Box::new(OwnSource { own }));
        }
        if let Some(s) = FamilySource::new(&look.family, bold, italic) {
            add(Box::new(s));
        }
        for family in metric_families(&look.pdf_font) {
            if family.eq_ignore_ascii_case(&look.family) {
                continue;
            }
            if let Some(s) = FamilySource::new(family, bold, italic) {
                add(Box::new(s));
            }
        }
        let class: Class = class_of(&look.pdf_font);
        let mut scripts: Vec<Script> = Vec::new();
        for c in text.chars() {
            let s = edits_text::script_of(c);
            if matches!(s, Script::Common | Script::Inherited) || scripts.contains(&s) {
                continue;
            }
            scripts.push(s);
            let Some((id, family)) = script::nearest(s, class, text, look.size, 0.0) else { continue };
            // The family's face of the paragraph's style, when it has one.
            let source = FamilySource::new(&family, bold, italic).unwrap_or(FamilySource { id, family });
            add(Box::new(source));
        }
        // Symbols and pictographs belong to no script: installed symbol
        // fonts, so they are not left to Plex, which has none of them.
        if text.chars().any(script::is_symbol) {
            for family in script::SYMBOLS {
                if let Some(s) = FamilySource::new(family, false, false) {
                    add(Box::new(s));
                }
            }
        }
        // Plex always ends the chain.
        sources.push(Box::new(FamilySource::plex(bold)));
        FontResolver::new(sources, bold, italic)
    }

    /// `text` cut into runs of one source each (see the type).
    pub(crate) fn runs(&self, text: &str) -> Vec<FontRun> {
        let last = self.sources.len() - 1;
        let picked: Vec<(Range<usize>, Option<Pick>)> = edits_text::units(text)
            .into_iter()
            .map(|u| {
                let unit = &text[u.clone()];
                if unit.chars().all(char::is_whitespace) {
                    return (u, None);
                }
                let ctx = Context { unit, script: script_of_unit(unit), bold: self.bold, italic: self.italic };
                // A word of a joining script goes whole to a source that
                // answers for it; one that does not say is asked per letter.
                let word = unit.chars().any(edits_text::joins);
                let source = (0..self.sources.len())
                    .find(|&i| {
                        if word && let Some(c) = self.sources[i].covers_word(&ctx) {
                            return c == Coverage::Covered;
                        }
                        unit.chars()
                            .all(|c| edits_text::ignorable(c) || self.sources[i].covers(c, &ctx) == Coverage::Covered)
                    })
                    .unwrap_or(last);
                let scale = self.scale(source, unit);
                (u, Some((source, scale)))
            })
            .collect();
        // Whitespace takes the run before it, the next one at the start.
        let first = picked.iter().find_map(|(_, p)| *p).unwrap_or((0, 1.0));
        let mut out: Vec<FontRun> = Vec::new();
        let mut before = first;
        for (range, p) in picked {
            let (source, scale) = p.unwrap_or(before);
            before = (source, scale);
            match out.last_mut() {
                Some(run) if run.source == source && run.scale == scale && run.range.end == range.start => {
                    run.range.end = range.end;
                }
                _ => out.push(FontRun { range, source, scale }),
            }
        }
        out
    }

    /// The scale for `unit` set in `source`: its x-height (alef height in a
    /// joining script) matched to source 0's. Units with no such letters
    /// (symbols, pictographs, ideographs, digits and punctuation) keep their
    /// size: there is no height of theirs to match.
    fn scale(&self, source: usize, unit: &str) -> f32 {
        if source == 0 {
            return 1.0;
        }
        let (want, have) = if unit.chars().any(edits_text::joins) {
            (self.heights[0].1, self.heights[source].1)
        } else if unit.chars().any(has_x_height) {
            (self.heights[0].0, self.heights[source].0)
        } else {
            return 1.0;
        };
        match_scale(want, have)
    }

    /// The file's own font, when it is the chain's first source.
    pub(crate) fn own(&self) -> Option<&Arc<OwnFont>> {
        match self.faces.first() {
            Some(FaceRef::Own(o)) => Some(o),
            _ => None,
        }
    }

    /// The first installed face of the chain (Plex when it has none): what
    /// a word the own font cannot set after all is shaped in.
    pub(crate) fn fallback_face(&self) -> edits_text::FontId {
        let face = self.faces.iter().find_map(|f| match f {
            FaceRef::Face { id, .. } => Some(*id),
            FaceRef::Own(_) => None,
        });
        face.unwrap_or(if self.bold { edits_text::DEFAULT_BOLD } else { edits_text::DEFAULT_FONT })
    }

    /// The underline of the chain's first face: the middle of the rule
    /// from the baseline and its thickness, shares of the em. An own font's
    /// program is not read for it: Helvetica's (-0.1, 0.05).
    pub(crate) fn underline(&self) -> (f32, f32) {
        match self.faces.first() {
            Some(FaceRef::Face { id, .. }) => edits_text::underline(*id),
            _ => None,
        }
        .unwrap_or((-0.1, 0.05))
    }

    /// The face of source `source` (the last one for an index beyond).
    pub(crate) fn face(&self, source: usize) -> FaceRef {
        self.faces[source.min(self.faces.len() - 1)].clone()
    }

    /// Each fallback face `runs` uses for `text`, in source order, with the
    /// letters it sets (whitespace left out, in order of first use).
    pub(crate) fn substitutions(&self, text: &str) -> Vec<Substitution> {
        let mut chars: Vec<String> = vec![String::new(); self.sources.len()];
        let mut used = vec![false; self.sources.len()];
        for run in self.runs(text) {
            if run.source == 0 {
                continue;
            }
            for c in text[run.range].chars().filter(|c| !c.is_whitespace()) {
                used[run.source] = true;
                if !chars[run.source].contains(c) {
                    chars[run.source].push(c);
                }
            }
        }
        (1..self.sources.len())
            .filter(|&i| used[i])
            .map(|i| Substitution { family: self.faces[i].family(), chars: std::mem::take(&mut chars[i]) })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Substitution;

    struct Fake {
        name: &'static str,
        has: &'static str,
        /// Whole words it answers for, and how.
        words: &'static [(&'static str, Coverage)],
    }

    impl FontSource for Fake {
        fn covers(&self, ch: char, _ctx: &Context) -> Coverage {
            if self.has.contains(ch) { Coverage::Covered } else { Coverage::Missing }
        }
        fn covers_word(&self, ctx: &Context) -> Option<Coverage> {
            self.words.iter().find(|(w, _)| *w == ctx.unit).map(|&(_, c)| c)
        }
        fn face(&self) -> FaceRef {
            FaceRef::Face { id: 0, family: self.name.into() }
        }
    }

    fn fakes(list: &[(&'static str, &'static str)]) -> FontResolver {
        let sources =
            list.iter().map(|&(name, has)| Box::new(Fake { name, has, words: &[] }) as Box<dyn FontSource>).collect();
        FontResolver::new(sources, false, false)
    }

    /// Beh, yeh, teh ("bayt"), and teh then beh: two Arabic words.
    const BAYT: &str = "\u{628}\u{64A}\u{62A}";
    const TB: &str = "\u{62A}\u{628}";

    #[test]
    fn a_word_source_decides_the_whole_word() {
        // A has no yeh, but its forms set "bayt"; it has teh and beh, but
        // cannot set "tb" (a form the page never showed).
        let a = Fake { name: "A", has: "\u{628}\u{62A}", words: &[(BAYT, Coverage::Covered), (TB, Coverage::Missing)] };
        let b = Fake { name: "B", has: "\u{628}\u{64A}\u{62A}", words: &[] };
        let r = FontResolver::new(vec![Box::new(a), Box::new(b)], false, false);
        let text = format!("{BAYT} {TB} {BAYT}");
        let (n, m) = (BAYT.len(), TB.len());
        assert_eq!(cut(&r, &text), vec![(0..n + 1, 0), (n + 1..n + m + 2, 1), (n + m + 2..text.len(), 0)]);
    }

    #[test]
    fn a_word_source_that_says_nothing_falls_through_to_chars() {
        let a = Fake { name: "A", has: "\u{628}\u{62A}", words: &[(BAYT, Coverage::Covered)] };
        let b = Fake { name: "B", has: "\u{628}\u{64A}\u{62A}", words: &[] };
        let r = FontResolver::new(vec![Box::new(a), Box::new(b)], false, false);
        // A says nothing of "tb": its letters, one by one, are A's.
        assert_eq!(cut(&r, TB), vec![(0..TB.len(), 0)]);
        // Nor of beh, yeh, teh, beh: A lacks the yeh, so B sets the word.
        let bytb = "\u{628}\u{64A}\u{62A}\u{628}";
        assert_eq!(cut(&r, bytb), vec![(0..bytb.len(), 1)]);
        // A word with no joining letter is never asked as a word.
        let c = Fake { name: "C", has: "ab", words: &[("ab", Coverage::Missing)] };
        let d = Fake { name: "D", has: "ab", words: &[] };
        let r = FontResolver::new(vec![Box::new(c), Box::new(d)], false, false);
        assert_eq!(cut(&r, "ab"), vec![(0..2, 0)]);
    }

    fn cut(r: &FontResolver, text: &str) -> Vec<(std::ops::Range<usize>, usize)> {
        r.runs(text).into_iter().map(|run| (run.range, run.source)).collect()
    }

    #[test]
    fn the_first_source_that_covers_a_letter_wins() {
        let r = fakes(&[("A", "abc"), ("B", "abcx")]);
        assert_eq!(cut(&r, "abxc"), vec![(0..2, 0), (2..3, 1), (3..4, 0)]);
    }

    #[test]
    fn a_letter_keeps_its_marks() {
        let r = fakes(&[("A", "e"), ("B", "e\u{301}")]);
        assert_eq!(cut(&r, "e\u{301}"), vec![(0..3, 1)]);
    }

    #[test]
    fn a_joining_word_falls_back_whole() {
        let r = fakes(&[("A", "\u{628}"), ("B", "\u{628}\u{627}\u{645}")]);
        let word = "\u{628}\u{627}\u{628}";
        assert_eq!(cut(&r, word), vec![(0..word.len(), 1)]);
    }

    #[test]
    fn invisible_characters_need_no_glyph() {
        let r = fakes(&[("A", "\u{628}\u{627}"), ("B", "\u{628}\u{627}\u{644}")]);
        let word = "\u{628}\u{200C}\u{627}";
        assert_eq!(cut(&r, word), vec![(0..word.len(), 0)]);
    }

    #[test]
    fn spaces_stay_with_the_run_before() {
        let r = fakes(&[("A", "ab"), ("B", "x")]);
        assert_eq!(cut(&r, "ab x"), vec![(0..3, 0), (3..4, 1)]);
    }

    #[test]
    fn unknown_letters_go_to_the_last_source() {
        let r = fakes(&[("A", "ab"), ("B", "x"), ("C", "y")]);
        assert_eq!(cut(&r, "a\u{E000}"), vec![(0..1, 0), (1..4, 2)]);
    }

    #[test]
    fn substitutions_name_each_fallback_face() {
        let r = fakes(&[("A", "abc"), ("B", "\u{15F}\u{11F}")]);
        assert_eq!(
            r.substitutions("a\u{15F}b\u{11F}\u{15F}"),
            vec![Substitution { family: "B".into(), chars: "\u{15F}\u{11F}".into() }]
        );
    }

    #[test]
    fn only_letters_with_an_x_height_are_scaled_to_it() {
        // Symbols and ideographs have no x-height or alef: set in a
        // fallback face, they keep their size.
        let (Some(times), Some(symbol)) = (
            installed::FamilySource::new("Times New Roman", false, false),
            installed::FamilySource::new("Segoe UI Symbol", false, false),
        ) else {
            return;
        };
        let r = FontResolver::new(vec![Box::new(times), Box::new(symbol)], false, false);
        let want = match_scale(r.heights[0].0, r.heights[1].0);
        assert_ne!(want, 1.0, "the faces' x-heights differ");
        assert_eq!(r.scale(1, "a"), want, "a letter is matched");
        let pencil = char::from_u32(0x270E).unwrap().to_string();
        assert_eq!(r.scale(1, &pencil), 1.0);
        let han = char::from_u32(0x5FAE).unwrap().to_string();
        assert_eq!(r.scale(1, &han), 1.0);
        assert_eq!(r.scale(1, "("), 1.0);
    }

    #[test]
    fn match_scale_clamps() {
        assert_eq!(match_scale(Some(0.5), Some(0.4)), 1.25);
        let s = match_scale(Some(0.523), Some(0.519));
        assert!(s > 1.0 && s < 1.01, "{s}");
        assert_eq!(match_scale(None, Some(0.5)), 1.0);
        assert_eq!(match_scale(Some(0.3), Some(0.5)), 0.8);
    }

    fn style_with_family(family: &str) -> crate::session::ParaStyle {
        crate::session::ParaStyle {
            x: 0.0,
            indent: 0.0,
            baseline: 0.0,
            width: 100.0,
            size: 12.0,
            spacing: 14.0,
            align: "left".into(),
            color: [0.0; 3],
            family: family.into(),
            bold: false,
            italic: false,
            pdf_font: family.into(),
            rtl: false,
            own: None,
        }
    }

    #[test]
    fn a_symbol_no_font_of_the_chain_has_is_set_in_a_symbol_font() {
        // U+270E (a pencil): neither Segoe UI nor Plex draws it.
        if installed::FamilySource::new("Segoe UI Symbol", false, false).is_none() {
            return;
        }
        let pencil = char::from_u32(0x270E).unwrap();
        let text = format!("{pencil} ok");
        let style = style_with_family("Segoe UI");
        let r = FontResolver::for_look(None, &crate::textedit::spans::look_of_style(&style), &text);
        let runs = r.runs(&text);
        let face = r.face(runs[0].source);
        assert!(!matches!(face, FaceRef::Face { id, .. } if id == edits_text::DEFAULT_FONT), "not Plex's .notdef");
        let ctx = Context { unit: &text[..3], script: Script::Common, bold: false, italic: false };
        assert_eq!(r.sources[runs[0].source].covers(pencil, &ctx), Coverage::Covered);
    }

    #[test]
    fn a_source_that_cannot_load_is_left_out() {
        assert!(installed::FamilySource::new("No Such Font", false, false).is_none());
        let style = style_with_family("No Such Font");
        let r = FontResolver::for_look(None, &crate::textedit::spans::look_of_style(&style), "abc");
        let last = r.sources.len() - 1;
        assert!(
            matches!(r.face(last), FaceRef::Face { id, .. } if id == edits_text::DEFAULT_FONT),
            "the chain ends with Plex"
        );
        let runs = r.runs("abc");
        assert_eq!(runs.first().map(|r| r.range.start), Some(0));
        assert_eq!(runs.last().map(|r| r.range.end), Some(3));
        assert!(runs.windows(2).all(|w| w[0].range.end == w[1].range.start));
    }
}
