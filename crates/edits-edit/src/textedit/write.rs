//! Content operators for text set in the file's own font.

use std::sync::Arc;

use super::breaks::{Looks, OwnGlyph, OwnLine, Piece};
use super::fonts::FontResolver;
use super::fonts::own::OwnFont;
use super::spans::{LookPaint, RunLook, Span};

/// The resource-name prefix of fonts for edited text.
pub(crate) const FONT_RES: &str = "EditsE";

/// A resource-name prefix for edited text's fonts that no name in `taken`
/// starts with: `EditsE`, else `Edits1E`, `Edits2E` and so on. A page
/// saved with edited text already has `EditsE` fonts, and a new edit must
/// not take their names.
pub(crate) fn font_prefix<'a>(taken: impl Iterator<Item = &'a [u8]> + Clone) -> String {
    let free = |p: &str| !taken.clone().any(|k| k.starts_with(p.as_bytes()));
    if free(FONT_RES) {
        return FONT_RES.to_string();
    }
    (1..).map(|n| format!("Edits{n}E")).find(|p| free(p)).unwrap_or_default()
}

/// `key` names a font edits wrote for edited text (a [`font_prefix`] name).
pub fn is_edit_font(key: &[u8]) -> bool {
    let Some(rest) = key.strip_prefix(b"Edits") else { return false };
    let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
    rest.get(digits) == Some(&b'E')
}

/// A block of set text: layout, left, top, width, and the operators that
/// set each look's paint (as `edits_text::Blocks`; it opens with look 0's).
pub(crate) type Block = (edits_text::Layout, f32, f32, f32, Vec<String>);

/// `blocks` as `edits_text::pdf_text_fonts` takes them.
pub(crate) fn block_refs(blocks: &[Block]) -> Vec<edits_text::BlockRef<'_>> {
    blocks.iter().map(|(l, x, t, w, p)| (l, *x, *t, *w, &p[..])).collect()
}

/// A piece of a page's edited text, in the order it is written: own-font
/// operators, or a block set in installed faces (a whole installed line, or
/// a fallback piece among own text) that [`write_text`] writes where it is.
pub(crate) enum Chunk {
    Ops(String),
    Piece(Block),
}

/// Each page's chunks as content: the blocks set as text objects (fonts
/// subset once for all pages, named from `prefix`) where they are among the
/// operators. With no block at all, no font is made.
pub(crate) fn write_text(pages: &[&[Chunk]], prefix: &str) -> (Vec<String>, Vec<(String, edits_text::PdfFont)>) {
    let ops_only = |p: &[Chunk]| -> String {
        p.iter()
            .map(|c| match c {
                Chunk::Ops(s) => s.as_str(),
                Chunk::Piece(_) => "",
            })
            .collect()
    };
    if !pages.iter().any(|p| p.iter().any(|c| matches!(c, Chunk::Piece(_)))) {
        return (pages.iter().map(|p| ops_only(p)).collect(), Vec::new());
    }
    let refs: Vec<Vec<edits_text::BlockRef>> = pages
        .iter()
        .map(|p| {
            p.iter()
                .filter_map(|c| match c {
                    Chunk::Piece((l, x, t, w, paints)) => Some((l, *x, *t, *w, &paints[..])),
                    Chunk::Ops(_) => None,
                })
                .collect()
        })
        .collect();
    let parts: Vec<&edits_text::Blocks> = refs.iter().map(Vec::as_slice).collect();
    let (each, fonts) = edits_text::pdf_text_blocks(&parts, prefix);
    let out = pages
        .iter()
        .zip(each)
        .map(|(p, blocks)| {
            let mut blocks = blocks.into_iter();
            let mut s = String::new();
            for c in p.iter() {
                match c {
                    Chunk::Ops(ops) => s.push_str(ops),
                    Chunk::Piece(_) => s.push_str(&blocks.next().unwrap_or_default()),
                }
            }
            s
        })
        .collect();
    (out, fonts)
}

