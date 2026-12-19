//! Runs a page's content streams with the graphics and text state of PDF
//! 32000 §8–9, and records what was drawn: text runs glyph by glyph,
//! images, form objects, paths and shadings, each with where it is on the
//! page and which operators drew it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::font::Font;
use super::lex::{self, Op};
use super::{Element, Glyph, ImageEl, PathEl, Src, StreamId, TextRun};
use crate::pdf::object::{Dict, Obj, Ref};
use crate::pdf::{PdfFile, Source, file::decode};

pub type Matrix = [f64; 6];

pub const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// The matrix that undoes `m`; None when it squashes the plane flat.
pub fn invert(m: &Matrix) -> Option<Matrix> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(m[4] * a + m[5] * c), -(m[4] * b + m[5] * d)])
}

/// `a` then `b` (row vectors, as PDF writes them: [x y 1] × M).
pub fn mul(a: &Matrix, b: &Matrix) -> Matrix {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

pub fn apply(m: &Matrix, x: f64, y: f64) -> (f64, f64) {
    (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5])
}

/// Bounding box of points: [x0, y0, x1, y1].
#[derive(Debug, Clone, Copy)]
struct BBox([f64; 4]);

impl BBox {
    fn empty() -> BBox {
        BBox([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY])
    }
    fn add(&mut self, (x, y): (f64, f64)) {
        if x.is_finite() && y.is_finite() {
            let b = &mut self.0;
            b[0] = b[0].min(x);
            b[1] = b[1].min(y);
            b[2] = b[2].max(x);
            b[3] = b[3].max(y);
        }
    }
    fn is_empty(&self) -> bool {
        self.0[0] > self.0[2]
    }
    fn of(m: &Matrix, r: [f64; 4]) -> BBox {
        let mut b = BBox::empty();
        for (x, y) in [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])] {
            b.add(apply(m, x, y));
        }
        b
    }
    fn f32(&self) -> [f32; 4] {
        if self.is_empty() { [0.0; 4] } else { self.0.map(|v| v as f32) }
    }
}

#[derive(Clone)]
struct GState {
    ctm: Matrix,
    fill: [f32; 3],
    paint: super::Paint,
    stroke: [f32; 3],
    font: Option<(Vec<u8>, Arc<Font>)>,
    size: f64,
    char_spacing: f64,
    word_spacing: f64,
    h_scale: f64,
    leading: f64,
    rise: f64,
    mode: u8,
}

impl GState {
    fn new(ctm: Matrix) -> Self {
        GState {
            ctm,
            fill: [0.0; 3],
            paint: super::Paint::default(),
            stroke: [0.0; 3],
            font: None,
            size: 0.0,
            char_spacing: 0.0,
            word_spacing: 0.0,
            h_scale: 1.0,
            leading: 0.0,
            rise: 0.0,
            mode: 0,
        }
    }
}

/// Form objects inside form objects deeper than this are not read.
const MAX_FORM_DEPTH: usize = 8;
/// Glyphs recorded per page; beyond it the page is reported as cut short.
const MAX_GLYPHS: usize = 1_000_000;
/// Graphics states saved with q and not restored (hostile files).
const MAX_STACK: usize = 256;

pub struct Interp<'f, S: Source> {
    f: &'f PdfFile<S>,
    gs: GState,
    stack: Vec<GState>,
    tm: Matrix,
    tlm: Matrix,
    fonts: HashMap<Ref, Arc<Font>>,
    forms_open: HashSet<Ref>,
    path: BBox,
    path_start: Option<usize>,
    /// `W` or `W*` came with the path being built.
    path_clip: bool,
    /// Open marked content: for each level, its /ActualText and the first
    /// element drawn inside it.
    marked: Vec<(Option<String>, usize)>,
    glyphs: usize,
    pub elements: Vec<Element>,
    pub warnings: Vec<String>,
}

