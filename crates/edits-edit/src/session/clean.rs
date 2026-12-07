//! Document properties, and taking hidden data out of a file (M10).
//!
//! Properties (title, author, subject, keywords) are a change like any
//! other: undone, kept for recovery, and written in the update as the
//! document information dictionary with the XMP metadata made to match.
//!
//! Cleaning writes the whole file anew (like protecting it), so earlier
//! versions of the file and objects no longer used are left behind. As each
//! object is copied (`copy::Filter`) it loses what was chosen:
//! - metadata: /Info, XMP streams, /PieceInfo (except edits' own page
//!   items), /Thumb;
//! - attachments: embedded files, file attachment annotations, /AF;
//! - scripts and actions: JavaScript, launch, import, submit and rendition
//!   actions, /AA everywhere, XFA forms;
//! - comments: annotations other than links, form fields and printer marks.

use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{Command, EditError, Session, deflate};
use crate::model::is_structural;
use crate::pdf::copy::{Options, Security};
use crate::pdf::object::encode_text;
use crate::pdf::{Dict, Obj, Ref};

/// What a reader can change in Document properties.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Properties {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub keywords: String,
}

/// The properties shown, with those that cannot be changed.
#[derive(Debug, Clone, Serialize)]
pub struct DocProperties {
    #[serde(flatten)]
    pub props: Properties,
    /// The program the document was made in, and the one that made the PDF.
    pub creator: String,
    pub producer: String,
    /// PDF dates (D:YYYYMMDDHHmmSS...), as the file has them.
    pub created: String,
    pub modified: String,
    pub pages: u32,
    /// Bytes.
    pub size: u64,
    pub encrypted: bool,
}

/// What to take out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clean {
    pub metadata: bool,
    pub attachments: bool,
    pub scripts: bool,
    pub comments: bool,
}

/// Hidden data found in a document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct HiddenData {
    pub metadata: bool,
    pub attachments: usize,
    pub scripts: usize,
    pub comments: usize,
}

/// What cleaning took out: objects and entries.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Cleaned {
    pub metadata: usize,
    pub attachments: usize,
    pub scripts: usize,
    pub comments: usize,
}

/// Actions that run something or send something.
fn is_script(d: &Dict) -> bool {
    matches!(d.name(b"S"), Some(b"JavaScript" | b"Launch" | b"ImportData" | b"SubmitForm" | b"Rendition"))
}

/// Annotations that are comments (not links, form fields or printer marks).
fn is_comment(d: &Dict) -> bool {
    let Some(sub) = d.name(b"Subtype") else { return false };
    d.get(b"Rect").is_some()
        && matches!(d.name(b"Type"), None | Some(b"Annot"))
        && (sub == b"Popup" || !is_structural(sub))
        && sub != b"FileAttachment"
}

fn is_attachment(d: &Dict) -> bool {
    d.name(b"Type") == Some(b"EmbeddedFile")
        || (d.name(b"Subtype") == Some(b"FileAttachment") && d.get(b"Rect").is_some())
        || (d.name(b"Type") == Some(b"Filespec") && d.get(b"EF").is_some())
}

enum Goes {
    Metadata,
    Attachment,
    Script,
    Comment,
}

/// Whether the whole object goes, and why.
fn goes(c: &Clean, d: &Dict) -> Option<Goes> {
    if c.metadata && d.name(b"Type") == Some(b"Metadata") {
        Some(Goes::Metadata)
    } else if c.attachments && is_attachment(d) {
        Some(Goes::Attachment)
    } else if c.scripts && is_script(d) {
        Some(Goes::Script)
    } else if c.comments && is_comment(d) {
        Some(Goes::Comment)
    } else {
        None
    }
}

fn count(rep: &mut Cleaned, g: Goes) {
    match g {
        Goes::Metadata => rep.metadata += 1,
        Goes::Attachment => rep.attachments += 1,
        Goes::Script => rep.scripts += 1,
        Goes::Comment => rep.comments += 1,
    }
}

