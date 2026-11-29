//! The push (§6.9): where the current branch goes, the one command that sends it, and what its failures mean.
//!
//! - **Where**: the current branch (a detached HEAD is `push-detached`) to its upstream — `branch.<name>.remote`
//!   and `branch.<name>.merge`, a remote of the repository and a branch; without one, to the branch of the same
//!   name on `branch.<name>.pushRemote`, else `remote.pushDefault`, else the only remote, else `origin`, setting
//!   the upstream. Nothing else chooses (`push-remote-ambiguous`). Read with the guarded git and `config --get`,
//!   which run nothing.
//! - **The command** ([`args`]): `git -c core.askPass= push --porcelain --no-follow-tags --recurse-submodules=no
//!   [--set-upstream] <remote> refs/heads/<branch>:refs/heads/<target>` — an explicit refspec without `+`; never
//!   `--force` in any form, `--no-verify`, `--tags`, `--mirror`, `--all`, `--delete` or `--prune`. The person's
//!   whole configuration otherwise (the `pre-push` hook, `core.sshCommand`, the credential helper run), in a
//!   session of its own without a terminal ([`super::Git::push_run`]).
//! - **Its failures** ([`Failure::classify`]): the porcelain status of the ref first (`[rejected]` →
//!   `push-rejected`, `[remote rejected]` → `push-remote-rejected`), then a failed `pre-push` hook, then git's and
//!   ssh's words for a question nobody may answer (`push-needs-input`), for credentials refused
//!   (`push-auth-failed`), for an unreachable remote (`push-network`); anything else is `push-remote-rejected` with
//!   the output. Every output the page gets is redacted (`super::redact`).

use super::errors::{missing_tool, output_text};
use super::redact::redact;
use super::run::{Output, Stopped};
use super::{Git, GitError};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use serde_json::json;
use std::ffi::OsString;

/// The flags a push of the companion never has (checked by a test of [`args`]).
pub const NEVER: &[&str] = &[
    "--force",
    "-f",
    "--force-with-lease",
    "--force-if-includes",
    "--no-verify",
    "--tags",
    "--follow-tags",
    "--mirror",
    "--all",
    "--branches",
    "--delete",
    "-d",
    "--prune",
    "--receive-pack",
    "--exec",
];

/// Where a push of the current branch goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The current branch (short name).
    pub branch: String,
    /// HEAD; `None` on a branch without commits.
    pub head: Option<String>,
    /// The remote's name.
    pub remote: String,
    /// The branch on the remote (short name).
    pub target: String,
    /// The upstream as git names it (`origin/main`), when the branch has one.
    pub upstream: Option<String>,
    /// The commit the upstream's remote-tracking branch names (after the person's last fetch), when there is one.
    pub tracking: Option<String>,
    /// The push sets the upstream.
    pub set_upstream: bool,
    /// The push addresses after `insteadOf` and `pushInsteadOf` — never shown, journaled or stored as they are.
    pub urls: Vec<String>,
    /// Every remote of the repository, by name.
    pub remotes: Vec<String>,
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

/// A name git accepts as a remote's or a branch's and the companion can put on a command line as one argument.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('-')
        && !name.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// The command for a terminal that pushes as the companion would (`git push [--set-upstream] <remote>
/// <branch>[:<target>]`), in the project's folder (`folder`, already a shell word).
pub fn terminal_command(folder: &str, t: &Target) -> String {
    let spec = if t.target == t.branch {
        crate::changes::shell_word(&t.branch)
    } else {
        crate::changes::shell_word(&format!("{}:{}", t.branch, t.target))
    };
    let upstream = if t.set_upstream {
        " --set-upstream"
    } else {
        ""
    };
    format!(
        "cd {folder} && git push{upstream} {} {spec}",
        crate::changes::shell_word(&t.remote)
    )
}

fn ambiguous(folder: &str, branch: &str, remotes: &[String], why: &str) -> ErrorBody {
    let command = if remotes.is_empty() {
        format!("cd {folder} && git remote add origin URL")
    } else {
        format!(
            "cd {folder} && git push --set-upstream REMOTE {}",
            crate::changes::shell_word(branch)
        )
    };
    ErrorBody::new(ErrorCode::PushRemoteAmbiguous, why.to_owned())
        .with_data(json!({"remotes": remotes, "command": command}))
}

