//! Redaction (M10): what lies under a mark is taken out of the file, not
//! just covered.
//!
//! Marks are Redact annotations (ISO 32000 12.5.6.23), so they are undone,
//! moved and saved like other annotations, and marks made by other programs
//! count too. Applying them saves the document, then makes one pass over
//! each marked page of the saved file:
//! - glyphs whose centre is under a mark, or a third of whose box is, are
//!   written as the spaces they took (`rewrite_op`), so nothing else moves;
//!   an operator that cannot be read that way goes whole;
//! - paths half or more under a mark go (clipping paths stay);
//! - inline images that touch a mark go; image objects get the pixels under
//!   it set to zero (and their soft masks too), or go whole when edits
//!   cannot read their data;
//! - form objects with any of this inside are copied with it taken out;
//! - marked content naming removed text loses /ActualText, /Alt and /E;
//! - annotations touching a mark go, and with a form field's widget the
//!   whole field (its value is the secret), and XFA data;
//! - the page's /PieceInfo (page items as data) and /Thumb go;
//! - each mark is filled (black, or the mark's /IC).
//!
//! The file is then written anew, so no earlier version of anything is left
//! in it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use serde::Serialize;

use super::page_writer::{PageWriter, WrapStreams};
use super::pages::{Out, page_dict};
use super::{EditError, Rewrite, Rewritten, Session, deflate};
use crate::content::interp::{Matrix, apply, invert};
use crate::content::lex;
use crate::content::rewrite::rewrite_op;
use crate::content::{Element, Glyph, StreamId, TextRun, page_content};
use crate::pdf::file::decode;
use crate::pdf::object::real;
use crate::pdf::{Dict, Obj, PdfFile, Ref, Source};

/// What applying the marks took out.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Redacted {
    pub marks: usize,
    /// The pages marked (indexes).
    pub pages: Vec<u32>,
    pub glyphs: usize,
    pub paths: usize,
    /// Pictures cut into or taken out.
    pub images: usize,
    /// Annotations taken out (not counting the marks).
    pub annots: usize,
    pub fields: usize,
}

/// One mark on a page, user space.
#[derive(Debug, Clone, Copy)]
struct Mark {
    rect: [f32; 4],
    fill: [f32; 3],
}

impl Session {
    /// Saves the document to `target` with every Redact mark applied: what
    /// lies under the marks is gone from the file. The session starts again
    /// from the saved file (this cannot be undone).
    pub fn apply_redactions(&mut self, target: &Path) -> Result<Redacted, EditError> {
        match self.rewrite_to(target, Rewrite::Redact)? {
            Rewritten::Redacted(report) => Ok(report),
            _ => unreachable!(),
        }
    }
}

fn rect_of(o: Option<&Obj>) -> Option<[f32; 4]> {
    let v = o?.numbers()?;
    if v.len() != 4 || !v.iter().all(|x| x.is_finite()) {
        return None;
    }
    Some([v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])])
}

fn area(r: &[f32; 4]) -> f32 {
    (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0)
}

fn overlap(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    area(&[a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])])
}

fn inside(m: &[f32; 4], x: f32, y: f32) -> bool {
    x >= m[0] && x <= m[2] && y >= m[1] && y <= m[3]
}

fn touches(r: &[f32; 4], marks: &[Mark]) -> bool {
    marks.iter().any(|m| overlap(r, &m.rect) > 0.0)
}

fn glyph_hit(g: &Glyph, marks: &[Mark]) -> bool {
    let b = g.bbox;
    let ok = b.iter().all(|v| v.is_finite()) && b[2] > b[0] && b[3] > b[1];
    let (cx, cy) = if ok { ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0) } else { (g.x + g.adv / 2.0, g.y) };
    marks.iter().any(|m| inside(&m.rect, cx, cy) || (ok && overlap(&b, &m.rect) >= 0.3 * area(&b)))
}

fn path_hit(b: &[f32; 4], marks: &[Mark]) -> bool {
    // Lines have no area: measured with half a point around them.
    let b = [b[0] - 0.5, b[1] - 0.5, b[2] + 0.5, b[3] + 0.5];
    let total: f32 = marks.iter().map(|m| overlap(&b, &m.rect)).sum();
    total >= 0.5 * area(&b)
}

/// The marks of every page: Redact annotations' quadrilaterals, or their rectangles.
fn marks_of<S: Source>(f: &PdfFile<S>, pages: usize) -> BTreeMap<u32, Vec<Mark>> {
    let mut out: BTreeMap<u32, Vec<Mark>> = BTreeMap::new();
    for i in 0..pages as u32 {
        let Ok((_, _, annots)) = f.page_annots(i) else { continue };
        for a in &annots {
            let Ok(Obj::Dict(d)) = f.resolve(a) else { continue };
            if d.name(b"Subtype") != Some(b"Redact") {
                continue;
            }
            let fill = match d.get(b"IC").and_then(Obj::numbers) {
                Some(c) if c.len() == 3 => [c[0], c[1], c[2]],
                Some(c) if c.len() == 1 => [c[0]; 3],
                _ => [0.0; 3],
            };
            let quads: Vec<[f32; 4]> = d
                .get(b"QuadPoints")
                .and_then(Obj::numbers)
                .map(|q| {
                    q.as_chunks::<8>()
                        .0
                        .iter()
                        .filter(|c| c.iter().all(|v| v.is_finite()))
                        .map(|c| {
                            let xs = [c[0], c[2], c[4], c[6]];
                            let ys = [c[1], c[3], c[5], c[7]];
                            [
                                xs.iter().copied().fold(f32::MAX, f32::min),
                                ys.iter().copied().fold(f32::MAX, f32::min),
                                xs.iter().copied().fold(f32::MIN, f32::max),
                                ys.iter().copied().fold(f32::MIN, f32::max),
                            ]
                        })
                        .collect()
                })
                .unwrap_or_default();
            let rects = if quads.is_empty() { rect_of(d.get(b"Rect")).into_iter().collect() } else { quads };
            out.entry(i)
                .or_default()
                .extend(rects.into_iter().filter(|r| area(r) > 0.0).map(|rect| Mark { rect, fill }));
        }
    }
    out
}

