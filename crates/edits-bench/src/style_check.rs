//! `edits-bench style-check [DIR...]`: the text editor's styled spans (M11
//! stage 4). For every editable paragraph with more than one look:
//!
//! 1. **retype** (pixels): the paragraph gets an edit of its own text, then
//!    goes through the live editor (`open_live`, `live_set` with the same
//!    text, `commit_live`); the file is saved and the page rendered before
//!    and after at 2 px per point. Pixels that differ by more than
//!    `SMOOTHING` inside the paragraph's box are counted: unchanged lines
//!    must be kept, so there should be none.
//! 2. **looks**: every line is set again (`Session::set_paragraph_forced`),
//!    the file saved and read back: each character must keep its look
//!    (family, bold, italic, size within 2%, colour within 0.02, rise within
//!    0.5 pt). The forced pixel count is shown, for information only.
//! 3. **rewrite**: the longest run of one look that no other look touches
//!    is given new text (its words' letters reversed), the file is saved and
//!    read back: every other span's characters must keep their look.
//!
//! One line per paragraph: `file page id looks path dir retype_px forced_px
//! looks rewrite` (path "own" or "inst", roughly: whether the file's font
//! has at least half its letters; dir "ltr" or "rtl"), then a summary.
//! Gates: at least 99% of paragraphs retype with no pixel changed, at least
//! 95% keep every look when forced, and at most 2% lose a look in the
//! rewrite.

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};

use edits_core::{DocId, Engine, RenderSpec};
use edits_edit::Session;
use edits_edit::session::{Paragraph, RunLook};

use crate::Res;
use crate::check::{password_for, pdf_files};
use crate::content_check::{SMOOTHING, compare_at};

const DEFAULT_DIRS: [&str; 3] = ["word", "latex", "real"];
/// Pages read per file; long files are sampled evenly.
const MAX_PAGES: u32 = 60;
/// Pixels per point of the renders compared.
const SCALE: f32 = 2.0;
/// Shares of paragraphs: retyped with no pixel changed, keeping every look
/// when forced; and the most that may lose a look in the rewrite.
const RETYPE_GATE: f64 = 0.99;
const LOOKS_GATE: f64 = 0.95;
const REWRITE_RESIDUE: f64 = 0.02;

/// One paragraph's results.
#[derive(Default)]
struct Row {
    retype_px: Option<usize>,
    forced_px: Option<usize>,
    looks: Vec<String>,
    rewrite: Vec<String>,
    error: Option<String>,
}

