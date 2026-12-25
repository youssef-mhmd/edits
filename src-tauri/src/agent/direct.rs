//! Tools that run in Rust, on the engine and sessions: heavy reads that
//! never need the window. Geometry goes out in PDF points from the top-left
//! of the page as shown, pages numbered from 1.

use edits_core::PageSize;
use serde_json::{Value, json};

use super::rpc::{CallCtx, Content};
use super::tools::Tool;

/// Engine work for agents: after what is on screen, before the background index.
const PRIORITY: edits_core::Priority = 2400;
/// Largest page picture, either side.
const MAX_IMAGE: u32 = 2400;
/// Search answers this many matches at most.
const MAX_MATCHES: usize = 500;
/// Compare answers this many changes at most (the counts cover them all).
const MAX_CHANGES: usize = 500;
/// `page_text` over many pages stops before its answer, as sent (compact
/// JSON, `rpc::item`), passes this many bytes; at least one page is always
/// given, and `remaining` names the pages left out.
const MAX_TEXT_BYTES: usize = 80_000;

pub async fn run(app: &tauri::AppHandle, tool: &Tool, args: Value, ctx: CallCtx) -> Result<Content, String> {
    use tauri::Manager;
    match tool.name {
        "fonts" => {
            let list = crate::items::font_families().await;
            let list: Vec<Value> = list.into_iter().map(|(f, ar)| json!({"family": f, "arabic": ar})).collect();
            return Ok(Content::Json(Value::from(list)));
        }
        "compare" => return compare(app, &args, ctx).await.map(Content::Json),
        "signatures" => {
            let n = crate::state::load_signatures(app.clone()).as_array().map_or(0, Vec::len);
            return Ok(Content::Json(json!({"count": n, "note": "pass `signature` (from 1) to sign"})));
        }
        _ => {}
    }
    if let Some(r) = super::files::run_no_tab(tool.name, &args, &ctx).await {
        return r.map(Content::Json);
    }
    let tab = args["tab"].as_u64().ok_or("missing argument `tab`")? as u32;
    let (doc, tab_path) = app.state::<super::host::AgentState>().doc_and_path(tab)?;
    // Never a page with a paragraph's hole in it.
    let _reading = crate::textedit::begin_reading(app, doc).await?;
    let engine = app.state::<crate::AppState>().engine.clone();
    let e2 = engine.clone();
    let info = blocking(move || e2.info(doc).map_err(|e| e.to_string())).await?;
    let sizes = info.pages.clone();
    let n = info.page_count;
    if let Some(r) = super::files::run_with_tab(app, tool.name, doc, &tab_path, n, &args, &ctx).await {
        return r.map(Content::Json);
    }
    let page = |key: &str| -> Result<u32, String> {
        match args[key].as_u64() {
            Some(p) if p >= 1 && p <= n as u64 => Ok(p as u32 - 1),
            Some(p) => Err(format!("`{key}` {p} is out of range: pages are 1 to {n}")),
            None => Err(format!("missing argument `{key}`")),
        }
    };
    let a = app.clone();
    let mut out = match tool.name {
        "info" => {
            let props = crate::document::doc_properties(a.clone(), doc).await?;
            let security = crate::document::security_info(a.clone(), doc).await?;
            let fields = crate::forms::form_fields(a, doc).await.map(|f| f.len()).unwrap_or(0);
            let pages: Vec<Value> = sizes
                .iter()
                .enumerate()
                .map(|(i, s)| json!({"page": i + 1, "width": round(s.w as f64), "height": round(s.h as f64)}))
                .collect();
            json!({"tab": tab, "page_count": n, "pages": pages, "properties": json_of(&props)?,
                   "security": json_of(&security)?, "form_fields": fields})
        }
        "page_text" => match args["pages"].as_str() {
            // Many pages in one call (M14), up to a size cap.
            Some(spec) => {
                let list = parse_pages(spec, n)?;
                blocking(move || text_of_pages(&engine, doc, &list, &sizes, MAX_TEXT_BYTES)).await?
            }
            None => {
                let p = page("page").map_err(|e| format!("{e} (or give `pages`, e.g. \"1-14\" or \"all\")"))?;
                let t = blocking(move || engine.page_text(doc, p, PRIORITY).map_err(|e| e.to_string())).await?;
                json!({"page": p + 1, "lines": lines(&t.text, &t.boxes, sizes[p as usize])})
            }
        },
        "search" => {
            let query = args["query"].as_str().unwrap_or_default().to_owned();
            if query.trim().is_empty() {
                return Err("`query` is empty".into());
            }
            let opts = edits_core::SearchOptions {
                match_case: args["match_case"].as_bool().unwrap_or(false),
                whole_word: args["whole_word"].as_bool().unwrap_or(false),
                ..Default::default()
            };
            let matches = blocking(move || search(&engine, doc, n, &query, opts, &sizes)).await?;
            let truncated = matches.len() >= MAX_MATCHES;
            json!({"matches": matches, "truncated": truncated})
        }
        "outline" => {
            let mut v = json_of(&blocking(move || engine.outline(doc).map_err(|e| e.to_string())).await?)?;
            to_points(&mut v, &sizes, None);
            v
        }
        "links" => {
            let p = page("page")?;
            let mut v = json_of(&crate::linkedit::links_page(a, doc, p).await?)?;
            to_points(&mut v, &sizes, Some(p as usize));
            v
        }
        "page_image" => {
            let p = page("page")?;
            let s = sizes[p as usize];
            let (w, h) = picture_size(s, args["width"].as_f64(), args["dpi"].as_f64());
            let app = a.clone();
            let png = blocking(move || {
                // Scrolling in the window must not cancel what the agent waits for.
                let st = app.state::<super::host::AgentState>();
                let _known = st.rendering(doc, p, w, h);
                picture(&engine, doc, p, w, h)
            })
            .await?;
            return Ok(Content::Image { png });
        }
        "annotations" => {
            let mut v = match args.get("page").filter(|v| !v.is_null()) {
                Some(_) => json_of(&crate::edit::annots_page(a, doc, page("page")?).await?)?,
                None => json_of(&crate::edit::annots_all(a, doc).await?)?,
            };
            to_points(&mut v, &sizes, None);
            v
        }
        "fields" => {
            let mut v = json_of(&crate::forms::form_fields(a, doc).await?)?;
            to_points(&mut v, &sizes, None);
            v
        }
        "paragraphs" | "objects" | "items" => {
            let p = page("page")?;
            let mut v = match tool.name {
                "paragraphs" => json_of(&crate::textedit::paragraphs_page(a, doc, p).await?)?,
                "objects" => json_of(&crate::objedit::objects_page(a, doc, p).await?)?,
                _ => json_of(&crate::items::items_page(a, doc, p).await?)?,
            };
            to_points(&mut v, &sizes, Some(p as usize));
            if tool.name == "paragraphs"
                && let Some(f) = args["find"].as_str()
            {
                keep_with_text(&mut v, f);
            }
            json!({"page": p + 1, tool.name: v})
        }
        "properties" => json_of(&crate::document::doc_properties(a, doc).await?)?,
        "hidden_data" => json_of(&crate::document::hidden_data(a, doc).await?)?,
        "security" => json_of(&crate::document::security_info(a, doc).await?)?,
        "signatures_check" => {
            let list = crate::sign::signatures_check(a, doc).await?;
            let signed_count = list.iter().filter(|s| s.signed).count();
            let mut v = json_of(&list)?;
            to_points(&mut v, &sizes, None);
            json!({"count": list.len(), "signed_count": signed_count, "signatures": v})
        }
        "pdfa_check" => {
            let level = args["level"].as_str().map(String::from);
            pdfa_answer(crate::pdfa::pdfa_check(a, doc, level).await?)?
        }
        "accessibility_check" => {
            let mut res = a11y_answer(crate::a11y::a11y_check(a.clone(), doc).await?);
            if args["html"].as_bool() == Some(true) {
                res["html"] = Value::from(crate::a11y::report_html(a, doc).await?);
            }
            res
        }
        "redaction_audit" => {
            let report = crate::exchange::redaction_audit(a, doc).await?;
            let mut findings = json_of(&report.findings)?;
            to_points(&mut findings, &sizes, None);
            json!({
                "passed": report.passed,
                "covered_text": report.covered_text,
                "unapplied_marks": report.unapplied_marks,
                "hidden_under_white": report.hidden_under_white,
                "findings": findings,
            })
        }
        other => return Err(format!("`{other}` is not a Rust tool")),
    };
    if args["full"].as_bool() != Some(true) {
        shorten(tool.name, &mut out);
    }
    Ok(Content::Json(out))
}

