//! The companion's own git (§3.4 (R), §6): the server stays restricted, and the git writes of a writable project
//! are made by the supervisor running the person's git as a program, with the environment of `env::compose`.
//!
//! Two ways to run it:
//!
//! - **full** — the person's whole configuration, as in their terminal: only `add` into the temporary index, the
//!   commit itself, `git hook run` of `devtab doctor --commit` (filters, fsmonitor, hooks and signing run there,
//!   as they would in a terminal) and the push (`pre-push`, `core.sshCommand`, the credential helper); a fetch is
//!   guarded, with the person's credentials only (`core.sshCommand`, the credential helper) and no hook;
//! - **guarded** — everything else (`read-tree`, `apply --cached`, `write-tree`, `rev-parse`, `ls-tree`, `reset`,
//!   `branch -r --contains`, `log` with an explicit format, `checkout` of a deleted file, the fast-forward of a
//!   pull, `switch` and `branch` of the branches' changes): with the `-c` options of
//!   the server's restricted git and more (S12) — fsmonitor off, hooks in a folder that cannot exist, the clean,
//!   smudge and process filters and config-defined hooks the repository names emptied, every signature verifier
//!   pointed at a program that cannot exist, no external diff, no automatic gc — so that nothing a repository's
//!   configuration names runs.
//!
//! Modules: `run` (process group, limit, cancel, streaming), `patch` (the patch HEAD → disk of chosen hunks),
//! `tempindex` (the commit's index in the supervisor's own folder), `commit`, `realindex` (the person's index after a
//! commit), `undo`, `rollback`, `errors` (git's failures as the API's codes), `messages` (recent commit messages);
//! for a push (§6.9): `push` (where it goes, its run, its failures), `outgoing` (what it would send), `allow` (the
//! person's permissions), `redact` (credentials out of git's output); `fetch` (the page's "Check for new commits":
//! only where a push may go, no hook) and `pull` (a fast-forward to what was fetched, guarded) (D65); `branch`
//! (switching, making, renaming and deleting local branches, guarded) (D73).

pub mod allow;
pub mod branch;
pub mod commit;
pub mod errors;
pub mod fetch;
pub mod messages;
pub mod outgoing;
pub mod patch;
pub mod pull;
pub mod push;
pub mod realindex;
pub mod redact;
pub mod rollback;
pub mod run;
pub mod tempindex;
pub mod undo;

use crate::clock::Clock;
use run::{Output, Spec};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// The limit of a guarded call.
pub const GUARDED_LIMIT: Duration = Duration::from_secs(60);

/// Most bytes kept of a guarded call's stdout (a blob of a text file, a list of paths).
const GUARDED_KEEP: usize = 64 << 20;

/// The `-c` options of the server's restricted git (`ide-vcs/src/cli.rs`, `RESTRICTED_CONFIG`) that do not name a
/// path, plus what a write needs on top: no automatic gc or maintenance, no untracked cache, no pager.
const GUARD: &[&str] = &[
    "core.fsmonitor=false",
    "diff.autoRefreshIndex=false",
    "hook.post-index-change.enabled=false",
    "diff.external=",
    "core.attributesFile=",
    "submodule.recurse=false",
    "log.showSignature=false",
    "gc.auto=0",
    "maintenance.auto=false",
    "core.untrackedCache=false",
    "core.quotepath=off",
    "color.ui=false",
    "core.pager=cat",
];

/// The keys that name a signature verifier (`gpg.openpgp.program` is an alias of `gpg.program`).
const VERIFIERS: &[&str] = &[
    "gpg.program",
    "gpg.openpgp.program",
    "gpg.ssh.program",
    "gpg.x509.program",
];

/// Why a run of git did not give what was needed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitError {
    /// git could not be started at all.
    Start,
    /// git ran and failed; its output is kept for the classification of errors (never journaled).
    Failed(Box<Output>),
}

/// The person's git for one project.
#[derive(Debug, Clone)]
pub struct Git {
    pub program: PathBuf,
    /// The canonical project root: the working directory of every run.
    pub root: PathBuf,
    /// The composed environment.
    pub env: Vec<(String, String)>,
    /// The guard's `-c` options for this repository.
    guard: Vec<OsString>,
    /// The supervisor's clock: the time limits of the runs are on it.
    clock: Arc<dyn Clock>,
}

/// A program path git cannot run: nothing exists below a regular file (the supervisor's own executable).
fn no_program(name: &str) -> Option<OsString> {
    let exe = std::env::current_exe().ok()?;
    exe.is_absolute().then(|| exe.join(name).into_os_string())
}

