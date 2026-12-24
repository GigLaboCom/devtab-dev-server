//! What Linux and Windows share: GPUI does it for both — the notifications (freedesktop notifications on Linux, toasts
//! on Windows), the window to choose a file (xdg-desktop-portal's file chooser on Linux, `IFileOpenDialog` on
//! Windows), the logs folder in the file manager — and the program's own about window.

use super::{Choose, Chosen};
use crate::worker::{Job, RevealTags};
use devtab_companion_api::admin::Notice;
use gpui::{App, PathPromptOptions, SharedString, SystemNotification, Window};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::Sender;

/// The system's notifications through GPUI, under the name the program gave itself at start (`started`). A click on
/// a terminal's notification (its body: no button is offered) goes to the worker as [`Job::Reveal`].
pub struct Notifier {
    next: Cell<u64>,
    tags: Rc<RefCell<RevealTags>>,
}

impl Notifier {
    /// Always one: GPUI drops a notification it cannot deliver (no notification daemon on Linux, notifications
    /// turned off for the program on Windows) and logs why.
    #[allow(clippy::unnecessary_wraps)] // macOS has none outside the bundle
    pub fn new(cx: &mut App, jobs: Sender<Job>) -> Option<Self> {
        let tags = Rc::new(RefCell::new(RevealTags::default()));
        let clicked = tags.clone();
        cx.on_system_notification_response(move |response, _cx| {
            if response.action_id.is_some() {
                return;
            }
            if let Some(notice) = clicked.borrow().notice_of(&response.tag) {
                let _ = jobs.send(Job::Reveal(notice));
            }
        });
        Some(Self {
            next: Cell::new(0),
            tags,
        })
    }

    pub fn post(&self, notice: &Notice, cx: &App) {
        let n = self.next.get();
        self.next.set(n + 1);
        let tag = format!("dev.devtab.menubar.{}.{n}", std::process::id());
        if let Some(id) = &notice.reveal {
            self.tags.borrow_mut().remember(tag.clone(), id.clone());
        }
        cx.show_system_notification(SystemNotification {
            tag: SharedString::from(tag),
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
#[derive(Clone)]
pub struct Frontmost;

#[allow(clippy::unnecessary_wraps)] // macOS remembers one
pub fn frontmost() -> Option<Frontmost> {
    None
}

pub fn give_back(_previous: &Frontmost) {}

/// Never asked for: with no application remembered ([`frontmost`]) there is nothing to give the keyboard back to.
pub fn is_active() -> bool {
    false
}

/// No display to choose: GPUI centres the window of New Scratch… on the main one. (On X11 the pointer's display
/// could be asked of the server; on Wayland a program is not told where the pointer is.)
pub fn pointer_display() -> Option<u32> {
    None
}

/// Shows the window of New Scratch… with the keyboard. The system decides: a shortcut's press or a click on the
/// menu lets the program take the foreground on Windows; on Linux the window manager places and focuses it by its
/// own rules.
pub fn show_picker(window: &mut Window, _cx: &mut App) {
    window.activate_window();
}

/// The window of New Scratch… in front again, with the keyboard, as far as the system allows.
pub fn raise_picker(window: &Window, _cx: &App) {
    window.activate_window();
}

/// The system's window to choose one file (or one folder), through GPUI, while it is open.
pub struct FilePanel;

impl FilePanel {
    /// Shows the system's window; `done` gets the answer once, on the main thread.
    #[allow(clippy::unnecessary_wraps)] // macOS's panel can fail to be made
    pub fn show(
        prompt: &str,
        what: Choose<'_>,
        cx: &mut App,
        done: impl FnOnce(Chosen) + 'static,
    ) -> Option<Self> {
        let folders = what != Choose::File;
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