/// The paints of a block in one RGB colour.
pub(crate) fn rgb(color: [f32; 3]) -> Vec<String> {
    vec![edits_text::paint(color)]
}

/// A block's lines as set: in the file's own font (`main`, the block's main
/// own font), or in installed faces.
pub(crate) enum SetLines {
    Own { main: Arc<OwnFont>, lines: Vec<OwnLine> },
    Installed(edits_text::Layout),
}

/// A paragraph edit's lines, set as the page writer writes them.
pub(crate) struct SetBlock {
    pub(crate) lines: SetLines,
    /// Each line's text, in reading order.
    #[allow(dead_code)] // read by the live editor (M11 stage 3)
    pub(crate) texts: Vec<String>,
    /// The edit's text, which line ranges and spans index.
    pub(crate) text: String,
    pub(crate) baselines: Vec<f32>,
    /// Line k is left as the file has it.
    pub(crate) kept: Vec<bool>,
    /// The installed path's box: left and width.
    pub(crate) x: f32,
    pub(crate) width: f32,
    /// The text's spans, and their looks each once: a `FontSpan::look`
    /// or a `Piece`'s look is an index into `looks`.
    pub(crate) spans: Vec<Span>,
    pub(crate) looks: Vec<RunLook>,
    /// Each look's fallback chain.
    pub(crate) fonts: Vec<FontResolver>,
    /// The paragraph reads right to left.
    pub(crate) rtl: bool,
}

impl SetBlock {
    /// The block is on the own path.
    #[cfg(test)]
    pub(crate) fn is_own(&self) -> bool {
        matches!(self.lines, SetLines::Own { .. })
    }

    fn set(&self) -> Looks<'_> {
        Looks { looks: &self.looks, fonts: &self.fonts[..self.looks.len()], rtl: self.rtl }
    }
}

/// Content for lines `only` of `set`: own-font operators with their
/// fallback pieces, or one block per installed line. `has_space` says which
/// /ColorSpace resources the page has.
pub(crate) fn block_ops(set: &SetBlock, only: &[usize], has_space: &dyn Fn(&str) -> bool) -> Vec<Chunk> {
    if only.is_empty() {
        return Vec::new();
    }
    let mut chunks = match &set.lines {
        SetLines::Own { main, lines } => {
            let chosen: Vec<(&OwnLine, f32)> = only.iter().map(|&k| (&lines[k], set.baselines[k])).collect();
            own_ops(&chosen, main, &set.set(), has_space)
        }
        SetLines::Installed(lay) => {
            let paints: Vec<String> = set.looks.iter().map(|l| paint_ops(l, has_space)).collect();
            only.iter()
                .map(|&k| {
                    let one = edits_text::Layout { lines: vec![lay.lines[k].clone()], ..lay.clone() };
                    let top = set.baselines[k] + one.first_baseline();
                    Chunk::Piece((one, set.x, top, set.width, paints.clone()))
                })
                .collect()
        }
    };
    let rules = underline_ops(set, only, has_space);
    if !rules.is_empty() {
        chunks.push(Chunk::Ops(rules));
    }
    chunks
}

/// The rules under the underlined pieces of lines `only` of `set`
/// (`caret::underlines`): each a filled rectangle in its look's paint, at
/// its look's size and its first face's underline (`FontResolver::underline`),
/// at least 0.3 pt thick. A raised or lowered piece keeps the line's rule:
/// its rise is left out. Empty when nothing is underlined.
pub(crate) fn underline_ops(set: &SetBlock, only: &[usize], has_space: &dyn Fn(&str) -> bool) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for &k in only {
        let Some(&base) = set.baselines.get(k) else { continue };
        for (l, x0, x1) in super::caret::underlines(set, k) {
            let (Some(look), Some(chain)) = (set.looks.get(l), set.fonts.get(l)) else { continue };
            let (pos, thick) = chain.underline();
            let t = (thick * look.size).max(0.3);
            let y = base + pos * look.size - t / 2.0;
            let _ = writeln!(
                out,
                "q {} {} {} {} {} re f Q",
                paint_ops(look, has_space),
                num(x0 as f64, 3),
                num(y as f64, 3),
                num((x1 - x0) as f64, 3),
                num(t as f64, 3)
            );
        }
    }
    out
}

