//! The command line's requests on `admin.sock`: status, list, add (read-only or writable), read-only, remove,
//! trusted folders, the environment, resume-requests, doctor, journal, stop. A raise for another folder than the
//! caller's current one — which the system reports, not the request — is confirmed on the caller's terminal
//! (`confirm::TtyConfirmer`), or refused without one (§3.3, S2).

use crate::changes::{Caller, ChangeError, Ctx, ProjectOutcome};
use crate::confirm::Confirmer;
use crate::dirs::mode;
use crate::policy::classes;
use crate::state::{Supervisor, class_name, lock, state_name, via_name};
use crate::sys;
use devtab_companion_api::COMPANION_VERSION;
use devtab_companion_api::admin::{Added, AdminRequest, AdminResponse, Check, ProjectLine, Status};
use devtab_companion_api::methods::ServerRunState;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

fn ok(value: impl serde::Serialize) -> AdminResponse {
    match serde_json::to_value(value) {
        Ok(result) => AdminResponse::Ok { result },
        Err(e) => AdminResponse::Error {
            code: "internal".into(),
            message: e.to_string(),
        },
    }
}

fn error(code: &str, message: impl Into<String>) -> AdminResponse {
    AdminResponse::Error {
        code: code.into(),
        message: message.into(),
    }
}

fn changed<T: serde::Serialize>(result: Result<T, ChangeError>) -> AdminResponse {
    match result {
        Ok(v) => ok(v),
        Err(e) => {
            let (code, message) = e.for_terminal();
            error(&code, message)
        }
    }
}

pub fn run_state_name(state: ServerRunState) -> &'static str {
    match state {
        ServerRunState::Running => "running",
        ServerRunState::Restarting => "restarting",
        ServerRunState::Refused => "refused",
    }
}

/// Who is on the other end of `admin.sock`, as the system reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdminCaller {
    /// Its current folder.
    pub cwd: Option<PathBuf>,
}

fn added(sup: &Supervisor, o: &ProjectOutcome) -> Added {
    Added {
        id: o.id.clone(),
        class: class_name(o.class).into(),
        via: via_name(o.via).into(),
        new: o.new,
        display_path: sup.display(&o.root),
        location: o.location.clone(),
        changed: o.changed,
    }
}

pub fn handle(
    sup: &Arc<Supervisor>,
    request: &AdminRequest,
    caller: &AdminCaller,
    confirmer: &dyn Confirmer,
) -> AdminResponse {
    let started = sup.clock.now_ms();
    let cancel = AtomicBool::new(false);
    let ctx = Ctx {
        caller: Caller::Terminal {
            cwd: caller.cwd.clone(),
        },
        confirmer,
        cancel: &cancel,
    };
    let (name, answer) = match request {
        AdminRequest::Status => ("status", ok(status(sup))),
        AdminRequest::List => ("list", ok(list(sup))),
        AdminRequest::Add { path, write, .. } => (
            "add",
            changed(
                sup.terminal_add(Path::new(path), *write, &ctx)
                    .map(|o| added(sup, &o)),
            ),
        ),
        AdminRequest::ReadOnly { project } => (
            "read-only",
            changed(
                sup.lower(project, "read-only", &ctx)
                    .map(|o| added(sup, &o)),
            ),
        ),
        AdminRequest::Remove { project } => (
            "remove",
            changed(
                sup.remove(project, "remove", &ctx)
                    .map(|id| json!({ "id": id })),
            ),
        ),
        AdminRequest::Trust {
            path,
            name,
            mode,
            origin,
            ..
        } => (
            "trust",
            changed(sup.trust(Path::new(path), name.as_deref(), *mode, *origin, &ctx)),
        ),
        AdminRequest::TrustList => ("trust-list", ok(sup.trust_list())),
        AdminRequest::Untrust { location } => ("untrust", changed(sup.untrust(location, &ctx))),
        AdminRequest::EnvCapture => ("env-capture", changed(sup.capture_env(&ctx))),
        AdminRequest::EnvShow => ("env-show", ok(sup.env_shown())),
        AdminRequest::ResumeRequests => {
            sup.requests.resume();
            ("resume-requests", ok(json!({ "resumed": true })))
        }
        AdminRequest::Doctor => ("doctor", ok(doctor(sup))),
        AdminRequest::Journal { lines } => ("journal", ok(sup.journal.tail((*lines).min(10_000)))),
        AdminRequest::Stop => ("stop", ok(Value::Null)),
    };
    let outcome = match &answer {
        AdminResponse::Ok { .. } => "ok".to_owned(),
        AdminResponse::Error { code, .. } => code.clone(),
        AdminResponse::Confirm { .. } => "confirm".to_owned(),
    };
    sup.journal.record(
        "devtab",
        name,
        None,
        &outcome,
        sup.clock.now_ms().saturating_sub(started),
    );
    answer
}

