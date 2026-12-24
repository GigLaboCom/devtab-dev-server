//! The window to choose a folder, for a page (`project.chooseFolder`). The supervisor draws nothing: the menu bar
//! program shows the system's window, and tells the supervisor it can by keeping a connection of its own on
//! `admin.sock` (`folder-window`). A page's request goes down that connection at once, the person's choice comes back
//! on it, and its end says that there is no window any more; nobody asks on a timer.
//!
//! The page names no path and cannot answer the window: it hears how it ended (`project.folderChosen`). What the
//! program answers gives it no more than `devtab add`: the folder is added read-only, by the same rules. The folder
//! goes to the browser profile of the page that asked, noted when it asked, so also when the page has closed; the
//! person then hears how it ended from a notification, without the folder's name.
//!
//! One window at a time, without a time limit: the person closes it. Closing it without a folder is no decline of a
//! confirmation; only after several is the next one held back (`crate::confirm::limits`).

use crate::api::conn::Conn;
use crate::changes::{Caller, Ctx, add_words};
use crate::confirm::limits::unavailable;
use crate::policy::roots::RootRefused;
use crate::state::{Supervisor, lock};
use crate::sys::UnixStream;
use devtab_companion_api::admin::AdminResponse;
use devtab_companion_api::command::Form;
use devtab_companion_api::envelope::ServerFrame;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::folder_window::{
    FOLDER_FRAME_BYTES, FolderAnswer, FolderAsk, FolderChosen, FolderWindowState, NoFolderWindow,
};
use devtab_companion_api::frames::{read_frame, write_frame};
use serde_json::json;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

/// How long a program may take to read a request of a few bytes.
const WRITE_WAIT: Duration = Duration::from_secs(5);

/// A menu bar program that can show the window.
struct Program {
    id: u64,
    stream: UnixStream,
}

/// The window a page asked for.
struct Open {
    request: String,
    /// The program that shows it; `None` until it was asked.
    program: Option<u64>,
    /// The page that asked.
    page: Weak<Conn>,
    /// The browser profiles the folder goes to.
    profiles: Vec<String>,
}

#[derive(Default)]
struct State {
    /// The latest last: the one that is asked.
    programs: Vec<Program>,
    open: Option<Open>,
    next: u64,
}

/// The programs that can show the window, and the one window open.
#[derive(Default)]
pub struct FolderWindow {
    state: Mutex<State>,
    /// Held through a change of the programs and the telling of it, so that the last a page hears is how it is.
    told: Mutex<()>,
}

impl FolderWindow {
    /// `companion.state.folderWindow`.
    pub fn state(&self) -> FolderWindowState {
        let _told = lock(&self.told);
        self.now()
    }

    fn now(&self) -> FolderWindowState {
        FolderWindowState {
            available: self.programs() > 0,
        }
    }

    /// How many programs can show the window.
    pub fn programs(&self) -> usize {
        lock(&self.state).programs.len()
    }

    fn join(&self, stream: UnixStream) -> u64 {
        let mut state = lock(&self.state);
        state.next += 1;
        let id = state.next;
        state.programs.push(Program { id, stream });
        id
    }

    fn leave(&self, id: u64) {
        lock(&self.state).programs.retain(|p| p.id != id);
    }

    /// The window `program` shows, which has ended.
    fn take(&self, program: u64) -> Option<Open> {
        let mut state = lock(&self.state);
        state
            .open
            .as_ref()
            .is_some_and(|o| o.program == Some(program))
            .then(|| state.open.take())
            .flatten()
    }

    /// Asks the latest program to show the window the page asked for; one that does not take it is gone. The window
    /// back when there is none left.
    fn ask(&self, ask: &FolderAsk) -> Option<Open> {
        let mut state = lock(&self.state);
        while let Some(program) = state.programs.last_mut() {
            let id = program.id;
            let asked = serde_json::to_vec(ask).is_ok_and(|bytes| {
                write_frame(&mut program.stream, &bytes, FOLDER_FRAME_BYTES).is_ok()
            });
            if asked {
                if let Some(open) = state.open.as_mut() {
                    open.program = Some(id);
                }
                return None;
            }
            state.programs.pop();
        }
        state.open.take()
    }

    fn profiles_of_open(&self) -> Option<Vec<String>> {
        lock(&self.state).open.as_ref().map(|o| o.profiles.clone())
    }
}

/// A menu bar program's connection (`folder-window`), until it closes: its answer to each request of a page.
pub fn serve(sup: &Arc<Supervisor>, mut stream: UnixStream) {
    let _ = stream.set_write_timeout(Some(WRITE_WAIT));
    let Ok(writer) = stream.try_clone() else {
        return;
    };
    // The answer first: a page may ask as soon as the program is known.
    let ok = AdminResponse::Ok { result: json!({}) };
    if !serde_json::to_vec(&ok)
        .is_ok_and(|bytes| write_frame(&mut stream, &bytes, FOLDER_FRAME_BYTES).is_ok())
    {
        return;
    }
    let id = sup.folder_programs(|w| w.join(writer));
    while let Ok(Some(bytes)) = read_frame(&mut stream, FOLDER_FRAME_BYTES) {
        let Ok(answer) = serde_json::from_slice::<FolderAnswer>(&bytes) else {
            break;
        };
        // An answer nobody asked for adds nothing.
        if let Some(open) = sup.folder_window.take(id) {
            sup.folder_window_ended(&open, answer);
        }
    }
    sup.folder_programs(|w| w.leave(id));
    if let Some(open) = sup.folder_window.take(id) {
        sup.folder_window_ended(&open, FolderAnswer::NoWindow);
    }
}

