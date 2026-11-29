//! Removes glyphs from a content stream without moving anything else.
//!
//! Each text-showing operator with glyphs to remove is written again as a
//! TJ array: kept glyphs as strings, removed ones as the number that moves
//! the text position by exactly their advance. The text position after the
//! operator is unchanged, so later text on the page stays where it was. All
//! other bytes of the stream are kept as they are.

use std::collections::{BTreeMap, BTreeSet};

use super::TextRun;
use super::lex::Op;
use crate::pdf::object::{Obj, real};

/// Rewrites `data` (a decoded content stream whose operators are `ops`)
/// without the glyphs in `remove`: for each operator index, the indexes of
/// its glyphs to remove. `runs` gives the text run each of those operators
/// drew. Operators whose glyphs cannot be removed exactly are kept as they
/// are and reported.
pub fn remove_glyphs(
    data: &[u8],
    ops: &[Op],
    runs: &BTreeMap<usize, &TextRun>,
    remove: &BTreeMap<usize, BTreeSet<usize>>,
) -> (Vec<u8>, Vec<usize>) {
    let mut out = Vec::with_capacity(data.len());
    let mut at = 0;
    let mut kept = Vec::new();
    for (&i, glyphs) in remove {
        let (Some(op), Some(run)) = (ops.get(i), runs.get(&i)) else {
            kept.push(i);
            continue;
        };
        let Some(text) = rewrite_op(op, run, glyphs) else {
            kept.push(i);
            continue;
        };
        if op.span.0 < at || op.span.1 > data.len() {
            kept.push(i);
            continue;
        }
        out.extend_from_slice(&data[at..op.span.0]);
        out.extend_from_slice(text.as_bytes());
        at = op.span.1;
    }
    out.extend_from_slice(&data[at..]);
    (out, kept)
}

/// The operator written again without the glyphs at `remove`.
pub(crate) fn rewrite_op(op: &Op, run: &TextRun, remove: &BTreeSet<usize>) -> Option<String> {
    let mut prefix = String::new();
    let parts: Vec<Obj> = match op.name.as_slice() {
        b"Tj" => vec![op.args.last()?.clone()],
        b"TJ" => op.args.last()?.as_array()?.to_vec(),
        b"'" => {
            prefix = "T* ".into();
            vec![op.args.last()?.clone()]
        }
        b"\"" => {
            // a w and a c come first: set them as " does, then go to the next line.
            prefix = format!("{} Tw {} Tc T* ", real(op.num(0)?), real(op.num(1)?));
            vec![op.args.last()?.clone()]
        }
        _ => return None,
    };
    let mut items: Vec<Item> = Vec::new();
    let mut g = 0;
    for part in &parts {
        match part {
            Obj::Str(s) => {
                for (code, len) in run.font.codes(s) {
                    let glyph = run.glyphs.get(g)?;
                    if glyph.code != code {
                        // The operator does not read as the model read it.
                        return None;
                    }
                    if remove.contains(&g) {
                        let n = run.state.advance_units(run, glyph)?;
                        push_number(&mut items, -n);
                    } else {
                        let bytes = &code.to_be_bytes()[4 - len..];
                        match items.last_mut() {
                            Some(Item::Str(b)) => b.extend_from_slice(bytes),
                            _ => items.push(Item::Str(bytes.to_vec())),
                        }
                    }
                    g += 1;
                }
            }
            Obj::Int(_) | Obj::Real(_) => push_number(&mut items, part.as_f32()? as f64),
            _ => {}
        }
    }
    if g != run.glyphs.len() {
        return None;
    }
    let mut s = prefix;
    s.push('[');
    for (k, item) in items.iter().enumerate() {
        if k > 0 {
            s.push(' ');
        }
        match item {
            Item::Str(b) => {
                s.push('<');
                for c in b {
                    s += &format!("{c:02X}");
                }
                s.push('>');
            }
            Item::Num(n) => s += &real(*n),
        }
    }
    s += "] TJ";
    Some(s)
}

