//! The document written out as Typst markup. Users never see it: every
//! piece of their text goes in as a Typst string, so nothing they type is
//! read as markup.
//!
//! Each top-level block carries `#metadata(N)<eb>` at its start, so the
//! laid-out pages say where block N went (`crate::Doc::layout`).

use std::fmt::Write as _;

use crate::model::{Align, Band, Dir, File, Mark, Node, Setup};

/// The fallback for every font list: the bundled Arabic and Latin font.
pub const PLEX: &str = "IBM Plex Sans Arabic";
/// The label on the block markers.
pub const BLOCK_LABEL: &str = "eb";

/// The Typst source for `file`. `picture_ok` says whether a picture key
/// may be shown (its data is a picture Typst can read).
pub fn to_typst(file: &File, picture_ok: &dyn Fn(&str) -> bool) -> String {
    let mut w = Writer { out: String::with_capacity(4096), pending: None, setup: &file.setup, picture_ok };
    w.preamble(&file.content);
    for (i, b) in file.content.children().iter().enumerate() {
        w.pending = Some(i);
        w.block(b);
        w.pending = None;
    }
    w.out
}

/// `s` as a Typst string literal.
pub fn string(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(o, "\\u{{{:x}}}", c as u32);
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// The direction of text by its first strong letter (none: `None`).
pub fn text_dir(s: &str) -> Option<Dir> {
    use unicode_bidi::BidiClass::*;
    for c in s.chars() {
        match unicode_bidi::bidi_class(c) {
            L => return Some(Dir::Ltr),
            R | AL => return Some(Dir::Rtl),
            _ => {}
        }
    }
    None
}

/// A number for Typst: no exponent, a few decimals.
fn num(v: f64) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" { "0".into() } else { s.into() }
}

struct Writer<'a> {
    out: String,
    /// The top-level block whose marker is still to be written.
    pending: Option<usize>,
    setup: &'a Setup,
    picture_ok: &'a dyn Fn(&str) -> bool,
}

