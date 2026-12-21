//! Measuring commands (M23): page scales, live readings with snapping, new
//! measurements and setting a page's scale.
//!
//! What a pointer move needs is kept per document while a Measure tool is
//! chosen (`MeasureState`): the document as on screen (its bytes, opened
//! by PdfCraft only on worker threads), and per page the map between page
//! fractions and user space, the page's viewports and the lines drawn on
//! it for snapping. `measure_track` then answers from memory: it never
//! waits on PDFium or on the session. The lines are read on a background
//! thread the first time a page is measured; until then tracking works
//! without snapping. Everything is dropped by `measure_end` (the tool is put
//! down or the tab closed) and read again after any change to the document.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use edits_core::{DocId, Engine};
use edits_craft::measure::{self as m, Geometry, Kind, PageScales, Point, Scale, SnapOptions};
use edits_edit::{Annot, Measure, MeasureKind};
use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::edit::{Changed, EditState, changed, with_session};

/// Page fractions (top-left origin, /Rotate applied) to user space and back.
#[derive(Clone, Copy, Debug)]
struct Affine {
    o: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Affine {
    fn user(&self, f: [f32; 2]) -> Point {
        let (fx, fy) = (f[0] as f64, f[1] as f64);
        [self.o[0] + fx * self.x[0] + fy * self.y[0], self.o[1] + fx * self.x[1] + fy * self.y[1]]
    }

    fn frac(&self, p: Point) -> [f32; 2] {
        let det = self.x[0] * self.y[1] - self.y[0] * self.x[1];
        if det.abs() < 1e-12 {
            return [0.0, 0.0];
        }
        let (dx, dy) = (p[0] - self.o[0], p[1] - self.o[1]);
        let fx = (dx * self.y[1] - self.y[0] * dy) / det;
        let fy = (self.x[0] * dy - dx * self.x[1]) / det;
        [fx as f32, fy as f32]
    }

    /// The page's width in user units.
    fn width(&self) -> f64 {
        self.x[0].hypot(self.x[1])
    }
}

/// What snapping has for a page.
#[derive(Clone)]
enum Lines {
    Loading,
    Ready(Arc<Geometry>),
    Failed(String),
}

struct PageMeasure {
    map: Affine,
    scales: PageScales,
    lines: Lines,
}

/// One document while it is measured.
struct DocMeasure {
    /// Which state of the document this is (file and update).
    version: Version,
    data: Arc<Vec<u8>>,
    password: String,
    pages: HashMap<u32, PageMeasure>,
    /// Pages whose lines a thread is reading.
    reading: HashSet<u32>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Version {
    tail: usize,
    tail_len: usize,
    file_len: u64,
    modified: Option<std::time::SystemTime>,
}

#[derive(Default)]
pub struct MeasureState(Mutex<HashMap<DocId, DocMeasure>>);

impl MeasureState {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<DocId, DocMeasure>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The document was closed.
    pub fn closed(&self, doc: DocId) {
        self.lock().remove(&doc);
    }
}

fn version_of(snap: &crate::edit::ExportSnapshot) -> Version {
    let meta = std::fs::metadata(&snap.path).ok();
    Version {
        // No update gives a new empty buffer each time: not a new version.
        tail: if snap.tail.is_empty() { 0 } else { Arc::as_ptr(&snap.tail) as usize },
        tail_len: snap.tail.len(),
        file_len: meta.as_ref().map_or(0, |m| m.len()),
        modified: meta.and_then(|m| m.modified().ok()),
    }
}

/// A viewport for the front end.
#[derive(Serialize, Clone)]
pub struct ScaleView {
    /// The ratio as the file or the reader wrote it ("1 cm = 1 m").
    pub ratio: String,
    pub unit: String,
    pub name: String,
    /// The viewport on the page, in fractions (left, top, right, bottom).
    pub rect: [f32; 4],
    /// Why the scale cannot be used, if it cannot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unsupported: Option<String>,
}

#[derive(Serialize)]
pub struct PageInfo {
    /// The page's viewports, the one that wins first.
    pub scales: Vec<ScaleView>,
    /// "ready", "loading" or "failed".
    pub snapping: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snap_error: Option<String>,
}

fn scale_views(pm: &PageMeasure) -> Vec<ScaleView> {
    pm.scales
        .viewports
        .iter()
        .map(|v| {
            let a = pm.map.frac([v.bbox[0], v.bbox[1]]);
            let b = pm.map.frac([v.bbox[2], v.bbox[3]]);
            let (unit, ratio, unsupported) = match &v.scale {
                Ok(s) => (s.unit.clone(), s.ratio.clone(), None),
                Err(e) => (String::new(), String::new(), Some(e.clone())),
            };
            ScaleView {
                ratio,
                unit,
                name: v.name.clone(),
                rect: [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])],
                unsupported,
            }
        })
        .collect()
}

