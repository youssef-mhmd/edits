//! The English (Latin-script) detector against RapidOCR's own boxes
//! (tests/ocr-en, written by scripts/ocr-en-golden.py from the fixture
//! images in corpus/files/ocr-en). Skipped when the models or the fixtures
//! are not there.

use std::path::{Path, PathBuf};

use edits_ocr::detect::Detection;
use edits_ocr::{Gray, Language, Line, Options, latin, models};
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

/// The English recogniser, or None (with a note) when onnxruntime, the model
/// or the dictionary is missing.
fn recognizer() -> Option<latin::Recognizer> {
    let paths = edits_ocr::Paths::beside_exe();
    let model = paths.models.join(edits_ocr::LATIN_RECOGNIZER);
    let dict = paths.models.join(edits_ocr::LATIN_DICT);
    if !paths.runtime.is_file() || !model.is_file() || !dict.is_file() {
        eprintln!("skipped: no onnxruntime, {} or {} (run scripts/fetch-ocr.ps1)", model.display(), dict.display());
        return None;
    }
    models::init_runtime(&paths.runtime).expect("runtime");
    Some(latin::Recognizer::load(&model, &dict, 4).expect("load"))
}

/// Levenshtein distance in characters.
fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Fixtures made from corpus/files/synthetic PDFs (not scans, not turned):
/// their text must be read exactly as RapidOCR reads it.
const CLEAN_SYNTHETIC: &[&str] = &["synthetic-latin"];

