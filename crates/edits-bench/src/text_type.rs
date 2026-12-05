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

use edits_core::snippet::{affine_from, crop};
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
fn sentence(rtl: bool) -> String {
    if rtl {
        // " and the results were checked again to be sure", in Arabic.
        "\u{20}\u{648}\u{62A}\u{645}\u{20}\u{641}\u{62D}\u{635}\u{20}\u{627}\u{644}\u{646}\u{62A}\u{627}\u{626}\u{62C}\u{20}\u{645}\u{631}\u{629}\u{20}\u{623}\u{62E}\u{631}\u{649}\u{20}\u{644}\u{644}\u{62A}\u{623}\u{643}\u{62F}".into()
    } else {
        " and the results were checked again".into()
    }
}

/// The first word boundary at or after the middle of `text` (a byte offset):
/// a place where a space meets a letter, or the end.
fn typing_point(text: &str) -> usize {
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
}

/// A block typed: the time to open it (the hole) and each keystroke.
struct Typed {
    open_us: u64,
    keys: Vec<Key>,
}

/// The editable block with the most characters seen so far.
struct Largest {
    path: PathBuf,
    name: String,
    page: u32,
    id: String,
    chars: usize,
}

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
            let l = s.live_set(&text, None).map_err(|e| e.to_string())?;
            let mut render = 0;
            if let Some(pdf) = l.pdf.clone()
                && let Some(spec) = crop(&aff, l.area, pw, ph, 2)
            {
                let t1 = Instant::now();
                engine.render_snippet(pdf, spec).map_err(|e| format!("snippet render: {e}"))?;
                render = t1.elapsed().as_micros() as u64;
                if render as f64 / 1000.0 > SLOW_RENDER_MS {
                    println!(
                        "SLOW  {label}: a snippet render took {:.0} ms ({}x{} px)",
                        render as f64 / 1000.0,
                        spec.w,
                        spec.h
                    );
                }
            }
            keys.push(Key { total: t0.elapsed().as_micros() as u64, set: l.set_us, write: l.write_us, render });
        }
        Ok(keys)
    };
    let typed = typing();
    s.cancel_live().map_err(|e| e.to_string())?;
    Ok(Some(Typed { open_us, keys: typed? }))
}

/// What one file gave: typical blocks typed, its largest editable block.
type FileRun = (Vec<Typed>, Option<(usize, u32, String)>);

/// Types up to 2 blocks of 2 to 8 lines on each of the first 3 pages that
/// have them, and finds the file's largest editable block.
fn run_file(engine: &Engine, path: &Path, name: &str) -> Result<FileRun, String> {
    let pw = password_for(path);
    let Ok(mut s) = Session::open_with_password(path, pw.as_deref().unwrap_or_default()) else {
        return Ok((Vec::new(), None));
    };
    let info = match engine.open(path, pw) {
        Ok(i) => i,
        Err(_) => return Ok((Vec::new(), None)),
    };
    let r = (|| {
        let n = s.page_count().unwrap_or(0);
        let (mut typed, mut largest, mut pages) = (Vec::new(), None::<(usize, u32, String)>, 0);
        for page in 0..n {
            let Ok(list) = s.paragraphs(page) else { continue };
            for p in list.iter().filter(|p| editable(p)) {
                let c = p.text.chars().count();
                if largest.as_ref().is_none_or(|l| c > l.0) {
                    largest = Some((c, page, p.id.clone()));
                }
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
        Ok((typed, largest))
    })();
    engine.close(info.doc);
    r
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
    let (mut keys, mut opens, mut blocks) = (Vec::<Key>::new(), Vec::<f64>::new(), 0usize);
    let mut largest: Option<Largest> = None;
    for dir in &dirs {
        for path in pdf_files(dir)? {
            let name = path.strip_prefix(dir).unwrap_or(&path).display().to_string();
            if name.starts_with("fuzzed") {
                continue;
            }
            let t = Instant::now();
            match std::panic::catch_unwind(AssertUnwindSafe(|| run_file(&engine, &path, &name))) {
                Ok(Ok((typed, big))) => {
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
                    blocks += typed.len();
                    opens.extend(typed.iter().map(|t| t.open_us as f64 / 1000.0));
                    keys.extend(k);
                    if let Some((chars, page, id)) = big
                        && largest.as_ref().is_none_or(|l| chars > l.chars)
                    {
                        largest = Some(Largest { path: path.clone(), name: name.clone(), page, id, chars });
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

    match largest {
        None => {
            println!("FAIL  no editable block in the corpus");
            ok = false;
        }
        Some(big) => {
            let res = std::panic::catch_unwind(AssertUnwindSafe(|| -> Result<Option<Typed>, String> {
                let pw = password_for(&big.path);
                let mut s = Session::open_with_password(&big.path, pw.as_deref().unwrap_or_default())
                    .map_err(|e| e.to_string())?;
                let info = engine.open(&big.path, pw).map_err(|e| e.to_string())?;
                let size = *info.pages.get(big.page as usize).ok_or("no page size")?;
                let label = format!("{} p. {}", big.name, big.page + 1);
                let r = type_block(&engine, info.doc, size, &mut s, big.page, &big.id, &label);
                engine.close(info.doc);
                r
            }));
            match res {
                Ok(Ok(Some(t))) => {
                    let s = summarize(&ms(&t.keys, |k| k.total));
                    let part = |f: fn(&Key) -> u64| summarize(&ms(&t.keys, f)).p95;
                    println!(
                        "largest: {} p. {}, {} chars, p95 {:.1} ms (gate {WORST_P95_MS:.0}; set {:.1}, write {:.1}, render {:.1} at p95)",
                        big.name,
                        big.page + 1,
                        big.chars,
                        s.p95,
                        part(|k| k.set),
                        part(|k| k.write),
                        part(|k| k.render)
                    );
                    opens.push(t.open_us as f64 / 1000.0);
                    if s.p95 >= WORST_P95_MS {
                        println!("FAIL  largest p95");
                        ok = false;
                    }
                }
                Ok(Ok(None)) => println!("note  the largest block was refused"),
                Ok(Err(e)) => {
                    println!("FAIL  largest ({}): {e}", big.name);
                    ok = false;
                }
                Err(_) => {
                    println!("PANIC largest ({})", big.name);
                    ok = false;
                }
            }
        }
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
    fn the_arabic_sentence_is_arabic() {
        let ar = sentence(true);
        assert!(ar.chars().filter(|c| c.is_alphabetic()).all(|c| script_of(c) == Script::Arabic), "{ar}");
        assert!(ar.chars().any(char::is_alphabetic));
        let (a, e) = (ar.chars().count() as i64, sentence(false).chars().count() as i64);
        assert!((a - e).abs() <= 5, "{a} against {e}");
    }
}
