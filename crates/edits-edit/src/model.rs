//! Annotations as edits keeps them: in PDF user space (points, origin at the
//! bottom-left of the page's MediaBox, before /Rotate), ready to be written
//! into the file.

use serde::{Deserialize, Serialize};

use crate::pdf::{Dict, Obj};

/// Session-wide identifier of an annotation edits knows about.
pub type AnnotId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Highlight,
    Underline,
    StrikeOut,
    Squiggly,
    Ink,
    Line,
    /// Connected lines (a perimeter measurement, M23).
    PolyLine,
    /// A closed shape (an area measurement, M23).
    Polygon,
    Square,
    Circle,
    /// A sticky note: an icon with text that opens on demand.
    Note,
    /// A text box on the page.
    FreeText,
    /// A stamp: a word in a frame, or a picture.
    Stamp,
    /// A mark for redaction: what lies under it is taken out of the file
    /// when marks are applied (`Session::apply_redactions`).
    Redact,
    /// Any other kind found in a file: kept as it is, can be moved or deleted.
    Other,
}

impl Kind {
    /// The PDF /Subtype name.
    pub fn subtype(self) -> &'static str {
        match self {
            Kind::Highlight => "Highlight",
            Kind::Underline => "Underline",
            Kind::StrikeOut => "StrikeOut",
            Kind::Squiggly => "Squiggly",
            Kind::Ink => "Ink",
            Kind::Line => "Line",
            Kind::PolyLine => "PolyLine",
            Kind::Polygon => "Polygon",
            Kind::Square => "Square",
            Kind::Circle => "Circle",
            Kind::Note => "Text",
            Kind::FreeText => "FreeText",
            Kind::Stamp => "Stamp",
            Kind::Redact => "Redact",
            Kind::Other => "",
        }
    }

    pub fn from_subtype(s: &[u8]) -> Kind {
        match s {
            b"Highlight" => Kind::Highlight,
            b"Underline" => Kind::Underline,
            b"StrikeOut" => Kind::StrikeOut,
            b"Squiggly" => Kind::Squiggly,
            b"Ink" => Kind::Ink,
            b"Line" => Kind::Line,
            b"PolyLine" => Kind::PolyLine,
            b"Polygon" => Kind::Polygon,
            b"Square" => Kind::Square,
            b"Circle" => Kind::Circle,
            b"Text" => Kind::Note,
            b"FreeText" => Kind::FreeText,
            b"Stamp" => Kind::Stamp,
            b"Redact" => Kind::Redact,
            _ => Kind::Other,
        }
    }

    /// Text markup: drawn along the text, by quadrilaterals; not moved on its own.
    pub fn is_markup(self) -> bool {
        matches!(self, Kind::Highlight | Kind::Underline | Kind::StrikeOut | Kind::Squiggly)
    }

    /// edits can draw this kind's appearance (so colour and width can
    /// change). Stamps also need a label or picture: see [`Annot::drawable`].
    pub fn drawable(self) -> bool {
        self != Kind::Other
    }
}

/// What a measurement measures (M23): its intent (/IT) in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MeasureKind {
    /// A Line with /IT /LineDimension.
    Distance,
    /// A PolyLine with /IT /PolyLineDimension.
    Perimeter,
    /// A Polygon with /IT /PolygonDimension.
    Area,
}

impl MeasureKind {
    /// The annotation's /IT.
    pub fn intent(self) -> &'static str {
        match self {
            MeasureKind::Distance => "LineDimension",
            MeasureKind::Perimeter => "PolyLineDimension",
            MeasureKind::Area => "PolygonDimension",
        }
    }

    /// The annotation kind it is saved as.
    pub fn annot_kind(self) -> Kind {
        match self {
            MeasureKind::Distance => Kind::Line,
            MeasureKind::Perimeter => Kind::PolyLine,
            MeasureKind::Area => Kind::Polygon,
        }
    }

    fn from_intent(kind: Kind, it: &[u8]) -> Option<MeasureKind> {
        match (kind, it) {
            (Kind::Line, b"LineDimension") => Some(MeasureKind::Distance),
            (Kind::PolyLine, b"PolyLineDimension") => Some(MeasureKind::Perimeter),
            (Kind::Polygon, b"PolygonDimension") => Some(MeasureKind::Area),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            MeasureKind::Distance => "distance",
            MeasureKind::Perimeter => "perimeter",
            MeasureKind::Area => "area",
        }
    }
}

