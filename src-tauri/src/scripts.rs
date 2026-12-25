//! Form scripts (M24): commands for keystrokes, commits and buttons, run by
//! `edits_craft::script` on the session, and whether a document's scripts
//! may run.
//!
//! Nothing runs until the front end allows it (`form_scripts_allow`): it
//! decides from the setting and, for a file downloaded from the internet
//! (Windows' Zone.Identifier stream, zone 3 or 4), from the reader's answer.
//! Until then, and when refused, fields fill as plain fields.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use edits_core::{DocId, Engine};
use edits_craft::script::{Effects, Keystroke, Scripts};
use edits_edit::Session;
use edits_edit::forms::FieldValue;
use serde::Serialize;
use tauri::Manager;

use crate::edit::{Changed, show_effect, with_session};
use crate::error::CmdError;

/// One document's scripts.
#[derive(Default)]
struct DocScripts {
    /// None until the front end decides.
    allowed: Option<bool>,
    /// The document's scripts were read (`scripts` is None when it has none).
    read: bool,
    scripts: Option<Scripts>,
}

/// Every open document's scripts.
#[derive(Clone, Default)]
pub struct ScriptState(Arc<Mutex<HashMap<DocId, DocScripts>>>);

impl ScriptState {
    pub fn closed(&self, doc: DocId) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&doc);
    }

    fn with<R>(&self, doc: DocId, f: impl FnOnce(&mut DocScripts) -> R) -> R {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        f(all.entry(doc).or_default())
    }

    /// What reading a document's fields leaves behind: its entry.
    #[cfg(test)]
    pub fn touch(&self, doc: DocId) {
        self.with(doc, |_| ());
    }

    #[cfg(test)]
    pub fn has_doc(&self, doc: DocId) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&doc)
    }
}

impl crate::docs::PerDoc for ScriptState {
    fn closed(&self, doc: DocId) {
        ScriptState::closed(self, doc);
    }
}

impl DocScripts {
    /// The scripts when they may run.
    fn running(&mut self, s: &mut Session) -> Result<Option<&mut Scripts>, CmdError> {
        if self.allowed != Some(true) {
            return Ok(None);
        }
        self.read_scripts(s)?;
        Ok(self.scripts.as_mut())
    }

    fn read_scripts(&mut self, s: &mut Session) -> Result<(), CmdError> {
        if !self.read {
            self.read = true;
            let name = s.path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            self.scripts = Scripts::new(s, &name)?;
        }
        Ok(())
    }
}

/// Whether the file came from the internet (Windows' mark of the web).
fn from_internet(path: &std::path::Path) -> bool {
    let mut ads = path.as_os_str().to_owned();
    ads.push(":Zone.Identifier");
    std::fs::read_to_string(&ads)
        .is_ok_and(|z| z.lines().any(|l| matches!(l.trim().strip_prefix("ZoneId=").map(str::trim), Some("3" | "4"))))
}

#[derive(Serialize)]
pub struct ScriptInfo {
    pub has_scripts: bool,
    pub internet: bool,
}

/// A field a commit changed.
#[derive(Serialize)]
pub struct ChangedField {
    pub id: (u32, u16),
    pub value: FieldValue,
    pub shown: Option<String>,
}

/// A commit, button or open action's result.
#[derive(Serialize)]
pub struct ScriptChanged {
    #[serde(flatten)]
    pub changed: Changed,
    pub ok: bool,
    pub message: Option<String>,
    pub fields: Vec<ChangedField>,
    pub effects: Effects,
}

fn done(engine: &Engine, doc: DocId, s: &Session, c: edits_craft::script::Commit) -> Result<ScriptChanged, CmdError> {
    let fields = c.changed.into_iter().map(|(id, value, shown)| ChangedField { id, value, shown }).collect();
    Ok(ScriptChanged {
        changed: show_effect(engine, doc, s, c.effect)?,
        ok: c.ok,
        message: c.message,
        fields,
        effects: c.effects,
    })
}

/// Whether the document has scripts, and whether it came from the internet.
#[tauri::command]
pub async fn form_scripts(app: tauri::AppHandle, doc: DocId) -> Result<ScriptInfo, CmdError> {
    let a = app.clone();
    with_session(app, doc, move |_, s| {
        let st = a.state::<ScriptState>();
        st.with(doc, |d| {
            d.read_scripts(s)?;
            Ok(ScriptInfo { has_scripts: d.scripts.is_some(), internet: from_internet(s.path()) })
        })
    })
    .await
}

