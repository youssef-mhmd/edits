//! Setting a paragraph edit's lines as the page writer writes them: which
//! file fonts may set it (`main_own`, the only place that chooses the own
//! path), `set_block`, and `PageText`, what setting blocks on one page needs
//! read once, shared by the page writer, the live editor and the reports.

use std::collections::HashMap;
use std::sync::Arc;

use crate::content::layout::{GlyphRef, Layout};
use crate::content::{Element, PageContent, Paint, StreamId, page_content};
use crate::pdf::{PdfError, PdfFile, Source};
use crate::textedit::breaks::{Looks, OwnMeasure};
use crate::textedit::caret::{Caret, KeptGlyph, caret_with};
use crate::textedit::fonts::own::{OWN_SHARE, OwnFont, own_count, own_share};
use crate::textedit::fonts::own::{OwnCache, OwnFonts};
use crate::textedit::fonts::{FaceRef, FontResolver};
use crate::textedit::group;
use crate::textedit::local::{FixedLine, Styled, local_placed, orig_placed};
use crate::textedit::model::{OrigLine, Substitution, TextEdit};
use crate::textedit::preview::SnippetBase;
use crate::textedit::read;
use crate::textedit::spans::{RunLook, look_of_style};
use crate::textedit::write::{SetBlock, SetLines};

/// Edit `e` may be set in the file's own font: the face is the one the file
/// has and it is not a scan. Right to left too: letters join by shaping,
/// and a file's subset has no shaping rules (its map often names one letter
/// for all its forms), so joining letters are set only as whole words in
/// the forms the page shows (`OwnFont::covers_word`); other words fall
/// back to an installed font, which shapes them.
pub(crate) fn may_own(e: &TextEdit) -> bool {
    let same_face = e
        .orig_style
        .as_ref()
        .is_none_or(|o| o.family == e.style.family && o.bold == e.style.bold && o.italic == e.style.italic);
    // A right-to-left edit from before stage 5 keeps the installed path.
    same_face && e.scan.is_none() && (!e.style.rtl || e.rtl_own)
}

/// Look `look` of edit `e` may be set in the file's font it names: the
/// block may take its own fonts (`may_own`) and the look has one (a look
/// whose face was changed has none, `spans::patch_look`).
pub(crate) fn may_own_look(e: &TextEdit, look: &RunLook) -> bool {
    look.own.is_some() && may_own(e)
}

/// The file's fonts an edit's looks were drawn in, by the glyph keys
/// their looks name (`RunLook::own`).
pub(crate) type OwnMap = HashMap<[u32; 3], Arc<OwnFont>>;

/// The file's font edit `e` is set in on the own path: the font of its
/// style can be used, the face is the one the file has, it is not a scan,
/// and the file's fonts set at least `OWN_SHARE` of the new text; then each
/// look is set in its own font, and only the letters (or words of joining
/// scripts, set whole from the forms the page shows) it lacks fall back.
/// Otherwise the installed path sets the whole block. The only place that
/// chooses.
pub(crate) fn main_own(owns: &OwnMap, e: &TextEdit) -> Option<Arc<OwnFont>> {
    e.style
        .own
        .and_then(|k| owns.get(&k))
        .filter(|_| {
            may_own(e) && looks_share(owns, e) >= OWN_SHARE && (!e.style.rtl || page_words_shape(owns, &e.text))
        })
        .cloned()
}

/// Every word of `text` that the page drew in one of `owns` is set again
/// by that font's forms. A right-to-left block whose own words the forms
/// cannot set stays installed, as the file drew it; new words still count
/// toward `OWN_SHARE` and may fall back.
pub(crate) fn page_words_shape(owns: &OwnMap, text: &str) -> bool {
    text.split_whitespace()
        .all(|w| owns.values().all(|o| !o.forms.as_ref().is_some_and(|t| t.drew(w)) || o.shape(w).is_some()))
}

/// The share of edit `e`'s new text (white space left out) that the file's
/// fonts set, each piece in its own look's font, a word of a joining script
/// whole or not at all (`own_share` for an edit in one look).
pub(crate) fn looks_share(owns: &OwnMap, e: &TextEdit) -> f32 {
    let spans = e.spans_or_style();
    if let [one] = &spans[..] {
        return one.look.own.and_then(|k| owns.get(&k)).map_or(0.0, |o| own_share(o, &e.text));
    }
    let (mut all, mut set) = (0usize, 0usize);
    let mut at = 0;
    for s in spans.iter() {
        let piece = e.text.get(at..s.end).unwrap_or_default();
        match s.look.own.and_then(|k| owns.get(&k)) {
            Some(o) => {
                let (a, n) = own_count(o, piece);
                all += a;
                set += n;
            }
            None => all += piece.chars().filter(|c| !c.is_whitespace()).count(),
        }
        at = s.end;
    }
    if all == 0 { 1.0 } else { set as f32 / all as f32 }
}

