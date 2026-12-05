//! The fetch (D65: only when the page asks, "Check for new commits"): which remote, whether it may go there, the one
//! command that fetches, and what its failures mean.
//!
//! - **Which remote** ([`choose`]): the one the page names, else the remote of the current branch's upstream
//!   (`branch.<name>.remote`), else the only remote, else `origin`. Read with the guarded git and `config --get`,
//!   which run nothing.
//! - **Where it may go** ([`covered`]): a fetch has no permission of its own. It goes only to a remote the person
//!   already allowed this project to push to, at the push address allowed (`super::allow`), and only when every
//!   fetch address of the remote is that push address or on the same host as one (a local path: the same address).
//!   So the network reaches only a host the person chose for this project, and the credential helper and ssh are
//!   asked only for it.
//! - **The command** ([`args`]): `git <guard> -c core.askPass= fetch --no-recurse-submodules --no-prune <remote>`
//!   ([`super::Git::fetch_run`]): the guard of every guarded run — the hooks folder one that cannot exist
//!   (`reference-transaction` does not run), filters and hooks of the configuration emptied, verifiers pointed
//!   nowhere — with the person's credentials as for a push (the credential helper, `core.sshCommand`, the ssh agent),
//!   in a session of its own without a terminal. Nothing is deleted (`--no-prune`), no submodule is fetched.
//! - **Its failures** ([`failure`]): the words of git and ssh for a question nobody may answer (`needs-input`), for
//!   credentials refused (`auth`), for an unreachable remote (`network`) — the same lists as a push's — then the
//!   time limit (`timeout`); anything else is `other`, with the output. Every output the page gets is redacted.

use super::errors::output_for_page;
use super::push::{host, names_auth, names_needs_input, names_network, plain_name, remotes_of};
use super::redact::Home;
use super::run::{Output, Stopped};
use super::{Git, GitError};
use devtab_companion_api::command::{Arg, InFolder};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use serde_json::json;

/// The flags a fetch of the companion never has (checked by a test of [`args`]).
pub const NEVER: &[&str] = &[
    "--prune",
    "-p",
    "--prune-tags",
    "-P",
    "--recurse-submodules",
    "--upload-pack",
    "--force",
    "-f",
    "--update-head-ok",
    "-u",
    "--refmap",
    "--all",
    "--multiple",
    "--unshallow",
    "--deepen",
    "--depth",
];

/// Why no remote could be chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choose {
    /// None to choose: no remote, several and nothing chooses one, or the name given is not a remote here.
    NoRemote,
    Git(GitError),
}

impl From<GitError> for Choose {
    fn from(e: GitError) -> Self {
        Self::Git(e)
    }
}

/// The remote to fetch: `named` when it is a remote of the repository; without a name, the remote of the current
/// branch's upstream, else the only remote, else `origin`.
pub fn choose(git: &Git, named: Option<&str>) -> Result<String, Choose> {
    let remotes = remotes_of(git)?;
    let known = |r: &str| plain_name(r) && remotes.iter().any(|x| x == r);
    if let Some(name) = named {
        return if known(name) {
            Ok(name.to_owned())
        } else {
            Err(Choose::NoRemote)
        };
    }
    let head_ref = git.guarded_output(&["symbolic-ref", "-q", "HEAD"], None, None)?;
    if head_ref.ok() {
        let head_ref = String::from_utf8_lossy(&head_ref.stdout).trim().to_owned();
        if let Some(branch) = head_ref.strip_prefix("refs/heads/")
            && let Some(remote) = git.config_get(&format!("branch.{branch}.remote"), false)?
            && known(&remote)
        {
            return Ok(remote);
        }
    }
    if remotes.len() == 1 && known(&remotes[0]) {
        return Ok(remotes[0].clone());
    }
    if remotes.iter().any(|r| r == "origin") {
        return Ok("origin".to_owned());
    }
    Err(Choose::NoRemote)
}

/// The fetch addresses of a remote, after `insteadOf` (guarded: runs nothing).
pub fn fetch_urls(git: &Git, remote: &str) -> Result<Vec<String>, GitError> {
    Ok(String::from_utf8_lossy(&git.guarded(
        &["remote", "get-url", "--all", remote],
        None,
        None,
    )?)
    .lines()
    .map(str::trim)
    .filter(|u| !u.is_empty())
    .map(str::to_owned)
    .collect())
}

