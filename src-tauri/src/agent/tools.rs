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
    /// May be one of a `batch`'s edits (M14).
    pub batchable: bool,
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
const BREAK_SIGS: Arg =
    ("break_signatures", "boolean", false, "Allow rewriting a signed document, which breaks its existing signatures.");
const FULL: Arg = (
    "full",
    "boolean",
    false,
    "Every field, as edits 1.1 gave it. By default rarely needed fields, and fields that are null, false or empty, are left out.",
);

macro_rules! tool {
    ($name:literal, $route:ident, $long:literal, batchable, $desc:literal, [$($arg:expr),* $(,)?]) => {
        tool!(@ $name, $route, $long, true, $desc, [$($arg),*])
    };
    ($name:literal, $route:ident, $long:literal, $desc:literal, [$($arg:expr),* $(,)?]) => {
        tool!(@ $name, $route, $long, false, $desc, [$($arg),*])
    };
    (@ $name:literal, $route:ident, $long:literal, $b:literal, $desc:literal, [$($arg:expr),*]) => {
        Tool { name: $name, description: $desc, schema: || schema(&[$($arg),*]), route: Route::$route, long: $long, batchable: $b }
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
        "Opens a PDF, Word document (.docx: docx true), .edoc or picture in a new tab: tab id, page count, page sizes (points). silent: read only, no tab. Dynamic XFA forms open converted (converted true).",
        [
            (
                "path",
                "string",
                true,
                "File path; relative paths are from the agent's folder. A PNG or JPEG is first made a one-page PDF beside it with the same name (answered as made)."
            ),
            ("pdf_path", "string", false, "Pictures: where the PDF goes instead."),
            ("overwrite", "boolean", false, "Pictures: allow replacing an existing PDF."),
            ("password", "string", false, "Password for a protected file."),
            (
                "silent",
                "boolean",
                false,
                "Open without a tab, for reading tools only (page_text, page_image, search, info and the other lists). Use it to read files the reader did not ask to see."
            ),
        ]
    ),
    tool!(
        "new_document",
        Front,
        true,
        "Creates a new PDF of blank pages at path and opens it in a new tab; answers as open does.",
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
        true,
        "Saves a tab to its own file, to path (Save As: the tab moves), or a copy to path. Word tabs save .docx, or their pages as a PDF to a .pdf path. A converted XFA form needs path.",
        [
            TAB,
            ("path", "string", false, "Save to this file instead."),
            (
                "copy",
                "boolean",
                false,
                "With path: write a copy there; the tab stays on its own file and its changes stay unsaved."
            ),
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
        "Text as lines in reading order, each with its box in points: one page, or many (pages) in one call.",
        [
            TAB,
            ("page", "integer", false, "Page number, from 1 (or give pages; pages wins when both are given)."),
            (
                "pages",
                "string",
                false,
                "Pages to read, e.g. \"1-14\", \"3,5,7-9\" or \"all\"; used instead of page when both are given. Answers {pages: [{page, lines}]}, stopping before 80 KB: then `remaining` lists the pages left out, to ask for next."
            ),
        ]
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
    tool!("links", Rust, false, "Links on a page: id, box in points, and where each goes.", [TAB, PAGE, FULL]),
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
        [TAB, ("page", "integer", false, "Only this page (from 1)."), FULL]
    ),
    tool!("fields", Rust, false, "Form fields: name, kind, value, choices and boxes, in tab order.", [TAB, FULL]),
    tool!(
        "paragraphs",
        Rust,
        false,
        "A page's paragraphs: id, text, box, lines, style, and spans (looks of parts of the text, UTF-16 ranges) when it has several. Ids are for paragraph_set.",
        [TAB, PAGE, ("find", "string", false, "Only paragraphs with this text (case and spaces aside)."), FULL]
    ),
    tool!(
        "objects",
        Rust,
        false,
        "A page's pictures, drawings and form objects: id, kind, box. Ids are for object_set.",
        [TAB, PAGE, FULL]
    ),
    tool!(
        "items",
        Rust,
        false,
        "A page's own items (text boxes, pictures, shapes, lines, tables) as items_set takes them.",
        [TAB, PAGE]
    ),
    tool!("fonts", Rust, false, "Installed font families text can be set in, and which have Arabic.", []),
    tool!(
        "compare",
        Rust,
        true,
        "Compares two open documents word by word (Arabic-aware): what was inserted, deleted or replaced from old to new, with pages and boxes in points.",
        [
            ("old", "integer", true, "The older version: a tab id, or a document opened with silent: true."),
            ("new", "integer", true, "The newer version: a tab id, or a document opened with silent: true."),
        ]
    ),
    tool!("properties", Rust, false, "Title, author, subject, keywords and the other document properties.", [TAB]),
    tool!(
        "hidden_data",
        Rust,
        false,
        "Hidden data in the file as saved (metadata, scripts, attachments, and more).",
        [TAB]
    ),
    tool!("security", Rust, false, "How the document is protected now.", [TAB]),
    tool!(
        "signatures_check",
        Rust,
        false,
        "Lists every certificate signature field in the document (including unsaved edits): who signed, when, whether each is valid, intact and covers the whole file, and any changes made after signing.",
        [TAB]
    ),
    tool!(
        "pdfa_check",
        Rust,
        false,
        "Checks the document against PDF/A-2b or PDF/A-3b (ISO 19005) and lists what fails, with clauses and pages.",
        [TAB, ("level", "enum:PDF/A-2b|PDF/A-3b", false, "Conformance level to check (default PDF/A-2b)."),]
    ),
    tool!(
        "accessibility_check",
        Rust,
        false,
        "Runs Acrobat's 32 accessibility rules in seven categories (passed, failed, manual, skipped), with pages and findings; optionally includes the HTML report.",
        [TAB, ("html", "boolean", false, "Include the self-contained HTML accessibility report in the answer.")]
    ),
    tool!(
        "redaction_audit",
        Rust,
        false,
        "Audits the document for faux redactions (opaque covers over extractable text) and unapplied redaction marks, listing pages, boxes in points and covered text.",
        [TAB]
    ),
    tool!("signatures", Rust, false, "How many signatures the reader has saved (for sign and sign_certificate).", []),
    // Comment
    tool!(
        "annotate",
        Front,
        false,
        batchable,
        "Adds a comment or markup. Markup and notes can name text with match instead of boxes. A freetext box takes its text's height and answers with layout, as item_add.",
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
            (
                "each",
                "boolean",
                false,
                "With rects: one annotation per box, each removable alone (default: one annotation for all, as for one passage over several lines)."
            ),
            ("rect", "array<number>", false, "The box [x0, y0, x1, y1] in points (note: its top left)."),
            ("line", "array<number>", false, "A line's ends [x1, y1, x2, y2] in points."),
            ("ink", "array<array<array<number>>>", false, "Freehand strokes: lists of [x, y] points."),
            ("color", "array<number>", false, "[r, g, b], each 0 to 1."),
            ("fill", "array<number>", false, "Fill [r, g, b] for shapes and text boxes."),
            ("opacity", "number", false, "0 to 1."),
            ("width", "number", false, "Line width in points."),
            ("arrow", "boolean", false, "An arrow head on a line."),
            (
                "contents",
                "string",
                false,
                "The note's or text box's text. Taken literally: no HTML entities or markup (write & not &amp;)."
            ),
            ("font_size", "number", false, "Text size in points."),
            ("label", "string", false, "A stamp's word (default APPROVED)."),
            (
                "fit",
                "enum:grow|shrink",
                false,
                "freetext: grow (the box grows; reported as grew, not overflow) or shrink (smaller text, down to 6 pt, to fit the box's height)."
            ),
            ("image_path", "string", false, "A picture stamp: PNG or JPEG file."),
            (
                "center",
                "enum:page|margins",
                false,
                "freetext, square, circle, stamp: centre the box across the page or between the margins (the document's own, else 72 pt each side)."
            ),
        ]
    ),
    tool!(
        "annotation_update",
        Front,
        false,
        batchable,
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
            ("contents", "string", false, "New text. Taken literally: no HTML entities or markup (write & not &amp;)."),
            ("font_size", "number", false, "Text size in points."),
            (
                "center",
                "enum:page|margins",
                false,
                "Centre it across the page, or between the margins (the document's own, else 72 pt each side); moves it sideways only."
            ),
        ]
    ),
    tool!(
        "annotation_remove",
        Front,
        false,
        batchable,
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
        true,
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
        true,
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
        true,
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
        Rust,
        true,
        "Writes some pages to a new PDF.",
        [TAB, PAGES, ("path", "string", true, "The new file."), OVERWRITE,]
    ),
    tool!(
        "split",
        Rust,
        true,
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
        Rust,
        true,
        "Joins PDFs into one new file.",
        [("paths", "array<string>", true, "The PDFs, in order."), ("path", "string", true, "The new file."), OVERWRITE,]
    ),
    tool!(
        "images_to_pdf",
        Rust,
        true,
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
        batchable,
        "Fills in a form field (names from fields); the form's scripts run. Text, true/false for check boxes, a choice.",
        [
            TAB,
            ("field", "string", true, "The field's name."),
            (
                "value",
                "any",
                true,
                "Text (taken literally); true or false; a radio state; a choice or list of choices."
            ),
        ]
    ),
    tool!(
        "field_button",
        Front,
        false,
        batchable,
        "Presses a form's push button (kind button in fields), running its script.",
        [TAB, ("field", "string", true, "The button's name.")]
    ),
    tool!("flatten", Front, true, "Makes form fields and comments part of the pages (no longer editable).", [TAB]),
    tool!(
        "sign",
        Front,
        false,
        batchable,
        "Places a signature: a saved one (signatures) or a PNG.",
        [
            TAB,
            PAGE,
            ("rect", "array<number>", true, "Where: [x0, y0, x1, y1] in points."),
            ("signature", "integer", false, "Saved signature number, from 1 (default 1)."),
            ("png_path", "string", false, "Or a PNG file of the signature."),
        ]
    ),
    // Edit content
    tool!(
        "paragraph_set",
        Front,
        false,
        batchable,
        "Rewrites, restyles, moves or deletes a paragraph (id from paragraphs, or find by text). One undo step. Answers with layout, as item_add, and runs_over: boxes of other content its lines cover.",
        [
            TAB,
            PAGE,
            ("id", "string", false, "Paragraph id (ids change when the file is saved: find does not)."),
            (
                "find",
                "string",
                false,
                "Or the paragraph's text, or a part only it has (case and spaces aside); answers with its id."
            ),
            ("occurrence", "integer", false, "With find: which of the paragraphs that have it, from 1."),
            (
                "text",
                "string",
                false,
                "The new text (lines wrap by themselves). layout.overflow: how far it now runs below or wider than before. Taken literally: no HTML entities or markup (write & not &amp;)."
            ),
            (
                "move",
                "array<number>",
                false,
                "Move the whole paragraph by [dx, dy] points (x right, y down); its lines and line breaks stay as they are."
            ),
            (
                "center",
                "enum:page|margins",
                false,
                "Centre its lines across the page, or between the margins (the document's own, else 72 pt each side); sets align center unless align is given."
            ),
            ("delete", "boolean", false, "Delete the paragraph's text (the same as text \"\"); undo brings it back."),
            ("family", "string", false, "Font family (see fonts)."),
            ("bold", "boolean", false, "Bold."),
            ("italic", "boolean", false, "Italic."),
            ("underline", "boolean", false, "Underlined (a rule under the text, in its colour)."),
            ("size", "number", false, "Font size in points."),
            ("color", "array<number>", false, "[r, g, b], each 0 to 1."),
            ("align", "enum:left|center|right|justify|start", false, "Alignment."),
            ("script", "enum:super|sub|none", false, "Superscript, subscript or neither."),
            (
                "start",
                "integer",
                false,
                "With end: style only this range (UTF-16 offsets into the new text; alignment is the paragraph's)."
            ),
            ("end", "integer", false, "End of the range (exclusive)."),
        ]
    ),
    tool!(
        "paragraph_split",
        Front,
        false,
        "Starts a new paragraph at a line (line keys from paragraphs).",
        [TAB, PAGE, ("line", "string", true, "The key of the line that starts the new paragraph."),]
    ),
    tool!(
        "paragraph_join",
        Front,
        false,
        "Joins a paragraph to the one above it.",
        [
            TAB,
            PAGE,
            ("upper", "string", true, "Id of the paragraph above."),
            ("lower", "string", true, "Id of the paragraph to join to it."),
        ]
    ),
    tool!(
        "scan_set",
        Front,
        false,
        batchable,
        "Corrects a recognised line on a scanned page (paragraphs with scan true).",
        [
            TAB,
            PAGE,
            ("id", "string", true, "Paragraph id."),
            (
                "text",
                "string",
                true,
                "The right text. Taken literally: no HTML entities or markup (write & not &amp;)."
            ),
        ]
    ),
    tool!(
        "object_set",
        Front,
        false,
        batchable,
        "Moves or resizes a picture, drawing or form object (give rect, its new box), replaces a picture, or deletes one (ids from objects). Nothing else on the page changes.",
        [
            TAB,
            PAGE,
            ("id", "string", true, "Object id."),
            ("rect", "array<number>", false, "New box [x0, y0, x1, y1] in points."),
            ("replace_path", "string", false, "A PNG or JPEG to put in its place."),
            ("delete", "boolean", false, "Delete it."),
        ]
    ),
    tool!(
        "link_set",
        Front,
        false,
        batchable,
        "Adds a link (no id), or changes or deletes one (ids from links).",
        [
            TAB,
            PAGE,
            ("id", "string", false, "Link id; leave out to add a link."),
            ("rect", "array<number>", false, "Its box [x0, y0, x1, y1] in points."),
            ("uri", "string", false, "A web address."),
            ("dest_page", "integer", false, "Or a page of this document, from 1."),
            ("dest_y", "number", false, "Points from the top of that page."),
            ("delete", "boolean", false, "Delete it."),
        ]
    ),
    tool!(
        "bookmark_edit",
        Front,
        false,
        batchable,
        "Adds, renames, retargets, deletes or moves a bookmark. Paths are positions from 1.",
        [
            TAB,
            ("op", "enum:add|rename|retarget|delete|move", true, "What to do."),
            ("path", "array<integer>", false, "The bookmark, e.g. [2, 1] (second top-level, its first child)."),
            ("at", "array<integer>", false, "add: where the new one goes."),
            ("to", "array<integer>", false, "move: where it goes."),
            ("title", "string", false, "add, rename: the title."),
            ("page", "integer", false, "add, retarget: the page, from 1."),
            ("y", "number", false, "add, retarget: points from the top of the page."),
        ]
    ),
    tool!(
        "item_add",
        Front,
        false,
        batchable,
        "Adds a text box, picture, rectangle, ellipse, line, arrow or table. Answers with layout: the box drawn (text grows it), lines, wrapped, wrapped_cells, overflow past rect.",
        [
            TAB,
            PAGE,
            ("type", "enum:text|image|rect|ellipse|line|arrow|table", true, "What to add."),
            ("rect", "array<number>", true, "Its box [x0, y0, x1, y1] in points (a line goes corner to corner)."),
            (
                "text",
                "string",
                false,
                "text: the text; \\n starts a new line. Taken literally: no HTML entities or markup (write & not &amp;)."
            ),
            ("style", "object", false, "text, table: {font, bold, italic, size, color, align, rtl, line_height}."),
            ("path", "string", false, "image: a PNG or JPEG file."),
            ("cells", "array<array<string>>", false, "table: rows of cells, taken literally."),
            ("widths", "array<number>", false, "table: column widths in points."),
            ("heights", "array<number>", false, "table: row heights in points."),
            ("header", "boolean", false, "table: shade the first row (default true)."),
            ("color", "array<number>", false, "Line or outline colour [r, g, b]."),
            ("fill", "array<number>", false, "Fill [r, g, b]."),
            ("width", "number", false, "Line width in points."),
            ("border", "array<number>", false, "text: border colour."),
            ("border_width", "number", false, "text: border width."),
            ("flip", "boolean", false, "line: from bottom left to top right."),
            (
                "fit",
                "enum:grow|shrink",
                false,
                "text, table: grow (reported as grew, not overflow) or shrink (smaller text, down to 6 pt, to fit rect's height)."
            ),
            (
                "center",
                "enum:page|margins",
                false,
                "Centre it across the page, or between the margins (the document's own, else 72 pt each side); moves it sideways only."
            ),
        ]
    ),
    tool!(
        "item_set",
        Front,
        false,
        batchable,
        "Moves, resizes or deletes one item (ids from items), keeping its contents and the other items. One undo step. Answers with its rect and, for text and tables, layout.",
        [
            TAB,
            PAGE,
            ("id", "integer", false, "Item id."),
            (
                "find",
                "string",
                false,
                "Or a text box's or table's text, or a part only it has (case and spaces aside)."
            ),
            ("occurrence", "integer", false, "With find: which of the items that have it, from 1."),
            ("rect", "array<number>", false, "Its new box [x0, y0, x1, y1] in points."),
            ("move", "array<number>", false, "Or move it by [dx, dy] points (x right, y down); with rect, from rect."),
            ("fit", "enum:grow|shrink", false, "text, table: as in item_add."),
            (
                "center",
                "enum:page|margins",
                false,
                "Centre it across the page, or between the margins (the document's own, else 72 pt each side); moves it sideways only."
            ),
            ("delete", "boolean", false, "Delete the item."),
        ]
    ),
    tool!(
        "items_set",
        Front,
        false,
        batchable,
        "Replaces a page's whole item list (as items gives it, rects in points). One undo step. Each item answers with layout, as item_add.",
        [
            TAB,
            PAGE,
            (
                "items",
                "array<object>",
                true,
                "The items: {id, rect, group, kind, fit}; id 0 for new ones; fit grow or shrink as in item_add."
            ),
        ]
    ),
    tool!(
        "batch",
        Front,
        true,
        "Several edits of one tab in one call, in order, as one undo step. If one fails, none is made. Answers with each edit's answer (results) and the tab's state.",
        [
            TAB,
            (
                "edits",
                "array<object>",
                true,
                "Up to 100 {tool, args}: tool one of annotate, annotation_update, annotation_remove, paragraph_set, item_add, item_set, items_set, object_set, link_set, field_set, field_button, scan_set, bookmark_edit, properties_set, sign, measure; args as that tool takes them, without tab."
            ),
        ]
    ),
    // Text recognition
    tool!(
        "ocr",
        Front,
        true,
        "Recognises text on scanned pages (Arabic, English) and adds it as a searchable layer. Says which language it used.",
        [
            TAB,
            ("pages", "array<integer>", false, "Page numbers, from 1 (default all)."),
            ("skip_text", "boolean", false, "Leave pages that already have text (default true)."),
            ("diacritics", "boolean", false, "Keep diacritics."),
            ("digits", "enum:keep|western|arabic", false, "How digits are written."),
            (
                "language",
                "enum:auto|arabic|english",
                false,
                "auto (default): Arabic, and whole lines in English; arabic or english: that script only."
            ),
        ]
    ),
    tool!("ocr_status", Front, false, "Whether text recognition is running in a tab, and how far it is.", [TAB]),
    tool!("ocr_cancel", Front, false, "Stops text recognition in a tab (pages done so far stay).", [TAB]),
    // Document
    tool!(
        "redact",
        Front,
        true,
        "Marks text or areas for redaction, and/or applies the marks (removes what is under them and saves).",
        [
            TAB,
            ("mark", "object", false, "{page, match, all?, occurrence?} or {page, rect: [x0, y0, x1, y1]} in points."),
            ("apply", "boolean", false, "Apply every mark: the content under them is removed and the file saved."),
            ("path", "string", false, "Save to this file instead of over the open one."),
            OVERWRITE,
            BREAK_SIGS,
        ]
    ),
    tool!(
        "protect",
        Front,
        true,
        "Sets passwords and permissions (and saves), or removes protection.",
        [
            TAB,
            ("user_password", "string", false, "Needed to open the file."),
            ("owner_password", "string", false, "Needed to change permissions (default: the user password)."),
            (
                "permissions",
                "object",
                false,
                "{print, print_high, modify, copy, annotate, fill, assemble}: true or false (default all true)."
            ),
            ("remove", "boolean", false, "Remove protection instead."),
            ("path", "string", false, "Save to this file instead of over the open one."),
            OVERWRITE,
            BREAK_SIGS,
        ]
    ),
    tool!(
        "properties_set",
        Front,
        false,
        batchable,
        "Sets the document's title, author, subject or keywords (an undo step).",
        [
            TAB,
            ("title", "string", false, "Title."),
            ("author", "string", false, "Author."),
            ("subject", "string", false, "Subject."),
            ("keywords", "string", false, "Keywords."),
        ]
    ),
    tool!(
        "clean",
        Front,
        true,
        "Removes hidden data (see hidden_data) and saves.",
        [
            TAB,
            ("metadata", "boolean", false, "Remove metadata (default true)."),
            ("attachments", "boolean", false, "Remove attached files (default true)."),
            ("scripts", "boolean", false, "Remove scripts (default true)."),
            ("comments", "boolean", false, "Remove comments (default false)."),
            ("path", "string", false, "Save to this file instead of over the open one."),
            OVERWRITE,
            BREAK_SIGS,
        ]
    ),
    tool!(
        "compress",
        Front,
        true,
        "Makes the file smaller and saves.",
        [
            TAB,
            (
                "level",
                "enum:lossless|balanced|small",
                false,
                "How hard (default balanced; small lowers picture quality)."
            ),
            ("path", "string", false, "Save to this file instead of over the open one."),
            OVERWRITE,
            BREAK_SIGS,
        ]
    ),
    tool!(
        "sign_certificate",
        Front,
        true,
        "Signs the document with a digital certificate (.pfx/.p12) as PAdES B-B (ETSI.CAdES.detached). Saves incrementally after any unsaved edits so earlier signatures stay intact.",
        [
            TAB,
            ("cert_path", "string", true, "Path to the .pfx or .p12 digital ID file."),
            ("password", "string", true, "Password for the certificate file (empty string if none)."),
            ("field", "string", false, "Existing unsigned signature field name to sign."),
            ("page", "integer", false, "Page number from 1 for a new visible signature (default 1)."),
            (
                "rect",
                "array<number>",
                false,
                "Box [x0, y0, x1, y1] in points for a new visible signature; omit both field and rect for an invisible signature."
            ),
            ("reason", "string", false, "Signing reason."),
            ("location", "string", false, "Signing location."),
            ("signature", "integer", false, "Saved picture number from 1 (signatures) to draw in the visible box."),
            ("png_path", "string", false, "Or a PNG/JPEG file to draw in the visible box."),
            (
                "certify",
                "integer",
                false,
                "DocMDP certification level: 1 (no changes), 2 (forms and signing), 3 (also comments)."
            ),
            ("path", "string", false, "Save the signed file to this path instead of over the open one."),
            OVERWRITE,
        ]
    ),
    tool!(
        "export",
        Rust,
        true,
        "Writes pages as PNG or JPEG pictures to a folder, or exports the document as Word (.docx), HTML, RTF, Markdown (.md) or plain text (.txt).",
        [
            TAB,
            ("format", "enum:png|jpeg|txt|docx|html|rtf|md", true, "What to write."),
            ("pages", "array<integer>", false, "Page numbers, from 1 (default all)."),
            ("dpi", "number", false, "Pictures: resolution (default 150)."),
            ("quality", "integer", false, "JPEG quality 1 to 100 (default 90)."),
            ("folder", "string", false, "Pictures: the folder (files are named <name>-<page>)."),
            ("path", "string", false, "Word, HTML, RTF, Markdown or text: the file."),
            OVERWRITE,
        ]
    ),
    tool!(
        "print_layout",
        Rust,
        true,
        "Lays out pages on sheets as the Print dialog does (size, pages per sheet, booklet, poster) and writes them as a PDF ready to print, with each sheet's size and pages.",
        [
            TAB,
            ("path", "string", true, "The PDF of sheets to write."),
            ("pages", "array<integer>", false, "Page numbers, from 1 (default all)."),
            (
                "layout",
                "enum:size|multiple|booklet|poster",
                false,
                "How pages go on sheets (default size: one per sheet)."
            ),
            (
                "size",
                "enum:fit|actual|shrink|custom",
                false,
                "Layout size: fit (default), actual, shrink oversized pages, or custom with scale."
            ),
            ("scale", "number", false, "Percent, 1 to 1000: size custom (default 100) or poster tiles (default 200)."),
            ("per_sheet", "integer", false, "Layout multiple: pages per sheet, 2 to 64 (default 4)."),
            ("cols", "integer", false, "Layout multiple: a custom grid, 1 to 99 columns (with rows)."),
            ("rows", "integer", false, "Layout multiple: a custom grid, 1 to 99 rows (with cols)."),
            (
                "order",
                "enum:horizontal|horizontal-reversed|vertical|vertical-reversed|cut-stack",
                false,
                "Layout multiple: page order (default horizontal; horizontal-reversed reads right to left)."
            ),
            ("border", "boolean", false, "Layout multiple: a line round each page."),
            ("subset", "enum:both|front|back", false, "Layout booklet: sides to print (default both)."),
            ("binding", "enum:left|right", false, "Layout booklet: binding edge (right for right-to-left books)."),
            ("creep", "number", false, "Layout booklet: points per sheet, 0 to 10 (default 0)."),
            ("overlap", "number", false, "Layout poster: overlap between tiles in points, 0 to 144 (default 18)."),
            ("cut_marks", "boolean", false, "Layout poster: cut marks (default true)."),
            ("paper", "enum:a4|a3|a5|letter|legal|tabloid", false, "Paper (default a4)."),
            ("paper_size", "array<number>", false, "Or the paper as [width, height] in points."),
            ("orientation", "enum:auto|portrait|landscape", false, "Sheet orientation (default auto)."),
            (
                "content",
                "enum:document|document-and-markups|document-and-stamps|form-fields-only",
                false,
                "What prints (default document-and-markups)."
            ),
            OVERWRITE,
        ]
    ),
    tool!(
        "comments_export",
        Rust,
        true,
        "Exports comments (XFDF) and/or form data (XFDF, FDF, XML, CSV, tab-delimited text) to a file.",
        [
            TAB,
            ("path", "string", true, "File to write."),
            ("format", "enum:xfdf|fdf|xml|csv|txt", false, "Format (default from path extension, else xfdf)."),
            (
                "scope",
                "enum:comments|forms|both",
                false,
                "What to export: comments (default for xfdf), forms, or both (xfdf/fdf)."
            ),
            OVERWRITE,
        ]
    ),
    tool!(
        "comments_import",
        Front,
        true,
        "Imports comments and/or form data from XFDF, FDF, XML, CSV or tab-delimited text as one undo step.",
        [TAB, ("path", "string", true, "File to import (.xfdf, .fdf, .xml, .csv or .txt)."),]
    ),
    // Measuring (M23)
    tool!(
        "measure",
        Front,
        false,
        batchable,
        "Measures drawings at the page's scale: list saved measurements, read points, add a distance, perimeter or area, or get or set the page's scale (ratio, or two points and real).",
        [
            TAB,
            ("action", "enum:list|read|add|scale", true, "What to do."),
            ("page", "integer", false, "Page number, from 1 (read, add, scale)."),
            ("pages", "array<integer>", false, "list: only these pages; scale: set it on these pages (default page)."),
            ("kind", "enum:distance|perimeter|area", false, "read, add: what to measure."),
            (
                "points",
                "array<array<number>>",
                false,
                "[x, y] points in points (top-left origin); scale: the two ends of a known length."
            ),
            (
                "ratio",
                "string",
                false,
                "scale: as a plan writes it, \"1 cm = 1 m\", \"1/4 in = 1 ft\" or \"1:50\"; read: measure at this scale instead."
            ),
            ("real", "string", false, "scale: the real length between the two points, such as \"3.5 m\"."),
            ("precision", "integer", false, "scale: decimal places of values (default 2)."),
            ("in_points", "boolean", false, "read, add: on a page with no scale, measure in points."),
            ("color", "array<number>", false, "add: [r, g, b], each 0 to 1."),
            ("width", "number", false, "add: line width in points."),
            ("note", "string", false, "add: a note kept after the value."),
        ]
    ),
    // Writing documents
    tool!(
        "writer_new",
        Front,
        false,
        "Starts a new document to write (headings, paragraphs, lists, tables, pictures) in a writer tab.",
        []
    ),
    tool!(
        "writer_open",
        Front,
        false,
        "Opens a written document (.edoc) in a writer tab.",
        [("path", "string", true, "The .edoc file."),]
    ),
    tool!(
        "writer_get",
        Front,
        false,
        "A writer tab's document as ProseMirror JSON, with the node and mark names it allows (nodes, marks).",
        [TAB]
    ),
    tool!(
        "writer_set",
        Front,
        false,
        "Replaces a writer tab's document (JSON as writer_get gives it). One undo step.",
        [
            TAB,
            (
                "doc",
                "object",
                true,
                "{type: \"doc\", content: [{type: \"heading\", attrs: {level: 1}, content: [{type: \"text\", text}]}, ...]}. Nodes: doc, paragraph and heading (attrs level 1-3, align start|left|center|right|justify, dir ltr|rtl), bullet_list, ordered_list (order), list_item, table, table_row, table_header, table_cell (colspan, rowspan, colwidth: pixels per column), image (src: a picture already in the document, width: % of the text width, align, caption), page_break, hard_break, text. Marks: strong, em, underline, strike, sup, sub, font (family), size (size, points), color (color, #rrggbb). No code block: a paragraph with a font mark and hard_break between lines. Text is taken literally (no HTML entities). Unknown names are refused; attributes the editor drops come back as ignored."
            ),
        ]
    ),
    tool!(
        "writer_save",
        Front,
        true,
        "Saves a writer tab as .edoc.",
        [TAB, ("path", "string", false, "The file (needed the first time)."), OVERWRITE,]
    ),
    tool!(
        "writer_export",
        Front,
        true,
        "Lays out a writer tab and writes it as a PDF.",
        [TAB, ("path", "string", true, "The PDF file."), OVERWRITE,]
    ),
    // Word documents (M15)
    tool!(
        "docx_paragraphs",
        Front,
        false,
        "A Word tab's paragraphs, tables' cells too, in order: id, text, style, in_table. Ids hold until paragraphs are added or removed above them.",
        [TAB, ("find", "string", false, "Only paragraphs containing this text (case and extra spaces aside).")]
    ),
    tool!(
        "docx_set",
        Front,
        false,
        "Gives a Word tab's paragraph new text, in the look of its first letter, or removes it. One undo step.",
        [
            TAB,
            ("id", "string", false, "The paragraph's id, from docx_paragraphs."),
            (
                "find",
                "string",
                false,
                "Instead of id: the paragraph whose text is this (or the only one containing it)."
            ),
            ("occurrence", "integer", false, "With find: which of the paragraphs containing it, from 1."),
            ("text", "string", false, "The new text, written literally; a new line in it is a line break."),
            ("delete", "boolean", false, "Remove the paragraph (a table cell's only one is emptied)."),
        ]
    ),
    tool!(
        "docx_replace",
        Front,
        false,
        "Replaces text in a Word tab's paragraphs, each in the look of what it replaces; answers how many. One undo step.",
        [
            TAB,
            ("find", "string", true, "The text to find, within one paragraph."),
            ("with", "string", true, "What goes in its place, written literally."),
            ("all", "boolean", false, "Every match (default) or only the first."),
            ("match_case", "boolean", false, "Only matches with the same capitals (default false)."),
        ]
    ),
    tool!(
        "docx_fields",
        Front,
        false,
        "A Word tab's form fields (content controls): name (tag or title), kind (text, rich_text, check_box, combo_box, drop_down, date, other), value, choices, locked.",
        [TAB]
    ),
    tool!(
        "docx_field_set",
        Front,
        false,
        "Fills Word form fields: text; true or false for a check box; one of the choices for a drop-down list. One undo step; when one cannot be filled, none is.",
        [
            TAB,
            ("field", "string", false, "The field's name, from docx_fields."),
            ("value", "any", false, "Its value: a string, or true/false for a check box."),
            ("values", "object", false, "Instead of field and value: {name: value, ...} for several at once."),
        ]
    ),
];