fn status(sup: &Supervisor) -> Status {
    let server = sup.server.status();
    let mut problems = sup.all_problems();
    problems.extend(server.problem.clone());
    Status {
        companion: COMPANION_VERSION.to_owned(),
        pid: std::process::id(),
        started_by: if std::os::unix::process::parent_id() == 1 {
            "launchd".into()
        } else {
            "terminal".into()
        },
        server_state: run_state_name(server.state).to_owned(),
        server_version: server.version,
        projects: lock(&sup.config).projects.len(),
        browser_connections: sup.browser_slots.in_use(),
        problems,
    }
}

fn list(sup: &Supervisor) -> Vec<ProjectLine> {
    let config = lock(&sup.config);
    config
        .projects
        .iter()
        .map(|p| {
            let e = classes::effective(p, &config.locations);
            ProjectLine {
                id: p.id.clone(),
                class: class_name(e.class).into(),
                via: via_name(e.via).into(),
                state: state_name(sup.project_state(&p.id)).into(),
                display_path: sup.display(&p.root),
                location: e.location.map(|l| l.name.clone()),
            }
        })
        .collect()
}

fn check(level: &str, name: &str, detail: impl Into<String>) -> Check {
    Check {
        level: level.into(),
        name: name.into(),
        detail: detail.into(),
    }
}

fn doctor(sup: &Supervisor) -> Vec<Check> {
    let mut checks = Vec::new();
    let layout = &sup.layout;
    for (name, path, want) in [
        ("state folder", layout.root.clone(), 0o700),
        ("run folder", layout.run(), 0o700),
        ("server state folder", layout.server_home(), 0o700),
        ("browser socket", layout.browser_socket(), 0o600),
        ("command-line socket", layout.admin_socket(), 0o600),
    ] {
        match mode(&path) {
            Some(m) if m == want => checks.push(check("ok", name, format!("{m:o}"))),
            Some(m) => checks.push(check(
                "fail",
                name,
                format!("mode {m:o}, expected {want:o}"),
            )),
            None => checks.push(check("fail", name, "missing")),
        }
    }
    let server = sup.server.status();
    match server.state {
        ServerRunState::Running => checks.push(check(
            "ok",
            "server",
            format!(
                "openidea-server {} running, handshake passed",
                server.version.unwrap_or_default()
            ),
        )),
        ServerRunState::Restarting => checks.push(check("warn", "server", "restarting")),
        ServerRunState::Refused => checks.push(check(
            "fail",
            "server",
            server.problem.unwrap_or_else(|| "refused".into()),
        )),
    }
    match sup.server.trust_empty() {
        Some(true) => checks.push(check(
            "ok",
            "server trust list",
            "empty (the server trusts nothing)",
        )),
        Some(false) => checks.push(check("fail", "server trust list", "not empty")),
        None => checks.push(check(
            "warn",
            "server trust list",
            "not checked: the server is not running",
        )),
    }
    if sys::sandbox_detection_available() {
        checks.push(check(
            "ok",
            "sandbox detection",
            "sandboxed processes are refused on both sockets",
        ));
    } else {
        checks.push(check(
            "warn",
            "sandbox detection",
            "unavailable on this system: sandboxed processes cannot be told apart",
        ));
    }
    match &sup.relay_path {
        Some(p) => checks.push(check(
            "warn",
            "relay check",
            format!("development build: the browser socket accepts the executable {}, not a signed relay", sup.display(p)),
        )),
        None => checks.push(check("fail", "relay check", "devtab-host is not next to devtabd: the browser socket accepts nothing")),
    }
    projects_and_folders(sup, &mut checks);
    checks
}

