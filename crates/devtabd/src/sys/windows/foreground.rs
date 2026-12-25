//! The browser's window before the other programs' ones (`sys::Opener::bring_forward`). Windows gives the foreground
//! only to a program the person's last input went to, and to one such a program lets have it: a browser whose page
//! asks to come forward after `devtab open` or "Open With" is refused it and only flashes in the taskbar. The helper
//! of "Open With" hands its right on (`AllowSetForegroundWindow`), which Chrome uses and Firefox does not, and a
//! command in a terminal has none to hand on.
//!
//! So where the plain request is refused the supervisor becomes that program for a moment, the way Chromium's
//! `ui::ForegroundHelper` does: it registers a hot key, presses it and, once Windows has handed it the press, asks
//! again. Not with UI Automation's `SetFocus`, which does the same inside: asking it for a browser's window turns on
//! the browser's accessibility support, which slows the browser down (tried with Firefox 162).
//!
//! Which window: the front one of the browser that started the relay of the page's connection. The page asked its
//! browser first (`windows.update {focused}`), which puts its window before the browser's other ones even while
//! Windows refuses it the foreground.

use super::{ProcessEntry, processes, started_at};
use devtab_companion_api::admin::BrowserKind;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, MOD_ALT,
    MOD_CONTROL, MOD_SHIFT, MOD_WIN, RegisterHotKey, SendInput, UnregisterHotKey, VK_CONTROL,
    VK_F24, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GetForegroundWindow, GetWindow, GetWindowLongW,
    GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, MSG,
    MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_HOTKEY, SW_RESTORE, SetForegroundWindow,
    ShowWindowAsync, WM_HOTKEY, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use windows_sys::core::BOOL;

/// How long the press of the hot key may take to come back.
const PRESS_WAIT: Duration = Duration::from_millis(500);

/// Brings the front window of the browser that started the relay `relay` before the other programs' ones; true when
/// it is there. False when no browser is found to have started it, it has no window, or Windows refuses.
pub fn bring_forward(relay: u32) -> bool {
    let Some(browser) = browser_of(relay, &processes(), &started_at) else {
        return false;
    };
    front_window(browser).is_some_and(|window| raise(window, browser))
}

/// The process of the browser that started the relay: its parent, or the parent of the `cmd.exe` a Chromium browser
/// may start a relay through. Nothing when that is no browser the companion knows, or started later than its child:
/// then it is another process with the ended one's id.
fn browser_of(
    relay: u32,
    all: &[ProcessEntry],
    started: &dyn Fn(u32) -> Option<u64>,
) -> Option<u32> {
    let entry = |pid: u32| all.iter().find(|p| p.pid == pid);
    let parent_of = |pid: u32| {
        let parent = entry(entry(pid)?.parent)?;
        (started(parent.pid)? <= started(pid)?).then_some(parent)
    };
    let mut parent = parent_of(relay)?;
    if parent.name == "cmd.exe" {
        parent = parent_of(parent.pid)?;
    }
    BrowserKind::CHROMIUM
        .into_iter()
        .chain([BrowserKind::Firefox])
        .any(|kind| super::browsers::bundle_id(kind) == parent.name)
        .then_some(parent.pid)
}

/// The front one of a process's ordinary windows: visible, with a title, owned by no other; not one that is always on
/// top (a video's small window).
fn front_window(pid: u32) -> Option<HWND> {
    struct Search {
        pid: u32,
        found: HWND,
    }
    unsafe extern "system" fn each(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `search` is the address of the struct `front_window` passed, alive during `EnumWindows`, which calls
        // this on the same thread.
        let search = unsafe { &mut *(search as *mut Search) };
        let mut pid = 0u32;
        // SAFETY: a window handle `EnumWindows` gave; `pid` is writable.
        let ordinary = unsafe {
            GetWindowThreadProcessId(window, &raw mut pid);
            pid == search.pid
                && IsWindowVisible(window) != 0
                && GetWindow(window, GW_OWNER).is_null()
                && GetWindowTextLengthW(window) > 0
                && GetWindowLongW(window, GWL_EXSTYLE).cast_unsigned()
                    & (WS_EX_TOPMOST | WS_EX_TOOLWINDOW)
                    == 0
        };
        if ordinary {
            search.found = window;
        }
        BOOL::from(!ordinary)
    }
    let mut search = Search {
        pid,
        found: std::ptr::null_mut(),
    };
    // SAFETY: the callback above and the address of `search`, alive for the call. The windows come from the front to
    // the back.
    unsafe { EnumWindows(Some(each), (&raw mut search) as LPARAM) };
    (!search.found.is_null()).then_some(search.found)
}

