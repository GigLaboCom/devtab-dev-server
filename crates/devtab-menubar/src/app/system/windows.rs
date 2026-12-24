//! Windows: GPUI's application, the icon in the notification area (`tray-icon`, the shell's `Shell_NotifyIcon`), the
//! shortcuts through `RegisterHotKey` (`global-hotkey`), both on the main thread, whose messages GPUI's loop
//! dispatches; the few calls neither makes are `win32`'s, the window that asks the program to quit among them.

use crate::tray_look::{self, Look, Surroundings};
use crate::win32;
use devtab_companion_api::menubar::{Hotkey, System, TrayIconStyle};
use gpui::{App, Window, WindowKind};
use muda::accelerator::Accelerator;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// The program, in a sentence of the settings window, and what the person's machine is called there.
pub const PROGRAM: &str = "DevTab.Dev's tray program";
pub const MACHINE: &str = "computer";
/// Why there are no system-wide shortcuts when the system gave the program no registrar.
pub const NO_REGISTRAR: &str = "Windows gave the program no system-wide shortcuts";

/// The program's `AppUserModelID`: the name Windows shows its notifications under ("DevTab.Dev"). GPUI writes it the
/// first time it posts one, as Windows wants for a program without a Start menu shortcut:
/// `HKCU\Software\Classes\AppUserModelId\dev.devtab.menubar` (`DisplayName`); `devtab menubar off` removes it.
pub const APP_ID: &str = devtab_companion_api::MENU_BAR_LAUNCHD_LABEL;

/// The icons at the notification area's sizes (`build.rs`), lit while the companion answers and dimmed when it does
/// not: the colour icon, and the silhouette in white and in black.
const SIDES: [u32; 5] = [16, 20, 24, 32, 40];
type Sizes = [&'static [u8]; 5];
static COLOUR_LIT: Sizes = [
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-lit-16.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-lit-20.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-lit-24.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-lit-32.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-lit-40.rgba")),
];
static COLOUR_DIM: Sizes = [
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-dim-16.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-dim-20.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-dim-24.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-dim-32.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-dim-40.rgba")),
];
static WHITE_LIT: Sizes = [
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-white-lit-16.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-white-lit-20.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-white-lit-24.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-white-lit-32.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-white-lit-40.rgba")),
];
static WHITE_DIM: Sizes = [
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-white-dim-16.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-white-dim-20.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-white-dim-24.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-white-dim-32.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-white-dim-40.rgba")),
];
static BLACK_LIT: Sizes = [
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-black-lit-16.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-black-lit-20.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-black-lit-24.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-black-lit-32.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-black-lit-40.rgba")),
];
static BLACK_DIM: Sizes = [
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-black-dim-16.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-black-dim-20.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-black-dim-24.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-black-dim-32.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/tray-black-dim-40.rgba")),
];

/// The window of New Scratch…: GPUI's `PopUp`, a tool window above the others and without a button on the taskbar.
pub const PICKER: WindowKind = WindowKind::PopUp;

/// GPUI's application.
pub fn application() -> gpui::Application {
    gpui_platform::application()
}

/// Once the loop runs: the identity the notifications come under, and the window `devtab menubar off` closes to make
/// the program quit (`win32::listen_for_quit`).
pub fn started(cx: &mut App) {
    cx.set_app_identity(APP_ID, "DevTab.Dev");
    if !win32::listen_for_quit() {
        crate::say!(
            "devtab-menubar: the window that asks the program to quit could not be made: `devtab menubar off` will \
             end it, its icon left until the pointer passes over it"
        );
    }
}

/// The system's font has a bold face of its own: gpui-component keeps to it.
pub fn keep_font(_cx: &mut App) {}

/// Whether `devtab menubar off` (`devtab-menubar --quit`) asked the program to quit.
pub fn asked_to_quit() -> bool {
    win32::asked_to_quit()
}

/// Which of [`SIDES`] to draw for the system's small-icon size: the smallest at least that large (the shell
/// shrinks it a little rather than stretching a smaller one), else the largest.
fn side_for(wanted: u32) -> usize {
    SIDES
        .iter()
        .position(|&side| side >= wanted)
        .unwrap_or(SIDES.len() - 1)
}

/// The look for the setting. Automatic: by the taskbar's theme (`SystemUsesLightTheme`), read again at every look,
/// so a change in Settings › Personalization › Colors is followed within a look.
pub fn look(style: TrayIconStyle, _cx: &App) -> Look {
    tray_look::look(
        System::Windows,
        style,
        Surroundings {
            desktop: None,
            dark_scheme: false,
            taskbar_light: tray_look::taskbar_light_from(win32::system_uses_light_theme()),
        },
    )
}

fn sizes(look: Look, lit: bool) -> &'static Sizes {
    match (look, lit) {
        (Look::White, true) => &WHITE_LIT,
        (Look::White, false) => &WHITE_DIM,
        (Look::Black, true) => &BLACK_LIT,
        (Look::Black, false) => &BLACK_DIM,
        (Look::Colour | Look::Template, true) => &COLOUR_LIT,
        (Look::Colour | Look::Template, false) => &COLOUR_DIM,
    }
}

