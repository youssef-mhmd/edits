//! Print layouts (M26) with PdfCraft's `pdfcraft-print`: the pages to print
//! laid out on sheets the way Acrobat's Print dialog does it (page sizing,
//! several pages per sheet, booklets, posters), written as a PDF of sheets.
//!
//! The source is the document as on screen ([`open_session`]): unsaved
//! changes print, and a paragraph open for typing is written by the front end
//! before Print opens. The sheets PDF is a new, unencrypted file; it goes to a
//! temporary folder for printing, or where an agent asks.

use std::panic::{AssertUnwindSafe, catch_unwind};

use edits_edit::Session;
use pdfcraft_cos::Document;
use pdfcraft_print::{Binding, BookletSubset, Content, Layout, MAX_CREEP, Orientation, PageOrder, Settings, SizeMode};
use serde::{Deserialize, Serialize};

use crate::{Error, open_session};

/// Pages per sheet the dialog offers; any count from 2 to [`MAX_PER_SHEET`] is taken.
pub const PER_SHEET: [usize; 5] = [2, 4, 6, 9, 16];
/// The most pages per sheet without a custom grid.
pub const MAX_PER_SHEET: usize = 64;
/// Most overlap between poster tiles, in points (2 inches).
pub const MAX_OVERLAP: f64 = 144.0;
/// The scales a custom size or a poster takes, in percent.
pub const SCALE_RANGE: (f64, f64) = (1.0, 1000.0);

/// What the Print dialog (and agents' `print_layout`) asks for. Names follow
/// PdfCraft's `doc_print` vocabulary.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct PrintOptions {
    /// Source pages, 0-based, in print order.
    pub pages: Vec<u32>,
    /// Paper (width, height) in points, portrait.
    pub paper: [f64; 2],
    /// "auto", "portrait" or "landscape".
    pub orientation: String,
    /// "size", "multiple", "booklet" or "poster".
    pub layout: String,
    /// Size: "fit", "actual", "shrink" or "custom".
    pub size: String,
    /// Size "custom" and poster tiles: percent.
    pub scale: f64,
    /// Multiple: pages per sheet (2 to 64), or a custom grid with `cols` and `rows`.
    pub per_sheet: usize,
    pub cols: Option<usize>,
    pub rows: Option<usize>,
    /// Multiple: "horizontal", "horizontal-reversed", "vertical", "vertical-reversed" or "cut-stack".
    pub order: String,
    /// Multiple: a line round each page.
    pub border: bool,
    /// Multiple: turn pages that suit the cell better turned.
    pub auto_rotate: bool,
    /// Booklet: "both", "front" or "back".
    pub subset: String,
    /// Booklet: "left" or "right" (right for right-to-left books).
    pub binding: String,
    /// Booklet: points per sheet, 0 to 10.
    pub creep: f64,
    /// Poster: overlap between tiles, in points.
    pub overlap: f64,
    /// Poster: cut marks.
    pub cut_marks: bool,
    /// "document", "document-and-markups", "document-and-stamps" or "form-fields-only".
    pub content: String,
}

impl Default for PrintOptions {
    fn default() -> Self {
        PrintOptions {
            pages: Vec::new(),
            paper: [595.28, 841.89],
            orientation: "auto".into(),
            layout: "size".into(),
            size: "fit".into(),
            scale: 100.0,
            per_sheet: 4,
            cols: None,
            rows: None,
            order: "horizontal".into(),
            border: false,
            auto_rotate: true,
            subset: "both".into(),
            binding: "left".into(),
            creep: 0.0,
            overlap: 18.0,
            cut_marks: true,
            content: "document-and-markups".into(),
        }
    }
}

/// One page as placed on a sheet: the source page (0-based), the matrix from
/// its display space (points, bottom-left origin, /Rotate applied) to the
/// sheet, and the part of it shown, in display space.
#[derive(Debug, Clone, Serialize)]
pub struct Placed {
    pub page: u32,
    pub matrix: [f64; 6],
    pub clip: [f64; 4],
}

/// One sheet: its size in points (as it comes out of the printer) and the
/// pages on it.
#[derive(Debug, Clone, Serialize)]
pub struct SheetView {
    pub w: f64,
    pub h: f64,
    pub placed: Vec<Placed>,
}

/// The sheets and the PDF that prints them.
pub struct Imposed {
    pub pdf: Vec<u8>,
    pub sheets: Vec<SheetView>,
}

fn bad(what: &str) -> Error {
    Error::Print(what.to_string())
}

fn scale_ok(v: f64) -> bool {
    v.is_finite() && v >= SCALE_RANGE.0 && v <= SCALE_RANGE.1
}

