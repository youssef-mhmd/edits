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
/// `number`, `string`, `boolean`, `object`, `array<T>`, `enum:a|b|c`.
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
    if let Some(list) = ty.strip_prefix("enum:") {
        return json!({"type": "string", "enum": list.split('|').collect::<Vec<_>>()});
    }
    json!({ "type": ty })
}

const TAB: Arg = ("tab", "integer", true, "Tab id, from open or list_tabs.");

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