pub fn run(dirs: &[PathBuf]) -> Res<bool> {
    let dirs: Vec<PathBuf> = if dirs.is_empty() {
        DEFAULT_DIRS.iter().map(|d| Path::new(crate::DEFAULT_CORPUS).join(d)).collect()
    } else {
        dirs.to_vec()
    };
    let engine = Engine::start()?;
    let tmp = std::env::temp_dir().join(format!("edits-style-check-{}.pdf", std::process::id()));
    let (mut total, mut zero, mut kept_looks, mut rewrite_lost, mut failed) = (0usize, 0, 0, 0, 0);
    let mut per_file: Vec<(String, usize, usize, usize)> = Vec::new();
    for dir in &dirs {
        for path in pdf_files(dir)? {
            let name = path.strip_prefix(dir).unwrap_or(&path).display().to_string();
            if name.starts_with("fuzzed") {
                continue;
            }
            let pw = password_for(&path).unwrap_or_default();
            let Ok(s) = Session::open_with_password(&path, &pw) else { continue };
            let n = s.page_count().unwrap_or(0);
            let Ok(info) = engine.open(&path, password_for(&path)) else { continue };
            let step = n.div_ceil(MAX_PAGES).max(1);
            let (mut file_paras, mut file_zero, mut file_looks) = (0usize, 0usize, 0usize);
            for page in (0..n).step_by(step as usize) {
                let Ok(paras) = s.paragraphs(page) else { continue };
                let mixed: Vec<Paragraph> =
                    paras.into_iter().filter(|p| p.mixed && p.refused.is_none() && !p.scan).collect();
                if mixed.is_empty() {
                    continue;
                }
                let Ok(before) = render(&engine, info.doc, &info, page) else { continue };
                for p in &mixed {
                    // EDITS_STYLE_ONLY=PAGE:ID tests one paragraph (pages from 1).
                    if let Ok(only) = std::env::var("EDITS_STYLE_ONLY")
                        && only != format!("{}:{}", page + 1, p.id)
                    {
                        continue;
                    }
                    let looks = distinct_looks(p).len();
                    let r = std::panic::catch_unwind(AssertUnwindSafe(|| {
                        test_paragraph(&engine, &path, &pw, &info, page, p, &before, &tmp)
                    }));
                    let row = match r {
                        Ok(row) => row,
                        Err(_) => Row { error: Some("panic".into()), ..Default::default() },
                    };
                    total += 1;
                    file_paras += 1;
                    if row.retype_px == Some(0) {
                        zero += 1;
                        file_zero += 1;
                    }
                    if row.forced_px.is_some() && row.looks.is_empty() {
                        kept_looks += 1;
                        file_looks += 1;
                    }
                    if !row.rewrite.is_empty() {
                        rewrite_lost += 1;
                    }
                    if row.error.is_some() {
                        failed += 1;
                    }
                    let num = |v: Option<usize>| v.map(|v| v.to_string()).unwrap_or_else(|| "-".into());
                    let list =
                        |v: &[String]| if v.is_empty() { "ok".to_string() } else { format!("LOST {}", v.join("; ")) };
                    println!(
                        "{name} {} {} {looks} {} {} {} {} looks:{} rewrite:{}{}",
                        page + 1,
                        p.id,
                        path_of(p),
                        if p.style.rtl { "rtl" } else { "ltr" },
                        num(row.retype_px),
                        num(row.forced_px),
                        list(&row.looks),
                        list(&row.rewrite),
                        row.error.map(|e| format!(" ERROR {e}")).unwrap_or_default(),
                    );
                }
            }
            engine.close(info.doc);
            if file_paras > 0 {
                per_file.push((name, file_paras, file_zero, file_looks));
            }
        }
    }
    if std::env::var_os("EDITS_STYLE_ONLY").is_none() {
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(tmp.with_extension("forced.pdf"));
    } else {
        println!("last saved: {}", tmp.display());
    }
    println!("\nper file (mixed paragraphs, zero-pixel retypes, every look kept when forced):");
    for (name, n, z, l) in &per_file {
        println!("  {name}: {n}, {z}, {l}");
    }
    let share = |k: usize| if total == 0 { 0.0 } else { k as f64 / total as f64 };
    println!(
        "\n{total} mixed paragraphs, {failed} could not be tested:\n  \
         retype: {zero} ({:.1}%) with no pixel above {SMOOTHING} in their box (gate {:.0}%)\n  \
         looks:  {kept_looks} ({:.1}%) kept every look when every line was set again (gate {:.0}%)\n  \
         rewrite: {rewrite_lost} ({:.1}%) lost a look (at most {:.0}%)",
        share(zero) * 100.0,
        RETYPE_GATE * 100.0,
        share(kept_looks) * 100.0,
        LOOKS_GATE * 100.0,
        share(rewrite_lost) * 100.0,
        REWRITE_RESIDUE * 100.0,
    );
    Ok(total > 0
        && share(zero) >= RETYPE_GATE
        && share(kept_looks) >= LOOKS_GATE
        && share(rewrite_lost) <= REWRITE_RESIDUE
        && failed == 0)
}

/// "own" when the file's font has at least half the paragraph's letters
/// (about when it is set in it, `OWN_SHARE`), else "inst" (installed fonts).
fn path_of(p: &Paragraph) -> &'static str {
    let own = p.own_chars.as_deref().unwrap_or("");
    let letters: Vec<char> = p.text.chars().filter(|c| !c.is_whitespace()).collect();
    let have = letters.iter().filter(|c| own.contains(**c)).count();
    if !letters.is_empty() && have * 2 >= letters.len() { "own" } else { "inst" }
}

