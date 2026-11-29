//! The writer's document: its content as the editor's (ProseMirror) JSON,
//! the page setup, and the pictures it shows. Saved as one JSON file
//! (`.edoc`) with the pictures in it as base64.

use std::collections::BTreeMap;

use base64::Engine as _;
use serde::{Deserialize, Serialize};

/// What the file says it is, so other JSON is not taken for a document.
pub const FORMAT: &str = "edits-document";
/// The file version this build writes. Newer files are refused.
pub const VERSION: u32 = 1;

/// A node of the content tree, as the editor keeps it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Node {
    Doc {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        content: Vec<Node>,
    },
    Paragraph {
        #[serde(default)]
        attrs: BlockAttrs,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        content: Vec<Node>,
    },
    Heading {
        #[serde(default)]
        attrs: HeadingAttrs,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        content: Vec<Node>,
    },
    BulletList {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        content: Vec<Node>,
    },
    OrderedList {
        #[serde(default)]
        attrs: ListAttrs,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        content: Vec<Node>,
    },
    ListItem {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        content: Vec<Node>,
    },
    Table {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        content: Vec<Node>,
    },
    TableRow {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        content: Vec<Node>,
    },
    TableCell {
        #[serde(default)]
        attrs: CellAttrs,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        content: Vec<Node>,
    },
    TableHeader {
        #[serde(default)]
        attrs: CellAttrs,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        content: Vec<Node>,
    },
    Image {
        #[serde(default)]
        attrs: ImageAttrs,
    },
    PageBreak,
    HardBreak,
    Text {
        #[serde(default)]
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        marks: Vec<Mark>,
    },
    /// A node this build does not know (from a newer edits): left out.
    #[serde(other)]
    Unknown,
}

/// Paragraph alignment, as the reader sees it on the page.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    /// The start of the line: left for left-to-right text, right for right-to-left.
    #[default]
    Start,
    Left,
    Center,
    Right,
    Justify,
}

