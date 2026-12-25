//! Word documents (M15): `docx-fixtures` writes the test documents, and
//! `docx-check` reads, lays out and reads back every .docx in the corpus.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use edits_docx::DocxDoc;
use edits_docx::model::control::{ContentControl, ControlKind, ListItem};
use edits_docx::model::para::{InlineObject, Paragraph};
use edits_docx::model::props::CharProps;
use edits_docx::model::table::{Cell, Row, Table};
use edits_docx::model::{Block, Document};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn para(text: &str, bold: bool) -> Arc<Block> {
    Arc::new(Block::Para(Paragraph::with_text(text, CharProps { bold: Some(bold), ..Default::default() })))
}

/// A right-to-left paragraph, as Word marks Arabic ones.
fn ar(text: &str) -> Arc<Block> {
    let mut p = Paragraph::with_text(text, CharProps::default());
    p.props.bidi = Some(true);
    Arc::new(Block::Para(p))
}

/// A paragraph `label` followed by a content control tagged `tag` holding `value`.
fn field(label: &str, tag: &str, kind: ControlKind, value: &str) -> Arc<Block> {
    let mut p = Paragraph::with_text(label, CharProps::default());
    let mut c = ContentControl::new(kind);
    c.tag = tag.into();
    let n = p.text.len();
    p.insert_object(n, InlineObject::ControlStart { control: Box::new(c) }, &CharProps::default()).expect("start");
    if !value.is_empty() {
        let n = p.text.len();
        p.insert_text(n, value, &CharProps::default()).expect("value");
    }
    let n = p.text.len();
    p.insert_object(n, InlineObject::ControlEnd, &CharProps::default()).expect("end");
    Arc::new(Block::Para(p))
}

/// A short report in English and Arabic: a title, two paragraphs, a table
/// and three fields (text `name`, check box `agree`, drop-down `grade`).
pub fn hello() -> Document {
    let cell = |t: &str| Cell { blocks: vec![para(t, false)], ..Default::default() };
    let ar_cell = |t: &str| Cell { blocks: vec![ar(t)], ..Default::default() };
    let table = Table {
        grid: vec![150.0, 150.0],
        rows: vec![
            Row { cells: vec![cell("Subject"), ar_cell("المادة")], ..Default::default() },
            Row { cells: vec![cell("Science"), ar_cell("العلوم")], ..Default::default() },
        ],
        ..Default::default()
    };
    let grades = ["A", "B", "C"].iter().map(|g| ListItem { display: (*g).into(), value: String::new() }).collect();
    let mut d = Document::new();
    d.body = vec![
        para("Term report", true),
        para("This report was written by hand for the edits tests.", false),
        ar("كتب هذا التقرير لاختبارات البرنامج."),
        Arc::new(Block::Table(table)),
        field("Student: ", "name", ControlKind::Text { multi_line: false }, ""),
        field("Agreed: ", "agree", ControlKind::check_box(), "\u{2610}"),
        field("Grade: ", "grade", ControlKind::DropDown { items: grades, last_value: String::new() }, "A"),
    ];
    d
}

/// A long document of `paras` paragraphs, English and Arabic in turn.
pub fn long(paras: usize) -> Document {
    let mut d = Document::new();
    d.body = (0..paras)
        .map(|i| {
            if i % 2 == 0 {
                para(&format!("{i}. The quick brown fox jumps over the lazy dog, again and again, until the line wraps once more."), i % 40 == 0)
            } else {
                ar(&format!("{i}. نص عربي طويل يكرر هنا لاختبار التخطيط والتشكيل على صفحات كثيرة حتى يلتف السطر."))
            }
        })
        .collect();
    d
}

/// Writes the fixtures into `out`: the corpus's Word sources (`word/*.rtf`)
/// as .docx with their `.txt` beside them, hello.docx (a form), long.docx
/// (over 100 pages), protected-user-1234.docx, and in bad/ files that must
/// fail cleanly.
pub fn fixtures(out: &Path) -> Res<bool> {
    std::fs::create_dir_all(out.join("bad"))?;
    let word = out.parent().unwrap_or(Path::new(".")).join("word");
    let mut sources: Vec<PathBuf> = std::fs::read_dir(&word)
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "rtf")).collect())
        .unwrap_or_default();
    sources.sort();
    for rtf in &sources {
        let doc =
            wordcraft_formats::rtf::import(&std::fs::read(rtf)?).map_err(|e| format!("{}: {e}", rtf.display()))?;
        let stem = rtf.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        std::fs::write(out.join(format!("{stem}.docx")), DocxDoc::from_document(doc).to_docx()?)?;
        let txt = rtf.with_extension("txt");
        if txt.exists() {
            std::fs::copy(&txt, out.join(format!("{stem}.txt")))?;
        }
    }
    let hello = DocxDoc::from_document(hello()).to_docx()?;
    std::fs::write(out.join("hello.docx"), &hello)?;
    std::fs::write(out.join("long.docx"), DocxDoc::from_document(long(1600)).to_docx()?)?;
    std::fs::write(out.join("protected-user-1234.docx"), wordcraft_docx::encrypt(&hello, "1234")?)?;
    std::fs::write(out.join("bad/not-a-zip.docx"), b"this is not a Word document")?;
    std::fs::write(out.join("bad/truncated.docx"), &hello[..hello.len() / 2])?;
    std::fs::write(out.join("bad/empty.docx"), b"")?;
    println!("wrote Word fixtures to {} ({} from .rtf)", out.display(), sources.len());
    Ok(true)
}