fn page_info(pm: &PageMeasure) -> PageInfo {
    let (snapping, snap_error) = match &pm.lines {
        Lines::Loading => ("loading", None),
        Lines::Ready(_) => ("ready", None),
        Lines::Failed(e) => ("failed", Some(e.clone())),
    };
    PageInfo { scales: scale_views(pm), snapping, snap_error }
}

/// The map between fractions and user space of `page`, from the engine.
fn affine(engine: &Engine, doc: DocId, page: u32) -> Result<Affine, String> {
    let u = engine.to_user_space(doc, page, vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]).map_err(|e| e.to_string())?;
    let p = |i: usize| [u[i][0] as f64, u[i][1] as f64];
    let (o, x, y) = (p(0), p(1), p(2));
    Ok(Affine { o, x: [x[0] - o[0], x[1] - o[1]], y: [y[0] - o[0], y[1] - o[1]] })
}

/// Makes sure `page` of `doc` is ready to measure: the document as on screen
/// read for this version, the page's map and viewports, and its lines being
/// read. Runs off the interface thread.
fn prepare(app: &tauri::AppHandle, doc: DocId, page: u32) -> Result<PageInfo, String> {
    let snap = app.state::<EditState>().export_snapshot(doc)?;
    let version = version_of(&snap);
    let state = app.state::<MeasureState>();
    let fresh = state.lock().get(&doc).is_some_and(|d| d.version == version);
    if !fresh {
        let mut data = std::fs::read(&snap.path).map_err(|e| format!("could not read the file: {e}"))?;
        data.extend_from_slice(&snap.tail);
        state.lock().insert(
            doc,
            DocMeasure {
                version: version.clone(),
                data: Arc::new(data),
                password: snap.password.clone(),
                pages: HashMap::new(),
                reading: HashSet::new(),
            },
        );
    }
    if let Some(info) = state.lock().get(&doc).and_then(|d| d.pages.get(&page)).map(page_info) {
        return Ok(info);
    }
    let (data, password) = {
        let all = state.lock();
        let d = all.get(&doc).ok_or("the document is not open")?;
        (d.data.clone(), d.password.clone())
    };
    let engine = &app.state::<crate::AppState>().engine;
    let map = affine(engine, doc, page)?;
    let shown = edits_craft::open_bytes(data.clone(), &password).map_err(|e| e.to_string())?;
    let scales = m::page_scales(&shown, page as usize);
    drop(shown);
    let pm = PageMeasure { map, scales, lines: Lines::Loading };
    let info = page_info(&pm);
    let start = {
        let mut all = state.lock();
        let Some(d) = all.get_mut(&doc).filter(|d| d.version == version) else { return Ok(info) };
        d.pages.insert(page, pm);
        d.reading.insert(page)
    };
    if start {
        let app = app.clone();
        let _ = std::thread::Builder::new().name("measure-lines".into()).spawn(move || {
            let lines = match edits_craft::open_bytes(data, &password) {
                Ok(shown) => match m::geometry(&shown, page as usize) {
                    Ok(g) => Lines::Ready(Arc::new(g)),
                    Err(e) => Lines::Failed(e.to_string()),
                },
                Err(e) => Lines::Failed(e.to_string()),
            };
            let state = app.state::<MeasureState>();
            let mut all = state.lock();
            if let Some(d) = all.get_mut(&doc).filter(|d| d.version == version) {
                d.reading.remove(&page);
                if let Some(pm) = d.pages.get_mut(&page) {
                    pm.lines = lines;
                }
            }
        });
    }
    Ok(info)
}

