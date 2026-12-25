//! `edits-bench scripts-check [DIR]`: sentence rewrites in Hebrew, Greek,
//! Cyrillic, Devanagari and Bengali (M11 stage 6). Reads the Word files
//! `word/{he,el,ru,hi,bn}-*.pdf` made by `scripts/gen-word-corpus.ps1`, each
//! with its source text beside it (`NAME.txt`, one paragraph a line).
//!
//! For each file:
//!
//! 1. **Reading.** Each paragraph edits reads from the page equals its line
//!    of the source (NFC, runs of white space as one space). Where PDFium
//!    does not read the source from the page either, the file's map is
//!    wrong (Word maps Devanagari and Bengali glyphs, and some Hebrew
//!    points, to other letters): reported, not failed.
//! 2. **Rewrite.** In every body paragraph (eight words or more) and every
//!    line with marks, the first sentence of the source is replaced by a
//!    sentence in the same script (a paragraph of one sentence keeps its
//!    first half and takes the new sentence after it). The paragraph is set
//!    to that text, the file saved and read back.
//!    - **Logical order.** edits' reading of the paragraph equals the text
//!      set, and PDFium's text of the page holds each of its words and
//!      each of its lines (white space aside; lines set again are written
//!      after the lines kept, so the lines' order is not checked).
//!    - **Shaping.** Every word of the paragraph drawn in one font is
//!      shaped again with rustybuzz in the installed font of that family;
//!      the outlines it draws, left to right, must be the ones shaping
//!      gives. A word in a font with no installed family is not checked.
//!
//! One line per paragraph, totals per script. Exits non-zero when any gated
//! paragraph fails.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use edits_core::Engine;
use edits_edit::Session;
use edits_edit::content::layout::{Layout, layout};
use edits_edit::content::program::{face_outlines, outlines};
use edits_edit::content::{Element, Font, PageContent, page_content};
use edits_edit::pdf::{FileSource, PdfFile, Ref};
use edits_text::system::{FontFace, fonts, pick};
use unicode_normalization::UnicodeNormalization;

use crate::Res;
use crate::text_type::typing_point;
use crate::textcmp::{exact, first_diff, open_pdf as read, squash};

/// One script: its file prefix, name, direction, the sentence set in, and
/// the one set in lines with marks.
struct Script {
    prefix: &'static str,
    name: &'static str,
    rtl: bool,
    sentence: &'static str,
    marked: Option<&'static str>,
}

const SCRIPTS: [Script; 5] = [
    Script {
        prefix: "he-",
        name: "Hebrew",
        rtl: true,
        sentence: "התוצאות נבדקו שוב בקפידה כדי לוודא שהכול נכון.",
        marked: Some("וְהַתּוֹצָאוֹת נִבְדְּקוּ שׁוּב."),
    },
    Script {
        prefix: "el-",
        name: "Greek",
        rtl: false,
        sentence: "Τα αποτελέσματα ελέγχθηκαν ξανά προσεκτικά.",
        marked: Some("Ἡ ἀλήθεια ἐλέγχθη πάλιν ὑπὸ τῶν μελῶν."),
    },
    Script {
        prefix: "ru-",
        name: "Cyrillic",
        rtl: false,
        sentence: "Результаты были ещё раз тщательно проверены.",
        marked: None,
    },
    Script {
        prefix: "hi-",
        name: "Devanagari",
        rtl: false,
        sentence: "परिणामों की स्पष्ट रूप से फिर जाँच की गई।",
        marked: None,
    },
    Script {
        prefix: "bn-",
        name: "Bengali",
        rtl: false,
        sentence: "ফলাফল কিছু দিন পরে স্পষ্টভাবে আবার পরীক্ষা করা হলো।",
        marked: None,
    },
];

fn nfc(s: &str) -> String {
    s.nfc().collect()
}

/// Text as compared: NFC, then as `exact` folds it.
fn fold(s: &str) -> String {
    exact(&nfc(s))
}

