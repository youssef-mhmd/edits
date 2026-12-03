//! Content operators for text set in the file's own font.

use super::breaks::OwnLine;
use super::fonts::own::OwnFont;
use crate::session::ParaStyle;

/// The resource-name prefix of fonts for edited text.
pub(crate) const FONT_RES: &str = "EditsE";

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

/// Content operators for lines set in the file's own font, each with its baseline.
pub(crate) fn own_ops(lines: &[(&OwnLine, f32)], own: &OwnFont, style: &ParaStyle) -> String {
    use std::fmt::Write;
    let [r, g, b] = style.color;
    let mut ops = format!("BT\n{} {} Tf\n{r} {g} {b} rg\n", pdf_name(&own.key), style.size);
    if (own.h_scale - 1.0).abs() > 1e-3 {
        let _ = writeln!(ops, "{} Tz", own.h_scale * 100.0);
    }
    let space = own.chars.get(&' ').map(|&c| own.font.code_bytes(c));
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02X}")).collect::<String>();
    for (line, baseline) in lines {
        for (k, (x, codes)) in line.words.iter().enumerate() {
            // Runs of codes between kerns; a kern is a TJ number, in
            // thousandths of the size, the other way round.
            let mut parts = String::new();
            let mut bytes: Vec<u8> = Vec::new();
            for &(code, kern) in codes {
                bytes.extend(own.font.code_bytes(code));
                if kern.abs() > 1e-5 {
                    let _ = write!(parts, "<{}> {} ", hex(&bytes), -kern * 1000.0 / own.h_scale);
                    bytes.clear();
                }
            }
            // A space after the word (the next word is placed by itself), so
            // other readers find the words when they read the text.
            if k + 1 < line.words.len()
                && let Some(sp) = &space
            {
                bytes.extend(sp);
            }
            if !bytes.is_empty() {
                let _ = write!(parts, "<{}>", hex(&bytes));
            }
            let _ = writeln!(ops, "1 0 0 1 {x:.3} {baseline:.3} Tm [{}] TJ", parts.trim_end());
        }
    }
    ops.push_str("ET\n");
    ops
}
