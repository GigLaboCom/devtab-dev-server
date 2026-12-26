//! The supervisor's state: configuration, projects and their server windows, the server, limits, logs.

use crate::api::conn::EventHub;
use crate::clock::Clock;
use crate::config::{Config, ProjectEntry};
use crate::confirm::{self, Confirmer, limits::RequestLimits};
use crate::journal::Journal;
use crate::policy::classes;
use crate::policy::limits::{RateLimiter, Slots};
use crate::server::{ServerApi, reopen_due};
use devtab_companion_api::admin::TerminalPosition;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::limits::Limits;
use devtab_companion_api::methods::{ProjectClass, ProjectRunState, ServerRunState, Via};
use devtab_server_client::{AbsPath, Command, Window};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

pub use crate::policy::classes::{class_name, via_name};

/// A project as a call sees it.
#[derive(Debug, Clone)]
pub struct ProjectCtx {
    pub id: String,
    /// Canonical root.
    pub root: PathBuf,
    pub abs_root: AbsPath,
    pub window: Window,
    /// The class as it is now (what was granted, else what a trusted folder gives).
    pub class: ProjectClass,
    pub via: Via,
}

/// What the supervisor knows about an open project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Runtime {
    pub state: ProjectRunState,
    pub opened_ms: u64,
    pub active_ms: u64,
}

pub struct Supervisor {
    pub layout: Layout,
    pub limits: Limits,
    pub clock: Arc<dyn Clock>,
    pub config: Mutex<Config>,
    pub server: Arc<dyn ServerApi>,
    pub hub: EventHub,
    pub journal: Journal,
    /// The debug log's setting (`logging`): set by `run`; a supervisor built otherwise (tests) has none.
    pub logging: OnceLock<Arc<crate::logging::Logging>>,
    /// The page's diagnostics (`log.write`, `logs/browser.log`): off until `logging.toml` turns them on
    /// ([`Self::apply_logging`]; tests apply a setting to it directly).
    pub browser_log: devtab_log::browser::Intake,
    pub reads: RateLimiter,
    /// Completion (`completion.*`), apart from the reads (`limits.completionsPerSecond`).
    pub completions: RateLimiter,
    /// Writes, for the whole supervisor (§4.8, S16).
    pub writes: RateLimiter,
    /// The terminal's methods (`terminal.*`), apart from the reads (`limits.terminalCallsPerSecond`).
    pub terminal_calls: RateLimiter,
    /// `terminal.resolvePath` and `terminal.findPath`, on top of the terminal's own budget (`limits.terminalResolvesPerSecond`).
    pub terminal_resolves: RateLimiter,
    /// What a click in a terminal's output is handed to: the system's file manager, default browser and default
    /// program (`sys::SystemOpener`); a recording one in tests.
    opener: Mutex<Arc<dyn crate::sys::Opener>>,
    /// Held while `terminal.changed` is worked out and sent, so that the connections get the states in order.
    terminal_told: Mutex<()>,
    /// One write at a time: the check of a file and the server's write of it are not interleaved with another
    /// write.
    pub write_lock: Mutex<()>,
    /// The "before" copies (§7.3) and the editing sessions that decide when one is taken.
    pub snapshots: crate::snapshots::store::Store,
    pub sessions: crate::snapshots::store::Sessions,
    /// The encoding each file that is not UTF-8 was first read in, kept from one read to the next.
    pub encodings: crate::encodings::Remembered,
    /// Where the companion's own history points come from (§7.2): baseline, reconciliation, top-up.
    pub history: Arc<dyn crate::snapshots::HistorySource>,
    /// The counts of the history's report (`history-report.json`, `crate::snapshots::report`).
    pub history_report: Arc<crate::snapshots::report::Report>,
    /// The history's work in the background, and whether a thread of its own takes it.
    pub history_jobs: Arc<crate::snapshots::worker::Jobs>,
    history_worker: AtomicBool,
    /// Held by each job of the history and by a purge: a purge never runs in the middle of a job.
    pub history_turn: Mutex<()>,
    /// Held from writing a project's history term into the server's settings until the server answered its opening
    /// (it reads the file while it opens the project) and the project's state was noted: two openings never mix their
    /// values, and the state kept is the last opening's.
    server_open: Mutex<()>,
    /// When retention last ran.
    retention_ms: AtomicU64,
    /// The Trash deletions go to (`sys::trash`: the Recycle Bin in a release build on Windows, none elsewhere; a
    /// scripted one in tests).
    trash: Mutex<Option<Arc<dyn crate::sys::Trash>>>,
    pub browser_slots: Slots,
    pub problems: Mutex<Vec<String>>,
    /// Projects not opened (or not reopened) because of their settings layer (S8), with the reason.
    pub project_problems: Mutex<BTreeMap<String, String>>,
    pub runtime: Mutex<HashMap<String, Runtime>>,
    pub next_request: AtomicU64,
    /// The relay binary `browser.sock` accepts (S2): the `devtab-host` next to this `devtabd`.
    pub relay_path: Option<PathBuf>,
    pub stopping: AtomicBool,
    /// Limits of confirmations (one at a time, after declines).
    pub requests: RequestLimits,
    /// Who confirms the page's requests (the companion's window; none in this version; scripted in tests).
    browser_confirmer: Mutex<Arc<dyn Confirmer>>,
    /// Who confirms a link to a file outside the added projects (the companion's window; none in this version; a
    /// stand-in in a debug build, scripted in tests).
    link_confirmer: Mutex<Arc<dyn Confirmer>>,
    /// The links' state: their openings in the last ten seconds and their recent cancels (`crate::links`).
    pub(crate) links: crate::links::LinkState,
    /// The login shell a capture runs (never one named by a request); a stand-in in tests.
    login_shell: Mutex<Option<PathBuf>>,
    /// How long a capture may take.
    pub capture_limit: Mutex<Duration>,
    /// What the environment of the companion's own git takes from the supervisor itself.
    git_base: Mutex<crate::env::compose::Base>,
    /// Projects with a git operation running (commit, rollback, undo, push, fetch, pull): one at a time per project
    /// (§4.8).
    git_busy: Mutex<std::collections::HashSet<String>>,
    /// When each project's last push started (one per `limits.minPushIntervalMs`, §4.8).
    push_started: Mutex<HashMap<String, u64>>,
    /// When the last fetch of each project started (`limits.minFetchIntervalMs`).
    fetch_started: Mutex<HashMap<String, u64>>,
    /// The recent commit messages of each project.
    pub messages: crate::git::messages::Messages,
    /// The snapshots of the history's graph (`crate::graph`), for the whole supervisor.
    pub graphs: crate::graph::store::GraphStore,
    /// The files a person opened outside the projects, and the openings waiting for a page.
    pub open_files: crate::open_files::OpenFiles,
    /// The page's scratches on disk (`scratch.*`, `devtab scratch`).
    pub scratches: crate::scratches::Scratches,
    /// What the pages were last told of the scratches (`scratch.changed`) and the thread watching their folder.
    pub scratch_events: crate::scratch_events::ScratchEvents,
    /// The pause of writing (`devtab pause`, `companion.pause`; `crate::pause`): the one switch every write looks
    /// at — the dispatcher for the methods of `PAUSED_WRITES`, any other write path through `writes_paused`.
    pause: crate::pause::Pause,
    /// The terminal's position (`devtab terminal`, the menu bar; `crate::terminal::switch`). Changed through
    /// [`Self::set_terminal_position`], which tells the subscribers.
    pub terminal_switch: crate::terminal::switch::TerminalSwitch,
    /// Who hears a change of the terminal's position, with the position before and after.
    terminal_listeners: Mutex<Vec<TerminalListener>>,
    /// Held through one change of the position and what it does to the sessions.
    terminal_turn: Mutex<()>,
    /// After how long a session of the page without a view ends (`terminal-lost.json`, `crate::terminal::lost`).
    /// Changed through [`Self::set_terminal_lost_after`], which tells the sessions and the pages.
    pub terminal_lost: crate::terminal::lost::LostSetting,
    /// Where the browser part looks and how it starts a browser and tells the person (scripted in tests).
    pub(crate) browser_system: Mutex<Arc<dyn crate::browser::BrowserSystem>>,
    pub(crate) store_ids: Mutex<Vec<String>>,
    /// The install numbers pages named, and the profiles they were found in; the profiles pages opened in after a
    /// start.
    pub browser_memory: crate::browser::BrowserMemory,
    /// The addresses of the extension's pages in Firefox, and whether the person chose Firefox (`firefox.json`).
    pub firefox: crate::firefox::FirefoxMemory,
    /// The browser profiles and what each holds (`profiles.json`).
    pub profiles: crate::profiles::Profiles,
    /// The menu bar programs that can show the window to choose a folder, and the one window open.
    pub folder_window: crate::folder_window::FolderWindow,
    /// The languages of the page's editor the last page named in `hello` (D62), for the menu bar's New Scratch….
    pub scratch_languages: crate::scratch_languages::ScratchLanguages,
    /// The helper executables `open.sock` accepts besides the ones `devtab integrate on` placed (S2): the
    /// `devtab-open` next to this `devtabd` and the ones inside the assembled bundles there.
    open_helpers: Mutex<Vec<PathBuf>>,
    /// How the server inside this process runs git, decided when `devtabd` started (`crate::server_git`); `None` in a
    /// supervisor built otherwise (tests).
    server_git: Mutex<Option<crate::server_git::ServerGitStart>>,
    /// The line ends of new files this process gave its server (`[server] line_separator` when `devtabd` started,
    /// D60); `None` in a supervisor built otherwise (tests).
    server_line_separator: Mutex<Option<devtab_companion_api::admin::LineSeparator>>,
    /// Whether `system` line ends (of the setting, the project's layer, `text=auto`) are CRLF: this system's
    /// (`cfg!(windows)`), or the other's in a test (`crate::line_ends`).
    line_ends_windows: std::sync::atomic::AtomicBool,
    /// Where the integration part looks and its registrar (scripted in tests).
    pub(crate) integration_system: Mutex<Arc<dyn crate::integration::IntegrationSystem>>,
    /// The terminal's sessions (`crate::terminal`): PTYs of the system, on the supervisor's clock; a stop ends them.
    pub terminals: crate::terminal::Terminals,
    /// Where the automounter mounts hosts by name, never looked into from a terminal's text (`terminal::local_path`).
    automount_roots: Mutex<Vec<PathBuf>>,
    /// The images `terminal.openPath` opened for pages (`terminal.readImage`), until the companion restarts.
    pub terminal_images: crate::terminal::images::Images,
    /// The threads that read the disk for `terminal.findPath` and `terminal.resolvePath`, one per session.
    pub path_workers: crate::terminal::path_worker::PathWorkers,
    /// The same for `terminal.openPath`, apart: a click that waits for a slow disk holds up no hover, nor a hover it.
    pub click_workers: crate::terminal::path_worker::PathWorkers,
    /// The same for `terminal.readImage`, one per image being read.
    pub image_workers: crate::terminal::path_worker::PathWorkers,
    /// The terminal's system notifications (`terminal.notify`), waiting for the menu bar program.
    pub notices: crate::terminal::notice::Notices,
    /// The companion's update (`crate::update`): the clock's state, the version found, its seam.
    pub updates: crate::update::Updates,
}