/// Cleans object `o` as `c` says (see the module notes).
fn clean_obj(c: &Clean, o: &mut Obj, resolve: &dyn Fn(&Obj) -> Option<Obj>, rep: &mut Cleaned) {
    if let Obj::Dict(d) | Obj::Stream(d, _) = &*o
        && let Some(g) = goes(c, d)
    {
        count(rep, g);
        *o = Obj::Null;
        return;
    }
    strip(c, o, resolve, rep, 0);
}

/// Takes entries out of `o` and the dictionaries written inside it.
fn strip(c: &Clean, o: &mut Obj, resolve: &dyn Fn(&Obj) -> Option<Obj>, rep: &mut Cleaned, depth: usize) {
    if depth > 32 {
        return;
    }
    let d = match o {
        Obj::Dict(d) | Obj::Stream(d, _) => d,
        Obj::Array(a) => {
            for v in a.iter_mut() {
                strip(c, v, resolve, rep, depth + 1);
            }
            return;
        }
        _ => return,
    };
    let drop = |d: &mut Dict, key: &[u8], rep: &mut Cleaned, g: Goes| {
        if d.get(key).is_some() {
            d.remove(key);
            count(rep, g);
        }
    };
    if c.metadata {
        drop(d, b"Metadata", rep, Goes::Metadata);
        drop(d, b"Thumb", rep, Goes::Metadata);
        // Other programs' private data; edits' own page items stay.
        if let Some(p) = d.get(b"PieceInfo").and_then(resolve).and_then(|p| p.as_dict().cloned()) {
            let mut keep = Dict::default();
            if let Some(e) = p.get(b"Edits") {
                keep.set(b"Edits", e.clone());
            }
            if keep.0.len() != p.0.len() {
                count(rep, Goes::Metadata);
            }
            if keep.0.is_empty() {
                d.remove(b"PieceInfo");
            } else {
                d.set(b"PieceInfo", Obj::Dict(keep));
            }
        }
    }
    if c.scripts {
        drop(d, b"AA", rep, Goes::Script);
        drop(d, b"JavaScript", rep, Goes::Script);
        drop(d, b"XFA", rep, Goes::Script);
        for key in [&b"A"[..], b"OpenAction"] {
            let script = d.get(key).and_then(resolve).is_some_and(|a| a.as_dict().is_some_and(is_script));
            if script {
                drop(d, key, rep, Goes::Script);
            }
        }
    }
    if c.attachments {
        drop(d, b"EmbeddedFiles", rep, Goes::Attachment);
        drop(d, b"AF", rep, Goes::Attachment);
    }
    // Annotations that go leave the page's list.
    if (c.comments || c.attachments || c.scripts)
        && let Some(Obj::Array(annots)) = d.get(b"Annots").cloned()
    {
        let mut keep = Vec::new();
        for a in annots {
            let Some(Obj::Dict(ad)) = resolve(&a) else {
                keep.push(a);
                continue;
            };
            // A link whose only action runs a script goes with it.
            let script_link = c.scripts
                && ad.name(b"Subtype") == Some(b"Link")
                && ad.get(b"A").and_then(resolve).is_some_and(|x| x.as_dict().is_some_and(is_script))
                && ad.get(b"Dest").is_none();
            match goes(c, &ad) {
                // Counted here: the object itself is no longer reached.
                Some(g) if !matches!(g, Goes::Metadata) => count(rep, g),
                _ if script_link => count(rep, Goes::Script),
                _ => keep.push(a),
            }
        }
        d.set(b"Annots", Obj::Array(keep));
    }
    for (_, v) in d.0.iter_mut() {
        if matches!(v, Obj::Dict(_) | Obj::Array(_)) {
            if let Obj::Dict(inner) = &*v
                && let Some(g) = goes(c, inner)
            {
                count(rep, g);
                *v = Obj::Null;
                continue;
            }
            strip(c, v, resolve, rep, depth + 1);
        }
    }
}

