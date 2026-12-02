//! `companion.state`, `companion.pause`, `projects.list`, `project.state`.

use super::{Call, params, to_value};
use crate::policy::classes;
use crate::state::lock;
use devtab_companion_api::COMPANION_VERSION;
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::methods::{
    CompanionState, EnvState, NoParams, ProjectClass, ProjectParams, ProjectRunState,
    ProjectStateResult, ProjectSummary, ServerState, Via,
};
use devtab_server_client::commands::HOOK_NAMES;
use devtab_server_client::types::BranchInfo;
use devtab_server_client::{AbsPath, Command, Window};
use serde_json::Value;
use std::path::Path;

pub fn companion_state(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let NoParams {} = params(raw)?;
    let status = call.sup.server.status();
    let mut problems = call.sup.all_problems();
    if let Some(p) = status.problem {
        problems.push(p);
    }
    to_value(&CompanionState {
        companion: COMPANION_VERSION.to_owned(),
        server: ServerState {
            state: status.state,
            version: status.version,
        },
        env: {
            let config = lock(&call.sup.config);
            EnvState {
                captured_at: config.env.as_ref().map(|e| e.captured_ms),
                path: config
                    .env
                    .as_ref()
                    .map(|e| e.path.clone())
                    .unwrap_or_default(),
            }
        },
        paused: call.sup.writes_paused(),
        problems,
        delete_policy: call.sup.delete_policy_state(),
        open_files: devtab_companion_api::methods::OpenFilesState {
            executes: call.sup.executes_policy(),
        },
        log: devtab_companion_api::methods::LogState {
            browser: call.sup.browser_log_state(),
        },
    })
}

/// `companion.pause`: the page switches writing off everywhere (it only takes rights away, so no one is asked).
/// There is no method to switch it on again: only `devtab resume` in a terminal. The journal names who paused.
pub fn companion_pause(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let NoParams {} = params(raw)?;
    let switched = call.sup.pause_writes(crate::pause::PausedBy::Browser);
    call.journal_detail(serde_json::json!({
        "by": "browser",
        "changed": switched.changed,
        "kept": switched.warning.is_none(),
    }));
    to_value(&devtab_companion_api::methods::Empty {})
}

fn branch_of(call: &Call, id: &str, root: &Path) -> Option<BranchInfo> {
    let window = Window::for_project(id)?;
    let repo = AbsPath::new(root.to_path_buf())?;
    let command = Command::VcsBranchInfo { repo };
    if !call.rule.commands.contains(&command.name()) {
        return None;
    }
    call.sup
        .server
        .invoke(&window, &command)
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
}

/// A project's class, how it got it, and the trusted folder it lies in (`~/…` and name).
fn class_of(call: &Call, id: &str) -> Option<(ProjectClass, Via, Option<String>, Option<String>)> {
    let config = lock(&call.sup.config);
    let entry = config.project(id)?;
    let e = classes::effective(entry, &config.locations);
    Some((
        e.class,
        e.via,
        e.location.map(|l| call.sup.display(&l.path)),
        e.location.map(|l| l.name.clone()),
    ))
}

pub fn projects_list(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let NoParams {} = params(raw)?;
    let entries = lock(&call.sup.config).projects.clone();
    let list: Vec<ProjectSummary> = entries
        .iter()
        .filter_map(|e| {
            let (class, via, location, location_name) = class_of(call, &e.id)?;
            let state = call.sup.project_state(&e.id);
            let branch = if state == ProjectRunState::Open {
                branch_of(call, &e.id, &e.root).and_then(|b| b.head)
            } else {
                None
            };
            Some(ProjectSummary {
                id: e.id.clone(),
                name: e
                    .root
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                display_path: call.sup.display(&e.root),
                class,
                via,
                location,
                location_name,
                branch,
                state,
            })
        })
        .collect();
    to_value(&list)
}