// The keys are lowercased before the comparison; they are config keys, not file names.
#[allow(clippy::case_sensitive_file_extension_comparisons)]
/// `-c key=` overrides for every clean, smudge and process filter and config-defined hook that `config --list -z`
/// names (an empty value turns each off; `required` becomes false).
pub fn overrides_from(config: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    for record in config.split(|b| *b == 0) {
        let key = record.split(|b| *b == b'\n').next().unwrap_or_default();
        let Ok(key) = std::str::from_utf8(key) else {
            continue;
        };
        if key.contains('=') || key.chars().any(char::is_control) {
            continue;
        }
        let lower = key.to_ascii_lowercase();
        if lower.starts_with("filter.") {
            if lower.ends_with(".clean")
                || lower.ends_with(".smudge")
                || lower.ends_with(".process")
            {
                out.push(format!("{key}="));
            } else if lower.ends_with(".required") {
                out.push(format!("{key}=false"));
            }
        } else if lower.starts_with("hook.") && lower.ends_with(".command") {
            let name = &key[..key.len() - ".command".len()];
            out.push(format!("{key}="));
            out.push(format!("{name}.enabled=false"));
        }
    }
    out
}

impl Git {
    /// The git of `root` with the environment `env`, its time limits on `clock`; reads the repository's
    /// configuration (guarded, which runs nothing) to empty its filters.
    pub fn new(
        program: PathBuf,
        root: PathBuf,
        env: Vec<(String, String)>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, GitError> {
        let mut guard: Vec<OsString> = Vec::new();
        for g in GUARD {
            guard.push("-c".into());
            guard.push((*g).into());
        }
        let hooks = no_program("no-hooks").ok_or(GitError::Start)?;
        let mut hooks_path = OsString::from("core.hooksPath=");
        hooks_path.push(&hooks);
        guard.push("-c".into());
        guard.push(hooks_path);
        let verifier = no_program("no-program").ok_or(GitError::Start)?;
        for key in VERIFIERS {
            let mut setting = OsString::from(format!("{key}="));
            setting.push(&verifier);
            guard.push("-c".into());
            guard.push(setting);
        }
        let mut git = Self {
            program,
            root,
            env,
            guard,
            clock,
        };
        let config = git.guarded(&["config", "--null", "--list"], None, None)?;
        for o in overrides_from(&config) {
            git.guard.push("-c".into());
            git.guard.push(o.into());
        }
        Ok(git)
    }

    fn env_with(&self, index: Option<&Path>, guarded: bool) -> Vec<(String, String)> {
        let mut env = self.env.clone();
        if guarded {
            // Git's own messages in English (they are parsed), no lazy fetch of missing objects, no optional
            // locks.
            env.push(("LC_ALL".into(), "C".into()));
            env.push(("GIT_NO_LAZY_FETCH".into(), "1".into()));
            env.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
        }
        if let Some(index) = index {
            env.push((
                "GIT_INDEX_FILE".into(),
                index.to_string_lossy().into_owned(),
            ));
        }
        env
    }

    /// A guarded run: its whole output.
    pub fn guarded_output(
        &self,
        args: &[&str],
        index: Option<&Path>,
        stdin: Option<Vec<u8>>,
    ) -> Result<Output, GitError> {
        let mut all: Vec<OsString> = self.guard.clone();
        all.push("--literal-pathspecs".into());
        all.extend(args.iter().map(OsString::from));
        let env = self.env_with(index, true);
        let spec = Spec {
            args: all,
            env: &env,
            cwd: &self.root,
            stdin,
            limit: GUARDED_LIMIT,
            cancel: None,
            keep: GUARDED_KEEP,
            session: false,
            clock: self.clock.as_ref(),
        };
        run::run(&self.program, &spec, &mut |_| {}).map_err(|_| GitError::Start)
    }

    /// A guarded run that must succeed: its stdout.
    pub fn guarded(
        &self,
        args: &[&str],
        index: Option<&Path>,
        stdin: Option<Vec<u8>>,
    ) -> Result<Vec<u8>, GitError> {
        let out = self.guarded_output(args, index, stdin)?;
        if out.ok() {
            Ok(out.stdout)
        } else {
            Err(GitError::Failed(Box::new(out)))
        }
    }

    /// The same with paths after `--`, in batches that keep the command line short: at most
    /// [`PATHS_PER_RUN_BYTES`] of paths, or [`PATHS_PER_RUN`] of them, a run.
    pub fn guarded_paths(
        &self,
        args: &[&str],
        paths: &[String],
        index: Option<&Path>,
    ) -> Result<Vec<u8>, GitError> {
        let mut out = Vec::new();
        for batch in path_batches(paths) {
            let mut all: Vec<&str> = args.to_vec();
            all.push("--");
            all.extend(batch.iter().map(String::as_str));
            out.extend(self.guarded(&all, index, None)?);
        }
        Ok(out)
    }

    /// A run with the person's whole configuration (`add`, `commit`, `hook run`), streamed to `on_output`. Nothing
    /// is added to `args`.
    // The run's whole description; a struct would only rename these.
    #[allow(clippy::too_many_arguments)]
    pub fn full(
        &self,
        args: &[&OsStr],
        index: Option<&Path>,
        stdin: Option<Vec<u8>>,
        limit: Duration,
        cancel: Option<&AtomicBool>,
        keep: usize,
        on_output: &mut dyn FnMut(&[u8]),
    ) -> Result<Output, GitError> {
        // No `--literal-pathspecs` here: git would export it to the hooks, and a hook's own `git add '*.ts'` would
        // stop matching. The caller passes it where it adds paths.
        let all: Vec<OsString> = args.iter().map(|a| a.to_os_string()).collect();
        let env = self.env_with(index, false);
        let spec = Spec {
            args: all,
            env: &env,
            cwd: &self.root,
            stdin,
            limit,
            cancel,
            keep,
            session: false,
            clock: self.clock.as_ref(),
        };
        run::run(&self.program, &spec, on_output).map_err(|_| GitError::Start)
    }

    /// A push with the person's whole configuration (the `pre-push` hook, `core.sshCommand`, the credential
    /// helper), in a session of its own without a terminal, git's own messages in English (`LC_MESSAGES=C`; they
    /// are parsed, and `LC_CTYPE` stays the person's), streamed to `on_output`. Nothing is added to `args`.
    pub fn push_run(
        &self,
        args: &[OsString],
        limit: Duration,
        cancel: Option<&AtomicBool>,
        keep: usize,
        on_output: &mut dyn FnMut(&[u8]),
    ) -> Result<Output, GitError> {
        let mut env = self.env_with(None, false);
        env.retain(|(k, _)| k != "LC_MESSAGES");
        env.push(("LC_MESSAGES".into(), "C".into()));
        let spec = Spec {
            args: args.to_vec(),
            env: &env,
            cwd: &self.root,
            stdin: None,
            limit,
            cancel,
            keep,
            session: true,
            clock: self.clock.as_ref(),
        };
        run::run(&self.program, &spec, on_output).map_err(|_| GitError::Start)
    }

    /// A fetch: the guard first (no hook, filter or signature verifier the configuration names runs), with the
    /// person's credentials (the credential helper, `core.sshCommand`, the ssh agent), in a session of its own
    /// without a terminal, git's own messages in English (they are parsed). Nothing is added to `args` but the guard.
    pub fn fetch_run(
        &self,
        args: &[String],
        limit: Duration,
        cancel: Option<&AtomicBool>,
        keep: usize,
    ) -> Result<Output, GitError> {
        let mut all: Vec<OsString> = self.guard.clone();
        all.extend(args.iter().map(OsString::from));
        let env = self.env_with(None, true);
        let spec = Spec {
            args: all,
            env: &env,
            cwd: &self.root,
            stdin: None,
            limit,
            cancel,
            keep,
            session: true,
            clock: self.clock.as_ref(),
        };
        run::run(&self.program, &spec, &mut |_| {}).map_err(|_| GitError::Start)
    }

    /// The same git with another working directory (the top of the working tree, for paths of the repository).
    #[must_use]
    pub fn at(&self, root: PathBuf) -> Self {
        Self {
            root,
            ..self.clone()
        }
    }

    /// `rev-parse --verify -q HEAD^{commit}`: the commit HEAD names, `None` on an unborn branch.
    pub fn head(&self) -> Result<Option<String>, GitError> {
        let out = self.guarded_output(
            &["rev-parse", "--verify", "-q", "HEAD^{commit}"],
            None,
            None,
        )?;
        if out.ok() {
            Ok(Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()))
        } else if out.code == Some(1) && out.stopped.is_none() {
            Ok(None)
        } else {
            Err(GitError::Failed(Box::new(out)))
        }
    }

