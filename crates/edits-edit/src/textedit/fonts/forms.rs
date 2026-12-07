//! Arabic letter forms of the file's own font, learned from the page: which
//! code draws each letter in each joining form (isolated, initial, medial,
//! final), lam-alef ligatures, and marks with where they sit (spec 5.3).
//! Subsets from Word and Chrome carry no shaping rules, but the page shows
//! the forms they drew; the own path sets new Arabic with those.

use std::collections::HashMap;

use crate::content::layout::{Line, is_mark, letters};
use crate::content::{Element, Glyph, PageContent, TextRun};
use crate::pdf::Ref;

/// How a character joins its neighbours (Unicode's joining types).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Joining {
    /// Joins on both sides (beh).
    Dual,
    /// Joins only the letter before it (alef, dal, reh, waw).
    Right,
    /// Makes its neighbours join (tatweel, ZWJ).
    Causing,
    /// Skipped by joining (marks).
    Transparent,
    /// Joins nothing (hamza, digits, spaces, Latin).
    None,
}

/// Right-joining letters of the Arabic blocks (Unicode's ArabicShaping.txt,
/// joining type R).
const RIGHT: &[(u32, u32)] = &[
    (0x0622, 0x0625),
    (0x0627, 0x0627),
    (0x0629, 0x0629),
    (0x062F, 0x0632),
    (0x0648, 0x0648),
    (0x0671, 0x0673),
    (0x0675, 0x0677),
    (0x0688, 0x0699),
    (0x06C0, 0x06C0),
    (0x06C3, 0x06CB),
    (0x06CD, 0x06CD),
    (0x06CF, 0x06CF),
    (0x06D2, 0x06D3),
    (0x06D5, 0x06D5),
    (0x06EE, 0x06EF),
    (0x0759, 0x075B),
    (0x076B, 0x076C),
    (0x0771, 0x0771),
    (0x0773, 0x0774),
    (0x0778, 0x0779),
    (0x08AA, 0x08AC),
    (0x08AE, 0x08AE),
    (0x08B1, 0x08B2),
    (0x08B9, 0x08B9),
];

/// Letters and signs of the Arabic blocks that join nothing (joining type
/// U): hamza, high hamza, small waw and yeh, low alef, small Farsi yeh and
/// the disputed end of ayah.
const NON_JOINING: &[u32] = &[0x0621, 0x0674, 0x06E5, 0x06E6, 0x08AD, 0x08C9, 0x08E2];

/// How `ch` joins, by Unicode's joining types: letters of U+0620-06FF,
/// 0750-077F and 08A0-08FF are dual-joining unless listed as right-joining
/// or non-joining; combining marks are transparent.
pub fn joining(ch: char) -> Joining {
    let u = ch as u32;
    if u == 0x0640 || u == 0x200D {
        return Joining::Causing;
    }
    if NON_JOINING.contains(&u) {
        return Joining::None;
    }
    // Combining marks of Arabic Extended-A that `is_mark` leaves out.
    if is_mark(ch) || (0x08CA..=0x08D2).contains(&u) {
        return Joining::Transparent;
    }
    if RIGHT.iter().any(|&(a, b)| (a..=b).contains(&u)) {
        return Joining::Right;
    }
    if matches!(u, 0x0620..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF) && ch.is_alphabetic() {
        return Joining::Dual;
    }
    Joining::None
}

/// The shape a joining letter takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Form {
    Isolated,
    Initial,
    Medial,
    Final,
}

/// The form of each character of `word` by the Unicode joining rules,
/// marks skipped: None for characters that are not joining letters (marks,
/// non-joining letters such as hamza, digits, spaces, ZWJ).
pub fn forms(word: &[char]) -> Vec<Option<Form>> {
    let types: Vec<Joining> = word.iter().map(|&c| joining(c)).collect();
    let near = |range: &mut dyn Iterator<Item = usize>| range.map(|j| types[j]).find(|&t| t != Joining::Transparent);
    (0..word.len())
        .map(|i| {
            let me = types[i];
            if !matches!(me, Joining::Dual | Joining::Right) && word[i] != '\u{640}' {
                return None;
            }
            let prev = near(&mut (0..i).rev());
            let next = near(&mut (i + 1..word.len()));
            let back = matches!(prev, Some(Joining::Dual | Joining::Causing));
            let fwd = matches!(me, Joining::Dual | Joining::Causing)
                && matches!(next, Some(Joining::Dual | Joining::Right | Joining::Causing));
            Some(match (back, fwd) {
                (true, true) => Form::Medial,
                (true, false) => Form::Final,
                (false, true) => Form::Initial,
                (false, false) => Form::Isolated,
            })
        })
        .collect()
}

