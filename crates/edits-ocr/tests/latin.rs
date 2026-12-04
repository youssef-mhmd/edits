//! The English (Latin-script) detector against RapidOCR's own boxes
//! (tests/ocr-en, written by scripts/ocr-en-golden.py from the fixture
//! images in corpus/files/ocr-en). Skipped when the models or the fixtures
//! are not there.

use std::path::{Path, PathBuf};

use edits_ocr::detect::Detection;
use edits_ocr::{Gray, latin, models};
use serde_json::Value;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The detector, or None (with a note) when onnxruntime or the model is missing.
fn detector() -> Option<latin::Detector> {
    let paths = edits_ocr::Paths::beside_exe();
    let model = paths.models.join(edits_ocr::LATIN_DETECTOR);
    if !paths.runtime.is_file() || !model.is_file() {
        eprintln!("skipped: no onnxruntime or {} (run scripts/fetch-ocr.ps1)", model.display());
        return None;
    }
    models::init_runtime(&paths.runtime).expect("runtime");
    Some(latin::Detector::load(&model, 4).expect("load"))
}

fn load_gray(path: &Path) -> Gray {
    let file = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut dec = png::Decoder::new(std::io::BufReader::new(file));
    dec.set_transformations(png::Transformations::IDENTITY);
    let mut r = dec.read_info().expect("png");
    let mut buf = vec![0; r.output_buffer_size().expect("size")];
    let info = r.next_frame(&mut buf).expect("frame");
    buf.truncate(info.buffer_size());
    assert_eq!(info.color_type.samples(), 1, "{} is not grey", path.display());
    assert_eq!(info.bit_depth, png::BitDepth::Eight, "{} is not 8-bit", path.display());
    Gray::from_vec(info.width as usize, info.height as usize, buf)
}

/// Axis-aligned bounds of a quad: x0, y0, x1, y1.
fn bounds(pts: &[[f64; 2]]) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in pts {
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    }
    b
}

