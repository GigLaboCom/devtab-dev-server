//! The git history (D71): `git.refs`, `git.log`, `git.show`, `git.changes`, `git.diff`, `git.fileAt`, `git.blame`,
//! `git.blockHistory` — reads only, in any project, through the server's restricted git (nothing a repository's
//! configuration names runs: hooks, fsmonitor, filters, external diff, textconv, signature programs). The companion
//! runs no git of its own for them; for `git.refs` it reads what the restricted server cannot see — each local
//! branch's upstream, how far it is from it, the recent branches of HEAD's reflog — from the repository's own files
//! (`crate::upstream`, gitoxide, nothing runs).
//!
//! What the page sends is checked before anything is asked: a revision is `HEAD` or a commit's id (7 to 64
//! hexadecimal characters, [`Rev`]) — never a name the repository could resolve to something else, never an option;
//! a branch or a tag reaches the page as its commit (`git.refs`). A path read from a revision follows the text rules
//! of paths (no `..`, no `.git`) and is joined to the project's root as text: its content comes from git's objects,
//! not from the disk. What is read from disk (`now`, blame and the history of a block of the file now) follows the
//! rules of history (S6: a regular file inside the root, not a symlink). Paths in the answers are the project's;
//! files outside the project (a project inside a larger repository) are counted, never named.

use super::conn::Cancel;
use super::files::{Disk, binary, read_disk, too_large};
use super::git_read::{line_count, map_hunks};
use super::history::{PathNow, path_now};
use super::{Call, internal, invalid_field, params, text_hash, to_value};
use crate::policy::paths::{self, RelPath};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{
    BlameCommit, BlockRevision, CommitInfo, CommitRef, GitBlame, GitBlameParams, GitBlockHistory,
    GitBlockHistoryParams, GitBranch, GitChange, GitChanges, GitChangesParams, GitDiff,
    GitDiffFlags, GitDiffParams, GitFileAt, GitFileAtParams, GitFileChange, GitHead, GitLog,
    GitLogParams, GitRefs, GitShow, GitShowParams, GitTag, Hunk, LineEnding, ProjectParams,
    RefKind, Side,
};
use devtab_server_client::commands::{ConfigKey, LogOrder, LogQuery, Rev};
use devtab_server_client::types::{
    BlameLine, BlockHistory, Branch, BranchInfo, ChangedFile, FileLineStats, LogCommit, VcsRoot,
};
use devtab_server_client::{AbsPath, Command};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::PoisonError;

/// Lines added and removed, by the repository's path of a file.
type LineCounts = HashMap<String, (u32, u32)>;

/// The page size of `git.log` when the page names none.
const DEFAULT_LOG_PAGE: u32 = 50;
/// The longest `text` or `author` filter of `git.log`, in characters.
const MAX_FILTER_CHARS: usize = 200;
/// Most branches of `git.refs.recent`.
const RECENT_BRANCHES: usize = 20;
/// The branches `git.refs.main` is chosen from, in this order.
const MAIN_BRANCHES: &[&str] = &["main", "master", "origin/main", "origin/master"];

/// The project's repository: its root as the server names it (for its commands) and in its canonical spelling (to
/// turn the repository's paths into the project's). A graph snapshot keeps the one it was read from.
#[derive(Clone)]
pub struct Repo {
    pub(crate) abs: AbsPath,
    pub(crate) root: PathBuf,
}

/// The repository that holds the project's root (the innermost one), or `None` when the project is not in one.
pub(crate) fn repo(call: &Call) -> Result<Option<Repo>, ErrorBody> {
    let project = call.project()?;
    let roots: Vec<VcsRoot> = call.invoke_as(&Command::VcsRoots)?;
    Ok(roots
        .into_iter()
        .filter_map(|r| {
            let root = devtab_companion_api::platform::canonicalize(&r.root).ok()?;
            if !project.root.starts_with(&root) {
                return None;
            }
            let abs = AbsPath::new(PathBuf::from(&r.root))?;
            Some(Repo { abs, root })
        })
        .max_by_key(|r| r.root.components().count()))
}

fn needs_repo(call: &Call) -> Result<Repo, ErrorBody> {
    repo(call)?.ok_or_else(|| {
        ErrorBody::new(
            ErrorCode::NotFound,
            "the project is not in a git repository",
        )
    })
}

/// A path of the repository (`a/b.txt`, as git names it) as the project's, or `None` outside the project.
fn project_rel(call: &Call, repo: &Repo, repo_path: &str) -> Option<String> {
    let project = call.project().ok()?;
    if repo_path.is_empty() || repo_path.starts_with('/') || repo_path.contains('\\') {
        return None;
    }
    let mut abs = repo.root.clone();
    for segment in repo_path.split('/') {
        if matches!(segment, "" | "." | "..") {
            return None;
        }
        abs.push(segment);
    }
    paths::server_path_to_rel(&project.root, abs.to_str()?)
}

