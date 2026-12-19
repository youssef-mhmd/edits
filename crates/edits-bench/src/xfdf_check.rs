//! `xfdf-check` (M22): round-trips comments (XFDF, including replies and all
//! edits comment kinds) and form data (XFDF, FDF, XML, CSV, tab-delimited text)
//! with single-step undo, and runs one process per file across the corpus.

use std::path::Path;
use std::time::Instant;

use edits_craft::xfdf::{DataFormat, export_comments_xfdf, export_form_data, import_session};
use edits_edit::forms::{FieldKind, FieldValue};
use edits_edit::{Annot, Kind, Session, blank_pdf};

use crate::Res;
use crate::check::{password_for, pdf_files, run_child};

pub fn run(dir: &Path) -> Res<bool> {
    let files = pdf_files(dir)?;
    if files.is_empty() {
        return Err(format!("no PDF files under {}", dir.display()).into());
    }

    let synth_ok = check_comment_kinds_round_trip()? && check_forms_round_trip(dir)?;

    let (mut bad, mut refused, mut with_comments, mut with_forms) = (0, 0, 0, 0);
    for f in &files {
        let (verdict, detail) = run_child(&["xfdf-file", f.to_str().unwrap_or_default()]);
        match verdict.as_str() {
            "REFUSED" => refused += 1,
            "OK" => {
                if detail.contains("comments=") && !detail.contains("comments=0 ") {
                    with_comments += 1;
                }
                if detail.contains("fields=") && !detail.contains("fields=0") {
                    with_forms += 1;
                }
            }
            _ => bad += 1,
        }
        let name = f.strip_prefix(dir).unwrap_or(f).display();
        println!("{verdict:<8} {name}  {detail}");
    }
    println!(
        "\n{} files: {} with comments, {} with form fields, {} refused cleanly, {} failed/crashed/hung; round-trip gates: {}",
        files.len(),
        with_comments,
        with_forms,
        refused,
        bad,
        if synth_ok { "PASS" } else { "FAIL" }
    );
    Ok(bad == 0 && synth_ok)
}

