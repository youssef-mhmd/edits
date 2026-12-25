//! Unified command error type for Tauri commands.
//!
//! Serialises as `{ code, message }`: `message` is the sentence for the
//! reader (`Display`), `code` says what kind of failure it was, so the front
//! end never matches on wording (`ui/src/api.ts` `CmdError`).

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum CmdError {
    #[error(transparent)]
    Edit(#[from] edits_edit::EditError),
    #[error(transparent)]
    Pdf(#[from] edits_edit::pdf::PdfError),
    #[error(transparent)]
    Engine(#[from] edits_core::EngineError),
    #[error(transparent)]
    Craft(#[from] edits_craft::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Msg(String),
    /// A refusal the front end tells apart by its code.
    #[error("{1}")]
    Coded(ErrorCode, String),
}

/// What kind of failure a [`CmdError`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The file needs a password (or a different one) to open.
    PasswordRequired,
    WrongPassword,
    Cancelled,
    /// A PDF command on a Word tab.
    NotPdf,
    /// Writing the file anew would break its signatures.
    Signed,
    /// The reader has a paragraph open in that tab.
    Busy,
    /// No such document, page or annotation.
    NotFound,
    /// The file or the request cannot be used (damaged, out of range).
    Invalid,
    Io,
    /// The engine or a library failed.
    Internal,
    /// Any other refusal, told by its message.
    Other,
}

impl CmdError {
    pub fn coded(code: ErrorCode, message: impl Into<String>) -> Self {
        CmdError::Coded(code, message.into())
    }

    pub fn code(&self) -> ErrorCode {
        use edits_core::EngineError as E;
        match self {
            CmdError::Edit(e) => edit_code(e),
            CmdError::Pdf(e) => pdf_code(e),
            CmdError::Engine(e) => match e {
                E::PasswordRequired => ErrorCode::PasswordRequired,
                E::Cancelled => ErrorCode::Cancelled,
                E::UnknownDoc(_) | E::PageOutOfRange(_) => ErrorCode::NotFound,
                E::Open(_) | E::InvalidSpec(_) => ErrorCode::Invalid,
                E::LibraryNotFound | E::LibraryLoad(_) | E::Render(_) | E::Stopped => ErrorCode::Internal,
            },
            CmdError::Craft(e) => match e {
                edits_craft::Error::Io(_) => ErrorCode::Io,
                edits_craft::Error::Edit(e) => edit_code(e),
                edits_craft::Error::WrongPassword => ErrorCode::WrongPassword,
                edits_craft::Error::Panicked => ErrorCode::Internal,
                _ => ErrorCode::Invalid,
            },
            CmdError::Io(_) => ErrorCode::Io,
            CmdError::Msg(_) => ErrorCode::Other,
            CmdError::Coded(c, _) => *c,
        }
    }
}

fn edit_code(e: &edits_edit::EditError) -> ErrorCode {
    use edits_edit::EditError as E;
    match e {
        E::Pdf(e) => pdf_code(e),
        E::Io(_) => ErrorCode::Io,
        E::Unknown(_) => ErrorCode::NotFound,
        E::Pages(_) => ErrorCode::Invalid,
    }
}

fn pdf_code(e: &edits_edit::pdf::PdfError) -> ErrorCode {
    use edits_edit::pdf::PdfError as E;
    match e {
        E::Io(_) => ErrorCode::Io,
        E::Damaged(_) => ErrorCode::Invalid,
        E::Encrypted => ErrorCode::PasswordRequired,
    }
}

impl Serialize for CmdError {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("CmdError", 2)?;
        st.serialize_field("code", &self.code())?;
        st.serialize_field("message", &self.to_string())?;
        st.end()
    }
}

impl From<String> for CmdError {
    fn from(s: String) -> Self {
        CmdError::Msg(s)
    }
}

impl From<&str> for CmdError {
    fn from(s: &str) -> Self {
        CmdError::Msg(s.to_string())
    }
}

impl From<tokio::task::JoinError> for CmdError {
    fn from(e: tokio::task::JoinError) -> Self {
        CmdError::Msg(e.to_string())
    }
}

impl From<tauri::Error> for CmdError {
    fn from(e: tauri::Error) -> Self {
        CmdError::Msg(e.to_string())
    }
}

impl From<CmdError> for String {
    fn from(e: CmdError) -> Self {
        e.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn wire(e: impl Into<CmdError>) -> serde_json::Value {
        serde_json::to_value(e.into()).unwrap()
    }

    #[test]
    fn cmd_error_serialises_code_and_message() {
        assert_eq!(
            wire(edits_core::EngineError::PasswordRequired),
            json!({"code": "password_required", "message": "the document needs a password"})
        );
        assert_eq!(wire(edits_core::EngineError::Cancelled), json!({"code": "cancelled", "message": "cancelled"}));
        assert_eq!(
            wire(edits_core::EngineError::UnknownDoc(7)),
            json!({"code": "not_found", "message": "no open document with id 7"})
        );
        assert_eq!(wire(edits_edit::EditError::Unknown(3)), json!({"code": "not_found", "message": "no annotation 3"}));
        assert_eq!(wire(edits_edit::EditError::Pages("bad".into())), json!({"code": "invalid", "message": "bad"}));
        assert_eq!(wire("custom"), json!({"code": "other", "message": "custom"}));
        assert_eq!(wire(CmdError::coded(ErrorCode::NotPdf, "word")), json!({"code": "not_pdf", "message": "word"}));
        assert_eq!(String::from(CmdError::from("x")), "x");
    }

    #[test]
    fn cmd_error_wraps_io_and_craft() {
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "missing");
        assert_eq!(wire(io_err), json!({"code": "io", "message": "missing"}));
        let craft_err = edits_craft::Error::Panicked;
        let expected = craft_err.to_string();
        assert_eq!(wire(craft_err), json!({"code": "internal", "message": expected}));
        assert_eq!(wire(edits_craft::Error::WrongPassword)["code"], json!("wrong_password"));
        let nested = edits_craft::Error::Edit(edits_edit::EditError::Pdf(edits_edit::pdf::PdfError::Encrypted));
        assert_eq!(wire(nested)["code"], json!("password_required"));
    }
}