/// `pdfa_check`'s answer: what agents need of each issue (the wording's
/// pattern and holes are the reader's, for translation), pages from 1, and
/// `declared` whole (`pdfa: null` says nothing is declared).
fn pdfa_answer(report: edits_craft::pdfa::PdfaReport) -> Result<Value, String> {
    let issues: Vec<Value> = report
        .issues
        .into_iter()
        .map(|i| {
            let mut o = json!({"clause": i.clause, "message": i.message, "fixable": i.fixable});
            if let Some(p) = i.page {
                o["page"] = Value::from(p + 1);
            }
            if let Some(obj) = i.object {
                o["object"] = Value::from(obj);
            }
            o
        })
        .collect();
    Ok(json!({
        "level": report.level,
        "passed": report.passed,
        "issue_count": issues.len(),
        "declared": json_of(&report.declared)?,
        "issues": issues,
    }))
}

/// `accessibility_check`'s answer: each rule's id, name, status, fix and
/// findings (pages from 1), leaving out what is empty and the reader's own
/// texts; `language` and `display_doc_title` always come.
fn a11y_answer(report: edits_craft::a11y::A11yReport) -> Value {
    let finding = |f: edits_craft::a11y::A11yFinding| {
        let mut o = json!({"message": f.message});
        if let Some(p) = f.page {
            o["page"] = Value::from(p + 1);
        }
        if let Some(obj) = f.object {
            o["object"] = Value::from(obj);
        }
        o
    };
    let rule = |r: edits_craft::a11y::A11yRule| {
        let mut o = json!({"id": r.id, "name": r.name, "status": r.status});
        if let Some(fix) = r.fix {
            o["fix"] = Value::from(fix);
        }
        if !r.findings.is_empty() {
            o["findings"] = r.findings.into_iter().map(finding).collect();
        }
        o
    };
    let categories: Vec<Value> = report
        .categories
        .into_iter()
        .map(|c| {
            json!({
                "id": c.id,
                "label": c.label,
                "passed": c.passed,
                "failed": c.failed,
                "manual": c.manual,
                "skipped": c.skipped,
                "rules": c.rules.into_iter().map(rule).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "passed": report.passed,
        "failed": report.failed,
        "manual": report.manual,
        "skipped": report.skipped,
        "language": report.language,
        "display_doc_title": report.display_doc_title,
        "categories": categories,
    })
}

/// Keeps the entries of `list` whose `text` has `find` in it (M14).
fn keep_with_text(list: &mut Value, find: &str) {
    if let Value::Array(l) = list {
        l.retain(|e| e["text"].as_str().is_some_and(|t| super::find::matches_text(t, find)));
    }
}

/// Listings are short unless the agent asks for `full`: rarely needed fields
/// go, and so do fields that are null, false or empty (M14).
fn shorten(tool: &str, v: &mut Value) {
    let list = match tool {
        "paragraphs" => v.get_mut("paragraphs"),
        "objects" => v.get_mut("objects"),
        "annotations" | "fields" | "links" => Some(v),
        _ => None,
    };
    let Some(Value::Array(list)) = list else { return };
    for e in list.iter_mut() {
        let Value::Object(o) = e else { continue };
        match tool {
            "paragraphs" => {
                for k in ["own_chars", "own_words", "pdf_font", "substitute", "spacing", "indent"] {
                    o.remove(k);
                }
                // One look: the paragraph's own fields say it.
                if o.remove("mixed") != Some(Value::Bool(true)) {
                    o.remove("spans");
                } else if let Some(Value::Array(spans)) = o.get_mut("spans") {
                    spans.iter_mut().for_each(short_span);
                }
                // One line: its key is the paragraph's id, its box the paragraph's.
                if o.get("lines").and_then(Value::as_array).is_some_and(|l| l.len() <= 1) {
                    o.remove("lines");
                }
            }
            "fields" => {
                for k in ["obj", "widgets", "font_size", "color", "align", "default", "keystroke", "scripts", "action"]
                {
                    o.remove(k);
                }
            }
            "annotations" => {
                for k in ["subtype", "modified"] {
                    o.remove(k);
                }
            }
            _ => {}
        }
        compact(o);
    }
}

/// A span as `{start, end, family, bold, italic, size, color, rise}`, rise only when raised or lowered.
fn short_span(s: &mut Value) {
    let look = s.get("look").cloned().unwrap_or(Value::Null);
    let mut o = serde_json::Map::new();
    for k in ["start", "end"] {
        o.insert(k.into(), s[k].clone());
    }
    for k in ["family", "bold", "italic", "size", "color"] {
        o.insert(k.into(), look[k].clone());
    }
    if look["rise"].as_f64().is_some_and(|r| r != 0.0) {
        o.insert("rise".into(), look["rise"].clone());
    }
    compact(&mut o);
    *s = Value::Object(o);
}

/// Drops the keys whose value is null, false, an empty string or an empty list.
fn compact(o: &mut serde_json::Map<String, Value>) {
    o.retain(|_, v| match v {
        Value::Null | Value::Bool(false) => false,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        _ => true,
    });
}

fn json_of<T: serde::Serialize>(v: &T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

/// The `compare` tool (M16): two documents, each a tab or a silent document,
/// compared as `compare_files` does; boxes in points of their own side's
/// page, pages from 1.
async fn compare(app: &tauri::AppHandle, args: &Value, ctx: CallCtx) -> Result<Value, String> {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tauri::Manager;
    let id = |key: &str| args[key].as_u64().map(|v| v as u32).ok_or(format!("missing argument `{key}`"));
    let st = app.state::<super::host::AgentState>();
    let old = st.doc_of(id("old")?)?;
    let new = st.doc_of(id("new")?)?;
    // Never a page with a paragraph's hole in it, on either side.
    let _r_new = crate::textedit::begin_reading(app, new).await?;
    let _r_old = if old == new { None } else { Some(crate::textedit::begin_reading(app, old).await?) };
    let engine = app.state::<crate::AppState>().engine.clone();
    // Stops when the agent goes.
    let stop = Arc::new(AtomicBool::new(false));
    let mut gone = ctx.gone.clone();
    let s2 = stop.clone();
    let watcher = tauri::async_runtime::spawn(async move {
        while !*gone.borrow() {
            if gone.changed().await.is_err() {
                return;
            }
        }
        s2.store(true, Ordering::Relaxed);
    });
    let progress = ctx.progress.clone();
    let e2 = engine.clone();
    let s3 = stop.clone();
    let r = blocking(move || {
        let old_sizes = e2.info(old).map_err(|e| e.to_string())?.pages;
        let new_sizes = e2.info(new).map_err(|e| e.to_string())?.pages;
        let r = crate::compare::run_compare(&e2, new, old, &s3, |done, total| {
            progress.report(done as u64, total as u64, &format!("page {done} of {total}"))
        })?;
        Ok((r, old_sizes, new_sizes))
    })
    .await;
    // The watcher ends with the call, not with the agent's connection.
    watcher.abort();
    let (r, old_sizes, new_sizes) = r?;
    if !r.complete {
        return Err("cancelled".into());
    }
    let pt = |sizes: &[PageSize], v: &crate::compare::RectView| -> Value {
        let s = sizes.get(v.page as usize).copied().unwrap_or(PageSize { w: 0.0, h: 0.0 });
        let [l, t, rt, b] = v.rect;
        json!([round((l * s.w) as f64), round((t * s.h) as f64), round((rt * s.w) as f64), round((b * s.h) as f64)])
    };
    let side = |sizes: &[PageSize], s: &crate::compare::SideView| -> Value {
        let mut o = json!({
            "text": s.text,
            "page": s.page + 1,
            "boxes": s.rects.iter().map(|v| pt(sizes, v)).collect::<Vec<_>>(),
        });
        if s.last_page != s.page {
            o["last_page"] = json!(s.last_page + 1);
        }
        if let Some(n) = &s.near {
            o["near"] = pt(sizes, n);
            if s.near_before {
                o["near_is_before"] = json!(true);
            }
        }
        o
    };
    let changes: Vec<Value> = r
        .changes
        .iter()
        .take(MAX_CHANGES)
        .map(|c| {
            json!({"kind": c.kind, "page": c.new.page + 1,
                   "old": side(&old_sizes, &c.old), "new": side(&new_sizes, &c.new)})
        })
        .collect();
    let pages = |v: &[u32]| v.iter().map(|p| p + 1).collect::<Vec<_>>();
    let mut out = json!({
        "inserted": r.inserted,
        "deleted": r.deleted,
        "replaced": r.replaced,
        "identical": r.changes.is_empty() && (r.old_words > 0 || r.new_words > 0),
        "words": {"old": r.old_words, "new": r.new_words},
        "changes": changes,
    });
    if r.changes.len() > MAX_CHANGES {
        out["more"] = json!(r.changes.len() - MAX_CHANGES);
    }
    if !r.no_text_old.is_empty() {
        out["no_text_old"] = json!(pages(&r.no_text_old));
    }
    if !r.no_text_new.is_empty() {
        out["no_text_new"] = json!(pages(&r.no_text_new));
    }
    if r.old_words == 0 && r.new_words == 0 {
        out["note"] = json!("neither document has text to compare: run ocr on scans first");
    }
    Ok(out)
}

async fn blocking<R: Send + 'static>(f: impl FnOnce() -> Result<R, String> + Send + 'static) -> Result<R, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

/// Pages from a list such as "1-14", "3,5,7-9" or "all" (pages from 1), as
/// indexes from 0, in the order given and each once.
pub fn parse_pages(spec: &str, n: u32) -> Result<Vec<u32>, String> {
    let bad = || format!("`pages` \"{spec}\" is not a page list: use e.g. \"1-14\", \"3,5,7-9\" or \"all\"");
    let spec = spec.trim();
    if spec.eq_ignore_ascii_case("all") {
        return Ok((0..n).collect());
    }
    let num = |t: &str| -> Result<u32, String> {
        let t = t.trim();
        if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        // Too many digits for a page number: out of range too.
        let p: u64 = t.parse().unwrap_or(u64::MAX);
        if p == 0 || p > n as u64 {
            return Err(format!("page {t} is out of range: pages are 1 to {n}"));
        }
        Ok(p as u32 - 1)
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for part in spec.split(',').map(str::trim) {
        if part.is_empty() {
            return Err(bad());
        }
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (num(a)?, num(b)?),
            None => (num(part)?, num(part)?),
        };
        if a > b {
            return Err(format!("`pages`: {}-{} runs backwards", a + 1, b + 1));
        }
        for p in a..=b {
            if seen.insert(p) {
                out.push(p);
            }
        }
    }
    Ok(out)
}

/// The text of `pages` (indexes), each as `page_text` gives one page.
fn text_of_pages(
    engine: &edits_core::Engine,
    doc: edits_core::DocId,
    pages: &[u32],
    sizes: &[PageSize],
    cap: usize,
) -> Result<Value, String> {
    gather_pages(pages, cap, |p| {
        let t = engine.page_text(doc, p, PRIORITY).map_err(|e| e.to_string())?;
        Ok(json!({"page": p + 1, "lines": lines(&t.text, &t.boxes, sizes[p as usize])}))
    })
}

/// Room kept for the answer's own fields (`remaining`, `next`, `note`).
const ENVELOPE: usize = 600;

/// `{pages: [read(p), ...]}` for `pages` in order, until the answer as sent
/// (compact JSON) would pass `cap` bytes. Then `remaining` lists the pages
/// left out as a page list ("7-9", "8,9,12"), `next` is the first of them
/// (from 1), and `note` says so. At least one page is always given.
fn gather_pages(
    pages: &[u32],
    cap: usize,
    mut read: impl FnMut(u32) -> Result<Value, String>,
) -> Result<Value, String> {
    let mut out = Vec::new();
    // `{"pages":[` and `]}`, and a comma between pages.
    let mut bytes = 12;
    let mut stop = None;
    for (i, &p) in pages.iter().enumerate() {
        let one = read(p)?;
        let len = one.to_string().len() + usize::from(i > 0);
        if i > 0 && bytes + len + ENVELOPE > cap {
            stop = Some(i);
            break;
        }
        bytes += len;
        out.push(one);
    }
    let mut v = json!({"pages": out});
    if let Some(i) = stop {
        let rest = page_list(&pages[i..]);
        v["remaining"] = Value::from(rest.clone());
        v["next"] = Value::from(pages[i] + 1);
        v["note"] = Value::from(format!(
            "The answer stopped before {} KB. Call again with pages \"{rest}\" (`remaining`) for the rest.",
            cap / 1000
        ));
    }
    Ok(v)
}

/// Page indexes as a page list from 1: runs of following pages as "7-9".
pub fn page_list(pages: &[u32]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < pages.len() {
        let mut j = i;
        while j + 1 < pages.len() && pages[j + 1] == pages[j] + 1 {
            j += 1;
        }
        parts.push(if j > i { format!("{}-{}", pages[i] + 1, pages[j] + 1) } else { (pages[i] + 1).to_string() });
        i = j + 1;
    }
    parts.join(",")
}

/// Every page searched, eight at a time so the render thread is never held long.
fn search(
    engine: &edits_core::Engine,
    doc: edits_core::DocId,
    n: u32,
    query: &str,
    opts: edits_core::SearchOptions,
    sizes: &[PageSize],
) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let pages: Vec<u32> = (0..n).collect();
    for chunk in pages.chunks(8) {
        let hits =
            engine.search_pages(doc, chunk.to_vec(), query.to_owned(), opts, PRIORITY).map_err(|e| e.to_string())?;
        for (p, ranges) in hits {
            let t = engine.page_text(doc, p, PRIORITY).map_err(|e| e.to_string())?;
            let chars: Vec<char> = t.text.chars().collect();
            for [a, b] in ranges {
                let (a, b) = (a as usize, (b as usize).min(chars.len()));
                let text: String = chars.get(a..b).map(|c| c.iter().collect()).unwrap_or_default();
                out.push(json!({"page": p + 1, "text": text,
                                "boxes": range_boxes(&t.boxes, &t.text, a, b, sizes[p as usize])}));
                if out.len() >= MAX_MATCHES {
                    return Ok(out);
                }
            }
        }
    }
    Ok(out)
}

/// A page picture's size: `width` pixels (default 1200), or at `dpi`; at most 2400 px a side.
fn picture_size(s: PageSize, width: Option<f64>, dpi: Option<f64>) -> (u32, u32) {
    let (pw, ph) = (s.w.max(1.0) as f64, s.h.max(1.0) as f64);
    let mut w = match (dpi, width) {
        (Some(d), _) => pw * d / 72.0,
        (None, Some(w)) => w,
        (None, None) => 1200.0,
    };
    w = w.clamp(16.0, MAX_IMAGE as f64);
    let mut h = w * ph / pw;
    if h > MAX_IMAGE as f64 {
        w *= MAX_IMAGE as f64 / h;
        h = MAX_IMAGE as f64;
    }
    (w.round().max(1.0) as u32, h.round().max(1.0) as u32)
}

/// A page as PNG, `w` x `h` pixels.
fn picture(engine: &edits_core::Engine, doc: edits_core::DocId, page: u32, w: u32, h: u32) -> Result<Vec<u8>, String> {
    let rgba = engine.render_page(doc, page, w, h, PRIORITY).map_err(|e| e.to_string())?;
    let img = image::RgbaImage::from_raw(w, h, rgba).ok_or("the page picture has the wrong size")?;
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(png.into_inner())
}

/// Turns a view from the commands (page fractions, pages from 0) into what
/// agents get: points, pages from 1. An object with a `page` uses that
/// page's size for everything inside it; `page` is the default.
///
/// It goes by key, so only views whose keys mean geometry come here: the
/// outline, links, annotations, fields, paragraphs, objects, items,
/// signatures and redaction findings. Numbers are scaled only in shapes
/// geometry has (`rect`, `line`, `box`, `rects`, `boxes`: four numbers or
/// lists of them; `ink`: points; `indent`: a number; `y`: a number beside
/// its own `page`); a scalar, string or null under those keys stays as it is.
/// Views with pages and no geometry (PDF/A, accessibility) are built
/// with pages from 1 instead (`pdfa_answer`, `a11y_answer`).
pub fn to_points(v: &mut Value, sizes: &[PageSize], page: Option<usize>) {
    match v {
        Value::Object(o) => {
            let own = o.get("page").and_then(Value::as_u64);
            let page = own.map(|p| p as usize).or(page);
            if let Some(p) = own {
                o.insert("page".into(), Value::from(p + 1));
            }
            let size = page.and_then(|p| sizes.get(p)).copied();
            for (k, x) in o.iter_mut() {
                match (k.as_str(), size) {
                    ("rect" | "line" | "box" | "rects" | "boxes", Some(s)) => scale_rects(x, s, sizes, page),
                    ("ink", Some(s)) => scale_points(x, s),
                    ("indent", Some(s)) => scale_num(x, s.w),
                    ("y", Some(s)) if own.is_some() => scale_num(x, s.h),
                    ("page", _) => {}
                    _ => to_points(x, sizes, page),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| to_points(x, sizes, page)),
        _ => {}
    }
}

fn scale_num(x: &mut Value, by: f32) {
    if let Some(n) = x.as_f64() {
        *x = Value::from(round(n * by as f64));
    }
}

/// Two decimals are plenty for points, and keep answers short.
fn round(n: f64) -> f64 {
    (n * 100.0).round() / 100.0
}

/// `[l, t, r, b]`, or a list of them; anything else is looked into.
fn scale_rects(x: &mut Value, s: PageSize, sizes: &[PageSize], page: Option<usize>) {
    match x {
        Value::Array(a) if a.len() == 4 && a.iter().all(Value::is_number) => {
            for (i, n) in a.iter_mut().enumerate() {
                scale_num(n, if i % 2 == 0 { s.w } else { s.h });
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|r| scale_rects(r, s, sizes, page)),
        _ => to_points(x, sizes, page),
    }
}

/// Strokes: lists of `[x, y]`.
fn scale_points(x: &mut Value, s: PageSize) {
    match x {
        Value::Array(a) if a.len() == 2 && a.iter().all(Value::is_number) => {
            scale_num(&mut a[0], s.w);
            scale_num(&mut a[1], s.h);
        }
        Value::Array(a) => a.iter_mut().for_each(|p| scale_points(p, s)),
        _ => {}
    }
}

/// Grows `acc` to take in character `i`'s box (all-zero boxes are inserted
/// spaces and line breaks).
fn take_box(acc: &mut Option<[f32; 4]>, boxes: &[f32], i: usize) {
    let Some(b) = boxes.get(4 * i..4 * i + 4) else { return };
    if b.iter().all(|v| *v == 0.0) {
        return;
    }
    *acc = Some(match *acc {
        None => [b[0], b[1], b[2], b[3]],
        Some(a) => [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])],
    });
}

fn points(r: [f32; 4], s: PageSize) -> [f64; 4] {
    let f = |v: f32, by: f32| round(v as f64 * by as f64);
    [f(r[0], s.w), f(r[1], s.h), f(r[2], s.w), f(r[3], s.h)]
}

/// A page's text as lines in reading order, each with its box in points.
pub fn lines(text: &str, boxes: &[f32], size: PageSize) -> Vec<Value> {
    let mut out = Vec::new();
    let mut line = String::new();
    let mut acc = None;
    let mut flush = |line: &mut String, acc: &mut Option<[f32; 4]>| {
        if !line.trim().is_empty() {
            out.push(serde_json::json!({"text": line.trim_end(), "box": acc.map(|r| points(r, size))}));
        }
        line.clear();
        *acc = None;
    };
    for (i, c) in text.chars().enumerate() {
        if c == '\n' {
            flush(&mut line, &mut acc);
        } else {
            line.push(c);
            take_box(&mut acc, boxes, i);
        }
    }
    flush(&mut line, &mut acc);
    out
}

/// The boxes (one per line) of characters `start..end`, in points.
pub fn range_boxes(boxes: &[f32], text: &str, start: usize, end: usize, size: PageSize) -> Vec<[f64; 4]> {
    range_fractions(boxes, text, start, end).into_iter().map(|r| points(r, size)).collect()
}

/// The boxes (one per line) of characters `start..end`, as page fractions.
pub fn range_fractions(boxes: &[f32], text: &str, start: usize, end: usize) -> Vec<[f32; 4]> {
    let mut out = Vec::new();
    let mut acc = None;
    for (i, c) in text.chars().enumerate().skip(start).take(end.saturating_sub(start)) {
        if c == '\n' {
            out.extend(acc.take());
        } else {
            take_box(&mut acc, boxes, i);
        }
    }
    out.extend(acc);
    out
}

/// Where `query` is on `page`: each match's boxes (one per line), as page
/// fractions, in reading order. For agents that name text instead of
/// drawing boxes (annotate, redact).
#[tauri::command]
pub async fn agent_find(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    doc: edits_core::DocId,
    page: u32,
    query: String,
) -> Result<Vec<Vec<[f32; 4]>>, String> {
    let reading = crate::textedit::begin_reading(&app, doc).await?;
    let engine = state.engine.clone();
    blocking(move || {
        let _reading = reading;
        let hits = engine
            .search_pages(doc, vec![page], query, edits_core::SearchOptions::default(), PRIORITY)
            .map_err(|e| e.to_string())?;
        let Some((_, ranges)) = hits.into_iter().next() else { return Ok(Vec::new()) };
        let t = engine.page_text(doc, page, PRIORITY).map_err(|e| e.to_string())?;
        Ok(ranges.into_iter().map(|[a, b]| range_fractions(&t.boxes, &t.text, a as usize, b as usize)).collect())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const LETTER: PageSize = PageSize { w: 612.0, h: 792.0 };
    const WIDE: PageSize = PageSize { w: 792.0, h: 612.0 };

    #[test]
    fn paragraphs_found_by_text_without_case_or_extra_spaces() {
        let mut v = json!([
            {"id": "0.1", "text": "Quarterly  Report"},
            {"id": "0.2", "text": "The report\ncovers it"},
            {"id": "0.3", "text": "مرحبا بالعالم"},
        ]);
        let mut a = v.clone();
        keep_with_text(&mut a, "REPORT covers");
        assert_eq!(a, json!([{"id": "0.2", "text": "The report\ncovers it"}]));
        keep_with_text(&mut v, "report");
        assert_eq!(v.as_array().unwrap().len(), 2);
        let mut ar = json!([{"id": "1", "text": "مرحبا بالعالم"}]);
        keep_with_text(&mut ar, "بالعالم");
        assert_eq!(ar.as_array().unwrap().len(), 1);
    }

    #[test]
    fn rects_scale_by_their_page() {
        let mut v = json!([
            {"page": 0, "rect": [0.0, 0.0, 1.0, 0.5], "id": 7},
            {"page": 1, "rect": [0.5, 0.5, 1.0, 1.0], "line": [0.0, 0.0, 1.0, 1.0]},
        ]);
        to_points(&mut v, &[LETTER, WIDE], None);
        assert_eq!(v[0]["page"], 1);
        assert_eq!(v[0]["rect"], json!([0.0, 0.0, 612.0, 396.0]));
        assert_eq!(v[0]["id"], 7);
        assert_eq!(v[1]["page"], 2);
        assert_eq!(v[1]["rect"], json!([396.0, 306.0, 792.0, 612.0]));
        assert_eq!(v[1]["line"], json!([0.0, 0.0, 792.0, 612.0]));
    }

    #[test]
    fn nested_lists_and_default_page() {
        let mut v = json!({"rects": [[0.0, 0.0, 0.5, 0.5]], "ink": [[[1.0, 1.0], [0.5, 0.25]]],
                           "lines": [{"rect": [0.0, 0.5, 1.0, 1.0]}], "indent": 0.1});
        to_points(&mut v, &[LETTER], Some(0));
        assert_eq!(v["rects"], json!([[0.0, 0.0, 306.0, 396.0]]));
        assert_eq!(v["ink"], json!([[[612.0, 792.0], [306.0, 198.0]]]));
        assert_eq!(v["lines"][0]["rect"], json!([0.0, 396.0, 612.0, 792.0]));
        assert!((v["indent"].as_f64().unwrap() - 61.2).abs() < 1e-3);
    }

    #[test]
    fn targets_get_page_numbers_and_points() {
        // A link's target names another page: its y is on that page.
        let mut v = json!({"rect": [0.0, 0.0, 1.0, 1.0], "target": {"kind": "page", "page": 1, "y": 0.5}});
        to_points(&mut v, &[LETTER, WIDE], Some(0));
        assert_eq!(v["rect"], json!([0.0, 0.0, 612.0, 792.0]));
        assert_eq!(v["target"]["page"], 2);
        assert_eq!(v["target"]["y"], 306.0);
    }

    #[test]
    fn page_out_of_range_leaves_geometry() {
        let mut v = json!({"page": 9, "rect": [0.5, 0.5, 1.0, 1.0]});
        to_points(&mut v, &[LETTER], None);
        assert_eq!(v["page"], 10);
        assert_eq!(v["rect"], json!([0.5, 0.5, 1.0, 1.0]));
    }

    fn sample() -> (String, Vec<f32>) {
        // "ab\ncd": a line at the top half, a line at the bottom half; '\n' has no box.
        let text = "ab\ncd".to_string();
        let b = vec![
            0.0, 0.0, 0.1, 0.1, // a
            0.1, 0.0, 0.2, 0.1, // b
            0.0, 0.0, 0.0, 0.0, // \n
            0.0, 0.5, 0.1, 0.6, // c
            0.1, 0.5, 0.3, 0.6, // d
        ];
        (text, b)
    }

    #[test]
    fn lines_have_text_and_boxes() {
        let (text, b) = sample();
        let l = lines(&text, &b, PageSize { w: 100.0, h: 100.0 });
        assert_eq!(l.len(), 2);
        assert_eq!(l[0]["text"], "ab");
        assert_eq!(l[1]["text"], "cd");
        let r: Vec<f64> = l[1]["box"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
        let want = [0.0, 50.0, 30.0, 60.0];
        for (a, b) in r.iter().zip(want) {
            assert!((a - b).abs() < 1e-3, "{r:?}");
        }
    }

    #[test]
    fn range_boxes_split_at_lines() {
        let (text, b) = sample();
        let r = range_boxes(&b, &text, 1, 4, PageSize { w: 100.0, h: 100.0 });
        assert_eq!(r.len(), 2);
        assert!((r[0][0] - 10.0).abs() < 1e-3 && (r[0][2] - 20.0).abs() < 1e-3);
        assert!((r[1][1] - 50.0).abs() < 1e-3 && (r[1][2] - 10.0).abs() < 1e-3);
    }

    #[test]
    fn short_paragraphs_leave_out_what_is_rarely_needed() {
        let look = json!({"pdf_font": "F1", "own": [1, 2, 3], "family": "Arial", "bold": true, "italic": false,
                          "size": 12.0, "color": [0, 0, 0], "rise": 0.0, "h_scale": 1.0});
        let mut v = json!({"page": 1, "paragraphs": [
            {"id": "0.1.0", "text": "a", "rect": [0, 0, 1, 1], "own_chars": "abcdefg", "pdf_font": "F1",
             "substitute": null, "refused": null, "mixed": false, "edited": false, "bold": false,
             "spans": [{"start": 0, "end": 1, "look": look}], "lines": [{"key": "0.1.0", "rect": [0, 0, 1, 1]}],
             "unsure": []},
            {"id": "0.2.0", "text": "ab", "mixed": true, "refused": "form",
             "spans": [{"start": 0, "end": 1, "look": look}, {"start": 1, "end": 2, "look": look}],
             "lines": [{"key": "0.2.0"}, {"key": "0.3.0"}]},
        ]});
        let mut full = v.clone();
        shorten("paragraphs", &mut v);
        let p = &v["paragraphs"][0];
        assert_eq!(p, &json!({"id": "0.1.0", "text": "a", "rect": [0, 0, 1, 1]}));
        let q = &v["paragraphs"][1];
        assert_eq!(q["refused"], "form");
        assert_eq!(q["lines"].as_array().unwrap().len(), 2);
        assert_eq!(
            q["spans"][1],
            json!({"start": 1, "end": 2, "family": "Arial", "bold": true, "size": 12.0,
                                          "color": [0, 0, 0]})
        );
        // Other tools' answers are left alone.
        shorten("items", &mut full);
        assert_eq!(full["paragraphs"][0]["own_chars"], "abcdefg");
    }

    #[test]
    fn short_fields_keep_their_value_and_boxes() {
        let mut v = json!([{"name": "f", "value": {"State": null}, "obj": [3, 0], "widgets": [{}], "required": false,
                            "boxes": [{"page": 1, "rect": [0, 0, 1, 1]}], "tooltip": ""}]);
        shorten("fields", &mut v);
        assert_eq!(v[0], json!({"name": "f", "value": {"State": null}, "boxes": [{"page": 1, "rect": [0, 0, 1, 1]}]}));
    }

    #[test]
    fn page_lists() {
        assert_eq!(parse_pages("all", 3).unwrap(), vec![0, 1, 2]);
        assert_eq!(parse_pages("1-3", 5).unwrap(), vec![0, 1, 2]);
        assert_eq!(parse_pages(" 3, 5,7-9 ", 9).unwrap(), vec![2, 4, 6, 7, 8]);
        assert_eq!(parse_pages("2,1-3", 5).unwrap(), vec![1, 0, 2]);
        assert!(parse_pages("0-2", 5).unwrap_err().contains("out of range"));
        assert!(parse_pages("1-9", 5).unwrap_err().contains("pages are 1 to 5"));
        assert!(parse_pages("3-1", 5).unwrap_err().contains("backwards"));
        assert!(parse_pages("x", 5).unwrap_err().contains("not a page list"));
        assert!(parse_pages("1,,2", 5).is_err());
        assert!(parse_pages("", 5).is_err());
        assert!(parse_pages("+3", 5).unwrap_err().contains("not a page list"));
        assert!(parse_pages("1-+3", 5).unwrap_err().contains("not a page list"));
        assert!(parse_pages("99999999999", 5).unwrap_err().contains("out of range"));
        assert!(parse_pages("1-4294967297", 5).unwrap_err().contains("out of range"));
    }

    #[test]
    fn page_lists_written_back() {
        assert_eq!(page_list(&[6, 7, 8]), "7-9");
        assert_eq!(page_list(&[7, 8, 11]), "8-9,12");
        assert_eq!(page_list(&[2, 4, 6, 7, 8]), "3,5,7-9");
        assert_eq!(page_list(&[4, 3]), "5,4");
        assert_eq!(page_list(&[]), "");
        for spec in ["3,5,7-9", "1-20", "12,2-4"] {
            assert_eq!(page_list(&parse_pages(spec, 20).unwrap()), spec);
        }
    }

    #[test]
    fn many_pages_stop_under_the_cap_as_sent() {
        // Pages of about 3 KB each, in a list with gaps.
        let read =
            |p: u32| Ok(json!({"page": p + 1, "lines": [{"text": "x".repeat(3000), "box": [1.5, 2.25, 3.0, 4.0]}]}));
        let pages = parse_pages("3,5,7-40", 40).unwrap();
        let v = gather_pages(&pages, 20_000, read).unwrap();
        let sent = serde_json::to_string(&v).unwrap();
        assert!(sent.len() <= 20_000, "{}", sent.len());
        let got = v["pages"].as_array().unwrap().len();
        assert!(got >= 5, "{got}");
        // What was given and what is left are the whole request, in order.
        let left = parse_pages(v["remaining"].as_str().unwrap(), 40).unwrap();
        assert_eq!(left, pages[got..]);
        assert_eq!(v["next"], pages[got] + 1);
        assert!(v["note"].as_str().unwrap().contains(v["remaining"].as_str().unwrap()));
        // Under the cap: everything, and no `remaining`.
        let v = gather_pages(&pages[..2], 20_000, read).unwrap();
        assert!(v.get("remaining").is_none() && v["pages"].as_array().unwrap().len() == 2);
        // One page over the cap alone is still given.
        let v = gather_pages(&pages, 100, read).unwrap();
        assert_eq!(v["pages"].as_array().unwrap().len(), 1);
        assert_eq!(v["remaining"], "5,7-40");
    }

    #[test]
    fn empty_text_gives_no_lines() {
        assert!(lines("", &[], LETTER).is_empty());
        assert!(range_boxes(&[], "", 0, 3, LETTER).is_empty());
    }

    #[test]
    fn pdfa_check_preserves_null_declared_and_one_based_pages() {
        use edits_craft::pdfa::{PdfaDeclared, PdfaIssue, PdfaReport};
        let issue = |page, object: Option<&str>, fixable| PdfaIssue {
            clause: "6.2.2",
            message: "m".into(),
            pattern: "x",
            value: Some("v".into()),
            values: vec![("{k}", "v".into())],
            page,
            object: object.map(String::from),
            fixable,
        };
        let report = PdfaReport {
            level: "PDF/A-2b",
            passed: false,
            declared: PdfaDeclared::default(),
            issues: vec![issue(Some(0), None, false), issue(None, Some("4 0 R"), true)],
        };
        let v = pdfa_answer(report).unwrap();
        assert_eq!(v["declared"]["pdfa"], Value::Null);
        assert!(v["declared"].as_object().unwrap().contains_key("pdfa"));
        assert_eq!(v["issue_count"], 2);
        let i0 = v["issues"][0].as_object().unwrap();
        assert_eq!((i0["page"].clone(), i0["fixable"].clone()), (json!(1), json!(false)));
        assert!(["object", "pattern", "value", "values"].iter().all(|k| !i0.contains_key(*k)));
        let i1 = v["issues"][1].as_object().unwrap();
        assert_eq!(i1["object"], "4 0 R");
        assert!(!i1.contains_key("page"));
    }

    #[test]
    fn a11y_check_omits_ui_fields_and_nulls() {
        use edits_craft::a11y::{A11yCategory, A11yFinding, A11yReport, A11yRule};
        let rule = |status, fix, findings| A11yRule {
            id: "r",
            category: "document",
            name: "n",
            description: "d",
            explanation: "e",
            status,
            fix,
            findings,
        };
        let found = A11yFinding { page: Some(0), object: None, message: "m".into(), pattern: "p", values: vec![] };
        let report = A11yReport {
            passed: 1,
            failed: 1,
            manual: 0,
            skipped: 0,
            language: None,
            display_doc_title: false,
            categories: vec![A11yCategory {
                id: "document",
                label: "Document",
                failed: 1,
                manual: 0,
                passed: 1,
                skipped: 0,
                rules: vec![rule("passed", None, vec![]), rule("failed", Some("title"), vec![found])],
            }],
        };
        let v = a11y_answer(report);
        assert_eq!(v["language"], Value::Null);
        assert!(v.as_object().unwrap().contains_key("language"));
        assert_eq!(v["display_doc_title"], false);
        let passed = v["categories"][0]["rules"][0].as_object().unwrap();
        assert!(["fix", "findings", "category", "description", "explanation"].iter().all(|k| !passed.contains_key(*k)));
        let f = v["categories"][0]["rules"][1]["findings"][0].as_object().unwrap();
        assert_eq!((f["page"].clone(), f["message"].clone()), (json!(1), json!("m")));
        assert!(["object", "pattern", "values"].iter().all(|k| !f.contains_key(*k)));
    }

    #[test]
    fn to_points_does_not_corrupt_non_geometry_keys() {
        let mut v = json!({"line": 42, "box": "MediaBox", "rect": null, "y": 100.0, "indent": {"a": 1}});
        let before = v.clone();
        to_points(&mut v, &[LETTER], Some(0));
        assert_eq!(v["line"], before["line"]);
        assert_eq!(v["box"], before["box"]);
        assert_eq!(v["rect"], Value::Null);
        assert_eq!(v["y"], 100.0, "`y` is scaled only beside its own `page`");
        assert_eq!(v["indent"], before["indent"]);
        let mut p = json!({"page": 0, "rect": [0.5, 0.5, 1.0, 1.0]});
        to_points(&mut p, &[LETTER], None);
        assert_eq!(p, json!({"page": 1, "rect": [306.0, 396.0, 612.0, 792.0]}));
    }
}
