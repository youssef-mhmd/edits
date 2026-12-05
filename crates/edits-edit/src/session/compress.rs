//! Making a file smaller (M10). The file is written anew (only objects in
//! use, earlier versions left behind) and, as each object is copied:
//! - pictures larger than the level allows are scaled down (box filter);
//!   colour pictures and JPEGs are written as JPEG at the level's quality,
//!   grey ones without loss (soft masks keep their edges); a new picture is
//!   kept only when it is clearly smaller;
//! - streams without a filter are Flate-compressed, large Flate streams
//!   compressed again at the best level;
//! - objects other than streams go into object streams (not for protected
//!   files, nor PDF/A-1, which predates them).
//!
//! Only plain 8-bit grey and RGB pictures change: indexed, CMYK, masks,
//! colour-keyed and pictures with filters edits does not read stay as they are.

use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::redact::jpeg_samples_with;
use super::{EditError, Session};
use crate::pdf::copy::{Options, Security};
use crate::pdf::file::{decode, decode_strict};
use crate::pdf::{Dict, Obj, Ref};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CompressLevel {
    /// Pictures untouched.
    Lossless,
    /// Pictures up to 2000 pixels on a side, JPEG quality 75.
    Balanced,
    /// Pictures up to 1200 pixels on a side, JPEG quality 60.
    Small,
}

impl CompressLevel {
    fn pictures(self) -> Option<(usize, u8)> {
        match self {
            CompressLevel::Lossless => None,
            CompressLevel::Balanced => Some((2000, 75)),
            CompressLevel::Small => Some((1200, 60)),
        }
    }
}

/// What compressing did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Compressed {
    /// File sizes in bytes.
    pub before: u64,
    pub after: u64,
    pub pictures: usize,
    pub streams: usize,
}

/// Largest picture decoded, in samples.
const MAX_SAMPLES: usize = 200_000_000;

fn filters(d: &Dict) -> Option<Vec<Vec<u8>>> {
    match d.get(b"Filter") {
        None => Some(Vec::new()),
        Some(Obj::Name(n)) => Some(vec![n.clone()]),
        Some(Obj::Array(a)) => a.iter().map(|o| if let Obj::Name(n) = o { Some(n.clone()) } else { None }).collect(),
        Some(_) => None,
    }
}

/// Samples per pixel for colour spaces whose samples can be averaged and
/// written as JPEG: grey and RGB families.
fn plain_components(cs: Option<&Obj>, resolve: &dyn Fn(&Obj) -> Option<Obj>) -> Option<usize> {
    let cs = resolve(cs?)?;
    let name = match &cs {
        Obj::Name(n) => n.clone(),
        Obj::Array(a) => match a.first()? {
            Obj::Name(n) => n.clone(),
            _ => return None,
        },
        _ => return None,
    };
    match name.as_slice() {
        b"DeviceGray" | b"G" | b"CalGray" => Some(1),
        b"DeviceRGB" | b"RGB" | b"CalRGB" => Some(3),
        b"ICCBased" => {
            let Some(Obj::Stream(d, _)) = resolve(cs.as_array()?.get(1)?) else { return None };
            match d.get(b"N")?.as_int()? {
                1 => Some(1),
                3 => Some(3),
                _ => None,
            }
        }
        _ => None,
    }
}

/// `src` (w x h, n samples per pixel) scaled to nw x nh by averaging.
fn shrink(src: &[u8], w: usize, h: usize, n: usize, nw: usize, nh: usize) -> Vec<u8> {
    let mut out = vec![0u8; nw * nh * n];
    let mut sums = vec![0u32; nw * n];
    let mut counts = vec![0u32; nw];
    let xs: Vec<(usize, usize)> = (0..nw).map(|x| (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1))).collect();
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1));
        sums.fill(0);
        counts.fill(0);
        for sy in y0..y1.min(h) {
            let row = &src[sy * w * n..(sy + 1) * w * n];
            for (x, &(x0, x1)) in xs.iter().enumerate() {
                for sx in x0..x1.min(w) {
                    for c in 0..n {
                        sums[x * n + c] += row[sx * n + c] as u32;
                    }
                }
                counts[x] += (x1.min(w) - x0) as u32;
            }
        }
        for x in 0..nw {
            let k = counts[x].max(1);
            for c in 0..n {
                out[(y * nw + x) * n + c] = ((sums[x * n + c] + k / 2) / k) as u8;
            }
        }
    }
    out
}

fn jpeg(samples: &[u8], w: usize, h: usize, n: usize, quality: u8) -> Option<Vec<u8>> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    let color = if n == 1 { image::ExtendedColorType::L8 } else { image::ExtendedColorType::Rgb8 };
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .write_image(samples, w as u32, h as u32, color)
        .ok()?;
    Some(out)
}

fn zlib(d: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    let _ = z.write_all(d);
    z.finish().unwrap_or_default()
}

