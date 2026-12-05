//! Content operators for text set in the file's own font.

use std::sync::Arc;

use super::breaks::{OwnLine, Piece};
use super::fonts::FontResolver;
use super::fonts::own::OwnFont;
use crate::session::ParaStyle;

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

/// A block of set text: layout, left, top, width, colour (as `edits_text::Blocks`).
pub(crate) type Block = (edits_text::Layout, f32, f32, f32, [f32; 3]);

/// A block's lines as set: in the file's own font, or in installed faces.
pub(crate) enum SetLines {
    Own(Vec<OwnLine>),
    Installed(edits_text::Layout),
}

/// A paragraph edit's lines, set as the page writer writes them.
pub(crate) struct SetBlock {
    pub(crate) lines: SetLines,
    /// Each line's text, in reading order.
    #[allow(dead_code)] // read by the live editor (M11 stage 3)
    pub(crate) texts: Vec<String>,
    pub(crate) baselines: Vec<f32>,
    /// Line k is left as the file has it.
    pub(crate) kept: Vec<bool>,
    /// The installed path's box: left and width.
    pub(crate) x: f32,
    pub(crate) width: f32,
    pub(crate) own: Option<Arc<OwnFont>>,
    #[allow(dead_code)] // read by the live editor (M11 stage 3)
    pub(crate) fonts: FontResolver,
}

/// Content for lines `only` of `set`: own-font operators, and blocks for
/// `edits_text::pdf_text_fonts` (installed lines and fallback pieces).
pub(crate) fn block_ops(set: &SetBlock, style: &ParaStyle, only: &[usize]) -> (String, Vec<Block>) {
    match (&set.own, &set.lines) {
        (Some(o), SetLines::Own(lines)) => {
            let chosen: Vec<(&OwnLine, f32)> = only.iter().map(|&k| (&lines[k], set.baselines[k])).collect();
            if chosen.is_empty() {
                return (String::new(), Vec::new());
            }
            own_ops(&chosen, o, style)
        }
        (None, SetLines::Installed(lay)) => {
            let mut blocks = Vec::new();
            for &k in only {
                let one = edits_text::Layout { lines: vec![lay.lines[k].clone()], ..lay.clone() };
                let top = set.baselines[k] + one.first_baseline();
                blocks.push((one, set.x, top, set.width, style.color));
            }
            (String::new(), blocks)
        }
        _ => (String::new(), Vec::new()),
    }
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

/// Content operators for lines set in the file's own font, each with its
/// baseline, and the pieces in other faces as one-line blocks (embedded as
/// subsets by `edits_text::pdf_text_fonts`).
pub(crate) fn own_ops(lines: &[(&OwnLine, f32)], own: &OwnFont, style: &ParaStyle) -> (String, Vec<Block>) {
    use std::fmt::Write;
    let [r, g, b] = style.color;
    let mut ops = format!("BT\n{} {} Tf\n{r} {g} {b} rg\n", pdf_name(&own.key), style.size);
    if (own.h_scale - 1.0).abs() > 1e-3 {
        let _ = writeln!(ops, "{} Tz", own.h_scale * 100.0);
    }
    let space = own.chars.get(&' ').map(|&c| own.font.code_bytes(c));
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02X}")).collect::<String>();
    let mut blocks = Vec::new();
    for (line, baseline) in lines {
        for (k, (x, word)) in line.words.iter().enumerate() {
            // A space after the word (the next word is placed by itself), so
            // other readers find the words when they read the text.
            let spaced = k + 1 < line.words.len() && space.is_some();
            for (j, (dx, piece)) in word.pieces.iter().enumerate() {
                match piece {
                    Piece::Own(codes) => {
                        // Runs of codes between kerns; a kern is a TJ number,
                        // in thousandths of the size, the other way round.
                        let mut parts = String::new();
                        let mut bytes: Vec<u8> = Vec::new();
                        for &(code, kern) in codes {
                            bytes.extend(own.font.code_bytes(code));
                            if kern.abs() > 1e-5 {
                                let _ = write!(parts, "<{}> {} ", hex(&bytes), -kern * 1000.0 / own.h_scale);
                                bytes.clear();
                            }
                        }
                        if spaced
                            && j + 1 == word.pieces.len()
                            && let Some(sp) = &space
                        {
                            bytes.extend(sp);
                        }
                        if !bytes.is_empty() {
                            let _ = write!(parts, "<{}>", hex(&bytes));
                        }
                        if !parts.is_empty() {
                            let x = x + dx;
                            let _ = writeln!(ops, "1 0 0 1 {x:.3} {baseline:.3} Tm [{}] TJ", parts.trim_end());
                        }
                    }
                    Piece::Face { font, size, glyphs, width, rtl } => {
                        let line = edits_text::Line {
                            glyphs: glyphs.clone(),
                            width: *width,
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
                        let top = baseline + layout.first_baseline();
                        blocks.push((layout, x + dx, top, *width, style.color));
                    }
                }
            }
            // A word that ends in another face: the space on its own.
            if spaced
                && !matches!(word.pieces.last(), Some((_, Piece::Own(_))))
                && let Some(sp) = &space
            {
                let _ = writeln!(ops, "1 0 0 1 {:.3} {baseline:.3} Tm [<{}>] TJ", x + word.width, hex(sp));
            }
        }
    }
    ops.push_str("ET\n");
    (ops, blocks)
}

#[cfg(test)]
mod tests {
    use super::{font_prefix, is_edit_font};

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