fn detached() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::PushDetached,
        "HEAD is detached: there is no branch to push. Check a branch out in a terminal",
    )
}

/// Where a push of the current branch goes; `folder` (a shell word) for the commands of the errors.
// The rules of §6.9 in their order; split, they would hide it.
#[allow(clippy::too_many_lines)]
pub fn resolve(git: &Git, folder: &str) -> Result<Target, ResolveError> {
    let head_ref = git.guarded_output(&["symbolic-ref", "-q", "HEAD"], None, None)?;
    let head_ref = if head_ref.ok() {
        text(&head_ref.stdout)
    } else if head_ref.code == Some(1) && head_ref.stopped.is_none() {
        return Err(detached().into());
    } else {
        return Err(GitError::Failed(Box::new(head_ref)).into());
    };
    let Some(branch) = head_ref.strip_prefix("refs/heads/").map(str::to_owned) else {
        return Err(detached().into());
    };
    let head = git.head()?;
    let remotes = remotes_of(git)?;
    let known = |r: &str| plain_name(r) && remotes.iter().any(|x| x == r);
    let up_remote = git.config_get(&format!("branch.{branch}.remote"), false)?;
    let up_merge = git.config_get(&format!("branch.{branch}.merge"), false)?;
    let (remote, target, upstream, set_upstream) = if let (Some(remote), Some(merge)) =
        (up_remote, up_merge)
    {
        let Some(dst) = merge.strip_prefix("refs/heads/").filter(|d| plain_name(d)) else {
            return Err(ambiguous(
                folder,
                &branch,
                &remotes,
                "the branch's upstream is not a branch of a remote; push in a terminal",
            )
            .into());
        };
        if !known(&remote) {
            return Err(ambiguous(
                    folder,
                    &branch,
                    &remotes,
                    "the branch's upstream is not a remote of this repository (a local branch or an address); \
                     push in a terminal",
                )
                .into());
        }
        let upstream = format!("{remote}/{dst}");
        (remote, dst.to_owned(), Some(upstream), false)
    } else {
        let chosen = [
            git.config_get(&format!("branch.{branch}.pushRemote"), false)?,
            git.config_get("remote.pushDefault", false)?,
        ]
        .into_iter()
        .flatten()
        .next()
        .or_else(|| (remotes.len() == 1).then(|| remotes[0].clone()))
        .or_else(|| {
            remotes
                .iter()
                .any(|r| r == "origin")
                .then(|| "origin".to_owned())
        });
        match chosen {
            Some(r) if known(&r) => (r, branch.clone(), None, true),
            Some(_) => {
                return Err(ambiguous(
                        folder,
                        &branch,
                        &remotes,
                        "the remote this branch would be pushed to is not a remote of this repository; push in a \
                         terminal",
                    )
                    .into());
            }
            None if remotes.is_empty() => {
                return Err(ambiguous(
                    folder,
                    &branch,
                    &remotes,
                    "this repository has no remote to push to; add one in a terminal",
                )
                .into());
            }
            None => {
                return Err(ambiguous(
                        folder,
                        &branch,
                        &remotes,
                        "the branch has no upstream and nothing chooses one of the remotes; push once in a terminal \
                         with --set-upstream",
                    )
                    .into());
            }
        }
    };
    if !plain_name(&branch) {
        return Err(ambiguous(
            folder,
            &branch,
            &remotes,
            "this branch's name cannot be pushed from the page; push in a terminal",
        )
        .into());
    }
    let urls = urls_of(git, &remote)?;
    let tracking = if upstream.is_some() {
        let out = git.guarded_output(
            &[
                "rev-parse",
                "--verify",
                "-q",
                &format!("{branch}@{{upstream}}"),
            ],
            None,
            None,
        )?;
        out.ok().then(|| text(&out.stdout))
    } else {
        None
    };
    Ok(Target {
        branch,
        head,
        remote,
        target,
        upstream,
        tracking,
        set_upstream,
        urls,
        remotes,
    })
}

