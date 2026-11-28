//! Moving, resizing, replacing and deleting what a page draws (M7): its
//! images (XObjects and inline), form objects and paths.
//!
//! An object is known by its page content stream and first operator. Its
//! operators are written again in place (`content::rewrite::Splice`), so
//! nothing else on the page moves:
//! - moved or resized: `q M cm <its operators> Q`, where M = C·U·C⁻¹ (C the
//!   matrix in force at its operators, U the change in page space), so the
//!   object lands on its new box whatever drew it;
//! - deleted: nothing;
//! - an image replaced: `q M cm /EditsR<n> Do Q` with a picture of the
//!   session, fitted into the box with its own proportions.
//!
//! Paths that also set the clip are not editable: what follows them depends
//! on that clip. Objects inside form objects move with their form.

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::pages::PageSrc;
use super::{EditError, Session};
use crate::content::interp::{Matrix, invert, mul};
use crate::content::rewrite::Splice;
use crate::content::{Element, PageContent, StreamId, page_content};
use crate::pdf::object::real;

/// An object changed in this session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjEdit {
    /// Page content stream and first operator.
    pub id: [u32; 2],
    /// Its box as the file has it, user space.
    pub from: [f32; 4],
    /// Its box now; None when it is deleted.
    pub to: Option<[f32; 4]>,
    /// A picture of the session drawn in its place (images only).
    pub picture: Option<u32>,
}

/// A change to an object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ObjChange {
    /// To this box (left, bottom, right, top), user space.
    Place {
        rect: [f32; 4],
    },
    Delete,
    /// An image drawn with this picture instead (`Session::add_picture`).
    Replace {
        picture: u32,
    },
}

/// An object as the interface shows it.
#[derive(Debug, Clone, Serialize)]
pub struct PageObject {
    /// "stream.operator".
    pub id: String,
    /// "image", "form" or "path".
    pub kind: &'static str,
    /// Its box now, user space.
    pub bbox: [f32; 4],
    /// Why it cannot be changed ("clip"); None when it can.
    pub refused: Option<String>,
    pub edited: bool,
}

/// An object found on a page.
struct Found {
    id: [u32; 2],
    kind: &'static str,
    bbox: [f32; 4],
    /// The matrix in force at its operators.
    ctm: Matrix,
    ops: std::ops::Range<usize>,
    refused: Option<&'static str>,
}

/// Most objects listed for a page; the smallest paths go first when there are more.
const MAX_OBJECTS: usize = 4000;

fn found(c: &PageContent) -> Vec<Found> {
    let mut out = Vec::new();
    for e in &c.elements {
        let (kind, bbox, ctm, src, refused) = match e {
            Element::Image(im) => ("image", im.bbox, im.matrix, &im.src, None),
            Element::Form { bbox, ctm, src, .. } => ("form", *bbox, *ctm, src, None),
            Element::Path(p) => ("path", p.bbox, p.ctm, &p.src, p.clip.then_some("clip")),
            _ => continue,
        };
        let StreamId::Page(s) = src.stream else { continue };
        if bbox[2] < bbox[0] || bbox[3] < bbox[1] || !bbox.iter().all(|v| v.is_finite()) {
            continue;
        }
        out.push(Found { id: [s as u32, src.ops.start as u32], kind, bbox, ctm, ops: src.ops.clone(), refused });
    }
    if out.len() > MAX_OBJECTS {
        let area = |b: &[f32; 4]| (b[2] - b[0]) * (b[3] - b[1]);
        out.sort_by(|a, b| (a.kind == "path").cmp(&(b.kind == "path")).then(area(&b.bbox).total_cmp(&area(&a.bbox))));
        out.truncate(MAX_OBJECTS);
    }
    out
}

fn parse_id(id: &str) -> Option<[u32; 2]> {
    let (a, b) = id.split_once('.')?;
    Some([a.parse().ok()?, b.parse().ok()?])
}

/// The change of page space that takes box `from` to box `to`.
fn rect_map(from: &[f32; 4], to: &[f32; 4]) -> Matrix {
    let (fw, fh) = ((from[2] - from[0]) as f64, (from[3] - from[1]) as f64);
    let (tw, th) = ((to[2] - to[0]) as f64, (to[3] - to[1]) as f64);
    let sx = if fw > 0.01 { tw / fw } else { 1.0 };
    let sy = if fh > 0.01 { th / fh } else { 1.0 };
    [sx, 0.0, 0.0, sy, to[0] as f64 - from[0] as f64 * sx, to[1] as f64 - from[1] as f64 * sy]
}

/// A picture `w` × `h` pixels fitted into `b`, centred, as the matrix that
/// takes an image's unit square there.
fn fit(b: &[f32; 4], w: u32, h: u32) -> Matrix {
    let (bw, bh) = ((b[2] - b[0]) as f64, (b[3] - b[1]) as f64);
    let k = (bw / w.max(1) as f64).min(bh / h.max(1) as f64);
    let (iw, ih) = (w as f64 * k, h as f64 * k);
    [iw, 0.0, 0.0, ih, b[0] as f64 + (bw - iw) / 2.0, b[1] as f64 + (bh - ih) / 2.0]
}