/// XML text.
fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A PDF date as XMP writes dates (ISO 8601).
fn iso_date(pdf: &str) -> Option<String> {
    let d = pdf.strip_prefix("D:").unwrap_or(pdf);
    let digits: String = d.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() < 4 {
        return None;
    }
    let part = |a: usize, b: usize, def: &str| digits.get(a..b).unwrap_or(def).to_string();
    let rest = &d[digits.len()..];
    let zone = match rest.chars().next() {
        Some('+' | '-') => {
            let z: String = rest.chars().filter(|c| c.is_ascii_digit()).collect();
            format!("{}{}:{}", &rest[..1], z.get(0..2).unwrap_or("00"), z.get(2..4).unwrap_or("00"))
        }
        _ => "Z".into(),
    };
    Some(format!(
        "{}-{}-{}T{}:{}:{}{zone}",
        part(0, 4, "0000"),
        part(4, 6, "01"),
        part(6, 8, "01"),
        part(8, 10, "00"),
        part(10, 12, "00"),
        part(12, 14, "00")
    ))
}

/// The value of `tag` (`pdfaid:part`) in an XMP packet, as element or attribute.
fn xmp_value(xmp: &str, tag: &str) -> Option<String> {
    if let Some(at) = xmp.find(&format!("{tag}>")) {
        let rest = &xmp[at + tag.len() + 1..];
        return Some(rest[..rest.find('<')?].trim().to_string());
    }
    let at = xmp.find(&format!("{tag}=\""))?;
    let rest = &xmp[at + tag.len() + 2..];
    Some(rest[..rest.find('"')?].to_string())
}