impl<'f, S: Source> Interp<'f, S> {
    pub fn new(f: &'f PdfFile<S>) -> Self {
        Interp {
            f,
            gs: GState::new(IDENTITY),
            stack: Vec::new(),
            tm: IDENTITY,
            tlm: IDENTITY,
            fonts: HashMap::new(),
            forms_open: HashSet::new(),
            path: BBox::empty(),
            path_start: None,
            path_clip: false,
            marked: Vec::new(),
            glyphs: 0,
            elements: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn warn(&mut self, w: String) {
        if self.warnings.len() < 50 && !self.warnings.contains(&w) {
            self.warnings.push(w);
        }
    }

    fn sub(&self, res: &Dict, key: &[u8]) -> Option<Dict> {
        self.f.resolve(res.get(key)?).ok()?.as_dict().cloned()
    }

    fn font(&mut self, res: &Dict, name: &[u8]) -> Arc<Font> {
        let Some(fonts) = self.sub(res, b"Font") else {
            self.warn(format!("no font resources for /{}", String::from_utf8_lossy(name)));
            return Arc::new(Font::missing());
        };
        match fonts.get(name) {
            Some(Obj::Ref(r)) => {
                if let Some(font) = self.fonts.get(r) {
                    return font.clone();
                }
                let font = match self.f.get(*r).ok().and_then(|o| o.as_dict().cloned()) {
                    Some(d) => {
                        let mut font = Font::load(self.f, &d);
                        font.dict = Some(*r);
                        Arc::new(font)
                    }
                    None => Arc::new(Font::missing()),
                };
                self.fonts.insert(*r, font.clone());
                font
            }
            Some(Obj::Dict(d)) => Arc::new(Font::load(self.f, d)),
            _ => {
                self.warn(format!("missing font /{}", String::from_utf8_lossy(name)));
                Arc::new(Font::missing())
            }
        }
    }

    /// Runs one content stream. `ops` are its operators, `res` its resources.
    pub fn run(&mut self, ops: &[Op], res: &Dict, stream: StreamId, depth: usize) {
        let base_stack = self.stack.len();
        for (i, op) in ops.iter().enumerate() {
            if self.glyphs > MAX_GLYPHS {
                self.warn("too many glyphs; the rest of the page was not read".into());
                return;
            }
            self.op(op, i, res, &stream, depth);
        }
        // A stream that leaves states saved gets them back here, so a form
        // object cannot change the page's state.
        if depth > 0 {
            while self.stack.len() > base_stack {
                if let Some(g) = self.stack.pop() {
                    self.gs = g;
                }
            }
        }
    }

    fn src(stream: &StreamId, ops: std::ops::Range<usize>) -> Src {
        Src { stream: stream.clone(), ops }
    }

    fn op(&mut self, op: &Op, i: usize, res: &Dict, stream: &StreamId, depth: usize) {
        let n = |k: usize| op.num(k).unwrap_or(0.0);
        match op.name.as_slice() {
            // Graphics state.
            b"q" => {
                if self.stack.len() < MAX_STACK {
                    self.stack.push(self.gs.clone());
                }
            }
            b"Q" => {
                if let Some(g) = self.stack.pop() {
                    self.gs = g;
                }
            }
            b"cm" => {
                if let Some(v) = op.nums(6) {
                    let m = [v[0], v[1], v[2], v[3], v[4], v[5]];
                    self.gs.ctm = mul(&m, &self.gs.ctm);
                }
            }
            b"gs" => {
                if let Some(Obj::Name(name)) = op.args.last()
                    && let Some(egs) = self.sub(res, b"ExtGState")
                    && let Some(g) = egs.get(name).and_then(|o| self.f.resolve(o).ok())
                    && let Some(g) = g.as_dict()
                    && let Some(Obj::Array(a)) = g.get(b"Font").and_then(|o| self.f.resolve(o).ok())
                    && let [Obj::Ref(r), size] = a.as_slice()
                {
                    let font = match self.fonts.get(r) {
                        Some(font) => font.clone(),
                        None => {
                            let d = self.f.get(*r).ok().and_then(|o| o.as_dict().cloned()).unwrap_or_default();
                            let mut font = Font::load(self.f, &d);
                            font.dict = Some(*r);
                            let font = Arc::new(font);
                            self.fonts.insert(*r, font.clone());
                            font
                        }
                    };
                    self.gs.font = Some((Vec::new(), font));
                    self.gs.size = size.as_f32().unwrap_or(0.0) as f64;
                }
            }
            // Colour, as RGB for the text runs.
            b"g" => {
                self.gs.fill = [n(0) as f32; 3];
                self.gs.paint = paint(b"DeviceGray", op);
            }
            b"G" => self.gs.stroke = [n(0) as f32; 3],
            b"rg" => {
                self.gs.fill = [n(0) as f32, n(1) as f32, n(2) as f32];
                self.gs.paint = paint(b"DeviceRGB", op);
            }
            b"RG" => self.gs.stroke = [n(0) as f32, n(1) as f32, n(2) as f32],
            b"k" => {
                self.gs.fill = cmyk(op);
                self.gs.paint = paint(b"DeviceCMYK", op);
            }
            b"K" => self.gs.stroke = cmyk(op),
            b"cs" => {
                self.gs.fill = [0.0; 3];
                if let Some(Obj::Name(space)) = op.args.last() {
                    self.gs.paint = super::Paint { space: space.clone(), args: Vec::new() };
                }
            }
            b"CS" => self.gs.stroke = [0.0; 3],
            b"sc" | b"scn" => {
                if let Some(c) = colour(op) {
                    self.gs.fill = c;
                }
                self.gs.paint.args = op.args.clone();
            }
            b"SC" | b"SCN" => {
                if let Some(c) = colour(op) {
                    self.gs.stroke = c;
                }
            }
            // Paths.
            b"m" | b"l" => {
                self.path_start.get_or_insert(i);
                self.path.add(apply(&self.gs.ctm, n(0), n(1)));
            }
            b"c" => {
                self.path_start.get_or_insert(i);
                for k in 0..3 {
                    self.path.add(apply(&self.gs.ctm, n(2 * k), n(2 * k + 1)));
                }
            }
            b"v" | b"y" => {
                self.path_start.get_or_insert(i);
                for k in 0..2 {
                    self.path.add(apply(&self.gs.ctm, n(2 * k), n(2 * k + 1)));
                }
            }
            b"re" => {
                self.path_start.get_or_insert(i);
                let (x, y, w, h) = (n(0), n(1), n(2), n(3));
                let b = BBox::of(&self.gs.ctm, [x, y, x + w, y + h]);
                self.path.add((b.0[0], b.0[1]));
                self.path.add((b.0[2], b.0[3]));
            }
            b"h" => {}
            b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n" => {
                let start = self.path_start.take().unwrap_or(i);
                let bbox = std::mem::replace(&mut self.path, BBox::empty());
                let name = op.name.as_slice();
                let clip = std::mem::take(&mut self.path_clip);
                if name != b"n" && !bbox.is_empty() {
                    self.elements.push(Element::Path(PathEl {
                        bbox: bbox.f32(),
                        stroke: matches!(name, b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*"),
                        fill: !matches!(name, b"S" | b"s"),
                        clip,
                        ctm: self.gs.ctm,
                        src: Self::src(stream, start..i + 1),
                    }));
                }
            }
            b"W" | b"W*" => self.path_clip = true,
            // Marked content: /ActualText gives the text of what is drawn
            // inside (producers use it where glyphs and letters do not match
            // one to one: Chrome draws an Arabic letter as its dotless body
            // and its dots, each mapped to nothing).
            b"BMC" => self.marked.push((None, self.elements.len())),
            b"BDC" => {
                let props = match op.args.last() {
                    Some(Obj::Dict(d)) => Some(d.clone()),
                    Some(Obj::Name(n)) => self
                        .sub(res, b"Properties")
                        .and_then(|p| p.get(n).cloned())
                        .and_then(|o| self.f.resolve(&o).ok().and_then(|o| o.as_dict().cloned())),
                    _ => None,
                };
                let actual = props
                    .and_then(|p| p.get(b"ActualText").cloned())
                    .and_then(|o| self.f.resolve(&o).ok())
                    .and_then(|o| o.text());
                self.marked.push((actual, self.elements.len()));
            }
            b"EMC" => {
                if let Some((Some(text), start)) = self.marked.pop() {
                    self.actual_text(start, text);
                }
            }
            b"sh" => {
                self.elements.push(Element::Shading(Self::src(stream, i..i + 1)));
            }
            // Images and form objects.
            b"BI" => {
                let bbox = BBox::of(&self.gs.ctm, [0.0, 0.0, 1.0, 1.0]);
                self.elements.push(Element::Image(ImageEl {
                    bbox: bbox.f32(),
                    matrix: self.gs.ctm,
                    name: None,
                    obj_ref: None,
                    src: Self::src(stream, i..i + 1),
                }));
            }
            b"Do" => self.xobject(op, i, res, stream, depth),
            // Text.
            b"BT" => {
                self.tm = IDENTITY;
                self.tlm = IDENTITY;
            }
            b"ET" => {}
            b"Tf" => {
                if let (Some(Obj::Name(name)), Some(size)) = (op.args.first(), op.num(1)) {
                    let font = self.font(res, name);
                    self.gs.font = Some((name.clone(), font));
                    self.gs.size = size;
                }
            }
            b"Tc" => self.gs.char_spacing = n(0),
            b"Tw" => self.gs.word_spacing = n(0),
            b"Tz" => self.gs.h_scale = n(0) / 100.0,
            b"TL" => self.gs.leading = n(0),
            b"Ts" => self.gs.rise = n(0),
            b"Tr" => self.gs.mode = n(0).clamp(0.0, 7.0) as u8,
            b"Td" => self.next_line(n(0), n(1)),
            b"TD" => {
                self.gs.leading = -n(1);
                self.next_line(n(0), n(1));
            }
            b"Tm" => {
                if let Some(v) = op.nums(6) {
                    self.tm = [v[0], v[1], v[2], v[3], v[4], v[5]];
                    self.tlm = self.tm;
                }
            }
            b"T*" => self.next_line(0.0, -self.gs.leading),
            b"Tj" => {
                if let Some(Obj::Str(s)) = op.args.last() {
                    let run = self.show(&[Obj::Str(s.clone())], Self::src(stream, i..i + 1));
                    self.push_run(run);
                }
            }
            b"TJ" => {
                if let Some(Obj::Array(a)) = op.args.last() {
                    let run = self.show(a, Self::src(stream, i..i + 1));
                    self.push_run(run);
                }
            }
            b"'" => {
                self.next_line(0.0, -self.gs.leading);
                if let Some(Obj::Str(s)) = op.args.last() {
                    let run = self.show(&[Obj::Str(s.clone())], Self::src(stream, i..i + 1));
                    self.push_run(run);
                }
            }
            b"\"" => {
                self.gs.word_spacing = n(0);
                self.gs.char_spacing = n(1);
                self.next_line(0.0, -self.gs.leading);
                if let Some(Obj::Str(s)) = op.args.last() {
                    let run = self.show(&[Obj::Str(s.clone())], Self::src(stream, i..i + 1));
                    self.push_run(run);
                }
            }
            _ => {}
        }
    }

    fn next_line(&mut self, tx: f64, ty: f64) {
        self.tlm = mul(&[1.0, 0.0, 0.0, 1.0, tx, ty], &self.tlm);
        self.tm = self.tlm;
    }

    fn push_run(&mut self, run: Option<TextRun>) {
        if let Some(run) = run {
            self.glyphs += run.glyphs.len();
            self.elements.push(Element::Text(run));
        }
    }

    /// Shows strings and adjustments (Tj, TJ, ', ").
    fn show(&mut self, parts: &[Obj], src: Src) -> Option<TextRun> {
        let (key, font) = match &self.gs.font {
            Some((k, f)) => (k.clone(), f.clone()),
            None => {
                self.warn("text shown before a font was chosen".into());
                return None;
            }
        };
        if font.vertical {
            self.warn(format!("vertical text in {}: positions are rough", font.name));
        }
        if font.approx_widths && font.kind != super::font::FontKind::Type0 {
            self.warn(format!("no widths for {}: positions are estimates", font.name));
        }
        let g = &self.gs;
        let (size, th, tc, tw, rise) = (g.size, g.h_scale, g.char_spacing, g.word_spacing, g.rise);
        let scale = [size * th, 0.0, 0.0, size, 0.0, rise];
        let mut glyphs = Vec::new();
        let mut bbox = BBox::empty();
        let start_trm = mul(&mul(&scale, &self.tm), &g.ctm);
        for part in parts {
            match part {
                Obj::Str(s) => {
                    for (code, len) in font.codes(s) {
                        let trm = mul(&mul(&scale, &self.tm), &self.gs.ctm);
                        let w0 = font.width(code);
                        // A mark's box is where its ink is (it has no advance).
                        let (x0, x1) = match font.mark_ink.get(&code) {
                            Some(&(a, b)) => (a as f64, b as f64),
                            None => (0.0, w0),
                        };
                        let gb = BBox::of(&trm, [x0, font.descent, x1, font.ascent]);
                        let origin = apply(&trm, 0.0, 0.0);
                        let spacing = tc + if len == 1 && code == 32 { tw } else { 0.0 };
                        let tx = (w0 * size + spacing) * th;
                        self.tm = mul(&[1.0, 0.0, 0.0, 1.0, tx, 0.0], &self.tm);
                        let next = apply(&mul(&mul(&scale, &self.tm), &self.gs.ctm), 0.0, 0.0);
                        let adv = (next.0 - origin.0).hypot(next.1 - origin.1);
                        bbox.add((gb.0[0], gb.0[1]));
                        bbox.add((gb.0[2], gb.0[3]));
                        glyphs.push(Glyph {
                            code,
                            len: len as u8,
                            text: font.text(code).unwrap_or_default(),
                            part: false,
                            x: origin.0 as f32,
                            y: origin.1 as f32,
                            adv: adv as f32,
                            bbox: gb.f32(),
                        });
                    }
                }
                Obj::Int(_) | Obj::Real(_) => {
                    let adj = part.as_f32().unwrap_or(0.0) as f64;
                    let tx = -adj / 1000.0 * size * th;
                    self.tm = mul(&[1.0, 0.0, 0.0, 1.0, tx, 0.0], &self.tm);
                }
                _ => {}
            }
        }
        if glyphs.is_empty() {
            return None;
        }
        // The size as drawn: the text matrix's vertical scale in user space.
        let drawn = (start_trm[2].hypot(start_trm[3])).abs();
        Some(TextRun {
            glyphs,
            font,
            font_key: key,
            size: drawn as f32,
            mode: self.gs.mode,
            fill: self.gs.fill,
            paint: self.gs.paint.clone(),
            matrix: start_trm,
            bbox: bbox.f32(),
            src,
            state: super::TextState { size, char_spacing: tc, word_spacing: tw, h_scale: th, rise },
        })
    }

    /// Gives the text runs drawn since element `start` the text `text`:
    /// the widest glyph takes it, the others become parts of it. Only for
    /// glyphs on one baseline: a span over lines is left as it is.
    fn actual_text(&mut self, start: usize, text: String) {
        let mut glyphs: Vec<(usize, usize)> = Vec::new();
        let mut base: Option<(f32, f32)> = None;
        for (el, e) in self.elements.iter().enumerate().skip(start) {
            let Element::Text(run) = e else { continue };
            for (g, glyph) in run.glyphs.iter().enumerate() {
                let (along, size) = (glyph.y, run.size.max(0.1));
                match base {
                    None => base = Some((along, size)),
                    Some((b, s)) if (b - along).abs() > s => return,
                    _ => {}
                }
                glyphs.push((el, g));
            }
            if glyphs.len() > 64 {
                return;
            }
        }
        let Some(&body) = glyphs.iter().max_by(|a, b| {
            let adv = |&(el, g): &(usize, usize)| match &self.elements[el] {
                Element::Text(r) => r.glyphs[g].adv,
                _ => 0.0,
            };
            adv(a).total_cmp(&adv(b))
        }) else {
            return;
        };
        for (el, g) in glyphs {
            if let Element::Text(run) = &mut self.elements[el] {
                let glyph = &mut run.glyphs[g];
                glyph.part = (el, g) != body;
                glyph.text = if (el, g) == body { text.clone() } else { String::new() };
            }
        }
    }

    fn xobject(&mut self, op: &Op, i: usize, res: &Dict, stream: &StreamId, depth: usize) {
        let Some(Obj::Name(name)) = op.args.last() else { return };
        let Some(xo) = self.sub(res, b"XObject") else { return };
        let r = xo.get(name).and_then(Obj::as_ref);
        let Some(Obj::Stream(d, raw)) = xo.get(name).and_then(|o| self.f.resolve(o).ok()) else { return };
        match d.name(b"Subtype") {
            Some(b"Image") => {
                let bbox = BBox::of(&self.gs.ctm, [0.0, 0.0, 1.0, 1.0]);
                self.elements.push(Element::Image(ImageEl {
                    bbox: bbox.f32(),
                    matrix: self.gs.ctm,
                    name: Some(name.clone()),
                    obj_ref: r,
                    src: Self::src(stream, i..i + 1),
                }));
            }
            Some(b"Form") => {
                let m: Matrix = match d.get(b"Matrix").and_then(Obj::numbers) {
                    Some(v) if v.len() == 6 => [0, 1, 2, 3, 4, 5].map(|k| v[k] as f64),
                    _ => IDENTITY,
                };
                let ctm = mul(&m, &self.gs.ctm);
                let bbox = d
                    .get(b"BBox")
                    .and_then(Obj::numbers)
                    .filter(|b| b.len() == 4)
                    .map(|b| BBox::of(&ctm, [b[0] as f64, b[1] as f64, b[2] as f64, b[3] as f64]))
                    .unwrap_or_else(BBox::empty);
                self.elements.push(Element::Form {
                    bbox: bbox.f32(),
                    name: name.clone(),
                    ctm: self.gs.ctm,
                    src: Self::src(stream, i..i + 1),
                });
                let Some(r) = r else { return };
                if depth >= MAX_FORM_DEPTH || !self.forms_open.insert(r) {
                    self.warn("form objects nested too deeply or in a loop".into());
                    return;
                }
                let form_res = match d.get(b"Resources").and_then(|o| self.f.resolve(o).ok()) {
                    Some(Obj::Dict(fr)) => fr,
                    _ => res.clone(),
                };
                if let Ok(data) = decode(&d, &raw) {
                    let ops = lex::ops(&data);
                    let saved = (self.gs.clone(), self.tm, self.tlm, self.path, self.path_start.take());
                    self.gs.ctm = ctm;
                    self.run(&ops, &form_res, StreamId::Form(r), depth + 1);
                    (self.gs, self.tm, self.tlm, self.path, self.path_start) = saved;
                }
                self.forms_open.remove(&r);
            }
            _ => {}
        }
    }
}

fn cmyk(op: &Op) -> [f32; 3] {
    let v = op.nums(4).unwrap_or_else(|| vec![0.0; 4]);
    let k = v[3];
    [((1.0 - v[0]) * (1.0 - k)) as f32, ((1.0 - v[1]) * (1.0 - k)) as f32, ((1.0 - v[2]) * (1.0 - k)) as f32]
}

/// A device colour set by `g`, `rg` or `k`.
fn paint(space: &[u8], op: &Op) -> super::Paint {
    super::Paint { space: space.to_vec(), args: op.args.clone() }
}

/// A colour from sc/scn operands by their count (gray, RGB or CMYK).
fn colour(op: &Op) -> Option<[f32; 3]> {
    let nums: Vec<f64> = op.args.iter().map_while(|o| o.as_f32().map(f64::from)).collect();
    match nums.len() {
        1 => Some([nums[0] as f32; 3]),
        3 => Some([nums[0] as f32, nums[1] as f32, nums[2] as f32]),
        4 => Some(cmyk(op)),
        _ => None,
    }
}
