//! What the page gets when the server does not answer, through the supervisor and the real `ServerManager`, over a
//! stand-in server that answers its handshake and `open_project` but never `fs_read_dir`:
//!
//! - a command over the limit is refused with `internal`, as before the server moved inside `devtabd`, and a server
//!   that still answers a request for its commands goes on;
//! - a server that answers nothing any more is a failure, reported once (`devtabd` ends there, `lib::fail`), and calls
//!   meanwhile are refused with `server-restarting`;
//! - a page connected while the server of a `devtabd` that just started is not ready yet is refused with
//!   `server-restarting`, then told `server.restarted` once, when it is (`Supervisor::server_ready`).
//!
//! The limits are shortened (`ServerManager::set_limits`); `devtabd` keeps 30 and 15 seconds.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)] // test code

mod common;

use common::TempDir;
use devtab_companion_api::layout::Layout;
use devtab_companion_api::methods::{ProjectClass, ProjectRunState, ServerRunState, Via};
use devtab_server_client::Command;
use devtab_server_client::rpc::{read_message, write_message};
use devtabd::api::conn::Conn;
use devtabd::api::handle_frame;
use devtabd::clock::{Clock, SystemClock};
use devtabd::config::{Config, ProjectEntry};
use devtabd::server::{Failure, OnEnd, ServerApi, ServerManager, Starter, Transport};
use devtabd::state::Supervisor;
use serde_json::{Value, json};
use std::io::BufReader;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

const PROJECT: &str = "p_abcdefgh23";

/// The stand-in: the handshake and `open_project` answered; `fs_read_dir` never; the list of commands while `dead`
/// is false.
fn stand_in(dead: Arc<AtomicBool>) -> Starter {
    Box::new(move |_on_end: OnEnd| {
        let (from_server, to_client) = std::io::pipe()?;
        let (from_client, to_server) = std::io::pipe()?;
        let dead = dead.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(from_client);
            let mut out = to_client;
            while let Ok(Some(body)) = read_message(&mut reader) {
                let m: Value = serde_json::from_slice(&body).unwrap();
                let result = match (
                    m["method"].as_str().unwrap_or_default(),
                    m["params"]["cmd"].as_str().unwrap_or_default(),
                ) {
                    ("initialize", _) => json!({"version": "0.1.44", "protocol": 2}),
                    ("commands", _) if !dead.load(Ordering::SeqCst) => json!(Command::ALL),
                    ("invoke", "project_trust_list") => json!({"locations": [], "projects": []}),
                    ("invoke", "open_project") => json!({}),
                    _ => continue,
                };
                let _ = write_message(
                    &mut out,
                    &json!({"jsonrpc": "2.0", "id": m["id"], "result": result}),
                );
            }
        });
        Ok(Transport {
            reader: Box::new(from_server),
            writer: Box::new(to_server),
            kill: Box::new(|| {}),
        })
    })
}

fn call(sup: &Arc<Supervisor>, conn: &Arc<Conn>, out: &mpsc::Receiver<Vec<u8>>, id: u64) -> Value {
    let request = json!({"type": "call", "id": id, "method": "tree.list", "params": {"project": PROJECT, "path": ""}});
    handle_frame(sup, conn, request.to_string().as_bytes());
    loop {
        let frame: Value =
            serde_json::from_slice(&out.recv_timeout(common::PATIENCE).unwrap()).unwrap();
        if frame["type"] == "result" || frame["type"] == "error" {
            return frame;
        }
    }
}