fn cm(m: &Matrix) -> String {
    m.iter().map(|v| real(*v)).collect::<Vec<_>>().join(" ") + " cm"
}

impl Session {
    fn object_page(&self, index: u32) -> Result<(u32, Option<u32>), EditError> {
        let slot = self
            .order()
            .get(index as usize)
            .ok_or_else(|| EditError::Pages(format!("there is no page {}", index + 1)))?;
        match slot.src {
            PageSrc::Base(n) => Ok((n, slot.objects)),
            _ => Err(EditError::Pages("only pages of the file itself have objects to edit".into())),
        }
    }

    /// The images, form objects and paths on the page at `index`, as edited so far.
    pub fn page_objects(&self, index: u32) -> Result<Vec<PageObject>, EditError> {
        let (n, list) = self.object_page(index)?;
        let c = page_content(&self.base, n)?;
        let edits: HashMap<[u32; 2], &ObjEdit> = list
            .and_then(|k| self.object_lists.get(k as usize))
            .map(|l| l.iter().map(|e| (e.id, e)).collect())
            .unwrap_or_default();
        Ok(found(&c)
            .into_iter()
            .filter_map(|f| {
                let e = edits.get(&f.id);
                let bbox = match e {
                    Some(e) => e.to?,
                    None => f.bbox,
                };
                Some(PageObject {
                    id: format!("{}.{}", f.id[0], f.id[1]),
                    kind: f.kind,
                    bbox,
                    refused: f.refused.map(String::from),
                    edited: e.is_some(),
                })
            })
            .collect())
    }

    /// Moves, resizes, replaces or deletes object `id` on the page at `index`
    /// (one undo step).
    pub fn set_page_object(&mut self, index: u32, id: &str, change: &ObjChange) -> Result<(), EditError> {
        self.checked(&[index])?;
        let (n, list) = self.object_page(index)?;
        let key = parse_id(id).ok_or_else(|| EditError::Pages("no such object".into()))?;
        let mut edits: Vec<ObjEdit> =
            list.and_then(|k| self.object_lists.get(k as usize)).map(|l| l.as_ref().clone()).unwrap_or_default();
        let at = match edits.iter().position(|e| e.id == key) {
            Some(at) => at,
            None => {
                let c = page_content(&self.base, n)?;
                let f = found(&c)
                    .into_iter()
                    .find(|f| f.id == key)
                    .ok_or_else(|| EditError::Pages("that object is not on the page".into()))?;
                if let Some(why) = f.refused {
                    return Err(EditError::Pages(format!("this object cannot be changed ({why})")));
                }
                edits.push(ObjEdit { id: key, from: f.bbox, to: Some(f.bbox), picture: None });
                edits.len() - 1
            }
        };
        let before = edits[at].clone();
        let e = &mut edits[at];
        match change {
            ObjChange::Place { rect } => {
                let r = [rect[0].min(rect[2]), rect[1].min(rect[3]), rect[0].max(rect[2]), rect[1].max(rect[3])];
                if !r.iter().all(|v| v.is_finite()) {
                    return Err(EditError::Pages("that is not a place on the page".into()));
                }
                if e.to.is_none() {
                    return Err(EditError::Pages("that object was deleted".into()));
                }
                e.to = Some(r);
            }
            ObjChange::Delete => e.to = None,
            ObjChange::Replace { picture } => {
                let c = page_content(&self.base, n)?;
                if found(&c).iter().find(|f| f.id == key).is_none_or(|f| f.kind != "image") {
                    return Err(EditError::Pages("only pictures can be replaced".into()));
                }
                if self.images.get(*picture as usize).is_none() {
                    return Err(EditError::Pages("no such picture".into()));
                }
                e.picture = Some(*picture);
                if e.to.is_none() {
                    e.to = Some(e.from);
                }
            }
        }
        if *e == before {
            return Ok(());
        }
        self.object_lists.push(Arc::new(edits));
        let mut order = self.order().to_vec();
        order[index as usize].objects = Some(self.object_lists.len() as u32 - 1);
        self.set_order(order)?;
        Ok(())
    }