/// Where a picture is drawn: its matrix and the marks over it (user space).
type Place = (Matrix, [f32; 4]);

/// Whose resources a name is looked up in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Owner {
    Page,
    Form(Ref),
}

fn owner_of(s: &StreamId) -> Owner {
    match s {
        StreamId::Page(_) => Owner::Page,
        StreamId::Form(r) => Owner::Form(*r),
    }
}

/// Glyphs and operators to take out of one content stream.
#[derive(Default)]
struct StreamEdit {
    glyphs: BTreeMap<usize, BTreeSet<usize>>,
    /// Operator ranges to remove.
    cuts: BTreeSet<(usize, usize)>,
}

/// The objects that apply every mark of `f`, and what they take out.
pub(super) fn redact_objects<S: Source>(f: &PdfFile<S>) -> Result<(Vec<(Ref, Obj)>, Redacted), EditError> {
    let pages = f.pages()?;
    let marks = marks_of(f, pages.len());
    let mut rep = Redacted {
        marks: marks.values().map(Vec::len).sum(),
        pages: marks.keys().copied().collect(),
        ..Default::default()
    };
    let mut out = Out { objects: Vec::new(), next: f.size };
    let mut wrap = WrapStreams::default();
    let mut page_dicts: BTreeMap<u32, Dict> = BTreeMap::new();
    let mut widgets: HashSet<Ref> = HashSet::new();
    for (&n, ms) in &marks {
        let mut pw = PageWriter::from_base(f, pages[n as usize])?;
        redact_page(f, n, &mut pw, ms, &mut out, &mut rep)?;
        // Annotations under the marks, and the marks themselves.
        let annots: Vec<Obj> = pw
            .dict()
            .get(b"Annots")
            .and_then(|a| f.resolve(a).ok())
            .and_then(|a| a.as_array().map(<[Obj]>::to_vec))
            .unwrap_or_default();
        let mut gone: HashSet<Ref> = HashSet::new();
        let mut keep = Vec::new();
        for a in &annots {
            let Ok(Obj::Dict(ad)) = f.resolve(a) else { continue };
            let sub = ad.name(b"Subtype").unwrap_or_default().to_vec();
            let hit = sub == b"Redact" || rect_of(ad.get(b"Rect")).is_some_and(|r| touches(&r, ms));
            if hit {
                if sub != b"Redact" {
                    rep.annots += 1;
                }
                if let Some(r) = a.as_ref() {
                    gone.insert(r);
                    if sub == b"Widget" {
                        widgets.insert(r);
                    }
                }
                if let Some(p) = ad.get(b"Popup").and_then(Obj::as_ref) {
                    gone.insert(p);
                }
            } else {
                keep.push(a.clone());
            }
        }
        // Pop-ups of annotations that went.
        keep.retain(|a| {
            let parent =
                f.resolve(a).ok().and_then(|o| o.as_dict().and_then(|d| d.get(b"Parent").and_then(Obj::as_ref)));
            !a.as_ref().is_some_and(|r| gone.contains(&r)) && !parent.is_some_and(|p| gone.contains(&p))
        });
        if keep.is_empty() {
            pw.dict_mut().remove(b"Annots");
        } else {
            pw.dict_mut().set(b"Annots", Obj::Array(keep));
        }
        // Page items as data, and a picture of the page as it was.
        pw.dict_mut().remove(b"PieceInfo");
        pw.dict_mut().remove(b"Thumb");
        // The marks filled, over everything.
        use std::fmt::Write as _;
        let mut s = String::from("q\n");
        for m in ms {
            let [r, g, b] = m.fill;
            let _ = writeln!(
                s,
                "{} {} {} rg {} {} {} {} re f",
                real(r as f64),
                real(g as f64),
                real(b as f64),
                real(m.rect[0] as f64),
                real(m.rect[1] as f64),
                real((m.rect[2] - m.rect[0]) as f64),
                real((m.rect[3] - m.rect[1]) as f64)
            );
        }
        s.push_str("Q\n");
        let mut sd = Dict::default();
        sd.set(b"Filter", Obj::name("FlateDecode"));
        let cover = out.add(Obj::Stream(sd, deflate(s.as_bytes())));
        pw.append_overlay(cover);
        page_dicts.insert(n, pw.finish(&mut out, &mut wrap));
    }
    if !widgets.is_empty() {
        rep.fields = remove_fields(f, &pages, &widgets, &mut page_dicts, &mut out)?;
    }
    for (n, d) in page_dicts {
        out.objects.push((pages[n as usize], Obj::Dict(d)));
    }
    Ok((out.objects, rep))
}

