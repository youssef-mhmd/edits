//! edits-bench: benchmarks (PRD section 7), corpus generation and corpus checks.
//!
//! ```text
//! edits-bench gen-corpus [--large] [DIR]          write synthetic corpus files
//! edits-bench make-scan IN.pdf OUT.pdf          image-only noisy "scan" of IN
//! edits-bench fuzz-corpus SRC OUT [--per-file N] damaged copies of real files, for `check`
//! edits-bench core [--workers N] [--json OUT] FILE...  engine benchmarks: open, first page, zoom, scroll
//! edits-bench app --exe EXE [--json OUT] FILE      app benchmarks: cold start, open, scroll, zoom
//! edits-bench startup --exe EXE [--runs N]       cold start only
//! edits-bench text FILE [PAGE]                   print a page's text as PDFium gives it (logical order check)
//! edits-bench search FILE QUERY                 search timing, cold and indexed (PRD 7)
//! edits-bench annot-demo SRC OUT              a copy of SRC with every kind of annotation edits makes
//! edits-bench items-demo OUT                 a flyer and an invoice made of page items, Arabic and English
//! edits-bench save FILE                        incremental save timing, on a copy (PRD 7)
//! edits-bench text-check [DIR]                  page text against tests/text (reading order regressions)
//! edits-bench check [DIR]                          open and render every corpus file, one process each
//! edits-bench content FILE [PAGE] [OUT.png]      one page's content model, lines and paragraphs
//! edits-bench text-edit FILE PAGE [N TEXT OUT [STYLE]]  edit paragraph N (lists them without N); renders before, after, diff
//! edits-bench damage-check [DIR] [OUT]          text, object, link and bookmark edits change nothing else on the page
//! edits-bench arabic-check [DIR]                 right-to-left lines of the content model in reading order, against the reader's text
//! edits-bench own-check [DIR]                    edited text set again in the file's own font lands on the original glyphs; then one missing letter typed: how much stays in it
//! edits-bench rewrite-check [DIR]                removing glyphs from content streams leaves the rest in place
//! edits-bench text-type [DIR...]                 edit-to-snippet time while typing into paragraphs (p95 gates 50 ms typical, 100 ms largest)
//! edits-bench arabic-forms-check [FILE|DIR...]     Arabic text edited in the file's own font: coverage, fidelity and round trip (gates 80%, 95%, 99%)
//! edits-bench style-check [DIR...]              mixed-look paragraphs: a live retype keeps pixels, a forced re-set and a rewrite keep the looks
//! edits-bench content-check [DIR]                the content model (text, images, paths) against PDFium
//! edits-bench pdf-check [DIR]                    edits' own PDF reader and update writer on every file
//! edits-bench craft-check [DIR]                  PdfCraft's object layer on every file, with an unsaved edit (M17)
//! edits-bench measure-fixtures [DIR]             plans to measure on, in corpus/files/measure (M23)
//! edits-bench measure-check [DIR [CORPUS]]       readings, snapping, saved measurements and scales; lines on every corpus file (M23)
//! edits-bench js-fixtures [DIR]                  forms with scripts, in corpus/files/js (M24)
//! edits-bench js-check [DIR [CORPUS]]            form scripts: values, formats, refusals, failing scripts; every corpus form (M24)
//! edits-bench xfa-fixtures [DIR]                 dynamic XFA forms, in corpus/files/xfa (M25)
//! edits-bench xfa-check [DIR [CORPUS]]           XFA forms converted to plain forms; every corpus file (M25)
//! edits-bench xfa-file FILE [OUT]                convert one XFA form (OUT keeps the copy) (M25)
//! edits-bench sign-check [OUT_DIR]               certificate signatures: RSA + ECDSA test certs, incremental sign, tamper (M18)
//! edits-bench pdfa-check [DIR]                   PDF/A-2b and PDF/A-3b checks across the corpus (M19)
//! edits-bench a11y-check [DIR]                   accessibility 32-rule check across the corpus + Arabic Word export (M20)
//! edits-bench export-check [DIR]                 round-trip Word PDFs to docx/html/rtf/md, check Arabic RTL & M15 Word view (M21)
//! edits-bench xfdf-check [DIR]                   comments (XFDF) and form data (XFDF/FDF/XML/CSV/TXT) round-trip + corpus (M22)
//! edits-bench audit-check [DIR]                  redaction audit: redacted files pass, covered boxes fail + corpus (M22)
//! edits-bench lopdf-check [DIR]                    load, decrypt, clean and re-save every file with lopdf
//! edits-bench ocr-parity [TESTS] [IMAGES]       edits-ocr against arabic-ocr's stored output (tests/ocr)
//! edits-bench ocr IN OUT [--correct-words]     OCR a PNG or a folder of PNGs into arabic-ocr JSON files
//! edits-bench ocr-pdf SRC OUT [FIRST [LAST]]    searchable copy of SRC, its text read back and searched
//! edits-bench ocr-en-check [--threads N] [TESTS] [IMAGES] [ARABIC]  English OCR: CER against tests/ocr-en, seconds per page next to Arabic
//! edits-bench ocr-speed [--threads N] FILE PAGE [FILE PAGE...]  OCR seconds per page at 300 dpi: English, Arabic, Auto
//! edits-bench writer OUT_DIR [SECTIONS]         a report made with the document writer: .edoc, PDF, edit-to-preview timing
//! ```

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
mod js_check;
mod measure_check;
mod ocr;
mod pdfa_check;
mod protect;
mod redact;
mod sign_check;
mod squeeze;
mod stats;
mod style_check;
mod targets;
mod text_type;
mod writer;
mod xfa_check;
mod xfdf_check;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

