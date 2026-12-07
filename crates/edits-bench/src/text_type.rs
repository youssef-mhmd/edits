//! `edits-bench text-type [DIR...]`: edit-to-snippet time while a paragraph
//! is typed (M11 stage 3, spec 5.4). Blocks are opened live, a sentence is
//! typed into each one character at a time, and every keystroke is
//! `Session::live_set` plus the engine's render of the snippet, as the
//! editor asks for it. Gates: p95 under 50 ms on typical blocks (2 to 8
//! lines, up to 2 per page on up to 3 pages per file) and under 100 ms on
//! the editable block with the most characters in the corpus.

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::time::Instant;

use edits_core::snippet::{affine_from, crop_fit};
use edits_core::{DocId, Engine, PageSize};
use edits_edit::Session;
use edits_edit::session::Paragraph;

use crate::Res;
use crate::check::{password_for, pdf_files};
use crate::stats::summarize;

/// Device pixels per point (150% zoom on a 133% screen).
const SCALE: f32 = 2.0;
const TYPICAL_P95_MS: f64 = 50.0;
const WORST_P95_MS: f64 = 100.0;
/// A snippet render this slow is reported: snippets have no watchdog.
const SLOW_RENDER_MS: f64 = 1000.0;

/// The folders under the corpus read when none is given.
const DEFAULT_DIRS: [&str; 4] = ["word", "latex", "real", "forms"];

/// The sentence typed: English, or for right-to-left blocks an Arabic one
/// of about the same length.
pub(crate) fn sentence(rtl: bool) -> String {
    if rtl {
        // " and the results were checked again to be sure", in Arabic.
        "\u{20}\u{648}\u{62A}\u{645}\u{20}\u{641}\u{62D}\u{635}\u{20}\u{627}\u{644}\u{646}\u{62A}\u{627}\u{626}\u{62C}\u{20}\u{645}\u{631}\u{629}\u{20}\u{623}\u{62E}\u{631}\u{649}\u{20}\u{644}\u{644}\u{62A}\u{623}\u{643}\u{62F}".into()
    } else {
        " and the results were checked again".into()
    }
}

/// The first word boundary at or after the middle of `text` (a byte offset):
/// a place where a space meets a letter, or the end.
pub(crate) fn typing_point(text: &str) -> usize {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let n = chars.len();
    let mid = n.saturating_sub(1) / 2;
    (mid.max(1)..n)
        .find(|&i| chars[i - 1].1.is_whitespace() != chars[i].1.is_whitespace())
        .map_or(text.len(), |i| chars[i].0)
}

/// One keystroke's times, in microseconds.
#[derive(Clone, Copy)]
struct Key {
    total: u64,
    set: u64,
    write: u64,
    render: u64,
    /// A snippet was rendered (false: no snippet, or nothing to crop).
    drawn: bool,
}

/// A block typed: the time to open it (the hole) and each keystroke.
struct Typed {
    open_us: u64,
    keys: Vec<Key>,
}

impl Typed {
    /// Keys with no snippet after one that had one: the snippet was lost.
    fn lost(&self) -> usize {
        self.keys.iter().skip_while(|k| !k.drawn).filter(|k| !k.drawn).count()
    }
}

/// An editable block that is a candidate for the largest.
#[derive(Clone)]
struct Largest {
    path: PathBuf,
    name: String,
    page: u32,
    id: String,
    chars: usize,
}

/// How many of the largest blocks are kept, to try in turn when one is refused.
const LARGEST_KEPT: usize = 5;

/// Adds `b` to `list`, kept largest first and at most `LARGEST_KEPT` long.
fn keep_largest(list: &mut Vec<Largest>, b: Largest) {
    let at = list.iter().position(|l| b.chars > l.chars).unwrap_or(list.len());
    if at < LARGEST_KEPT {
        list.insert(at, b);
        list.truncate(LARGEST_KEPT);
    }
}

/// Closes an engine document when dropped, a panic included.
struct Opened<'a>(&'a Engine, DocId);

impl Drop for Opened<'_> {
    fn drop(&mut self) {
        self.0.close(self.1);
    }
}

/// Why a file was not read: Ok for a reason that is expected (protected
/// with no password given), Err otherwise.
type Skip = Result<String, String>;

fn editable(p: &Paragraph) -> bool {
    p.refused.is_none() && !p.scan
}

