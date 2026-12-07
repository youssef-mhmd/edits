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

/// A letter that joins (dual- or right-joining).
pub fn is_joining_letter(ch: char) -> bool {
    matches!(joining(ch), Joining::Dual | Joining::Right)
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

/// A ligature's letters and forms, a letter's place in it and its marks.
type LigMark = (Vec<(char, Form)>, usize, Vec<char>);

/// A font's Arabic letter forms as one page draws them.
#[derive(Debug, Default, Clone)]
pub struct FormTable {
    letters: HashMap<(char, Form), FormEntry>,
    /// Lam-alef ligatures by the alef and the ligature's form.
    lam_alef: HashMap<(char, Form), FormEntry>,
    marks: HashMap<char, u32>,
    /// A mark's origin from its letter's first glyph, by the letter, its
    /// form and the mark.
    mark_offsets: HashMap<(char, Form, char), (f32, f32)>,
    /// Lam forms the page drew directly followed by an alef as two glyphs
    /// of their own, by the lam's form and the alef: only then may a
    /// lam-alef with no learned ligature be drawn as two letters.
    lam_alef_apart: std::collections::HashSet<(Form, char)>,
    /// Other ligatures the page drew (Traditional Arabic's noon-khah, Cairo's
    /// lam-yeh), by their letters and forms in logical order.
    ligatures: HashMap<Vec<(char, Form)>, FormEntry>,
    /// Two marks drawn as one glyph (shadda with fatha), by the pair
    /// (`pair`), and the glyph's origin from its letter's first glyph.
    mark_pairs: HashMap<[char; 2], u32>,
    pair_offsets: HashMap<(char, Form, [char; 2]), (f32, f32)>,
    /// Marks on a ligature's letters as the page drew them: by the
    /// ligature, the letter's place in it and its marks, the one glyph's
    /// origin from the ligature's.
    lig_marks: HashMap<LigMark, (f32, f32)>,
    /// Words of joining scripts the page drew wholly in this font, as
    /// read (logical order): a table must set each of them.
    page_words: std::collections::HashSet<String>,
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
        let mut apart = std::collections::HashSet::new();
        let mut ligatures = Tally::new();
        let mut mark_pairs = Tally::new();
        let mut pair_offsets = Tally::new();
        // Letters drawn with their marks as parts of one span (Chrome): told
        // apart once the letter's own glyphs or the marks' codes are known.
        // By the letters (one, or a ligature's) and their forms.
        let mut pending: Vec<(Vec<(char, Form)>, UnitGlyphs)> = Vec::new();
        let mut page_words = std::collections::HashSet::new();
        // A mark's offset is compared more tightly than an entry's (0.1% of
        // the size): it is one number per letter and mark, and the most
        // common one is the producer's own placement.
        let near = |a: &(f32, f32), b: &(f32, f32)| (a.0 - b.0).abs() < 0.001 && (a.1 - b.1).abs() < 0.001;
        for line in lines {
            if line.invisible || !line.logical.chars().any(|ch| joining(ch) != Joining::None) {
                continue;
            }
            drawn_words(c, line, font, &mut page_words);
            let chars: Vec<(usize, char)> = line.logical.char_indices().collect();
            let word: Vec<char> = chars.iter().map(|c| c.1).collect();
            let forms = forms(&word);
            // Letters learned from units of their own: (index, form).
            let mut alone: Vec<(usize, Form)> = Vec::new();
            for unit in &line.units {
                let Some(u) = read_unit(c, line, &unit.glyphs, font) else { continue };
                let first = chars.partition_point(|&(b, _)| b < unit.range.start);
                let base: Vec<usize> = (first..chars.len())
                    .take_while(|&i| chars[i].0 < unit.range.end)
                    .filter(|&i| !is_mark(chars[i].1))
                    .collect();
                let own = u.body_text.chars().find_map(presentation_form);
                if !u.body_marks.is_empty() {
                    let key: Option<Vec<(char, Form)>> = match base[..] {
                        [i] => own.or(forms[i]).map(|f| vec![(chars[i].1, f)]),
                        [i, j] if chars[i].1 == LAM && is_alef(chars[j].1) => None,
                        _ => base.iter().map(|&i| Some((chars[i].1, forms[i]?))).collect(),
                    };
                    if let Some(key) = key.filter(|k| !k.is_empty()) {
                        pending.push((key, u));
                    }
                    continue;
                }
                match base[..] {
                    [i] => {
                        let letter = chars[i].1;
                        let Some(form) = own.or(forms[i]) else { continue };
                        for &(m, code, off) in &u.marks {
                            marks.add(m, code, |a, b| a == b);
                            offsets.add((letter, form, m), off, near);
                        }
                        for &(p, code, off) in &u.pairs {
                            mark_pairs.add(p, code, |a, b| a == b);
                            pair_offsets.add((letter, form, p), off, near);
                        }
                        letters_t.add((letter, form), u.entry, FormEntry::same);
                        alone.push((i, form));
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
                    [_, _, ..] => {
                        let key: Option<Vec<(char, Form)>> =
                            base.iter().map(|&i| Some((chars[i].1, forms[i]?))).collect();
                        if let Some(key) = key {
                            for &(m, code, _) in &u.marks {
                                marks.add(m, code, |a, b| a == b);
                            }
                            ligatures.add(key, u.entry, FormEntry::same);
                        }
                    }
                    _ => {}
                }
            }
            // A lam drawn alone and directly followed (marks aside) by an
            // alef drawn alone: the page sets that lam-alef as two letters.
            for &(i, form) in &alone {
                if chars[i].1 != LAM {
                    continue;
                }
                let Some(j) = (i + 1..chars.len()).find(|&j| !is_mark(chars[j].1)) else { continue };
                if is_alef(chars[j].1) && alone.iter().any(|&(k, _)| k == j) {
                    apart.insert((form, chars[j].1));
                }
            }
        }
        let (mut letters, mut marks, mut mark_offsets) = (letters_t.best(), marks.best(), offsets.best());
        let (mut mark_pairs, mut pair_offsets) = (mark_pairs.best(), pair_offsets.best());
        let mut ligatures = ligatures.best();
        let mut lig_marks = HashMap::new();
        // Each round may teach what the next needs (a mark's code, a letter's dots).
        for _ in 0..4 {
            let before = pending.len();
            pending.retain(|(key, u)| {
                // A letter's marks get their offsets; a ligature's are centred.
                let one = match key[..] {
                    [lf] => Some(lf),
                    _ => None,
                };
                let known = match one {
                    Some(lf) => letters.get(&lf),
                    None => ligatures.get(key),
                };
                let Some((entry, found)) = split_marks(u, known, &marks, &mark_pairs) else { return true };
                // Which of a ligature's letters each mark follows in its text.
                let mut after = HashMap::new();
                let mut n = 0usize;
                for ch in crate::content::layout::letters(&u.body_text).chars() {
                    if is_mark(ch) {
                        after.entry(ch).or_insert(n.saturating_sub(1));
                    } else {
                        n += 1;
                    }
                }
                for (ms, code, off) in found {
                    if one.is_none()
                        && let Some(&t) = after.get(&ms[0])
                    {
                        let mut seq = ms.clone();
                        seq.sort_unstable();
                        lig_marks.entry((key.clone(), t, seq)).or_insert(off);
                    }
                    match ms[..] {
                        [m] => {
                            marks.entry(m).or_insert(code);
                            if let Some((l, f)) = one {
                                mark_offsets.entry((l, f, m)).or_insert(off);
                            }
                        }
                        [a, b] => {
                            mark_pairs.entry(pair(a, b)).or_insert(code);
                            if let Some((l, f)) = one {
                                pair_offsets.entry((l, f, pair(a, b))).or_insert(off);
                            }
                        }
                        _ => {}
                    }
                }
                match one {
                    Some(lf) => letters.entry(lf).or_insert(entry),
                    None => ligatures.entry(key.clone()).or_insert(entry),
                };
                false
            });
            if pending.len() == before {
                break;
            }
        }
        let t = FormTable {
            letters,
            lam_alef: lam_alef.best(),
            marks,
            mark_offsets,
            lam_alef_apart: apart,
            ligatures,
            lig_marks,
            mark_pairs,
            pair_offsets,
            page_words,
        };
        let empty = t.letters.is_empty() && t.lam_alef.is_empty() && t.marks.is_empty();
        (!empty).then_some(t)
    }

    /// The longest learned ligature for the letters of `clusters` from
    /// its start, with how many it takes.
    fn ligature_at<'t>(
        &'t self,
        clusters: &[(usize, Vec<char>)],
        cs: &[(usize, char)],
        fs: &[Option<Form>],
    ) -> Option<(Vec<(char, Form)>, &'t FormEntry)> {
        let most = self.ligatures.keys().map(Vec::len).max()?.min(clusters.len());
        (2..=most).rev().find_map(|n| {
            let key: Vec<(char, Form)> =
                clusters[..n].iter().map(|(i, _)| Some((cs[*i].1, fs[*i]?))).collect::<Option<_>>()?;
            let e = self.ligatures.get(&key)?;
            Some((key, e))
        })
    }

    /// The words of joining scripts the page drew wholly in this font.
    pub fn page_words(&self) -> impl Iterator<Item = &str> {
        self.page_words.iter().map(String::as_str)
    }

    /// Whether the page drew `word` wholly in this font.
    pub fn drew(&self, word: &str) -> bool {
        self.page_words.contains(word)
    }

    pub fn entry(&self, letter: char, form: Form) -> Option<&FormEntry> {
        self.letters.get(&(letter, form))
    }

    pub fn lam_alef(&self, alef: char, form: Form) -> Option<&FormEntry> {
        self.lam_alef.get(&(alef, form))
    }

    pub fn mark(&self, mark: char) -> Option<u32> {
        self.marks.get(&mark).copied()
    }

    pub fn mark_offset(&self, letter: char, form: Form, mark: char) -> Option<(f32, f32)> {
        self.mark_offsets.get(&(letter, form, mark)).copied()
    }

    /// `word` (logical order) as this font draws it: glyphs in visual
    /// order with their places, the advance, and each cluster's edges for
    /// the caret. Joining letters take the forms the page showed (lam-alef
    /// as the ligature when learned, else as two letters), marks their
    /// learned offsets or the centre of their ink (`mark_ink`, a share of
    /// the size from the origin) over their letter, and other characters
    /// their code in `chars` (brackets mirrored at right-to-left levels).
    /// `widths` gives a code's width as a share of the size. None when any
    /// piece is missing: the word then falls back whole.
    pub fn shape(
        &self,
        word: &str,
        chars: &HashMap<char, u32>,
        widths: &dyn Fn(u32) -> f32,
        mark_ink: &dyn Fn(u32) -> Option<(f32, f32)>,
    ) -> Option<Shaped> {
        use unicode_bidi::{BidiInfo, Level};
        let cs: Vec<(usize, char)> = word.char_indices().collect();
        if cs.is_empty() {
            return None;
        }
        let all: Vec<char> = cs.iter().map(|c| c.1).collect();
        let fs = forms(&all);
        let info = BidiInfo::new(word, Some(Level::rtl()));
        let level_at = |b: usize| info.levels.get(b).map_or(1, |l| l.number());
        // Clusters in logical order: a base character's index into `cs`,
        // with the marks (and zero-width joiners) that follow it.
        let mut clusters: Vec<(usize, Vec<char>)> = Vec::new();
        for (i, &(_, ch)) in cs.iter().enumerate() {
            let rides = joining(ch) == Joining::Transparent || matches!(ch, '\u{200C}' | '\u{200D}');
            if rides {
                match clusters.last_mut() {
                    Some(c) => c.1.push(ch),
                    None if is_mark(ch) || joining(ch) == Joining::Transparent => return None,
                    None => {}
                }
            } else {
                clusters.push((i, Vec::new()));
            }
        }
        // Drawn pieces in logical order.
        let mut pieces: Vec<Piece> = Vec::with_capacity(clusters.len());
        let mut k = 0;
        while k < clusters.len() {
            let (i, ref marks) = clusters[k];
            let (start, ch) = cs[i];
            let level = level_at(start);
            // A ligature the page drew for these letters in these forms.
            if let Some((key, lig)) = self.ligature_at(&clusters[k..], &cs, &fs) {
                let n = key.len();
                let mut p = Piece::of(lig, level);
                // Right to left, the first letter is the right end.
                let share = 1.0 / n as f32;
                for (t, (ci, ms)) in clusters[k..k + n].iter().enumerate() {
                    let span = (1.0 - share * (t + 1) as f32, 1.0 - share * t as f32);
                    p.clusters.push((cs[*ci].0, span.0, span.1));
                    // Marks as the page drew them on this ligature's letter.
                    let mut seq = ms.clone();
                    seq.sort_unstable();
                    let drawn = self.lig_marks.get(&(key.clone(), t, seq)).and_then(|&(dx, dy)| {
                        let code = match ms[..] {
                            [m] => self.mark(m)?,
                            [a, b] => *self.mark_pairs.get(&pair(a, b))?,
                            _ => return None,
                        };
                        Some(FormGlyph { code, dx, dy })
                    });
                    match drawn {
                        Some(g) => p.glyphs.push(g),
                        None => p.add_marks(self, ms, None, span, mark_ink)?,
                    }
                }
                pieces.push(p);
                k += n;
                continue;
            }
            // Lam then an alef (no ZWNJ between): the ligature, when the
            // page drew one; else two letters only when the page drew this
            // lam form before this alef as two glyphs. Otherwise the word
            // falls back rather than guess.
            if ch == LAM
                && !marks.contains(&'\u{200C}')
                && let Some(&(j, ref alef_marks)) = clusters.get(k + 1)
                && is_alef(cs[j].1)
            {
                let alef = cs[j].1;
                let form = if matches!(fs[i], Some(Form::Medial | Form::Final)) { Form::Final } else { Form::Isolated };
                if let Some(lig) = self.lam_alef(alef, form) {
                    let mut p = Piece::of(lig, level);
                    // Right to left, the lam is the right half, the alef the left.
                    p.clusters = vec![(start, 0.5, 1.0), (cs[j].0, 0.0, 0.5)];
                    p.add_marks(self, marks, None, (0.5, 1.0), mark_ink)?;
                    p.add_marks(self, alef_marks, None, (0.0, 0.5), mark_ink)?;
                    pieces.push(p);
                    k += 2;
                    continue;
                }
                if !self.lam_alef_apart.contains(&(fs[i]?, alef)) {
                    return None;
                }
            }
            let entry = match fs[i] {
                Some(form) => self.entry(ch, form).map(|e| (Some(form), e.clone())),
                None => None,
            };
            let (form, entry) = match entry {
                Some(e) => e,
                // Not a joining letter (or tatweel the page did not show in
                // this form): the font's code for it.
                None if fs[i].is_none() || ch == '\u{640}' => {
                    let c = if level % 2 == 1 { crate::content::layout::mirror(ch) } else { ch };
                    let code = *chars.get(&c)?;
                    (None, FormEntry { glyphs: vec![FormGlyph { code, dx: 0.0, dy: 0.0 }], advance: widths(code) })
                }
                None => return None,
            };
            let mut p = Piece::of(&entry, level);
            p.clusters = vec![(start, 0.0, 1.0)];
            p.add_marks(self, marks, form.map(|f| (ch, f)), (0.0, 1.0), mark_ink)?;
            pieces.push(p);
            k += 1;
        }
        // Visual order (rule L2): from the highest level down to the lowest
        // odd one, each run at that level or above is reversed.
        let mut order: Vec<usize> = (0..pieces.len()).collect();
        let top = pieces.iter().map(|p| p.level).max().unwrap_or(0);
        let low = pieces.iter().map(|p| p.level).min().unwrap_or(0) | 1;
        let mut l = top;
        while l >= low {
            let mut a = 0;
            while a < order.len() {
                if pieces[order[a]].level < l {
                    a += 1;
                    continue;
                }
                let mut b = a;
                while b < order.len() && pieces[order[b]].level >= l {
                    b += 1;
                }
                order[a..b].reverse();
                a = b;
            }
            l -= 1;
        }
        let mut out = Shaped { glyphs: Vec::new(), advance: 0.0, edges: Vec::new() };
        let mut x = 0.0f32;
        for &n in &order {
            let p = &pieces[n];
            for (gi, g) in p.glyphs.iter().enumerate() {
                out.glyphs.push(ShapedGlyph { code: g.code, x: x + g.dx, y: g.dy, body: gi == 0 });
            }
            let mut cl = p.clusters.clone();
            cl.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (s, f0, f1) in cl {
                out.edges.push((s, x + f0 * p.advance, x + f1 * p.advance));
            }
            x += p.advance;
        }
        out.advance = x;
        let finite = x.is_finite() && out.glyphs.iter().all(|g| g.x.is_finite() && g.y.is_finite());
        finite.then_some(out)
    }
}

