//! The pull (D65: only a fast-forward, after a fetch): the current branch moves to its upstream's remote-tracking
//! branch as of the last fetch — the page's `git.fetch` or the person's own. No network: what came is already in the
//! repository. Merging, rebasing and conflicts stay in the terminal.
//!
//! [`plan`] decides, with guarded reads only, in this order: no merge, rebase, cherry-pick or revert in progress
//! (`operation`); a branch (`detached`); an upstream that was fetched (`no-upstream`); no commit of the branch's own
//! that the upstream lacks (`diverged`); then the files the fast-forward writes — at most `limits.maxGitPaths`
//! (`too-many-files`), none going through a filter of the repository by the attributes of now or of what comes
//! (`filter`: the guarded git runs no filter, so Git LFS would leave pointers), and each still HEAD's version on
//! disk and in the index — not changed, staged, new, ignored or deleted (`local-changes`). Up to date is not a
//! refusal. A secret by its name comes in as any file: git writes what was committed, the page writes nothing of
//! its own (secrets stay read-only in the editor).
//!
//! [`forward`] is `git merge --ff-only <the upstream's commit>` with the guard (no hook: `post-merge`,
//! `reference-transaction`; no filter) and `-c` values that keep the person's configuration from turning it into
//! something else: no signature check (`merge.verifySignatures`), no stash (`merge.autoStash`), fast-forward only
//! (`merge.ff`). git checks the working tree once more as it writes; what it refuses maps to the same reasons.
//!
//! Both run at the top of the working tree ([`Tree`]): a project may be a folder inside a larger repository, and
//! the paths of `diff-tree`, `status`, `check-attr` and git's own refusals are the repository's. The checks cover
//! every file the fast-forward writes, also outside the project; the page is told the project's paths and how many
//! others there are (`outside`).

use super::{Git, GitError, records};
use crate::policy::paths;
use devtab_companion_api::command::{Arg, InFolder};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use serde_json::json;
use std::path::{Path, PathBuf};

/// Most paths of `local-changes` the page is told.
pub const MAX_PATHS_TOLD: usize = 100;

/// What a fast-forward would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The current branch (short name).
    pub branch: String,
    /// Its upstream as git names it (`origin/main`).
    pub upstream: String,
    /// HEAD now.
    pub old: String,
    /// The upstream's commit, where HEAD goes.
    pub new: String,
    /// The commits that come.
    pub pulled: u32,
    /// The paths the fast-forward writes or deletes, the repository's (relative to the top of the working tree).
    pub paths: Vec<String>,
}

/// Where the project is in its repository: git at the top of the working tree, and the way from the repository's
/// paths to the project's — as the git history takes it (`api::git_history`): the path joined to the top, then
/// relative to the project's root (`paths::repo_path_to_rel`). The branches' writes use it too (`branch::Repo`).
#[derive(Debug, Clone)]
pub struct Tree {
    /// git whose working directory is the top of the working tree.
    pub git: Git,
    /// The top of the working tree, canonical.
    top: PathBuf,
    /// The project's root, canonical: the top or a folder inside it.
    root: PathBuf,
}

impl Tree {
    /// The working tree of the project whose git is `git` (its working directory the project's root).
    pub fn open(git: &Git) -> Result<Self, GitError> {
        let out = git.guarded(&["rev-parse", "--show-toplevel"], None, None)?;
        let top = String::from_utf8_lossy(&out)
            .trim_end_matches(['\n', '\r'])
            .to_owned();
        if top.is_empty() {
            return Err(GitError::Start);
        }
        let top =
            devtab_companion_api::platform::canonicalize(&top).map_err(|_| GitError::Start)?;
        if !git.root.starts_with(&top) {
            return Err(GitError::Start);
        }
        Ok(Self {
            git: git.at(top.clone()),
            top,
            root: git.root.clone(),
        })
    }

    /// A path of the repository as the project's; `None` outside the project (or one the API cannot name).
    pub fn project_path(&self, repo_path: &str) -> Option<String> {
        paths::repo_path_to_rel(&self.top, &self.root, repo_path)
    }

