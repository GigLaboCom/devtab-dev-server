//! The commit of what the page checked (§6.1): whole files and chosen hunks, counted from HEAD, gathered in a
//! temporary index of the supervisor's own; the person's real index takes no part and keeps everything but what the
//! commit itself changes (`realindex`).
//!
//! 1. `read-tree HEAD` into the temporary index (guarded); whole files `add -A` (full configuration); the patches of
//!    chosen hunks `apply --cached` (guarded); `write-tree` → the tree before the hooks.
//! 2. Nothing different from HEAD → `nothing-selected`; no identity (`git var`, guarded) → `identity-missing` —
//!    both before any hook runs.
//! 3. `commit -q --cleanup=whitespace -F <file>` with the message in a file next to the temporary index (0600)
//!    and stdin from `/dev/null` — a hook that reads its input gets nothing, and cannot take the message — and the
//!    temporary index in `GIT_INDEX_FILE` (the hooks see exactly what is committed), `--no-verify` only when the page unchecked "Run Git hooks"; no
//!    `--amend`, `--author`, `--signoff`. Full configuration, the composed environment, its own process group, the
//!    time limit, the page's cancel, the output streamed.
//! 4. Success: the new commit, the paths a hook changed in it (`hookChangedCommit`: the tree before the hooks
//!    against the commit's), the files on disk a hook changed (`changedAfter`), the real index moved where allowed
//!    (`indexKept` for the rest). Failure: nothing committed, the temporary index removed, a lock file this commit
//!    left after being stopped removed, the error classified (`errors`).

use super::errors::{Failure, SKIPPED_BY_NO_VERIFY, index_locked};
use super::run::{Output, Stopped};
use super::tempindex::TempIndex;
use super::{Git, GitError, records};
use crate::sys::MetadataExt as _;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};

/// What to commit.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// HEAD as checked against the page's `expect.headSha`; `None` on an unborn branch.
    pub head: Option<String>,
    /// Paths added whole (`add -A`: new, changed and deleted files).
    pub whole: Vec<String>,
    /// Paths with the patch of their chosen hunks.
    pub patches: Vec<(String, Vec<u8>)>,
    pub message: String,
    pub run_hooks: bool,
}

/// A commit made.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Committed {
    pub sha: String,
    /// Every path the commit changed.
    pub paths: Vec<String>,
    pub hook_changed_commit: Vec<String>,
    pub changed_after: Vec<String>,
    pub index_kept: Vec<String>,
    /// The hooks that could run (for the journal: whether any was skipped).
    pub hooks: Vec<String>,
}

/// How the run is bounded and where its output goes.
pub struct Run<'a> {
    /// The supervisor's folder for temporary indexes.
    pub temp_dir: &'a Path,
    pub limit: Duration,
    pub cancel: Option<&'a AtomicBool>,
    /// Most bytes of output kept for an error.
    pub output_limit: u64,
    /// When the environment was captured.
    pub captured_ms: Option<u64>,
    /// The home folder, written `~` in an error's output.
    pub home: &'a super::redact::Home,
}

fn internal(why: &str) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Internal,
        format!("{why}; nothing was committed. Try the same commit in a terminal"),
    )
}

fn failed(e: GitError, why: &str) -> ErrorBody {
    match e {
        GitError::Start => ErrorBody::new(
            ErrorCode::Internal,
            "git could not be started; check `devtab env show` and `devtab doctor`",
        ),
        GitError::Failed(out) => match out.stopped {
            Some(Stopped::Cancelled) => super::errors::cancelled(),
            Some(Stopped::TimedOut) => ErrorBody::new(
                ErrorCode::HookTimeout,
                "the commit ran out of time while git added the files; nothing was committed",
            )
            .with_data(json!({"hook": null, "afterMs": out.ms})),
            None => internal(why),
        },
    }
}

/// The files on disk whose status git reports, with what tells a change (size, modification time, inode).
fn disk_state(git: &Git) -> BTreeMap<String, Option<(u64, i64, i64, u64)>> {
    let Ok(out) = git.guarded(
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
        ],
        None,
        None,
    ) else {
        return BTreeMap::new();
    };
    records(&out)
        .filter_map(|r| {
            let text = std::str::from_utf8(r).ok()?;
            let path = text.get(3..)?.to_owned();
            let file = git.root.join(&path);
            let meta = std::fs::symlink_metadata(&file).ok();
            Some((
                path,
                meta.map(|m| {
                    (
                        m.len(),
                        m.mtime(),
                        m.mtime_nsec(),
                        crate::sys::file_id(&file, &m).1,
                    )
                }),
            ))
        })
        .collect()
}