/// Takes what lies under `marks` out of page `n`'s content.
fn redact_page<S: Source>(
    f: &PdfFile<S>,
    n: u32,
    pw: &mut PageWriter,
    marks: &[Mark],
    out: &mut Out,
    rep: &mut Redacted,
) -> Result<(), EditError> {
    let c = page_content(f, n)?;
    let page_res = pw.dict().get(b"Resources").and_then(Obj::as_dict).cloned().unwrap_or_default();
    // Forms: their own resources (None: they use those of what draws them)
    // and what draws them, by name.
    let mut own_res: HashMap<Ref, Option<Dict>> = HashMap::new();
    let mut parent: HashMap<Ref, (Owner, Vec<u8>)> = HashMap::new();
    let holder = |o: Owner, own_res: &HashMap<Ref, Option<Dict>>, parent: &HashMap<Ref, (Owner, Vec<u8>)>| {
        let mut o = o;
        for _ in 0..32 {
            match o {
                Owner::Form(r) if own_res.get(&r).is_some_and(Option::is_none) => match parent.get(&r) {
                    Some((p, _)) => o = *p,
                    None => return Owner::Page,
                },
                _ => return o,
            }
        }
        Owner::Page
    };
    let xobject = |res: &Dict, name: &[u8]| -> Option<Ref> {
        let x = f.resolve(res.get(b"XObject")?).ok()?;
        x.as_dict()?.get(name)?.as_ref()
    };
    let mut edits: HashMap<StreamId, StreamEdit> = HashMap::new();
    let mut runs: HashMap<(StreamId, usize), &TextRun> = HashMap::new();
    // Image objects to cut into: by the resources they are named in, the
    // matrices they are drawn with and the marks over them.
    let mut cut_images: HashMap<(Owner, Vec<u8>), Vec<Place>> = HashMap::new();
    for e in &c.elements {
        match e {
            Element::Text(run) => {
                let hits: Vec<usize> =
                    run.glyphs.iter().enumerate().filter(|(_, g)| glyph_hit(g, marks)).map(|(k, _)| k).collect();
                if !hits.is_empty() {
                    rep.glyphs += hits.len();
                    let at = run.src.ops.start;
                    edits.entry(run.src.stream.clone()).or_default().glyphs.entry(at).or_default().extend(hits);
                    runs.insert((run.src.stream.clone(), at), run);
                }
            }
            Element::Path(p) => {
                if !p.clip && path_hit(&p.bbox, marks) {
                    rep.paths += 1;
                    edits.entry(p.src.stream.clone()).or_default().cuts.insert((p.src.ops.start, p.src.ops.end));
                }
            }
            Element::Image(im) => {
                if !touches(&im.bbox, marks) {
                    continue;
                }
                rep.images += 1;
                match &im.name {
                    None => {
                        edits.entry(im.src.stream.clone()).or_default().cuts.insert((im.src.ops.start, im.src.ops.end));
                    }
                    Some(name) => {
                        let h = holder(owner_of(&im.src.stream), &own_res, &parent);
                        let list = cut_images.entry((h, name.clone())).or_default();
                        for m in marks.iter().filter(|m| overlap(&im.bbox, &m.rect) > 0.0) {
                            list.push((im.matrix, m.rect));
                        }
                    }
                }
            }
            Element::Form { name, src, .. } => {
                let o = owner_of(&src.stream);
                let h = holder(o, &own_res, &parent);
                let res = match h {
                    Owner::Page => Some(&page_res),
                    Owner::Form(r) => own_res.get(&r).and_then(Option::as_ref),
                };
                let Some(r) = res.and_then(|res| xobject(res, name)) else { continue };
                if parent.contains_key(&r) {
                    continue;
                }
                parent.insert(r, (o, name.clone()));
                let fr = f
                    .get(r)
                    .ok()
                    .and_then(|o| match o {
                        Obj::Stream(fd, _) => fd.get(b"Resources").cloned(),
                        _ => None,
                    })
                    .and_then(|o| f.resolve(&o).ok())
                    .and_then(|o| o.as_dict().cloned());
                own_res.insert(r, fr);
            }
            _ => {}
        }
    }
    // New names for objects in each holder's resources (None: taken out).
    let mut repl: HashMap<Owner, BTreeMap<Vec<u8>, Option<Ref>>> = HashMap::new();
    let mut dropped: HashSet<(Owner, Vec<u8>)> = HashSet::new();
    for ((h, name), places) in &cut_images {
        let res = match h {
            Owner::Page => Some(&page_res),
            Owner::Form(r) => own_res.get(r).and_then(Option::as_ref),
        };
        let new = res
            .and_then(|res| xobject(res, name))
            .and_then(|r| f.get(r).ok())
            .and_then(|o| blank_image(f, &o, places, &mut |o| out.add(o)))
            .map(|o| out.add(o));
        if new.is_none() {
            dropped.insert((*h, name.clone()));
        }
        repl.entry(*h).or_default().insert(name.clone(), new);
    }
    // Pictures that could not be cut into go wherever they are drawn here.
    if !dropped.is_empty() {
        for e in &c.elements {
            if let Element::Image(im) = e
                && let Some(name) = &im.name
                && dropped.contains(&(holder(owner_of(&im.src.stream), &own_res, &parent), name.clone()))
            {
                edits.entry(im.src.stream.clone()).or_default().cuts.insert((im.src.ops.start, im.src.ops.end));
            }
        }
    }
    // Forms copied: those with edits inside, those whose resources change,
    // and so on up to the page.
    let mut copies: HashMap<Ref, Ref> = HashMap::new();
    let mut queue: Vec<Ref> = edits
        .keys()
        .filter_map(|s| match s {
            StreamId::Form(r) => Some(*r),
            _ => None,
        })
        .chain(repl.keys().filter_map(|o| match o {
            Owner::Form(r) => Some(*r),
            _ => None,
        }))
        .collect();
    while let Some(r) = queue.pop() {
        if copies.contains_key(&r) {
            continue;
        }
        let nr = out.reserve();
        copies.insert(r, nr);
        if let Some((o, name)) = parent.get(&r) {
            let h = holder(*o, &own_res, &parent);
            repl.entry(h).or_default().insert(name.clone(), Some(nr));
            if let Owner::Form(p) = h {
                queue.push(p);
            }
        }
    }
    let with_names = |res: &Dict, names: Option<&BTreeMap<Vec<u8>, Option<Ref>>>| -> Dict {
        let mut res = res.clone();
        let Some(names) = names else { return res };
        let mut x =
            res.get(b"XObject").and_then(|o| f.resolve(o).ok()).and_then(|o| o.as_dict().cloned()).unwrap_or_default();
        for (name, r) in names {
            match r {
                Some(r) => x.set(name, Obj::Ref(*r)),
                None => x.remove(name),
            }
        }
        res.set(b"XObject", Obj::Dict(x));
        res
    };
    for (&r, &nr) in &copies {
        let Ok(Obj::Stream(fd, raw)) = f.get(r) else {
            out.objects.push((nr, Obj::Stream(Dict::default(), Vec::new())));
            continue;
        };
        let data = decode(&fd, &raw).unwrap_or_default();
        let id = StreamId::Form(r);
        let data = match edits.get(&id) {
            Some(e) => rewrite_stream(&data, &id, &runs, e),
            None => data,
        };
        let mut nd = fd.clone();
        for k in [&b"Filter"[..], b"DecodeParms", b"Length", b"DL", b"PieceInfo", b"Metadata"] {
            nd.remove(k);
        }
        nd.set(b"Filter", Obj::name("FlateDecode"));
        if let Some(Some(res)) = own_res.get(&r) {
            nd.set(b"Resources", Obj::Dict(with_names(res, repl.get(&Owner::Form(r)))));
        }
        out.objects.push((nr, Obj::Stream(nd, deflate(&data))));
    }
    // The page's own streams.
    let mut replaced: HashMap<Ref, Ref> = HashMap::new();
    for (s, old) in c.streams.iter().enumerate() {
        let id = StreamId::Page(s);
        let (Some(e), Some(old)) = (edits.get(&id), old) else { continue };
        let bytes = rewrite_stream(&c.data[s], &id, &runs, e);
        let mut sd = Dict::default();
        sd.set(b"Filter", Obj::name("FlateDecode"));
        replaced.insert(*old, out.add(Obj::Stream(sd, deflate(&bytes))));
    }
    pw.replace_streams(&replaced);
    if let Some(names) = repl.get(&Owner::Page) {
        for (name, r) in names {
            match r {
                Some(r) => pw.add_xobject(name.clone(), *r),
                None => pw.remove_xobject(name.clone()),
            }
        }
    }
    Ok(())
}

