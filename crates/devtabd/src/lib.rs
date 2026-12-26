//! `devtabd`, the companion's supervisor (§2): the only process that decides what is allowed. It owns the policy,
//! the projects and their classes, the trusted folders, confirmations, the environment captured from the login
//! shell, the pinned `OpenIDEA` server (inside this process, restricted: `server`), the sockets of the browser's relay
//! and of the command line, and its journal. It writes to a project only in a writable project: the browser's file
//! methods, through its write policy after keeping a copy of what was there, and commits, rollbacks and undone commits
//! with the person's own git (`git`). Outside the projects it writes only a file a person opened (`open_files`),
//! itself, and the page's scratches in its own folder (`scratches`); when no page is connected to show such an opening, it starts the browser on the extension's page
//! (`browser`).
//! The system's "Open With" and links of its scheme (`links`, only requests) reach it through the helper
//! `devtab-open` on `open.sock`; `devtab integrate` puts the helper's bundles into the system and takes them out
//! again (`integration`).

pub mod admin;
pub mod api;
pub mod browser;
pub mod changes;
pub mod clock;
pub mod config;
pub mod confirm;
pub mod dirs;
pub mod encodings;
pub mod env;
pub mod firefox;
pub mod folder_window;
pub mod git;
pub mod graph;
pub mod history_keep;
pub mod integration;
pub mod journal;
pub mod line_ends;
pub mod links;
pub mod logging;
pub mod open_files;
pub mod pause;
pub mod peer;
pub mod policy;
pub mod profiles;
pub mod restarts;
pub mod scratch_events;
pub mod scratch_languages;
pub mod scratches;
pub mod server;
pub mod server_git;
pub mod server_index;
pub mod snapshots;
pub mod sockets;
pub mod state;
pub mod sys;
pub mod terminal;
pub mod update;
pub mod upstream;

use crate::clock::Clock;
use crate::config::{Config, ConfigError};
use crate::server::{EXIT_SERVER_FAILED, Failure, ServerApi, ServerManager};
use crate::server_git::ServerGitStart;
use crate::state::Supervisor;
use devtab_companion_api::layout::Layout;
use devtab_server_client::setup::{NewLineEnds, ServerEnv};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

/// The environment of the server, which `devtabd` makes its own (D51): `HOME` the person's, `TMPDIR` as `devtabd` was
/// started with it, the server's state folder, and `OPENIDEA_GIT` when the server runs git through `devtab-git`
/// (`git`, D52).
pub fn server_env(layout: &Layout, git: Option<&std::path::Path>) -> ServerEnv {
    ServerEnv {
        home: layout.home.clone(),
        tmpdir: sys::TEMP_VARIABLES
            .iter()
            .find_map(|name| env::inherited::var_os(name))
            .map_or_else(|| PathBuf::from(sys::DEFAULT_TEMP), PathBuf::from),
        server_home: layout.server_home(),
        git: git.map(std::path::Path::to_path_buf),
    }
}

/// What `devtabd` reads before it sets the server's environment: `config.toml` (read once, here; reading starts no
/// thread) and, from its `[server] git`, how the server runs git.
pub struct Startup {
    pub config: Result<Config, ConfigError>,
    pub server_git: ServerGitStart,
    /// What a helper of an update left, finished before `config.toml` was read (`update::recover_at_start`).
    pub recovered: std::io::Result<devtab_update::install::apply::Recovered>,
}

impl Startup {
    pub fn read(layout: &Layout) -> Self {
        let recovered = update::recover_at_start(layout);
        let config = Config::load(layout);
        let way = config.as_ref().map_or_default(|c| c.server.git);
        let server_git = server_git::decide(way, server_git::next_to_me());
        Self {
            config,
            server_git,
            recovered,
        }
    }
}

/// The line ends the server gives new files on this system for the setting `[server] line_separator` (D60): `system`
/// is resolved here, never by the server.
pub fn new_line_ends(setting: devtab_companion_api::admin::LineSeparator) -> NewLineEnds {
    new_line_ends_on(setting, cfg!(windows))
}

/// [`new_line_ends`] on Windows (`windows`) or on macOS and Linux: the tests ask for the other system too.
pub fn new_line_ends_on(
    setting: devtab_companion_api::admin::LineSeparator,
    windows: bool,
) -> NewLineEnds {
    NewLineEnds::crlf(setting.crlf_on(windows))
}

/// The server inside this process, given the line ends of new files of `[server] line_separator` as `devtabd`
/// started (said in the debug log).
fn in_process_server(
    layout: &Layout,
    line_separator: devtab_companion_api::admin::LineSeparator,
    history: &config::HistorySection,
    clock: Arc<dyn Clock>,
) -> server::Starter {
    let ends = new_line_ends(line_separator);
    tracing::info!(
        "the server gives new files {} line ends ([server] line_separator = \"{}\")",
        ends.as_str().to_ascii_uppercase(),
        line_separator.as_str()
    );
    // Until the supervisor writes a project's own values before it opens the project: those of all projects.
    let keep = snapshots::retention::effective(history, None).server();
    server::in_process(layout.server_home(), ends, keep, clock)
}

