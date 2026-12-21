//! XFA forms (M25): `xfa-fixtures` writes dynamic XFA forms (with data, a
//! table over several pages, Arabic, protected, static and damaged ones),
//! and `xfa-check` converts each in its own process as the app does, checks
//! the copies (fields with the data's values, no XFA left, a value filled,
//! saved and read back, drawn by PDFium; Arabic text kept), then every file
//! of the corpus: each converts, is not a dynamic XFA form, or is refused,
//! and none crashes or hangs.

use std::path::{Path, PathBuf};
use std::time::Instant;

use edits_craft::xfa::{convert_file, samples};
use edits_edit::Session;
use edits_edit::forms::FieldValue;
use edits_edit::pdf::{FileSource, PdfFile};
use edits_edit::session::FieldView;

use crate::Res;
use crate::check::{password_for, pdf_files, run_child};

/// The default folder of the forms.
pub fn default_dir() -> PathBuf {
    PathBuf::from("corpus/files/xfa")
}

/// Writes the forms to `dir`, the damaged ones to `dir/bad`.
pub fn fixtures(dir: &Path) -> Res<bool> {
    let bad = dir.join("bad");
    std::fs::create_dir_all(&bad)?;
    let fields = samples::shell(&samples::fields_xdp());
    std::fs::write(dir.join("fields.pdf"), &fields)?;
    std::fs::write(dir.join("kinds.pdf"), samples::shell(&samples::kinds_xdp()))?;
    std::fs::write(dir.join("rows.pdf"), samples::shell(&samples::rows_xdp(60)))?;
    std::fs::write(dir.join("arabic.pdf"), samples::shell(&samples::arabic_xdp()))?;
    std::fs::write(dir.join("static.pdf"), samples::static_form())?;
    // Protected with a user password, written by edits' own Protect.
    let tmp = std::env::temp_dir().join(format!("edits-xfa-fixtures-{}.pdf", std::process::id()));
    std::fs::write(&tmp, &fields)?;
    let mut s = Session::open(&tmp)?;
    let set = edits_edit::Protection::Set {
        user: "pw".into(),
        owner: "".into(),
        permissions: edits_edit::pdf::crypt::Permissions::default(),
    };
    s.save_protected(&dir.join("protected-user-pw.pdf"), &set)?;
    drop(s);
    let _ = std::fs::remove_file(&tmp);

    let x = samples::fields_xdp();
    std::fs::write(bad.join("truncated.pdf"), samples::shell(&x[..x.len() / 2]))?;
    std::fs::write(bad.join("no-template.pdf"), samples::shell(""))?;
    std::fs::write(bad.join("empty.pdf"), samples::shell(&samples::empty_xdp()))?;
    let deep = format!("{}{}", "<subform>".repeat(5000), "</subform>".repeat(5000));
    std::fs::write(bad.join("deep.pdf"), samples::shell(&samples::xdp(&deep, "")))?;
    let huge = format!("<!--{}-->", "x".repeat(70 << 20));
    std::fs::write(bad.join("huge.pdf"), samples::shell(&samples::xdp(&huge, "")))?;
    println!("wrote fields, kinds, rows, arabic, static and protected-user-pw.pdf to {}", dir.display());
    println!("wrote truncated, no-template, empty, deep and huge.pdf to {}", bad.display());
    Ok(true)
}

struct Tally {
    failed: usize,
}

impl Tally {
    fn check(&mut self, ok: bool, what: impl std::fmt::Display) {
        println!("  {} {what}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            self.failed += 1;
        }
    }
}

fn temp() -> Res<PathBuf> {
    let d = std::env::temp_dir().join(format!("edits-xfa-check-{}", std::process::id()));
    std::fs::create_dir_all(&d)?;
    Ok(d)
}

fn has_xfa(path: &Path, pw: &str) -> bool {
    FileSource::open(path)
        .ok()
        .and_then(|s| PdfFile::open_with_password(s, pw.as_bytes()).ok())
        .is_some_and(|f| edits_edit::forms::has_xfa(&f))
}

fn field<'a>(all: &'a [FieldView], name: &str) -> Option<&'a FieldView> {
    all.iter().find(|f| f.field.name == name || f.field.name.ends_with(&format!(".{name}")))
}