    /// A value of the person's configuration (`config --get`, which reads files and runs nothing; without the
    /// guard, whose own `-c` values would answer instead). `path` expands `~/` as git does for paths.
    pub fn config_get(&self, key: &str, path: bool) -> Result<Option<String>, GitError> {
        let mut args: Vec<OsString> = vec!["config".into()];
        if path {
            args.push("--type=path".into());
        }
        args.push("--get".into());
        args.push(key.into());
        let env = self.env_with(None, true);
        let spec = Spec {
            args,
            env: &env,
            cwd: &self.root,
            stdin: None,
            limit: GUARDED_LIMIT,
            cancel: None,
            keep: 1 << 20,
            session: false,
            clock: self.clock.as_ref(),
        };
        let out = run::run(&self.program, &spec, &mut |_| {}).map_err(|_| GitError::Start)?;
        match out.code {
            Some(0) => Ok(Some(
                String::from_utf8_lossy(&out.stdout)
                    .trim_end_matches('\n')
                    .to_owned(),
            )),
            Some(1) => Ok(None),
            _ => Err(GitError::Failed(Box::new(out))),
        }
    }

    /// The folder of the hooks git runs: `core.hooksPath` (relative to the top of the working tree, where git runs
    /// hooks: above the root when the project is a folder inside a larger repository), else the common git folder's
    /// `hooks`.
    pub fn hooks_dir(&self) -> Result<PathBuf, GitError> {
        if let Some(value) = self.config_get("core.hooksPath", true)?
            && !value.is_empty()
        {
            let p = PathBuf::from(&value);
            if p.is_absolute() {
                return Ok(p);
            }
            let out = self.guarded(&["rev-parse", "--show-toplevel"], None, None)?;
            let top = String::from_utf8_lossy(&out)
                .trim_end_matches(['\n', '\r'])
                .to_owned();
            if top.is_empty() {
                return Err(GitError::Start);
            }
            return Ok(PathBuf::from(top).join(p));
        }
        let out = self.guarded(
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            None,
            None,
        )?;
        Ok(PathBuf::from(String::from_utf8_lossy(&out).trim()).join("hooks"))
    }