/// The push addresses of a remote, after `insteadOf` and `pushInsteadOf` (guarded: runs nothing).
pub fn urls_of(git: &Git, remote: &str) -> Result<Vec<String>, GitError> {
    Ok(String::from_utf8_lossy(&git.guarded(
        &["remote", "get-url", "--push", "--all", remote],
        None,
        None,
    )?)
    .lines()
    .map(str::trim)
    .filter(|u| !u.is_empty())
    .map(str::to_owned)
    .collect())
}

/// The remotes of the repository, by name.
pub fn remotes_of(git: &Git) -> Result<Vec<String>, GitError> {
    Ok(
        String::from_utf8_lossy(&git.guarded(&["remote"], None, None)?)
            .lines()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

/// Why the target could not be told.
#[derive(Debug)]
pub enum ResolveError {
    /// The page's answer (`push-detached`, `push-remote-ambiguous`).
    Api(ErrorBody),
    Git(GitError),
}

impl From<ErrorBody> for ResolveError {
    fn from(e: ErrorBody) -> Self {
        Self::Api(e)
    }
}

impl From<GitError> for ResolveError {
    fn from(e: GitError) -> Self {
        Self::Git(e)
    }
}

/// The host of a push address (`https://user@host:443/x` → `host`, `git@host:x` → `host`); `None` for a local
/// path or `file://`.
pub fn host(url: &str) -> Option<String> {
    if let Some((scheme, rest)) = url.split_once("://") {
        if scheme.eq_ignore_ascii_case("file") {
            return None;
        }
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let authority = authority.rsplit('@').next().unwrap_or_default();
        let host = if let Some(v6) = authority.strip_prefix('[') {
            v6.split(']').next().unwrap_or_default()
        } else {
            authority.split(':').next().unwrap_or_default()
        };
        return (!host.is_empty()).then(|| host.to_owned());
    }
    // scp-like `user@host:path` (a colon before any slash).
    let colon = url.find(':')?;
    if url[..colon].contains('/') {
        return None;
    }
    let host = url[..colon].rsplit('@').next().unwrap_or_default();
    (!host.is_empty()).then(|| host.to_owned())
}

/// A push address for a person: credentials replaced.
pub fn shown_address(url: &str) -> String {
    redact(url)
}

/// The arguments of the push.
pub fn args(t: &Target) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec![
        "-c".into(),
        "core.askPass=".into(),
        "push".into(),
        "--porcelain".into(),
        "--no-follow-tags".into(),
        "--recurse-submodules=no".into(),
    ];
    if t.set_upstream {
        a.push("--set-upstream".into());
    }
    a.push(t.remote.clone().into());
    a.push(format!("refs/heads/{}:refs/heads/{}", t.branch, t.target).into());
    a
}

/// What a push's own output says of the pushed ref: its flag (`' '`, `*`, `=`, `!`, …) and its summary.
fn ref_status(text: &str, t: &Target) -> Option<(char, String)> {
    let want = format!("refs/heads/{}:refs/heads/{}", t.branch, t.target);
    text.lines().find_map(|line| {
        let mut parts = line.splitn(3, '\t');
        let flag = parts.next()?;
        let refs = parts.next()?;
        let summary = parts.next().unwrap_or_default();
        let mut chars = flag.chars();
        let c = chars.next()?;
        (chars.next().is_none() && refs == want).then(|| (c, summary.to_owned()))
    })
}

fn names_needs_input(lower: &str) -> bool {
    [
        "terminal prompts disabled",
        "could not read username",
        "could not read password",
        "host key verification failed",
        "authenticity of host",
        "can't open /dev/tty",
        "enter passphrase",
        "device not configured",
        "remote host identification has changed",
        "no ed25519 host key is known",
        "no rsa host key is known",
        "no ecdsa host key is known",
    ]
    .iter()
    .any(|w| lower.contains(w))
}

fn names_auth(lower: &str) -> bool {
    [
        "authentication failed",
        "permission denied (publickey",
        "permission denied, please try again",
        "http basic: access denied",
        "invalid username or password",
        "invalid username or token",
        "the requested url returned error: 401",
        "the requested url returned error: 403",
        "support for password authentication was removed",
    ]
    .iter()
    .any(|w| lower.contains(w))
}

fn names_network(lower: &str) -> bool {
    [
        "could not resolve host",
        "could not resolve hostname",
        "connection refused",
        "connection timed out",
        "operation timed out",
        "network is unreachable",
        "no route to host",
        "failed to connect to",
        "couldn't connect to server",
        "connection reset by peer",
        "temporary failure in name resolution",
        "nodename nor servname provided",
    ]
    .iter()
    .any(|w| lower.contains(w))
}

/// git's output for the page: redacted, then its last `limit` bytes (the cut marked). A run whose kept output lost
/// its beginning drops its first word too, which may be the end of an address cut in the middle.
pub fn output_for_page(out: &Output, limit: u64) -> String {
    let mut combined = String::from_utf8_lossy(&out.combined).into_owned();
    if out.combined_cut
        && let Some(i) = combined.find(|c: char| c.is_whitespace())
    {
        combined.drain(..i);
    }
    let redacted = Output {
        combined: redact(&combined).into_bytes(),
        combined_cut: out.combined_cut,
        ..Output::default()
    };
    output_text(&redacted, limit)
}

/// A push that did not succeed.
pub struct Failure<'a> {
    pub out: &'a Output,
    pub target: &'a Target,
    /// Whether the repository has an executable `pre-push` hook.
    pub pre_push: bool,
    /// The push to run in a terminal.
    pub command: String,
    /// When the environment was captured (for `hook-tool-missing`).
    pub captured_ms: Option<u64>,
    pub limit: u64,
}

