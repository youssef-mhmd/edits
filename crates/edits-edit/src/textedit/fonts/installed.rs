//! Installed families that stand in for a file's fonts.

use super::metric::{metric_families, squashed};
use super::{Context, Coverage, FaceRef, FontSource};

/// A font's broad look, read from its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    Serif,
    Sans,
    Mono,
}

/// Serif, sans or mono by the words of a PDF font name; sans when the name
/// says nothing.
pub(crate) fn class_of(pdf_name: &str) -> Class {
    let want = squashed(pdf_name);
    let mono = want.contains("mono") || want.contains("courier") || want.starts_with("cmtt");
    let serif =
        ["times", "roman", "serif", "cm", "lm", "georgia", "garamond", "minion", "book", "cambria", "nimbusrom"]
            .iter()
            .any(|k| want.starts_with(k) || want.contains("serif") && !want.contains("sans"));
    if mono {
        Class::Mono
    } else if serif {
        Class::Serif
    } else {
        Class::Sans
    }
}

/// The installed family a PDF font name names, when that family has no
/// Arabic letters (a symbol font, or a Latin one): such a font draws no
/// Arabic, so in a right-to-left paragraph it is still that family.
pub(crate) fn family_without_arabic(pdf_name: &str) -> Option<String> {
    let faces = crate::session::system_fonts();
    let squash = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    let want = squashed(pdf_name);
    let mut named = faces.iter().filter(|f| squash(&f.family) == want).peekable();
    named.peek()?;
    let mut family = None;
    for f in named {
        if f.arabic {
            return None;
        }
        family = Some(f.family.clone());
    }
    family
}

/// The installed family for a PDF font name ("TimesNewRomanPS-BoldMT",
/// "Calibri,Bold", "CMR10"), and whether it is the same family.
pub(crate) fn family_for(pdf_name: &str) -> (String, bool) {
    let faces = crate::session::system_fonts();
    let squash = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    let want = squashed(pdf_name);
    if let Some(f) = faces.iter().find(|f| squash(&f.family) == want) {
        return (f.family.clone(), true);
    }
    // A family with the same metrics, then serif or sans by the name.
    let installed = |family: &str| faces.iter().any(|f| f.family.eq_ignore_ascii_case(family));
    if let Some(a) = metric_families(pdf_name).iter().find(|a| installed(a)) {
        return (a.to_string(), true);
    }
    let fallback = match class_of(pdf_name) {
        Class::Mono => "Courier New",
        Class::Serif => "Times New Roman",
        Class::Sans => "Arial",
    };
    (fallback.to_string(), false)
}

/// An installed family as a source of the fallback chain: a letter is
/// covered when the face has a glyph for it.
pub(crate) struct FamilySource {
    pub(crate) id: edits_text::FontId,
    pub(crate) family: String,
}

impl FamilySource {
    /// The face of `family` nearest the style, when it is installed and
    /// may be embedded.
    pub(crate) fn new(family: &str, bold: bool, italic: bool) -> Option<FamilySource> {
        let face = edits_text::system::pick(crate::session::system_fonts(), family, bold, italic)?;
        let id = edits_text::load(&face.path, face.index).ok()?;
        Some(FamilySource { id, family: face.family.clone() })
    }

    /// The bundled IBM Plex Sans Arabic, the end of every chain. It has no
    /// italic, so it is set upright.
    pub(crate) fn plex(bold: bool) -> FamilySource {
        let id = if bold { edits_text::DEFAULT_BOLD } else { edits_text::DEFAULT_FONT };
        FamilySource { id, family: PLEX.into() }
    }
}

/// The bundled family's name, as the interface shows it.
pub(crate) const PLEX: &str = "IBM Plex Sans Arabic";

impl FontSource for FamilySource {
    fn covers(&self, ch: char, _ctx: &Context) -> Coverage {
        if edits_text::ignorable(ch) || edits_text::has(self.id, ch) { Coverage::Covered } else { Coverage::Missing }
    }

    fn face(&self) -> FaceRef {
        FaceRef::Face { id: self.id, family: self.family.clone() }
    }
}

/// Installed fonts that stand in for Arabic fonts of each style, by the
/// words their names carry. The first class whose words a name has wins;
/// Naskh (the common book style) is the default.
pub(crate) const ARABIC_CLASSES: &[(&[&str], &[&str])] = &[
    // Nastaliq (Urdu, Persian).
    (&["nastaliq", "nastaleeq", "jameel", "urdu"], &["Urdu Typesetting"]),
    // Calligraphic: Ruqaa, Diwani, Thuluth.
    (
        &["ruqaa", "ruqa", "diwani", "thuluth", "thulth", "reem", "aldhabi", "andalus", "mohanad"],
        &["Aldhabi", "Andalus", "Arabic Typesetting"],
    ),
    // Kufi and sans: geometric, even strokes.
    (
        &[
            "kufi",
            "sans",
            "cairo",
            "tajawal",
            "almarai",
            "dubai",
            "din",
            "frutiger",
            "helvetica",
            "tahoma",
            "segoe",
            "plex",
            "gess",
            "hacen",
            "droid",
            "harmattan",
            "changa",
            "mada",
            "messiri",
            "lalezar",
            "rubik",
            "arial",
            "transparent",
            "neue",
            "myriad",
            "univers",
            "calibri",
            "verdana",
            "janna",
            "bahij",
            "vazir",
            "sahel",
            "shabnam",
            "samim",
            "estedad",
            "iransans",
            "yekan",
            "bukra",
            "greta",
            "ibm",
        ],
        &["Segoe UI", "Tahoma", "Arial", "IBM Plex Sans Arabic"],
    ),
    // Naskh: the book style (Noto Naskh, Amiri, Lotus, Adobe Arabic...).
    (&[], &["Sakkal Majalla", "Simplified Arabic", "Traditional Arabic", "Arabic Typesetting", "Times New Roman"]),
];

