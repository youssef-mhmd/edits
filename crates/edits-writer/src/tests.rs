// Test documents are built up field by field.
#![allow(clippy::field_reassign_with_default)]

use std::sync::Arc;

use super::*;
use model::*;

fn installed() -> Arc<Vec<FontFace>> {
    static F: OnceLock<Arc<Vec<FontFace>>> = OnceLock::new();
    F.get_or_init(|| Arc::new(edits_text::system::fonts())).clone()
}

fn text(s: &str) -> Node {
    Node::Text { text: s.into(), marks: vec![] }
}

fn para(s: &str) -> Node {
    Node::Paragraph { attrs: BlockAttrs::default(), content: vec![text(s)] }
}

fn cell(header: bool, s: &str) -> Node {
    if header {
        Node::TableHeader { attrs: CellAttrs::default(), content: vec![para(s)] }
    } else {
        Node::TableCell { attrs: CellAttrs::default(), content: vec![para(s)] }
    }
}

/// A small PNG.
fn png() -> Vec<u8> {
    let mut out = Vec::new();
    let img = image::RgbaImage::from_pixel(4, 3, image::Rgba([200, 30, 30, 255]));
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

/// One of every kind of node.
fn sample() -> File {
    let mut f = File::default();
    f.setup.footer.center = "{page} / {pages}".into();
    f.setup.header.left = "Report تقرير".into();
    f.setup.title_page = true;
    f.setup.number_headings = true;
    let bold = |s: &str| Node::Text {
        text: s.into(),
        marks: vec![
            Mark::Strong,
            Mark::Color { attrs: ColorAttrs { color: "#c00000".into() } },
            Mark::Size { attrs: SizeAttrs { size: 14.0 } },
            Mark::Font { attrs: FontAttrs { family: "Times New Roman".into() } },
        ],
    };
    f.content = Node::Doc {
        content: vec![
            Node::Heading { attrs: HeadingAttrs::default(), content: vec![text("Introduction")] },
            Node::Paragraph {
                attrs: BlockAttrs { align: Align::Justify, dir: None },
                content: vec![text("Plain "), bold("bold"), Node::HardBreak, text(" #set *x* $y$ \"q\" \\ ] [")],
            },
            Node::Heading {
                attrs: HeadingAttrs { level: 2, ..HeadingAttrs::default() }, content: vec![text("مقدمة")]
            },
            para("راجعت اللجنة التقرير السنوي قبل الاجتماع، وكانت النتائج متباينة."),
            Node::Paragraph { attrs: BlockAttrs::default(), content: vec![] },
            Node::BulletList {
                content: vec![
                    Node::ListItem { content: vec![para("one")] },
                    Node::ListItem {
                        content: vec![
                            para("two"),
                            Node::OrderedList {
                                attrs: ListAttrs { order: 3 },
                                content: vec![Node::ListItem { content: vec![para("nested")] }],
                            },
                        ],
                    },
                ],
            },
            Node::Table {
                content: vec![
                    Node::TableRow { content: vec![cell(true, "Item"), cell(true, "Q1"), cell(true, "Q2")] },
                    Node::TableRow {
                        content: vec![
                            Node::TableCell {
                                attrs: CellAttrs { colspan: 2, ..CellAttrs::default() },
                                content: vec![para("wide")],
                            },
                            cell(false, "3"),
                        ],
                    },
                ],
            },
            Node::Image {
                attrs: ImageAttrs { src: "p1".into(), caption: "A picture".into(), ..ImageAttrs::default() },
            },
            Node::Image { attrs: ImageAttrs { src: "missing".into(), ..ImageAttrs::default() } },
            Node::PageBreak,
            Node::Heading { attrs: HeadingAttrs::default(), content: vec![text("Second page")] },
            Node::Unknown,
        ],
    };
    f.images.insert("p1".into(), Picture { name: "red.png".into(), data: png() });
    f
}

#[test]
fn every_kind_of_node_lays_out() {
    let f = sample();
    let mut d = Doc::new(installed());
    d.set_file(&f);
    let lay = d.layout().unwrap_or_else(|e| panic!("{e}\n{}", d.source_text()));
    assert_eq!(lay.pages.len(), 2, "{}", d.source_text());
    // Every block but the page break and the unknown node has a place.
    for (i, kind) in f.content.children().iter().enumerate() {
        let b = lay.blocks.get(i).copied().flatten();
        let placed = !matches!(kind, Node::PageBreak | Node::Unknown);
        assert_eq!(b.is_some(), placed, "block {i} {kind:?}: {b:?}");
    }
    assert_eq!(lay.blocks[0].unwrap().0, 0);
    assert_eq!(lay.blocks[10].unwrap().0, 1);
    // Blocks go down the page in order.
    let ys: Vec<f64> = lay.blocks[..8].iter().flatten().map(|b| b.1).collect();
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "{ys:?}");
    let pdf = d.pdf().unwrap();
    let s = String::from_utf8_lossy(&pdf);
    assert!(s.contains("/Outlines"), "bookmarks from headings");
    assert!(d.page_pixels(1, 0.5).is_some());
}