impl Failure<'_> {
    /// The page's error.
    pub fn classify(&self) -> ErrorBody {
        let raw = String::from_utf8_lossy(&self.out.combined).into_owned();
        let lower = raw.to_ascii_lowercase();
        let output = output_for_page(self.out, self.limit);
        let remote = &self.target.remote;
        match self.out.stopped {
            Some(Stopped::Cancelled) => {
                return ErrorBody::new(
                    ErrorCode::Cancelled,
                    "the push was cancelled and git was stopped; if it had reached the remote already, the remote \
                     may have the commits — read the status",
                );
            }
            Some(Stopped::TimedOut) => {
                return ErrorBody::new(
                    ErrorCode::PushTimeout,
                    "the push ran out of time; git and everything it started were stopped",
                )
                .with_data(json!({"afterMs": self.out.ms}));
            }
            None => {}
        }
        if let Some((flag, summary)) = ref_status(&raw, self.target)
            && flag == '!'
        {
            if summary.contains("[remote rejected]") || summary.contains("[remote failure]") {
                return ErrorBody::new(
                    ErrorCode::PushRemoteRejected,
                    "the remote refused the push (a hook of the server or a protected branch); nothing was pushed",
                )
                .with_data(json!({"output": output}));
            }
            return ErrorBody::new(
                ErrorCode::PushRejected,
                "the remote branch has commits this branch does not have; nothing was pushed. Pull in a terminal \
                 (git pull), then push again",
            )
            .with_data(json!({"remote": remote, "branch": self.target.branch}));
        }
        let no_ref_status = ref_status(&raw, self.target).is_none();
        if self.pre_push && no_ref_status && lower.contains("failed to push some refs") {
            if let Some(tool) = missing_tool(&raw) {
                return ErrorBody::new(
                    ErrorCode::HookToolMissing,
                    format!(
                        "the pre-push hook could not find `{tool}`; the companion runs hooks with the PATH captured \
                         from your login shell. Add the folder that holds it (`devtab env path-add --project <id> \
                         <folder>`) or capture again (`devtab env capture`); nothing was pushed"
                    ),
                )
                .with_data(json!({"hook": "pre-push", "tool": tool, "output": output, "pathCapturedAt": self.captured_ms}));
            }
            return ErrorBody::new(
                ErrorCode::HookFailed,
                "the pre-push hook stopped the push; nothing was pushed",
            )
            .with_data(json!({"hook": "pre-push", "exitCode": self.out.code, "output": output}));
        }
        if names_needs_input(&lower) {
            return ErrorBody::new(
                ErrorCode::PushNeedsInput,
                "git or ssh wanted to ask you something (a user name, a password, a key's passphrase or a host key to \
                 confirm), and the companion never asks; push once in a terminal",
            )
            .with_data(json!({"command": self.command, "output": output}));
        }
        if names_auth(&lower) {
            return ErrorBody::new(
                ErrorCode::PushAuthFailed,
                "the remote did not accept the credentials of your git (its credential helper or your ssh agent); \
                 nothing was pushed. Push once in a terminal to check them",
            )
            .with_data(json!({"remote": remote, "output": output}));
        }
        if names_network(&lower) {
            return ErrorBody::new(
                ErrorCode::PushNetwork,
                "the remote could not be reached; nothing was pushed",
            )
            .with_data(json!({"output": output}));
        }
        ErrorBody::new(
            ErrorCode::PushRemoteRejected,
            "git could not push; its output says why",
        )
        .with_data(json!({"output": output}))
    }
}