/// Text compared line by line: runs of white space as one space.
pub(crate) fn squash(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The letters of edit `e` set in a face other than their look's first one
/// (see `Session::fallback_fonts`): each look's text through its own chain,
/// faces named once, in order of first use. A look not set in the file's
/// font is set in its family by its own choice, which is not named.
pub(crate) fn subs_of(set: &SetBlock, e: &TextEdit) -> Vec<Substitution> {
    let mut texts: Vec<String> = vec![String::new(); set.looks.len()];
    let mut at = 0;
    for s in &set.spans {
        // An edit from before spans has one look (its scale may be the own font's).
        let k = set.looks.iter().position(|l| *l == s.look).unwrap_or(0);
        if let (Some(t), Some(piece)) = (texts.get_mut(k), e.text.get(at..s.end)) {
            if !t.is_empty() {
                t.push(' ');
            }
            t.push_str(piece);
        }
        at = s.end;
    }
    let mut out: Vec<Substitution> = Vec::new();
    for ((look, fonts), text) in set.looks.iter().zip(&set.fonts).zip(&texts) {
        if text.trim().is_empty() {
            continue;
        }
        for sub in fonts.substitutions(text) {
            if fonts.own().is_none() && sub.family.eq_ignore_ascii_case(&look.family) {
                continue;
            }
            match out.iter_mut().find(|o| o.family.eq_ignore_ascii_case(&sub.family)) {
                Some(o) => {
                    for c in sub.chars.chars() {
                        if !o.chars.contains(c) {
                            o.chars.push(c);
                        }
                    }
                }
                None => out.push(sub),
            }
        }
    }
    out
}

/// Glyph keys (content stream, operator, glyph) back to the model's glyphs.
pub(crate) fn glyph_keys(c: &PageContent) -> HashMap<[u32; 3], GlyphRef> {
    let mut by_key = HashMap::new();
    for (el, e) in c.elements.iter().enumerate() {
        if let Element::Text(run) = e
            && let StreamId::Page(s) = run.src.stream
        {
            for g in 0..run.glyphs.len() {
                by_key.insert([s as u32, run.src.ops.start as u32, g as u32], GlyphRef { el, g });
            }
        }
    }
    by_key
}

/// Sets edit `e`'s lines as the page writer writes them. `owns` are the
/// file's fonts the edit was drawn in (`owns_of`); `reach` gives a
/// one-line block's `Reach::stopped`, asked only when the block would
/// grow. Each span is set in its look; a line is kept when its text and
/// its looks are the file's (and the edit is not `force`d).
pub(crate) fn set_block(e: &TextEdit, owns: &OwnMap, reach: &mut dyn FnMut() -> [bool; 2]) -> SetBlock {
    // On a scan every line is written again, over its cover.
    let restyled = e.restyled() || e.scan.is_some();
    let own = main_own(owns, e);
    let spans = e.spans_or_style().into_owned();
    // The looks, each once, and each character's.
    let mut looks: Vec<RunLook> = Vec::new();
    let mut char_looks: Vec<u16> = Vec::with_capacity(e.text.len());
    let mut at = 0;
    for s in &spans {
        let l = match looks.iter().position(|l| *l == s.look) {
            Some(l) => l,
            None => {
                looks.push(s.look.clone());
                looks.len() - 1
            }
        };
        char_looks.extend(e.text[at..s.end].chars().map(|_| u16::try_from(l).unwrap_or(u16::MAX)));
        at = s.end;
    }
    let style_look = look_of_style(&e.style);
    if looks.is_empty() {
        looks.push(style_look.clone());
    }
    // Each look's chain: on the own path its own font first, when it
    // may take it.
    let fonts: Vec<FontResolver> = looks
        .iter()
        .map(|l| {
            let own_l = own.as_ref().and(l.own.filter(|_| may_own_look(e, l))).and_then(|k| owns.get(&k).cloned());
            FontResolver::for_look(own_l, l, &e.text)
        })
        .collect();
    // An edit from before spans has one look, the style's, with no
    // scale of its own: it takes the own font's, as stage 3 set it.
    if e.spans.is_empty()
        && let (Some(o), [only]) = (&own, &mut looks[..])
    {
        only.h_scale = o.h_scale;
    }
    let set = Looks { looks: &looks, fonts: &fonts[..looks.len()], rtl: e.style.rtl };
    let all: Vec<Option<usize>> = (0..char_looks.len()).map(Some).collect();
    let text = Styled::placed(&e.text, &all, &char_looks, 0);
    // The file's lines with their looks, where the new text still has them.
    let orig_looks: Vec<Styled> = orig_placed(e)
        .iter()
        .zip(&e.lines)
        .map(|(places, o)| {
            let or = o.looks.first().and_then(|l| looks.iter().position(|x| x == l)).unwrap_or(0);
            Styled::placed(&o.text, places, &char_looks, u16::try_from(or).unwrap_or(u16::MAX))
        })
        .collect();
    let style = e.style.text_style();
    // A look's size as a share of the block's (1 for the same size, to a thousandth).
    let ratio = |l: &RunLook| {
        if (l.size * 1000.0).round() == (e.style.size * 1000.0).round() { 1.0 } else { l.size / e.style.size.max(0.1) }
    };
    // Look 0 in the block's own face, size and baseline: what is not in
    // a span is set so (its face, then Plex).
    let plain = |k: usize| {
        let l = &looks[k];
        k == 0
            && l.family == e.style.family
            && l.bold == e.style.bold
            && l.italic == e.style.italic
            && ratio(l) == 1.0
            && l.rise == 0.0
            && (l.h_scale - 1.0).abs() < 1e-3
    };
    // The pieces of `t` set in a face of their own, at their look's
    // size and rise; `measure`: only those not in plain look 0.
    let font_spans = |t: &Styled, measure: bool| -> Vec<edits_text::FontSpan> {
        let mut out = Vec::new();
        let mut seg = 0;
        while seg < t.text.len() {
            let k = t.at(seg) as usize;
            let mut end = seg;
            while end < t.text.len() && t.at(end) as usize == k {
                end += 1;
            }
            let start = seg;
            seg = end;
            let (Some(l), Some(chain)) = (looks.get(k), fonts.get(k)) else { continue };
            if measure && plain(k) {
                continue;
            }
            for run in chain.runs(&t.text[start..end]) {
                let FaceRef::Face { id, .. } = chain.face(run.source) else { continue };
                let scale = ratio(l) * run.scale;
                if plain(k) && (run.source == 0 || (id == style.font && scale == 1.0)) {
                    continue;
                }
                let range = start + run.range.start..start + run.range.end;
                let h_scale = l.h_scale;
                out.push(edits_text::FontSpan {
                    range,
                    font: id,
                    scale,
                    rise: l.rise,
                    look: u16::try_from(k).unwrap_or(u16::MAX),
                    h_scale,
                });
            }
        }
        out
    };
    // A change inside one line keeps the file's line breaks (and
    // so every other line), when that line still fits.
    // A paragraph only moved keeps them too: its lines are all set
    // again, each moved.
    let moved_only = e.scan.is_none() && e.orig_style.as_ref().is_some_and(|o| e.style.same_but_place(o));
    let fixed: Option<Vec<FixedLine>> = if restyled && !moved_only {
        None
    } else {
        local_placed(e).map(|v| {
            v.into_iter()
                .map(|l| FixedLine {
                    styled: Styled::placed(&l.text, &l.places, &char_looks, 0),
                    range: l.range,
                    hyphen: l.hyphen,
                })
                .collect()
        })
    };
    let (boxed, lines) = match own {
        Some(main) => {
            let (b, lines) = {
                let m = OwnMeasure {
                    text: &text,
                    style: &e.style,
                    own: &main,
                    set: &set,
                    orig: &e.lines,
                    orig_looks: &orig_looks,
                };
                plan(e, &orig_looks, fixed.as_deref(), reach, &m)
            };
            (b, SetLines::Own { main, lines })
        }
        None => {
            let m = InstalledMeasure { e, text: &text, style: &style, font_spans: &font_spans };
            let (b, lay) = plan(e, &orig_looks, fixed.as_deref(), reach, &m);
            (b, SetLines::Installed(lay))
        }
    };
    let BoxPlan { x, width } = boxed;
    let texts: Vec<String> = match &lines {
        // In reading order (glyphs are in visual order). A glyph's text
        // is the text it was shaped from, so a bracket drawn mirrored
        // already reads as it should: the order only, no mirroring.
        SetLines::Installed(lay) => lay
            .lines
            .iter()
            .map(|l| {
                let units: Vec<String> =
                    l.glyphs.iter().filter(|g| !g.text.is_empty()).map(|g| g.text.clone()).collect();
                let (order, _) = edits_text::script::reading_permutation(&units);
                order.iter().map(|&u| units[u].as_str()).collect()
            })
            .collect(),
        SetLines::Own { lines: own_lines, .. } => own_lines.iter().map(|l| l.text.clone()).collect(),
    };
    // Each character's look, its ends' whitespace left out and each
    // run of whitespace as one (as `squash` compares the text).
    fn squashed(chars: impl Iterator<Item = (char, Option<u16>)>) -> Option<Vec<u16>> {
        let mut out: Vec<u16> = Vec::new();
        let mut space: Option<Option<u16>> = None;
        for (c, l) in chars {
            if c.is_whitespace() {
                space = space.or(Some(l));
                continue;
            }
            if let (Some(sp), false) = (space.take(), out.is_empty()) {
                out.push(sp?);
            }
            out.push(l?);
        }
        Some(out)
    }
    let styled = |t: &Styled| squashed(t.text.char_indices().map(|(b, c)| (c, Some(t.at(b)))));
    // Each new line's, from its bytes in the block's text; where those
    // are not there, the file's line's (as the new text has them).
    let ranges: Vec<std::ops::Range<usize>> = match &lines {
        SetLines::Installed(lay) => lay.lines.iter().map(|l| l.range.clone()).collect(),
        SetLines::Own { lines, .. } => lines.iter().map(|l| l.range.clone()).collect(),
    };
    let new_looks: Vec<Option<Vec<u16>>> = ranges
        .iter()
        .enumerate()
        .map(|(k, r)| match e.text.get(r.clone()) {
            Some(seg) => squashed(seg.char_indices().map(|(i, c)| (c, Some(text.at(r.start + i))))),
            None => orig_looks.get(k).and_then(styled),
        })
        .collect();
    // A line keeps its looks when each of its characters has the look
    // it had (a line-end hyphen the paragraph took out has none).
    let same_looks = |o: &OrigLine, k: usize| {
        if e.spans.is_empty() || o.looks.is_empty() {
            // An edit from before spans: one look.
            return true;
        }
        let Some(new) = &new_looks[k] else { return false };
        let block_look = |i: &u16| looks.iter().position(|x| Some(x) == o.looks.get(*i as usize)).map(|p| p as u16);
        if o.char_looks.is_empty() {
            // Older data: the looks in order, adjacent equal ones merged.
            let old: Option<Vec<u16>> =
                o.looks.iter().map(|l| looks.iter().position(|x| x == l).map(|p| p as u16)).collect();
            let mut merged = new.clone();
            merged.dedup();
            return old.is_some_and(|old| old == merged);
        }
        let chars = o.text.trim().chars().zip(o.char_looks.iter().map(block_look));
        let Some(old) = squashed(chars) else { return false };
        // The new line may end in the hyphen the old one had no look for.
        new.len() >= old.len() && new.len() <= old.len() + 1 && new[..old.len()] == old[..]
    };
    let kept: Vec<bool> = (0..texts.len())
        .map(|k| {
            !e.force
                && !restyled
                && e.lines.get(k).is_some_and(|o| squash(&o.text) == squash(&texts[k]) && same_looks(o, k))
        })
        .collect();
    // Each changed line on the original line's baseline; with a
    // new size, every line from the first.
    // A moved paragraph's lines keep their spacing, moved with it.
    let resized = e.scan.is_some() || e.orig_style.as_ref().is_some_and(|o| (o.size - e.style.size).abs() > 1e-3);
    let dy = e.orig_style.as_ref().filter(|_| !resized).map_or(0.0, |o| e.style.baseline - o.baseline);
    let baselines = (0..texts.len())
        .map(|k| match e.lines.get(k) {
            _ if resized => e.style.baseline - k as f32 * e.style.spacing,
            Some(o) => o.baseline + dy,
            None => {
                let last = e.lines.last().map_or(e.style.baseline, |o| o.baseline + dy);
                last - (k + 1 - e.lines.len()) as f32 * e.style.spacing
            }
        })
        .collect();
    SetBlock { lines, texts, text: e.text.clone(), baselines, kept, x, width, spans, looks, fonts, rtl: e.style.rtl }
}

/// A block's box: its left edge and width, user space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BoxPlan {
    pub(crate) x: f32,
    pub(crate) width: f32,
}