#[cfg(test)]
impl FormTable {
    /// This table without the form `form` of `letter`.
    pub(crate) fn without(&self, letter: char, form: Form) -> FormTable {
        let mut t = self.clone();
        t.letters.remove(&(letter, form));
        t
    }
}

/// A word set by `FormTable::shape`: glyphs in visual order, left to
/// right, and per cluster (a base letter with its marks; a lam-alef
/// ligature is two) its byte start in the word and its left and right
/// edges. Places and widths are shares of the size, from the word's left
/// edge on its baseline.
#[derive(Clone, Debug, PartialEq)]
pub struct Shaped {
    pub glyphs: Vec<ShapedGlyph>,
    pub advance: f32,
    pub edges: Vec<(usize, f32, f32)>,
}

/// One glyph of a shaped word: its code and its origin. `body` is true
/// for each piece's body (a letter's or ligature's widest glyph, or a
/// character's one glyph), the first of its piece; false for dots drawn
/// apart and marks. Kerns go between bodies.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapedGlyph {
    pub code: u32,
    pub x: f32,
    pub y: f32,
    pub body: bool,
}

/// One drawn piece of a word while it is shaped: a letter (or lam-alef,
/// or other character) with its marks, glyphs placed from its origin.
struct Piece {
    glyphs: Vec<FormGlyph>,
    advance: f32,
    level: u8,
    /// Byte start and the share of the advance each cluster spans.
    clusters: Vec<(usize, f32, f32)>,
}

