//! Measuring (M23): `measure-fixtures` writes plans to measure on, and
//! `measure-check` checks values against what the plans draw, snapping,
//! measurements and scales written by the session and read back by PdfCraft
//! and PDFium, and the drawing's lines read on every corpus file (one process
//! each, as `craft-check` does).
//!
//! The plans are drawn at 1:50 on A3 (1 m is 20 mm on paper): walls are
//! paths whose corners are known in metres, so each reading has an exact
//! expected value.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use edits_craft::measure::{self as m, Kind, Point};
use edits_edit::{Annot, Measure, MeasureKind, Session, Viewport};
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};

use crate::Res;
use crate::check::{password_for, pdf_files, run_child};

/// Points in one metre at 1:50 (20 mm of paper).
const M: f64 = 20.0 * 72.0 / 25.4;
/// Where the plan's origin (0 m, 0 m) is on the page, in points.
const ORIGIN: (f64, f64) = (80.0, 80.0);
const A3: (f64, f64) = (1190.55, 841.89);

/// A point of the plan in metres, on the page in points.
fn at(x: f64, y: f64) -> Point {
    [ORIGIN.0 + x * M, ORIGIN.1 + y * M]
}

/// Rooms: name and corners in metres.
const ROOMS: &[(&str, &[(f64, f64)])] = &[
    ("Living", &[(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)]),
    ("Kitchen", &[(6.0, 0.0), (10.0, 0.0), (10.0, 4.0), (6.0, 4.0)]),
    ("Bedroom", &[(0.0, 4.0), (4.5, 4.0), (4.5, 7.5), (0.0, 7.5)]),
    // An L-shaped hall: 5.5 by 3.5 with a 2 by 1.5 corner taken out.
    ("Hall", &[(4.5, 4.0), (10.0, 4.0), (10.0, 6.0), (8.0, 6.0), (8.0, 7.5), (4.5, 7.5)]),
];

/// 1:50 in metres, as a /Measure dictionary.
fn plan_measure(ratio: &str, metres_per_point: f64) -> lopdf::Dictionary {
    let nf = |u: &str, c: f64| {
        Object::Array(vec![Object::Dictionary(dictionary! {
            "Type" => "NumberFormat", "U" => Object::string_literal(u), "C" => c as f32, "D" => 100, "F" => "D",
        })])
    };
    dictionary! {
        "Type" => "Measure", "Subtype" => "RL", "R" => Object::string_literal(ratio),
        "X" => nf("m", metres_per_point), "D" => nf("m", 1.0), "A" => nf("sq m", 1.0),
    }
}

fn viewport(name: &str, bbox: [f64; 4], ratio: &str, metres_per_point: f64) -> Object {
    Object::Dictionary(dictionary! {
        "Type" => "Viewport",
        "BBox" => bbox.iter().map(|v| Object::Real(*v as f32)).collect::<Vec<_>>(),
        "Name" => Object::string_literal(name),
        "Measure" => plan_measure(ratio, metres_per_point),
    })
}

/// The plan's walls and labels as content.
fn plan_ops(offset: (f64, f64), scale: f64) -> Vec<Operation> {
    let p = |x: f64, y: f64| -> [Object; 2] {
        [((ORIGIN.0 + offset.0 + x * M * scale) as f32).into(), ((ORIGIN.1 + offset.1 + y * M * scale) as f32).into()]
    };
    let mut ops = vec![Operation::new("w", vec![1.5.into()]), Operation::new("RG", vec![0.into(), 0.into(), 0.into()])];
    for (_, corners) in ROOMS {
        for (i, &(x, y)) in corners.iter().enumerate() {
            let op = if i == 0 { "m" } else { "l" };
            ops.push(Operation::new(op, p(x, y).to_vec()));
        }
        ops.push(Operation::new("h", vec![]));
        ops.push(Operation::new("S", vec![]));
    }
    ops.push(Operation::new("BT", vec![]));
    ops.push(Operation::new("Tf", vec!["F1".into(), 11.into()]));
    for (name, corners) in ROOMS {
        let (x, y) = corners[0];
        let [px, py] = p(x + 0.3, y + 0.4);
        ops.push(Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), px, py]));
        ops.push(Operation::new("Tj", vec![Object::string_literal(*name)]));
    }
    ops.push(Operation::new("ET", vec![]));
    ops
}

