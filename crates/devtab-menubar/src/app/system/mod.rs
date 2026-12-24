//! What the GPUI application asks of the system beyond GPUI itself, one file per system with the same names; the rest
//! of `app` names no system. Every item, and where each system gets it:
//!
//! | | macOS (`macos.rs`, through `cocoa`) | Linux (`linux.rs`) | Windows (`windows.rs`) |
//! |---|---|---|---|
//! | the application | GPUI's, without a Dock icon (the `Accessory` policy) | GPUI's, on X11 or Wayland | GPUI's |
//! | its name to the system | the bundle's | "DevTab.Dev" in its notifications | the `AppUserModelID` `dev.devtab.menubar`, "DevTab.Dev" |
//! | the status item's image (`tray_look`) | the template, dimmed by the system; or the colour icon | a white or black silhouette (GNOME, else the portal's colour scheme) or the colour icon, swapped | a white or black silhouette by the taskbar's theme (`SystemUsesLightTheme`) or the colour icon, at the notification area's size, swapped |
//! | the windows' font | the system's | the desktop's, named by the program | the system's |
//! | notifications | `UNUserNotificationCenter`, inside the bundle only | freedesktop notifications (GPUI) | toasts (GPUI) |
//! | the about window | the standard panel | the program's own window (`about.rs`) | the same |
//! | the logs folder | Finder | the file manager (GPUI: `xdg-open`) | Explorer (GPUI) |
//! | the window to choose a file | `NSOpenPanel`, over a full-screen browser too | the desktop's, through xdg-desktop-portal (GPUI) | `IFileOpenDialog` (GPUI) |
//! | the application in front, given back after Cancel | `NSWorkspace` | the window manager's | the system's (the dialog's owner) |
//! | the browser allowed in front | yield of activation | the window manager's | `AllowSetForegroundWindow` (`win32`) |
//! | the system-wide shortcuts | Carbon (`global-hotkey`) | an X11 key grab; none on Wayland | `RegisterHotKey` |
//! | the window of New Scratch… | a non-activating panel over the application in front, a full-screen one too, on the pointer's display | a normal window, placed and focused by the window manager | a tool window above the others |
//! | whether it really lost the keyboard | as GPUI says | the X server's focus, asked (`x11rb`): a key grab is no loss | as GPUI says |
//! | a shortcut beside its menu item | the menu's accelerator | none (the item's menu carries none) | after a tab, as Windows' menus show one |
//!
//! Linux and Windows share what GPUI does for both (`portable.rs`).

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(target_os = "macos"))]
mod portable;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(not(target_os = "macos"))]
pub use portable::*;
#[cfg(target_os = "windows")]
pub use windows::*;

/// What the window lets the person choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choose<'a> {
    File,
    /// A folder, also one made there (where the system's window makes folders).
    Folder,
    /// A folder that is there already, with a sentence above the folders: on macOS; the windows of the other systems
    /// have no place for one, and say what the folder is for on the button.
    ExistingFolder(&'a str),
}

/// What the window to choose a file answers: the path chosen, `None` for Cancel, or why the window could not be
/// shown (Linux: no xdg-desktop-portal with a file chooser).
pub type Chosen = Result<Option<std::path::PathBuf>, String>;