/// Gets `page` ready to measure and tells what it has: its scales and
/// whether snapping is ready.
#[tauri::command]
pub async fn measure_page(app: tauri::AppHandle, doc: DocId, page: u32) -> Result<PageInfo, String> {
    tauri::async_runtime::spawn_blocking(move || prepare(&app, doc, page)).await.map_err(|e| e.to_string())?
}

/// Nothing is measured on `doc` any more: its data goes.
#[tauri::command]
pub async fn measure_end(app: tauri::AppHandle, doc: DocId) {
    app.state::<MeasureState>().closed(doc);
}

fn kind_of(k: MeasureKind) -> Kind {
    match k {
        MeasureKind::Distance => Kind::Distance,
        MeasureKind::Perimeter => Kind::Perimeter,
        MeasureKind::Area => Kind::Area,
    }
}

/// The scale `points` are measured with: the viewport at the first point,
/// else true size in points when the reader chose it.
fn scale_for(pm: &PageMeasure, first: Point, in_points: bool) -> Result<Scale, String> {
    match pm.scales.at(first) {
        Some(v) => v.scale.clone().map_err(|e| format!("this page's scale cannot be used: {e}")),
        None if in_points => Ok(m::points_scale()),
        None => Err(NO_SCALE.into()),
    }
}

/// The answer when a page has no scale; the front end asks the reader.
const NO_SCALE: &str = "this page has no scale";

#[derive(Serialize)]
pub struct ReadingView {
    pub value: f64,
    pub unit: String,
    pub label: String,
}

#[derive(Serialize)]
pub struct Track {
    /// Where the pointer is taken to be (snapped or held to 45° steps), in fractions.
    pub at: [f32; 2],
    /// What it snapped to: "endpoint", "midpoint", "intersection" or "path".
    pub snap: Option<&'static str>,
    /// The reading of the points with `at` added; None while there is no
    /// scale or not enough points.
    pub reading: Option<ReadingView>,
    /// The scale used ("1 cm = 1 m").
    pub ratio: Option<String>,
    /// The page has no scale (and the reader has not chosen points).
    pub no_scale: bool,
    pub snapping: &'static str,
}

/// Snaps the pointer and reads the shape so far. Answers from memory.
/// `tolerance` is how near a line must be, as a fraction of the page's width.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn measure_track(
    app: tauri::AppHandle,
    doc: DocId,
    page: u32,
    kind: MeasureKind,
    points: Vec<[f32; 2]>,
    at: [f32; 2],
    snap: bool,
    ortho: bool,
    tolerance: f32,
    in_points: bool,
) -> Result<Track, String> {
    let state = app.state::<MeasureState>();
    let all = state.lock();
    let pm = all.get(&doc).and_then(|d| d.pages.get(&page)).ok_or("the page is not ready to measure")?;
    let user: Vec<Point> = points.iter().map(|p| pm.map.user(*p)).collect();
    let mut cursor = pm.map.user(at);
    let mut snapped = None;
    let snapping = match &pm.lines {
        Lines::Loading => "loading",
        Lines::Ready(_) => "ready",
        Lines::Failed(_) => "failed",
    };
    if ortho && let Some(last) = user.last() {
        cursor = m::ortho(*last, cursor);
    } else if snap && let Lines::Ready(g) = &pm.lines {
        let tol = (tolerance as f64 * pm.map.width()).clamp(0.01, 10_000.0);
        if let Ok(Some(s)) = g.snap(cursor, tol, SnapOptions::default()) {
            cursor = s.point;
            snapped = Some(match s.kind {
                m::SnapKind::Endpoint => "endpoint",
                m::SnapKind::Midpoint => "midpoint",
                m::SnapKind::Intersection => "intersection",
                m::SnapKind::Path => "path",
            });
        }
    }
    let mut all_pts = user.clone();
    all_pts.push(cursor);
    let first = all_pts[0];
    let (reading, ratio, no_scale) = match scale_for(pm, first, in_points) {
        Ok(scale) => {
            let enough = all_pts.len() >= 2;
            let r = enough.then(|| m::reading(kind_of(kind), &all_pts, &scale).ok()).flatten();
            (r.map(|r| ReadingView { value: r.value, unit: r.unit, label: r.label }), Some(scale.ratio.clone()), false)
        }
        Err(e) => (None, None, e == NO_SCALE),
    };
    Ok(Track { at: pm.map.frac(cursor), snap: snapped, reading, ratio, no_scale, snapping })
}

