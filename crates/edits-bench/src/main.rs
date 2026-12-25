//! edits-bench: benchmarks (PRD section 7), corpus generation and corpus checks.
//!
//! Run it with no arguments for the list of commands (`COMMANDS`).

mod a11y_check;
mod app;
mod audit_check;
mod check;
mod compare;
mod content_check;
mod core_bench;
mod corpus;
mod craft;
mod docx;
mod export_check;
mod forms_check;
mod group_check;
mod harness;
mod js_check;
mod measure_check;
mod ocr;
mod pdfa_check;
mod print_check;
mod protect;
mod redact;
mod scripts_check;
mod sign_check;
mod squeeze;
mod stats;
mod style_check;
mod targets;
mod text_type;
mod textcmp;
mod writer;
mod xfa_check;
mod xfdf_check;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use harness::CORPUS;

fn main() -> ExitCode {
    // `core` starts this executable again as a render worker.
    if edits_core::worker::serve_if_requested() {
        return ExitCode::SUCCESS;
    }
    // Started again to run a document's form scripts (M24).
    if edits_craft::script_worker::serve_if_requested() {
        return ExitCode::SUCCESS;
    }
    // Started again to lay out an XFA form (M25).
    if edits_craft::xfa_worker::serve_if_requested() {
        return ExitCode::SUCCESS;
    }
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // A corpus check's child process for one file.
    let result = match harness::serve_child(&args) {
        Some(r) => r,
        None => {
            let Some(cmd) = (!args.is_empty()).then(|| args.remove(0)) else {
                eprintln!("{}", usage());
                return ExitCode::from(2);
            };
            let Some(c) = COMMANDS.iter().find(|c| c.name == cmd) else {
                eprintln!("{}", usage());
                return ExitCode::from(2);
            };
            (c.run)(&mut args)
        }
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// A command: its name, its arguments, what it does, and how it runs.
struct Cmd {
    name: &'static str,
    args: &'static str,
    summary: &'static str,
    run: fn(&mut Vec<String>) -> Res<bool>,
}

const fn cmd(
    name: &'static str,
    args: &'static str,
    summary: &'static str,
    run: fn(&mut Vec<String>) -> Res<bool>,
) -> Cmd {
    Cmd { name, args, summary, run }
}

const COMMANDS: &[Cmd] = &[
    // Corpus.
    cmd("gen-corpus", "[--large] [DIR]", "write synthetic corpus files", |a| {
        let large = take_flag(a, "--large");
        corpus::generate(&dir_arg(a), large).map(|()| true)
    }),
    cmd("make-scan", "IN.pdf OUT.pdf", "image-only noisy \"scan\" of IN", |a| {
        let (i, o) = two(a, "make-scan needs INPUT.pdf OUTPUT.pdf")?;
        corpus::make_scan(Path::new(i), Path::new(o)).map(|()| true)
    }),
    cmd("fuzz-corpus", "SRC OUT [--per-file N]", "damaged copies of real files, for `check`", |a| {
        let per = take_opt(a, "--per-file").and_then(|n| n.parse().ok()).unwrap_or(4);
        let (i, o) = two(a, "fuzz-corpus needs SRC_DIR OUT_DIR")?;
        corpus::fuzz(Path::new(i), Path::new(o), per).map(|()| true)
    }),
    // Speed (PRD 7).
    cmd("core", "[--workers N] [--json OUT] FILE...", "engine benchmarks: open, first page, zoom, scroll", |a| {
        let json = take_opt(a, "--json");
        let workers = take_opt(a, "--workers").and_then(|w| w.parse().ok());
        core_bench::run(&paths(a), json.as_deref(), workers)
    }),
    cmd("app", "--exe EXE [--runs N] [--json OUT] FILE", "app benchmarks: cold start, open, scroll, zoom", |a| {
        let exe = take_opt(a, "--exe");
        let json = take_opt(a, "--json");
        let runs = take_opt(a, "--runs").and_then(|r| r.parse().ok()).unwrap_or(5);
        match (exe, a.first()) {
            (Some(exe), Some(file)) => app::run(Path::new(&exe), Path::new(file), runs, json.as_deref()),
            _ => Err("app needs --exe EXE and a FILE".into()),
        }
    }),
    cmd("startup", "--exe EXE [--runs N]", "cold start only", |a| {
        let exe = take_opt(a, "--exe").ok_or("startup needs --exe EXE")?;
        let runs = take_opt(a, "--runs").and_then(|r| r.parse().ok()).unwrap_or(10);
        app::startup(Path::new(&exe), runs)
    }),
    cmd("mem-previews", "FILE", "engine memory while rendering every page's preview", |a| {
        core_bench::mem_previews(Path::new(one(a, "mem-previews needs a FILE")?))
    }),
    cmd("search", "FILE QUERY", "search timing, cold and indexed", |a| {
        let (f, q) = two(a, "search needs FILE QUERY")?;
        core_bench::search(Path::new(f), q)
    }),
    cmd("save", "FILE", "incremental save timing, on a copy", |a| {
        core_bench::save(Path::new(one(a, "save needs a FILE")?))
    }),
    cmd(
        "text-type",
        "[DIR...]",
        "edit-to-snippet time while typing into paragraphs (p95 gates 50 ms typical, 100 ms largest)",
        |a| text_type::text_type(&paths(a)),
    ),
    // Looking at one file.
    cmd("text", "FILE [PAGE]", "a page's text as PDFium gives it (logical order check)", |a| {
        let f = one(a, "text needs FILE [PAGE]")?;
        core_bench::dump_text(Path::new(f), page_arg(a, 1))
    }),
    cmd("content", "FILE [PAGE] [OUT.png]", "one page's content model, lines and paragraphs", |a| {
        let f = one(a, "content needs FILE [PAGE] [OUT.png]")?;
        content_check::dump(Path::new(f), page_arg(a, 1), a.get(2).map(Path::new))
    }),
    cmd(
        "text-edit",
        "FILE [PAGE [N TEXT OUT.pdf [STYLE]]]",
        "edit paragraph N (lists them without N); renders before, after, diff",
        |a| {
            let f = one(a, "text-edit needs FILE [PAGE [N TEXT OUT.pdf [STYLE]]]")?;
            content_check::text_edit(
                Path::new(f),
                page_arg(a, 1),
                a.get(2).and_then(|n| n.parse::<usize>().ok()),
                a.get(3).map(String::as_str),
                a.get(4).map(Path::new),
                a.get(5).map(String::as_str),
            )
        },
    ),
    cmd("object", "FILE NUMBER", "print one object of a file", |a| {
        match (a.first(), a.get(1).and_then(|n| n.parse().ok())) {
            (Some(f), Some(n)) => core_bench::object(Path::new(f), n),
            _ => Err("object needs FILE NUMBER".into()),
        }
    }),
    cmd("fields", "FILE", "a file's form fields as edits reads them", |a| {
        core_bench::fields(Path::new(one(a, "fields needs a FILE")?))
    }),
    cmd("render-png", "FILE PAGE OUT [WIDTH]", "render one page (from 0) to a PNG", |a| {
        match (a.first(), a.get(1).and_then(|p| p.parse().ok()), a.get(2)) {
            (Some(f), Some(page), Some(out)) => squeeze::render_png(
                Path::new(f),
                page,
                Path::new(out),
                a.get(3).and_then(|w| w.parse().ok()).unwrap_or(800),
            ),
            _ => Err("render-png needs FILE PAGE OUT [WIDTH]".into()),
        }
    }),
    // Samples for other readers.
    cmd("annot-demo", "SRC OUT", "a copy of SRC with every kind of annotation edits makes", |a| {
        let (i, o) = two(a, "annot-demo needs SRC OUT")?;
        core_bench::annot_demo(Path::new(i), Path::new(o))
    }),
    cmd("pages-demo", "SRC OUT", "a copy of SRC with its pages organised", |a| {
        let (i, o) = two(a, "pages-demo needs SRC OUT")?;
        core_bench::pages_demo(Path::new(i), Path::new(o))
    }),
    cmd("items-demo", "OUT", "a flyer and an invoice made of page items, Arabic and English", |a| {
        core_bench::items_demo(Path::new(one(a, "items-demo needs OUT")?))
    }),
    cmd("compress", "SRC OUT [lossless|balanced|small]", "a compressed copy of SRC", |a| {
        let (i, o) = two(a, "compress needs SRC OUT [lossless|balanced|small]")?;
        squeeze::compress_file(Path::new(i), Path::new(o), a.get(2).map(String::as_str))
    }),
    cmd(
        "writer",
        "OUT_DIR [SECTIONS]",
        "a report made with the document writer: .edoc, PDF, edit-to-preview timing",
        |a| {
            let o = one(a, "writer needs OUT_DIR [SECTIONS]")?;
            writer::run(Path::new(o), a.get(1).and_then(|v| v.parse().ok()).unwrap_or(20))
        },
    ),
    // Corpus checks.
    cmd("check", "[DIR]", "open and render every corpus file, one process each", |a| check::run_all(&dir_arg(a))),
    cmd("lopdf-check", "[DIR]", "load, decrypt, clean and re-save every file with lopdf", |a| {
        check::lopdf_all(&dir_arg(a))
    }),
    cmd("pdf-check", "[DIR]", "edits' own PDF reader and update writer on every file", |a| check::pdf_all(&dir_arg(a))),
    cmd("pages-check", "[DIR]", "organising pages on every file", |a| check::pages_all(&dir_arg(a))),
    cmd("forms-check", "[DIR] [OUT]", "form fields: values, appearances, flattening (M5)", |a| {
        check::forms_all(&dir_arg(a), a.get(1).map(Path::new))
    }),
    cmd("craft-check", "[DIR]", "PdfCraft's object layer on every file, with an unsaved edit (M17)", |a| {
        craft::run(&dir_arg(a))
    }),
    cmd("protect-check", "[DIR]", "protecting and unprotecting every file (M10)", |a| protect::run(&dir_arg(a))),
    cmd("redact-check", "[DIR]", "redaction takes out what is under the marks and nothing else (M10)", |a| {
        redact::run(&dir_arg(a))
    }),
    cmd("compress-check", "[DIR]", "compressing every file keeps its look (M10)", |a| squeeze::compress(&dir_arg(a))),
    cmd("clean-check", "[DIR]", "removing hidden data from every file (M10)", |a| squeeze::clean(&dir_arg(a))),
    cmd("text-check", "[DIR]", "page text against tests/text (reading order regressions)", |a| {
        core_bench::text_check(Path::new("tests/text"), &dir_arg(a))
    }),
    cmd("content-check", "[DIR]", "the content model (text, images, paths) against PDFium", |a| {
        content_check::run(&dir_arg(a))
    }),
    cmd("rewrite-check", "[DIR]", "removing glyphs from content streams leaves the rest in place", |a| {
        content_check::rewrite_check(&dir_arg(a))
    }),
    cmd("own-check", "[DIR]", "edited text set again in the file's own font lands on the original glyphs", |a| {
        content_check::own_check(&dir_arg(a))
    }),
    cmd(
        "arabic-check",
        "[DIR]",
        "right-to-left lines of the content model in reading order, against the reader's text",
        |a| content_check::arabic_check(&dir_arg(a)),
    ),
    cmd("damage-check", "[DIR] [OUT]", "text, object, link and bookmark edits change nothing else on the page", |a| {
        content_check::damage_check(&dir_arg(a), a.get(1).map(Path::new))
    }),
    cmd(
        "scripts-check",
        "[DIR]",
        "Hebrew, Greek, Cyrillic, Devanagari and Bengali: reading, and a sentence rewritten shaped",
        |a| scripts_check::run(&dir_arg(a)),
    ),
    cmd(
        "arabic-forms-check",
        "[FILE|DIR...]",
        "Arabic text edited in the file's own font: coverage, fidelity and round trip",
        |a| forms_check::run(&paths(a)),
    ),
    cmd("style-check", "[DIR...]", "mixed-look paragraphs: a live retype keeps pixels, re-sets keep the looks", |a| {
        style_check::run(&paths(a))
    }),
    cmd("group-check", "[DIR]", "paragraph grouping against the hand-marked pages in tests/groups", |a| {
        group_check::run(&dir_arg(a))
    }),
    cmd("group-mark", "FILE PAGE OUT", "start a hand-marked grouping page (FILE under the corpus, PAGE from 1)", |a| {
        match (a.first(), a.get(1).and_then(|p| p.parse::<u32>().ok()), a.get(2)) {
            (Some(f), Some(page), Some(out)) => {
                group_check::mark(Path::new(CORPUS), f, page.saturating_sub(1), Path::new(out))
            }
            _ => Err("group-mark needs FILE (under the corpus) PAGE (from 1) OUT".into()),
        }
    }),
    cmd("pdfa-check", "[DIR]", "PDF/A-2b and PDF/A-3b checks across the corpus (M19)", |a| {
        pdfa_check::run(&dir_arg(a))
    }),
    cmd("a11y-check", "[DIR]", "accessibility 32-rule check across the corpus + Arabic Word export (M20)", |a| {
        a11y_check::run(&dir_arg(a))
    }),
    cmd("xfdf-check", "[DIR]", "comments and form data round-trip + corpus (M22)", |a| xfdf_check::run(&dir_arg(a))),
    cmd("audit-check", "[DIR]", "redaction audit: redacted files pass, covered boxes fail + corpus (M22)", |a| {
        audit_check::run(&dir_arg(a))
    }),
    cmd("print-check", "[DIR]", "print layouts on a fixture and the corpus (M26)", |a| {
        print_check::run(&dir_or(a, 0, print_check::DIR))
    }),
    // Fixtures and their checks.
    cmd("docx-fixtures", "[DIR]", "Word documents to check on (M15)", |a| {
        docx::fixtures(&dir_or(a, 0, "corpus/files/docx"))
    }),
    cmd("docx-check", "[DIR]", "Word documents: read, lay out, round trip (M15)", |a| {
        docx::check(&dir_or(a, 0, "corpus/files/docx"))
    }),
    cmd("compare-fixtures", "[DIR]", "file pairs to compare (M16)", |a| {
        compare::fixtures(&dir_or(a, 0, "corpus/files/compare"))
    }),
    cmd("compare-check", "[DIR]", "comparing files finds their changes (M16)", |a| {
        compare::check(&dir_or(a, 0, "corpus/files/compare"))
    }),
    cmd(
        "sign-check",
        "[OUT_DIR]",
        "certificate signatures: RSA + ECDSA test certs, incremental sign, tamper (M18)",
        |a| sign_check::run(&dir_or(a, 0, "corpus/files/sign-check")),
    ),
    cmd("export-check", "[DIR]", "Word PDFs to docx/html/rtf/md, Arabic right to left (M21)", |a| {
        export_check::run(&dir_or(a, 0, "corpus/files/word"))
    }),
    cmd("measure-fixtures", "[DIR]", "plans to measure on (M23)", |a| {
        measure_check::fixtures(&dir_or(a, 0, measure_check::DIR))
    }),
    cmd(
        "measure-check",
        "[DIR [CORPUS]]",
        "readings, snapping, saved measurements and scales; every corpus file (M23)",
        |a| measure_check::check(&dir_or(a, 0, measure_check::DIR), &dir_or(a, 1, CORPUS)),
    ),
    cmd("js-fixtures", "[DIR]", "forms with scripts (M24)", |a| js_check::fixtures(&dir_or(a, 0, js_check::DIR))),
    cmd(
        "js-check",
        "[DIR [CORPUS]]",
        "form scripts: values, formats, refusals, failing scripts; every corpus form (M24)",
        |a| js_check::check(&dir_or(a, 0, js_check::DIR), &dir_or(a, 1, CORPUS)),
    ),
    cmd("xfa-fixtures", "[DIR]", "dynamic XFA forms (M25)", |a| xfa_check::fixtures(&dir_or(a, 0, xfa_check::DIR))),
    cmd("xfa-check", "[DIR [CORPUS]]", "XFA forms converted to plain forms; every corpus file (M25)", |a| {
        xfa_check::check(&dir_or(a, 0, xfa_check::DIR), &dir_or(a, 1, CORPUS))
    }),
    cmd("xfa-file", "FILE [OUT]", "convert one XFA form (OUT keeps the copy) (M25)", |a| {
        let f = one(a, "xfa-file needs a FILE")?;
        xfa_check::file(Path::new(f), a.get(1).map(Path::new))
    }),
    // OCR.
    cmd("ocr-parity", "[TESTS] [IMAGES]", "edits-ocr against arabic-ocr's stored output", |a| {
        ocr::parity(&dir_or(a, 0, "tests/ocr"), &dir_or(a, 1, "corpus/files/ocr"))
    }),
    cmd(
        "ocr-en-check",
        "[--threads N] [TESTS] [IMAGES] [ARABIC]",
        "English OCR: CER, seconds per page next to Arabic",
        |a| {
            let threads = take_opt(a, "--threads").and_then(|n| n.parse().ok());
            ocr::en_check(
                &dir_or(a, 0, "tests/ocr-en"),
                &dir_or(a, 1, "corpus/files/ocr-en"),
                &dir_or(a, 2, "corpus/files/ocr"),
                threads,
            )
        },
    ),
    cmd(
        "ocr-speed",
        "[--threads N] FILE PAGE [FILE PAGE...]",
        "OCR seconds per page at 300 dpi: English, Arabic, Auto",
        |a| {
            let threads = take_opt(a, "--threads").and_then(|n| n.parse().ok());
            let pages: Vec<(PathBuf, u32)> =
                a.chunks(2).filter_map(|p| Some((PathBuf::from(&p[0]), p.get(1)?.parse().ok()?))).collect();
            if pages.is_empty() {
                Err("ocr-speed needs FILE PAGE [FILE PAGE...]".into())
            } else {
                ocr::speed(&pages, threads)
            }
        },
    ),
    cmd("ocr-compare", "[--pages N] [--text DIR] FILE...", "OCR of PDF pages against their own text", |a| {
        let per_file = take_opt(a, "--pages").and_then(|n| n.parse().ok()).unwrap_or(6);
        let text_dir = take_opt(a, "--text").map(PathBuf::from);
        let files = paths(a);
        if files.is_empty() {
            Err("ocr-compare needs FILE...".into())
        } else {
            ocr::compare(&files, per_file, text_dir.as_deref())
        }
    }),
    cmd("ocr", "IN OUT [--correct-words]", "OCR a PNG or a folder of PNGs into arabic-ocr JSON files", |a| {
        let correct = take_flag(a, "--correct-words");
        let (i, o) = two(a, "ocr needs IN OUT")?;
        ocr::batch(Path::new(i), Path::new(o), correct)
    }),
    cmd("ocr-pdf", "SRC OUT [FIRST [LAST]]", "searchable copy of SRC, its text read back and searched", |a| {
        let (i, o) = two(a, "ocr-pdf needs SRC OUT [FIRST [LAST]]")?;
        let n = |k: usize| a.get(k).and_then(|v| v.parse().ok());
        let range = n(2).map(|f| (f, n(3).unwrap_or(f)));
        ocr::to_pdf(Path::new(i), Path::new(o), range)
    }),
];

/// The commands, one per line, for `edits-bench` with nothing or an unknown
/// command.
fn usage() -> String {
    let width = COMMANDS.iter().map(|c| c.name.len() + 1 + c.args.len()).max().unwrap_or(0);
    let mut s = String::from("usage: edits-bench COMMAND [ARGS]\n");
    for c in COMMANDS {
        let call = if c.args.is_empty() { c.name.to_string() } else { format!("{} {}", c.name, c.args) };
        s.push_str(&format!("  {call:<width$}  {}\n", c.summary));
    }
    s
}

/// The first argument as a folder, else the corpus.
fn dir_arg(args: &[String]) -> PathBuf {
    dir_or(args, 0, CORPUS)
}

/// Argument `i` as a path, else `default`.
fn dir_or(args: &[String], i: usize, default: &str) -> PathBuf {
    PathBuf::from(args.get(i).map(String::as_str).unwrap_or(default))
}

/// Every argument as a path.
fn paths(args: &[String]) -> Vec<PathBuf> {
    args.iter().map(PathBuf::from).collect()
}

/// Argument `i` as a page counted from 1, as an index (default `page`).
fn page_arg(args: &[String], page: u32) -> u32 {
    args.get(1).and_then(|p| p.parse::<u32>().ok()).unwrap_or(page).saturating_sub(1)
}

fn one<'a>(args: &'a [String], missing: &str) -> Res<&'a str> {
    args.first().map(String::as_str).ok_or_else(|| missing.into())
}

