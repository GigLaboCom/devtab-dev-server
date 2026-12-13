//! Branches (D73): `git.checkout`, `git.createBranch`, `git.renameBranch`, `git.deleteBranch` — only in a writable
//! project (the dispatcher answers `not-mine` first, and `paused` while writing is paused), with the companion's
//! guarded git (`git::branch`): no hook, no filter, nothing to a remote.
//!
//! Each, in this order: the parameters (every name by git's rules for a branch's name, `invalid-params` naming the
//! field); the write rate; the project's single git turn and the one write at a time; no merge, rebase, cherry-pick
//! or revert in progress (but making a branch without checking it out); the branches as they are (`for-each-ref`)
//! and what the call needs of them (`branch-unavailable` with its reason); for a switch, its plan
//! (`git::branch::plan_switch`, which refuses to write or delete a file with anything uncommitted) and room on
//! disk; then git. No "before" copies: every file a switch writes or deletes is a committed version git keeps.
//! With `mode` (D78, the person's choice after `local-changes`), the files in the way get copies, one group of the
//! local history, and go into a stash of their own that is put back (`smart`) or dropped (`force`).
//!
//! After a change, `project.changed` with no data goes to the connections subscribed to the project. The journal
//! gets whether a branch was made and how many files changed, or how many commits a deleted branch had that the
//! current one did not — never a branch's name or a path. A switch that happened (`git.checkout`, `git.createBranch`
//! with `checkout`) leaves a mark of the companion's own in the project's history (`history::mark_operation`).

use super::files_write::{admit, record_file_in, store_failed};
use super::git_remote::{folder, git_error, tell_changed};
use super::history::{SystemMark, mark_operation};
use super::{Call, invalid_field, params, to_value};
use crate::git::branch::{self, BranchError, Popped, Repo, terminal};
use crate::git::{Git, operation_in_progress};
use crate::policy::paths;
use crate::snapshots::store::Before;
use crate::state::{ProjectCtx, lock};
use devtab_companion_api::command::InFolder;
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::methods::{
    BranchCreated, BranchDeleted, BranchRenamed, CheckedOut, CheckoutChanges, CheckoutMode,
    CheckoutParams, CreateBranchParams, DeleteBranchParams, RenameBranchParams,
};
use devtab_server_client::commands::Rev;
use serde_json::{Value, json};

/// The label of the copies of the files a switch moves out of its way (`mode`, D78).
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

fn refuse_operation(repo: &Repo, command: Option<&str>) -> Result<(), ErrorBody> {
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

/// A switch from `old` to `new`: its plan, then `args`. The number of files it changed.
///
/// No "before" copies of what it writes: the plan refuses a switch that would write or delete a file with anything
/// uncommitted (`local-changes`: changed, staged, new, ignored or deleted), so every such file is HEAD's version on
/// disk and in the index — git keeps it in the commit the switch leaves, and a copy would add nothing (a switch of
/// thousands of files took tens of seconds copying them). git checks the working tree once more as it writes.
///
/// With a `mode` (D78), files in the way are moved aside instead of refused ([`aside`]).
fn switch(
    call: &Call,
    project: &ProjectCtx,
    repo: &Repo,
    to: Target<'_>,
    mode: Option<CheckoutMode>,
) -> Result<(u32, Option<CheckoutChanges>), ErrorBody> {
    let sup = &call.sup;
    let plan = branch::plan_switch(
        repo,
        to.old,
        to.new,
        sup.limits.max_git_paths,
        mode.is_some(),
        to.command,
    )
    .map_err(|e| branch_error(call, e))?;
    if !plan.paths.is_empty() {
        admit(call, project)?;
    }
    let files = u32::try_from(plan.paths.len()).unwrap_or(u32::MAX);
    match mode {
        Some(mode) if !plan.in_the_way.is_empty() => {
            let changes = aside(call, project, repo, &to, mode, &plan.in_the_way)?;
            Ok((files, Some(changes)))
        }
        _ => {
            branch::run(repo, to.args, to.command).map_err(|e| branch_error(call, e))?;
            Ok((files, None))
        }
    }
}

/// Where a switch goes.
#[derive(Clone, Copy)]
struct Target<'a> {
    /// HEAD's commit now; `None` on a branch without commits.
    old: Option<&'a str>,
    /// The commit it goes to.
    new: &'a str,
    /// The arguments of git's switch.
    args: &'a [String],
    /// The switch for a terminal; `None` when it cannot be written for this system's shells.
    command: Option<&'a str>,
    /// The commands for a terminal in the project's folder.
    folder: &'a InFolder,
    /// The names of the history's group: the branch left (or HEAD's short commit) and the one checked out.
    from_name: &'a str,
    to_name: &'a str,
}