/// A finished measurement from the front end, points in page fractions.
#[derive(Deserialize)]
pub struct NewMeasurement {
    pub page: u32,
    pub kind: MeasureKind,
    pub points: Vec<[f32; 2]>,
    pub color: [f32; 3],
    #[serde(default = "one")]
    pub width: f32,
    #[serde(default)]
    pub author: String,
    /// Measure in points on a page with no scale.
    #[serde(default)]
    pub in_points: bool,
    /// A note added to the value (/Contents is "value" or "value: note").
    #[serde(default)]
    pub note: String,
}

fn one() -> f32 {
    1.0
}

/// The annotation for a finished measurement: its scale and value fixed now.
fn build(app: &tauri::AppHandle, doc: DocId, n: &NewMeasurement) -> Result<Annot, String> {
    prepare(app, doc, n.page)?;
    let state = app.state::<MeasureState>();
    let all = state.lock();
    let pm = all.get(&doc).and_then(|d| d.pages.get(&n.page)).ok_or("the page is not ready to measure")?;
    let mut pts: Vec<Point> = n.points.iter().map(|p| pm.map.user(*p)).collect();
    // A double-click ends with the same point twice.
    pts.dedup_by(|a, b| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6);
    let need = match n.kind {
        MeasureKind::Distance => 2,
        MeasureKind::Perimeter => 2,
        MeasureKind::Area => 3,
    };
    if pts.len() < need {
        return Err(format!("a {} needs at least {need} points", n.kind.name()));
    }
    if n.kind == MeasureKind::Distance {
        pts.truncate(2);
    }
    let first = *pts.first().ok_or("no points")?;
    let scale = scale_for(pm, first, n.in_points)?;
    let reading = m::reading(kind_of(n.kind), &pts, &scale).map_err(|e| e.to_string())?;
    if reading.value.is_nan() || reading.value <= 0.0 {
        return Err("the measurement has no length or area".into());
    }
    let dict = m::measure_bytes(&scale).map_err(|e| e.to_string())?;
    let mut a = Annot::new(n.page, n.kind.annot_kind());
    let f = |p: &Point| [p[0] as f32, p[1] as f32];
    match n.kind {
        MeasureKind::Distance => {
            let (p, q) = (f(&pts[0]), f(&pts[1]));
            a.line = Some([p[0], p[1], q[0], q[1]]);
        }
        _ => a.vertices = pts.iter().map(f).collect(),
    }
    a.color = n.color.map(|c| c.clamp(0.0, 1.0));
    a.width = n.width.clamp(0.1, 20.0);
    a.author = n.author.clone();
    a.modified = edits_edit::pdf_date_now();
    a.contents = match n.note.trim() {
        "" => reading.label.clone(),
        note => format!("{}: {note}", reading.label),
    };
    a.measure = Some(Measure { kind: n.kind, dict, label: reading.label });
    a.fit_rect();
    Ok(a)
}

