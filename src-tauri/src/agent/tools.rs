//! The tools agents can call: name, description, argument schema and where
//! each one runs.

use serde_json::{Value, json};

/// Where a tool runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// In the front end, through the same functions the ribbon uses.
    Front,
    /// In Rust, on the engine and sessions (heavy reads).
    Rust,
}

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: fn() -> Value,
    pub route: Route,
    /// Reports progress and has no timeout (OCR, compress, export).
    pub long: bool,
}

/// One argument: name, type, required, description. Types: `integer`,
/// `number`, `string`, `boolean`, `object`, `array<T>`, `enum:a|b|c`, `any`.
type Arg = (&'static str, &'static str, bool, &'static str);

/// The JSON schema of a tool's arguments.
pub fn schema(args: &[Arg]) -> Value {
    let mut props = serde_json::Map::new();
    let mut required = Vec::new();
    for &(name, ty, req, desc) in args {
        let mut p = type_schema(ty);
        p["description"] = Value::from(desc);
        props.insert(name.into(), p);
        if req {
            required.push(Value::from(name));
        }
    }
    json!({"type": "object", "properties": props, "required": required})
}

fn type_schema(ty: &str) -> Value {
    if let Some(inner) = ty.strip_prefix("array<").and_then(|t| t.strip_suffix('>')) {
        return json!({"type": "array", "items": type_schema(inner)});
    }
    if ty == "any" {
        return json!({});
    }
    if let Some(list) = ty.strip_prefix("enum:") {
        return json!({"type": "string", "enum": list.split('|').collect::<Vec<_>>()});
    }
    json!({ "type": ty })
}

const TAB: Arg = ("tab", "integer", true, "Tab id, from open or list_tabs.");
const PAGE: Arg = ("page", "integer", true, "Page number, from 1.");
const PAGES: Arg = ("pages", "array<integer>", true, "Page numbers, from 1.");
const AT: Arg =
    ("at", "integer", false, "Where they go: 1 before the first page, page count + 1 (default) after the last.");
const OVERWRITE: Arg = ("overwrite", "boolean", false, "Allow replacing existing files.");

macro_rules! tool {
    ($name:literal, $route:ident, $long:literal, $desc:literal, [$($arg:expr),* $(,)?]) => {
        Tool { name: $name, description: $desc, schema: || schema(&[$($arg),*]), route: Route::$route, long: $long }
    };
}

static CATALOG: &[Tool] = &[
    // Documents
    tool!(
        "list_tabs",
        Front,
        false,
        "Lists open tabs: id, path, pages, unsaved changes, undo/redo, which is shown.",
        []
    ),
    tool!(
        "open",
        Front,
        false,
        "Opens a PDF or .edoc in a new tab and shows it. Returns its tab id and page count.",
        [
            ("path", "string", true, "File path; relative paths are from the agent's folder."),
            ("password", "string", false, "Password for a protected file."),
        ]
    ),
    tool!(
        "new_document",
        Front,
        false,
        "Creates a new PDF of blank pages at path and opens it in a new tab.",
        [
            ("path", "string", true, "Where to save the new file."),
            ("size", "enum:a4|a5|a3|letter|legal", false, "Page size (default a4)."),
            ("landscape", "boolean", false, "Pages wider than tall."),
            ("pages", "integer", false, "Number of pages, 1 to 500 (default 1)."),
            ("margin_mm", "number", false, "Margins in millimetres (default 20)."),
            ("overwrite", "boolean", false, "Allow replacing an existing file."),
        ]
    ),
    tool!(
        "close",
        Front,
        false,
        "Closes a tab. Fails if it has unsaved changes unless discard is true.",
        [TAB, ("discard", "boolean", false, "Close even with unsaved changes, losing them."),]
    ),
    tool!(
        "save",
        Front,
        false,
        "Saves a tab to its own file, or to path (Save As).",
        [
            TAB,
            ("path", "string", false, "Save to this file instead."),
            ("overwrite", "boolean", false, "Allow replacing an existing file at path."),
        ]
    ),
    tool!("undo", Front, false, "Undoes the last change in a tab.", [TAB]),
    tool!("redo", Front, false, "Redoes the last undone change in a tab.", [TAB]),
    tool!("status", Front, false, "A tab's unsaved changes and undo/redo state.", [TAB]),
    tool!("activate_tab", Front, false, "Shows a tab in the window.", [TAB]),
    tool!(
        "go_to",
        Front,
        false,
        "Scrolls the window to a page (and a height on it, in points from the top).",
        [
            TAB,
            ("page", "integer", true, "Page number, from 1."),
            ("y", "number", false, "Points from the top of the page."),
        ]
    ),
    // Reading (in Rust)
    tool!(
        "info",
        Rust,
        false,
        "A document's pages (sizes in points), properties, protection and form field count.",
        [TAB]
    ),
    tool!(
        "page_text",
        Rust,
        false,
        "A page's text as lines in reading order, each with its box in points.",
        [TAB, PAGE]
    ),
    tool!(
        "search",
        Rust,
        false,
        "Finds text in a document (Arabic-aware). Matches with page and boxes in points.",
        [
            TAB,
            ("query", "string", true, "Text to find."),
            ("match_case", "boolean", false, "Upper and lower case must match."),
            ("whole_word", "boolean", false, "Whole words only."),
        ]
    ),
    tool!("outline", Rust, false, "The document's bookmarks, as a tree.", [TAB]),
    tool!("links", Rust, false, "Links on a page: id, box in points, and where each goes.", [TAB, PAGE]),
    tool!(
        "page_image",
        Rust,
        false,
        "A picture of a page as shown (PNG), to look at it. At most 2400 px a side.",
        [
            TAB,
            PAGE,
            ("width", "integer", false, "Width in pixels (default 1200)."),
            ("dpi", "number", false, "Or a resolution, in dots per inch."),
        ]
    ),
    tool!(
        "annotations",
        Rust,
        false,
        "Comments and markup: on one page, or the whole document. Ids are for annotation_update.",
        [TAB, ("page", "integer", false, "Only this page (from 1)."),]
    ),
    tool!("fields", Rust, false, "Form fields: name, kind, value, choices and boxes, in tab order.", [TAB]),
    tool!(
        "paragraphs",
        Rust,
        false,
        "A page's paragraphs: id, text, box, lines and style. Ids are for paragraph_set.",
        [TAB, PAGE]
    ),
    tool!(
        "objects",
        Rust,
        false,
        "A page's pictures, drawings and form objects: id, kind, box. Ids are for object_set.",
        [TAB, PAGE]
    ),
    tool!(
        "items",
        Rust,
        false,
        "A page's own items (text boxes, pictures, shapes, lines, tables) as items_set takes them.",
        [TAB, PAGE]
    ),
    tool!("fonts", Rust, false, "Installed font families text can be set in, and which have Arabic.", []),
    tool!("properties", Rust, false, "Title, author, subject, keywords and the other document properties.", [TAB]),
    tool!(
        "hidden_data",
        Rust,
        false,
        "Hidden data in the file as saved (metadata, scripts, attachments, and more).",
        [TAB]
    ),
    tool!("security", Rust, false, "How the document is protected now.", [TAB]),
    tool!("signatures", Rust, false, "How many signatures the reader has saved (for sign).", []),
    // Comment
    tool!(
        "annotate",
        Front,
        false,
        "Adds a comment or markup. Markup and notes can name text with match instead of boxes.",
        [
            TAB,
            PAGE,
            (
                "kind",
                "enum:highlight|underline|strikeout|squiggly|note|freetext|square|circle|line|ink|stamp",
                true,
                "What to add."
            ),
            ("match", "string", false, "Text on the page to mark (or to put the comment by)."),
            ("occurrence", "integer", false, "Which match, from 1 (default 1)."),
            ("all", "boolean", false, "Every match on the page."),
            ("rects", "array<array<number>>", false, "Markup boxes [x0, y0, x1, y1] in points, one per line."),
            ("rect", "array<number>", false, "The box [x0, y0, x1, y1] in points (note: its top left)."),
            ("line", "array<number>", false, "A line's ends [x1, y1, x2, y2] in points."),
            ("ink", "array<array<array<number>>>", false, "Freehand strokes: lists of [x, y] points."),
            ("color", "array<number>", false, "[r, g, b], each 0 to 1."),
            ("fill", "array<number>", false, "Fill [r, g, b] for shapes and text boxes."),
            ("opacity", "number", false, "0 to 1."),
            ("width", "number", false, "Line width in points."),
            ("arrow", "boolean", false, "An arrow head on a line."),
            ("contents", "string", false, "The note's or text box's text."),
            ("font_size", "number", false, "Text size in points."),
            ("label", "string", false, "A stamp's word (default APPROVED)."),
            ("image_path", "string", false, "A picture stamp: PNG or JPEG file."),
        ]
    ),
    tool!(
        "annotation_update",
        Front,
        false,
        "Moves, resizes or restyles a comment (ids from annotations).",
        [
            TAB,
            ("id", "integer", true, "Annotation id."),
            ("move", "array<number>", false, "Move by [dx, dy] points."),
            ("rect", "array<number>", false, "New box [x0, y0, x1, y1] in points."),
            ("color", "array<number>", false, "[r, g, b], each 0 to 1."),
            ("fill", "array<number>", false, "Fill [r, g, b]."),
            ("width", "number", false, "Line width in points."),
            ("opacity", "number", false, "0 to 1."),
            ("contents", "string", false, "New text."),
            ("font_size", "number", false, "Text size in points."),
        ]
    ),
    tool!(
        "annotation_remove",
        Front,
        false,
        "Deletes a comment (ids from annotations).",
        [TAB, ("id", "integer", true, "Annotation id.")]
    ),
    // Pages
    tool!(
        "pages_move",
        Front,
        false,
        "Moves pages to a new place.",
        [TAB, PAGES, ("before", "integer", true, "Put them before this page (page count + 1 for the end)."),]
    ),
    tool!(
        "pages_rotate",
        Front,
        false,
        "Turns pages clockwise (all pages when pages is left out).",
        [
            TAB,
            ("pages", "array<integer>", false, "Page numbers, from 1."),
            ("degrees", "integer", true, "90, 180, 270 or -90."),
        ]
    ),
    tool!("pages_delete", Front, false, "Deletes pages.", [TAB, PAGES]),
    tool!("pages_duplicate", Front, false, "Copies pages; each copy follows its page.", [TAB, PAGES]),
    tool!(
        "pages_insert_blank",
        Front,
        false,
        "Inserts blank pages (sized like the page beside them unless size is given).",
        [
            TAB,
            AT,
            ("count", "integer", false, "How many (default 1)."),
            ("size", "enum:a4|a5|a3|letter|legal", false, "Page size."),
            ("landscape", "boolean", false, "Wider than tall."),
        ]
    ),
    tool!(
        "pages_insert_pdf",
        Front,
        false,
        "Inserts pages from another PDF.",
        [
            TAB,
            AT,
            ("path", "string", true, "The PDF to take pages from."),
            ("pages", "array<integer>", false, "Its pages to take, from 1 (default all)."),
        ]
    ),
    tool!(
        "pages_insert_images",
        Front,
        false,
        "Inserts pictures (PNG, JPEG) as pages.",
        [TAB, AT, ("paths", "array<string>", true, "Picture files."),]
    ),
    tool!(
        "pages_crop",
        Front,
        false,
        "Crops pages to a box, or removes the crop (box null or remove true).",
        [
            TAB,
            ("pages", "array<integer>", false, "Page numbers, from 1 (default all)."),
            ("box", "array<number>", false, "What to keep: [x0, y0, x1, y1] in points."),
            ("remove", "boolean", false, "Remove the crop instead."),
        ]
    ),
    tool!(
        "header_footer",
        Front,
        false,
        "Adds page numbers, headers, footers or a watermark; {n} and {total} are filled in.",
        [
            TAB,
            ("pages", "array<integer>", false, "Page numbers, from 1 (default all)."),
            ("header", "array<string>", false, "[left, centre, right] text."),
            ("footer", "array<string>", false, "[left, centre, right] text, e.g. [\"\", \"{n} / {total}\", \"\"]."),
            ("watermark", "string", false, "Text across the page."),
            ("size", "number", false, "Text size in points (default 10)."),
            ("color", "array<number>", false, "[r, g, b], each 0 to 1."),
            ("margin", "number", false, "Distance from the page edge in points (default 24)."),
            ("offset", "integer", false, "Added to page numbers."),
            ("arabic_digits", "boolean", false, "Number pages with Arabic-Indic digits."),
            ("remove", "boolean", false, "Remove headers, footers and watermarks added by edits."),
        ]
    ),
    tool!(
        "pages_extract",
        Front,
        false,
        "Writes some pages to a new PDF.",
        [TAB, PAGES, ("path", "string", true, "The new file."), OVERWRITE,]
    ),
    tool!(
        "split",
        Front,
        false,
        "Splits a document into files in a folder, every n pages or by ranges.",
        [
            TAB,
            ("folder", "string", true, "Where the files go."),
            ("every", "integer", false, "Pages per file."),
            ("ranges", "array<array<integer>>", false, "Each file's page numbers, from 1."),
            OVERWRITE,
        ]
    ),
    tool!(
        "merge",
        Front,
        false,
        "Joins PDFs into one new file.",
        [("paths", "array<string>", true, "The PDFs, in order."), ("path", "string", true, "The new file."), OVERWRITE,]
    ),
    tool!(
        "images_to_pdf",
        Front,
        false,
        "Makes a PDF of pictures, one per page.",
        [
            ("paths", "array<string>", true, "PNG or JPEG files, in order."),
            ("path", "string", true, "The new file."),
            ("size", "enum:fit|a4|a5|a3|letter|legal", false, "Page size (fit: each page the shape of its picture)."),
            OVERWRITE,
        ]
    ),
    // Forms and signing
    tool!(
        "field_set",
        Front,
        false,
        "Fills in a form field (names from fields). Text, true/false for check boxes, a choice.",
        [
            TAB,
            ("field", "string", true, "The field's name."),
            ("value", "any", true, "Text; true or false; a radio state; a choice or list of choices."),
        ]
    ),
    tool!("flatten", Front, false, "Makes form fields and comments part of the pages (no longer editable).", [TAB]),
    tool!(
        "sign",
        Front,
        false,
        "Places a signature: a saved one (signatures) or a PNG.",
        [
            TAB,
            PAGE,
            ("rect", "array<number>", true, "Where: [x0, y0, x1, y1] in points."),
            ("signature", "integer", false, "Saved signature number, from 1 (default 1)."),
            ("png_path", "string", false, "Or a PNG file of the signature."),
        ]
    ),
];

pub fn catalog() -> &'static [Tool] {
    CATALOG
}

