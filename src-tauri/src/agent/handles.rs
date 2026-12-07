//! Keeps the bridge's stdio out of the app it starts, and makes the agent
//! pipe its owner's only (M12).
//!
//! Windows hands every inheritable handle of a process to the processes it
//! starts, and std's `Command` always asks for that. The bridge's stdio are
//! the agent's pipes, handed to it inheritable by the agent: without this,
//! the edits it starts would hold the agent's pipe open until edits closed,
//! and an agent waiting for the bridge to end would wait for ever.
//!
//! A named pipe made with no security descriptor gets Windows' default one,
//! which lets every local user (and anonymous ones) open it for reading.
//! The agent pipe is made with a DACL that names only the user the app runs
//! as (and SYSTEM): another signed-in user cannot connect.
//!
//! Safe Rust can do neither, so this is the one place besides `shm.rs`
//! where `unsafe` is allowed.
#![allow(unsafe_code)]

use std::ffi::c_void;
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};

/// Marks this process's stdin, stdout and stderr as not inherited by processes it starts.
pub fn keep_stdio_to_self() {
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: GetStdHandle takes a constant and returns this process's
        // handle, null or INVALID_HANDLE_VALUE; SetHandleInformation only
        // changes the inherit flag of a valid handle this process owns.
        unsafe {
            let h = GetStdHandle(which);
            if !h.is_null() && h != INVALID_HANDLE_VALUE {
                SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

/// The user this process runs as, as a SID string (`S-1-5-21-...`).
fn user_sid() -> std::io::Result<String> {
    let last = std::io::Error::last_os_error;
    // SAFETY: the token handle is checked and closed; GetTokenInformation
    // writes at most `buf`'s length (asked for first) into a buffer aligned
    // for TOKEN_USER; the SID it points to lives in `buf`, which outlives
    // ConvertSidToStringSidW; the string it returns is read up to its NUL
    // and given back with LocalFree.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(last());
        }
        let mut len = 0u32;
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut len);
        // u64s, so the TOKEN_USER at its start is aligned.
        let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut len);
        let err = last();
        CloseHandle(token);
        if ok == 0 {
            return Err(err);
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut s) == 0 {
            return Err(last());
        }
        let n = (0..).take_while(|&i| *s.add(i) != 0).count();
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
        LocalFree(s.cast());
        Ok(out)
    }
}

/// The SDDL of the agent pipe: full access for `sid` and SYSTEM, nobody
/// else, nothing inherited.
fn owner_only_sddl(sid: &str) -> String {
    format!("D:P(A;;GA;;;{sid})(A;;GA;;;SY)")
}

/// Creates an instance of pipe `name` with `opts`, open to this user only.
pub fn create_owner_only(opts: &ServerOptions, name: &str) -> std::io::Result<NamedPipeServer> {
    let sddl: Vec<u16> = owner_only_sddl(&user_sid()?).encode_utf16().chain([0]).collect();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: `sddl` is NUL-terminated and outlives the call; on success
    // `sd` is a self-relative descriptor that LocalFree gives back below,
    // after CreateNamedPipeW (inside tokio) has copied it into the pipe.
    // `attrs` lives on this frame for the whole call.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let r =
            opts.create_with_security_attributes_raw(name, (&mut attrs as *mut SECURITY_ATTRIBUTES).cast::<c_void>());
        LocalFree(sd);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_sid_reads() {
        let sid = user_sid().unwrap();
        assert!(sid.starts_with("S-1-5-"), "{sid}");
        assert_eq!(owner_only_sddl("S-1-5-21-1"), "D:P(A;;GA;;;S-1-5-21-1)(A;;GA;;;SY)");
    }

    #[tokio::test]
    async fn an_owner_only_pipe_takes_this_user() {
        let name = format!(r"\\.\pipe\edits-handles-test-{}", std::process::id());
        let server =
            create_owner_only(ServerOptions::new().first_pipe_instance(true).reject_remote_clients(true), &name)
                .unwrap();
        let client = tokio::net::windows::named_pipe::ClientOptions::new().open(&name).unwrap();
        server.connect().await.unwrap();
        drop(client);
    }
}
