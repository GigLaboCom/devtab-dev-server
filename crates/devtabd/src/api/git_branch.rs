//! Branches (D73): `git.checkout`, `git.createBranch`, `git.renameBranch`, `git.deleteBranch` — only in a writable
//! project (the dispatcher answers `not-mine` first, and `paused` while writing is paused), with the companion's
//! guarded git (`git::branch`): no hook, no filter, nothing to a remote.
//!
//! Each, in this order: the parameters (every name by git's rules for a branch's name, `invalid-params` naming the
//! field); the write rate; the project's single git turn and the one write at a time; no merge, rebase, cherry-pick
//! or revert in progress (but making a branch without checking it out); the branches as they are (`for-each-ref`)
//! and what the call needs of them (`branch-unavailable` with its reason); for a switch, its plan
//! (`git::branch::plan_switch`), room for the "before" copies and a "before" copy ("Before checkout") of every
//! file of the project it writes or deletes; then git.
//!
//! After a change, `project.changed` with no data goes to the connections subscribed to the project. The journal
//! gets whether a branch was made and how many files changed, or how many commits a deleted branch had that the
//! current one did not — never a branch's name or a path.

use super::files_write::{admit, record_file, store_failed};
use super::git_remote::{folder, git_error, tell_changed};
use super::{Call, invalid_field, params, to_value};
use crate::git::branch::{self, BranchError, Repo, terminal};
use crate::git::{Git, operation_in_progress};
use crate::policy::paths;
use crate::snapshots::store::Before;
use crate::state::{ProjectCtx, lock};
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::methods::{
    BranchCreated, BranchDeleted, BranchRenamed, CheckedOut, CheckoutParams, CreateBranchParams,
    DeleteBranchParams, RenameBranchParams,
};
use devtab_server_client::commands::Rev;
use serde_json::{Value, json};

/// The label of the "before" copies of a switch.
const BEFORE: &str = "Before checkout";

/// `invalid-params` naming `field` when `name` is not a branch's name.
fn check_name(field: &str, name: &str) -> Result<(), ErrorBody> {
    match branch::name_problem(name) {
        Some(rule) => Err(invalid_field(field, rule)),
        None => Ok(()),
    }
}

fn branch_error(call: &Call, e: BranchError) -> ErrorBody {
    match e {
        BranchError::Api(e) => e,
        BranchError::Git(e) => git_error(call, &e, "change the branch"),
    }
}

/// The project's git and repository, with the turn and the one write held by the caller.
fn repository(call: &Call, project: &ProjectCtx) -> Result<(Git, Repo), ErrorBody> {
    let (git, _) = call.sup.git_for(project)?;
    let repo = branch::open(&git).map_err(|e| git_error(call, &e, "read the repository"))?;
    Ok((git, repo))
}

fn refuse_operation(repo: &Repo, command: &str) -> Result<(), ErrorBody> {
    if operation_in_progress(&repo.git_dir).is_some() {
        return Err(branch::unavailable("operation", command, None));
    }
    Ok(())
}

fn refs(call: &Call, repo: &Repo) -> Result<branch::Refs, ErrorBody> {
    branch::refs(&repo.tree.git).map_err(|e| git_error(call, &e, "read the branches"))
}

/// Confirms with git that `name` is a branch's name it takes (after [`check_name`]).
fn git_accepts(call: &Call, repo: &Repo, field: &str, name: &str) -> Result<(), ErrorBody> {
    if branch::git_accepts(&repo.tree.git, name)
        .map_err(|e| git_error(call, &e, "check the name"))?
    {
        Ok(())
    } else {
        Err(invalid_field(
            field,
            "git does not take this as a branch's name",
        ))
    }
}

/// HEAD's commit, `None` on a branch without commits.
fn head(call: &Call, repo: &Repo) -> Result<Option<String>, ErrorBody> {
    repo.tree
        .git
        .head()
        .map_err(|e| git_error(call, &e, "read HEAD"))
}

/// A switch from `old` to `new`: its plan, the "before" copies of the project's files it writes or deletes, then
/// `args`. The number of files it changed.
fn switch(
    call: &Call,
    project: &ProjectCtx,
    repo: &Repo,
    old: Option<&str>,
    new: &str,
    args: &[String],
    command: &str,
) -> Result<u32, ErrorBody> {
    let sup = &call.sup;
    let secrets = sup.secret_names();
    let changed = branch::plan_switch(
        repo,
        old,
        new,
        sup.limits.max_git_paths,
        &|name| secrets.is_secret(name),
        command,
    )
    .map_err(|e| branch_error(call, e))?;
    if !changed.is_empty() {
        admit(call, project)?;
        keep_before(call, project, repo, &changed)?;
    }
    branch::run(repo, args, command).map_err(|e| branch_error(call, e))?;
    Ok(u32::try_from(changed.len()).unwrap_or(u32::MAX))
}