    /// The project's paths among `repo_paths` (as the project's, at most [`MAX_PATHS_TOLD`]) and how many are not
    /// the project's.
    pub fn split(&self, repo_paths: &[String]) -> (Vec<String>, u32) {
        let mut inside = Vec::new();
        let mut outside = 0u32;
        for p in repo_paths {
            match self.project_path(p) {
                Some(p) if inside.len() < MAX_PATHS_TOLD => inside.push(p),
                Some(_) => {}
                None => outside = outside.saturating_add(1),
            }
        }
        (inside, outside)
    }
}

/// Why [`plan`] or [`forward`] did not give a plan or a fast-forward.
#[derive(Debug)]
pub enum PullError {
    /// The page's answer (`pull-unavailable`, `index-locked`).
    Api(ErrorBody),
    Git(GitError),
}

impl From<GitError> for PullError {
    fn from(e: GitError) -> Self {
        Self::Git(e)
    }
}

impl From<ErrorBody> for PullError {
    fn from(e: ErrorBody) -> Self {
        Self::Api(e)
    }
}

/// The pull to run in a terminal, in the project's folder: `git -C <folder> pull --ff-only`, or for a branch that
/// diverged `git -C <folder> pull` (merge or rebase, as the person chooses there); `None` when the folder cannot be
/// written for this system's shells.
pub fn terminal_command(folder: &InFolder, reason: &str) -> Option<String> {
    if reason == "diverged" {
        folder.git(&[Arg::Word("pull")])
    } else {
        folder.git(&[Arg::Word("pull"), Arg::Word("--ff-only")])
    }
}

/// `pull-unavailable`: nothing was changed. `changes`, for `local-changes`: the project's paths and how many others.
pub fn unavailable(
    reason: &str,
    folder: &InFolder,
    changes: Option<(Vec<String>, u32)>,
) -> ErrorBody {
    let message = match reason {
        "detached" => {
            "HEAD is detached: there is no branch to pull into; check a branch out in a terminal"
        }
        "no-upstream" => {
            "the branch has no upstream, or it was never fetched; check for new commits first, or set the upstream \
             in a terminal"
        }
        "diverged" => {
            "the branch has commits of its own that its upstream does not have, so it cannot be fast-forwarded; \
             merge or rebase in a terminal"
        }
        "local-changes" => {
            "files that the pull would overwrite are changed, staged, new, ignored or deleted on disk; commit or \
             discard them, or pull in a terminal"
        }
        "operation" => {
            "a merge, rebase, cherry-pick or revert is in progress; finish it in a terminal"
        }
        "filter" => {
            "an incoming file goes through a filter of the repository (such as Git LFS), which the companion does \
             not run; pull in a terminal"
        }
        "too-many-files" => "too many files come with this pull for the page; pull in a terminal",
        _ => "the branch cannot be fast-forwarded here; pull in a terminal",
    };
    let mut data = json!({"reason": reason, "command": terminal_command(folder, reason)});
    if let Some((mut paths, outside)) = changes {
        paths.truncate(MAX_PATHS_TOLD);
        data["paths"] = json!(paths);
        data["outside"] = json!(outside);
    }
    ErrorBody::new(ErrorCode::PullUnavailable, message).with_data(data)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

fn count(git: &Git, range: &str) -> Result<u32, GitError> {
    let out = git.guarded(&["rev-list", "--count", range, "--"], None, None)?;
    Ok(text(&out).parse().unwrap_or(0))
}

/// What the fast-forward does: `Ok(None)` when the branch has every commit of its upstream already (`Plan` with
/// nothing to do is not built: the caller answers `pulled: 0`). `folder` for the commands of the
/// refusals.
pub fn plan(
    tree: &Tree,
    git_dir: &Path,
    folder: &InFolder,
    max_paths: u64,
) -> Result<Result<Plan, UpToDate>, PullError> {
    let git = &tree.git;
    if super::operation_in_progress(git_dir).is_some() {
        return Err(unavailable("operation", folder, None).into());
    }
    let head_ref = git.guarded_output(&["symbolic-ref", "-q", "HEAD"], None, None)?;
    if !head_ref.ok() {
        if head_ref.code == Some(1) && head_ref.stopped.is_none() {
            return Err(unavailable("detached", folder, None).into());
        }
        return Err(GitError::Failed(Box::new(head_ref)).into());
    }
    let Some(branch) = text(&head_ref.stdout)
        .strip_prefix("refs/heads/")
        .map(str::to_owned)
    else {
        return Err(unavailable("detached", folder, None).into());
    };
    let Some(old) = git.head()? else {
        return Err(unavailable("no-upstream", folder, None).into());
    };
    // `@{upstream}` names the current branch's remote-tracking branch; it does not resolve when there is no
    // upstream or it was never fetched.
    let spec = "@{upstream}".to_owned();
    let new = git.guarded_output(
        &["rev-parse", "--verify", "-q", &format!("{spec}^{{commit}}")],
        None,
        None,
    )?;
    if !new.ok() {
        return Err(unavailable("no-upstream", folder, None).into());
    }
    let new = text(&new.stdout);
    let upstream = git.guarded_output(&["rev-parse", "--abbrev-ref", &spec], None, None)?;
    let upstream = if upstream.ok() {
        text(&upstream.stdout)
    } else {
        return Err(unavailable("no-upstream", folder, None).into());
    };
    if count(git, &format!("{new}..{old}"))? > 0 {
        return Err(unavailable("diverged", folder, None).into());
    }
    let pulled = count(git, &format!("{old}..{new}"))?;
    if pulled == 0 {
        return Ok(Err(UpToDate {
            branch,
            upstream,
            head: old,
        }));
    }
    let paths: Vec<String> = records(&git.guarded(
        &[
            "diff-tree",
            "-r",
            "-z",
            "--name-only",
            "--no-renames",
            "--no-commit-id",
            &old,
            &new,
        ],
        None,
        None,
    )?)
    .map(|r| String::from_utf8_lossy(r).into_owned())
    .collect();
    if paths.len() as u64 > max_paths {
        return Err(unavailable("too-many-files", folder, None).into());
    }
    if filtered(git, &paths, &new)? {
        return Err(unavailable("filter", folder, None).into());
    }
    let changed = local_changes(git, &paths)?;
    if !changed.is_empty() {
        return Err(unavailable("local-changes", folder, Some(tree.split(&changed))).into());
    }
    Ok(Ok(Plan {
        branch,
        upstream,
        old,
        new,
        pulled,
        paths,
    }))
}

/// The branch had every commit of its upstream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpToDate {
    pub branch: String,
    pub upstream: String,
    pub head: String,
}

