//! `devtabd`, the companion's supervisor (§2): the only process that decides what is allowed. It owns the policy,
//! the projects and their classes, the trusted folders, confirmations, the environment captured from the login
//! shell, the pinned `openidea-server` (a child it restricts), the sockets of the browser's relay and of the
//! command line, and its journal. It writes to a project only in a writable project: the browser's file methods,
//! through its write policy after keeping a copy of what was there, and commits, rollbacks and undone commits with
//! the person's own git (`git`). Outside the projects it writes only a file a person opened (`open_files`), itself;
//! when no page is connected to show such an opening, it starts the browser on the extension's page (`browser`).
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
pub mod git;
pub mod integration;
pub mod journal;
pub mod links;
pub mod open_files;
pub mod pause;
pub mod peer;
pub mod policy;
pub mod server;
pub mod snapshots;
pub mod sockets;
pub mod state;
pub mod sys;

use crate::clock::{Clock, SystemClock};
use crate::config::Config;
use crate::journal::DebugLog;
use crate::server::{ServerApi, ServerManager};
use crate::state::Supervisor;
use devtab_companion_api::layout::Layout;
use devtab_server_client::spawn::ServerEnv;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

/// Runs the supervisor until `devtab stop` (or a signal) ends the process.
pub fn run(layout: &Layout, echo: bool) -> Result<(), String> {
    sys::close_inherited_on_exec();
    sys::set_umask(0o077);
    dirs::prepare(layout).map_err(|e| format!("cannot prepare the state folder: {e}"))?;
    let _lock = dirs::lock(layout).map_err(|e| e.to_string())?;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let log = Arc::new(DebugLog::new(&layout.logs(), clock.clone(), echo));
    let (config, config_problem) = match Config::load(layout) {
        Ok(c) => (c, None),
        Err(e) => (Config::default(), Some(e.0)),
    };
    // Before any thread starts: binding changes the working directory to run/.
    let sockets = sockets::bind(layout).map_err(|e| format!("cannot bind the sockets: {e}"))?;
    let env = ServerEnv {
        binary: config.server_binary(layout),
        home: layout.home.clone(),
        tmpdir: std::env::var_os("TMPDIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from),
        server_home: layout.server_home(),
        stderr_log: layout.logs().join("server.log"),
    };
    let slot: Arc<OnceLock<Weak<Supervisor>>> = Arc::new(OnceLock::new());
    let events_slot = slot.clone();
    let manager = ServerManager::new(
        env,
        clock.clone(),
        log.clone(),
        Arc::new(move |window, event| {
            if let Some(sup) = events_slot.get().and_then(Weak::upgrade) {
                api::events::on_server_event(&sup, window.as_deref(), &event);
            }
        }),
    );
    let server: Arc<dyn ServerApi> = manager.clone();
    let sup = Supervisor::new(
        layout.clone(),
        config,
        server,
        clock.clone(),
        log.clone(),
        peer::relay_next_to_me(),
    );
    let _ = slot.set(Arc::downgrade(&sup));
    sup.set_open_helpers(peer::helpers_next_to_me());
    sup.set_login_shell(env::capture::login_shell());
    if let Some(problem) = config_problem {
        log.warn("config.toml was not used; starting without projects");
        sup.add_problem(problem);
    }
    let ready_sup = Arc::downgrade(&sup);
    manager.set_on_ready(Box::new(move |restarted| {
        if let Some(sup) = ready_sup.upgrade() {
            sup.open_all();
            if restarted {
                sup.hub.broadcast("server.restarted", serde_json::json!({}));
            }
        }
    }));
    sup.start_history_worker();
    manager.start();
    sockets::serve(&sup, sockets);
    log.info(&format!(
        "devtabd {} listening",
        devtab_companion_api::COMPANION_VERSION
    ));
    while !sup.stopping.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_secs(60));
        sup.maintain();
    }
    Ok(())
}

/// A clean stop: the history notes when the companion stopped watching each project, the server's stdin closed
/// and waited for, the sockets removed, the process ended.
pub fn shutdown(sup: &Supervisor) -> ! {
    sup.stopping.store(true, Ordering::SeqCst);
    sup.log.info("stopping");
    sup.history_watching();
    sup.server.stop();
    sockets::remove(&sup.layout);
    std::process::exit(0);
}