/// Opens paragraph `id` live, types the sentence into it and closes it.
/// None when the session refuses to open it.
fn type_block(
    engine: &Engine,
    doc: DocId,
    size: PageSize,
    s: &mut Session,
    page: u32,
    id: &str,
    label: &str,
) -> Result<Option<Typed>, String> {
    let t = Instant::now();
    let block = match s.open_live(page, id) {
        Ok(b) => b,
        Err(e) => {
            println!("note  {label}: refused ({e})");
            return Ok(None);
        }
    };
    let open_us = t.elapsed().as_micros() as u64;
    let mut typing = || -> Result<Vec<Key>, String> {
        let fr = engine.to_fractions(doc, page, vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]).map_err(|e| e.to_string())?;
        let aff = affine_from(fr[0], fr[1], fr[2]);
        let (pw, ph) = ((size.w * SCALE).round().max(1.0) as u32, (size.h * SCALE).round().max(1.0) as u32);
        let mut text = block.text.clone();
        let mut at = typing_point(&text);
        let mut keys = Vec::new();
        for ch in sentence(block.rtl).chars() {
            text.insert(at, ch);
            at += ch.len_utf8();
            let t0 = Instant::now();
            let l = s.live_set(&[edits_edit::LiveStep::of(&text)]).map_err(|e| e.to_string())?;
            let (mut render, mut drawn) = (0, false);
            if let Some(pdf) = l.pdf.clone()
                && let Some(spec) = crop_fit(&aff, l.area, pw, ph, 2)
            {
                let t1 = Instant::now();
                engine.render_snippet(pdf, spec).map_err(|e| format!("snippet render: {e}"))?;
                render = t1.elapsed().as_micros() as u64;
                drawn = true;
                if render as f64 / 1000.0 > SLOW_RENDER_MS {
                    println!(
                        "SLOW  {label}: a snippet render took {:.0} ms ({}x{} px)",
                        render as f64 / 1000.0,
                        spec.w,
                        spec.h
                    );
                }
            }
            keys.push(Key { total: t0.elapsed().as_micros() as u64, set: l.set_us, write: l.write_us, render, drawn });
        }
        Ok(keys)
    };
    let typed = typing();
    let closed = s.cancel_live().map_err(|e| e.to_string());
    match (typed, closed) {
        (Ok(keys), Ok(())) => Ok(Some(Typed { open_us, keys })),
        (Ok(_), Err(c)) => Err(format!("cancel_live: {c}")),
        (Err(e), Ok(())) => Err(e),
        (Err(e), Err(c)) => Err(format!("{e} (and cancel_live: {c})")),
    }
}

/// What one file gave: typical blocks typed and its largest editable
/// blocks, or why it was skipped.
enum FileRun {
    Read(Vec<Typed>, Vec<Largest>),
    Skipped(Skip),
}

/// Types up to 2 blocks of 2 to 8 lines on each of the first 3 pages that
/// have them, and finds the file's largest editable block.
fn run_file(engine: &Engine, path: &Path, name: &str) -> Result<FileRun, String> {
    let pw = password_for(path);
    let mut s = match Session::open_with_password(path, pw.as_deref().unwrap_or_default()) {
        Ok(s) => s,
        Err(edits_edit::pdf::PdfError::Encrypted) if pw.is_none() => {
            return Ok(FileRun::Skipped(Ok("protected, no password in its name".into())));
        }
        Err(e) => return Ok(FileRun::Skipped(Err(format!("the session cannot open it: {e}")))),
    };
    let info = match engine.open(path, pw.clone()) {
        Ok(i) => i,
        Err(edits_core::EngineError::PasswordRequired) if pw.is_none() => {
            return Ok(FileRun::Skipped(Ok("protected, no password in its name".into())));
        }
        Err(e) => return Ok(FileRun::Skipped(Err(format!("the engine cannot open it: {e}")))),
    };
    let _open = Opened(engine, info.doc);
    {
        let n = s.page_count().unwrap_or(0);
        let (mut typed, mut largest, mut pages) = (Vec::new(), Vec::new(), 0);
        for page in 0..n {
            let Ok(list) = s.paragraphs(page) else { continue };
            for p in list.iter().filter(|p| editable(p)) {
                let b = Largest {
                    path: path.to_path_buf(),
                    name: name.to_string(),
                    page,
                    id: p.id.clone(),
                    chars: p.text.chars().count(),
                };
                keep_largest(&mut largest, b);
            }
            if pages >= 3 {
                continue;
            }
            let picks: Vec<&Paragraph> =
                list.iter().filter(|p| editable(p) && (2..=8).contains(&p.lines.len())).take(2).collect();
            let mut any = false;
            let size = *info.pages.get(page as usize).ok_or("no page size")?;
            for p in picks {
                let label = format!("{name} p. {}", page + 1);
                if let Some(t) = type_block(engine, info.doc, size, &mut s, page, &p.id, &label)? {
                    typed.push(t);
                    any = true;
                }
            }
            if any {
                pages += 1;
            }
        }
        Ok(FileRun::Read(typed, largest))
    }
}