/// Where a sentence ends: a full stop, danda, question or exclamation mark
/// followed by white space; the byte offset after it.
fn first_sentence_end(text: &str) -> Option<usize> {
    let cs: Vec<(usize, char)> = text.char_indices().collect();
    (0..cs.len().saturating_sub(1))
        .find(|&i| matches!(cs[i].1, '.' | '।' | '?' | '!') && cs[i + 1].1.is_whitespace())
        .map(|i| cs[i].0 + cs[i].1.len_utf8())
}

/// The source paragraph with a sentence rewritten (see the module notes).
fn rewrite(source: &str, sentence: &str) -> String {
    match first_sentence_end(source) {
        Some(end) => format!("{sentence}{}", &source[end..]),
        None => {
            let at = typing_point(source);
            format!("{} {sentence}", source[..at].trim_end())
        }
    }
}

/// The installed faces, by the family name as fonts are embedded (letters and
/// digits only), longest first.
struct Installed {
    faces: Vec<FontFace>,
    /// Family names, letters and digits only, lower case, with their family.
    keys: Vec<(String, String)>,
    data: HashMap<PathBuf, Arc<Vec<u8>>>,
    loaded: HashMap<(PathBuf, u32), Option<edits_text::FontId>>,
}

impl Installed {
    fn new() -> Self {
        let faces = fonts();
        let mut keys: Vec<(String, String)> = faces
            .iter()
            .map(|f| {
                (
                    f.family.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_lowercase(),
                    f.family.clone(),
                )
            })
            .filter(|(k, _)| !k.is_empty())
            .collect();
        keys.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then(a.0.cmp(&b.0)));
        keys.dedup();
        Installed { faces, keys, data: HashMap::new(), loaded: HashMap::new() }
    }

    /// The installed face a PDF font's name stands for: the longest family
    /// that starts it, bold and italic from the name.
    fn face_for(&self, font: &Font) -> Option<FontFace> {
        let name = font.name.to_lowercase();
        let (_, family) = self.keys.iter().find(|(k, _)| name.starts_with(k.as_str()))?;
        let bold = font.bold || name.contains("bold");
        let italic = font.italic || name.contains("italic") || name.contains("oblique");
        pick(&self.faces, family, bold, italic).cloned()
    }

    fn data(&mut self, face: &FontFace) -> Option<Arc<Vec<u8>>> {
        if let Some(d) = self.data.get(&face.path) {
            return Some(d.clone());
        }
        let d = Arc::new(std::fs::read(&face.path).ok()?);
        self.data.insert(face.path.clone(), d.clone());
        Some(d)
    }

    fn font_id(&mut self, face: &FontFace) -> Option<edits_text::FontId> {
        *self
            .loaded
            .entry((face.path.clone(), face.index))
            .or_insert_with(|| edits_text::load(&face.path, face.index).ok())
    }
}

/// The layout paragraph an edited paragraph became: of those its old box
/// meets, the one that covers most of the smaller of the two (a rewrite may
/// make it shorter or longer); its line indexes.
fn edited_at(lay: &Layout, bbox: [f32; 4]) -> Option<Vec<usize>> {
    let area = |b: [f32; 4]| ((b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0)) as f64;
    lay.paragraphs
        .iter()
        .map(|p| {
            let b = p.bbox;
            let i = [bbox[0].max(b[0]), bbox[1].max(b[1]), bbox[2].min(b[2]), bbox[3].min(b[3])];
            let least = area(bbox).min(area(b));
            (if least > 0.0 { area(i) / least } else { 0.0 }, p)
        })
        .filter(|(s, _)| *s >= 0.5)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, p)| p.lines.clone())
}

/// One drawn glyph of a word.
struct Drawn {
    font: Arc<Font>,
    dict: Option<Ref>,
    code: u32,
    x: f32,
    size: f32,
}