/// Keeps the environment `devtabd` was started with (`env::inherited`) and replaces the process's own with the
/// server's ([`server_env`], with `git` as `OPENIDEA_GIT`): the server inside the process reads it and passes it on
/// to every program it starts, which so see what a separate server process saw. First thing in `main`, while the
/// process has one thread; `false` (and nothing changed) when it has more.
pub fn adopt_server_environment(layout: &Layout, git: Option<&std::path::Path>) -> bool {
    env::inherited::keep();
    sys::replace_environment(&server_env(layout, git).vars())
}

/// Runs the supervisor until `devtab stop` (or a signal) ends the process; `devtabd` ends with
/// [`EXIT_SERVER_FAILED`] when its server fails. `startup` is what `main` read before it set the server's
/// environment.
#[allow(clippy::too_many_lines)] // the start, step by step in its order
pub fn run(layout: &Layout, echo: bool, startup: Startup) -> Result<(), String> {
    sys::close_inherited_on_exec();
    sys::set_umask(0o077);
    dirs::prepare(layout).map_err(|e| format!("cannot prepare the state folder: {e}"))?;
    let _lock = dirs::lock(layout).map_err(|e| e.to_string())?;
    admin::note_program_build();
    let logging = start_logging(layout, echo);
    let clock: Arc<dyn Clock> = clock::for_process();
    let Startup {
        config,
        server_git,
        recovered,
    } = startup;
    let (config, config_problem) = match config {
        Ok(c) => (c, None),
        Err(e) => (Config::default(), Some(e.0)),
    };
    // Before any thread starts: binding changes the working directory to run/.
    let sockets = sockets::bind(layout).map_err(|e| format!("cannot bind the sockets: {e}"))?;
    let slot: Arc<OnceLock<Weak<Supervisor>>> = Arc::new(OnceLock::new());
    let events_slot = slot.clone();
    let line_separator = config.server.line_separator;
    let manager = ServerManager::new(
        in_process_server(layout, line_separator, &config.history, clock.clone()),
        Arc::new(move |window, event| {
            if let Some(sup) = events_slot.get().and_then(Weak::upgrade) {
                api::events::on_server_event(&sup, window.as_deref(), &event);
            }
        }),
    );
    if config.server.binary.is_some() {
        tracing::warn!(
            "config.toml names [server] binary, which is no longer used: the server is inside devtabd"
        );
    }
    let server: Arc<dyn ServerApi> = manager.clone();
    let sup = Supervisor::new(
        layout.clone(),
        config,
        server,
        clock.clone(),
        peer::relay_next_to_me(),
    );
    let _ = slot.set(Arc::downgrade(&sup));
    // The update's end before this start: the program running is a version just taken back (Windows) — the one in
    // `bin` must start instead.
    if let Some(code) = sup.update_started(recovered) {
        tracing::warn!(
            "update: this version was taken back; the service manager starts the one installed"
        );
        crate::leave(&sup, code);
    }
    if let Some(logging) = logging {
        let _ = sup.logging.set(logging.clone());
        sup.apply_logging();
        logging::watch(&sup, logging);
    }
    sup.set_open_helpers(peer::helpers_next_to_me());
    sup.set_server_git(server_git.clone());
    sup.set_server_line_separator(line_separator);
    sup.set_login_shell(env::capture::login_shell());
    let config_read = config_problem.is_none();
    let kept_for_later = state::lock(&sup.config).rest.problems().to_vec();
    for problem in kept_for_later {
        tracing::warn!("{problem}");
        sup.add_problem(problem);
    }
    if let Some(problem) = config_problem {
        tracing::warn!("config.toml was not used; starting without projects");
        // The next change writes a new file over it.
        sup.add_problem(match config::keep_unread(layout) {
            Ok(kept) => format!("{problem}. It is kept as {kept}"),
            Err(e) => format!("{problem}. A copy of it could not be kept: {e}"),
        });
        // Which projects are remembered is not known: the history's report forgets none of them.
        sup.history_report.keep_every_project();
    }
    // Before any page connects: the first time, a profile for each known browser; every time, what no profile holds.
    sup.profiles_started(config_read);
    // Before the projects open: their gaps' cause is how the last run ended.
    sup.history_run_started();
    // The failures in a row, across processes: the pause before this process starts its server, and the record of
    // its failure before it ends.
    let restarts = Arc::new(restarts::Restarts::new(
        layout.server_failures(),
        clock.clone(),
    ));
    let started_ms = Arc::new(AtomicU64::new(clock.now_ms()));
    watch_server(&manager, &sup, &restarts, &started_ms);
    sup.start_history_worker();
    // The companion's own watching starts with the companion, not with its server.
    sup.history.sync_watching(&sup);
    sup.start_scratch_watch();
    sup.start_update_worker();
    tracing::info!("the server runs git {}", server_git.words());
    if let Some(problem) = server_git.problem {
        manager.refuse(problem);
    } else {
        let pause_clock = clock.clone();
        manager.start_after(move || {
            let failures = restarts.failures();
            let pause = restarts.pause_ms();
            if pause > 0 {
                tracing::warn!(
                    "the server failed before ({failures} in a row): starting it in {pause} ms"
                );
                restarts.wait();
            }
            started_ms.store(pause_clock.now_ms(), Ordering::SeqCst);
        });
    }
    sockets::serve(&sup, sockets);
    tracing::info!(
        "devtabd {} listening",
        devtab_companion_api::COMPANION_VERSION
    );
    // The supervisor's minute: also the look at the terminal's clocks (`LOST_CHECK_MS`).
    while !sup.stopping.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(crate::terminal::lost::LOST_CHECK_MS));
        sup.maintain();
    }
    Ok(())
}

