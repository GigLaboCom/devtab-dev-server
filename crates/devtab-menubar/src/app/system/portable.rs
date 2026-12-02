//! What Linux and Windows share: GPUI does it for both — the notifications (freedesktop notifications on Linux, toasts
//! on Windows), the window to choose a file (xdg-desktop-portal's file chooser on Linux, `IFileOpenDialog` on
//! Windows), the logs folder in the file manager — and the program's own about window.

use super::Chosen;
use devtab_companion_api::admin::Notice;
use gpui::{App, PathPromptOptions, SharedString, SystemNotification};
use std::cell::Cell;
use std::path::Path;

/// The system's notifications through GPUI, under the name the program gave itself at start (`started`).
pub struct Notifier {
    next: Cell<u64>,
}

impl Notifier {
    /// Always one: GPUI drops a notification it cannot deliver (no notification daemon on Linux, notifications
    /// turned off for the program on Windows) and logs why.
    #[allow(clippy::unnecessary_wraps)] // macOS has none outside the bundle
    pub fn new(_cx: &mut App) -> Option<Self> {
        Some(Self { next: Cell::new(0) })
    }

    pub fn post(&self, notice: &Notice, cx: &App) {
        let n = self.next.get();
        self.next.set(n + 1);
        cx.show_system_notification(SystemNotification {
            tag: SharedString::from(format!("dev.devtab.menubar.{}.{n}", std::process::id())),
            title: SharedString::from(notice.title.clone()),
            body: SharedString::from(notice.body.clone()),
            actions: Vec::new(),
        });
    }
}

/// The program's own about window: these systems have no standard one.
pub fn about(cx: &mut App) {
    crate::app::about::open(cx);
}

/// The logs folder in the file manager (`xdg-open` on Linux, Explorer on Windows); `false` when there is none yet.
pub fn open_folder(path: &Path, cx: &App) -> bool {
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        return false;
    }
    cx.open_with_system(path);
    true
}

/// No application to give the keyboard back to: when the window to choose a file closes, the system puts the window
/// that was in front before back in front.
pub struct Frontmost;

#[allow(clippy::unnecessary_wraps)] // macOS remembers one
pub fn frontmost() -> Option<Frontmost> {
    None
}

pub fn give_back(_previous: &Frontmost) {}

/// The system's window to choose one file (or one folder), through GPUI, while it is open.
pub struct FilePanel;

impl FilePanel {
    /// Shows the system's window; `done` gets the answer once, on the main thread.
    #[allow(clippy::unnecessary_wraps)] // macOS's panel can fail to be made
    pub fn show(
        prompt: &str,
        folders: bool,
        cx: &mut App,
        done: impl FnOnce(Chosen) + 'static,
    ) -> Option<Self> {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: false,
            prompt: Some(SharedString::from(prompt.to_owned())),
        });
        cx.spawn(async move |_| {
            let chosen = match answer.await {
                Ok(Ok(paths)) => Ok(paths.and_then(|p| p.into_iter().next())),
                Ok(Err(e)) => Err(e.to_string()),
                // The platform dropped the request: as Cancel.
                Err(_) => Ok(None),
            };
            done(chosen);
        })
        .detach();
        Some(Self)
    }

    /// The system's window cannot be brought back from here; the system keeps it in front of the program's.
    pub fn front(&self) {}
}
