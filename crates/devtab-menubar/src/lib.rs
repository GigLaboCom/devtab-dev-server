//! `devtab-menubar`, the companion's menu bar program (D56): an icon in the menu bar and its menu — the state in
//! words and counts, "Open DevTab.Dev", "Pause Writing" or "Resume Writing", "Open Logs Folder", "About DevTab.Dev
//! Companion", "Quit DevTab.Dev Companion" — and the system notifications the supervisor asks for.
//!
//! It is a separate program without a window (`LSUIElement`), started at login by its launchd agent
//! (`devtab menubar on`); `devtabd` draws nothing. It talks to the supervisor only through the command line's socket
//! `admin.sock`, with the requests `devtab` sends: `menu-bar` every three seconds (the state and the messages to
//! post), `browser-open`, `pause`, `resume`, `stop`. So it can do nothing `devtab` cannot, and it never answers a
//! confirmation (none of its requests asks one). It shows no project's name and no path: the menu is on the screen,
//! in screenshots and screen sharing.
//!
//! Two implementations, chosen when the program is built (D57):
//!
//! * **`gpui`, the default** (`app`): a GPUI application without a Dock icon; the status item and its menu
//!   (`tray-icon`, `muda`) inside GPUI's loop; a settings window (GPUI, gpui-component); the system-wide shortcut
//!   "open a file" (`global-hotkey`): the system's window to choose a file, then the file on the page as
//!   `devtab open` opens it. Its settings are the program's own file `menubar.toml`
//!   (`devtab_companion_api::menubar`).
//! * **`appkit`, the alternative** (`cocoa::run`): the program as it was first built, on Cocoa's own event loop,
//!   without windows or a shortcut. `cargo build -p devtab-menubar --no-default-features --features appkit`.
//!
//! What is the same for both is here: the requests (`client`), the menu's words from the state (`model`), the
//! thread that asks and acts (`worker`), the model of the window of New Scratch… (`picker`, drawn by
//! `app::picker`), and the notifications, the about panel and the logs folder (`cocoa`).
//! Linux and Windows come later with the same crates of the tray (D41).

// `unsafe` is denied here and allowed only in `cocoa`, the application's event loop and its notifications.
#![deny(unsafe_code)]

#[cfg(all(target_os = "macos", feature = "gpui"))]
pub mod app;
pub mod client;
#[cfg(target_os = "macos")]
pub mod cocoa;
pub mod model;
pub mod picker;
pub mod worker;

/// The template image of the status item, 44 by 44 RGBA pixels (`build.rs`): 22 points at twice the resolution.
#[cfg(target_os = "macos")]
pub(crate) static TEMPLATE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/template-44.rgba"));
#[cfg(target_os = "macos")]
pub(crate) const TEMPLATE_SIDE: u32 = 44;

use devtab_companion_api::layout::Layout;

/// Writes one line to the program's log — its stderr, which launchd keeps in `logs/devtab-menubar.stderr.log` —
/// with the local time first, so that a line can be matched to a press or a click. Every notification the program
/// posts is written here too: the system drops one silently when notifications are off.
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
