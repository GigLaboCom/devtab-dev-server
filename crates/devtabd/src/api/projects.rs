//! `companion.state`, `projects.list`, `project.state`.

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
    let mut problems = lock(&call.sup.problems).clone();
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
        paused: false,
        problems,
        delete_policy: lock(&call.sup.config).delete.clone(),
    })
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
    let config = root.join(".git").join("config");
    let regular = std::fs::symlink_metadata(&config)
        .is_ok_and(|m| m.file_type().is_file() && m.len() < 1 << 20);
    if !regular {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(&config) else {
        return false;
    };
    let mut in_core = false;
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
                return true;
            }
        }
    }
    false
}

/// Hooks in the repository's hook folder: regular, executable files named after a hook (`lstat`, never run).
/// The pinned server's `vcs_has_hook` answers false for every hook in restricted mode, so the supervisor looks.
pub fn hooks_present(root: &Path) -> Vec<String> {
    use std::os::unix::fs::PermissionsExt;
    let dir = root.join(".git").join("hooks");
    HOOK_NAMES
        .iter()
        .filter(|name| {
            std::fs::symlink_metadata(dir.join(name))
                .is_ok_and(|m| m.file_type().is_file() && m.permissions().mode() & 0o111 != 0)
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
    let (class, via, location, location_name) =
        class_of(call, &project.id).unwrap_or((project.class, project.via, None, None));
    to_value(&ProjectStateResult {
        class,
        via,
        location,
        location_name,
        detached: branch.head.is_none() && branch.head_commit.is_some(),
        branch: branch.head,
        upstream: branch.upstream,
        ahead: branch.ahead,
        behind: branch.behind,
        hooks,
        hooks_path: sets_hooks_path(&project.root),
        history_gaps: Vec::new(),
    })
}