/// Adds a measurement: one undo step.
#[tauri::command]
pub async fn measure_add(app: tauri::AppHandle, doc: DocId, m: NewMeasurement) -> Result<Changed, String> {
    let a = {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || build(&app, doc, &m)).await.map_err(|e| e.to_string())??
    };
    with_session(app, doc, move |engine, s| {
        let (id, page) = s.add(a).map_err(|e| e.to_string())?;
        changed(engine, doc, s, vec![page], Some(id))
    })
    .await
}

/// How a new page scale is given.
#[derive(Deserialize)]
pub struct ScaleSpec {
    /// "1 cm = 1 m" or "1:50".
    #[serde(default)]
    pub text: Option<String>,
    /// Or two points (fractions of `page`) and their real distance ("3.5 m").
    #[serde(default)]
    pub from: Option<[f32; 2]>,
    #[serde(default)]
    pub to: Option<[f32; 2]>,
    #[serde(default)]
    pub real: Option<String>,
    /// The page `from` and `to` are on.
    #[serde(default)]
    pub page: Option<u32>,
    /// Decimal places of readings.
    #[serde(default = "two")]
    pub precision: u8,
}

fn two() -> u8 {
    2
}

#[derive(Serialize)]
pub struct ScaleSet {
    #[serde(flatten)]
    pub changed: Changed,
    pub ratio: String,
    pub unit: String,
}

/// The scale `spec` describes.
fn scale_of(app: &tauri::AppHandle, doc: DocId, spec: &ScaleSpec) -> Result<Scale, String> {
    let precision = spec.precision.min(6);
    if let Some(t) = spec.text.as_deref().filter(|t| !t.trim().is_empty()) {
        return m::parse_scale(t, precision).map_err(|e| e.to_string());
    }
    let (Some(a), Some(b), Some(real), Some(page)) = (spec.from, spec.to, spec.real.as_deref(), spec.page) else {
        return Err("give a scale (\"1 cm = 1 m\") or two points and their real distance".into());
    };
    let map = affine(&app.state::<crate::AppState>().engine, doc, page)?;
    m::calibrate(map.user(a), map.user(b), real, precision).map_err(|e| e.to_string())
}

/// Sets the scale of `pages` (from 0): a viewport over each page, after
/// the page's own. One undo step for all of them.
#[tauri::command]
pub async fn measure_set_scale(
    app: tauri::AppHandle,
    doc: DocId,
    pages: Vec<u32>,
    spec: ScaleSpec,
) -> Result<ScaleSet, String> {
    if pages.is_empty() {
        return Err("no pages".into());
    }
    let (scale, boxes) = {
        let app = app.clone();
        let pages = pages.clone();
        tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
            let scale = scale_of(&app, doc, &spec)?;
            let engine = &app.state::<crate::AppState>().engine;
            let mut boxes = Vec::new();
            for &p in &pages {
                // The page as shown, in user space.
                let map = affine(engine, doc, p)?;
                let c = [map.user([0.0, 0.0]), map.user([1.0, 1.0]), map.user([0.0, 1.0]), map.user([1.0, 0.0])];
                let xs = c.iter().map(|q| q[0] as f32);
                let ys = c.iter().map(|q| q[1] as f32);
                boxes.push((
                    p,
                    [
                        xs.clone().fold(f32::MAX, f32::min),
                        ys.clone().fold(f32::MAX, f32::min),
                        xs.fold(f32::MIN, f32::max),
                        ys.fold(f32::MIN, f32::max),
                    ],
                ));
            }
            Ok((scale, boxes))
        })
        .await
        .map_err(|e| e.to_string())??
    };
    let measure = m::measure_bytes(&scale).map_err(|e| e.to_string())?;
    let (ratio, unit) = (scale.ratio.clone(), scale.unit.clone());
    let changed = with_session(app, doc, move |engine, s| {
        s.begin_group();
        let mut result = Ok(());
        for (p, bbox) in boxes {
            let vp = edits_edit::Viewport { bbox, name: format!("Scale {}", scale.ratio), measure: measure.clone() };
            if let Err(e) = s.add_page_scale(p, vp) {
                result = Err(e.to_string());
                break;
            }
        }
        let pages = s.end_group(result.is_ok()).map_err(|e| e.to_string())?;
        result?;
        changed(engine, doc, s, pages, None)
    })
    .await?;
    Ok(ScaleSet { changed, ratio, unit })
}

