//! Undoing the last commit (§6.6): the last commit of the current branch, whoever made it,
//! when it is HEAD as the page saw it (`moved` otherwise), has one parent (`merge`, `root`), the branch is not
//! detached (`detached`) and no remote branch contains it (`pushed`: undoing it would need a force push, which this
//! version does not do). Then `reset --soft HEAD~1`, and the index entries of the commit's paths go back to the new
//! HEAD (`reset -q HEAD -- <paths>`): its changes are uncommitted again, on disk as they were; what the person keeps
//! staged for other paths stays. Its message goes back to the page. Every call is guarded (S12): nothing a
//! repository's configuration names runs, a signature is never verified (`--format` without `%G`).

use super::{Git, GitError, records};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{HeadUndoReason, ProjectClass};
use devtab_companion_api::schema::Scope;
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

/// Why [`check`] refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// HEAD is not the commit the page showed.
    Moved,
    /// HEAD cannot be undone here.
    Blocked(HeadUndoReason),
    /// git could not answer.
    Failed(GitError),
}

/// The rule of undoing (§6.6), the one place it is written: `git.undoCommit` applies it before it changes
/// anything, and `git.status.headUndoable` reports it. HEAD exists (`root`), is `expected` when given (`moved`),
/// is on a branch (`detached`), has one parent (`root`, `merge`) and no remote branch contains it (`pushed`).
/// Returns HEAD. Only guarded runs of git, none of which changes anything.
pub fn check(git: &Git, expected: Option<&str>) -> Result<String, Refused> {
    let head = git
        .head()
        .map_err(Refused::Failed)?
        .ok_or(Refused::Blocked(HeadUndoReason::Root))?;
    if expected.is_some_and(|e| e != head) {
        return Err(Refused::Moved);
    }
    let branch = git
        .guarded_output(&["symbolic-ref", "-q", "HEAD"], None, None)
        .map_err(Refused::Failed)?;
    if !branch.ok() {
        return Err(Refused::Blocked(HeadUndoReason::Detached));
    }
    let parents = text(
        &git.guarded(&["rev-list", "--parents", "-n", "1", &head], None, None)
            .map_err(Refused::Failed)?,
    );
    match parents.split_whitespace().count() {
        1 => return Err(Refused::Blocked(HeadUndoReason::Root)),
        2 => {}
        _ => return Err(Refused::Blocked(HeadUndoReason::Merge)),
    }
    let remote = git
        .guarded(
            &["branch", "-r", "--contains", &head, "--format=%(refname)"],
            None,
            None,
        )
        .map_err(Refused::Failed)?;
    if !text(&remote).is_empty() {
        return Err(Refused::Blocked(HeadUndoReason::Pushed));
    }
    Ok(head)
}

/// `git.status.headUndoable` and `headUndoReason`: whether `git.undoCommit` of HEAD would pass its checks now —
/// the dispatcher's class check (the `scope` of its allowlist row against `class`), then [`check`]. `git` gives
/// the companion's git, `None` when it could not be started (`git.undoCommit` answers `internal` then); it is not
/// asked at all in a project whose class refuses the method, so a view project runs no git of the companion's.
/// `None` when HEAD can be undone.
pub fn head_undoable(
    scope: Scope,
    class: ProjectClass,
    git: impl FnOnce() -> Option<Git>,
) -> Option<HeadUndoReason> {
    if !crate::policy::classes::method_allowed(scope, class) {
        return Some(HeadUndoReason::NotMine);
    }
    let Some(git) = git() else {
        return Some(HeadUndoReason::Unknown);
    };
    match check(&git, None) {
        Ok(_) => None,
        Err(Refused::Blocked(reason)) => Some(reason),
        Err(Refused::Moved | Refused::Failed(_)) => Some(HeadUndoReason::Unknown),
    }
}

/// Checks and undoes the last commit, which the page knows as `expected`.
pub fn undo(git: &Git, expected: &str) -> Result<Undone, ErrorBody> {
    let head = check(git, Some(expected)).map_err(|r| match r {
        Refused::Moved => unavailable("moved"),
        Refused::Blocked(reason) => unavailable(reason.as_str()),
        Refused::Failed(e) => git_failed(e),
    })?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_class_is_checked_before_any_git_and_a_git_that_cannot_start_is_unknown() {
        let undo = crate::policy::allowlist::rule("git.undoCommit").unwrap();
        assert_eq!(
            head_undoable(undo.scope, ProjectClass::View, || -> Option<Git> {
                panic!("a view project runs no git of the companion's")
            }),
            Some(HeadUndoReason::NotMine)
        );
        assert_eq!(
            head_undoable(undo.scope, ProjectClass::Mine, || None),
            Some(HeadUndoReason::Unknown)
        );
    }

    #[test]
    fn the_reasons_of_the_status_are_the_reasons_of_the_error() {
        for reason in [
            HeadUndoReason::Detached,
            HeadUndoReason::Root,
            HeadUndoReason::Merge,
            HeadUndoReason::Pushed,
        ] {
            let e = unavailable(reason.as_str());
            assert_eq!(e.code, ErrorCode::UndoUnavailable);
            assert_eq!(e.data.unwrap()["reason"], reason.as_str());
            assert_eq!(
                serde_json::to_value(reason).unwrap(),
                json!(reason.as_str())
            );
            assert!(
                ErrorCode::UndoUnavailable
                    .description()
                    .contains(&format!("`{}`", reason.as_str())),
                "{reason:?}"
            );
        }
        for reason in [HeadUndoReason::NotMine, HeadUndoReason::Unknown] {
            assert_eq!(
                serde_json::to_value(reason).unwrap(),
                json!(reason.as_str())
            );
        }
    }
}