pub fn find(name: &str) -> Option<&'static Tool> {
    catalog().iter().find(|t| t.name == name)
}

/// Checks `args` against the tool's schema: required keys and the types of
/// top-level properties. Keys starting with `_` are the host's own.
pub fn check_args(tool: &Tool, args: &Value) -> Result<(), String> {
    let Some(obj) = args.as_object() else { return Err("arguments must be an object".into()) };
    let s = (tool.schema)();
    for r in s["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if obj.get(r).is_none_or(Value::is_null) {
            return Err(format!("missing argument `{r}`"));
        }
    }
    for (k, v) in obj {
        if k.starts_with('_') || v.is_null() {
            continue;
        }
        let Some(p) = s["properties"].get(k) else { continue };
        let ok = match p["type"].as_str().unwrap_or("") {
            "integer" => v.is_i64() || v.is_u64(),
            "number" => v.is_number(),
            "string" => v.is_string() && p["enum"].as_array().is_none_or(|e| e.contains(v)),
            "boolean" => v.is_boolean(),
            "array" => v.is_array(),
            "object" => v.is_object(),
            _ => true,
        };
        if !ok {
            let want = match p["enum"].as_array() {
                Some(e) => format!("one of {}", e.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")),
                None => format!(
                    "a{} {}",
                    if p["type"] == "integer" || p["type"] == "array" || p["type"] == "object" { "n" } else { "" },
                    p["type"].as_str().unwrap_or("value")
                ),
            };
            return Err(format!("argument `{k}` must be {want}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_unique_and_snake_case() {
        let mut seen = std::collections::HashSet::new();
        assert!(!catalog().is_empty());
        for t in catalog() {
            assert!(seen.insert(t.name), "duplicate {}", t.name);
            assert!(t.name.chars().all(|c| c.is_ascii_lowercase() || c == '_'), "{}", t.name);
        }
    }

    #[test]
    fn every_schema_is_an_object_with_properties() {
        for t in catalog() {
            let s = (t.schema)();
            assert_eq!(s["type"], "object", "{}", t.name);
            assert!(s["properties"].is_object(), "{}", t.name);
            for r in s["required"].as_array().into_iter().flatten() {
                assert!(s["properties"].get(r.as_str().unwrap()).is_some(), "{}: {r}", t.name);
            }
        }
    }

    #[test]
    fn every_description_under_200_chars() {
        for t in catalog() {
            assert!(!t.description.is_empty() && t.description.len() < 200, "{}", t.name);
        }
    }

    #[test]
    fn check_args_types() {
        let t = find("go_to").unwrap();
        assert!(check_args(t, &serde_json::json!({"tab": 1, "page": 2})).is_ok());
        assert!(check_args(t, &serde_json::json!({"tab": 1, "page": 2, "y": 10.5, "_cwd": "x"})).is_ok());
        assert!(check_args(t, &serde_json::json!({"tab": 1})).unwrap_err().contains("page"));
        assert!(check_args(t, &serde_json::json!({"tab": 1, "page": 2.5})).unwrap_err().contains("page"));
        assert!(check_args(t, &serde_json::json!({"tab": 1, "page": 2, "y": "x"})).unwrap_err().contains("y"));
        assert!(check_args(t, &serde_json::json!([1])).is_err());
    }
}
