//! Form scripts (M24): field scripts, button actions and document scripts,
//! run as Acrobat runs them, with the values going through the session.
//!
//! Acrobat's own functions (`AFNumber_Format`, `AFDate_FormatEx`,
//! `AFRange_Validate`, `AFSimple_Calculate` and the rest) are recognised and
//! run natively by `pdfcraft_forms::af`, as PdfCraft does; every other script
//! runs in boa through `pdfcraft_js`, one realm per document on its own
//! worker thread with the document-level scripts loaded first. Each run has
//! a time limit, and a commit's calculations a budget: a script that loops,
//! throws or runs out of time leaves the value alone and its error is
//! reported once per document.
//!
//! The runner works on a copy of the values and hands the session one batch
//! of changes (`Session::set_fields`), one undo step.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use edits_edit::Session;
use edits_edit::forms::{Field, FieldKind, FieldValue, FormScripts, has_scripts, read_form_scripts};
use edits_edit::pdf::Ref;
use edits_edit::session::FieldSet;
use pdfcraft_forms::af;

use crate::script_worker::{ScriptEngine, WireField, WireJob, WireOutcome, WireRequest};
use serde::Serialize;

/// One script run's limit.
const RUN_LIMIT: Duration = Duration::from_secs(1);
/// A commit's (or a button's, or the open action's) whole budget.
const COMMIT_LIMIT: Duration = Duration::from_secs(2);
/// Characters of a script's error shown.
const MAX_ERROR: usize = 200;

/// Alerts kept from one commit.
const MAX_ALERTS: usize = 5;

/// What a keystroke script made of a key.
#[derive(Debug, Clone, Serialize)]
pub struct Keystroke {
    /// False: the key is refused.
    pub rc: bool,
    /// The change to insert (a script may change it, e.g. to upper case).
    pub change: String,
}

/// Something a script asked the viewer to do.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "lowercase")]
pub enum Request {
    Print,
    /// A page, from 0.
    Page(u32),
    /// A field to focus, by name.
    Focus(String),
}

/// What scripts showed and asked for, and their errors (each reported once).
#[derive(Debug, Clone, Default, Serialize)]
pub struct Effects {
    pub alerts: Vec<String>,
    pub requests: Vec<Request>,
    pub errors: Vec<String>,
}

/// The result of a commit, a button or the open action.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Commit {
    /// False: the value was refused (keystroke or validate) and nothing changed.
    pub ok: bool,
    pub message: Option<String>,
    /// Pages to draw again.
    pub pages: Vec<u32>,
    /// Full session mutation effect (includes closed live-hole redraws).
    #[serde(skip)]
    pub effect: edits_edit::Effect,
    /// Fields whose value or shown text changed: id, value, shown text.
    pub changed: Vec<(Ref, FieldValue, Option<String>)>,
    pub effects: Effects,
}

/// A document's form scripts and its script engine.
pub struct Scripts {
    file_name: String,
    fields: Vec<Field>,
    form: FormScripts,
    actions: HashMap<Ref, af::Actions>,
    /// Calculated fields in calculation order.
    order: Vec<Ref>,
    engine: ScriptEngine,
    reported: HashSet<(String, &'static str)>,
    /// Scripts ended for their time or memory: they are not run again.
    stopped: HashSet<(String, &'static str)>,
    opened: bool,
}

impl std::fmt::Debug for Scripts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scripts").field("file_name", &self.file_name).field("fields", &self.fields.len()).finish()
    }
}

/// A working copy of the form's values during a commit.
struct Work {
    values: HashMap<Ref, FieldValue>,
    shown: HashMap<Ref, Option<String>>,
    /// Fields given a new value (in the order they were).
    changed: Vec<Ref>,
    effects: Effects,
    started: Instant,
    pages: usize,
}

impl Work {
    fn set(&mut self, id: Ref, v: FieldValue) {
        if self.values.get(&id) != Some(&v) {
            self.values.insert(id, v);
            if !self.changed.contains(&id) {
                self.changed.push(id);
            }
        }
    }