/// How one path (the file's own fonts, or installed faces) measures and
/// sets a block, for [`plan`].
pub(crate) trait Measure {
    type Output;
    /// The width the file's line `k` (with its looks) takes set on this
    /// path; None when it does not count.
    fn orig_natural_width(&self, k: usize, orig: &Styled) -> Option<f32>;
    /// The file's lines kept, each set again in box `b`; None when one no
    /// longer fits. `as_file` says which lines have the file's text and
    /// looks (they fitted there, whatever this path measures).
    fn try_fixed(
        &self,
        fixed: &[FixedLine],
        b: BoxPlan,
        as_file: &dyn Fn(usize, &Styled) -> bool,
    ) -> Option<Self::Output>;
    /// The text broken into lines afresh in box `b`.
    fn reflow(&self, b: BoxPlan) -> Self::Output;
}

/// Where edit `e`'s block goes and its lines, on either path: the file's
/// lines must fit again, measured on the path (`orig_natural_width`), so
/// the box grows on the side the text is not lined up on; a one-line
/// block's box already runs to its reach, so it grows no further on a side
/// where other text or a border stops it (`reach`, asked only then) and
/// wraps below instead. Then the file's lines kept (`fixed`) when they
/// still fit, else the text broken afresh.
pub(crate) fn plan<M: Measure>(
    e: &TextEdit,
    orig_looks: &[Styled],
    fixed: Option<&[FixedLine]>,
    reach: &mut dyn FnMut() -> [bool; 2],
    measure: &M,
) -> (BoxPlan, M::Output) {
    let base = e.style.width.max(1.0);
    let mut width = base;
    for (k, o) in orig_looks.iter().enumerate() {
        if let Some(n) = measure.orig_natural_width(k, o) {
            width = width.max(n + if k == 0 { e.style.indent } else { 0.0 });
        }
    }
    let extra = width - base;
    // Which page sides that growth would pass (left, right).
    let grows = match e.style.align.as_str() {
        "right" => [true, false],
        "center" => [true, true],
        _ => [false, true],
    };
    let stopped = extra > 0.0 && e.lines.len() == 1 && {
        let stops = reach();
        (grows[0] && stops[0]) || (grows[1] && stops[1])
    };
    let (width, extra) = if stopped { (base, 0.0) } else { (width, extra) };
    let x = match e.style.align.as_str() {
        "right" => e.style.x - extra,
        "center" => e.style.x - extra / 2.0,
        _ => e.style.x,
    };
    let b = BoxPlan { x, width };
    let as_file = |k: usize, t: &Styled| orig_looks.get(k).is_some_and(|o| o.text == t.text && o.looks == t.looks);
    let out = fixed.and_then(|fx| measure.try_fixed(fx, b, &as_file)).unwrap_or_else(|| measure.reflow(b));
    (b, out)
}