/// Whether every fetch address goes where a push may: one of the push addresses, or on the host of one (a host is
/// compared without case; an address without a host — a local path, `file://` — only as itself).
pub fn covered(fetch: &[String], push: &[String]) -> bool {
    let push_hosts: Vec<String> = push
        .iter()
        .filter_map(|p| host(p))
        .map(|h| h.to_ascii_lowercase())
        .collect();
    !fetch.is_empty()
        && fetch.iter().all(|f| {
            push.contains(f)
                || host(f).is_some_and(|h| push_hosts.contains(&h.to_ascii_lowercase()))
        })
}

/// The arguments of the fetch (after the guard, which [`super::Git::fetch_run`] puts first).
pub fn args(remote: &str) -> Vec<String> {
    vec![
        "-c".into(),
        "core.askPass=".into(),
        "fetch".into(),
        "--no-recurse-submodules".into(),
        "--no-prune".into(),
        remote.into(),
    ]
}

/// The fetch to run in a terminal, in the project's folder: `git -C <folder> fetch <remote>`; `None` when the folder
/// or the remote's name cannot be written for this system's shells.
pub fn terminal_command(folder: &InFolder, remote: &str) -> Option<String> {
    folder.git(&[Arg::Word("fetch"), Arg::Value(remote)])
}

/// `fetch-unavailable`: nothing ran. `command` is `null` when it could not be written for this system's shells.
pub fn unavailable(reason: &str, remote: Option<&str>, command: Option<&str>) -> ErrorBody {
    let message = match reason {
        "no-remote" => match remote {
            Some(r) => format!("`{r}` is not a remote of this repository; nothing was fetched"),
            None => "there is no remote to fetch: none, or several and none is the branch's upstream; nothing was \
                     fetched"
                .to_owned(),
        },
        "not-allowed" => format!(
            "fetching goes only where pushes of this project are allowed, and pushes to `{}` are not allowed yet; \
             allow them in a terminal ({}), then check again",
            remote.unwrap_or_default(),
            command.map_or_else(
                || "`devtab push-allow <remote>` in the project's folder".to_owned(),
                |c| format!("`{c}`")
            )
        ),
        _ => format!(
            "the fetch address of `{}` is on another host than the push address you allowed; fetch in a terminal",
            remote.unwrap_or_default()
        ),
    };
    ErrorBody::new(ErrorCode::FetchUnavailable, message)
        .with_data(json!({"reason": reason, "remote": remote, "command": command}))
}

