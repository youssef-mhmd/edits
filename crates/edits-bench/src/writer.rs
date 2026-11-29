//! The document writer (M9): `edits-bench writer OUT_DIR [SECTIONS]`.
//!
//! Builds a report of Arabic and English sections (headings, justified
//! paragraphs, bold and italic, lists, tables with a heading row, pictures
//! with captions, header, footer and page numbers) through the writer's
//! model, saves it as `.edoc` and reads it back, exports the PDF and checks
//! it with PDFium (pages, bookmarks from headings, text), and times
//! one-word changes: layout again, plus the changed page drawn (the
//! preview). The edit-to-preview p95 must stay under 100 ms (PRD 8.6).

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use edits_core::Engine;
use edits_writer::model::*;
use edits_writer::{Doc, File};

use crate::Res;

const EN: &str = "The committee reviewed the annual report before the meeting, and the results were mixed: revenue rose by 12% while costs fell slightly, so the board approved the plan for next year. Several members asked for a clearer timeline, and the authors promised to provide one in the next release.";
const AR: &str = "راجعت اللجنة التقرير السنوي قبل الاجتماع، وكانت النتائج متباينة: ارتفعت الإيرادات بنسبة ١٢٪ بينما انخفضت التكاليف قليلاً، فوافق المجلس على خطة العام المقبل. وطلب عدد من الأعضاء جدولاً زمنياً أوضح، فوعد المؤلفون بتقديمه في الإصدار القادم.";
const MIX: &str = "يكتب الفريق تقاريره ببرنامج Microsoft Word ثم يحفظها بصيغة PDF ويرسلها إلى العملاء قبل 15 مارس 2026.";

fn t(s: &str) -> Node {
    Node::Text { text: s.into(), marks: vec![] }
}

fn tm(s: &str, marks: Vec<Mark>) -> Node {
    Node::Text { text: s.into(), marks }
}

fn p(content: Vec<Node>, align: Align) -> Node {
    Node::Paragraph { attrs: BlockAttrs { align, dir: None }, content }
}

fn h(level: u8, s: &str) -> Node {
    Node::Heading { attrs: HeadingAttrs { level, ..HeadingAttrs::default() }, content: vec![t(s)] }
}

fn cell(head: bool, s: &str) -> Node {
    let content = vec![p(vec![t(s)], Align::Start)];
    if head {
        Node::TableHeader { attrs: CellAttrs::default(), content }
    } else {
        Node::TableCell { attrs: CellAttrs::default(), content }
    }
}

fn table(rows: &[&[&str]]) -> Node {
    Node::Table {
        content: rows
            .iter()
            .enumerate()
            .map(|(i, r)| Node::TableRow { content: r.iter().map(|s| cell(i == 0, s)).collect() })
            .collect(),
    }
}

fn list(items: &[Vec<Node>], ordered: bool) -> Node {
    let content =
        items.iter().map(|i| Node::ListItem { content: vec![p(i.clone(), Align::Start)] }).collect::<Vec<_>>();
    if ordered { Node::OrderedList { attrs: ListAttrs::default(), content } } else { Node::BulletList { content } }
}

/// A bar chart as a PNG.
fn chart() -> Vec<u8> {
    let (w, h) = (480u32, 240u32);
    let mut px = vec![255u8; (w * h * 4) as usize];
    let bars = [(0.55, [37, 99, 235]), (0.8, [234, 88, 12]), (0.4, [22, 163, 74]), (0.95, [147, 51, 234])];
    for (i, (v, c)) in bars.iter().enumerate() {
        let x0 = 40 + i as u32 * 110;
        let top = h - 20 - ((h - 40) as f64 * v) as u32;
        for y in top..h - 20 {
            for x in x0..x0 + 70 {
                let k = ((y * w + x) * 4) as usize;
                px[k..k + 3].copy_from_slice(c);
            }
        }
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().expect("png header");
        wr.write_image_data(&px).expect("png data");
    }
    out
}

