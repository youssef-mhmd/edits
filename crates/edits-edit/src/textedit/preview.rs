//! The snippet (M11 stage 3): a one-page PDF in memory that holds only the
//! live block's operators, drawn by the engine over the page's hole.
//!
//! The page's fonts the block names are copied once when the block opens
//! (`SnippetBase`); each change appends only the fallback subsets, the
//! content, the page, the page tree and the catalog. Nothing is compressed
//! and nothing is encrypted: the snippet never reaches the disk.

use std::fmt::Write as _;

use crate::content::layout::GlyphRef;
use crate::content::{Element, PageContent, Paint};
use crate::pdf::copy::{Copier, place};
use crate::pdf::object::write;
use crate::pdf::{Dict, Obj, PdfError, PdfFile, Ref, Source};

use super::spans::LookPaint;
use super::write::{num, paint_of, pdf_name};

#[cfg(test)]
thread_local! {
    /// How many `SnippetBase`s this thread has built (for tests).
    pub(crate) static BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What every snippet of a block shares: the copied objects written out,
/// the resources with their values, and the page's boxes.
pub(crate) struct SnippetBase {
    /// The header and the copied objects, numbered from 1.
    bytes: Vec<u8>,
    /// Where each copied object starts in `bytes` (object `i + 1`).
    offsets: Vec<usize>,
    /// Font resource names and their values (references to copied objects).
    fonts: Vec<(Vec<u8>, Obj)>,
    /// /ColorSpace and /Pattern resources the kept glyphs are filled with.
    spaces: Vec<(Vec<u8>, Obj)>,
    patterns: Vec<(Vec<u8>, Obj)>,
    /// /MediaBox, /CropBox, /Rotate and /UserUnit, inherited values resolved.
    boxes: Vec<(&'static [u8], Obj)>,
}

/// Appends object `n` to `out`, noting where it starts.
fn put(out: &mut Vec<u8>, offsets: &mut Vec<usize>, o: &Obj) -> Ref {
    offsets.push(out.len());
    let n = offsets.len() as u32;
    out.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
    write(o, out);
    out.extend_from_slice(b"\nendobj\n");
    (n, 0)
}

/// Numbers as reals (a box), when every entry is one.
fn numbers<S: Source>(f: &PdfFile<S>, o: &Obj) -> Option<Obj> {
    let o = f.resolve(o).ok()?;
    let v: Vec<f64> =
        o.as_array()?.iter().map(|x| f.resolve(x).ok()?.as_f32().map(f64::from)).collect::<Option<_>>()?;
    (v.len() == 4).then(|| Obj::Array(v.into_iter().map(Obj::Real).collect()))
}

/// The colour spaces that are not resources.
fn device_space(name: &[u8]) -> bool {
    matches!(name, b"" | b"DeviceGray" | b"DeviceRGB" | b"DeviceCMYK" | b"Pattern")
}

/// Copies the entries `keys` of resource category `cat` (resolved), each
/// once; entries that cannot be read are left out (`check` says which
/// values are usable).
fn copy_entries<S: Source>(
    f: &PdfFile<S>,
    res: &Dict,
    cat: &[u8],
    keys: &[Vec<u8>],
    check: fn(&Obj) -> bool,
    copier: &mut Copier,
) -> Vec<(Vec<u8>, Obj)> {
    let named = res.get(cat).and_then(|o| f.resolve(o).ok()).and_then(|o| o.as_dict().cloned()).unwrap_or_default();
    let mut out: Vec<(Vec<u8>, Obj)> = Vec::new();
    for key in keys {
        if out.iter().any(|(k, _)| k == key) {
            continue;
        }
        let Some(v) = named.get(key) else { continue };
        if !f.resolve(v).is_ok_and(|o| check(&o)) {
            continue;
        }
        let Ok(v) = copier.copy(f, v, &mut |_| None) else { continue };
        out.push((key.clone(), v));
    }
    out
}

impl SnippetBase {
    /// Copies the /Font entries named `keys` from base page `page`'s
    /// resources, the /ColorSpace and /Pattern entries that `paints` use,
    /// and the page's boxes. A font that cannot be read is left out (its
    /// lines are set again).
    pub(crate) fn new<S: Source>(
        f: &PdfFile<S>,
        page: u32,
        keys: &[Vec<u8>],
        paints: &[Paint],
    ) -> Result<SnippetBase, PdfError> {
        #[cfg(test)]
        BUILT.with(|b| b.set(b.get() + 1));
        let pages = f.pages()?;
        let r = *pages.get(page as usize).ok_or_else(|| PdfError::Damaged(format!("no page {page}")))?;
        let d = crate::session::page_dict(f, r)?;
        let res = d.get(b"Resources").and_then(Obj::as_dict).cloned().unwrap_or_default();
        let mut copier = Copier::default();
        let mut fonts = copy_entries(f, &res, b"Font", keys, |o| o.as_dict().is_some(), &mut copier);
        let space_keys: Vec<Vec<u8>> =
            paints.iter().filter(|p| !device_space(&p.space)).map(|p| p.space.clone()).collect();
        let pattern_keys: Vec<Vec<u8>> = paints
            .iter()
            .flat_map(|p| p.args.iter())
            .filter_map(|a| match a {
                Obj::Name(n) => Some(n.clone()),
                _ => None,
            })
            .collect();
        let any = |_: &Obj| true;
        let mut spaces = copy_entries(f, &res, b"ColorSpace", &space_keys, any, &mut copier);
        let mut patterns = copy_entries(f, &res, b"Pattern", &pattern_keys, any, &mut copier);
        for (_, v) in fonts.iter_mut().chain(spaces.iter_mut()).chain(patterns.iter_mut()) {
            place(v, 1);
        }
        let mut bytes = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut offsets = Vec::with_capacity(copier.objects.len());
        for mut o in std::mem::take(&mut copier.objects) {
            place(&mut o, 1);
            put(&mut bytes, &mut offsets, &o);
        }
        let mut boxes: Vec<(&'static [u8], Obj)> = Vec::new();
        for k in [&b"MediaBox"[..], b"CropBox"] {
            if let Some(b) = d.get(k).and_then(|o| numbers(f, o)) {
                boxes.push((k, b));
            }
        }
        if let Some(r) = d.get(b"Rotate").and_then(|o| f.resolve(o).ok()).and_then(|o| o.as_int()) {
            boxes.push((b"Rotate", Obj::Int(r)));
        }
        if let Some(u) = d.get(b"UserUnit").and_then(|o| f.resolve(o).ok()).and_then(|o| o.as_f32()) {
            boxes.push((b"UserUnit", Obj::Real(u as f64)));
        }
        Ok(SnippetBase { bytes, offsets, fonts, spaces, patterns, boxes })
    }

    /// The resource-name prefix for the snippet's fallback subsets: free
    /// among the copied fonts, which may hold an earlier save's `EditsE`.
    pub(crate) fn font_prefix(&self) -> String {
        super::write::font_prefix(self.fonts.iter().map(|(k, _)| k.as_slice()))
    }

    /// Font `key` was copied (a kept line in it can be drawn).
    pub(crate) fn has_font(&self, key: &[u8]) -> bool {
        !key.is_empty() && self.fonts.iter().any(|(k, _)| k == key)
    }

    /// The operators that set fill `p`: g, rg or k for device colours,
    /// else its colour space (copied) and operands (`write::paint_of`).
    /// `fill`, as RGB, when its space or pattern was not copied.
    fn paint_ops(&self, p: &Paint, fill: [f32; 3]) -> String {
        let copied = |list: &[(Vec<u8>, Obj)], k: &[u8]| list.iter().any(|(n, _)| n == k);
        let numbers: Option<Vec<f32>> = p.args.iter().map(Obj::as_f32).collect();
        if let Some(args) = numbers.filter(|_| p.space != b"Pattern") {
            let space =
                if p.space.is_empty() { "DeviceGray".into() } else { String::from_utf8_lossy(&p.space).into_owned() };
            // No operands: the space's initial colour.
            let args = match (space.as_str(), args.is_empty()) {
                ("DeviceGray", true) => vec![0.0],
                ("DeviceRGB", true) => vec![0.0; 3],
                ("DeviceCMYK", true) => vec![0.0, 0.0, 0.0, 1.0],
                _ => args,
            };
            let paint = LookPaint { space, args };
            return format!("{}\n", paint_of(&paint, fill, &|k| copied(&self.spaces, k.as_bytes())));
        }
        // A pattern: its space and its name, when both were copied.
        let args = |a: &[Obj]| {
            let mut out = Vec::new();
            for (i, o) in a.iter().enumerate() {
                if i > 0 {
                    out.push(b' ');
                }
                write(o, &mut out);
            }
            String::from_utf8_lossy(&out).into_owned()
        };
        let patterns_ok = p.args.iter().all(|a| match a {
            Obj::Name(n) => copied(&self.patterns, n),
            _ => true,
        });
        let known = device_space(&p.space) || copied(&self.spaces, &p.space);
        if p.space.is_empty() || !known || !patterns_ok {
            return format!("{}\n", edits_text::paint(fill));
        }
        if p.args.is_empty() {
            format!("{} cs\n", pdf_name(&p.space))
        } else {
            format!("{} cs {} scn\n", pdf_name(&p.space), args(&p.args))
        }
    }

    /// /ColorSpace `k` was copied (a paint in it can be set).
    pub(crate) fn has_space(&self, k: &str) -> bool {
        self.spaces.iter().any(|(n, _)| n == k.as_bytes())
    }
}

/// Kept lines, glyph by glyph: `BT /key 1 Tf <fill> <Tr> a b c d x y Tm
/// <code> Tj ET`, the matrix from the run (size and horizontal scale
/// included, so no Tz) at each glyph's origin. Glyphs of runs with no font
/// name (a font set by an ExtGState) are left out.
pub(crate) fn kept_ops(c: &PageContent, base: &SnippetBase, glyphs: &[GlyphRef]) -> String {
    let mut ops = String::new();
    let mut open: Option<usize> = None;
    for g in glyphs {
        let Some(Element::Text(run)) = c.elements.get(g.el) else { continue };
        let Some(glyph) = run.glyphs.get(g.g) else { continue };
        if run.font_key.is_empty() {
            continue;
        }
        if open != Some(g.el) {
            if open.is_some() {
                ops.push_str("ET\n");
            }
            let _ = write!(ops, "BT\n{} 1 Tf\n{}", pdf_name(&run.font_key), base.paint_ops(&run.paint, run.fill));
            // Clipping modes draw as their plain mode: each glyph is set on
            // its own, and a clip would build up.
            let mode = if run.mode >= 4 { run.mode - 4 } else { run.mode };
            if mode != 0 {
                let _ = writeln!(ops, "{mode} Tr");
            }
            open = Some(g.el);
        }
        let m = &run.matrix;
        let mut hex = String::with_capacity(glyph.len as usize * 2);
        for i in (0..glyph.len.max(1) as u32).rev() {
            let _ = write!(hex, "{:02X}", (glyph.code >> (8 * i)) & 0xFF);
        }
        let _ = writeln!(
            ops,
            "{} {} {} {} {} {} Tm <{hex}> Tj",
            num(m[0], 6),
            num(m[1], 6),
            num(m[2], 6),
            num(m[3], 6),
            num(glyph.x as f64, 4),
            num(glyph.y as f64, 4)
        );
    }
    if open.is_some() {
        ops.push_str("ET\n");
    }
    ops
}

/// A one-page PDF: base objects, `fonts` (fallback subsets), `content`
/// (uncompressed), the page with the base's boxes, the tree and the catalog.
pub(crate) fn snippet_pdf(base: &SnippetBase, content: &str, fonts: &[(String, edits_text::PdfFont)]) -> Vec<u8> {
    let extra: usize =
        fonts.iter().map(|(_, f)| f.program.len() + f.to_unicode.len() + 16 * f.widths.len() + 600).sum();
    let mut out = Vec::with_capacity(base.bytes.len() + content.len() + extra + 1024);
    out.extend_from_slice(&base.bytes);
    let mut offsets = base.offsets.clone();
    let mut font_dict = Dict::default();
    for (k, v) in &base.fonts {
        font_dict.set(k, v.clone());
    }
    for (name, f) in fonts {
        let r = crate::session::font_objects(f, false, &mut |o| put(&mut out, &mut offsets, &o));
        font_dict.set(name.as_bytes(), Obj::Ref(r));
    }
    let stream = put(&mut out, &mut offsets, &Obj::Stream(Dict::default(), content.as_bytes().to_vec()));
    // The tree, then its page, then the catalog.
    let tree = (offsets.len() as u32 + 1, 0);
    let page = (tree.0 + 1, 0);
    let mut t = Dict::default();
    t.set(b"Type", Obj::name("Pages"));
    t.set(b"Kids", Obj::Array(vec![Obj::Ref(page)]));
    t.set(b"Count", Obj::Int(1));
    put(&mut out, &mut offsets, &Obj::Dict(t));
    let mut p = Dict::default();
    p.set(b"Type", Obj::name("Page"));
    p.set(b"Parent", Obj::Ref(tree));
    for (k, v) in &base.boxes {
        p.set(k, v.clone());
    }
    if p.get(b"MediaBox").is_none() {
        p.set(b"MediaBox", Obj::Array([0.0, 0.0, 612.0, 792.0].into_iter().map(Obj::Real).collect()));
    }
    let mut res = Dict::default();
    res.set(b"Font", Obj::Dict(font_dict));
    for (cat, list) in [(&b"ColorSpace"[..], &base.spaces), (b"Pattern", &base.patterns)] {
        if !list.is_empty() {
            res.set(cat, Obj::Dict(Dict(list.clone())));
        }
    }
    p.set(b"Resources", Obj::Dict(res));
    p.set(b"Contents", Obj::Ref(stream));
    put(&mut out, &mut offsets, &Obj::Dict(p));
    let mut cat = Dict::default();
    cat.set(b"Type", Obj::name("Catalog"));
    cat.set(b"Pages", Obj::Ref(tree));
    let root = put(&mut out, &mut offsets, &Obj::Dict(cat));
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", offsets.len() + 1).as_bytes());
    for o in &offsets {
        out.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
    }
    let mut trailer = Dict::default();
    trailer.set(b"Size", Obj::Int(offsets.len() as i64 + 1));
    trailer.set(b"Root", Obj::Ref(root));
    out.extend_from_slice(b"trailer\n");
    write(&Obj::Dict(trailer), &mut out);
    out.extend_from_slice(format!("\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    out
}
