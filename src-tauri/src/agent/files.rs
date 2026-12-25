//! Agent tools that write files (M12, M21, M22, M26): pages to a new PDF,
//! split, merge, pictures to a PDF, export, print layouts and comment or
//! form data. They run here, not in the front end, and answer as the front
//! end's handlers did, word for word.

use std::path::Path;

use edits_core::DocId;
use serde_json::{Value, json};

use super::rpc::CallCtx;

const MM: f64 = 72.0 / 25.4;

/// Page sizes `images_to_pdf` names, in millimetres, portrait.
const PAGE_SIZES: &[(&str, [f64; 2])] = &[
    ("a4", [210.0, 297.0]),
    ("a5", [148.0, 210.0]),
    ("a3", [297.0, 420.0]),
    ("letter", [215.9, 279.4]),
    ("legal", [215.9, 355.6]),
];

/// Paper `print_layout` names, in points, portrait (`print.ts` `PAPERS`).
const PAPERS: &[(&str, [f64; 2])] = &[
    ("a4", [595.28, 841.89]),
    ("a3", [841.89, 1190.55]),
    ("a5", [419.53, 595.28]),
    ("letter", [612.0, 792.0]),
    ("legal", [612.0, 1008.0]),
    ("tabloid", [792.0, 1224.0]),
];

/// A named page size in points, portrait.
pub(crate) fn named_page_size(name: &str) -> Option<[f64; 2]> {
    PAGE_SIZES.iter().find(|(n, _)| *n == name).map(|(_, s)| [s[0] * MM, s[1] * MM])
}

