//! Compare (M16): pairs of PDFs with known changes, and the check over them.
//!
//! Each pair is `NAME-old.pdf` and `NAME-new.pdf`, laid out by WordCraft
//! from plain text, with `NAME.json` giving the changes the comparison must
//! find (`inserted`, `deleted`, `replaced`; a pair without counts is timed
//! only).

use std::path::Path;
use std::time::{Duration, Instant};

use edits_core::{DocId, Engine, PageText};
use edits_docx::DocxDoc;
use serde_json::{Value, json};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// Paragraphs of the long pair: as many as give the M15 report its 89 pages.
const LONG_PARAS: usize = 1600;

fn long_line(i: usize) -> String {
    if i.is_multiple_of(2) {
        format!("{i}. The quick brown fox jumps over the lazy dog, again and again, until the line wraps once more.")
    } else {
        format!("{i}. نص عربي طويل يكرر هنا لاختبار التخطيط والتشكيل على صفحات كثيرة حتى يلتف السطر.")
    }
}

fn report_lines() -> Vec<String> {
    (0..30)
        .map(|i| match i % 3 {
            0 => format!("{i}. The committee reviewed the annual report before the meeting and agreed the plan."),
            1 => format!("{i}. راجعت اللجنة التقرير السنوي قبل الاجتماع ووافقت على الخطة."),
            _ => format!("{i}. Revenue rose by twelve percent while costs fell slightly over the year."),
        })
        .collect()
}

/// One pair: old and new text, and the expected counts (None: timed only).
struct Pair {
    name: &'static str,
    old: String,
    new: String,
    expect: Option<(usize, usize, usize)>,
}