/// The report: `sections` sections of about two pages each.
pub fn report(sections: usize) -> File {
    let mut blocks = vec![
        p(
            vec![tm("Quarterly report", vec![Mark::Strong, Mark::Size { attrs: SizeAttrs { size: 28.0 } }])],
            Align::Center,
        ),
        p(
            vec![tm("تقرير الربع الأول", vec![Mark::Strong, Mark::Size { attrs: SizeAttrs { size: 24.0 } }])],
            Align::Center,
        ),
        p(vec![tm("Prepared for the board, March 2026", vec![Mark::Em])], Align::Center),
        Node::PageBreak,
    ];
    for i in 0..sections {
        let n = i + 1;
        if i % 2 == 0 {
            blocks.push(h(1, &format!("Section {n}: results")));
            for k in 0..3 {
                blocks.push(p(vec![t(&format!("{EN} (Paragraph {n}.{k}.)"))], Align::Justify));
            }
            blocks.push(p(
                vec![
                    t("Key points are in "),
                    tm("bold", vec![Mark::Strong]),
                    t(", terms in "),
                    tm("italics", vec![Mark::Em]),
                    t(", and one figure in "),
                    tm("red", vec![Mark::Color { attrs: ColorAttrs { color: "#c00000".into() } }]),
                    t("."),
                ],
                Align::Start,
            ));
            blocks.push(h(2, &format!("{n}.1 Actions")));
            blocks.push(list(
                &[
                    vec![t("Publish the revised timeline")],
                    vec![t("Assign "), tm("two analysts", vec![Mark::Strong]), t(" before March")],
                    vec![t("Review the budget in June")],
                ],
                false,
            ));
            blocks.push(table(&[
                &["Item", "Q1", "Q2", "Change"],
                &["Revenue", "1,200", "1,350", "+12%"],
                &["Costs", "800", "760", "-5%"],
                &["Margin", "400", "590", "+48%"],
            ]));
            blocks.push(Node::Image {
                attrs: ImageAttrs {
                    src: "chart".into(),
                    width: 60.0,
                    align: Align::Center,
                    caption: format!("Revenue by region, section {n}"),
                },
            });
            blocks.push(p(vec![t(&format!("{EN} (Paragraph {n}.3.)"))], Align::Justify));
        } else {
            blocks.push(h(1, &format!("القسم {n}: النتائج")));
            for k in 0..3 {
                blocks.push(p(vec![t(&format!("{AR} (فقرة {n}.{k})"))], Align::Justify));
            }
            blocks.push(p(vec![t(MIX)], Align::Start));
            blocks.push(h(2, &format!("{n}.1 الإجراءات")));
            blocks.push(list(
                &[
                    vec![t("نشر الجدول الزمني المعدّل")],
                    vec![t("تعيين "), tm("محللَين اثنين", vec![Mark::Strong]), t(" قبل شهر مارس")],
                    vec![t("مراجعة الميزانية في يونيو")],
                ],
                true,
            ));
            blocks.push(table(&[
                &["البند", "الربع ١", "الربع ٢", "التغير"],
                &["الإيرادات", "١٬٢٠٠", "١٬٣٥٠", "+١٢٪"],
                &["التكاليف", "٨٠٠", "٧٦٠", "-٥٪"],
            ]));
            blocks.push(Node::Image {
                attrs: ImageAttrs {
                    src: "chart".into(),
                    width: 55.0,
                    align: Align::Center,
                    caption: format!("الإيرادات حسب المنطقة، القسم {n}"),
                },
            });
            blocks.push(p(vec![t(&format!("{AR} (فقرة {n}.3)"))], Align::Justify));
        }
    }
    let mut f = File { content: Node::Doc { content: blocks }, ..File::default() };
    f.setup.header = Band {
        left: "Quarterly report".into(), center: String::new(), right: "تقرير الربع الأول".into()
    };
    f.setup.footer = Band { left: String::new(), center: "{page} / {pages}".into(), right: String::new() };
    f.setup.title_page = true;
    f.setup.title = "Quarterly report".into();
    f.images.insert("chart".into(), Picture { name: "chart.png".into(), data: chart() });
    f
}

/// The text node to change: the first one of block `b`.
fn text_of(f: &mut File, b: usize) -> Option<&mut String> {
    let Node::Doc { content } = &mut f.content else { return None };
    match content.get_mut(b)? {
        Node::Paragraph { content, .. } => match content.first_mut()? {
            Node::Text { text, .. } => Some(text),
            _ => None,
        },
        _ => None,
    }
}

fn stats(name: &str, mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    let q = |x: f64| v[((v.len() - 1) as f64 * x).round() as usize];
    println!("{name:<38} median {:6.1} ms   p95 {:6.1} ms", q(0.5), q(0.95));
    q(0.95)
}