/// A measurement's data (M23): the scale it was made with and the value it
/// shows. The scale is the annotation's own, so a page scale set later does
/// not change it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Measure {
    pub kind: MeasureKind,
    /// The /Measure object in PDF syntax, as written into the file (a
    /// reference when read from another app's file).
    pub dict: Vec<u8>,
    /// The value drawn as the caption ("4.25 m"); empty for measurements
    /// from other apps, whose own appearance shows it.
    pub label: String,
}

/// Text size of a measurement's caption, in points.
pub const CAPTION_SIZE: f32 = 9.0;
/// Space around a caption's text on its white backing, in points.
pub const CAPTION_PAD: f32 = 2.0;

/// Kinds of annotation that are part of a form or of navigation, not
/// comments; they are never listed or edited as annotations.
pub fn is_structural(subtype: &[u8]) -> bool {
    matches!(subtype, b"Link" | b"Widget" | b"Popup" | b"PrinterMark" | b"TrapNet" | b"Watermark" | b"Screen")
}

/// One annotation. Geometry is in PDF user space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Annot {
    pub page: u32,
    pub kind: Kind,
    /// The PDF subtype as written in the file (for `Other`).
    #[serde(default)]
    pub subtype: String,
    /// Bounding rectangle: left, bottom, right, top.
    pub rect: [f32; 4],
    /// Text markup areas, each as /QuadPoints orders them: upper-left,
    /// upper-right, lower-left, lower-right (x, y pairs).
    #[serde(default)]
    pub quads: Vec<[f32; 8]>,
    /// Freehand strokes.
    #[serde(default)]
    pub ink: Vec<Vec<[f32; 2]>>,
    /// A line's ends: x1, y1, x2, y2.
    #[serde(default)]
    pub line: Option<[f32; 4]>,
    /// Corners of polylines and polygons (/Vertices), in order.
    #[serde(default)]
    pub vertices: Vec<[f32; 2]>,
    /// A measurement's kind, scale and caption (M23).
    #[serde(default)]
    pub measure: Option<Measure>,
    /// A line with an arrowhead at its end.
    #[serde(default)]
    pub arrow: bool,
    /// Red, green, blue, 0 to 1 (stroke, or the markup colour).
    pub color: [f32; 3],
    /// Fill of rectangles and ellipses.
    #[serde(default)]
    pub fill: Option<[f32; 3]>,
    /// 0 to 1.
    pub opacity: f32,
    /// Line width in points.
    #[serde(default = "one")]
    pub width: f32,
    /// Note text (/Contents).
    #[serde(default)]
    pub contents: String,
    /// Author (/T).
    #[serde(default)]
    pub author: String,
    /// Last change, as a PDF date string (D:YYYYMMDDHHmmSSZ).
    #[serde(default)]
    pub modified: String,
    /// edits draws the appearance stream. False for annotations from
    /// other apps until their look is changed: their own appearance is kept.
    #[serde(default = "yes")]
    pub own_ap: bool,
    /// Text size of text boxes and stamps, in points.
    #[serde(default = "twelve")]
    pub font_size: f32,
    /// A stamp's word.
    #[serde(default)]
    pub label: String,
    /// A stamp's picture.
    #[serde(default)]
    pub image: Option<std::sync::Arc<crate::image::PdfImage>>,
    /// Unique annotation name (`/NM`), for XFDF merge and reply threads (M22).
    #[serde(default)]
    pub nm: String,
    /// Parent annotation's `/NM` for reply threads (`/IRT`, M22).
    #[serde(default)]
    pub in_reply_to: Option<String>,
    /// Reply relationship (`/RT`, `"R"` or `"Group"`, M22).
    #[serde(default)]
    pub reply_type: Option<String>,
    /// Creation date (`/CreationDate`, PDF date string, M22).
    #[serde(default)]
    pub created: String,
    /// Named icon or stamp (`/Name`, e.g. `"Comment"`, `"Approved"`, M22).
    #[serde(default)]
    pub stamp_name: String,
}