/// The installed path's [`Measure`]: the text laid out by `edits_text` in
/// the chains' faces (`font_spans` gives a text's pieces set in faces of
/// their own; with `true`, only those not in the block's plain look).
struct InstalledMeasure<'a> {
    e: &'a TextEdit,
    text: &'a Styled,
    style: &'a edits_text::Style,
    font_spans: &'a dyn Fn(&Styled, bool) -> Vec<edits_text::FontSpan>,
}

impl Measure for InstalledMeasure<'_> {
    type Output = edits_text::Layout;

    fn orig_natural_width(&self, _k: usize, orig: &Styled) -> Option<f32> {
        let o = orig.trimmed();
        Some(edits_text::layout_runs(&o.text, &(self.font_spans)(&o, true), self.style, 0.0).width)
    }

    /// Laid out unwrapped, so each line is one of the file's.
    fn try_fixed(
        &self,
        fx: &[FixedLine],
        b: BoxPlan,
        as_file: &dyn Fn(usize, &Styled) -> bool,
    ) -> Option<edits_text::Layout> {
        let e = self.e;
        let styled: Vec<Styled> = fx.iter().map(|f| f.styled.clone()).collect();
        let joined = Styled::join(&styled);
        let mut lay = edits_text::layout_runs(&joined.text, &(self.font_spans)(&joined, false), self.style, 1.0e6);
        let fits = lay.lines.len() == fx.len()
            && lay
                .lines
                .iter()
                .zip(fx.iter())
                .enumerate()
                .all(|(k, (l, f))| l.width <= b.width + 0.01 || as_file(k, &f.styled));
        if !fits {
            return None;
        }
        for (k, line) in lay.lines.iter_mut().enumerate() {
            line.first = k == 0 || e.lines.get(k - 1).is_some_and(|o| o.forced);
            line.last = k + 1 == fx.len() || e.lines.get(k).is_some_and(|o| o.forced);
            // Bytes of the joined lines as bytes of the edit's text; a
            // hyphen the break added goes at the line's end.
            let f = &fx[k];
            let from = line.range.start;
            for g in &mut line.glyphs {
                g.cluster = f.range.start + g.cluster.saturating_sub(from).min(f.range.len());
            }
            line.range = f.range.clone();
        }
        Some(lay)
    }

    fn reflow(&self, b: BoxPlan) -> edits_text::Layout {
        edits_text::layout_runs(&self.e.text, &(self.font_spans)(self.text, false), self.style, b.width)
    }
}