    fn time_left(&self) -> Duration {
        COMMIT_LIMIT.saturating_sub(self.started.elapsed()).min(RUN_LIMIT)
    }
}

impl Scripts {
    /// The document's scripts, or None when it has none (nothing is started).
    pub fn new(s: &mut Session, file_name: &str) -> Result<Option<Scripts>, String> {
        let fields = s.fields().map_err(|e| e.to_string())?.into_iter().map(|v| v.field).collect::<Vec<_>>();
        let form = s.shown().map(|f| read_form_scripts(&f)).unwrap_or_default();
        if !has_scripts(&fields, &form) {
            return Ok(None);
        }
        let actions: HashMap<Ref, af::Actions> = fields.iter().map(|f| (f.obj, actions_of(f))).collect();
        let calculated = |f: &&Field| f.scripts.calculate.is_some();
        let mut order: Vec<Ref> =
            form.order.iter().copied().filter(|r| fields.iter().filter(calculated).any(|f| f.obj == *r)).collect();
        for f in fields.iter().filter(calculated) {
            if !order.contains(&f.obj) {
                order.push(f.obj);
            }
        }
        Ok(Some(Scripts {
            file_name: file_name.to_string(),
            fields,
            form,
            actions,
            order,
            engine: ScriptEngine::default(),
            reported: HashSet::new(),
            stopped: HashSet::new(),
            opened: false,
        }))
    }

    fn field(&self, id: Ref) -> Result<&Field, String> {
        self.fields.iter().find(|f| f.obj == id).ok_or_else(|| "that field is gone".to_string())
    }

    /// A key typed into a text field: `value` is the text before it, `change`
    /// what the key inserts.
    pub fn keystroke(&mut self, s: &mut Session, id: Ref, value: &str, change: &str) -> Keystroke {
        let pass = Keystroke { rc: true, change: change.to_string() };
        let Ok(field) = self.field(id).cloned() else { return pass };
        let actions = &self.actions[&id];
        if actions.format != af::Format::None {
            return Keystroke { rc: typing_fits(&actions.format, change), change: change.to_string() };
        }
        let Some(js) = field.scripts.keystroke.clone() else { return pass };
        let Ok(mut work) = self.work(s) else { return pass };
        let mut ev = Ev::field("Keystroke", &field.name, value);
        ev.change = change.to_string();
        ev.will_commit = false;
        match self.run(&mut work, &js, ev, &field.name, "keystroke") {
            Some(o) => Keystroke { rc: o.rc, change: o.change },
            None => pass,
        }
    }

    /// Commits a value the reader gave a field: keystroke (on commit) and
    /// validate, then the calculations and formats, applied as one undo step.
    pub fn commit(&mut self, s: &mut Session, id: Ref, value: FieldValue) -> Result<Commit, String> {
        let field = self.field(id)?.clone();
        let mut work = self.work(s)?;
        let mut value = value;
        if let FieldValue::Text(t) = &value {
            match self.accept(&mut work, &field, t) {
                Ok(t) => value = FieldValue::Text(t),
                Err(message) => {
                    return Ok(Commit {
                        ok: false,
                        message: Some(message),
                        effects: work.effects,
                        ..Default::default()
                    });
                }
            }
        }
        work.set(id, value);
        if !work.changed.contains(&id) {
            work.changed.push(id);
        }
        self.finish(s, work)
    }

    /// Presses a push button: runs its action, then the calculations.
    pub fn button(&mut self, s: &mut Session, id: Ref) -> Result<Commit, String> {
        let field = self.field(id)?.clone();
        let mut work = self.work(s)?;
        if let Some(js) = &field.action {
            let mut ev = Ev::field("Mouse Up", &field.name, "");
            ev.will_commit = false;
            self.run(&mut work, js, ev, &field.name, "action");
        }
        self.finish(s, work)
    }

    /// Runs the document's open action, once.
    pub fn open(&mut self, s: &mut Session) -> Result<Commit, String> {
        let mut work = self.work(s)?;
        if !self.opened {
            self.opened = true;
            if let Some(js) = self.form.open.clone() {
                self.run(&mut work, &js, Ev::doc("Open"), "<document>", "open");
            }
        }
        self.finish(s, work)
    }