pub fn catalog() -> &'static [Tool] {
    CATALOG
}

pub fn find(name: &str) -> Option<&'static Tool> {
    catalog().iter().find(|t| t.name == name)
}

/// Tools `batch` takes (M14), as the catalog marks them.
pub fn batchable_names() -> Vec<&'static str> {
    catalog().iter().filter(|t| t.batchable).map(|t| t.name).collect()
}

/// Most edits in one batch.
const MAX_BATCH: usize = 100;

/// Checks `args` against the tool's schema: required keys and the types of
/// top-level properties. Keys starting with `_` are the host's own. A
/// batch's edits are each checked against their own tool (with its tab).
pub fn check_args(tool: &Tool, args: &Value) -> Result<(), String> {
    check_one(tool, args)?;
    if tool.name == "batch" {
        let edits = args["edits"].as_array().filter(|e| !e.is_empty()).ok_or("`edits` must list {tool, args}")?;
        if edits.len() > MAX_BATCH {
            return Err(format!("at most {MAX_BATCH} edits in one batch"));
        }
        for (i, e) in edits.iter().enumerate() {
            let name = e["tool"].as_str().unwrap_or("");
            let sub = find(name)
                .filter(|t| t.batchable)
                .ok_or_else(|| format!("edits[{i}].tool must be one of {}", batchable_names().join(", ")))?;
            let mut a = match &e["args"] {
                Value::Null => json!({}),
                Value::Object(_) => e["args"].clone(),
                _ => return Err(format!("edits[{i}].args must be an object")),
            };
            if a.get("tab").is_none_or(Value::is_null) {
                a["tab"] = args["tab"].clone();
            } else if a["tab"] != args["tab"] {
                return Err(format!("edits[{i}]: a batch edits one tab; leave out `tab` or give {}", args["tab"]));
            }
            check_one(sub, &a).map_err(|m| format!("edits[{i}] ({name}): {m}"))?;
        }
    }
    Ok(())
}