    /// The hooks of [`errors::COMMIT_HOOKS`] present in the hooks folder: regular executable files (`lstat`).
    pub fn commit_hooks(&self) -> Vec<String> {
        let Ok(dir) = self.hooks_dir() else {
            return Vec::new();
        };
        errors::COMMIT_HOOKS
            .iter()
            .filter(|h| {
                let hook = dir.join(h);
                std::fs::metadata(&hook).is_ok_and(|m| crate::sys::runs_as_hook(&hook, &m))
            })
            .map(|h| (*h).to_owned())
            .collect()
    }

    /// The git folder of the repository (`rev-parse --absolute-git-dir`).
    pub fn git_dir(&self) -> Result<PathBuf, GitError> {
        let out = self.guarded(&["rev-parse", "--absolute-git-dir"], None, None)?;
        Ok(PathBuf::from(String::from_utf8_lossy(&out).trim()))
    }
}

/// A merge, rebase, cherry-pick or revert in progress in the git folder `git_dir`: the person finishes it in a
/// terminal.
pub fn operation_in_progress(git_dir: &Path) -> Option<&'static str> {
    [
        ("MERGE_HEAD", "merge"),
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
    ]
    .into_iter()
    .find(|(f, _)| std::fs::symlink_metadata(git_dir.join(f)).is_ok())
    .map(|(_, op)| op)
}

/// Bytes of paths in one run of [`Git::guarded_paths`]: well under Windows' 32 767 characters of a command line.
pub const PATHS_PER_RUN_BYTES: usize = 16_000;
/// Paths in one run of [`Git::guarded_paths`].
pub const PATHS_PER_RUN: usize = 1000;

/// `paths` in batches of at most [`PATHS_PER_RUN_BYTES`] (each path counted with a separator) and
/// [`PATHS_PER_RUN`]; a single longer path is a batch of its own.
pub fn path_batches(paths: &[String]) -> Vec<&[String]> {
    let mut batches = Vec::new();
    let (mut start, mut bytes) = (0, 0);
    for (i, p) in paths.iter().enumerate() {
        let len = p.len() + 1;
        if i > start && (bytes + len > PATHS_PER_RUN_BYTES || i - start >= PATHS_PER_RUN) {
            batches.push(&paths[start..i]);
            start = i;
            bytes = 0;
        }
        bytes += len;
    }
    if start < paths.len() {
        batches.push(&paths[start..]);
    }
    batches
}

/// Splits NUL-terminated records.
pub fn records(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|b| *b == 0).filter(|r| !r.is_empty())
}

/// One entry of `ls-tree -z` or `ls-files -s -z`: mode, object id, path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub mode: String,
    pub oid: String,
    pub path: String,
    /// The stage of an index entry (0 unless the path is in conflict).
    pub stage: u8,
}