    /// The shown text of every field with a format whose value the session
    /// has no shown text for (the file's own values): for the screen only.
    pub fn shown(&mut self, s: &mut Session) -> Vec<(Ref, String)> {
        let Ok(views) = s.fields() else { return Vec::new() };
        let Ok(mut work) = self.work(s) else { return Vec::new() };
        let mut out = Vec::new();
        for v in views {
            if v.shown.is_some() || work.time_left().is_zero() {
                continue;
            }
            let FieldValue::Text(t) = &v.field.value else { continue };
            if t.is_empty() {
                continue;
            }
            if let Some(shown) = self.format(&mut work, &v.field, t)
                && shown != *t
            {
                out.push((v.field.obj, shown));
            }
        }
        out
    }

    /// A working copy of the session's values.
    fn work(&self, s: &mut Session) -> Result<Work, String> {
        let views = s.fields().map_err(|e| e.to_string())?;
        Ok(Work {
            values: views.iter().map(|v| (v.field.obj, v.field.value.clone())).collect(),
            shown: views.into_iter().map(|v| (v.field.obj, v.shown)).collect(),
            changed: Vec::new(),
            effects: Effects::default(),
            started: Instant::now(),
            pages: s.page_count().map_or(1, |n| n as usize),
        })
    }

    /// Keystroke on commit and validate for a text value: the value to keep,
    /// or the message refusing it.
    fn accept(&mut self, work: &mut Work, field: &Field, t: &str) -> Result<String, String> {
        let actions = self.actions[&field.obj].clone();
        let mut t = t.to_string();
        if actions.format != af::Format::None {
            t = actions.keystroke(&field.name, &t)?;
        } else if let Some(js) = &field.scripts.keystroke {
            let ev = Ev::field("Keystroke", &field.name, &t);
            if let Some(o) = self.run(work, js, ev, &field.name, "keystroke") {
                if !o.rc {
                    return Err(refusal(
                        work,
                        &o,
                        "The value entered does not match the format of the field",
                        &field.name,
                    ));
                }
                if o.value_set {
                    t = o.value;
                }
            }
        }
        if actions.validate != af::Validate::None {
            af::validate(&actions.validate, &t)?;
        } else if let Some(js) = &field.scripts.validate {
            let ev = Ev::field("Validate", &field.name, &t);
            if let Some(o) = self.run(work, js, ev, &field.name, "validate")
                && !o.rc
            {
                return Err(refusal(work, &o, "The value entered is not valid for the field", &field.name));
            }
        }
        Ok(t)
    }

    /// The text a field's format shows for `t`, if it has a format.
    fn format(&mut self, work: &mut Work, field: &Field, t: &str) -> Option<String> {
        let actions = &self.actions[&field.obj];
        if actions.format != af::Format::None {
            return Some(actions.format_value(t));
        }
        let js = field.scripts.format.clone()?;
        let ev = Ev::field("Format", &field.name, t);
        let o = self.run(work, &js, ev, &field.name, "format")?;
        o.value_set.then_some(o.value)
    }