/// Stream `data` without the glyphs and operators of `e`.
fn rewrite_stream(data: &[u8], id: &StreamId, runs: &HashMap<(StreamId, usize), &TextRun>, e: &StreamEdit) -> Vec<u8> {
    let ops = lex::ops(data);
    let mut changes: Vec<(usize, usize, Vec<u8>)> = Vec::new();
    let mut touched: BTreeSet<usize> = BTreeSet::new();
    for (&i, glyphs) in &e.glyphs {
        let Some(op) = ops.get(i) else { continue };
        touched.insert(i);
        // The glyphs as the space they took; failing that, the operator goes
        // (keeping the line move of ' and ").
        let with = runs.get(&(id.clone(), i)).and_then(|run| rewrite_op(op, run, glyphs)).unwrap_or_else(|| {
            match op.name.as_slice() {
                b"'" => "T*".into(),
                b"\"" => match (op.num(0), op.num(1)) {
                    (Some(w), Some(c)) => format!("{} Tw {} Tc T*", real(w), real(c)),
                    _ => "T*".into(),
                },
                _ => String::new(),
            }
        });
        changes.push((op.span.0, op.span.1, with.into_bytes()));
    }
    for &(a, b) in &e.cuts {
        if a < b && b <= ops.len() {
            changes.push((ops[a].span.0, ops[b - 1].span.1, Vec::new()));
            touched.extend(a..b);
        }
    }
    // Marked content around removed text no longer says what it was.
    let mut stack: Vec<usize> = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        match op.name.as_slice() {
            b"BDC" | b"BMC" => stack.push(i),
            b"EMC" => {
                let Some(start) = stack.pop() else { continue };
                let o = &ops[start];
                let tells = o.name == b"BDC"
                    && o.args.get(1).and_then(Obj::as_dict).is_some_and(|p| {
                        p.get(b"ActualText").is_some() || p.get(b"Alt").is_some() || p.get(b"E").is_some()
                    });
                if tells && touched.range(start..i).next().is_some() {
                    let tag = match o.args.first() {
                        Some(Obj::Name(n)) => String::from_utf8_lossy(n).into_owned(),
                        _ => "Span".into(),
                    };
                    let tag: String = tag.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
                    let tag = if tag.is_empty() { "Span".into() } else { tag };
                    changes.push((o.span.0, o.span.1, format!("/{tag} BMC").into_bytes()));
                }
            }
            _ => {}
        }
    }
    changes.sort_by_key(|c| (c.0, std::cmp::Reverse(c.1)));
    let mut bytes = Vec::with_capacity(data.len());
    let mut at = 0;
    for (a, b, with) in changes {
        if a < at || b > data.len() {
            // Inside something already taken out.
            continue;
        }
        bytes.extend_from_slice(&data[at..a]);
        bytes.push(b' ');
        bytes.extend_from_slice(&with);
        bytes.push(b' ');
        at = b;
    }
    bytes.extend_from_slice(&data[at..]);
    bytes
}

