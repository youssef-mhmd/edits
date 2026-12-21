//! Form scripts (M24): `js-fixtures` writes forms with scripts, and
//! `js-check` runs them through `edits_craft::script` as the app does
//! (values, shown texts, refusals, the saved file, scripts that never end or
//! throw), then every corpus form with scripts in its own process.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use edits_craft::script::Scripts;
use edits_edit::Session;
use edits_edit::forms::{FieldKind, FieldValue, read_fields};
use edits_edit::pdf::{PdfFile, Ref};

use crate::Res;
use crate::check::{password_for, pdf_files, run_child};

/// Scripts that never end, recurse without end, build a huge string, backtrack
/// without end (stopped only by time), or do not parse.
const BAD: &[(&str, &str)] = &[
    ("loop", "for (;;) {}"),
    ("recurse", "function f(n) { return f(n + 1); } event.value = f(0);"),
    ("huge", "var s = \"x\"; while (true) s += s; event.value = s;"),
    ("slow", "event.value = /^(a+)+$/.test(\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa!\");"),
    ("syntax", "if \\( event.value = ;"),
];

/// Writes the forms to `dir`.
pub fn fixtures(dir: &Path) -> Res<bool> {
    std::fs::create_dir_all(dir)?;
    let calc = edits_edit::fixtures::script_form_pdf();
    std::fs::write(dir.join("calc.pdf"), &calc)?;
    std::fs::write(dir.join("bad.pdf"), edits_edit::fixtures::calc_form_pdf(BAD))?;
    // A copy marked as downloaded: the app asks before running its scripts.
    let internet = dir.join("internet.pdf");
    std::fs::write(&internet, &calc)?;
    let mut ads = internet.as_os_str().to_owned();
    ads.push(":Zone.Identifier");
    std::fs::write(&ads, "[ZoneTransfer]\r\nZoneId=3\r\n")?;
    println!("wrote calc.pdf, bad.pdf and internet.pdf (zone 3) to {}", dir.display());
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

/// A copy of `src` in the system's temp folder, opened as a session.
fn session_of(src: &Path) -> Res<Session> {
    let dir = std::env::temp_dir().join(format!("edits-js-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    let p = dir.join(format!("{n}-{}", src.file_name().and_then(|f| f.to_str()).unwrap_or("form.pdf")));
    std::fs::copy(src, &p)?;
    Ok(Session::open(&p)?)
}

fn id(s: &mut Session, name: &str) -> Res<Ref> {
    Ok(s.fields()?.iter().find(|f| f.field.name == name).ok_or(format!("no field {name}"))?.field.obj)
}

fn now(s: &mut Session, name: &str) -> (String, Option<String>) {
    match s.fields().ok().and_then(|v| v.into_iter().find(|f| f.field.name == name)) {
        Some(f) => (if let FieldValue::Text(t) = f.field.value { t } else { String::new() }, f.shown),
        None => (String::new(), None),
    }
}

fn text(t: &str) -> FieldValue {
    FieldValue::Text(t.into())
}

/// PDFium's pixels of calc.pdf's `total` box (page 400 pt square drawn at
/// 1 px per point; the box is [10 318 200 336]).
fn total_box(path: &Path) -> Res<Vec<u8>> {
    use edits_core::{Engine, RenderSpec};
    let engine = Engine::start()?;
    let info = engine.open(path, None)?;
    let tile = engine.render(
        RenderSpec {
            doc: info.doc,
            page: 0,
            page_w: 400,
            page_h: 400,
            x: 10,
            y: 400 - 336,
            w: 190,
            h: 18,
            rotation: 0,
        },
        0,
    )?;
    engine.close(info.doc);
    Ok(tile.rgba)
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

pub fn check(dir: &Path, corpus: &Path) -> Res<bool> {
    let mut t = Tally { failed: 0 };
    let calc = dir.join("calc.pdf");
    if !calc.exists() {
        return Err(format!("{} is missing: run edits-bench js-fixtures first", calc.display()).into());
    }

    println!("Scripts on {}", calc.display());
    let mut s = session_of(&calc)?;
    let mut js = Scripts::new(&mut s, "calc.pdf")?.ok_or("calc.pdf has no scripts")?;
    let mut times = Vec::new();
    let mut commit = |s: &mut Session, js: &mut Scripts, name: &str, v: &str| -> Res<edits_craft::script::Commit> {
        let f = id(s, name)?;
        let start = Instant::now();
        let c = js.commit(s, f, text(v))?;
        times.push(start.elapsed());
        Ok(c)
    };
    let opened = js.open(&mut s)?;
    t.check(opened.effects.alerts == ["hi"], format!("open action alerts {:?}", opened.effects.alerts));
    let qty = id(&mut s, "qty")?;
    t.check(!js.keystroke(&mut s, qty, "1", "a").rc, "a letter typed into a number field is refused");
    commit(&mut s, &mut js, "qty", "2")?;
    let c = commit(&mut s, &mut js, "price", "1,234.5")?;
    t.check(c.ok, "price 1,234.5 accepted");
    t.check(
        now(&mut s, "price") == ("1234.5".into(), Some("$1,234.50".into())),
        format!("price {:?}", now(&mut s, "price")),
    );
    t.check(
        now(&mut s, "total") == ("1236.5".into(), Some("$1,236.50".into())),
        format!("total {:?}", now(&mut s, "total")),
    );
    t.check(now(&mut s, "tax").0 == "247.3", format!("tax (document-level function) {:?}", now(&mut s, "tax").0));
    t.check(
        now(&mut s, "count").0 == "2",
        format!("calculations ran once per commit: count {}", now(&mut s, "count").0),
    );
    let c = commit(&mut s, &mut js, "pct", "150")?;
    t.check(!c.ok && now(&mut s, "pct").0.is_empty(), format!("pct 150 refused: {:?}", c.message));
    let c = commit(&mut s, &mut js, "when", "1/2/2026")?;
    t.check(c.ok && now(&mut s, "when").1.as_deref() == Some("01/02/2026"), format!("date {:?}", now(&mut s, "when")));
    t.check(!commit(&mut s, &mut js, "when", "not a date")?.ok, "a date that is not one refused");
    let go = id(&mut s, "go")?;
    js.button(&mut s, go)?;
    t.check(
        now(&mut s, "qty").0 == "1" && now(&mut s, "total").0 == "1235.5",
        format!("button: qty {:?}, total {:?}", now(&mut s, "qty").0, now(&mut s, "total").0),
    );
    s.undo()?;
    t.check(
        now(&mut s, "qty").0 == "2" && now(&mut s, "total").0 == "1236.5",
        "the button's change and its calculations undone in one step",
    );

    // Saved: /V raw, the appearance drawn with the shown text.
    let saved = dir.join("calc-saved.pdf");
    s.save(&saved)?;
    let f = PdfFile::open(std::fs::read(&saved)?)?;
    let total = read_fields(&f)?.into_iter().find(|x| x.name == "total").ok_or("total gone")?;
    t.check(total.value == text("1236.5"), format!("saved /V {:?}", total.value));
    // PDFium draws total's box as it draws "$1,236.50" set as a plain value, and not as "1236.5".
    let plain_with = |v: &str, out: &Path| -> Res<()> {
        let mut plain = session_of(&calc)?;
        let tid = id(&mut plain, "total")?;
        plain.set_fields(vec![edits_edit::session::FieldSet { id: tid, value: text(v), shown: None }])?;
        plain.save(out)?;
        Ok(())
    };
    let (formatted, raw) = (dir.join("calc-formatted.pdf"), dir.join("calc-raw.pdf"));
    plain_with("$1,236.50", &formatted)?;
    plain_with("1236.5", &raw)?;
    let box_px = |p: &Path| total_box(p);
    let (a, b, c) = (box_px(&saved)?, box_px(&formatted)?, box_px(&raw)?);
    let differ = |x: &[u8], y: &[u8]| {
        x.chunks(4).zip(y.chunks(4)).filter(|(p, q)| p.iter().zip(q.iter()).any(|(m, n)| m.abs_diff(*n) > 40)).count()
    };
    println!(
        "    total's box: {} pixels differ from \"$1,236.50\", {} from \"1236.5\"",
        differ(&a, &b),
        differ(&a, &c)
    );
    t.check(differ(&a, &b) < 10 && differ(&a, &c) > 20, "the saved appearance shows $1,236.50");
    let _ = std::fs::remove_file(&formatted);
    let _ = std::fs::remove_file(&raw);

    times.sort();
    let median = times.get(times.len() / 2).copied().unwrap_or_default();
    let worst = times.last().copied().unwrap_or_default();
    println!("  commits: median {:.1} ms, worst {:.1} ms over {}", ms(median), ms(worst), times.len());
    t.check(worst < Duration::from_millis(500), "every ordinary commit under 500 ms");

    println!("Scripts that fail, on bad.pdf");
    let bad = dir.join("bad.pdf");
    let mut s = session_of(&bad)?;
    let mut js = Scripts::new(&mut s, "bad.pdf")?.ok_or("bad.pdf has no scripts")?;
    let input = id(&mut s, "in")?;
    let before = crate::core_bench::private_mb();
    let start = Instant::now();
    let c = js.commit(&mut s, input, text("1"))?;
    let took = start.elapsed();
    let grew = crate::core_bench::private_mb() - before;
    println!("  first commit {:.0} ms; errors:", ms(took));
    for e in &c.effects.errors {
        println!("    {e}");
    }
    t.check(c.ok && now(&mut s, "in").0 == "1", "the value is kept");
    t.check(took < Duration::from_millis(2500), "back within the commit's 2 s budget");
    t.check(c.effects.errors.len() == BAD.len(), "each failing script is reported, the later ones still run");
    println!("  this process grew {grew:.1} MB (scripts run in a worker process)");
    t.check(grew < 50.0, "a script's memory stays out of this process");
    let start = Instant::now();
    let again = js.commit(&mut s, input, text("2"))?;
    println!("  second commit {:.0} ms", ms(start.elapsed()));
    t.check(again.effects.errors.is_empty(), "each failure reported once");
    t.check(start.elapsed() < Duration::from_millis(2500), "the second commit is bounded too");

    println!("Corpus forms with scripts under {}", corpus.display());
    let files = pdf_files(corpus)?;
    let (mut with, mut refused, mut bad_files, mut fields_run) = (0, 0, 0, 0usize);
    let mut slowest = (0.0f64, String::new());
    for f in &files {
        let Some(name) = f.to_str() else { continue };
        let (verdict, detail) = run_child(&["js-file", name]);
        match verdict.as_str() {
            "OK" => {
                if detail.contains("scripts=1") {
                    with += 1;
                    fields_run += field(&detail, "fields=").unwrap_or(0.0) as usize;
                    let w = field(&detail, "worst_ms=").unwrap_or(0.0);
                    if w > slowest.0 {
                        slowest = (w, f.display().to_string());
                    }
                }
            }
            "REFUSED" => refused += 1,
            _ => {
                bad_files += 1;
                println!("  {verdict} {}  {detail}", f.display());
            }
        }
    }
    println!(
        "  {} files: {with} with scripts ({fields_run} fields committed), {refused} refused cleanly, slowest commit {:.0} ms ({})",
        files.len(),
        slowest.0,
        slowest.1
    );
    t.check(bad_files == 0, format!("{bad_files} crashed or hung"));

    println!(
        "\n{}",
        if t.failed == 0 { "js-check: PASS".to_string() } else { format!("js-check: {} FAILED", t.failed) }
    );
    Ok(t.failed == 0)
}

fn field(s: &str, key: &str) -> Option<f64> {
    let i = s.find(key)? + key.len();
    s[i..].split_whitespace().next()?.parse().ok()
}

/// Child process: one file's scripts, as the app runs them on open and as
/// each text field is committed with its own value.
pub fn file(path: &Path) -> Res<bool> {
    let pw = password_for(path).unwrap_or_default();
    let opened = if pw.is_empty() { Session::open(path) } else { Session::open_with_password(path, &pw) };
    let mut s = match opened {
        Ok(s) => s,
        Err(e) => {
            println!("REFUSED {}", e.to_string().replace(['\n', '\r'], " "));
            return Ok(true);
        }
    };
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("form.pdf").to_string();
    let mut js = match Scripts::new(&mut s, &name) {
        Ok(Some(js)) => js,
        Ok(None) => {
            println!("OK scripts=0");
            return Ok(true);
        }
        Err(e) => {
            println!("REFUSED {}", e.replace(['\n', '\r'], " "));
            return Ok(true);
        }
    };
    let mut worst = 0.0f64;
    let mut timed = |f: &mut dyn FnMut() -> Result<(), String>| -> Result<(), String> {
        let t = Instant::now();
        let r = f();
        worst = worst.max(ms(t.elapsed()));
        r
    };
    timed(&mut || js.open(&mut s).map(|_| ()))?;
    timed(&mut || {
        js.shown(&mut s);
        Ok(())
    })?;
    let text_fields: Vec<(Ref, FieldValue)> = s
        .fields()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|f| f.field.kind == FieldKind::Text && !f.field.read_only)
        .take(200)
        .map(|f| (f.field.obj, f.field.value))
        .collect();
    for (id, v) in &text_fields {
        timed(&mut || js.commit(&mut s, *id, v.clone()).map(|_| ()))?;
    }
    println!("OK scripts=1 fields={} worst_ms={worst:.1}", text_fields.len());
    Ok(true)
}

/// The default folder of the forms.
pub fn default_dir() -> PathBuf {
    PathBuf::from("corpus/files/js")
}
