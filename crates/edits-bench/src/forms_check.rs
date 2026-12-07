//! `edits-bench arabic-forms-check [FILE|DIR...]`: Arabic edited text set in the
//! file's own font (M11 stage 5, spec 6). Defaults: the six
//! `word/ar-report-*.pdf` files and `generated/arabic-mixed.pdf` (the gate),
//! and the Arabic files in `real` (for information, not gated).
//!
//! Every editable right-to-left paragraph with at least three Arabic words,
//! on at most 10 pages per file, is measured three ways:
//!
//! 1. **Coverage.** The fixed Arabic sentence (`text_type::sentence(true)`)
//!    is typed at the paragraph's typing point, the file saved and read
//!    back. An inserted word counts as set in the file's font when every
//!    glyph that drew it is in a run of the paragraph's own font object and
//!    in none of edits' own subsets. Gate: at least 80% of inserted words.
//! 2. **Fidelity.** Every line of the paragraph is set again
//!    (`Session::set_paragraph_forced`), the file saved and read back. A
//!    word set in the file's font must draw the same codes, in the same
//!    visual order, as the file did (marks and dots by their codes only).
//!    Gate: at least 95% of those words.
//! 3. **Round trip.** The read-back text of the edited paragraph equals the
//!    text set exactly (presentation forms as letters, runs of white space
//!    as one space; nothing else folded), and PDFium's text of the page (the engine's) holds every
//!    inserted word. Gate: at least 99% of paragraphs, for each.
//! 4. **Page words.** Every word of a joining script a sampled page drew
//!    wholly in one of the file's fonts is set again by the forms learned
//!    from that page (`Session::page_word_shapes`); those it cannot set are
//!    listed as `unlearned`. Gate: all of them.
//!
//! One line per paragraph (`file page id words own/total fidelity same/own
//! ok|DIFF roundtrip ok|MISS`), totals per file and over all. Exits non-zero
//! when a gate fails, or when a paragraph could not be measured.

use std::path::{Path, PathBuf};

use edits_core::Engine;
use edits_edit::content::layout::{Layout, Line, Unit, is_mark, layout, letters};
use edits_edit::content::{Element, PageContent, StreamId, page_content};
use edits_edit::pdf::{FileSource, PdfFile, Ref};
use edits_edit::session::Paragraph;
use edits_edit::{Session, is_edit_font};
use unicode_normalization::UnicodeNormalization;

use crate::Res;
use crate::check::{password_for, pdf_files};
use crate::text_type::{sentence, typing_point};

/// Pages read per file; long files are sampled evenly.
const MAX_PAGES: u32 = 10;
const COVERAGE_GATE: f64 = 0.80;
const FIDELITY_GATE: f64 = 0.95;
const ROUNDTRIP_GATE: f64 = 0.99;
/// Fewer gated paragraphs than this and the corpus is too small to trust.
const MIN_PARAGRAPHS: usize = 40;
/// Of the Arabic words of the paragraphs set again, at least this share must
/// have reached the own path, or fidelity is measured on too few words.
const FIDELITY_FLOOR: f64 = 0.80;

/// The files read when none is given, under the corpus: (path, gated).
const DEFAULTS: [(&str, bool); 8] = [
    ("word/ar-report-arial.pdf", true),
    ("word/ar-report-sakkalmajalla.pdf", true),
    ("word/ar-report-simplifiedarabic.pdf", true),
    ("word/ar-report-tahoma.pdf", true),
    ("word/ar-report-timesnewroman.pdf", true),
    ("word/ar-report-traditionalarabic.pdf", true),
    ("generated/arabic-mixed.pdf", true),
    ("real", false),
];

