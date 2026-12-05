//! The snippet (M11 stage 3): a one-page PDF in memory that holds only the
//! live block's operators, drawn by the engine over the page's hole.
//!
//! The page's fonts the block names are copied once when the block opens
//! (`SnippetBase`); each change appends only the fallback subsets, the
//! content, the page, the page tree and the catalog. Nothing is compressed
//! and nothing is encrypted: the snippet never reaches the disk.

use std::fmt::Write as _;

use crate::content::layout::GlyphRef;
use crate::content::{Element, PageContent};
use crate::pdf::copy::{Copier, place};
use crate::pdf::object::write;
use crate::pdf::{Dict, Obj, PdfError, PdfFile, Ref, Source};

use super::write::pdf_name;

/// What every snippet of a block shares: the copied objects written out,
/// the font names with their values, and the page's boxes.
pub(crate) struct SnippetBase {
    /// The header and the copied objects, numbered from 1.
    bytes: Vec<u8>,
    /// Where each copied object starts in `bytes` (object `i + 1`).
    offsets: Vec<usize>,
    /// Font resource names and their values (references to copied objects).
    fonts: Vec<(Vec<u8>, Obj)>,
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

impl SnippetBase {
    /// Copies the /Font entries named `keys` from base page `page`'s
    /// resources, and the page's boxes.
    pub(crate) fn new<S: Source>(f: &PdfFile<S>, page: u32, keys: &[Vec<u8>]) -> Result<SnippetBase, PdfError> {
        let pages = f.pages()?;
        let r = *pages.get(page as usize).ok_or_else(|| PdfError::Damaged(format!("no page {page}")))?;
        let d = crate::session::page_dict(f, r)?;
        let res = d.get(b"Resources").and_then(Obj::as_dict).cloned().unwrap_or_default();
        let named = match res.get(b"Font") {
            Some(o) => f.resolve(o)?.as_dict().cloned().unwrap_or_default(),
            None => Dict::default(),
        };
        let mut copier = Copier::default();
        let mut fonts: Vec<(Vec<u8>, Obj)> = Vec::new();
        for key in keys {
            if fonts.iter().any(|(k, _)| k == key) {
                continue;
            }
            let Some(v) = named.get(key) else { continue };
            let mut v = copier.copy(f, v, &mut |_| None)?;
            place(&mut v, 1);
            fonts.push((key.clone(), v));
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
        Ok(SnippetBase { bytes, offsets, fonts, boxes })
    }
}

/// A number for content operators: `places` decimals, trimmed.
fn num(v: f64, places: usize) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let s = format!("{v:.places$}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() { "0".into() } else { s.into() }
}

/// Kept lines, glyph by glyph: `BT /key 1 Tf r g b rg <Tr> a b c d x y Tm
/// <code> Tj ET`, the matrix from the run (size and horizontal scale
/// included, so no Tz) at each glyph's origin. Glyphs of runs with no font
/// name (a font set by an ExtGState) are left out.
pub(crate) fn kept_ops(c: &PageContent, glyphs: &[GlyphRef]) -> String {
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
            let [r, gr, b] = run.fill;
            let _ = writeln!(
                ops,
                "BT\n{} 1 Tf\n{} {} {} rg",
                pdf_name(&run.font_key),
                num(r as f64, 4),
                num(gr as f64, 4),
                num(b as f64, 4)
            );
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