/// Lets the document's scripts run, or not. Allowing runs the open action.
#[tauri::command]
pub async fn form_scripts_allow(app: tauri::AppHandle, doc: DocId, yes: bool) -> Result<ScriptChanged, CmdError> {
    let a = app.clone();
    with_session(app, doc, move |engine, s| {
        let st = a.state::<ScriptState>();
        let c = st.with(doc, |d| -> Result<_, CmdError> {
            d.allowed = Some(yes);
            Ok(match d.running(s)? {
                Some(js) => js.open(s)?,
                None => edits_craft::script::Commit { ok: true, ..Default::default() },
            })
        })?;
        done(engine, doc, s, c)
    })
    .await
}

/// A key typed into a text field: `value` before it, `change` the text it inserts.
#[tauri::command]
pub async fn field_keystroke(
    app: tauri::AppHandle,
    doc: DocId,
    id: (u32, u16),
    value: String,
    change: String,
) -> Result<Keystroke, CmdError> {
    let a = app.clone();
    with_session(app, doc, move |_, s| {
        let st = a.state::<ScriptState>();
        st.with(doc, |d| {
            Ok(match d.running(s)? {
                Some(js) => js.keystroke(s, id, &value, &change),
                None => Keystroke { rc: true, change },
            })
        })
    })
    .await
}

/// Commits a field's value: through its scripts when they may run, else as a plain fill.
#[tauri::command]
pub async fn field_commit(
    app: tauri::AppHandle,
    doc: DocId,
    id: (u32, u16),
    value: FieldValue,
) -> Result<ScriptChanged, CmdError> {
    let a = app.clone();
    with_session(app, doc, move |engine, s| {
        let st = a.state::<ScriptState>();
        let c = st.with(doc, |d| -> Result<_, CmdError> {
            Ok(match d.running(s)? {
                Some(js) => Some(js.commit(s, id, value.clone())?),
                None => None,
            })
        })?;
        match c {
            Some(c) => done(engine, doc, s, c),
            None => {
                let eff = s.set_field(id, value.clone())?;
                Ok(ScriptChanged {
                    changed: show_effect(engine, doc, s, eff)?,
                    ok: true,
                    message: None,
                    fields: vec![ChangedField { id, value, shown: None }],
                    effects: Effects::default(),
                })
            }
        }
    })
    .await
}

/// Presses a push button with a script.
#[tauri::command]
pub async fn field_button(app: tauri::AppHandle, doc: DocId, id: (u32, u16)) -> Result<ScriptChanged, CmdError> {
    let a = app.clone();
    with_session(app, doc, move |engine, s| {
        let st = a.state::<ScriptState>();
        let c = st.with(doc, |d| -> Result<_, CmdError> {
            Ok(match d.running(s)? {
                Some(js) => js.button(s, id)?,
                None => edits_craft::script::Commit { ok: true, ..Default::default() },
            })
        })?;
        done(engine, doc, s, c)
    })
    .await
}

/// The shown text of fields whose file values a format changes, when scripts may run.
pub(crate) fn shown_texts(app: &tauri::AppHandle, doc: DocId, s: &mut Session) -> HashMap<(u32, u16), String> {
    let st = app.state::<ScriptState>();
    st.with(doc, |d| match d.running(s) {
        Ok(Some(js)) => js.shown(s).into_iter().collect(),
        _ => HashMap::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docs::PerDoc;

    #[test]
    fn script_state_per_doc_closed_removes_entry() {
        let st = ScriptState::default();
        st.touch(7);
        assert!(st.has_doc(7));
        PerDoc::closed(&st, 7);
        assert!(!st.has_doc(7));
    }

    #[test]
    fn zone_marks_internet_files() {
        let dir = std::env::temp_dir().join(format!("edits-zone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.pdf");
        std::fs::write(&p, b"%PDF").unwrap();
        assert!(!from_internet(&p));
        let mut ads = p.as_os_str().to_owned();
        ads.push(":Zone.Identifier");
        std::fs::write(&ads, "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        assert!(from_internet(&p));
        std::fs::write(&ads, "[ZoneTransfer]\r\nZoneId=1\r\n").unwrap();
        assert!(!from_internet(&p), "the local intranet is not the internet");
    }

    #[test]
    fn closed_removes_script_entry_and_is_idempotent() {
        let st = ScriptState::default();
        let doc: DocId = 42;
        st.with(doc, |d| d.allowed = Some(true));
        assert!(st.0.lock().unwrap().contains_key(&doc));
        st.closed(doc);
        assert!(!st.0.lock().unwrap().contains_key(&doc));
        st.closed(doc);
    }
}
