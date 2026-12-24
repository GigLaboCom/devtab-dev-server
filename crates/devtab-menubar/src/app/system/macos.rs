//! macOS: the services `cocoa` gives both implementations, under the names the GPUI application uses.

use super::{Choose, Chosen};
use crate::cocoa;
use crate::tray_look::{self, Look, Surroundings};
use crate::{TEMPLATE, TEMPLATE_SIDE};
use devtab_companion_api::admin::Notice;
use devtab_companion_api::menubar::{Hotkey, System, TrayIconStyle};
use gpui::{App, Window, WindowKind, WindowingRequest};
use muda::accelerator::Accelerator;
use objc2::rc::Retained;
use objc2_app_kit::NSRunningApplication;
use std::cell::Cell;
use std::path::Path;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// The program, in a sentence of the settings window, and what the person's machine is called there.
pub const PROGRAM: &str = "the menu bar program";
pub const MACHINE: &str = "Mac";
/// Why there are no system-wide shortcuts when the system gave the program no registrar.
pub const NO_REGISTRAR: &str = "this Mac gave the program no system-wide shortcuts";

/// GPUI's application: no Dock icon and no menu of its own, also run bare — the `Accessory` policy, before the loop
/// starts (windows are still drawn).
pub fn application() -> gpui::Application {
    gpui_platform::application().with_windowing(WindowingRequest::Headless)
}

/// Once the loop runs: nothing on macOS, where the bundle names the program.
pub fn started(_cx: &mut App) {}

/// The system's font has a bold face of its own: gpui-component keeps to it.
pub fn keep_font(_cx: &mut App) {}

/// Whether something outside asked the program to quit: never here (`devtab menubar off` boots its launchd agent
/// out, whose signal ends the program).
pub fn asked_to_quit() -> bool {
    false
}

/// The system's notifications, from the application bundle (`None` run bare: they are printed then). A click on a
/// terminal's notification goes to the worker as `Job::Reveal`.
pub struct Notifier(cocoa::Notifier);

impl Notifier {
    pub fn new(_cx: &mut App, jobs: std::sync::mpsc::Sender<crate::worker::Job>) -> Option<Self> {
        cocoa::Notifier::new(jobs).map(Self)
    }

    pub fn post(&self, notice: &Notice, _cx: &App) {
        self.0.post(notice);
    }
}

/// The standard about panel, from the bundle's `Info.plist` and icon.
pub fn about(_cx: &mut App) {
    if let Some(mtm) = objc2::MainThreadMarker::new() {
        cocoa::about(mtm);
    }
}

/// The logs folder in Finder; `false` when there is none yet.
pub fn open_folder(path: &Path, _cx: &App) -> bool {
    cocoa::open_folder(path)
}

/// The colour icons at the template's size (`build.rs`), for the Colour setting: lit while the companion answers,
/// grey when it does not.
static COLOUR_LIT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/colour-lit-44.rgba"));
static COLOUR_DIM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/colour-dim-44.rgba"));

/// The look for the setting: the template on Automatic (the system paints it for the menu bar, so nothing here is
/// read or followed), the colour icon on Colour.
pub fn look(style: TrayIconStyle, _cx: &App) -> Look {
    tray_look::look(System::MacOs, style, Surroundings::default())
}

/// The status item, with the image of `look`.
pub fn new_tray(builder: TrayIconBuilder, look: Look) -> Result<TrayIcon, String> {
    let tray = builder
        .build()
        .map_err(|e| format!("the status item cannot be made: {e}"))?;
    show(&tray, look, true);
    Ok(tray)
}

/// Puts `look`'s image in the status item, lit or dimmed: the template as the system draws a disabled one
/// (`appearsDisabled`), the colour icon in its grey drawing.
pub fn show(tray: &TrayIcon, look: Look, lit: bool) {
    let (pixels, template) = match look {
        Look::Colour => (if lit { COLOUR_LIT } else { COLOUR_DIM }, false),
        Look::Template | Look::White | Look::Black => (TEMPLATE, true),
    };
    match Icon::from_rgba(pixels.to_vec(), TEMPLATE_SIDE, TEMPLATE_SIDE) {
        Ok(icon) => {
            let _ = if template {
                tray.set_icon_templated(Some(icon))
            } else {
                tray.set_icon(Some(icon))
            };
        }
        Err(e) => crate::say!("devtab-menubar: the menu bar's image cannot be used: {e}"),
    }
    cocoa::dim(tray, template && !lit);
}

