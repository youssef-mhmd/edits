//! M9 spike: Typst as the writer's layout engine (PRD 8.6).
//!
//! `cargo run --release -p edits-writer --example spike [PAGES] [OUT.pdf]`
//! builds a report of about PAGES pages (Arabic and English paragraphs,
//! headings, tables, pictures, header, footer, page numbers), then times
//! a cold layout, one-word edits with layout again, and edit-to-preview
//! (layout plus a render of the edited page, or plus a whole PDF export).

use std::time::Instant;

use edits_writer::Doc;

const EN: &str = "The committee reviewed the annual report before the meeting, and the results were mixed: revenue rose by 12% while costs fell slightly, so the board approved the plan for next year. Several members asked for a clearer timeline, and the authors promised to provide one in the next release.";
const AR: &str = "راجعت اللجنة التقرير السنوي قبل الاجتماع، وكانت النتائج متباينة: ارتفعت الإيرادات بنسبة ١٢٪ بينما انخفضت التكاليف قليلاً، فوافق المجلس على خطة العام المقبل. وطلب عدد من الأعضاء جدولاً زمنياً أوضح، فوعد المؤلفون بتقديمه في الإصدار القادم.";
const MIX: &str = "يكتب الفريق تقاريره ببرنامج Microsoft Word ثم يحفظها بصيغة PDF ويرسلها إلى العملاء قبل 15 مارس 2026، ويبلغ عدد الصفحات في كل تقرير نحو 40 صفحة.";

/// A report of about `pages` pages. Each section is about one page.
fn report(pages: usize) -> String {
    let mut s = String::from(
        r#"#set page(paper: "a4", margin: (x: 2.2cm, y: 2.5cm),
  header: context { if counter(page).get().first() > 1 [_Quarterly report_ #h(1fr) تقرير الربع الأول] },
  footer: context [#h(1fr) #counter(page).display("1 / 1", both: true) #h(1fr)])
#set text(font: ("Calibri", "Simplified Arabic", "IBM Plex Sans Arabic"), size: 11pt, lang: "en")
#set par(justify: true, leading: 0.7em, spacing: 1.1em)
#set heading(numbering: "1.1")
#show heading: set block(above: 1.4em, below: 0.8em)
#let ar(body) = { set text(lang: "ar", dir: rtl, font: ("Simplified Arabic", "IBM Plex Sans Arabic"), size: 13pt); body }

#align(center, text(22pt, weight: "bold")[Quarterly report / تقرير الربع الأول])
#outline()
"#,
    );
    for i in 0..pages {
        if i % 2 == 0 {
            s += &format!("\n= Section {} results\n\n", i + 1);
            for k in 0..4 {
                s += &format!("{EN} Paragraph {i}.{k}.\n\n");
            }
            s += "- Publish the revised timeline\n- Assign *two analysts* before March\n- Review the _budget_ in June\n\n";
            s += &format!(
                "#table(columns: (1fr, auto, auto), table.header([*Item*], [*Q1*], [*Q2*]), [Revenue], [1,200], [1,350], [Costs], [800], [760], [المجموع], [٤٠٠], [٥٩٠])\n\n#figure(image(\"pic.png\", width: 30%), caption: [Figure {i}])\n\n"
            );
        } else {
            s += &format!("\n#ar[\n= القسم {} النتائج\n\n", i + 1);
            for k in 0..4 {
                s += &format!("{AR} فقرة {i}.{k}.\n\n");
            }
            s += &format!(
                "{MIX}\n\n- نشر الجدول الزمني المعدّل\n- تعيين *محللَين اثنين* قبل شهر مارس\n- مراجعة الميزانية في يونيو\n\n"
            );
            s += "#table(columns: (1fr, auto, auto), table.header([*البند*], [*الربع ١*], [*الربع ٢*]), [الإيرادات], [١٬٢٠٠], [١٬٣٥٠], [التكاليف], [٨٠٠], [٧٦٠])\n]\n";
            s += "\n#pagebreak(weak: true)\n";
        }
    }
    s
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn stats(name: &str, mut v: Vec<f64>) {
    v.sort_by(|a, b| a.total_cmp(b));
    let p = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
    println!("{name:<34} median {:7.1} ms   p95 {:7.1} ms   max {:7.1} ms", p(0.5), p(0.95), v[v.len() - 1]);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let pages: usize = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(20);
    let out = args.get(2);

    let t = Instant::now();
    let mut doc = Doc::new(report(pages), &["Calibri", "Simplified Arabic"]);
    doc.add_file("pic.png", std::fs::read("src-tauri/icons/128x128@2x.png").expect("picture"));
    println!("fonts and world                    {:7.1} ms", ms(t));

    let t = Instant::now();
    let laid = doc.layout().expect("layout");
    println!("cold layout ({} pages)             {:7.1} ms", laid.pages.len(), ms(t));
    let t = Instant::now();
    let pdf = Doc::pdf(&laid).expect("pdf");
    println!("pdf export                         {:7.1} ms   ({} KB)", ms(t), pdf.len() / 1024);
    if let Some(o) = out {
        std::fs::write(o, &pdf).expect("write");
    }

    // Edits: change one word in a paragraph in the middle, in English and Arabic.
    let mut mid_en = doc.text().find(&format!("Paragraph {}.1.", (pages / 2) & !1)).expect("en");
    let mut mid_ar = doc.text().find(&format!("فقرة {}.1.", (pages / 2) | 1)).expect("ar");
    let first = doc.text().find("Paragraph 0.0.").expect("first");
    let mut lay = Vec::new();
    let mut lay_ar = Vec::new();
    let mut lay_first = Vec::new();
    let mut render = Vec::new();
    let mut with_pdf = Vec::new();
    let mut page_of_edit = 0;
    for n in 0..30 {
        let word = if n % 2 == 0 { "rose " } else { "grew " };
        let t = Instant::now();
        doc.edit(mid_en..mid_en, word);
        mid_ar += word.len();
        let laid = doc.layout().expect("layout");
        lay.push(ms(t));
        // The edited page: find it once by its text position.
        if n == 0 {
            page_of_edit = laid.pages.len() / 2;
        }
        let _ = Doc::render(&laid, page_of_edit, 1.5);
        render.push(ms(t));
        let t3 = Instant::now();
        let _ = Doc::pdf(&laid).expect("pdf");
        with_pdf.push(lay[lay.len() - 1] + ms(t3));

        let t = Instant::now();
        doc.edit(mid_ar..mid_ar, if n % 2 == 0 { "جدا " } else { "حقا " });
        let _ = doc.layout().expect("layout");
        lay_ar.push(ms(t));

        let t = Instant::now();
        doc.edit(first..first, "x ");
        mid_en += 2;
        mid_ar += 2;
        let _ = doc.layout().expect("layout");
        lay_first.push(ms(t));
    }
    let laid = doc.layout().expect("layout");
    let mut one = Vec::new();
    for n in 0..20 {
        let t = Instant::now();
        let _ = Doc::render(&laid, n % laid.pages.len(), 1.5);
        one.push(ms(t));
    }
    stats("render one page at 1.5 px/pt", one);
    stats("edit English word, layout", lay);
    stats("edit Arabic word, layout", lay_ar);
    stats("edit first paragraph, layout", lay_first);
    stats("edit + layout + render page", render);
    stats("edit + layout + whole PDF", with_pdf);
}