/// Colour components of an image's colour space.
pub(super) fn components<S: Source>(f: &PdfFile<S>, cs: Option<&Obj>) -> Option<usize> {
    let cs = f.resolve(cs?).ok()?;
    let name = match &cs {
        Obj::Name(n) => n.clone(),
        Obj::Array(a) => match a.first()? {
            Obj::Name(n) => n.clone(),
            _ => return None,
        },
        _ => return None,
    };
    Some(match name.as_slice() {
        b"DeviceGray" | b"G" | b"CalGray" | b"Indexed" | b"I" | b"Separation" => 1,
        b"DeviceRGB" | b"RGB" | b"CalRGB" | b"Lab" => 3,
        b"DeviceCMYK" | b"CMYK" => 4,
        b"ICCBased" => {
            let s = f.resolve(cs.as_array()?.get(1)?).ok()?;
            let Obj::Stream(d, _) = s else { return None };
            d.get(b"N")?.as_int()? as usize
        }
        b"DeviceN" => f.resolve(cs.as_array()?.get(1)?).ok()?.as_array()?.len(),
        _ => return None,
    })
}

/// Largest picture cut into, in samples.
const MAX_SAMPLES: usize = 400_000_000;

/// Image object `o` with its pixels under each (matrix, mark) set to zero,
/// as a new Flate stream; its soft mask likewise (written through `add`).
/// None when its data cannot be read.
fn blank_image<S: Source>(
    f: &PdfFile<S>,
    o: &Obj,
    places: &[(Matrix, [f32; 4])],
    add: &mut dyn FnMut(Obj) -> Ref,
) -> Option<Obj> {
    let Obj::Stream(d, raw) = o else { return None };
    let w = d.get(b"Width")?.as_int()?;
    let h = d.get(b"Height")?.as_int()?;
    if w <= 0 || h <= 0 || (w as usize).checked_mul(h as usize)? > MAX_SAMPLES {
        return None;
    }
    let (w, h) = (w as usize, h as usize);
    let mask = matches!(d.get(b"ImageMask"), Some(Obj::Bool(true)));
    let filters: Vec<Vec<u8>> = match d.get(b"Filter") {
        None => Vec::new(),
        Some(Obj::Name(n)) => vec![n.clone()],
        Some(Obj::Array(a)) => {
            a.iter().filter_map(|o| if let Obj::Name(n) = o { Some(n.clone()) } else { None }).collect()
        }
        Some(_) => return None,
    };
    let cs_comps = if mask { Some(1) } else { components(f, d.get(b"ColorSpace")) };
    let mut nd = d.clone();
    let (mut data, comps, bpc) = if filters.last().is_some_and(|l| l == b"DCTDecode" || l == b"DCT") {
        // JPEG (after any other filters): decoded to samples.
        let mut pre = d.clone();
        let mut inner = filters.clone();
        inner.pop();
        if inner.is_empty() {
            pre.remove(b"Filter");
        } else {
            pre.set(b"Filter", Obj::Array(inner.iter().map(|n| Obj::Name(n.clone())).collect()));
        }
        pre.remove(b"DecodeParms");
        let jpeg = decode(&pre, raw).ok()?;
        let (pixels, n) = jpeg_samples(&jpeg, w, h)?;
        if cs_comps != Some(n) {
            nd.set(b"ColorSpace", Obj::name(if n == 1 { "DeviceGray" } else { "DeviceRGB" }));
            nd.remove(b"Decode");
        }
        nd.set(b"BitsPerComponent", Obj::Int(8));
        (pixels, n, 8)
    } else {
        let comps = cs_comps?;
        let bpc = if mask { 1 } else { d.get(b"BitsPerComponent").and_then(Obj::as_int).unwrap_or(8) as usize };
        if !matches!(bpc, 1 | 2 | 4 | 8 | 16) {
            return None;
        }
        // Only filters edits reads (Flate and predictors).
        if filters.iter().any(|f| f != b"FlateDecode" && f != b"Fl") {
            return None;
        }
        (decode(d, raw).ok()?, comps, bpc)
    };
    let stride = (w * comps * bpc).div_ceil(8);
    data.resize(stride * h, 0);
    let regions = pixel_regions(places, w, h);
    for &(x0, y0, x1, y1) in &regions {
        for y in y0..y1 {
            clear_bits(&mut data[y * stride..(y + 1) * stride], x0 * comps * bpc, x1 * comps * bpc);
        }
    }
    for k in [&b"Filter"[..], b"DecodeParms", b"Length", b"DL", b"Metadata", b"Alternates", b"OPI", b"PieceInfo"] {
        nd.remove(k);
    }
    nd.set(b"Filter", Obj::name("FlateDecode"));
    if let Some(sm) = d.get(b"SMask") {
        match f.resolve(sm).ok().and_then(|s| blank_image(f, &s, places, add)) {
            Some(s) => nd.set(b"SMask", Obj::Ref(add(s))),
            None => nd.remove(b"SMask"),
        }
    }
    Some(Obj::Stream(nd, deflate(&data)))
}