impl Supervisor {
    /// Something that may change the programs, and `companion.folderWindow` to the pages when it changed whether there
    /// is a window.
    fn folder_programs<T>(&self, change: impl FnOnce(&FolderWindow) -> T) -> T {
        let _told = lock(&self.folder_window.told);
        let before = self.folder_window.now();
        let out = change(&self.folder_window);
        let now = self.folder_window.now();
        if now != before {
            let data = serde_json::to_value(now).unwrap_or_default();
            self.hub.broadcast("companion.folderWindow", data);
        }
        out
    }

    /// The command that adds a folder to these profiles from a terminal in it.
    fn add_here(&self, profiles: &[String]) -> Option<String> {
        let missed = self.missed_by_terminal(profiles);
        let words = Form::HERE.command(&add_words(missed.as_deref()))?;
        Some(format!("devtab {words}"))
    }

    /// `project.chooseFolder`: the checks of a page's request (`Supervisor::gate` and `ask` for a confirmation), and the
    /// one window taken for it. [`Self::show_folder_window`] shows it once the page has its answer.
    pub fn ask_for_folder(&self, page: &Arc<Conn>) -> Result<String, ErrorBody> {
        let profiles = self.targets_of(page);
        if !self.folder_window.state().available {
            return Err(unavailable(
                "no-window",
                self.add_here(&profiles).as_deref(),
            ));
        }
        self.requests.page_allowed()?;
        // Not beside a confirmation; the window itself does not keep one from being shown.
        drop(self.requests.begin()?);
        self.requests.window_may_open()?;
        let request = crate::config::new_window_id().map_err(|_| crate::api::internal())?;
        let mut state = lock(&self.folder_window.state);
        if state.open.is_some() {
            return Err(ErrorBody::new(
                ErrorCode::ConfirmationBusy,
                "the window to choose a folder is open already",
            ));
        }
        state.open = Some(Open {
            request: request.clone(),
            program: None,
            page: Arc::downgrade(page),
            profiles,
        });
        Ok(request)
    }

    /// Asks the menu bar program for the window [`Self::ask_for_folder`] took.
    pub fn show_folder_window(self: &Arc<Self>) {
        let Some(profiles) = self.folder_window.profiles_of_open() else {
            return;
        };
        let ask = FolderAsk {
            profile: self.name_among_several(&profiles),
        };
        if let Some(open) = self.folder_programs(|w| w.ask(&ask)) {
            self.folder_window_ended(&open, FolderAnswer::NoWindow);
        }
    }

    /// The window ended: the folder is added, or the closing counted, and the page told; when the page is gone, the
    /// person.
    fn folder_window_ended(self: &Arc<Self>, open: &Open, answer: FolderAnswer) {
        let request = open.request.clone();
        let none = |reason| FolderChosen::Unavailable {
            request: request.clone(),
            reason,
            command: self.add_here(&open.profiles),
        };
        let mut refused: Option<RootRefused> = None;
        let ended = match answer {
            FolderAnswer::NoWindow => none(NoFolderWindow::NoWindow),
            FolderAnswer::Busy => none(NoFolderWindow::Busy),
            FolderAnswer::Cancelled => {
                self.requests.window_closed();
                FolderChosen::Cancelled { request }
            }
            FolderAnswer::Chosen { path } => match self.add_for_page(&path, open) {
                Ok(added) => added,
                Err(e) => {
                    let reason = e.why;
                    refused = Some(e);
                    FolderChosen::Refused { request, reason }
                }
            },
        };
        let data = serde_json::to_value(&ended).unwrap_or_default();
        let project = match &ended {
            FolderChosen::Added { id, .. } => Some(id.as_str()),
            _ => None,
        };
        self.journal.record_detail(
            "browser",
            "project.folderChosen",
            project,
            "ok",
            0,
            Some(json!({"request": open.request, "outcome": data["outcome"], "reason": data["reason"]})),
        );
        let told = open.page.upgrade().is_some_and(|page| {
            page.send_event(&ServerFrame::Event {
                name: "project.folderChosen".to_owned(),
                project: None,
                data,
            })
        });
        if told {
            return;
        }
        let words = match (&ended, refused) {
            (FolderChosen::Added { .. }, _) => match self.name_among_several(&open.profiles) {
                Some(name) => format!("The project was added to the browser profile {name}."),
                None => "The project was added.".to_owned(),
            },
            (_, Some(e)) => format!("The folder was not added: {e}."),
            _ => return,
        };
        self.browser_system().notify("DevTab.Dev", &words);
    }

    fn add_for_page(&self, path: &str, open: &Open) -> Result<FolderChosen, RootRefused> {
        let confirmer = self.browser_confirmer();
        let ctx = Ctx {
            caller: Caller::Browser,
            confirmer: confirmer.as_ref(),
            cancel: &AtomicBool::new(false),
            profiles: open.profiles.clone(),
        };
        let added = self.add_chosen(Path::new(path), &ctx)?;
        Ok(FolderChosen::Added {
            request: open.request.clone(),
            id: added.id,
            class: added.class,
            via: added.via,
        })
    }
}