fn iou(a: [f64; 4], b: [f64; 4]) -> f64 {
    let w = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let h = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let inter = w * h;
    let area = |r: [f64; 4]| (r[2] - r[0]) * (r[3] - r[1]);
    let union = area(a) + area(b) - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

fn det_bounds(d: &Detection) -> [f64; 4] {
    bounds(&d.quad.map(|[x, y]| [x as f64, y as f64]))
}

/// Fixtures where RapidOCR's detector finds boxes that its recogniser reads
/// as empty (Arabic lines), and how many.
const UNREAD: &[(&str, usize)] = &[("mixed-arabic-english", 7)];

#[test]
fn latin_boxes_match_rapidocr() {
    let Some(mut det) = detector() else { return };
    let mut refs: Vec<PathBuf> = std::fs::read_dir(root().join("tests/ocr-en"))
        .expect("tests/ocr-en")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    refs.sort();
    assert!(!refs.is_empty());
    let mut failures = Vec::new();
    let mut ran = 0;
    eprintln!("{:<24} {:>4} {:>4} {:>7} {:>5} {:>8}", "fixture", "ref", "det", "matched", "exact", "min IoU");
    for json in &refs {
        let name = json.file_stem().expect("stem").to_string_lossy().into_owned();
        let png = root().join("corpus/files/ocr-en").join(format!("{name}.png"));
        if !png.is_file() {
            eprintln!("skipped {name}: no {} (run scripts/ocr-en-fixtures.py)", png.display());
            continue;
        }
        ran += 1;
        let doc: Value = serde_json::from_str(&std::fs::read_to_string(json).expect("read")).expect("json");
        let gray = load_gray(&png);
        assert_eq!(gray.width as u64, doc["width"].as_u64().expect("width"), "{name}");
        assert_eq!(gray.height as u64, doc["height"].as_u64().expect("height"), "{name}");
        let found = det.detect(&gray).expect("detect");
        let found_bounds: Vec<[f64; 4]> = found.iter().map(det_bounds).collect();
        let lines = doc["lines"].as_array().expect("lines");
        let mut matched = 0;
        let mut exact = 0;
        let mut lowest = 1.0f64;
        let mut order = Vec::new();
        // One to one: a detection matches at most one reference box.
        let mut used = vec![false; found.len()];
        let mut used_exact = vec![false; found.len()];
        for line in lines {
            let corners: Vec<[f64; 2]> = line["corners"]
                .as_array()
                .expect("corners")
                .iter()
                .map(|p| [p[0].as_f64().expect("x"), p[1].as_f64().expect("y")])
                .collect();
            let r = bounds(&corners);
            // Same corners as RapidOCR (its order is TL, TR, BR, BL).
            let same = |d: &Detection| {
                let [tr, tl, bl, br] = d.quad;
                [tl, tr, br, bl].iter().zip(&corners).all(|(a, b)| a[0] as f64 == b[0] && a[1] as f64 == b[1])
            };
            if let Some(i) = (0..found.len()).find(|&i| !used_exact[i] && same(&found[i])) {
                used_exact[i] = true;
                exact += 1;
            }
            let (at, best) = found_bounds
                .iter()
                .map(|&b| iou(r, b))
                .enumerate()
                .filter(|&(i, _)| !used[i])
                .fold((usize::MAX, 0.0), |m, (i, v)| if v > m.1 { (i, v) } else { m });
            order.push(at);
            lowest = lowest.min(best);
            if best >= 0.85 {
                used[at] = true;
                matched += 1;
            } else {
                failures.push(format!("{name}: box {r:?} best IoU {best:.3} ({:?})", line["text"]));
            }
        }
        let (nr, nd) = (lines.len(), found.len());
        if exact != nr {
            failures.push(format!("{name}: {exact} of {nr} boxes have RapidOCR's exact corners"));
        }
        let shown = if lines.is_empty() { "-".to_string() } else { format!("{lowest:.3}") };
        eprintln!("{name:<24} {nr:>4} {nd:>4} {matched:>7} {exact:>5} {shown:>8}");
        // RapidOCR drops boxes its recogniser reads as empty, so where a page
        // has other scripts the detector rightly finds more than the
        // reference lists: the count it found there is given exactly.
        let unread = UNREAD.iter().find(|(n, _)| *n == name).map(|&(_, k)| k);
        if let Some(k) = unread {
            if nd != nr + k {
                failures.push(format!("{name}: {nd} boxes, RapidOCR's detector has {}", nr + k));
            }
        } else if (nd as f64 - nr as f64).abs() > nr as f64 * 0.05 {
            failures.push(format!("{name}: {nd} boxes, RapidOCR has {nr}"));
        }
        // In RapidOCR's order (sorted_boxes: top to bottom, then left to right).
        if order.windows(2).any(|p| p[1] <= p[0]) {
            failures.push(format!("{name}: boxes not in RapidOCR's order: {order:?}"));
        }
    }
    eprintln!("{ran} fixtures checked");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn blank_page_has_no_boxes() {
    let Some(mut det) = detector() else { return };
    let page = Gray::new(1700, 2200, 255);
    assert!(det.detect(&page).expect("detect").is_empty());
    let dark = Gray::new(800, 600, 0);
    assert!(det.detect(&dark).expect("detect").is_empty());
}

#[test]
fn tiny_and_huge_pages_do_not_fail() {
    let Some(mut det) = detector() else { return };
    for (w, h) in [(1, 1), (12000, 200), (200, 12000), (0, 0), (31, 17)] {
        let page = Gray::new(w, h, 255);
        let found = det.detect(&page).unwrap_or_else(|e| panic!("{w}x{h}: {e}"));
        for d in &found {
            for p in d.quad {
                assert!(p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= w as f32 && p[1] <= h as f32, "{w}x{h}: {p:?}");
            }
        }
    }
}

#[test]
fn long_strip_with_text_does_not_fail() {
    let Some(mut det) = detector() else { return };
    // The page shrinks to 960 x 16, which rounds to 0 rows; the short side is
    // kept at 32 so the model still sees it. Whether it finds boxes is up to
    // the model.
    let (w, h) = (12000, 200);
    let mut strip = Gray::new(w, h, 255);
    for y in 70..130 {
        for x in 100..w - 100 {
            // Letter-like bars: 9 px of ink, 5 px of paper, a word gap every 80 px.
            if x % 14 < 9 && x % 80 < 66 {
                strip.data[y * w + x] = 20;
            }
        }
    }
    let found = det.detect(&strip).expect("strip");
    for d in &found {
        for p in d.quad {
            assert!(p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= w as f32 && p[1] <= h as f32, "{p:?}");
        }
    }
    eprintln!("strip: {} boxes", found.len());
}
