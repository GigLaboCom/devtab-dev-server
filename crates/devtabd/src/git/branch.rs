//! Branches (D73): switching to a local branch or to a remote's branch through a local one that tracks it, making,
//! renaming and deleting local branches — the guarded git only (no hook: `post-checkout`, `reference-transaction`;
//! no filter, fsmonitor or submodule), in a writable project. Nothing goes to a remote.
//!
//! A name from the page passes [`name_problem`] (git's rules for a branch's name, which also keep it from ever being
//! an option) before anything runs, and every command carries `--` where git takes it. What exists is read once
//! with `for-each-ref` ([`refs`]): the local branches with their commits, upstreams and whether a working tree has
//! them checked out, and the remote-tracking branches.
//!
//! A switch is planned as a pull is ([`plan_switch`]): the files it writes or deletes (`diff-tree` of HEAD and the
//! commit it goes to) — at most `limits.maxGitPaths`, none a secret by its name, none going through a filter of the
//! repository, each still HEAD's version on disk and in the index; changes to other files go along, as in a
//! terminal, and nothing is stashed. git checks the working tree once more as it writes; what it refuses maps to the
//! same reasons ([`run`]). Paths are the repository's: git runs at the top of the working tree, and a project inside
//! a larger repository names its own files and counts the others.
//!
//! Only when the person chose it on the page (D78), the files in the way are moved aside instead of refused: a stash
//! of exactly those files ([`stash_push`], new and ignored ones too), the switch, then the stash put back
//! ([`stash_pop`], Smart Checkout) or dropped (Force Checkout). Nothing else is ever stashed.

use super::{Git, GitError, pull, records};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;

/// How far the commits of a branch the current branch lacks are counted.
pub const MAX_COUNT: u32 = 10_000;

/// Longest branch name, in bytes.
const MAX_NAME_BYTES: usize = 255;

// git's rule about `.lock` is case-sensitive, as git itself checks it; a name is not a file name here.
#[allow(clippy::case_sensitive_file_extension_comparisons)]
/// The rule of git's for a branch's name (`git check-ref-format --branch`) that `name` breaks; `None` when it breaks
/// none. A name that passes never starts with `-`, so it is never taken for an option.
pub fn name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() || name.len() > MAX_NAME_BYTES {
        return Some("a branch's name is 1 to 255 bytes");
    }
    if name == "HEAD" || name == "@" {
        return Some("HEAD and @ are not branch names");
    }
    if name.starts_with('-') {
        return Some("a branch's name does not start with -");
    }
    if name
        .chars()
        .any(|c| c.is_control() || c == ' ' || "~^:?*[\\".contains(c))
    {
        return Some("a branch's name has no control character, space or any of ~ ^ : ? * [ \\");
    }
    if name.contains("..") || name.contains("@{") || name.contains("//") {
        return Some("a branch's name has no .., @{ or //");
    }
    if name.starts_with('/') || name.ends_with('/') || name.ends_with('.') {
        return Some("a branch's name does not start or end with / and does not end with .");
    }
    if name
        .split('/')
        .any(|part| part.starts_with('.') || part.ends_with(".lock"))
    {
        return Some("no part of a branch's name starts with . or ends with .lock");
    }
    None
}

/// `branch-unavailable`: nothing was changed. `command` is the same for a terminal (`null` when it could not be
/// written for this system's shells); `extra` adds `paths`, `outside` or `commits`.
pub fn unavailable(reason: &str, command: Option<&str>, extra: Option<Value>) -> ErrorBody {
    let message = match reason {
        "not-found" => "there is no such branch or commit; read the branches again",
        "exists" => "a local branch already has that name; choose another name",
        "clash" => {
            "the name is a folder of existing branches, or an existing branch is a folder of the name; choose \
             another name"
        }
        "remote-name" => {
            "a remote's branch has that name, which would make the name ambiguous; choose another name"
        }
        "current" => "the branch checked out cannot be deleted; check out another branch first",
        "worktree" => "the branch is checked out in another working tree; work with it there",
        "not-merged" => {
            "the branch has commits the current branch does not have; confirm to delete it anyway"
        }
        "operation" => {
            "a merge, rebase, cherry-pick or revert is in progress; finish it in a terminal"
        }
        "local-changes" => {
            "files that the switch would overwrite are changed, staged, new, ignored or deleted on disk; commit or \
             discard them, or switch in a terminal"
        }
        "secret" => {
            "a file the switch would write is a secret by its name, and the companion never writes secrets from \
             the page; switch in a terminal"
        }
        "filter" => {
            "a file the switch would write goes through a filter of the repository (such as Git LFS), which the \
             companion does not run; switch in a terminal"
        }
        "too-many-files" => {
            "too many files change with this switch for the page; switch in a terminal"
        }
        _ => "the branch cannot be changed here; do it in a terminal",
    };
    let mut data = json!({"reason": reason, "command": command});
    if let Some(Value::Object(extra)) = extra {
        for (k, v) in extra {
            data[k] = v;
        }
    }
    ErrorBody::new(ErrorCode::BranchUnavailable, message).with_data(data)
}