/// A letter of the Arabic script (not a digit or a mark).
fn is_arabic_letter(c: char) -> bool {
    c.is_alphabetic()
        && matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

/// The words of `text` (between white space) that hold an Arabic letter:
/// Latin words and numbers are left out.
fn arabic_words(text: &str) -> Vec<&str> {
    text.split_whitespace().filter(|w| w.chars().any(is_arabic_letter)).collect()
}

/// One glyph of a word as the check needs it.
#[derive(Debug, Clone, PartialEq)]
struct WordGlyph {
    /// The font object that drew it.
    font: Option<Ref>,
    /// The font is one of edits' own subsets (`EditsE`).
    edit: bool,
    code: u32,
    x: f32,
    /// A combining mark or a letter's dots: placed by offsets, not by order.
    mark: bool,
}

/// A word counts as set in the file's font only when every glyph is in the
/// paragraph's font object and none is in an edits subset.
fn is_own_word(own: Option<Ref>, w: &[WordGlyph]) -> bool {
    own.is_some() && !w.is_empty() && w.iter().all(|g| !g.edit && g.font == own)
}

/// What a word draws: its letters' codes left to right, then each mark's
/// code with the place of the letter nearest to it (an index into the
/// letters), in order.
fn signature(w: &[WordGlyph]) -> (Vec<u32>, Vec<(u32, usize)>) {
    let mut bodies: Vec<&WordGlyph> = w.iter().filter(|g| !g.mark).collect();
    bodies.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut marks: Vec<(u32, usize)> = w
        .iter()
        .filter(|g| g.mark)
        .map(|m| {
            let near = (0..bodies.len())
                .min_by(|&i, &j| (bodies[i].x - m.x).abs().total_cmp(&(bodies[j].x - m.x).abs()))
                .unwrap_or(0);
            (m.code, near)
        })
        .collect();
    marks.sort_unstable();
    (bodies.iter().map(|g| g.code).collect(), marks)
}

/// A word of a read-back paragraph: its text and the glyphs that drew it.
struct Token {
    text: String,
    glyphs: Vec<WordGlyph>,
}

fn glyphs_of(c: &PageContent, line: &Line, u: &Unit, out: &mut Vec<WordGlyph>) {
    for &gi in &u.glyphs {
        let Some(r) = line.glyphs.get(gi) else { continue };
        let Some(Element::Text(run)) = c.elements.get(r.el) else { continue };
        let Some(g) = run.glyphs.get(r.g) else { continue };
        out.push(WordGlyph {
            font: run.font.dict,
            edit: is_edit_font(&run.font_key),
            code: g.code,
            x: g.x,
            mark: g.part || (!g.text.is_empty() && g.text.chars().all(is_mark)),
        });
    }
}

/// The words of the lines `lines` of `lay`, in reading order.
fn tokens(c: &PageContent, lay: &Layout, lines: &[usize]) -> Vec<Token> {
    let mut out = Vec::new();
    for &li in lines {
        let Some(line) = lay.lines.get(li) else { continue };
        let mut cur: Option<Token> = None;
        for u in &line.units {
            let text = line.logical.get(u.range.clone()).unwrap_or("");
            if text.chars().all(char::is_whitespace) {
                out.extend(cur.take());
                continue;
            }
            let t = cur.get_or_insert_with(|| Token { text: String::new(), glyphs: Vec::new() });
            t.text.push_str(text);
            glyphs_of(c, line, u, &mut t.glyphs);
        }
        out.extend(cur);
    }
    out
}

/// The layout paragraph that holds most of `bbox` (the share of `bbox` it
/// covers, at least a half; the smaller of two equals wins): its line
/// indexes. An edited paragraph grows, so it is not matched by overlap with
/// the union.
fn paragraph_at(lay: &Layout, bbox: [f32; 4]) -> Option<Vec<usize>> {
    let area = |b: [f32; 4]| ((b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0)) as f64;
    let held = |b: [f32; 4]| {
        let i = [bbox[0].max(b[0]), bbox[1].max(b[1]), bbox[2].min(b[2]), bbox[3].min(b[3])];
        if area(bbox) > 0.0 { area(i) / area(bbox) } else { 0.0 }
    };
    lay.paragraphs
        .iter()
        .map(|p| (held(p.bbox), p))
        .filter(|(s, _)| *s >= 0.5)
        .max_by(|a, b| a.0.total_cmp(&b.0).then(area(b.1.bbox).total_cmp(&area(a.1.bbox))))
        .map(|(_, p)| p.lines.clone())
}

/// Where `got` first differs from `want` (both as `exact` gives them), as a short note.
fn first_diff(got: &str, want: &str) -> String {
    let (g, w): (Vec<char>, Vec<char>) = (got.chars().collect(), want.chars().collect());
    let at = g.iter().zip(&w).take_while(|(a, b)| a == b).count();
    let cut = |v: &[char]| v[at.saturating_sub(6).min(v.len())..(at + 10).min(v.len())].iter().collect::<String>();
    format!("at letter {at} of {}: read {} / set {}", w.len(), cut(&g), cut(&w))
}

/// The paragraph's text with the sentence typed in at the typing point, and
/// the index of the first typed word among the new text's words. A space is
/// added after the sentence when a word follows, or the two would join.
fn insertion(text: &str, typed: &str) -> (String, usize) {
    let at = typing_point(text);
    let glue = text[at..].chars().next().is_some_and(|c| !c.is_whitespace());
    let new = format!("{}{}{}{}", &text[..at], typed, if glue { " " } else { "" }, &text[at..]);
    (new, text[..at].split_whitespace().count())
}

/// Text as the edits round trip compares it: presentation forms as letters,
/// runs of white space as one space. Nothing else is folded: marks keep their
/// order and words keep their spaces.
fn exact(s: &str) -> String {
    letters(s).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Text as PDFium's is compared: presentation forms as letters, no white space.
fn squash(s: &str) -> String {
    letters(s).nfkc().filter(|c| !c.is_whitespace()).collect()
}

/// One paragraph's results.
#[derive(Default)]
struct Row {
    words: usize,
    own: usize,
    /// Words set in the file's font when every line was set again, and how
    /// many of them draw what the file did.
    fid_own: usize,
    fid_same: usize,
    /// Arabic words in the paragraph set again (all of them, when it was not
    /// found: they then count as own words that missed).
    fid_all: usize,
    fid_diffs: Vec<String>,
    /// Why fidelity was not measured.
    fid_note: Option<String>,
    rt_text: Option<String>,
    rt_pdfium: Option<String>,
    error: Option<String>,
}

/// The font object of the paragraph's own glyph `k` (stream, operator, glyph).
fn own_font(c: &PageContent, k: [u32; 3]) -> Option<Ref> {
    c.runs()
        .find(|r| matches!(r.src.stream, StreamId::Page(s) if s as u32 == k[0]) && r.src.ops.start as u32 == k[1])
        .and_then(|r| r.font.dict)
}

struct Ctx<'a> {
    engine: &'a Engine,
    path: &'a Path,
    pw: &'a str,
    before: &'a PdfFile<FileSource>,
    tmp: &'a Path,
}

fn read(path: &Path, pw: &str) -> Res<PdfFile<FileSource>> {
    let f = FileSource::open(path).map_err(|e| e.to_string())?;
    Ok(PdfFile::open_with_password(f, pw.as_bytes()).map_err(|e| e.to_string())?)
}

fn measure(cx: &Ctx, page: u32, p: &Paragraph) -> Res<Row> {
    let mut row = Row::default();
    let before = page_content(cx.before, page).map_err(|e| e.to_string())?;
    let own = p.style.own.and_then(|k| own_font(&before, k));
    let typed = sentence(true);
    let inserted = arabic_words(&typed);
    row.words = inserted.len();

    // 1 and 3: type the sentence in, save, read back.
    let (new, first) = insertion(&p.text, &typed);
    let mut s = Session::open_with_password(cx.path, cx.pw).map_err(|e| e.to_string())?;
    s.set_paragraph_text(page, &p.id, &new).map_err(|e| e.to_string())?;
    s.save(cx.tmp).map_err(|e| e.to_string())?;
    drop(s);
    let after = read(cx.tmp, cx.pw)?;
    let c = page_content(&after, page).map_err(|e| e.to_string())?;
    let lay = layout(&c);
    match paragraph_at(&lay, p.bbox) {
        None => row.rt_text = Some("no paragraph where it was".into()),
        Some(lines) => {
            let toks = tokens(&c, &lay, &lines);
            let got: String = toks.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" ");
            if exact(&got) != exact(&new) {
                row.rt_text = Some(first_diff(&exact(&got), &exact(&new)));
            }
            for (i, w) in inserted.iter().enumerate() {
                if let Some(t) = toks.get(first + i)
                    && exact(&t.text) == exact(w)
                    && is_own_word(own, &t.glyphs)
                {
                    row.own += 1;
                }
            }
        }
    }
    let info = cx.engine.open(cx.tmp, password_for(cx.path)).map_err(|e| e.to_string())?;
    let text = cx.engine.page_text(info.doc, page, 0);
    cx.engine.close(info.doc);
    let page_text = squash(&text.map_err(|e| e.to_string())?.text);
    let missing: Vec<&str> = inserted.iter().copied().filter(|w| !page_text.contains(&squash(w))).collect();
    if !missing.is_empty() {
        row.rt_pdfium = Some(format!("PDFium lacks {} of {}", missing.len(), inserted.len()));
    }
    drop((c, lay, after));

    // 2: every line set again; the words in the file's font draw as before.
    let mut s = Session::open_with_password(cx.path, cx.pw).map_err(|e| e.to_string())?;
    s.set_paragraph_forced(page, &p.id).map_err(|e| e.to_string())?;
    s.save(cx.tmp).map_err(|e| e.to_string())?;
    drop(s);
    let after = read(cx.tmp, cx.pw)?;
    let c = page_content(&after, page).map_err(|e| e.to_string())?;
    let lay = layout(&c);
    let was = layout(&before);
    let (Some(now_lines), Some(was_lines)) = (paragraph_at(&lay, p.bbox), paragraph_at(&was, p.bbox)) else {
        // Not found: every Arabic word of it counts as a miss.
        let n = arabic_words(&p.text).len();
        row.fid_note = Some(format!("paragraph not found, {n} words count as misses"));
        row.fid_own = n;
        row.fid_all = n;
        return Ok(row);
    };
    let (now, was) = (tokens(&c, &lay, &now_lines), tokens(&before, &was, &was_lines));
    for (i, t) in now.iter().enumerate() {
        if arabic_words(&t.text).is_empty() {
            continue;
        }
        row.fid_all += 1;
        if !is_own_word(own, &t.glyphs) {
            continue;
        }
        row.fid_own += 1;
        match was.get(i) {
            Some(w) if now.len() == was.len() && signature(&w.glyphs) == signature(&t.glyphs) => row.fid_same += 1,
            Some(_) if now.len() == was.len() => row.fid_diffs.push(format!("{i}:{}", short(&t.text))),
            _ => row.fid_diffs.push(format!("{i}:{} (words {} now, {} before)", short(&t.text), now.len(), was.len())),
        }
    }
    Ok(row)
}