fn twelve() -> f32 {
    12.0
}

/// Space between a text box's edge and its text, in points.
pub const TEXT_PAD: f32 = 3.0;
/// A stamp's margin around its word, as a share of its height.
pub const STAMP_PAD: f32 = 0.24;
/// A sticky note's icon size, in points.
pub const NOTE_SIZE: f32 = 20.0;

fn one() -> f32 {
    1.0
}

fn yes() -> bool {
    true
}

impl Annot {
    pub fn new(page: u32, kind: Kind) -> Self {
        Annot {
            page,
            kind,
            subtype: kind.subtype().into(),
            rect: [0.0; 4],
            quads: Vec::new(),
            ink: Vec::new(),
            line: None,
            vertices: Vec::new(),
            measure: None,
            arrow: false,
            color: [0.0; 3],
            fill: None,
            opacity: 1.0,
            width: 1.0,
            contents: String::new(),
            author: String::new(),
            modified: String::new(),
            own_ap: true,
            font_size: 12.0,
            label: String::new(),
            image: None,
            nm: String::new(),
            in_reply_to: None,
            reply_type: None,
            created: String::new(),
            stamp_name: String::new(),
        }
    }

    /// edits can draw this annotation's appearance.
    pub fn drawable(&self) -> bool {
        match self.kind {
            Kind::Stamp => !self.label.is_empty() || self.image.is_some(),
            k => k.drawable(),
        }
    }

    /// A text box's text laid out in its box.
    pub fn text_layout(&self) -> edits_text::Layout {
        let w = (self.rect[2] - self.rect[0] - 2.0 * TEXT_PAD).max(1.0);
        edits_text::layout(&self.contents, self.font_size, w)
    }

    /// Grows or shrinks a text box downwards to fit its text, keeping its top.
    pub fn fit_text(&mut self) {
        if self.kind != Kind::FreeText {
            return;
        }
        self.rect[1] = self.rect[3] - self.text_height();
    }

    /// The height a text box's text needs, padding included.
    fn text_height(&self) -> f32 {
        self.text_layout().height().max(self.font_size * 1.2) + 2.0 * TEXT_PAD
    }

    /// Makes a text box's font smaller until its text fits `height` points
    /// (`Fit::Shrink`, agents, M14); `fit_text` then sizes the box. Returns
    /// the size used.
    pub fn shrink_text_to(&mut self, height: f32) -> f32 {
        if self.kind == Kind::FreeText {
            let mut a = self.clone();
            self.font_size = crate::report::shrink_size(self.font_size, height, |size| {
                a.font_size = size;
                a.text_height()
            });
        }
        self.font_size
    }

    /// What a text box drew, fitted, when it was asked for `asked` points
    /// high (agents, M14).
    pub fn text_report(&self, asked: f32, fit: Option<crate::report::Fit>) -> crate::report::LayoutReport {
        let w = self.rect[2] - self.rect[0];
        let got = (w, self.rect[3] - self.rect[1]);
        crate::report::LayoutReport::sized(self.rect, (w, asked), got, fit).with_lines(&self.text_layout())
    }

    /// A stamp's frame around its word, its top-left corner at `left`, `top`.
    pub fn fit_label(&mut self, left: f32, top: f32) {
        let l = edits_text::layout(&self.label.replace('\n', " "), self.font_size, 0.0);
        let ink = l.ink().unwrap_or([0.0, 0.0, l.width, self.font_size]);
        // The appearance keeps 18% of the height clear above and below the
        // ink, and as much at each side; so the word is drawn at font_size.
        let h = (ink[3] - ink[1]) / (1.0 - 2.0 * STAMP_PAD);
        let w = ink[2] - ink[0] + 2.0 * STAMP_PAD * h;
        self.rect = [left, top - h, left + w, top];
    }

