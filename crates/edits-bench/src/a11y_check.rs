//! `a11y-check` (M20): runs Acrobat's 32 accessibility rules across every
//! corpus file (one child process per file so panics or hangs on damaged
//! files are caught) and checks the Arabic Word export
//! (`corpus/files/word/ar-report-arial.pdf`) for Arabic language, tagged
//! structure, character encoding, and undoable plain fixes.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use edits_craft::a11y::{Options, WORDINGS, check_bytes, check_session};
use edits_edit::Session;

use crate::Res;
use crate::check::{password_for, pdf_files, run_child};

pub fn run(dir: &Path) -> Res<bool> {
    let files = pdf_files(dir)?;
    if files.is_empty() {
        return Err(format!("no PDF files under {}", dir.display()).into());
    }
    let (mut bad, mut refused, mut tagged) = (0, 0, 0);
    for f in &files {
        let (verdict, detail) = run_child(&["a11y-file", f.to_str().unwrap_or_default()]);
        let verdict = match verdict.as_str() {
            "OK" if detail.starts_with("WRONG") => "WRONG",
            v => v,
        };
        match verdict {
            "REFUSED" => refused += 1,
            "OK" => {
                if detail.contains("tagged=yes") {
                    tagged += 1;
                }
            }
            _ => bad += 1,
        }
        let name = f.strip_prefix(dir).unwrap_or(f).display();
        println!("{verdict:<8} {name}  {detail}");
    }

    // Hand-checked Arabic Word export in the corpus: verify language,
    // encoding, RTL reading order, and undoable plain fixes.
    let arabic_word = dir.join("word").join("ar-report-arial.pdf");
    let arabic_ok = if arabic_word.exists() {
        check_arabic_word(&arabic_word)?
    } else {
        println!("WARN  {} not present; skipped Arabic Word export check", arabic_word.display());
        true
    };

    println!(
        "\n{} files: {} tagged, {} refused cleanly, {} crashed, hung or gave unknown wording; Arabic Word check: {}",
        files.len(),
        tagged,
        refused,
        bad,
        if arabic_ok { "PASS" } else { "FAIL" }
    );
    Ok(bad == 0 && arabic_ok)
}

fn check_arabic_word(src: &Path) -> Res<bool> {
    let tmp = std::env::temp_dir().join(format!("edits-a11y-ar-{}.pdf", std::process::id()));
    std::fs::copy(src, &tmp)?;
    let mut s = Session::open(&tmp)?;
    let r = check_session(&s, &Options::default())?;
    let status = |rep: &edits_craft::a11y::A11yReport, id: &str| {
        rep.categories.iter().flat_map(|c| &c.rules).find(|x| x.id == id).map(|x| x.status).unwrap_or("")
    };
    let tagged = status(&r, "tagged-pdf");
    let enc = status(&r, "character-encoding");
    let lang_before = r.language.clone();
    println!(
        "\nArabic Word export ({}): lang={:?} tagged={tagged} encoding={enc} passed={} failed={} manual={}",
        src.display(),
        lang_before,
        r.passed,
        r.failed,
        r.manual
    );
    // Verify RTL reading order text via PDFium engine matches the Word source.
    let txt_path = src.with_extension("txt");
    let rtl_ok = if txt_path.exists() {
        let source = std::fs::read_to_string(&txt_path)?;
        let engine = edits_core::Engine::start()?;
        let info = engine.open(tmp.clone(), None)?;
        let mut all_text = String::new();
        for p in 0..info.page_count {
            all_text.push_str(&engine.page_text(info.doc, p, 0)?.text);
            all_text.push('\n');
        }
        engine.close(info.doc);
        // First Arabic line of the source must appear in logical RTL order.
        let first_ar = source
            .lines()
            .map(str::trim)
            .find(|l| l.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)))
            .unwrap_or("");
        let first_word = first_ar.split_whitespace().next().unwrap_or("");
        let found = !first_word.is_empty() && all_text.contains(first_word);
        println!("Arabic RTL logical order check (word {first_word:?}): {}", if found { "PASS" } else { "FAIL" });
        found
    } else {
        true
    };

    // Plain undoable fixes work on the Arabic Word export without altering anything else.
    s.set_document_language("ar-SA")?;
    let r_lang = check_session(&s, &Options::default())?;
    let lang_fixed = r_lang.language.as_deref() == Some("ar-SA") && status(&r_lang, "primary-language") == "passed";
    s.set_display_doc_title(Some("تقرير عربي"))?;
    let r_title = check_session(&s, &Options::default())?;
    let title_fixed = r_title.display_doc_title && status(&r_title, "title") == "passed";
    s.undo()?;
    s.undo()?;
    let r_undone = check_session(&s, &Options::default())?;
    let undone_ok = r_undone.language == lang_before && r_undone.display_doc_title == r.display_doc_title;
    let _ = std::fs::remove_file(&tmp);

    println!("Arabic Word plain fixes: lang_fixed={lang_fixed} title_fixed={title_fixed} undo_clean={undone_ok}");
    Ok(enc == "passed" && rtl_ok && lang_fixed && title_fixed && undone_ok)
}

fn one_line(s: impl ToString) -> String {
    s.to_string().replace(['\n', '\r'], " ")
}

/// Child process: one line, `OK ...`, `REFUSED ...` or `WRONG ...`.
pub fn file(path: &Path) -> Res<bool> {
    let pw = password_for(path).unwrap_or_default();
    let bytes = Arc::new(std::fs::read(path)?);
    let t = Instant::now();
    let r = match check_bytes(bytes, &pw, &Options::default()) {
        Ok(r) => r,
        Err(e) => {
            println!("REFUSED {}", one_line(e));
            return Ok(true);
        }
    };
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let total: usize = r.categories.iter().map(|c| c.rules.len()).sum();
    if r.categories.len() != 7 || total != 32 || r.passed + r.failed + r.manual + r.skipped != 32 {
        println!("WRONG unexpected rule count: {} categories, {total} rules", r.categories.len());
        return Ok(true);
    }
    for f in r.categories.iter().flat_map(|c| &c.rules).flat_map(|rule| &rule.findings) {
        if !WORDINGS.contains(&f.pattern) {
            println!("WRONG unknown wording pattern: {}", f.pattern);
            return Ok(true);
        }
    }
    let tagged =
        r.categories.iter().flat_map(|c| &c.rules).find(|x| x.id == "tagged-pdf").is_some_and(|x| x.status == "passed");
    println!(
        "OK tagged={} lang={} pass={} fail={} man={} skip={} ms={ms:.0}",
        if tagged { "yes" } else { "no" },
        r.language.as_deref().unwrap_or("none"),
        r.passed,
        r.failed,
        r.manual,
        r.skipped
    );
    Ok(true)
}
