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
//! What is the same on every system is here: the requests (`client`), the menu's words from the state (`model`), the
//! thread that asks and acts (`worker`). The status item, the event loop and the notifications are macOS's
//! (`cocoa`); Linux and Windows come later with the same crates of the tray (D41).

// `unsafe` is denied here and allowed only in `cocoa`, the application's event loop and its notifications.
#![deny(unsafe_code)]

pub mod client;
#[cfg(target_os = "macos")]
pub mod cocoa;
pub mod model;
pub mod worker;

use devtab_companion_api::layout::Layout;

/// The companion's state folder, from `HOME`.
pub fn layout() -> Option<Layout> {
    Layout::from_env()
}