/// A word of the read-back paragraph: its text, and its units (clusters,
/// or the whole word in joining scripts) with their glyphs.
struct Word {
    text: String,
    units: Vec<(String, Vec<Drawn>)>,
}

fn words(c: &PageContent, lay: &Layout, lines: &[usize]) -> Vec<Word> {
    let mut out = Vec::new();
    for &li in lines {
        let Some(line) = lay.lines.get(li) else { continue };
        let mut cur: Option<Word> = None;
        for u in &line.units {
            let text = line.logical.get(u.range.clone()).unwrap_or("");
            if text.chars().all(char::is_whitespace) {
                out.extend(cur.take());
                continue;
            }
            let w = cur.get_or_insert_with(|| Word { text: String::new(), units: Vec::new() });
            w.text.push_str(text);
            let mut glyphs = Vec::new();
            for &gi in &u.glyphs {
                let Some(r) = line.glyphs.get(gi) else { continue };
                let Some(Element::Text(run)) = c.elements.get(r.el) else { continue };
                let Some(g) = run.glyphs.get(r.g) else { continue };
                glyphs.push(Drawn {
                    font: run.font.clone(),
                    dict: run.font.dict,
                    code: g.code,
                    x: g.x,
                    size: line.size,
                });
            }
            w.units.push((text.to_string(), glyphs));
        }
        out.extend(cur);
    }
    out
}

/// How a word's shaping compares.
enum Shaped {
    Same,
    /// No installed family for its font, or drawn in several fonts.
    Unchecked(String),
    Differs(String),
}

const ANOTHER_ORDER: &str = "the same glyphs in another order";

/// A word's shaping: the whole word when one font draws it, else each of
/// its units in its own font (fallback is by cluster in these scripts).
fn shaping(file: &PdfFile<FileSource>, inst: &mut Installed, w: &Word, rtl: bool) -> Shaped {
    let all: Vec<&Drawn> = w.units.iter().flat_map(|u| &u.1).collect();
    if all.windows(2).all(|p| p[0].dict == p[1].dict) {
        match shape_piece(file, inst, &w.text, &all, rtl) {
            // Punctuation the bidi algorithm puts past a run ("Word," before
            // Hebrew: the comma left of "Microsoft") is not beside its word:
            // then each unit is compared on its own.
            Shaped::Differs(why) if why.starts_with(ANOTHER_ORDER) && w.units.len() > 1 => {}
            other => return other,
        }
    }
    let mut out = Shaped::Same;
    for (text, glyphs) in &w.units {
        let one: Vec<&Drawn> = glyphs.iter().collect();
        match shape_piece(file, inst, text, &one, rtl) {
            Shaped::Same => {}
            Shaped::Differs(why) => return Shaped::Differs(format!("{text}: {why}")),
            u @ Shaped::Unchecked(_) => out = u,
        }
    }
    out
}