/// Why a branch operation did not happen.
#[derive(Debug)]
pub enum BranchError {
    /// The page's answer (`branch-unavailable`, `index-locked`).
    Api(ErrorBody),
    Git(GitError),
}

impl From<GitError> for BranchError {
    fn from(e: GitError) -> Self {
        Self::Git(e)
    }
}

impl From<ErrorBody> for BranchError {
    fn from(e: ErrorBody) -> Self {
        Self::Api(e)
    }
}

/// A project's repository for its branches: git at the top of the working tree and the project's paths in it — the
/// same working tree as a pull's ([`pull::Tree`], paths turned as the git history turns them), with its git folder.
#[derive(Debug, Clone)]
pub struct Repo {
    /// git at the top of the working tree; a path of the repository as the project's.
    pub tree: pull::Tree,
    /// The working tree's git folder.
    pub git_dir: PathBuf,
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

/// The repository of the project whose git is `git` (rooted at the project's folder).
pub fn open(git: &Git) -> Result<Repo, GitError> {
    let tree = pull::Tree::open(git)?;
    let out = tree
        .git
        .guarded(&["rev-parse", "--absolute-git-dir"], None, None)?;
    let git_dir = String::from_utf8_lossy(&out)
        .trim_end_matches(['\n', '\r'])
        .to_owned();
    if git_dir.is_empty() {
        return Err(GitError::Start);
    }
    Ok(Repo {
        tree,
        git_dir: PathBuf::from(git_dir),
    })
}

/// A local branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Local {
    pub sha: String,
    /// Its upstream (`origin/main`).
    pub upstream: Option<String>,
    /// A working tree other than this one has it checked out.
    pub elsewhere: bool,
}

/// The branches of a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refs {
    /// The branch checked out here; `None` on a detached HEAD.
    pub current: Option<String>,
    /// By short name.
    pub locals: HashMap<String, Local>,
    /// The remote-tracking branches' commits, by short name (`origin/main`); symbolic ones (`origin/HEAD`) left out.
    pub remotes: HashMap<String, String>,
}

impl Refs {
    /// `name` would clash with a local branch as a folder (`feature` with `feature/x`, or the other way round);
    /// `except` is left out (the branch being renamed).
    pub fn clash(&self, name: &str, except: Option<&str>) -> bool {
        let others = self.locals.keys().filter(|k| Some(k.as_str()) != except);
        for other in others {
            let (short, long) = if other.len() < name.len() {
                (other.as_str(), name)
            } else {
                (name, other.as_str())
            };
            if long.len() > short.len()
                && long.starts_with(short)
                && long.as_bytes()[short.len()] == b'/'
            {
                return true;
            }
        }
        false
    }
}

/// What [`refs`] asks of `for-each-ref`, one field per NUL.
const REFS_FORMAT: &str = "--format=%(refname)%00%(objectname)%00%(upstream:short)%00%(worktreepath)%00%(HEAD)%00%(symref)";

/// The branches: one `for-each-ref` (it reads refs and configuration, runs nothing).
pub fn refs(git: &Git) -> Result<Refs, GitError> {
    let out = git.guarded(
        &["for-each-ref", REFS_FORMAT, "refs/heads", "refs/remotes"],
        None,
        None,
    )?;
    Ok(parse_refs(&out))
}

