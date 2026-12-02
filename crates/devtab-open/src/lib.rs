//! `devtab-open`, the system's entries "Open With" and links of the companion's scheme. It never reads the file and
//! never talks to the browser: it hands the path or the link the system gave to the supervisor's `open.sock`
//! (`devtab_companion_api::open`), which decides everything — and lets the browser the supervisor names bring its
//! window forward: on macOS it yields its activation, on Windows it passes its right to the foreground (`windows`).
//!
//! The ways in:
//!
//! - `devtab-open --file -- <path>` and `devtab-open --url -- <link>`: exactly one argument after `--`, taken as
//!   data (a path or a `file://` address; a link `devtab://file/…`); nothing is executed, nothing else is read from
//!   the command line. For tests, the systems that start a command per file or link (Linux's desktop entries;
//!   Windows registers `"…\devtab-open.exe" --file -- "%1"` and `--url -- "%1"`), and by hand. On Windows it is a
//!   program of the Windows subsystem, so that Explorer shows no console window (`windows`).
//! - Started by Launch Services inside one of its application bundles (`LSUIElement`: no window, no Dock icon)
//!   without arguments: `DevTab.Dev Open.app` receives the "open documents" Apple events, `DevTab.Dev Link.app` the
//!   "get URL" ones, until it has been idle for two seconds (`cocoa`). Which bundle it runs in is read from the
//!   bundle's `Info.plist` (`args::bundle_entry`); each takes only its own entry.
//!
//! When the supervisor is not running it asks the service manager to start it, as the relay does
//! (`devtab_host::start`).

// `unsafe` is denied here and allowed only in `cocoa`, the application's event loop (AppKit through `objc2`), and in
// `windows`, the console and the foreground on Windows (`windows-sys`).
#![deny(unsafe_code)]

pub mod args;
#[cfg(target_os = "macos")]
pub mod cocoa;
pub mod send;
#[cfg(windows)]
pub mod windows;

use devtab_companion_api::layout::Layout;

/// The companion's state folder, from `HOME`.
pub fn layout() -> Option<Layout> {
    Layout::from_env()
}