impl Piece {
    fn of(e: &FormEntry, level: u8) -> Piece {
        Piece { glyphs: e.glyphs.clone(), advance: e.advance, level, clusters: Vec::new() }
    }

    /// Adds `marks` over the piece: at the offset learned for `base` (its
    /// letter and form) when there is one, else with their ink centred
    /// over the share `span` of the advance, on the baseline. None when a
    /// mark has no code, or neither offset nor ink. Joiners draw nothing.
    fn add_marks(
        &mut self,
        t: &FormTable,
        marks: &[char],
        base: Option<(char, Form)>,
        span: (f32, f32),
        mark_ink: &dyn Fn(u32) -> Option<(f32, f32)>,
    ) -> Option<()> {
        let mut i = 0;
        while i < marks.len() {
            let m = marks[i];
            i += 1;
            if matches!(m, '\u{200C}' | '\u{200D}') {
                continue;
            }
            // Two marks the page drew as one glyph.
            let two = marks.get(i).map(|&n| pair(m, n)).and_then(|p| Some((p, *t.mark_pairs.get(&p)?)));
            let (code, learned) = match two {
                Some((p, code)) => {
                    i += 1;
                    (code, base.and_then(|(l, f)| t.pair_offsets.get(&(l, f, p)).copied()))
                }
                None => (t.mark(m)?, base.and_then(|(l, f)| t.mark_offset(l, f, m))),
            };
            let (dx, dy) = match learned {
                Some(o) => o,
                None => {
                    let (x0, x1) = mark_ink(code)?;
                    let centre = self.advance * (span.0 + span.1) / 2.0;
                    (centre - (x0 + x1) / 2.0, 0.0)
                }
            };
            self.glyphs.push(FormGlyph { code, dx, dy });
        }
        Some(())
    }
}

