//! The supervisor's state: configuration, projects and their server windows, the server, limits, logs.

use crate::api::conn::EventHub;
use crate::clock::Clock;
use crate::config::{Config, ProjectEntry, RemovedEntry, new_project_id};
use crate::journal::{DebugLog, Journal};
use crate::policy::limits::{RateLimiter, Slots};
use crate::policy::roots::{self, RootRules};
use crate::server::{ServerApi, reopen_due};
use devtab_companion_api::admin::Added;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::limits::Limits;
use devtab_companion_api::methods::{ProjectClass, ProjectRunState, Via};
use devtab_server_client::{AbsPath, Command, Window};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// A project as a call sees it.
#[derive(Debug, Clone)]
pub struct ProjectCtx {
    pub id: String,
    /// Canonical root.
    pub root: PathBuf,
    pub abs_root: AbsPath,
    pub window: Window,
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
        })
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
        let entry = lock(&self.config)
            .project(id)
            .cloned()
            .ok_or_else(missing)?;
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
            class: entry.class,
            via: entry.via,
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

    /// `devtab add`: a project for reading, from the terminal, for the current folder or one inside it.
    pub fn add_project(&self, path: &Path, cwd: &Path) -> Result<Added, String> {
        let cwd = std::fs::canonicalize(cwd)
            .map_err(|_| "the current folder cannot be resolved".to_owned())?;
        let wanted = std::fs::canonicalize(path).map_err(|_| "no such folder".to_owned())?;
        if !wanted.starts_with(&cwd) {
            return Err(
                "only the current folder or a folder inside it can be added in this version; \
                        run `devtab add` from inside the project"
                    .to_owned(),
            );
        }
        let added_roots: Vec<PathBuf> = lock(&self.config)
            .projects
            .iter()
            .map(|p| p.root.clone())
            .collect();
        let rules = RootRules {
            home: &self.layout.home,
            state_dir: &self.layout.root,
            added: &added_roots,
        };
        let root = roots::check(&wanted, &rules).map_err(|e| e.0)?;
        let mut config = lock(&self.config);
        if let Some(existing) = config.project_by_root(&root) {
            return Ok(Added {
                id: existing.id.clone(),
                class: class_name(existing.class).to_owned(),
                new: false,
                display_path: self.display(&root),
            });
        }
        let id = if let Some(id) = config.removed_id(&root) {
            id
        } else {
            let taken: Vec<String> = config
                .projects
                .iter()
                .map(|p| p.id.clone())
                .chain(config.removed.iter().map(|r| r.id.clone()))
                .collect();
            new_project_id(&|id| taken.iter().any(|t| t == id))
                .map_err(|e| format!("no random source: {e}"))?
        };
        config.removed.retain(|r| r.root != root);
        let entry = ProjectEntry {
            id: id.clone(),
            root: root.clone(),
            class: ProjectClass::View,
            via: Via::Terminal,
            added_ms: self.clock.now_ms(),
        };
        config.projects.push(entry.clone());
        config
            .save(&self.layout)
            .map_err(|e| format!("config.toml cannot be written: {e}"))?;
        drop(config);
        self.open_project(&entry);
        Ok(Added {
            id,
            class: "view".into(),
            new: true,
            display_path: self.display(&root),
        })
    }

    /// `devtab remove`: by id or by root; its id is remembered for the root.
    pub fn remove_project(&self, key: &str) -> Result<String, String> {
        let mut config = lock(&self.config);
        let root = std::fs::canonicalize(key).ok();
        let index = config
            .projects
            .iter()
            .position(|p| {
                p.id == key
                    || root.as_ref().is_some_and(|r| *r == p.root)
                    || p.root == Path::new(key)
            })
            .ok_or_else(|| "no such project".to_owned())?;
        let entry = config.projects.remove(index);
        config.removed.push(RemovedEntry {
            id: entry.id.clone(),
            root: entry.root.clone(),
        });
        config
            .save(&self.layout)
            .map_err(|e| format!("config.toml cannot be written: {e}"))?;
        drop(config);
        if let Some(window) = Window::for_project(&entry.id) {
            let _ = self.server.invoke(&window, &Command::CloseProject);
        }
        lock(&self.runtime).remove(&entry.id);
        self.hub.forget_project(&entry.id);
        Ok(entry.id)
    }

    /// A new request id for the server's cancellable commands.
    pub fn request_id(&self) -> u64 {
        self.next_request.fetch_add(1, Ordering::SeqCst)
    }
}

pub fn class_name(class: ProjectClass) -> &'static str {
    match class {
        ProjectClass::View => "view",
        ProjectClass::Mine => "mine",
    }
}

pub fn via_name(via: Via) -> &'static str {
    match via {
        Via::Terminal => "terminal",
        Via::Dialog => "dialog",
        Via::Location => "location",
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
