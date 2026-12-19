//! Extracting image XObjects as JPEG or PNG bytes for document export (M21).
//!
//! Plain `DCTDecode` images without soft masks or non-standard colour spaces
//! pass through as JPEG without re-encoding. Flate/plain/indexed/CMYK images
//! and images with a soft mask (`/SMask`) are decoded and encoded as PNG.

use crate::pdf::file::decode;
use crate::pdf::{Dict, Obj, PdfFile, Ref, Source};

/// Maximum decoded image pixels (width * height) accepted during export.
const MAX_PIXELS: u64 = 50_000_000;
const MAX_SIDE: usize = 16_000;

/// Filters listed on a stream dictionary.
fn stream_filters(d: &Dict) -> Option<Vec<Vec<u8>>> {
    match d.get(b"Filter") {
        None => Some(Vec::new()),
        Some(Obj::Name(n)) => Some(vec![n.clone()]),
        Some(Obj::Array(a)) => a.iter().map(|o| if let Obj::Name(n) = o { Some(n.clone()) } else { None }).collect(),
        Some(_) => None,
    }
}

enum ColorSpace {
    Gray,
    Rgb,
    Cmyk,
    Indexed { base: Box<ColorSpace>, hival: usize, table: Vec<u8> },
}

impl ColorSpace {
    fn components(&self) -> usize {
        match self {
            ColorSpace::Gray | ColorSpace::Indexed { .. } => 1,
            ColorSpace::Rgb => 3,
            ColorSpace::Cmyk => 4,
        }
    }
}