/// What edits' own fonts on one base page need, read once: its content,
/// its glyphs by key, and the page's layout with the reader's splits and
/// joins (read only when a one-line block asks how far it may grow). The
/// page writer, the live editor and the agents' reports set blocks through
/// it; only the live editor also copies objects for its snippets.
pub(crate) struct PageText {
    pub(crate) base_page: u32,
    /// The page slot's list of splits and joins.
    pub(crate) groups: Option<u32>,
    pub(crate) content: PageContent,
    pub(crate) by_key: HashMap<[u32; 3], GlyphRef>,
    grouped: Option<Layout>,
    /// Each one-line block's `Reach::stopped`, by its first glyph.
    reaches: HashMap<[u32; 3], [bool; 2]>,
}

/// A block as set for the page: the block, the file's glyphs kept, the
/// lines set again and the caret stops.
pub(crate) struct Laid {
    pub(crate) set: SetBlock,
    pub(crate) kept: Vec<GlyphRef>,
    pub(crate) changed: Vec<usize>,
    pub(crate) caret: Caret,
}

/// Something else on the page, in user space.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Other {
    pub(crate) rect: [f32; 4],
    /// The block's old box lies inside it: only its edges count.
    pub(crate) frame: bool,
}

impl PageText {
    /// Base page `base_page` of `base`, with splits and joins `groups`.
    pub(crate) fn new<S: Source>(base: &PdfFile<S>, base_page: u32, groups: Option<u32>) -> Result<PageText, PdfError> {
        let content = page_content(base, base_page)?;
        let by_key = glyph_keys(&content);
        Ok(PageText { base_page, groups, content, by_key, grouped: None, reaches: HashMap::new() })
    }