/// The page's content streams without the glyphs in `remove`: the new bytes
/// of each stream that changed, by stream index. Fails (with the reason) if
/// a glyph is inside a form object or its operator cannot be rewritten.
pub fn rewrite_page(
    content: &super::PageContent,
    remove: &[super::layout::GlyphRef],
) -> Result<BTreeMap<usize, Vec<u8>>, String> {
    rewrite_page_with(content, remove, &[])
}

/// Operators of a page content stream to write as something else.
#[derive(Debug, Clone)]
pub struct Splice {
    /// The page's content stream.
    pub stream: usize,
    /// Operator indexes in it.
    pub ops: std::ops::Range<usize>,
    /// What to write instead; `{}` stands for the operators' own bytes.
    pub with: String,
}

/// As `rewrite_page`, and with `splices` written in place of their
/// operators. A splice may not overlap another or a text operator that
/// loses glyphs.
pub fn rewrite_page_with(
    content: &super::PageContent,
    remove: &[super::layout::GlyphRef],
    splices: &[Splice],
) -> Result<BTreeMap<usize, Vec<u8>>, String> {
    use super::{Element, StreamId};
    let mut per_stream: BTreeMap<usize, BTreeMap<usize, BTreeSet<usize>>> = BTreeMap::new();
    for g in remove {
        let Some(Element::Text(run)) = content.elements.get(g.el) else { return Err("not text".into()) };
        let StreamId::Page(s) = run.src.stream else { return Err("the text is inside a form object".into()) };
        per_stream.entry(s).or_default().entry(run.src.ops.start).or_default().insert(g.g);
    }
    let mut streams: BTreeSet<usize> = per_stream.keys().copied().collect();
    streams.extend(splices.iter().map(|s| s.stream));
    let mut out = BTreeMap::new();
    for s in streams {
        let data = content.data.get(s).ok_or("no such stream")?;
        let ops = super::lex::ops(data);
        // Byte spans to write again, each with its new bytes.
        let mut edits: Vec<(usize, usize, Vec<u8>)> = Vec::new();
        if let Some(remove) = per_stream.get(&s) {
            for (&i, glyphs) in remove {
                let run = content.elements.iter().find_map(|e| match e {
                    Element::Text(r) if r.src.stream == StreamId::Page(s) && r.src.ops.start == i => Some(r),
                    _ => None,
                });
                let (Some(op), Some(run)) = (ops.get(i), run) else {
                    return Err("a text operator could not be found".into());
                };
                let text = rewrite_op(op, run, glyphs).ok_or("a text operator could not be rewritten")?;
                edits.push((op.span.0, op.span.1, text.into_bytes()));
            }
        }
        for sp in splices.iter().filter(|sp| sp.stream == s) {
            let (Some(first), Some(last)) = (ops.get(sp.ops.start), sp.ops.end.checked_sub(1).and_then(|e| ops.get(e)))
            else {
                return Err("an object's operators could not be found".into());
            };
            let (a, b) = (first.span.0, last.span.1);
            if a > b || b > data.len() {
                return Err("an object's operators could not be found".into());
            }
            let mut with = Vec::new();
            match sp.with.split_once("{}") {
                Some((pre, post)) => {
                    with.extend_from_slice(pre.as_bytes());
                    with.extend_from_slice(&data[a..b]);
                    with.extend_from_slice(post.as_bytes());
                }
                None => with.extend_from_slice(sp.with.as_bytes()),
            }
            edits.push((a, b, with));
        }
        edits.sort_by_key(|e| e.0);
        let mut bytes = Vec::with_capacity(data.len());
        let mut at = 0;
        for (a, b, with) in edits {
            if a < at {
                return Err("two edits of the same operators".into());
            }
            bytes.extend_from_slice(&data[at..a]);
            // Kept apart from the operators around them.
            bytes.push(b' ');
            bytes.extend_from_slice(&with);
            bytes.push(b' ');
            at = b;
        }
        bytes.extend_from_slice(&data[at..]);
        out.insert(s, bytes);
    }
    Ok(out)
}

enum Item {
    Str(Vec<u8>),
    Num(f64),
}