    /// The bounding rectangle of the quads, grown by `pad` points.
    pub fn quads_bounds(quads: &[[f32; 8]], pad: f32) -> [f32; 4] {
        bounds(quads.iter().flat_map(|q| (0..4).map(move |i| [q[2 * i], q[2 * i + 1]])), pad)
    }

    /// Recomputes /Rect from the geometry (for kinds that have geometry).
    pub fn fit_rect(&mut self) {
        let pad = self.width.max(1.0) / 2.0 + 1.0;
        let r = match self.kind {
            k if k.is_markup() => Annot::quads_bounds(&self.quads, 1.0),
            Kind::Ink => bounds(self.ink.iter().flatten().copied(), pad),
            Kind::Line => {
                let Some(l) = self.line else { return };
                // Room for an arrowhead, or a measurement's end ticks.
                let pad = if self.arrow { pad + self.width.max(1.0) * 4.0 } else { pad };
                let pad = if self.measure.is_some() { pad.max(TICK + 1.0) } else { pad };
                bounds([[l[0], l[1]], [l[2], l[3]]].into_iter(), pad)
            }
            Kind::PolyLine | Kind::Polygon => {
                if self.vertices.is_empty() {
                    return;
                }
                bounds(self.vertices.iter().copied(), pad)
            }
            _ => return,
        };
        self.rect = match self.caption_box() {
            Some(c) => [r[0].min(c[0]), r[1].min(c[1]), r[2].max(c[2]), r[3].max(c[3])],
            None => r,
        };
    }

    /// A measurement's caption: where its text starts (left, baseline) and
    /// the laid-out text, or None when it has none to draw.
    pub fn caption(&self) -> Option<(edits_text::Layout, f32, f32)> {
        let m = self.measure.as_ref().filter(|m| !m.label.is_empty())?;
        let lay = edits_text::layout(&m.label, CAPTION_SIZE, 0.0);
        let w = lay.lines.first().map_or(0.0, |l| l.width);
        let (cx, cy, above) = match m.kind {
            MeasureKind::Distance => {
                let l = self.line?;
                ((l[0] + l[2]) / 2.0, (l[1] + l[3]) / 2.0, true)
            }
            MeasureKind::Perimeter => {
                // The middle of the longest segment.
                let seg = self.vertices.windows(2).max_by(|a, b| seg_len(a).total_cmp(&seg_len(b)))?;
                ((seg[0][0] + seg[1][0]) / 2.0, (seg[0][1] + seg[1][1]) / 2.0, true)
            }
            MeasureKind::Area => {
                let c = centroid(&self.vertices)?;
                (c[0], c[1], false)
            }
        };
        let h = CAPTION_SIZE * 1.25;
        // Above the line, clear of its stroke; or centred in the shape.
        let bottom = if above { cy + self.width / 2.0 + CAPTION_PAD + 1.0 } else { cy - h / 2.0 };
        let baseline = bottom + CAPTION_SIZE * 0.3;
        Some((lay, cx - w / 2.0, baseline))
    }

    /// The caption's white backing (left, bottom, right, top).
    pub fn caption_box(&self) -> Option<[f32; 4]> {
        let (lay, x, baseline) = self.caption()?;
        let w = lay.lines.first().map_or(0.0, |l| l.width);
        let p = CAPTION_PAD;
        Some([x - p, baseline - CAPTION_SIZE * 0.3 - p / 2.0, x + w + p, baseline + CAPTION_SIZE * 0.95 + p / 2.0])
    }

    /// Moves the annotation by `dx`, `dy` points.
    pub fn translate(&mut self, dx: f32, dy: f32) {
        self.rect = [self.rect[0] + dx, self.rect[1] + dy, self.rect[2] + dx, self.rect[3] + dy];
        for q in &mut self.quads {
            for i in 0..4 {
                q[2 * i] += dx;
                q[2 * i + 1] += dy;
            }
        }
        for s in &mut self.ink {
            for p in s {
                p[0] += dx;
                p[1] += dy;
            }
        }
        if let Some(l) = &mut self.line {
            *l = [l[0] + dx, l[1] + dy, l[2] + dx, l[3] + dy];
        }
        for p in &mut self.vertices {
            p[0] += dx;
            p[1] += dy;
        }
    }

