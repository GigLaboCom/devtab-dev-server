//! The menu bar program's Win32 module on Windows: the few calls GPUI, `tray-icon` and `global-hotkey` do not make for
//! it — handing the right to take the foreground to the browser, the size of the notification area's icons, and
//! where the program's stderr goes when nobody started it from a terminal. The program's one module with `unsafe`
//! on Windows.
//!
//! The four functions are declared here rather than taken from `windows-sys`: they take and return plain integers
//! (and one handle), and a direct dependency on `windows-sys` would make Cargo choose again which of its several
//! versions every other crate of the tree uses.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::os::windows::io::IntoRawHandle as _;
use std::path::Path;

/// `ASFW_ANY`: any process may take the foreground.
const ASFW_ANY: u32 = u32::MAX;
/// `SM_CXSMICON`: the width of a small icon.
const SM_CXSMICON: i32 = 49;
/// `ATTACH_PARENT_PROCESS`: the console of the process that started this one.
const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
/// `STD_ERROR_HANDLE`: (DWORD)-12.
const STD_ERROR_HANDLE: u32 = 0xFFFF_FFF4;

#[link(name = "user32")]
unsafe extern "system" {
    fn AllowSetForegroundWindow(process_id: u32) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn AttachConsole(process_id: u32) -> i32;
    fn SetStdHandle(std_handle: u32, handle: *mut c_void) -> i32;
}

/// Lets the next process that asks bring its window to the foreground: the browser, whose page asks for its window
/// (`windows.update`) once the supervisor told it about the file or the scratch. Only the process in the foreground
/// may hand that on — this program, right after its window to choose a file or the shortcut's press — and Windows
/// takes the right back at the next input. The counterpart of macOS's yield of activation.
pub fn allow_foreground() {
    // SAFETY: a plain call with a constant; it fails (returns 0) when this process may not hand the right on, which
    // changes nothing.
    unsafe {
        AllowSetForegroundWindow(ASFW_ANY);
    }
}

/// The side, in pixels, of the icons of the notification area at the system's scale (16 at 100 %, 32 at 200 %); the
/// program is aware of the scale (GPUI's manifest), so the system does not stretch what it draws.
pub fn small_icon_side() -> u32 {
    // SAFETY: a plain call with a constant; 0 when it fails.
    let side = unsafe { GetSystemMetrics(SM_CXSMICON) };
    u32::try_from(side).unwrap_or(0)
}

/// Gives the program a place for what it writes on stderr. Started from a terminal, that terminal's console (`true`):
/// a program of the Windows subsystem gets none by itself. Started by the Task Scheduler at sign-in, with no console
/// to attach to, the file `log` (appended to, in the private state folder): what launchd's `StandardErrorPath` and
/// systemd's `StandardError=append:` do on the other systems. The standard library looks up the handle at every
/// write, so this holds for every `eprintln!` after it.
pub fn stderr_to_console_or(log: Option<&Path>) -> bool {
    // SAFETY: a plain call with a constant; it fails when the parent has no console.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } != 0 {
        return true;
    }
    let Some(log) = log else {
        return false;
    };
    if let Some(parent) = log.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
    {
        // The handle stays open for the life of the process: it is the process's stderr from now on.
        let handle = file.into_raw_handle();
        // SAFETY: `handle` is an open file handle this process owns and never closes.
        unsafe {
            SetStdHandle(STD_ERROR_HANDLE, handle);
        }
    }
    false
}