fn push_number(items: &mut Vec<Item>, n: f64) {
    match items.last_mut() {
        Some(Item::Num(m)) => *m += n,
        _ => items.push(Item::Num(n)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::tests::{HELV, pdf_with};
    use crate::content::{Element, StreamId, lex, page_content};
    use crate::pdf::PdfFile;

    type Placed = Vec<(String, f32, f32)>;

    /// Removes glyphs (by operator and glyph index) from a one-stream page and
    /// returns the glyphs before and after: (text, x, y) of each.
    fn remove(src: &[u8], what: &[(usize, &[usize])]) -> (Placed, Placed, String) {
        let f = PdfFile::open(pdf_with(src, HELV)).unwrap();
        let c = page_content(&f, 0).unwrap();
        let ops = lex::ops(src);
        let runs: BTreeMap<usize, &TextRun> = c
            .elements
            .iter()
            .filter_map(|e| match e {
                Element::Text(r) if r.src.stream == StreamId::Page(0) => Some((r.src.ops.start, r)),
                _ => None,
            })
            .collect();
        let remove: BTreeMap<usize, BTreeSet<usize>> =
            what.iter().map(|(op, gs)| (*op, gs.iter().copied().collect())).collect();
        let (out, kept) = remove_glyphs(src, &ops, &runs, &remove);
        assert!(kept.is_empty(), "every operator rewritten");
        let glyphs = |c: &crate::content::PageContent| {
            c.runs().flat_map(|r| r.glyphs.iter().map(|g| (g.text.clone(), g.x, g.y))).collect::<Vec<_>>()
        };
        let before = glyphs(&c);
        let f2 = PdfFile::open(pdf_with(&out, HELV)).unwrap();
        let after = glyphs(&page_content(&f2, 0).unwrap());
        (before, after, String::from_utf8_lossy(&out).into_owned())
    }

    fn close(a: &[(String, f32, f32)], b: &[(String, f32, f32)]) {
        assert_eq!(a.len(), b.len(), "{a:?}\n{b:?}");
        for (x, y) in a.iter().zip(b) {
            assert_eq!(x.0, y.0);
            assert!((x.1 - y.1).abs() < 1e-3 && (x.2 - y.2).abs() < 1e-3, "{x:?} moved to {y:?}");
        }
    }

    #[test]
    fn removed_glyphs_leave_the_rest_in_place() {
        // "World" goes from the first Tj; the second Tj must not move.
        let src = b"BT /F1 10 Tf 72 700 Td (Hello World) Tj ( and more) Tj ET";
        let (before, after, out) = remove(src, &[(3, &[6, 7, 8, 9, 10])]);
        let expect: Vec<_> =
            before.iter().enumerate().filter(|(i, _)| !(6..=10).contains(i)).map(|(_, g)| g.clone()).collect();
        close(&expect, &after);
        assert!(out.contains("] TJ"), "{out}");
        assert!(out.ends_with("( and more) Tj ET"), "the rest of the stream is kept as it was: {out}");
    }

    #[test]
    fn spacing_tj_numbers_and_next_line_operators() {
        // Character and word spacing, scaling, TJ numbers, ' and ".
        let src = b"BT /F1 10 Tf 1.5 Tc 4 Tw 90 Tz 12 TL 72 700 Td [(A big) -250 (cat)] TJ (sat on) ' 2 0.5 (the mat) \" (end) Tj ET";
        let (before, after, _) = remove(src, &[(7, &[1, 2, 3, 4]), (8, &[0, 1, 2]), (9, &[3])]);
        let gone = [1, 2, 3, 4, 8, 9, 10, 17];
        let expect: Vec<_> =
            before.iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, g)| g.clone()).collect();
        close(&expect, &after);
    }

    #[test]
    fn two_byte_codes() {
        // A Type0 font: the model's codes are re-encoded as two bytes.
        let mut run_font = crate::content::Font::missing();
        run_font.kind = crate::content::FontKind::Type0;
        let codes = run_font.codes(&[0, 0x41, 0, 0x42]);
        assert_eq!(codes, vec![(0x41, 2), (0x42, 2)]);
        let b = &0x41u32.to_be_bytes()[4 - 2..];
        assert_eq!(b, &[0, 0x41]);
    }
}