fn short(s: &str) -> String {
    let n = s.chars().count();
    if n <= 40 { s.to_string() } else { format!("{}...", s.chars().take(40).collect::<String>()) }
}

/// Totals over some paragraphs.
#[derive(Default, Clone, Copy)]
struct Total {
    paras: usize,
    words: usize,
    own: usize,
    fid_own: usize,
    fid_same: usize,
    fid_all: usize,
    rt_text: usize,
    rt_pdfium: usize,
    errors: usize,
    /// Words of joining scripts the pages drew wholly in one of the file's
    /// fonts, and of those the ones its forms learned from the page set.
    page_words: usize,
    page_shaped: usize,
}

impl Total {
    fn add(&mut self, r: &Row) {
        self.paras += 1;
        self.words += r.words;
        self.own += r.own;
        self.fid_own += r.fid_own;
        self.fid_same += r.fid_same;
        self.fid_all += r.fid_all;
        // A paragraph that could not be measured is not a round trip that passed.
        self.rt_text += (r.error.is_none() && r.rt_text.is_none()) as usize;
        self.rt_pdfium += (r.error.is_none() && r.rt_pdfium.is_none()) as usize;
        self.errors += r.error.is_some() as usize;
    }

    fn sum(&mut self, o: &Total) {
        self.paras += o.paras;
        self.words += o.words;
        self.own += o.own;
        self.fid_own += o.fid_own;
        self.fid_same += o.fid_same;
        self.fid_all += o.fid_all;
        self.rt_text += o.rt_text;
        self.rt_pdfium += o.rt_pdfium;
        self.errors += o.errors;
        self.page_words += o.page_words;
        self.page_shaped += o.page_shaped;
    }

