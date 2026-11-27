//! The supervisor's state: configuration, projects and their server windows, the server, limits, logs.

use crate::api::conn::EventHub;
use crate::clock::Clock;
use crate::config::{Config, ProjectEntry};
use crate::confirm::{self, Confirmer, limits::RequestLimits};
use crate::journal::{DebugLog, Journal};
use crate::policy::classes;
use crate::policy::limits::{RateLimiter, Slots};
use crate::server::{ServerApi, reopen_due};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::limits::Limits;
use devtab_companion_api::methods::{ProjectClass, ProjectRunState, Via};
use devtab_server_client::{AbsPath, Command, Window};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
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
    pub log: Arc<DebugLog>,
    pub reads: RateLimiter,
    pub browser_slots: Slots,
    pub problems: Mutex<Vec<String>>,
    pub runtime: Mutex<HashMap<String, Runtime>>,
    pub next_request: AtomicU64,
    /// The relay binary `browser.sock` accepts (S2): the `devtab-host` next to this `devtabd`.
    pub relay_path: Option<PathBuf>,
    pub stopping: AtomicBool,
    /// Limits of confirmations (one at a time, after declines).
    pub requests: RequestLimits,
    /// Who confirms the page's requests (the companion's window; none in this version; scripted in tests).
    browser_confirmer: Mutex<Arc<dyn Confirmer>>,
    /// The login shell a capture runs (never one named by a request); a stand-in in tests.
    login_shell: Mutex<Option<PathBuf>>,
    /// How long a capture may take.
    pub capture_limit: Mutex<Duration>,
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Supervisor {
    pub fn new(
        layout: Layout,
        config: Config,
        server: Arc<dyn ServerApi>,
        clock: Arc<dyn Clock>,
        log: Arc<DebugLog>,
        relay_path: Option<PathBuf>,
    ) -> Arc<Self> {
        let limits = config.limits.clone();
        Arc::new(Self {
            journal: Journal::new(&layout.journal(), clock.clone()),
            reads: RateLimiter::new(limits.reads_per_second, clock.clone()),
            browser_slots: Slots::new(usize::try_from(limits.max_browser_connections).unwrap_or(4)),
            requests: RequestLimits::new(clock.clone()),
            layout,
            limits,
            clock,
            config: Mutex::new(config),
            server,
            hub: EventHub::default(),
            log,
            problems: Mutex::new(Vec::new()),
            runtime: Mutex::new(HashMap::new()),
            next_request: AtomicU64::new(1),
            relay_path,
            stopping: AtomicBool::new(false),
            browser_confirmer: Mutex::new(confirm::for_browser()),
            // `run` sets the person's shell; a supervisor built otherwise (tests) runs none until told.
            login_shell: Mutex::new(None),
            capture_limit: Mutex::new(crate::env::capture::LIMIT),
        })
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

    pub fn add_problem(&self, problem: impl Into<String>) {
        let problem = problem.into();
        let mut problems = lock(&self.problems);
        if !problems.contains(&problem) {
            problems.push(problem);
        }
    }

    pub fn display(&self, path: &Path) -> String {
        self.layout.display(path)
    }

    /// The project a call names, or `not-found` (also for a project whose folder is missing).
    pub fn project(&self, id: &str) -> Result<ProjectCtx, ErrorBody> {
        let missing = || ErrorBody::new(ErrorCode::NotFound, "no such project");
        let (entry, class, via) = {
            let config = lock(&self.config);
            let entry = config.project(id).cloned().ok_or_else(missing)?;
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

    /// Opens a project in its own server window (one window per root).
    pub fn open_project(&self, entry: &ProjectEntry) -> ProjectRunState {
        let now = self.clock.now_ms();
        let state = match (
            std::fs::canonicalize(&entry.root),
            Window::for_project(&entry.id),
            AbsPath::new(entry.root.clone()),
        ) {
            (Ok(actual), Some(window), Some(root)) if actual == entry.root => {
                match self
                    .server
                    .invoke(&window, &Command::OpenProject { path: root })
                {
                    Ok(_) => ProjectRunState::Open,
                    Err(e) => {
                        self.log
                            .warn(&format!("open {} failed: {}", entry.id, short_error(&e)));
                        ProjectRunState::Error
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
        state
    }

    /// Opens every project (at start and after a server restart).
    pub fn open_all(&self) {
        let entries = lock(&self.config).projects.clone();
        for entry in &entries {
            self.open_project(entry);
        }
    }

    /// Reopens projects that are due (see `reopen_due`).
    pub fn maintain(&self) {
        let now = self.clock.now_ms();
        let entries = lock(&self.config).projects.clone();
        for entry in entries {
            let due = lock(&self.runtime)
                .get(&entry.id)
                .is_some_and(|r| reopen_due(r.opened_ms, r.active_ms, now));
            if due && let Some(window) = Window::for_project(&entry.id) {
                let _ = self.server.invoke(&window, &Command::CloseProject);
                self.open_project(&entry);
                self.log.info(&format!("reopened {}", entry.id));
            }
        }
    }

    /// Closes a removed project in the server and forgets its runtime state and subscriptions.
    pub fn close_project(&self, id: &str) {
        if let Some(window) = Window::for_project(id) {
            let _ = self.server.invoke(&window, &Command::CloseProject);
        }
        lock(&self.runtime).remove(id);
        self.hub.forget_project(id);
    }

    /// A new request id for the server's cancellable commands.
    pub fn request_id(&self) -> u64 {
        self.next_request.fetch_add(1, Ordering::SeqCst)
    }
}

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
