//! Measuring (M23): PdfCraft's `pdfcraft-measure` for the arithmetic, on the
//! document as on screen. Scales, readings, page viewports (/VP), saved
//! measurements and the drawing's lines for snapping come from here; the
//! annotations and viewports themselves are written by edits' session
//! (`Session::add`, `Session::add_page_scale`), never by PdfCraft.

use std::panic::{AssertUnwindSafe, catch_unwind};

use edits_edit::pdf::{Dict as EDict, Obj};
use pdfcraft_cos::{Document, Object};
pub use pdfcraft_measure::length::{LengthUnit, parse_length};
pub use pdfcraft_measure::snap::{Geometry, Snap, SnapKind, SnapOptions, ortho};
pub use pdfcraft_measure::{Kind, Listing, Measurement, PageUnit, Point, Reading, Scale, Unsupported};

use crate::Error;

fn err(e: impl std::fmt::Display) -> Error {
    Error::Measure(e.to_string())
}

/// A PdfCraft object as edits' own (streams keep only their dictionary; a
/// scale has none).
pub fn to_obj(o: &Object) -> Obj {
    match o {
        Object::Null => Obj::Null,
        Object::Bool(b) => Obj::Bool(*b),
        Object::Int(i) => Obj::Int(*i),
        Object::Real(r) => Obj::Real(*r),
        Object::String(s) => Obj::Str(s.bytes.clone()),
        Object::Name(n) => Obj::Name(n.clone()),
        Object::Array(a) => Obj::Array(a.iter().map(to_obj).collect()),
        Object::Dict(d) => Obj::Dict(EDict(d.iter().map(|(k, v)| (k.clone(), to_obj(v))).collect())),
        Object::Stream(s) => Obj::Dict(EDict(s.dict.iter().map(|(k, v)| (k.clone(), to_obj(v))).collect())),
        Object::Ref(r) => Obj::Ref((r.num, r.generation)),
    }
}

/// A scale's /Measure dictionary in PDF syntax, for the session to write.
pub fn measure_bytes(scale: &Scale) -> Result<Vec<u8>, Error> {
    let d = scale.dictionary().map_err(err)?;
    let mut out = Vec::new();
    edits_edit::pdf::object::write(&to_obj(&Object::Dict(d)), &mut out);
    Ok(out)
}

/// A page's measurement viewports, last one first (the last that contains a
/// point gives its scale, ISO 32000-2 §12.9).
#[derive(Debug, Clone, Default)]
pub struct PageScales {
    pub viewports: Vec<PageViewport>,
}

#[derive(Debug, Clone)]
pub struct PageViewport {
    /// Left, bottom, right, top in user space.
    pub bbox: [f64; 4],
    pub name: String,
    /// The scale, or why it cannot be used.
    pub scale: Result<Scale, String>,
}

/// Most viewports read from one page.
const MAX_VIEWPORTS: usize = 1024;

impl PageScales {
    /// The scale in force at `at`: the last viewport that contains it.
    pub fn at(&self, at: Point) -> Option<&PageViewport> {
        self.viewports.iter().find(|v| {
            let b = v.bbox;
            at[0] >= b[0].min(b[2]) && at[0] <= b[0].max(b[2]) && at[1] >= b[1].min(b[3]) && at[1] <= b[1].max(b[3])
        })
    }
}