/// The outlines `glyphs` draw, left to right, against rustybuzz's shaping
/// of `text` in the installed face of their font's family.
fn shape_piece(file: &PdfFile<FileSource>, inst: &mut Installed, text: &str, glyphs: &[&Drawn], rtl: bool) -> Shaped {
    let Some(first) = glyphs.first() else { return Shaped::Unchecked("no glyphs".into()) };
    if glyphs.iter().any(|g| g.dict != first.dict) {
        return Shaped::Unchecked("a cluster in several fonts".into());
    }
    let Some(face) = inst.face_for(&first.font) else {
        return Shaped::Unchecked(format!("{} is not installed", first.font.name));
    };
    let (Some(data), Some(id)) = (inst.data(&face), inst.font_id(&face)) else {
        return Shaped::Unchecked(format!("{} cannot be read", face.family));
    };
    let Some(dict) = first.dict.and_then(|r| file.get(r).ok()).and_then(|o| o.as_dict().cloned()) else {
        return Shaped::Unchecked("no font dictionary".into());
    };
    let codes: Vec<u32> = glyphs.iter().map(|g| g.code).collect();
    let drawn_shapes = outlines(file, &dict, &first.font, &codes);
    if let Some(g) = glyphs.iter().find(|g| !drawn_shapes.contains_key(&g.code)) {
        return Shaped::Unchecked(format!("code {} not found in {}'s program", g.code, first.font.name));
    }
    // Left to right; glyphs at one place (a mark on its letter) by outline.
    let mut drawn: Vec<(f32, String)> = glyphs
        .iter()
        .map(|g| ((g.x - first.x) / g.size.max(1.0), drawn_shapes.get(&g.code).cloned().unwrap_or_default()))
        .collect();
    let rtl_word = rtl && text.chars().any(edits_text::script::is_rtl);
    let (glyphs, _) = edits_text::shape_text(&nfc(text), rtl_word, 1.0, id);
    let gids: Vec<u16> = glyphs.iter().map(|g| g.id).collect();
    let Some(want_shapes) = face_outlines(&data, face.index, &gids) else {
        return Shaped::Unchecked(format!("{} cannot be read", face.family));
    };
    let x0 = glyphs.first().map_or(0.0, |g| g.x);
    let mut want: Vec<(f32, String)> = glyphs.iter().zip(want_shapes).map(|(g, s)| (g.x - x0, s)).collect();
    // Glyphs that draw nothing (a space, a zero-width joiner) do not count.
    drawn.retain(|d| !d.1.is_empty());
    want.retain(|d| !d.1.is_empty());
    let order = |v: &mut Vec<(f32, String)>| {
        v.sort_by(|a, b| ((a.0 * 20.0).round()).total_cmp(&(b.0 * 20.0).round()).then(a.1.cmp(&b.1)));
    };
    order(&mut drawn);
    order(&mut want);
    if drawn.iter().map(|d| &d.1).eq(want.iter().map(|d| &d.1)) {
        return Shaped::Same;
    }
    let mut a: Vec<&String> = drawn.iter().map(|d| &d.1).collect();
    let mut b: Vec<&String> = want.iter().map(|d| &d.1).collect();
    a.sort();
    b.sort();
    let what = if a == b { ANOTHER_ORDER } else { "other glyphs" };
    Shaped::Differs(format!("{what} ({} drawn, {} shaped) in {}", drawn.len(), want.len(), face.family))
}

#[derive(Default, Clone, Copy)]
struct Total {
    files: usize,
    read: usize,
    read_ok: usize,
    /// Read otherwise, as PDFium reads it too: the file's map.
    read_map: usize,
    paras: usize,
    order_ok: usize,
    pdfium_ok: usize,
    words: usize,
    shaped: usize,
    unchecked: usize,
    errors: usize,
}

impl Total {
    fn passed(&self) -> bool {
        self.errors == 0
            && self.paras > 0
            && self.order_ok == self.paras
            && self.pdfium_ok == self.paras
            && self.shaped + self.unchecked == self.words
            && self.read_ok + self.read_map == self.read
    }

    fn line(&self) -> String {
        format!(
            "{} files; reading {}/{} paragraphs ({} as PDFium reads the file's map); rewrites {}: logical order {}/{}, PDFium {}/{}; words shaped right {}/{} ({} not checked); {} errors",
            self.files,
            self.read_ok,
            self.read,
            self.read_map,
            self.paras,
            self.order_ok,
            self.paras,
            self.pdfium_ok,
            self.paras,
            self.shaped,
            self.words - self.unchecked,
            self.unchecked,
            self.errors
        )
    }
}

fn short(s: &str) -> String {
    if s.chars().count() <= 30 { s.to_string() } else { format!("{}...", s.chars().take(30).collect::<String>()) }
}