/// What the server's failure and readiness do: a failure is recorded (`restarts`, since `started_ms`) and ends the
/// supervisor ([`fail`]); readiness opens the projects.
fn watch_server(
    manager: &ServerManager,
    sup: &Arc<Supervisor>,
    restarts: &Arc<restarts::Restarts>,
    started_ms: &Arc<AtomicU64>,
) {
    let failed_sup = Arc::downgrade(sup);
    let (failed_restarts, failed_started) = (restarts.clone(), started_ms.clone());
    manager.set_on_failure(Box::new(move |failure| {
        failed_restarts.record_failure(failed_started.load(Ordering::SeqCst));
        match failed_sup.upgrade() {
            Some(sup) => fail(&sup, failure),
            None => std::process::exit(i32::from(EXIT_SERVER_FAILED)),
        }
    }));
    let ready_sup = Arc::downgrade(sup);
    manager.set_on_ready(Box::new(move || {
        if let Some(sup) = ready_sup.upgrade() {
            sup.server_ready();
        }
    }));
}

/// The debug log (`logging`), before anything writes to it; and launchd's file of stderr made private and short. A
/// subscriber that cannot be installed leaves the process without a debug log, said on stderr.
fn start_logging(layout: &Layout, echo: bool) -> Option<Arc<logging::Logging>> {
    let stderr_log = dirs::tidy_stderr_log(&layout.stderr_log());
    let logging = match logging::Logging::start(layout, echo) {
        Ok(logging) => Some(logging),
        Err(e) => {
            eprintln!("devtabd: no debug log: {e}");
            None
        }
    };
    if let Err(e) = stderr_log {
        tracing::warn!("devtabd.stderr.log: {}", e.kind());
    }
    logging
}

/// A clean stop: the terminal's sessions ended, the history notes when the companion stopped watching each project
/// (and its report that this run ended with a stop), the server's input closed and waited for, the sockets removed,
/// the process ended.
pub fn shutdown(sup: &Supervisor) -> ! {
    leave(sup, 0)
}

/// The same clean stop, ending with `code`: 0 for the person's stop, [`devtab_update::install::EXIT_RESTART_FOR_UPDATE`]
/// when the supervisor leaves for its update's helper.
pub fn leave(sup: &Supervisor, code: u8) -> ! {
    sup.stopping.store(true, Ordering::SeqCst);
    tracing::info!("stopping");
    sup.terminals.stop_all();
    sup.history_watching();
    // A supervisor that leaves before its run began (an update's version taken back) leaves the last run's end.
    if sup.history_report.started() {
        sup.history_run_ended(snapshots::report::RunEnd::Stop);
    }
    sup.server.stop();
    sockets::remove(&sup.layout);
    std::process::exit(i32::from(code));
}

/// The stop after the server failed (`server`): its library keeps state for the whole process, so only a new process
/// has a clean server. The journal and the debug log say why (never a path or the server's own words), the history
/// notes when the companion stopped watching each project, the sockets are removed, and the process ends with
/// [`EXIT_SERVER_FAILED`]; the system's service manager (autostart: launchd, systemd, the Task Scheduler) or the relay
/// (the next page) starts it again. The terminal's sessions end with it. The server is not waited for: it may be the
/// thing that hangs.
pub fn fail(sup: &Supervisor, failure: Failure) -> ! {
    sup.stopping.store(true, Ordering::SeqCst);
    tracing::warn!(
        "stopping: {}; {} or the relay starts the companion again",
        failure.reason(),
        devtab_companion_api::platform::SERVICE_MANAGER_NAME
    );
    sup.journal
        .record("companion", "stop", None, failure.code(), 0);
    sup.terminals.stop_all();
    sup.history_watching();
    sup.history_run_ended(snapshots::report::RunEnd::ServerFailed);
    sockets::remove(&sup.layout);
    std::process::exit(i32::from(EXIT_SERVER_FAILED));
}
