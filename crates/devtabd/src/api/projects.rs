//! `companion.state`, `companion.pause`, `projects.list`, `project.state`.

use super::{Call, params, to_value};
use crate::policy::classes;
use crate::profiles::Thing;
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
use std::path::{Path, PathBuf};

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
                path: config.env.as_ref().map_or_default(|e| e.path.clone()),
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
        history: call.sup.history_keep_state(),
        folder_window: call.sup.folder_window.state(),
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
    let holder = call.sup.holder(&call.conn);
    let list: Vec<ProjectSummary> = entries
        .iter()
        .filter(|e| call.sup.sees(&holder, Thing::Project, &e.id))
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
                    .map_or_default(|n| n.to_string_lossy().into_owned()),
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

/// Where the repository of the project at `root` keeps what the supervisor reads of it, the repository found as git
/// finds it (`upstream::open`: `root` or a folder above it, for a project inside a larger repository).
struct Place {
    /// The top of the working tree, canonical: `root` or a folder above it.
    top: PathBuf,
    /// The common git folder (the main repository's `.git` for a linked worktree): `config` and `hooks`.
    common: PathBuf,
}

fn place(root: &Path) -> Option<Place> {
    let repo = crate::upstream::open(root)?;
    let top = devtab_companion_api::platform::canonicalize(repo.workdir()?).ok()?;
    Some(Place {
        top,
        common: repo.common_dir().to_path_buf(),
    })
}

/// Whether the repository's own config sets `core.hooksPath` (read by the supervisor, never by git).
pub fn sets_hooks_path(root: &Path) -> bool {
    hooks_path_value(root).is_some()
}

/// The value of `core.hooksPath` in the repository's own config (read by the supervisor, never by git).
pub fn hooks_path_value(root: &Path) -> Option<String> {
    hooks_path_of(&place(root)?)
}

/// The value of `core.hooksPath` in the config of the repository at `place`.
fn hooks_path_of(place: &Place) -> Option<String> {
    let config = place.common.join("config");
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

/// The folder `core.hooksPath` names, relative to the project root, when it lies inside the project. A relative
/// value is git's: relative to the top of the working tree (where git runs hooks), which is above the root when the
/// project is a folder inside a larger repository.
pub fn hooks_path_in_project(root: &Path) -> Option<String> {
    let place = place(root)?;
    let value = hooks_path_of(&place)?;
    let path = Path::new(&value);
    let rel = if path.is_absolute() {
        crate::policy::paths::rel_text(path.strip_prefix(root).ok()?)?
    } else {
        let rel = crate::policy::paths::rel_text(path)?;
        let prefix = crate::policy::paths::rel_text(root.strip_prefix(&place.top).ok()?)?;
        under(&prefix, &rel)?
    };
    (!rel.split('/').any(|s| s == "..") && !rel.is_empty()).then_some(rel)
}

/// `rel` (relative to the top of the working tree) relative to the folder `prefix` inside it (`""` for the top),
/// segments compared folded as the write rules compare them; `None` outside the folder or with `..`.
fn under(prefix: &str, rel: &str) -> Option<String> {
    let segments = |s: &str| -> Vec<String> {
        s.split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .map(str::to_owned)
            .collect()
    };
    let prefix = segments(prefix);
    let rel = segments(rel);
    if rel.iter().any(|s| s == "..") || rel.len() < prefix.len() {
        return None;
    }
    let fold = crate::policy::fold::fold;
    prefix
        .iter()
        .zip(&rel)
        .all(|(p, r)| fold(p) == fold(r))
        .then(|| rel[prefix.len()..].join("/"))
}

/// Hooks in the repository's hook folder — the folder `core.hooksPath` of the repository's own config names
/// (relative to the top of the working tree, or absolute), else the common git folder's `hooks` — regular,
/// executable files named after a hook (never run). The pinned server's `vcs_has_hook` answers false for every hook
/// in restricted mode, so the supervisor looks.
pub fn hooks_present(root: &Path) -> Vec<String> {
    let Some(place) = place(root) else {
        return Vec::new();
    };
    let dir = match hooks_path_of(&place).filter(|v| !v.is_empty()) {
        Some(v) if Path::new(&v).is_absolute() => PathBuf::from(v),
        Some(v) => place.top.join(v),
        None => place.common.join("hooks"),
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
        last_fetch_ms: crate::upstream::last_fetch_ms(&project.root),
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
                cause: g.known_cause(),
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hooks_path_of_the_repository_becomes_the_projects_or_nothing() {
        assert_eq!(under("", "./tools/hooks").as_deref(), Some("tools/hooks"));
        assert_eq!(under("docs", "docs/hooks").as_deref(), Some("hooks"));
        assert_eq!(under("docs", "./Docs/hooks/").as_deref(), Some("hooks"));
        assert_eq!(
            under("a/docs", "a/docs/x/hooks").as_deref(),
            Some("x/hooks")
        );
        assert_eq!(under("docs", "docs").as_deref(), Some(""));
        for outside in [
            ".husky",
            "src/hooks",
            "doc/hooks",
            "docs/../.husky",
            "../docs/hooks",
        ] {
            assert_eq!(under("docs", outside), None, "{outside:?}");
        }
    }
}
