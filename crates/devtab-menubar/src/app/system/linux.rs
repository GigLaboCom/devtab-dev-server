//! Linux: GPUI on X11 or Wayland, the icon as a `StatusNotifierItem` (`tray-icon`'s `ksni`: over D-Bus, on threads of
//! its own, no GTK), the shortcuts as an X11 key grab.
//!
//! The icon shows where the desktop hosts `StatusNotifierItem`s: KDE Plasma, Xfce, Cinnamon, MATE, and GNOME with the
//! `AppIndicator` extension (Ubuntu's own, `ubuntu-appindicators`, is on by default). Plain GNOME has no host: the
//! program then runs without an icon, its shortcuts still work, and `devtab menubar status` says the icon cannot
//! show.

use devtab_companion_api::menubar::Hotkey;
use gpui::{App, WindowKind};
use muda::accelerator::Accelerator;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// The program, in a sentence of the settings window, and what the person's machine is called there.
pub const PROGRAM: &str = "DevTab.Dev's tray program";
pub const MACHINE: &str = "computer";
/// Why there are no system-wide shortcuts when the system gave the program no registrar.
pub const NO_REGISTRAR: &str = "the desktop gave the program no system-wide shortcuts";

/// The colour icons, 32 by 32 RGBA pixels (`build.rs`): lit while the companion answers, grey when it does not.
static LIT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/tray-lit-32.rgba"));
static DIM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/tray-dim-32.rgba"));
const SIDE: u32 = 32;

/// The window of New Scratch…: a normal window. GPUI's `PopUp` on X11 is an override-redirect window the window
/// manager never gives the keyboard to, and Wayland has no window above the others for a program.
pub const PICKER: WindowKind = WindowKind::Normal;

/// GPUI's application, on the display server the environment names (Wayland first, then X11).
pub fn application() -> gpui::Application {
    gpui_platform::application()
}

/// Once the loop runs: the name the notifications come under.
pub fn started(cx: &mut App) {
    cx.set_app_identity("dev.devtab.menubar", "DevTab.Dev");
}

fn icon(lit: bool) -> Result<Icon, String> {
    Icon::from_rgba(if lit { LIT } else { DIM }.to_vec(), SIDE, SIDE)
        .map_err(|e| format!("the tray's image cannot be used: {e}"))
}

/// The `StatusNotifierItem`, lit; its title is what a desktop reads out or lists for it.
pub fn new_tray(builder: TrayIconBuilder) -> Result<TrayIcon, String> {
    builder
        .with_icon(icon(true)?)
        .with_title("DevTab.Dev")
        .build()
        .map_err(|e| format!("the tray icon cannot be made: {e}"))
}

/// The grey icon while the supervisor does not answer, the lit one when it does.
pub fn dim(tray: &TrayIcon, dimmed: bool) {
    if let Ok(icon) = icon(!dimmed) {
        let _ = tray.set_icon(Some(icon));
    }
}

/// Nothing to hand on: on X11 the window manager lets the browser raise its window when the page asks, or marks it
/// as wanting attention; on Wayland raising takes an activation token, which a shortcut's press does not give this
/// program.
pub fn yield_to(_bundle: &str) {}

/// Why there is no registrar, when GPUI is not on X11: Wayland keeps the system-wide shortcuts to the desktop, and
/// `global-hotkey`'s grab of `XWayland`'s keys would be heard only while an X11 window has the keyboard.
pub fn shortcuts_unavailable(cx: &App) -> Option<String> {
    match cx.compositor_name() {
        "X11" => None,
        "Wayland" => Some(
            "on Wayland the desktop keeps every system-wide shortcut and lends none to a program (in an X11 \
             session it works)"
                .to_owned(),
        ),
        other => Some(format!("the program has no X11 display ({other})")),
    }
}

/// A menu item's words, without a shortcut: the `StatusNotifierItem`'s menu carries none from `tray-icon`.
pub fn menu_item(label: &str, _hint: Option<Hotkey>) -> (String, Option<Accelerator>) {
    (label.to_owned(), None)
}
