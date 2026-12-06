//! The nearest installed font for a script, when neither the file's font
//! nor its family has a letter.

use edits_text::{FontId, Script};

use super::installed::{Class, arabic_family};

const LATIN: [&[&str]; 3] =
    [&["Times New Roman", "Cambria", "Georgia"], &["Arial", "Segoe UI", "Calibri"], &["Courier New", "Consolas"]];
const HEBREW: [&[&str]; 3] = [&["Times New Roman", "David"], &["Arial", "Segoe UI"], &["Courier New"]];
const INDIC: [&[&str]; 3] = [&["Nirmala UI", "Mangal", "Vrinda"], &["Nirmala UI"], &["Nirmala UI"]];
const THAI: [&[&str]; 3] = [&["Leelawadee UI", "Tahoma"], &["Leelawadee UI", "Tahoma"], &["Tahoma"]];
const CJK: &[&str] = &["Microsoft YaHei", "Yu Gothic", "Malgun Gothic", "SimSun"];
const OTHER: &[&str] = &["Segoe UI", "Arial"];

/// Installed fonts for symbols and pictographs (`is_symbol`), best first.
pub(crate) const SYMBOLS: &[&str] = &["Segoe UI Symbol", "Segoe UI Emoji", "Arial Unicode MS"];

/// `c` is a symbol or pictograph of the blocks text fonts rarely have:
/// arrows, mathematical and technical signs, shapes, dingbats, and emoji.
pub(crate) fn is_symbol(c: char) -> bool {
    matches!(c as u32, 0x2190..=0x2BFF | 0x1F000..=0x1FAFF)
}

/// The installed families to try for `script` in `class`, best first.
pub(crate) fn candidates(script: Script, class: Class) -> &'static [&'static str] {
    let by_class = |t: &[&'static [&'static str]; 3]| match class {
        Class::Serif => t[0],
        Class::Sans => t[1],
        Class::Mono => t[2],
    };
    match script {
        Script::Latin | Script::Greek | Script::Cyrillic => by_class(&LATIN),
        Script::Hebrew => by_class(&HEBREW),
        Script::Devanagari
        | Script::Bengali
        | Script::Gurmukhi
        | Script::Gujarati
        | Script::Oriya
        | Script::Tamil
        | Script::Telugu
        | Script::Kannada
        | Script::Malayalam
        | Script::Sinhala => by_class(&INDIC),
        Script::Thai => by_class(&THAI),
        Script::Han | Script::Hiragana | Script::Katakana | Script::Hangul => CJK,
        _ => OTHER,
    }
}

/// The installed font nearest for letters of `script`, with its family.
/// Arabic goes through `arabic_family`. Other scripts take the installed
/// candidates of the script and class: when `width` is above 0, the one
/// that sets `sample` at `size` nearest that width, else the first that
/// loads. None when no candidate is installed and embeddable.
pub(crate) fn nearest(script: Script, class: Class, sample: &str, size: f32, width: f32) -> Option<(FontId, String)> {
    let faces = crate::session::system_fonts();
    let load = |family: &str| -> Option<(FontId, String)> {
        let face = edits_text::system::pick(faces, family, false, false)?;
        let id = edits_text::load(&face.path, face.index).ok()?;
        Some((id, face.family.clone()))
    };
    if script == Script::Arabic {
        // The class stands in for the file's name: sans to the Kufi list,
        // the rest to Naskh.
        let hint = if class == Class::Serif { "" } else { "sans" };
        let (family, _) = arabic_family(hint, false, false, sample, size, width);
        return load(&family);
    }
    let sample = sample.trim();
    let mut best: Option<(f32, (FontId, String))> = None;
    for family in candidates(script, class) {
        let Some(found) = load(family) else { continue };
        if width <= 0.0 || sample.is_empty() {
            return Some(found);
        }
        let style = edits_text::Style {
            font: found.0,
            size: size.clamp(1.0, 400.0),
            line_height: 1.2,
            align: edits_text::Align::Start,
            rtl: None,
            indent: 0.0,
        };
        let lay = edits_text::layout_with(sample, &style, 1.0e6);
        let w: f32 = lay.lines.iter().map(|l| l.width).sum();
        let fit = if w <= 0.0 { f32::INFINITY } else { (width / w).ln().abs() };
        if best.as_ref().is_none_or(|(b, _)| fit < *b) {
            best = Some((fit, found));
        }
    }
    best.map(|(_, found)| found)
}