fn parse_refs(out: &[u8]) -> Refs {
    let mut refs = Refs::default();
    for line in out.split(|b| *b == b'\n') {
        let fields: Vec<String> = line
            .split(|b| *b == 0)
            .map(|f| String::from_utf8_lossy(f).into_owned())
            .collect();
        let [refname, sha, upstream, worktree, head, symref] = fields.as_slice() else {
            continue;
        };
        if !symref.is_empty() {
            continue;
        }
        if let Some(name) = refname.strip_prefix("refs/heads/") {
            let current = head == "*";
            if current {
                refs.current = Some(name.to_owned());
            }
            refs.locals.insert(
                name.to_owned(),
                Local {
                    sha: sha.clone(),
                    upstream: (!upstream.is_empty()).then(|| upstream.clone()),
                    elsewhere: !current && !worktree.is_empty(),
                },
            );
        } else if let Some(name) = refname.strip_prefix("refs/remotes/") {
            refs.remotes.insert(name.to_owned(), sha.clone());
        }
    }
    refs
}

/// The repository's remotes (`git remote`).
pub fn remotes(git: &Git) -> Result<Vec<String>, GitError> {
    let out = git.guarded(&["remote"], None, None)?;
    Ok(String::from_utf8_lossy(&out)
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect())
}

/// The remote a remote-tracking branch's short name (`origin/feature`) belongs to, and the branch's name on it:
/// the longest remote whose name and a `/` start it.
pub fn remote_of<'a>(remotes: &[String], branch: &'a str) -> Option<(String, &'a str)> {
    remotes
        .iter()
        .filter_map(|r| {
            let rest = branch.strip_prefix(r.as_str())?.strip_prefix('/')?;
            (!rest.is_empty()).then(|| (r.clone(), rest))
        })
        .max_by_key(|(r, _)| r.len())
}

/// The commit `rev` (`HEAD` or a commit's id) names, in full; `None` when there is none. A short id that a branch or
/// tag of the same name would answer instead is `None` too.
pub fn commit_of(git: &Git, rev: &str) -> Result<Option<String>, GitError> {
    let spec = format!("{rev}^{{commit}}");
    let out = git.guarded_output(
        &["rev-parse", "--verify", "-q", "--end-of-options", &spec],
        None,
        None,
    )?;
    if !out.ok() {
        return Ok(None);
    }
    let full = text(&out.stdout).to_ascii_lowercase();
    if rev != "HEAD" && !full.starts_with(&rev.to_ascii_lowercase()) {
        return Ok(None);
    }
    Ok(Some(full))
}

/// git agrees that `refs/heads/<name>` is a valid name (`check-ref-format`, which only reads its argument).
pub fn git_accepts(git: &Git, name: &str) -> Result<bool, GitError> {
    let full = format!("refs/heads/{name}");
    Ok(git
        .guarded_output(&["check-ref-format", &full], None, None)?
        .ok())
}

/// The commits of `branch` (a local branch) that HEAD does not have, at most [`MAX_COUNT`] (all of them on a branch
/// without commits yet).
pub fn unmerged(git: &Git, branch: &str, head: Option<&str>) -> Result<u32, GitError> {
    let tip = format!("refs/heads/{branch}");
    let range = match head {
        Some(h) => format!("{h}..{tip}"),
        None => tip,
    };
    let max = format!("--max-count={MAX_COUNT}");
    let out = git.guarded(&["rev-list", "--count", &max, &range, "--"], None, None)?;
    Ok(text(&out).parse().unwrap_or(0))
}

/// What a switch writes or deletes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// Every path it writes or deletes (the repository's).
    pub paths: Vec<String>,
    /// Those among them that are not HEAD's version on disk and in the index — changed, staged, new, ignored or
    /// deleted: in the way. Empty unless the plan was made with `in_the_way` allowed.
    pub in_the_way: Vec<String>,
}

