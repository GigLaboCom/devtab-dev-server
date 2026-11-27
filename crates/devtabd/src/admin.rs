//! The command line's requests on `admin.sock`: status, list, add (for reading, the current folder or inside
//! it), remove, doctor, journal, stop.

use crate::dirs::mode;
use crate::state::{Supervisor, class_name, lock, state_name, via_name};
use crate::sys;
use devtab_companion_api::COMPANION_VERSION;
use devtab_companion_api::admin::{AdminRequest, AdminResponse, Check, ProjectLine, Status};
use devtab_companion_api::methods::ServerRunState;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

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

pub fn run_state_name(state: ServerRunState) -> &'static str {
    match state {
        ServerRunState::Running => "running",
        ServerRunState::Restarting => "restarting",
        ServerRunState::Refused => "refused",
    }
}

pub fn handle(sup: &Arc<Supervisor>, request: &AdminRequest) -> AdminResponse {
    let started = sup.clock.now_ms();
    let (name, answer) = match request {
        AdminRequest::Status => ("status", ok(status(sup))),
        AdminRequest::List => ("list", ok(list(sup))),
        AdminRequest::Add { path, cwd } => (
            "add",
            match sup.add_project(Path::new(path), Path::new(cwd)) {
                Ok(added) => ok(added),
                Err(message) => error("refused", message),
            },
        ),
        AdminRequest::Remove { project } => (
            "remove",
            match sup.remove_project(project) {
                Ok(id) => ok(json!({ "id": id })),
                Err(message) => error("not-found", message),
            },
        ),
        AdminRequest::Doctor => ("doctor", ok(doctor(sup))),
        AdminRequest::Journal { lines } => ("journal", ok(sup.journal.tail((*lines).min(10_000)))),
        AdminRequest::Stop => ("stop", ok(Value::Null)),
    };
    let outcome = match &answer {
        AdminResponse::Ok { .. } => "ok".to_owned(),
        AdminResponse::Error { code, .. } => code.clone(),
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
    let mut problems = lock(&sup.problems).clone();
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
    lock(&sup.config)
        .projects
        .iter()
        .map(|p| ProjectLine {
            id: p.id.clone(),
            class: class_name(p.class).into(),
            via: via_name(p.via).into(),
            state: state_name(sup.project_state(&p.id)).into(),
            display_path: sup.display(&p.root),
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
    for p in &lock(&sup.config).projects {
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
        checks.push(check(
            level,
            &format!("project {}", p.id),
            format!("{} ({}, {case})", state_name(state), class_name(p.class)),
        ));
    }
    for problem in lock(&sup.problems).iter() {
        checks.push(check("warn", "problem", problem.clone()));
    }
    checks
}