fn check_one(tool: &Tool, args: &Value) -> Result<(), String> {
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

    #[test]
    fn word_tools_run_in_the_front_end_and_check_their_arguments() {
        for name in ["docx_paragraphs", "docx_set", "docx_replace", "docx_fields", "docx_field_set"] {
            let t = find(name).unwrap_or_else(|| panic!("{name} is in the catalog"));
            assert_eq!(t.route, Route::Front, "{name}");
            assert!(!find(name).unwrap().batchable, "{name} is not a PDF edit");
        }
        let r = find("docx_replace").unwrap();
        assert!(check_args(r, &serde_json::json!({"tab": 1, "find": "a", "with": "b"})).is_ok());
        assert!(check_args(r, &serde_json::json!({"tab": 1, "find": "a"})).unwrap_err().contains("with"));
        let f = find("docx_field_set").unwrap();
        assert!(check_args(f, &serde_json::json!({"tab": 1, "values": {"name": "Ada", "agree": true}})).is_ok());
        assert!(check_args(f, &serde_json::json!({"tab": 1, "values": "x"})).is_err());
    }

    #[test]
    fn a_batch_checks_each_edit_against_its_own_tool() {
        let t = find("batch").unwrap();
        let ok = serde_json::json!({"tab": 1, "edits": [
            {"tool": "paragraph_set", "args": {"page": 1, "find": "Title", "bold": true}},
            {"tool": "annotation_remove", "args": {"id": 3}},
        ]});
        assert!(check_args(t, &ok).is_ok());
        let bad_tool = serde_json::json!({"tab": 1, "edits": [{"tool": "save", "args": {}}]});
        assert!(check_args(t, &bad_tool).unwrap_err().contains("edits[0].tool"));
        let missing = serde_json::json!({"tab": 1, "edits": [{"tool": "item_add", "args": {"page": 1}}]});
        let e = check_args(t, &missing).unwrap_err();
        assert!(e.contains("edits[0] (item_add)") && e.contains("type"), "{e}");
        let typed = serde_json::json!({"tab": 1, "edits": [{"tool": "annotation_remove", "args": {"id": "x"}}]});
        assert!(check_args(t, &typed).unwrap_err().contains("`id`"));
        let names = batchable_names();
        assert_eq!(names.len(), 16);
        let desc = (t.schema)()["properties"]["edits"]["description"].as_str().unwrap_or("").to_owned();
        for name in names {
            assert!(find(name).is_some_and(|x| x.route == Route::Front && !x.long), "{name}");
            assert!(desc.contains(name), "batch's `edits` names {name}");
        }
        let empty = serde_json::json!({"tab": 1, "edits": []});
        assert!(check_args(t, &empty).unwrap_err().contains("edits"));
        let many: Vec<_> =
            (0..101).map(|i| serde_json::json!({"tool": "annotation_remove", "args": {"id": i}})).collect();
        assert!(check_args(t, &serde_json::json!({"tab": 1, "edits": many})).unwrap_err().contains("at most 100"));
        let other =
            serde_json::json!({"tab": 1, "edits": [{"tool": "annotation_remove", "args": {"tab": 2, "id": 3}}]});
        assert!(check_args(t, &other).unwrap_err().contains("one tab"));
    }

    #[test]
    fn ocr_language_names_the_choices() {
        let t = find("ocr").unwrap();
        assert!(check_args(t, &serde_json::json!({"tab": 1, "language": "english"})).is_ok());
        let e = check_args(t, &serde_json::json!({"tab": 1, "language": "klingon"})).unwrap_err();
        assert!(e.contains("auto, arabic, english"), "{e}");
    }
}