/// The paths a switch from `old` (`None` on a branch without commits) to `new` writes or deletes, when it may
/// switch: refusals as `git.pull`'s (`too-many-files`, `secret`, `filter`, `local-changes`). With `allow_in_the_way`
/// files with uncommitted changes are not refused but listed (the page's Smart or Force Checkout); a secret among
/// them is still refused, as any secret the switch writes. `command` is the switch for a terminal.
pub fn plan_switch(
    repo: &Repo,
    old: Option<&str>,
    new: &str,
    max_paths: u64,
    is_secret: &dyn Fn(&str) -> bool,
    allow_in_the_way: bool,
    command: Option<&str>,
) -> Result<Plan, BranchError> {
    if old == Some(new) {
        return Ok(Plan::default());
    }
    let listed = match old {
        Some(old) => repo.tree.git.guarded(
            &[
                "diff-tree",
                "-r",
                "-z",
                "--name-only",
                "--no-renames",
                "--no-commit-id",
                old,
                new,
            ],
            None,
            None,
        )?,
        None => repo
            .tree
            .git
            .guarded(&["ls-tree", "-r", "-z", "--name-only", new], None, None)?,
    };
    let paths: Vec<String> = records(&listed)
        .map(|r| String::from_utf8_lossy(r).into_owned())
        .collect();
    if paths.len() as u64 > max_paths {
        return Err(unavailable("too-many-files", command, None).into());
    }
    if paths
        .iter()
        .any(|p| is_secret(p.rsplit('/').next().unwrap_or(p)))
    {
        return Err(unavailable("secret", command, None).into());
    }
    if pull::filtered(&repo.tree.git, &paths, new)? {
        return Err(unavailable("filter", command, None).into());
    }
    let changed = pull::local_changes(&repo.tree.git, &paths)?;
    if !changed.is_empty() && !allow_in_the_way {
        return Err(local_changes(repo, &changed, command).into());
    }
    Ok(Plan {
        paths,
        in_the_way: changed,
    })
}

/// The commit `refs/stash` names, `None` without a stash.
pub fn stash_top(git: &Git) -> Result<Option<String>, GitError> {
    let out = git.guarded_output(&["rev-parse", "-q", "--verify", "refs/stash"], None, None)?;
    Ok(out
        .ok()
        .then(|| text(&out.stdout))
        .filter(|s| !s.is_empty()))
}

/// Stashes exactly `paths` (the repository's), new and ignored files among them too, with `message`; the stash's
/// commit, `None` when git found nothing to stash there (the changes went meanwhile: the switch checks again).
pub fn stash_push(
    repo: &Repo,
    paths: &[String],
    message: &str,
) -> Result<Option<String>, GitError> {
    let git = &repo.tree.git;
    let before = stash_top(git)?;
    let mut input = Vec::new();
    for p in paths {
        input.extend_from_slice(p.as_bytes());
        input.push(0);
    }
    git.guarded(
        &[
            "stash",
            "push",
            "--quiet",
            "--all",
            "--message",
            message,
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ],
        None,
        Some(input),
    )?;
    Ok(stash_top(git)?.filter(|now| Some(now) != before.as_ref()))
}

/// How putting a stash back went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Popped {
    /// Every change is back; the stash is gone.
    Back,
    /// git could not put all of it back — files in conflict (left with git's conflict markers and in the index as
    /// unmerged, as a terminal's `git stash pop` leaves them), or new and ignored files the new branch has too
    /// (left as the branch has them). The stash stays.
    Kept {
        /// The paths (the repository's) that were not put back as they were.
        conflicts: Vec<String>,
    },
}

/// Puts the stash `sha` back (`git stash pop`), only while it is still the newest one.
pub fn stash_pop(repo: &Repo, sha: &str) -> Result<Popped, GitError> {
    let git = &repo.tree.git;
    if stash_top(git)?.as_deref() != Some(sha) {
        return Ok(Popped::Kept {
            conflicts: Vec::new(),
        });
    }
    let out = git.guarded_output(&["stash", "pop", "--quiet"], None, None)?;
    if out.ok() && stash_top(git)?.as_deref() != Some(sha) {
        return Ok(Popped::Back);
    }
    // In conflict, by the index; and the stash's new and ignored files, which git did not write over the branch's.
    let mut conflicts: Vec<String> = records(&git.guarded(
        &["diff", "--name-only", "-z", "--diff-filter=U"],
        None,
        None,
    )?)
    .map(|r| String::from_utf8_lossy(r).into_owned())
    .collect();
    let untracked = format!("{sha}^3");
    let listed = git.guarded_output(
        &["ls-tree", "-r", "-z", "--name-only", &untracked, "--"],
        None,
        None,
    )?;
    if listed.ok() {
        conflicts.extend(records(&listed.stdout).map(|r| String::from_utf8_lossy(r).into_owned()));
    }
    conflicts.sort();
    conflicts.dedup();
    Ok(Popped::Kept { conflicts })
}