/// Times in milliseconds of `keys`, by `f`.
fn ms(keys: &[Key], f: impl Fn(&Key) -> u64) -> Vec<f64> {
    keys.iter().map(|k| f(k) as f64 / 1000.0).collect()
}

pub fn text_type(dirs: &[PathBuf]) -> Res<bool> {
    let dirs: Vec<PathBuf> = if dirs.is_empty() {
        DEFAULT_DIRS.iter().map(|d| Path::new(crate::DEFAULT_CORPUS).join(d)).collect()
    } else {
        dirs.to_vec()
    };
    let engine = Engine::start()?;
    let mut ok = true;
    let (mut keys, mut opens, mut blocks, mut lost) = (Vec::<Key>::new(), Vec::<f64>::new(), 0usize, 0usize);
    let mut largest: Vec<Largest> = Vec::new();
    for dir in &dirs {
        for path in pdf_files(dir)? {
            let name = path.strip_prefix(dir).unwrap_or(&path).display().to_string();
            if name.starts_with("fuzzed") {
                continue;
            }
            let t = Instant::now();
            match std::panic::catch_unwind(AssertUnwindSafe(|| run_file(&engine, &path, &name))) {
                Ok(Ok(FileRun::Skipped(Ok(why)))) => println!("note: {name} skipped: {why}"),
                Ok(Ok(FileRun::Skipped(Err(why)))) => {
                    println!("note: {name} skipped: {why}");
                    println!("FAIL  {name}: skipped for a reason that is not expected");
                    ok = false;
                }
                Ok(Ok(FileRun::Read(typed, big))) => {
                    let k: Vec<Key> = typed.iter().flat_map(|t| t.keys.iter().copied()).collect();
                    if !typed.is_empty() {
                        let p95 = |f: fn(&Key) -> u64| summarize(&ms(&k, f)).p95;
                        println!(
                            "ok    {name}: {} blocks, {} keys, p95 {:.1} ms (set {:.1}, write {:.1}, render {:.1}; {:.1} s)",
                            typed.len(),
                            k.len(),
                            p95(|k| k.total),
                            p95(|k| k.set),
                            p95(|k| k.write),
                            p95(|k| k.render),
                            t.elapsed().as_secs_f64()
                        );
                    }
                    for (i, b) in typed.iter().enumerate() {
                        let n = b.lost();
                        if n > 0 {
                            println!("FAIL  {name}: block {} lost its snippet on {n} keys", i + 1);
                            ok = false;
                        }
                        lost += n;
                    }
                    blocks += typed.len();
                    opens.extend(typed.iter().map(|t| t.open_us as f64 / 1000.0));
                    keys.extend(k);
                    for b in big {
                        keep_largest(&mut largest, b);
                    }
                }
                Ok(Err(e)) => {
                    println!("FAIL  {name}: {e}");
                    ok = false;
                }
                Err(_) => {
                    println!("PANIC {name}");
                    ok = false;
                }
            }
        }
    }

    let total = summarize(&ms(&keys, |k| k.total));
    let (set, write, render) =
        (summarize(&ms(&keys, |k| k.set)), summarize(&ms(&keys, |k| k.write)), summarize(&ms(&keys, |k| k.render)));
    println!(
        "\ntypical: {blocks} blocks, {} keys, p50 {:.1} ms, p95 {:.1} ms (set {:.1}, write {:.1}, render {:.1} at p95; gate {TYPICAL_P95_MS:.0})",
        keys.len(),
        total.p50,
        total.p95,
        set.p95,
        write.p95,
        render.p95
    );
    if keys.is_empty() || total.p95 >= TYPICAL_P95_MS {
        println!("FAIL  typical p95");
        ok = false;
    }
    let blank = keys.iter().filter(|k| !k.drawn).count();
    println!("keys with no snippet rendered: {blank} of {} ({lost} after the block had one)", keys.len());
    if blank == keys.len() {
        println!("FAIL  no key rendered a snippet");
        ok = false;
    }

    if largest.is_empty() {
        println!("FAIL  no editable block in the corpus");
        ok = false;
    }
    let mut done = false;
    for big in &largest {
        let res = std::panic::catch_unwind(AssertUnwindSafe(|| -> Result<Option<Typed>, String> {
            let pw = password_for(&big.path);
            let mut s =
                Session::open_with_password(&big.path, pw.as_deref().unwrap_or_default()).map_err(|e| e.to_string())?;
            let info = engine.open(&big.path, pw).map_err(|e| e.to_string())?;
            let _open = Opened(&engine, info.doc);
            let size = *info.pages.get(big.page as usize).ok_or("no page size")?;
            let label = format!("{} p. {}", big.name, big.page + 1);
            type_block(&engine, info.doc, size, &mut s, big.page, &big.id, &label)
        }));
        match res {
            Ok(Ok(Some(t))) => {
                let s = summarize(&ms(&t.keys, |k| k.total));
                let part = |f: fn(&Key) -> u64| summarize(&ms(&t.keys, f)).p95;
                let drawn = t.keys.iter().filter(|k| k.drawn).count();
                println!(
                    "largest: {} p. {}, {} chars, p95 {:.1} ms (gate {WORST_P95_MS:.0}; set {:.1}, write {:.1}, render {:.1} at p95; {drawn} of {} keys rendered)",
                    big.name,
                    big.page + 1,
                    big.chars,
                    s.p95,
                    part(|k| k.set),
                    part(|k| k.write),
                    part(|k| k.render),
                    t.keys.len()
                );
                opens.push(t.open_us as f64 / 1000.0);
                if s.p95 >= WORST_P95_MS {
                    println!("FAIL  largest p95");
                    ok = false;
                }
                if drawn == 0 || t.lost() > 0 {
                    println!("FAIL  largest: {} keys lost their snippet, {drawn} rendered", t.lost());
                    ok = false;
                }
            }
            Ok(Ok(None)) => {
                println!("note  the largest block {} p. {} was refused; trying the next", big.name, big.page + 1);
                continue;
            }
            Ok(Err(e)) => {
                println!("FAIL  largest ({}): {e}", big.name);
                ok = false;
            }
            Err(_) => {
                println!("PANIC largest ({})", big.name);
                ok = false;
            }
        }
        done = true;
        break;
    }
    if !largest.is_empty() && !done {
        println!("FAIL  the {} largest blocks were all refused", largest.len());
        ok = false;
    }
    let o = summarize(&opens);
    println!("open (hole): p50 {:.1} ms, p95 {:.1} ms", o.p50, o.p95);
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use edits_text::{Script, script_of};

    #[test]
    fn typing_point_is_a_word_boundary() {
        assert_eq!(typing_point("one two three four"), 8);
        assert_eq!(typing_point("x"), 1);
    }

    #[test]
    fn a_key_without_a_snippet_after_one_with_is_lost() {
        let k = |drawn| Key { total: 1, set: 0, write: 0, render: 0, drawn };
        let t = |d: &[bool]| Typed { open_us: 0, keys: d.iter().map(|&b| k(b)).collect() }.lost();
        assert_eq!(t(&[false, true, true]), 0, "no snippet before any text is drawn");
        assert_eq!(t(&[true, false, true, false]), 2);
        assert_eq!(t(&[false, false]), 0);
    }

    #[test]
    fn the_largest_blocks_are_kept_largest_first() {
        let b = |chars| Largest { path: PathBuf::new(), name: String::new(), page: 0, id: String::new(), chars };
        let mut list = Vec::new();
        for c in [3, 9, 1, 7, 5, 8, 2] {
            keep_largest(&mut list, b(c));
        }
        assert_eq!(list.iter().map(|l| l.chars).collect::<Vec<_>>(), vec![9, 8, 7, 5, 3]);
    }

    #[test]
    fn the_arabic_sentence_is_arabic() {
        let ar = sentence(true);
        assert!(ar.chars().filter(|c| c.is_alphabetic()).all(|c| script_of(c) == Script::Arabic), "{ar}");
        assert!(ar.chars().any(char::is_alphabetic));
        let (a, e) = (ar.chars().count() as i64, sentence(false).chars().count() as i64);
        assert!((a - e).abs() <= 5, "{a} against {e}");
    }
}
