//! `devtab-menubar`, the companion's menu bar program (D56): an icon in the menu bar and its menu — the state in
//! words and counts, "Open DevTab.Dev", "Pause Writing" or "Resume Writing", "Open Logs Folder", "About DevTab.Dev
//! Companion", "Quit DevTab.Dev Companion" — and the system notifications the supervisor asks for.
//!
//! It is a separate program without a window of its own until one is asked for (`LSUIElement` on macOS), started
//! at login by the system's service manager (`devtab menubar on`: a launchd agent on macOS, a `systemd --user` unit
//! on Linux, a task of the Task Scheduler on Windows); `devtabd` draws nothing. Its icon is in the menu bar on macOS,
//! in the desktop's tray on Linux (a `StatusNotifierItem`: KDE Plasma shows it, GNOME with the `AppIndicator` extension)
//! and in the notification area on Windows. It talks to the supervisor only through the command line's socket
//! `admin.sock`, with the requests `devtab` sends: `menu-bar` every three seconds (the state, and the messages to
//! post), `browser-open`, `pause`, `resume`, `stop`, `add`. So it can do nothing `devtab` cannot, and it never answers a
//! confirmation (none of its requests asks one). It shows no project's name and no path: the menu is on the screen,
//! in screenshots and screen sharing; the names of the browser profiles are in the submenu of "Add Project", when
//! there are several. One connection it keeps (`folder-window`): on it the supervisor asks for the system's window to
//! choose a folder, when a page wants a project added (`folder`).
//!
//! Two implementations, chosen when the program is built (D57):
//!
//! * **`gpui`, the default, and the only one on Linux and Windows** (`app`): a GPUI application (no Dock icon on
//!   macOS); the status item and its menu (`tray-icon`, `muda`) inside GPUI's loop; a settings window (GPUI,
//!   gpui-component); the system-wide shortcuts (`global-hotkey`): "open a file" — the system's window to choose a
//!   file, then the file on the page as `devtab open` opens it — and "new scratch". Its settings are the program's
//!   own file `menubar.toml` (`devtab_companion_api::menubar`). What it needs of each system beyond GPUI is
//!   `app::system`.
//! * **`appkit`, the macOS alternative** (`cocoa::run`): the program as it was first built, on Cocoa's own event
//!   loop, without windows or a shortcut. `cargo build -p devtab-menubar --no-default-features --features appkit`.
//!
//! What is the same for both is here: the requests (`client`), the menu's words from the state (`model`), the
//! thread that asks and acts (`worker`) and the model of the window of New Scratch… (`picker`, drawn by
//! `app::picker`); on macOS the notifications, the about panel and the logs folder are `cocoa`'s for both.

// `unsafe` is denied here and allowed only in `cocoa` (macOS: the application's event loop and its notifications)
// and `win32` (Windows: the foreground, the icons' size, stderr, the sign-in a Quit names, the window that asks the
// program to quit).
#![deny(unsafe_code)]

#[cfg(feature = "gpui")]
pub mod app;
pub mod client;
#[cfg(target_os = "macos")]
pub mod cocoa;
pub mod folder;
pub mod model;
pub mod picker;
#[cfg(target_os = "windows")]
pub mod startup;
pub mod tray_look;
#[cfg(target_os = "windows")]
pub mod win32;
pub mod worker;

/// The template image of the status item, 44 by 44 RGBA pixels (`build.rs`): 22 points at twice the resolution.
#[cfg(target_os = "macos")]
pub(crate) static TEMPLATE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/template-44.rgba"));
#[cfg(target_os = "macos")]
pub(crate) const TEMPLATE_SIDE: u32 = 44;

/// Milliseconds since the epoch.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

use devtab_companion_api::layout::Layout;

/// Writes one line to the program's log — its stderr, which the service manager keeps in
/// `logs/devtab-menubar.stderr.log` (launchd, `systemd --user`; on Windows `win32` sends it there) — with the local
/// time first, so that a line can be matched to a press or a click. Every notification the program posts is written
/// here too: the system drops one silently when notifications are off.
pub fn log(line: &str) {
    eprintln!(
        "{} {line}",
        jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S%.3f %:z")
    );
}

/// [`log`] with `format!`'s arguments.
#[macro_export]
macro_rules! say {
    ($($arg:tt)*) => {
        $crate::log(&format!($($arg)*))
    };
}

/// The companion's state folder, from `HOME`.
pub fn layout() -> Option<Layout> {
    Layout::from_env()
}