/// A PDF name, with the characters names cannot hold written as #xx.
pub(crate) fn pdf_name(n: &[u8]) -> String {
    let mut s = String::from("/");
    for &b in n {
        if b.is_ascii_graphic() && !b"()<>[]{}/%#".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("#{b:02X}"));
        }
    }
    s
}

/// A number for content operators: `places` decimals, trimmed.
pub(crate) fn num(v: f64, places: usize) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let s = format!("{v:.places$}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() { "0".into() } else { s.into() }
}

/// The operators that set `look`'s fill: its paint as the file set it (g,
/// rg or k, or its colour space and operands when `has_space` says the page
/// has that /ColorSpace), else its colour as RGB.
pub(crate) fn paint_ops(look: &RunLook, has_space: &dyn Fn(&str) -> bool) -> String {
    match &look.paint {
        Some(p) => paint_of(p, look.color, has_space),
        None => edits_text::paint(look.color),
    }
}

/// The operators that set paint `p`; `color` as RGB when its space is not
/// one the page has or its operands do not fit it.
pub(crate) fn paint_of(p: &LookPaint, color: [f32; 3], has_space: &dyn Fn(&str) -> bool) -> String {
    let args = p.args.iter().map(|&v| num(v as f64, 4)).collect::<Vec<_>>().join(" ");
    let op = match (p.space.as_str(), p.args.len()) {
        ("DeviceGray", 1) => "g",
        ("DeviceRGB", 3) => "rg",
        ("DeviceCMYK", 4) => "k",
        ("DeviceGray" | "DeviceRGB" | "DeviceCMYK" | "Pattern" | "", _) => return edits_text::paint(color),
        (space, _) if has_space(space) => {
            return if args.is_empty() {
                format!("{} cs", pdf_name(space.as_bytes()))
            } else {
                format!("{} cs {args} scn", pdf_name(space.as_bytes()))
            };
        }
        _ => return edits_text::paint(color),
    };
    format!("{args} {op}")
}

/// What an own-font text object last set: font name, size, paint and
/// horizontal scale.
struct TextState {
    font: Vec<u8>,
    size: f32,
    paint: String,
    h_scale: f32,
}

impl TextState {
    /// The operators that go from `self` to `want` (all of them from none).
    fn to(&mut self, want: TextState, out: &mut String) {
        use std::fmt::Write;
        if self.font != want.font || self.size != want.size {
            let _ = writeln!(out, "{} {} Tf", pdf_name(&want.font), want.size);
        }
        if self.paint != want.paint {
            let _ = writeln!(out, "{}", want.paint);
        }
        if (self.h_scale - want.h_scale).abs() > 1e-3 {
            let _ = writeln!(out, "{} Tz", want.h_scale * 100.0);
        }
        *self = want;
    }
}

/// The fill operators own-font text writes for `look`: RGB as stage 3 wrote
/// it, or the file's paint.
fn own_paint(look: &RunLook, has_space: &dyn Fn(&str) -> bool) -> String {
    match &look.paint {
        Some(_) => paint_ops(look, has_space),
        None => {
            let [r, g, b] = look.color;
            format!("{r} {g} {b} rg")
        }
    }
}

