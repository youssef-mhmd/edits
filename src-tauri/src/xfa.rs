//! Dynamic XFA forms (M25): such a file opens as a converted copy, laid out
//! by `edits_craft::xfa` in a worker process. Copies live in
//! `<data dir>/xfa`, named by the original's path, size and time, so the
//! same file opened again (after a crash, say) gets the same copy and its
//! recovery file. A copy goes when its document closes; copies left behind
//! go after a week.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use edits_core::DocId;
use edits_craft::xfa::Report;
use serde::Serialize;

/// Copies older than this are removed on start.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);

static DIR: OnceLock<PathBuf> = OnceLock::new();

/// One conversion at a time: a tab and an agent opening the same form
/// would otherwise write the same copy together.
static PREPARE: Mutex<()> = Mutex::new(());

/// Sets where copies go and removes old ones.
pub fn set_dir(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    sweep(&dir, SystemTime::now());
    let _ = DIR.set(dir);
}

pub(crate) fn dir() -> PathBuf {
    DIR.get().cloned().unwrap_or_else(|| std::env::temp_dir().join("edits-xfa"))
}

/// A converted form as the front end and agents see it.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
pub struct XfaOpened {
    pub copy: String,
    pub pages: usize,
    pub fields: usize,
    pub warnings: Vec<String>,
}

/// The copy of `original` in `dir`: the same for the same path, size and
/// modified time.
pub fn copy_path(dir: &Path, original: &Path) -> std::io::Result<PathBuf> {
    let m = std::fs::metadata(original)?;
    let when = m.modified()?.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let key = format!("{}|{}|{when}", original.display().to_string().to_lowercase(), m.len());
    let h = key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    Ok(dir.join(format!("{h:016x}.pdf")))
}

/// What converting gave, kept beside the copy for when it is used again.
fn report_path(copy: &Path) -> PathBuf {
    copy.with_extension("json")
}

/// Removes copies (and their reports) last changed before `now - KEEP`.
pub fn sweep(dir: &Path, now: SystemTime) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    for e in list.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| now.duration_since(t).is_ok_and(|d| d > KEEP));
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Converts `original` if it is a dynamic XFA form: its copy in `dir`,
/// reused when there is one. `Ok(None)`: not a dynamic XFA form (checked
/// first from the catalog alone, so other files cost one read).
pub fn prepare(dir: &Path, original: &Path, password: &str) -> Result<Option<XfaOpened>, String> {
    let quick = edits_edit::pdf::FileSource::open(original)
        .ok()
        .and_then(|src| edits_edit::pdf::PdfFile::open_with_password(src, password.as_bytes()).ok())
        .is_some_and(|f| edits_edit::forms::has_xfa(&f));
    if !quick {
        return Ok(None);
    }
    let _one = PREPARE.lock().unwrap_or_else(|e| e.into_inner());
    let copy = copy_path(dir, original).map_err(|e| e.to_string())?;
    let opened = |r: Report| XfaOpened {
        copy: copy.display().to_string(),
        pages: r.pages,
        fields: r.fields,
        warnings: r.warnings,
    };
    if copy.exists()
        && let Some(r) = std::fs::read(report_path(&copy)).ok().and_then(|b| serde_json::from_slice::<Report>(&b).ok())
    {
        return Ok(Some(opened(r)));
    }
    let _ = std::fs::create_dir_all(dir);
    let Some(r) = edits_craft::xfa_worker::convert(original, password, &copy)? else { return Ok(None) };
    if let Ok(b) = serde_json::to_vec(&r) {
        let _ = std::fs::write(report_path(&copy), b);
    }
    Ok(Some(opened(r)))
}

/// [`prepare`] in edits' own folder, off the async runtime.
pub async fn prepare_here(original: PathBuf, password: String) -> Result<Option<XfaOpened>, String> {
    tauri::async_runtime::spawn_blocking(move || prepare(&dir(), &original, &password))
        .await
        .map_err(|e| e.to_string())?
}

/// Copies open as documents, by document.
#[derive(Clone, Default)]
pub struct XfaState(Arc<Mutex<HashMap<DocId, PathBuf>>>);