fn two<'a>(args: &'a [String], missing: &str) -> Res<(&'a str, &'a str)> {
    match (args.first(), args.get(1)) {
        (Some(a), Some(b)) => Ok((a, b)),
        _ => Err(missing.into()),
    }
}

fn take_flag(args: &mut Vec<String>, name: &str) -> bool {
    let before = args.len();
    args.retain(|a| a != name);
    args.len() != before
}

fn take_opt(args: &mut Vec<String>, name: &str) -> Option<String> {
    let pos = args.iter().position(|a| a == name)?;
    args.remove(pos);
    (pos < args.len()).then(|| args.remove(pos))
}

pub type Res<T> = Result<T, Box<dyn std::error::Error>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_table_is_unique_and_documented() {
        let mut names: Vec<&str> = COMMANDS.iter().map(|c| c.name).collect();
        names.sort_unstable();
        let n = names.len();
        names.dedup();
        assert_eq!(names.len(), n, "command names are unique");
        let text = usage();
        for c in COMMANDS {
            assert!(!c.summary.is_empty(), "{} has a summary", c.name);
            assert!(
                text.contains(&format!("  {} ", c.name)) || text.contains(&format!("  {}\n", c.name)),
                "{}",
                c.name
            );
        }
        for internal in [
            "render-file",
            "print-file",
            "craft-file",
            "js-file",
            "measure-file",
            "pdfa-file",
            "a11y-file",
            "xfdf-file",
            "audit-file",
        ] {
            assert!(!names.contains(&internal), "{internal} is a child, not a command");
        }
        for listed in [
            "xfa-file",
            "pages-check",
            "forms-check",
            "redact-check",
            "group-check",
            "docx-check",
            "render-png",
            "check",
            "core",
            "app",
        ] {
            assert!(names.contains(&listed), "{listed} is listed");
        }
    }

    #[test]
    fn a_child_is_served_before_commands() {
        assert!(harness::serve_child(&["check".into()]).is_none());
        let r = harness::serve_child(&[harness::CHILD_ARG.into(), "nothing".into(), "x.pdf".into()]);
        assert!(r.is_some_and(|r| r.is_err()));
    }
}