/// A path from the agent, made absolute against its folder: backslashes,
/// no doubled separators (a network path's leading `\\` stays).
pub(crate) fn agent_path(raw: &str, cwd: Option<&Path>, key: &str) -> Result<String, String> {
    if raw.is_empty() {
        return Err(format!("missing argument `{key}`"));
    }
    let b = raw.as_bytes();
    let absolute = (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || raw.starts_with("\\\\")
        || raw.starts_with('/');
    if absolute {
        return Ok(tidy(raw));
    }
    match cwd.map(|c| c.display().to_string()).filter(|c| !c.is_empty()) {
        Some(c) => Ok(tidy(&format!("{c}\\{raw}"))),
        None => Err(format!("`{key}` must be an absolute path")),
    }
}

fn tidy(p: &str) -> String {
    let s = p.replace('/', "\\");
    let mut body = String::with_capacity(s.len());
    for c in s.chars() {
        if !(c == '\\' && body.ends_with('\\')) {
            body.push(c);
        }
    }
    if s.starts_with("\\\\") { format!("\\{body}") } else { body }
}

/// Fails when `path` exists and the agent did not say `overwrite`.
pub(crate) fn check_overwrite(path: &str, overwrite: bool) -> Result<(), String> {
    if !overwrite && Path::new(path).exists() {
        return Err(format!("{path} exists: pass `overwrite: true` to replace it"));
    }
    Ok(())
}

/// Page numbers from 1 in `v`, as sorted indexes, each once.
fn page_indexes(v: &Value, key: &str, n: u32) -> Result<Vec<u32>, String> {
    let list =
        v.as_array().filter(|l| !l.is_empty()).ok_or(format!("`{key}` must be a list of page numbers (from 1)"))?;
    let mut out = Vec::with_capacity(list.len());
    for x in list {
        match x.as_u64() {
            Some(p) if p >= 1 && p <= n as u64 => out.push(p as u32 - 1),
            _ => return Err(format!("`{key}`: page {x} is out of range: pages are 1 to {n}")),
        }
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// `args[key]` as pages, or every page when it is absent.
fn pages_or_all(args: &Value, key: &str, n: u32) -> Result<Vec<u32>, String> {
    match &args[key] {
        Value::Null => Ok((0..n).collect()),
        v => page_indexes(v, key, n),
    }
}

/// A tab's file name without `.pdf`, as files written from it are named.
fn stem_of(path: &str) -> String {
    let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match name.len().checked_sub(4).filter(|&i| name.is_char_boundary(i)) {
        Some(i) if name[i..].eq_ignore_ascii_case(".pdf") => name[..i].to_owned(),
        _ => name,
    }
}

/// The parts `split` writes: `every` pages, or the `ranges` given.
fn split_parts(args: &Value, base: &str, n: u32) -> Result<Vec<crate::pages::Part>, String> {
    let named = |pages: Vec<u32>| {
        let name = format!("{base} - {}-{}", pages[0] + 1, pages[pages.len() - 1] + 1);
        crate::pages::Part { pages, name }
    };
    if let Some(e) = args.get("every").filter(|e| e.is_number()) {
        let every = e.as_u64().filter(|&k| k >= 1).ok_or("`every` must be a whole number of pages")?;
        // More than the page count is one part; never wrap to 0.
        let every = every.min(u64::from(n.max(1))) as u32;
        return Ok((0..n).step_by(every as usize).map(|i| named((i..(i + every).min(n)).collect())).collect());
    }
    match args["ranges"].as_array().filter(|r| !r.is_empty()) {
        Some(ranges) => ranges.iter().map(|r| page_indexes(r, "ranges", n).map(named)).collect(),
        None => Err("give `every` (pages per file) or `ranges` (lists of page numbers)".into()),
    }
}

/// Paths in `args["paths"]`, each made absolute.
fn paths_arg(args: &Value, cwd: Option<&Path>, min: usize, what: &str) -> Result<Vec<String>, String> {
    let list = args["paths"].as_array().filter(|l| l.len() >= min).ok_or(format!("`paths` must list {what}"))?;
    list.iter().map(|p| agent_path(p.as_str().unwrap_or(""), cwd, "p")).collect()
}

/// One of `allowed`, or `fallback` when the argument is absent.
fn one_of<'a>(args: &'a Value, key: &str, allowed: &[&'a str], fallback: &'a str) -> Result<String, String> {
    match &args[key] {
        Value::Null => Ok(fallback.to_owned()),
        Value::String(s) if allowed.contains(&s.as_str()) => Ok(s.clone()),
        _ => Err(format!("`{key}` must be one of {}", allowed.join(", "))),
    }
}

fn number_arg(args: &Value, key: &str, fallback: f64, min: f64, max: f64) -> Result<f64, String> {
    match &args[key] {
        Value::Null => Ok(fallback),
        v => v
            .as_f64()
            .filter(|x| x.is_finite() && (min..=max).contains(x))
            .ok_or(format!("`{key}` must be a number from {min} to {max}")),
    }
}

/// `print_layout`'s arguments as the Print dialog's options.
fn print_options(args: &Value, pages: Vec<u32>) -> Result<edits_craft::print::PrintOptions, String> {
    let layout = one_of(args, "layout", &["size", "multiple", "booklet", "poster"], "size")?;
    let paper = match &args["paper_size"] {
        Value::Null => {
            let names: Vec<&str> = PAPERS.iter().map(|p| p.0).collect();
            let id = one_of(args, "paper", &names, "a4")?;
            PAPERS.iter().find(|p| p.0 == id).map(|p| p.1).unwrap_or(PAPERS[0].1)
        }
        Value::Array(p)
            if p.len() == 2 && p.iter().all(|x| x.as_f64().is_some_and(|x| (72.0..=14400.0).contains(&x))) =>
        {
            [p[0].as_f64().unwrap_or(72.0), p[1].as_f64().unwrap_or(72.0)]
        }
        _ => return Err("`paper_size` must be [width, height] in points, 72 to 14400 each".into()),
    };
    let per_sheet = number_arg(args, "per_sheet", 4.0, 2.0, 64.0)?;
    if per_sheet.fract() != 0.0 {
        return Err("`per_sheet` must be a whole number".into());
    }
    let (cols, rows) = match (&args["cols"], &args["rows"]) {
        (Value::Null, Value::Null) => (None, None),
        (c, r) => {
            let grid = |v: &Value| v.as_u64().filter(|k| (1..=99).contains(k)).map(|k| k as usize);
            match (grid(c), grid(r)) {
                (Some(c), Some(r)) => (Some(c), Some(r)),
                _ => return Err("`cols` and `rows` go together, each 1 to 99".into()),
            }
        }
    };
    let orders = ["horizontal", "horizontal-reversed", "vertical", "vertical-reversed", "cut-stack"];
    let contents = ["document", "document-and-markups", "document-and-stamps", "form-fields-only"];
    Ok(edits_craft::print::PrintOptions {
        pages,
        paper,
        orientation: one_of(args, "orientation", &["auto", "portrait", "landscape"], "auto")?,
        size: one_of(args, "size", &["fit", "actual", "shrink", "custom"], "fit")?,
        scale: number_arg(args, "scale", if layout == "poster" { 200.0 } else { 100.0 }, 1.0, 1000.0)?,
        layout,
        per_sheet: per_sheet as usize,
        cols,
        rows,
        order: one_of(args, "order", &orders, "horizontal")?,
        border: args["border"].as_bool() == Some(true),
        auto_rotate: true,
        subset: one_of(args, "subset", &["both", "front", "back"], "both")?,
        binding: one_of(args, "binding", &["left", "right"], "left")?,
        creep: number_arg(args, "creep", 0.0, 0.0, 10.0)?,
        overlap: number_arg(args, "overlap", 18.0, 0.0, 144.0)?,
        cut_marks: args["cut_marks"].as_bool() != Some(false),
        content: one_of(args, "content", &contents, "document-and-markups")?,
    })
}

const DATA_FORMATS: [&str; 5] = ["xfdf", "fdf", "xml", "csv", "txt"];

/// `comments_export`'s format and scope: given, or read from the path's extension.
fn data_format_and_scope(args: &Value, path: &str) -> Result<(String, String), String> {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    let format = match args["format"].as_str() {
        Some(f) => f.to_owned(),
        None if DATA_FORMATS.contains(&ext.as_str()) => ext,
        None => "xfdf".into(),
    };
    if !DATA_FORMATS.contains(&format.as_str()) {
        return Err("`format` must be xfdf, fdf, xml, csv or txt".into());
    }
    let scope = match args["scope"].as_str() {
        Some(s) => s.to_owned(),
        None if format == "xfdf" => "comments".into(),
        None => "forms".into(),
    };
    if !["comments", "forms", "both"].contains(&scope.as_str()) {
        return Err("`scope` must be comments, forms or both".into());
    }
    Ok((format, scope))
}

/// `export`'s format (`markdown` is `md`) and dots per inch.
fn export_options(args: &Value, pages: Vec<u32>) -> Result<crate::export::ExportOptions, String> {
    let format: crate::export::Format = serde_json::from_value(args["format"].clone())
        .map_err(|_| "`format` must be png, jpeg, txt, docx, html, rtf or md")?;
    let dpi = args["dpi"].as_f64().unwrap_or(150.0);
    if !(36.0..=600.0).contains(&dpi) {
        return Err("`dpi` must be 36 to 600".into());
    }
    let quality = args["quality"].as_f64().map_or(90, |q| q.clamp(1.0, 100.0) as u8);
    Ok(crate::export::ExportOptions { format, pages, dpi: dpi.round() as u32, quality })
}

fn path_arg(args: &Value, key: &str, ctx: &CallCtx) -> Result<String, String> {
    agent_path(args[key].as_str().unwrap_or(""), ctx.cwd.as_deref(), key)
}

fn overwrite(args: &Value) -> bool {
    args["overwrite"].as_bool() == Some(true)
}

/// Runs `stop` when the agent's connection ends.
fn stop_when_gone(ctx: &CallCtx, stop: impl FnOnce() + Send + 'static) -> tauri::async_runtime::JoinHandle<()> {
    let mut gone = ctx.gone.clone();
    tauri::async_runtime::spawn(async move {
        while !*gone.borrow() {
            if gone.changed().await.is_err() {
                return;
            }
        }
        stop();
    })
}

/// Tools that take no tab: `merge` and `images_to_pdf`.
pub(crate) async fn run_no_tab(name: &str, args: &Value, ctx: &CallCtx) -> Option<Result<Value, String>> {
    let cwd = ctx.cwd.as_deref();
    let r = match name {
        "merge" => {
            async {
                let paths = paths_arg(args, cwd, 2, "two or more PDFs")?;
                if let Some(p) = paths.iter().find(|p| !Path::new(p).exists()) {
                    return Err(format!("{p} does not exist"));
                }
                let path = path_arg(args, "path", ctx)?;
                check_overwrite(&path, overwrite(args))?;
                let path = crate::pages::merge_files(paths, path).await.map_err(|e| e.to_string())?;
                Ok(json!({"path": path}))
            }
            .await
        }
        "images_to_pdf" => {
            async {
                let paths = paths_arg(args, cwd, 1, "PNG or JPEG files")?;
                let path = path_arg(args, "path", ctx)?;
                check_overwrite(&path, overwrite(args))?;
                let size = match args["size"].as_str() {
                    None | Some("fit") => None,
                    Some(s) => Some(named_page_size(s).ok_or_else(|| {
                        let names: Vec<&str> = PAGE_SIZES.iter().map(|p| p.0).collect();
                        format!("`size` must be fit or one of {}", names.join(", "))
                    })?),
                };
                let size = size.map(|s| [s[0] as f32, s[1] as f32]);
                let path = crate::pages::images_to_pdf(paths, path, size).await.map_err(|e| e.to_string())?;
                Ok(json!({"path": path}))
            }
            .await
        }
        _ => return None,
    };
    Some(r)
}

/// Tools on one tab (or silent document): `pages_extract`, `split`,
/// `export`, `print_layout` and `comments_export`. `n` is its page count.
pub(crate) async fn run_with_tab(
    app: &tauri::AppHandle,
    name: &str,
    doc: DocId,
    tab_path: &str,
    n: u32,
    args: &Value,
    ctx: &CallCtx,
) -> Option<Result<Value, String>> {
    let a = app.clone();
    let r = match name {
        "pages_extract" => {
            async {
                let pages = page_indexes(&args["pages"], "pages", n)?;
                let path = path_arg(args, "path", ctx)?;
                check_overwrite(&path, overwrite(args))?;
                let path = crate::pages::pages_export(a, doc, pages, path).await.map_err(|e| e.to_string())?;
                Ok(json!({"path": path}))
            }
            .await
        }
        "split" => {
            async {
                let folder = path_arg(args, "folder", ctx)?;
                let parts = split_parts(args, &stem_of(tab_path), n)?;
                if !overwrite(args) {
                    for p in &parts {
                        check_overwrite(&format!("{folder}\\{}.pdf", p.name), false)?;
                    }
                }
                let files = crate::pages::pages_split(a, doc, parts, folder).await.map_err(|e| e.to_string())?;
                Ok(json!({"files": files}))
            }
            .await
        }
        "export" => {
            async {
                let pages = match &args["pages"] {
                    Value::Null => Vec::new(),
                    v => page_indexes(v, "pages", n)?,
                };
                let options = export_options(args, pages)?;
                let stem = stem_of(tab_path);
                let to = match options.format {
                    crate::export::Format::Png | crate::export::Format::Jpeg => {
                        let to = path_arg(args, "folder", ctx)?;
                        if !overwrite(args) {
                            let ext = if options.format == crate::export::Format::Jpeg { "jpg" } else { "png" };
                            let first = options.pages.first().copied().unwrap_or(0);
                            let f = crate::export::page_file(Path::new(&to), &stem, first, n, ext);
                            check_overwrite(&f.display().to_string(), false)?;
                        }
                        to
                    }
                    _ => {
                        let to = path_arg(args, "path", ctx)?;
                        check_overwrite(&to, overwrite(args))?;
                        to
                    }
                };
                let progress = ctx.progress.clone();
                let canceller = a.clone();
                let watcher = stop_when_gone(ctx, move || {
                    use tauri::Manager;
                    canceller.state::<crate::export::ExportState>().cancel(doc);
                });
                let r = crate::export::run_export(&a, doc, to, stem, options, move |done, total| {
                    progress.report(done as u64, total as u64, &format!("page {done}"))
                })
                .await;
                watcher.abort();
                let r = r?;
                Ok(json!({"files": r.files, "complete": r.complete}))
            }
            .await
        }
        "print_layout" => {
            async {
                let options = print_options(args, pages_or_all(args, "pages", n)?)?;
                let path = path_arg(args, "path", ctx)?;
                if !path.to_lowercase().ends_with(".pdf") {
                    return Err("`path` must end in .pdf".into());
                }
                check_overwrite(&path, overwrite(args))?;
                let r = crate::print::print_save(a, doc, options, path).await?;
                const MAX: usize = 200;
                let round = |x: f64| (x * 100.0).round() / 100.0;
                let list: Vec<Value> = r
                    .sheets
                    .iter()
                    .take(MAX)
                    .map(|s| {
                        let pages: Vec<u32> = s.placed.iter().map(|p| p.page + 1).collect();
                        json!({"width": round(s.w), "height": round(s.h), "pages": pages})
                    })
                    .collect();
                let mut out = json!({"path": r.path, "sheets": r.sheets.len(), "sheet_list": list});
                if r.sheets.len() > MAX {
                    out["more"] = Value::from(r.sheets.len() - MAX);
                }
                Ok(out)
            }
            .await
        }
        "comments_export" => {
            async {
                let path = path_arg(args, "path", ctx)?;
                check_overwrite(&path, overwrite(args))?;
                let (format, scope) = data_format_and_scope(args, &path)?;
                let saved = if scope == "comments" && format == "xfdf" {
                    crate::exchange::comments_export(a, doc, path).await
                } else {
                    let f: edits_craft::xfdf::DataFormat =
                        serde_json::from_value(Value::from(format.as_str())).map_err(|e| e.to_string())?;
                    crate::exchange::form_data_export(a, doc, path, f, Some(scope == "both")).await
                }
                .map_err(|e| e.to_string())?;
                Ok(json!({"path": saved, "format": format, "scope": scope}))
            }
            .await
        }
        _ => return None,
    };
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_path_resolves_relative_and_keeps_absolute_and_unc() {
        let cwd = Path::new("C:\\work");
        assert_eq!(agent_path("out/a.pdf", Some(cwd), "path").unwrap(), "C:\\work\\out\\a.pdf");
        assert!(agent_path("a.pdf", None, "path").unwrap_err().contains("absolute"));
        assert_eq!(agent_path("C:/a//b.pdf", None, "path").unwrap(), "C:\\a\\b.pdf");
        assert_eq!(agent_path("\\\\server\\share\\\\a.pdf", None, "path").unwrap(), "\\\\server\\share\\a.pdf");
        assert_eq!(agent_path("/tmp//a.pdf", None, "path").unwrap(), "\\tmp\\a.pdf");
        assert_eq!(agent_path("", Some(cwd), "folder").unwrap_err(), "missing argument `folder`");
    }

    #[test]
    fn check_overwrite_refuses_existing_without_flag() {
        let f = std::env::temp_dir().join(format!("edits-files-ow-{}.txt", std::process::id()));
        std::fs::write(&f, b"x").unwrap();
        let p = f.display().to_string();
        assert!(check_overwrite(&p, false).unwrap_err().contains("overwrite"));
        assert!(check_overwrite(&p, true).is_ok());
        let _ = std::fs::remove_file(&f);
        assert!(check_overwrite(&p, false).is_ok());
    }

    #[test]
    fn page_indexes_validates_sorts_and_dedups() {
        assert_eq!(page_indexes(&json!([3, 1, 3]), "pages", 5).unwrap(), [0, 2]);
        assert!(page_indexes(&json!([0]), "pages", 5).unwrap_err().contains("out of range"));
        assert!(page_indexes(&json!([6]), "pages", 5).unwrap_err().contains("out of range"));
        assert!(page_indexes(&json!([]), "pages", 5).unwrap_err().contains("list of page numbers"));
        assert_eq!(pages_or_all(&json!({}), "pages", 3).unwrap(), [0, 1, 2]);
    }

    #[test]
    fn split_parts_from_every_and_ranges() {
        let p = split_parts(&json!({"every": 10}), "R", 21).unwrap();
        let names: Vec<&str> = p.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["R - 1-10", "R - 11-20", "R - 21-21"]);
        let p = split_parts(&json!({"ranges": [[1, 2], [5]]}), "R", 6).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[1].pages, [4]);
        assert!(split_parts(&json!({}), "R", 6).unwrap_err().contains("every"));
        assert!(split_parts(&json!({"every": 0}), "R", 6).unwrap_err().contains("whole number"));
        // A huge `every` (the fuzz's 2^53) is one part, not a step of 0.
        let p = split_parts(&json!({"every": 9007199254740992u64}), "R", 6).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].pages, vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(stem_of("C:\\x\\Report.PDF"), "Report");
        assert_eq!(stem_of("C:\\x\\notes.txt"), "notes.txt");
    }

    #[test]
    fn print_layout_args_validation_and_defaults() {
        let o = print_options(&json!({}), vec![0]).unwrap();
        assert_eq!((o.scale, o.per_sheet, o.paper, o.cut_marks), (100.0, 4, [595.28, 841.89], true));
        assert_eq!(o.content, "document-and-markups");
        assert_eq!(print_options(&json!({"layout": "poster"}), vec![0]).unwrap().scale, 200.0);
        assert!(print_options(&json!({"scale": 0}), vec![0]).unwrap_err().contains("scale"));
        assert!(print_options(&json!({"cols": 3}), vec![0]).unwrap_err().contains("cols"));
        assert!(print_options(&json!({"per_sheet": 2.5}), vec![0]).unwrap_err().contains("whole"));
        assert_eq!(print_options(&json!({"paper": "letter"}), vec![0]).unwrap().paper, [612.0, 792.0]);
        assert!(print_options(&json!({"paper": "b5"}), vec![0]).unwrap_err().contains("a4, a3"));
    }

    #[test]
    fn comments_export_infers_format_and_scope_from_extension() {
        let f = |a: Value, p: &str| data_format_and_scope(&a, p).unwrap();
        assert_eq!(f(json!({}), "a.xfdf"), ("xfdf".into(), "comments".into()));
        assert_eq!(f(json!({}), "a.csv"), ("csv".into(), "forms".into()));
        assert_eq!(f(json!({}), "a.dat"), ("xfdf".into(), "comments".into()));
        assert_eq!(f(json!({"scope": "both"}), "a.fdf"), ("fdf".into(), "both".into()));
        assert!(data_format_and_scope(&json!({"format": "pdf"}), "a.x").is_err());
    }

    #[test]
    fn export_args_accepts_markdown_alias_and_checks_dpi() {
        let o = export_options(&json!({"format": "markdown"}), vec![]).unwrap();
        assert_eq!(o.format, crate::export::Format::Md);
        assert_eq!((o.dpi, o.quality), (150, 90));
        assert!(export_options(&json!({"format": "png", "dpi": 10}), vec![]).unwrap_err().contains("dpi"));
        assert!(export_options(&json!({"format": "png", "dpi": 900}), vec![]).unwrap_err().contains("dpi"));
        assert!(export_options(&json!({"format": "gif"}), vec![]).unwrap_err().contains("png, jpeg"));
    }
}