/// Renders page `page` of open document `doc` at `SCALE` pixels per point.
fn render(engine: &Engine, doc: DocId, info: &edits_core::DocInfo, page: u32) -> Res<(Vec<u8>, u32, u32)> {
    let size = info.pages.get(page as usize).ok_or("no such page")?;
    let w = (size.w * SCALE).round().clamp(1.0, 4096.0) as u32;
    let h = ((w as f32) * size.h / size.w).round().clamp(1.0, 4096.0) as u32;
    let tile = engine.render(RenderSpec { doc, page, page_w: w, page_h: h, x: 0, y: 0, w, h, rotation: 0 }, 0)?;
    Ok((tile.rgba, tile.w, tile.h))
}

/// Pixels of `b` that differ from `a` by more than `SMOOTHING` inside
/// `rect` (pixels, inclusive); changes outside it are not counted.
fn retype_px(a: &[u8], b: &[u8], w: u32, h: u32, rect: [i64; 4]) -> usize {
    compare_at(a, b, w, h, &[rect], SMOOTHING).0
}

/// Saves `s` to `tmp`, renders page `page` of it and counts the pixels
/// above `SMOOTHING` inside the paragraph's box against `before`.
#[allow(clippy::too_many_arguments)]
fn saved_px(
    engine: &Engine,
    mut s: Session,
    info: &edits_core::DocInfo,
    page: u32,
    p: &Paragraph,
    before: &(Vec<u8>, u32, u32),
    tmp: &Path,
    pw: Option<String>,
    what: &str,
) -> Res<usize> {
    s.save(tmp).map_err(|e| e.to_string())?;
    drop(s);
    let after = engine.open(tmp, pw)?;
    let rendered = render(engine, after.doc, &after, page);
    engine.close(after.doc);
    let (b, w, h) = rendered?;
    let (a, aw, ah) = before;
    if (w, h) != (*aw, *ah) {
        return Err("the saved page has another size".into());
    }
    let m = 2.0;
    let bb = p.bbox;
    let fr = engine.to_fractions(info.doc, page, vec![[bb[0] - m, bb[1] - m], [bb[2] + m, bb[3] + m]])?;
    let px = |v: f32, side: u32| (v * side as f32) as i64;
    let rect = [
        px(fr[0][0].min(fr[1][0]), w),
        px(fr[0][1].min(fr[1][1]), h),
        px(fr[0][0].max(fr[1][0]), w),
        px(fr[0][1].max(fr[1][1]), h),
    ];
    let n = retype_px(a, &b, w, h, rect);
    if std::env::var_os("EDITS_STYLE_PNG").is_some() && n > 0 {
        let dir = std::env::temp_dir().join("edits-style-check");
        std::fs::create_dir_all(&dir)?;
        let safe: String = format!("{}-p{}-{}-{what}", tmp_stem(p), page + 1, p.id)
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
            .collect();
        let (_, _, diff) = compare_at(a, &b, w, h, &[rect], SMOOTHING);
        crate::content_check::write_png(&dir.join(format!("{safe}-diff.png")), &diff, w, h)?;
        crate::content_check::write_png(&dir.join(format!("{safe}-after.png")), &b, w, h)?;
    }
    Ok(n)
}

fn tmp_stem(p: &Paragraph) -> String {
    p.text.chars().filter(|c| c.is_ascii_alphanumeric()).take(12).collect()
}