    /// Runs the calculations once each in order, formats what changed, and
    /// applies it all to the session as one step.
    fn finish(&mut self, s: &mut Session, mut work: Work) -> Result<Commit, String> {
        if !work.changed.is_empty() {
            for id in self.order.clone() {
                if work.time_left().is_zero() {
                    self.report(
                        &mut work,
                        "<calculations>",
                        "calculate",
                        "the form's calculations ran out of time".into(),
                    );
                    break;
                }
                let field = self.field(id)?.clone();
                let current = match work.values.get(&id) {
                    Some(FieldValue::Text(t)) => t.clone(),
                    _ => continue,
                };
                let new = match &self.actions[&id].calculate {
                    c @ (af::Calculate::Simple { .. } | af::Calculate::Notation(_)) => {
                        let values = |name: &str| self.values_named(&work, name);
                        af::calculate(c, &values)
                    }
                    _ => match &field.scripts.calculate {
                        Some(js) => {
                            let ev = Ev::field("Calculate", &field.name, &current);
                            self.run(&mut work, js, ev, &field.name, "calculate")
                                .filter(|o| o.value_set)
                                .map(|o| o.value)
                        }
                        None => None,
                    },
                };
                if let Some(new) = new
                    && new != current
                {
                    work.set(id, FieldValue::Text(new));
                }
            }
        }
        // Shown texts of what changed.
        let mut sets = Vec::new();
        for id in work.changed.clone() {
            let field = self.field(id)?.clone();
            let value = work.values[&id].clone();
            let shown = match &value {
                FieldValue::Text(t) if !t.is_empty() => self.format(&mut work, &field, t).filter(|x| x != t),
                _ => None,
            };
            work.shown.insert(id, shown.clone());
            sets.push(FieldSet { id, value, shown });
        }
        // set_fields is one undo step, or part of the group already open (an agent's batch).
        let effect = s.set_fields(sets.clone()).map_err(|e| e.to_string())?;
        let pages = effect.pages.clone();
        let changed = sets.into_iter().map(|f| (f.id, f.value, f.shown)).collect();
        Ok(Commit { ok: true, message: None, pages, effect, changed, effects: work.effects })
    }

    /// The values of every field named `name` or under it, leaving out the
    /// empty ones (for `AFSimple_Calculate`).
    fn values_named(&self, work: &Work, name: &str) -> Vec<String> {
        self.fields
            .iter()
            .filter(|f| f.name == name || f.name.strip_prefix(name).is_some_and(|r| r.starts_with('.')))
            .filter_map(|f| match work.values.get(&f.obj)? {
                FieldValue::Text(t) if !t.is_empty() => Some(t.clone()),
                FieldValue::State(Some(s)) => Some(s.clone()),
                FieldValue::Choice(c) => c.first().cloned(),
                _ => None,
            })
            .collect()
    }

    /// Runs one script in boa. None when it failed (its error reported once)
    /// or was refused; the values it set go into the working copy.
    fn run(&mut self, work: &mut Work, js: &str, ev: Ev, who: &str, what: &'static str) -> Option<WireOutcome> {
        if self.stopped.contains(&(who.to_string(), what)) {
            return None;
        }
        let limit = work.time_left();
        if limit.is_zero() {
            self.report(work, who, what, "the form's scripts ran out of time".into());
            return None;
        }
        let target_id =
            ev.target.as_ref().and_then(|t| self.fields.iter().find(|f| f.name == *t)).map(|f| object_id(f.obj));
        let job = WireJob {
            script: js.to_string(),
            event: ev.name.into(),
            target: ev.target,
            target_id,
            value: ev.value,
            change: ev.change,
            will_commit: ev.will_commit,
            file_name: self.file_name.clone(),
            num_pages: work.pages,
            fields: self.fields.iter().map(|f| state(f, &work.values)).collect(),
            doc_scripts: self.form.document.iter().map(|(_, js)| js.clone()).collect(),
            limit_ms: limit.as_millis().max(1) as u64,
        };
        let o = self.engine.run(job);
        if o.ended {
            self.stopped.insert((who.to_string(), what));
        }
        for e in &o.doc_errors {
            self.report(work, "<document>", "document", e.clone());
        }
        if let Some(e) = &o.error {
            self.report(work, who, what, e.clone());
            return None;
        }
        if o.refused {
            return None;
        }
        for st in &o.changed {
            if let Some(f) = self
                .fields
                .iter()
                .find(|f| Some(object_id(f.obj)) == st.object_id || (st.object_id.is_none() && f.name == st.name))
                && let Some(v) = value_of(f, &st.value)
            {
                work.set(f.obj, v);
            }
        }
        for m in &o.alerts {
            if work.effects.alerts.len() < MAX_ALERTS {
                work.effects.alerts.push(m.clone());
            }
        }
        for r in &o.requests {
            match r {
                WireRequest::Reset(names) => self.reset(work, names),
                WireRequest::Print => work.effects.requests.push(Request::Print),
                WireRequest::Page(p) => work.effects.requests.push(Request::Page(*p as u32)),
                WireRequest::Focus(n) => work.effects.requests.push(Request::Focus(n.clone())),
            }
        }
        Some(o)
    }