    /// A page of `content` (for tests).
    #[cfg(test)]
    pub(crate) fn of_content(content: PageContent) -> PageText {
        let by_key = glyph_keys(&content);
        PageText { base_page: 0, groups: None, content, by_key, grouped: None, reaches: HashMap::new() }
    }

    /// The file's fonts edit `e`'s looks were drawn in, by their glyph
    /// keys, read through the session's `cache`: only when the own path may
    /// take the block (`main_own` decides), or whatever the style with
    /// `all_styles` (a later change may set it in the file's face again).
    pub(crate) fn owns_for<S: Source>(
        &self,
        base: &PdfFile<S>,
        cache: &OwnCache,
        e: &TextEdit,
        all_styles: bool,
    ) -> OwnMap {
        if !all_styles && !may_own(e) {
            return OwnMap::new();
        }
        read_owns(base, &mut OwnFonts::cached(&self.content, cache, self.base_page), e)
    }

    /// Where one-line edit `e` is stopped (`Reach::stopped`) on the page's
    /// layout, `group_layout` giving that layout the first time one is asked.
    pub(crate) fn reach_of(&mut self, e: &TextEdit, group_layout: &dyn Fn(&PageContent) -> Layout) -> [bool; 2] {
        let Some(&k) = e.lines.first().and_then(|l| l.glyphs.first()) else { return [true; 2] };
        if let Some(r) = self.reaches.get(&k) {
            return *r;
        }
        let content = &self.content;
        let lay = self.grouped.get_or_insert_with(|| group_layout(content));
        let r = group::line_of(content, lay, k).map_or([true; 2], |i| read::reach(lay, &lay.lines[i]).stopped);
        self.reaches.insert(k, r);
        r
    }

    /// Edit `e` set as the page writer writes it (`set_block`).
    pub(crate) fn set(
        &mut self,
        e: &TextEdit,
        owns: &OwnMap,
        group_layout: &dyn Fn(&PageContent) -> Layout,
    ) -> SetBlock {
        set_block(e, owns, &mut || self.reach_of(e, group_layout))
    }

    /// Edit `e` set as the commit would, with its caret stops: a kept line
    /// keeps the file's glyphs when `can_keep` takes every one of them;
    /// otherwise it is set again.
    pub(crate) fn lay(
        &mut self,
        e: &TextEdit,
        owns: &OwnMap,
        group_layout: &dyn Fn(&PageContent) -> Layout,
        can_keep: impl Fn(&PageContent, &GlyphRef) -> bool,
    ) -> Laid {
        let set = self.set(e, owns, group_layout);
        let mut kept = Vec::new();
        let mut kept_lines: Vec<Option<Vec<KeptGlyph>>> = Vec::with_capacity(set.kept.len());
        let mut changed = Vec::new();
        for (k, &keep) in set.kept.iter().enumerate() {
            let glyphs: Option<Vec<GlyphRef>> = e
                .lines
                .get(k)
                .filter(|_| keep)
                .map(|o| o.glyphs.iter().filter_map(|g| self.by_key.get(g).copied()).collect());
            match glyphs {
                Some(gs) if gs.iter().all(|g| can_keep(&self.content, g)) => {
                    kept_lines.push(Some(gs.iter().filter_map(|g| kept_glyph(&self.content, g)).collect()));
                    kept.extend(gs);
                }
                _ => {
                    kept_lines.push(None);
                    changed.push(k);
                }
            }
        }
        let caret = caret_with(&set, e, &kept_lines);
        Laid { set, kept, changed, caret }
    }