/// The viewports of page `page` (from 0) of `doc`.
pub fn page_scales(doc: &Document, page: usize) -> PageScales {
    catch_unwind(AssertUnwindSafe(|| {
        let mut out = PageScales::default();
        let Some(&r) = crate::pages(doc).get(page) else { return out };
        let p = doc.get(r);
        let Some(vp) = p.as_dict().and_then(|d| d.get(b"VP")) else { return out };
        let list = doc.resolve(vp);
        let Some(list) = list.as_array() else { return out };
        for v in list.iter().rev().take(MAX_VIEWPORTS) {
            let v = doc.resolve(v);
            let Some(d) = v.as_dict() else { continue };
            let bbox = d.get(b"BBox").map(|b| doc.resolve(b));
            let nums: Option<Vec<f64>> = bbox
                .as_deref()
                .and_then(Object::as_array)
                .filter(|a| a.len() == 4)
                .and_then(|a| a.iter().map(|x| doc.resolve(x).as_f64()).collect());
            let Some(b) = nums.filter(|b| b.iter().all(|x| x.is_finite())) else { continue };
            let name = d
                .get(b"Name")
                .map(|n| doc.resolve(n))
                .and_then(|n| n.as_string().map(pdfcraft_cos::PdfString::to_text))
                .unwrap_or_default();
            let scale = match d.get(b"Measure") {
                Some(m) => Scale::read(doc, m).map_err(|e| e.to_string()),
                None => Err("the viewport has no scale".into()),
            };
            out.viewports.push(PageViewport { bbox: [b[0], b[1], b[2], b[3]], name, scale });
        }
        out
    }))
    .unwrap_or_default()
}

/// The lines drawn on page `page`, for snapping (PdfCraft's limits apply).
pub fn geometry(doc: &Document, page: usize) -> Result<Geometry, Error> {
    match catch_unwind(AssertUnwindSafe(|| pdfcraft_measure::snap::geometry(doc, page))) {
        Ok(Ok(g)) => Ok(g),
        Ok(Err(e)) => Err(err(e)),
        Err(_) => Err(Error::Panicked),
    }
}

/// Every measurement saved in the document, with the ones that cannot be read.
pub fn list(doc: &Document) -> Listing {
    catch_unwind(AssertUnwindSafe(|| pdfcraft_measure::list(doc)))
        .unwrap_or_else(|_| Listing { truncated: true, ..Listing::default() })
}

/// The reading of `points` (user space) at `scale`. Live readings allow a
/// shape that is not finished yet.
pub fn reading(kind: Kind, points: &[Point], scale: &Scale) -> Result<Reading, Error> {
    pdfcraft_measure::reading(kind, points, scale).map_err(err)
}

/// A scale in points, for pages without one when the reader asks for it.
pub fn points_scale() -> Scale {
    square_units(Scale { ratio: "1 pt = 1 pt".into(), ..Scale::new(1.0, "pt", 2).unwrap_or_default() })
}

/// The ends of one point in user space, as `Scale::ratio` takes them.
const ONE_POINT: (Point, Point) = ([0.0, 0.0], [1.0, 0.0]);

/// A scale as typed: "1 cm = 1 m", "1 in = 8 ft", "1/4 in = 1 ft", or a
/// ratio "1:50" (millimetres on the page to metres in the world). The page
/// side is in pt, in, mm or cm.
pub fn parse_scale(text: &str, precision: u8) -> Result<Scale, Error> {
    let t = text.trim();
    if let Some((a, b)) = t.split_once('=') {
        let page = parse_length(a).map_err(err)?;
        let page_unit = page
            .unit
            .and_then(|u| PageUnit::from_label(u.label()))
            .ok_or_else(|| Error::Measure("the page side needs pt, in, mm or cm".into()))?;
        let (real, unit) = real_length(b)?;
        return Scale::ratio(ONE_POINT.0, ONE_POINT.1, page.value, page_unit, real, &unit, precision)
            .map(square_units)
            .map_err(err);
    }
    if let Some((a, b)) = t.split_once(':') {
        let (a, b) = (number(a)?, number(b)?);
        // 1:50 is 1 mm on the page for 50 mm in the world, read in metres.
        let mut s = Scale::ratio(ONE_POINT.0, ONE_POINT.1, a, PageUnit::Mm, b / 1000.0, "m", precision).map_err(err)?;
        s.ratio = format!("{}:{}", trim_number(a), trim_number(b));
        return Ok(square_units(s));
    }
    Err(Error::Measure("write a scale as \"1 cm = 1 m\" or \"1:50\"".into()))
}