/// Drops the stash `sha`, only while it is still the newest one (`git stash drop`); whether it was dropped.
pub fn stash_drop(repo: &Repo, sha: &str) -> Result<bool, GitError> {
    let git = &repo.tree.git;
    if stash_top(git)?.as_deref() != Some(sha) {
        return Ok(false);
    }
    Ok(git
        .guarded_output(&["stash", "drop", "--quiet"], None, None)?
        .ok())
}

fn local_changes(repo: &Repo, changed: &[String], command: Option<&str>) -> ErrorBody {
    let (paths, outside) = repo.tree.split(changed);
    unavailable(
        "local-changes",
        command,
        Some(json!({"paths": paths, "outside": outside})),
    )
}

/// The `-c` values every switch runs with on top of the guard: no guessing a remote's branch for a name, whatever
/// the person's configuration says.
const SWITCH_CONFIG: &[&str] = &["checkout.guess=false"];

/// `git switch` to the local branch `name`.
pub fn switch_args(name: &str) -> Vec<String> {
    switch_with(&["--", name])
}

/// `git switch` to a new local branch `name` tracking the remote-tracking branch `remote_branch` (`origin/x`).
pub fn track_args(name: &str, remote_branch: &str) -> Vec<String> {
    let start = format!("refs/remotes/{remote_branch}");
    switch_with(&["--track", "-c", name, &start])
}

/// `git switch` to a new local branch `name` at the commit `sha`, tracking nothing.
pub fn create_switch_args(name: &str, sha: &str) -> Vec<String> {
    switch_with(&["--no-track", "-c", name, sha])
}

fn switch_with(rest: &[&str]) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    for c in SWITCH_CONFIG {
        a.push("-c".into());
        a.push((*c).into());
    }
    a.extend(
        [
            "switch",
            "--no-guess",
            "--no-recurse-submodules",
            "--no-progress",
            "--quiet",
        ]
        .iter()
        .chain(rest)
        .map(|s| (*s).to_owned()),
    );
    a
}

/// `git branch` making `name` at `sha`, tracking nothing.
pub fn create_args(name: &str, sha: &str) -> Vec<String> {
    ["branch", "--no-track", "--", name, sha]
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}

/// `git branch` renaming `from` to `to` (its configuration goes along).
pub fn rename_args(from: &str, to: &str) -> Vec<String> {
    ["branch", "-m", "--", from, to]
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}

/// `git branch` deleting `name` (its configuration with it); whether it was merged is decided before.
pub fn delete_args(name: &str) -> Vec<String> {
    ["branch", "-D", "--", name]
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}

/// Runs `args` with the guard at the top of the working tree; what git refuses maps to the reasons of
/// `branch-unavailable` (or `index-locked`). `command` for the refusals.
pub fn run(repo: &Repo, args: &[String], command: Option<&str>) -> Result<(), BranchError> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = repo.tree.git.guarded_output(&args, None, None)?;
    if out.ok() {
        return Ok(());
    }
    let raw = String::from_utf8_lossy(&out.combined).into_owned();
    let lower = raw.to_ascii_lowercase();
    if lower.contains("would be overwritten") || lower.contains("would be removed") {
        let paths: Vec<String> = raw
            .lines()
            .filter_map(|l| l.strip_prefix('\t'))
            .map(str::to_owned)
            .collect();
        return Err(local_changes(repo, &paths, command).into());
    }
    if lower.contains("already used by worktree") || lower.contains("already checked out at") {
        return Err(unavailable("worktree", command, None).into());
    }
    if lower.contains("already exists") {
        return Err(unavailable("exists", command, None).into());
    }
    if lower.contains("exists; cannot create") || lower.contains("cannot lock ref") {
        return Err(unavailable("clash", command, None).into());
    }
    if lower.contains(".lock")
        && (lower.contains("file exists") || lower.contains("unable to create"))
    {
        return Err(super::errors::index_locked().into());
    }
    Err(GitError::Failed(Box::new(out)).into())
}