/// The application in front before the program asked for the keyboard.
pub type Frontmost = Retained<NSRunningApplication>;

pub fn frontmost() -> Option<Frontmost> {
    cocoa::frontmost()
}

/// Gives the keyboard back after a cancelled window (cooperative activation, macOS 14 and later).
pub fn give_back(previous: &Frontmost) {
    cocoa::give_back(previous);
}

/// Whether the program is the active application now (Enter in the window of New Scratch… brought it forward).
pub fn is_active() -> bool {
    cocoa::is_active()
}

/// The window of New Scratch…: a non-activating panel (GPUI's `PopUp`) that takes the keyboard without bringing the
/// program forward, shown by [`show_picker`].
pub const PICKER: WindowKind = WindowKind::PopUp;

/// The display the pointer is on, as GPUI numbers displays: the window of New Scratch… opens there.
pub fn pointer_display() -> Option<u32> {
    cocoa::pointer_display()
}

/// Shows the window of New Scratch… over the application in front, a full-screen one too, with the keyboard
/// (`cocoa::float`), once GPUI's update has returned: the system tells GPUI of the key window at once.
pub fn show_picker(window: &mut Window, cx: &mut App) {
    match cocoa::native_window(window) {
        Some(native) => cx
            .foreground_executor()
            .spawn(async move { cocoa::float(&native) })
            .detach(),
        None => window.activate_window(),
    }
}

/// The window of New Scratch… in front again, with the keyboard (`cocoa::raise`), after GPUI's update.
pub fn raise_picker(window: &Window, cx: &App) {
    if let Some(native) = cocoa::native_window(window) {
        cx.foreground_executor()
            .spawn(async move { cocoa::raise(&native) })
            .detach();
    }
}

/// Lets the browser of `bundle` make itself active once the page asks.
pub fn yield_to(bundle: &str) {
    cocoa::yield_to(bundle);
}

/// No reason against a registrar: Carbon's shortcuts need no permission.
pub fn shortcuts_unavailable(_cx: &App) -> Option<String> {
    None
}

/// A menu item's words and the shortcut beside it: the menu's own accelerator (⌃⌥⌘O at the right).
pub fn menu_item(label: &str, hint: Option<Hotkey>) -> (String, Option<Accelerator>) {
    (
        label.to_owned(),
        hint.and_then(|h| h.to_string().parse::<Accelerator>().ok()),
    )
}

/// The system's window to choose one file (or one folder), while it is open.
pub struct FilePanel(cocoa::FilePanel);

impl FilePanel {
    /// Shows `NSOpenPanel` over the space in front, a full-screen browser's too; `done` gets the answer once.
    pub fn show(
        prompt: &str,
        what: Choose<'_>,
        _cx: &mut App,
        done: impl FnOnce(Chosen) + 'static,
    ) -> Option<Self> {
        let done = Cell::new(Some(done));
        let answer = move |file| {
            if let Some(done) = done.take() {
                done(Ok(file));
            }
        };
        match what {
            Choose::File => cocoa::FilePanel::show(prompt, answer),
            Choose::Folder => cocoa::FilePanel::show_folder(prompt, None, answer),
            Choose::ExistingFolder(sentence) => {
                cocoa::FilePanel::show_folder(prompt, Some(sentence), answer)
            }
        }
        .map(Self)
    }

    /// In front again (a second press while it is open).
    pub fn front(&self) {
        self.0.front();
    }
}

/// Whether the keyboard has really left the window when GPUI says it has: always (Carbon's shortcuts take no keyboard
/// from the window that has it).
pub fn keyboard_left(_window: &Window) -> bool {
    true
}