pub fn run(out: &Path, sections: usize) -> Res<bool> {
    std::fs::create_dir_all(out)?;
    let installed = Arc::new(edits_text::system::fonts());
    let mut f = report(sections);
    let edoc = out.join("report.edoc");
    std::fs::write(&edoc, f.to_json())?;
    let back = File::from_json(&std::fs::read(&edoc)?)?;
    let mut ok = true;
    if back != f {
        println!("FAIL  the .edoc file does not read back the same");
        ok = false;
    }

    let t0 = Instant::now();
    let mut doc = Doc::new(installed);
    doc.set_file(&back);
    let lay = doc.layout()?;
    println!("cold layout                            {:6.1} ms   {} pages", ms(t0), lay.pages.len());
    for w in &lay.warnings {
        println!("warning: {w}");
    }

    // One-word changes in the middle (English and Arabic), and at the start.
    let blocks = f.content.children().len();
    let targets: Vec<usize> = [blocks / 2, blocks / 2 + blocks / (2 * sections.max(1)), 5]
        .into_iter()
        .filter(|&b| matches!(f.content.children().get(b), Some(Node::Paragraph { .. })))
        .collect();
    let mut prev = lay;
    let clean = f.content.clone();
    let (mut layout_ms, mut preview_ms) = (Vec::new(), Vec::new());
    for n in 0..30 {
        let b = targets[n % targets.len()];
        if let Some(s) = text_of(&mut f, b) {
            s.insert_str(0, if n % 2 == 0 { "Also " } else { "ثم " });
        }
        let t = Instant::now();
        doc.set_content(&f.setup, &f.content);
        let lay = doc.layout()?;
        layout_ms.push(ms(t));
        // The preview: the changed page in view, drawn at 1.5 px a point.
        let page = lay.blocks.get(b).copied().flatten().map(|x| x.0 as usize).unwrap_or(0);
        let changed = prev.pages.get(page).is_none_or(|p| p.hash != lay.pages[page].hash);
        if changed {
            let _ = doc.page_pixels(page, 1.5);
        }
        preview_ms.push(ms(t));
        prev = lay;
    }
    stats("one word changed: layout", layout_ms);
    let p95 = stats("one word changed: layout + page drawn", preview_ms);
    if p95 > 100.0 {
        println!("FAIL  edit-to-preview p95 {p95:.1} ms is over 100 ms (PRD 8.6)");
        ok = false;
    }

    // The sample is saved and exported without the timing edits.
    f.content = clean;
    doc.set_content(&f.setup, &f.content);
    prev = doc.layout()?;

    let t = Instant::now();
    let pdf = doc.pdf()?;
    println!("PDF export                             {:6.1} ms   {} KB", ms(t), pdf.len() / 1024);
    let pdf_path = out.join("report.pdf");
    std::fs::write(&pdf_path, &pdf)?;
    std::fs::write(out.join("report.edoc"), f.to_json())?;

    // The PDF as PDFium sees it.
    let engine = Engine::start()?;
    let info = engine.open(&pdf_path, None)?;
    let pages = prev.pages.len();
    if info.page_count as usize != pages {
        println!("FAIL  PDFium sees {} pages, the layout has {pages}", info.page_count);
        ok = false;
    }
    let headings =
        f.content.children().iter().filter(|n| matches!(n, Node::Heading { attrs, .. } if attrs.level == 1)).count();
    let outline = engine.outline(info.doc)?;
    let sub: usize = outline.iter().map(|o| o.children.len()).sum();
    println!("bookmarks                              {} top level, {sub} under them", outline.len());
    if outline.len() != headings {
        println!("FAIL  {} top-level bookmarks for {headings} headings", outline.len());
        ok = false;
    }
    let mut found = (false, false);
    for pg in 0..info.page_count {
        // Lines break anywhere: compare with every run of spaces as one.
        let text = engine.page_text(info.doc, pg, 0)?.text.split_whitespace().collect::<Vec<_>>().join(" ");
        found.0 |= text.contains("revenue rose by 12%");
        found.1 |= text.contains("التقرير السنوي");
    }
    if !(found.0 && found.1) {
        println!("FAIL  text not found in the PDF (English {}, Arabic {})", found.0, found.1);
        ok = false;
    }
    println!("wrote {} and {}", pdf_path.display(), out.join("report.edoc").display());
    println!("{}", if ok { "writer: OK" } else { "writer: FAILED" });
    Ok(ok)
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}
