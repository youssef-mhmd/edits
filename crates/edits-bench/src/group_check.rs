//! `edits-bench group-check [DIR]`: paragraph grouping against hand-marked
//! pages (`tests/groups/*.json`, see its README), grouped with the form's
//! field boxes. A marked block is exact when one paragraph found on the
//! page has exactly its lines. Fails when a
//! folder of documents is under 97% exact, when all documents together are,
//! forms under their floor, or a found paragraph crosses a column or takes in
//! a heading (an over-join), or grouping a page of `fuzzed` panics.
//! `edits-bench group-mark FILE PAGE OUT` writes a page's
//! grouping as a starting point (OUT.json) and draws it (OUT.png).

use std::collections::BTreeMap;
use std::path::Path;

use edits_edit::content::layout::{Layout, layout_with};
use edits_edit::content::page_content;
use edits_edit::forms::field_boxes;
use edits_edit::pdf::{FileSource, PdfFile};
use serde::{Deserialize, Serialize};

use crate::Res;
use crate::harness::password_for;

/// Below this share of exact blocks in a folder of documents, the check fails.
const GOOD: f64 = 0.97;
/// Forms: grouping reads the fields' boxes, but titles, headers and table
/// heads drawn without them still miss; this floor catches regressions.
const FORMS_FLOOR: f64 = 0.94;

/// Below this share of exact blocks over all pages, the check fails.
const OVERALL: f64 = 0.97;

/// Every folder's exact and marked blocks meet its gate, so does the share
/// over all pages, and no paragraph is an over-join of either kind.
fn passes(
    folders: &BTreeMap<String, (usize, usize)>,
    overall: (usize, usize),
    crossing: usize,
    headings: usize,
) -> bool {
    folders.iter().all(|(folder, &(exact, total))| {
        let gate = if folder == "forms" { FORMS_FLOOR } else { GOOD };
        total == 0 || exact as f64 >= gate * total as f64
    }) && (overall.1 == 0 || overall.0 as f64 >= OVERALL * overall.1 as f64)
        && crossing == 0
        && headings == 0
}

/// A hand-marked page: its blocks, each a list of line texts (reading
/// order), first line first.
#[derive(Debug, Serialize, Deserialize)]
pub struct Golden {
    /// Under the corpus folder.
    pub file: String,
    /// From 0.
    pub page: u32,
    pub blocks: Vec<Vec<String>>,
}

/// A page's lines top to bottom, each with the paragraph it is in, and the
/// number of lines in each paragraph.
#[derive(Debug, Default)]
pub struct Found {
    pub lines: Vec<FoundLine>,
    pub sizes: Vec<usize>,
}

/// One line of the page: its text, paragraph, extent along the baseline
/// (unmirrored), size and font.
#[derive(Debug, Clone, Default)]
pub struct FoundLine {
    pub text: String,
    pub para: usize,
    pub start: f32,
    pub end: f32,
    pub size: f32,
    pub font: String,
}

/// Exact blocks, marked blocks, and found paragraphs that join blocks
/// across a column or take in a heading.
#[derive(Debug, PartialEq, Default)]
pub struct Score {
    pub exact: usize,
    pub total: usize,
    pub crossing: usize,
    pub headings: usize,
}

/// A marked line not on the page: the file or the reader changed.
#[derive(Debug, PartialEq)]
pub struct Stale(pub String);

fn found_of(lay: &Layout) -> Found {
    let mut owner = vec![usize::MAX; lay.lines.len()];
    let mut sizes = Vec::with_capacity(lay.paragraphs.len());
    for (k, p) in lay.paragraphs.iter().enumerate() {
        for &i in &p.lines {
            owner[i] = k;
        }
        sizes.push(p.lines.len());
    }
    let mut order: Vec<usize> = (0..lay.lines.len()).filter(|&i| owner[i] != usize::MAX).collect();
    order.sort_by(|&a, &b| {
        let (la, lb) = (&lay.lines[a], &lay.lines[b]);
        lb.baseline.total_cmp(&la.baseline).then(la.start.total_cmp(&lb.start))
    });
    let lines = order
        .into_iter()
        .map(|i| {
            let l = &lay.lines[i];
            FoundLine {
                text: l.logical.trim().to_string(),
                para: owner[i],
                start: l.start,
                end: l.end,
                size: l.size,
                font: l.font.clone(),
            }
        })
        .collect();
    Found { lines, sizes }
}