/// Paragraph direction; `None` (auto) follows the first strong letter.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Dir {
    Ltr,
    Rtl,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BlockAttrs {
    pub align: Align,
    pub dir: Option<Dir>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HeadingAttrs {
    pub level: u8,
    pub align: Align,
    pub dir: Option<Dir>,
}

impl Default for HeadingAttrs {
    fn default() -> Self {
        HeadingAttrs { level: 1, align: Align::Start, dir: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ListAttrs {
    pub order: u32,
}

impl Default for ListAttrs {
    fn default() -> Self {
        ListAttrs { order: 1 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CellAttrs {
    pub colspan: u32,
    pub rowspan: u32,
    /// Column widths in editor pixels (one per spanned column), if set by hand.
    pub colwidth: Option<Vec<f64>>,
}

impl Default for CellAttrs {
    fn default() -> Self {
        CellAttrs { colspan: 1, rowspan: 1, colwidth: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ImageAttrs {
    /// The picture's key in [`File::images`].
    pub src: String,
    /// Width as a percentage of the text width.
    pub width: f64,
    pub align: Align,
    pub caption: String,
}

impl Default for ImageAttrs {
    fn default() -> Self {
        ImageAttrs { src: String::new(), width: 50.0, align: Align::Center, caption: String::new() }
    }
}

/// Inline formatting.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Mark {
    Strong,
    Em,
    Underline,
    Strike,
    Sup,
    Sub,
    Font {
        #[serde(default)]
        attrs: FontAttrs,
    },
    Size {
        #[serde(default)]
        attrs: SizeAttrs,
    },
    Color {
        #[serde(default)]
        attrs: ColorAttrs,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FontAttrs {
    pub family: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SizeAttrs {
    /// Points.
    pub size: f64,
}

impl Default for SizeAttrs {
    fn default() -> Self {
        SizeAttrs { size: 11.0 }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ColorAttrs {
    /// `#rrggbb`.
    pub color: String,
}

/// Text at the top or bottom of every page: three parts, with `{page}`
/// and `{pages}` for the page number and the number of pages.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Band {
    pub left: String,
    pub center: String,
    pub right: String,
}

impl Band {
    pub fn is_empty(&self) -> bool {
        self.left.trim().is_empty() && self.center.trim().is_empty() && self.right.trim().is_empty()
    }
}

/// Page setup and the document's default text.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Setup {
    /// Page width and height in millimetres, as laid out (landscape already turned).
    pub page: [f64; 2],
    /// Margins in millimetres: top, right, bottom, left.
    pub margins: [f64; 4],
    /// The body text's family, and the one used for Arabic letters it lacks.
    pub font: String,
    pub arabic_font: String,
    /// Body text size in points.
    pub size: f64,
    /// Line spacing as a multiple of single spacing.
    pub line_spacing: f64,
    pub header: Band,
    pub footer: Band,
    /// No header or footer on the first page.
    pub title_page: bool,
    /// Headings numbered 1, 1.1, 1.1.1.
    pub number_headings: bool,
    /// The PDF's title (empty: the first heading's text).
    pub title: String,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            page: [210.0, 297.0],
            margins: [25.0, 25.0, 25.0, 25.0],
            font: "Calibri".into(),
            arabic_font: "Simplified Arabic".into(),
            size: 11.0,
            line_spacing: 1.15,
            header: Band::default(),
            footer: Band::default(),
            title_page: false,
            number_headings: false,
            title: String::new(),
        }
    }
}

/// A picture the document shows: its file's bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    /// The file it came from (name only), for the reader.
    pub name: String,
    pub data: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
struct PictureJson {
    #[serde(default)]
    name: String,
    data: String,
}

/// A whole document as saved.
#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub setup: Setup,
    pub content: Node,
    pub images: BTreeMap<String, Picture>,
}

impl Default for File {
    fn default() -> Self {
        File {
            setup: Setup::default(),
            content: Node::Doc { content: vec![Node::Paragraph { attrs: BlockAttrs::default(), content: vec![] }] },
            images: BTreeMap::new(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct FileJson {
    format: String,
    version: u32,
    #[serde(default)]
    setup: Setup,
    content: Node,
    #[serde(default)]
    images: BTreeMap<String, PictureJson>,
}

impl File {
    /// Reads a saved document.
    pub fn from_json(data: &[u8]) -> Result<File, String> {
        let f: FileJson = serde_json::from_slice(data).map_err(|e| format!("not an edits document: {e}"))?;
        if f.format != FORMAT {
            return Err("not an edits document".into());
        }
        if f.version > VERSION {
            return Err(format!("made by a newer edits (document version {})", f.version));
        }
        if !matches!(f.content, Node::Doc { .. }) {
            return Err("not an edits document: no content".into());
        }
        let mut images = BTreeMap::new();
        for (k, p) in f.images {
            let data = base64::engine::general_purpose::STANDARD
                .decode(p.data.as_bytes())
                .map_err(|e| format!("picture {k}: {e}"))?;
            images.insert(k, Picture { name: p.name, data });
        }
        Ok(File { setup: f.setup, content: f.content, images })
    }

    /// The document as saved: pictures the content does not show are left out.
    pub fn to_json(&self) -> Vec<u8> {
        let used = self.content.image_keys();
        let images = self
            .images
            .iter()
            .filter(|(k, _)| used.contains(k.as_str()))
            .map(|(k, p)| {
                (
                    k.clone(),
                    PictureJson {
                        name: p.name.clone(),
                        data: base64::engine::general_purpose::STANDARD.encode(&p.data),
                    },
                )
            })
            .collect();
        let f = FileJson {
            format: FORMAT.into(),
            version: VERSION,
            setup: self.setup.clone(),
            content: self.content.clone(),
            images,
        };
        serde_json::to_vec(&f).unwrap_or_default()
    }
}

impl Node {
    /// Child nodes.
    pub fn children(&self) -> &[Node] {
        match self {
            Node::Doc { content }
            | Node::Paragraph { content, .. }
            | Node::Heading { content, .. }
            | Node::BulletList { content }
            | Node::OrderedList { content, .. }
            | Node::ListItem { content }
            | Node::Table { content }
            | Node::TableRow { content }
            | Node::TableCell { content, .. }
            | Node::TableHeader { content, .. } => content,
            _ => &[],
        }
    }

    /// The keys of every picture shown.
    pub fn image_keys(&self) -> std::collections::BTreeSet<&str> {
        let mut out = std::collections::BTreeSet::new();
        self.walk(&mut |n| {
            if let Node::Image { attrs } = n {
                out.insert(attrs.src.as_str());
            }
        });
        out
    }

    /// Calls `f` on this node and every node under it.
    pub fn walk<'a>(&'a self, f: &mut impl FnMut(&'a Node)) {
        f(self);
        for c in self.children() {
            c.walk(f);
        }
    }

    /// The plain text of this node (paragraphs on their own lines).
    pub fn plain_text(&self) -> String {
        let mut s = String::new();
        self.text_into(&mut s);
        s
    }

    fn text_into(&self, s: &mut String) {
        match self {
            Node::Text { text, .. } => s.push_str(text),
            Node::HardBreak => s.push('\n'),
            Node::Paragraph { content, .. } | Node::Heading { content, .. } => {
                for c in content {
                    c.text_into(s);
                }
                s.push('\n');
            }
            _ => {
                for c in self.children() {
                    c.text_into(s);
                }
            }
        }
    }

    /// The families named by font marks.
    pub fn font_families(&self) -> std::collections::BTreeSet<String> {
        let mut out = std::collections::BTreeSet::new();
        self.walk(&mut |n| {
            if let Node::Text { marks, .. } = n {
                for m in marks {
                    if let Mark::Font { attrs } = m
                        && !attrs.family.is_empty()
                    {
                        out.insert(attrs.family.clone());
                    }
                }
            }
        });
        out
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    #[test]
    fn editor_json_reads_and_unknown_nodes_are_kept_out() {
        let j = r#"{"type":"doc","content":[
            {"type":"heading","attrs":{"level":2,"align":"center","dir":null},"content":[{"type":"text","text":"Hi"}]},
            {"type":"paragraph","content":[{"type":"text","text":"a","marks":[{"type":"strong"},{"type":"font","attrs":{"family":"Arial"}},{"type":"glow"}]}]},
            {"type":"video","attrs":{"x":1}},
            {"type":"page_break"}
        ]}"#;
        let n: Node = serde_json::from_str(j).unwrap();
        let c = n.children();
        assert_eq!(c.len(), 4);
        assert!(matches!(&c[0], Node::Heading { attrs, .. } if attrs.level == 2 && attrs.align == Align::Center));
        assert!(matches!(&c[2], Node::Unknown));
        assert_eq!(n.font_families().into_iter().collect::<Vec<_>>(), vec!["Arial".to_string()]);
    }

    #[test]
    fn files_round_trip_and_drop_unused_pictures() {
        let mut f = File::default();
        f.content = Node::Doc {
            content: vec![Node::Image { attrs: ImageAttrs { src: "p1".into(), ..ImageAttrs::default() } }],
        };
        f.images.insert("p1".into(), Picture { name: "a.png".into(), data: vec![1, 2, 3] });
        f.images.insert("p2".into(), Picture { name: "b.png".into(), data: vec![4] });
        f.setup.title = "قصة".into();
        let back = File::from_json(&f.to_json()).unwrap();
        assert_eq!(back.images.len(), 1);
        assert_eq!(back.images["p1"].data, vec![1, 2, 3]);
        assert_eq!(back.setup, f.setup);
        assert_eq!(back.content, f.content);
        assert!(File::from_json(b"{\"format\":\"x\",\"version\":1,\"content\":{\"type\":\"doc\"}}").is_err());
        assert!(
            File::from_json(b"{\"format\":\"edits-document\",\"version\":99,\"content\":{\"type\":\"doc\"}}").is_err()
        );
        assert!(File::from_json(b"[1,2").is_err());
    }
}
