//! Page scales (M23): measurement viewports (/VP) the reader adds to pages.
//!
//! A page slot's `scale` indexes `Session::scale_lists`: the viewports the
//! session adds after the page's own. Each change makes a new list, kept for
//! undo with the page list (`Command::Pages`); it changes the page's
//! content, not the layout. Measurements keep their own /Measure, so a new
//! page scale never changes them.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{EditError, Session};
use crate::pdf::{Dict, Obj, PdfError};

/// One measurement viewport: where on the page a scale applies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Viewport {
    /// Left, bottom, right, top in user space.
    pub bbox: [f32; 4],
    pub name: String,
    /// The /Measure dictionary in PDF syntax.
    pub measure: Vec<u8>,
}

/// Most viewports the session adds to one page.
const MAX_ADDED: usize = 64;

impl Session {
    /// The viewports this session added to page `index`.
    pub fn page_scales(&self, index: u32) -> Vec<Viewport> {
        let slot = self.order().get(index as usize);
        slot.and_then(|s| s.scale)
            .and_then(|k| self.scale_lists.get(k as usize))
            .map(|l| l.as_ref().clone())
            .unwrap_or_default()
    }

    /// Adds a viewport to page `index`, after the page's own and those
    /// added before: it wins where it covers them (ISO 32000-2 §12.9). One
    /// undo step.
    pub fn add_page_scale(&mut self, index: u32, vp: Viewport) -> Result<(), EditError> {
        if index as usize >= self.order().len() {
            return Err(EditError::Pages(format!("no page {index}")));
        }
        if vp.bbox[2] <= vp.bbox[0] || vp.bbox[3] <= vp.bbox[1] || vp.bbox.iter().any(|v| !v.is_finite()) {
            return Err(EditError::Pages("a scale needs a box on the page".into()));
        }
        if crate::pdf::object::parse(&vp.measure, &mut 0).ok().and_then(|o| o.as_dict().cloned()).is_none() {
            return Err(EditError::Pages("the scale is not a measure dictionary".into()));
        }
        let mut list = self.page_scales(index);
        if list.len() >= MAX_ADDED {
            list.remove(0);
        }
        list.push(vp);
        self.scale_lists.push(Arc::new(list));
        let mut order = self.order().to_vec();
        order[index as usize].scale = Some(self.scale_lists.len() as u32 - 1);
        self.set_order(order)
    }

    /// Writes slot list `k`'s viewports after the page's own /VP into `dict`.
    pub(super) fn write_scales(&self, k: u32, dict: &mut Dict) -> Result<(), PdfError> {
        let Some(added) = self.scale_lists.get(k as usize) else { return Ok(()) };
        let mut vps = match dict.get(b"VP") {
            Some(o) => self.base.resolve(o)?.as_array().map(<[Obj]>::to_vec).unwrap_or_default(),
            None => Vec::new(),
        };
        for vp in added.iter() {
            let Ok(Obj::Dict(measure)) = crate::pdf::object::parse(&vp.measure, &mut 0) else { continue };
            let mut d = Dict::default();
            d.set(b"Type", Obj::name("Viewport"));
            d.set(b"BBox", Obj::Array(vp.bbox.iter().map(|v| Obj::Real(*v as f64)).collect()));
            d.set(b"Name", crate::pdf::object::encode_text(&vp.name));
            d.set(b"Measure", Obj::Dict(measure));
            vps.push(Obj::Dict(d));
        }
        dict.set(b"VP", Obj::Array(vps));
        Ok(())
    }
}