impl Writer<'_> {
    fn fonts(&self, first: Option<&str>) -> String {
        let mut list: Vec<&str> = Vec::new();
        for f in [first.unwrap_or(""), self.setup.font.as_str(), self.setup.arabic_font.as_str(), PLEX] {
            let f = f.trim();
            if !f.is_empty() && !list.iter().any(|x| x.eq_ignore_ascii_case(f)) {
                list.push(f);
            }
        }
        let items: Vec<String> = list.iter().map(|f| string(f)).collect();
        format!("({},)", items.join(", "))
    }

    fn preamble(&mut self, content: &Node) {
        let s = self.setup;
        let title = if s.title.trim().is_empty() {
            content
                .children()
                .iter()
                .find(|n| matches!(n, Node::Heading { .. }))
                .map(|h| h.plain_text().trim().to_string())
                .unwrap_or_default()
        } else {
            s.title.trim().to_string()
        };
        if !title.is_empty() {
            let _ = writeln!(self.out, "#set document(title: {})", string(&title));
        }
        let clamp = |v: f64, lo: f64, hi: f64| if v.is_finite() { v.clamp(lo, hi) } else { lo };
        let (w, h) = (clamp(s.page[0], 25.0, 5000.0), clamp(s.page[1], 25.0, 5000.0));
        let m: Vec<String> = s.margins.iter().map(|v| num(clamp(*v, 0.0, 1000.0))).collect();
        let _ = writeln!(
            self.out,
            "#set page(width: {}mm, height: {}mm, margin: (top: {}mm, right: {}mm, bottom: {}mm, left: {}mm), header: {}, footer: {})",
            num(w),
            num(h),
            m[0],
            m[1],
            m[2],
            m[3],
            self.band(&s.header),
            self.band(&s.footer)
        );
        let size = clamp(s.size, 4.0, 200.0);
        let _ = writeln!(self.out, "#set text(font: {}, size: {}pt, lang: \"en\")", self.fonts(None), num(size));
        let ls = clamp(s.line_spacing, 0.8, 4.0);
        let leading = (1.2 * ls - 0.7).max(0.2);
        let _ = writeln!(self.out, "#set par(leading: {}em, spacing: {}em)", num(leading), num(leading + 0.6));
        if s.number_headings {
            self.out.push_str("#set heading(numbering: \"1.1\")\n");
        }
        self.out.push_str(concat!(
            "#show heading: set block(above: 1.5em, below: 0.9em)\n",
            "#show heading.where(level: 1): set text(size: 1.5em)\n",
            "#show heading.where(level: 2): set text(size: 1.25em)\n",
            "#show heading.where(level: 3): set text(size: 1.1em)\n",
            // Captions read as written: no "Figure 1:" (in English, whatever the text).
            "#set figure(numbering: none)\n",
            "#show figure.caption: set text(size: 0.9em)\n",
            "#set table(inset: 6pt, stroke: 0.5pt + rgb(\"#808080\"))\n",
            "#set list(indent: 0.4em, body-indent: 0.6em)\n",
            "#set enum(indent: 0.4em, body-indent: 0.6em)\n\n",
        ));
    }

    /// A header or footer: `none`, or its three parts on a grid.
    fn band(&self, b: &Band) -> String {
        if b.is_empty() {
            return "none".into();
        }
        let part = |s: &str| -> String {
            let mut o = String::from("[");
            let mut rest = s;
            while !rest.is_empty() {
                let next = [("{page}", 0), ("{pages}", 1)]
                    .iter()
                    .filter_map(|(tok, k)| rest.find(tok).map(|i| (i, *tok, *k)))
                    .min_by_key(|x| x.0);
                match next {
                    Some((i, tok, k)) => {
                        if i > 0 {
                            let _ = write!(o, "#{}", string(&rest[..i]));
                        }
                        o.push_str(if k == 0 {
                            "#context counter(page).display()"
                        } else {
                            "#context str(counter(page).final().first())"
                        });
                        rest = &rest[i + tok.len()..];
                    }
                    None => {
                        let _ = write!(o, "#{}", string(rest));
                        rest = "";
                    }
                }
            }
            o.push(']');
            o
        };
        let grid = format!(
            "{{ set text(size: 0.85em); grid(columns: (1fr, auto, 1fr), align: (left, center, right), {}, {}, {}) }}",
            part(&b.left),
            part(&b.center),
            part(&b.right)
        );
        if self.setup.title_page { format!("context {{ if here().page() > 1 {grid} }}") } else { grid }
    }

    /// The marker for the pending top-level block, written once.
    fn mark(&mut self) {
        if let Some(i) = self.pending.take() {
            let _ = write!(self.out, "#metadata({i})<{BLOCK_LABEL}>");
        }
    }

    /// Set rules for a block's direction and alignment.
    fn scope(&mut self, dir: Option<Dir>, align: Align) {
        if dir == Some(Dir::Rtl) {
            self.out.push_str("#set text(dir: rtl, lang: \"ar\")\n");
        }
        match align {
            Align::Start => {}
            Align::Left => self.out.push_str("#set align(left)\n"),
            Align::Center => self.out.push_str("#set align(center)\n"),
            Align::Right => self.out.push_str("#set align(right)\n"),
            Align::Justify => self.out.push_str("#set par(justify: true)\n"),
        }
    }

    fn block(&mut self, n: &Node) {
        match n {
            Node::Paragraph { attrs, content } => {
                let dir = attrs.dir.or_else(|| text_dir(&n.plain_text()));
                self.out.push_str("#[");
                self.scope(dir, attrs.align);
                self.mark();
                if !self.inlines(content) {
                    // An empty paragraph keeps its line.
                    self.out.push_str("#\"\u{200b}\"");
                }
                self.out.push_str("]\n\n");
            }
            Node::Heading { attrs, content } => {
                let dir = attrs.dir.or_else(|| text_dir(&n.plain_text()));
                self.out.push_str("#[");
                self.scope(dir, attrs.align);
                let _ = write!(self.out, "#heading(level: {})[", attrs.level.clamp(1, 6));
                self.mark();
                if !self.inlines(content) {
                    self.out.push_str("#\"\u{200b}\"");
                }
                self.out.push_str("]]\n\n");
            }
            Node::BulletList { content } | Node::OrderedList { content, .. } => {
                let dir = text_dir(&n.plain_text());
                self.out.push_str("#[");
                self.scope(dir, Align::Start);
                match n {
                    Node::OrderedList { attrs, .. } => {
                        let _ = write!(self.out, "#enum(start: {}", attrs.order.min(100_000));
                    }
                    _ => self.out.push_str("#list("),
                }
                let mut first = matches!(n, Node::BulletList { .. });
                for item in content {
                    if !matches!(item, Node::ListItem { .. }) {
                        continue;
                    }
                    if !first {
                        self.out.push_str(", ");
                    }
                    first = false;
                    self.out.push('[');
                    self.blocks(item.children());
                    self.out.push(']');
                }
                self.out.push_str(")]\n\n");
            }
            Node::Table { content } => self.table(n, content),
            Node::Image { attrs } => {
                if !(self.picture_ok)(&attrs.src) {
                    self.out.push_str("#[");
                    self.mark();
                    self.out.push_str("#text(fill: rgb(\"#c00000\"))[#\"[picture missing]\"]]\n\n");
                    return;
                }
                let w = if attrs.width.is_finite() { attrs.width.clamp(5.0, 100.0) } else { 50.0 };
                let img = format!("image({}, width: {}%)", string(&format!("img/{}", attrs.src)), num(w));
                let caption = attrs.caption.trim();
                self.out.push_str("#[");
                let al = match attrs.align {
                    Align::Left => "left",
                    Align::Right => "right",
                    _ => "center",
                };
                if caption.is_empty() {
                    let _ = writeln!(self.out, "#set align({al})");
                    self.mark();
                    let _ = write!(self.out, "#box({img})");
                } else {
                    let rtl = if text_dir(caption) == Some(Dir::Rtl) {
                        "#set text(dir: rtl, lang: \"ar\")
"
                    } else {
                        ""
                    };
                    let _ = write!(self.out, "#figure({img}, caption: [{rtl}");
                    self.mark();
                    let _ = write!(self.out, "#{}])", string(caption));
                }
                self.out.push_str("]\n\n");
            }
            Node::PageBreak => {
                self.pending = None;
                self.out.push_str("\n#pagebreak()\n\n");
            }
            Node::Doc { content } | Node::ListItem { content } => self.blocks(content),
            // Text where a block should be: a paragraph of it.
            Node::Text { .. } | Node::HardBreak => {
                self.out.push_str("#[");
                self.mark();
                self.inlines(std::slice::from_ref(n));
                self.out.push_str("]\n\n");
            }
            _ => {}
        }
    }

    fn blocks(&mut self, nodes: &[Node]) {
        for (k, b) in nodes.iter().enumerate() {
            self.block(b);
            if k + 1 == nodes.len() {
                // No blank line after the last block (list items stay tight).
                while self.out.ends_with('\n') {
                    self.out.pop();
                }
            }
        }
    }

    fn table(&mut self, n: &Node, rows: &[Node]) {
        let rows: Vec<&Node> = rows.iter().filter(|r| matches!(r, Node::TableRow { .. })).collect();
        let cols = rows
            .first()
            .map(|r| {
                r.children()
                    .iter()
                    .map(|c| match c {
                        Node::TableCell { attrs, .. } | Node::TableHeader { attrs, .. } => attrs.colspan.max(1),
                        _ => 0,
                    })
                    .sum::<u32>()
            })
            .unwrap_or(0)
            .clamp(1, 64);
        // Column widths when every column of the first row has one.
        let mut widths: Vec<f64> = Vec::new();
        if let Some(r) = rows.first() {
            for c in r.children() {
                if let Node::TableCell { attrs, .. } | Node::TableHeader { attrs, .. } = c {
                    match &attrs.colwidth {
                        Some(w) if w.len() == attrs.colspan.max(1) as usize => widths.extend(w),
                        _ => {
                            widths.clear();
                            break;
                        }
                    }
                }
            }
        }
        let columns = if widths.len() == cols as usize && widths.iter().all(|w| w.is_finite() && *w > 0.0) {
            let list: Vec<String> = widths.iter().map(|w| format!("{}fr", num(*w))).collect();
            format!("({},)", list.join(", "))
        } else {
            format!("(1fr,) * {cols}")
        };
        let dir = text_dir(&n.plain_text());
        self.out.push_str("#[");
        self.scope(dir, Align::Start);
        // The marker goes in the first cell's first paragraph.
        let _ = write!(self.out, "#table(columns: {columns}");
        let header = rows.len() > 1
            && rows[0].children().iter().all(|c| matches!(c, Node::TableHeader { .. }))
            && !rows[0].children().is_empty();
        for (ri, r) in rows.iter().enumerate() {
            if ri == 0 && header {
                self.out.push_str(", table.header(");
            }
            for (ci, c) in r.children().iter().enumerate() {
                let (attrs, content, head) = match c {
                    Node::TableCell { attrs, content } => (attrs, content, false),
                    Node::TableHeader { attrs, content } => (attrs, content, true),
                    _ => continue,
                };
                if !(ri == 0 && header && ci == 0) {
                    self.out.push_str(", ");
                }
                let (cs, rs) = (attrs.colspan.clamp(1, 64), attrs.rowspan.clamp(1, 10_000));
                let fill = if head { ", fill: rgb(\"#eeeeee\")" } else { "" };
                if cs > 1 || rs > 1 || head {
                    let _ = write!(self.out, "table.cell(colspan: {cs}, rowspan: {rs}{fill})");
                }
                self.out.push('[');
                if head {
                    self.out.push_str("#set text(weight: \"bold\")\n");
                }
                self.blocks(content);
                self.out.push(']');
            }
            if ri == 0 && header {
                self.out.push(')');
            }
        }
        self.out.push_str(")]\n\n");
    }

    /// Writes inline content; false if there was none.
    fn inlines(&mut self, nodes: &[Node]) -> bool {
        let mut any = false;
        for n in nodes {
            match n {
                Node::Text { text, marks } if !text.is_empty() => {
                    any = true;
                    let run = self.run(text, marks);
                    self.out.push_str(&run);
                }
                Node::HardBreak => {
                    any = true;
                    self.out.push_str("#linebreak()");
                }
                _ => {}
            }
        }
        any
    }

    /// One run of text with its marks.
    fn run(&self, text: &str, marks: &[Mark]) -> String {
        let mut args: Vec<String> = Vec::new();
        let mut wrap: Vec<&str> = Vec::new();
        for m in marks {
            match m {
                Mark::Strong => wrap.push("strong"),
                Mark::Em => wrap.push("emph"),
                Mark::Underline => wrap.push("underline"),
                Mark::Strike => wrap.push("strike"),
                Mark::Sup => wrap.push("super"),
                Mark::Sub => wrap.push("sub"),
                Mark::Font { attrs } if !attrs.family.trim().is_empty() => {
                    args.push(format!("font: {}", self.fonts(Some(&attrs.family))));
                }
                Mark::Size { attrs } if attrs.size.is_finite() && attrs.size > 0.0 => {
                    args.push(format!("size: {}pt", num(attrs.size.clamp(1.0, 400.0))));
                }
                Mark::Color { attrs } => {
                    let c = attrs.color.trim();
                    if c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit()) {
                        args.push(format!("fill: rgb(\"{c}\")"));
                    }
                }
                _ => {}
            }
        }
        let mut s = format!("#{}", string(text));
        if !args.is_empty() {
            s = format!("#text({})[{s}]", args.join(", "));
        }
        for w in wrap {
            s = format!("#{w}[{s}]");
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_are_escaped() {
        assert_eq!(string(r#"a"b\c"#), r#""a\"b\\c""#);
        assert_eq!(string("x\ny\u{1}"), "\"x\\ny\\u{1}\"");
        assert_eq!(string("#set text(red) *b* $x$ <l> @r"), "\"#set text(red) *b* $x$ <l> @r\"");
    }

    #[test]
    fn direction_from_first_strong_letter() {
        assert_eq!(text_dir("12 مرحبا hello"), Some(Dir::Rtl));
        assert_eq!(text_dir("(hello مرحبا)"), Some(Dir::Ltr));
        assert_eq!(text_dir("123 ..."), None);
    }

    #[test]
    fn numbers_have_no_exponent() {
        assert_eq!(num(210.0), "210");
        assert_eq!(num(0.5), "0.5");
        assert_eq!(num(1e-9), "0");
        assert_eq!(num(f64::NAN), "0");
    }
}