/// A subscriber of the terminal's position: called with the position before and after each change.
pub type TerminalListener = Box<dyn Fn(TerminalPosition, TerminalPosition) + Send + Sync>;

/// A project's git operation; the project is free again when dropped.
pub struct GitTurn<'a> {
    sup: &'a Supervisor,
    project: String,
}

impl Drop for GitTurn<'_> {
    fn drop(&mut self) {
        lock(&self.sup.git_busy).remove(&self.project);
    }
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The intake of the page's diagnostics (`log.write`), which writes the projects' roots as their ids.
fn browser_intake(layout: &Layout, config: &Config) -> devtab_log::browser::Intake {
    let intake = devtab_log::browser::Intake::new(
        &layout.logs(),
        crate::logging::opener(),
        devtab_log::redact::Home::new(&layout.home),
    );
    intake.set_projects(
        config
            .projects
            .iter()
            .map(|p| (p.root.to_string_lossy().into_owned(), p.id.clone()))
            .collect(),
    );
    intake
}

impl Supervisor {
    #[allow(clippy::too_many_lines)] // every part of the supervisor, made in one place
    pub fn new(
        layout: Layout,
        config: Config,
        server: Arc<dyn ServerApi>,
        clock: Arc<dyn Clock>,
        relay_path: Option<PathBuf>,
    ) -> Arc<Self> {
        let limits = config.limits.clone();
        let graphs = crate::graph::store::GraphStore::with_limits(
            limits.max_graph_rows,
            limits.max_graph_snapshots,
        );
        let git_base = crate::env::compose::Base::from_process(&layout.home);
        let messages = crate::git::messages::Messages::new(layout.messages());
        let open_files = crate::open_files::OpenFiles::new(layout.open_files());
        let (pause, pause_problem) = crate::pause::Pause::load(layout.pause());
        let (profiles, profiles_problem) = crate::profiles::Profiles::load(layout.profiles());
        let (terminal_switch, terminal_problem) =
            crate::terminal::switch::TerminalSwitch::load(layout.terminal());
        let (terminal_lost, lost_problem) =
            crate::terminal::lost::LostSetting::load(layout.terminal_lost());
        let path_disks = Arc::default();
        let history_report = Arc::new(crate::snapshots::report::Report::load(
            layout.history_report(),
            clock.now_ms(),
        ));
        let sup = Arc::new(Self {
            terminals: crate::terminal::Terminals::system(clock.clone(), &limits, layout.shell()),
            automount_roots: Mutex::new(crate::terminal::local_path::automount_roots()),
            terminal_images: crate::terminal::images::Images::default(),
            path_workers: crate::terminal::path_worker::PathWorkers::new(&path_disks, false),
            click_workers: crate::terminal::path_worker::PathWorkers::new(&path_disks, true),
            image_workers: crate::terminal::path_worker::PathWorkers::new(&path_disks, true),
            notices: crate::terminal::notice::Notices::system(clock.clone(), &limits),
            updates: crate::update::Updates::default(),
            terminal_calls: RateLimiter::new(limits.terminal_calls_per_second, clock.clone()),
            terminal_resolves: RateLimiter::new(limits.terminal_resolves_per_second, clock.clone()),
            opener: Mutex::new(Arc::new(crate::sys::SystemOpener)),
            terminal_told: Mutex::new(()),
            open_files,
            scratches: crate::scratches::Scratches::at(
                layout.scratches(),
                // Only an absolute folder: a hand-edited relative one is not taken (the default is used).
                config.scratches.dir.clone().filter(|d| d.is_absolute()),
            ),
            scratch_events: crate::scratch_events::ScratchEvents::default(),
            pause,
            terminal_switch,
            terminal_listeners: Mutex::new(Vec::new()),
            terminal_turn: Mutex::new(()),
            terminal_lost,
            store_ids: Mutex::new(devtab_companion_api::store::ids()),
            browser_system: Mutex::new(Arc::new(crate::browser::RealSystem {
                home: layout.home.clone(),
            })),
            browser_memory: crate::browser::BrowserMemory::new(layout.browser()),
            firefox: crate::firefox::FirefoxMemory::new(layout.firefox()),
            profiles,
            folder_window: crate::folder_window::FolderWindow::default(),
            scratch_languages: crate::scratch_languages::ScratchLanguages::new(
                layout.scratch_languages(),
            ),
            open_helpers: Mutex::new(Vec::new()),
            server_git: Mutex::new(None),
            server_line_separator: Mutex::new(None),
            line_ends_windows: std::sync::atomic::AtomicBool::new(cfg!(windows)),
            integration_system: Mutex::new(Arc::new(crate::integration::RealIntegration {
                home: layout.home.clone(),
            })),
            browser_log: browser_intake(&layout, &config),
            journal: Journal::new(&layout.journal(), clock.clone()),
            reads: RateLimiter::new(limits.reads_per_second, clock.clone()),
            completions: RateLimiter::new(limits.completions_per_second, clock.clone()),
            writes: RateLimiter::new(limits.writes_per_second, clock.clone()),
            write_lock: Mutex::new(()),
            snapshots: crate::snapshots::store::Store::with_report(
                layout.snapshots(),
                history_report.clone(),
            ),
            history_report,
            sessions: crate::snapshots::store::Sessions::default(),
            encodings: crate::encodings::Remembered::default(),
            history: Arc::new(crate::snapshots::CompanionSnapshots::new(
                layout.snapshots(),
            )),
            history_jobs: Arc::default(),
            history_worker: AtomicBool::new(false),
            history_turn: Mutex::new(()),
            server_open: Mutex::new(()),
            retention_ms: AtomicU64::new(0),
            trash: Mutex::new(crate::sys::trash()),
            browser_slots: Slots::new(usize::try_from(limits.max_browser_connections).unwrap_or(4)),
            requests: RequestLimits::new(clock.clone()),
            layout,
            limits,
            clock,
            config: Mutex::new(config),
            server,
            hub: EventHub::default(),
            logging: OnceLock::new(),
            problems: Mutex::new(
                pause_problem
                    .into_iter()
                    .chain(terminal_problem)
                    .chain(lost_problem)
                    .chain(profiles_problem)
                    .collect(),
            ),
            project_problems: Mutex::new(BTreeMap::new()),
            runtime: Mutex::new(HashMap::new()),
            next_request: AtomicU64::new(1),
            relay_path,
            stopping: AtomicBool::new(false),
            browser_confirmer: Mutex::new(confirm::for_browser()),
            link_confirmer: Mutex::new(confirm::for_link()),
            links: crate::links::LinkState::default(),
            // `run` sets the person's shell; a supervisor built otherwise (tests) runs none until told.
            login_shell: Mutex::new(None),
            capture_limit: Mutex::new(crate::env::capture::LIMIT),
            git_base: Mutex::new(git_base),
            git_busy: Mutex::new(std::collections::HashSet::new()),
            push_started: Mutex::new(HashMap::new()),
            fetch_started: Mutex::new(HashMap::new()),
            messages,
            graphs,
        });
        sup.journal_terminals();
        sup.terminals
            .set_lost_after(sup.terminal_lost.current().lost_after);
        sup
    }

