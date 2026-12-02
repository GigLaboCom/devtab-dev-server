//! The helper on Windows. Explorer starts it for "Open With" (`"…\devtab-open.exe" --file -- "%1"`) and for links
//! (`--url -- "%1"`), so it is built for the Windows subsystem (`main.rs`): a console program would flash a console
//! window each time. Started from a terminal, such a program has no standard output or error of its own: it then
//! attaches to the terminal's console ([`attach_console`]) so that usage and errors are still printed. Handles its
//! parent gave it (a program's pipes: the tests) are kept. What shells do with a program of the Windows subsystem
//! (Windows 10 22H2): a batch file and `start /wait` wait for it and give its exit code; an interactive `cmd` and
//! PowerShell's `&` do not wait, and `cmd`'s `>`, `2>` and `|` do not reach it (its lines go to the console); in
//! PowerShell a pipe (`… | Out-String`) or `Start-Process -Wait -NoNewWindow` waits and catches it. Explorer has no
//! console: nothing is shown, nothing created.
//!
//! The one module of the helper with `unsafe` on Windows: thin calls into the Windows API (`windows-sys`).

#![allow(unsafe_code)]

use std::os::windows::io::{FromRawHandle as _, IntoRawHandle as _, OwnedHandle};
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE,
    STD_OUTPUT_HANDLE, SetStdHandle,
};

/// Whether a standard handle is missing (a program of the Windows subsystem started without one).
fn missing(which: STD_HANDLE) -> bool {
    // SAFETY: plain call; the handle is only compared.
    let handle = unsafe { GetStdHandle(which) };
    handle.is_null() || handle == INVALID_HANDLE_VALUE
}

/// Started from a terminal without standard output or error: attaches to the terminal's console (never makes one)
/// and gives the missing handles its output. A parent's pipes and files are kept.
pub fn attach_console() {
    let wanted: Vec<STD_HANDLE> = [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
        .into_iter()
        .filter(|&h| missing(h))
        .collect();
    // SAFETY: plain call; it fails when the parent has no console (Explorer), and then nothing changes.
    if wanted.is_empty() || unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
        return;
    }
    for which in wanted {
        if !missing(which) {
            continue;
        }
        let Ok(out) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("CONOUT$")
        else {
            continue;
        };
        let out = out.into_raw_handle();
        // SAFETY: a handle this process just opened; the process's standard handles keep it until the process ends.
        if unsafe { SetStdHandle(which, out) } == 0 {
            // SAFETY: still owned here: the call above did not take it.
            drop(unsafe { OwnedHandle::from_raw_handle(out) });
        }
    }
}