/// The form an Arabic presentation form (U+FB50 to FBFF, U+FE80 to FEFC) shows.
/// Each letter's forms come together, isolated, final, initial, medial, so
/// a form's place among the characters before it that stand for the same
/// letter says which it is.
pub(crate) fn presentation_form(c: char) -> Option<Form> {
    use unicode_normalization::UnicodeNormalization;
    let u = c as u32;
    match u {
        0xFBE8 => return Some(Form::Initial),
        0xFBE9 => return Some(Form::Medial),
        0xFB50..=0xFBE7 | 0xFBFC..=0xFBFF | 0xFE80..=0xFEFC => {}
        _ => return None,
    }
    let key = |u: u32| char::from_u32(u).map(|c| c.to_string().nfkc().collect::<String>());
    let own = key(u)?;
    if own == c.to_string() || !own.chars().next().is_some_and(|f| joining(f) != Joining::None || f == '\u{621}') {
        return None;
    }
    let mut at = 0;
    while at < 3 && key(u - at - 1).as_ref() == Some(&own) {
        at += 1;
    }
    Some([Form::Isolated, Form::Final, Form::Initial, Form::Medial][at as usize])
}

/// One glyph of an entry: its code and its origin's offset from the
/// entry's first glyph, along and across the baseline, as a share of the
/// size.
#[derive(Clone, Debug, PartialEq)]
pub struct FormGlyph {
    pub code: u32,
    pub dx: f32,
    pub dy: f32,
}

/// What draws one letter in one form: a body, then any dots drawn apart
/// (Chrome). `advance` is the widest glyph's width, as a share of the size.
#[derive(Clone, Debug, PartialEq)]
pub struct FormEntry {
    pub glyphs: Vec<FormGlyph>,
    pub advance: f32,
}

impl FormEntry {
    /// The same glyphs: equal codes, offsets within 1% of the size. Dots
    /// are placed by the producer's rounding, so a little play is allowed;
    /// a different dot position is farther than that.
    fn same(&self, o: &FormEntry) -> bool {
        self.glyphs.len() == o.glyphs.len()
            && self
                .glyphs
                .iter()
                .zip(&o.glyphs)
                .all(|(a, b)| a.code == b.code && (a.dx - b.dx).abs() < 0.01 && (a.dy - b.dy).abs() < 0.01)
    }
}

/// Values seen for each key, with how often: the most common wins, a tie
/// the first seen.
struct Tally<K, V>(HashMap<K, Vec<(V, usize)>>);

impl<K: std::hash::Hash + Eq, V> Tally<K, V> {
    fn new() -> Self {
        Tally(HashMap::new())
    }

    fn add(&mut self, k: K, v: V, same: impl Fn(&V, &V) -> bool) {
        let seen = self.0.entry(k).or_default();
        match seen.iter_mut().find(|(w, _)| same(w, &v)) {
            Some((_, n)) => *n += 1,
            None => seen.push((v, 1)),
        }
    }

    fn best(self) -> HashMap<K, V> {
        self.0
            .into_iter()
            .filter_map(|(k, seen)| {
                let mut best: Option<(V, usize)> = None;
                for (v, n) in seen {
                    if best.as_ref().is_none_or(|b| n > b.1) {
                        best = Some((v, n));
                    }
                }
                best.map(|(v, _)| (k, v))
            })
            .collect()
    }
}

/// A font's Arabic letter forms as one page draws them.
#[derive(Debug, Default)]
pub struct FormTable {
    letters: HashMap<(char, Form), FormEntry>,
    /// Lam-alef ligatures by the alef and the ligature's form.
    lam_alef: HashMap<(char, Form), FormEntry>,
    marks: HashMap<char, u32>,
    /// A mark's origin from its letter's first glyph, by the letter, its
    /// form and the mark.
    #[allow(dead_code)] // read by `shape` (next task)
    mark_offsets: HashMap<(char, Form, char), (f32, f32)>,
}

const LAM: char = '\u{644}';

fn is_alef(c: char) -> bool {
    matches!(c as u32, 0x0622 | 0x0623 | 0x0625 | 0x0627)
}