    /// The terminal's sessions tell the journal of their ends, and the pages (`terminal.changed`).
    fn journal_terminals(self: &Arc<Self>) {
        let journal = Arc::downgrade(self);
        self.terminals.on_note(Box::new(move |note| {
            if let Some(sup) = journal.upgrade() {
                if let crate::terminal::Note::Views { .. } = note {
                    // Not journaled; the counts stay the same, so the pages are told all the same.
                    sup.tell_terminal_again();
                    return;
                }
                sup.journal_terminal(note);
                sup.tell_terminal();
            }
        }));
    }

    /// `terminal.changed` to every connection whose state differs from the last one it was told: the position and
    /// the running sessions it may see (none in `off`, none for a peer of unknown sandboxing, none of another browser
    /// profile).
    pub fn tell_terminal(&self) {
        self.tell_terminal_with(false);
    }

    /// `terminal.changed` to every connection even when its state is the one it was told last: a session's views
    /// went to none or from none, or the setting of sessions without a view changed (`terminal.state` says how).
    pub fn tell_terminal_again(&self) {
        self.tell_terminal_with(true);
    }

    fn tell_terminal_with(&self, again: bool) {
        let _told = lock(&self.terminal_told);
        let position = self.terminal_switch.current().position;
        let live = self.terminals.live_owners();
        self.hub
            .broadcast_changed_with(again, "terminal.changed", |conn| {
                let sessions = if position == TerminalPosition::Off || !conn.terminal_peer_known() {
                    0
                } else {
                    let holder = self.holder(conn);
                    let seen = live
                        .iter()
                        .filter(|owner| Self::sees_session(&holder, owner.as_deref()));
                    u32::try_from(seen.count()).unwrap_or(u32::MAX)
                };
                serde_json::to_value(devtab_companion_api::events::TerminalChanged {
                    position,
                    sessions,
                })
                .unwrap_or_default()
            });
    }

    /// The journal's line of a session's end: its program's (`terminal-exit`) or one the companion made itself
    /// (`terminal-ended`). Only the session's id, the code and the reason: never a title, a program or a path.
    fn journal_terminal(&self, note: &crate::terminal::Note) {
        use crate::terminal::Note;
        let (method, detail) = match note {
            Note::Exited { session, code } => (
                "terminal-exit",
                serde_json::json!({ "session": session, "code": code }),
            ),
            Note::Ended { session, by } => (
                "terminal-ended",
                serde_json::json!({ "session": session, "reason": by.as_str() }),
            ),
            Note::Lost {
                session,
                after_ms,
                busy,
            } => (
                "terminal-lost-ended",
                serde_json::json!({ "session": session, "afterMs": after_ms, "busy": busy }),
            ),
            Note::Views { .. } => return,
        };
        self.journal
            .record_detail("companion", method, None, "ok", 0, Some(detail));
    }