#[allow(clippy::too_many_arguments)]
fn test_paragraph(
    engine: &Engine,
    path: &Path,
    pw: &str,
    info: &edits_core::DocInfo,
    page: u32,
    p: &Paragraph,
    before: &(Vec<u8>, u32, u32),
    tmp: &Path,
) -> Row {
    let mut row = Row::default();
    let pieces = pieces(&p.text, p);
    let open = || Session::open_with_password(path, pw).map_err(|e| e.to_string());
    // 1. Retype through the live editor: nothing changes, so every line is kept.
    let retype = (|| -> Res<usize> {
        let mut s = open()?;
        s.set_paragraph_unchanged(page, &p.id).map_err(|e| e.to_string())?;
        s.open_live(page, &p.id).map_err(|e| e.to_string())?;
        s.live_set(&[edits_edit::LiveStep::of(&p.text)]).map_err(|e| e.to_string())?;
        s.commit_live(&[edits_edit::LiveStep::of(&p.text)]).map_err(|e| e.to_string())?;
        saved_px(engine, s, info, page, p, before, tmp, password_for(path), "retype")
    })();
    match retype {
        Ok(n) => row.retype_px = Some(n),
        Err(e) => row.error = Some(format!("retype: {e}")),
    }
    // 2. Every line set again: the looks read back.
    let forced = (|| -> Res<(usize, Vec<String>)> {
        let mut s = open()?;
        s.set_paragraph_forced(page, &p.id).map_err(|e| e.to_string())?;
        let ftmp = tmp.with_extension("forced.pdf");
        let n = saved_px(engine, s, info, page, p, before, &ftmp, password_for(path), "forced")?;
        let want: Vec<(char, Option<usize>)> = per_char(&p.text, &pieces, None);
        Ok((n, check_looks(&ftmp, pw, page, p, &pieces, &want)?))
    })();
    match forced {
        Ok((n, lost)) => {
            row.forced_px = Some(n);
            row.looks = lost;
        }
        Err(e) => row.error = Some(format!("forced: {e}")),
    }
    // 3. Rewrite one run of a single look.
    let rewrite = (|| -> Res<Vec<String>> {
        let Some((_, a, b)) = rewrite_run(&p.text, &pieces) else { return Ok(Vec::new()) };
        let new_inner = reversed_words(&p.text[a..b]);
        if new_inner == p.text[a..b] {
            return Ok(Vec::new());
        }
        let new = format!("{}{}{}", &p.text[..a], new_inner, &p.text[b..]);
        let mut s = open()?;
        s.set_paragraph_text(page, &p.id, &new).map_err(|e| e.to_string())?;
        s.save(tmp).map_err(|e| e.to_string())?;
        drop(s);
        // The new text's characters with their pieces; the run's are not checked.
        let shift = new.len() as isize - p.text.len() as isize;
        let moved: Vec<Piece> = pieces
            .iter()
            .map(|q| {
                let at = if q.start >= b { (q.start as isize + shift) as usize } else { q.start };
                Piece { start: at, text: q.text.clone(), look: q.look.clone() }
            })
            .collect();
        let skip = a..(a + new_inner.len());
        let want = per_char(&new, &moved, Some(skip));
        check_looks(tmp, pw, page, p, &moved, &want)
    })();
    match rewrite {
        Ok(lost) => row.rewrite = lost,
        Err(e) => row.error = Some(format!("rewrite: {e}")),
    }
    row
}

/// The non-space characters of `text`, each with the piece it is in (None
/// inside `skip`, bytes: not checked).
fn per_char(text: &str, pieces: &[Piece], skip: Option<std::ops::Range<usize>>) -> Vec<(char, Option<usize>)> {
    text.char_indices()
        .filter(|(_, c)| !c.is_whitespace())
        .map(|(b, c)| {
            let k = pieces.iter().position(|q| b >= q.start && b < q.start + q.text.len());
            let k = k.filter(|_| !skip.as_ref().is_some_and(|r| r.contains(&b)));
            (c, k)
        })
        .collect()
}

/// A span's text, where it starts (bytes) and its look.
#[derive(Clone)]
struct Piece {
    start: usize,
    text: String,
    look: RunLook,
}

/// The paragraph's spans as pieces of its text.
fn pieces(text: &str, p: &Paragraph) -> Vec<Piece> {
    p.spans
        .iter()
        .map(|v| {
            let (a, b) = (utf16_to_byte(text, v.start), utf16_to_byte(text, v.end));
            Piece { start: a, text: text[a..b].to_string(), look: v.look.clone() }
        })
        .collect()
}

/// The byte offset of UTF-16 offset `u` in `text` (clamped to its end).
fn utf16_to_byte(text: &str, u: u32) -> usize {
    let mut n = 0u32;
    for (b, c) in text.char_indices() {
        if n >= u {
            return b;
        }
        n += c.len_utf16() as u32;
    }
    text.len()
}

fn distinct_looks(p: &Paragraph) -> Vec<&RunLook> {
    let mut out: Vec<&RunLook> = Vec::new();
    for s in &p.spans {
        if !out.contains(&&s.look) {
            out.push(&s.look);
        }
    }
    out
}

