//! Small PDFs for tests here and in the crates built on this one (edits-craft's
//! form scripts, edits-bench). Not used by the app.

/// A PDF of the given objects (numbered from 1, in order, object 1 the
/// catalog) with a cross-reference table.
pub fn pdf_of(objs: &[(u32, String)]) -> Vec<u8> {
    let mut b = b"%PDF-1.7\n".to_vec();
    let mut offs = Vec::new();
    for (num, o) in objs {
        offs.push(b.len());
        b.extend_from_slice(format!("{num} 0 obj\n{o}\nendobj\n").as_bytes());
    }
    let x = b.len();
    b.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objs.len() + 1).as_bytes());
    for o in offs {
        b.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
    }
    b.extend_from_slice(
        format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF", objs.len() + 1).as_bytes(),
    );
    b
}

/// A one-page form of text fields: `in`, then calculated fields with the
/// given scripts as literal strings (each run, in order, when `in` changes).
pub fn calc_form_pdf(calcs: &[(&str, &str)]) -> Vec<u8> {
    let mut objs: Vec<(u32, String)> = Vec::new();
    let n = calcs.len() as u32 + 1;
    let refs: Vec<String> = (0..n).map(|i| format!("{} 0 R", 4 + i)).collect();
    objs.push((1, format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{}] >> >>", refs.join(" "))));
    objs.push((2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into()));
    objs.push((3, format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 400] /Annots [{}] >>", refs.join(" "))));
    let w = |i: u32, rest: String| {
        let y = 380 - 22 * i;
        format!("<< /Type /Annot /Subtype /Widget /FT /Tx /Rect [10 {} 200 {}] /P 3 0 R {rest} >>", y - 18, y)
    };
    objs.push((4, w(0, "/T (in)".into())));
    for (i, (name, script)) in calcs.iter().enumerate() {
        let i = i as u32 + 1;
        objs.push((4 + i, w(i, format!("/T ({name}) /AA << /C {} >>", js(script)))));
    }
    pdf_of(&objs)
}

/// A JavaScript action with `js` as a literal string (balanced brackets only).
fn js(js: &str) -> String {
    format!("<< /S /JavaScript /JS ({js}) >>")
}

/// A stream object holding `text`.
fn stream(text: &str) -> String {
    format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len())
}

/// A one-page form with scripts (M24): `qty` (whole numbers), `price`
/// (currency, its format a stream, default 5), `total` (the sum, read-only,
/// a field with a widget kid), `go` (a button setting qty to 1), `tax` (a
/// custom calculation using the document-level `twice`), `when` (a date),
/// `pct` (0 to 100), `loop` (a keystroke that never ends), `boom` (a
/// validation that throws), `reset` (a button resetting the form), `tick`
/// (a calculation counting its own runs into `count`) and `name` (plain).
/// Calculation order: total, tax, tick. Open action: an alert.
pub fn script_form_pdf() -> Vec<u8> {
    let w = |n: u32, rest: &str| {
        let y = 380 - 22 * n;
        format!("<< /Type /Annot /Subtype /Widget /Rect [10 {} 200 {}] /P 3 0 R {rest} >>", y - 18, y)
    };
    let num = |d: u32, cur: &str| {
        format!(
            "/AA << /K {} /F {} >>",
            js(&format!("AFNumber_Keystroke({d}, 0, 0, 0, \"{cur}\", true);")),
            js(&format!("AFNumber_Format({d}, 0, 0, 0, \"{cur}\", true);"))
        )
    };
    let objs: Vec<(u32, String)> = vec![
        (1, format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R 6 0 R 8 0 R 9 0 R 10 0 R 11 0 R 12 0 R 13 0 R 14 0 R 15 0 R 16 0 R 21 0 R] /DA (/Helv 0 Tf 0 g) /CO [6 0 R 9 0 R 15 0 R] >> /Names << /JavaScript 17 0 R >> /OpenAction {} >>", js("app.alert(\"hi\");"))),
        (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into()),
        (3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 400] /Annots [4 0 R 5 0 R 7 0 R 8 0 R 9 0 R 10 0 R 11 0 R 12 0 R 13 0 R 14 0 R 15 0 R 16 0 R 21 0 R] >>".into()),
        (4, w(0, &format!("/T (qty) /FT /Tx {}", num(0, "")))),
        (5, w(1, &format!("/T (price) /FT /Tx /DV (5) /AA << /K {} /F << /S /JavaScript /JS 20 0 R >> >>", js("AFNumber_Keystroke(2, 0, 0, 0, \"$\", true);")))),
        (6, format!("<< /T (total) /FT /Tx /Ff 1 /AA << /C {} /F {} >> /Kids [7 0 R] >>", js("AFSimple_Calculate(\"SUM\", new Array(\"qty\", \"price\"));"), js("AFNumber_Format(2, 0, 0, 0, \"$\", true);"))),
        (7, w(2, "/Parent 6 0 R")),
        (8, w(3, &format!("/T (go) /FT /Btn /Ff 65536 /A {}", js("this.getField(\"qty\").value = 1;")))),
        (9, w(4, &format!("/T (tax) /FT /Tx /AA << /C {} >>", js("event.value = twice(this.getField(\"total\").value) / 10;")))),
        (10, w(5, &format!("/T (when) /FT /Tx /AA << /K {} /F {} >>", js("AFDate_KeystrokeEx(\"mm/dd/yyyy\");"), js("AFDate_FormatEx(\"mm/dd/yyyy\");")))),
        (11, w(6, &format!("/T (pct) /FT /Tx /AA << /V {} >>", js("AFRange_Validate(true, 0, true, 100);")))),
        (12, w(7, &format!("/T (loop) /FT /Tx /AA << /K {} >>", js("while (true) {}")))),
        (13, w(8, &format!("/T (boom) /FT /Tx /AA << /V {} >>", js("throw new Error(\"boom\");")))),
        (14, w(9, &format!("/T (reset) /FT /Btn /Ff 65536 /A {}", js("this.resetForm();")))),
        (15, w(10, &format!("/T (tick) /FT /Tx /AA << /C {} >>", js("var c = this.getField(\"count\"); c.value = Number(c.value) + 1;")))),
        (16, w(11, "/T (count) /FT /Tx")),
        (17, "<< /Names [(lib) 18 0 R] >>".into()),
        (18, "<< /S /JavaScript /JS 19 0 R >>".into()),
        (19, stream("function twice(x){return 2*x;}")),
        (20, stream("AFNumber_Format(2, 0, 0, 0, \"$\", true);")),
        (21, w(12, "/T (name) /FT /Tx")),
    ];
    pdf_of(&objs)
}