    /// Sets the helper executables `open.sock` accepts (besides the placed ones; tests: the test's own executable).
    pub fn set_open_helpers(&self, helpers: Vec<PathBuf>) {
        *lock(&self.open_helpers) = helpers;
    }

    /// Records how the server inside this process runs git (`devtabd`'s start; tests).
    pub fn set_server_git(&self, start: crate::server_git::ServerGitStart) {
        *lock(&self.server_git) = Some(start);
    }

    /// How the server inside this process runs git, when `devtabd` started it.
    pub fn server_git(&self) -> Option<crate::server_git::ServerGitStart> {
        lock(&self.server_git).clone()
    }

    /// Records the line ends of new files the server inside this process was started with (`devtabd`'s start;
    /// tests).
    pub fn set_server_line_separator(&self, start: devtab_companion_api::admin::LineSeparator) {
        *lock(&self.server_line_separator) = Some(start);
    }

    /// The line ends of new files the server inside this process was started with.
    pub fn server_line_separator(&self) -> Option<devtab_companion_api::admin::LineSeparator> {
        *lock(&self.server_line_separator)
    }

    /// Whether `system` line ends are CRLF for this supervisor (`crate::line_ends`).
    pub fn line_ends_windows(&self) -> bool {
        self.line_ends_windows
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Makes `system` line ends those of Windows (`true`) or of macOS and Linux: the tests check the other system.
    pub fn set_line_ends_windows(&self, windows: bool) {
        self.line_ends_windows
            .store(windows, std::sync::atomic::Ordering::SeqCst);
    }

    /// Every helper executable `open.sock` accepts now.
    pub fn open_helpers(&self) -> Vec<PathBuf> {
        let mut all = lock(&self.open_helpers).clone();
        all.extend(self.placed_helpers());
        all
    }

    /// Who confirms a link to a file outside the added projects.
    pub fn link_confirmer(&self) -> Arc<dyn Confirmer> {
        lock(&self.link_confirmer).clone()
    }

    /// Replaces who confirms links (tests: a scripted confirmer).
    pub fn set_link_confirmer(&self, confirmer: Arc<dyn Confirmer>) {
        *lock(&self.link_confirmer) = confirmer;
    }

    /// Replaces what the companion's git takes from the supervisor itself (tests: a home folder and a git
    /// configuration of their own; the person's never).
    pub fn set_git_base(&self, base: crate::env::compose::Base) {
        *lock(&self.git_base) = base;
    }

    /// The environment of the companion's own git for a project (§6.3).
    pub fn composed_env(&self, project: &str) -> crate::env::compose::Composed {
        let config = lock(&self.config);
        let roots: Vec<PathBuf> = config.projects.iter().map(|p| p.root.clone()).collect();
        let project_env = config.project(project).map_or_default(|p| p.env.clone());
        crate::env::compose::compose(
            config.env.as_ref(),
            &config.env_add,
            &project_env,
            &roots,
            &lock(&self.git_base),
        )
    }

    /// The person's git for a project, with its composed environment.
    pub fn git_for(
        &self,
        project: &ProjectCtx,
    ) -> Result<(crate::git::Git, crate::env::compose::Composed), ErrorBody> {
        let composed = self.composed_env(&project.id);
        let git = crate::git::Git::new(
            composed.git.clone(),
            project.root.clone(),
            composed.vars.clone(),
            self.clock.clone(),
        )
        .map_err(|_| {
            tracing::warn!("git could not be started or could not read the repository");
            ErrorBody::new(
                ErrorCode::Internal,
                "the companion could not run git for this project; see `devtab env show` and `devtab doctor`",
            )
        })?;
        Ok((git, composed))
    }

    /// How many projects have a git operation running (commit, rollback, undo, push, fetch, pull).
    pub fn git_running(&self) -> u32 {
        u32::try_from(lock(&self.git_busy).len()).unwrap_or(u32::MAX)
    }

    /// Takes the project's turn for a git operation, or `rate-limited` while another runs.
    pub fn git_turn(&self, project: &str) -> Result<GitTurn<'_>, ErrorBody> {
        if lock(&self.git_busy).insert(project.to_owned()) {
            Ok(GitTurn {
                sup: self,
                project: project.to_owned(),
            })
        } else {
            Err(ErrorBody::new(
                ErrorCode::RateLimited,
                "another commit, rollback, undo, push, fetch or pull is running in this project",
            )
            .with_data(serde_json::json!({"retryAfterMs": 1000})))
        }
    }

    /// How long until the project may push again (`limits.minPushIntervalMs` after the start of its last push);
    /// `None` when it may now.
    pub fn push_wait_ms(&self, project: &str) -> Option<u64> {
        let last = *lock(&self.push_started).get(project)?;
        let since = self.clock.now_ms().saturating_sub(last);
        (since < self.limits.min_push_interval_ms).then(|| self.limits.min_push_interval_ms - since)
    }

    /// Notes that a push of the project starts now.
    pub fn push_starts(&self, project: &str) {
        lock(&self.push_started).insert(project.to_owned(), self.clock.now_ms());
    }

    /// How long the project must still wait before its next fetch (`limits.minFetchIntervalMs`), if at all.
    pub fn fetch_wait_ms(&self, project: &str) -> Option<u64> {
        let last = *lock(&self.fetch_started).get(project)?;
        let since = self.clock.now_ms().saturating_sub(last);
        (since < self.limits.min_fetch_interval_ms)
            .then(|| self.limits.min_fetch_interval_ms - since)
    }

    /// Notes that a fetch of the project starts now.
    pub fn fetch_starts(&self, project: &str) {
        lock(&self.fetch_started).insert(project.to_owned(), self.clock.now_ms());
    }

    /// Whether writing is paused (`companion.state.paused`). Every write path asks this one switch.
    pub fn writes_paused(&self) -> bool {
        self.pause.on()
    }

    /// The pause, if writing is paused: since when and by whom.
    pub fn pause_state(&self) -> Option<crate::pause::Paused> {
        self.pause.current()
    }

    /// Pauses writing everywhere (kept across restarts) and tells every page (`companion.paused`) when it changed.
    pub fn pause_writes(&self, by: crate::pause::PausedBy) -> crate::pause::Switched {
        let switched = self.pause.pause(by, self.clock.now_ms());
        if switched.changed {
            tracing::info!("writing paused by the {}", by.as_str());
            self.hub
                .broadcast("companion.paused", serde_json::json!({}));
        }
        if let Some(w) = &switched.warning {
            tracing::warn!("{w}");
        }
        switched
    }

    /// Turns writing on again (only the terminal calls this) and tells every page (`companion.resumed`) when it
    /// changed; `Err` when the pause could not be ended.
    pub fn resume_writes(&self) -> Result<crate::pause::Switched, String> {
        let switched = self.pause.resume()?;
        if switched.changed {
            tracing::info!("writing resumed");
            lock(&self.problems).retain(|p| !p.starts_with("pause.json"));
            self.hub
                .broadcast("companion.resumed", serde_json::json!({}));
        }
        Ok(switched)
    }