fn signature(root: &Path, path: &str) -> Option<(u64, i64, i64, u64)> {
    let file = root.join(path);
    std::fs::symlink_metadata(&file).ok().map(|m| {
        (
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            crate::sys::file_id(&file, &m).1,
        )
    })
}

fn message_file_state(git_dir: &Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(git_dir.join("COMMIT_EDITMSG")).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// The lock files a stopped commit may leave: removed when made after `started` (the run ended only once its whole
/// process group was gone); any other is someone else's.
fn clear_locks(
    git_dir: &Path,
    branch_ref: Option<&str>,
    started: SystemTime,
) -> Result<(), ErrorBody> {
    let mut locks: Vec<PathBuf> = vec![git_dir.join("index.lock"), git_dir.join("HEAD.lock")];
    if let Some(r) = branch_ref {
        locks.push(git_dir.join(format!("{r}.lock")));
    }
    let mut foreign = false;
    for lock in locks {
        let Ok(meta) = std::fs::symlink_metadata(&lock) else {
            continue;
        };
        let ours = meta.modified().is_ok_and(|m| m >= started) && meta.file_type().is_file();
        if ours {
            let _ = std::fs::remove_file(&lock);
        } else {
            foreign = true;
        }
    }
    if foreign { Err(index_locked()) } else { Ok(()) }
}

fn names(out: &[u8]) -> Vec<String> {
    records(out)
        .filter_map(|r| std::str::from_utf8(r).ok().map(str::to_owned))
        .collect()
}

/// Removes a file when dropped.
struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Makes the commit.
// One straight sequence: the index, the checks before any hook, the commit, what it changed.
#[allow(clippy::too_many_lines)]
pub fn commit(
    git: &Git,
    plan: &Plan,
    run: &Run<'_>,
    on_output: &mut dyn FnMut(&[u8]),
) -> Result<Committed, ErrorBody> {
    let git_dir = git
        .git_dir()
        .map_err(|e| failed(e, "the repository's git folder was not found"))?;
    let hooks_present = git.commit_hooks();
    let hooks: Vec<String> = hooks_present
        .iter()
        .filter(|h| plan.run_hooks || !SKIPPED_BY_NO_VERIFY.contains(&h.as_str()))
        .cloned()
        .collect();
    let temp = TempIndex::new(run.temp_dir)
        .map_err(|_| internal("the temporary index could not be made"))?;
    temp.read_tree(git, plan.head.as_deref())
        .map_err(|e| failed(e, "git could not read HEAD into the temporary index"))?;
    if !plan.whole.is_empty() {
        temp.add_whole(git, &plan.whole, run.limit, run.cancel)
            .map_err(|e| {
                failed(
                    e,
                    "git could not add the files (a filter of this repository may have failed)",
                )
            })?;
    }
    for (path, patch) in &plan.patches {
        temp.apply(git, patch.clone()).map_err(|_| {
            ErrorBody::new(
                ErrorCode::HunksUnsupported,
                "the chosen hunks do not apply to HEAD; reload the file and choose again, or commit it whole",
            )
            .with_data(json!({"reason": "does-not-apply", "path": path}))
        })?;
    }
    let tree_before = temp
        .write_tree(git)
        .map_err(|e| failed(e, "git could not write the tree"))?;
    let unchanged = match &plan.head {
        Some(head) => git
            .guarded(&["rev-parse", &format!("{head}^{{tree}}")], None, None)
            .is_ok_and(|t| String::from_utf8_lossy(&t).trim() == tree_before),
        None => temp.entries(git, &[]).is_ok_and(|e| e.is_empty()),
    };
    if unchanged {
        return Err(ErrorBody::new(
            ErrorCode::NothingSelected,
            "what is checked holds no change against HEAD; nothing was committed",
        ));
    }
    for var in ["GIT_COMMITTER_IDENT", "GIT_AUTHOR_IDENT"] {
        if git.guarded(&["var", var], None, None).is_err() {
            return Err(super::errors::identity_missing());
        }
    }
    let branch_ref = git
        .guarded(&["symbolic-ref", "-q", "HEAD"], None, None)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).trim().to_owned())
        .filter(|b| b.starts_with("refs/heads/"));
    let signing = git
        .config_get("commit.gpgSign", false)
        .ok()
        .flatten()
        .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "yes" | "on" | "1"));
    let before = disk_state(git);
    let message_before = message_file_state(&git_dir);
    let message_file = temp.path().with_extension("message");
    crate::dirs::write_private(&message_file, plan.message.as_bytes())
        .map_err(|_| internal("the message could not be written for git"))?;
    let _remove_message = RemoveOnDrop(message_file.clone());
    let mut args: Vec<&OsStr> = ["commit", "-q", "--cleanup=whitespace", "-F"]
        .iter()
        .map(OsStr::new)
        .collect();
    args.push(message_file.as_os_str());
    if !plan.run_hooks {
        args.push(OsStr::new("--no-verify"));
    }
    let keep = usize::try_from(run.output_limit.max(1 << 20)).unwrap_or(1 << 20);
    let out: Output = git
        .full(
            &args,
            Some(temp.path()),
            None,
            run.limit,
            run.cancel,
            keep,
            on_output,
        )
        .map_err(|e| failed(e, "git could not be started"))?;
    let head_now = git.head().ok().flatten();
    let made = head_now.as_deref() != plan.head.as_deref() && head_now.is_some() && {
        let parent = git
            .guarded(
                &[
                    "rev-parse",
                    "--verify",
                    "-q",
                    &format!("{}^", head_now.as_deref().unwrap_or("HEAD")),
                ],
                None,
                None,
            )
            .ok()
            .map(|p| String::from_utf8_lossy(&p).trim().to_owned());
        parent.as_deref() == plan.head.as_deref()
    };
    if out.stopped.is_some()
        && let Some(started) = out.started
    {
        clear_locks(&git_dir, branch_ref.as_deref(), started)?;
    }
    if !out.ok() && !made {
        let message_written = message_file_state(&git_dir).is_some_and(|now| {
            message_before.is_none_or(|b| b != now) || out.started.is_some_and(|s| now.0 >= s)
        });
        return Err(Failure {
            out: &out,
            hooks: hooks.clone(),
            message_written,
            signing,
            captured_ms: run.captured_ms,
            limit: run.output_limit,
            home: run.home,
        }
        .classify());
    }
    let sha = head_now.ok_or_else(|| internal("the new commit was not found"))?;
    let tree_after = git
        .guarded(&["rev-parse", &format!("{sha}^{{tree}}")], None, None)
        .map(|t| String::from_utf8_lossy(&t).trim().to_owned())
        .unwrap_or_default();
    let hook_changed_commit = if tree_after == tree_before || tree_after.is_empty() {
        Vec::new()
    } else {
        git.guarded(
            &[
                "diff-tree",
                "-r",
                "-z",
                "--name-only",
                "--no-renames",
                &tree_before,
                &tree_after,
            ],
            None,
            None,
        )
        .map(|o| names(&o))
        .unwrap_or_default()
    };
    let paths = git
        .guarded(
            &[
                "diff-tree",
                "-r",
                "-z",
                "--name-only",
                "--no-renames",
                "--no-commit-id",
                "--root",
                &sha,
            ],
            None,
            None,
        )
        .map(|o| names(&o))
        .unwrap_or_default();
    let after = disk_state(git);
    let mut changed: BTreeSet<String> = BTreeSet::new();
    for (path, sig) in &before {
        if signature(&git.root, path) != *sig {
            changed.insert(path.clone());
        }
    }
    for path in after.keys() {
        if !before.contains_key(path) && !paths.contains(path) {
            changed.insert(path.clone());
        }
    }
    let index_kept = match super::realindex::after_commit(git, plan.head.as_deref(), &sha, &paths) {
        Ok(m) => m.kept,
        Err(_) => paths.clone(),
    };
    Ok(Committed {
        sha,
        paths,
        hook_changed_commit,
        changed_after: changed.into_iter().collect(),
        index_kept,
        hooks,
    })
}