/// Smart or Force Checkout (D78): copies of the project's files in the way (one group of the local history), a
/// stash of exactly the files in the way, the switch, then the stash put back (`smart`) or dropped (`force`; kept
/// when a copy could not keep a file's content). A switch git refuses after the stash puts the stash back.
fn aside(
    call: &Call,
    project: &ProjectCtx,
    repo: &Repo,
    to: &Target<'_>,
    mode: CheckoutMode,
    in_the_way: &[String],
) -> Result<CheckoutChanges, ErrorBody> {
    let group = format!("Before switching {} \u{2192} {}", to.from_name, to.to_name);
    let (now, all_kept) = keep_before(call, project, repo, in_the_way, &group)?;
    let (paths, outside) = repo.tree.split(in_the_way);
    let message = format!("DevTab.Dev: {group}");
    let stash = branch::stash_push(repo, in_the_way, &message)
        .map_err(|e| git_error(call, &e, "stash the changes in the way"))?;
    if let Err(e) = branch::run(repo, to.args, to.command) {
        if let Some(sha) = &stash {
            let _ = branch::stash_pop(repo, sha);
        }
        return Err(branch_error(call, e));
    }
    let mut changes = CheckoutChanges {
        mode,
        paths,
        outside,
        group: now.map(|_| group.clone()),
        group_time_ms: now,
        restored: false,
        stash: None,
        conflicts: Vec::new(),
        conflicts_outside: 0,
        command: None,
    };
    let Some(sha) = stash else {
        changes.restored = mode == CheckoutMode::Smart;
        return Ok(changes);
    };
    match mode {
        CheckoutMode::Smart => match branch::stash_pop(repo, &sha)
            .map_err(|e| git_error(call, &e, "put the changes back"))?
        {
            Popped::Back => changes.restored = true,
            Popped::Kept { conflicts } => {
                let (inside, outside) = repo.tree.split(&conflicts);
                changes.conflicts = inside;
                changes.conflicts_outside = outside;
                changes.stash = Some(sha);
                changes.command = terminal::status(to.folder);
            }
        },
        CheckoutMode::Force => {
            let dropped = all_kept
                && outside == 0
                && branch::stash_drop(repo, &sha)
                    .map_err(|e| git_error(call, &e, "drop the changes"))?;
            if !dropped {
                changes.stash = Some(sha);
            }
        }
    }
    Ok(changes)
}

