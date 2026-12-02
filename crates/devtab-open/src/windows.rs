//! The helper on Windows. Explorer starts it for "Open With" (`"…\devtab-open.exe" --file -- "%1"`) and for links
//! (`--url -- "%1"`), so it is built for the Windows subsystem (`main.rs`): a console program would flash a console
//! window each time. Two things follow from that, and both are here:
//!
//! - its messages: started from a terminal, a program of the Windows subsystem has no standard output or error of
//!   its own; it then attaches to the terminal's console ([`attach_console`]) so that usage and errors are still
//!   printed. Handles its parent gave it (a program's pipes: the tests) are kept. What shells do with a program of the
//!   Windows subsystem (Windows 10 22H2): a batch file and `start /wait` wait for it and give its exit code; an
//!   interactive `cmd` and PowerShell's `&` do not wait, and `cmd`'s `>`, `2>` and `|` do not reach it (its lines
//!   go to the console); in PowerShell a pipe (`… | Out-String`) or `Start-Process -Wait -NoNewWindow` waits and
//!   catches it. Explorer has no console: nothing is shown, nothing created.
//! - the browser's window: once the supervisor accepted an opening, the helper — started by Explorer, the
//!   foreground process, so allowed to bring a window forward until the person's next input — passes that right to
//!   the browser ([`allow_foreground`], `AllowSetForegroundWindow`), the counterpart of macOS's
//!   `yieldActivationToApplicationWithBundleIdentifier:`. Without it Windows would only flash the browser's button
//!   in the taskbar when the page asks for its window to come forward.
//!
//! The one module of the helper with `unsafe` on Windows: thin calls into the Windows API (`windows-sys`).

#![allow(unsafe_code)]

use std::os::windows::ffi::OsStringExt as _;
use std::os::windows::io::{FromRawHandle as _, IntoRawHandle as _, OwnedHandle};
use std::path::PathBuf;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE, LPARAM};
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE,
    STD_OUTPUT_HANDLE, SetStdHandle,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, EnumWindows, GetWindowThreadProcessId, IsWindowVisible,
};
use windows_sys::core::BOOL;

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

/// Lets the browser whose executable is named `exe` (`chrome.exe`, `msedge.exe`: what the supervisor names on
/// Windows, `platform::browser_bundle_id`) bring its window forward, until the person's next input.
///
/// Only one process can hold the right: the browser's own process — the one whose windows are on this desktop, where
/// the page asks for its window — when exactly one such process runs. Otherwise every process (`ASFW_ANY`): when the
/// browser is not running yet (the supervisor starts it after accepting, so it has no process id here), or when
/// several instances run (other data folders) and the helper cannot tell which one gets the page. The cost of
/// `ASFW_ANY` is that, until the person's next input, any other program could take the foreground too — the same
/// short window macOS gives a yield to an application that is not running; the cost of not granting is a browser
/// that only flashes in the taskbar. The supervisor could name a process id only for a browser already connected,
/// and `open.sock` names the browser by its executable, so the helper looks it up. Nothing happens when the helper
/// itself has no right to pass on (it was not started by the foreground process).
pub fn allow_foreground(exe: &str) {
    let target = grant_to(&window_owners(), exe);
    // SAFETY: plain call; a refusal changes nothing.
    unsafe { AllowSetForegroundWindow(target) };
}

/// The process to grant the foreground to, given the processes that own visible top-level windows (process id and
/// executable): the one process of `exe`, else `ASFW_ANY`.
fn grant_to(owners: &[(u32, PathBuf)], exe: &str) -> u32 {
    let mut found: Vec<u32> = owners
        .iter()
        .filter(|(_, path)| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(exe))
        })
        .map(|(pid, _)| *pid)
        .collect();
    found.sort_unstable();
    found.dedup();
    match found.as_slice() {
        [one] => *one,
        _ => ASFW_ANY,
    }
}

/// The processes that own a visible top-level window on this desktop, with their executables.
fn window_owners() -> Vec<(u32, PathBuf)> {
    unsafe extern "system" fn each(window: HWND, pids: LPARAM) -> BOOL {
        // SAFETY: `pids` is the address of the vector `window_owners` passed, alive during `EnumWindows`, which
        // calls this on the same thread.
        let pids = unsafe { &mut *(pids as *mut Vec<u32>) };
        let mut pid = 0u32;
        // SAFETY: a window handle `EnumWindows` gave; `pid` is writable.
        if unsafe { IsWindowVisible(window) } != 0
            && unsafe { GetWindowThreadProcessId(window, &raw mut pid) } != 0
            && pid != 0
        {
            pids.push(pid);
        }
        1
    }
    let mut pids: Vec<u32> = Vec::new();
    // SAFETY: the callback above and the address of `pids`, alive for the call.
    unsafe { EnumWindows(Some(each), (&raw mut pids) as LPARAM) };
    pids.sort_unstable();
    pids.dedup();
    pids.into_iter()
        .filter_map(|pid| Some((pid, executable(pid)?)))
        .collect()
}

/// A process's executable, if this user may ask.
fn executable(pid: u32) -> Option<PathBuf> {
    // SAFETY: plain call; the handle is checked and closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let mut buf = vec![0u16; 32 * 1024];
    let mut len = u32::try_from(buf.len()).unwrap_or(0);
    // SAFETY: an open process handle; `buf` is writable for `len` wide characters.
    let ok = unsafe {
        QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &raw mut len)
    } != 0;
    // SAFETY: the handle opened above, closed once.
    unsafe { CloseHandle(process) };
    ok.then(|| {
        PathBuf::from(std::ffi::OsString::from_wide(
            &buf[..usize::try_from(len).unwrap_or(0)],
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_gets_the_right_when_it_is_the_one_process_else_every_process() {
        let owners = [
            (10, PathBuf::from(r"C:\Windows\explorer.exe")),
            (
                20,
                PathBuf::from(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            ),
            (
                30,
                PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
            ),
            (
                30,
                PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
            ),
        ];
        assert_eq!(grant_to(&owners, "chrome.exe"), 20);
        assert_eq!(grant_to(&owners, "CHROME.EXE"), 20);
        // Two windows of one process: still that process.
        assert_eq!(grant_to(&owners, "msedge.exe"), 30);
        // Not running yet: the browser the supervisor starts has no process id here.
        assert_eq!(grant_to(&owners, "brave.exe"), ASFW_ANY);
        // Two instances: which one gets the page is not known here.
        let two = [
            (20, PathBuf::from(r"C:\a\chrome.exe")),
            (21, PathBuf::from(r"C:\b\chrome.exe")),
        ];
        assert_eq!(grant_to(&two, "chrome.exe"), ASFW_ANY);
        // Only the file name counts, never a folder of that name.
        let folder = [(40, PathBuf::from(r"C:\chrome.exe\other.exe"))];
        assert_eq!(grant_to(&folder, "chrome.exe"), ASFW_ANY);
    }

    #[test]
    fn this_desktop_s_window_owners_are_found_with_their_executables() {
        // Whatever runs here: each found process has an absolute executable path, each listed once.
        let owners = window_owners();
        let mut pids: Vec<u32> = owners.iter().map(|(pid, _)| *pid).collect();
        pids.dedup();
        assert_eq!(pids.len(), owners.len());
        assert!(
            owners.iter().all(|(_, exe)| exe.is_absolute()),
            "{owners:?}"
        );
    }
}