    /// The splices that draw `edits` on page content `c`, and the pictures
    /// they use (resource name, picture).
    pub(super) fn object_splices(&self, c: &PageContent, edits: &[ObjEdit]) -> (Vec<Splice>, Vec<(String, u32)>) {
        if edits.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let on_page: HashMap<[u32; 2], Found> = found(c).into_iter().map(|f| (f.id, f)).collect();
        let mut splices = Vec::new();
        let mut pictures = Vec::new();
        for e in edits {
            let Some(f) = on_page.get(&e.id) else { continue };
            let Some(inv) = invert(&f.ctm) else { continue };
            let with = match (e.to, e.picture) {
                (None, _) => String::new(),
                (Some(to), Some(p)) => {
                    let Some(img) = self.images.get(p as usize) else { continue };
                    let name = format!("EditsR{p}");
                    if !pictures.iter().any(|(n, _)| *n == name) {
                        pictures.push((name.clone(), p));
                    }
                    format!("q {} /{name} Do Q", cm(&mul(&fit(&to, img.width, img.height), &inv)))
                }
                (Some(to), None) if to == e.from => continue,
                (Some(to), None) => {
                    let m = mul(&mul(&f.ctm, &rect_map(&e.from, &to)), &inv);
                    format!("q {} {{}} Q", cm(&m))
                }
            };
            splices.push(Splice { stream: e.id[0] as usize, ops: f.ops.clone(), with });
        }
        (splices, pictures)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::tests::{HELV, pdf_with};
    use crate::pdf::{FileSource, PdfFile};
    use crate::session::pages::tests::temp;

    fn objects_of(path: &std::path::Path) -> Vec<(&'static str, [f32; 4])> {
        let f = PdfFile::open(FileSource::open(path).unwrap()).unwrap();
        let c = page_content(&f, 0).unwrap();
        found(&c).into_iter().map(|f| (f.kind, f.bbox)).collect()
    }

    fn close(a: &[f32; 4], b: &[f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01)
    }

    #[test]
    fn paths_move_resize_and_go() {
        // A filled square under a turned matrix, a stroked line, a clipping
        // rectangle, and text that must stay where it is.
        let src = b"q 0 1 -1 0 300 100 cm 0 0 50 50 re f Q 72 600 m 200 600 l S \
            q 10 10 100 100 re W f Q BT /F1 12 Tf 72 700 Td (Hello) Tj ET";
        let path = temp("objects.pdf", &pdf_with(src, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let objs = s.page_objects(0).unwrap();
        assert_eq!(objs.len(), 3, "{objs:?}");
        let square = objs.iter().find(|o| close(&o.bbox, &[250.0, 100.0, 300.0, 150.0])).expect("the turned square");
        let line = objs.iter().find(|o| o.bbox[1] == 600.0).unwrap();
        let clip = objs.iter().find(|o| o.refused.is_some()).unwrap();
        assert_eq!(clip.refused.as_deref(), Some("clip"));
        assert!(s.set_page_object(0, &clip.id.clone(), &ObjChange::Delete).is_err());

        let (sq, ln) = (square.id.clone(), line.id.clone());
        s.set_page_object(0, &sq, &ObjChange::Place { rect: [400.0, 300.0, 500.0, 350.0] }).unwrap();
        s.set_page_object(0, &ln, &ObjChange::Delete).unwrap();
        let now = s.page_objects(0).unwrap();
        assert_eq!(now.len(), 2, "the line is gone");
        assert!(now.iter().any(|o| o.edited && close(&o.bbox, &[400.0, 300.0, 500.0, 350.0])));

        let out = path.with_file_name("objects-saved.pdf");
        s.save(&out).unwrap();
        let after = objects_of(&out);
        assert!(after.iter().any(|(k, b)| *k == "path" && close(b, &[400.0, 300.0, 500.0, 350.0])), "{after:?}");
        assert!(!after.iter().any(|(_, b)| b[1] == 600.0), "{after:?}");
        let f = PdfFile::open(FileSource::open(&out).unwrap()).unwrap();
        let c = page_content(&f, 0).unwrap();
        let hello = c.runs().next().unwrap();
        assert_eq!((hello.glyphs[0].x, hello.glyphs[0].y), (72.0, 700.0), "text stays");

        s.undo().unwrap();
        s.undo().unwrap();
        assert!(s.page_objects(0).unwrap().iter().all(|o| !o.edited));
    }

    #[test]
    fn images_are_replaced_in_their_box() {
        let png = {
            let mut out = Vec::new();
            let mut enc = png::Encoder::new(&mut out, 4, 2);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(&[200u8; 4 * 2 * 3]).unwrap();
            out
        };
        // An inline image 100 × 100 at (100, 400).
        let src = b"q 100 0 0 100 100 400 cm BI /W 1 /H 1 /BPC 8 /CS /G ID \x80 EI Q";
        let path = temp("objects-image.pdf", &pdf_with(src, HELV));
        let mut s = crate::Session::open(&path).unwrap();
        let objs = s.page_objects(0).unwrap();
        assert_eq!(objs.len(), 1, "{objs:?}");
        assert_eq!(objs[0].kind, "image");
        let id = objs[0].id.clone();
        let pic = s.add_picture(crate::image::PdfImage::from_bytes(&png).unwrap());
        s.set_page_object(0, &id, &ObjChange::Replace { picture: pic }).unwrap();
        let out = path.with_file_name("objects-image-saved.pdf");
        s.save(&out).unwrap();
        // 4 × 2 pixels fitted into 100 × 100: 100 × 50, centred.
        let after = objects_of(&out);
        assert_eq!(after.len(), 1, "{after:?}");
        assert!(close(&after[0].1, &[100.0, 425.0, 200.0, 475.0]), "{after:?}");
    }
}