fn icon(look: Look, lit: bool) -> Result<Icon, String> {
    let at = side_for(win32::small_icon_side().max(16));
    Icon::from_rgba(sizes(look, lit)[at].to_vec(), SIDES[at], SIDES[at])
        .map_err(|e| format!("the notification area's image cannot be used: {e}"))
}

/// The icon in the notification area, lit. Started before the taskbar (at sign-in), `tray-icon` adds it when the
/// taskbar comes (`TaskbarCreated`), and again after Explorer restarts.
pub fn new_tray(builder: TrayIconBuilder, look: Look) -> Result<TrayIcon, String> {
    builder
        .with_icon(icon(look, true)?)
        .build()
        .map_err(|e| format!("the notification area's icon cannot be made: {e}"))
}

/// Puts `look`'s image in the notification area, lit while the supervisor answers, dimmed when not.
pub fn show(tray: &TrayIcon, look: Look, lit: bool) {
    if let Ok(icon) = icon(look, lit) {
        let _ = tray.set_icon(Some(icon));
    }
}

/// Lets the browser bring its window to the foreground once the page asks: the program is in front right after its
/// window to choose a file or the shortcut's press, and only that process may hand the right on.
pub fn yield_to(_bundle: &str) {
    win32::allow_foreground();
}

/// No reason against a registrar: `RegisterHotKey` needs no permission.
pub fn shortcuts_unavailable(_cx: &App) -> Option<String> {
    None
}

/// A menu item's words with the shortcut after a tab, which Windows' menus show at the right as they show an
/// accelerator: `muda` takes no accelerator with the Win key (every default has it), and the shortcut is the
/// system's anyway, not the menu's.
pub fn menu_item(label: &str, hint: Option<Hotkey>) -> (String, Option<Accelerator>) {
    match hint {
        Some(h) => (format!("{label}\t{}", h.symbols()), None),
        None => (label.to_owned(), None),
    }
}

/// Whether the keyboard has really left the window when GPUI says it has: always (`RegisterHotKey` takes no keyboard
/// from the window that has it).
pub fn keyboard_left(_window: &Window) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_is_shown_after_a_tab_in_windows_words_and_never_as_an_accelerator() {
        let chord = devtab_companion_api::menubar::DEFAULT_OPEN_FILE;
        assert_eq!(
            menu_item("Open File…", Some(chord)),
            ("Open File…\tCtrl+Alt+Win+O".to_owned(), None)
        );
        assert_eq!(menu_item("About", None), ("About".to_owned(), None));
    }

    #[test]
    fn the_icon_is_the_smallest_drawing_at_least_as_large_as_the_system_asks() {
        assert_eq!(SIDES[side_for(16)], 16);
        assert_eq!(SIDES[side_for(18)], 20);
        assert_eq!(SIDES[side_for(24)], 24);
        assert_eq!(SIDES[side_for(32)], 32);
        assert_eq!(SIDES[side_for(64)], 40);
        for look in [Look::White, Look::Black, Look::Colour] {
            for lit in [true, false] {
                for (at, side) in SIDES.iter().enumerate() {
                    assert_eq!(sizes(look, lit)[at].len(), (side * side * 4) as usize);
                }
            }
        }
    }
}