    /// Switches writing off (as the terminal would) or on (tests).
    pub fn set_paused(&self, paused: bool) {
        if paused {
            self.pause_writes(crate::pause::PausedBy::Terminal);
        } else {
            let _ = self.resume_writes();
        }
    }

    /// Hears every change of the terminal's position, with the position before and after (the sessions end, the
    /// pages are told). A subscriber does not subscribe from inside its call.
    pub fn on_terminal_position(
        &self,
        f: Box<dyn Fn(TerminalPosition, TerminalPosition) + Send + Sync>,
    ) {
        lock(&self.terminal_listeners).push(f);
    }

    /// Sets the terminal's position (kept across restarts) and, when it moved, applies it to the sessions
    /// (`Terminals::on_position`; `ended` counts the sessions it ended) and tells the subscribers. A raise
    /// (`off → watch`, `off → allow`, `watch → allow`) only when `may_raise` (`admin::may_raise_terminal` for
    /// `admin.sock`); otherwise `Err`, and nothing changes.
    pub fn set_terminal_position(
        &self,
        position: TerminalPosition,
        by: crate::terminal::switch::SetBy,
        may_raise: bool,
    ) -> Result<crate::terminal::switch::Switched, crate::terminal::switch::Switched> {
        // One move at a time, its sessions' ends included: a later move's ends never come before an earlier one's.
        let _turn = lock(&self.terminal_turn);
        let mut switched =
            self.terminal_switch
                .set_within(position, by, self.clock.now_ms(), may_raise)?;
        if let Some(w) = &switched.warning {
            tracing::warn!("{w}");
        }
        if switched.changed {
            tracing::info!(
                "terminal {} → {} by the {}",
                switched.before.as_str(),
                switched.after.as_str(),
                by.as_str()
            );
            if switched.warning.is_none() {
                lock(&self.problems).retain(|p| !p.starts_with("terminal.json"));
            }
            switched.ended = self.terminals.on_position(switched.before, switched.after);
            for f in lock(&self.terminal_listeners).iter() {
                f(switched.before, switched.after);
            }
            self.tell_terminal();
        }
        Ok(switched)
    }

    /// The terminal in one line (the menu bar, `devtab status`).
    pub fn terminal_line(&self) -> devtab_companion_api::admin::TerminalLine {
        let running: Vec<_> = self
            .terminals
            .list()
            .into_iter()
            .filter(|s| s.state == "running")
            .collect();
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        devtab_companion_api::admin::TerminalLine {
            position: self.terminal_switch.current().position,
            sessions: count(running.len()),
            page_sessions: count(running.iter().filter(|s| s.origin == "page").count()),
            without_view: count(running.iter().filter(|s| s.without_view.is_some()).count()),
            lost_after: Some(self.terminal_lost.current().lost_after),
        }
    }

    /// Sets after how long a session of the page without a view ends (kept across restarts); when it changed, the
    /// sessions go by it at once and the pages are told.
    pub fn set_terminal_lost_after(
        &self,
        after: crate::terminal::lost::LostAfter,
        by: crate::terminal::switch::SetBy,
    ) -> crate::terminal::lost::LostSwitched {
        let switched = self.terminal_lost.set(after, by, self.clock.now_ms());
        if let Some(w) = &switched.warning {
            tracing::warn!("{w}");
        }
        if switched.changed {
            tracing::info!(
                "sessions without a view: {} → {} by the {}",
                switched.before.word(),
                switched.after.word(),
                by.as_str()
            );
            if switched.warning.is_none() {
                lock(&self.problems).retain(|p| !p.starts_with("terminal-lost.json"));
            }
            self.terminals.set_lost_after(after);
            self.tell_terminal_again();
        }
        switched
    }

    /// The minute's look at the terminal's clocks (`maintain`, every `LOST_CHECK_MS`): the attachments of a
    /// connection whose lease lapsed go, then the sessions without a view that ran out of time end.
    pub fn terminal_clocks(&self) {
        let now = self.clock.awake_ms();
        for conn in self.hub.connections() {
            let lapsed = lock(&conn.leases).lapsed(now);
            self.drop_leased(lapsed);
        }
        self.terminals.end_ran_out();
    }

    /// Takes away attachments a lease no longer holds: their calls are cancelled (the streams end with
    /// `cancelled`) and the registry detaches them at once. Their ids.
    pub fn drop_leased(&self, dropped: Vec<crate::terminal::lease::Dropped>) -> Vec<String> {
        dropped
            .into_iter()
            .map(|(attachment, cancel)| {
                cancel.store(true, std::sync::atomic::Ordering::SeqCst);
                self.terminals.detach(&attachment);
                attachment
            })
            .collect()
    }

    /// The Trash deletions go to, if there is one.
    pub fn trash(&self) -> Option<Arc<dyn crate::sys::Trash>> {
        lock(&self.trash).clone()
    }

    /// Replaces it (tests: a scripted one; a test build has no system Trash to start with, `sys::trash`).
    pub fn set_trash(&self, trash: Option<Arc<dyn crate::sys::Trash>>) {
        *lock(&self.trash) = trash;
    }

    /// What a click in a terminal's output is handed to (a test's records what it was given and opens nothing).
    pub fn set_opener(&self, opener: Arc<dyn crate::sys::Opener>) {
        *lock(&self.opener) = opener;
    }

    /// Replaces the automounter's folders (tests: a folder that stands in for `/net`).
    pub fn set_automount_roots(&self, roots: Vec<PathBuf>) {
        *lock(&self.automount_roots) = roots;
    }

    /// What follows the paths of a terminal's text, for one question.
    pub fn local_paths(&self) -> crate::terminal::local_path::Resolver {
        crate::terminal::local_path::Resolver::new(lock(&self.automount_roots).clone())
    }

    pub fn opener(&self) -> Arc<dyn crate::sys::Opener> {
        lock(&self.opener).clone()
    }

    /// `companion.state.deletePolicy`: `trash` when there is a Trash to delete to (`delete = "trash"` is the only
    /// policy this version accepts), `unavailable` otherwise — the same condition that announces `file.delete`.
    pub fn delete_policy_state(&self) -> devtab_companion_api::methods::DeletePolicyState {
        use devtab_companion_api::methods::DeletePolicyState;
        if self.trash().is_some() {
            DeletePolicyState::Trash
        } else {
            DeletePolicyState::Unavailable
        }
    }

    /// The methods `welcome` announces: every method of the allowlist, but `file.delete` only when there is a
    /// Trash to delete to, and `log.write` only while the person accepts the page's records.
    pub fn offered_methods(&self) -> Vec<String> {
        let trash =
            self.delete_policy_state() == devtab_companion_api::methods::DeletePolicyState::Trash;
        crate::policy::allowlist::method_names()
            .into_iter()
            .filter(|m| trash || m != "file.delete")
            .filter(|m| self.offers(m))
            .collect()
    }

    /// Whether a method of the allowlist exists for the browser now: `log.write` only while the person accepts the
    /// page's records, `page.bringForward` only where the system needs it (otherwise it is answered as a method this
    /// companion does not offer).
    pub fn offers(&self, method: &str) -> bool {
        match method {
            crate::api::log::METHOD => self.browser_log.accepting(),
            crate::api::open_files::BRING_FORWARD => self.opener().brings_forward(),
            _ => true,
        }
    }

