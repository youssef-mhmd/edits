//! Atomic file writes through a temporary sibling file and rename.
//!
//! Every persistent write (PDF saves, rewrites, recovery snapshots, Word
//! documents, writer documents, exported data, print layouts) routes through
//! this module so a crash or error never leaves a half-written target file or
//! a stale temporary file behind.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Whether a [`write_atomic_maybe`] closure wants the temp file renamed into
/// place or discarded.
pub enum AtomicOutcome<T> {
    /// Flush, `sync_all`, and rename the temp file over the target.
    Commit(T),
    /// Discard the temp file and leave any existing target untouched.
    Abort(T),
}

/// Where a save of `path` is written before it replaces `path`, so a crash
/// leaves either the old file or the new one, never half of one.
pub fn temp_path_for(path: &Path) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "document.pdf".into());
    path.with_file_name(format!(".{name}.edits-saving"))
}

/// Writes to `target` via `temp_path_for(target)`: creates the temp file, runs
/// `f`, and on `Commit` syncs and renames into place; on `Abort` or `Err`,
/// removes the temp file and leaves `target` untouched.
pub fn write_atomic_maybe<T, E: From<std::io::Error>>(
    target: &Path,
    f: impl FnOnce(&mut File) -> Result<AtomicOutcome<T>, E>,
) -> Result<T, E> {
    let tmp = temp_path_for(target);
    let result = (|| -> Result<T, E> {
        let mut file = File::create(&tmp)?;
        match f(&mut file)? {
            AtomicOutcome::Commit(v) => {
                file.flush()?;
                file.sync_all()?;
                drop(file);
                std::fs::rename(&tmp, target)?;
                Ok(v)
            }
            AtomicOutcome::Abort(v) => {
                drop(file);
                let _ = std::fs::remove_file(&tmp);
                Ok(v)
            }
        }
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Writes to `target` atomically via a closure over the open temp [`File`].
pub fn write_atomic_with<T, E: From<std::io::Error>>(
    target: &Path,
    f: impl FnOnce(&mut File) -> Result<T, E>,
) -> Result<T, E> {
    write_atomic_maybe(target, |file| f(file).map(AtomicOutcome::Commit))
}

/// Writes `bytes` to `target` atomically via a temp sibling file and rename.
pub fn write_atomic(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with(target, |file| file.write_all(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("edits-atomic-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn write_atomic_replaces_existing_file_and_leaves_no_temp() {
        let dir = scratch("replace");
        let target = dir.join("doc.pdf");
        write_atomic(&target, b"version-1").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"version-1");
        write_atomic(&target, b"version-2").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"version-2");
        assert!(!temp_path_for(&target).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_atomic_cleans_up_temp_on_error() {
        let dir = scratch("error");
        let target = dir.join("doc.pdf");
        write_atomic(&target, b"original").unwrap();
        let err: std::io::Result<()> = write_atomic_with(&target, |file| {
            file.write_all(b"partial")?;
            Err(std::io::Error::other("boom"))
        });
        assert!(err.is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"original");
        assert!(!temp_path_for(&target).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_atomic_maybe_abort_keeps_target_and_removes_temp() {
        let dir = scratch("abort");
        let target = dir.join("doc.pdf");
        write_atomic(&target, b"original").unwrap();
        let res: std::io::Result<u32> = write_atomic_maybe(&target, |file| {
            file.write_all(b"discarded")?;
            Ok(AtomicOutcome::Abort(42))
        });
        assert_eq!(res.unwrap(), 42);
        assert_eq!(std::fs::read(&target).unwrap(), b"original");
        assert!(!temp_path_for(&target).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