/// A saved measurement for agents, points in page fractions.
#[derive(Serialize)]
pub struct Listed {
    pub page: u32,
    pub kind: &'static str,
    pub value: f64,
    pub unit: String,
    pub label: String,
    pub ratio: String,
    pub points: Vec<[f32; 2]>,
    pub author: String,
}

#[derive(Serialize)]
pub struct Listing {
    pub measurements: Vec<Listed>,
    pub unsupported: Vec<UnsupportedView>,
    pub truncated: bool,
}

#[derive(Serialize)]
pub struct UnsupportedView {
    pub page: u32,
    pub reason: String,
}

/// Every measurement in the document as on screen.
#[tauri::command]
pub async fn measure_list(app: tauri::AppHandle, doc: DocId) -> Result<Listing, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Listing, String> {
        let snap = app.state::<EditState>().export_snapshot(doc)?;
        let mut data = std::fs::read(&snap.path).map_err(|e| format!("could not read the file: {e}"))?;
        data.extend_from_slice(&snap.tail);
        let shown = edits_craft::open_bytes(Arc::new(data), &snap.password).map_err(|e| e.to_string())?;
        let found = m::list(&shown);
        drop(shown);
        let engine = &app.state::<crate::AppState>().engine;
        let mut maps: HashMap<u32, Affine> = HashMap::new();
        let mut out = Vec::new();
        for x in found.measurements {
            let page = x.page as u32;
            let map = match maps.get(&page) {
                Some(a) => *a,
                None => {
                    let a = affine(engine, doc, page)?;
                    maps.insert(page, a);
                    a
                }
            };
            out.push(Listed {
                page,
                kind: x.reading.kind.name(),
                value: x.reading.value,
                unit: x.reading.unit.clone(),
                label: x.reading.label.clone(),
                ratio: x.scale.ratio.clone(),
                points: x.points.iter().map(|p| map.frac(*p)).collect(),
                author: x.author,
            });
        }
        Ok(Listing {
            measurements: out,
            unsupported: found
                .unsupported
                .into_iter()
                .map(|u| UnsupportedView { page: u.page as u32, reason: u.reason })
                .collect(),
            truncated: found.truncated,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A reading of `points` (fractions of `page`) at the page's scale, or at
/// `spec` when given; nothing is added.
#[tauri::command]
pub async fn measure_read(
    app: tauri::AppHandle,
    doc: DocId,
    page: u32,
    kind: MeasureKind,
    points: Vec<[f32; 2]>,
    spec: Option<ScaleSpec>,
    in_points: bool,
) -> Result<ReadingWithScale, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<ReadingWithScale, String> {
        prepare(&app, doc, page)?;
        let given = spec.map(|s| scale_of(&app, doc, &s)).transpose()?;
        let state = app.state::<MeasureState>();
        let all = state.lock();
        let pm = all.get(&doc).and_then(|d| d.pages.get(&page)).ok_or("the page is not ready to measure")?;
        let pts: Vec<Point> = points.iter().map(|p| pm.map.user(*p)).collect();
        let first = *pts.first().ok_or("no points")?;
        let scale = match given {
            Some(s) => s,
            None => scale_for(pm, first, in_points)?,
        };
        let r = m::reading(kind_of(kind), &pts, &scale).map_err(|e| e.to_string())?;
        Ok(ReadingWithScale { value: r.value, unit: r.unit, label: r.label, ratio: scale.ratio })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
pub struct ReadingWithScale {
    pub value: f64,
    pub unit: String,
    pub label: String,
    pub ratio: String,
}
