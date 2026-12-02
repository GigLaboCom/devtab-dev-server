//! The thread that talks to the supervisor, so that the menu never waits for it: every [`POLL`] it asks `menu-bar`
//! (the state, and the messages to post), and it does the jobs the main thread sends it: a choice of the menu, a
//! file the person chose to open, a new scratch, or the scratches' folder of the settings window. What it learns goes into [`Shared`], which the main thread looks at.

use crate::client::{self, Failure};
use crate::model::{Action, Link};
use devtab_companion_api::admin::{
    AdminRequest, BrowserDetected, BrowserShown, MenuBarState, Notice,
};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::scratch::{ScratchDirShown, ScratchOpened};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How often the supervisor is asked.
pub const POLL: Duration = Duration::from_secs(3);

/// What the main thread asks the worker to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// A choice of the menu the supervisor carries out.
    Act(Action),
    /// Open this file (absolute, chosen by the person in the system's window) on the page, as `devtab open` does:
    /// the same request, so the same rules of open files and the same "when no page is open".
    Open(PathBuf),
    /// Make an empty scratch on disk and start the page on it, as `devtab scratch new` does: the same request.
    NewScratch,
    /// The scratches' folder of the settings window, as `devtab scratch dir` asks for it or changes it: the same
    /// request.
    ScratchFolder(FolderJob),
}

/// What the settings window asks about the scratches' folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderJob {
    /// The folder in effect (`devtab scratch dir`).
    Show,
    /// Keep the scratches in this folder (absolute, chosen by the person in the system's window).
    Set(PathBuf),
    /// Back to the default folder (`devtab scratch dir --default`).
    Default,
}

/// What the supervisor said of the scratches' folder, for the settings window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Folder {
    Shown(ScratchDirShown),
    /// It refused, or could not be asked: the sentence. What the folder is then stays as it was shown.
    Failed(String),
}

/// What the worker found, for the main thread.
#[derive(Debug)]
pub struct Shared {
    pub link: Link,
    /// Notifications to post, oldest first: the supervisor's messages, and what went wrong with a choice.
    pub notices: Vec<Notice>,
    /// Quit was chosen and done: the program ends.
    pub quit: bool,
    /// The last answer about the scratches' folder, and how many there were (the settings window redraws on a new
    /// one).
    pub folder: Option<Folder>,
    pub folder_answers: u64,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            link: Link::Starting,
            notices: Vec::new(),
            quit: false,
            folder: None,
            folder_answers: 0,
        }
    }
}

/// The shared state, also after a thread panicked while holding it.
pub fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn tell(shared: &Mutex<Shared>, body: String) {
    lock(shared).notices.push(Notice {
        title: "DevTab.Dev".into(),
        body,
    });
}

/// Asks the state once and keeps it, with the messages to post.
pub fn refresh(layout: &Layout, shared: &Mutex<Shared>) {
    let link = match client::ask(layout, &AdminRequest::MenuBar) {
        Ok(value) => match serde_json::from_value::<MenuBarState>(value) {
            Ok(mut state) => {
                let notices = std::mem::take(&mut state.notices);
                lock(shared).notices.extend(notices);
                Link::Connected(state)
            }
            Err(_) => Link::Failed(
                "its answer was not understood; is it the same version? (`devtab about`)".into(),
            ),
        },
        Err(Failure::NotRunning) => Link::NotRunning,
        Err(Failure::Said(message)) => Link::Failed(message),
    };
    lock(shared).link = link;
}

/// Does a choice the supervisor carries out, as `devtab` would; what went wrong becomes a notification.
pub fn act(layout: &Layout, shared: &Mutex<Shared>, action: Action) {
    let request = match action {
        Action::OpenPage => AdminRequest::BrowserOpen,
        Action::Pause => AdminRequest::Pause,
        Action::Resume => AdminRequest::Resume,
        Action::Quit => AdminRequest::Stop,
        // The program's own (Open File… asks the system's window first and sends `Job::Open`; New Scratch hands the
        // activation on first and sends `Job::NewScratch`); never sent here.
        Action::OpenFile
        | Action::NewScratch
        | Action::OpenLogs
        | Action::About
        | Action::Settings => return,
    };
    match client::ask(layout, &request) {
        Ok(_) => {}
        // Quit with the companion already stopped: only the menu bar ends.
        Err(Failure::NotRunning) if action == Action::Quit => {}
        Err(Failure::NotRunning) => {
            tell(
                shared,
                "The DevTab.Dev companion is not running: start it with `devtab start`.".into(),
            );
        }
        Err(Failure::Said(message)) => tell(shared, message),
    }
    if action == Action::Quit {
        lock(shared).quit = true;
    }
}