/// The pixels (x0, y0, x1, y1; row 0 at the top) under each mark.
fn pixel_regions(places: &[(Matrix, [f32; 4])], w: usize, h: usize) -> Vec<(usize, usize, usize, usize)> {
    let mut out = Vec::new();
    for (m, r) in places {
        let Some(inv) = invert(m) else { continue };
        let pts =
            [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])].map(|(x, y)| apply(&inv, x as f64, y as f64));
        let (u0, u1) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.0), b.max(p.0)));
        let (v0, v1) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
        let px = |u: f64, n: usize| (u * n as f64).clamp(0.0, n as f64);
        let (x0, x1) = (px(u0, w).floor() as usize, px(u1, w).ceil() as usize);
        let (y0, y1) = (px(1.0 - v1, h).floor() as usize, px(1.0 - v0, h).ceil() as usize);
        if x0 < x1 && y0 < y1 {
            out.push((x0, y0, x1, y1));
        }
    }
    out
}

/// Sets bits `from..to` of `row` to zero.
fn clear_bits(row: &mut [u8], from: usize, to: usize) {
    let to = to.min(row.len() * 8);
    let mut b = from;
    while b < to {
        if b.is_multiple_of(8) && b + 8 <= to {
            let end = (to / 8).min(row.len());
            row[b / 8..end].fill(0);
            b = end * 8;
        } else {
            row[b / 8] &= !(0x80u8 >> (b % 8));
            b += 1;
        }
    }
}

/// A JPEG's samples (8 bits) and components (1 or 3), `w` × `h`.
pub(super) fn jpeg_samples(data: &[u8], w: usize, h: usize) -> Option<(Vec<u8>, usize)> {
    jpeg_samples_with(data, w, h, false)
}

/// `jpeg_samples`; `strict` refuses damaged data instead of filling it in.
pub(super) fn jpeg_samples_with(data: &[u8], w: usize, h: usize, strict: bool) -> Option<(Vec<u8>, usize)> {
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    let mut dec = zune_jpeg::JpegDecoder::new(data);
    dec.decode_headers().ok()?;
    let gray = matches!(dec.get_input_colorspace()?, ColorSpace::Luma | ColorSpace::LumaA);
    let out = if gray { ColorSpace::Luma } else { ColorSpace::RGB };
    let mut dec = zune_jpeg::JpegDecoder::new_with_options(
        data,
        DecoderOptions::default()
            .jpeg_set_out_colorspace(out)
            .set_max_width(1 << 16)
            .set_max_height(1 << 16)
            .set_strict_mode(strict),
    );
    let pixels = dec.decode().ok()?;
    let info = dec.info()?;
    let n = if gray { 1 } else { 3 };
    if info.width as usize != w || info.height as usize != h || pixels.len() < w * h * n {
        return None;
    }
    Some((pixels, n))
}

