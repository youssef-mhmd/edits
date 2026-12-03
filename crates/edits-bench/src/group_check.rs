//! `edits-bench group-check [DIR]`: paragraph grouping against hand-marked
//! pages (`tests/groups/*.json`, see its README). A marked block is exact
//! when one paragraph found on the page has exactly its lines. Fails when a
//! folder of documents is under 97% exact, or forms under their floor. `edits-bench group-mark FILE PAGE OUT` writes a page's
//! grouping as a starting point (OUT.json) and draws it (OUT.png).

use std::collections::BTreeMap;
use std::path::Path;

use edits_edit::content::layout::{Layout, layout};
use edits_edit::content::page_content;
use edits_edit::pdf::{FileSource, PdfFile};
use serde::{Deserialize, Serialize};

use crate::Res;
use crate::check::password_for;

/// Below this share of exact blocks in a folder of documents, the check fails.
const GOOD: f64 = 0.97;
/// Forms: labels and checkbox options without rules look like table rows
/// until fields are read; until then this floor only catches regressions.
const FORMS_FLOOR: f64 = 0.88;

/// Every folder's exact and marked blocks meet its gate.
fn passes(scores: &BTreeMap<String, (usize, usize)>) -> bool {
    scores.iter().all(|(folder, &(exact, total))| {
        let gate = if folder == "forms" { FORMS_FLOOR } else { GOOD };
        total == 0 || exact as f64 >= gate * total as f64
    })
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
    pub lines: Vec<(String, usize)>,
    pub sizes: Vec<usize>,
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
    Found { lines: order.into_iter().map(|i| (lay.lines[i].logical.trim().to_string(), owner[i])).collect(), sizes }
}

/// Exact blocks and marked blocks. Each marked line takes the first unused
/// line of the same text, top to bottom.
pub fn score(found: &Found, golden: &Golden) -> Result<(usize, usize), Stale> {
    let mut used = vec![false; found.lines.len()];
    let mut exact = 0;
    for block in &golden.blocks {
        let mut paras = Vec::with_capacity(block.len());
        for line in block {
            let want = line.trim();
            let at = (0..found.lines.len())
                .find(|&i| !used[i] && found.lines[i].0 == want)
                .ok_or_else(|| Stale(want.to_string()))?;
            used[at] = true;
            paras.push(found.lines[at].1);
        }
        if let Some(&p) = paras.first()
            && paras.iter().all(|&q| q == p)
            && found.sizes[p] == block.len()
        {
            exact += 1;
        }
    }
    Ok((exact, golden.blocks.len()))
}

fn page_layout(corpus: &Path, file: &str, page: u32) -> Res<Layout> {
    let path = corpus.join(file);
    let pw = password_for(&path).unwrap_or_default();
    let f = PdfFile::open_with_password(FileSource::open(&path)?, pw.as_bytes()).map_err(|e| e.to_string())?;
    let c = page_content(&f, page).map_err(|e| e.to_string())?;
    Ok(layout(&c))
}

/// Scores every marked page in `tests/groups` against the corpus in `corpus`.
pub fn run(corpus: &Path) -> Res<bool> {
    let mut files: Vec<_> = std::fs::read_dir("tests/groups")?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let (mut exact, mut total, mut stale) = (0, 0, 0);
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
            Ok((e, t)) => {
                println!("{} {}: {e}/{t}", golden.file, golden.page + 1);
                exact += e;
                total += t;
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
    Ok(passes(&folders) && stale == 0)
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

    #[test]
    fn golden_scoring_counts_exact_blocks() {
        // Found: "Title" alone; "a", "b", "c" as one paragraph.
        let found = Found {
            lines: vec![("Title".into(), 0), ("a".into(), 1), ("b".into(), 1), ("c".into(), 1)],
            sizes: vec![1, 3],
        };
        // Marked: the title is right; "a b" and "c" should have been two.
        let golden = Golden {
            file: "x.pdf".into(),
            page: 0,
            blocks: vec![vec!["Title".into()], vec!["a".into(), "b".into()], vec!["c".into()]],
        };
        assert_eq!(score(&found, &golden), Ok((1, 3)));
        let missing = Golden { file: "x.pdf".into(), page: 0, blocks: vec![vec!["gone".into()]] };
        assert_eq!(score(&found, &missing), Err(Stale("gone".into())));
    }

    #[test]
    fn each_folder_is_gated_on_its_own() {
        let scores = |v: &[(&str, usize, usize)]| v.iter().map(|&(k, e, t)| (k.to_string(), (e, t))).collect();
        assert!(passes(&scores(&[("word", 97, 100), ("forms", 88, 100)])));
        assert!(!passes(&scores(&[("word", 96, 100), ("forms", 100, 100)])), "a document folder under 97%");
        assert!(!passes(&scores(&[("word", 100, 100), ("forms", 87, 100)])), "forms under their floor");
    }
}