/// Exact blocks and marked blocks, and the over-joins. Each marked line
/// takes the first unused line of the same text, top to bottom.
pub fn score(found: &Found, golden: &Golden) -> Result<Score, Stale> {
    let mut used = vec![false; found.lines.len()];
    let mut exact = 0;
    // Per found paragraph: (block, line index) of each marked line in it.
    let mut joined: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
    for (b, block) in golden.blocks.iter().enumerate() {
        let mut paras = Vec::with_capacity(block.len());
        for line in block {
            let want = line.trim();
            let at = (0..found.lines.len())
                .find(|&i| !used[i] && found.lines[i].text == want)
                .ok_or_else(|| Stale(want.to_string()))?;
            used[at] = true;
            paras.push(found.lines[at].para);
            joined.entry(found.lines[at].para).or_default().push((b, at));
        }
        if let Some(&p) = paras.first()
            && paras.iter().all(|&q| q == p)
            && found.sizes[p] == block.len()
        {
            exact += 1;
        }
    }
    let (mut crossing, mut headings) = (0, 0);
    for members in joined.values() {
        let mut blocks: Vec<usize> = members.iter().map(|m| m.0).collect();
        blocks.sort_unstable();
        blocks.dedup();
        if blocks.len() < 2 {
            continue;
        }
        let line = |m: &(usize, usize)| &found.lines[m.1];
        let crosses = members.iter().any(|a| {
            members.iter().any(|b| a.0 != b.0 && (line(a).end <= line(b).start || line(b).end <= line(a).start))
        });
        let heading = blocks.iter().any(|&blk| {
            let own: Vec<_> = members.iter().filter(|m| m.0 == blk).collect();
            if own.len() != 1 {
                return false;
            }
            let me = line(own[0]);
            let others: Vec<_> = members.iter().filter(|m| m.0 != blk).map(line).collect();
            let mut sizes: Vec<f32> = others.iter().map(|l| l.size).collect();
            sizes.sort_by(f32::total_cmp);
            let n = sizes.len();
            let median = if n % 2 == 1 { sizes[n / 2] } else { (sizes[n / 2 - 1] + sizes[n / 2]) / 2.0 };
            let bigger = me.size >= 1.1 * median;
            let fonts = others.iter().filter(|l| !l.font.is_empty());
            let other_font =
                !me.font.is_empty() && fonts.clone().next().is_some() && fonts.clone().all(|l| l.font != me.font);
            bigger || other_font
        });
        crossing += usize::from(crosses);
        headings += usize::from(heading);
    }
    Ok(Score { exact, total: golden.blocks.len(), crossing, headings })
}

fn page_layout(corpus: &Path, file: &str, page: u32) -> Res<Layout> {
    let path = corpus.join(file);
    let pw = password_for(&path).unwrap_or_default();
    let f = PdfFile::open_with_password(FileSource::open(&path)?, pw.as_bytes()).map_err(|e| e.to_string())?;
    let c = page_content(&f, page).map_err(|e| e.to_string())?;
    Ok(layout_with(&c, &field_boxes(&f, page)))
}

/// Groups every page of the damaged files in `corpus`/fuzzed with their
/// field boxes: pages read and whether any panicked.
fn fuzzed(corpus: &Path) -> Res<(usize, bool)> {
    let dir = corpus.join("fuzzed");
    let mut files: Vec<_> = match std::fs::read_dir(&dir) {
        Ok(d) => {
            d.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "pdf")).collect()
        }
        Err(_) => return Ok((0, false)),
    };
    files.sort();
    let (mut pages, mut panicked) = (0, false);
    for path in files {
        let res = std::panic::catch_unwind(|| {
            let Ok(src) = FileSource::open(&path) else { return 0 };
            let Ok(f) = PdfFile::open(src) else { return 0 };
            let n = f.pages().map(|p| p.len() as u32).unwrap_or(0);
            let mut read = 0;
            for p in 0..n {
                if let Ok(c) = page_content(&f, p) {
                    let _ = layout_with(&c, &field_boxes(&f, p));
                    read += 1;
                }
            }
            read
        });
        match res {
            Ok(n) => pages += n,
            Err(_) => {
                println!("fuzzed: {} panicked", path.display());
                panicked = true;
            }
        }
    }
    Ok((pages, panicked))
}

/// Scores every marked page in `tests/groups` against the corpus in `corpus`.
pub fn run(corpus: &Path) -> Res<bool> {
    let mut files: Vec<_> = std::fs::read_dir("tests/groups")?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let (mut exact, mut total, mut stale) = (0, 0, 0);
    let (mut crossing, mut headings) = (0, 0);
    let mut folders: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for p in files {
        let golden: Golden = serde_json::from_str(&std::fs::read_to_string(&p)?)?;
        let lay = match page_layout(corpus, &golden.file, golden.page) {
            Ok(l) => l,
            Err(e) => {
                println!("{} {}: cannot read ({e})", golden.file, golden.page + 1);
                stale += 1;
                continue;
            }
        };
        match score(&found_of(&lay), &golden) {
            Ok(Score { exact: e, total: t, crossing: c, headings: h }) => {
                let over = if c + h > 0 { format!(" over-joins: {c} cross, {h} heading") } else { String::new() };
                println!("{} {}: {e}/{t}{over}", golden.file, golden.page + 1);
                exact += e;
                total += t;
                crossing += c;
                headings += h;
                let f = folders.entry(golden.file.split('/').next().unwrap_or("").to_string()).or_default();
                f.0 += e;
                f.1 += t;
            }
            Err(Stale(line)) => {
                println!("{} {}: STALE, no line {line:?}", golden.file, golden.page + 1);
                stale += 1;
            }
        }
    }
    for (folder, (e, t)) in &folders {
        let gate = if folder == "forms" { FORMS_FLOOR } else { GOOD };
        println!("  {folder}: {e}/{t} ({:.1}%, gate {:.0}%)", 100.0 * *e as f64 / (*t).max(1) as f64, gate * 100.0);
    }
    let share = if total == 0 { 0.0 } else { exact as f64 / total as f64 };
    println!("blocks exact: {exact}/{total} ({:.1}%), stale pages: {stale}", share * 100.0);
    println!("overall: {exact}/{total} ({:.1}%, gate {:.0}%)", share * 100.0, OVERALL * 100.0);
    println!("over-joins: {crossing} cross a column, {headings} take in a heading");
    let (pages, panicked) = fuzzed(corpus)?;
    if panicked {
        println!("fuzzed: {pages} pages, a panic");
    } else {
        println!("fuzzed: {pages} pages, no panic");
    }
    Ok(passes(&folders, (exact, total), crossing, headings) && stale == 0 && !panicked)
}