/// The project's path as text joined to its root: for what is read from git's objects, never from the disk.
fn lexical(call: &Call, rel: &RelPath) -> Result<AbsPath, ErrorBody> {
    let project = call.project()?;
    let abs = rel
        .segments()
        .iter()
        .fold(project.root.clone(), |p, s| p.join(s));
    AbsPath::new(abs).ok_or_else(paths::not_found)
}

fn parse_path(call: &Call, raw: &str) -> Result<RelPath, ErrorBody> {
    let rel = paths::parse(raw, &call.sup.limits)?;
    if rel.is_root() {
        return Err(paths::not_found());
    }
    Ok(rel)
}

fn rev(field: &str, raw: &str) -> Result<Rev, ErrorBody> {
    if raw == "HEAD" {
        return Ok(Rev::Head);
    }
    Rev::commit(raw).ok_or_else(|| {
        invalid_field(
            field,
            "a revision is HEAD or 7 to 64 hexadecimal characters (a branch or a tag by its commit from git.refs)",
        )
    })
}

/// The new side of `git.changes` and `git.diff`.
enum To {
    Now,
    Rev(Rev),
}

fn to_side(raw: &str) -> Result<To, ErrorBody> {
    if raw == "now" {
        Ok(To::Now)
    } else {
        rev("to", raw).map(To::Rev)
    }
}

fn not_a_commit() -> ErrorBody {
    ErrorBody::new(ErrorCode::NotFound, "no such commit")
}

/// One commit by its revision, with its whole message; `not-found` when the repository has no such commit.
fn commit(call: &Call, repo: &Repo, rev: Rev) -> Result<LogCommit, ErrorBody> {
    let query = LogQuery {
        start: Some(rev),
        limit: 1,
        ..LogQuery::default()
    };
    let value = call.invoke_mapping(
        &Command::VcsLog {
            repo: repo.abs.clone(),
            query,
        },
        // A revision the repository cannot resolve fails in the server's git; the page only sees that there is no
        // such commit.
        |e| matches!(e, devtab_server_client::ServerError::Ide { .. }).then(not_a_commit),
    )?;
    let commits: Vec<LogCommit> = serde_json::from_value(value).map_err(|_| internal())?;
    commits.into_iter().next().ok_or_else(not_a_commit)
}

fn commit_rev(c: &LogCommit) -> Result<Rev, ErrorBody> {
    Rev::commit(&c.id).ok_or_else(internal)
}

pub(crate) fn config(call: &Call, repo: &Repo, key: ConfigKey) -> Option<String> {
    call.invoke_as::<Option<String>>(&Command::VcsConfigGet {
        repo: repo.abs.clone(),
        key,
    })
    .ok()
    .flatten()
}

pub(crate) fn ms(t: f64) -> u64 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    if t.is_finite() && t > 0.0 {
        t as u64
    } else {
        0
    }
}

fn refs_of(names: Vec<String>) -> Vec<CommitRef> {
    names
        .into_iter()
        .map(|name| {
            if name == "HEAD" {
                CommitRef {
                    name,
                    kind: RefKind::Head,
                }
            } else if let Some(tag) = name.strip_prefix("tag: ") {
                CommitRef {
                    name: tag.to_owned(),
                    kind: RefKind::Tag,
                }
            } else {
                CommitRef {
                    name,
                    kind: RefKind::Branch,
                }
            }
        })
        .collect()
}

fn info(c: LogCommit, user_email: Option<&str>) -> CommitInfo {
    CommitInfo {
        mine: crate::git::outgoing::is_mine(&c.email, user_email),
        time_ms: ms(c.time_ms),
        sha: c.id.to_ascii_lowercase(),
        short: c.short_id,
        summary: c.summary,
        author: c.author,
        parents: c.parents.iter().map(|p| p.to_ascii_lowercase()).collect(),
        refs: refs_of(c.refs),
    }
}

/// Registers the call's `cancel` with the server's request, as `search.start` does.
pub(crate) fn cancellable(call: &Call) -> Result<u64, ErrorBody> {
    let request = call.sup.request_id();
    let window = call.project()?.window.clone();
    call.conn
        .cancels
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            call.id,
            Cancel {
                flag: call.cancel.clone(),
                server: Some((request, window)),
            },
        );
    Ok(request)
}

pub(crate) fn cancelled() -> ErrorBody {
    ErrorBody::new(ErrorCode::Cancelled, "the call was cancelled")
}