/// The options as PdfCraft's settings, checked: every name must be one the
/// options list, and numbers must be in range.
pub fn settings(o: &PrintOptions) -> Result<Settings, Error> {
    let [w, h] = o.paper;
    if !(w.is_finite() && h.is_finite() && (72.0..=14400.0).contains(&w) && (72.0..=14400.0).contains(&h)) {
        return Err(bad("the paper must be 1 to 200 inches each way"));
    }
    let orientation = match o.orientation.as_str() {
        "auto" | "" => Orientation::Auto,
        "portrait" => Orientation::Portrait,
        "landscape" => Orientation::Landscape,
        _ => return Err(bad("orientation must be auto, portrait or landscape")),
    };
    let layout = match o.layout.as_str() {
        "size" | "" => {
            let mode = match o.size.as_str() {
                "fit" | "" => SizeMode::Fit,
                "actual" => SizeMode::Actual,
                "shrink" => SizeMode::Shrink,
                "custom" if scale_ok(o.scale) => SizeMode::Custom(o.scale),
                "custom" => return Err(bad("the scale must be 1% to 1000%")),
                _ => return Err(bad("size must be fit, actual, shrink or custom")),
            };
            Layout::Size(mode)
        }
        "multiple" => {
            let mut l = match (o.cols, o.rows) {
                (Some(c), Some(r)) => Layout::grid(c, r).ok_or_else(|| bad("a grid takes 1 to 99 columns and rows"))?,
                (None, None) if (2..=MAX_PER_SHEET).contains(&o.per_sheet) => Layout::multiple(o.per_sheet),
                (None, None) => return Err(bad("pages per sheet must be 2 to 64")),
                _ => return Err(bad("a grid needs both cols and rows")),
            };
            if let Layout::Multiple { order, border, auto_rotate, .. } = &mut l {
                *order = match o.order.as_str() {
                    "horizontal" | "" => PageOrder::Horizontal,
                    "horizontal-reversed" => PageOrder::HorizontalReversed,
                    "vertical" => PageOrder::Vertical,
                    "vertical-reversed" => PageOrder::VerticalReversed,
                    "cut-stack" => PageOrder::CutStack,
                    _ => {
                        return Err(bad(
                            "order must be horizontal, horizontal-reversed, vertical, vertical-reversed or cut-stack",
                        ));
                    }
                };
                *border = o.border;
                *auto_rotate = o.auto_rotate;
            }
            l
        }
        "booklet" => {
            let subset = match o.subset.as_str() {
                "both" | "" => BookletSubset::BothSides,
                "front" => BookletSubset::FrontOnly,
                "back" => BookletSubset::BackOnly,
                _ => return Err(bad("subset must be both, front or back")),
            };
            let binding = match o.binding.as_str() {
                "left" | "" => Binding::Left,
                "right" => Binding::Right,
                _ => return Err(bad("binding must be left or right")),
            };
            if !(o.creep.is_finite() && (0.0..=MAX_CREEP).contains(&o.creep)) {
                return Err(bad("creep must be 0 to 10 points"));
            }
            Layout::Booklet { subset, binding, creep: o.creep }
        }
        "poster" => {
            if !scale_ok(o.scale) {
                return Err(bad("the scale must be 1% to 1000%"));
            }
            if !(o.overlap.is_finite() && (0.0..=MAX_OVERLAP).contains(&o.overlap)) {
                return Err(bad("overlap must be 0 to 144 points"));
            }
            Layout::Poster { scale: o.scale, overlap: o.overlap, cut_marks: o.cut_marks }
        }
        _ => return Err(bad("layout must be size, multiple, booklet or poster")),
    };
    let content = match o.content.as_str() {
        "" => Content::DocumentAndMarkups,
        c => pdfcraft_print::names::parse_content(c).ok_or_else(|| {
            bad("content must be document, document-and-markups, document-and-stamps or form-fields-only")
        })?,
    };
    Ok(Settings {
        pages: o.pages.iter().map(|&p| p as usize).collect(),
        paper: (w, h),
        orientation,
        layout,
        content,
        ..Settings::default()
    })
}

/// Each page's displayed size (points, /UserUnit and /Rotate applied), as
/// PdfCraft places it.
pub fn display_sizes(doc: &Document) -> Vec<(f64, f64)> {
    catch_unwind(AssertUnwindSafe(|| pdfcraft_model::pages(doc).iter().map(|p| p.display_size(doc)).collect()))
        .unwrap_or_default()
}

fn print_error(e: pdfcraft_print::PrintError) -> Error {
    Error::Print(e.said(&pdfcraft_print::in_english))
}