/// Whether a filter attribute applies to any of `paths`, by the attributes of the working tree now and — where git
/// can read them from a commit (`check-attr --source`, git 2.40) — by those of `new`. `check-attr` reads attributes
/// and runs nothing.
pub(crate) fn filtered(git: &Git, paths: &[String], new: &str) -> Result<bool, GitError> {
    let set = |out: &[u8]| {
        let fields: Vec<&[u8]> = records(out).collect();
        fields
            .chunks(3)
            .any(|f| f.len() == 3 && f[2] != b"unspecified" && f[2] != b"unset")
    };
    // The paths on standard input, NUL after each: one run however many there are.
    let mut input = Vec::new();
    for p in paths {
        input.extend_from_slice(p.as_bytes());
        input.push(0);
    }
    if set(&git.guarded(
        &["check-attr", "-z", "--stdin", "filter"],
        None,
        Some(input.clone()),
    )?) {
        return Ok(true);
    }
    let source = format!("--source={new}");
    let out = git.guarded_output(
        &["check-attr", "-z", "--stdin", &source, "filter"],
        None,
        Some(input),
    )?;
    if out.ok() {
        return Ok(set(&out.stdout));
    }
    // An older git without `--source` (Apple's 2.39 of Xcode 16): any `.gitattributes` of `new` that names a filter
    // decides, read as text — wider than git's own matching, never narrower.
    let listed = git.guarded(&["ls-tree", "-r", "-z", "--name-only", new], None, None)?;
    for name in records(&listed) {
        if name != b".gitattributes" && !name.ends_with(b"/.gitattributes") {
            continue;
        }
        let spec = format!("{new}:{}", String::from_utf8_lossy(name));
        let text = git.guarded(&["cat-file", "blob", &spec], None, None)?;
        if text.windows(7).any(|w| w == b"filter=") {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The paths among `paths` that are not HEAD's version on disk and in the index: changed, staged, new, ignored or
/// deleted (`status` of those paths only, ignored files included).
pub(crate) fn local_changes(git: &Git, paths: &[String]) -> Result<Vec<String>, GitError> {
    let out = git.guarded_paths(
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--ignored=matching",
        ],
        paths,
        None,
    )?;
    // A folder that is ignored or new as a whole comes as `folder/`: the paths of `paths` under it are the ones.
    let shown: Vec<String> = records(&out)
        .filter_map(|r| r.get(3..))
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    Ok(paths
        .iter()
        .filter(|p| {
            shown
                .iter()
                .any(|s| s == *p || (s.ends_with('/') && p.starts_with(s.as_str())))
        })
        .cloned()
        .collect())
}

/// The `-c` values a fast-forward runs with on top of the guard.
const FORWARD_CONFIG: &[&str] = &[
    "merge.verifySignatures=false",
    "merge.autoStash=false",
    "merge.ff=only",
];

/// The arguments of the fast-forward (after the guard, which [`Git::guarded_output`] puts first).
pub fn forward_args(new: &str) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    for c in FORWARD_CONFIG {
        a.push("-c".into());
        a.push((*c).into());
    }
    a.extend(
        ["merge", "--ff-only", "--no-stat", "--quiet", new]
            .iter()
            .map(|s| (*s).to_owned()),
    );
    a
}

/// Fast-forwards to `plan.new`; `folder` for the commands of a refusal.
pub fn forward(tree: &Tree, plan: &Plan, folder: &InFolder) -> Result<(), PullError> {
    let args = forward_args(&plan.new);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = tree.git.guarded_output(&args, None, None)?;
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
        return Err(unavailable("local-changes", folder, Some(tree.split(&paths))).into());
    }
    if lower.contains(".lock")
        && (lower.contains("file exists") || lower.contains("unable to create"))
    {
        return Err(super::errors::index_locked().into());
    }
    if lower.contains("not possible to fast-forward") {
        return Err(unavailable("diverged", folder, None).into());
    }
    Err(GitError::Failed(Box::new(out)).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fast_forward_only_fast_forwards_and_checks_no_signature() {
        let a = forward_args(&"a".repeat(40));
        let merge = a.iter().position(|x| x == "merge").unwrap();
        assert!(a[merge..].contains(&"--ff-only".to_owned()));
        for never in [
            "--no-ff",
            "--squash",
            "--no-verify",
            "--autostash",
            "--rebase",
            "-s",
            "-X",
        ] {
            assert!(!a.iter().any(|x| x == never), "{never} in {a:?}");
        }
        for c in FORWARD_CONFIG {
            let i = a.iter().position(|x| x == c).unwrap();
            assert_eq!(a[i - 1], "-c");
            assert!(i < merge);
        }
        assert_eq!(a.last().unwrap(), &"a".repeat(40));
    }

    #[test]
    fn refusals_name_a_pull_for_the_terminal() {
        use devtab_companion_api::command::Form;
        let folder = InFolder::new(Form::Unix, Path::new("/h"), Path::new("/h/r"));
        let e = unavailable("diverged", &folder, None);
        assert_eq!(e.code, ErrorCode::PullUnavailable);
        let data = e.data.unwrap();
        assert_eq!(data["command"], "git -C ~/r pull");
        assert!(data.get("paths").is_none());
        let many: Vec<String> = (0..150).map(|i| format!("f{i}.txt")).collect();
        let e = unavailable("local-changes", &folder, Some((many, 3)));
        let data = e.data.unwrap();
        assert_eq!(data["command"], "git -C ~/r pull --ff-only");
        assert_eq!(data["paths"].as_array().unwrap().len(), MAX_PATHS_TOLD);
        assert_eq!(data["outside"], 3);
        for reason in [
            "detached",
            "no-upstream",
            "diverged",
            "local-changes",
            "operation",
            "filter",
            "too-many-files",
        ] {
            assert!(
                ErrorCode::PullUnavailable
                    .description()
                    .contains(&format!("`{reason}`")),
                "{reason}"
            );
        }
    }
}