struct Plan {
    doc: Document,
    page: lopdf::ObjectId,
}

fn plan(extra: Vec<Operation>) -> Plan {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
    let mut ops = plan_ops((0.0, 0.0), 1.0);
    ops.extend(extra);
    let content = doc.add_object(Stream::new(dictionary! {}, Content { operations: ops }.encode().unwrap_or_default()));
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content,
        "MediaBox" => vec![0.into(), 0.into(), (A3.0 as f32).into(), (A3.1 as f32).into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
    Plan { doc, page }
}

fn set_vp(p: &mut Plan, vps: Vec<Object>) -> Res<()> {
    let page = p.doc.get_object_mut(p.page)?.as_dict_mut()?;
    page.set("VP", Object::Array(vps));
    Ok(())
}

/// An Acrobat-style measurement: feet and inches at 1/4 in = 1 ft.
fn acrobat_measure() -> lopdf::Dictionary {
    // 1 pt is 4/72 ft.
    let ft_in = |first: &str, c: f64| {
        Object::Array(vec![
            Object::Dictionary(dictionary! {
                "Type" => "NumberFormat", "U" => Object::string_literal(first), "C" => c as f32, "F" => "T",
                "D" => 1, "SS" => Object::string_literal(""),
            }),
            Object::Dictionary(dictionary! {
                "Type" => "NumberFormat", "U" => Object::string_literal("in"), "C" => 12, "F" => "F", "D" => 8,
            }),
        ])
    };
    let one = |u: &str, c: f64| {
        Object::Array(vec![Object::Dictionary(dictionary! {
            "Type" => "NumberFormat", "U" => Object::string_literal(u), "C" => c as f32, "F" => "D", "D" => 100,
        })])
    };
    dictionary! {
        "Type" => "Measure", "Subtype" => "RL", "R" => Object::string_literal("1/4 in = 1 ft"),
        "X" => ft_in("ft", 4.0 / 72.0), "D" => ft_in("ft", 1.0), "A" => one("sq ft", 1.0),
    }
}

/// Writes the plans into `dir`.
pub fn fixtures(dir: &Path) -> Res<bool> {
    std::fs::create_dir_all(dir)?;
    let per_point = 1.0 / M;
    let whole = [0.0, 0.0, A3.0, A3.1];

    let mut p = plan(vec![]);
    set_vp(&mut p, vec![viewport("Ground floor 1:50", whole, "1:50", per_point)])?;
    p.doc.save(dir.join("floor-plan.pdf"))?;

    let p = plan(vec![]);
    let mut doc = p.doc;
    doc.save(dir.join("floor-plan-noscale.pdf"))?;

    // The plan at 1:50 on the left, a detail of the kitchen at 1:10 on the right.
    let mut detail = plan_ops((560.0, 0.0), 5.0);
    detail.retain(|o| o.operator != "Tj" && o.operator != "Tm");
    let mut p = plan(vec![
        Operation::new("q", vec![]),
        Operation::new("re", vec![560.into(), 0.into(), 640.into(), (A3.1 as f32).into()]),
        Operation::new("W", vec![]),
        Operation::new("n", vec![]),
    ]);
    let content_id = p.doc.get_dictionary(p.page)?.get(b"Contents")?.as_reference()?;
    let mut ops = Content::decode(&p.doc.get_object(content_id)?.as_stream()?.content)?.operations;
    ops.extend(detail);
    ops.push(Operation::new("Q", vec![]));
    p.doc.get_object_mut(content_id)?.as_stream_mut()?.set_content(Content { operations: ops }.encode()?);
    set_vp(
        &mut p,
        vec![
            viewport("Plan 1:50", [0.0, 0.0, 560.0, A3.1], "1:50", per_point),
            viewport("Kitchen 1:10", [560.0, 0.0, A3.0, A3.1], "1:10", per_point / 5.0),
        ],
    )?;
    p.doc.save(dir.join("plan-two-viewports.pdf"))?;

    // Measurements made elsewhere: a line, a polyline and a polygon in feet and inches.
    let mut p = plan(vec![]);
    let flat = |pts: &[Point]| {
        pts.iter().flat_map(|q| [Object::Real(q[0] as f32), Object::Real(q[1] as f32)]).collect::<Vec<_>>()
    };
    let rect_of = |pts: &[Point]| {
        let xs = pts.iter().map(|q| q[0]);
        let ys = pts.iter().map(|q| q[1]);
        let r = [
            xs.clone().fold(f64::MAX, f64::min) - 4.0,
            ys.clone().fold(f64::MAX, f64::min) - 4.0,
            xs.fold(f64::MIN, f64::max) + 4.0,
            ys.fold(f64::MIN, f64::max) + 4.0,
        ];
        r.iter().map(|v| Object::Real(*v as f32)).collect::<Vec<_>>()
    };
    let mut annots = Vec::new();
    let line = [at(0.0, 0.0), at(6.0, 0.0)];
    let poly = [at(0.0, 4.0), at(4.5, 4.0), at(4.5, 7.5)];
    let area = [at(6.0, 0.0), at(10.0, 0.0), at(10.0, 4.0), at(6.0, 4.0)];
    for (sub, it, key, pts, contents) in [
        ("Line", "LineDimension", "L", &line[..], "a wall"),
        ("PolyLine", "PolyLineDimension", "Vertices", &poly[..], "two walls"),
        ("Polygon", "PolygonDimension", "Vertices", &area[..], "kitchen"),
    ] {
        let d = dictionary! {
            "Type" => "Annot", "Subtype" => sub, "IT" => it, key => flat(pts), "Rect" => rect_of(pts),
            "C" => vec![0.into(), 0.4.into(), 0.8.into()], "Measure" => acrobat_measure(),
            "Contents" => Object::string_literal(contents), "F" => 4,
        };
        annots.push(Object::Reference(p.doc.add_object(d)));
    }
    p.doc.get_object_mut(p.page)?.as_dict_mut()?.set("Annots", Object::Array(annots));
    p.doc.save(dir.join("acrobat-measures.pdf"))?;
    println!("measure fixtures written to {}", dir.display());
    Ok(true)
}

/// A check's outcome, printed as it goes.
struct Tally {
    failed: usize,
}

impl Tally {
    fn check(&mut self, ok: bool, what: impl std::fmt::Display) {
        println!("  {} {what}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            self.failed += 1;
        }
    }
}

fn shown(path: &Path) -> Res<edits_craft::Shown> {
    Ok(edits_craft::open_bytes(Arc::new(std::fs::read(path)?), "")?)
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= b.abs() * 0.005 + 1e-9
}

/// Saved values: the file's numbers must keep the scale's figures.
fn exact(a: f64, b: f64) -> bool {
    (a - b).abs() <= b.abs() * 0.0005 + 1e-9
}

pub fn check(dir: &Path, corpus: &Path) -> Res<bool> {
    let mut t = Tally { failed: 0 };
    let plan = dir.join("floor-plan.pdf");
    if !plan.exists() {
        return Err(format!("{} is missing: run edits-bench measure-fixtures first", plan.display()).into());
    }

    println!("Values on {}", plan.display());
    let doc = shown(&plan)?;
    let scales = m::page_scales(&doc, 0);
    let vp = scales.at(at(1.0, 1.0)).ok_or("the plan's viewport is not found")?;
    let scale = vp.scale.clone().map_err(|e| format!("the plan's scale: {e}"))?;
    t.check(scale.ratio == "1:50" && scale.unit == "m", format!("plan scale read: {} in {}", scale.ratio, scale.unit));
    let wall = m::reading(Kind::Distance, &[at(0.0, 0.0), at(6.0, 0.0)], &scale)?;
    t.check(near(wall.value, 6.0), format!("living room wall 6 m reads {}", wall.label));
    for (name, corners) in ROOMS {
        let pts: Vec<Point> = corners.iter().map(|&(x, y)| at(x, y)).collect();
        let area: f64 = shoelace(corners);
        let perim: f64 =
            corners.iter().zip(corners.iter().cycle().skip(1)).map(|(a, b)| (b.0 - a.0).hypot(b.1 - a.1)).sum();
        let ra = m::reading(Kind::Area, &pts, &scale)?;
        let mut closed = pts.clone();
        closed.push(pts[0]);
        let rp = m::reading(Kind::Perimeter, &closed, &scale)?;
        t.check(near(ra.value, area), format!("{name} area {area:.2} m² reads {}", ra.label));
        t.check(near(rp.value, perim), format!("{name} perimeter {perim:.2} m reads {}", rp.label));
    }

    println!("Two scales on one page");
    let two = shown(&dir.join("plan-two-viewports.pdf"))?;
    let sc = m::page_scales(&two, 0);
    let left = sc.at([100.0, 100.0]).and_then(|v| v.scale.clone().ok());
    let right = sc.at([800.0, 100.0]).and_then(|v| v.scale.clone().ok());
    t.check(
        left.as_ref().is_some_and(|s| s.ratio == "1:50") && right.as_ref().is_some_and(|s| s.ratio == "1:10"),
        format!(
            "left reads {}, right reads {}",
            left.map_or("none".into(), |s| s.ratio),
            right.map_or("none".into(), |s| s.ratio)
        ),
    );
    let none = shown(&dir.join("floor-plan-noscale.pdf"))?;
    t.check(m::page_scales(&none, 0).at(at(1.0, 1.0)).is_none(), "a plan with no scale has none");

    println!("Snapping");
    let t0 = Instant::now();
    let g = m::geometry(&doc, 0)?;
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!("  lines read in {ms:.1} ms ({} segments)", g.segment_count());
    let mut worst: f64 = 0.0;
    let mut missed = 0;
    for (_, corners) in ROOMS {
        for &(x, y) in corners.iter() {
            let c = at(x, y);
            match g.snap([c[0] + 2.0, c[1] - 1.5], 6.0, m::SnapOptions::default())? {
                Some(s) => worst = worst.max((s.point[0] - c[0]).abs().max((s.point[1] - c[1]).abs())),
                None => missed += 1,
            }
        }
    }
    t.check(
        missed == 0 && worst <= 0.01,
        format!("every corner snaps to its end: worst {worst:.4} pt, {missed} missed"),
    );

    println!("Written by the session, read back");
    let work = std::env::temp_dir().join(format!("edits-measure-{}", std::process::id()));
    std::fs::create_dir_all(&work)?;
    let copy = work.join("plan.pdf");
    std::fs::copy(&plan, &copy)?;
    let mut s = Session::open(&copy)?;
    let dict = m::measure_bytes(&scale)?;
    let shapes: [(MeasureKind, Vec<Point>, f64); 3] = [
        (MeasureKind::Distance, vec![at(0.0, 0.0), at(10.0, 0.0)], 10.0),
        (MeasureKind::Perimeter, vec![at(0.0, 4.0), at(4.5, 4.0), at(4.5, 7.5)], 8.0),
        (MeasureKind::Area, ROOMS[3].1.iter().map(|&(x, y)| at(x, y)).collect(), shoelace(ROOMS[3].1)),
    ];
    for (kind, pts, _) in &shapes {
        s.add(measurement(*kind, pts, &scale, &dict)?)?;
    }
    s.save(&copy)?;
    let back = m::list(&*shown(&copy)?);
    for (kind, _, want) in &shapes {
        let got = back.measurements.iter().find(|x| x.reading.kind.name() == kind.name());
        t.check(
            got.is_some_and(|g| exact(g.reading.value, *want) && g.scale.ratio == "1:50"),
            format!(
                "{} saved and read by PdfCraft: {}",
                kind.name(),
                got.map_or("missing".into(), |g| format!("{} at {}", g.reading.label, g.scale.ratio))
            ),
        );
    }
    let mut s = Session::open(&copy)?;
    s.import(0)?;
    let kept = s.list(0).iter().filter(|l| l.annot.measure.is_some()).count();
    t.check(kept == 3, format!("edits reads {kept} of 3 measurements back"));
    t.check(render_differs(&plan, &copy)?, "PDFium draws the measurements and their captions");

    println!("Page scales");
    let mut s = Session::open(&copy)?;
    let s100 = m::parse_scale("1:100", 2)?;
    s.add_page_scale(
        0,
        Viewport {
            bbox: [0.0, 0.0, A3.0 as f32, A3.1 as f32],
            name: "1:100".into(),
            measure: m::measure_bytes(&s100)?,
        },
    )?;
    let shown_now = |s: &Session| -> Res<edits_craft::Shown> { Ok(edits_craft::open_session(s)?) };
    let now = m::page_scales(&*shown_now(&s)?, 0).at(at(1.0, 1.0)).and_then(|v| v.scale.clone().ok());
    t.check(now.as_ref().is_some_and(|x| x.ratio == "1:100"), "a scale set wins over the page's own");
    let listed = m::list(&*shown_now(&s)?);
    t.check(
        listed.measurements.iter().any(|x| x.reading.kind == Kind::Distance && near(x.reading.value, 10.0)),
        "measurements keep the scale they were made with",
    );
    s.undo()?;
    let after = m::page_scales(&*shown_now(&s)?, 0).at(at(1.0, 1.0)).and_then(|v| v.scale.clone().ok());
    t.check(after.is_some_and(|x| x.ratio == "1:50"), "undo takes the scale away");

    println!("Measurements from other apps");
    let other = m::list(&*shown(&dir.join("acrobat-measures.pdf"))?);
    for x in &other.measurements {
        println!("    {} {} ({})", x.reading.kind.name(), x.reading.label, x.scale.ratio);
    }
    for u in &other.unsupported {
        println!("    unsupported: {}", u.reason);
    }
    t.check(other.measurements.len() + other.unsupported.len() == 3, "all three are listed (read or with a reason)");
    let wall_ft = other.measurements.iter().find(|x| x.reading.kind == Kind::Distance);
    // 6 m at 1:50 is 340.16 pt; at 1/4 in = 1 ft that is 18 ft 10 1/4 in (18.9 ft).
    t.check(
        wall_ft.is_some_and(|x| near(x.reading.value, 6.0 * M * 4.0 / 72.0)),
        format!("the wall reads {}", wall_ft.map_or("nothing".into(), |x| x.reading.label.clone())),
    );
    let mut s = Session::open(&dir.join("acrobat-measures.pdf"))?;
    s.import(0)?;
    let read = s.list(0).iter().filter(|l| l.annot.measure.is_some()).count();
    t.check(read == 3, format!("edits reads {read} of 3 as measurements"));
    let _ = std::fs::remove_dir_all(&work);

    println!("Lines on every corpus file (one process each)");
    let files = pdf_files(corpus)?;
    let (mut bad, mut refused, mut pages_read, mut slowest) = (0, 0, 0usize, (0.0f64, String::new()));
    for f in &files {
        let (verdict, detail) = run_child(&["measure-file", f.to_str().unwrap_or_default()]);
        match verdict.as_str() {
            "OK" => {
                let n: usize = field(&detail, "pages=").unwrap_or(0.0) as usize;
                pages_read += n;
                let worst = field(&detail, "worst_ms=").unwrap_or(0.0);
                if worst > slowest.0 {
                    slowest = (worst, f.display().to_string());
                }
            }
            "REFUSED" => refused += 1,
            _ => {
                bad += 1;
                println!("  {verdict} {}  {detail}", f.display());
            }
        }
    }
    println!(
        "  {} files: {pages_read} pages read, {refused} refused cleanly, slowest page {:.0} ms ({})",
        files.len(),
        slowest.0,
        slowest.1
    );
    t.check(bad == 0, format!("{bad} crashed or hung"));

    println!(
        "\n{}",
        if t.failed == 0 { "measure-check: PASS".to_string() } else { format!("measure-check: {} FAILED", t.failed) }
    );
    Ok(t.failed == 0)
}

fn field(s: &str, key: &str) -> Option<f64> {
    let i = s.find(key)? + key.len();
    s[i..].split_whitespace().next()?.parse().ok()
}

fn shoelace(c: &[(f64, f64)]) -> f64 {
    c.iter().zip(c.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f64>().abs() / 2.0
}

/// A measurement as the app makes it (`src-tauri/src/measure.rs` `build`).
fn measurement(kind: MeasureKind, pts: &[Point], scale: &m::Scale, dict: &[u8]) -> Res<Annot> {
    let k = match kind {
        MeasureKind::Distance => Kind::Distance,
        MeasureKind::Perimeter => Kind::Perimeter,
        MeasureKind::Area => Kind::Area,
    };
    let r = m::reading(k, pts, scale)?;
    let mut a = Annot::new(0, kind.annot_kind());
    let f = |p: &Point| [p[0] as f32, p[1] as f32];
    match kind {
        MeasureKind::Distance => {
            let (p, q) = (f(&pts[0]), f(&pts[1]));
            a.line = Some([p[0], p[1], q[0], q[1]]);
        }
        _ => a.vertices = pts.iter().map(f).collect(),
    }
    a.color = [0.8, 0.1, 0.1];
    a.width = 1.0;
    a.contents = r.label.clone();
    a.measure = Some(Measure { kind, dict: dict.to_vec(), label: r.label });
    a.fit_rect();
    Ok(a)
}

/// True when PDFium draws `after` differently from `before` (the measurements show).
fn render_differs(before: &Path, after: &Path) -> Res<bool> {
    use edits_core::{Engine, RenderSpec};
    let engine = Engine::start()?;
    let draw = |p: &Path| -> Res<Vec<u8>> {
        let info = engine.open(p, None)?;
        let w = 1190;
        let h = 842;
        let tile = engine
            .render(RenderSpec { doc: info.doc, page: 0, page_w: w, page_h: h, x: 0, y: 0, w, h, rotation: 0 }, 0)?;
        engine.close(info.doc);
        Ok(tile.rgba)
    };
    let (a, b) = (draw(before)?, draw(after)?);
    let changed =
        a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x.iter().zip(y.iter()).any(|(p, q)| p.abs_diff(*q) > 40)).count();
    println!("    {changed} pixels changed");
    Ok(changed > 500)
}

/// Child process: the lines of every page of one file, timed.
pub fn file(path: &Path) -> Res<bool> {
    let pw = password_for(path).unwrap_or_default();
    let read = std::fs::read(path).map_err(edits_craft::Error::from);
    let doc = match read.and_then(|b| edits_craft::open_bytes(Arc::new(b), &pw)) {
        Ok(d) => d,
        Err(e) => {
            println!("REFUSED {}", e.to_string().replace(['\n', '\r'], " "));
            return Ok(true);
        }
    };
    let n = edits_craft::pages(&doc).len();
    let (mut worst, mut segments, mut failed) = (0.0f64, 0usize, 0usize);
    for page in 0..n.min(50) {
        let t = Instant::now();
        match m::geometry(&doc, page) {
            Ok(g) => segments += g.segment_count(),
            Err(_) => failed += 1,
        }
        worst = worst.max(t.elapsed().as_secs_f64() * 1000.0);
        let _ = m::page_scales(&doc, page);
    }
    let _ = m::list(&doc);
    println!("OK pages={} worst_ms={worst:.1} segments={segments} unreadable={failed}", n.min(50));
    Ok(true)
}

/// The default folder of the plans.
pub fn default_dir() -> PathBuf {
    PathBuf::from("corpus/files/measure")
}
