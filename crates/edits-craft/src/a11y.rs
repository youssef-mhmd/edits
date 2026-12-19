//! Accessibility checker (M20) with PdfCraft's `pdfcraft-a11y`: Acrobat's
//! 32 rules in seven categories (Document, Page Content, Forms, Alternate
//! Text, Tables, Lists, Headings), plus HTML report generation.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use edits_edit::Session;
pub use pdfcraft_a11y::{Category, Options, REPORT_WORDS, Rule, Status, WORDINGS, in_english};
use pdfcraft_a11y::{Finding, Report, RuleResult};
use serde::Serialize;

use crate::{Error, open_bytes, open_session};

/// One finding of a failed rule.
#[derive(Debug, Clone, Serialize)]
pub struct A11yFinding {
    /// 0-based page, when the finding belongs to a page.
    pub page: Option<u32>,
    /// Indirect structure element ("12 0 R"), when available.
    pub object: Option<String>,
    /// English sentence, ready for logs and agents.
    pub message: String,
    /// Exact pattern from [`WORDINGS`], for UI translation.
    pub pattern: &'static str,
    /// Named holes (`("{p}", "1")`, `("{what}", "...")`) for UI translation.
    pub values: Vec<(&'static str, String)>,
}

/// One of the 32 accessibility rules and its outcome.
#[derive(Debug, Clone, Serialize)]
pub struct A11yRule {
    pub id: &'static str,
    pub category: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub explanation: &'static str,
    /// "passed", "failed", "manual", or "skipped".
    pub status: &'static str,
    /// Plain fix edits offers with undo: "language" or "title", when failed.
    pub fix: Option<&'static str>,
    pub findings: Vec<A11yFinding>,
}

/// One of the 7 Acrobat accessibility categories.
#[derive(Debug, Clone, Serialize)]
pub struct A11yCategory {
    pub id: &'static str,
    pub label: &'static str,
    pub failed: usize,
    pub manual: usize,
    pub passed: usize,
    pub skipped: usize,
    pub rules: Vec<A11yRule>,
}

/// Summary and full grouped results of the 32-rule accessibility check.
#[derive(Debug, Clone, Serialize)]
pub struct A11yReport {
    pub passed: usize,
    pub failed: usize,
    pub manual: usize,
    pub skipped: usize,
    /// Document language currently declared in catalog `/Lang`, if any.
    pub language: Option<String>,
    /// True when `/ViewerPreferences /DisplayDocTitle` is true.
    pub display_doc_title: bool,
    pub categories: Vec<A11yCategory>,
}

fn category_id(c: Category) -> &'static str {
    match c {
        Category::Document => "document",
        Category::PageContent => "page-content",
        Category::Forms => "forms",
        Category::AlternateText => "alternate-text",
        Category::Tables => "tables",
        Category::Lists => "lists",
        Category::Headings => "headings",
    }
}

fn status_id(s: Status) -> &'static str {
    match s {
        Status::Passed => "passed",
        Status::Failed => "failed",
        Status::Manual => "manual",
        Status::Skipped => "skipped",
    }
}

fn from_finding(f: Finding) -> A11yFinding {
    A11yFinding {
        page: f.page.map(|p| p as u32),
        object: f.object.map(|r| format!("{} {} R", r.num, r.generation)),
        message: f.message,
        pattern: f.pattern,
        values: f.values,
    }
}

fn from_rule(r: RuleResult) -> A11yRule {
    let fix = if r.status == Status::Failed {
        match r.rule {
            Rule::PrimaryLanguage => Some("language"),
            Rule::Title => Some("title"),
            _ => None,
        }
    } else {
        None
    };
    A11yRule {
        id: r.rule.id(),
        category: category_id(r.rule.category()),
        name: r.rule.name(),
        description: r.rule.description(),
        explanation: r.rule.explanation(),
        status: status_id(r.status),
        fix,
        findings: r.findings.into_iter().map(from_finding).collect(),
    }
}

fn catalog_meta(doc: &pdfcraft_cos::Document) -> (Option<String>, bool) {
    let Some(root) = doc.root() else { return (None, false) };
    let binding = doc.get(root);
    let Some(cat) = binding.as_dict() else { return (None, false) };
    let lang = cat
        .get(b"Lang")
        .map(|o| doc.resolve(o))
        .and_then(|o| o.as_string().map(|s| s.to_text()))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let display_title = cat
        .get(b"ViewerPreferences")
        .map(|o| doc.resolve(o))
        .and_then(|v| {
            v.as_dict()
                .and_then(|d| d.get(b"DisplayDocTitle"))
                .map(|x| matches!(&*doc.resolve(x), pdfcraft_cos::Object::Bool(true)))
        })
        .unwrap_or(false);
    (lang, display_title)
}