/// Writes page `page` (from 0) of `file`'s grouping as `out`.json, in the
/// marked format with `file` as given, and draws it as `out`.png.
pub fn mark(corpus: &Path, file: &str, page: u32, out: &Path) -> Res<bool> {
    let lay = page_layout(corpus, file, page)?;
    let blocks = lay
        .paragraphs
        .iter()
        .map(|p| p.lines.iter().map(|&i| lay.lines[i].logical.trim().to_string()).collect())
        .collect();
    let golden = Golden { file: file.replace('\\', "/"), page, blocks };
    std::fs::write(out.with_extension("json"), serde_json::to_string_pretty(&golden)? + "\n")?;
    crate::content_check::dump(&corpus.join(file), page, Some(&out.with_extension("png")))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fl(text: &str, para: usize) -> FoundLine {
        FoundLine { text: text.into(), para, start: 72.0, end: 300.0, size: 10.0, font: String::new() }
    }

    fn marked(blocks: &[&[&str]]) -> Golden {
        Golden {
            file: "x.pdf".into(),
            page: 0,
            blocks: blocks.iter().map(|b| b.iter().map(|s| s.to_string()).collect()).collect(),
        }
    }

    #[test]
    fn golden_scoring_counts_exact_blocks() {
        // Found: "Title" alone; "a", "b", "c" as one paragraph.
        let found = Found { lines: vec![fl("Title", 0), fl("a", 1), fl("b", 1), fl("c", 1)], sizes: vec![1, 3] };
        // Marked: the title is right; "a b" and "c" should have been two.
        let golden = Golden {
            file: "x.pdf".into(),
            page: 0,
            blocks: vec![vec!["Title".into()], vec!["a".into(), "b".into()], vec!["c".into()]],
        };
        assert_eq!(score(&found, &golden), Ok(Score { exact: 1, total: 3, crossing: 0, headings: 0 }));
        let missing = Golden { file: "x.pdf".into(), page: 0, blocks: vec![vec!["gone".into()]] };
        assert_eq!(score(&found, &missing), Err(Stale("gone".into())));
    }

    #[test]
    fn a_block_across_columns_is_counted() {
        let mut a = fl("a", 0);
        (a.start, a.end) = (72.0, 250.0);
        let mut b = fl("b", 0);
        (b.start, b.end) = (300.0, 500.0);
        let found = Found { lines: vec![a, b], sizes: vec![2] };
        let s = score(&found, &marked(&[&["a"], &["b"]])).unwrap();
        assert_eq!((s.crossing, s.headings), (1, 0));
    }

    #[test]
    fn a_block_that_takes_in_a_heading_is_counted() {
        let mut h = fl("Results", 0);
        h.size = 14.0;
        let found = Found { lines: vec![h, fl("body one", 0), fl("body two", 0)], sizes: vec![3] };
        let s = score(&found, &marked(&[&["Results"], &["body one", "body two"]])).unwrap();
        assert_eq!(s.headings, 1);
        assert_eq!(s.crossing, 0);
    }

    #[test]
    fn the_overall_share_is_gated() {
        let scores: BTreeMap<String, (usize, usize)> =
            [("word".to_string(), (100, 100)), ("forms".to_string(), (94, 100))].into();
        assert!(!passes(&scores, (188, 200), 0, 0));
        assert!(passes(&scores, (194, 200), 0, 0));
        assert!(!passes(&scores, (194, 200), 1, 0));
        assert!(!passes(&scores, (194, 200), 0, 1));
    }

    #[test]
    fn each_folder_is_gated_on_its_own() {
        let scores = |v: &[(&str, usize, usize)]| v.iter().map(|&(k, e, t)| (k.to_string(), (e, t))).collect();
        assert!(passes(&scores(&[("word", 97, 100), ("forms", 94, 100)]), (194, 200), 0, 0));
        assert!(
            !passes(&scores(&[("word", 96, 100), ("forms", 100, 100)]), (194, 200), 0, 0),
            "a document folder under 97%"
        );
        assert!(
            !passes(&scores(&[("word", 100, 100), ("forms", 93, 100)]), (194, 200), 0, 0),
            "forms under their floor"
        );
    }
}
