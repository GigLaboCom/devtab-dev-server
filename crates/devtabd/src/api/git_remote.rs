//! New commits of the upstream (D65): `git.fetch` ("Check for new commits") and `git.pull` (a fast-forward to them).
//! Only in a writable project (the dispatcher answers `not-mine` first, and `paused` while writing is paused).
//!
//! `git.fetch`, in this order: the parameters; the write rate; the project's single git turn; one fetch per
//! `limits.minFetchIntervalMs`; which remote (`fetch-unavailable`, `no-remote`); the person's permission to push
//! there, at the push address allowed (`not-allowed`), and the fetch address on its host (`address`) — a fetch has no
//! permission of its own; then the guarded git with the person's credentials (`git::fetch`), its output redacted.
//!
//! `git.pull`, in this order: the parameters; the write rate; the project's single git turn and the one write at a
//! time; the plan (`git::pull::plan`: `pull-unavailable` with its reason); room for the "before" copies; a "before"
//! copy of every file of the project the fast-forward writes; the fast-forward. git runs at the top of the working
//! tree (`git::pull::Tree`): a project inside a larger repository is checked by the repository's paths and copied
//! and told by its own.
//!
//! Both tell the connections subscribed to the project `project.changed` (no data) after their answer: what
//! `project.state` says changed. The journal gets the remote's name, `behind` and `received`, or the numbers of
//! commits and files — never a path, an address or an output.

use super::conn::Cancel;
use super::files_write::{admit, record_file, store_failed};
use super::{Call, invalid_field, params, to_value};
use crate::changes::shell_word;
use crate::git::fetch::{self, Choose};
use crate::git::pull::{self, PullError};
use crate::git::redact::{self, redact};
use crate::git::{GitError, allow, push};
use crate::policy::paths;
use crate::snapshots::store::Before;
use crate::state::{ProjectCtx, lock};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::events::ProjectChanged;
use devtab_companion_api::methods::{FetchParams, Fetched, ProjectParams, Pulled};
use serde_json::{Value, json};
use std::sync::PoisonError;
use std::time::Duration;

pub(super) fn git_error(call: &Call, e: &GitError, what: &str) -> ErrorBody {
    tracing::warn!(
        "{}: git failed ({})",
        call.rule.name,
        match e {
            GitError::Start => "not started".to_owned(),
            GitError::Failed(o) => format!("exit {:?}", o.code),
        }
    );
    ErrorBody::new(
        ErrorCode::Internal,
        format!("git could not {what}; nothing was changed. Try it in a terminal"),
    )
}

/// The project's folder as a word for a shell (`~/…`).
pub(super) fn folder(call: &Call, project: &ProjectCtx) -> String {
    shell_word(&call.sup.display(&project.root))
}

/// `project.changed` with no data, to the connections subscribed to the project, after the call's answer.
pub(super) fn tell_changed(call: &Call, project: &ProjectCtx) {
    let sup = call.sup.clone();
    let id = project.id.clone();
    call.after_reply(move || {
        if let Ok(data) = serde_json::to_value(ProjectChanged::default()) {
            sup.hub.publish(&id, "project.changed", data);
        }
    });
}

/// `FETCH_HEAD` as it was before a fetch: git empties it when a fetch starts, so a fetch of the page that fails
/// puts it back — `project.state.lastFetchMs` keeps saying when the last fetch that worked was.
struct FetchHead {
    path: std::path::PathBuf,
    bytes: Vec<u8>,
    modified: std::time::SystemTime,
}

impl FetchHead {
    /// The file as it is (a regular file with something in it), at most 16 MiB.
    fn keep(git_dir: &std::path::Path) -> Option<Self> {
        let path = git_dir.join("FETCH_HEAD");
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !meta.file_type().is_file() || meta.len() == 0 || meta.len() > 16 << 20 {
            return None;
        }
        let bytes = super::files::read_bytes(&path, 16 << 20).ok()?;
        Some(Self {
            path,
            bytes,
            modified: meta.modified().ok()?,
        })
    }

    /// Puts it back when git left it empty (and still a regular file).
    fn put_back(&self) {
        let emptied = std::fs::symlink_metadata(&self.path)
            .is_ok_and(|m| m.file_type().is_file() && m.len() == 0);
        if !emptied {
            return;
        }
        let back = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&self.path)
            .and_then(|mut f| {
                use std::io::Write as _;
                f.write_all(&self.bytes)?;
                f.set_modified(self.modified)
            });
        if back.is_err() {
            tracing::warn!("git.fetch: FETCH_HEAD could not be put back after a failed fetch");
        }
    }
}