/// Adds to `out` each word of `line` (between white space) that holds a
/// joining letter and whose glyphs are all in font `font`.
fn drawn_words(c: &PageContent, line: &Line, font: Ref, out: &mut std::collections::HashSet<String>) {
    let in_font = |j: usize| {
        line.glyphs
            .get(j)
            .is_some_and(|r| matches!(c.elements.get(r.el), Some(Element::Text(run)) if run.font.dict == Some(font)))
    };
    let text = &line.logical;
    let mut at = 0;
    for word in text.split(char::is_whitespace) {
        let start = text[at..].find(word).map_or(at, |k| at + k);
        let end = start + word.len();
        at = end;
        if word.is_empty() || !word.chars().any(|ch| matches!(joining(ch), Joining::Dual | Joining::Right)) {
            continue;
        }
        let units: Vec<_> = line.units.iter().filter(|u| u.range.start < end && u.range.end > start).collect();
        let whole = units.iter().all(|u| u.range.start >= start && u.range.end <= end);
        if whole
            && !units.is_empty()
            && units.iter().all(|u| !u.glyphs.is_empty() && u.glyphs.iter().all(|&j| in_font(j)))
        {
            out.insert(word.to_string());
        }
    }
}

/// Copies of one glyph closer than this (a share of the size) are one
/// glyph drawn twice for fake bold.
const BOLD_COPY: f32 = 0.05;