#[test]
fn latin_text_matches_rapidocr() {
    let (Some(mut det), Some(mut rec)) = (detector(), recognizer()) else { return };
    let mut refs: Vec<PathBuf> = std::fs::read_dir(root().join("tests/ocr-en"))
        .expect("tests/ocr-en")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    refs.sort();
    let mut failures = Vec::new();
    let (mut errors, mut chars, mut ran) = (0usize, 0usize, 0);
    eprintln!(
        "{:<24} {:>5} {:>6} {:>6} {:>7} {:>9} {:>9}",
        "fixture", "lines", "chars", "errors", "CER %", "dscore", "dscore=r"
    );
    for json in &refs {
        let name = json.file_stem().expect("stem").to_string_lossy().into_owned();
        let png = root().join("corpus/files/ocr-en").join(format!("{name}.png"));
        if !png.is_file() {
            eprintln!("skipped {name}: no {}", png.display());
            continue;
        }
        ran += 1;
        let doc: Value = serde_json::from_str(&std::fs::read_to_string(json).expect("read")).expect("json");
        let gray = load_gray(&png);
        let crops: Vec<latin::Crop> =
            det.detect(&gray).expect("detect").iter().map(|d| latin::crop(&gray, &d.quad)).collect();
        let images: Vec<Gray> = crops.iter().map(|c| c.image.clone()).collect();
        let read = rec.read_lines(&images, 4).expect("read");
        assert_eq!(read.len(), crops.len(), "{name}");
        // A line whose width-to-height ratio equals another's in a different
        // batch may sit in another batch than RapidOCR's (numpy's argsort is
        // not stable, and its order of equals depends on the CPU's SIMD
        // sort), which changes its padding and so its score a little. Tied
        // lines within one batch are not affected.
        let ratio = |c: &latin::Crop| c.image.width as f64 / c.image.height as f64;
        let mut order: Vec<usize> = (0..crops.len()).collect();
        order.sort_by(|&a, &b| ratio(&crops[a]).total_cmp(&ratio(&crops[b])));
        let mut batch = vec![0; crops.len()];
        for (pos, &i) in order.iter().enumerate() {
            batch[i] = pos / latin::rec::BATCH;
        }
        let tied: Vec<bool> = (0..crops.len())
            .map(|i| (0..crops.len()).any(|j| batch[j] != batch[i] && ratio(&crops[i]) == ratio(&crops[j])))
            .collect();
        // RapidOCR drops lines whose text is empty after strip().
        let kept: Vec<_> = read.into_iter().zip(tied).filter(|((t, _, _), _)| !t.trim().is_empty()).collect();
        let lines = doc["lines"].as_array().expect("lines");
        if kept.len() != lines.len() {
            failures.push(format!("{name}: {} lines read, RapidOCR has {}", kept.len(), lines.len()));
        }
        let (mut e, mut n, mut dmax, mut dtied) = (0usize, 0usize, 0f64, 0f64);
        for (k, line) in lines.iter().enumerate() {
            let want = line["text"].as_str().expect("text");
            n += want.chars().count();
            let Some(((got, score, ranges), tied)) = kept.get(k) else {
                e += want.chars().count();
                continue;
            };
            assert_eq!(ranges.len(), got.chars().count(), "{name}: one range per character");
            let d = edit_distance(got, want);
            if d > 0 {
                eprintln!("  {name} line {k}: {got:?} vs {want:?}");
            }
            e += d;
            let ds = (score - line["score"].as_f64().expect("score")).abs();
            if *tied {
                dtied = dtied.max(ds);
            } else {
                dmax = dmax.max(ds);
            }
        }
        let cer = if n == 0 { 0.0 } else { e as f64 / n as f64 * 100.0 };
        eprintln!("{name:<24} {:>5} {n:>6} {e:>6} {cer:>7.3} {dmax:>9.5} {dtied:>9.4}", lines.len());
        if CLEAN_SYNTHETIC.contains(&name.as_str()) && e > 0 {
            failures.push(format!("{name}: {e} character errors on a clean page"));
        }
        // Scores are stored to 4 places; RapidOCR rounds them to 5.
        if dmax > 0.0001 {
            failures.push(format!("{name}: a line's score differs from RapidOCR's by {dmax:.5}"));
        }
        if dtied > 0.03 {
            failures.push(format!(
                "{name}: a line tied across batches has a score that differs from RapidOCR's by {dtied:.4}"
            ));
        }
        errors += e;
        chars += n;
    }
    let cer = errors as f64 / chars.max(1) as f64;
    eprintln!("{ran} fixtures, CER {:.3} % ({errors} of {chars})", cer * 100.0);
    if cer > 0.01 {
        failures.push(format!("CER {:.3} % over all fixtures", cer * 100.0));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn dictionary_has_blank_and_space() {
    let dict = edits_ocr::Paths::beside_exe().models.join(edits_ocr::LATIN_DICT);
    if !dict.is_file() {
        eprintln!("skipped: no {}", dict.display());
        return;
    }
    let classes = latin::rec::classes(&dict).expect("dictionary");
    assert_eq!(classes[0], latin::rec::BLANK, "class 0 is the CTC blank");
    assert_eq!(classes.last().map(String::as_str), Some(" "), "the last class is a space");
    // 436 characters in the file, plus the blank and the space.
    assert_eq!(classes.len(), 438);
    assert!(classes[1..classes.len() - 1].iter().all(|c| c.chars().count() == 1));
}

#[test]
fn words_lie_on_their_line() {
    let (Some(mut det), Some(mut rec)) = (detector(), recognizer()) else { return };
    for name in ["synthetic-latin", "rotated-report-calibri"] {
        let png = root().join("corpus/files/ocr-en").join(format!("{name}.png"));
        if !png.is_file() {
            eprintln!("skipped: no {}", png.display());
            continue;
        }
        let gray = load_gray(&png);
        let found = det.detect(&gray).expect("detect");
        let crops: Vec<latin::Crop> = found.iter().map(|d| latin::crop(&gray, &d.quad)).collect();
        let images: Vec<Gray> = crops.iter().map(|c| c.image.clone()).collect();
        let read = rec.read_lines(&images, 2).expect("read");
        let mut seen = 0;
        let near = |a: [f32; 2], b: [f64; 2]| (a[0] as f64 - b[0]).abs() < 1e-3 && (a[1] as f64 - b[1]).abs() < 1e-3;
        for ((crop, d), (text, conf, ranges)) in crops.iter().zip(&found).zip(&read) {
            let words = latin::words(text, *conf, ranges, crop);
            let want: Vec<&str> = text.split(' ').filter(|w| !w.is_empty()).collect();
            let got: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
            assert_eq!(got, want, "{name}: {text:?}");
            let line = bounds(&d.quad.map(|[x, y]| [x as f64, y as f64]));
            // Along the line, in page pixels.
            let (o, e) = (crop.page_point(0.0, 0.0), crop.page_point(crop.image.width as f64, 0.0));
            let along = |p: [f32; 2]| {
                let (dx, dy) = (e[0] - o[0], e[1] - o[1]);
                ((p[0] as f64 - o[0]) * dx + (p[1] as f64 - o[1]) * dy) / dx.hypot(dy)
            };
            // The end words reach the ends of the line.
            if let (Some(first), Some(last)) = (words.first(), words.last()) {
                assert!(near(first.corners[0], o), "{name}: {:?} does not start the line", first.text);
                assert!(near(last.corners[1], e), "{name}: {:?} does not end the line", last.text);
            }
            let mut last_end = f64::MIN;
            for w in &words {
                let b = bounds(&w.corners.map(|[x, y]| [x as f64, y as f64]));
                assert!(
                    b[0] >= line[0] - 1.0 && b[1] >= line[1] - 1.0 && b[2] <= line[2] + 1.0 && b[3] <= line[3] + 1.0,
                    "{name}: {:?} {b:?} outside {line:?}",
                    w.text
                );
                let (start, end) = (along(w.corners[0]), along(w.corners[1]));
                assert!(end > start, "{name}: {:?} is empty", w.text);
                // In reading order, not overlapping.
                assert!(start >= last_end - 1e-3, "{name}: {:?} starts before the word before it ends", w.text);
                last_end = end;
                assert_eq!(w.confidence, *conf);
                seen += 1;
            }
        }
        assert!(seen > 100, "{name}: {seen} words");
    }
}

#[test]
fn odd_crops_do_not_fail() {
    let Some(mut rec) = recognizer() else { return };
    let crops = [
        Gray::new(0, 0, 255),
        Gray::new(1, 1, 0),
        Gray::new(5000, 20, 255),
        Gray::new(20, 5000, 0),
        Gray::new(10, 0, 0),
    ];
    let read = rec.read_lines(&crops, 2).expect("read");
    assert_eq!(read.len(), crops.len());
    assert!(rec.read_lines(&[], 2).expect("none").is_empty());
}

/// A folder with the Arabic models only (copies), and the runtime beside the
/// source tree's.
#[test]
fn english_mode_without_models_errors() {
    let full = edits_ocr::Paths::beside_exe();
    if !full.available() {
        eprintln!("skipped: no Arabic models (run scripts/fetch-ocr.ps1)");
        return;
    }
    /// Removes the folder when the test ends, failed or not.
    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }
    let dir = TempDir(std::env::temp_dir().join(format!("edits-ocr-arabic-only-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).expect("temp dir");
    for f in [edits_ocr::DETECTOR, edits_ocr::RECOGNIZER] {
        std::fs::copy(full.models.join(f), dir.0.join(f)).expect("copy");
    }
    let paths = edits_ocr::Paths { runtime: full.runtime.clone(), models: dir.0.clone() };
    assert!(paths.available());
    assert!(!paths.latin_available());
    let mut engine = edits_ocr::Engine::new(paths);
    let mut page = Gray::new(400, 100, 255);
    for y in 40..60 {
        for x in 50..350 {
            if x % 12 < 7 {
                page.data[y * 400 + x] = 0;
            }
        }
    }
    for language in [Language::English, Language::Auto] {
        let options = Options { language, ..Options::default() };
        match engine.read(&page, &options) {
            Err(e @ edits_ocr::Error::LatinMissing) => assert!(e.to_string().contains("English OCR models")),
            other => panic!("{language:?}: {other:?}"),
        }
        assert!(!engine.loaded(), "{language:?} loaded models before failing");
    }
    // Arabic never needs the English files.
    let arabic = Options { language: Language::Arabic, ..Options::default() };
    engine.read(&page, &arabic).expect("Arabic reads without the English models");
}

/// The English lines pasted under the Arabic text of the mixed page, as the
/// page reads: rows 222 to 490 of corpus/files/ocr-en/synthetic-latin.png.
const PASTED_ENGLISH: &[&str] = &[
    "ck brown fox jumps over the lazy dog. Pack my box with five dozen liquor jugs. Sphinx of black quar",
    "tz, judge my vow. How vexingly quick daft zebras jump. The quick brown fox jumps over the lazy dog.",
    "Pack my box with five dozen liquor jugs. Sphinx of black quartz, judge my vow. How vexingly quick",
    "daft zebras jump. The quick brown fox jumps over the lazy dog. Pack my box with five dozen liquor j",
    "ugs. Sphinx of black quartz, judge my vow. How vexingly quick daft zebras jump. The quick brown fox",
    "jumps over the lazy dog. Pack my box with five dozen liquor jugs. Sphinx of black quartz, judge my",
    "vow. How vexingly quick daft zebras jump. The quick brown fox jumps over the lazy dog. Pack my box",
];
const PASTE_FROM: std::ops::Range<usize> = 222..490;
const PASTE_AT: usize = 1500;

/// Auto against Arabic on one page: every line Auto keeps in Arabic is the
/// Arabic reader's line; the lines it reads in English, in order. The words
/// of English lines run left to right, and the text layer writes them as
/// read, not reversed.
fn auto_against_arabic(engine: &mut edits_ocr::Engine, gray: &Gray) -> Vec<(Line, Line)> {
    let arabic = engine.read(gray, &Options { language: Language::Arabic, ..Options::default() }).expect("arabic");
    let auto = engine.read(gray, &Options { language: Language::Auto, ..Options::default() }).expect("auto");
    let (a, b): (Vec<&Line>, Vec<&Line>) = (arabic.lines().collect(), auto.lines().collect());
    assert_eq!(a.len(), b.len(), "Auto keeps every line");
    let mut english = Vec::new();
    for (k, (a, b)) in a.iter().zip(&b).enumerate() {
        assert_eq!(a.corners, b.corners, "line {k} keeps its box");
        assert!(a.rtl, "line {k}: the Arabic reader's lines are right to left");
        if b.rtl {
            assert_eq!(a.text, b.text, "line {k}");
            assert_eq!(a.confidence, b.confidence, "line {k}");
        } else {
            assert!(b.words.iter().all(|w| !w.text.contains(' ')));
            for pair in b.words.windows(2) {
                let (p, q) = (&pair[0].corners, &pair[1].corners);
                assert!(q[0][0] >= p[0][0] && q[0][0] >= p[1][0] - 1e-3, "line {k}: words not left to right");
            }
            english.push(((*a).clone(), (*b).clone()));
        }
    }
    // layer_words keeps the words' order (empty ones left out).
    let words: Vec<(bool, &edits_ocr::Word)> = auto
        .lines()
        .flat_map(|l| l.words.iter().map(move |w| (l.rtl, w)))
        .filter(|(_, w)| !w.text.is_empty())
        .collect();
    let layer = auto.layer_words();
    assert_eq!(layer.len(), words.len());
    for ((rtl, w), (corners, shown)) in words.iter().zip(&layer) {
        assert_eq!(*corners, w.corners);
        if !rtl {
            assert_eq!(*shown, format!("{} ", w.text), "an English word is written as read");
        }
    }
    english
}

#[test]
fn auto_reads_mixed_page() {
    let paths = edits_ocr::Paths::beside_exe();
    let dir = root().join("corpus/files/ocr-en");
    let (mixed, latin) = (dir.join("mixed-arabic-english.png"), dir.join("synthetic-latin.png"));
    if !paths.available() || !paths.latin_available() || !mixed.is_file() || !latin.is_file() {
        eprintln!("skipped: no models or no fixtures in {} (run scripts/fetch-ocr.ps1)", dir.display());
        return;
    }
    let mut engine = edits_ocr::Engine::new(paths);
    let mut page = load_gray(&mixed);
    // Every line of the mixed page holds Arabic (its English words sit inside
    // Arabic sentences), so Auto reads it as Arabic does.
    let english = auto_against_arabic(&mut engine, &page);
    assert!(english.is_empty(), "lines read in English on the mixed page: {english:?}");

    // English lines pasted into its empty lower half are read in English.
    let source = load_gray(&latin);
    assert_eq!(source.width, page.width);
    let w = page.width;
    for (k, y) in PASTE_FROM.enumerate() {
        let to = (PASTE_AT + k) * w;
        page.data[to..to + w].copy_from_slice(&source.data[y * w..(y + 1) * w]);
    }
    let english = auto_against_arabic(&mut engine, &page);
    for (a, b) in &english {
        eprintln!("{:?} ({:.3}) read again as {:?} ({:.3})", a.text, a.confidence, b.text, b.confidence);
        assert!(a.corners.iter().all(|p| p[1] as usize >= PASTE_AT - 10), "an Arabic line was read in English");
    }
    let got = english.iter().map(|(_, b)| b.text.as_str()).collect::<Vec<_>>().join("\n");
    let want = PASTED_ENGLISH.join("\n");
    let cer = edit_distance(&got, &want) as f64 / want.chars().count() as f64;
    eprintln!("English lines: CER {:.2} %", cer * 100.0);
    assert!(cer <= 0.02, "English lines {got:?}, want {want:?}");
}

#[test]
fn blank_page_reads_nothing_in_english_or_auto() {
    let paths = edits_ocr::Paths::beside_exe();
    if !paths.available() || !paths.latin_available() {
        eprintln!("skipped: no models (run scripts/fetch-ocr.ps1)");
        return;
    }
    let mut engine = edits_ocr::Engine::new(paths);
    let page = Gray::new(1700, 2200, 255);
    for language in [Language::English, Language::Auto] {
        let read = engine.read(&page, &Options { language, ..Options::default() }).expect("blank page");
        assert_eq!(read.lines().count(), 0, "{language:?}");
        assert!(read.layer_words().is_empty(), "{language:?}");
        assert_eq!((read.width, read.height), (1700, 2200));
    }
}

/// Line text is trimmed, and the line's words, joined by spaces, are its text.
fn check_trimmed(page: &edits_ocr::Page, what: &str) {
    for (k, l) in page.lines().filter(|l| !l.rtl).enumerate() {
        assert_eq!(l.text, l.text.trim(), "{what} line {k}");
        let joined = l.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        assert_eq!(joined.split_whitespace().collect::<Vec<_>>(), l.text.split_whitespace().collect::<Vec<_>>());
    }
}

#[test]
fn auto_reads_english_columns_left_to_right() {
    let paths = edits_ocr::Paths::beside_exe();
    let latin = root().join("corpus/files/ocr-en/synthetic-latin.png");
    if !paths.available() || !paths.latin_available() || !latin.is_file() {
        eprintln!("skipped: no models or no {} (run scripts/fetch-ocr.ps1)", latin.display());
        return;
    }
    let mut engine = edits_ocr::Engine::new(paths);
    // The page's paragraph, with a gutter cut down its middle: two columns.
    let source = load_gray(&latin);
    let w = source.width;
    let mut page = Gray::new(w, source.height, 255);
    for y in PASTE_FROM {
        for x in (0..w).filter(|&x| x < w * 45 / 100 || x >= w * 55 / 100) {
            page.data[y * w + x] = source.data[y * w + x];
        }
    }
    let auto = engine.read(&page, &Options { language: Language::Auto, ..Options::default() }).expect("auto");
    let english = engine.read(&page, &Options { language: Language::English, ..Options::default() }).expect("english");
    check_trimmed(&auto, "Auto");
    check_trimmed(&english, "English");
    let lines: Vec<&Line> = auto.lines().collect();
    assert!(lines.len() >= 10, "{} lines", lines.len());
    assert!(lines.iter().all(|l| !l.rtl), "every line is read in English: {lines:?}");
    let left = |l: &Line| l.corners.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min) < (w / 2) as f32;
    let first_right = lines.iter().position(|l| !left(l)).expect("a right column");
    assert!(first_right > 0, "the left column comes first");
    assert!(lines[first_right..].iter().all(|l| !left(l)), "the left column comes before the right one");
    let text = auto.text();
    assert!(text.starts_with("ck brown fox"), "{text}");
    eprintln!("{} lines, left column {first_right}", lines.len());
}