/// The longest run of one look that no other look touches: piece `k`'s
/// text, without its first word unless it starts the text or with its own
/// white space, and without its last word unless it ends the text or with
/// its own white space. So the characters on both sides of the run are of
/// its look, and new text there takes that look (`spans::follow`). Gives
/// the piece and the run's byte range in `text`; None when no piece has one
/// with a letter in it.
fn rewrite_run(text: &str, pieces: &[Piece]) -> Option<(usize, usize, usize)> {
    let mut best: Option<(usize, usize, usize)> = None;
    for (k, q) in pieces.iter().enumerate() {
        let (mut a, mut b) = (q.start, q.start + q.text.len());
        let touches_before = k > 0 && !q.text.starts_with(char::is_whitespace);
        let touches_after = k + 1 < pieces.len() && !q.text.ends_with(char::is_whitespace);
        if touches_before {
            let Some(i) = text[a..b].find(char::is_whitespace) else { continue };
            a += i;
        }
        if touches_after {
            let Some(i) = text[a..b].rfind(char::is_whitespace) else { continue };
            b = a + i;
        }
        // Trim white space at both ends.
        let inner = &text[a..b];
        let lead = inner.len() - inner.trim_start().len();
        let trail = inner.len() - inner.trim_end().len();
        let (a, b) = (a + lead, b - trail);
        if a >= b || !text[a..b].chars().any(char::is_alphabetic) {
            continue;
        }
        if best.is_none_or(|(_, x, y)| b - a > y - x) {
            best = Some((k, a, b));
        }
    }
    best
}

/// `s` with every word's letters reversed (separators stay).
fn reversed_words(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut word = String::new();
    for c in s.chars() {
        if c.is_whitespace() {
            out.extend(word.chars().rev());
            word.clear();
            out.push(c);
        } else {
            word.push(c);
        }
    }
    out.extend(word.chars().rev());
    out
}

/// Reads page `page` of the saved `file` back and checks that each
/// character of `want` (with the piece whose look it should have) still has
/// that look. The read-back text is the paragraphs that overlap the old
/// box, grown by three lines below (a rewrite may reflow), white space left
/// out; it is lined up with `want` by their longest common subsequence.
/// Gives, per piece, what was lost; a piece none of whose characters is
/// read back is "not found".
fn check_looks(
    file: &Path,
    pw: &str,
    page: u32,
    p: &Paragraph,
    pieces: &[Piece],
    want: &[(char, Option<usize>)],
) -> Res<Vec<String>> {
    let s = Session::open_with_password(file, pw).map_err(|e| e.to_string())?;
    let paras = s.paragraphs(page).map_err(|e| e.to_string())?;
    let mut area = p.bbox;
    area[1] -= 3.0 * p.style.spacing.max(p.style.size);
    let mut got: Vec<(char, RunLook)> = Vec::new();
    // Paragraphs that only touch the box (the lines around it) are left out.
    for q in paras.iter().filter(|q| overlap_share(q.bbox, area) >= 0.25) {
        for v in &q.spans {
            let a = utf16_to_byte(&q.text, v.start);
            let b = utf16_to_byte(&q.text, v.end);
            got.extend(q.text[a..b].chars().filter(|c| !c.is_whitespace()).map(|c| (c, v.look.clone())));
        }
    }
    // Brackets as one: right-to-left text may read them mirrored (a matter
    // of text, not of looks).
    let a: Vec<char> = want.iter().map(|w| fold(w.0)).collect();
    let b: Vec<char> = got.iter().map(|g| fold(g.0)).collect();
    // The whole text in one piece when it is there; else lined up.
    let at = match (0..(b.len() + 1).saturating_sub(a.len())).find(|&j| b[j..j + a.len()] == a[..]) {
        Some(j) if !a.is_empty() => (0..a.len()).map(|i| Some(j + i)).collect(),
        _ => align(&a, &b),
    };
    let mut lost = Vec::new();
    for (k, q) in pieces.iter().enumerate() {
        let mine: Vec<usize> = (0..want.len()).filter(|&i| want[i].1 == Some(k)).collect();
        if mine.is_empty() {
            continue;
        }
        let matched: Vec<usize> = mine.iter().filter_map(|&i| at[i]).collect();
        if matched.is_empty() {
            // Not in line with the rest (a mark or radical that reads back as
            // a paragraph of its own, or text a reflow moved): any place with
            // its text and look will do.
            let needle: Vec<char> = mine.iter().map(|&i| a[i]).collect();
            let places: Vec<usize> = (0..(b.len() + 1).saturating_sub(needle.len()))
                .filter(|&j| b[j..j + needle.len()] == needle[..])
                .collect();
            let why = |j: usize| (j..j + needle.len()).find_map(|x| same_look(&q.look, &got[x].1));
            match places.first() {
                None => lost.push(format!("{:?} not found", short(&q.text))),
                Some(&first) if places.iter().all(|&j| why(j).is_some()) => {
                    lost.push(format!("{:?} {}", short(&q.text), why(first).unwrap_or_default()))
                }
                Some(_) => {}
            }
            continue;
        }
        if let Some(why) = matched.iter().find_map(|&j| same_look(&q.look, &got[j].1)) {
            lost.push(format!("{:?} {why}", short(&q.text)));
        }
    }
    Ok(lost)
}