/// A smaller picture for image `d`/`raw`, if one is clearly smaller.
fn picture(d: &Dict, raw: &[u8], resolve: &dyn Fn(&Obj) -> Option<Obj>, (side, quality): (usize, u8)) -> Option<Obj> {
    if matches!(d.get(b"ImageMask"), Some(Obj::Bool(true)))
        || matches!(d.get(b"Mask"), Some(Obj::Array(_)))
        || d.get(b"Matte").is_some()
        || d.get(b"Decode").is_some()
    {
        return None;
    }
    let w = usize::try_from(d.get(b"Width")?.as_int()?).ok()?;
    let h = usize::try_from(d.get(b"Height")?.as_int()?).ok()?;
    if w == 0 || h == 0 || w.checked_mul(h)? > MAX_SAMPLES {
        return None;
    }
    let n = plain_components(d.get(b"ColorSpace"), resolve)?;
    let fs = filters(d)?;
    let dct = match fs.as_slice() {
        [f] if f == b"DCTDecode" || f == b"DCT" => true,
        _ if fs.iter().all(|f| f == b"FlateDecode" || f == b"Fl") => false,
        _ => return None,
    };
    let samples = if dct {
        let (s, got) = jpeg_samples_with(raw, w, h, true)?;
        if got != n {
            return None;
        }
        s
    } else {
        if d.get(b"BitsPerComponent").and_then(Obj::as_int) != Some(8) {
            return None;
        }
        let s = decode_strict(d, raw).ok()?;
        if s.len() < w * h * n {
            return None;
        }
        s
    };
    let scale = (side as f32 / w.max(h) as f32).min(1.0);
    let (nw, nh) = (((w as f32 * scale).round() as usize).max(1), ((h as f32 * scale).round() as usize).max(1));
    let small = if (nw, nh) == (w, h) { samples[..w * h * n].to_vec() } else { shrink(&samples, w, h, n, nw, nh) };
    // Grey pictures that were not JPEG stay lossless (masks, line art).
    let as_jpeg = dct || n == 3;
    let data = if as_jpeg { jpeg(&small, nw, nh, n, quality)? } else { zlib(&small) };
    if data.len() * 10 > raw.len() * 9 {
        return None;
    }
    let mut nd = d.clone();
    nd.set(b"Width", Obj::Int(nw as i64));
    nd.set(b"Height", Obj::Int(nh as i64));
    nd.set(b"BitsPerComponent", Obj::Int(8));
    nd.set(b"Filter", Obj::name(if as_jpeg { "DCTDecode" } else { "FlateDecode" }));
    nd.remove(b"DecodeParms");
    nd.remove(b"Length");
    Some(Obj::Stream(nd, data))
}

/// Compresses object `o` as `level` says (see the module notes).
fn compress_obj(level: CompressLevel, o: &mut Obj, resolve: &dyn Fn(&Obj) -> Option<Obj>, rep: &mut Compressed) {
    let Obj::Stream(d, raw) = &*o else { return };
    if d.name(b"Subtype") == Some(b"Image") {
        if let Some(p) = level.pictures().and_then(|l| picture(d, raw, resolve, l)) {
            rep.pictures += 1;
            *o = p;
        }
        return;
    }
    // XMP stays readable as it is (PDF/A asks for that).
    if d.name(b"Type") == Some(b"Metadata") || raw.len() < 64 {
        return;
    }
    let Some(fs) = filters(d) else { return };
    let plain = if fs.is_empty() {
        raw.clone()
    } else if fs.len() == 1
        && (fs[0] == b"FlateDecode" || fs[0] == b"Fl")
        && d.get(b"DecodeParms").is_none()
        && raw.len() > 4096
    {
        match decode_strict(d, raw) {
            Ok(p) => p,
            Err(_) => return,
        }
    } else {
        return;
    };
    let z = zlib(&plain);
    if z.len() * 50 < raw.len() * 49 {
        let mut nd = d.clone();
        nd.set(b"Filter", Obj::name("FlateDecode"));
        nd.remove(b"Length");
        rep.streams += 1;
        *o = Obj::Stream(nd, z);
    }
}

impl Session {
    /// True for PDF/A-1 files (no object streams allowed).
    fn pdfa1(&self) -> bool {
        let f = &self.base;
        let cat = f.resolve(f.trailer.get(b"Root").unwrap_or(&Obj::Null)).ok();
        let Some(m) = cat.as_ref().and_then(|c| c.as_dict()?.get(b"Metadata").cloned()) else { return false };
        let Ok(Obj::Stream(d, raw)) = f.resolve(&m) else { return false };
        let Ok(x) = decode(&d, &raw) else { return false };
        let x = String::from_utf8_lossy(&x);
        x.contains("pdfaid:part>1<") || x.contains("pdfaid:part=\"1\"")
    }