/// The commands of the refusals, for a terminal: `git -C <folder> …` in the project's folder, `None` when one cannot
/// be written for this system's shells.
pub mod terminal {
    use devtab_companion_api::command::{Arg, InFolder};

    pub fn switch(folder: &InFolder, name: &str) -> Option<String> {
        folder.git(&[Arg::Word("switch"), Arg::Value(name)])
    }

    /// After a stash that did not all come back: where the person sees the conflicts and the stash.
    pub fn status(folder: &InFolder) -> Option<String> {
        folder.git(&[Arg::Word("status")])
    }

    pub fn track(folder: &InFolder, name: &str, remote_branch: &str) -> Option<String> {
        folder.git(&[
            Arg::Word("switch"),
            Arg::Word("--track"),
            Arg::Word("-c"),
            Arg::Value(name),
            Arg::Value(remote_branch),
        ])
    }

    pub fn create(folder: &InFolder, name: &str, from: &str, checkout: bool) -> Option<String> {
        if checkout {
            folder.git(&[
                Arg::Word("switch"),
                Arg::Word("-c"),
                Arg::Value(name),
                Arg::Value(from),
            ])
        } else {
            folder.git(&[Arg::Word("branch"), Arg::Value(name), Arg::Value(from)])
        }
    }

    pub fn rename(folder: &InFolder, from: &str, to: &str) -> Option<String> {
        folder.git(&[
            Arg::Word("branch"),
            Arg::Word("-m"),
            Arg::Value(from),
            Arg::Value(to),
        ])
    }