/// A `text` or `author` filter of the log: 1 to 200 characters without control characters.
pub(crate) fn filter(field: &str, value: Option<String>) -> Result<Option<String>, ErrorBody> {
    match value {
        Some(v)
            if v.is_empty()
                || v.chars().count() > MAX_FILTER_CHARS
                || v.chars().any(paths::is_control) =>
        {
            Err(invalid_field(
                field,
                "a filter is 1 to 200 characters without control characters",
            ))
        }
        other => Ok(other),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// git.refs

/// The repository's HEAD, branches and tags as the server lists them, every sha lowercase; a ref whose commit is not
/// hexadecimal or whose name holds a control character is left out. Not truncated.
pub(crate) struct RefsRead {
    pub(crate) head: BranchInfo,
    pub(crate) branches: Vec<GitBranch>,
    pub(crate) tags: Vec<GitTag>,
}

/// [`RefsRead`] of `repo`: `vcs_branch_info`, `vcs_branches`, `vcs_log_refs`.
pub(crate) fn read_refs(call: &Call, repo: &Repo) -> Result<RefsRead, ErrorBody> {
    let head: BranchInfo = call.invoke_as(&Command::VcsBranchInfo {
        repo: repo.abs.clone(),
    })?;
    let branches: Vec<Branch> = call.invoke_as(&Command::VcsBranches {
        repo: repo.abs.clone(),
    })?;
    let names: BTreeMap<String, String> = call.invoke_as(&Command::VcsLogRefs {
        repo: repo.abs.clone(),
    })?;
    let hex = |s: &str| Rev::commit(s).is_some();
    let branches = branches
        .into_iter()
        .filter(|b| hex(&b.commit) && !b.name.chars().any(paths::is_control))
        .map(|b| GitBranch {
            sha: b.commit.to_ascii_lowercase(),
            name: b.name,
            remote: b.remote,
            current: b.current,
            upstream: b.upstream,
            ahead: None,
            behind: None,
            time_ms: (b.last_commit_ms.is_finite() && b.last_commit_ms > 0.0)
                .then(|| ms(b.last_commit_ms)),
        })
        .collect();
    let tags = names
        .into_iter()
        .filter_map(|(name, sha)| {
            let tag = name.strip_prefix("tag: ")?;
            (hex(&sha) && !tag.chars().any(paths::is_control)).then(|| GitTag {
                name: tag.to_owned(),
                sha: sha.to_ascii_lowercase(),
            })
        })
        .collect();
    Ok(RefsRead {
        head,
        branches,
        tags,
    })
}

pub fn refs(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let _p: ProjectParams = params(raw)?;
    let Some(repo) = repo(call)? else {
        return to_value(&GitRefs {
            repository: false,
            head: GitHead {
                branch: None,
                sha: None,
            },
            branches: Vec::new(),
            tags: Vec::new(),
            main: None,
            truncated: false,
            recent: Vec::new(),
        });
    };
    let RefsRead {
        head,
        mut branches,
        mut tags,
    } = read_refs(call, &repo)?;
    let limit = usize::try_from(call.sup.limits.max_git_refs).unwrap_or(usize::MAX);
    // The server in its restricted mode never sees `branch.<name>.remote`: the upstreams and how far each branch is
    // from its upstream are read from the repository's own files, as `project.state` reads them (nothing runs).
    let max_counts = usize::try_from(call.sup.limits.max_branch_counts).unwrap_or(usize::MAX);
    if let Some(tracking) = crate::upstream::branches(
        &repo.root,
        branches
            .iter()
            .filter(|b| !b.remote)
            .map(|b| b.name.as_str()),
        max_counts,
    ) {
        for b in branches.iter_mut().filter(|b| !b.remote) {
            if let Some(t) = tracking.get(&b.name) {
                b.upstream.clone_from(&t.upstream);
                b.ahead = t.counts.map(|c| c.0);
                b.behind = t.counts.map(|c| c.1);
            }
        }
    }
    let recent = crate::upstream::recent(&repo.root, RECENT_BRANCHES, &|name| {
        branches.iter().any(|b| !b.remote && b.name == name)
    });
    let main = MAIN_BRANCHES
        .iter()
        .find(|m| branches.iter().any(|b| b.name == **m && !b.current))
        .map(|m| (*m).to_owned());
    let truncated = branches.len() + tags.len() > limit;
    branches.truncate(limit);
    tags.truncate(limit - branches.len());
    to_value(&GitRefs {
        repository: true,
        head: GitHead {
            branch: head.head,
            sha: head.head_commit.map(|s| s.to_ascii_lowercase()),
        },
        branches,
        tags,
        main,
        truncated,
        recent,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// git.log

/// `next` of a page: the position of the next commit, as the page cannot read it (`o<position>`).
fn cursor_of(skip: u32) -> String {
    format!("o{skip}")
}

fn skip_of(cursor: &str) -> Option<u32> {
    let digits = cursor.strip_prefix('o')?;
    if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// The `path` and `follow` of a `vcs_log` of the project's path `rel` (`None`: the whole project).
pub(crate) fn log_path(
    call: &Call,
    repo: &Repo,
    rel: Option<&RelPath>,
) -> Result<(Option<AbsPath>, bool), ErrorBody> {
    let project = call.project()?;
    Ok(match rel {
        Some(rel) => {
            let abs = lexical(call, rel)?;
            // Only a file's history follows renames; whether it is one, the disk says (a path gone from disk is
            // listed without following).
            let file = std::fs::symlink_metadata(abs.as_path()).is_ok_and(|m| m.is_file());
            (Some(abs), file)
        }
        // A project inside a larger repository: the commits that touched its folder.
        None if project.root != repo.root => (Some(project.abs_root.clone()), false),
        None => (None, false),
    })
}

pub fn log(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: GitLogParams = params(raw)?;
    let max = u32::try_from(call.sup.limits.max_log_page).unwrap_or(u32::MAX);
    let limit = p.limit.unwrap_or(DEFAULT_LOG_PAGE.min(max));
    if limit == 0 || limit > max {
        return Err(invalid_field(
            "limit",
            "limit must be between 1 and limits.maxLogPage",
        ));
    }
    let text = filter("text", p.text)?;
    let author = filter("author", p.author)?;
    let start = p.reference.as_deref().map(|r| rev("ref", r)).transpose()?;
    let skip = match p.cursor.as_deref() {
        Some(c) => skip_of(c).ok_or_else(|| invalid_field("cursor", "not a cursor of git.log"))?,
        None => 0,
    };
    let rel = match p.path.as_deref() {
        Some(raw) => {
            let rel = paths::parse(raw, &call.sup.limits)?;
            (!rel.is_root()).then_some(rel)
        }
        None => None,
    };
    let Some(repo) = repo(call)? else {
        return to_value(&GitLog {
            commits: Vec::new(),
            next: None,
        });
    };
    let (path, follow) = log_path(call, &repo, rel.as_ref())?;
    let from_commit = start.is_some();
    let request = cancellable(call)?;
    let query = LogQuery {
        start,
        path,
        follow,
        text,
        author,
        skip,
        limit: limit + 1,
        summary_only: true,
        request: Some(request),
        order: LogOrder::Topo,
    };
    let value = call.invoke_mapping(
        &Command::VcsLog {
            repo: repo.abs.clone(),
            query,
        },
        |e| {
            if call.cancelled() {
                Some(cancelled())
            } else if from_commit && matches!(e, devtab_server_client::ServerError::Ide { .. }) {
                Some(not_a_commit())
            } else {
                None
            }
        },
    )?;
    if call.cancelled() {
        return Err(cancelled());
    }
    let mut commits: Vec<LogCommit> = serde_json::from_value(value).map_err(|_| internal())?;
    let more = commits.len() > limit as usize;
    commits.truncate(limit as usize);
    let email = config(call, &repo, ConfigKey::UserEmail);
    to_value(&GitLog {
        commits: commits
            .into_iter()
            .map(|c| info(c, email.as_deref()))
            .collect(),
        next: more.then(|| cursor_of(skip + limit)),
    })
}

// ---------------------------------------------------------------------------------------------------------------
// git.show, git.changes

fn change_of(kind: &str) -> GitChange {
    match kind {
        "added" | "untracked" => GitChange::Added,
        "deleted" => GitChange::Deleted,
        "renamed" => GitChange::Renamed,
        _ => GitChange::Modified,
    }
}

/// The files of the repository as the project's: outside the project counted, the rest listed up to the limit.
fn file_changes(
    call: &Call,
    repo: &Repo,
    files: Vec<ChangedFile>,
    stats: Option<&LineCounts>,
) -> (Vec<GitFileChange>, u32, bool) {
    let secrets = call.sup.secret_names();
    let limit = usize::try_from(call.sup.limits.max_git_files).unwrap_or(usize::MAX);
    let mut outside = 0u32;
    let mut listed: Vec<GitFileChange> = Vec::new();
    for f in files {
        let Some(path) = project_rel(call, repo, &f.path) else {
            outside = outside.saturating_add(1);
            continue;
        };
        let counts = stats.map(|s| s.get(&f.path).copied().unwrap_or((0, 0)));
        listed.push(GitFileChange {
            secret: secrets.is_secret(path.rsplit('/').next().unwrap_or(&path)),
            renamed_from: f
                .old_path
                .as_deref()
                .and_then(|old| project_rel(call, repo, old)),
            change: change_of(&f.kind),
            added: counts.map(|c| c.0),
            removed: counts.map(|c| c.1),
            path,
        });
    }
    listed.sort_by(|a, b| a.path.cmp(&b.path));
    let truncated = listed.len() > limit;
    listed.truncate(limit);
    (listed, outside, truncated)
}

fn numstat(call: &Call, repo: &Repo, from: &str, to: &str) -> Result<LineCounts, ErrorBody> {
    let (Some(from), Some(to)) = (Rev::commit(from), Rev::commit(to)) else {
        return Err(internal());
    };
    let stats: Vec<FileLineStats> = call.invoke_as(&Command::VcsDiffNumstat {
        repo: repo.abs.clone(),
        from,
        to,
    })?;
    Ok(stats
        .into_iter()
        .map(|s| (s.path, (s.added, s.removed)))
        .collect())
}

pub fn show(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: GitShowParams = params(raw)?;
    let rev = rev("sha", &p.sha)?;
    let repo = needs_repo(call)?;
    let c = commit(call, &repo, rev)?;
    let files: Vec<ChangedFile> = call.invoke_as(&Command::VcsCommitFiles {
        repo: repo.abs.clone(),
        commit: commit_rev(&c)?,
    })?;
    let stats = match c.parents.first() {
        Some(parent) => Some(numstat(call, &repo, parent, &c.id)?),
        None => None,
    };
    let (files, outside, truncated) = file_changes(call, &repo, files, stats.as_ref());
    let email = config(call, &repo, ConfigKey::UserEmail);
    let message = c.message.clone();
    let i = info(c, email.as_deref());
    to_value(&GitShow {
        sha: i.sha,
        short: i.short,
        summary: i.summary,
        author: i.author,
        mine: i.mine,
        time_ms: i.time_ms,
        parents: i.parents,
        refs: i.refs,
        message,
        files,
        outside,
        truncated,
    })
}

/// The two sides of a comparison: the old one's whole id (`None`: empty, before the first commit) and the new one's
/// (`None`: the files on disk).
struct Sides {
    from: Option<String>,
    to: Option<String>,
}

impl Sides {
    fn to_text(&self) -> String {
        self.to.clone().unwrap_or_else(|| "now".to_owned())
    }
}

fn sides(
    call: &Call,
    repo: &Repo,
    from: Option<&str>,
    to: &str,
    merge_base: bool,
) -> Result<Sides, ErrorBody> {
    let to = to_side(to)?;
    let from = from.map(|f| rev("from", f)).transpose()?;
    if merge_base && from.is_none() {
        return Err(invalid_field(
            "mergeBase",
            "mergeBase compares with the common ancestor of from and to: it needs from",
        ));
    }
    let new = match to {
        To::Now => None,
        To::Rev(r) => Some(commit(call, repo, r)?),
    };
    let old = match from {
        Some(from) if merge_base => {
            let a = commit(call, repo, from)?;
            let b = match &new {
                Some(c) => c.id.clone(),
                None => commit(call, repo, Rev::Head)?.id,
            };
            let base: Option<String> = call.invoke_as(&Command::VcsMergeBase {
                repo: repo.abs.clone(),
                a: commit_rev(&a)?,
                b: Rev::commit(&b).ok_or_else(internal)?,
            })?;
            let base = base.ok_or_else(|| {
                ErrorBody::new(
                    ErrorCode::NotFound,
                    "the two revisions have no common ancestor",
                )
            })?;
            Rev::commit(&base).ok_or_else(internal)?;
            Some(base)
        }
        Some(from) => Some(commit(call, repo, from)?.id),
        // The files on disk against HEAD; a commit against its first parent (none for the first commit).
        None => match &new {
            None => Some(commit(call, repo, Rev::Head)?.id),
            Some(c) => c.parents.first().cloned(),
        },
    };
    Ok(Sides {
        from: old.map(|s| s.to_ascii_lowercase()),
        to: new.map(|c| c.id.to_ascii_lowercase()),
    })
}

pub fn changes(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: GitChangesParams = params(raw)?;
    // The revisions' form is checked before the repository is looked for.
    to_side(&p.to)?;
    if let Some(f) = &p.from {
        rev("from", f)?;
    }
    let repo = needs_repo(call)?;
    let s = sides(call, &repo, p.from.as_deref(), &p.to, p.merge_base)?;
    let commit_of = |sha: &str| Rev::commit(sha).ok_or_else(internal);
    let (files, stats): (Vec<ChangedFile>, Option<LineCounts>) = match (&s.from, &s.to) {
        (Some(old), Some(new)) => (
            call.invoke_as(&Command::VcsDiffRevisions {
                repo: repo.abs.clone(),
                from: commit_of(old)?,
                to: commit_of(new)?,
            })?,
            Some(numstat(call, &repo, old, new)?),
        ),
        // The first commit: every file it holds is added.
        (None, Some(new)) => (
            call.invoke_as(&Command::VcsCommitFiles {
                repo: repo.abs.clone(),
                commit: commit_of(new)?,
            })?,
            None,
        ),
        (Some(old), None) => (
            call.invoke_as(&Command::VcsDiffWithWorktree {
                repo: repo.abs.clone(),
                rev: commit_of(old)?,
            })?,
            None,
        ),
        (None, None) => (Vec::new(), None),
    };
    let (files, outside, truncated) = file_changes(call, &repo, files, stats.as_ref());
    to_value(&GitChanges {
        to: s.to_text(),
        from: s.from,
        files,
        outside,
        truncated,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// git.diff, git.fileAt

/// A file in a commit.
enum AtRev {
    Missing,
    Binary,
    Text(String),
}

/// Whether a decoded text holds a NUL in its first `limits.binarySniffBytes` bytes, as a file on disk is sniffed.
fn looks_binary(text: &str, sniff: u64) -> bool {
    let sniff = usize::try_from(sniff).unwrap_or(usize::MAX);
    text.as_bytes().iter().take(sniff).any(|b| *b == 0)
}

/// The file `abs` in the commit `sha`: missing when the commit has no file there (a folder there is no file).
fn at_rev(call: &Call, repo: &Repo, sha: &str, abs: &AbsPath) -> Result<AtRev, ErrorBody> {
    let rev = Rev::commit(sha).ok_or_else(internal)?;
    let (Some(folder), Some(name)) = (
        abs.as_path()
            .parent()
            .and_then(|p| AbsPath::new(p.to_path_buf())),
        abs.as_path().file_name().and_then(|n| n.to_str()),
    ) else {
        return Ok(AtRev::Missing);
    };
    // The entries of the file's folder in the commit (`<folder>/<name>`, a folder's with `/` at the end); an error is
    // no such folder there.
    let entries: Vec<String> = call
        .invoke_as(&Command::VcsRevisionChildren {
            repo: repo.abs.clone(),
            revision: rev.clone(),
            directory: folder,
        })
        .unwrap_or_default();
    if !entries.iter().any(|e| e.rsplit('/').next() == Some(name)) {
        return Ok(AtRev::Missing);
    }
    let text = match call.invoke(&Command::VcsFileAt {
        path: abs.clone(),
        rev,
    }) {
        Ok(Value::String(text)) => text,
        Ok(_) => return Ok(AtRev::Missing),
        Err(e) if e.code == ErrorCode::NotFound => return Ok(AtRev::Missing),
        Err(e) => return Err(e),
    };
    if looks_binary(&text, call.sup.limits.binary_sniff_bytes) {
        return Ok(AtRev::Binary);
    }
    let limit = call.sup.limits.max_text_bytes;
    if text.len() as u64 > limit {
        return Err(too_large(text.len() as u64, limit));
    }
    Ok(AtRev::Text(text))
}

fn secret(call: &Call, rel: &RelPath) -> bool {
    rel.leaf()
        .is_some_and(|leaf| call.sup.secret_names().is_secret(leaf))
}

pub fn diff(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: GitDiffParams = params(raw)?;
    to_side(&p.to)?;
    if let Some(f) = &p.from {
        rev("from", f)?;
    }
    let rel = parse_path(call, &p.path)?;
    let old_rel = match p.old_path.as_deref() {
        Some(old) => parse_path(call, old)?,
        None => rel.clone(),
    };
    let project = call.project()?;
    let repo = needs_repo(call)?;
    let s = sides(call, &repo, p.from.as_deref(), &p.to, p.merge_base)?;
    let mut flags = GitDiffFlags {
        binary: false,
        crlf: false,
        utf8: true,
    };
    let side = |at: AtRev, flags: &mut GitDiffFlags| match at {
        AtRev::Missing => Side {
            text: None,
            exists: false,
        },
        AtRev::Binary => {
            flags.binary = true;
            Side {
                text: None,
                exists: true,
            }
        }
        AtRev::Text(t) => Side {
            text: Some(t),
            exists: true,
        },
    };
    let new = match &s.to {
        Some(sha) => side(at_rev(call, &repo, sha, &lexical(call, &rel)?)?, &mut flags),
        None => match path_now(&project.root, &rel)? {
            PathNow::Gone(_) => side(AtRev::Missing, &mut flags),
            PathNow::File(resolved) => match read_disk(call, &resolved.abs)? {
                Disk::Binary { .. } => side(AtRev::Binary, &mut flags),
                Disk::Text(t) => {
                    flags.crlf = t.line_ending != LineEnding::Lf;
                    flags.utf8 = t.encoding.eq_ignore_ascii_case("utf-8");
                    side(AtRev::Text(t.text), &mut flags)
                }
            },
        },
    };
    let old = match &s.from {
        Some(sha) => side(
            at_rev(call, &repo, sha, &lexical(call, &old_rel)?)?,
            &mut flags,
        ),
        None => side(AtRev::Missing, &mut flags),
    };
    let (old, new) = if flags.binary {
        (
            Side {
                text: None,
                exists: old.exists,
            },
            Side {
                text: None,
                exists: new.exists,
            },
        )
    } else {
        (old, new)
    };
    let hunks = match (&old.text, &new.text) {
        (Some(o), Some(n)) => map_hunks(call.invoke_as(&Command::VcsDiffHunks {
            old_text: o.clone(),
            new_text: n.clone(),
        })?),
        (None, Some(n)) if !n.is_empty() => vec![Hunk {
            old_start: 0,
            old_lines: 0,
            start: 0,
            lines: line_count(n),
        }],
        (Some(o), None) if !o.is_empty() => vec![Hunk {
            old_start: 0,
            old_lines: line_count(o),
            start: 0,
            lines: 0,
        }],
        _ => Vec::new(),
    };
    to_value(&GitDiff {
        to: s.to_text(),
        from: s.from,
        old,
        new,
        hunks,
        flags,
        secret: secret(call, &rel),
    })
}

pub fn file_at(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: GitFileAtParams = params(raw)?;
    let rev = rev("rev", &p.rev)?;
    let rel = parse_path(call, &p.path)?;
    let repo = needs_repo(call)?;
    let c = commit(call, &repo, rev)?;
    let sha = c.id.to_ascii_lowercase();
    let at = at_rev(call, &repo, &sha, &lexical(call, &rel)?)?;
    let (exists, text, is_binary) = match at {
        AtRev::Missing => (false, None, false),
        AtRev::Binary => (true, None, true),
        AtRev::Text(t) => (true, Some(t), false),
    };
    to_value(&GitFileAt {
        sha,
        exists,
        hash: text.as_deref().map(text_hash),
        text,
        binary: is_binary,
        secret: secret(call, &rel),
    })
}

// ---------------------------------------------------------------------------------------------------------------
// git.blame, git.blockHistory

/// The text of the file now: the page's own (unsaved) text, or the regular file on disk (S6).
fn text_now(
    call: &Call,
    rel: &RelPath,
    page_text: Option<String>,
) -> Result<(AbsPath, String), ErrorBody> {
    let project = call.project()?;
    let limit = call.sup.limits.max_text_bytes;
    if let Some(t) = &page_text
        && t.len() as u64 > limit
    {
        return Err(too_large(t.len() as u64, limit));
    }
    let PathNow::File(resolved) = path_now(&project.root, rel)? else {
        return Err(paths::not_found());
    };
    let text = match page_text {
        Some(t) => t,
        None => match read_disk(call, &resolved.abs)? {
            Disk::Binary { size } => return Err(binary(size)),
            Disk::Text(t) => t.text,
        },
    };
    Ok((resolved.abs, text))
}

fn lines_in(text: &str) -> usize {
    text.split_inclusive('\n').count()
}

pub fn blame(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: GitBlameParams = params(raw)?;
    let revision = p.rev.as_deref().map(|r| rev("rev", r)).transpose()?;
    if revision.is_some() && p.text.is_some() {
        return Err(invalid_field(
            "text",
            "text is the editor's text of the file now: only without rev",
        ));
    }
    let rel = parse_path(call, &p.path)?;
    let repo = needs_repo(call)?;
    let (abs, text, revision) = if let Some(r) = revision {
        let c = commit(call, &repo, r)?;
        let abs = lexical(call, &rel)?;
        // The server's blame also opens the file at that path on disk (to compare it with the text it is given):
        // whatever stands there now must be what history may read (S6), never a file a symlink leads to.
        if std::fs::symlink_metadata(abs.as_path()).is_ok() {
            paths::regular_file_for_history(&call.project()?.root, &rel)?;
        }
        match at_rev(call, &repo, &c.id, &abs)? {
            AtRev::Missing => return Err(paths::not_found()),
            AtRev::Binary => return Err(binary(0)),
            AtRev::Text(t) => (abs, t, Some(commit_rev(&c)?)),
        }
    } else {
        let (abs, text) = text_now(call, &rel, p.text)?;
        (abs, text, None)
    };
    let count = lines_in(&text);
    if count as u64 > call.sup.limits.max_blame_lines {
        return Err(too_large(count as u64, call.sup.limits.max_blame_lines));
    }
    let lines: Vec<BlameLine> = call.invoke_as(&Command::VcsBlame {
        path: abs,
        text,
        revision,
    })?;
    let name = config(call, &repo, ConfigKey::UserName);
    let name = name.as_deref().map(str::trim).filter(|n| !n.is_empty());
    let mut index: HashMap<String, u32> = HashMap::new();
    let mut commits: Vec<BlameCommit> = Vec::new();
    let mut out: Vec<Option<u32>> = Vec::with_capacity(lines.len());
    for line in lines {
        let sha = line.commit.to_ascii_lowercase();
        if Rev::commit(&sha).is_none() || sha.bytes().all(|b| b == b'0') {
            out.push(None);
            continue;
        }
        let i = if let Some(i) = index.get(&sha) {
            *i
        } else {
            let i = u32::try_from(commits.len()).unwrap_or(u32::MAX);
            commits.push(BlameCommit {
                short: sha.chars().take(7).collect(),
                mine: name.is_some_and(|n| n == line.author.trim()),
                sha: sha.clone(),
                summary: line.summary,
                author: line.author,
                time_ms: ms(line.time_ms),
            });
            index.insert(sha, i);
            i
        };
        out.push(Some(i));
    }
    to_value(&GitBlame {
        commits,
        lines: out,
    })
}

pub fn block_history(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: GitBlockHistoryParams = params(raw)?;
    if p.end < p.start {
        return Err(invalid_field(
            "end",
            "end is the block's last line: not before start",
        ));
    }
    let rel = parse_path(call, &p.path)?;
    let repo = needs_repo(call)?;
    let (abs, text) = text_now(call, &rel, p.text)?;
    if p.end as usize >= lines_in(&text).max(1) {
        return Err(invalid_field(
            "end",
            "the block ends after the file's last line",
        ));
    }
    let request = cancellable(call)?;
    let value = call.invoke_mapping(
        &Command::VcsBlockHistory {
            request,
            path: abs,
            text,
            lines: (p.start, p.end),
        },
        |_| call.cancelled().then(cancelled),
    )?;
    if call.cancelled() {
        return Err(cancelled());
    }
    let history: BlockHistory = serde_json::from_value(value).map_err(|_| internal())?;
    let email = config(call, &repo, ConfigKey::UserEmail);
    let limit = usize::try_from(call.sup.limits.max_block_revisions).unwrap_or(usize::MAX);
    let truncated = history.revisions.len() > limit;
    let revisions = history
        .revisions
        .into_iter()
        .take(limit)
        .map(|r| BlockRevision {
            mine: crate::git::outgoing::is_mine(&r.email, email.as_deref()),
            path: project_rel(call, &repo, &r.path),
            sha: r.id.to_ascii_lowercase(),
            short: r.short_id,
            summary: r.summary,
            author: r.author,
            time_ms: ms(r.time_ms),
            before: r.before,
            after: r.after,
            before_line: r.before_line,
            after_line: r.after_line,
        })
        .collect();
    to_value(&GitBlockHistory {
        head_lines: history.head_lines.map(|(a, b)| [a, b]),
        revisions,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_is_the_position_of_the_next_commit_and_nothing_else() {
        assert_eq!(skip_of(&cursor_of(50)), Some(50));
        assert_eq!(skip_of("o0"), Some(0));
        for bad in ["", "o", "50", "o-1", "o1e3", "o1234567890", "x50", "o 5"] {
            assert_eq!(skip_of(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn revisions_are_head_or_hexadecimal_ids() {
        assert_eq!(rev("ref", "HEAD").unwrap(), Rev::Head);
        assert_eq!(
            rev("ref", "ABCDEF1").unwrap(),
            Rev::Commit("abcdef1".into())
        );
        for bad in [
            "head",
            "main",
            "HEAD~1",
            "@{u}",
            "--all",
            "-n1",
            "abc",
            "abcdef1..HEAD",
            "v1.0",
            "",
        ] {
            let e = rev("ref", bad).unwrap_err();
            assert_eq!(e.code, ErrorCode::InvalidParams, "{bad:?}");
        }
        assert!(matches!(to_side("now"), Ok(To::Now)));
        assert!(to_side("NOW").is_err());
    }

    #[test]
    fn names_on_commits_say_what_they_are() {
        let refs = refs_of(vec![
            "HEAD".into(),
            "main".into(),
            "origin/main".into(),
            "tag: v1.0".into(),
        ]);
        let kinds: Vec<(&str, RefKind)> = refs.iter().map(|r| (r.name.as_str(), r.kind)).collect();
        assert_eq!(
            kinds,
            [
                ("HEAD", RefKind::Head),
                ("main", RefKind::Branch),
                ("origin/main", RefKind::Branch),
                ("v1.0", RefKind::Tag),
            ]
        );
    }

    #[test]
    fn a_text_is_binary_by_a_nul_in_its_first_bytes() {
        assert!(looks_binary("BIN\0x", 8192));
        assert!(!looks_binary("plain text\n", 8192));
        assert!(!looks_binary("abc\0", 3));
    }

    #[test]
    fn filters_are_short_texts_without_control_characters() {
        assert_eq!(filter("text", None).unwrap(), None);
        assert_eq!(
            filter("text", Some("fix".into())).unwrap().as_deref(),
            Some("fix")
        );
        for bad in [String::new(), "a\nb".into(), "x".repeat(201)] {
            assert!(filter("text", Some(bad)).is_err());
        }
        assert!(filter("text", Some("é".repeat(200))).is_ok());
    }
}
