//! Keeps the bridge's stdio out of the app it starts (M12).
//!
//! Windows hands every inheritable handle of a process to the processes it
//! starts, and std's `Command` always asks for that. The bridge's stdio are
//! the agent's pipes, handed to it inheritable by the agent: without this,
//! the edits it starts would hold the agent's pipe open until edits closed,
//! and an agent waiting for the bridge to end would wait for ever.
//!
//! Safe Rust cannot clear the flag, so this is the one place besides `shm.rs`
//! where `unsafe` is allowed: two Win32 calls with no pointers.
#![allow(unsafe_code)]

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