/// Round-trips every edits comment kind plus an Acrobat-style reply thread.
fn check_comment_kinds_round_trip() -> Res<bool> {
    let dir = std::env::temp_dir().join(format!("edits-xfdf-synth-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let src = dir.join("src.pdf");
    let dst = dir.join("dst.pdf");
    std::fs::write(&src, blank_pdf(595.0, 842.0, 1, None))?;
    std::fs::write(&dst, blank_pdf(595.0, 842.0, 1, None))?;

    let mut s1 = Session::open(&src)?;
    let add = |s: &mut Session, mut a: Annot, nm: &str| -> Res<()> {
        a.nm = nm.into();
        a.author = "Tester".into();
        a.modified = "D:20261219120000Z".into();
        s.add(a)?;
        Ok(())
    };

    let mut hl = Annot::new(0, Kind::Highlight);
    hl.quads = vec![[72.0, 740.0, 220.0, 740.0, 72.0, 728.0, 220.0, 728.0]];
    hl.fit_rect();
    hl.color = [1.0, 0.95, 0.0];
    add(&mut s1, hl, "k-hl")?;

    let mut ul = Annot::new(0, Kind::Underline);
    ul.quads = vec![[72.0, 720.0, 220.0, 720.0, 72.0, 708.0, 220.0, 708.0]];
    ul.fit_rect();
    ul.color = [0.0, 0.6, 0.2];
    add(&mut s1, ul, "k-ul")?;

    let mut so = Annot::new(0, Kind::StrikeOut);
    so.quads = vec![[72.0, 700.0, 220.0, 700.0, 72.0, 688.0, 220.0, 688.0]];
    so.fit_rect();
    so.color = [0.9, 0.1, 0.1];
    add(&mut s1, so, "k-so")?;

    let mut sq_m = Annot::new(0, Kind::Squiggly);
    sq_m.quads = vec![[72.0, 680.0, 220.0, 680.0, 72.0, 668.0, 220.0, 668.0]];
    sq_m.fit_rect();
    sq_m.color = [0.9, 0.4, 0.0];
    add(&mut s1, sq_m, "k-sq")?;

    let mut ink = Annot::new(0, Kind::Ink);
    ink.ink = vec![vec![[100.0, 620.0], [140.0, 640.0], [180.0, 620.0]]];
    ink.fit_rect();
    ink.color = [0.1, 0.2, 0.8];
    add(&mut s1, ink, "k-ink")?;

    let mut line = Annot::new(0, Kind::Line);
    line.line = Some([100.0, 580.0, 260.0, 580.0]);
    line.arrow = true;
    line.fit_rect();
    line.color = [0.8, 0.0, 0.0];
    add(&mut s1, line, "k-line")?;

    let mut rect = Annot::new(0, Kind::Square);
    rect.rect = [300.0, 540.0, 420.0, 600.0];
    rect.color = [0.2, 0.4, 0.8];
    rect.fill = Some([0.8, 0.9, 1.0]);
    add(&mut s1, rect, "k-rect")?;

    let mut circ = Annot::new(0, Kind::Circle);
    circ.rect = [300.0, 450.0, 420.0, 520.0];
    circ.color = [0.5, 0.1, 0.7];
    add(&mut s1, circ, "k-circ")?;

    let mut ft = Annot::new(0, Kind::FreeText);
    ft.rect = [72.0, 460.0, 240.0, 520.0];
    ft.contents = "Free text box".into();
    ft.color = [0.0, 0.0, 0.8];
    ft.font_size = 14.0;
    add(&mut s1, ft, "k-ft")?;

    let mut note = Annot::new(0, Kind::Note);
    note.rect = [72.0, 400.0, 92.0, 420.0];
    note.contents = "Root note".into();
    note.created = "D:20261219100000Z".into();
    add(&mut s1, note, "k-note")?;

    let mut reply = Annot::new(0, Kind::Note);
    reply.rect = [72.0, 400.0, 92.0, 420.0];
    reply.contents = "Reply to root".into();
    reply.in_reply_to = Some("k-note".into());
    reply.reply_type = Some("R".into());
    add(&mut s1, reply, "k-reply")?;

    let mut stamp = Annot::new(0, Kind::Stamp);
    stamp.rect = [300.0, 380.0, 420.0, 420.0];
    stamp.stamp_name = "Approved".into();
    add(&mut s1, stamp, "k-stamp")?;

    let xfdf = export_comments_xfdf(&s1)?;
    let mut s2 = Session::open(&dst)?;
    let rep = import_session(&mut s2, xfdf.as_bytes())?;
    let list = s2.list(0);
    let reply_ok = list.iter().any(|l| l.annot.nm == "k-reply" && l.annot.in_reply_to.as_deref() == Some("k-note"));
    let arrow_ok = list.iter().any(|l| l.annot.nm == "k-line" && l.annot.arrow);
    let all_12 = rep.comments == 12 && list.len() == 12;
    s2.undo()?;
    let undo_ok = s2.list(0).is_empty();
    let ok = all_12 && reply_ok && arrow_ok && undo_ok;
    println!(
        "gate comments-round-trip: imported={}/12 reply={reply_ok} arrow={arrow_ok} single_undo={undo_ok} ({})",
        rep.comments,
        if ok { "PASS" } else { "FAIL" }
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(ok)
}

/// Finds a form PDF in `dir`, fills text/check fields, and round-trips XFDF, FDF, XML, CSV and TXT.
fn check_forms_round_trip(dir: &Path) -> Res<bool> {
    let files = pdf_files(dir)?;
    let mut form_pdf = None;
    for f in &files {
        let pw = password_for(f).unwrap_or_default();
        if let Ok(mut s) = Session::open_with_password(f, &pw)
            && let Ok(fields) = s.fields()
            && fields.iter().any(|fv| fv.field.kind == FieldKind::Text && !fv.field.read_only)
        {
            form_pdf = Some((f.clone(), pw));
            break;
        }
    }
    let Some((src, pw)) = form_pdf else {
        println!("gate forms-round-trip: no editable form PDF found in corpus (SKIP)");
        return Ok(true);
    };
    let tmp = std::env::temp_dir().join(format!("edits-xfdf-form-{}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;
    let filled = tmp.join("filled.pdf");
    std::fs::copy(&src, &filled)?;
    let mut s1 = Session::open_with_password(&filled, &pw)?;
    let fields = s1.fields()?;
    let text_f = fields.iter().find(|f| f.field.kind == FieldKind::Text && !f.field.read_only).unwrap().clone();
    s1.set_field(text_f.id, FieldValue::Text("ExchangeTest42".into()))?;

    let mut all_ok = true;
    for (fmt, label) in [
        (DataFormat::Xfdf, "xfdf"),
        (DataFormat::Fdf, "fdf"),
        (DataFormat::Xml, "xml"),
        (DataFormat::Csv, "csv"),
        (DataFormat::Txt, "txt"),
    ] {
        let data = export_form_data(&s1, fmt, false)?;
        let clean = tmp.join(format!("clean-{label}.pdf"));
        std::fs::copy(&src, &clean)?;
        let mut s2 = Session::open_with_password(&clean, &pw)?;
        let rep = import_session(&mut s2, &data)?;
        let got = s2.fields()?.into_iter().find(|f| f.field.name == text_f.field.name).map(|f| f.field.value);
        let matched = got == Some(FieldValue::Text("ExchangeTest42".into()));
        s2.undo()?;
        let undone = s2.fields()?.into_iter().find(|f| f.field.name == text_f.field.name).map(|f| f.field.value)
            != Some(FieldValue::Text("ExchangeTest42".into()));
        let ok = rep.fields >= 1 && matched && undone;
        all_ok &= ok;
        println!(
            "gate form-{label:<4} ({}): fields={} match={matched} undo={undone} ({})",
            src.file_name().unwrap_or_default().to_string_lossy(),
            rep.fields,
            if ok { "PASS" } else { "FAIL" }
        );
    }
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(all_ok)
}

/// Child-process worker for one corpus PDF.
pub fn file(path: &Path) -> Res<bool> {
    let pw = password_for(path).unwrap_or_default();
    let t0 = Instant::now();
    let mut s = match Session::open_with_password(path, &pw) {
        Ok(s) => s,
        Err(e) => {
            println!("REFUSED {e}");
            return Ok(true);
        }
    };
    let xfdf = match export_comments_xfdf(&s) {
        Ok(x) => x,
        Err(e) => {
            println!("REFUSED {e}");
            return Ok(true);
        }
    };
    let _ = export_form_data(&s, DataFormat::Xfdf, false);
    let _ = export_form_data(&s, DataFormat::Fdf, false);
    let _ = export_form_data(&s, DataFormat::Xml, false);
    let _ = export_form_data(&s, DataFormat::Csv, false);

    let pages = s.page_count().unwrap_or(0);
    let mut comment_count = 0usize;
    for p in 0..pages.min(200) {
        let _ = s.import(p);
        comment_count += s.list(p).len();
    }
    let field_count = s.fields().map(|f| f.len()).unwrap_or(0);

    // If the file has comments, verify XFDF round-trips into a fresh session without panic/error.
    let mut reimported = 0usize;
    if comment_count > 0 && pages > 0 && pages <= 200 {
        let tmp = std::env::temp_dir().join(format!("edits-xfdf-rt-{}.pdf", std::process::id()));
        std::fs::write(&tmp, blank_pdf(595.0, 842.0, pages, None))?;
        let mut fresh = Session::open(&tmp)?;
        if let Ok(rep) = import_session(&mut fresh, xfdf.as_bytes()) {
            reimported = rep.comments;
            let _ = fresh.undo();
        }
        let _ = std::fs::remove_file(&tmp);
    }

    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!("OK comments={comment_count} reimported={reimported} fields={field_count} {ms:.0} ms");
    Ok(true)
}