    fn line(&self) -> String {
        let pc = |a: usize, b: usize| {
            if b == 0 { "n/a".to_string() } else { format!("{:.1}%", 100.0 * a as f64 / b as f64) }
        };
        format!(
            "{} paragraphs; own words {}/{} ({}); fidelity {}/{} ({}), {}/{} Arabic words reached the own path ({}); round trip text {}/{} ({}), PDFium {}/{} ({}); page words shaped {}/{} ({}); {} errors",
            self.paras,
            self.own,
            self.words,
            pc(self.own, self.words),
            self.fid_same,
            self.fid_own,
            pc(self.fid_same, self.fid_own),
            self.fid_own,
            self.fid_all,
            pc(self.fid_own, self.fid_all),
            self.rt_text,
            self.paras,
            pc(self.rt_text, self.paras),
            self.rt_pdfium,
            self.paras,
            pc(self.rt_pdfium, self.paras),
            self.page_shaped,
            self.page_words,
            pc(self.page_shaped, self.page_words),
            self.errors,
        )
    }

    /// The gates this total fails, by name.
    fn failures(&self) -> Vec<String> {
        let share = |a: usize, b: usize| if b == 0 { None } else { Some(a as f64 / b as f64) };
        let mut out = Vec::new();
        let mut gate = |name: &str, s: Option<f64>, min: f64| {
            if !s.is_some_and(|s| s >= min) {
                out.push(format!(
                    "{name} {} (needs {:.0}%)",
                    s.map_or("n/a".into(), |s| format!("{:.1}%", s * 100.0)),
                    min * 100.0
                ));
            }
        };
        gate("coverage", share(self.own, self.words), COVERAGE_GATE);
        gate("fidelity", share(self.fid_same, self.fid_own), FIDELITY_GATE);
        gate("fidelity floor (words on the own path)", share(self.fid_own, self.fid_all), FIDELITY_FLOOR);
        gate("round trip (text)", share(self.rt_text, self.paras), ROUNDTRIP_GATE);
        gate("round trip (PDFium)", share(self.rt_pdfium, self.paras), ROUNDTRIP_GATE);
        gate("page words shaped", share(self.page_shaped, self.page_words), 1.0);
        if self.errors > 0 {
            out.push(format!("{} paragraphs or files could not be measured", self.errors));
        }
        if self.paras < MIN_PARAGRAPHS {
            out.push(format!(
                "only {} gated paragraphs, fewer than {MIN_PARAGRAPHS}: the gate needs a larger Arabic corpus",
                self.paras
            ));
        }
        out
    }
}

