//! Undoing the last commit (§6.6): the last commit of the current branch, whoever made it,
//! when it is HEAD as the page saw it (`moved` otherwise), has one parent (`merge`, `root`), the branch is not
//! detached (`detached`) and no remote branch contains it (`pushed`: undoing it would need a force push, which this
//! version does not do). Then `reset --soft HEAD~1`, and the index entries of the commit's paths go back to the new
//! HEAD (`reset -q HEAD -- <paths>`): its changes are uncommitted again, on disk as they were; what the person keeps
//! staged for other paths stays. Its message goes back to the page. Every call is guarded (S12): nothing a
//! repository's configuration names runs, a signature is never verified (`--format` without `%G`).

use super::{Git, GitError, records};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use serde_json::json;

/// What was undone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undone {
    pub message: String,
    pub paths: Vec<String>,
}

/// Why it cannot be undone (`undo-unavailable.data.reason`).
pub fn unavailable(reason: &str) -> ErrorBody {
    let message = match reason {
        "moved" => "HEAD is not the commit the page showed; reload and try again",
        "pushed" => {
            "the commit is on a remote branch already; undoing it would need a force push. In a terminal: \
             git reset --soft HEAD~1 (then push with care)"
        }
        "merge" => "the last commit is a merge; undo it in a terminal",
        "root" => "the last commit is the repository's first; undo it in a terminal",
        "detached" => "HEAD is detached: there is no branch whose last commit could be undone",
        _ => "the last commit cannot be undone here",
    };
    ErrorBody::new(ErrorCode::UndoUnavailable, message).with_data(json!({"reason": reason}))
}

fn text(out: &[u8]) -> String {
    String::from_utf8_lossy(out).trim().to_owned()
}

fn git_failed(_e: GitError) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Internal,
        "git could not undo the commit; nothing changed. Try it in a terminal",
    )
}

/// Checks and undoes the last commit, which the page knows as `expected`.
pub fn undo(git: &Git, expected: &str) -> Result<Undone, ErrorBody> {
    let head = git
        .head()
        .map_err(git_failed)?
        .ok_or_else(|| unavailable("root"))?;
    if head != expected {
        return Err(unavailable("moved"));
    }
    let branch = git
        .guarded_output(&["symbolic-ref", "-q", "HEAD"], None, None)
        .map_err(git_failed)?;
    if !branch.ok() {
        return Err(unavailable("detached"));
    }
    let parents = text(
        &git.guarded(&["rev-list", "--parents", "-n", "1", &head], None, None)
            .map_err(git_failed)?,
    );
    match parents.split_whitespace().count() {
        1 => return Err(unavailable("root")),
        2 => {}
        _ => return Err(unavailable("merge")),
    }
    let remote = git
        .guarded(
            &["branch", "-r", "--contains", &head, "--format=%(refname)"],
            None,
            None,
        )
        .map_err(git_failed)?;
    if !text(&remote).is_empty() {
        return Err(unavailable("pushed"));
    }
    let message = String::from_utf8_lossy(
        &git.guarded(
            &["log", "-1", "--no-show-signature", "--format=%B", &head],
            None,
            None,
        )
        .map_err(git_failed)?,
    )
    .trim_end()
    .to_owned();
    let paths: Vec<String> = records(
        &git.guarded(
            &[
                "diff-tree",
                "-r",
                "-z",
                "--name-only",
                "--no-renames",
                "--no-commit-id",
                &head,
            ],
            None,
            None,
        )
        .map_err(git_failed)?,
    )
    .filter_map(|r| std::str::from_utf8(r).ok().map(str::to_owned))
    .collect();
    git.guarded(&["reset", "-q", "--soft", "HEAD~1"], None, None)
        .map_err(git_failed)?;
    git.guarded_paths(&["reset", "-q", "HEAD"], &paths, None)
        .map_err(git_failed)?;
    Ok(Undone { message, paths })
}