fn raise(window: HWND, browser: u32) -> bool {
    // SAFETY: plain calls with a window handle; one closed meanwhile is refused.
    let raised = unsafe {
        if IsIconic(window) != 0 {
            ShowWindowAsync(window, SW_RESTORE);
        }
        SetForegroundWindow(window) != 0
    };
    if raised || is_in_front(browser) {
        return true;
    }
    tracing::debug!("the plain request is refused: asked again with a hot key");
    let window = window as usize;
    // A hot key without a window belongs to a thread's queue: a thread of its own, so the caller's gets none.
    let raised = std::thread::Builder::new()
        .name("bring-forward".into())
        // SAFETY: as above.
        .spawn(move || pressed_a_hot_key() && unsafe { SetForegroundWindow(window as HWND) } != 0)
        .ok()
        .and_then(|t| t.join().ok());
    raised == Some(true) || is_in_front(browser)
}

/// Presses F24, which keyboards do not have, as a hot key of this thread, and waits for it to come back: then the
/// person's last input went to this thread. Nothing is pressed when the key cannot be registered (another program has
/// it), as the press would go to the window in front. The keys the person holds down count with it, so they are
/// registered too.
fn pressed_a_hot_key() -> bool {
    const ID: i32 = 1;
    // SAFETY: plain call.
    let held = |key: u16| unsafe { GetAsyncKeyState(i32::from(key)) } < 0;
    let modifiers = [
        (MOD_SHIFT, held(VK_SHIFT)),
        (MOD_CONTROL, held(VK_CONTROL)),
        (MOD_ALT, held(VK_MENU)),
        (MOD_WIN, held(VK_LWIN) || held(VK_RWIN)),
    ]
    .into_iter()
    .fold(0, |all, (key, held)| if held { all | key } else { all });
    // SAFETY: plain call; no window, so the press comes to this thread's queue.
    if unsafe { RegisterHotKey(std::ptr::null_mut(), ID, modifiers, u32::from(VK_F24)) } == 0 {
        return false;
    }
    let press = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_F24,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let both = [press(0), press(KEYEVENTF_KEYUP)];
    let size = i32::try_from(size_of::<INPUT>()).unwrap_or(0);
    // SAFETY: two initialised inputs with their size; this thread's own hot key.
    unsafe {
        let came = SendInput(2, both.as_ptr(), size) == 2 && hot_key_came();
        UnregisterHotKey(std::ptr::null_mut(), ID);
        came
    }
}

/// Waits for this thread's hot key, at most [`PRESS_WAIT`] (a window of an administrator's program in front does not
/// let the press through).
fn hot_key_came() -> bool {
    let until = Instant::now() + PRESS_WAIT;
    // SAFETY: a zeroed `MSG` is a valid one to be written over; no handles are waited for.
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        let none = std::ptr::null_mut();
        while PeekMessageW(&raw mut message, none, WM_HOTKEY, WM_HOTKEY, PM_REMOVE) == 0 {
            let left = until.saturating_duration_since(Instant::now()).as_millis();
            if left == 0 {
                return false;
            }
            let left = u32::try_from(left).unwrap_or(0);
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, left, QS_HOTKEY);
        }
    }
    true
}

/// Whether the window in front is the browser's.
fn is_in_front(browser: u32) -> bool {
    let mut pid = 0u32;
    // SAFETY: plain calls; a null window (none is in front) leaves `pid` as it is.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &raw mut pid) };
    pid == browser
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, parent: u32, name: &str) -> ProcessEntry {
        ProcessEntry {
            pid,
            parent,
            name: name.into(),
        }
    }

    #[test]
    fn the_browser_is_the_relay_s_parent_also_behind_cmd() {
        let all = [
            process(1, 0, "explorer.exe"),
            process(10, 1, "firefox.exe"),
            process(11, 10, "devtab-host.exe"),
            process(20, 1, "chrome.exe"),
            process(21, 20, "cmd.exe"),
            process(22, 21, "devtab-host.exe"),
        ];
        let in_order = |pid: u32| Some(u64::from(pid));
        assert_eq!(browser_of(11, &all, &in_order), Some(10));
        assert_eq!(browser_of(22, &all, &in_order), Some(20));
        assert_eq!(browser_of(99, &all, &in_order), None);
    }

    #[test]
    fn a_relay_started_by_anything_else_brings_nothing_forward() {
        let all = [
            process(10, 1, "powershell.exe"),
            process(11, 10, "devtab-host.exe"),
            process(20, 1, "cmd.exe"),
            process(21, 20, "devtab-host.exe"),
        ];
        assert_eq!(browser_of(11, &all, &|_| Some(0)), None);
        assert_eq!(browser_of(21, &all, &|_| Some(0)), None);
    }

    #[test]
    fn a_process_with_an_ended_parent_s_id_is_not_the_browser() {
        let all = [
            process(10, 0, "firefox.exe"),
            process(11, 10, "devtab-host.exe"),
        ];
        let reused = |pid: u32| Some(if pid == 10 { 500 } else { 100 });
        assert_eq!(browser_of(11, &all, &reused), None);
        // One that cannot be asked is not taken either.
        assert_eq!(browser_of(11, &all, &|_| None), None);
    }

    #[test]
    fn a_process_without_a_window_brings_nothing_forward() {
        // The test's own process has none.
        assert_eq!(front_window(std::process::id()), None);
        assert!(!bring_forward(u32::MAX));
    }
}