pub fn run(dir: &Path) -> Res<bool> {
    let word = dir.join("word");
    let engine = Engine::start()?;
    let mut inst = Installed::new();
    let tmp = std::env::temp_dir().join(format!("edits-scripts-check-{}.pdf", std::process::id()));
    let mut ok = true;
    // EDITS_SCRIPTS=he,el checks only those (by file prefix).
    let only = std::env::var("EDITS_SCRIPTS").ok();
    for sc in SCRIPTS.iter().filter(|sc| only.as_deref().is_none_or(|o| o.split(',').any(|x| sc.prefix.starts_with(x))))
    {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&word)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension().is_some_and(|e| e == "pdf")
                    && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(sc.prefix))
                    && p.with_extension("txt").is_file()
            })
            .collect();
        files.sort();
        let mut total = Total::default();
        for f in &files {
            total.files += 1;
            let name = f.file_name().unwrap_or_default().to_string_lossy().to_string();
            if let Err(e) = file(&engine, &mut inst, sc, f, &name, &tmp, &mut total) {
                println!("{name} ERROR {e}");
                total.errors += 1;
            }
        }
        let passed = !files.is_empty() && total.passed();
        println!(
            "== {} ({}): {}{}\n",
            sc.name,
            if passed { "pass" } else { "FAIL" },
            total.line(),
            if files.is_empty() { "; no files: run scripts/gen-word-corpus.ps1" } else { "" }
        );
        ok &= passed;
    }
    let _ = std::fs::remove_file(&tmp);
    println!("scripts-check: {}", if ok { "PASS" } else { "FAIL" });
    Ok(ok)
}

