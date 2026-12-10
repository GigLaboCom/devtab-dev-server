//! The menu bar program's Win32 module on Windows: the few calls GPUI, `tray-icon` and `global-hotkey` do not make for
//! it — handing the right to take the foreground to the browser, the size of the notification area's icons, where
//! the program's stderr goes when nobody started it from a terminal, the sign-in a Quit holds for, and the window
//! that asks the program to quit (`devtab menubar off`). The program's one module with `unsafe` on Windows.
//!
//! The functions are declared here rather than taken from `windows-sys`: they take and return plain integers,
//! handles and two small structures, and a direct dependency on `windows-sys` would make Cargo choose again which of
//! its several versions every other crate of the tree uses.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::os::windows::io::{FromRawHandle as _, IntoRawHandle as _, OwnedHandle};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// `ASFW_ANY`: any process may take the foreground.
const ASFW_ANY: u32 = u32::MAX;
/// `SM_CXSMICON`: the width of a small icon.
const SM_CXSMICON: i32 = 49;
/// `ATTACH_PARENT_PROCESS`: the console of the process that started this one.
const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
/// `STD_ERROR_HANDLE`: (DWORD)-12.
const STD_ERROR_HANDLE: u32 = 0xFFFF_FFF4;

/// `TOKEN_QUERY` and `TokenStatistics` (the class of `GetTokenInformation`).
const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_STATISTICS: i32 = 10;
/// `WM_CLOSE`: what the window of [`listen_for_quit`] takes as "quit".
const WM_CLOSE: u32 = 0x0010;
/// `SYNCHRONIZE`: the right to wait for a process; `WAIT_OBJECT_0`: it ended.
const SYNCHRONIZE: u32 = 0x0010_0000;
const WAIT_OBJECT_0: u32 = 0;
/// The class of the window that asks the program to quit: found by [`ask_to_quit`] among the message-only windows of
/// the person's desktop.
const QUIT_CLASS: &str = "dev.devtab.menubar.quit";

type Hwnd = *mut c_void;
type WindowProc = unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize;

/// `LUID`.
#[repr(C)]
struct Luid {
    low: u32,
    high: i32,
}

/// `TOKEN_STATISTICS`.
#[repr(C)]
struct TokenStatistics {
    token_id: Luid,
    authentication_id: Luid,
    expiration_time: i64,
    token_type: i32,
    impersonation_level: i32,
    dynamic_charged: u32,
    dynamic_available: u32,
    group_count: u32,
    privilege_count: u32,
    modified_id: Luid,
}

/// `WNDCLASSW`.
#[repr(C)]
struct WndClass {
    style: u32,
    window_proc: Option<WindowProc>,
    class_extra: i32,
    window_extra: i32,
    instance: *mut c_void,
    icon: *mut c_void,
    cursor: *mut c_void,
    background: *mut c_void,
    menu_name: *const u16,
    class_name: *const u16,
}

/// `MSG`.
#[repr(C)]
struct Msg {
    window: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    x: i32,
    y: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn AllowSetForegroundWindow(process_id: u32) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn RegisterClassW(class: *const WndClass) -> u16;
    #[allow(clippy::too_many_arguments)] // the system's
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Hwnd,
        menu: *mut c_void,
        instance: *mut c_void,
        param: *mut c_void,
    ) -> Hwnd;
    fn DefWindowProcW(window: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
    fn GetMessageW(msg: *mut Msg, window: Hwnd, min: u32, max: u32) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn FindWindowExW(
        parent: Hwnd,
        child_after: Hwnd,
        class_name: *const u16,
        window_name: *const u16,
    ) -> Hwnd;
    fn GetWindowThreadProcessId(window: Hwnd, process_id: *mut u32) -> u32;
    fn PostMessageW(window: Hwnd, message: u32, wparam: usize, lparam: isize) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn AttachConsole(process_id: u32) -> i32;
    fn SetStdHandle(std_handle: u32, handle: *mut c_void) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
    fn GetTickCount64() -> u64;
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn OpenProcess(access: u32, inherit: i32, process_id: u32) -> *mut c_void;
    fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        key: isize,
        sub_key: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
    fn GetTokenInformation(
        token: *mut c_void,
        class: i32,
        information: *mut c_void,
        length: u32,
        returned: *mut u32,
    ) -> i32;
}