    pub fn delete(folder: &InFolder, name: &str, unmerged: bool) -> Option<String> {
        let flag = if unmerged { "-D" } else { "-d" };
        folder.git(&[Arg::Word("branch"), Arg::Word(flag), Arg::Value(name)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_gits_rules_for_a_branch_and_are_never_options() {
        for good in [
            "main",
            "feature/x",
            "fix-1.2",
            "user@host",
            "ветка",
            "a.b/c_d",
            "release/2026.12",
        ] {
            assert_eq!(name_problem(good), None, "{good}");
        }
        for bad in [
            "", "HEAD", "@", "-b", "--force", "a b", "a\tb", "a~1", "a^", "a:b", "a?", "a*", "a[b",
            "a\\b", "a..b", "a@{1}", "a//b", "/a", "a/", "a.", ".a", "a/.b", "a.lock", "a.lock/b",
            "a\u{7f}",
        ] {
            assert!(name_problem(bad).is_some(), "{bad:?}");
        }
        assert!(name_problem(&"a".repeat(256)).is_some());
        assert_eq!(name_problem(&"a".repeat(255)), None);
    }

    #[test]
    fn every_command_ends_its_options_before_a_name() {
        assert_eq!(
            create_args("n", "abc1234"),
            ["branch", "--no-track", "--", "n", "abc1234"]
        );
        assert_eq!(rename_args("a", "b"), ["branch", "-m", "--", "a", "b"]);
        assert_eq!(delete_args("a"), ["branch", "-D", "--", "a"]);
        let s = switch_args("feature");
        assert_eq!(&s[s.len() - 2..], ["--", "feature"]);
        let switch = s.iter().position(|x| x == "switch").unwrap();
        assert_eq!(s[switch - 1], "checkout.guess=false");
        assert!(s.contains(&"--no-guess".to_owned()));
        assert!(s.contains(&"--no-recurse-submodules".to_owned()));
        for never in [
            "--force",
            "-f",
            "--discard-changes",
            "--merge",
            "-m",
            "--ignore-other-worktrees",
        ] {
            assert!(!s.iter().any(|x| x == never), "{never}");
        }
        let t = track_args("feature", "origin/feature");
        assert_eq!(
            &t[t.len() - 4..],
            ["--track", "-c", "feature", "refs/remotes/origin/feature"]
        );
        let c = create_switch_args("n", "abc1234");
        assert_eq!(&c[c.len() - 4..], ["--no-track", "-c", "n", "abc1234"]);
    }

    #[test]
    fn a_remote_branch_belongs_to_the_longest_remote_that_starts_it() {
        let remotes = vec!["origin".to_owned(), "up".to_owned(), "up/stream".to_owned()];
        assert_eq!(
            remote_of(&remotes, "origin/feature/x"),
            Some(("origin".to_owned(), "feature/x"))
        );
        assert_eq!(
            remote_of(&remotes, "up/stream/main"),
            Some(("up/stream".to_owned(), "main"))
        );
        assert_eq!(
            remote_of(&remotes, "up/main"),
            Some(("up".to_owned(), "main"))
        );
        assert_eq!(remote_of(&remotes, "other/main"), None);
        assert_eq!(remote_of(&remotes, "origin/"), None);
    }

    #[test]
    fn the_branches_are_read_from_one_for_each_ref() {
        let out = b"refs/heads/main\x00aaa\x00origin/main\x00/w/here\x00*\x00\n\
                    refs/heads/other\x00bbb\x00\x00/w/there\x00 \x00\n\
                    refs/heads/free\x00ccc\x00\x00\x00 \x00\n\
                    refs/remotes/origin/HEAD\x00aaa\x00\x00\x00 \x00refs/remotes/origin/main\n\
                    refs/remotes/origin/main\x00aaa\x00\x00\x00 \x00\n";
        let r = parse_refs(out);
        assert_eq!(r.current.as_deref(), Some("main"));
        assert_eq!(r.locals["main"].upstream.as_deref(), Some("origin/main"));
        assert!(!r.locals["main"].elsewhere);
        assert!(r.locals["other"].elsewhere);
        assert!(!r.locals["free"].elsewhere);
        assert_eq!(r.locals["free"].upstream, None);
        assert_eq!(r.remotes.len(), 1);
        assert_eq!(r.remotes["origin/main"], "aaa");
        assert!(r.clash("main/x", None));
        assert!(!r.clash("fre", None));
        let mut with_folder = r.clone();
        with_folder.locals.insert(
            "feature/x".into(),
            Local {
                sha: "d".into(),
                upstream: None,
                elsewhere: false,
            },
        );
        assert!(with_folder.clash("feature", None));
        assert!(!with_folder.clash("feature", Some("feature/x")));
        assert!(!with_folder.clash("feature-x", None));
    }

    #[test]
    fn refusals_name_the_same_for_a_terminal() {
        use devtab_companion_api::command::{Form, InFolder};
        let folder = InFolder::new(
            Form::Unix,
            std::path::Path::new("/h"),
            std::path::Path::new("/h/p"),
        );
        let e = unavailable(
            "local-changes",
            terminal::switch(&folder, "feature").as_deref(),
            Some(json!({"paths": ["a"], "outside": 2})),
        );
        assert_eq!(e.code, ErrorCode::BranchUnavailable);
        let d = e.data.unwrap();
        assert_eq!(d["command"], "git -C ~/p switch feature");
        assert_eq!(d["outside"], 2);
        assert_eq!(
            terminal::delete(&folder, "a b", false).as_deref(),
            Some("git -C ~/p branch -d 'a b'")
        );
        // On Windows a name with `"` cannot be written for the shells: no command.
        let windows = InFolder::new(
            Form::Windows,
            std::path::Path::new(r"C:\h"),
            std::path::Path::new(r"D:\p"),
        );
        assert_eq!(
            terminal::delete(&windows, "a b", false).as_deref(),
            Some(r#"git -C D:\p branch -d "a b""#)
        );
        assert_eq!(terminal::switch(&windows, "say\"hi\""), None);
        let e = unavailable("not-found", None, None);
        assert_eq!(e.data.unwrap()["command"], Value::Null);
        for reason in [
            "not-found",
            "exists",
            "clash",
            "remote-name",
            "current",
            "worktree",
            "not-merged",
            "operation",
            "local-changes",
            "secret",
            "filter",
            "too-many-files",
        ] {
            assert!(
                ErrorCode::BranchUnavailable
                    .description()
                    .contains(&format!("`{reason}`")),
                "{reason}"
            );
        }
    }
}