    /// The objects a snippet of edit `e` needs from the page: the fonts of
    /// `owns` and of its glyphs, and the colour spaces its glyphs are
    /// filled in (`SnippetBase`).
    pub(crate) fn snippet_base<S: Source>(
        &self,
        base: &PdfFile<S>,
        e: &TextEdit,
        owns: &OwnMap,
    ) -> Result<SnippetBase, PdfError> {
        let mut keys: Vec<Vec<u8>> = Vec::new();
        for o in owns.values() {
            if !keys.contains(&o.key) {
                keys.push(o.key.clone());
            }
        }
        let mut paints: Vec<Paint> = Vec::new();
        for g in e.lines.iter().flat_map(|l| l.glyphs.iter()).filter_map(|k| self.by_key.get(k)) {
            if let Some(Element::Text(run)) = self.content.elements.get(g.el) {
                if !run.font_key.is_empty() && !keys.contains(&run.font_key) {
                    keys.push(run.font_key.clone());
                }
                if !paints.contains(&run.paint) {
                    paints.push(run.paint.clone());
                }
            }
        }
        SnippetBase::new(base, self.base_page, &keys, &paints)
    }

    /// What else the page draws, other than edit `e`'s own glyphs: text (a
    /// run's neighbouring glyphs on one line joined), pictures, form objects
    /// and paths that paint. Shadings, clip-only paths, and paths and
    /// pictures over half of `page` (its area) are left out (backgrounds).
    /// `old` is the block's old box.
    pub(crate) fn others(&self, e: &TextEdit, old: [f32; 4], page: f32) -> Vec<Other> {
        let c = &self.content;
        let own: std::collections::HashSet<(usize, usize)> = e
            .lines
            .iter()
            .flat_map(|l| l.glyphs.iter())
            .filter_map(|k| self.by_key.get(k))
            .map(|g| (g.el, g.g))
            .collect();
        let has_old = old[2] > old[0] && old[3] > old[1];
        let holds = |r: &[f32; 4]| {
            has_old && r[0] <= old[0] + 0.5 && r[1] <= old[1] + 0.5 && r[2] >= old[2] - 0.5 && r[3] >= old[3] - 0.5
        };
        let big = |r: &[f32; 4]| (r[2] - r[0]) * (r[3] - r[1]) > page / 2.0;
        let mut out = Vec::new();
        // A thin box (a ruled line) is given some thickness.
        let thick = |mut r: [f32; 4]| {
            for (a, b) in [(0, 2), (1, 3)] {
                if r[b] - r[a] < 1.0 {
                    let m = (r[a] + r[b]) / 2.0;
                    r[a] = m - 0.5;
                    r[b] = m + 0.5;
                }
            }
            r
        };
        for (i, el) in c.elements.iter().enumerate() {
            match el {
                Element::Text(run) => {
                    let mut cur: Option<([f32; 4], f32)> = None;
                    for (j, g) in run.glyphs.iter().enumerate() {
                        let b = g.bbox;
                        if own.contains(&(i, j)) {
                            // The join stops at the block's own glyph.
                            if let Some((r, _)) = cur.take() {
                                out.push(Other { rect: r, frame: false });
                            }
                            continue;
                        }
                        if !(valid(&b) && b[2] > b[0] && b[3] > b[1]) {
                            continue;
                        }
                        cur = match cur {
                            // Glyphs of one line, no more than an em apart.
                            Some((r, y))
                                if (y - g.y).abs() < 0.5 && (b[0] - r[2]).max(r[0] - b[2]) <= run.size.abs() =>
                            {
                                Some(([r[0].min(b[0]), r[1].min(b[1]), r[2].max(b[2]), r[3].max(b[3])], y))
                            }
                            prev => {
                                if let Some((r, _)) = prev {
                                    out.push(Other { rect: r, frame: false });
                                }
                                Some((b, g.y))
                            }
                        };
                    }
                    if let Some((r, _)) = cur {
                        out.push(Other { rect: r, frame: false });
                    }
                }
                Element::Image(im) if valid(&im.bbox) && !big(&im.bbox) && im.bbox[2] > im.bbox[0] => {
                    out.push(Other { rect: im.bbox, frame: holds(&im.bbox) });
                }
                Element::Form { bbox, .. } if valid(bbox) && bbox[2] > bbox[0] && bbox[3] > bbox[1] => {
                    out.push(Other { rect: *bbox, frame: holds(bbox) });
                }
                Element::Path(p)
                    if (p.stroke || p.fill)
                        && valid(&p.bbox)
                        && p.bbox[2] >= p.bbox[0]
                        && p.bbox[3] >= p.bbox[1]
                        && !big(&p.bbox) =>
                {
                    let r = thick(p.bbox);
                    out.push(Other { rect: r, frame: holds(&r) });
                }
                _ => {}
            }
        }
        // Text grows downwards: what lies wholly above the old bottom never matches.
        // A frame's bottom edge is a strip half a point either side.
        out.retain(|o| o.rect[1] < old[1] + 0.5);
        out
    }
}