/// The bundle identifier of the browser an opening's page is expected in: the browser and profile an opening would
/// start (`browser-detect`, as `devtab browser detect` asks), else the browser set (`browser-show`). Both requests
/// only read.
pub fn browser_bundle(layout: &Layout) -> Option<&'static str> {
    let detected = client::ask(layout, &AdminRequest::BrowserDetect)
        .ok()
        .and_then(|v| serde_json::from_value::<BrowserDetected>(v).ok())
        .and_then(|d| d.chosen.map(|c| c.kind));
    let kind = detected.or_else(|| {
        client::ask(layout, &AdminRequest::BrowserShow)
            .ok()
            .and_then(|v| serde_json::from_value::<BrowserShown>(v).ok())
            .and_then(|s| s.kind)
    })?;
    Some(devtab_companion_api::platform::browser_bundle_id(kind))
}

/// Opens a file the person chose, with the request `devtab open <file>` sends. What the supervisor did about the
/// page (told it, started the browser, a notification) is its own business, as for `devtab open`; what went wrong
/// becomes a notification without the file's path (the menu bar shows no path: a notification is on the screen,
/// in screenshots and screen sharing), and `devtab open` in a terminal says the whole sentence.
///
/// Before the request, `yield_to` gets the browser's bundle identifier: the menu bar program, active after its
/// window, hands its activation on so that the page's `windows.update` can bring the browser in front (macOS 14 and
/// later). It has to come first: the supervisor answers only after it told the page.
pub fn open(
    layout: &Layout,
    shared: &Mutex<Shared>,
    file: &std::path::Path,
    yield_to: &dyn Fn(&str),
) {
    if let Some(bundle) = browser_bundle(layout) {
        yield_to(bundle);
    }
    let request = AdminRequest::Open {
        path: file.to_string_lossy().into_owned(),
        line: None,
        column: None,
        read_only: false,
    };
    match client::ask(layout, &request) {
        Ok(_) => {}
        Err(Failure::NotRunning) => tell(
            shared,
            "The DevTab.Dev companion is not running: start it with `devtab start`, then open the file again."
                .into(),
        ),
        Err(Failure::Said(_)) => tell(
            shared,
            "DevTab.Dev did not open the file: `devtab open` with the file, in a terminal, says why.".into(),
        ),
    }
}

/// Makes a new scratch with the request `devtab scratch new` sends, and the page on it. As for a file, the browser
/// gets the activation first (`yield_to`), then the request: the supervisor starts the browser on the scratch's
/// address. What went wrong becomes a notification without a name or a path; `devtab scratch new` in a terminal
/// says the whole sentence.
pub fn new_scratch(layout: &Layout, shared: &Mutex<Shared>, yield_to: &dyn Fn(&str)) {
    if let Some(bundle) = browser_bundle(layout) {
        yield_to(bundle);
    }
    match client::ask(layout, &AdminRequest::ScratchNew { open: true }) {
        Ok(value) => {
            let opened = serde_json::from_value::<ScratchOpened>(value).is_ok_and(|o| o.opened);
            if !opened {
                tell(
                    shared,
                    "DevTab.Dev made the scratch, but the page did not open: `devtab scratch list` and \
                     `devtab browser detect`, in a terminal, say why."
                        .into(),
                );
            }
        }
        Err(Failure::NotRunning) => tell(
            shared,
            "The DevTab.Dev companion is not running: start it with `devtab start`, then make the scratch again."
                .into(),
        ),
        Err(Failure::Said(_)) => tell(
            shared,
            "DevTab.Dev did not make a scratch: `devtab scratch new`, in a terminal, says why.".into(),
        ),
    }
}