/// `HWND_MESSAGE`, `(HWND)-3`: the parent of the message-only windows.
fn hwnd_message() -> Hwnd {
    std::ptr::without_provenance_mut((-3_isize).cast_unsigned())
}

/// A string as the system's wide functions take it, ended by a zero.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// This process's sign-in, as a stop marker names it (`devtab_companion_api::layout::stop_mark`): the logon session's
/// identifier and when the system started (the clock less the time since the start), as the supervisor reads its own.
pub fn sign_in() -> Option<(u64, u64)> {
    let mut token: *mut c_void = std::ptr::null_mut();
    // SAFETY: the pseudo handle of this process and a writable handle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
        return None;
    }
    // SAFETY: a handle the call opened; owned from here, closed once.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut stats = std::mem::MaybeUninit::<TokenStatistics>::zeroed();
    let mut returned = 0u32;
    let size = u32::try_from(std::mem::size_of::<TokenStatistics>()).ok()?;
    // SAFETY: an open token, a writable buffer of `size` bytes and a writable length.
    let ok = unsafe {
        GetTokenInformation(
            std::os::windows::io::AsRawHandle::as_raw_handle(&token),
            TOKEN_STATISTICS,
            stats.as_mut_ptr().cast(),
            size,
            &raw mut returned,
        )
    };
    if ok == 0 {
        return None;
    }
    // SAFETY: the call filled the structure (zeroed before, plain integers).
    let id = unsafe { stats.assume_init() }.authentication_id;
    let session = (u64::from(id.high.cast_unsigned()) << 32) | u64::from(id.low);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    // SAFETY: plain call.
    let up = unsafe { GetTickCount64() } / 1000;
    Some((session, now.saturating_sub(up)))
}

/// Set by the window of [`listen_for_quit`] when it is asked to close.
static ASKED_TO_QUIT: AtomicBool = AtomicBool::new(false);

/// The window's procedure: `WM_CLOSE` asks the program to quit; everything else as the system does it.
unsafe extern "system" fn quit_window(
    window: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_CLOSE {
        ASKED_TO_QUIT.store(true, Ordering::SeqCst);
        return 0;
    }
    // SAFETY: the arguments the system passed to this procedure.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// Makes the program's window that asks it to quit: a message-only window (no taskbar button, never shown, not
/// enumerated with the desktop's windows) of the class [`QUIT_CLASS`], on a thread of its own with its own loop, so
/// that it answers whatever GPUI's loop is doing. `devtab menubar off` (through [`ask_to_quit`]) closes it, and the
/// program quits as after its Quit, its icon taken away — but without stopping the companion and without the mark
/// of a Quit. Only the person's own programs, on the person's desktop, find it. `false` when it could not be made.
pub fn listen_for_quit() -> bool {
    let (made, answer) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("quit-window".into())
        .spawn(move || {
            let class_name = wide(QUIT_CLASS);
            // SAFETY: plain call; this program's own module.
            let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
            let class = WndClass {
                style: 0,
                window_proc: Some(quit_window),
                class_extra: 0,
                window_extra: 0,
                instance,
                icon: std::ptr::null_mut(),
                cursor: std::ptr::null_mut(),
                background: std::ptr::null_mut(),
                menu_name: std::ptr::null(),
                class_name: class_name.as_ptr(),
            };
            // SAFETY: a filled class whose name outlives the window (this thread runs until the process ends).
            let window = unsafe {
                RegisterClassW(&raw const class);
                CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    std::ptr::null(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    hwnd_message(),
                    std::ptr::null_mut(),
                    instance,
                    std::ptr::null_mut(),
                )
            };
            let _ = made.send(!window.is_null());
            if window.is_null() {
                return;
            }
            let mut msg = std::mem::MaybeUninit::<Msg>::zeroed();
            // SAFETY: a writable message; the loop of this thread's own window.
            while unsafe { GetMessageW(msg.as_mut_ptr(), std::ptr::null_mut(), 0, 0) } > 0 {
                // SAFETY: the message `GetMessageW` filled.
                unsafe {
                    DispatchMessageW(msg.as_ptr());
                }
            }
        });
    spawned.is_ok() && answer.recv().unwrap_or(false)
}

/// Whether the window of [`listen_for_quit`] was asked to close.
pub fn asked_to_quit() -> bool {
    ASKED_TO_QUIT.load(Ordering::SeqCst)
}

/// What [`ask_to_quit`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// No program of this build runs on the person's desktop (an older build has no such window).
    NoneRunning,
    /// Each one quit within the time given.
    Quit,
    /// One still runs after the time given, or could not be asked.
    StillRunning,
}