/// Content operators for lines set in the file's own fonts, each with its
/// baseline, with the pieces in other faces as one-line blocks where they
/// are read (embedded as subsets by [`write_text`]). `own` is the block's main own
/// font. The text object opens in the look of its first piece in an own
/// font (else in `own` and look 0); each piece is set in its look (font,
/// size, paint, horizontal scale, rise), and operators are written only
/// where those change.
pub(crate) fn own_ops(
    lines: &[(&OwnLine, f32)],
    own: &OwnFont,
    set: &Looks,
    has_space: &dyn Fn(&str) -> bool,
) -> Vec<Chunk> {
    use std::fmt::Write;
    let look = |l: u16| &set.looks[(l as usize).min(set.looks.len() - 1)];
    let mut ops = String::from("BT\n");
    let mut state = TextState { font: Vec::new(), size: f32::NAN, paint: String::new(), h_scale: 1.0 };
    let first =
        lines.iter().flat_map(|(line, _)| line.words.iter()).flat_map(|(_, w)| w.pieces.iter()).find_map(|(_, p)| {
            match p {
                Piece::Own { look, .. } => set.own(*look).map(|o| (*look, o.as_ref())),
                _ => None,
            }
        });
    let (l0, o0) = first.unwrap_or((0, own));
    let opening = TextState {
        font: o0.key.clone(),
        size: look(l0).size,
        paint: own_paint(look(l0), has_space),
        h_scale: look(l0).h_scale,
    };
    state.to(opening, &mut ops);
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02X}")).collect::<String>();
    let mut chunks = Vec::new();
    for (line, baseline) in lines {
        // A line put in visual order places its spaces itself.
        let bidi = !line.spaces.is_empty();
        for (k, (x, word)) in line.words.iter().enumerate() {
            // A space after the word (the next word is placed by itself), so
            // other readers find the words when they read the text.
            let spaced = k + 1 < line.words.len() && !word.glued;
            // The space is in the look the text gives it; it ends the
            // word's last piece when that is in its look and own font and
            // the line runs left to right.
            let space_look = word.space.unwrap_or_else(|| word.pieces.last().map_or(0, |(_, p)| p.look()));
            let joined = !bidi
                && matches!(word.pieces.last(), Some((_, Piece::Own { look, actual: None, .. })) if *look == space_look);
            for (j, (dx, piece)) in word.pieces.iter().enumerate() {
                let l = piece.look();
                let rise = look(l).rise;
                match piece {
                    Piece::Own { glyphs, actual, .. } => {
                        let Some(o) = set.own(l) else { continue };
                        let space = o.chars.get(&' ').map(|&c| o.font.code_bytes(c));
                        let size = look(l).size;
                        // Glyph `b` is where `a`'s advance and kern leave the pen.
                        let follows = |a: &OwnGlyph, b: &OwnGlyph| {
                            (b.y - a.y).abs() < 1e-3
                                && (b.x - (a.x + set.advance(l, o, a.code) + a.kern * size)).abs() < 1e-3
                        };
                        // Runs of glyphs that follow on, each from its first
                        // glyph's place; within one, runs of codes between
                        // kerns: a kern is a TJ number, in thousandths of the
                        // size, the other way round.
                        let mut runs: Vec<(f32, f32, String)> = Vec::new();
                        let mut parts = String::new();
                        let mut bytes: Vec<u8> = Vec::new();
                        let mut from = glyphs.first().map_or((0.0, 0.0), |g| (g.x, g.y));
                        for (i, g) in glyphs.iter().enumerate() {
                            bytes.extend(o.font.code_bytes(g.code));
                            let next = glyphs.get(i + 1);
                            // PDFium gives /ActualText the box of the span's
                            // first text object: a word that says its text
                            // stays one TJ on its baseline, its glyphs (marks
                            // among them) placed by TJ numbers.
                            let gap = next
                                .filter(|n| actual.is_some() && (n.y - g.y).abs() < 1e-3 && !follows(g, n))
                                .map(|n| (n.x - (g.x + set.advance(l, o, g.code))) / size);
                            let on = gap.is_some() || next.is_some_and(|n| follows(g, n));
                            let kern = gap.unwrap_or(g.kern);
                            if on && kern.abs() > 1e-5 {
                                let _ = write!(parts, "<{}> {} ", hex(&bytes), -kern * 1000.0 / look(l).h_scale);
                                bytes.clear();
                            }
                            if let (Some(n), false) = (next, on) {
                                if !bytes.is_empty() {
                                    let _ = write!(parts, "<{}>", hex(&bytes));
                                    bytes.clear();
                                }
                                runs.push((from.0, from.1, std::mem::take(&mut parts)));
                                from = (n.x, n.y);
                            }
                        }
                        if spaced
                            && joined
                            && j + 1 == word.pieces.len()
                            && let Some(sp) = &space
                        {
                            bytes.extend(sp);
                        }
                        if !bytes.is_empty() {
                            let _ = write!(parts, "<{}>", hex(&bytes));
                        }
                        runs.push((from.0, from.1, parts));
                        runs.retain(|r| !r.2.is_empty());
                        if !runs.is_empty() {
                            let want = TextState {
                                font: o.key.clone(),
                                size,
                                paint: own_paint(look(l), has_space),
                                h_scale: look(l).h_scale,
                            };
                            state.to(want, &mut ops);
                            // Codes that would not read back as the text say it.
                            if let Some(t) = actual {
                                let units: String = t.encode_utf16().map(|u| format!("{u:04X}")).collect();
                                let _ = writeln!(ops, "/Span <</ActualText <FEFF{units}>>> BDC");
                            }
                            for (gx, gy, parts) in &runs {
                                let x = x + dx + gx;
                                let y = baseline + rise + gy;
                                let _ = writeln!(ops, "1 0 0 1 {x:.3} {y:.3} Tm [{}] TJ", parts.trim_end());
                            }
                            if actual.is_some() {
                                ops.push_str("EMC\n");
                            }
                        }
                    }
                    Piece::Face { font, size, glyphs, width, rtl, .. } => {
                        let line = edits_text::Line {
                            glyphs: glyphs.clone(),
                            width: *width,
                            range: 0..0,
                            rtl: *rtl,
                            first: true,
                            last: true,
                        };
                        let layout = edits_text::Layout {
                            lines: vec![line],
                            size: *size,
                            leading: *size,
                            width: *width,
                            font: *font,
                            align: edits_text::Align::Left,
                            indent: 0.0,
                        };
                        let top = baseline + rise + layout.first_baseline();
                        // The piece is written where it is read, as its own text
                        // object, and the own text takes up again after it with
                        // every setting written anew.
                        ops.push_str("ET\n");
                        chunks.push(Chunk::Ops(std::mem::replace(&mut ops, String::from("BT\n"))));
                        chunks.push(Chunk::Piece((layout, x + dx, top, *width, vec![paint_ops(look(l), has_space)])));
                        state = TextState { font: Vec::new(), size: f32::NAN, paint: String::new(), h_scale: 1.0 };
                    }
                }
            }
            // A word that ends in another face or look: the space on its
            // own, in its look's own font (else the block's).
            if spaced && !joined {
                let l = space_look;
                let o = set.own(l).map_or(own, |o| o.as_ref());
                // A line in visual order takes a space that moves the pen (`OwnFont::space`).
                let code = if bidi { o.space.or(o.chars.get(&' ').copied()) } else { o.chars.get(&' ').copied() };
                if let Some(sp) = code.map(|c| o.font.code_bytes(c)) {
                    let want = TextState {
                        font: o.key.clone(),
                        size: look(l).size,
                        paint: own_paint(look(l), has_space),
                        h_scale: look(l).h_scale,
                    };
                    state.to(want, &mut ops);
                    // In a line in visual order, in the middle of its gap.
                    let at = line.spaces.get(k).copied().flatten().filter(|_| bidi).map(|(gx, gw)| {
                        let w = code.map_or(0.0, |c| set.advance(l, o, c));
                        gx + ((gw - w) / 2.0).max(0.0)
                    });
                    let (x, y) = (at.unwrap_or(x + word.width), baseline + look(l).rise);
                    let _ = writeln!(ops, "1 0 0 1 {x:.3} {y:.3} Tm [<{}>] TJ", hex(&sp));
                }
            }
        }
    }
    // Tz outlives ET: the next text object on the page assumes 100.
    if (state.h_scale - 1.0).abs() > 1e-3 {
        ops.push_str("100 Tz\n");
    }
    ops.push_str("ET\n");
    chunks.push(Chunk::Ops(ops));
    chunks
}