#[test]
fn markers_do_not_move_anything() {
    let f = sample();
    let mut d = Doc::new(installed());
    d.set_file(&f);
    d.layout().unwrap();
    let with: Vec<_> = (0..2).map(|i| d.page_pixels(i, 0.5).unwrap()).collect();
    let mut src = d.source_text().to_string();
    while let Some(i) = src.find("#metadata(") {
        let j = src[i..].find("<eb>").unwrap() + i + 4;
        src.replace_range(i..j, "");
    }
    d.source.replace(&src);
    d.layout().unwrap();
    for (i, w) in with.iter().enumerate() {
        assert!(*w == d.page_pixels(i, 0.5).unwrap(), "page {i} differs without markers");
    }
}

#[test]
fn edits_lay_out_again_and_change_only_their_pages() {
    let mut f = sample();
    let mut d = Doc::new(installed());
    d.set_file(&f);
    let a = d.layout().unwrap();
    if let Node::Doc { content } = &mut f.content {
        content[10] = Node::Heading { attrs: HeadingAttrs::default(), content: vec![text("Second page!")] };
    }
    d.set_content(&f.setup, &f.content);
    let b = d.layout().unwrap();
    assert_eq!(a.pages[0].hash, b.pages[0].hash);
    assert_ne!(a.pages[1].hash, b.pages[1].hash);
}

#[test]
fn hostile_text_stays_text() {
    let mut f = File::default();
    let nasty = [
        "#panic(\"x\")",
        "]\n\n#set page(fill: red)\n#[",
        "\"#",
        "\\",
        "$ x^2 $",
        "<label> @ref",
        "= heading",
        "- list",
        "// comment",
        "/* open",
        "`raw",
        "\u{0}\u{7}\u{202e}",
    ];
    f.content = Node::Doc { content: nasty.iter().map(|s| para(s)).collect() };
    f.setup.header.right = "{page}{pages}{x} #panic() ]".into();
    f.setup.title = "\"]#".into();
    let mut d = Doc::new(installed());
    d.set_file(&f);
    let lay = d.layout().unwrap_or_else(|e| panic!("{e}\n{}", d.source_text()));
    assert_eq!(lay.pages.len(), 1);
    assert!(lay.blocks.iter().all(|b| b.is_some()));
}

#[test]
fn bad_pictures_are_shown_as_missing() {
    let mut f = sample();
    f.images.insert("p1".into(), Picture { name: "x.png".into(), data: b"\x89PNG not really".to_vec() });
    let mut d = Doc::new(installed());
    d.set_file(&f);
    assert!(!d.picture_ok("p1"));
    d.layout().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(picture_size(&png()), Some((4, 3)));
}

#[test]
fn right_to_left_paragraphs_start_on_the_right() {
    let mut f = File::default();
    f.content = Node::Doc { content: vec![para("مرحبا بكم في التقرير"), para("Hello there")] };
    let mut d = Doc::new(installed());
    d.set_file(&f);
    d.layout().unwrap();
    let (w, h, px) = d.page_pixels(0, 1.0).unwrap();
    let dark = |x: u32, y: u32| px[((y * w + x) * 4) as usize] < 128 && px[((y * w + x) * 4 + 3) as usize] > 128;
    let rows: Vec<u32> = (0..h).filter(|&y| (0..w).any(|x| dark(x, y))).collect();
    let gap = rows.windows(2).find(|r| r[1] - r[0] > 3).map(|r| r[1]).unwrap();
    let ink = |y0: u32, y1: u32| {
        let xs: Vec<u32> = (y0..y1.min(h)).flat_map(|y| (0..w).filter(move |&x| dark(x, y))).collect();
        (*xs.iter().min().unwrap(), *xs.iter().max().unwrap())
    };
    let margin = (25.0 * 72.0 / 25.4) as i64;
    let (_, ar_right) = ink(rows[0], gap);
    let (en_left, _) = ink(gap, gap + 20);
    assert!((ar_right as i64 - (w as i64 - margin)).abs() <= 3, "{ar_right} vs {}", w as i64 - margin);
    assert!((en_left as i64 - margin).abs() <= 3, "{en_left} vs {margin}");
}