pub fn run(args: &[PathBuf]) -> Res<bool> {
    let corpus = Path::new(crate::DEFAULT_CORPUS);
    let targets: Vec<(PathBuf, bool)> = if args.is_empty() {
        DEFAULTS.iter().map(|(p, g)| (corpus.join(p), *g)).collect()
    } else {
        args.iter().map(|a| (a.clone(), !a.components().any(|c| c.as_os_str() == "real"))).collect()
    };
    let engine = Engine::start()?;
    let tmp = std::env::temp_dir().join(format!("edits-forms-check-{}.pdf", std::process::id()));
    let (mut gated, mut info) = (Total::default(), Total::default());
    for (target, is_gated) in &targets {
        let files = if target.is_dir() { pdf_files(target)? } else { vec![target.clone()] };
        for path in files {
            let name = path.strip_prefix(corpus).unwrap_or(&path).display().to_string().replace('\\', "/");
            if name.starts_with("fuzzed") {
                continue;
            }
            let mut total = Total::default();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                file(&engine, &path, &name, &tmp, &mut total)
            }));
            match r {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    println!("FAIL  {name}: {e}");
                    total.errors += 1;
                }
                Err(_) => {
                    println!("PANIC {name}");
                    total.errors += 1;
                }
            }
            if total.paras > 0 || total.errors > 0 || total.page_words > 0 {
                println!("total {name}: {}", total.line());
            }
            if *is_gated { gated.sum(&total) } else { info.sum(&total) }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    println!("\ncorpus/files/real, for information (not gated): {}", info.line());
    println!("\nall gated files: {}", gated.line());
    let fails = gated.failures();
    if fails.is_empty() {
        println!("arabic-forms-check: PASS");
        Ok(true)
    } else {
        for f in &fails {
            println!("FAIL gate: {f}");
        }
        println!("arabic-forms-check: FAIL");
        Ok(false)
    }
}