/// The file's fonts of edit `e`'s style and looks, whatever the style.
pub(crate) fn read_owns<S: Source>(base: &PdfFile<S>, own_fonts: &mut OwnFonts, e: &TextEdit) -> OwnMap {
    let mut out = OwnMap::new();
    let spans = e.spans_or_style();
    for k in e.style.own.into_iter().chain(spans.iter().filter_map(|s| s.look.own)) {
        if !out.contains_key(&k)
            && let Some(o) = own_fonts.get(base, k)
        {
            out.insert(k, o);
        }
    }
    out
}

/// Each line's box with text (left, bottom, right, top, user space): its
/// clusters' edges and the caret's top and bottom.
pub(crate) fn line_boxes(caret: &Caret) -> Vec<[f32; 4]> {
    caret
        .lines
        .iter()
        .filter(|l| !l.clusters.is_empty())
        .map(|l| {
            let (x0, x1) = l.clusters.iter().fold((f32::MAX, f32::MIN), |(a, b), c| (a.min(c[2]), b.max(c[3])));
            [x0, l.bottom, x1, l.top]
        })
        .collect()
}

/// Whether two boxes share area or touch.
fn touch(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] <= b[2] + 0.5 && b[0] <= a[2] + 0.5 && a[1] <= b[3] && b[1] <= a[3]
}

/// A box with only finite numbers.
fn valid(r: &[f32; 4]) -> bool {
    r.iter().all(|v| v.is_finite())
}

/// Where the lines' boxes (user space, left, bottom, right, top) run over
/// `others` below `old_bottom`: the intersections, merged where they touch
/// on one line. A frame counts by its four edges, as 1 pt strips.
pub(crate) fn over_runs(others: &[Other], lines: &[[f32; 4]], old_bottom: f32) -> Vec<[f32; 4]> {
    let mut out = Vec::new();
    for l in lines {
        let part = [l[0], l[1], l[2], l[3].min(old_bottom)];
        if part[3] <= part[1] {
            continue;
        }
        let mut hits: Vec<[f32; 4]> = Vec::new();
        let mut add = |r: &[f32; 4]| {
            let x = [part[0].max(r[0]), part[1].max(r[1]), part[2].min(r[2]), part[3].min(r[3])];
            if x[2] > x[0] && x[3] > x[1] {
                hits.push(x);
            }
        };
        for o in others {
            let r = o.rect;
            if o.frame {
                for s in [
                    [r[0], r[1] - 0.5, r[2], r[1] + 0.5],
                    [r[0], r[3] - 0.5, r[2], r[3] + 0.5],
                    [r[0] - 0.5, r[1], r[0] + 0.5, r[3]],
                    [r[2] - 0.5, r[1], r[2] + 0.5, r[3]],
                ] {
                    add(&s);
                }
            } else {
                add(&r);
            }
        }
        hits.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut merged: Vec<[f32; 4]> = Vec::new();
        for h in hits {
            match merged.last_mut() {
                Some(m) if touch(m, &h) => *m = [m[0].min(h[0]), m[1].min(h[1]), m[2].max(h[2]), m[3].max(h[3])],
                _ => merged.push(h),
            }
        }
        out.extend(merged);
    }
    out
}

/// Glyph `g` as the caret needs it (its edges along the baseline).
fn kept_glyph(c: &PageContent, g: &GlyphRef) -> Option<KeptGlyph> {
    let Some(Element::Text(run)) = c.elements.get(g.el) else { return None };
    let glyph = run.glyphs.get(g.g)?;
    Some(KeptGlyph {
        text: glyph.text.clone(),
        x0: glyph.x,
        x1: glyph.x + glyph.adv,
        mid: (glyph.bbox[0] + glyph.bbox[2]) / 2.0,
    })
}