/// A "before" copy, as a point of `group`, of every file of the project among `in_the_way` (paths of the
/// repository): its bytes, or "nothing was there" for a file deleted on disk. A secret by its name gets no copy
/// (the local history never holds one), so `force` keeps the stash for it. The time of the points — the group's own
/// (`Store::begin_group`); `None` when none of the files is the project's — and whether every copy kept its file's
/// content.
fn keep_before(
    call: &Call,
    project: &ProjectCtx,
    repo: &Repo,
    in_the_way: &[String],
    group: &str,
) -> Result<(Option<u64>, bool), ErrorBody> {
    let sup = &call.sup;
    let now = sup.snapshots.begin_group(&project.id, sup.clock.now_ms());
    let secrets = sup.secret_names();
    let mut any = false;
    let mut all_kept = true;
    for path in in_the_way {
        if secrets.is_secret(path.rsplit('/').next().unwrap_or(path)) {
            all_kept = false;
            continue;
        }
        // Files outside the project, and paths the API could not name, have no copy (they are counted).
        let Some(rel) = repo.tree.project_path(path) else {
            continue;
        };
        let rel = rel.as_str();
        if paths::parse(rel, &sup.limits).is_err() {
            all_kept = false;
            continue;
        }
        let full = project.root.join(rel);
        match std::fs::symlink_metadata(&full) {
            Ok(meta) if meta.file_type().is_file() => {
                let abs = devtab_server_client::AbsPath::new(full).ok_or_else(paths::not_found)?;
                any = true;
                all_kept &= record_file_in(call, project, rel, &abs, BEFORE, now, Some(group))?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                any = true;
                sup.snapshots
                    .record_in(
                        &project.id,
                        rel,
                        BEFORE,
                        call.rule.name,
                        &Before::Nothing,
                        now,
                        Some(group),
                    )
                    .map_err(|_| store_failed(call))?;
            }
            _ => all_kept = false,
        }
    }
    Ok((any.then_some(now), all_kept))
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
            return Err(branch::unavailable("not-found", fallback.as_deref(), None));
        }
        let remotes =
            branch::remotes(&repo.tree.git).map_err(|e| git_error(call, &e, "read the remotes"))?;
        let Some((_, on_remote)) = branch::remote_of(&remotes, &p.branch) else {
            return Err(branch::unavailable("not-found", fallback.as_deref(), None));
        };
        let name = p.name.clone().unwrap_or_else(|| on_remote.to_owned());
        check_name("name", &name)?;
        match refs.locals.get(&name) {
            Some(l) if l.upstream.as_deref() == Some(p.branch.as_str()) => {
                let command = terminal::switch(&folder, &name);
                (name, false, command)
            }
            Some(_) => {
                return Err(branch::unavailable(
                    "exists",
                    command(&name).as_deref(),
                    None,
                ));
            }
            None => {
                let command = command(&name);
                (name, true, command)
            }
        }
    } else {
        let command = terminal::switch(&folder, &p.branch);
        if !refs.locals.contains_key(&p.branch) {
            return Err(branch::unavailable("not-found", command.as_deref(), None));
        }
        (p.branch.clone(), false, command)
    };
    let old = head(call, &repo)?;
    let tracking = |files: u32, head_sha: String, changes: Option<CheckoutChanges>| {
        let t = crate::upstream::read(&repo.tree.git.root).unwrap_or_default();
        to_value(&CheckedOut {
            branch: local.clone(),
            created: from_remote,
            upstream: t.upstream,
            ahead: t.ahead,
            behind: t.behind,
            files,
            head_sha,
            changes,
        })
    };
    if !from_remote && refs.current.as_deref() == Some(local.as_str()) {
        call.journal_detail(json!({"created": false, "files": 0}));
        return tracking(0, old.unwrap_or_default(), None);
    }
    refuse_operation(&repo, command.as_deref())?;
    let (new, args) = if from_remote {
        git_accepts(call, &repo, "name", &local)?;
        (
            refs.remotes[&p.branch].clone(),
            branch::track_args(&local, &p.branch),
        )
    } else {
        let l = &refs.locals[&local];
        if l.elsewhere {
            return Err(branch::unavailable("worktree", command.as_deref(), None));
        }
        (l.sha.clone(), branch::switch_args(&local))
    };
    let from_name = left(&refs, old.as_deref());
    let to = Target {
        old: old.as_deref(),
        new: &new,
        args: &args,
        command: command.as_deref(),
        folder: &folder,
        from_name: &from_name,
        to_name: &local,
    };
    let (files, changes) = switch(call, project, &repo, to, p.mode)?;
    let head_sha = head(call, &repo)?.unwrap_or(new);
    let mut detail = json!({"created": from_remote, "files": files});
    if let Some(c) = &changes {
        detail["mode"] = json!(c.mode);
        detail["inTheWay"] = json!(c.paths.len() as u64 + u64::from(c.outside));
        detail["restored"] = json!(c.restored);
        detail["stashKept"] = json!(c.stash.is_some());
    }
    call.journal_detail(detail);
    tell_changed(call, project);
    mark_operation(
        call,
        project,
        &SystemMark::checkout(Some(head_sha.clone()), &from_name, &local),
    );
    tracking(files, head_sha, changes)
}