/// Measures every gated paragraph of one file, printing a line each.
fn file(engine: &Engine, path: &Path, name: &str, tmp: &Path, total: &mut Total) -> Res<()> {
    let pw = password_for(path).unwrap_or_default();
    if !path.is_file() {
        return Err(format!("{} is not a file", path.display()).into());
    }
    let s = Session::open_with_password(path, &pw).map_err(|e| format!("the session cannot open it: {e}"))?;
    let before = read(path, &pw)?;
    let n = s.page_count().unwrap_or(0);
    let step = n.div_ceil(MAX_PAGES).max(1);
    let cx = Ctx { engine, path, pw: &pw, before: &before, tmp };
    for page in (0..n).step_by(step as usize) {
        // Every word the page drew in a font must be set again by the forms
        // learned from the page.
        for (font, word, shaped) in s.page_word_shapes(page).unwrap_or_default() {
            total.page_words += 1;
            total.page_shaped += shaped as usize;
            if !shaped {
                println!("{name} {} unlearned {font} {word:?}", page + 1);
            }
        }
        let Ok(list) = s.paragraphs(page) else { continue };
        for p in
            list.iter().filter(|p| p.refused.is_none() && !p.scan && p.style.rtl && arabic_words(&p.text).len() >= 3)
        {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| measure(&cx, page, p)));
            let row = match r {
                Ok(Ok(row)) => row,
                Ok(Err(e)) => {
                    Row { words: arabic_words(&sentence(true)).len(), error: Some(e.to_string()), ..Default::default() }
                }
                Err(_) => Row {
                    words: arabic_words(&sentence(true)).len(),
                    error: Some("panic".into()),
                    ..Default::default()
                },
            };
            let fid = if let Some(n) = &row.fid_note {
                format!("n/a ({n})")
            } else if row.fid_own == 0 && row.fid_diffs.is_empty() {
                "-".to_string()
            } else if row.fid_diffs.is_empty() {
                format!("{}/{} ok", row.fid_same, row.fid_own)
            } else {
                format!("{}/{} DIFF {}", row.fid_same, row.fid_own, row.fid_diffs.join("; "))
            };
            let rt = match (&row.rt_text, &row.rt_pdfium) {
                (None, None) => "ok".to_string(),
                (a, b) => format!(
                    "MISS {}",
                    [a.as_deref().map(|x| format!("text: {x}")), b.as_deref().map(|x| format!("pdfium: {x}"))]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
            };
            println!(
                "{name} {} {} words {}/{} fidelity {fid} roundtrip {rt}{}",
                page + 1,
                p.id,
                row.own,
                row.words,
                row.error.as_ref().map(|e| format!(" ERROR {e}")).unwrap_or_default()
            );
            total.add(&row);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "ketaba Word 2024 qalam" in Arabic with Arabic-Indic digits.
    fn mixed() -> String {
        let kataba = "\u{643}\u{62A}\u{628}";
        let qalam = "\u{642}\u{644}\u{645}";
        let year = "\u{662}\u{660}\u{662}\u{664}";
        format!("{kataba} Word {year} {qalam}")
    }

    #[test]
    fn arabic_words_skip_latin_and_digits() {
        let text = mixed();
        let words = arabic_words(&text);
        assert_eq!(words, vec!["\u{643}\u{62A}\u{628}", "\u{642}\u{644}\u{645}"]);
    }

    fn glyph(font: Ref, edit: bool, code: u32, x: f32) -> WordGlyph {
        WordGlyph { font: Some(font), edit, code, x, mark: false }
    }

    #[test]
    fn a_word_counts_as_own_only_when_every_glyph_is_in_the_own_font() {
        let own = (12, 0);
        let subset = (90, 0);
        let all = [glyph(own, false, 1, 30.0), glyph(own, false, 2, 20.0), glyph(own, false, 3, 10.0)];
        assert!(is_own_word(Some(own), &all));
        let one = [glyph(own, false, 1, 30.0), glyph(own, false, 2, 20.0), glyph(subset, true, 3, 10.0)];
        assert!(!is_own_word(Some(own), &one));
        // An edits subset is never the file's font, whatever object it is.
        let named = [glyph(own, true, 1, 30.0)];
        assert!(!is_own_word(Some(own), &named));
        assert!(!is_own_word(None, &all));
        assert!(!is_own_word(Some(own), &[]));
    }

    #[test]
    fn a_signature_reads_letters_left_to_right_and_marks_by_code() {
        let own = (12, 0);
        let mut mark = glyph(own, false, 9, 5.0);
        mark.mark = true;
        let a = [glyph(own, false, 3, 30.0), mark.clone(), glyph(own, false, 1, 10.0)];
        let b = [glyph(own, false, 1, 11.0), glyph(own, false, 3, 29.0), mark];
        assert_eq!(signature(&a), (vec![1, 3], vec![(9, 0)]));
        assert_eq!(signature(&a), signature(&b));
    }

    #[test]
    fn a_mark_moved_to_another_letter_changes_the_signature() {
        let own = (12, 0);
        let word = |mark_x: f32| {
            let mut m = glyph(own, false, 9, mark_x);
            m.mark = true;
            vec![glyph(own, false, 1, 10.0), glyph(own, false, 3, 30.0), m]
        };
        assert_eq!(signature(&word(11.0)), signature(&word(9.0)));
        assert_ne!(signature(&word(11.0)), signature(&word(29.0)));
    }

    #[test]
    fn the_text_round_trip_is_exact_apart_from_runs_of_white_space() {
        let (a, b) = ("\u{643}\u{62A}\u{628}", "\u{642}\u{644}\u{645}");
        assert_eq!(exact(&format!("{a}  {b}\n")), exact(&format!("{a} {b}")));
        assert_ne!(exact(&format!("{a}{b}")), exact(&format!("{a} {b}")));
        // Marks keep their order: shadda then fatha is not fatha then shadda.
        let (x, y) = (format!("{a}\u{651}\u{64E}"), format!("{a}\u{64E}\u{651}"));
        assert_ne!(exact(&x), exact(&y));
        // Presentation forms read as the letters they show.
        assert_eq!(exact("\u{FEDF}\u{FE8E}"), exact("\u{644}\u{627}"));
    }

    fn passing() -> Total {
        Total {
            paras: 50,
            words: 300,
            own: 290,
            fid_own: 280,
            fid_same: 280,
            fid_all: 290,
            rt_text: 50,
            rt_pdfium: 50,
            errors: 0,
            page_words: 400,
            page_shaped: 400,
        }
    }

    #[test]
    fn the_gates_fail_on_small_corpora_errors_and_a_thin_fidelity_sample() {
        assert!(passing().failures().is_empty());
        let few = Total { paras: 39, rt_text: 39, rt_pdfium: 39, ..passing() };
        assert!(few.failures().iter().any(|f| f.contains("fewer than 40")));
        // Every word a page drew in a font must shape from its learned forms.
        let gap = Total { page_shaped: 399, ..passing() };
        assert!(gap.failures().iter().any(|f| f.contains("page words shaped")));
        let err = Total { errors: 1, ..passing() };
        assert!(!err.failures().is_empty());
        // 5 of 100 Arabic words on the own path: fidelity 5/5 is not enough.
        let thin = Total { fid_own: 5, fid_same: 5, fid_all: 100, ..passing() };
        assert!(thin.failures().iter().any(|f| f.contains("floor")));
        // Words of a paragraph not found count as misses.
        let lost = Total { fid_own: 290, fid_same: 200, ..passing() };
        assert!(lost.failures().iter().any(|f| f.starts_with("fidelity ")));
    }

    #[test]
    fn an_errored_paragraph_is_not_a_passed_round_trip() {
        let mut t = Total::default();
        t.add(&Row { error: Some("x".into()), ..Default::default() });
        t.add(&Row::default());
        assert_eq!((t.paras, t.rt_text, t.rt_pdfium, t.errors), (2, 1, 1, 1));
    }

    #[test]
    fn the_sentence_is_typed_between_words() {
        let a = "\u{627}\u{628}";
        let text = format!("{a} {a} {a} {a}");
        let (new, first) = insertion(&text, &sentence(true));
        assert_eq!(first, 2);
        assert_eq!(new.split_whitespace().count(), 4 + arabic_words(&sentence(true)).len());
        // Typed where a word follows: a space keeps the two apart.
        let b = "\u{62C}\u{62F}";
        let (new, first) = insertion(&format!("{a} {b} {a}"), &sentence(true));
        let words: Vec<&str> = new.split_whitespace().collect();
        assert_eq!(first, 1);
        assert_eq!(words.len(), 3 + arabic_words(&sentence(true)).len());
        assert_eq!(words[words.len() - 3], *arabic_words(&sentence(true)).last().unwrap());
        assert_eq!(words[words.len() - 2], b);
        assert_eq!(words[words.len() - 1], a);
    }
}