/// Dark pixels PDFium draws inside `rect` (user space) of page 1 of `path`.
fn ink(path: &Path, rect: [f32; 4], page_h: f32) -> Res<usize> {
    use edits_core::{Engine, RenderSpec};
    let engine = Engine::start()?;
    let info = engine.open(path, None)?;
    let p = &info.pages[0];
    let tile = engine.render(
        RenderSpec {
            doc: info.doc,
            page: 0,
            page_w: p.w.round() as u32,
            page_h: p.h.round() as u32,
            x: rect[0].max(0.0) as u32,
            y: (page_h - rect[3]).max(0.0) as u32,
            w: (rect[2] - rect[0]).max(1.0) as u32,
            h: (rect[3] - rect[1]).max(1.0) as u32,
            rotation: 0,
        },
        0,
    )?;
    engine.close(info.doc);
    Ok(tile
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[3] > 200 && px[0] < 100 && px[1] < 100 && px[2] < 100)
        .count())
}

pub fn check(dir: &Path, corpus: &Path) -> Res<bool> {
    let mut t = Tally { failed: 0 };
    let tmp = temp()?;

    println!("Forms in {}, each in its own process", dir.display());
    let expect = [
        ("fields.pdf", 1, 3),
        ("kinds.pdf", 1, 7),
        ("rows.pdf", 2, 60),
        ("arabic.pdf", 1, 1),
        ("protected-user-pw.pdf", 1, 3),
    ];
    for (name, pages, fields) in expect {
        let (verdict, line) = run_child(&["xfa-file", &dir.join(name).display().to_string()]);
        let got_pages = number(&line, "pages=").unwrap_or(0.0) as usize;
        let got_fields = number(&line, "fields=").unwrap_or(0.0) as usize;
        t.check(
            verdict == "OK" && line.contains("converted") && got_pages >= pages && got_fields >= fields,
            format!("{name}: {line}"),
        );
    }
    let (verdict, line) = run_child(&["xfa-file", &dir.join("static.pdf").display().to_string()]);
    t.check(verdict == "OK" && line.contains("not-xfa"), format!("static.pdf is not converted: {line}"));
    for f in pdf_files(&dir.join("bad"))? {
        let (verdict, line) = run_child(&["xfa-file", &f.display().to_string()]);
        t.check(verdict == "REFUSED", format!("bad/{}: {line}", f.file_name().unwrap_or_default().to_string_lossy()));
    }

    println!("The copy of fields.pdf");
    let original = std::fs::read(dir.join("fields.pdf"))?;
    let copy = tmp.join("fields-copy.pdf");
    let start = Instant::now();
    let r = convert_file(&dir.join("fields.pdf"), "", &copy)?.ok_or("fields.pdf was not converted")?;
    println!(
        "  converted in {:.0} ms: {} pages, {} fields, {} warnings",
        start.elapsed().as_secs_f64() * 1000.0,
        r.pages,
        r.fields,
        r.warnings.len()
    );
    t.check(std::fs::read(dir.join("fields.pdf"))? == original, "the original is unchanged");
    t.check(!has_xfa(&copy, ""), "the copy has no XFA");
    let mut s = Session::open(&copy)?;
    let all = s.fields()?;
    let name = field(&all, "name").ok_or("no name field")?;
    t.check(
        name.field.value == FieldValue::Text("Ada Lovelace".into()),
        format!("name holds the data's value: {:?}", name.field.value),
    );
    t.check(
        field(&all, "country").is_some_and(|f| f.field.value == FieldValue::Choice(vec!["France".into()])),
        "country holds the data's choice",
    );
    t.check(
        field(&all, "agree").is_some_and(|f| matches!(f.field.value, FieldValue::State(Some(_)))),
        "agree is checked",
    );
    let (id, rect) = (name.field.obj, name.field.widgets[0].rect);
    s.set_field(id, FieldValue::Text("Grace Hopper".into()))?;
    let filled = tmp.join("filled.pdf");
    s.save(&filled)?;
    drop(s);
    let mut back = Session::open(&filled)?;
    let all = back.fields()?;
    t.check(
        field(&all, "name").is_some_and(|f| f.field.value == FieldValue::Text("Grace Hopper".into())),
        "a filled value is saved and read back",
    );
    drop(back);
    let page_h = 792.0;
    let dark = ink(&filled, rect, page_h)?;
    t.check(dark > 20, format!("PDFium draws the filled value ({dark} dark pixels in its box)"));

    println!("The copy of arabic.pdf");
    let acopy = tmp.join("arabic-copy.pdf");
    convert_file(&dir.join("arabic.pdf"), "", &acopy)?.ok_or("arabic.pdf was not converted")?;
    let mut s = Session::open(&acopy)?;
    let text: Vec<String> = s.paragraphs(0)?.into_iter().map(|p| p.text).collect();
    t.check(
        text.iter().any(|x| x.contains("الاسم الكامل")),
        format!("the Arabic heading is text in reading order: {text:?}"),
    );
    t.check(!text.iter().any(|x| x.contains('?')), "no character shown as ?");
    let all = s.fields()?;
    let name = field(&all, "name").ok_or("no name field")?;
    t.check(name.field.value == FieldValue::Text("محمد".into()), "the Arabic value is kept");
    let dark = ink(&acopy, name.field.widgets[0].rect, page_h)?;
    t.check(dark > 20, format!("PDFium draws the Arabic value ({dark} dark pixels)"));

    println!("The protected form");
    let pcopy = tmp.join("protected-copy.pdf");
    convert_file(&dir.join("protected-user-pw.pdf"), "pw", &pcopy)?.ok_or("not converted")?;
    t.check(Session::open(&pcopy).is_err(), "the copy needs the password");
    t.check(Session::open_with_password(&pcopy, "pw").is_ok(), "and opens with it");

    for (label, root) in [("Real forms", dir.join("real")), ("Corpus", corpus.to_path_buf())] {
        if !root.exists() {
            println!("{label}: {} not found", root.display());
            continue;
        }
        println!("{label} under {}", root.display());
        let files = pdf_files(&root)?;
        let (mut converted, mut not_xfa, mut refused, mut broke) = (0, 0, 0, 0);
        let mut slowest = (0.0f64, String::new());
        for f in &files {
            let (verdict, line) = run_child(&["xfa-file", &f.display().to_string()]);
            match verdict.as_str() {
                "OK" if line.contains("converted") => {
                    converted += 1;
                    if label == "Real forms" {
                        println!("  {}  {line}", f.file_name().unwrap_or_default().to_string_lossy());
                    }
                    let ms = number(&line, "ms=").unwrap_or(0.0);
                    if ms > slowest.0 {
                        slowest = (ms, f.display().to_string());
                    }
                }
                "OK" => not_xfa += 1,
                "REFUSED" => {
                    refused += 1;
                    println!("  {}  {line}", f.display());
                }
                _ => {
                    broke += 1;
                    println!("  {verdict} {}  {line}", f.display());
                }
            }
        }
        println!(
            "  {} files: {converted} converted, {not_xfa} not dynamic XFA, {refused} refused cleanly; slowest {:.0} ms ({})",
            files.len(),
            slowest.0,
            slowest.1
        );
        if label == "Real forms" {
            t.check(converted >= 3, format!("{converted} real forms converted"));
        }
        t.check(broke == 0, format!("{label}: {broke} crashed or hung"));
    }
    let _ = std::fs::remove_dir_all(&tmp);
    println!(
        "\n{}",
        if t.failed == 0 { "xfa-check: PASS".to_string() } else { format!("xfa-check: {} FAILED", t.failed) }
    );
    Ok(t.failed == 0)
}

fn number(s: &str, key: &str) -> Option<f64> {
    let i = s.find(key)? + key.len();
    s[i..].split_whitespace().next()?.parse().ok()
}

/// Child process: converts one file as the app would (this process is the
/// worker) and prints one line. The copy is kept at `keep` when given.
pub fn file(path: &Path, keep: Option<&Path>) -> Res<bool> {
    let pw = password_for(path).unwrap_or_default();
    let out = match keep {
        Some(k) => k.to_path_buf(),
        None => temp()?.join(format!("{}.pdf", std::process::id())),
    };
    // As the app: only a file whose catalog names XFA goes to the converter.
    if !has_xfa(path, &pw) {
        println!("OK not-xfa");
        return Ok(true);
    }
    let start = Instant::now();
    match convert_file(path, &pw, &out) {
        Ok(Some(r)) => {
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            println!("OK converted pages={} fields={} warnings={} ms={ms:.0}", r.pages, r.fields, r.warnings.len());
        }
        Ok(None) => println!("OK not-xfa"),
        Err(e) => println!("REFUSED {}", e.to_string().replace(['\n', '\r'], " ")),
    }
    if keep.is_none() {
        let _ = std::fs::remove_file(&out);
    }
    Ok(true)
}
