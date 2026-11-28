//! `devtab-open`, the system's entry "Open With". It never reads the file and never talks to the browser: it hands
//! the path the system gave to the supervisor's `open.sock` (`devtab_companion_api::open`), which decides
//! everything — and, on macOS, yields its activation to the browser the supervisor names, so that the page can bring
//! its window forward.
//!
//! Two ways in:
//!
//! - `devtab-open --file -- <path>`: exactly one argument after `--`, taken as data (a path, or a `file://`
//!   address); nothing is executed, nothing else is read from the command line. For tests, the systems that start a
//!   command per file (later), and by hand.
//! - Started by Launch Services inside its application bundle (`DevTab.Dev Open.app`, `LSUIElement`: no window, no
//!   Dock icon) without arguments: the "open documents" Apple events, one or several files each, until it has been
//!   idle for two seconds (`cocoa`).
//!
//! When the supervisor is not running it asks launchd to start it, as the relay does (`devtab_host::start`).

// `unsafe` is denied here and allowed only in `cocoa`, the application's event loop (AppKit through `objc2`).
#![deny(unsafe_code)]

pub mod args;
#[cfg(target_os = "macos")]
pub mod cocoa;
pub mod send;

use devtab_companion_api::layout::Layout;

/// The companion's state folder, from `HOME`.
pub fn layout() -> Option<Layout> {
    Layout::from_env()
}