    /// `companion.state.log.browser`: `off`, or the most detail taken from the page.
    pub fn browser_log_state(&self) -> devtab_companion_api::methods::BrowserLogAccepts {
        crate::api::log::accepts(self.browser_log.level())
    }

    /// Takes the debug log's setting as it is now: its problems into `companion.state.problems`, its `[browser]`
    /// section and directives into the intake of the page's records. Nothing without a debug log (tests).
    pub fn apply_logging(&self) {
        if let Some(logging) = self.logging.get() {
            self.set_logging_problems(&logging.problems());
            let (config, directives) = logging.setting();
            self.browser_log.apply(&config, &directives);
        }
    }

    /// Queues work of the history (a full queue drops it: the next reconciliation covers it; a dropped batch is
    /// counted in the history's report).
    pub fn queue_history(&self, job: crate::snapshots::worker::Job) {
        let batch = match &job {
            crate::snapshots::worker::Job::Changed(project, b) => {
                Some((project.clone(), (b.changed.len() + b.removed.len()) as u64))
            }
            _ => None,
        };
        if !self.history_jobs.push(job) {
            tracing::warn!("the history's queue is full: a batch of file events was not looked at");
            if let Some((project, paths)) = batch {
                self.history_report
                    .dropped(&project, self.clock.now_ms(), paths);
            }
        }
    }

    /// The ids `history-report.json` keeps: the added projects' and the removed ones' still remembered.
    fn remembered_ids(&self) -> std::collections::BTreeSet<String> {
        let config = lock(&self.config);
        config
            .projects
            .iter()
            .map(|p| p.id.clone())
            .chain(config.removed.iter().map(|r| r.id.clone()))
            .collect()
    }

    /// The companion starts (`lib::run`, before its server is ready): the history's report begins a run — the one
    /// before becomes the last, whose end gives the cause of the gaps found now — and is written at once.
    pub fn history_run_started(&self) {
        self.history_report.start(self.clock.now_ms());
        self.write_history_report(true);
    }

    /// The companion ends as `end` says (`lib::shutdown`, `lib::fail`): the history's report notes it, written at
    /// once.
    pub fn history_run_ended(&self, end: crate::snapshots::report::RunEnd) {
        self.history_report.end(end, self.clock.now_ms());
        self.write_history_report(true);
    }

    /// Writes `history-report.json` when its counts changed (every minute), or now (`at_once`).
    pub fn write_history_report(&self, at_once: bool) {
        self.history_report
            .write(self.clock.now_ms(), &self.remembered_ids(), at_once);
    }

    fn run_history_job(&self, job: crate::snapshots::worker::Job) {
        use crate::snapshots::worker::Job;
        {
            let _turn = lock(&self.history_turn);
            match job {
                Job::Opened(project, why, seen) => self.history.opened(self, &project, why, seen),
                Job::Changed(project, batch) => self.history.changed(self, &project, &batch),
                Job::Watched(project) => self.history.take_watched(self, &project),
                Job::Check(project, why) => self.history.check(self, &project, why),
                Job::Retain(project) => {
                    let keep = crate::snapshots::retention::effective(
                        &lock(&self.config).history,
                        Some(&project),
                    )
                    .keep();
                    self.history.retain(self, &project, keep);
                }
            }
        }
        self.history_jobs.done();
    }

    /// Runs every job of the history waiting now, and the work of the companion's own watching due now (by the
    /// supervisor's clock), on this thread until none is left (a supervisor without its worker: tests).
    pub fn run_history_jobs(&self) {
        loop {
            self.history.watch_due(self);
            let jobs = self.history_jobs.take_all();
            if jobs.is_empty() {
                return;
            }
            for job in jobs {
                self.run_history_job(job);
            }
        }
    }

    /// Starts the thread that does the history's work in the background.
    pub fn start_history_worker(self: &Arc<Self>) {
        if self.history_worker.swap(true, Ordering::SeqCst) {
            return;
        }
        let weak = Arc::downgrade(self);
        let _ = std::thread::Builder::new()
            .name("history".into())
            .spawn(move || {
                loop {
                    let Some(sup) = weak.upgrade() else { return };
                    if sup.stopping.load(Ordering::SeqCst) {
                        return;
                    }
                    // The work of the companion's own watching that came due (paths waiting out their pause).
                    sup.history.watch_due(&sup);
                    if let Some(job) = sup.history_jobs.next(Duration::from_secs(1)) {
                        sup.run_history_job(job);
                    }
                }
            });
    }

    /// The companion watches its open projects now — with its own watching, the projects whose watcher runs: written
    /// every minute, and when it stops; so is what it last saw of each project's files, where that changed.
    pub fn history_watching(&self) {
        let now = self.clock.now_ms();
        let open: Vec<String> = if crate::snapshots::own_watching(self) {
            self.history.watch().watched_projects()
        } else {
            lock(&self.runtime)
                .iter()
                .filter(|(_, r)| r.state == ProjectRunState::Open)
                .map(|(id, _)| id.clone())
                .collect()
        };
        for id in open {
            self.history.watching(&id, now);
        }
        self.history.keep_index(now);
    }

    /// Applies retention to every project's copies, at most once an hour, each by the values in effect for it (open
    /// files by those of all projects).
    fn history_retention(&self) {
        use crate::snapshots::retention::{effective, run};
        let now = self.clock.now_ms();
        let last = self.retention_ms.load(Ordering::SeqCst);
        if last != 0 && now.saturating_sub(last) < 3600 * 1000 {
            return;
        }
        self.retention_ms.store(now, Ordering::SeqCst);
        let (ids, files) = {
            let config = lock(&self.config);
            let ids: Vec<_> = config
                .projects
                .iter()
                .map(|p| p.id.clone())
                .chain(config.removed.iter().map(|r| r.id.clone()))
                // A later version's word on what to keep: nothing is deleted by this one's understanding of it.
                .filter(|id| !config.rest.history_unread(Some(id)))
                .map(|id| {
                    let keep = effective(&config.history, Some(&id)).keep();
                    (id, keep)
                })
                .collect();
            let files = (!config.rest.history_unread(None))
                .then(|| effective(&config.history, None).keep());
            (ids, files)
        };
        for (id, keep) in ids {
            self.history.retain(self, &id, keep);
        }
        let Some(files) = files else {
            return;
        };
        for f in self.open_files.list() {
            run(self, &f.id, files);
        }
    }

    /// Tells the journal about editing sessions that ended: their automatic saves, counted (§8.6а).
    pub fn journal_ended_sessions(&self) {
        let ended = self
            .sessions
            .end_idle(self.clock.now_ms(), self.limits.edit_session_ms);
        for (project, writes) in ended {
            self.journal.record_detail(
                "browser",
                "file.save",
                Some(&project),
                "ok",
                0,
                Some(serde_json::json!({"sessionWrites": writes})),
            );
        }
    }