/// A "before" copy of every file of the project among `changed` (paths of the repository): its bytes, or "nothing
/// was there" for a file the switch makes.
fn keep_before(
    call: &Call,
    project: &ProjectCtx,
    repo: &Repo,
    changed: &[String],
) -> Result<(), ErrorBody> {
    let sup = &call.sup;
    let now = sup.clock.now_ms();
    for path in changed {
        // Files outside the project, and paths the API could not name, have no "before" copy (git still writes them).
        let Some(rel) = repo.tree.project_path(path) else {
            continue;
        };
        let rel = rel.as_str();
        if paths::parse(rel, &sup.limits).is_err() {
            continue;
        }
        let full = project.root.join(rel);
        match std::fs::symlink_metadata(&full) {
            Ok(meta) if meta.file_type().is_file() => {
                let abs = devtab_server_client::AbsPath::new(full).ok_or_else(paths::not_found)?;
                record_file(call, project, rel, &abs, BEFORE, now)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                sup.snapshots
                    .record(
                        &project.id,
                        rel,
                        BEFORE,
                        call.rule.name,
                        &Before::Nothing,
                        now,
                    )
                    .map_err(|_| store_failed(call))?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// `git.checkout`.
// One straight sequence of checks, then the switch.
#[allow(clippy::too_many_lines)]
pub fn checkout(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: CheckoutParams = params(raw)?;
    check_name("branch", &p.branch)?;
    match (&p.name, p.remote) {
        (Some(_), false) => {
            return Err(invalid_field(
                "name",
                "a local branch's name is given only with `remote`",
            ));
        }
        (Some(name), true) => check_name("name", name)?,
        (None, _) => {}
    }
    let sup = &call.sup;
    sup.writes.take()?;
    let project = call.project()?;
    let _turn = sup.git_turn(&project.id)?;
    let _one = lock(&sup.write_lock);
    let (_, repo) = repository(call, project)?;
    let folder = folder(call, project);
    let refs = refs(call, &repo)?;
    // The local branch to check out, and the remote branch to make it from when it is not there.
    let (local, from_remote, command) = if p.remote {
        let command = |name: &str| terminal::track(&folder, name, &p.branch);
        let fallback = command(p.name.as_deref().unwrap_or(&p.branch));
        if !refs.remotes.contains_key(&p.branch) {
            return Err(branch::unavailable("not-found", &fallback, None));
        }
        let remotes =
            branch::remotes(&repo.tree.git).map_err(|e| git_error(call, &e, "read the remotes"))?;
        let Some((_, on_remote)) = branch::remote_of(&remotes, &p.branch) else {
            return Err(branch::unavailable("not-found", &fallback, None));
        };
        let name = p.name.clone().unwrap_or_else(|| on_remote.to_owned());
        check_name("name", &name)?;
        match refs.locals.get(&name) {
            Some(l) if l.upstream.as_deref() == Some(p.branch.as_str()) => {
                let command = terminal::switch(&folder, &name);
                (name, false, command)
            }
            Some(_) => return Err(branch::unavailable("exists", &command(&name), None)),
            None => {
                let command = command(&name);
                (name, true, command)
            }
        }
    } else {
        let command = terminal::switch(&folder, &p.branch);
        if !refs.locals.contains_key(&p.branch) {
            return Err(branch::unavailable("not-found", &command, None));
        }
        (p.branch.clone(), false, command)
    };
    let old = head(call, &repo)?;
    let tracking = |files: u32, head_sha: String| {
        let t = crate::upstream::read(&repo.tree.git.root).unwrap_or_default();
        to_value(&CheckedOut {
            branch: local.clone(),
            created: from_remote,
            upstream: t.upstream,
            ahead: t.ahead,
            behind: t.behind,
            files,
            head_sha,
        })
    };
    if !from_remote && refs.current.as_deref() == Some(local.as_str()) {
        call.journal_detail(json!({"created": false, "files": 0}));
        return tracking(0, old.unwrap_or_default());
    }
    refuse_operation(&repo, &command)?;
    let (new, args) = if from_remote {
        git_accepts(call, &repo, "name", &local)?;
        (
            refs.remotes[&p.branch].clone(),
            branch::track_args(&local, &p.branch),
        )
    } else {
        let l = &refs.locals[&local];
        if l.elsewhere {
            return Err(branch::unavailable("worktree", &command, None));
        }
        (l.sha.clone(), branch::switch_args(&local))
    };
    let files = switch(call, project, &repo, old.as_deref(), &new, &args, &command)?;
    let head_sha = head(call, &repo)?.unwrap_or(new);
    call.journal_detail(json!({"created": from_remote, "files": files}));
    tell_changed(call, project);
    tracking(files, head_sha)
}

/// `git.createBranch`.
pub fn create_branch(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: CreateBranchParams = params(raw)?;
    check_name("name", &p.name)?;
    let from = p.from.clone().unwrap_or_else(|| "HEAD".to_owned());
    if from != "HEAD" && Rev::commit(&from).is_none() {
        return Err(invalid_field(
            "from",
            "a revision is HEAD or 7 to 64 hexadecimal characters (a branch by its commit from git.refs)",
        ));
    }
    let sup = &call.sup;
    sup.writes.take()?;
    let project = call.project()?;
    let _turn = sup.git_turn(&project.id)?;
    let _one = lock(&sup.write_lock);
    let (_, repo) = repository(call, project)?;
    let folder = folder(call, project);
    let command = terminal::create(&folder, &p.name, &from, p.checkout);
    if p.checkout {
        refuse_operation(&repo, &command)?;
    }
    let refs = refs(call, &repo)?;
    if refs.locals.contains_key(&p.name) {
        return Err(branch::unavailable("exists", &command, None));
    }
    if refs.clash(&p.name, None) {
        return Err(branch::unavailable("clash", &command, None));
    }
    if refs.remotes.contains_key(&p.name) {
        return Err(branch::unavailable("remote-name", &command, None));
    }
    let Some(sha) = branch::commit_of(&repo.tree.git, &from)
        .map_err(|e| git_error(call, &e, "read the commit"))?
    else {
        return Err(branch::unavailable("not-found", &command, None));
    };
    git_accepts(call, &repo, "name", &p.name)?;
    let files = if p.checkout {
        let old = head(call, &repo)?;
        let args = branch::create_switch_args(&p.name, &sha);
        switch(call, project, &repo, old.as_deref(), &sha, &args, &command)?
    } else {
        branch::run(&repo, &branch::create_args(&p.name, &sha), &command)
            .map_err(|e| branch_error(call, e))?;
        0
    };
    let head_sha = head(call, &repo)?.unwrap_or_default();
    call.journal_detail(json!({"checkedOut": p.checkout, "files": files}));
    tell_changed(call, project);
    to_value(&BranchCreated {
        branch: p.name,
        sha,
        checked_out: p.checkout,
        files,
        head_sha,
    })
}

/// `git.renameBranch`.
pub fn rename_branch(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: RenameBranchParams = params(raw)?;
    check_name("from", &p.from)?;
    check_name("to", &p.to)?;
    let sup = &call.sup;
    sup.writes.take()?;
    let project = call.project()?;
    let _turn = sup.git_turn(&project.id)?;
    let _one = lock(&sup.write_lock);
    let (_, repo) = repository(call, project)?;
    let folder = folder(call, project);
    let command = terminal::rename(&folder, &p.from, &p.to);
    refuse_operation(&repo, &command)?;
    let refs = refs(call, &repo)?;
    let Some(old) = refs.locals.get(&p.from) else {
        return Err(branch::unavailable("not-found", &command, None));
    };
    let current = refs.current.as_deref() == Some(p.from.as_str());
    if p.to == p.from {
        call.journal_detail(json!({}));
        return to_value(&BranchRenamed {
            branch: p.to,
            upstream: old.upstream.clone(),
            current,
        });
    }
    if refs.locals.contains_key(&p.to) {
        return Err(branch::unavailable("exists", &command, None));
    }
    if refs.clash(&p.to, Some(&p.from)) {
        return Err(branch::unavailable("clash", &command, None));
    }
    if refs.remotes.contains_key(&p.to) {
        return Err(branch::unavailable("remote-name", &command, None));
    }
    if old.elsewhere {
        return Err(branch::unavailable("worktree", &command, None));
    }
    git_accepts(call, &repo, "to", &p.to)?;
    branch::run(&repo, &branch::rename_args(&p.from, &p.to), &command)
        .map_err(|e| branch_error(call, e))?;
    call.journal_detail(json!({}));
    tell_changed(call, project);
    to_value(&BranchRenamed {
        branch: p.to,
        upstream: old.upstream.clone(),
        current,
    })
}

/// `git.deleteBranch`.
pub fn delete_branch(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: DeleteBranchParams = params(raw)?;
    check_name("name", &p.name)?;
    let sup = &call.sup;
    sup.writes.take()?;
    let project = call.project()?;
    let _turn = sup.git_turn(&project.id)?;
    let _one = lock(&sup.write_lock);
    let (_, repo) = repository(call, project)?;
    let folder = folder(call, project);
    let command = terminal::delete(&folder, &p.name, p.unmerged);
    refuse_operation(&repo, &command)?;
    let refs = refs(call, &repo)?;
    let Some(gone) = refs.locals.get(&p.name) else {
        return Err(branch::unavailable("not-found", &command, None));
    };
    if refs.current.as_deref() == Some(p.name.as_str()) {
        return Err(branch::unavailable("current", &command, None));
    }
    if gone.elsewhere {
        return Err(branch::unavailable("worktree", &command, None));
    }
    let head = head(call, &repo)?;
    let unmerged = branch::unmerged(&repo.tree.git, &p.name, head.as_deref())
        .map_err(|e| git_error(call, &e, "count the branch's commits"))?;
    if unmerged > 0 && !p.unmerged {
        return Err(branch::unavailable(
            "not-merged",
            &terminal::delete(&folder, &p.name, true),
            Some(json!({"commits": unmerged})),
        ));
    }
    branch::run(&repo, &branch::delete_args(&p.name), &command)
        .map_err(|e| branch_error(call, e))?;
    call.journal_detail(json!({"unmerged": unmerged}));
    tell_changed(call, project);
    to_value(&BranchDeleted {
        branch: p.name,
        sha: gone.sha.clone(),
        upstream: gone.upstream.clone(),
        unmerged,
    })
}