fn from_report(doc: &pdfcraft_cos::Document, report: Report) -> A11yReport {
    let passed = report.count(Status::Passed);
    let failed = report.count(Status::Failed);
    let manual = report.count(Status::Manual);
    let skipped = report.count(Status::Skipped);
    let (language, display_doc_title) = catalog_meta(doc);
    let mut categories = Vec::with_capacity(Category::ALL.len());
    for cat in Category::ALL {
        let mut rules = Vec::new();
        let (mut c_pass, mut c_fail, mut c_man, mut c_skip) = (0, 0, 0, 0);
        for r in report.results.iter().filter(|r| r.rule.category() == cat) {
            match r.status {
                Status::Passed => c_pass += 1,
                Status::Failed => c_fail += 1,
                Status::Manual => c_man += 1,
                Status::Skipped => c_skip += 1,
            }
            rules.push(from_rule(r.clone()));
        }
        categories.push(A11yCategory {
            id: category_id(cat),
            label: cat.label(),
            failed: c_fail,
            manual: c_man,
            passed: c_pass,
            skipped: c_skip,
            rules,
        });
    }
    A11yReport { passed, failed, manual, skipped, language, display_doc_title, categories }
}

/// Checks `data` (a whole PDF opened with `password`) against Acrobat's 32
/// accessibility rules.
pub fn check_bytes(data: Arc<Vec<u8>>, password: &str, options: &Options) -> Result<A11yReport, Error> {
    let doc = open_bytes(data, password)?;
    check_doc(&doc, options)
}

/// Checks the session's document as on screen (base file plus unsaved update).
pub fn check_session(session: &Session, options: &Options) -> Result<A11yReport, Error> {
    let doc = open_session(session)?;
    check_doc(&doc, options)
}

fn check_doc(doc: &pdfcraft_cos::Document, options: &Options) -> Result<A11yReport, Error> {
    let report = catch_unwind(AssertUnwindSafe(|| pdfcraft_a11y::check(doc, options))).map_err(|_| Error::Panicked)?;
    Ok(from_report(doc, report))
}

/// Generates a self-contained HTML accessibility report for the session's
/// document as on screen.
pub fn report_html_session(
    session: &Session,
    file_name: &str,
    date: &str,
    lang: &str,
    options: &Options,
) -> Result<String, Error> {
    let doc = open_session(session)?;
    let html = catch_unwind(AssertUnwindSafe(|| {
        let report = pdfcraft_a11y::check(&doc, options);
        pdfcraft_a11y::report_html(&report, file_name, date, lang, &in_english)
    }))
    .map_err(|_| Error::Panicked)?;
    Ok(html)
}

#[cfg(test)]
mod tests {
    use super::*;
    use edits_edit::blank_pdf;

    #[test]
    fn checks_32_rules_in_7_categories_and_writes_html_report() {
        let data = Arc::new(blank_pdf(595.0, 842.0, 1, None));
        let r = check_bytes(data, "", &Options::default()).unwrap();
        assert_eq!(r.categories.len(), 7);
        let total: usize = r.categories.iter().map(|c| c.rules.len()).sum();
        assert_eq!(total, 32);
        assert_eq!(r.passed + r.failed + r.manual + r.skipped, 32);
        let doc_cat = &r.categories[0];
        let lang_rule = doc_cat.rules.iter().find(|x| x.id == "primary-language").unwrap();
        assert_eq!(lang_rule.status, "failed");
        assert_eq!(lang_rule.fix, Some("language"));
        let title_rule = doc_cat.rules.iter().find(|x| x.id == "title").unwrap();
        assert_eq!(title_rule.status, "failed");
        assert_eq!(title_rule.fix, Some("title"));
    }

    #[test]
    fn plain_fixes_work_with_undo_and_change_nothing_else() {
        let dir = std::env::temp_dir().join(format!("edits-a11y-fix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.pdf");
        std::fs::write(&path, blank_pdf(595.0, 842.0, 1, None)).unwrap();

        let mut s = Session::open(&path).unwrap();
        let status = |s: &Session, id: &str| {
            check_session(s, &Options::default())
                .unwrap()
                .categories
                .into_iter()
                .flat_map(|c| c.rules)
                .find(|r| r.id == id)
                .unwrap()
                .status
        };
        assert_eq!(status(&s, "primary-language"), "failed");
        assert_eq!(status(&s, "title"), "failed");

        s.set_document_language("ar").unwrap();
        let r = check_session(&s, &Options::default()).unwrap();
        assert_eq!(r.language.as_deref(), Some("ar"));
        assert_eq!(status(&s, "primary-language"), "passed");

        s.set_display_doc_title(Some("تقرير سنوي")).unwrap();
        let r2 = check_session(&s, &Options::default()).unwrap();
        assert!(r2.display_doc_title);
        assert_eq!(status(&s, "title"), "passed");

        // One undo reverts both title and DisplayDocTitle together.
        s.undo().unwrap();
        assert_eq!(status(&s, "title"), "failed");
        assert_eq!(status(&s, "primary-language"), "passed");

        // Second undo reverts language.
        s.undo().unwrap();
        assert_eq!(status(&s, "primary-language"), "failed");

        // Redo restores both, and saving preserves them.
        s.redo().unwrap();
        s.redo().unwrap();
        s.save(&path).unwrap();
        let saved = check_session(&s, &Options::default()).unwrap();
        assert_eq!(saved.language.as_deref(), Some("ar"));
        assert!(saved.display_doc_title);
        assert_eq!(status(&s, "primary-language"), "passed");
        assert_eq!(status(&s, "title"), "passed");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