/// An XMP packet with the document's properties (PDF/A identification kept).
fn xmp(p: &Properties, info: &Dict, text: &dyn Fn(&[u8]) -> String, old: &str) -> String {
    let mut s = String::from("<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
    s +=
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n";
    s += "<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"";
    let part = xmp_value(old, "pdfaid:part");
    if part.is_some() {
        s += " xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"";
    }
    s += ">\n";
    if !p.title.is_empty() {
        s += &format!(
            "<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title>\n",
            esc(&p.title)
        );
    }
    if !p.author.is_empty() {
        s += &format!("<dc:creator><rdf:Seq><rdf:li>{}</rdf:li></rdf:Seq></dc:creator>\n", esc(&p.author));
    }
    if !p.subject.is_empty() {
        s += &format!(
            "<dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:description>\n",
            esc(&p.subject)
        );
    }
    if !p.keywords.is_empty() {
        s += &format!("<pdf:Keywords>{}</pdf:Keywords>\n", esc(&p.keywords));
    }
    for (key, tag) in [(&b"Producer"[..], "pdf:Producer"), (b"Creator", "xmp:CreatorTool")] {
        let v = text(key);
        if !v.is_empty() {
            s += &format!("<{tag}>{}</{tag}>\n", esc(&v));
        }
    }
    for (key, tag) in [(&b"CreationDate"[..], "xmp:CreateDate"), (b"ModDate", "xmp:ModifyDate")] {
        if let Some(d) = info.get(key).and_then(|_| iso_date(&text(key))) {
            s += &format!("<{tag}>{d}</{tag}>\n");
        }
    }
    if let Some(part) = part {
        s += &format!("<pdfaid:part>{}</pdfaid:part>\n", esc(&part));
        if let Some(c) = xmp_value(old, "pdfaid:conformance") {
            s += &format!("<pdfaid:conformance>{}</pdfaid:conformance>\n", esc(&c));
        }
    }
    s += "</rdf:Description>\n</rdf:RDF>\n</x:xmpmeta>\n";
    // Room to change it in place, as XMP packets leave.
    for _ in 0..20 {
        s += &" ".repeat(99);
        s.push('\n');
    }
    s += "<?xpacket end=\"w\"?>";
    s
}

impl Session {
    fn info_dict(&self) -> Dict {
        self.base
            .trailer
            .get(b"Info")
            .and_then(|o| self.base.resolve(o).ok())
            .and_then(|o| o.as_dict().cloned())
            .unwrap_or_default()
    }

    fn info_text(&self, info: &Dict, key: &[u8]) -> String {
        info.get(key).and_then(|o| self.base.resolve(o).ok()).and_then(|o| o.text()).unwrap_or_default()
    }

    /// The document's properties as they are now.
    pub fn properties(&self) -> DocProperties {
        let info = self.info_dict();
        let text = |k: &[u8]| self.info_text(&info, k);
        let props = match self.props_at.and_then(|k| self.props.get(k)) {
            Some(p) => p.as_ref().clone(),
            None => Properties {
                title: text(b"Title"),
                author: text(b"Author"),
                subject: text(b"Subject"),
                keywords: text(b"Keywords"),
            },
        };
        DocProperties {
            props,
            creator: text(b"Creator"),
            producer: text(b"Producer"),
            created: text(b"CreationDate"),
            modified: text(b"ModDate"),
            pages: self.order().len() as u32,
            size: self.base.len(),
            encrypted: self.base.is_encrypted(),
        }
    }

    /// Changes the document's properties (one undo step).
    pub fn set_properties(&mut self, p: Properties) -> Result<(), EditError> {
        let p = Properties {
            title: p.title.trim().to_string(),
            author: p.author.trim().to_string(),
            subject: p.subject.trim().to_string(),
            keywords: p.keywords.trim().to_string(),
        };
        if p == self.properties().props {
            return Ok(());
        }
        let from = self.props_at;
        self.props.push(Arc::new(p));
        self.props_at = Some(self.props.len() - 1);
        self.push(Command::Props { from, to: self.props_at });
        self.rebuild()?;
        Ok(())
    }

    /// The information dictionary and XMP metadata for changed properties,
    /// added to `objects`. Returns the trailer's /Info when the file had none.
    pub(super) fn info_objects(&self, objects: &mut Vec<(Ref, Obj)>) -> Option<Ref> {
        let p = self.props_at.and_then(|k| self.props.get(k))?;
        let mut info = self.info_dict();
        for (key, v) in
            [(&b"Title"[..], &p.title), (b"Author", &p.author), (b"Subject", &p.subject), (b"Keywords", &p.keywords)]
        {
            if v.is_empty() {
                info.remove(key);
            } else {
                info.set(key, encode_text(v));
            }
        }
        info.set(b"ModDate", Obj::Str(crate::model::pdf_date_now().into_bytes()));
        let next = objects.iter().map(|(r, _)| r.0 + 1).max().unwrap_or(0).max(self.base.size);
        let old = self.base.trailer.get(b"Info").and_then(Obj::as_ref);
        let r = old.unwrap_or((next, 0));
        let text = |k: &[u8]| self.info_text(&info, k);
        // The XMP metadata says the same.
        let catalog = self.base.resolve(self.base.trailer.get(b"Root").unwrap_or(&Obj::Null)).ok();
        let meta = catalog.as_ref().and_then(|c| c.as_dict()?.get(b"Metadata")?.as_ref());
        if let Some(m) = meta {
            let old_xmp = match self.base.get(m) {
                Ok(Obj::Stream(d, raw)) => crate::pdf::file::decode(&d, &raw).ok(),
                _ => None,
            }
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
            let mut d = Dict::default();
            d.set(b"Type", Obj::name("Metadata"));
            d.set(b"Subtype", Obj::name("XML"));
            let packet = xmp(p, &info, &text, &old_xmp);
            // PDF/A wants metadata readable as it is.
            let data = if old_xmp.contains("pdfaid:") {
                packet.into_bytes()
            } else {
                d.set(b"Filter", Obj::name("FlateDecode"));
                deflate(packet.as_bytes())
            };
            objects.retain(|(o, _)| *o != m);
            objects.push((m, Obj::Stream(d, data)));
        }
        objects.retain(|(o, _)| *o != r);
        objects.push((r, Obj::Dict(info)));
        if old.is_none() { Some(r) } else { None }
    }

    /// The hidden data in the document as saved.
    pub fn hidden_data(&self) -> HiddenData {
        let f = &self.base;
        let resolve = |o: &Obj| f.resolve(o).ok();
        let mut h = HiddenData::default();
        let catalog = resolve(f.trailer.get(b"Root").unwrap_or(&Obj::Null)).and_then(|c| c.as_dict().cloned());
        let catalog = catalog.unwrap_or_default();
        h.metadata = !self.info_dict().0.is_empty() || catalog.get(b"Metadata").is_some();
        let names = catalog.get(b"Names").and_then(resolve).and_then(|n| n.as_dict().cloned()).unwrap_or_default();
        // Leaves of a name tree.
        fn leaves(o: Option<Obj>, resolve: &dyn Fn(&Obj) -> Option<Obj>, depth: usize) -> usize {
            let Some(Obj::Dict(d)) = o else { return 0 };
            if depth > 32 {
                return 0;
            }
            let here = d.get(b"Names").and_then(Obj::as_array).map_or(0, |a| a.len() / 2);
            let kids = d
                .get(b"Kids")
                .and_then(Obj::as_array)
                .map_or(0, |k| k.iter().map(|k| leaves(resolve(k), resolve, depth + 1)).sum());
            here + kids
        }
        h.attachments = leaves(names.get(b"EmbeddedFiles").and_then(resolve), &resolve, 0);
        h.scripts = leaves(names.get(b"JavaScript").and_then(resolve), &resolve, 0);
        let script = |o: Option<&Obj>| o.and_then(resolve).is_some_and(|a| a.as_dict().is_some_and(is_script));
        h.scripts += usize::from(script(catalog.get(b"OpenAction"))) + usize::from(catalog.get(b"AA").is_some());
        if let Some(form) = catalog.get(b"AcroForm").and_then(resolve).and_then(|o| o.as_dict().cloned()) {
            h.scripts += usize::from(form.get(b"XFA").is_some());
        }
        for i in 0..f.pages().map(|p| p.len()).unwrap_or(0) as u32 {
            let Ok((_, pd, annots)) = f.page_annots(i) else { continue };
            h.scripts += usize::from(pd.get(b"AA").is_some());
            for a in &annots {
                let Some(Obj::Dict(ad)) = resolve(a) else { continue };
                if is_attachment(&ad) {
                    h.attachments += 1;
                } else if is_comment(&ad) && ad.name(b"Subtype") != Some(b"Popup") {
                    h.comments += 1;
                }
                h.scripts += usize::from(ad.get(b"AA").is_some() || script(ad.get(b"A")));
            }
        }
        h
    }

    /// Saves the document to `target` written anew without what `c` names;
    /// the session starts again from the saved file.
    pub fn save_cleaned(&mut self, target: &Path, c: &Clean) -> Result<Cleaned, EditError> {
        // A block open for typing is never written with its hole.
        self.drop_live();
        self.rebuild()?;
        if self.status().dirty || self.pages_changed() {
            self.save(target)?;
        }
        let mut rep = Cleaned::default();
        let mut filter =
            |_: Ref, o: &mut Obj, resolve: &dyn Fn(&Obj) -> Option<Obj>| clean_obj(c, o, resolve, &mut rep);
        let mut opts = Options { security: &Security::Keep, filter: Some(&mut filter), info: !c.metadata, pack: false };
        self.write_whole_with(Arc::new(Vec::new()), target, &mut opts)?;
        if c.metadata && !self.info_dict().0.is_empty() {
            rep.metadata += 1;
        }
        let password = self.password.clone();
        *self = Session::open_with_password(target, &password)?;
        self.layout_changed = true;
        Ok(rep)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::{FileSource, PdfFile};
    use crate::session::pages::tests::temp;

    /// A page with a comment, a link running a script, an attachment, XMP
    /// metadata and document information.
    fn busy_pdf() -> Vec<u8> {
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R /Metadata 6 0 R /Names << /EmbeddedFiles << /Names [(a.txt) 7 0 R] >> /JavaScript << /Names [(x) 9 0 R] >> >> /OpenAction 9 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Annots [5 0 R 10 0 R] /PieceInfo << /Other << /Private (x) >> >> >>",
            "<< /Length 0 >>\nstream\n\nendstream",
            "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (secret note) >>",
            "<< /Type /Metadata /Subtype /XML /Length 9 >>\nstream\n<x:xmp/>\nendstream",
            "<< /Type /Filespec /F (a.txt) /EF << /F 8 0 R >> >>",
            "<< /Type /EmbeddedFile /Length 6 >>\nstream\nhidden\nendstream",
            "<< /S /JavaScript /JS (app.alert\\(1\\)) >>",
            "<< /Type /Annot /Subtype /Link /Rect [50 50 90 90] /A << /S /URI /URI (https://example.com) >> >>",
            "<< /Title (Old title) /Author (Someone) /Producer (A program) >>",
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", i + 1, o).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!("trailer\n<< /Size {} /Root 1 0 R /Info 11 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1)
                .as_bytes(),
        );
        out
    }

    #[test]
    fn properties_change_undo_and_save() {
        let path = temp("props.pdf", &busy_pdf());
        let mut s = Session::open(&path).unwrap();
        let p = s.properties();
        assert_eq!(
            (p.props.title.as_str(), p.props.author.as_str(), p.producer.as_str()),
            ("Old title", "Someone", "A program")
        );
        let new = Properties {
            title: "تقرير سنوي".into(),
            author: "".into(),
            subject: "Sales".into(),
            keywords: "a, b".into(),
        };
        s.set_properties(new.clone()).unwrap();
        assert_eq!(s.properties().props, new);
        assert!(s.status().dirty);
        s.undo().unwrap();
        assert_eq!(s.properties().props.title, "Old title");
        s.redo().unwrap();
        let out = path.with_file_name("props-saved.pdf");
        s.save(&out).unwrap();
        let s2 = Session::open(&out).unwrap();
        assert_eq!(s2.properties().props, new);
        let bytes = std::fs::read(&out).unwrap();
        let f = PdfFile::open(FileSource::open(&out).unwrap()).unwrap();
        let cat = f.resolve(f.trailer.get(b"Root").unwrap()).unwrap();
        let Obj::Stream(d, raw) = f.resolve(cat.as_dict().unwrap().get(b"Metadata").unwrap()).unwrap() else {
            panic!()
        };
        let x = String::from_utf8(crate::pdf::file::decode(&d, &raw).unwrap()).unwrap();
        assert!(x.contains("تقرير سنوي") && x.contains("<pdf:Keywords>a, b</pdf:Keywords>"), "{x}");
        assert!(!x.contains("Someone"));
        assert!(bytes.len() > 100);
    }

    #[test]
    fn properties_of_a_file_without_information() {
        let path = temp("props-none.pdf", &crate::content::tests::pdf_with(b"", crate::content::tests::HELV));
        let mut s = Session::open(&path).unwrap();
        assert_eq!(s.properties().props, Properties::default());
        s.set_properties(Properties { title: "New".into(), ..Default::default() }).unwrap();
        let out = path.with_file_name("props-none-saved.pdf");
        s.save(&out).unwrap();
        assert_eq!(Session::open(&out).unwrap().properties().props.title, "New");
    }

    #[test]
    fn cleaning_takes_out_what_was_chosen() {
        let path = temp("clean.pdf", &busy_pdf());
        let mut s = Session::open(&path).unwrap();
        let h = s.hidden_data();
        assert_eq!(h, HiddenData { metadata: true, attachments: 1, scripts: 2, comments: 1 });
        let out = path.with_file_name("clean-out.pdf");
        let all = Clean { metadata: true, attachments: true, scripts: true, comments: true };
        let r = s.save_cleaned(&out, &all).unwrap();
        assert!(r.metadata >= 2 && r.attachments >= 1 && r.scripts >= 2 && r.comments == 1, "{r:?}");
        let bytes = std::fs::read(&out).unwrap();
        for gone in [&b"secret note"[..], b"hidden", b"app.alert", b"Old title", b"Other", b"x:xmp"] {
            assert!(!bytes.windows(gone.len()).any(|w| w == gone), "{}", String::from_utf8_lossy(gone));
        }
        assert!(bytes.windows(19).any(|w| w == b"https://example.com"), "links stay");
        assert_eq!(s.hidden_data(), HiddenData::default());
        assert_eq!(s.page_count().unwrap(), 1);

        // Only comments: the rest stays.
        let mut s = Session::open(&path).unwrap();
        let out = path.with_file_name("clean-comments.pdf");
        s.save_cleaned(&out, &Clean { comments: true, ..Default::default() }).unwrap();
        let h = s.hidden_data();
        assert_eq!((h.metadata, h.attachments, h.comments), (true, 1, 0));
    }
}