/// Whether the repository's own config sets `core.hooksPath` (read by the supervisor, never by git).
pub fn sets_hooks_path(root: &Path) -> bool {
    hooks_path_value(root).is_some()
}

/// The value of `core.hooksPath` in the repository's own config (read by the supervisor, never by git).
pub fn hooks_path_value(root: &Path) -> Option<String> {
    let config = root.join(".git").join("config");
    let regular = std::fs::symlink_metadata(&config)
        .is_ok_and(|m| m.file_type().is_file() && m.len() < 1 << 20);
    if !regular {
        return None;
    }
    let text = std::fs::read_to_string(&config).ok()?;
    let mut in_core = false;
    let mut found = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            let section = line
                .trim_start_matches('[')
                .split([']', ' ', '"'])
                .next()
                .unwrap_or_default();
            in_core = section.eq_ignore_ascii_case("core");
        } else if in_core {
            let key = line.split(['=', ' ', '\t']).next().unwrap_or_default();
            if key.eq_ignore_ascii_case("hookspath") {
                let value = line.split_once('=').map_or("", |(_, v)| v).trim();
                found = Some(value.trim_matches('"').to_owned());
            }
        }
    }
    found
}

/// The folder `core.hooksPath` names, relative to the project root, when it lies inside the project.
pub fn hooks_path_in_project(root: &Path) -> Option<String> {
    let value = hooks_path_value(root)?;
    let path = Path::new(&value);
    let inner = if path.is_absolute() {
        path.strip_prefix(root).ok()?.to_path_buf()
    } else {
        path.to_path_buf()
    };
    let rel = crate::policy::paths::rel_text(&inner)?;
    (!rel.split('/').any(|s| s == "..") && !rel.is_empty()).then_some(rel)
}

/// Hooks in the repository's hook folder — the folder `core.hooksPath` of the repository's own config names
/// (relative to the root, or absolute), else `.git/hooks` — regular, executable files named after a hook (never
/// run). The pinned server's `vcs_has_hook` answers false for every hook in restricted mode, so the supervisor
/// looks.
pub fn hooks_present(root: &Path) -> Vec<String> {
    let dir = match hooks_path_value(root).filter(|v| !v.is_empty()) {
        Some(v) if Path::new(&v).is_absolute() => std::path::PathBuf::from(v),
        Some(v) => root.join(v),
        None => root.join(".git").join("hooks"),
    };
    HOOK_NAMES
        .iter()
        .filter(|name| {
            let hook = dir.join(name);
            std::fs::symlink_metadata(&hook)
                .is_ok_and(|m| m.file_type().is_file() && crate::sys::runs_as_hook(&hook, &m))
        })
        .map(|name| (*name).to_owned())
        .collect()
}

pub fn project_state(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let _p: ProjectParams = params(raw)?;
    let project = call.project()?;
    let branch: BranchInfo = call.invoke_as(&Command::VcsBranchInfo {
        repo: project.abs_root.clone(),
    })?;
    let hooks = hooks_present(&project.root);
    // The server in its restricted mode never sees an upstream; the supervisor reads it from the repository's files.
    let tracking = crate::upstream::read(&project.root).unwrap_or(crate::upstream::Tracking {
        upstream: branch.upstream,
        ahead: branch.ahead,
        behind: branch.behind,
    });
    let (class, via, location, location_name) =
        class_of(call, &project.id).unwrap_or((project.class, project.via, None, None));
    to_value(&ProjectStateResult {
        class,
        via,
        location,
        location_name,
        detached: branch.head.is_none() && branch.head_commit.is_some(),
        branch: branch.head,
        upstream: tracking.upstream,
        ahead: tracking.ahead,
        behind: tracking.behind,
        hooks,
        hooks_path: sets_hooks_path(&project.root),
        history_gaps: call
            .sup
            .history
            .known(&project.id)
            .gaps
            .iter()
            .map(|g| devtab_companion_api::methods::Gap {
                from: g.from,
                to: g.to,
            })
            .collect(),
    })
}
