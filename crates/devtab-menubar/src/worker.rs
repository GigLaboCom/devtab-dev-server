//! The thread that talks to the supervisor, so that the menu never waits for it: every [`POLL`] it asks `menu-bar`
//! (the state, and the messages to post), and it does the jobs the main thread sends it: a choice of the menu, a
//! file the person chose to open, the languages and the new scratch of the window of New Scratch…, the scratches'
//! folder of the settings window, or a click on a terminal's notification. What it learns goes into [`Shared`],
//! which the main thread looks at.

use crate::client::{self, Failure};
use crate::model::{Action, Link};
use crate::picker::Answer;
use devtab_companion_api::admin::{
    AdminRequest, BrowserDetected, BrowserShown, MenuBarState, Notice, TerminalPosition,
    TerminalRevealed,
};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::scratch::{
    ScratchDirShown, ScratchLanguage, ScratchLanguagesShown, ScratchOpened,
};
use devtab_companion_api::updates::{UpdateChecked, UpdateLine, UpdateStarted};
use std::collections::VecDeque;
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
    /// Add this folder (absolute, chosen by the person in the system's window) as a read-only project, as `devtab add`
    /// does: the same request, so the same rules of folders. `profile`: the id of the browser profile chosen in the
    /// menu, when there are several.
    AddProject {
        folder: PathBuf,
        profile: Option<String>,
    },
    /// Make an empty scratch in this language on disk and start the page on it, as `devtab scratch new --language`
    /// does: the same request. The answer goes to [`Shared::scratch`] for the window of New Scratch….
    NewScratch(String),
    /// The languages a scratch can be made in, as `devtab scratch languages` asks: into [`Shared::languages`].
    Languages,
    /// The scratches' folder of the settings window, as `devtab scratch dir` asks for it or changes it: the same
    /// request.
    ScratchFolder(FolderJob),
    /// The person clicked a terminal's notification (its id, `Notice::reveal`): the browser in front, then the
    /// request `devtab terminal reveal` sends, so that the page that asked shows that terminal.
    Reveal(String),
}

/// The notifications of terminals the system may still answer a click on, at most (the latest).
pub const MAX_REVEAL_TAGS: usize = 64;

/// Which terminal's notification each posted notification is: GPUI (Linux, Windows) answers a click with the tag the
/// program gave the notification, never with its words; kept in memory, so a click after a restart names nothing. On
/// macOS the id rides in the notification itself (`cocoa.rs`).
#[derive(Debug, Default)]
pub struct RevealTags {
    tags: VecDeque<(String, String)>,
}

impl RevealTags {
    /// A notification posted with `tag`, about the terminal's notification `notice`.
    pub fn remember(&mut self, tag: String, notice: String) {
        self.tags.push_back((tag, notice));
        while self.tags.len() > MAX_REVEAL_TAGS {
            self.tags.pop_front();
        }
    }

    /// The terminal's notification a click on `tag` names, while it is among the latest.
    pub fn notice_of(&self, tag: &str) -> Option<String> {
        self.tags
            .iter()
            .rev()
            .find(|(t, _)| t == tag)
            .map(|(_, n)| n.clone())
    }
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
    /// The last answer to a new scratch, and how many there were (the window of New Scratch… waits for a new one).
    pub scratch: Option<Answer>,
    pub scratch_answers: u64,
    /// The languages the supervisor last gave (`None`: not asked yet, or it could not be asked), and how many
    /// answers there were.
    pub languages: Option<Vec<ScratchLanguage>>,
    pub language_answers: u64,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            link: Link::Starting,
            notices: Vec::new(),
            quit: false,
            folder: None,
            folder_answers: 0,
            scratch: None,
            scratch_answers: 0,
            languages: None,
            language_answers: 0,
        }
    }
}