#[cfg(test)]
mod tests {
    use super::{Block, Chunk, font_prefix, is_edit_font, write_text};

    fn block(text: &str, x: f32) -> Block {
        (edits_text::layout(text, 10.0, 0.0), x, 700.0, 100.0, vec![edits_text::paint([0.0; 3])])
    }

    fn ops(s: &str) -> Chunk {
        Chunk::Ops(s.to_string())
    }

    #[test]
    fn write_text_puts_each_block_where_it_is_read() {
        // Own operators only: written as they are, and no font is made.
        let own = [ops("BT\n/F1 10 Tf\n"), ops("ET\n")];
        let (pages, fonts) = write_text(&[&own], "EditsE");
        assert_eq!(pages, vec!["BT\n/F1 10 Tf\nET\n".to_string()]);
        assert!(fonts.is_empty());

        // Pieces at the start, in the middle and at the end of own text,
        // across two pages and an empty one: each block's text object where
        // its piece is, the fonts shared by every page.
        let one = [Chunk::Piece(block("a", 72.0)), ops("BT\nET\n"), Chunk::Piece(block("b", 90.0)), ops("BT\nET\n")];
        let two = [ops("BT\nET\n"), Chunk::Piece(block("c", 72.0))];
        let (pages, fonts) = write_text(&[&one, &[], &two], "EditsE");
        let blocks = [block("a", 72.0), block("b", 90.0)];
        let last = [block("c", 72.0)];
        let refs = [super::block_refs(&blocks), super::block_refs(&last)];
        let (each, want_fonts) = edits_text::pdf_text_blocks(&[&refs[0][..], &[], &refs[1][..]], "EditsE");
        assert_eq!(pages[0], format!("{}BT\nET\n{}BT\nET\n", each[0][0], each[0][1]));
        assert_eq!(pages[1], "");
        assert_eq!(pages[2], format!("BT\nET\n{}", each[2][0]));
        assert!(!pages.concat().contains('%'), "no marks are left in the content");
        assert_eq!(fonts.len(), want_fonts.len());
        assert!(fonts.iter().all(|(n, _)| n.starts_with("EditsE")));

        // No chunks: nothing.
        let (pages, fonts) = write_text(&[&[]], "EditsE");
        assert_eq!(pages, vec![String::new()]);
        assert!(fonts.is_empty());
    }

    #[test]
    fn font_names_skip_the_pages_own() {
        let none: [&[u8]; 1] = [b"F1"];
        assert_eq!(font_prefix(none.into_iter()), "EditsE");
        let one: [&[u8]; 3] = [b"F1", b"EditsE", b"EditsE_3"];
        assert_eq!(font_prefix(one.into_iter()), "Edits1E");
        let two: [&[u8]; 2] = [b"EditsE_3", b"Edits1E"];
        assert_eq!(font_prefix(two.into_iter()), "Edits2E");
        for k in ["EditsE", "EditsE_3", "Edits1E", "Edits12E_4"] {
            assert!(is_edit_font(k.as_bytes()), "{k}");
        }
        for k in ["F1", "EditsT", "EditsOcr", "EditsF0", "Edits1"] {
            assert!(!is_edit_font(k.as_bytes()), "{k}");
        }
    }
}
