//! The wire between the app and its worker processes (render, script and
//! XFA workers): frames of a little-endian u32 length and a body, JSON
//! bodies for requests and replies, and the worker started with its stdin
//! and stdout piped.

use std::ffi::OsStr;
use std::io::{self, ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Writes one frame: the body's length, then the body.
pub fn write_frame(w: &mut impl Write, body: &[u8]) -> io::Result<()> {
    let len = u32::try_from(body.len()).map_err(|_| io::Error::new(ErrorKind::InvalidInput, "frame too large"))?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(body)
}

/// Reads one frame; a body longer than `max_frame` is refused.
pub fn read_frame(r: &mut impl Read, max_frame: usize) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > max_frame {
        return Err(io::Error::new(ErrorKind::InvalidData, "frame too large"));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    Ok(body)
}

/// Writes `v` as one JSON frame.
pub fn send_json(w: &mut impl Write, v: &impl Serialize) -> io::Result<()> {
    let body = serde_json::to_vec(v).map_err(io::Error::other)?;
    write_frame(w, &body)
}

/// Reads one JSON frame of at most `max_frame` bytes.
pub fn read_json<T: DeserializeOwned>(r: &mut impl Read, max_frame: usize) -> io::Result<T> {
    let body = read_frame(r, max_frame)?;
    serde_json::from_slice(&body).map_err(|e| io::Error::new(ErrorKind::InvalidData, e))
}

/// Starts `exe` with `args` and `env`, its stdin and stdout piped, its
/// stderr dropped, and no window on Windows.
pub fn spawn_piped<A: AsRef<OsStr>>(exe: &Path, args: &[A], env: &[(&str, &OsStr)]) -> io::Result<Child> {
    let mut c = Command::new(exe);
    c.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    for (k, v) in env {
        c.env(k, v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c.spawn()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[test]
    fn frame_round_trip_and_max_frame_rejection() {
        let mut b = Vec::new();
        write_frame(&mut b, b"hello").unwrap();
        write_frame(&mut b, b"").unwrap();
        assert_eq!(&b[..4], &5u32.to_le_bytes());
        let mut r = b.as_slice();
        assert_eq!(read_frame(&mut r, 5).unwrap(), b"hello");
        assert_eq!(read_frame(&mut r, 5).unwrap(), b"");

        let mut b = Vec::new();
        write_frame(&mut b, b"too long").unwrap();
        assert_eq!(read_frame(&mut b.as_slice(), 4).unwrap_err().kind(), ErrorKind::InvalidData);
        // A frame cut short is an end of input, not a short body.
        assert_eq!(read_frame(&mut &b[..6], 64).unwrap_err().kind(), ErrorKind::UnexpectedEof);
        assert_eq!(read_frame(&mut &b[..2], 64).unwrap_err().kind(), ErrorKind::UnexpectedEof);
    }

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct Job {
        name: String,
        n: u32,
    }

    #[test]
    fn json_round_trip_and_invalid_json_error() {
        let job = Job { name: "a".into(), n: 7 };
        let mut b = Vec::new();
        send_json(&mut b, &job).unwrap();
        assert_eq!(read_json::<Job>(&mut b.as_slice(), 1024).unwrap(), job);

        let mut b = Vec::new();
        write_frame(&mut b, b"{not json").unwrap();
        assert_eq!(read_json::<Job>(&mut b.as_slice(), 1024).unwrap_err().kind(), ErrorKind::InvalidData);
    }
}