fn parse_cs<S: Source>(f: &PdfFile<S>, cs: Option<&Obj>, depth: usize) -> Option<ColorSpace> {
    if depth > 4 {
        return None;
    }
    let cs = f.resolve(cs?).ok()?;
    match &cs {
        Obj::Name(n) => match n.as_slice() {
            b"DeviceGray" | b"G" => Some(ColorSpace::Gray),
            b"DeviceRGB" | b"RGB" => Some(ColorSpace::Rgb),
            b"DeviceCMYK" | b"CMYK" => Some(ColorSpace::Cmyk),
            _ => None,
        },
        Obj::Array(a) => {
            let Obj::Name(name) = a.first()? else { return None };
            match name.as_slice() {
                b"DeviceGray" | b"G" | b"CalGray" => Some(ColorSpace::Gray),
                b"DeviceRGB" | b"RGB" | b"CalRGB" => Some(ColorSpace::Rgb),
                b"DeviceCMYK" | b"CMYK" => Some(ColorSpace::Cmyk),
                b"ICCBased" => {
                    let Obj::Stream(d, _) = f.resolve(a.get(1)?).ok()? else { return None };
                    match d.get(b"N")?.as_int()? {
                        1 => Some(ColorSpace::Gray),
                        3 => Some(ColorSpace::Rgb),
                        4 => Some(ColorSpace::Cmyk),
                        _ => None,
                    }
                }
                b"Indexed" | b"I" => {
                    let base = parse_cs(f, a.get(1), depth + 1)?;
                    if matches!(base, ColorSpace::Indexed { .. }) {
                        return None;
                    }
                    let hival = usize::try_from(a.get(2)?.as_int()?).ok()?.min(255);
                    let lookup = f.resolve(a.get(3)?).ok()?;
                    let table = match lookup {
                        Obj::Str(b) => b,
                        Obj::Stream(sd, raw) => decode(&sd, &raw).ok()?,
                        _ => return None,
                    };
                    Some(ColorSpace::Indexed { base: Box::new(base), hival, table })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Unpacks 1-, 2-, 4- or 8-bit tightly packed scanlines into 1 byte per sample.
/// For 1/2/4-bit non-indexed spaces, scales samples to `0..=255`.
fn unpack_samples(raw: &[u8], w: usize, h: usize, comps: usize, bpc: usize, scale_to_u8: bool) -> Option<Vec<u8>> {
    let row_samples = w.checked_mul(comps)?;
    let total = row_samples.checked_mul(h)?;
    if bpc == 8 {
        if raw.len() < total {
            return None;
        }
        return Some(raw[..total].to_vec());
    }
    if !matches!(bpc, 1 | 2 | 4) {
        return None;
    }
    let row_bits = row_samples.checked_mul(bpc)?;
    let row_bytes = row_bits.div_ceil(8);
    if raw.len() < row_bytes.checked_mul(h)? {
        return None;
    }
    let mask = (1u8 << bpc) - 1;
    let max_val = mask as u16;
    let mut out = Vec::with_capacity(total);
    for y in 0..h {
        let row = &raw[y * row_bytes..(y + 1) * row_bytes];
        for i in 0..row_samples {
            let bit_pos = i * bpc;
            let byte = row[bit_pos / 8];
            let shift = 8 - bpc - (bit_pos % 8);
            let v = (byte >> shift) & mask;
            out.push(if scale_to_u8 { ((v as u16 * 255 + max_val / 2) / max_val) as u8 } else { v });
        }
    }
    Some(out)
}

fn cmyk_to_rgb(c: u8, m: u8, y: u8, k: u8, invert: bool) -> [u8; 3] {
    let (c, m, y, k) = if invert { (255 - c, 255 - m, 255 - y, 255 - k) } else { (c, m, y, k) };
    let (cf, mf, yf, kf) = (c as f32 / 255.0, m as f32 / 255.0, y as f32 / 255.0, k as f32 / 255.0);
    let r = ((1.0 - cf) * (1.0 - kf) * 255.0).round().clamp(0.0, 255.0) as u8;
    let g = ((1.0 - mf) * (1.0 - kf) * 255.0).round().clamp(0.0, 255.0) as u8;
    let b = ((1.0 - yf) * (1.0 - kf) * 255.0).round().clamp(0.0, 255.0) as u8;
    [r, g, b]
}

/// Decodes a soft-mask image stream to `w * h` 8-bit alpha samples.
fn decode_smask<S: Source>(f: &PdfFile<S>, d: &Dict, w: usize, h: usize) -> Option<Vec<u8>> {
    let smask = d.get(b"SMask")?;
    let Obj::Stream(sd, raw) = f.resolve(smask).ok()? else { return None };
    let sw = usize::try_from(sd.get(b"Width")?.as_int()?).ok()?;
    let sh = usize::try_from(sd.get(b"Height")?.as_int()?).ok()?;
    if sw != w || sh != h {
        return None;
    }
    let bpc = usize::try_from(sd.get(b"BitsPerComponent").and_then(Obj::as_int).unwrap_or(8)).ok()?;
    let fs = stream_filters(&sd)?;
    if matches!(fs.as_slice(), [flt] if flt == b"DCTDecode" || flt == b"DCT") {
        let mut dec = zune_jpeg::JpegDecoder::new(raw.as_slice());
        dec.set_options(
            zune_jpeg::zune_core::options::DecoderOptions::default()
                .jpeg_set_out_colorspace(zune_jpeg::zune_core::colorspace::ColorSpace::Luma),
        );
        let px = dec.decode().ok()?;
        return (px.len() >= w * h).then(|| px[..w * h].to_vec());
    }
    let decoded = decode(&sd, &raw).ok()?;
    unpack_samples(&decoded, w, h, 1, bpc, true)
}

fn encode_png(w: usize, h: usize, color: png::ColorType, data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().ok()?;
        writer.write_image_data(data).ok()?;
    }
    Some(out)
}

/// Extracts image XObject `r` from `f` as `("jpg", bytes)` or `("png", bytes)`.
/// Returns `None` for image masks, huge images, or unsupported filters/colour spaces.
pub fn extract_image<S: Source>(f: &PdfFile<S>, r: Ref) -> Option<(&'static str, Vec<u8>)> {
    let Obj::Stream(d, raw) = f.get(r).ok()? else { return None };
    if d.name(b"Subtype") != Some(b"Image") || matches!(d.get(b"ImageMask"), Some(Obj::Bool(true))) {
        return None;
    }
    let w = usize::try_from(d.get(b"Width")?.as_int()?).ok()?;
    let h = usize::try_from(d.get(b"Height")?.as_int()?).ok()?;
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || (w as u64) * (h as u64) > MAX_PIXELS {
        return None;
    }
    let cs = parse_cs(f, d.get(b"ColorSpace"), 0)?;
    let fs = stream_filters(&d)?;
    let has_smask = d.get(b"SMask").is_some();
    let decode_arr = d.get(b"Decode").and_then(Obj::numbers);
    let inverted_cmyk = decode_arr.as_ref().is_some_and(|v| v.len() == 8 && v[0] > v[1]);

    // Direct JPEG pass-through when it is a plain Gray/RGB DCTDecode stream with no SMask.
    let is_dct = matches!(fs.as_slice(), [flt] if flt == b"DCTDecode" || flt == b"DCT");
    if is_dct
        && !has_smask
        && decode_arr.is_none()
        && matches!(cs, ColorSpace::Gray | ColorSpace::Rgb)
        && raw.starts_with(&[0xFF, 0xD8])
    {
        return Some(("jpg", raw));
    }

    let alpha = if has_smask { decode_smask(f, &d, w, h) } else { None };
    let pixels = w.checked_mul(h)?;

    if is_dct {
        // Re-encode DCT images that have an SMask, CMYK, or Decode array to PNG.
        let mut dec = zune_jpeg::JpegDecoder::new(raw.as_slice());
        match cs {
            ColorSpace::Gray => {
                dec.set_options(
                    zune_jpeg::zune_core::options::DecoderOptions::default()
                        .jpeg_set_out_colorspace(zune_jpeg::zune_core::colorspace::ColorSpace::Luma),
                );
                let mut luma = dec.decode().ok()?;
                if luma.len() < pixels {
                    return None;
                }
                luma.truncate(pixels);
                if decode_arr.as_ref().is_some_and(|v| v.len() == 2 && v[0] > v[1]) {
                    for p in &mut luma {
                        *p = 255 - *p;
                    }
                }
                return encode_gray_or_la(w, h, &luma, alpha.as_deref()).map(|b| ("png", b));
            }
            ColorSpace::Rgb => {
                let mut rgb = dec.decode().ok()?;
                if rgb.len() < pixels * 3 {
                    return None;
                }
                rgb.truncate(pixels * 3);
                return encode_rgb_or_rgba(w, h, &rgb, alpha.as_deref()).map(|b| ("png", b));
            }
            ColorSpace::Cmyk => {
                dec.set_options(
                    zune_jpeg::zune_core::options::DecoderOptions::default()
                        .jpeg_set_out_colorspace(zune_jpeg::zune_core::colorspace::ColorSpace::YCCK),
                );
                let raw_cmyk = dec.decode().ok()?;
                if raw_cmyk.len() < pixels * 4 {
                    return None;
                }
                let mut rgb = Vec::with_capacity(pixels * 3);
                for px in raw_cmyk[..pixels * 4].as_chunks::<4>().0 {
                    rgb.extend_from_slice(&cmyk_to_rgb(px[0], px[1], px[2], px[3], inverted_cmyk));
                }
                return encode_rgb_or_rgba(w, h, &rgb, alpha.as_deref()).map(|b| ("png", b));
            }
            ColorSpace::Indexed { .. } => return None,
        }
    }

    // Non-DCT stream (Flate, LZW, ASCII85, plain, etc.).
    let decoded = decode(&d, &raw).ok()?;
    let bpc = usize::try_from(d.get(b"BitsPerComponent").and_then(Obj::as_int).unwrap_or(8)).ok()?;
    let is_indexed = matches!(cs, ColorSpace::Indexed { .. });
    let samples = unpack_samples(&decoded, w, h, cs.components(), bpc, !is_indexed)?;

    match cs {
        ColorSpace::Gray => {
            let mut luma = samples;
            if decode_arr.as_ref().is_some_and(|v| v.len() == 2 && v[0] > v[1]) {
                for p in &mut luma {
                    *p = 255 - *p;
                }
            }
            encode_gray_or_la(w, h, &luma, alpha.as_deref()).map(|b| ("png", b))
        }
        ColorSpace::Rgb => encode_rgb_or_rgba(w, h, &samples, alpha.as_deref()).map(|b| ("png", b)),
        ColorSpace::Cmyk => {
            let mut rgb = Vec::with_capacity(pixels * 3);
            for px in samples.as_chunks::<4>().0 {
                rgb.extend_from_slice(&cmyk_to_rgb(px[0], px[1], px[2], px[3], inverted_cmyk));
            }
            encode_rgb_or_rgba(w, h, &rgb, alpha.as_deref()).map(|b| ("png", b))
        }
        ColorSpace::Indexed { base, hival, table } => {
            let mut rgb = Vec::with_capacity(pixels * 3);
            match *base {
                ColorSpace::Gray => {
                    for &idx in &samples {
                        let i = (idx as usize).min(hival);
                        let v = *table.get(i).unwrap_or(&0);
                        rgb.extend_from_slice(&[v, v, v]);
                    }
                }
                ColorSpace::Rgb => {
                    for &idx in &samples {
                        let i = (idx as usize).min(hival) * 3;
                        let r = *table.get(i).unwrap_or(&0);
                        let g = *table.get(i + 1).unwrap_or(&0);
                        let b = *table.get(i + 2).unwrap_or(&0);
                        rgb.extend_from_slice(&[r, g, b]);
                    }
                }
                ColorSpace::Cmyk => {
                    for &idx in &samples {
                        let i = (idx as usize).min(hival) * 4;
                        let c = *table.get(i).unwrap_or(&0);
                        let m = *table.get(i + 1).unwrap_or(&0);
                        let y = *table.get(i + 2).unwrap_or(&0);
                        let k = *table.get(i + 3).unwrap_or(&0);
                        rgb.extend_from_slice(&cmyk_to_rgb(c, m, y, k, false));
                    }
                }
                ColorSpace::Indexed { .. } => return None,
            }
            encode_rgb_or_rgba(w, h, &rgb, alpha.as_deref()).map(|b| ("png", b))
        }
    }
}

fn encode_gray_or_la(w: usize, h: usize, luma: &[u8], alpha: Option<&[u8]>) -> Option<Vec<u8>> {
    match alpha {
        Some(a) if a.len() == luma.len() => {
            let mut la = Vec::with_capacity(luma.len() * 2);
            for (&g, &al) in luma.iter().zip(a) {
                la.push(g);
                la.push(al);
            }
            encode_png(w, h, png::ColorType::GrayscaleAlpha, &la)
        }
        _ => encode_png(w, h, png::ColorType::Grayscale, luma),
    }
}

fn encode_rgb_or_rgba(w: usize, h: usize, rgb: &[u8], alpha: Option<&[u8]>) -> Option<Vec<u8>> {
    match alpha {
        Some(a) if a.len() * 3 == rgb.len() => {
            let mut rgba = Vec::with_capacity(a.len() * 4);
            for (px, &al) in rgb.as_chunks::<3>().0.iter().zip(a) {
                rgba.extend_from_slice(px);
                rgba.push(al);
            }
            encode_png(w, h, png::ColorType::Rgba, &rgba)
        }
        _ => encode_png(w, h, png::ColorType::Rgb, rgb),
    }
}