    /// Fits the annotation into a new rectangle, scaling its geometry.
    pub fn resize(&mut self, to: [f32; 4]) {
        let from = self.rect;
        let sx = (to[2] - to[0]) / (from[2] - from[0]).max(1e-3);
        let sy = (to[3] - to[1]) / (from[3] - from[1]).max(1e-3);
        let map = |p: &mut [f32; 2]| {
            p[0] = to[0] + (p[0] - from[0]) * sx;
            p[1] = to[1] + (p[1] - from[1]) * sy;
        };
        for s in &mut self.ink {
            s.iter_mut().for_each(map);
        }
        self.vertices.iter_mut().for_each(map);
        if let Some(l) = &mut self.line {
            let (mut a, mut b) = ([l[0], l[1]], [l[2], l[3]]);
            map(&mut a);
            map(&mut b);
            *l = [a[0], a[1], b[0], b[1]];
        }
        self.rect = to;
    }

    /// Reads an annotation dictionary. None for kinds that are not comments.
    pub fn from_dict(page: u32, d: &Dict) -> Option<Annot> {
        let subtype = d.name(b"Subtype")?;
        if is_structural(subtype) {
            return None;
        }
        let kind = Kind::from_subtype(subtype);
        let nums = |k: &[u8]| d.get(k).and_then(Obj::numbers);
        let rect = nums(b"Rect").filter(|r| r.len() == 4)?;
        let rect = [rect[0].min(rect[2]), rect[1].min(rect[3]), rect[0].max(rect[2]), rect[1].max(rect[3])];
        let color = |k: &[u8]| -> Option<[f32; 3]> {
            let c = nums(k)?;
            match c.len() {
                1 => Some([c[0]; 3]),
                3 => Some([c[0], c[1], c[2]]),
                4 => Some([(1.0 - c[0]) * (1.0 - c[3]), (1.0 - c[1]) * (1.0 - c[3]), (1.0 - c[2]) * (1.0 - c[3])]),
                _ => None,
            }
        };
        let width = d
            .get(b"BS")
            .and_then(Obj::as_dict)
            .and_then(|bs| bs.get(b"W"))
            .and_then(Obj::as_f32)
            .or_else(|| nums(b"Border").and_then(|b| b.get(2).copied()))
            .unwrap_or(1.0);
        let mut a = Annot::new(page, kind);
        a.subtype = String::from_utf8_lossy(subtype).into_owned();
        a.rect = rect;
        a.color = color(b"C").unwrap_or([0.0; 3]);
        a.fill = color(b"IC");
        a.opacity = d.get(b"CA").and_then(Obj::as_f32).unwrap_or(1.0).clamp(0.0, 1.0);
        a.width = width.clamp(0.0, 100.0);
        a.contents = d.get(b"Contents").and_then(Obj::text).unwrap_or_default();
        a.author = d.get(b"T").and_then(Obj::text).unwrap_or_default();
        a.modified = d.get(b"M").and_then(Obj::text).unwrap_or_default();
        a.created = d.get(b"CreationDate").and_then(Obj::text).unwrap_or_default();
        a.nm = d.get(b"NM").and_then(Obj::text).unwrap_or_default();
        a.reply_type = d.name(b"RT").map(|n| String::from_utf8_lossy(n).into_owned());
        a.stamp_name = d.name(b"Name").map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
        a.own_ap = false;
        if kind == Kind::Stamp {
            a.label = d.get(b"EditsLabel").and_then(Obj::text).unwrap_or_default();
        }
        if kind == Kind::FreeText {
            a.fill = color(b"C");
            // "/Helv 12 Tf 0 0 1 rg": size and colour from the default appearance.
            let da = d.get(b"DA").and_then(Obj::text).unwrap_or_default();
            let words: Vec<&str> = da.split_whitespace().collect();
            if let Some(i) = words.iter().position(|w| *w == "Tf")
                && let Some(size) = i.checked_sub(1).and_then(|k| words[k].parse::<f32>().ok())
            {
                a.font_size = size.clamp(1.0, 200.0);
            }
            if let Some(i) = words.iter().position(|w| *w == "rg")
                && i >= 3
                && let (Ok(r), Ok(g), Ok(b)) = (words[i - 3].parse(), words[i - 2].parse(), words[i - 1].parse())
            {
                a.color = [r, g, b];
            }
            a.width =
                d.get(b"BS").and_then(Obj::as_dict).and_then(|bs| bs.get(b"W")).and_then(Obj::as_f32).unwrap_or(0.0);
        }
        if kind.is_markup() {
            let q = nums(b"QuadPoints").unwrap_or_default();
            a.quads = q.as_chunks::<8>().0.to_vec();
        }
        if kind == Kind::Ink {
            a.ink = d
                .get(b"InkList")
                .and_then(Obj::as_array)
                .map(|strokes| strokes.iter().filter_map(Obj::numbers).map(|s| s.as_chunks::<2>().0.to_vec()).collect())
                .unwrap_or_default();
        }
        if matches!(kind, Kind::PolyLine | Kind::Polygon) {
            a.vertices = nums(b"Vertices").map(|v| v.as_chunks::<2>().0.to_vec()).unwrap_or_default();
        }
        if let Some(mk) = d.name(b"IT").and_then(|it| MeasureKind::from_intent(kind, it))
            && let Some(m) = d.get(b"Measure")
        {
            let mut dict = Vec::new();
            crate::pdf::object::write(m, &mut dict);
            a.measure = Some(Measure { kind: mk, dict, label: String::new() });
        }
        if kind == Kind::Line {
            a.line = nums(b"L").filter(|l| l.len() == 4).map(|l| [l[0], l[1], l[2], l[3]]);
            a.arrow = d
                .get(b"LE")
                .and_then(Obj::as_array)
                .and_then(|le| le.get(1))
                .is_some_and(|e| matches!(e, Obj::Name(n) if n != b"None"));
        }
        Some(a)
    }
}