#[test]
fn a_command_over_the_limit_is_internal_and_a_server_that_answers_nothing_fails_once() {
    let dir = TempDir::new("server-errors");
    let root = common::fixture(&dir.path().join("fx"));
    let layout = Layout::for_home(dir.path());
    devtabd::dirs::prepare(&layout).unwrap();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let dead = Arc::new(AtomicBool::new(false));
    let manager = ServerManager::new(stand_in(dead.clone()), Arc::new(|_, _| {}));
    // `fs_read_dir` is never answered: its limit may be short. The check after it is answered while the stand-in
    // lives: it waits as long as a test waits for what comes.
    manager.set_limits(Duration::from_millis(300), common::PATIENCE);
    let (failed_tx, failed) = mpsc::channel();
    let failed_tx = Mutex::new(failed_tx);
    manager.set_on_failure(Box::new(move |f| {
        let _ = failed_tx.lock().unwrap().send(f);
    }));
    let mut config = Config::default();
    config.limits.reads_per_second = 1000;
    config.projects.push(ProjectEntry {
        id: PROJECT.into(),
        root,
        class: ProjectClass::View,
        via: Via::Terminal,
        added_ms: 0,
        env: devtabd::config::ProjectEnv::default(),
    });
    let server: Arc<dyn ServerApi> = manager.clone();
    let sup = Supervisor::new(layout, config, server, clock, None);
    let weak = Arc::downgrade(&sup);
    manager.set_on_ready(Box::new(move || {
        if let Some(s) = weak.upgrade() {
            s.server_ready();
        }
    }));
    manager.start();
    common::wait_until("the stand-in did not start", || {
        sup.server.status().state == ServerRunState::Running
            && sup.project_state(PROJECT) == ProjectRunState::Open
    });
    let (tx, out) = mpsc::sync_channel(4096);
    let conn = Arc::new(Conn::new(1, tx, 900 * 1024, Some(false)));
    handle_frame(
        &sup,
        &conn,
        json!({"type": "hello", "extension": "test", "api": [1]})
            .to_string()
            .as_bytes(),
    );
    out.recv_timeout(common::PATIENCE).unwrap();

    // One command over the limit: `internal`, as before; the server still answers the check after it, so nothing
    // fails.
    let frame = call(&sup, &conn, &out, 1);
    assert_eq!(frame["error"]["code"], "internal", "{frame}");
    common::wait_until("the check did not end", || !manager.watching());
    assert!(failed.try_recv().is_err());
    assert_eq!(sup.server.status().state, ServerRunState::Running);

    // Nothing answers any more (the check may give up at once): the same refusal, then one failure; calls after it
    // wait for the new process, refused before they reach the server, so nothing fails again.
    dead.store(true, Ordering::SeqCst);
    manager.set_limits(Duration::from_millis(300), Duration::from_millis(300));
    let frame = call(&sup, &conn, &out, 2);
    assert_eq!(frame["error"]["code"], "internal", "{frame}");
    assert_eq!(
        failed.recv_timeout(common::PATIENCE),
        Ok(Failure::Unresponsive)
    );
    let frame = call(&sup, &conn, &out, 3);
    assert_eq!(frame["error"]["code"], "server-restarting", "{frame}");
    assert!(!manager.watching());
    assert!(failed.try_recv().is_err(), "once");
}

#[test]
fn a_page_connected_before_the_server_is_ready_is_told_server_restarted_once() {
    let dir = TempDir::new("server-ready");
    let root = common::fixture(&dir.path().join("fx"));
    let layout = Layout::for_home(dir.path());
    devtabd::dirs::prepare(&layout).unwrap();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let manager = ServerManager::new(
        stand_in(Arc::new(AtomicBool::new(false))),
        Arc::new(|_, _| {}),
    );
    let mut config = Config::default();
    config.limits.reads_per_second = 1000;
    config.projects.push(ProjectEntry {
        id: PROJECT.into(),
        root,
        class: ProjectClass::View,
        via: Via::Terminal,
        added_ms: 0,
        env: devtabd::config::ProjectEnv::default(),
    });
    let server: Arc<dyn ServerApi> = manager.clone();
    let sup = Supervisor::new(layout, config, server, clock, None);
    let weak = Arc::downgrade(&sup);
    manager.set_on_ready(Box::new(move || {
        if let Some(s) = weak.upgrade() {
            s.server_ready();
        }
    }));
    // As `devtabd` after earlier failures: the server starts only when the pause ends (here: when the test says).
    let (go, gate) = mpsc::channel::<()>();
    manager.start_after(move || {
        let _ = gate.recv();
    });

    let (tx, out) = mpsc::sync_channel(4096);
    let conn = Arc::new(Conn::new(1, tx, 900 * 1024, Some(false)));
    handle_frame(
        &sup,
        &conn,
        json!({"type": "hello", "extension": "test", "api": [1]})
            .to_string()
            .as_bytes(),
    );
    let welcome: Value =
        serde_json::from_slice(&out.recv_timeout(common::PATIENCE).unwrap()).unwrap();
    assert_eq!(welcome["type"], "welcome", "{welcome}");
    let projects = json!({"type": "call", "id": 1, "method": "projects.list", "params": {}});
    handle_frame(&sup, &conn, projects.to_string().as_bytes());
    let frame: Value =
        serde_json::from_slice(&out.recv_timeout(common::PATIENCE).unwrap()).unwrap();
    assert_eq!(
        frame["type"], "result",
        "projects.list needs no server: {frame}"
    );
    let frame = call(&sup, &conn, &out, 2);
    assert_eq!(frame["error"]["code"], "server-restarting", "{frame}");

    // The pause ends: the server is ready, the projects open, the page is told once.
    go.send(()).unwrap();
    let event: Value =
        serde_json::from_slice(&out.recv_timeout(common::PATIENCE).unwrap()).unwrap();
    assert_eq!(
        event,
        json!({"type": "event", "name": "server.restarted", "project": null, "data": {}})
    );
    assert_eq!(sup.server.status().state, ServerRunState::Running);
    assert_eq!(sup.project_state(PROJECT), ProjectRunState::Open);
    // The event is the last thing `server_ready` does, and it runs once: nothing after it.
    assert!(out.try_recv().is_err(), "nothing else, and only once");
}