/// The shared state, also after a thread panicked while holding it.
pub fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn tell(shared: &Mutex<Shared>, body: String) {
    lock(shared).notices.push(Notice {
        title: "DevTab.Dev".into(),
        body,
        reveal: None,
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

/// `devtab terminal off|watch|allow`, with the program's own word that it comes from the menu bar (not a check: the
/// supervisor journals it and says "set from the menu bar"; a raise still needs a process it knows is not sandboxed).
fn terminal_set(position: TerminalPosition) -> AdminRequest {
    AdminRequest::TerminalSet {
        position,
        via: Some("menu-bar".into()),
    }
}

/// `devtab terminal lost-after <after>`, with the menu bar's word as in [`terminal_set`].
fn terminal_lost_after(after: devtab_companion_api::admin::LostAfter) -> AdminRequest {
    AdminRequest::TerminalLostAfter {
        after: after.word().to_owned(),
        via: Some("menu-bar".into()),
    }
}

/// The update's requests of the menu bar, as `devtab update …` sends them with the menu bar's word: the choice, the
/// update's line the menu showed (for "Prefer GitHub", which turns the source the other way).
pub fn update_request(action: Action, line: Option<&UpdateLine>) -> Option<AdminRequest> {
    let via = Some("menu-bar".to_owned());
    Some(match action {
        Action::CheckForUpdates => AdminRequest::UpdateCheck { via },
        Action::UpdateNow => AdminRequest::Update {
            end_busy: false,
            via,
        },
        Action::UpdateMode(mode) => AdminRequest::UpdateSet {
            mode: Some(mode),
            channel: None,
            source: None,
            via,
        },
        Action::PreferGithub => AdminRequest::UpdateSet {
            mode: None,
            channel: None,
            source: Some(
                if line.is_some_and(|l| l.prefer_github) {
                    "auto"
                } else {
                    "github"
                }
                .to_owned(),
            ),
            via,
        },
        _ => return None,
    })
}

/// A choice of the update: sent, and what it found or why it did not happen told as a notification.
fn act_on_update(layout: &Layout, shared: &Mutex<Shared>, action: Action) {
    let line = match &lock(shared).link {
        Link::Connected(state) => state.update.as_deref().cloned(),
        _ => None,
    };
    let Some(request) = update_request(action, line.as_ref()) else {
        return;
    };
    match client::ask(layout, &request) {
        Ok(value) if action == Action::CheckForUpdates => {
            if let Ok(checked) = serde_json::from_value::<UpdateChecked>(value) {
                let mode = line.map_or_default(|l| l.mode);
                tell(shared, crate::model::checked_words(&checked, mode));
            }
        }
        Ok(value) if action == Action::UpdateNow => {
            if let Ok(started) = serde_json::from_value::<UpdateStarted>(value)
                && started.outcome == "nothing-newer"
            {
                tell(
                    shared,
                    format!(
                        "DevTab.Dev Companion {} is the newest version.",
                        started.running
                    ),
                );
            }
        }
        Ok(_) => {}
        Err(Failure::NotRunning) => tell(
            shared,
            "The DevTab.Dev companion is not running: start it with `devtab start`.".into(),
        ),
        Err(Failure::Said(message)) => tell(shared, message),
    }
}

/// Does a choice the supervisor carries out, as `devtab` would; what went wrong becomes a notification.
pub fn act(layout: &Layout, shared: &Mutex<Shared>, action: Action) {
    if matches!(
        action,
        Action::CheckForUpdates | Action::UpdateNow | Action::UpdateMode(_) | Action::PreferGithub
    ) {
        act_on_update(layout, shared, action);
        return;
    }
    let request = match action {
        Action::OpenPage => AdminRequest::BrowserOpen,
        Action::Pause => AdminRequest::Pause,
        Action::Resume => AdminRequest::Resume,
        Action::TerminalAllow => terminal_set(TerminalPosition::Allow),
        Action::TerminalWatch => terminal_set(TerminalPosition::Watch),
        Action::TerminalOff => terminal_set(TerminalPosition::Off),
        Action::TerminalEndPage => AdminRequest::TerminalEnd {
            session: None,
            page: true,
            without_view: false,
        },
        Action::TerminalEndWithoutView => AdminRequest::TerminalEnd {
            session: None,
            page: false,
            without_view: true,
        },
        Action::TerminalLostAfter(after) => terminal_lost_after(after),
        Action::Quit => AdminRequest::Stop,
        // The program's own (Open File… and Add Project… ask the system's window first and send `Job::Open` and
        // `Job::AddProject`; New Scratch… asks its own window for the language and sends `Job::NewScratch`); never
        // sent here.
        Action::OpenFile
        | Action::NewScratch
        | Action::AddProject
        | Action::AddProjectTo
        | Action::OpenLogs
        | Action::Website
        | Action::Source
        | Action::ReportProblem
        | Action::About
        | Action::Settings
        | Action::TerminalLostAfterMenu
        | Action::UpdatesMenu
        | Action::CheckForUpdates
        | Action::UpdateNow
        | Action::UpdateMode(_)
        | Action::PreferGithub => return,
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
        // Windows: the task's repetition leaves the program off for the rest of this sign-in.
        #[cfg(windows)]
        crate::startup::note_quit(layout);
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

/// Makes a new scratch in `language` with the request `devtab scratch new --language` sends, and the page on it.
/// As for a file, the browser gets the activation first (`yield_to`), then the request: the supervisor starts the
/// browser on the scratch's address. The answer goes to [`Shared::scratch`], which the window of New Scratch… shows
/// (D62: in the window, since notifications may be off); what went wrong is a notification too, without a name or a
/// path.
pub fn new_scratch(
    layout: &Layout,
    shared: &Mutex<Shared>,
    language: &str,
    yield_to: &dyn Fn(&str),
) {
    if let Some(bundle) = browser_bundle(layout) {
        yield_to(bundle);
    }
    let request = AdminRequest::ScratchNew {
        open: true,
        language: Some(language.to_owned()),
        profile: None,
    };
    let answer = match client::ask(layout, &request) {
        Ok(value) => Answer::Made {
            opened: serde_json::from_value::<ScratchOpened>(value).is_ok_and(|o| o.opened),
        },
        Err(Failure::NotRunning) => Answer::NotRunning,
        Err(Failure::Said(message)) => Answer::Refused(message),
    };
    if let Some(sentence) = answer.sentence() {
        tell(shared, sentence);
    }
    let mut shared = lock(shared);
    shared.scratch = Some(answer);
    shared.scratch_answers += 1;
}

/// Asks for the languages a scratch can be made in, with the request `devtab scratch languages` sends: the page's
/// own list, or the companion's built-in one. Kept for the window of New Scratch…; when it cannot be asked, the
/// window keeps the list it shows.
pub fn languages(layout: &Layout, shared: &Mutex<Shared>) {
    let list = client::ask(layout, &AdminRequest::ScratchLanguages)
        .ok()
        .and_then(|v| serde_json::from_value::<ScratchLanguagesShown>(v).ok())
        .map(|shown| shown.languages);
    let mut shared = lock(shared);
    if list.is_some() {
        shared.languages = list;
    }
    shared.language_answers += 1;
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

/// A click on a terminal's notification: the browser gets the activation first (`yield_to`), as for a file, then
/// the request `devtab terminal reveal` sends; the supervisor tells the page that asked, which brings its terminal's
/// tab in front. A page that closed meanwhile is only noted in the log (the click itself said enough); a companion
/// that is not running, or a refusal, is a notification.
pub fn reveal(layout: &Layout, shared: &Mutex<Shared>, notice: &str, yield_to: &dyn Fn(&str)) {
    if let Some(bundle) = browser_bundle(layout) {
        yield_to(bundle);
    }
    let request = AdminRequest::TerminalReveal {
        notice: notice.to_owned(),
    };
    match client::ask(layout, &request) {
        Ok(value) => {
            if !serde_json::from_value::<TerminalRevealed>(value).is_ok_and(|r| r.revealed) {
                crate::say!(
                    "devtab-menubar: the page that asked for the notification is gone; nothing to show"
                );
            }
        }
        Err(Failure::NotRunning) => tell(
            shared,
            "The DevTab.Dev companion is not running: start it with `devtab start`.".into(),
        ),
        Err(Failure::Said(message)) => tell(shared, message),
    }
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
            Ok(Job::AddProject { folder, profile }) => {
                crate::folder::add(layout, shared, &folder, profile);
            }
            Ok(Job::NewScratch(language)) => new_scratch(layout, shared, &language, yield_to),
            Ok(Job::Languages) => languages(layout, shared),
            Ok(Job::ScratchFolder(job)) => scratch_folder(layout, shared, &job),
            Ok(Job::Reveal(notice)) => reveal(layout, shared, &notice, yield_to),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_names_the_terminal_s_notification_of_its_tag_among_the_latest() {
        let mut tags = RevealTags::default();
        for n in 0..=MAX_REVEAL_TAGS {
            tags.remember(format!("tag.{n}"), format!("n_{n}"));
        }
        assert_eq!(tags.notice_of("tag.0"), None, "one too many ago");
        assert_eq!(tags.notice_of("tag.1").as_deref(), Some("n_1"));
        assert_eq!(
            tags.notice_of(&format!("tag.{MAX_REVEAL_TAGS}")),
            Some(format!("n_{MAX_REVEAL_TAGS}"))
        );
        assert_eq!(tags.notice_of("dev.devtab.menubar.1.0"), None);
    }

    #[test]
    fn a_click_without_a_supervisor_says_how_to_start_it() {
        let home = std::env::temp_dir().join(format!("dtmb-reveal-{}", std::process::id()));
        let layout = Layout::for_home(&home);
        let shared = Mutex::new(Shared::default());
        let yielded = std::cell::Cell::new(false);
        reveal(&layout, &shared, "n_q2x7aak3m9", &|_| yielded.set(true));
        assert!(!yielded.get(), "no browser to yield to");
        let notices = std::mem::take(&mut lock(&shared).notices);
        assert_eq!(notices.len(), 1);
        assert!(notices[0].body.contains("`devtab start`"));
        assert_eq!(notices[0].reveal, None);
    }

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
    fn the_terminal_items_send_what_devtab_terminal_sends_with_the_word_of_the_menu_bar() {
        assert_eq!(
            serde_json::to_value(terminal_set(TerminalPosition::Allow)).unwrap(),
            serde_json::json!({"command": "terminal-set", "position": "allow", "via": "menu-bar"})
        );
        let home = std::env::temp_dir().join(format!("dtmb-terminal-{}", std::process::id()));
        let layout = Layout::for_home(&home);
        let shared = Mutex::new(Shared::default());
        assert_eq!(
            serde_json::to_value(terminal_lost_after(
                devtab_companion_api::admin::LostAfter::Hours8
            ))
            .unwrap(),
            serde_json::json!({"command": "terminal-lost-after", "after": "8h", "via": "menu-bar"})
        );
        for action in [
            Action::TerminalAllow,
            Action::TerminalWatch,
            Action::TerminalOff,
            Action::TerminalEndPage,
            Action::TerminalEndWithoutView,
            Action::TerminalLostAfter(devtab_companion_api::admin::LostAfter::Never),
        ] {
            act(&layout, &shared, action);
        }
        let notices = std::mem::take(&mut lock(&shared).notices);
        assert_eq!(notices.len(), 6);
        assert!(notices.iter().all(|n| n.body.contains("`devtab start`")));
    }

    #[test]
    fn a_new_scratch_without_a_supervisor_is_answered_for_the_window_and_notified() {
        let home = std::env::temp_dir().join(format!("dtmb-scratch-{}", std::process::id()));
        let layout = Layout::for_home(&home);
        let shared = Mutex::new(Shared::default());
        let yielded = std::cell::Cell::new(false);
        new_scratch(&layout, &shared, "python", &|_| yielded.set(true));
        assert!(!yielded.get());
        let mut shared = lock(&shared);
        assert_eq!(shared.scratch_answers, 1);
        assert_eq!(shared.scratch, Some(Answer::NotRunning));
        let notices = std::mem::take(&mut shared.notices);
        assert_eq!(notices.len(), 1);
        assert!(notices[0].body.contains("`devtab start`"));
    }

    #[test]
    fn the_languages_without_a_supervisor_leave_the_list_as_it_was_and_count_the_answer() {
        let home = std::env::temp_dir().join(format!("dtmb-languages-{}", std::process::id()));
        let layout = Layout::for_home(&home);
        let shared = Mutex::new(Shared::default());
        lock(&shared).languages = Some(devtab_companion_api::scratch::builtin_languages());
        languages(&layout, &shared);
        let shared = lock(&shared);
        assert_eq!(shared.language_answers, 1);
        assert_eq!(
            shared.languages,
            Some(devtab_companion_api::scratch::builtin_languages())
        );
        assert!(shared.notices.is_empty());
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

    /// The update's choices send what `devtab update` sends, with the menu bar's word; "Prefer GitHub" turns the
    /// source the other way; the update's own submenu sends nothing.
    #[test]
    fn the_update_items_send_what_devtab_update_sends() {
        use devtab_companion_api::updates::UpdateMode;
        let sent = |action, line: Option<&UpdateLine>| {
            serde_json::to_value(update_request(action, line).unwrap()).unwrap()
        };
        assert_eq!(
            sent(Action::CheckForUpdates, None),
            serde_json::json!({"command": "update-check", "via": "menu-bar"})
        );
        assert_eq!(
            sent(Action::UpdateNow, None),
            serde_json::json!({"command": "update", "end_busy": false, "via": "menu-bar"})
        );
        assert_eq!(
            sent(Action::UpdateMode(UpdateMode::Off), None),
            serde_json::json!({"command": "update-set", "mode": "off", "via": "menu-bar"})
        );
        let github = UpdateLine {
            prefer_github: true,
            ..UpdateLine::default()
        };
        assert_eq!(
            sent(Action::PreferGithub, None)["source"],
            serde_json::json!("github")
        );
        assert_eq!(
            sent(Action::PreferGithub, Some(&github))["source"],
            serde_json::json!("auto")
        );
        assert!(update_request(Action::UpdatesMenu, None).is_none());
        // Without a supervisor a choice says how to start it.
        let home = std::env::temp_dir().join(format!("dtmb-update-{}", std::process::id()));
        let layout = Layout::for_home(&home);
        let shared = Mutex::new(Shared::default());
        act(&layout, &shared, Action::CheckForUpdates);
        let notices = std::mem::take(&mut lock(&shared).notices);
        assert!(notices[0].body.contains("`devtab start`"));
    }
}