/// Half the length of a distance measurement's end ticks, in points.
pub const TICK: f32 = 4.0;

fn seg_len(s: &[[f32; 2]]) -> f32 {
    (s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1])
}

/// A polygon's centre of area; the mean of its corners when it has none.
fn centroid(v: &[[f32; 2]]) -> Option<[f32; 2]> {
    let first = *v.first()?;
    let (mut a, mut cx, mut cy) = (0.0f64, 0.0f64, 0.0f64);
    for (p, q) in v.iter().zip(v.iter().cycle().skip(1)).take(v.len()) {
        // Relative to the first corner, so large coordinates keep their precision.
        let (x0, y0) = ((p[0] - first[0]) as f64, (p[1] - first[1]) as f64);
        let (x1, y1) = ((q[0] - first[0]) as f64, (q[1] - first[1]) as f64);
        let c = x0 * y1 - x1 * y0;
        a += c;
        cx += (x0 + x1) * c;
        cy += (y0 + y1) * c;
    }
    if a.abs() < 1e-9 {
        let n = v.len() as f32;
        return Some([v.iter().map(|p| p[0]).sum::<f32>() / n, v.iter().map(|p| p[1]).sum::<f32>() / n]);
    }
    Some([first[0] + (cx / (3.0 * a)) as f32, first[1] + (cy / (3.0 * a)) as f32])
}

/// Bounding rectangle of points, grown by `pad`.
fn bounds(points: impl Iterator<Item = [f32; 2]>, pad: f32) -> [f32; 4] {
    let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for p in points {
        r[0] = r[0].min(p[0]);
        r[1] = r[1].min(p[1]);
        r[2] = r[2].max(p[0]);
        r[3] = r[3].max(p[1]);
    }
    if r[0] > r[2] {
        return [0.0; 4];
    }
    [r[0] - pad, r[1] - pad, r[2] + pad, r[3] + pad]
}

/// The current time as a PDF date string.
pub fn pdf_date_now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (y, mo, d, h, mi, s) = civil(secs as i64);
    format!("D:{y:04}{mo:02}{d:02}{h:02}{mi:02}{s:02}Z")
}