fn pairs() -> Vec<Pair> {
    let en = "The committee reviewed the annual report before the meeting.";
    let ar = "راجعت اللجنة التقرير قبل الاجتماع";
    let paras: Vec<String> =
        (0..12).map(|i| format!("Paragraph {i} says something different about item {i}.")).collect();
    let mut para_new = paras.clone();
    para_new.remove(6);
    let long_old: Vec<String> = (0..LONG_PARAS).map(long_line).collect();
    let mut long_new = long_old.clone();
    // About page 60 of 89.
    long_new[1080] = long_new[1080].replace("lazy", "sleepy");
    let unrelated = |side: &str| -> String {
        (0..LONG_PARAS)
            .map(|i| format!("{side}{i} line {side} words {i} differ {side}{i}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    // The UI's pair: one word replaced on page 1, one inserted and one
    // paragraph removed further on.
    let cmp_old = report_lines();
    let mut cmp_new = cmp_old.clone();
    cmp_new[0] = cmp_new[0].replace("annual", "quarterly");
    cmp_new[13] = cmp_new[13].replace("التقرير السنوي", "التقرير السنوي الجديد");
    cmp_new.remove(26);
    vec![
        Pair { name: "en-word", old: en.into(), new: en.replace("annual", "quarterly"), expect: Some((0, 0, 1)) },
        Pair {
            name: "ar-insert",
            old: ar.into(),
            new: ar.replace("التقرير", "التقرير السنوي"),
            expect: Some((1, 0, 0)),
        },
        Pair { name: "para-deleted", old: paras.join("\n"), new: para_new.join("\n"), expect: Some((0, 1, 0)) },
        Pair { name: "identical", old: paras.join("\n"), new: paras.join("\n"), expect: Some((0, 0, 0)) },
        Pair { name: "long", old: long_old.join("\n"), new: long_new.join("\n"), expect: Some((0, 0, 1)) },
        Pair { name: "unrelated", old: unrelated("a"), new: unrelated("b"), expect: None },
        Pair { name: "cmp", old: cmp_old.join("\n"), new: cmp_new.join("\n"), expect: Some((1, 1, 1)) },
    ]
}

/// Writes the pairs into `out`.
pub fn fixtures(out: &Path) -> Res<bool> {
    std::fs::create_dir_all(out)?;
    for p in pairs() {
        std::fs::write(out.join(format!("{}-old.pdf", p.name)), DocxDoc::from_text(&p.old).to_pdf()?)?;
        std::fs::write(out.join(format!("{}-new.pdf", p.name)), DocxDoc::from_text(&p.new).to_pdf()?)?;
        let expect = match p.expect {
            Some((i, d, r)) => json!({"inserted": i, "deleted": d, "replaced": r}),
            None => json!({}),
        };
        std::fs::write(out.join(format!("{}.json", p.name)), serde_json::to_string_pretty(&expect)?)?;
        println!("{}", p.name);
    }
    Ok(true)
}

/// Longest a pair may take, read and diff together (the PRD's "unrelated
/// long documents" case: two 89-page files with nothing in common).
const MAX_PAIR: Duration = Duration::from_secs(10);

/// Every page of `doc` as `edits_compare` takes them.
fn pages(engine: &Engine, doc: DocId) -> Res<Vec<edits_compare::Page>> {
    let info = engine.info(doc)?;
    let mut out = Vec::with_capacity(info.pages.len());
    for (p, size) in info.pages.iter().enumerate() {
        let text = engine.page_text(doc, p as u32, 1).unwrap_or(PageText { text: String::new(), boxes: Vec::new() });
        out.push(edits_compare::Page { text, width: size.w, height: size.h });
    }
    Ok(out)
}

/// Compares each pair in `dir` and checks its counts against its `.json`.
pub fn check(dir: &Path) -> Res<bool> {
    let engine = Engine::start()?;
    let mut names: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok()?.file_name().into_string().ok()?.strip_suffix(".json").map(String::from))
        .collect();
    names.sort();
    if names.is_empty() {
        return Err(format!("no pairs in {}: run edits-bench compare-fixtures", dir.display()).into());
    }
    let mut ok = true;
    println!("{:<14} {:>6} {:>7} {:>9} {:>8}  counts (ins del rep)", "pair", "pages", "words", "read ms", "diff ms");
    for name in names {
        let expect: Value = serde_json::from_str(&std::fs::read_to_string(dir.join(format!("{name}.json")))?)?;
        let t0 = Instant::now();
        let old = engine.open(dir.join(format!("{name}-old.pdf")), None)?.doc;
        let new = engine.open(dir.join(format!("{name}-new.pdf")), None)?.doc;
        let (po, pn) = (pages(&engine, old)?, pages(&engine, new)?);
        engine.close(old);
        engine.close(new);
        let read = t0.elapsed();
        let t1 = Instant::now();
        let r = edits_compare::compare_pages(&po, &pn);
        let diff = t1.elapsed();
        let got = (r.inserted, r.deleted, r.replaced);
        let want = match (expect["inserted"].as_u64(), expect["deleted"].as_u64(), expect["replaced"].as_u64()) {
            (Some(i), Some(d), Some(x)) => Some((i as usize, d as usize, x as usize)),
            _ => None,
        };
        let fast = read + diff <= MAX_PAIR;
        let pass = fast && want.is_none_or(|w| w == got);
        ok &= pass;
        let verdict = match (pass, want) {
            (true, _) => "ok".to_string(),
            (false, Some(w)) if w != got => format!("FAIL want {} {} {}", w.0, w.1, w.2),
            _ => format!("FAIL over {} s", MAX_PAIR.as_secs()),
        };
        println!(
            "{:<14} {:>6} {:>7} {:>9.0} {:>8.1}  {} {} {}  {verdict}",
            name,
            format!("{}/{}", po.len(), pn.len()),
            r.old_words.max(r.new_words),
            read.as_secs_f64() * 1000.0,
            diff.as_secs_f64() * 1000.0,
            got.0,
            got.1,
            got.2
        );
    }
    println!("compare-check: {}", if ok { "ok" } else { "FAILED" });
    Ok(ok)
}