/// For each of `a`, its place in `b` along their longest common
/// subsequence (None: not in it). Long texts are lined up from the start.
fn align(a: &[char], b: &[char]) -> Vec<Option<usize>> {
    let (n, m) = (a.len(), b.len());
    if n.saturating_mul(m) > 30_000_000 {
        return (0..n).map(|i| (i < m && a[i] == b[i]).then_some(i)).collect();
    }
    // l[i][j]: the longest common subsequence of a[i..] and b[j..].
    let w = m + 1;
    let mut l = vec![0u32; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            l[i * w + j] =
                if a[i] == b[j] { l[(i + 1) * w + j + 1] + 1 } else { l[(i + 1) * w + j].max(l[i * w + j + 1]) };
        }
    }
    let mut out = vec![None; n];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            out[i] = Some(j);
            i += 1;
            j += 1;
        } else if l[(i + 1) * w + j] >= l[i * w + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

fn short(s: &str) -> String {
    let t: String = s.trim().chars().take(30).collect();
    if s.trim().chars().count() > 30 { format!("{t}...") } else { t }
}

/// A closing bracket as its opening one.
fn fold(c: char) -> char {
    match c {
        ')' => '(',
        ']' => '[',
        '}' => '{',
        '>' => '<',
        '\u{BB}' => '\u{AB}',
        c => c,
    }
}

/// How much of the smaller of two boxes their overlap covers.
fn overlap_share(a: [f32; 4], b: [f32; 4]) -> f32 {
    let w = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let h = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let area = |r: [f32; 4]| ((r[2] - r[0]) * (r[3] - r[1])).max(1e-3);
    w * h / area(a).min(area(b))
}

/// None when `got` keeps `want`'s look (family, bold, italic, size within
/// 2%, colour within 0.02, rise within 0.5 pt); else what changed.
fn same_look(want: &RunLook, got: &RunLook) -> Option<String> {
    // A glyph of a font with no name (a Type3 font) has no family to keep:
    // the reader's is a guess, and the writer takes the first face that
    // draws it. Its size is compared like any other.
    let named = !want.pdf_font.is_empty();
    if named && !want.family.eq_ignore_ascii_case(&got.family) {
        return Some(format!("family {} -> {}", want.family, got.family));
    }
    if want.bold != got.bold {
        return Some(format!("bold {} -> {}", want.bold, got.bold));
    }
    if want.italic != got.italic {
        return Some(format!("italic {} -> {}", want.italic, got.italic));
    }
    if (want.size - got.size).abs() > 0.02 * want.size.abs().max(0.1) {
        return Some(format!("size {} -> {}", want.size, got.size));
    }
    if want.color.iter().zip(got.color).any(|(a, b)| (a - b).abs() > 0.02) {
        return Some(format!("colour {:?} -> {:?}", want.color, got.color));
    }
    if (want.rise - got.rise).abs() > 0.5 {
        return Some(format!("rise {} -> {}", want.rise, got.rise));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retype_counts_pixels_inside_the_box_only() {
        let (w, h) = (4u32, 4u32);
        let a = vec![255u8; (w * h * 4) as usize];
        let mut b = a.clone();
        let mut set = |x: usize, y: usize, v: u8| {
            let i = (y * w as usize + x) * 4;
            b[i..i + 3].copy_from_slice(&[v, v, v]);
        };
        // Inside the box [1, 1, 2, 2]: one pixel changed a lot, one only
        // by smoothing. Outside it: one changed a lot.
        set(1, 1, 0);
        set(2, 2, 255 - SMOOTHING as u8);
        set(3, 3, 0);
        assert_eq!(retype_px(&a, &b, w, h, [1, 1, 2, 2]), 1);
        assert_eq!(retype_px(&a, &a, w, h, [0, 0, 3, 3]), 0);
    }

    #[test]
    fn the_rewritten_run_leaves_touching_words_alone() {
        let look = |bold| RunLook {
            pdf_font: "F".into(),
            own: None,
            family: "Arial".into(),
            bold,
            italic: false,
            size: 10.0,
            color: [0.0; 3],
            paint: None,
            rise: 0.0,
            h_scale: 1.0,
            file: None,
        };
        let text = "plain words here bold tail";
        let pieces = vec![
            Piece { start: 0, text: "plain words here ".into(), look: look(false) },
            Piece { start: 17, text: "bold".into(), look: look(true) },
            Piece { start: 21, text: " tail".into(), look: look(false) },
        ];
        let (k, a, b) = rewrite_run(text, &pieces).unwrap();
        assert_eq!((k, &text[a..b]), (0, "plain words here"));
        // After another look's space, the piece's first word is left out.
        let text = "x plain words here";
        let pieces = vec![
            Piece { start: 0, text: "x".into(), look: look(true) },
            Piece { start: 1, text: " ".into(), look: look(true) },
            Piece { start: 2, text: "plain words here".into(), look: look(false) },
        ];
        let (k, a, b) = rewrite_run(text, &pieces).unwrap();
        assert_eq!((k, &text[a..b]), (2, "words here"));
        // "Bold" glued to the word before it: that word is left out.
        let text = "plain wordsbold tail";
        let pieces = vec![
            Piece { start: 0, text: "plain words".into(), look: look(false) },
            Piece { start: 11, text: "bold".into(), look: look(true) },
            Piece { start: 15, text: " tail".into(), look: look(false) },
        ];
        let (k, a, b) = rewrite_run(text, &pieces).unwrap();
        assert_eq!((k, &text[a..b]), (0, "plain"));
        assert_eq!(reversed_words("ab cd"), "ba dc");
    }

    #[test]
    fn a_glyph_of_a_font_with_no_name_keeps_no_family_but_its_size() {
        let look = |pdf_font: &str, family: &str| RunLook {
            pdf_font: pdf_font.into(),
            own: None,
            family: family.into(),
            bold: false,
            italic: false,
            size: 10.0,
            color: [0.0; 3],
            paint: None,
            rise: 0.0,
            h_scale: 1.0,
            file: None,
        };
        assert_eq!(same_look(&look("", "Times New Roman"), &look("EditsE+Arial", "Arial")), None);
        assert!(same_look(&look("TimesNewRomanPSMT", "Times New Roman"), &look("EditsE+Arial", "Arial")).is_some());
        let mut small = look("", "Arial");
        small.size = 8.0;
        assert!(same_look(&look("", "Times New Roman"), &small).is_some(), "size is compared");
        let mut bold = look("", "Arial");
        bold.bold = true;
        assert!(same_look(&look("", "Arial"), &bold).is_some(), "bold is compared");
        let mut named = look("F", "Arial");
        named.size = 10.3;
        assert!(same_look(&look("F", "Arial"), &named).is_some());
    }

    #[test]
    fn align_follows_the_common_subsequence() {
        let a: Vec<char> = "abXcd".chars().collect();
        let b: Vec<char> = "abcYd".chars().collect();
        assert_eq!(align(&a, &b), vec![Some(0), Some(1), None, Some(2), Some(4)]);
    }
}