/// `git.fetch`.
// One straight sequence of checks, then the fetch.
#[allow(clippy::too_many_lines)]
pub fn fetch(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: FetchParams = params(raw)?;
    if let Some(r) = &p.remote
        && (r.is_empty() || r.len() > 255 || r.chars().any(char::is_control))
    {
        return Err(invalid_field(
            "remote",
            "a remote's name as git.outgoing gives it",
        ));
    }
    let sup = &call.sup;
    sup.writes.take()?;
    let project = call.project()?;
    call.conn
        .cancels
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            call.id,
            Cancel {
                flag: call.cancel.clone(),
                server: None,
            },
        );
    let _turn = sup.git_turn(&project.id)?;
    if let Some(wait) = sup.fetch_wait_ms(&project.id) {
        return Err(ErrorBody::new(
            ErrorCode::RateLimited,
            "this project fetched a moment ago; check again later",
        )
        .with_data(json!({"retryAfterMs": wait})));
    }
    let (git, _) = sup.git_for(project)?;
    let folder = folder(call, project);
    let remote = match fetch::choose(&git, p.remote.as_deref()) {
        Ok(r) => r,
        Err(Choose::NoRemote) => {
            return Err(fetch::unavailable(
                "no-remote",
                p.remote.as_deref(),
                &format!("cd {folder} && git remote -v"),
            ));
        }
        Err(Choose::Git(e)) => return Err(git_error(call, &e, "read the remotes")),
    };
    call.journal_detail(json!({"remote": redact(&remote)}));
    let push_urls =
        push::urls_of(&git, &remote).map_err(|e| git_error(call, &e, "read the remote"))?;
    if !allow::allowed_for(&lock(&sup.config), &project.id, &remote, &push_urls) {
        return Err(fetch::unavailable(
            "not-allowed",
            Some(&remote),
            &format!("cd {folder} && devtab push-allow {}", shell_word(&remote)),
        ));
    }
    let fetch_urls =
        fetch::fetch_urls(&git, &remote).map_err(|e| git_error(call, &e, "read the remote"))?;
    if !fetch::covered(&fetch_urls, &push_urls) {
        return Err(fetch::unavailable(
            "address",
            Some(&remote),
            &fetch::terminal_command(&folder, &remote),
        ));
    }
    if call.cancelled() {
        return Err(ErrorBody::new(
            ErrorCode::Cancelled,
            "the fetch was cancelled before it started",
        ));
    }
    let before = crate::upstream::read(&project.root).unwrap_or_default();
    let kept = git.git_dir().ok().and_then(|d| FetchHead::keep(&d));
    let limits = &sup.limits;
    let keep = usize::try_from(limits.max_hook_output_bytes.max(1 << 20)).unwrap_or(1 << 20);
    sup.fetch_starts(&project.id);
    let out = git
        .fetch_run(
            &fetch::args(&remote),
            Duration::from_millis(limits.fetch_timeout_ms),
            Some(&call.cancel),
            keep,
        )
        .map_err(|e| git_error(call, &e, "fetch"))?;
    if !out.ok() {
        if let Some(kept) = &kept {
            kept.put_back();
        }
        call.journal_detail(json!({"remote": redact(&remote), "outcome": "failed"}));
        return Err(fetch::failure(
            &out,
            &fetch::terminal_command(&folder, &remote),
            limits.max_hook_output_bytes,
            &redact::Home::new(&sup.layout.home),
        ));
    }
    let after = crate::upstream::read(&project.root).unwrap_or_default();
    let received = if after.upstream == before.upstream {
        after.behind.saturating_sub(before.behind)
    } else {
        after.behind
    };
    call.journal_detail(json!({
        "remote": redact(&remote),
        "behind": after.behind,
        "received": received,
    }));
    tell_changed(call, project);
    to_value(&Fetched {
        remote,
        upstream: after.upstream,
        ahead: after.ahead,
        behind: after.behind,
        received,
        last_fetch_ms: crate::upstream::last_fetch_ms(&project.root),
    })
}

fn pull_error(call: &Call, e: PullError) -> ErrorBody {
    match e {
        PullError::Api(e) => e,
        PullError::Git(e) => git_error(call, &e, "pull"),
    }
}

/// `git.pull`.
pub fn pull(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let _p: ProjectParams = params(raw)?;
    let sup = &call.sup;
    sup.writes.take()?;
    let project = call.project()?;
    let _turn = sup.git_turn(&project.id)?;
    let _one = lock(&sup.write_lock);
    let (git, _) = sup.git_for(project)?;
    let tree = pull::Tree::open(&git).map_err(|e| git_error(call, &e, "read the repository"))?;
    let git_dir = tree
        .git
        .git_dir()
        .map_err(|e| git_error(call, &e, "read the repository"))?;
    let folder = folder(call, project);
    let secrets = sup.secret_names();
    let plan = match pull::plan(
        &tree,
        &git_dir,
        &folder,
        sup.limits.max_git_paths,
        &|name| secrets.is_secret(name),
    )
    .map_err(|e| pull_error(call, e))?
    {
        Ok(plan) => plan,
        Err(done) => {
            call.journal_detail(json!({"commits": 0, "files": 0}));
            return to_value(&Pulled {
                branch: done.branch,
                upstream: done.upstream,
                pulled: 0,
                files: 0,
                head_sha: done.head,
            });
        }
    };
    admit(call, project)?;
    let now = sup.clock.now_ms();
    for repo_path in &plan.paths {
        // A file outside the project, or a path the API could not name, has no "before" copy (git still writes it).
        let Some(path) = tree.project_path(repo_path) else {
            continue;
        };
        let path = path.as_str();
        if paths::parse(path, &sup.limits).is_err() {
            continue;
        }
        let full = project.root.join(path);
        match std::fs::symlink_metadata(&full) {
            Ok(meta) if meta.file_type().is_file() => {
                let abs = devtab_server_client::AbsPath::new(full).ok_or_else(paths::not_found)?;
                record_file(call, project, path, &abs, "Before pull", now)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                sup.snapshots
                    .record(
                        &project.id,
                        path,
                        "Before pull",
                        call.rule.name,
                        &Before::Nothing,
                        now,
                    )
                    .map_err(|_| store_failed(call))?;
            }
            _ => {}
        }
    }
    pull::forward(&tree, &plan, &folder).map_err(|e| pull_error(call, e))?;
    let head = tree
        .git
        .head()
        .ok()
        .flatten()
        .unwrap_or_else(|| plan.new.clone());
    let files = u32::try_from(plan.paths.len()).unwrap_or(u32::MAX);
    call.journal_detail(json!({"commits": plan.pulled, "files": files}));
    tell_changed(call, project);
    to_value(&Pulled {
        branch: plan.branch,
        upstream: plan.upstream,
        pulled: plan.pulled,
        files,
        head_sha: head,
    })
}