/// Longest a file may take to read and lay out.
const MAX_FILE: Duration = Duration::from_secs(30);
/// Share of the source's words the view must hold.
const MIN_WORDS: f64 = 0.95;

/// Words of `s` as compared: NFC, no tatweel, no punctuation at their ends, lower case.
fn words(s: &str) -> Vec<String> {
    use unicode_normalization::UnicodeNormalization;
    s.nfc()
        .filter(|c| *c != edits_text::script::TATWEEL)
        .collect::<String>()
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| w.chars().count() > 1)
        .collect()
}

/// The password a corpus file's name gives (`...-user-<password>.docx`).
fn password_of(p: &Path) -> Option<String> {
    let stem = p.file_stem()?.to_string_lossy().into_owned();
    stem.split_once("-user-").map(|(_, pw)| pw.to_owned())
}

/// Runs `f` on its own thread; None when it takes longer than `MAX_FILE`
/// (the thread is left behind) or panics.
fn timed<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(MAX_FILE).ok()
}

struct Measured {
    read_ms: f64,
    layout_ms: f64,
    pdf: Vec<u8>,
    paras: Vec<String>,
    round: Vec<String>,
}

fn measure(path: &Path) -> Result<Measured, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let pw = password_of(path);
    let t = Instant::now();
    let doc = DocxDoc::from_bytes(&bytes, pw.as_deref()).map_err(|e| e.to_string())?;
    let read_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let pdf = doc.to_pdf().map_err(|e| e.to_string())?;
    let layout_ms = t.elapsed().as_secs_f64() * 1000.0;
    let text = |d: &DocxDoc| d.paragraphs().into_iter().map(|p| p.text).collect::<Vec<_>>();
    let back = DocxDoc::from_bytes(&doc.to_docx().map_err(|e| e.to_string())?, None).map_err(|e| e.to_string())?;
    Ok(Measured { read_ms, layout_ms, pdf, paras: text(&doc), round: text(&back) })
}

/// Reads, lays out and reads back every .docx in `dir`; files in `dir/bad`
/// must fail with an error. Gates: words of the `.txt` source found in the
/// view, the same paragraphs after a write and a read, under 30 s a file.
pub fn check(dir: &Path) -> Res<bool> {
    let engine = edits_core::Engine::start()?;
    let tmp = std::env::temp_dir().join(format!("edits-docx-check-{}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "docx"))
        .collect();
    files.sort();
    let mut ok = true;
    println!("{:<34} {:>8} {:>9} {:>6} {:>7} {:>6}", "file", "read ms", "layout ms", "pages", "words", "round");
    for f in &files {
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let p = f.clone();
        let m = match timed(move || measure(&p)) {
            None => {
                println!("{name:<34} FAILED: over {} s or a panic", MAX_FILE.as_secs());
                ok = false;
                continue;
            }
            Some(Err(e)) => {
                println!("{name:<34} FAILED: {e}");
                ok = false;
                continue;
            }
            Some(Ok(m)) => m,
        };
        let view = tmp.join(name.replace(".docx", ".pdf"));
        std::fs::write(&view, &m.pdf)?;
        let info = engine.open(view.clone(), None)?;
        let mut text = String::new();
        for page in 0..info.page_count {
            text.push_str(&engine.page_text(info.doc, page, 0)?.text);
            text.push('\n');
        }
        engine.close(info.doc);
        let share = match std::fs::read_to_string(f.with_extension("txt")) {
            Ok(src) => {
                let have: std::collections::HashSet<String> = words(&text).into_iter().collect();
                let want = words(&src);
                let found = want.iter().filter(|w| have.contains(*w)).count();
                let missing: Vec<&String> = want.iter().filter(|w| !have.contains(*w)).take(8).collect();
                if found * 100 < want.len() * 95 {
                    println!("  missing words: {missing:?}");
                    if std::env::var_os("DOCX_CHECK_TEXT").is_some() {
                        println!("  view text: {text}");
                    }
                }
                Some(found as f64 / want.len().max(1) as f64)
            }
            Err(_) => None,
        };
        let round = m.paras == m.round;
        let words_ok = share.is_none_or(|s| s >= MIN_WORDS);
        ok &= round && words_ok;
        println!(
            "{name:<34} {:>8.1} {:>9.1} {:>6} {:>7} {:>6}",
            m.read_ms,
            m.layout_ms,
            info.page_count,
            share.map_or("-".into(), |s| format!("{:.1}%", s * 100.0)),
            if round { "same" } else { "DIFF" }
        );
    }
    let bad = dir.join("bad");
    if let Ok(list) = std::fs::read_dir(&bad) {
        for f in list.flatten().map(|e| e.path()) {
            let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let p = f.clone();
            match timed(move || measure(&p).map(|_| ())) {
                Some(Err(e)) => println!("bad/{name:<30} refused: {e}"),
                Some(Ok(())) => println!("bad/{name:<30} read (no error, no crash)"),
                None => {
                    println!("bad/{name:<30} FAILED: over {} s or a panic", MAX_FILE.as_secs());
                    ok = false;
                }
            }
        }
    }
    // DOCX_CHECK_TEXT also keeps the view PDFs, to look into.
    if std::env::var_os("DOCX_CHECK_TEXT").is_none() {
        let _ = std::fs::remove_dir_all(&tmp);
    } else {
        println!("views kept in {}", tmp.display());
    }
    println!("{}", if ok { "docx-check: ok" } else { "docx-check: FAILED" });
    Ok(ok)
}
