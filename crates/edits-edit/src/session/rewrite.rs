//! Whole-file rewrite pipeline (arch-05): one path for protect, redact, clean,
//! compress, and deleted-page saves.
//!
//! Every whole-file rewrite opens `PdfFile<Layered>` on `(base, tail)` in
//! memory, runs its pass without writing an intermediate file to `target`,
//! streams the rewritten PDF through `edits_edit::atomic`, and reopens the
//! session through one `Session::reopen`.

use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Arc;

use super::{
    Clean, Cleaned, CompressLevel, Compressed, EditError, Protection, Redacted, Session, clean, compress, protect,
    redact,
};
use crate::atomic::{AtomicOutcome, write_atomic_maybe, write_atomic_with};
use crate::pdf::copy::{self, Options, Security};
use crate::pdf::{FileSource, Layered, Obj, PdfFile, Ref, Source, write};

/// A whole-file rewrite operation performed by [`Session::rewrite_to`].
pub enum Rewrite<'a> {
    Protect(&'a Protection),
    Redact,
    Clean(&'a Clean),
    Compress(CompressLevel),
}

/// The feature-specific outcome of [`Session::rewrite_to`].
#[derive(Debug)]
pub enum Rewritten {
    Protected(u64),
    Redacted(Redacted),
    Cleaned(Cleaned),
    Compressed(Compressed),
}

impl Session {
    /// Replaces this session with one opened on `target` using `password`.
    pub(super) fn reopen(&mut self, target: &Path, password: &str) -> Result<(), EditError> {
        *self = Session::open_with_password(target, password)?;
        Ok(())
    }

    /// Opens the session's base file layered with `tail`, decrypted with the
    /// session's password, without writing anything to disk.
    pub(super) fn layered_file(&self, tail: Arc<Vec<u8>>) -> Result<PdfFile<Layered>, EditError> {
        let src = Layered::new(Arc::new(FileSource::open(&self.path)?), tail);
        Ok(PdfFile::open_with_password(src, self.password.as_bytes())?)
    }

    /// The document as on screen (the file with the unsaved update on top),
    /// decrypted with the session's password. Nothing is copied.
    pub fn shown(&self) -> Result<PdfFile<Layered>, EditError> {
        self.layered_file(self.tail.clone().unwrap_or_default())
    }

    /// The document as on screen as bytes: the file with the unsaved update
    /// appended, as saving would write it.
    pub fn shown_bytes(&self) -> Result<Vec<u8>, EditError> {
        let mut data = std::fs::read(&self.path)?;
        if let Some(tail) = &self.tail {
            data.extend_from_slice(tail);
        }
        Ok(data)
    }

    /// Rewrites `f` to `target` atomically via `copy::rewrite_with`.
    pub(super) fn write_whole_file<S: Source>(
        f: &PdfFile<S>,
        target: &Path,
        opts: &mut Options<'_>,
    ) -> Result<u64, EditError> {
        write_atomic_with(target, |file| -> Result<u64, EditError> {
            let mut w = BufWriter::new(file);
            let n = copy::rewrite_with(f, &mut w, opts)?;
            w.flush()?;
            Ok(n)
        })
    }

    /// Rewrites the base file plus `tail` to `target` as a fresh PDF,
    /// keeping existing protection.
    pub(super) fn write_whole(&self, tail: Arc<Vec<u8>>, target: &Path) -> Result<u64, EditError> {
        let f = self.layered_file(tail)?;
        let mut opts = Options { security: &Security::Keep, filter: None, info: true, pack: false };
        Self::write_whole_file(&f, target, &mut opts)
    }

    /// Runs a whole-file rewrite (`protect`, `redact`, `clean`, or `compress`)
    /// directly from the in-memory `Layered` document, writes `target`
    /// atomically, and reopens the session on `target`.
    ///
    /// On failure (including empty redaction marks or invalid passwords),
    /// nothing is written to `target` and the session stays on its original
    /// file with its undo history intact.
    pub fn rewrite_to(&mut self, target: &Path, rewrite: Rewrite<'_>) -> Result<Rewritten, EditError> {
        // Validate protection inputs before touching live state or disk.
        let protect_spec = match rewrite {
            Rewrite::Protect(p) => Some(protect::build_security(p)?),
            _ => None,
        };
        let before = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        let dirty = self.status().dirty || self.pages_changed();
        // A block open for typing is never written with its hole.
        self.drop_live();
        self.rebuild()?;
        let tail = self.tail.clone().unwrap_or_default();
        let f = self.layered_file(tail.clone())?;

        match rewrite {
            Rewrite::Protect(_) => {
                let (security, new_pw) = protect_spec.expect("validated above");
                let mut opts = Options { security: &security, filter: None, info: true, pack: false };
                let n = Self::write_whole_file(&f, target, &mut opts)?;
                self.reopen(target, &new_pw)?;
                Ok(Rewritten::Protected(n))
            }
            Rewrite::Redact => {
                let (objects, report) = redact::redact_objects(&f)?;
                if report.marks == 0 {
                    return Err(EditError::Pages("there are no redaction marks to apply".into()));
                }
                let redact_tail = write::update(&f, &objects);
                let mut combined = Vec::with_capacity(tail.as_slice().len() + redact_tail.len());
                combined.extend_from_slice(tail.as_slice());
                combined.extend_from_slice(&redact_tail);
                let f2 = self.layered_file(Arc::new(combined))?;
                let mut opts = Options { security: &Security::Keep, filter: None, info: true, pack: false };
                Self::write_whole_file(&f2, target, &mut opts)?;
                let pw = self.password.clone();
                self.reopen(target, &pw)?;
                Ok(Rewritten::Redacted(report))
            }
            Rewrite::Clean(c) => {
                let mut rep = Cleaned::default();
                let mut filter = |_: Ref, o: &mut Obj, resolve: &dyn Fn(&Obj) -> Option<Obj>| {
                    clean::clean_obj(c, o, resolve, &mut rep)
                };
                let mut opts =
                    Options { security: &Security::Keep, filter: Some(&mut filter), info: !c.metadata, pack: false };
                Self::write_whole_file(&f, target, &mut opts)?;
                if c.metadata && clean::has_info(&f) {
                    rep.metadata += 1;
                }
                let pw = self.password.clone();
                self.reopen(target, &pw)?;
                Ok(Rewritten::Cleaned(rep))
            }
            Rewrite::Compress(level) => {
                let mut rep = Compressed { before, ..Default::default() };
                let pack = !compress::is_pdfa1(&f);
                let mut filter = |_: Ref, o: &mut Obj, resolve: &dyn Fn(&Obj) -> Option<Obj>| {
                    compress::compress_obj(level, o, resolve, &mut rep)
                };
                let mut opts = Options { security: &Security::Keep, filter: Some(&mut filter), info: true, pack };
                // A clean file that would not shrink is kept as it was without touching target.
                let written = write_atomic_maybe(target, |file| -> Result<AtomicOutcome<Option<u64>>, EditError> {
                    let mut w = BufWriter::new(file);
                    let after = copy::rewrite_with(&f, &mut w, &mut opts)?;
                    w.flush()?;
                    if !dirty && after >= before {
                        Ok(AtomicOutcome::Abort(None))
                    } else {
                        Ok(AtomicOutcome::Commit(Some(after)))
                    }
                })?;
                match written {
                    Some(after) => rep.after = after,
                    None => {
                        if !super::same_file(target, &self.path) {
                            write_atomic_with(target, |file| -> Result<(), EditError> {
                                let mut src = std::fs::File::open(&self.path)?;
                                std::io::copy(&mut src, file)?;
                                Ok(())
                            })?;
                        }
                        rep = Compressed { before, after: before, ..Default::default() };
                    }
                }
                let pw = self.password.clone();
                self.reopen(target, &pw)?;
                Ok(Rewritten::Compressed(rep))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atomic::temp_path_for;
    use crate::model::{Annot, Kind};
    use crate::pdf::crypt::Permissions;
    use crate::session::Properties;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("edits-rewrite-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn text_pdf() -> Vec<u8> {
        crate::content::tests::pdf_with(
            b"BT /F1 12 Tf 72 720 Td (Secret) Tj 0 -30 Td (Public) Tj ET",
            crate::content::tests::HELV,
        )
    }

    #[test]
    fn layered_file_reads_unsaved_tail_objects() {
        let dir = scratch("layered");
        let src = dir.join("doc.pdf");
        std::fs::write(&src, crate::pdf::write::tiny_pdf()).unwrap();
        let mut s = Session::open(&src).unwrap();
        let mut a = Annot::new(0, Kind::Note);
        a.rect = [10.0, 10.0, 30.0, 30.0];
        a.contents = "unsaved note".into();
        s.add(a).unwrap();
        let f = s.layered_file(s.tail().unwrap()).unwrap();
        // A Note carries its paired Popup annotation too.
        assert_eq!(f.page_annots(0).unwrap().2.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn layered_file_opens_protected_session_with_unsaved_edit() {
        let dir = scratch("layered-pw");
        let src = dir.join("doc.pdf");
        std::fs::write(&src, crate::pdf::write::tiny_pdf()).unwrap();
        let mut s = Session::open(&src).unwrap();
        s.save_protected(
            &src,
            &Protection::Set { user: "pw".into(), owner: "".into(), permissions: Permissions::default() },
        )
        .unwrap();
        let mut a = Annot::new(0, Kind::Note);
        a.rect = [10.0, 10.0, 30.0, 30.0];
        a.contents = "secret note".into();
        s.add(a).unwrap();
        let f = s.layered_file(s.tail().unwrap()).unwrap();
        // A Note carries its paired Popup annotation too.
        assert_eq!(f.page_annots(0).unwrap().2.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shown_and_shown_bytes_include_unsaved_tail_and_decrypt_with_password() {
        let dir = scratch("shown");
        let src = dir.join("doc.pdf");
        std::fs::write(&src, crate::pdf::write::tiny_pdf()).unwrap();
        let mut s = Session::open(&src).unwrap();
        s.save_protected(
            &src,
            &Protection::Set { user: "pw".into(), owner: "".into(), permissions: Permissions::default() },
        )
        .unwrap();
        assert_eq!(s.shown_bytes().unwrap(), std::fs::read(&src).unwrap(), "no update: the file itself");
        assert!(s.shown().is_ok(), "no update: the file itself, decrypted");
        let mut a = Annot::new(0, Kind::Note);
        a.rect = [10.0, 10.0, 30.0, 30.0];
        a.contents = "unsaved note".into();
        s.add(a).unwrap();
        let mut want = std::fs::read(&src).unwrap();
        want.extend_from_slice(&s.tail().unwrap());
        assert_eq!(s.shown_bytes().unwrap(), want);
        // A Note carries its paired Popup annotation too.
        assert_eq!(s.shown().unwrap().page_annots(0).unwrap().2.len(), 2);
        let opened = PdfFile::open_with_password(s.shown_bytes().unwrap(), b"pw").unwrap();
        assert_eq!(opened.page_annots(0).unwrap().2.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_or_empty_redaction_never_writes_target() {
        let dir = scratch("empty-redact");
        let orig = dir.join("orig.pdf");
        let out = dir.join("redacted.pdf");
        std::fs::write(&orig, text_pdf()).unwrap();
        let mut s = Session::open(&orig).unwrap();
        let mut note = Annot::new(0, Kind::Note);
        note.rect = [10.0, 10.0, 30.0, 30.0];
        note.contents = "unsaved".into();
        s.add(note).unwrap();
        assert!(s.apply_redactions(&out).is_err());
        assert!(!out.exists(), "failed redaction must not write target");
        assert!(!temp_path_for(&out).exists());
        assert_eq!(s.path(), orig.as_path());
        assert!(s.status().dirty);
        assert!(s.status().can_undo);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dirty_session_redacts_on_layered_without_touching_source() {
        let dir = scratch("dirty-redact");
        let orig = dir.join("orig.pdf");
        let out = dir.join("out.pdf");
        std::fs::write(&orig, text_pdf()).unwrap();
        let orig_bytes = std::fs::read(&orig).unwrap();

        let mut s = Session::open(&orig).unwrap();
        // Insert a second page, then delete it so page order is dirty too,
        // and add a Redact mark over "Secret" without ever saving.
        s.insert_blank(1, 612.0, 792.0, 1).unwrap();
        s.delete_pages(&[1]).unwrap();
        let mut mark = Annot::new(0, Kind::Redact);
        mark.rect = [65.0, 712.0, 140.0, 738.0];
        s.add(mark).unwrap();

        let rep = s.apply_redactions(&out).unwrap();
        assert_eq!(rep.marks, 1);
        assert!(rep.glyphs >= 6);
        assert_eq!(std::fs::read(&orig).unwrap(), orig_bytes, "original file must stay untouched");
        assert_eq!(s.path(), out.as_path());
        assert_eq!(s.page_count().unwrap(), 1);
        let out_bytes = std::fs::read(&out).unwrap();
        assert!(!out_bytes.windows(6).any(|w| w == b"Secret"));
        let f = PdfFile::open(FileSource::open(&out).unwrap()).unwrap();
        let pc = crate::content::page_content(&f, 0).unwrap();
        let text: String = pc
            .elements
            .iter()
            .filter_map(|e| match e {
                crate::content::Element::Text(t) => Some(t.glyphs.iter().map(|g| g.text.as_str()).collect::<String>()),
                _ => None,
            })
            .collect();
        assert!(!text.contains("Secret"), "decoded text still had Secret: {text}");
        assert!(text.contains("Public"), "decoded text lost Public: {text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn protected_dirty_session_redacts_and_stays_encrypted() {
        let dir = scratch("protected-redact");
        let orig = dir.join("locked.pdf");
        let out = dir.join("out.pdf");
        std::fs::write(&orig, text_pdf()).unwrap();
        let mut s = Session::open(&orig).unwrap();
        s.save_protected(
            &orig,
            &Protection::Set { user: "pw".into(), owner: "".into(), permissions: Permissions::default() },
        )
        .unwrap();
        let mut mark = Annot::new(0, Kind::Redact);
        mark.rect = [65.0, 712.0, 140.0, 738.0];
        s.add(mark).unwrap();

        let rep = s.apply_redactions(&out).unwrap();
        assert_eq!(rep.marks, 1);
        assert!(Session::open(&out).is_err(), "redacted file must stay encrypted");
        let reopened = Session::open_with_password(&out, "pw").unwrap();
        assert!(reopened.security().encrypted);
        let out_bytes = std::fs::read(&out).unwrap();
        assert!(!out_bytes.windows(6).any(|w| w == b"Secret"));
        let f = PdfFile::open_with_password(FileSource::open(&out).unwrap(), b"pw").unwrap();
        let pc = crate::content::page_content(&f, 0).unwrap();
        let text: String = pc
            .elements
            .iter()
            .filter_map(|e| match e {
                crate::content::Element::Text(t) => Some(t.glyphs.iter().map(|g| g.text.as_str()).collect::<String>()),
                _ => None,
            })
            .collect();
        assert!(!text.contains("Secret"), "decoded text still had Secret: {text}");
        assert!(text.contains("Public"), "decoded text lost Public: {text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clean_strips_unsaved_properties_without_intermediate_save() {
        let dir = scratch("clean-dirty");
        let orig = dir.join("orig.pdf");
        let out = dir.join("cleaned.pdf");
        std::fs::write(&orig, crate::content::tests::pdf_with(b"", crate::content::tests::HELV)).unwrap();
        let orig_bytes = std::fs::read(&orig).unwrap();

        let mut s = Session::open(&orig).unwrap();
        s.set_properties(Properties { title: "TopSecretTitle".into(), ..Default::default() }).unwrap();
        let rep = s
            .save_cleaned(&out, &Clean { metadata: true, attachments: false, scripts: false, comments: false })
            .unwrap();
        assert_eq!(std::fs::read(&orig).unwrap(), orig_bytes, "original file must stay untouched");
        assert!(rep.metadata >= 1, "unsaved /Info must be counted when stripped");
        let out_bytes = std::fs::read(&out).unwrap();
        assert!(!out_bytes.windows(14).any(|w| w == b"TopSecretTitle"));
        let f = PdfFile::open(FileSource::open(&out).unwrap()).unwrap();
        assert!(f.trailer.get(b"Info").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compress_not_smaller_leaves_no_temp_and_keeps_original() {
        let dir = scratch("compress-noop");
        let orig = dir.join("tiny.pdf");
        let out = dir.join("copy.pdf");
        std::fs::write(&orig, crate::pdf::write::tiny_pdf()).unwrap();
        let mut s = Session::open(&orig).unwrap();
        // First compress packs objects; the resulting file cannot shrink further.
        s.save_compressed(&orig, CompressLevel::Small).unwrap();
        let packed_bytes = std::fs::read(&orig).unwrap();
        let packed_len = packed_bytes.len() as u64;

        let rep = s.save_compressed(&orig, CompressLevel::Small).unwrap();
        assert_eq!(rep, Compressed { before: packed_len, after: packed_len, pictures: 0, streams: 0 });
        assert_eq!(std::fs::read(&orig).unwrap(), packed_bytes);
        assert!(!temp_path_for(&orig).exists());

        let rep2 = s.save_compressed(&out, CompressLevel::Small).unwrap();
        assert_eq!(rep2, Compressed { before: packed_len, after: packed_len, pictures: 0, streams: 0 });
        assert_eq!(std::fs::read(&out).unwrap(), packed_bytes);
        assert!(!temp_path_for(&out).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