/// A scale from two points `a`, `b` (user space) that are `real` apart in
/// the world ("3.5 m", "12 ft").
pub fn calibrate(a: Point, b: Point, real: &str, precision: u8) -> Result<Scale, Error> {
    let (value, unit) = real_length(real)?;
    let mut s = Scale::calibrate(a, b, value, &unit, precision).map_err(err)?;
    let pts = pdfcraft_measure::distance(a, b);
    s.ratio = format!("{} pt = {} {unit}", trim_number(pts), trim_number(value));
    Ok(square_units(s))
}

/// Areas named as Acrobat names them ("sq m", "sq ft"), not "m^2".
fn square_units(mut s: Scale) -> Scale {
    s.area_unit = format!("sq {}", s.unit);
    s
}

/// A real-world length and its unit label.
fn real_length(text: &str) -> Result<(f64, String), Error> {
    let l = parse_length(text).map_err(err)?;
    match l.unit {
        Some(u) => Ok((l.value, u.label().to_string())),
        None => {
            // A unit the length reader does not know ("2 blocks"): kept as written.
            let t = text.trim();
            let split = t.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(t.len());
            let unit = t[split..].trim();
            if unit.is_empty() {
                return Err(Error::Measure("give the length a unit, such as m or ft".into()));
            }
            Ok((number(&t[..split])?, unit.to_string()))
        }
    }
}

fn number(t: &str) -> Result<f64, Error> {
    let v: f64 =
        t.trim().replace(',', "").parse().map_err(|_| Error::Measure(format!("{} is not a number", t.trim())))?;
    if v.is_finite() && v > 0.0 { Ok(v) } else { Err(Error::Measure("a scale needs numbers above 0".into())) }
}

fn trim_number(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_scales_read_as_plans_write_them() {
        let s = parse_scale("1 cm = 1 m", 2).unwrap();
        // 1 cm is 28.3465 pt, so 1 pt is 1/28.3465 m.
        assert!((s.x - 1.0 / (72.0 / 2.54)).abs() < 1e-9, "{}", s.x);
        assert_eq!(s.unit, "m");
        let r = reading(Kind::Distance, &[[0.0, 0.0], [72.0 / 2.54 * 4.25, 0.0]], &s).unwrap();
        assert_eq!(r.label, "4.25 m");
        let s = parse_scale("1:50", 2).unwrap();
        assert_eq!(s.ratio, "1:50");
        let mm = 72.0 / 25.4;
        let r = reading(Kind::Distance, &[[0.0, 0.0], [100.0 * mm, 0.0]], &s).unwrap();
        assert!((r.value - 5.0).abs() < 1e-9, "{}", r.value);
        let s = parse_scale("1/4 in = 1 ft", 1).unwrap();
        let r = reading(Kind::Distance, &[[0.0, 0.0], [18.0 * 3.0, 0.0]], &s).unwrap();
        assert!((r.value - 3.0).abs() < 1e-9, "{}", r.value);
        assert!(parse_scale("1 m = 1 m", 2).is_err(), "the page side is never in metres");
        assert!(parse_scale("big", 2).is_err());
        assert!(parse_scale("1:0", 2).is_err());
    }

    #[test]
    fn calibration_from_a_known_length() {
        let s = calibrate([10.0, 10.0], [110.0, 10.0], "5 m", 2).unwrap();
        let r = reading(Kind::Area, &[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]], &s).unwrap();
        assert!((r.value - 1.0).abs() < 1e-9, "{}", r.value);
        assert_eq!(r.label, "1.00 sq m");
        assert!(calibrate([0.0, 0.0], [0.0, 0.0], "5 m", 2).is_err());
        assert!(calibrate([0.0, 0.0], [10.0, 0.0], "5", 2).is_err());
    }

    #[test]
    fn a_scale_becomes_a_measure_dictionary_edits_can_write() {
        let s = parse_scale("1 cm = 1 m", 2).unwrap();
        let bytes = measure_bytes(&s).unwrap();
        let o = edits_edit::pdf::object::parse(&bytes, &mut 0).unwrap();
        let d = o.as_dict().unwrap();
        assert_eq!(d.name(b"Type"), Some(&b"Measure"[..]));
        assert_eq!(d.get(b"R").and_then(Obj::text).as_deref(), Some("1 cm = 1 m"));
    }
}