impl XfaState {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<DocId, PathBuf>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A document was opened from `path`: if it is a copy, it is removed
    /// when the document closes.
    pub fn opened(&self, doc: DocId, path: &Path) {
        if path.parent() == Some(dir().as_path()) {
            self.lock().insert(doc, path.to_path_buf());
        }
    }

    #[cfg(test)]
    pub fn is_tracking(&self, doc: DocId) -> bool {
        self.lock().contains_key(&doc)
    }
}

impl crate::docs::PerDoc for XfaState {
    /// After the engine let go of the file: the copy goes, unless another
    /// document (a tab and an agent's silent open) still has it.
    fn closed(&self, doc: DocId) {
        let copy = {
            let mut m = self.lock();
            m.remove(&doc).filter(|c| !m.values().any(|o| o == c))
        };
        if let Some(c) = copy {
            let _ = std::fs::remove_file(&c);
            let _ = std::fs::remove_file(report_path(&c));
        }
    }
}

/// Converts the open document `doc` if it is a dynamic XFA form; the front
/// end then opens the copy in its tab.
#[tauri::command]
pub async fn xfa_open(
    edits: tauri::State<'_, crate::edit::EditState>,
    doc: DocId,
) -> Result<Option<XfaOpened>, String> {
    let Ok(snap) = edits.export_snapshot(doc) else { return Ok(None) };
    prepare_here(snap.path, snap.password).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docs::PerDoc;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("edits-app-xfa-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn copy_path_is_stable() {
        let d = temp("stable");
        let f = d.join("form.pdf");
        std::fs::write(&f, b"one").unwrap();
        let a = copy_path(&d, &f).unwrap();
        assert_eq!(a, copy_path(&d, &f).unwrap());
        assert_eq!(a.parent(), Some(d.as_path()));
        std::fs::write(&f, b"three").unwrap();
        assert_ne!(a, copy_path(&d, &f).unwrap(), "a changed file gets a new copy");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sweep_keeps_new_copies() {
        let d = temp("sweep");
        let f = d.join("0123456789abcdef.pdf");
        std::fs::write(&f, b"x").unwrap();
        sweep(&d, SystemTime::now());
        assert!(f.exists());
        sweep(&d, SystemTime::now() + KEEP + Duration::from_secs(60));
        assert!(!f.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn plain_files_are_not_converted_and_forms_are_reused() {
        let d = temp("prepare");
        let plain = d.join("plain.pdf");
        std::fs::write(&plain, edits_edit::blank_pdf(595.0, 842.0, 1, None)).unwrap();
        assert_eq!(prepare(&d, &plain, "").unwrap(), None);
        let form = d.join("form.pdf");
        std::fs::write(&form, edits_craft::xfa::samples::shell(&edits_craft::xfa::samples::fields_xdp())).unwrap();
        let a = prepare(&d, &form, "").unwrap().expect("converted");
        assert!(Path::new(&a.copy).exists() && a.fields >= 3);
        let b = prepare(&d, &form, "").unwrap().expect("reused");
        assert_eq!(a, b);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_shared_copy_stays_until_its_last_document_closes() {
        let _ = std::fs::create_dir_all(dir());
        let copy = dir().join("shared-test.pdf");
        std::fs::write(&copy, b"x").unwrap();
        let st = XfaState::default();
        st.opened(9001, &copy);
        st.opened(9002, &copy);
        PerDoc::closed(&st, 9001);
        assert!(copy.exists(), "the other document still reads it");
        PerDoc::closed(&st, 9002);
        assert!(!copy.exists());
    }

    #[test]
    fn the_same_form_converted_twice_at_once() {
        let d = temp("twice");
        let form = d.join("form.pdf");
        std::fs::write(&form, edits_craft::xfa::samples::shell(&edits_craft::xfa::samples::rows_xdp(60))).unwrap();
        let runs: Vec<_> = (0..4)
            .map(|_| {
                let (d, form) = (d.clone(), form.clone());
                std::thread::spawn(move || prepare(&d, &form, ""))
            })
            .collect();
        let got: Vec<_> = runs.into_iter().map(|r| r.join().unwrap()).collect();
        for g in &got {
            assert_eq!(g.as_ref().map(|x| x.as_ref().map(|x| x.fields)), Ok(Some(185)), "{got:?}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