/// A unit's glyphs as learning reads them.
struct UnitGlyphs {
    entry: FormEntry,
    /// Each glyph's width (as `entry.glyphs`), as a share of the size.
    widths: Vec<f32>,
    /// Marks the body's text names (a span over a letter and its marks,
    /// Chrome's): its parts then hold the marks' glyphs too.
    body_marks: Vec<char>,
    /// Two marks drawn as one glyph: the pair, code and offset.
    pairs: Vec<([char; 2], u32, (f32, f32))>,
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
        // No text. A letter named with its marks is told apart later
        // (`split_marks`): one drawn with its mark in one glyph is not.
        if g.text.is_empty() {
            return None;
        }
        match body {
            None => body = Some((run, g)),
            Some((_, b)) if b.code == g.code => {}
            Some(_) => return None,
        }
    }
    // The marks a glyph's code stands for in the font's own map.
    let font_marks = |run: &TextRun, g: &Glyph| -> Option<Vec<char>> {
        let t = letters(&run.font.text(g.code)?);
        (!t.is_empty() && t.chars().all(is_mark)).then(|| t.chars().collect())
    };
    let (orun, orig) = body?;
    // The text goes to the widest glyph of a span: a mark wider than its
    // letter takes it. The letter is then the one part that is no mark.
    let (brun, b) = match font_marks(orun, orig) {
        Some(_) => {
            let letters: Vec<&(&TextRun, &Glyph)> =
                gs.iter().filter(|(r, g)| g.part && font_marks(r, g).is_none()).collect();
            match letters[..] {
                [&(r, g)] => (r, g),
                _ => return None,
            }
        }
        None => (orun, orig),
    };
    let is_part = |g: &Glyph| (g.part && !std::ptr::eq(g, b)) || (!std::ptr::eq(b, orig) && std::ptr::eq(g, orig));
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
    let mut widths = vec![width(brun, b)];
    let mut advance = width(brun, b);
    let mut marks = Vec::new();
    let mut pairs = Vec::new();
    for &(run, g) in &gs {
        let (dx, dy) = off(g);
        if !dx.is_finite() || !dy.is_finite() {
            return None;
        }
        if is_part(g)
            && let Some(ms) = font_marks(run, g)
        {
            // A part the font's map names a mark (Chrome draws a letter's
            // marks inside its span): one mark, or two in one glyph.
            match ms[..] {
                [m] if !marks.iter().any(|&(n, code, _)| n == m && code == g.code) => marks.push((m, g.code, (dx, dy))),
                [a, b] if !pairs.iter().any(|&(p, code, _)| p == pair(a, b) && code == g.code) => {
                    pairs.push((pair(a, b), g.code, (dx, dy)))
                }
                [_] | [_, _] => {}
                _ => return None,
            }
        } else if is_part(g) {
            // A dot drawn again a hair away (fake bold) is the same dot.
            let copy = glyphs[1..]
                .iter()
                .any(|o| o.code == g.code && (o.dx - dx).abs() < BOLD_COPY && (o.dy - dy).abs() < BOLD_COPY);
            if !copy {
                glyphs.push(FormGlyph { code: g.code, dx, dy });
                widths.push(width(run, g));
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
    // Marks the body's text names that no glyph found above draws: parts
    // whose map says nothing, told apart later (`split_marks`).
    let mut body_marks: Vec<char> = letters(&orig.text).chars().filter(|&m| is_mark(m)).collect();
    let drawn = marks.iter().map(|m| m.0).chain(pairs.iter().flat_map(|p| p.0));
    for m in drawn {
        match body_marks.iter().position(|&n| n == m) {
            Some(k) => {
                body_marks.remove(k);
            }
            // A mark drawn that the text does not name.
            None if letters(&orig.text).chars().any(is_mark) => return None,
            None => {}
        }
    }
    Some(UnitGlyphs {
        entry: FormEntry { glyphs, advance },
        widths,
        body_text: orig.text.clone(),
        body_marks,
        marks,
        pairs,
    })
}

/// Two marks as one key, in canonical order.
fn pair(a: char, b: char) -> [char; 2] {
    if a <= b { [a, b] } else { [b, a] }
}

/// A letter drawn with its marks as parts of one span: its own entry (body
/// and dots) and each mark, or two marks drawn as one glyph, with its code
/// and offset from the body. The parts that are marks are those with the
/// marks' known codes (`codes`, `pair_codes`), and beyond the letter's
/// known dots (`known`, the same body) the one or two marks left. None
/// while it cannot be told.
#[allow(clippy::type_complexity)]
fn split_marks(
    u: &UnitGlyphs,
    known: Option<&FormEntry>,
    codes: &HashMap<char, u32>,
    pair_codes: &HashMap<[char; 2], u32>,
) -> Option<(FormEntry, Vec<(Vec<char>, u32, (f32, f32))>)> {
    let body = u.entry.glyphs.first()?;
    let mut parts: Vec<(FormGlyph, f32)> =
        u.entry.glyphs.iter().cloned().zip(u.widths.iter().copied()).skip(1).collect();
    let take = |code: u32, parts: &mut Vec<(FormGlyph, f32)>| {
        let at = parts.iter().position(|(g, _)| g.code == code)?;
        Some(parts.remove(at))
    };
    let known = known.filter(|e| e.glyphs[0].code == body.code);
    if let Some(e) = known {
        for d in &e.glyphs[1..] {
            take(d.code, &mut parts)?;
        }
    }
    let mut found = Vec::new();
    let mut left: Vec<char> = u.body_marks.clone();
    // Pairs first, then single marks, by the codes already known.
    let mut known_pairs: Vec<(&[char; 2], &u32)> = pair_codes.iter().collect();
    known_pairs.sort_unstable();
    for (p, &c) in known_pairs {
        let (Some(a), Some(b)) = (left.iter().position(|&m| m == p[0]), left.iter().position(|&m| m == p[1])) else {
            continue;
        };
        if a == b {
            continue;
        }
        if let Some((g, _)) = take(c, &mut parts) {
            found.push((p.to_vec(), c, (g.dx, g.dy)));
            left.retain(|&m| m != p[0] && m != p[1]);
        }
    }
    let mut unknown = Vec::new();
    for m in left {
        match codes.get(&m).and_then(|&c| Some((c, take(c, &mut parts)?))) {
            Some((c, (g, _))) => found.push((vec![m], c, (g.dx, g.dy))),
            None => unknown.push(m),
        }
    }
    match known {
        Some(e) => {
            match (&unknown[..], &parts[..]) {
                ([], []) => {}
                ([m], [(g, _)]) => found.push((vec![*m], g.code, (g.dx, g.dy))),
                ([a, b], [(g, _)]) => found.push((pair(*a, *b).to_vec(), g.code, (g.dx, g.dy))),
                _ => return None,
            }
            Some((e.clone(), found))
        }
        None if unknown.is_empty() => {
            let advance = parts.iter().map(|p| p.1).fold(u.widths[0], f32::max);
            let mut glyphs = vec![body.clone()];
            glyphs.extend(parts.into_iter().map(|p| p.0));
            Some((FormEntry { glyphs, advance }, found))
        }
        None => None,
    }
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

    const KAF: char = '\u{643}';

    fn one(code: u32, advance: f32) -> FormEntry {
        FormEntry { glyphs: vec![FormGlyph { code, dx: 0.0, dy: 0.0 }], advance }
    }

    /// Beh initial (1, 0.3), yeh medial (2, 0.2), teh final (3, 0.4).
    fn bayt_table() -> FormTable {
        let mut t = FormTable::default();
        t.letters.insert((BEH, Form::Initial), one(1, 0.3));
        t.letters.insert((YEH, Form::Medial), one(2, 0.2));
        t.letters.insert((TEH, Form::Final), one(3, 0.4));
        t
    }

    fn no_chars() -> HashMap<char, u32> {
        HashMap::new()
    }

    /// Codes from 40 up are 0.5 wide; no mark has ink.
    fn shape_with(t: &FormTable, word: &str, chars: &HashMap<char, u32>) -> Option<Shaped> {
        t.shape(word, chars, &|c| if c >= 40 { 0.5 } else { 0.0 }, &|_| None)
    }

    fn codes(s: &Shaped) -> Vec<u32> {
        s.glyphs.iter().map(|g| g.code).collect()
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn a_learned_word_shapes_right_to_left() {
        let word: String = [BEH, YEH, TEH].iter().collect();
        let s = shape_with(&bayt_table(), &word, &no_chars()).expect("shaped");
        assert_eq!(codes(&s), vec![3, 2, 1], "teh leftmost, beh rightmost");
        let xs: Vec<f32> = s.glyphs.iter().map(|g| g.x).collect();
        assert!(near(xs[0], 0.0) && near(xs[1], 0.4) && near(xs[2], 0.6), "{xs:?}");
        assert!(s.glyphs.iter().all(|g| g.y == 0.0));
        assert!(near(s.advance, 0.9), "{}", s.advance);
    }

    #[test]
    fn an_unseen_form_returns_none() {
        let mut t = bayt_table();
        t.letters.insert((KAF, Form::Initial), one(4, 0.3));
        t.letters.insert((TEH, Form::Medial), one(5, 0.3));
        let word: String = [KAF, TEH, BEH].iter().collect();
        assert!(shape_with(&t, &word, &no_chars()).is_none(), "beh final is unknown");
    }

    #[test]
    fn lam_alef_uses_the_learned_ligature() {
        let mut t = bayt_table();
        t.lam_alef.insert((ALEF, Form::Final), one(9, 0.5));
        t.lam_alef.insert((ALEF, Form::Isolated), one(10, 0.6));
        // Beh then lam-alef: the lam joins the beh, so the ligature is final.
        let word: String = [BEH, LAM, ALEF].iter().collect();
        let s = shape_with(&t, &word, &no_chars()).expect("shaped");
        assert_eq!(codes(&s), vec![9, 1]);
        assert!(near(s.glyphs[1].x, 0.5) && near(s.advance, 0.8), "{s:?}");
        // Two clusters split the ligature: the alef on the left, the lam on
        // the right; then the beh.
        assert_eq!(s.edges.len(), 3, "{s:?}");
        let (a, l, b) = (s.edges[0], s.edges[1], s.edges[2]);
        assert_eq!((a.0, l.0, b.0), (4, 2, 0));
        assert!(near(a.1, 0.0) && near(a.2, 0.25) && near(l.1, 0.25) && near(l.2, 0.5), "{s:?}");
        assert!(near(b.1, 0.5) && near(b.2, 0.8), "{s:?}");
        let word: String = [LAM, ALEF].iter().collect();
        assert_eq!(codes(&shape_with(&t, &word, &no_chars()).unwrap()), vec![10]);
    }

    #[test]
    fn lam_alef_without_a_ligature_uses_two_forms() {
        // The page drew lam (b, initial) then alef (d, final) as two glyphs.
        let t = learn(&line(&[&[("b", &s(LAM)), ("d", &s(ALEF))]]));
        assert!(t.lam_alef_apart.contains(&(Form::Initial, ALEF)), "{t:?}");
        assert!(t.lam_alef(ALEF, Form::Isolated).is_none());
        let word: String = [LAM, ALEF].iter().collect();
        let sh = shape_with(&t, &word, &no_chars()).expect("shaped");
        assert_eq!(codes(&sh), vec!['d' as u32, 'b' as u32]);
        assert!(near(sh.glyphs[1].x, 0.556) && near(sh.advance, 1.112), "{sh:?}");
        // Without the alef's final form, nothing.
        let mut t = t;
        t.letters.remove(&(ALEF, Form::Final));
        assert!(shape_with(&t, &word, &no_chars()).is_none());
    }

    #[test]
    fn lam_alef_with_no_ligature_and_no_evidence_falls_back() {
        let mut t = FormTable::default();
        t.letters.insert((LAM, Form::Initial), one(5, 0.3));
        t.letters.insert((ALEF, Form::Final), one(6, 0.2));
        let word: String = [LAM, ALEF].iter().collect();
        assert!(shape_with(&t, &word, &no_chars()).is_none(), "both forms known, but never seen apart");
        // Seen apart after a different lam form: still no.
        t.lam_alef_apart.insert((Form::Medial, ALEF));
        assert!(shape_with(&t, &word, &no_chars()).is_none());
        t.lam_alef_apart.insert((Form::Initial, ALEF));
        assert_eq!(codes(&shape_with(&t, &word, &no_chars()).unwrap()), vec![6, 5]);
    }

    #[test]
    fn a_zwnj_between_lam_and_alef_stops_the_ligature() {
        let mut t = FormTable::default();
        t.lam_alef.insert((ALEF, Form::Isolated), one(10, 0.6));
        t.letters.insert((LAM, Form::Isolated), one(11, 0.3));
        t.letters.insert((ALEF, Form::Isolated), one(12, 0.2));
        let word: String = [LAM, '\u{200C}', ALEF].iter().collect();
        let sh = shape_with(&t, &word, &no_chars()).expect("shaped");
        assert_eq!(codes(&sh), vec![12, 11], "two isolated letters, no ligature");
        assert_eq!(sh.edges.len(), 2);
    }

    #[test]
    fn body_glyphs_are_marked() {
        let mut t = bayt_table();
        // Yeh medial as a body (2) with its dots drawn apart (30).
        t.letters.insert(
            (YEH, Form::Medial),
            FormEntry {
                glyphs: vec![FormGlyph { code: 2, dx: 0.0, dy: 0.0 }, FormGlyph { code: 30, dx: 0.05, dy: -0.1 }],
                advance: 0.2,
            },
        );
        t.marks.insert(FATHA, 21);
        let word: String = ['(', BEH, FATHA, YEH, TEH].iter().collect();
        let chars = HashMap::from([('(', 40), (')', 41)]);
        let sh = t.shape(&word, &chars, &|_| 0.5, &|_| Some((0.0, 0.1))).expect("shaped");
        let flags: Vec<(u32, bool)> = sh.glyphs.iter().map(|g| (g.code, g.body)).collect();
        assert_eq!(flags, vec![(3, true), (2, true), (30, false), (1, true), (21, false), (41, true)]);
    }

    #[test]
    fn stacked_marks_keep_their_learned_offsets() {
        let mut t = bayt_table();
        t.letters.insert((SEEN, Form::Medial), one(7, 0.5));
        t.marks.insert(SHADDA, 20);
        t.marks.insert(FATHA, 21);
        t.mark_offsets.insert((SEEN, Form::Medial, SHADDA), (0.1, 0.3));
        t.mark_offsets.insert((SEEN, Form::Medial, FATHA), (0.15, 0.5));
        let word: String = [BEH, SEEN, SHADDA, FATHA, TEH].iter().collect();
        let ink = |c: u32| if c == 21 { Some((0.0, 0.1)) } else { None };
        let s = t.shape(&word, &no_chars(), &|_| 0.0, &ink).expect("shaped");
        assert_eq!(codes(&s), vec![3, 7, 20, 21, 1]);
        let at: Vec<(f32, f32)> = s.glyphs.iter().map(|g| (g.x, g.y)).collect();
        assert!(near(at[1].0, 0.4) && near(at[2].0, 0.5) && near(at[2].1, 0.3), "{at:?}");
        assert!(near(at[3].0, 0.55) && near(at[3].1, 0.5), "{at:?}");
        assert!(near(at[4].0, 0.9) && near(s.advance, 1.2), "{at:?}");
        assert_eq!(s.edges.len(), 3, "the marks are in the seen's cluster");
        // A fatha with no learned offset: its ink's centre (0.05) over the
        // seen's (0.4 + 0.25), on the baseline.
        t.mark_offsets.remove(&(SEEN, Form::Medial, FATHA));
        let s = t.shape(&word, &no_chars(), &|_| 0.0, &ink).expect("shaped");
        assert!(near(s.glyphs[3].x, 0.6) && s.glyphs[3].y == 0.0, "{s:?}");
        // With no ink either, the word falls back.
        t.mark_offsets.remove(&(SEEN, Form::Medial, SHADDA));
        assert!(t.shape(&word, &no_chars(), &|_| 0.0, &ink).is_none());
        // A mark the table has no code for.
        let word: String = [BEH, SEEN, '\u{650}', TEH].iter().collect();
        assert!(t.shape(&word, &no_chars(), &|_| 0.0, &ink).is_none());
    }

    #[test]
    fn a_digit_inside_an_arabic_word_uses_the_fonts_code() {
        let mut t = FormTable::default();
        t.letters.insert((BEH, Form::Isolated), one(8, 0.3));
        let two = '\u{662}';
        let word: String = [BEH, two].iter().collect();
        assert!(shape_with(&t, &word, &no_chars()).is_none(), "no code for the digit");
        let chars = HashMap::from([(two, 50)]);
        let s = shape_with(&t, &word, &chars).expect("shaped");
        // The digit follows the beh in reading order, so it is on its left.
        assert_eq!(codes(&s), vec![50, 8]);
        assert!(near(s.glyphs[1].x, 0.5) && near(s.advance, 0.8), "{s:?}");
    }

    #[test]
    fn brackets_in_an_arabic_word_are_mirrored() {
        let word: String = ['(', BEH, YEH, TEH, ')'].iter().collect();
        let chars = HashMap::from([('(', 40), (')', 41)]);
        let s = shape_with(&bayt_table(), &word, &chars).expect("shaped");
        // The opening bracket is read first, at the right end, drawn with
        // the code of ")" (which, read right to left, opens).
        assert_eq!(codes(&s), vec![40, 3, 2, 1, 41]);
        assert!(near(s.advance, 1.9), "{s:?}");
    }

    #[test]
    fn edges_cover_each_cluster_once() {
        let mut t = bayt_table();
        t.marks.insert(FATHA, 21);
        let word: String = [BEH, FATHA, YEH, TEH].iter().collect();
        let s = t.shape(&word, &no_chars(), &|_| 0.0, &|_| Some((0.0, 0.1))).expect("shaped");
        let mut starts: Vec<usize> = s.edges.iter().map(|e| e.0).collect();
        assert_eq!(starts, vec![6, 4, 0], "visual order");
        starts.sort();
        assert_eq!(starts, vec![0, 4, 6]);
        // Side by side, from 0 to the advance.
        let mut x = 0.0;
        for &(_, x0, x1) in &s.edges {
            assert!(near(x0, x) && x1 > x0, "{s:?}");
            x = x1;
        }
        assert!(near(x, s.advance));
    }

    #[test]
    fn shaping_odd_words_does_not_panic() {
        let t = bayt_table();
        let chars = HashMap::from([(' ', 40)]);
        for w in ["", "\u{64E}", "\u{64E}\u{628}", "\u{200D}", "\u{628}\u{200C}", "\u{FFFD}", "\u{644}"] {
            let _ = shape_with(&t, w, &chars);
        }
        assert!(shape_with(&t, "", &chars).is_none());
        let word: String = [BEH, YEH, TEH].iter().collect();
        assert!(t.shape(&word, &chars, &|_| f32::NAN, &|_| None).is_some(), "entries carry their own advance");
        let mut t = bayt_table();
        t.letters.insert((BEH, Form::Initial), one(1, f32::NAN));
        assert!(shape_with(&t, &word, &chars).is_none(), "a NaN advance");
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

    /// Codes of `word` shaped by `t`, left to right.
    fn shaped_codes(t: &FormTable, word: &str) -> Option<Vec<u32>> {
        shape_with(t, word, &no_chars()).map(|s| codes(&s))
    }

    #[test]
    fn marks_spanned_with_their_letter_are_told_from_its_dots() {
        // Chrome: beh drawn alone (m), then beh with fatha (mi) and with
        // fatha and shadda in one glyph (ml), each one span whose text is
        // the letter and its marks.
        let (beh, fatha, both) = (s(BEH), format!("{BEH}{FATHA}"), format!("{BEH}{FATHA}{SHADDA}"));
        let t = learn(&line(&[&[("m", &beh)], &[("mi", &fatha)], &[("ml", &both)]]));
        assert_eq!(t.mark(FATHA), Some('i' as u32));
        assert_eq!(t.mark_pairs.get(&pair(FATHA, SHADDA)), Some(&('l' as u32)));
        assert_eq!(code(&t, BEH, Form::Isolated), Some('m' as u32), "the letter's entry has no mark");
        assert_eq!(t.entry(BEH, Form::Isolated).unwrap().glyphs.len(), 1);
        // Every word the page drew is set again.
        for w in t.page_words() {
            assert!(shaped_codes(&t, w).is_some(), "{w:?}");
        }
        assert_eq!(shaped_codes(&t, &both), Some(vec!['m' as u32, 'l' as u32]));
    }

    #[test]
    fn a_letter_seen_only_with_its_mark_is_learned_once_the_mark_is_known() {
        // Teh has no word of its own: fatha's code comes from beh.
        let src = line(&[&[("m", &s(BEH))], &[("mi", &format!("{BEH}{FATHA}"))], &[("di", &format!("{TEH}{FATHA}"))]]);
        let t = learn(&src);
        assert_eq!(code(&t, TEH, Form::Isolated), Some('d' as u32));
        assert_eq!(t.entry(TEH, Form::Isolated).unwrap().glyphs.len(), 1, "the mark is not a dot");
    }

    #[test]
    fn ligatures_other_than_lam_alef_are_learned_and_used() {
        // Noon and khah drawn as one glyph (w), then beh final (d).
        let (noon, khah) = (char::from_u32(0x646).unwrap(), char::from_u32(0x62E).unwrap());
        let nk: String = [noon, khah].iter().collect();
        let t = learn(&line(&[&[("w", &nk), ("d", &s(BEH))]]));
        let word: String = [noon, khah, BEH].iter().collect();
        assert!(t.drew(&word));
        assert_eq!(shaped_codes(&t, &word), Some(vec!['d' as u32, 'w' as u32]));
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