/// `devtab-menubar --quit`: closes the window of [`listen_for_quit`] of each other program of the person's desktop
/// and waits until each process has ended, at most `wait` in all (waiting for the process itself, not looking every
/// so often): its icon is taken away by the program, not left behind by a process ended from outside.
pub fn ask_to_quit(wait: Duration) -> Asked {
    let class_name = wide(QUIT_CLASS);
    let mut after: Hwnd = std::ptr::null_mut();
    let mut found = 0usize;
    let mut asked: Vec<OwnedHandle> = Vec::new();
    loop {
        // SAFETY: the message-only windows' parent, the last one found (or none) and a class name ended by a zero.
        let window =
            unsafe { FindWindowExW(hwnd_message(), after, class_name.as_ptr(), std::ptr::null()) };
        if window.is_null() {
            break;
        }
        after = window;
        let mut process = 0u32;
        // SAFETY: a window just found and a writable number.
        unsafe { GetWindowThreadProcessId(window, &raw mut process) };
        if process == 0 || process == std::process::id() {
            continue;
        }
        found += 1;
        // SAFETY: plain call; null when the process cannot be opened.
        let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, process) };
        if handle.is_null() {
            continue;
        }
        // SAFETY: a handle the call opened; owned from here, closed once.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        // SAFETY: a window just found; a message without pointers.
        if unsafe { PostMessageW(window, WM_CLOSE, 0, 0) } != 0 {
            asked.push(handle);
        }
    }
    if found == 0 {
        return Asked::NoneRunning;
    }
    let until = Instant::now() + wait;
    let mut ended = 0usize;
    for handle in &asked {
        let left = until.saturating_duration_since(Instant::now());
        let ms = u32::try_from(left.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: an open process handle with the right to wait for it.
        if unsafe {
            WaitForSingleObject(std::os::windows::io::AsRawHandle::as_raw_handle(handle), ms)
        } == WAIT_OBJECT_0
        {
            ended += 1;
        }
    }
    if ended == found {
        Asked::Quit
    } else {
        Asked::StillRunning
    }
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

/// `HKEY_CURRENT_USER` and `RRF_RT_REG_DWORD`.
const HKEY_CURRENT_USER: isize = -0x7FFF_FFFF; // (HKEY)(ULONG_PTR)(LONG)0x80000001
const RRF_RT_REG_DWORD: u32 = 0x0000_0010;

/// `SystemUsesLightTheme` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`: the theme of
/// the taskbar and its notification area ("Windows mode" in Settings › Personalization › Colors), not the apps'.
/// `None` when the value is missing (Windows 10 before 1903: a dark taskbar) or cannot be read.
pub fn system_uses_light_theme() -> Option<u32> {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let value = wide("SystemUsesLightTheme");
    let mut data: u32 = 0;
    let mut size = u32::try_from(std::mem::size_of::<u32>()).unwrap_or(4);
    // SAFETY: the strings are NUL-terminated and live through the call; `data` is a DWORD and `size` says so.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            std::ptr::from_mut(&mut data).cast(),
            &raw mut size,
        )
    };
    (status == 0).then_some(data)
}

/// Gives the program a place for what it writes on stderr. Started from a terminal, that terminal's console (`true`):
/// a program of the Windows subsystem gets none by itself. Started by the Task Scheduler at sign-in, with no console
/// to attach to, the file `log` (appended to, in the private state folder): what launchd's `StandardErrorPath` and
/// systemd's `StandardError=append:` do on the other systems. The standard library looks up the handle at every
/// write, so this holds for every `eprintln!` after it.
///
/// `attach` false (a start by `devtab` or at sign-in): straight to the log, never the parent's console, whose window
/// closing would end this program.
pub fn stderr_to_console_or(attach: bool, log: Option<&Path>) -> bool {
    // SAFETY: a plain call with a constant; it fails when the parent has no console.
    if attach && unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } != 0 {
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