    /// Who confirms the page's requests.
    pub fn browser_confirmer(&self) -> Arc<dyn Confirmer> {
        lock(&self.browser_confirmer).clone()
    }

    /// Replaces it (tests: a scripted one).
    pub fn set_browser_confirmer(&self, confirmer: Arc<dyn Confirmer>) {
        *lock(&self.browser_confirmer) = confirmer;
    }

    /// The login shell a capture runs.
    pub fn login_shell(&self) -> Option<PathBuf> {
        lock(&self.login_shell).clone()
    }

    /// Replaces it (tests: a stand-in shell; the real login shell never runs in a test).
    pub fn set_login_shell(&self, shell: Option<PathBuf>) {
        *lock(&self.login_shell) = shell;
    }

    /// The projects' roots and ids, for the paths of the debug log.
    pub fn project_roots(&self) -> Vec<(String, String)> {
        lock(&self.config)
            .projects
            .iter()
            .map(|p| (p.root.to_string_lossy().into_owned(), p.id.clone()))
            .collect()
    }

    /// Replaces the problems of `logging.toml` (and of `DEVTAB_LOG`) with these.
    pub fn set_logging_problems(&self, problems: &[String]) {
        lock(&self.problems)
            .retain(|p| !p.starts_with("logging.toml") && !p.starts_with("DEVTAB_LOG"));
        for p in problems {
            self.add_problem(p.clone());
        }
    }

    pub fn add_problem(&self, problem: impl Into<String>) {
        let problem = problem.into();
        let mut problems = lock(&self.problems);
        if !problems.contains(&problem) {
            problems.push(problem);
        }
    }

    /// Every problem: the supervisor's and each project's.
    pub fn all_problems(&self) -> Vec<String> {
        let mut all = lock(&self.problems).clone();
        let used = self.snapshots.used_bytes();
        if used >= self.limits.snapshot_budget_bytes {
            all.push(
                "the companion's copies of files reached their budget: the page's writes are refused and no new \
                 copies are kept. `devtab history purge` in a project's folder frees its share"
                    .to_owned(),
            );
        } else if crate::snapshots::own_watching(self)
            && used.saturating_add(crate::snapshots::watch::AUTOMATIC_RESERVE_BYTES)
                >= self.limits.snapshot_budget_bytes
        {
            all.push(
                "automatic copies of changed files are not kept: the companion's copies are within 256 MiB of their \
                 budget. The page's writes still work. `devtab history purge` in a project's folder frees its share"
                    .to_owned(),
            );
        }
        let unread: std::collections::HashSet<String> = {
            let config = lock(&self.config);
            config
                .projects
                .iter()
                .filter(|p| config.not_understood(p).is_some())
                .map(|p| p.id.clone())
                .collect()
        };
        all.extend(
            lock(&self.project_problems)
                .iter()
                .map(|(id, why)| {
                    if why.starts_with(SETTINGS_NOT_WRITTEN) {
                        format!(
                            "project {id} is not opened: {why}. The companion tries again within a minute"
                        )
                    } else if unread.contains(id) {
                        format!("project {id} is not opened: {why}")
                    } else {
                        format!(
                            "project {id} is not opened: {why}. Remove that from the file; the companion opens \
                             the project again within a minute"
                        )
                    }
                }),
        );
        all
    }

    /// Writes the server's settings with the project's history term and size in effect (`[history]`) and the line
    /// ends of new files the server was started with: the server reads them when it opens the project.
    fn write_server_settings(&self, project: &str) -> std::io::Result<()> {
        let (keep, configured) = {
            let config = lock(&self.config);
            (
                crate::snapshots::retention::effective(&config.history, Some(project)).server(),
                config.server.line_separator,
            )
        };
        let separator = self.server_line_separator().unwrap_or(configured);
        devtab_server_client::setup::write_settings(
            &self.layout.server_home(),
            crate::new_line_ends_on(separator, self.line_ends_windows()),
            keep,
        )
    }

    /// Whether the project may be opened: `config.toml` holds nothing about it this version does not understand
    /// (`Config::not_understood`), and its settings layer (S8) agrees with the history's values in effect for it.
    /// Records or clears its problem.
    pub(crate) fn layer_allows(&self, entry: &ProjectEntry) -> bool {
        let not_understood = lock(&self.config).not_understood(entry);
        if let Some(why) = not_understood {
            if lock(&self.project_problems)
                .insert(entry.id.clone(), why.clone())
                .is_none()
            {
                tracing::warn!("{} not opened: {why}", entry.id);
            }
            return false;
        }
        let keep =
            crate::snapshots::retention::effective(&lock(&self.config).history, Some(&entry.id))
                .keep();
        match crate::policy::project_settings::check(&entry.root, &keep) {
            Ok(()) => {
                lock(&self.project_problems).remove(&entry.id);
                true
            }
            Err(crate::policy::project_settings::LayerRefused(why)) => {
                tracing::warn!(
                    "{} not opened: its settings layer changes what the server keeps",
                    entry.id
                );
                lock(&self.project_problems).insert(entry.id.clone(), why);
                false
            }
        }
    }

    pub fn display(&self, path: &Path) -> String {
        self.layout.display(path)
    }

    /// The commands for a terminal in `folder` (`git -C …`, `devtab` there), in this system's form.
    pub fn in_folder(&self, folder: &Path) -> devtab_companion_api::command::InFolder {
        devtab_companion_api::command::InFolder::here(&self.layout.home, folder)
    }

    /// A path of this computer as a word of a command for a terminal of this system (`~/…` on unix, the whole path
    /// on Windows); `None` when it cannot be one.
    pub fn path_word(&self, path: &Path) -> Option<String> {
        devtab_companion_api::command::Form::HERE.path(&self.layout.home, path)
    }

    /// The effective list of secret names (built-in, plus the person's, less the exceptions), as `config.toml`
    /// holds it now: every rule that asks whether a name is a secret asks this, so a change applies at once.
    pub fn secret_names(&self) -> crate::policy::secrets::SecretNames {
        lock(&self.config).secrets.effective()
    }

    /// The project a call names, or `not-found` (also for a project whose folder is missing, and for one that has
    /// settings of a later version: they may be a restriction, so nothing of it is read, written or run).
    pub fn project(&self, id: &str) -> Result<ProjectCtx, ErrorBody> {
        let missing = || ErrorBody::new(ErrorCode::NotFound, "no such project");
        let (entry, class, via) = {
            let config = lock(&self.config);
            let entry = config.project(id).cloned().ok_or_else(missing)?;
            if config.not_understood(&entry).is_some() {
                return Err(ErrorBody::new(
                    ErrorCode::NotFound,
                    "the project is not opened: config.toml has settings of it that this version of the companion \
                     does not know; see `devtab doctor`",
                ));
            }
            let e = classes::effective(&entry, &config.locations);
            (entry, e.class, e.via)
        };
        let state = lock(&self.runtime).get(id).map(|r| r.state);
        if state == Some(ProjectRunState::Missing) {
            return Err(ErrorBody::new(
                ErrorCode::NotFound,
                "the project's folder is missing",
            ));
        }
        let window = Window::for_project(&entry.id).ok_or_else(missing)?;
        let abs_root = AbsPath::new(entry.root.clone()).ok_or_else(missing)?;
        let now = self.clock.now_ms();
        if let Some(r) = lock(&self.runtime).get_mut(id) {
            r.active_ms = now;
        }
        Ok(ProjectCtx {
            id: entry.id,
            root: entry.root,
            abs_root,
            window,
            class,
            via,
        })
    }