/// What a switch leaves, for the history: the current branch, or HEAD's short commit when it is detached (`HEAD` on
/// a branch without commits).
fn left(refs: &branch::Refs, old: Option<&str>) -> String {
    refs.current
        .clone()
        .unwrap_or_else(|| old.map_or_else(|| "HEAD".to_owned(), |o| o.chars().take(7).collect()))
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
        refuse_operation(&repo, command.as_deref())?;
    }
    let refs = refs(call, &repo)?;
    if refs.locals.contains_key(&p.name) {
        return Err(branch::unavailable("exists", command.as_deref(), None));
    }
    if refs.clash(&p.name, None) {
        return Err(branch::unavailable("clash", command.as_deref(), None));
    }
    if refs.remotes.contains_key(&p.name) {
        return Err(branch::unavailable("remote-name", command.as_deref(), None));
    }
    let Some(sha) = branch::commit_of(&repo.tree.git, &from)
        .map_err(|e| git_error(call, &e, "read the commit"))?
    else {
        return Err(branch::unavailable("not-found", command.as_deref(), None));
    };
    git_accepts(call, &repo, "name", &p.name)?;
    let mut left_name = None;
    let files = if p.checkout {
        let old = head(call, &repo)?;
        let args = branch::create_switch_args(&p.name, &sha);
        let to = Target {
            old: old.as_deref(),
            new: &sha,
            args: &args,
            command: command.as_deref(),
            folder: &folder,
            from_name: "HEAD",
            to_name: &p.name,
        };
        let files = switch(call, project, &repo, to, None)?.0;
        left_name = Some(left(&refs, old.as_deref()));
        files
    } else {
        branch::run(
            &repo,
            &branch::create_args(&p.name, &sha),
            command.as_deref(),
        )
        .map_err(|e| branch_error(call, e))?;
        0
    };
    let head_sha = head(call, &repo)?.unwrap_or_default();
    call.journal_detail(json!({"checkedOut": p.checkout, "files": files}));
    tell_changed(call, project);
    if let Some(from) = &left_name {
        mark_operation(
            call,
            project,
            &SystemMark::checkout(Some(head_sha.clone()), from, &p.name),
        );
    }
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
    refuse_operation(&repo, command.as_deref())?;
    let refs = refs(call, &repo)?;
    let Some(old) = refs.locals.get(&p.from) else {
        return Err(branch::unavailable("not-found", command.as_deref(), None));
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
        return Err(branch::unavailable("exists", command.as_deref(), None));
    }
    if refs.clash(&p.to, Some(&p.from)) {
        return Err(branch::unavailable("clash", command.as_deref(), None));
    }
    if refs.remotes.contains_key(&p.to) {
        return Err(branch::unavailable("remote-name", command.as_deref(), None));
    }
    if old.elsewhere {
        return Err(branch::unavailable("worktree", command.as_deref(), None));
    }
    git_accepts(call, &repo, "to", &p.to)?;
    branch::run(
        &repo,
        &branch::rename_args(&p.from, &p.to),
        command.as_deref(),
    )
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
    refuse_operation(&repo, command.as_deref())?;
    let refs = refs(call, &repo)?;
    let Some(gone) = refs.locals.get(&p.name) else {
        return Err(branch::unavailable("not-found", command.as_deref(), None));
    };
    if refs.current.as_deref() == Some(p.name.as_str()) {
        return Err(branch::unavailable("current", command.as_deref(), None));
    }
    if gone.elsewhere {
        return Err(branch::unavailable("worktree", command.as_deref(), None));
    }
    let head = head(call, &repo)?;
    let unmerged = branch::unmerged(&repo.tree.git, &p.name, head.as_deref())
        .map_err(|e| git_error(call, &e, "count the branch's commits"))?;
    if unmerged > 0 && !p.unmerged {
        return Err(branch::unavailable(
            "not-merged",
            terminal::delete(&folder, &p.name, true).as_deref(),
            Some(json!({"commits": unmerged})),
        ));
    }
    branch::run(&repo, &branch::delete_args(&p.name), command.as_deref())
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