/// The sheets for `o` given each page's displayed size: geometry only.
pub fn sheets(sizes: &[(f64, f64)], o: &PrintOptions) -> Result<Vec<SheetView>, Error> {
    let s = settings(o)?;
    if let Some(&p) = o.pages.iter().find(|&&p| p as usize >= sizes.len()) {
        return Err(print_error(pdfcraft_print::PrintError::OutOfRange(p as usize + 1, sizes.len())));
    }
    let laid = catch_unwind(AssertUnwindSafe(|| pdfcraft_print::layout(sizes, &s))).map_err(|_| Error::Panicked)?;
    Ok(laid
        .map_err(print_error)?
        .into_iter()
        .map(|sh| SheetView {
            w: sh.size.0,
            h: sh.size.1,
            placed: sh
                .placed
                .iter()
                .map(|p| Placed { page: p.page as u32, matrix: p.matrix.0, clip: p.clip })
                .collect(),
        })
        .collect())
}

/// Lays out `doc` for `o` and writes the sheets as a PDF.
pub fn impose_doc(doc: &Document, o: &PrintOptions) -> Result<Imposed, Error> {
    let sizes = display_sizes(doc);
    let sheets = sheets(&sizes, o)?;
    let s = settings(o)?;
    let pdf = catch_unwind(AssertUnwindSafe(|| pdfcraft_print::impose(doc, &s)))
        .map_err(|_| Error::Panicked)?
        .map_err(print_error)?;
    Ok(Imposed { pdf, sheets })
}

/// [`impose_doc`] on the session's document as on screen.
pub fn impose_session(session: &Session, o: &PrintOptions) -> Result<Imposed, Error> {
    impose_doc(&*open_session(session)?, o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open_bytes;
    use edits_edit::blank_pdf;
    use std::sync::Arc;

    fn doc(pages: usize) -> crate::Shown {
        open_bytes(Arc::new(blank_pdf(595.28, 841.89, pages as u32, None)), "").unwrap()
    }

    fn opts(layout: &str, pages: usize) -> PrintOptions {
        PrintOptions { layout: layout.into(), pages: (0..pages as u32).collect(), ..PrintOptions::default() }
    }

    fn page_count(pdf: &[u8]) -> usize {
        let d = open_bytes(Arc::new(pdf.to_vec()), "").unwrap();
        crate::pages(&d).len()
    }

    #[test]
    fn one_page_per_sheet_fits_inside_the_margin() {
        let d = doc(3);
        let r = impose_doc(&d, &opts("size", 3)).unwrap();
        assert_eq!(r.sheets.len(), 3);
        assert_eq!(page_count(&r.pdf), 3);
        let m = r.sheets[0].placed[0].matrix;
        // A4 on A4 with an 18 pt margin all round.
        assert!(m[0] < 1.0 && m[0] > 0.9, "{m:?}");
    }

    #[test]
    fn four_per_sheet_and_booklets_count_their_sheets() {
        let d = doc(10);
        let mut o = opts("multiple", 10);
        o.per_sheet = 4;
        let r = impose_doc(&d, &o).unwrap();
        assert_eq!(r.sheets.len(), 3);
        assert_eq!(r.sheets[0].placed.iter().map(|p| p.page).collect::<Vec<_>>(), [0, 1, 2, 3]);
        assert_eq!(page_count(&r.pdf), 3);

        // 10 pages pad to 12: three sheets, both sides, two pages on each side.
        let r = impose_doc(&d, &opts("booklet", 10)).unwrap();
        assert_eq!(r.sheets.len(), 6);
        assert_eq!(page_count(&r.pdf), 6);
        let mut front_only = opts("booklet", 10);
        front_only.subset = "front".into();
        assert_eq!(impose_doc(&d, &front_only).unwrap().sheets.len(), 3);
    }

    #[test]
    fn posters_tile_a_page_over_several_sheets() {
        let d = doc(1);
        let mut o = opts("poster", 1);
        o.scale = 200.0;
        let r = impose_doc(&d, &o).unwrap();
        assert!(r.sheets.len() >= 4, "{} sheets", r.sheets.len());
        assert!(r.sheets.iter().all(|s| s.placed.iter().all(|p| p.page == 0)));
    }

    #[test]
    fn default_per_sheet_is_four() {
        assert_eq!(PrintOptions::default().per_sheet, 4);
    }

    #[test]
    fn bad_options_are_refused_with_a_reason() {
        let d = doc(2);
        for (field, o) in [
            ("layout", PrintOptions { layout: "spiral".into(), ..opts("size", 2) }),
            ("scale", PrintOptions { size: "custom".into(), scale: 0.0, ..opts("size", 2) }),
            ("per sheet", PrintOptions { per_sheet: 1000, ..opts("multiple", 2) }),
            ("creep", PrintOptions { creep: 50.0, ..opts("booklet", 2) }),
            ("paper", PrintOptions { paper: [f64::NAN, 10.0], ..opts("size", 2) }),
            ("pages", PrintOptions { pages: vec![5], ..opts("size", 2) }),
            ("no pages", PrintOptions { pages: vec![], ..opts("size", 2) }),
        ] {
            assert!(impose_doc(&d, &o).is_err(), "{field} was taken");
        }
    }
}