    /// Saves the document to `target` written anew and made smaller as
    /// `level` says; the session starts again from the saved file.
    pub fn save_compressed(&mut self, target: &Path, level: CompressLevel) -> Result<Compressed, EditError> {
        // A block open for typing is never written with its hole.
        self.drop_live();
        self.rebuild()?;
        let before = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        let changed = self.status().dirty || self.pages_changed();
        if changed {
            self.save(target)?;
        }
        let mut rep = Compressed { before, ..Default::default() };
        let pack = !self.pdfa1();
        let mut filter =
            |_: Ref, o: &mut Obj, resolve: &dyn Fn(&Obj) -> Option<Obj>| compress_obj(level, o, resolve, &mut rep);
        let mut opts = Options { security: &Security::Keep, filter: Some(&mut filter), info: true, pack };
        // Written beside the target first: a file that would not get smaller
        // is kept as it was.
        let mut tmp = target.as_os_str().to_owned();
        tmp.push(".edits-compress");
        let tmp = std::path::PathBuf::from(tmp);
        let after = self.write_whole_with(Arc::new(Vec::new()), &tmp, &mut opts);
        let after = match after {
            Ok(n) => n,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
        };
        if after >= before && !changed {
            let _ = std::fs::remove_file(&tmp);
            if target != self.path {
                std::fs::copy(&self.path, target)?;
            }
            rep = Compressed { before, after: before, ..Default::default() };
        } else {
            std::fs::rename(&tmp, target)?;
            rep.after = after;
        }
        let password = self.password.clone();
        *self = Session::open_with_password(target, &password)?;
        self.layout_changed = true;
        Ok(rep)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::pages::tests::temp;

    /// A page drawing a 3000 x 1500 RGB picture (smooth, so it compresses
    /// as JPEG) with an uncompressed content stream.
    fn picture_pdf() -> Vec<u8> {
        let (w, h) = (3000usize, 1500usize);
        let mut px = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                px.extend_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, 128]);
            }
        }
        let img = zlib(&px);
        let content = "q 600 0 0 300 6 400 cm /Im0 Do Q\n".repeat(20);
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        let mut obj = |out: &mut Vec<u8>, head: String, data: Option<&[u8]>| {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{head}", offsets.len()).as_bytes());
            if let Some(d) = data {
                out.extend_from_slice(b"\nstream\n");
                out.extend_from_slice(d);
                out.extend_from_slice(b"\nendstream");
            }
            out.extend_from_slice(b"\nendobj\n");
        };
        obj(&mut out, "<< /Type /Catalog /Pages 2 0 R >>".into(), None);
        obj(&mut out, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(), None);
        obj(
            &mut out,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /XObject << /Im0 5 0 R >> >> >>"
                .into(),
            None,
        );
        obj(&mut out, format!("<< /Length {} >>", content.len()), Some(content.as_bytes()));
        obj(
            &mut out,
            format!(
                "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>",
                img.len()
            ),
            Some(&img),
        );
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
        for o in &offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes(),
        );
        out
    }

    #[test]
    fn shrinking_averages() {
        let src = [0u8, 100, 200, 255];
        assert_eq!(shrink(&src, 2, 2, 1, 1, 1), vec![139]);
        let src: Vec<u8> = (0..9).map(|v| v * 10).collect();
        assert_eq!(shrink(&src, 3, 3, 1, 3, 3), src);
    }

    #[test]
    fn levels_shrink_pictures_and_streams() {
        let path = temp("compress.pdf", &picture_pdf());
        let out = path.with_file_name("compress-out.pdf");
        let mut s = Session::open(&path).unwrap();
        let r = s.save_compressed(&out, CompressLevel::Lossless).unwrap();
        assert_eq!((r.pictures, r.streams), (0, 1), "{r:?}");
        assert!(r.after < r.before);

        let mut s = Session::open(&path).unwrap();
        let r = s.save_compressed(&out, CompressLevel::Small).unwrap();
        assert_eq!(r.pictures, 1, "{r:?}");
        assert!(r.after * 3 < r.before, "{r:?}");
        let f = &s.base;
        let page = f.get(f.pages().unwrap()[0]).unwrap();
        let res = f.resolve(page.as_dict().unwrap().get(b"Resources").unwrap()).unwrap();
        let xo = f.resolve(res.as_dict().unwrap().get(b"XObject").unwrap()).unwrap();
        let Obj::Stream(d, raw) = f.resolve(xo.as_dict().unwrap().get(b"Im0").unwrap()).unwrap() else { panic!() };
        assert_eq!((d.get(b"Width").unwrap().as_int(), d.get(b"Height").unwrap().as_int()), (Some(1200), Some(600)));
        assert_eq!(d.name(b"Filter"), Some(&b"DCTDecode"[..]));
        let (px, n) = jpeg_samples_with(&raw, 1200, 600, true).unwrap();
        // The middle keeps its colour.
        let at = (300 * 1200 + 600) * n;
        assert!((px[at] as i32 - 127).abs() < 8 && (px[at + 2] as i32 - 128).abs() < 8, "{:?}", &px[at..at + 3]);
        assert_eq!(s.page_count().unwrap(), 1);
    }
}