fn file(
    engine: &Engine,
    inst: &mut Installed,
    sc: &Script,
    path: &Path,
    name: &str,
    tmp: &Path,
    total: &mut Total,
) -> Res<()> {
    let source: Vec<String> =
        std::fs::read_to_string(path.with_extension("txt"))?.lines().map(str::to_string).collect();
    let s = Session::open(path).map_err(|e| format!("the session cannot open it: {e}"))?;
    let list = s.paragraphs(0).map_err(|e| e.to_string())?;
    if list.len() != source.len() {
        return Err(format!("{} paragraphs on the page, {} in the source", list.len(), source.len()).into());
    }
    drop(s);
    let info = engine.open(path, None).map_err(|e| e.to_string())?;
    let shown = engine.page_text(info.doc, 0, 0);
    engine.close(info.doc);
    let shown = squash(&nfc(&shown.map_err(|e| e.to_string())?.text));
    for (p, src) in list.iter().zip(&source) {
        total.read += 1;
        let read_ok = fold(&p.text) == fold(src);
        total.read_ok += read_ok as usize;
        if !read_ok {
            let map = !shown.contains(&squash(&nfc(src)));
            total.read_map += map as usize;
            println!(
                "{name} {} read {}{}",
                p.id,
                if map { "(the file's map, PDFium too) " } else { "WRONG " },
                first_diff(&fold(&p.text), &fold(src))
            );
        }
        let body = src.split_whitespace().count() >= 8;
        let marked = sc.marked.is_some()
            && src.chars().any(|c| edits_text::script::is_mark(c, edits_text::script::MarkSet::All));
        if p.refused.is_some() || !(body || marked) {
            continue;
        }
        let sentence = if marked { sc.marked.unwrap_or(sc.sentence) } else { sc.sentence };
        let new = rewrite(src, sentence);
        total.paras += 1;
        let r =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| measure(engine, inst, sc, path, p, &new, tmp)));
        match r {
            Ok(Ok(row)) => {
                total.order_ok += row.order.is_none() as usize;
                total.pdfium_ok += row.pdfium.is_none() as usize;
                total.words += row.words;
                total.shaped += row.shaped;
                total.unchecked += row.unchecked;
                let mut notes = Vec::new();
                notes.extend(row.order.map(|e| format!("order: {e}")));
                notes.extend(row.pdfium.map(|e| format!("pdfium: {e}")));
                notes.extend(row.differs.iter().map(|d| format!("shape: {d}")));
                println!(
                    "{name} {} {} shaped {}/{}{} {}",
                    p.id,
                    if notes.is_empty() { "ok" } else { "MISS" },
                    row.shaped,
                    row.words - row.unchecked,
                    if row.unchecked > 0 {
                        format!(" ({} not checked: {})", row.unchecked, row.unchecked_why)
                    } else {
                        String::new()
                    },
                    notes.join("; ")
                );
            }
            Ok(Err(e)) => {
                total.errors += 1;
                println!("{name} {} ERROR {e}", p.id);
            }
            Err(_) => {
                total.errors += 1;
                println!("{name} {} PANIC", p.id);
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct Row {
    order: Option<String>,
    pdfium: Option<String>,
    words: usize,
    shaped: usize,
    unchecked: usize,
    unchecked_why: String,
    differs: Vec<String>,
}

fn measure(
    engine: &Engine,
    inst: &mut Installed,
    sc: &Script,
    path: &Path,
    p: &edits_edit::session::Paragraph,
    new: &str,
    tmp: &Path,
) -> Res<Row> {
    let mut row = Row::default();
    let mut s = Session::open(path).map_err(|e| e.to_string())?;
    s.set_paragraph_text(0, &p.id, new).map_err(|e| e.to_string())?;
    s.save(tmp).map_err(|e| e.to_string())?;
    drop(s);

    let after = read(tmp, "")?;
    let c = page_content(&after, 0).map_err(|e| e.to_string())?;
    let lay = layout(&c);
    if let Some(keep) = std::env::var_os("EDITS_KEEP") {
        let name = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
        let _ = std::fs::copy(tmp, PathBuf::from(keep).join(format!("{name}-{}.pdf", p.id)));
    }
    let Some(lines) = edited_at(&lay, p.bbox) else {
        row.order = Some("no paragraph where it was".into());
        return Ok(row);
    };
    let ws = words(&c, &lay, &lines);
    let got = ws.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
    if fold(&got) != fold(new) {
        row.order = Some(first_diff(&fold(&got), &fold(new)));
    }
    let info = engine.open(tmp, None).map_err(|e| e.to_string())?;
    let text = engine.page_text(info.doc, 0, 0);
    engine.close(info.doc);
    let page = squash(&nfc(&text.map_err(|e| e.to_string())?.text));
    // Line by line: lines kept stay where they were in the content and
    // lines set again come after them, so other readers may read the lines
    // in another order, never a line's words in another order.
    let missing: Vec<&str> = new.split_whitespace().filter(|w| !page.contains(&squash(&nfc(w)))).collect();
    let broken: Vec<&str> = lines
        .iter()
        .filter_map(|&i| lay.lines.get(i).map(|l| l.logical.trim()))
        .filter(|l| !l.is_empty() && !page.contains(&squash(&nfc(l))))
        .collect();
    if !missing.is_empty() {
        row.pdfium = Some(format!("lacks {} words: {}", missing.len(), short(&missing.join(" "))));
    } else if let Some(l) = broken.first() {
        row.pdfium = Some(format!("reads {} lines otherwise, as {}", broken.len(), short(l)));
    }
    for w in &ws {
        row.words += 1;
        match shaping(&after, inst, w, sc.rtl) {
            Shaped::Same => row.shaped += 1,
            Shaped::Unchecked(why) => {
                row.unchecked += 1;
                row.unchecked_why = why;
            }
            Shaped::Differs(why) => row.differs.push(format!("{} {why}", short(&w.text))),
        }
    }
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_the_first_sentence() {
        assert_eq!(rewrite("One two. Three four.", "New."), "New. Three four.");
        assert_eq!(rewrite("नमस्ते दुनिया। फिर मिलेंगे।", "नया।"), "नया। फिर मिलेंगे।");
        let one = "alpha beta gamma delta";
        let r = rewrite(one, "new.");
        assert!(r.starts_with("alpha beta") && r.ends_with(" new."), "{r}");
    }
}