/// Takes out the form fields whose widgets are in `widgets`, every widget
/// of those fields on any page, and the form's XFA data. Returns the number
/// of fields.
fn remove_fields<S: Source>(
    f: &PdfFile<S>,
    pages: &[Ref],
    widgets: &HashSet<Ref>,
    page_dicts: &mut BTreeMap<u32, Dict>,
    out: &mut Out,
) -> Result<usize, EditError> {
    let dict = |r: Ref| f.get(r).ok().and_then(|o| o.as_dict().cloned());
    // The fields (with a name) the widgets belong to.
    let mut fields: HashSet<Ref> = HashSet::new();
    for &w in widgets {
        let Some(d) = dict(w) else { continue };
        let field = if d.get(b"T").is_some() { Some(w) } else { d.get(b"Parent").and_then(Obj::as_ref) };
        fields.insert(field.unwrap_or(w));
    }
    // Every widget of those fields.
    let mut all: HashSet<Ref> = widgets.clone();
    for &fr in &fields {
        all.insert(fr);
        if let Some(kids) = dict(fr).and_then(|d| d.get(b"Kids").and_then(|k| f.resolve(k).ok())) {
            all.extend(kids.as_array().unwrap_or_default().iter().filter_map(Obj::as_ref));
        }
    }
    for (i, &p) in pages.iter().enumerate() {
        let i = i as u32;
        let annots: Vec<Obj> = match page_dicts.get(&i) {
            Some(d) => d.get(b"Annots").and_then(Obj::as_array).map(<[Obj]>::to_vec).unwrap_or_default(),
            None => f.page_annots(i).map(|(_, _, a)| a).unwrap_or_default(),
        };
        if !annots.iter().any(|a| a.as_ref().is_some_and(|r| all.contains(&r))) {
            continue;
        }
        let keep: Vec<Obj> = annots.into_iter().filter(|a| !a.as_ref().is_some_and(|r| all.contains(&r))).collect();
        let d = match page_dicts.get_mut(&i) {
            Some(d) => d,
            None => page_dicts.entry(i).or_insert(page_dict(f, p)?),
        };
        d.set(b"Annots", Obj::Array(keep));
    }
    // Out of the field tree: parents lose them as kids (and go when they
    // have none left); top-level ones leave the form's list.
    let mut changed: HashMap<Ref, Dict> = HashMap::new();
    let mut top: HashSet<Ref> = HashSet::new();
    let mut work: Vec<Ref> = fields.iter().copied().collect();
    let mut seen = HashSet::new();
    while let Some(fr) = work.pop() {
        if !seen.insert(fr) {
            continue;
        }
        let parent = dict(fr).and_then(|d| d.get(b"Parent").and_then(Obj::as_ref));
        let Some(p) = parent else {
            top.insert(fr);
            continue;
        };
        let Some(pd) = changed.get(&p).cloned().or_else(|| dict(p)) else { continue };
        let kids: Vec<Obj> = pd
            .get(b"Kids")
            .and_then(|k| f.resolve(k).ok())
            .and_then(|k| k.as_array().map(<[Obj]>::to_vec))
            .unwrap_or_default();
        let left: Vec<Obj> = kids.into_iter().filter(|k| k.as_ref() != Some(fr)).collect();
        if left.is_empty() {
            changed.remove(&p);
            work.push(p);
        } else {
            let mut pd = pd;
            pd.set(b"Kids", Obj::Array(left));
            changed.insert(p, pd);
        }
    }
    for (r, d) in changed {
        if !seen.contains(&r) {
            out.objects.push((r, Obj::Dict(d)));
        }
    }
    // The form itself: its list, calculation order and XFA data.
    let root_ref = f.trailer.get(b"Root").and_then(Obj::as_ref);
    if let Some(root_ref) = root_ref
        && let Some(mut root) = dict(root_ref)
        && let Some(form_obj) = root.get(b"AcroForm").cloned()
    {
        let form_ref = form_obj.as_ref();
        if let Some(mut form) = f.resolve(&form_obj).ok().and_then(|o| o.as_dict().cloned()) {
            for key in [&b"Fields"[..], b"CO"] {
                if let Some(list) =
                    form.get(key).and_then(|o| f.resolve(o).ok()).and_then(|o| o.as_array().map(<[Obj]>::to_vec))
                {
                    let left: Vec<Obj> = list
                        .into_iter()
                        .filter(|o| !o.as_ref().is_some_and(|r| top.contains(&r) || seen.contains(&r)))
                        .collect();
                    form.set(key, Obj::Array(left));
                }
            }
            form.remove(b"XFA");
            match form_ref {
                Some(r) => out.objects.push((r, Obj::Dict(form))),
                None => {
                    root.set(b"AcroForm", Obj::Dict(form));
                    out.objects.push((root_ref, Obj::Dict(root)));
                }
            }
        }
    }
    Ok(fields.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::tests::{HELV, pdf_with};
    use crate::model::{Annot, Kind};
    use crate::pdf::FileSource;
    use crate::session::pages::tests::temp;

    fn mark(page: u32, rect: [f32; 4]) -> Annot {
        let mut a = Annot::new(page, Kind::Redact);
        a.rect = rect;
        a.color = [0.9, 0.1, 0.1];
        a
    }

    fn text_of(path: &Path) -> String {
        let f = PdfFile::open(FileSource::open(path).unwrap()).unwrap();
        page_content(&f, 0).unwrap().runs().map(|r| r.text()).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn text_and_paths_under_a_mark_are_gone() {
        // "Secret" at x 72..~110 and "Public" at 300; a square under the
        // mark and one beside it; the secret also as /ActualText.
        let src = b"BT /F1 12 Tf 72 700 Td (Secret) Tj 228 0 Td (Public) Tj ET \
            /Span << /ActualText (Secret) >> BDC BT /F1 12 Tf 72 650 Td (Secret) Tj ET EMC \
            80 600 10 10 re f 300 600 10 10 re f";
        let path = temp("redact.pdf", &pdf_with(src, HELV));
        let mut s = Session::open(&path).unwrap();
        s.add(mark(0, [70.0, 595.0, 120.0, 715.0])).unwrap();
        let out = path.with_file_name("redact-out.pdf");
        let r = s.apply_redactions(&out).unwrap();
        assert_eq!((r.marks, r.pages.len(), r.glyphs, r.paths), (1, 1, 12, 1), "{r:?}");
        let text = text_of(&out);
        assert!(!text.contains("Secret") && !text.contains('S'), "{text}");
        assert!(text.contains("Public"), "{text}");
        let bytes = std::fs::read(&out).unwrap();
        let f = PdfFile::open(FileSource::open(&out).unwrap()).unwrap();
        let c = page_content(&f, 0).unwrap();
        let all: Vec<u8> = c.data.concat();
        assert!(!all.windows(6).any(|w| w == b"Secret"), "no ActualText left");
        assert!(!bytes.windows(6).any(|w| w == b"Secret"), "nothing in the file");
        // Public stays where it was; the square beside the mark too.
        let public = c.runs().find(|r| r.text().contains("Public")).unwrap();
        assert_eq!(public.glyphs.iter().find(|g| g.text == "P").map(|g| (g.x, g.y)), Some((300.0, 700.0)));
        let paths: Vec<[f32; 4]> =
            c.elements.iter().filter_map(|e| if let Element::Path(p) = e { Some(p.bbox) } else { None }).collect();
        assert!(paths.iter().any(|b| b[0] == 300.0), "{paths:?}");
        assert!(!paths.iter().any(|b| b[0] == 80.0), "{paths:?}");
        // The mark is gone, the box drawn; the session is the saved file.
        assert!(s.list(0).is_empty());
        assert!(!s.status().dirty);
    }

    #[test]
    fn pictures_are_cut_into() {
        // A 4 × 4 gray picture over (100, 100)-(200, 200); the mark covers
        // its left half.
        let mut img = Vec::new();
        img.extend_from_slice(&[200u8; 16]);
        let pdf = {
            let objs = [
                "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /XObject << /Im1 5 0 R >> >> >>".to_string(),
                "<< /Length 31 >>\nstream\nq 100 0 0 100 100 100 cm /Im1 Do Q\nendstream".to_string(),
            ];
            let mut out = b"%PDF-1.7\n".to_vec();
            let mut offsets = Vec::new();
            for (i, o) in objs.iter().enumerate() {
                offsets.push(out.len());
                out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", i + 1, o).as_bytes());
            }
            offsets.push(out.len());
            out.extend_from_slice(b"5 0 obj\n<< /Type /XObject /Subtype /Image /Width 4 /Height 4 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 16 >>\nstream\n");
            out.extend_from_slice(&img);
            out.extend_from_slice(b"\nendstream\nendobj\n");
            let xref = out.len();
            out.extend_from_slice(b"xref\n0 6\n0000000000 65535 f \n");
            for o in offsets {
                out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
            }
            out.extend_from_slice(format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
            out
        };
        let path = temp("redact-image.pdf", &pdf);
        let mut s = Session::open(&path).unwrap();
        s.add(mark(0, [90.0, 90.0, 150.0, 210.0])).unwrap();
        let out = path.with_file_name("redact-image-out.pdf");
        let r = s.apply_redactions(&out).unwrap();
        assert_eq!(r.images, 1);
        let f = PdfFile::open(FileSource::open(&out).unwrap()).unwrap();
        let d = page_dict(&f, f.pages().unwrap()[0]).unwrap();
        let res = d.get(b"Resources").and_then(Obj::as_dict).unwrap();
        let x = f.resolve(res.get(b"XObject").unwrap()).unwrap();
        let im = f.resolve(x.as_dict().unwrap().get(b"Im1").unwrap()).unwrap();
        let Obj::Stream(sd, raw) = im else { panic!() };
        let px = decode(&sd, &raw).unwrap();
        for row in px.chunks(4) {
            assert_eq!(row, [0, 0, 200, 200]);
        }
    }

    #[test]
    fn widgets_take_their_field_with_them() {
        let src = temp("redact-form.pdf", &crate::forms::tests::form_pdf());
        let mut s = Session::open(&src).unwrap();
        let fields = crate::forms::read_fields(&s.base).unwrap();
        let n = fields.len();
        let first = fields.iter().find(|f| !f.widgets.is_empty()).unwrap().clone();
        let w = &first.widgets[0];
        s.add(mark(w.page, w.rect)).unwrap();
        let out = src.with_file_name("redact-form-out.pdf");
        let r = s.apply_redactions(&out).unwrap();
        assert!(r.fields >= 1, "{r:?}");
        let after = crate::forms::read_fields(&s.base).unwrap();
        assert!(after.iter().all(|f| f.name != first.name), "the field is gone");
        assert!(after.len() < n && !after.is_empty(), "the others stay");
    }

    #[test]
    fn apply_redactions_does_not_write_unredacted_copy_on_no_marks() {
        let src = b"BT /F1 12 Tf 72 700 Td (Secret) Tj ET";
        let path = temp("redact-nomarks.pdf", &pdf_with(src, HELV));
        let mut s = Session::open(&path).unwrap();
        s.set_document_language("en").unwrap();
        assert!(s.status().dirty);
        let out = path.with_file_name("redact-nomarks-out.pdf");
        assert!(!out.exists());
        assert!(s.apply_redactions(&out).is_err());
        assert!(!out.exists(), "unredacted file must never be created on failure");
        assert!(s.status().dirty, "session state stays intact on failure");
    }

    #[test]
    fn apply_redactions_preserves_existing_target_on_failure() {
        let src = b"BT /F1 12 Tf 72 700 Td (Secret) Tj ET";
        let path = temp("redact-sentinel.pdf", &pdf_with(src, HELV));
        let mut s = Session::open(&path).unwrap();
        s.set_document_language("en").unwrap();
        let existing = path.with_file_name("redact-existing.pdf");
        std::fs::write(&existing, b"sentinel").unwrap();
        assert!(s.apply_redactions(&existing).is_err());
        assert_eq!(std::fs::read(&existing).unwrap(), b"sentinel");
    }

    #[test]
    fn apply_redactions_with_dirty_session_redacts_unsaved_marks_and_edits() {
        let src = b"BT /F1 12 Tf 72 700 Td (Secret) Tj 228 0 Td (Public) Tj ET";
        let path = temp("redact-dirty.pdf", &pdf_with(src, HELV));
        let mut s = Session::open(&path).unwrap();
        s.set_document_language("en").unwrap();
        s.add(mark(0, [70.0, 690.0, 120.0, 715.0])).unwrap();
        let out = path.with_file_name("redact-dirty-out.pdf");
        let r = s.apply_redactions(&out).unwrap();
        assert_eq!(r.marks, 1);
        let bytes = std::fs::read(&out).unwrap();
        assert!(!bytes.windows(6).any(|w| w == b"Secret"));
        assert!(text_of(&out).contains("Public"));
        assert!(!s.status().dirty);
    }
}