/// The checks of writing files: the server's settings, deletions, the copies of files, free space.
fn writes_checks(sup: &Supervisor, checks: &mut Vec<Check>) {
    checks.push(check(
        "ok",
        "server settings",
        "EditorConfig is off for the server: a save keeps each file's own line ends and encoding",
    ));
    checks.push(check(
        if sup.trash().is_some() { "ok" } else { "warn" },
        "deletions",
        if sup.trash().is_some() {
            "delete = \"trash\" (the only value in this version; it does not change): to the Trash, or nothing"
        } else {
            "delete = \"trash\" (the only value in this version; it does not change); this version has no Trash, \
             so the page's deletions are refused and nothing is deleted"
        },
    ));
    let limits = &sup.limits;
    let used = sup.snapshots.used_bytes();
    checks.push(check(
        if used >= limits.snapshot_budget_bytes { "fail" } else { "ok" },
        "copies of files",
        format!(
            "{} MiB of {} MiB in snapshots/ (a copy is kept before each write from the page; when full, writes are \
             refused)",
            used / (1024 * 1024),
            limits.snapshot_budget_bytes / (1024 * 1024)
        ),
    ));
    match sys::free_bytes(&sup.layout.root) {
        Ok(free) if free < limits.disk_floor_bytes => checks.push(check(
            "fail",
            "free space",
            format!(
                "{} MiB free, below {} MiB: the page's writes are refused",
                free / (1024 * 1024),
                limits.disk_floor_bytes / (1024 * 1024)
            ),
        )),
        Ok(free) => checks.push(check(
            "ok",
            "free space",
            format!("{} MiB free", free / (1024 * 1024)),
        )),
        Err(_) => checks.push(check("warn", "free space", "cannot be read")),
    }
}

/// The checks of classes, trusted folders, the environment and each project.
fn projects_and_folders(sup: &Supervisor, checks: &mut Vec<Check>) {
    checks.push(check(
        "warn",
        "confirmation window",
        "not in this version: the page's requests that need one answer with the command to run in a terminal",
    ));
    writes_checks(sup, checks);
    if sup.requests.requests_off() {
        checks.push(check(
            "warn",
            "page requests",
            "off after three declines: `devtab resume-requests` turns them on again",
        ));
    }
    let config = lock(&sup.config);
    match &config.env {
        Some(env) => checks.push(check(
            "ok",
            "environment",
            format!(
                "captured: {} PATH folder(s), git {}",
                env.path.len(),
                if env.git.is_some() {
                    "found"
                } else {
                    "not found"
                }
            ),
        )),
        None => checks.push(check(
            "warn",
            "environment",
            "not captured: run `devtab env capture`",
        )),
    }
    for l in &config.locations {
        if crate::policy::locations::is_lost(l) {
            checks.push(check(
                "warn",
                &format!("trusted folder {}", l.id),
                "moved or became a symlink: it trusts nothing until `devtab trust` names it again",
            ));
        }
    }
    for p in &config.projects {
        let state = sup.project_state(&p.id);
        let level = if state == devtab_companion_api::methods::ProjectRunState::Open {
            "ok"
        } else {
            "warn"
        };
        let case = match sys::case_sensitive(&p.root) {
            Some(true) => "case-sensitive volume",
            Some(false) => "case-insensitive volume",
            None => "volume case unknown",
        };
        let e = classes::effective(p, &config.locations);
        checks.push(check(
            level,
            &format!("project {}", p.id),
            format!(
                "{} ({}, via {}, {case})",
                state_name(state),
                class_name(e.class),
                via_name(e.via)
            ),
        ));
    }
    drop(config);
    for problem in sup.all_problems() {
        checks.push(check("warn", "problem", problem));
    }
}