impl FormTable {
    /// What the page's `lines` show of font `font`: each unit drawn wholly
    /// in it gives its letter's form (from its neighbours in the line's
    /// logical text, or from a presentation form it is mapped to) the glyphs
    /// that drew it. None when nothing was learned.
    pub fn learn(c: &PageContent, lines: &[Line], font: Ref) -> Option<FormTable> {
        let mut letters_t = Tally::new();
        let mut lam_alef = Tally::new();
        let mut marks = Tally::new();
        let mut offsets = Tally::new();
        // A mark's offset is compared more tightly than an entry's (0.1% of
        // the size): it is one number per letter and mark, and the most
        // common one is the producer's own placement.
        let near = |a: &(f32, f32), b: &(f32, f32)| (a.0 - b.0).abs() < 0.001 && (a.1 - b.1).abs() < 0.001;
        for line in lines {
            if line.invisible || !line.logical.chars().any(|ch| joining(ch) != Joining::None) {
                continue;
            }
            let chars: Vec<(usize, char)> = line.logical.char_indices().collect();
            let word: Vec<char> = chars.iter().map(|c| c.1).collect();
            let forms = forms(&word);
            for unit in &line.units {
                let Some(u) = read_unit(c, line, &unit.glyphs, font) else { continue };
                let first = chars.partition_point(|&(b, _)| b < unit.range.start);
                let base: Vec<usize> = (first..chars.len())
                    .take_while(|&i| chars[i].0 < unit.range.end)
                    .filter(|&i| !is_mark(chars[i].1))
                    .collect();
                let own = u.body_text.chars().find_map(presentation_form);
                match base[..] {
                    [i] => {
                        let letter = chars[i].1;
                        let Some(form) = own.or(forms[i]) else { continue };
                        for &(m, code, off) in &u.marks {
                            marks.add(m, code, |a, b| a == b);
                            offsets.add((letter, form, m), off, near);
                        }
                        letters_t.add((letter, form), u.entry, FormEntry::same);
                    }
                    [i, j] if chars[i].1 == LAM && is_alef(chars[j].1) => {
                        // A ligature form (U+FEF5-FEFC) says it; a map that
                        // names the ligature as lam and alef forms (FEDF FE8E)
                        // says it by the lam's: joined to the letter before
                        // (medial), the ligature is final. Without either,
                        // the lam's neighbours decide.
                        let form = match own.or(forms[i]) {
                            Some(Form::Medial | Form::Final) => Form::Final,
                            _ => Form::Isolated,
                        };
                        for &(m, code, _) in &u.marks {
                            marks.add(m, code, |a, b| a == b);
                        }
                        lam_alef.add((chars[j].1, form), u.entry, FormEntry::same);
                    }
                    _ => {}
                }
            }
        }
        let t = FormTable {
            letters: letters_t.best(),
            lam_alef: lam_alef.best(),
            marks: marks.best(),
            mark_offsets: offsets.best(),
        };
        let empty = t.letters.is_empty() && t.lam_alef.is_empty() && t.marks.is_empty();
        (!empty).then_some(t)
    }

    // The lookups below are read by the own path's shaping (next task).
    #[allow(dead_code)]
    pub fn entry(&self, letter: char, form: Form) -> Option<&FormEntry> {
        self.letters.get(&(letter, form))
    }

    #[allow(dead_code)]
    pub fn lam_alef(&self, alef: char, form: Form) -> Option<&FormEntry> {
        self.lam_alef.get(&(alef, form))
    }

    #[allow(dead_code)]
    pub fn mark(&self, mark: char) -> Option<u32> {
        self.marks.get(&mark).copied()
    }

    #[allow(dead_code)]
    pub fn mark_offset(&self, letter: char, form: Form, mark: char) -> Option<(f32, f32)> {
        self.mark_offsets.get(&(letter, form, mark)).copied()
    }
}

/// Copies of one glyph closer than this (a share of the size) are one
/// glyph drawn twice for fake bold.
const BOLD_COPY: f32 = 0.05;

/// A unit's glyphs as learning reads them.
struct UnitGlyphs {
    entry: FormEntry,
    /// The body glyph's own text (a presentation form says its form).
    body_text: String,
    /// Each mark: its character, code and offset from the body.
    marks: Vec<(char, u32, (f32, f32))>,
}