/// Asks for the scratches' folder, or changes it, with the request `devtab scratch dir` sends, and keeps the answer
/// for the settings window. The settings window shows the folder: the person chose it there or with `devtab`.
pub fn scratch_folder(layout: &Layout, shared: &Mutex<Shared>, job: &FolderJob) {
    let request = match job {
        FolderJob::Show => AdminRequest::ScratchDir {
            dir: None,
            reset: false,
        },
        FolderJob::Set(dir) => AdminRequest::ScratchDir {
            dir: Some(dir.to_string_lossy().into_owned()),
            reset: false,
        },
        FolderJob::Default => AdminRequest::ScratchDir {
            dir: None,
            reset: true,
        },
    };
    let folder = match client::ask(layout, &request) {
        Ok(value) => match serde_json::from_value::<ScratchDirShown>(value) {
            Ok(shown) => Folder::Shown(shown),
            Err(_) => Folder::Failed(
                "The companion's answer was not understood; is it the same version? (`devtab about`)".into(),
            ),
        },
        Err(Failure::NotRunning) => Folder::Failed(
            "The DevTab.Dev companion is not running: start it with `devtab start`.".into(),
        ),
        Err(Failure::Said(message)) => Folder::Failed(message),
    };
    let mut shared = lock(shared);
    shared.folder = Some(folder);
    shared.folder_answers += 1;
}

/// The worker's loop: a job as soon as it comes, the state after it and every [`POLL`]. Ends when the main thread
/// drops its sender, or after Quit.
pub fn run(
    layout: &Layout,
    jobs: &Receiver<Job>,
    shared: &Arc<Mutex<Shared>>,
    yield_to: &dyn Fn(&str),
) {
    loop {
        refresh(layout, shared);
        match jobs.recv_timeout(POLL) {
            Ok(Job::Act(action)) => {
                act(layout, shared, action);
                if lock(shared).quit {
                    return;
                }
            }
            Ok(Job::Open(file)) => open(layout, shared, &file, yield_to),
            Ok(Job::NewScratch) => new_scratch(layout, shared, yield_to),
            Ok(Job::ScratchFolder(job)) => scratch_folder(layout, shared, &job),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_supervisor_the_state_is_not_running_and_a_choice_says_how_to_start_it() {
        let home = std::env::temp_dir().join(format!("dtmb-worker-{}", std::process::id()));
        let layout = Layout::for_home(&home);
        let shared = Mutex::new(Shared::default());
        refresh(&layout, &shared);
        assert_eq!(lock(&shared).link, Link::NotRunning);
        act(&layout, &shared, Action::Pause);
        let notices = std::mem::take(&mut lock(&shared).notices);
        assert_eq!(notices.len(), 1);
        assert!(notices[0].body.contains("`devtab start`"));
        assert!(!lock(&shared).quit);
        // Quit still ends the menu bar, and says nothing.
        act(&layout, &shared, Action::Quit);
        assert!(lock(&shared).quit);
        assert!(lock(&shared).notices.is_empty());
    }

    #[test]
    fn a_new_scratch_without_a_supervisor_says_how_to_start_it() {
        let home = std::env::temp_dir().join(format!("dtmb-scratch-{}", std::process::id()));
        let layout = Layout::for_home(&home);
        let shared = Mutex::new(Shared::default());
        let yielded = std::cell::Cell::new(false);
        new_scratch(&layout, &shared, &|_| yielded.set(true));
        assert!(!yielded.get());
        let notices = std::mem::take(&mut lock(&shared).notices);
        assert_eq!(notices.len(), 1);
        assert!(notices[0].body.contains("`devtab start`"));
    }

    #[test]
    fn the_scratches_folder_without_a_supervisor_says_how_to_start_it_in_the_window_not_a_notification()
     {
        let home = std::env::temp_dir().join(format!("dtmb-folder-{}", std::process::id()));
        let layout = Layout::for_home(&home);
        let shared = Mutex::new(Shared::default());
        scratch_folder(&layout, &shared, &FolderJob::Set(home.join("scratches")));
        let shared = lock(&shared);
        assert_eq!(shared.folder_answers, 1);
        assert!(
            matches!(&shared.folder, Some(Folder::Failed(m)) if m.contains("`devtab start`")),
            "{:?}",
            shared.folder
        );
        assert!(shared.notices.is_empty());
    }

    #[test]
    fn opening_without_a_supervisor_says_how_to_start_it_and_names_no_path() {
        let home = std::env::temp_dir().join(format!("dtmb-open-{}", std::process::id()));
        let layout = Layout::for_home(&home);
        let shared = Mutex::new(Shared::default());
        let yielded = std::cell::Cell::new(false);
        open(
            &layout,
            &shared,
            std::path::Path::new("/tmp/secret-project/notes.md"),
            &|_| yielded.set(true),
        );
        // No supervisor, no browser to hand the activation to.
        assert!(!yielded.get());
        let notices = std::mem::take(&mut lock(&shared).notices);
        assert_eq!(notices.len(), 1);
        assert!(notices[0].body.contains("`devtab start`"));
        assert!(!notices[0].body.contains("secret-project"));
    }
}