/// The installed family to set an Arabic paragraph in, for a PDF font name,
/// and whether it is the same family. The same family if it is installed
/// with Arabic letters; else, of the installed Arabic fonts of the name's
/// style, the one that sets `sample` (a line of the paragraph, `width`
/// points wide in the file at `size`) closest to that width; else the
/// bundled IBM Plex Sans Arabic.
pub(crate) fn arabic_family(
    pdf_name: &str,
    bold: bool,
    italic: bool,
    sample: &str,
    size: f32,
    width: f32,
) -> (String, bool) {
    let sample = sample.trim();
    arabic_family_by(pdf_name, bold, italic, &|font| {
        if sample.is_empty() || width <= 0.0 {
            return 0.0;
        }
        let style = edits_text::Style {
            font,
            size: size.clamp(1.0, 400.0),
            line_height: 1.2,
            align: edits_text::Align::Start,
            rtl: Some(true),
            indent: 0.0,
        };
        // Unbounded (0): one line, measured once, never tried for breaks.
        let lay = edits_text::layout_with(sample, &style, 0.0);
        let w: f32 = lay.lines.iter().map(|l| l.width).sum();
        if w <= 0.0 { f32::INFINITY } else { (width / w).ln().abs() }
    })
}

/// As `arabic_family`, measured by the font's own words: `words` (each
/// drawn wholly in the font on the page) are `em` ems wide together, their
/// own advances without the gaps between them. A family read so does not
/// change when other words on a line change font.
pub(crate) fn arabic_family_words(
    pdf_name: &str,
    bold: bool,
    italic: bool,
    words: &[String],
    em: f32,
) -> (String, bool) {
    let joined = words.join(" ");
    arabic_family_by(pdf_name, bold, italic, &|font| words_fit(font, &joined, words.len(), em))
}

/// How far `font` sets `joined` (`count` words with single spaces between
/// them) from `em` ems without the spaces: 0 is exact. The words are set
/// as one unbounded line (max width 0), so shaping is linear in their length;
/// a bounded width tries every character for a break, shaping the line so
/// far again each time.
pub(crate) fn words_fit(font: edits_text::FontId, joined: &str, count: usize, em: f32) -> f32 {
    const SIZE: f32 = 100.0;
    if count == 0 || em <= 0.0 {
        return 0.0;
    }
    let style = edits_text::Style {
        font,
        size: SIZE,
        line_height: 1.2,
        align: edits_text::Align::Start,
        rtl: Some(true),
        indent: 0.0,
    };
    let lay = edits_text::layout_with(joined, &style, 0.0);
    let space = edits_text::shape_text(" ", false, SIZE, font).1;
    let w = (lay.lines.iter().map(|l| l.width).sum::<f32>() - space * (count - 1) as f32) / SIZE;
    if w <= 0.0 { f32::INFINITY } else { (em / w).ln().abs() }
}

/// The family for `pdf_name`: the same one installed, else of its style's
/// installed Arabic families the one `fit` (0 is exact) finds nearest.
fn arabic_family_by(
    pdf_name: &str,
    bold: bool,
    italic: bool,
    fit: &dyn Fn(edits_text::FontId) -> f32,
) -> (String, bool) {
    let faces = crate::session::system_fonts();
    let squash = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    // Without a subset tag ("ABCDEF+"), as edits names the faces it embeds.
    let mut want = squashed(pdf_name);
    for suffix in ["bold", "regular", "italic"] {
        if want.len() > suffix.len() + 2 && want.ends_with(suffix) {
            want.truncate(want.len() - suffix.len());
        }
    }
    if let Some(f) = faces.iter().find(|f| f.arabic && squash(&f.family) == want) {
        return (f.family.clone(), true);
    }
    // Arial's Arabic letters are Arabic Transparent's.
    if want == "arabictransparent" && faces.iter().any(|f| f.arabic && f.family == "Arial") {
        return ("Arial".into(), true);
    }
    let class = ARABIC_CLASSES
        .iter()
        .find(|(words, _)| words.is_empty() || words.iter().any(|w| want.contains(w)))
        .map_or(&[][..], |(_, fonts)| *fonts);
    // Of those installed, the one whose width for the sample is nearest.
    let mut best: Option<(f32, String)> = None;
    for family in class {
        let Some(face) = edits_text::system::pick(faces, family, bold, italic).filter(|f| f.arabic) else { continue };
        let Ok(font) = edits_text::load(&face.path, face.index) else { continue };
        let fit = fit(font);
        if best.as_ref().is_none_or(|(b, _)| fit < *b) {
            best = Some((fit, face.family.clone()));
        }
    }
    match best {
        Some((_, family)) => (family, false),
        None => ("IBM Plex Sans Arabic".into(), false),
    }
}
