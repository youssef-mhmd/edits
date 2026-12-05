//! Protecting a document with passwords and permissions, and taking
//! protection away (PRD 5.8). Both write the whole file anew, so no copy of
//! it stays readable in the other form, and the session starts again from
//! the written file.

use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{EditError, Session};
use crate::pdf::copy::Security;
use crate::pdf::crypt::{Permissions, permissions_of, protect};
use crate::pdf::object::Obj;

/// What a save written anew does to the file's protection.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Protection {
    /// No password and no permissions.
    Remove,
    /// AES-256. An empty `user` password opens the file without one, with
    /// `permissions` applied; `owner` lifts them (the user password when
    /// empty).
    Set { user: String, owner: String, permissions: Permissions },
}

/// How the document is protected now.
#[derive(Debug, Clone, Serialize)]
pub struct SecurityInfo {
    pub encrypted: bool,
    /// It took a password to open.
    pub password: bool,
    /// "AES-256", "AES-128", "RC4" or "" for none.
    pub method: String,
    pub permissions: Permissions,
}

fn random(b: &mut [u8]) {
    if getrandom::fill(b).is_err() {
        // No system source: a time-seeded fallback still gives a working
        // (if weaker) key rather than a failed save.
        let mut x = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
        for v in b {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *v = x as u8;
        }
    }
}

impl Session {
    pub fn security(&self) -> SecurityInfo {
        let enc = self.base.trailer.get(b"Encrypt").and_then(|e| self.base.resolve(e).ok());
        let Some(enc) = enc.as_ref().and_then(Obj::as_dict) else {
            return SecurityInfo {
                encrypted: false,
                password: false,
                method: String::new(),
                permissions: Permissions::default(),
            };
        };
        let v = enc.get(b"V").and_then(Obj::as_int).unwrap_or(0);
        let cfm = enc
            .get(b"CF")
            .and_then(Obj::as_dict)
            .and_then(|cf| cf.get(enc.name(b"StmF").unwrap_or(b"StdCF")))
            .and_then(Obj::as_dict)
            .and_then(|c| c.name(b"CFM"))
            .map(<[u8]>::to_vec);
        let method = match (v, cfm.as_deref()) {
            (5, _) | (_, Some(b"AESV3")) => "AES-256",
            (_, Some(b"AESV2")) => "AES-128",
            _ => "RC4",
        };
        SecurityInfo {
            encrypted: true,
            password: !self.password.is_empty(),
            method: method.into(),
            permissions: permissions_of(enc),
        }
    }

    /// Writes the document, with its unsaved changes, to `target` anew and
    /// protected as `p` says, and starts again from that file. Returns the
    /// bytes written.
    pub fn save_protected(&mut self, target: &Path, p: &Protection) -> Result<u64, EditError> {
        let (security, password) = match p {
            Protection::Remove => (Security::Remove, String::new()),
            Protection::Set { user, owner, permissions } => {
                let owner = if owner.is_empty() { user } else { owner };
                if owner.is_empty() {
                    return Err(EditError::Pages("a password is needed".into()));
                }
                let (dict, crypt) = protect(user, owner, *permissions, &mut random).map_err(|_| {
                    EditError::Pages(
                        "this password cannot be used: it mixes right-to-left and left-to-right letters, or has characters passwords may not have".into(),
                    )
                })?;
                let mut id = vec![0u8; 16];
                random(&mut id);
                // Reopened with the owner password: it opens every file.
                (Security::New { dict, crypt, id }, owner.clone())
            }
        };
        // A block open for typing is never written with its hole.
        self.drop_live();
        self.rebuild()?;
        let tail = self.tail.clone().unwrap_or_else(|| Arc::new(Vec::new()));
        let len = self.write_whole_as(tail, target, &security)?;
        *self = Session::open_with_password(target, &password)?;
        self.layout_changed = true;
        Ok(len)
    }

    /// The password the session opens its file with.
    pub fn password(&self) -> &str {
        &self.password
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::crypt::Permissions;

    fn tiny(dir: &Path) -> std::path::PathBuf {
        let p = dir.join("tiny.pdf");
        std::fs::write(&p, crate::pdf::write::tiny_pdf()).unwrap();
        p
    }

    #[test]
    fn protect_then_remove() {
        let dir = std::env::temp_dir().join(format!("edits-protect-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = tiny(&dir);
        let mut s = Session::open(&src).unwrap();
        assert!(!s.security().encrypted);
        let perms = Permissions { copy: false, ..Permissions::default() };
        let out = dir.join("locked.pdf");
        s.save_protected(&out, &Protection::Set { user: "abc".into(), owner: "".into(), permissions: perms }).unwrap();
        let info = s.security();
        assert!(info.encrypted && info.password);
        assert_eq!(info.method, "AES-256");
        assert_eq!(info.permissions, perms);
        assert!(Session::open(&out).is_err());
        assert_eq!(Session::open_with_password(&out, "abc").unwrap().page_count().unwrap(), 1);
        // Saving keeps it protected; removing writes it plain.
        s.save(&out).unwrap();
        assert!(Session::open(&out).is_err());
        s.save_protected(&out, &Protection::Remove).unwrap();
        assert!(!s.security().encrypted);
        assert_eq!(Session::open(&out).unwrap().page_count().unwrap(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn permissions_only() {
        let dir = std::env::temp_dir().join(format!("edits-perms-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = tiny(&dir);
        let mut s = Session::open(&src).unwrap();
        let perms = Permissions { print: false, print_high: false, ..Permissions::default() };
        s.save_protected(&src, &Protection::Set { user: "".into(), owner: "boss".into(), permissions: perms }).unwrap();
        // Opens without a password, but is protected.
        let t = Session::open(&src).unwrap();
        assert!(t.security().encrypted);
        assert!(!t.security().password);
        assert_eq!(t.security().permissions, perms);
        let none = Protection::Set { user: "".into(), owner: "".into(), permissions: perms };
        assert!(s.save_protected(&src, &none).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