/// A fetch that did not succeed: `fetch-failed` (or `cancelled`).
pub fn failure(out: &Output, command: Option<&str>, limit: u64, home: &Home) -> ErrorBody {
    let raw = String::from_utf8_lossy(&out.combined).into_owned();
    let lower = raw.to_ascii_lowercase();
    let (reason, message) = match out.stopped {
        Some(Stopped::Cancelled) => {
            return ErrorBody::new(
                ErrorCode::Cancelled,
                "the fetch was cancelled and git was stopped; the remote's branches may be partly updated — check \
                 again",
            );
        }
        Some(Stopped::TimedOut) => (
            "timeout",
            "the fetch ran out of time; git and everything it started were stopped",
        ),
        None if names_needs_input(&lower) => (
            "needs-input",
            "git or ssh wanted to ask you something (a user name, a password, a key's passphrase or a host key to \
             confirm), and the companion never asks; fetch once in a terminal",
        ),
        None if names_auth(&lower) => (
            "auth",
            "the remote did not accept the credentials of your git (its credential helper or your ssh agent); fetch \
             once in a terminal to check them",
        ),
        None if names_network(&lower) => (
            "network",
            "the remote could not be reached; check the network",
        ),
        None => ("other", "git could not fetch; its output says why"),
    };
    ErrorBody::new(ErrorCode::FetchFailed, message).with_data(json!({
        "reason": reason,
        "command": command,
        "output": output_for_page(out, limit, home),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(text: &str, code: i32) -> Output {
        Output {
            code: Some(code),
            combined: text.as_bytes().to_vec(),
            ..Output::default()
        }
    }

    #[test]
    fn the_command_never_prunes_forces_or_names_a_program() {
        let a = args("origin");
        for never in NEVER {
            assert!(
                !a.iter()
                    .any(|x| x == never || x.starts_with(&format!("{never}="))),
                "{never} in {a:?}"
            );
        }
        assert_eq!(a.last().unwrap(), "origin");
        assert!(a.contains(&"--no-prune".to_owned()));
        assert!(a.contains(&"--no-recurse-submodules".to_owned()));
        assert!(a.contains(&"core.askPass=".to_owned()));
    }

    #[test]
    fn a_fetch_goes_only_to_the_host_of_an_allowed_push_address() {
        let s = |v: &[&str]| v.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        // The same address, or another address on the same host (pushInsteadOf: https to fetch, ssh to push).
        assert!(covered(
            &s(&["https://example.invalid/o/r.git"]),
            &s(&["https://example.invalid/o/r.git"])
        ));
        assert!(covered(
            &s(&["https://Example.invalid/o/r.git"]),
            &s(&["git@example.invalid:o/r.git"])
        ));
        // Another host: no.
        assert!(!covered(
            &s(&["https://elsewhere.invalid/o/r.git"]),
            &s(&["git@example.invalid:o/r.git"])
        ));
        // A local path only as itself.
        assert!(covered(&s(&["/srv/r.git"]), &s(&["/srv/r.git"])));
        assert!(!covered(&s(&["/srv/other.git"]), &s(&["/srv/r.git"])));
        assert!(!covered(
            &s(&["file:///srv/r.git"]),
            &s(&["file:///srv/x.git"])
        ));
        // Every fetch address must be covered, and there must be one.
        assert!(!covered(
            &s(&[
                "https://example.invalid/r.git",
                "https://elsewhere.invalid/r.git"
            ]),
            &s(&["https://example.invalid/r.git"])
        ));
        assert!(!covered(&[], &s(&["https://example.invalid/r.git"])));
    }

    #[test]
    fn failures_are_said_in_one_phrase() {
        let home = Home::default();
        for (text, reason) in [
            (
                "fatal: could not read Username for 'https://example.invalid': terminal prompts disabled\n",
                "needs-input",
            ),
            (
                "git@example.invalid: Permission denied (publickey).\nfatal: Could not read from remote repository.\n",
                "auth",
            ),
            (
                "fatal: unable to access 'https://u:secret@example.invalid/r.git/': Could not resolve host: example.invalid\n",
                "network",
            ),
            ("fatal: couldn't find remote ref refs/heads/gone\n", "other"),
        ] {
            let e = failure(
                &out(text, 128),
                Some("git -C ~/r fetch origin"),
                64 * 1024,
                &home,
            );
            assert_eq!(e.code, ErrorCode::FetchFailed, "{text}");
            let data = e.data.unwrap();
            assert_eq!(data["reason"], reason, "{text}");
            assert_eq!(data["command"], "git -C ~/r fetch origin");
            assert!(!data["output"].as_str().unwrap().contains("secret"));
        }
        let mut o = out("", 0);
        o.stopped = Some(Stopped::TimedOut);
        assert_eq!(
            failure(&o, Some("x"), 1024, &home).data.unwrap()["reason"],
            "timeout"
        );
        o.stopped = Some(Stopped::Cancelled);
        assert_eq!(
            failure(&o, Some("x"), 1024, &home).code,
            ErrorCode::Cancelled
        );
    }

    #[test]
    fn refusals_name_the_command() {
        let e = unavailable(
            "not-allowed",
            Some("origin"),
            Some("cd ~/r && devtab push-allow origin"),
        );
        assert_eq!(e.code, ErrorCode::FetchUnavailable);
        assert!(e.message.contains("devtab push-allow origin"));
        let data = e.data.unwrap();
        assert_eq!(data["reason"], "not-allowed");
        assert_eq!(data["remote"], "origin");
        let e = unavailable("no-remote", None, Some("git -C ~/r remote -v"));
        assert_eq!(e.data.unwrap()["remote"], serde_json::Value::Null);
        // A command that cannot be written for the system's shells: none, and the message says what to run.
        let e = unavailable("not-allowed", Some("origin"), None);
        assert!(
            e.message.contains("devtab push-allow <remote>"),
            "{}",
            e.message
        );
        assert_eq!(e.data.unwrap()["command"], serde_json::Value::Null);
    }
}