/// Unix seconds to UTC calendar date and time (Howard Hinnant's algorithm).
fn civil(t: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = t.div_euclid(86_400);
    let rem = t.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, (rem / 3600) as u32, (rem % 3600 / 60) as u32, (rem % 60) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::object::parse;

    #[test]
    fn civil_dates() {
        assert_eq!(civil(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil(951_782_400), (2000, 2, 29, 0, 0, 0));
    }

    #[test]
    fn bounds_of_quads() {
        let q = [[10.0, 20.0, 30.0, 20.0, 10.0, 5.0, 30.0, 5.0]];
        assert_eq!(Annot::quads_bounds(&q, 1.0), [9.0, 4.0, 31.0, 21.0]);
    }

    #[test]
    fn reads_annotations_from_other_apps() {
        let src = b"<< /Type /Annot /Subtype /Ink /Rect [10 10 60 40] /C [0 0 1] /CA 0.5 /BS << /W 3 >> \
                    /InkList [[10 10 20 20 30 10] [40 40 50 30]] /Contents (hi) /T <FEFF00410042> >>";
        let d = parse(src, &mut 0).unwrap();
        let a = Annot::from_dict(2, d.as_dict().unwrap()).unwrap();
        assert_eq!(a.kind, Kind::Ink);
        assert_eq!(a.ink.len(), 2);
        assert_eq!(a.ink[0][2], [30.0, 10.0]);
        assert_eq!(a.width, 3.0);
        assert_eq!(a.opacity, 0.5);
        assert_eq!(a.author, "AB");
        assert!(!a.own_ap);
        let link = parse(b"<< /Subtype /Link /Rect [0 0 1 1] >>", &mut 0).unwrap();
        assert!(Annot::from_dict(0, link.as_dict().unwrap()).is_none());
        let clip = parse(b"<< /Subtype /FileAttachment /Rect [0 0 10 10] >>", &mut 0).unwrap();
        assert_eq!(Annot::from_dict(0, clip.as_dict().unwrap()).unwrap().kind, Kind::Other);
        let ft = parse(b"<< /Subtype /FreeText /Rect [0 0 10 10] /DA (/Helv 9 Tf 0 0 1 rg) >>", &mut 0).unwrap();
        let ft = Annot::from_dict(0, ft.as_dict().unwrap()).unwrap();
        assert_eq!((ft.kind, ft.font_size, ft.color), (Kind::FreeText, 9.0, [0.0, 0.0, 1.0]));
    }

    #[test]
    fn translate_and_resize_move_the_geometry() {
        let mut a = Annot::new(0, Kind::Line);
        a.line = Some([0.0, 0.0, 10.0, 10.0]);
        a.rect = [0.0, 0.0, 10.0, 10.0];
        a.translate(5.0, 1.0);
        assert_eq!(a.line, Some([5.0, 1.0, 15.0, 11.0]));
        a.resize([5.0, 1.0, 25.0, 21.0]);
        assert_eq!(a.line, Some([5.0, 1.0, 25.0, 21.0]));
    }

    #[test]
    fn a_text_box_reports_its_lines_and_shrinks_to_fit() {
        let text = "A note long enough to wrap onto several lines in a narrow box.";
        let mut a = Annot::new(0, Kind::FreeText);
        a.contents = text.into();
        a.rect = [100.0, 500.0, 220.0, 530.0];
        let asked = 30.0;
        let mut b = a.clone();
        a.fit_text();
        let r = a.text_report(asked, None);
        assert!(r.lines.unwrap() > 1 && r.wrapped == Some(true), "{r:?}");
        let over = r.overflow.and_then(|e| e.height).expect("taller than asked");
        assert!((a.rect[3] - a.rect[1] - asked - over).abs() < 0.06);
        let size = b.shrink_text_to(asked);
        assert!(size < 12.0, "{size}");
        b.fit_text();
        assert!(b.rect[3] - b.rect[1] <= asked + 0.06, "{:?}", b.rect);
        assert!(b.text_report(asked, Some(crate::report::Fit::Shrink)).overflow.is_none());
    }
}