    /// `resetForm`: the named fields (and those under them; all when none
    /// are named) go back to their defaults in the working copy, so the
    /// calculations that follow see them, as in Acrobat.
    fn reset(&self, work: &mut Work, names: &[String]) {
        let named = |n: &str| {
            names.is_empty()
                || names.iter().any(|m| n == m || n.strip_prefix(m.as_str()).is_some_and(|r| r.starts_with('.')))
        };
        for f in
            self.fields.iter().filter(|f| named(&f.name) && !matches!(f.kind, FieldKind::Button | FieldKind::Other))
        {
            work.set(f.obj, f.default.clone());
        }
    }

    /// Reports an error the first time for this script.
    fn report(&mut self, work: &mut Work, who: &str, what: &'static str, error: String) {
        if self.reported.insert((who.to_string(), what)) {
            // Only the first line, cut short: a stack trace is no use to the reader.
            let line = error.lines().next().unwrap_or("");
            let mut short: String = line.chars().take(MAX_ERROR).collect();
            if short.len() < line.len() {
                short.push('…');
            }
            work.effects.errors.push(format!("{who} ({what}): {short}"));
        }
    }
}

/// The message refusing a value: the script's own alert (taken out of the
/// alerts), else Acrobat's wording.
fn refusal(work: &mut Work, o: &WireOutcome, default: &str, name: &str) -> String {
    match o.alerts.last() {
        Some(m) => {
            if let Some(at) = work.effects.alerts.iter().rposition(|a| a == m) {
                work.effects.alerts.remove(at);
            }
            m.clone()
        }
        None => format!("{default} [ {name} ]"),
    }
}

/// A field's scripts as `af` reads them: Acrobat's own calls recognised, the
/// rest kept for the engine (as PdfCraft's form reader does).
fn actions_of(f: &Field) -> af::Actions {
    let mut a = af::Actions::default();
    if let Some(js) = &f.scripts.format
        && let Some(fm) = af::parse_format(js)
    {
        a.format = fm;
    }
    if a.format == af::Format::None
        && let Some(js) = &f.scripts.keystroke
        && let Some(fm @ af::Format::Mask(_)) = af::parse_format(js)
    {
        a.format = fm;
    }
    if let Some(v) = f.scripts.validate.as_deref().and_then(af::parse_validate) {
        a.validate = v;
    }
    if let Some(c) = f.scripts.calculate.as_deref().and_then(af::parse_calculate) {
        a.calculate = c;
    }
    a
}

/// Whether a key typed into a field with Acrobat's format may go in while
/// typing (the whole value is checked on commit).
fn typing_fits(f: &af::Format, change: &str) -> bool {
    let ok = |extra: &str| change.chars().all(|c| c.is_ascii_digit() || extra.contains(c));
    match f {
        af::Format::Number { .. } | af::Format::Percent { .. } => ok(".,-+ "),
        af::Format::Special(_) => ok("-() ."),
        _ => true,
    }
}

/// A field's identity for scripts (as PdfCraft numbers its objects).
fn object_id(r: Ref) -> u64 {
    (u64::from(r.0) << 16) | u64::from(r.1)
}

/// A field as scripts see it, with its value in the working copy.
fn state(f: &Field, values: &HashMap<Ref, FieldValue>) -> WireField {
    let kind = match f.kind {
        FieldKind::Text => "text",
        FieldKind::Check => "check",
        FieldKind::Radio => "radio",
        FieldKind::Combo => "combo",
        FieldKind::List => "list",
        FieldKind::Button | FieldKind::Other => "button",
    };
    let list = |v: &FieldValue| match v {
        FieldValue::Text(t) => vec![t.clone()],
        FieldValue::State(s) => s.iter().cloned().collect(),
        FieldValue::Choice(c) => c.clone(),
    };
    WireField {
        name: f.name.clone(),
        object_id: object_id(f.obj),
        kind: kind.into(),
        value: list(values.get(&f.obj).unwrap_or(&f.value)),
        default: list(&f.default),
        readonly: f.read_only,
        required: f.required,
        options: match f.kind {
            FieldKind::Check | FieldKind::Radio => {
                f.widgets.iter().filter_map(|w| w.on.clone()).map(|o| (o.clone(), o)).collect()
            }
            _ => f.options.clone(),
        },
        char_limit: f.max_len.map(|m| m as usize),
        rect: f.widgets.first().map(|w| w.rect.map(f64::from)),
        text_size: f64::from(f.font_size),
    }
}