/// Parses `ls-tree -z` (`<mode> <type> <oid>\t<path>`) or `ls-files -s -z` (`<mode> <oid> <stage>\t<path>`).
pub fn parse_entries(bytes: &[u8], ls_files: bool) -> Vec<Entry> {
    records(bytes)
        .filter_map(|r| {
            let text = std::str::from_utf8(r).ok()?;
            let (meta, path) = text.split_once('\t')?;
            let mut parts = meta.split(' ');
            let mode = parts.next()?.to_owned();
            let (oid, stage) = if ls_files {
                let oid = parts.next()?.to_owned();
                (oid, parts.next()?.parse().ok()?)
            } else {
                let _kind = parts.next()?;
                (parts.next()?.to_owned(), 0)
            };
            Some(Entry {
                mode,
                oid,
                path: path.to_owned(),
                stage,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_go_in_batches_by_their_bytes_and_their_number() {
        let short: Vec<String> = (0..2500).map(|i| format!("f{i:04}")).collect();
        let batches = path_batches(&short);
        assert_eq!(
            batches.iter().map(|b| b.len()).collect::<Vec<_>>(),
            [1000, 1000, 500]
        );
        let long: Vec<String> = (0..10)
            .map(|i| format!("{i}{}", "x".repeat(3999)))
            .collect();
        let batches = path_batches(&long);
        assert_eq!(
            batches.iter().map(|b| b.len()).collect::<Vec<_>>(),
            [3, 3, 3, 1]
        );
        assert_eq!(batches.concat(), long);
        let huge = vec!["y".repeat(20_000), "z".into()];
        assert_eq!(path_batches(&huge).len(), 2);
        assert!(path_batches(&[]).is_empty());
    }

    #[test]
    fn filters_and_config_hooks_are_emptied_whatever_their_case() {
        let config =
            b"core.bare\nfalse\0filter.lfs.clean\ngit-lfs clean -- %f\0filter.LFS.smudge\nx\0\
                       filter.lfs.process\nx\0filter.lfs.required\ntrue\0hook.lint.command\nevil\0\
                       hook.lint.event\npre-commit\0diff.x.textconv\ny\0";
        assert_eq!(
            overrides_from(config),
            [
                "filter.lfs.clean=",
                "filter.LFS.smudge=",
                "filter.lfs.process=",
                "filter.lfs.required=false",
                "hook.lint.command=",
                "hook.lint.enabled=false"
            ]
        );
    }

    /// A relative `core.hooksPath` is git's: relative to the top of the working tree, also for the git of a project
    /// that is a folder inside a larger repository (git runs hooks at the top).
    #[cfg(unix)]
    #[test]
    fn a_relative_hooks_path_is_from_the_top_of_the_working_tree() {
        let dir = std::env::temp_dir().join(format!("devtab-hooks-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let top = dir.join("repo");
        std::fs::create_dir_all(top.join("docs")).unwrap();
        let env = vec![
            ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
            ("HOME".to_owned(), dir.to_string_lossy().into_owned()),
            ("GIT_CONFIG_NOSYSTEM".to_owned(), "1".to_owned()),
            ("GIT_CONFIG_GLOBAL".to_owned(), "/dev/null".to_owned()),
        ];
        let program = PathBuf::from(crate::sys::folders::DEFAULT_GIT);
        let clock: Arc<dyn Clock> = Arc::new(crate::clock::SystemClock);
        let plain = |args: &[&str]| {
            let out = std::process::Command::new(&program)
                .args(args)
                .current_dir(&top)
                .env_clear()
                .envs(env.iter().cloned())
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        };
        plain(&["init", "-q"]);
        plain(&["config", "core.hooksPath", ".husky"]);
        let top = devtab_companion_api::platform::canonicalize(&top).unwrap();
        for root in [top.clone(), top.join("docs")] {
            let git = Git::new(program.clone(), root, env.clone(), clock.clone()).unwrap();
            assert_eq!(git.hooks_dir().unwrap(), top.join(".husky"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn entries_of_ls_tree_and_ls_files() {
        let tree = b"100644 blob 0123abcd\ta b.txt\x00160000 commit 89ef\tsub\x00";
        let e = parse_entries(tree, false);
        assert_eq!(e[0].path, "a b.txt");
        assert_eq!(e[1].mode, "160000");
        let files = b"100644 0123abcd 0\tx.txt\x00100644 89ef 2\ty.txt\x00";
        let e = parse_entries(files, true);
        assert_eq!(e[1].stage, 2);
        assert_eq!(e[0].oid, "0123abcd");
    }
}