/// Whether the push went: git succeeded and the ref was updated or already up to date.
pub fn succeeded(out: &Output, t: &Target) -> bool {
    let text = String::from_utf8_lossy(&out.combined);
    out.ok() && ref_status(&text, t).is_none_or(|(flag, _)| matches!(flag, ' ' | '*' | '=' | '+'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(set_upstream: bool) -> Target {
        Target {
            branch: "main".into(),
            head: Some("a".repeat(40)),
            remote: "origin".into(),
            target: "main".into(),
            upstream: (!set_upstream).then(|| "origin/main".into()),
            tracking: None,
            set_upstream,
            urls: vec!["https://user:token@example.invalid/r.git".into()],
            remotes: vec!["origin".into()],
        }
    }

    fn out(text: &str, code: i32) -> Output {
        Output {
            code: Some(code),
            combined: text.as_bytes().to_vec(),
            ..Output::default()
        }
    }

    fn classify(o: &Output, pre_push: bool) -> ErrorBody {
        Failure {
            out: o,
            target: &target(false),
            pre_push,
            command: "cd ~/r && git push origin main".into(),
            captured_ms: None,
            limit: 64 * 1024,
        }
        .classify()
    }

    #[test]
    fn the_command_never_forces_skips_hooks_or_sends_tags() {
        for set_upstream in [false, true] {
            let a: Vec<String> = args(&target(set_upstream))
                .iter()
                .map(|s| s.to_string_lossy().into_owned())
                .collect();
            for never in NEVER {
                assert!(
                    !a.iter()
                        .any(|x| x == never || x.starts_with(&format!("{never}="))),
                    "{never} in {a:?}"
                );
            }
            assert!(!a.iter().any(|x| x.starts_with('+')), "{a:?}");
            assert_eq!(a.last().unwrap(), "refs/heads/main:refs/heads/main");
            assert!(a.contains(&"--porcelain".to_owned()));
            assert!(a.contains(&"--no-follow-tags".to_owned()));
            assert!(a.contains(&"core.askPass=".to_owned()));
            assert_eq!(a.contains(&"--set-upstream".to_owned()), set_upstream);
            // Only the remote's name: never its address.
            assert!(!a.iter().any(|x| x.contains("example.invalid")));
        }
    }

    #[test]
    fn hosts_of_addresses() {
        for (url, h) in [
            (
                "https://user:t@example.invalid:443/r.git",
                Some("example.invalid"),
            ),
            ("ssh://git@example.invalid/r.git", Some("example.invalid")),
            ("git@example.invalid:o/r.git", Some("example.invalid")),
            ("file:///tmp/r.git", None),
            ("/tmp/r.git", None),
            ("../r.git", None),
            ("https://[::1]:8443/r", Some("::1")),
        ] {
            assert_eq!(host(url).as_deref(), h, "{url}");
        }
    }

    #[test]
    fn the_status_of_the_ref_decides_first() {
        let rejected = out(
            "To https://example.invalid/r.git\n!\trefs/heads/main:refs/heads/main\t[rejected] (fetch first)\nDone\n",
            1,
        );
        let e = classify(&rejected, true);
        assert_eq!(e.code, ErrorCode::PushRejected);
        assert_eq!(e.data.unwrap()["branch"], "main");
        let refused = out(
            "remote: no pushes to https://u:secret@example.invalid today\n!\trefs/heads/main:refs/heads/main\t[remote rejected] (pre-receive hook declined)\n",
            1,
        );
        let e = classify(&refused, false);
        assert_eq!(e.code, ErrorCode::PushRemoteRejected);
        let output = e.data.unwrap()["output"].as_str().unwrap().to_owned();
        assert!(
            !output.contains("secret") && output.contains("***@"),
            "{output}"
        );
    }

    #[test]
    fn a_pre_push_hook_that_fails() {
        let o = out(
            "the scanner refuses\nerror: failed to push some refs to 'https://example.invalid/r.git'\n",
            1,
        );
        let e = classify(&o, true);
        assert_eq!(e.code, ErrorCode::HookFailed);
        assert_eq!(e.data.unwrap()["hook"], "pre-push");
        let o = out(
            ".git/hooks/pre-push: line 2: gitleaks: command not found\nerror: failed to push some refs to 'x'\n",
            1,
        );
        let e = classify(&o, true);
        assert_eq!(e.code, ErrorCode::HookToolMissing);
        assert_eq!(e.data.unwrap()["tool"], "gitleaks");
    }

    #[test]
    fn questions_credentials_and_the_network() {
        for (text, code) in [
            (
                "fatal: could not read Username for 'https://example.invalid': terminal prompts disabled\n",
                ErrorCode::PushNeedsInput,
            ),
            (
                "Host key verification failed.\nfatal: Could not read from remote repository.\n",
                ErrorCode::PushNeedsInput,
            ),
            (
                "git@example.invalid: Permission denied (publickey).\nfatal: Could not read from remote repository.\n",
                ErrorCode::PushAuthFailed,
            ),
            (
                "remote: Invalid username or password.\nfatal: Authentication failed for 'https://example.invalid/r.git/'\n",
                ErrorCode::PushAuthFailed,
            ),
            (
                "fatal: unable to access 'https://example.invalid/r.git/': Could not resolve host: example.invalid\n",
                ErrorCode::PushNetwork,
            ),
            (
                "ssh: connect to host example.invalid port 22: Connection refused\nfatal: Could not read from remote repository.\n",
                ErrorCode::PushNetwork,
            ),
            (
                "fatal: '/tmp/none.git' does not appear to be a git repository\n",
                ErrorCode::PushRemoteRejected,
            ),
        ] {
            assert_eq!(classify(&out(text, 128), true).code, code, "{text}");
        }
        let e = classify(
            &out(
                "fatal: could not read Password for 'https://u@h': terminal prompts disabled\n",
                128,
            ),
            false,
        );
        assert_eq!(e.data.unwrap()["command"], "cd ~/r && git push origin main");
    }

    #[test]
    fn stopped_runs() {
        let mut o = out("", 0);
        o.stopped = Some(Stopped::TimedOut);
        o.ms = 300_000;
        let e = classify(&o, true);
        assert_eq!(e.code, ErrorCode::PushTimeout);
        assert_eq!(e.data.unwrap()["afterMs"], 300_000);
        o.stopped = Some(Stopped::Cancelled);
        assert_eq!(classify(&o, true).code, ErrorCode::Cancelled);
    }

    #[test]
    fn success_and_the_terminal_command() {
        let t = target(true);
        let ok = out(
            "To x\n*\trefs/heads/main:refs/heads/main\t[new branch]\nDone\n",
            0,
        );
        assert!(succeeded(&ok, &t));
        let mut other = t.clone();
        other.target = "dev".into();
        assert_eq!(
            terminal_command("~/r", &other),
            "cd ~/r && git push --set-upstream origin main:dev"
        );
    }
}