/// An event for a script: its name, the field it is for (None: the
/// document), the value, the change and whether the value is committed.
struct Ev {
    name: &'static str,
    target: Option<String>,
    value: String,
    change: String,
    will_commit: bool,
}

impl Ev {
    fn field(name: &'static str, target: &str, value: &str) -> Ev {
        Ev { name, target: Some(target.into()), value: value.into(), change: String::new(), will_commit: true }
    }

    fn doc(name: &'static str) -> Ev {
        Ev { name, target: None, value: String::new(), change: String::new(), will_commit: false }
    }
}

/// A value a script gave a field, as the field holds it.
fn value_of(f: &Field, v: &[String]) -> Option<FieldValue> {
    Some(match f.kind {
        FieldKind::Text => FieldValue::Text(v.first().cloned().unwrap_or_default()),
        FieldKind::Check | FieldKind::Radio => {
            let s = v.first().filter(|s| !s.is_empty() && *s != "Off").cloned();
            if s.as_ref().is_some_and(|s| !f.widgets.iter().any(|w| w.on.as_ref() == Some(s))) {
                return None;
            }
            FieldValue::State(s)
        }
        FieldKind::Combo | FieldKind::List => FieldValue::Choice(v.to_vec()),
        FieldKind::Button | FieldKind::Other => return None,
    })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use edits_edit::Session;
    use edits_edit::forms::FieldValue;
    use edits_edit::pdf::Ref;

    use super::*;

    fn session(bytes: Vec<u8>) -> Session {
        let dir = std::env::temp_dir().join(format!("edits-js-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let p = dir.join(format!("form-{n}.pdf"));
        std::fs::write(&p, bytes).unwrap();
        Session::open(&p).unwrap()
    }

    fn form() -> (Session, Scripts) {
        let mut s = session(edits_edit::fixtures::script_form_pdf());
        let scripts = Scripts::new(&mut s, "form.pdf").unwrap().expect("the form has scripts");
        (s, scripts)
    }

    fn id(s: &mut Session, name: &str) -> Ref {
        s.fields().unwrap().iter().find(|f| f.field.name == name).unwrap().field.obj
    }

    fn now(s: &mut Session, name: &str) -> (String, Option<String>) {
        let f = s.fields().unwrap().into_iter().find(|f| f.field.name == name).unwrap();
        let FieldValue::Text(t) = f.field.value else { panic!("not text") };
        (t, f.shown)
    }

    fn text(t: &str) -> FieldValue {
        FieldValue::Text(t.into())
    }

    #[test]
    fn number_keystroke_refuses_letters() {
        let (mut s, mut js) = form();
        let qty = id(&mut s, "qty");
        assert!(!js.keystroke(&mut s, qty, "1", "a").rc);
        let k = js.keystroke(&mut s, qty, "1", "5");
        assert!(k.rc && k.change == "5");
    }

    #[test]
    fn commit_calculates_and_formats() {
        let (mut s, mut js) = form();
        let (qty, price) = (id(&mut s, "qty"), id(&mut s, "price"));
        let c = js.commit(&mut s, qty, text("2")).unwrap();
        assert!(c.ok, "{c:?}");
        let c = js.commit(&mut s, price, text("1234.5")).unwrap();
        assert!(c.ok && c.effects.errors.is_empty(), "{c:?}");
        assert_eq!(now(&mut s, "price"), ("1234.5".into(), Some("$1,234.50".into())));
        assert_eq!(now(&mut s, "total"), ("1236.5".into(), Some("$1,236.50".into())));
        assert_eq!(now(&mut s, "tax").0, "247.3", "the document-level function is used");
        assert!(c.changed.iter().any(|(_, v, _)| *v == text("1236.5")));
        // One commit, one undo step.
        s.undo().unwrap();
        assert_eq!(now(&mut s, "total").0, "2");
        assert_eq!(now(&mut s, "price"), (String::new(), None));
    }

    #[test]
    fn calculations_run_once_each() {
        let (mut s, mut js) = form();
        let qty = id(&mut s, "qty");
        js.commit(&mut s, qty, text("3")).unwrap();
        assert_eq!(now(&mut s, "count").0, "1");
    }

    #[test]
    fn range_validation_refuses() {
        let (mut s, mut js) = form();
        let pct = id(&mut s, "pct");
        let c = js.commit(&mut s, pct, text("150")).unwrap();
        assert!(!c.ok);
        let m = c.message.unwrap();
        assert!(m.contains('0') && m.contains("100"), "{m}");
        assert_eq!(now(&mut s, "pct").0, "");
        assert!(js.commit(&mut s, pct, text("50")).unwrap().ok);
    }

    #[test]
    fn dates_format_as_acrobat() {
        let (mut s, mut js) = form();
        let when = id(&mut s, "when");
        assert!(js.commit(&mut s, when, text("1/2/2026")).unwrap().ok);
        assert_eq!(now(&mut s, "when"), ("1/2/2026".into(), Some("01/02/2026".into())));
        assert!(js.commit(&mut s, when, text("12/31/2026")).unwrap().ok);
        assert_eq!(now(&mut s, "when"), ("12/31/2026".into(), None), "shown as typed");
        let c = js.commit(&mut s, when, text("not a date")).unwrap();
        assert!(!c.ok && c.message.is_some());
        assert_eq!(now(&mut s, "when").0, "12/31/2026");
    }

    #[test]
    fn endless_script_is_stopped_once() {
        let (mut s, mut js) = form();
        let lp = id(&mut s, "loop");
        let t = Instant::now();
        let c = js.commit(&mut s, lp, text("x")).unwrap();
        assert!(t.elapsed() < Duration::from_millis(1500), "{:?}", t.elapsed());
        assert!(c.ok, "a failing script leaves the value alone");
        assert_eq!(c.effects.errors.len(), 1, "{c:?}");
        assert_eq!(now(&mut s, "loop").0, "x");
        let again = js.commit(&mut s, lp, text("y")).unwrap();
        assert!(again.effects.errors.is_empty(), "reported once");
    }

    #[test]
    fn throwing_script_reports_once() {
        let (mut s, mut js) = form();
        let boom = id(&mut s, "boom");
        let c = js.commit(&mut s, boom, text("x")).unwrap();
        assert!(c.ok);
        assert_eq!(c.effects.errors.len(), 1);
        assert!(c.effects.errors[0].contains("boom"), "{:?}", c.effects.errors);
        assert!(js.commit(&mut s, boom, text("y")).unwrap().effects.errors.is_empty());
    }

    #[test]
    fn button_sets_fields_and_resets() {
        let (mut s, mut js) = form();
        let (go, reset, name, price) = (id(&mut s, "go"), id(&mut s, "reset"), id(&mut s, "name"), id(&mut s, "price"));
        let c = js.button(&mut s, go).unwrap();
        assert!(c.ok, "{c:?}");
        assert_eq!(now(&mut s, "qty").0, "1");
        assert_eq!(now(&mut s, "total").0, "1", "calculations follow a script's change");
        js.commit(&mut s, name, text("Ali")).unwrap();
        js.commit(&mut s, price, text("9")).unwrap();
        let c = js.button(&mut s, reset).unwrap();
        assert!(c.changed.iter().any(|(r, v, _)| *r == name && *v == text("")), "a reset names what it changed");
        assert_eq!(now(&mut s, "name").0, "");
        assert_eq!(now(&mut s, "price").0, "5", "its default");
        assert_eq!(now(&mut s, "total"), ("5".into(), Some("$5.00".into())), "calculated again after the reset");
        s.undo().unwrap();
        assert_eq!(now(&mut s, "name").0, "Ali", "a reset is one step");
    }

    #[test]
    fn reset_takes_named_fields_and_those_under_them() {
        let calcs = [
            ("a", "event.value = 'A';"),
            ("a.x", "event.value = 'X';"),
            ("ab", "event.value = 'B';"),
            ("r", "if (this.getField('in').value == 'go') this.resetForm(['a']);"),
        ];
        let mut s = session(edits_edit::fixtures::calc_form_pdf(&calcs));
        let mut js = Scripts::new(&mut s, "r.pdf").unwrap().unwrap();
        let input = id(&mut s, "in");
        js.commit(&mut s, input, text("1")).unwrap();
        assert_eq!(now(&mut s, "a.x").0, "X");
        js.commit(&mut s, input, text("go")).unwrap();
        assert_eq!(["a", "a.x", "ab"].map(|n| now(&mut s, n).0), ["", "", "B"]);
    }

    #[test]
    fn commits_inside_a_group_are_one_step() {
        // An agent's batch: a commit and a button, then one undo.
        let (mut s, mut js) = form();
        let (qty, reset) = (id(&mut s, "qty"), id(&mut s, "reset"));
        js.commit(&mut s, qty, text("2")).unwrap();
        s.begin_group();
        js.commit(&mut s, qty, text("3")).unwrap();
        js.button(&mut s, reset).unwrap();
        s.end_group(true).unwrap();
        assert_eq!(now(&mut s, "qty").0, "");
        s.undo().unwrap();
        assert_eq!(now(&mut s, "qty").0, "2", "the whole group is taken back");
    }

    #[test]
    fn open_action_alerts_once() {
        let (mut s, mut js) = form();
        let c = js.open(&mut s).unwrap();
        assert_eq!(c.effects.alerts, ["hi"]);
        assert!(js.open(&mut s).unwrap().effects.alerts.is_empty());
    }

    #[test]
    fn base_values_are_shown_formatted() {
        let objs: Vec<(u32, String)> = vec![
            (1, "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>".into()),
            (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into()),
            (3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 400] /Annots [4 0 R] >>".into()),
            (4, "<< /Type /Annot /Subtype /Widget /T (a) /FT /Tx /V (1000) /Rect [0 0 100 20] /P 3 0 R /AA << /F << /S /JavaScript /JS (AFNumber_Format(2, 0, 0, 0, \"\", true);) >> >> >>".into()),
        ];
        let mut s = session(edits_edit::fixtures::pdf_of(&objs));
        let mut js = Scripts::new(&mut s, "a.pdf").unwrap().unwrap();
        let a = id(&mut s, "a");
        assert_eq!(js.shown(&mut s), [(a, "1,000.00".to_string())]);
    }

    #[test]
    fn no_scripts_means_none() {
        let objs: Vec<(u32, String)> = vec![
            (1, "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>".into()),
            (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into()),
            (3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 400] /Annots [4 0 R] >>".into()),
            (4, "<< /Type /Annot /Subtype /Widget /T (a) /FT /Tx /Rect [0 0 100 20] /P 3 0 R >>".into()),
        ];
        let mut s = session(edits_edit::fixtures::pdf_of(&objs));
        assert!(Scripts::new(&mut s, "a.pdf").unwrap().is_none());
    }

    #[test]
    fn shown_decrypts_user_password_form_scripts() {
        use edits_edit::Protection;
        use edits_edit::pdf::crypt::Permissions;

        let mut s = session(edits_edit::fixtures::calc_form_pdf(&[("total", "event.value = '42';")]));
        let protected = s.path().with_file_name("protected-scripts.pdf");
        s.save_protected(
            &protected,
            &Protection::Set { user: "pw".into(), owner: "owner".into(), permissions: Permissions::default() },
        )
        .unwrap();
        let mut reopened = Session::open_with_password(&protected, "pw").unwrap();
        assert!(reopened.shown().is_ok(), "shown must decrypt user-password forms");
        let js = Scripts::new(&mut reopened, "protected-scripts.pdf").unwrap();
        assert!(js.is_some(), "document scripts and /CO must load on user-password forms");
        let _ = std::fs::remove_file(&protected);
    }
}