const DEFAULT_CORPUS: &str = "corpus/files";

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
    if args.is_empty() {
        eprintln!("{}", USAGE);
        return ExitCode::from(2);
    }
    let cmd = args.remove(0);
    let result = match cmd.as_str() {
        "gen-corpus" => {
            let large = take_flag(&mut args, "--large");
            corpus::generate(&dir_arg(&args), large).map(|()| true)
        }
        "fuzz-corpus" => {
            let per = take_opt(&mut args, "--per-file").and_then(|n| n.parse().ok()).unwrap_or(4);
            match (args.first(), args.get(1)) {
                (Some(i), Some(o)) => corpus::fuzz(Path::new(i), Path::new(o), per).map(|()| true),
                _ => Err("fuzz-corpus needs SRC_DIR OUT_DIR".into()),
            }
        }
        "make-scan" => match (args.first(), args.get(1)) {
            (Some(i), Some(o)) => corpus::make_scan(&PathBuf::from(i), &PathBuf::from(o)).map(|()| true),
            _ => Err("make-scan needs INPUT.pdf OUTPUT.pdf".into()),
        },
        "core" => {
            let json = take_opt(&mut args, "--json");
            let workers = take_opt(&mut args, "--workers").and_then(|w| w.parse().ok());
            core_bench::run(&args.iter().map(PathBuf::from).collect::<Vec<_>>(), json.as_deref(), workers)
        }
        "app" => {
            let exe = take_opt(&mut args, "--exe");
            let json = take_opt(&mut args, "--json");
            let runs = take_opt(&mut args, "--runs").and_then(|r| r.parse().ok()).unwrap_or(5);
            match (exe, args.first()) {
                (Some(exe), Some(file)) => app::run(&PathBuf::from(exe), &PathBuf::from(file), runs, json.as_deref()),
                _ => Err("app needs --exe EXE and a FILE".into()),
            }
        }
        "startup" => {
            let exe = take_opt(&mut args, "--exe").ok_or("startup needs --exe EXE");
            let runs = take_opt(&mut args, "--runs").and_then(|r| r.parse().ok()).unwrap_or(10);
            exe.map_err(Into::into).and_then(|exe| app::startup(&PathBuf::from(exe), runs))
        }
        "mem-previews" => match args.first() {
            Some(f) => core_bench::mem_previews(&PathBuf::from(f)),
            None => Err("mem-previews needs a FILE".into()),
        },
        "text" => match args.first() {
            Some(f) => {
                let page = args.get(1).and_then(|p| p.parse().ok()).unwrap_or(1u32);
                core_bench::dump_text(&PathBuf::from(f), page.saturating_sub(1))
            }
            None => Err("text needs FILE [PAGE]".into()),
        },
        "search" => match (args.first(), args.get(1)) {
            (Some(f), Some(q)) => core_bench::search(&PathBuf::from(f), q),
            _ => Err("search needs FILE QUERY".into()),
        },
        "annot-demo" => match (args.first(), args.get(1)) {
            (Some(a), Some(b)) => core_bench::annot_demo(Path::new(a), Path::new(b)),
            _ => Err("annot-demo needs SRC OUT".into()),
        },
        "object" => match (args.first(), args.get(1).and_then(|n| n.parse().ok())) {
            (Some(f), Some(n)) => core_bench::object(Path::new(f), n),
            _ => Err("object needs FILE NUMBER".into()),
        },
        "fields" => match args.first() {
            Some(f) => core_bench::fields(Path::new(f)),
            None => Err("fields needs a FILE".into()),
        },
        "pages-demo" => match (args.first(), args.get(1)) {
            (Some(a), Some(b)) => core_bench::pages_demo(Path::new(a), Path::new(b)),
            _ => Err("pages-demo needs SRC OUT".into()),
        },
        "compress" => match (args.first(), args.get(1)) {
            (Some(a), Some(b)) => squeeze::compress_file(Path::new(a), Path::new(b), args.get(2).map(String::as_str)),
            _ => Err("compress needs SRC OUT [lossless|balanced|small]".into()),
        },
        "items-demo" => match args.first() {
            Some(o) => core_bench::items_demo(Path::new(o)),
            None => Err("items-demo needs OUT".into()),
        },
        "save" => match args.first() {
            Some(f) => core_bench::save(&PathBuf::from(f)),
            None => Err("save needs a FILE".into()),
        },
        "text-check" => core_bench::text_check(Path::new("tests/text"), &dir_arg(&args)),
        "check" => check::run_all(&dir_arg(&args)),
        "pdf-check" => check::pdf_all(&dir_arg(&args)),
        "craft-check" => craft::run(&dir_arg(&args)),
        "pages-check" => check::pages_all(&dir_arg(&args)),
        "protect-check" => protect::run(&dir_arg(&args)),
        "redact-check" => redact::run(&dir_arg(&args)),
        "compress-check" => squeeze::compress(&dir_arg(&args)),
        "clean-check" => squeeze::clean(&dir_arg(&args)),
        "content-check" => content_check::run(&dir_arg(&args)),
        "rewrite-check" => content_check::rewrite_check(&dir_arg(&args)),
        "own-check" => content_check::own_check(&dir_arg(&args)),
        "text-type" => text_type::text_type(&args.iter().map(PathBuf::from).collect::<Vec<_>>()),
        "arabic-forms-check" => forms_check::run(&args.iter().map(PathBuf::from).collect::<Vec<_>>()),
        "style-check" => style_check::run(&args.iter().map(PathBuf::from).collect::<Vec<_>>()),
        "group-check" => group_check::run(&dir_arg(&args)),
        "group-mark" => match (args.first(), args.get(1).and_then(|p| p.parse::<u32>().ok()), args.get(2)) {
            (Some(f), Some(page), Some(out)) => {
                group_check::mark(Path::new(DEFAULT_CORPUS), f, page.saturating_sub(1), Path::new(out))
            }
            _ => Err("group-mark needs FILE (under the corpus) PAGE (from 1) OUT".into()),
        },
        "arabic-check" => content_check::arabic_check(&dir_arg(&args)),
        "damage-check" => content_check::damage_check(&dir_arg(&args), args.get(1).map(Path::new)),
        "text-edit" => match args.first() {
            Some(f) => content_check::text_edit(
                Path::new(f),
                args.get(1).and_then(|p| p.parse::<u32>().ok()).unwrap_or(1).saturating_sub(1),
                args.get(2).and_then(|n| n.parse::<usize>().ok()),
                args.get(3).map(String::as_str),
                args.get(4).map(Path::new),
                args.get(5).map(String::as_str),
            ),
            None => Err("text-edit needs FILE [PAGE [N TEXT OUT.pdf [STYLE]]]".into()),
        },
        "content" => match args.first() {
            Some(f) => content_check::dump(
                Path::new(f),
                args.get(1).and_then(|p| p.parse::<u32>().ok()).unwrap_or(1).saturating_sub(1),
                args.get(2).map(Path::new),
            ),
            None => Err("content needs FILE [PAGE] [OUT.png]".into()),
        },
        "forms-check" => check::forms_all(&dir_arg(&args), args.get(1).map(Path::new)),
        "lopdf-check" => check::lopdf_all(&dir_arg(&args)),
        "ocr-parity" => ocr::parity(
            Path::new(args.first().map(String::as_str).unwrap_or("tests/ocr")),
            Path::new(args.get(1).map(String::as_str).unwrap_or("corpus/files/ocr")),
        ),
        "ocr-en-check" => {
            let threads = take_opt(&mut args, "--threads").and_then(|n| n.parse().ok());
            ocr::en_check(
                Path::new(args.first().map(String::as_str).unwrap_or("tests/ocr-en")),
                Path::new(args.get(1).map(String::as_str).unwrap_or("corpus/files/ocr-en")),
                Path::new(args.get(2).map(String::as_str).unwrap_or("corpus/files/ocr")),
                threads,
            )
        }
        "ocr-speed" => {
            let threads = take_opt(&mut args, "--threads").and_then(|n| n.parse().ok());
            let pages: Vec<(PathBuf, u32)> =
                args.chunks(2).filter_map(|p| Some((PathBuf::from(&p[0]), p.get(1)?.parse().ok()?))).collect();
            if pages.is_empty() {
                Err("ocr-speed needs FILE PAGE [FILE PAGE...]".into())
            } else {
                ocr::speed(&pages, threads)
            }
        }
        "ocr-compare" => {
            let per_file = take_opt(&mut args, "--pages").and_then(|n| n.parse().ok()).unwrap_or(6);
            let text_dir = take_opt(&mut args, "--text").map(PathBuf::from);
            let files: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();
            if files.is_empty() {
                Err("ocr-compare needs FILE...".into())
            } else {
                ocr::compare(&files, per_file, text_dir.as_deref())
            }
        }
        "ocr" => {
            let correct = take_flag(&mut args, "--correct-words");
            match (args.first(), args.get(1)) {
                (Some(i), Some(o)) => ocr::batch(Path::new(i), Path::new(o), correct),
                _ => Err("ocr needs IN OUT".into()),
            }
        }
        "ocr-pdf" => match (args.first(), args.get(1)) {
            (Some(i), Some(o)) => {
                let n = |k: usize| args.get(k).and_then(|v| v.parse().ok());
                let range = n(2).map(|a| (a, n(3).unwrap_or(a)));
                ocr::to_pdf(Path::new(i), Path::new(o), range)
            }
            _ => Err("ocr-pdf needs SRC OUT [FIRST [LAST]]".into()),
        },
        "docx-check" => {
            docx::check(&args.first().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("corpus/files/docx")))
        }
        "compare-check" => {
            compare::check(&args.first().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("corpus/files/compare")))
        }
        "compare-fixtures" => {
            compare::fixtures(&args.first().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("corpus/files/compare")))
        }
        "sign-check" => sign_check::run(
            &args.first().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("corpus/files/sign-check")),
        ),
        "pdfa-check" => pdfa_check::run(&dir_arg(&args)),
        "a11y-check" => a11y_check::run(&dir_arg(&args)),
        "export-check" => {
            export_check::run(&args.first().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("corpus/files/word")))
        }
        "xfdf-check" => xfdf_check::run(&dir_arg(&args)),
        "measure-fixtures" => {
            measure_check::fixtures(&args.first().map(PathBuf::from).unwrap_or_else(measure_check::default_dir))
        }
        "measure-check" => measure_check::check(
            &args.first().map(PathBuf::from).unwrap_or_else(measure_check::default_dir),
            &args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(DEFAULT_CORPUS)),
        ),
        "xfa-fixtures" => xfa_check::fixtures(&args.first().map(PathBuf::from).unwrap_or_else(xfa_check::default_dir)),
        "xfa-check" => xfa_check::check(
            &args.first().map(PathBuf::from).unwrap_or_else(xfa_check::default_dir),
            &args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(DEFAULT_CORPUS)),
        ),
        "xfa-file" => match args.first() {
            Some(f) => xfa_check::file(&PathBuf::from(f), args.get(1).map(Path::new)),
            None => Err("xfa-file needs a FILE".into()),
        },
        "js-fixtures" => js_check::fixtures(&args.first().map(PathBuf::from).unwrap_or_else(js_check::default_dir)),
        "js-check" => js_check::check(
            &args.first().map(PathBuf::from).unwrap_or_else(js_check::default_dir),
            &args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(DEFAULT_CORPUS)),
        ),
        "audit-check" => audit_check::run(&dir_arg(&args)),
        "docx-fixtures" => {
            docx::fixtures(&args.first().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("corpus/files/docx")))
        }
        "writer" => match args.first() {
            Some(o) => writer::run(Path::new(o), args.get(1).and_then(|v| v.parse().ok()).unwrap_or(20)),
            None => Err("writer needs OUT_DIR [SECTIONS]".into()),
        },
        // Internal: run by `check` in a child process so a crash is contained.
        "render-png" => match (args.first(), args.get(1).and_then(|p| p.parse().ok()), args.get(2)) {
            (Some(f), Some(page), Some(out)) => squeeze::render_png(
                Path::new(f),
                page,
                Path::new(out),
                args.get(3).and_then(|w| w.parse().ok()).unwrap_or(800),
            ),
            _ => Err("render-png needs FILE PAGE OUT [WIDTH]".into()),
        },
        "craft-file" => match args.first() {
            Some(f) => craft::file(&PathBuf::from(f)),
            None => Err("craft-file needs a FILE".into()),
        },
        "js-file" => match args.first() {
            Some(f) => js_check::file(&PathBuf::from(f)),
            None => Err("js-file needs a FILE".into()),
        },
        "measure-file" => match args.first() {
            Some(f) => measure_check::file(&PathBuf::from(f)),
            None => Err("measure-file needs a FILE".into()),
        },
        "pdfa-file" => match args.first() {
            Some(f) => pdfa_check::file(&PathBuf::from(f)),
            None => Err("pdfa-file needs a FILE".into()),
        },
        "a11y-file" => match args.first() {
            Some(f) => a11y_check::file(&PathBuf::from(f)),
            None => Err("a11y-file needs a FILE".into()),
        },
        "xfdf-file" => match args.first() {
            Some(f) => xfdf_check::file(&PathBuf::from(f)),
            None => Err("xfdf-file needs a FILE".into()),
        },
        "audit-file" => match args.first() {
            Some(f) => audit_check::file(&PathBuf::from(f)),
            None => Err("audit-file needs a FILE".into()),
        },
        "render-file" => match args.first() {
            Some(f) => check::render_file(&PathBuf::from(f)),
            None => Err("render-file needs a FILE".into()),
        },
        _ => {
            eprintln!("{}", USAGE);
            return ExitCode::from(2);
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

const USAGE: &str = "usage: edits-bench <gen-corpus|core|app|check|lopdf-check> [options]";

fn dir_arg(args: &[String]) -> PathBuf {
    PathBuf::from(args.first().map(String::as_str).unwrap_or(DEFAULT_CORPUS))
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