    pub fn project_state(&self, id: &str) -> ProjectRunState {
        lock(&self.runtime)
            .get(id)
            .map_or(ProjectRunState::Error, |r| r.state)
    }

    /// Opens a project in its own server window (one window per root); its history reconciles what changed while
    /// nothing watched (see [`crate::snapshots::Opened::Start`]).
    pub fn open_project(&self, entry: &ProjectEntry) -> ProjectRunState {
        self.open_project_as(entry, Some(crate::snapshots::Opened::Start))
    }

    /// Opens a project; once it is open, its history gets the work `why` names (none after a purge).
    pub fn open_project_as(
        &self,
        entry: &ProjectEntry,
        why: Option<crate::snapshots::Opened>,
    ) -> ProjectRunState {
        let now = self.clock.now_ms();
        let actual = devtab_companion_api::platform::canonicalize(&entry.root);
        // Until the state is noted below: a project added while the server starts is opened by `add` (refused, the
        // server is not ready) and by `server_ready`, and the refusal must not be noted over the opening.
        let opening = lock(&self.server_open);
        let state = match (
            actual,
            Window::for_project(&entry.id),
            AbsPath::new(entry.root.clone()),
        ) {
            (Ok(actual), Some(_), Some(_)) if actual == entry.root && !self.layer_allows(entry) => {
                ProjectRunState::Error
            }
            (Ok(actual), Some(window), Some(root)) if actual == entry.root => {
                if let Err(e) = self.write_server_settings(&entry.id) {
                    tracing::warn!(
                        "{} not opened: the server's settings could not be written",
                        entry.id
                    );
                    lock(&self.project_problems).insert(
                        entry.id.clone(),
                        format!(
                            "{SETTINGS_NOT_WRITTEN} ({e}): it is not opened, so that the server does not prune its \
                             history by another project's term"
                        ),
                    );
                    ProjectRunState::Error
                } else {
                    match self
                        .server
                        .invoke(&window, &Command::OpenProject { path: root })
                    {
                        Ok(_) => ProjectRunState::Open,
                        Err(e) => {
                            tracing::warn!("open {} failed: {}", entry.id, short_error(&e));
                            ProjectRunState::Error
                        }
                    }
                }
            }
            _ => ProjectRunState::Missing,
        };
        lock(&self.runtime).insert(
            entry.id.clone(),
            Runtime {
                state,
                opened_ms: now,
                active_ms: now,
            },
        );
        drop(opening);
        if state == ProjectRunState::Open
            && let Some(why) = why
        {
            // When the companion last watched it, taken now: the minute's note of watching must not move it before
            // the reconciliation ran.
            let seen = self.history.known(&entry.id).seen_ms;
            self.queue_history(crate::snapshots::worker::Job::Opened(
                entry.id.clone(),
                why,
                seen,
            ));
        }
        state
    }

    /// Opens every project (at start, once the server answered its handshake).
    pub fn open_all(&self) {
        let entries = lock(&self.config).projects.clone();
        for entry in &entries {
            self.open_project(entry);
        }
    }

    /// The server became ready after the companion started: every project is opened, then every page already
    /// connected is told `server.restarted` — until now its reads were refused with `server-restarting`, and nothing
    /// else would tell it when to read again. A page that connects later reads at once and gets nothing.
    pub fn server_ready(&self) {
        self.open_all();
        self.hub
            .broadcast("server.restarted", serde_json::json!({}));
    }

    /// Reopens projects that are due (see `reopen_due`) — unless their settings layer changed what the server keeps
    /// (S8): then the reopening is skipped and the problem shown — and opens the projects that are not open: one whose
    /// layer was refused once the person removed the keys, and one the server did not open (a command over its limit
    /// on a busy machine, say), which nothing else would open again before `devtabd` starts anew.
    pub fn maintain(&self) {
        // A project's folder that came back is watched again, one that went is not.
        self.history.sync_watching(self);
        self.terminal_clocks();
        self.journal_ended_sessions();
        self.prune_open_files();
        self.history_watching();
        self.history_retention();
        self.write_history_report(false);
        let now = self.clock.now_ms();
        let entries = lock(&self.config).projects.clone();
        // While the server starts nothing opens, and `server_ready` opens every project.
        let running = self.server.status().state == ServerRunState::Running;
        for entry in entries {
            let state = lock(&self.runtime).get(&entry.id).map(|r| r.state);
            if state == Some(ProjectRunState::Error) {
                if self.layer_allows(&entry) && running {
                    self.open_project_as(&entry, Some(crate::snapshots::Opened::Retried));
                }
                continue;
            }
            let due = lock(&self.runtime)
                .get(&entry.id)
                .is_some_and(|r| reopen_due(r.opened_ms, r.active_ms, now));
            if due && !self.layer_allows(&entry) {
                continue;
            }
            if due && let Some(window) = Window::for_project(&entry.id) {
                let _ = self.server.invoke(&window, &Command::CloseProject);
                self.open_project_as(&entry, Some(crate::snapshots::Opened::Reopened));
                tracing::info!("reopened {}", entry.id);
            }
        }
    }

    /// Closes a removed project in the server and forgets its runtime state and subscriptions; its history notes when
    /// the companion stopped watching it.
    pub fn close_project(&self, id: &str) {
        if lock(&self.runtime)
            .get(id)
            .is_some_and(|r| r.state == ProjectRunState::Open)
        {
            self.history.watching(id, self.clock.now_ms());
        }
        if let Some(window) = Window::for_project(id) {
            let _ = self.server.invoke(&window, &Command::CloseProject);
        }
        lock(&self.runtime).remove(id);
        lock(&self.project_problems).remove(id);
        self.hub.forget_project(id);
    }

    /// A new request id for the server's cancellable commands.
    pub fn request_id(&self) -> u64 {
        self.next_request.fetch_add(1, Ordering::SeqCst)
    }
}

/// How the reason of a project not opened because the server's settings could not be written begins.
const SETTINGS_NOT_WRITTEN: &str = "the server's settings could not be written before opening it";

pub fn state_name(state: ProjectRunState) -> &'static str {
    match state {
        ProjectRunState::Open => "open",
        ProjectRunState::Missing => "missing",
        ProjectRunState::Error => "error",
    }
}

/// A server error for the debug log: its kind only, never its text (which may hold paths).
pub fn short_error(e: &devtab_server_client::ServerError) -> String {
    use devtab_server_client::ServerError as E;
    match e {
        E::Closed => "closed".into(),
        E::Timeout => "timeout".into(),
        E::Rpc { code, .. } => format!("rpc {code}"),
        E::Ide { kind, .. } => kind.clone(),
        E::Protocol(_) => "protocol".into(),
    }
}