/// The glyphs `idx` (into `line.glyphs`) when all are in font `font`, with
/// one body (repeats of it, drawn for fake bold, left out), parts and marks
/// of one character each. None for anything else: glyphs with no text or
/// in another font, positions or sizes that are not finite, two bodies.
fn read_unit(c: &PageContent, line: &Line, idx: &[usize], font: Ref) -> Option<UnitGlyphs> {
    let mut gs: Vec<(&TextRun, &Glyph)> = Vec::with_capacity(idx.len());
    for &j in idx {
        let r = line.glyphs.get(j)?;
        let Some(Element::Text(run)) = c.elements.get(r.el) else { return None };
        let g = run.glyphs.get(r.g)?;
        let ok = run.font.dict == Some(font) && run.size.is_finite() && run.size > 0.0;
        if !ok || !g.x.is_finite() || !g.y.is_finite() {
            return None;
        }
        gs.push((run, g));
    }
    let mark_of = |g: &Glyph| {
        let t = letters(&g.text);
        let mut it = t.chars();
        match (it.next(), it.next()) {
            (Some(m), None) if is_mark(m) => Some(m),
            _ => None,
        }
    };
    let mut body: Option<(&TextRun, &Glyph)> = None;
    for &(run, g) in &gs {
        if g.part || mark_of(g).is_some() {
            continue;
        }
        // No text, or a letter drawn with its mark in one glyph (that
        // glyph would bring the mark wherever the letter goes).
        if g.text.is_empty() || letters(&g.text).chars().any(is_mark) {
            return None;
        }
        match body {
            None => body = Some((run, g)),
            Some((_, b)) if b.code == g.code => {}
            Some(_) => return None,
        }
    }
    let (brun, b) = body?;
    let (dir, size) = (line.dir, brun.size);
    if !dir[0].is_finite() || !dir[1].is_finite() {
        return None;
    }
    let off = |g: &Glyph| {
        let (x, y) = (g.x - b.x, g.y - b.y);
        ((x * dir[0] + y * dir[1]) / size, (y * dir[0] - x * dir[1]) / size)
    };
    let width = |run: &TextRun, g: &Glyph| run.font.width(g.code) as f32;
    let mut glyphs = vec![FormGlyph { code: b.code, dx: 0.0, dy: 0.0 }];
    let mut advance = width(brun, b);
    let mut marks = Vec::new();
    for &(run, g) in &gs {
        let (dx, dy) = off(g);
        if !dx.is_finite() || !dy.is_finite() {
            return None;
        }
        if g.part {
            // A dot drawn again a hair away (fake bold) is the same dot.
            let copy = glyphs[1..]
                .iter()
                .any(|o| o.code == g.code && (o.dx - dx).abs() < BOLD_COPY && (o.dy - dy).abs() < BOLD_COPY);
            if !copy {
                glyphs.push(FormGlyph { code: g.code, dx, dy });
                advance = advance.max(width(run, g));
            }
        } else if let Some(m) = mark_of(g)
            && !marks.iter().any(|&(n, code, _)| n == m && code == g.code)
        {
            // Once per mark: a copy drawn for fake bold is the same mark.
            marks.push((m, g.code, (dx, dy)));
        }
    }
    if !advance.is_finite() {
        return None;
    }
    Some(UnitGlyphs { entry: FormEntry { glyphs, advance }, body_text: b.text.clone(), marks })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::layout::layout;
    use crate::content::tests::{HELV, pdf_with};
    use crate::content::{Element, PageContent, page_content};
    use crate::pdf::PdfFile;

    const BEH: char = '\u{628}';
    const TEH: char = '\u{62A}';
    const SEEN: char = '\u{633}';
    const LAM: char = '\u{644}';
    const ALEF: char = '\u{627}';
    const YEH: char = '\u{64A}';
    const DAL: char = '\u{62F}';
    const REH: char = '\u{631}';
    const FATHA: char = '\u{64E}';
    const SHADDA: char = '\u{651}';
    const MEEM: char = '\u{645}';

    fn hex(s: &str) -> String {
        s.encode_utf16().map(|u| format!("{u:04X}")).collect()
    }

    /// One span: Helvetica `codes` drawn at (x, y), standing for `text`.
    fn span(x: f32, y: f32, codes: &str, text: &str) -> String {
        format!("BT /F1 10 Tf {x} {y} Td /Span <</ActualText <FEFF{}>>> BDC ({codes}) Tj EMC ET ", hex(text))
    }

    /// A right-to-left word on y 700 ending (on the left) before `right`:
    /// each letter (code, text) in reading order, 6 pt apart (the codes
    /// used are 5.56 pt wide at 10 pt). Gives the content and where the
    /// next word may end.
    fn word(right: f32, letters: &[(&str, &str)]) -> (String, f32) {
        let mut src = String::new();
        let mut x = right;
        for (codes, text) in letters {
            x -= 6.0;
            src += &span(x, 700.0, codes, text);
        }
        (src, x - 10.0)
    }

    /// Words laid right to left from x 300.
    fn line(words: &[&[(&str, &str)]]) -> String {
        let mut right = 300.0;
        let mut src = String::new();
        for w in words {
            let (s, r) = word(right, w);
            src += &s;
            right = r;
        }
        src
    }

    fn page(src: &str) -> (PageContent, Vec<crate::content::layout::Line>, crate::pdf::Ref) {
        let f = PdfFile::open(pdf_with(src.as_bytes(), HELV)).unwrap();
        let c = page_content(&f, 0).unwrap();
        let font = c.runs().next().unwrap().font.dict.unwrap();
        let lines = layout(&c).lines;
        (c, lines, font)
    }

    fn learn(src: &str) -> FormTable {
        let (c, lines, font) = page(src);
        FormTable::learn(&c, &lines, font).expect("something learned")
    }

    fn s(c: char) -> String {
        c.to_string()
    }

    fn code(t: &FormTable, letter: char, form: Form) -> Option<u32> {
        t.entry(letter, form).map(|e| e.glyphs[0].code)
    }

    #[test]
    fn joining_types_follow_the_table() {
        assert_eq!(joining(ALEF), Joining::Right);
        assert_eq!(joining(BEH), Joining::Dual);
        assert_eq!(joining('\u{621}'), Joining::None, "hamza");
        assert_eq!(joining('\u{640}'), Joining::Causing, "tatweel");
        assert_eq!(joining(FATHA), Joining::Transparent);
        assert_eq!(joining('a'), Joining::None);
        assert_eq!(joining('\u{200C}'), Joining::None, "zero width non-joiner");
        assert_eq!(joining('\u{200D}'), Joining::Causing, "zero width joiner");
        assert_eq!(joining('\u{661}'), Joining::None, "a digit");
        assert_eq!(joining('\u{60C}'), Joining::None, "a comma");
        assert_eq!(joining('\u{6CC}'), Joining::Dual, "Farsi yeh");
        assert_eq!(joining('\u{698}'), Joining::Right, "jeh");
    }

    #[test]
    fn joining_types_match_unicode_in_the_supplement_blocks() {
        let at = |u: u32| joining(char::from_u32(u).unwrap());
        for u in [0x0759, 0x075B, 0x076B, 0x076C, 0x0771, 0x0773, 0x0774, 0x0778, 0x0779] {
            assert_eq!(at(u), Joining::Right, "U+{u:04X}");
        }
        for u in [0x08AA, 0x08AB, 0x08AC, 0x08AE, 0x08B1, 0x08B2, 0x08B9] {
            assert_eq!(at(u), Joining::Right, "U+{u:04X}");
        }
        for u in [0x08AD, 0x06E5, 0x06E6, 0x08C9, 0x08E2, 0x0674, 0x06D4, 0x06DE] {
            assert_eq!(at(u), Joining::None, "U+{u:04X}");
        }
        for u in [0x0750, 0x075C, 0x0772, 0x077F, 0x08A0, 0x08AF, 0x08B3, 0x08BA, 0x08C8, 0x06FA, 0x06FF, 0x0620] {
            assert_eq!(at(u), Joining::Dual, "U+{u:04X}");
        }
        for u in [0x08CA, 0x08D2, 0x08D3, 0x08FF, 0x0670] {
            assert_eq!(at(u), Joining::Transparent, "U+{u:04X}");
        }
    }

    #[test]
    fn forms_of_a_word() {
        use Form::*;
        assert_eq!(forms(&[BEH, YEH, TEH]), vec![Some(Initial), Some(Medial), Some(Final)]);
        // Dal and alef join nothing after them: each letter of "dar"
        // stands alone.
        assert_eq!(forms(&[DAL, ALEF, REH]), vec![Some(Isolated), Some(Isolated), Some(Isolated)]);
        assert_eq!(forms(&[BEH, ALEF, REH]), vec![Some(Initial), Some(Final), Some(Isolated)]);
        // A mark is skipped and has no form.
        assert_eq!(forms(&[BEH, FATHA, YEH, TEH]), vec![Some(Initial), None, Some(Medial), Some(Final)]);
        // A space or a digit breaks joining.
        assert_eq!(forms(&[BEH, ' ', BEH]), vec![Some(Isolated), None, Some(Isolated)]);
        assert_eq!(forms(&[BEH, '\u{640}', BEH]), vec![Some(Initial), Some(Medial), Some(Final)]);
        assert!(forms(&[]).is_empty());
    }

    #[test]
    fn a_page_teaches_each_letter_form() {
        let beh = s(BEH);
        let t = learn(&line(&[&[("a", &beh), ("b", &beh), ("d", &beh)], &[("e", &beh)]]));
        assert_eq!(code(&t, BEH, Form::Initial), Some('a' as u32));
        assert_eq!(code(&t, BEH, Form::Medial), Some('b' as u32));
        assert_eq!(code(&t, BEH, Form::Final), Some('d' as u32));
        assert_eq!(code(&t, BEH, Form::Isolated), Some('e' as u32));
        let e = t.entry(BEH, Form::Initial).unwrap();
        assert_eq!(e.glyphs.len(), 1);
        assert!((e.advance - 0.556).abs() < 1e-4, "{}", e.advance);
        assert_eq!((e.glyphs[0].dx, e.glyphs[0].dy), (0.0, 0.0));
        assert!(t.entry(TEH, Form::Initial).is_none());
    }

    #[test]
    fn a_presentation_form_names_its_own_form() {
        let t = learn(&line(&[&[("a", "\u{FEE0}")]]));
        assert_eq!(code(&t, LAM, Form::Medial), Some('a' as u32));
        assert!(t.entry(LAM, Form::Isolated).is_none(), "its neighbours say isolated");
        assert_eq!(presentation_form('\u{FE91}'), Some(Form::Initial), "beh initial");
        assert_eq!(presentation_form('\u{FE90}'), Some(Form::Final), "beh final");
        assert_eq!(presentation_form('\u{FE8D}'), Some(Form::Isolated), "alef");
        assert_eq!(presentation_form('\u{FEFC}'), Some(Form::Final), "lam-alef final");
        assert_eq!(presentation_form('\u{FBFE}'), Some(Form::Initial), "Farsi yeh initial");
        assert_eq!(presentation_form('\u{FBE8}'), Some(Form::Initial), "alef maksura initial");
        assert_eq!(presentation_form('\u{FE71}'), None, "a mark on tatweel");
        assert_eq!(presentation_form(BEH), None);
    }

    #[test]
    fn a_conflicting_form_keeps_the_most_common_code() {
        let (beh, teh) = (s(BEH), s(TEH));
        let t = learn(&line(&[&[("a", &beh), ("d", &teh)], &[("b", &beh), ("d", &teh)], &[("a", &beh), ("d", &teh)]]));
        assert_eq!(code(&t, BEH, Form::Initial), Some('a' as u32));
        assert_eq!(code(&t, TEH, Form::Final), Some('d' as u32));
        // A tie keeps the first seen (reading order: the rightmost word).
        let t = learn(&line(&[&[("b", &beh), ("d", &teh)], &[("a", &beh), ("d", &teh)]]));
        assert_eq!(code(&t, BEH, Form::Initial), Some('b' as u32));
    }

    #[test]
    fn chromes_dotted_parts_join_their_letter_entry() {
        // Chrome draws beh as a dotless body (m) and its dot (i) before it,
        // with the letter as the span's ActualText.
        let t = learn(&span(100.0, 700.0, "im", &s(BEH)));
        let e = t.entry(BEH, Form::Isolated).expect("beh");
        assert_eq!(e.glyphs.len(), 2, "{e:?}");
        assert_eq!(e.glyphs[0].code, 'm' as u32, "the body first");
        assert_eq!(e.glyphs[1].code, 'i' as u32);
        assert!((e.glyphs[1].dx + 0.222).abs() < 1e-3, "{e:?}");
        assert!(e.glyphs[1].dy.abs() < 1e-4, "{e:?}");
        assert!((e.advance - 0.833).abs() < 1e-4, "the widest: {e:?}");
    }

    #[test]
    fn lam_alef_is_learned_as_a_ligature() {
        let la: String = [LAM, ALEF].iter().collect();
        let t = learn(&line(&[&[("a", &la)]]));
        assert_eq!(t.lam_alef(ALEF, Form::Isolated).map(|e| e.glyphs[0].code), Some('a' as u32));
        assert!(t.entry(LAM, Form::Initial).is_none(), "not a letter entry");
        // After beh the lam joins: the ligature is final.
        let t = learn(&line(&[&[("b", &s(BEH)), ("d", &la)]]));
        assert_eq!(t.lam_alef(ALEF, Form::Final).map(|e| e.glyphs[0].code), Some('d' as u32));
        assert_eq!(code(&t, BEH, Form::Initial), Some('b' as u32));
        // The presentation form says which.
        let t = learn(&line(&[&[("a", "\u{FEFC}")]]));
        assert_eq!(t.lam_alef(ALEF, Form::Final).map(|e| e.glyphs[0].code), Some('a' as u32));
    }

    #[test]
    fn lam_alef_named_as_two_presentation_forms_is_a_ligature() {
        // Lam initial and alef final: the ligature alone.
        let t = learn(&line(&[&[("a", "\u{FEDF}\u{FE8E}")]]));
        assert_eq!(t.lam_alef(ALEF, Form::Isolated).map(|e| e.glyphs[0].code), Some('a' as u32));
        // Lam medial and alef final: joined to the letter before.
        let t = learn(&line(&[&[("a", "\u{FEE0}\u{FE8E}")]]));
        assert_eq!(t.lam_alef(ALEF, Form::Final).map(|e| e.glyphs[0].code), Some('a' as u32));
        assert!(t.lam_alef(ALEF, Form::Isolated).is_none());
    }

    #[test]
    fn fake_bold_dots_are_one_dot() {
        // Chrome's beh (body m, dot i) drawn twice 0.2 pt apart.
        let src = span(100.0, 700.0, "im", &s(BEH)) + &span(100.2, 700.0, "im", &s(BEH));
        let t = learn(&src);
        let e = t.entry(BEH, Form::Isolated).expect("beh");
        assert_eq!(e.glyphs.iter().map(|g| g.code).collect::<Vec<_>>(), vec!['m' as u32, 'i' as u32], "{e:?}");
    }

    #[test]
    fn a_glyph_for_several_letters_teaches_none_of_them() {
        // One glyph standing for beh-meem (a ligature), then a teh.
        let bm: String = [BEH, MEEM].iter().collect();
        let t = learn(&line(&[&[("a", &bm)], &[("d", &s(TEH))]]));
        assert_eq!(code(&t, TEH, Form::Isolated), Some('d' as u32));
        for form in [Form::Isolated, Form::Initial, Form::Medial, Form::Final] {
            assert!(t.entry(BEH, form).is_none() && t.entry(MEEM, form).is_none(), "{form:?}");
        }
    }

    #[test]
    fn marks_learn_their_code_and_offset() {
        // Beh, seen with a shadda over it, teh: the seen is medial.
        let src = span(94.0, 700.0, "b", &s(SEEN))
            + &span(95.7, 701.0, "i", &s(SHADDA))
            + &span(100.0, 700.0, "a", &s(BEH))
            + &span(88.0, 700.0, "d", &s(TEH));
        let (c, lines, font) = page(&src);
        let logical: Vec<char> = lines[0].logical.chars().collect();
        assert_eq!(logical, vec![BEH, SEEN, SHADDA, TEH]);
        let t = FormTable::learn(&c, &lines, font).unwrap();
        assert_eq!(code(&t, SEEN, Form::Medial), Some('b' as u32));
        assert_eq!(t.mark(SHADDA), Some('i' as u32));
        let (dx, dy) = t.mark_offset(SEEN, Form::Medial, SHADDA).expect("offset");
        assert!((dx - 0.17).abs() < 1e-3 && (dy - 0.1).abs() < 1e-3, "{dx} {dy}");
        assert!(t.mark_offset(BEH, Form::Initial, SHADDA).is_none());
        assert_eq!(t.entry(SEEN, Form::Medial).unwrap().glyphs.len(), 1, "the mark is not in the entry");
    }

    #[test]
    fn a_font_without_a_program_learns_no_forms() {
        use crate::textedit::fonts::own::OwnFonts;
        let type3 = "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] \
            /CharProcs << >> /Encoding << /Type /Encoding /Differences [97 /a 98 /b] >> /FirstChar 97 /LastChar 98 /Widths [500 500] >>";
        let src = line(&[&[("a", &s(BEH)), ("b", &s(TEH))]]);
        let f = PdfFile::open(pdf_with(src.as_bytes(), type3)).unwrap();
        let c = page_content(&f, 0).unwrap();
        let k = |c: &PageContent| [0, c.runs().next().unwrap().src.ops.start as u32, 0];
        let own = OwnFonts::new(&c).get(&f, k(&c));
        assert!(own.and_then(|o| o.forms.clone()).is_none());
        // The same page in Helvetica, whose widths are known, learns.
        let f = PdfFile::open(pdf_with(src.as_bytes(), HELV)).unwrap();
        let c = page_content(&f, 0).unwrap();
        let own = OwnFonts::new(&c).get(&f, k(&c)).expect("Helvetica is drawable");
        let forms = own.forms.clone().expect("forms learned");
        assert_eq!(code(&forms, BEH, Form::Initial), Some('a' as u32));
    }

    #[test]
    fn a_latin_page_learns_nothing() {
        let f = PdfFile::open(pdf_with(b"BT /F1 10 Tf 72 700 Td (Hello world) Tj ET", HELV)).unwrap();
        let c = page_content(&f, 0).unwrap();
        let font = c.runs().next().unwrap().font.dict.unwrap();
        assert!(FormTable::learn(&c, &layout(&c).lines, font).is_none());
        let k = [0, c.runs().next().unwrap().src.ops.start as u32, 0];
        let own = crate::textedit::fonts::own::OwnFonts::new(&c).get(&f, k);
        assert!(own.is_none_or(|o| o.forms.is_none()));
    }

    #[test]
    fn learning_survives_bad_glyphs() {
        // A good isolated beh far right; a glyph with no text (code 1); one
        // whose text is U+FFFD; a teh whose x is NaN; a fatha alone on a
        // line of its own.
        let src = span(300.0, 700.0, "a", &s(BEH))
            + "BT /F1 10 Tf 200 700 Td (\\001) Tj ET "
            + &span(180.0, 700.0, "b", "\u{FFFD}")
            + &span(160.0, 700.0, "d", &s(TEH))
            + &span(100.0, 600.0, "i", &s(FATHA))
            + &span(250.0, 700.0, "e", "");
        let (mut c, lines, font) = page(&src);
        for e in &mut c.elements {
            if let Element::Text(run) = e {
                for g in &mut run.glyphs {
                    if g.text == s(TEH) {
                        g.x = f32::NAN;
                    }
                }
            }
        }
        let t = FormTable::learn(&c, &lines, font).expect("the good beh");
        assert_eq!(code(&t, BEH, Form::Isolated), Some('a' as u32));
        assert!(t.entry(TEH, Form::Isolated).is_none(), "NaN position");
        assert!(t.mark(FATHA).is_none(), "a mark with no letter");
        assert!(t.entry('\u{FFFD}', Form::Isolated).is_none());
        // Positions so far apart that the offset overflows: no entry.
        let (mut c, lines, font) = page(&(span(100.0, 700.0, "im", &s(BEH)) + &span(60.0, 700.0, "d", &s(TEH))));
        for e in &mut c.elements {
            if let Element::Text(run) = e {
                for g in &mut run.glyphs {
                    if g.code == 'i' as u32 {
                        g.x = 3.0e38;
                    } else if g.code == 'm' as u32 {
                        g.x = -3.0e38;
                    }
                }
            }
        }
        let t = FormTable::learn(&c, &lines, font).expect("the teh");
        assert!(t.entry(BEH, Form::Isolated).is_none(), "infinite offset");
        // A page of nothing but bad glyphs learns nothing.
        let (c, lines, font) = page(&(span(100.0, 600.0, "i", &s(FATHA)) + &span(180.0, 700.0, "b", "\u{FFFD}")));
        assert!(FormTable::learn(&c, &lines, font).is_none());
        // A zero size: nothing, and no panic.
        let (c, lines, font) = page(&span(100.0, 700.0, "a", &s(BEH)).replace("/F1 10 Tf", "/F1 0 Tf"));
        assert!(FormTable::learn(&c, &lines, font).is_none());
        // Lines that do not match the content (stale indexes) do not panic.
        let (c, _, font) = page(&span(100.0, 700.0, "a", &s(BEH)));
        let (_, other, _) = page(&line(&[&[("a", &s(BEH)), ("b", &s(BEH)), ("d", &s(BEH))]]));
        let _ = FormTable::learn(&c, &other, font);
    }
}
