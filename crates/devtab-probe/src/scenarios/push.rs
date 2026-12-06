//! `push-local`: the push (§6.9) as the page uses it, only ever to bare repositories the tool makes in the run's
//! folder (`file://`) and to a stand-in `ssh` that never connects — no network, no `--remote`, no person's keys or
//! credentials. Each case in a project of its own (one push per project in ten seconds): what would go, the first
//! push without permission and after `devtab push-allow`, a commit then a push with `--set-upstream`, no upstream
//! with several remotes, not a fast-forward, a failing `pre-push`, credentials in the output redacted, a push that
//! wants to ask, cancel, a detached HEAD; `project.state` names the upstream right after the push, the home folder
//! is `~` in the output, and an address the window would not show plainly still names `devtab push-allow`.

use crate::fixture::{self, Repo};
use crate::port::{CallOpts, Exchange};
use crate::scenario::{Cx, Flow, Kind, Meta, OrFail, Scenario, shell_quote};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct PushLocal;

/// The credential the cases put into addresses; it must never come back.
const SECRET: &str = "probe-secret-7f3a";

/// The text of every `stream` frame of a call.
fn streamed(ex: &Exchange) -> String {
    ex.streams
        .iter()
        .filter_map(|r| match &r.frame {
            devtab_companion_api::envelope::ServerFrame::Stream { data, .. } => {
                data["text"].as_str().map(str::to_owned)
            }
            _ => None,
        })
        .collect()
}

/// A bare repository in the run's folder, branch `main`; its folder and `file://` address.
fn bare(cx: &mut Cx, label: &str) -> Flow<(PathBuf, String)> {
    let dir = cx.folder(label)?;
    let out = fixture::git(&dir, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
    if out.code != 0 {
        return cx.fail(format!("git init --bare: {}", out.text().trim()));
    }
    let path = dir.join("remote.git").canonicalize().or_fail()?;
    let url = format!("file://{}", path.display());
    Ok((path, url))
}

/// The commit a ref of a repository names, if any.
fn ref_of(dir: &Path, name: &str) -> Option<String> {
    let out = fixture::git(dir, &["rev-parse", "--verify", "-q", name]);
    (out.code == 0).then(|| out.stdout.trim().to_owned())
}

/// A writable project with one commit and the remote `origin` at `url`.
fn project(cx: &mut Cx, label: &str, url: &str) -> Flow<(Repo, String)> {
    let repo = cx.repo(label)?;
    repo.write("notes.txt", "first\n").or_fail()?;
    repo.commit_all("First").or_fail()?;
    repo.git(&["remote", "add", "origin", url]).or_fail()?;
    let p = cx.add(&repo, true)?;
    Ok((repo, p))
}

/// `devtab push-allow` in the project's folder, as the person runs it.
fn allow(cx: &mut Cx, repo: &Repo) -> Flow<()> {
    let undo = format!(
        "cd {} && devtab push-forget",
        shell_quote(&repo.root.to_string_lossy())
    );
    let out = cx.person(&["push-allow"], &repo.root, Some(undo))?;
    if cx.target.is_isolated() {
        cx.ensure(
            "devtab push-allow succeeds",
            out.code == 0,
            out.text().trim(),
        )?;
    }
    Ok(())
}

/// `git.push` with `expect` from `o` (a `git.outgoing` result).
fn push(cx: &mut Cx, p: &str, o: &Value, cancel_after: Option<usize>) -> Flow<Exchange> {
    let opts = CallOpts {
        timeout: Duration::from_secs(60),
        cancel_after,
    };
    cx.call_with(
        "git.push",
        json!({"project": p, "expect": {"headSha": o["headSha"], "remote": o["remote"], "branch": o["branch"]}}),
        opts,
    )
}

/// The page's view of a push error: its code, its `data`, and whether the secret is anywhere in it.
fn leaks(ex: &Exchange) -> bool {
    let error = ex
        .error()
        .map_or_default(|e| format!("{} {}", e.message, e.data.clone().unwrap_or(Value::Null)));
    error.contains(SECRET)
        || streamed(ex).contains(SECRET)
        || ex.result().is_some_and(|r| r.to_string().contains(SECRET))
}

impl Scenario for PushLocal {
    fn meta(&self) -> Meta {
        Meta::new(
            "push-local",
            None,
            Kind::Auto,
            "push to bare repositories in the run's folder: outgoing, the first push without permission and after devtab push-allow, --set-upstream (project.state names the upstream at once), several remotes, not a fast-forward, a failing pre-push, credentials redacted, the home folder as ~ in the output, an address with an invisible character (devtab push-allow, which prints it written out), a push that wants to ask, cancel, a detached HEAD",
        )
        .methods(&["git.push", "git.outgoing", "git.commit", "project.state"])
        .needs(&["server", "git"])
        .tags(&["git", "push"])
        .changes()
    }

    fn run(&self, cx: &mut Cx) -> Flow<()> {
        Self::goes(cx)?;
        Self::remotes(cx)?;
        Self::rejected(cx)?;
        Self::hook_and_redaction(cx)?;
        Self::home(cx)?;
        Self::hidden_address(cx)?;
        Self::asks(cx)?;
        Self::cancel(cx)?;
        Ok(())
    }
}

impl PushLocal {
    /// What would go; the first push without permission; `devtab push-allow`; a commit of the page, then the push
    /// with `--set-upstream`; nothing left to go.
    fn goes(cx: &mut Cx) -> Flow<()> {
        let (remote, url) = bare(cx, "remote")?;
        let (repo, p) = project(cx, "goes", &url)?;
        let o = cx.ok("git.outgoing", json!({"project": p}))?;
        cx.check(
            "git.outgoing: origin/main, the upstream will be set, one commit, not allowed yet",
            o["remote"] == "origin"
                && o["target"] == "main"
                && o["setUpstream"] == true
                && o["upstream"].is_null()
                && o["allowed"] == false
                && o["commits"].as_array().map_or(0, Vec::len) == 1,
            format!("{o}"),
        );
        // "Commit and Push…": the page commits, then pushes.
        repo.write("notes.txt", "pushed by the probe\n").or_fail()?;
        let (_, expect) = cx.expect_for(&p, &["notes.txt"])?;
        cx.ok(
            "git.commit",
            json!({"project": p, "message": "Probe: to push", "runHooks": true, "selection": [{"path": "notes.txt"}], "expect": expect}),
        )?;
        let o = cx.ok("git.outgoing", json!({"project": p}))?;
        cx.check(
            "the page's commit is outgoing",
            o["commits"].as_array().map_or(0, Vec::len) == 2
                && o["commits"][0]["summary"] == "Probe: to push",
            format!("{}", o["commits"]),
        );
        let ex = push(cx, &p, &o, None)?;
        let command = ex
            .error()
            .and_then(|e| e.data.as_ref())
            .and_then(|d| d["command"].as_str())
            .unwrap_or_default()
            .to_owned();
        cx.check(
            "the first push without a window: confirmation-unavailable naming devtab push-allow",
            ex.error_code() == Some("confirmation-unavailable")
                && command.ends_with("devtab push-allow origin"),
            ex.summary(),
        );
        cx.check(
            "nothing went before the permission",
            ref_of(&remote, "refs/heads/main").is_none(),
            "",
        );
        allow(cx, &repo)?;
        let o = cx.ok("git.outgoing", json!({"project": p}))?;
        cx.check("git.outgoing says it is allowed", o["allowed"] == true, "");
        let ex = push(cx, &p, &o, None)?;
        let head = repo.head().or_fail()?;
        cx.check(
            "the push went: two commits, the upstream set",
            ex.result().is_some_and(|r| {
                r["pushed"] == 2 && r["setUpstream"] == true && r["remote"] == "origin"
            }),
            ex.summary(),
        );
        cx.check(
            "the remote's main is HEAD",
            ref_of(&remote, "refs/heads/main").as_deref() == Some(head.as_str()),
            "",
        );
        cx.check(
            "git's output was streamed",
            streamed(&ex).contains("refs/heads/main"),
            streamed(&ex),
        );
        let upstream = repo
            .git(&["config", "branch.main.remote"])
            .unwrap_or_default();
        cx.check(
            "the branch tracks origin now",
            upstream.trim() == "origin",
            upstream.trim(),
        );
        let state = cx.ok("project.state", json!({"project": p}))?;
        cx.check(
            "project.state names the upstream at once, nothing ahead or behind",
            state["upstream"] == "origin/main" && state["ahead"] == 0 && state["behind"] == 0,
            format!("{state}"),
        );
        let o = cx.ok("git.outgoing", json!({"project": p}))?;
        cx.check(
            "nothing is left to go",
            o["commits"] == json!([])
                && o["upstream"] == "origin/main"
                && o["setUpstream"] == false,
            format!("{o}"),
        );
        // A detached HEAD has no branch to push.
        repo.git(&["checkout", "-q", "--detach"]).or_fail()?;
        cx.err("git.outgoing", json!({"project": p}), "push-detached")?;
        Ok(())
    }

    /// No upstream and several remotes: ambiguous, until `remote.pushDefault` chooses.
    fn remotes(cx: &mut Cx) -> Flow<()> {
        let (_, first) = bare(cx, "first")?;
        let (_, second) = bare(cx, "second")?;
        let repo = cx.repo("remotes")?;
        repo.write("a.txt", "a\n").or_fail()?;
        repo.commit_all("First").or_fail()?;
        repo.git(&["remote", "add", "first", &first]).or_fail()?;
        repo.git(&["remote", "add", "second", &second]).or_fail()?;
        let p = cx.add(&repo, true)?;
        let e = cx.err(
            "git.outgoing",
            json!({"project": p}),
            "push-remote-ambiguous",
        )?;
        let data = e.and_then(|e| e.data).unwrap_or(Value::Null);
        cx.check(
            "the remotes are named, with a command for the terminal",
            data["remotes"] == json!(["first", "second"])
                && data["command"].as_str().is_some_and(|c| {
                    c.starts_with("git -C ") && c.contains(" push --set-upstream ")
                }),
            format!("{data}"),
        );
        repo.git(&["config", "remote.pushDefault", "second"])
            .or_fail()?;
        let o = cx.ok("git.outgoing", json!({"project": p}))?;
        cx.check(
            "remote.pushDefault chooses",
            o["remote"] == "second",
            format!("{}", o["remote"]),
        );
        Ok(())
    }

    /// The remote's branch has commits the project does not: push-rejected, nothing goes.
    fn rejected(cx: &mut Cx) -> Flow<()> {
        let (remote, url) = bare(cx, "ahead")?;
        // Someone else's history on the remote's main.
        let other = cx.repo("someone")?;
        other.write("theirs.txt", "theirs\n").or_fail()?;
        other.commit_all("Theirs").or_fail()?;
        other.git(&["push", "-q", &url, "main"]).or_fail()?;
        let theirs = ref_of(&remote, "refs/heads/main");
        let (repo, p) = project(cx, "rejected", &url)?;
        allow(cx, &repo)?;
        let o = cx.ok("git.outgoing", json!({"project": p}))?;
        let ex = push(cx, &p, &o, None)?;
        cx.check(
            "not a fast-forward: push-rejected",
            ex.error_code() == Some("push-rejected"),
            ex.summary(),
        );
        cx.check(
            "the remote's main is unchanged",
            ref_of(&remote, "refs/heads/main") == theirs,
            "",
        );
        Ok(())
    }

    /// A `pre-push` that prints an address with credentials and refuses, then one that passes.
    fn hook_and_redaction(cx: &mut Cx) -> Flow<()> {
        for (label, exit) in [("hook", 1), ("redaction", 0)] {
            let (remote, url) = bare(cx, label)?;
            let (repo, p) = project(cx, label, &url)?;
            repo.hook(
                "pre-push",
                &format!(
                    "#!/bin/sh\necho \"pre-push of the probe for https://probe:{SECRET}@example.invalid/r.git\" >&2\nexit {exit}\n"
                ),
            )
            .or_fail()?;
            allow(cx, &repo)?;
            let o = cx.ok("git.outgoing", json!({"project": p}))?;
            let ex = push(cx, &p, &o, None)?;
            if exit == 0 {
                cx.check("the push went", ex.result().is_some(), ex.summary());
                cx.check(
                    "the hook's address is streamed with *** instead of the credentials",
                    streamed(&ex).contains("https://***@example.invalid"),
                    streamed(&ex),
                );
            } else {
                let data = ex
                    .error()
                    .and_then(|e| e.data.clone())
                    .unwrap_or(Value::Null);
                cx.check(
                    "a failing pre-push: hook-failed, hook pre-push",
                    ex.error_code() == Some("hook-failed") && data["hook"] == "pre-push",
                    ex.summary(),
                );
                cx.check(
                    "the hook's output keeps the address with ***",
                    data["output"]
                        .as_str()
                        .is_some_and(|o| o.contains("https://***@example.invalid")),
                    format!("{data}"),
                );
                cx.check(
                    "nothing went",
                    ref_of(&remote, "refs/heads/main").is_none(),
                    "",
                );
            }
            cx.check(
                "the credential is nowhere in what the page got",
                !leaks(&ex),
                "",
            );
        }
        Ok(())
    }

    /// The home folder never reaches the page: a remote in it is streamed as `file://~/…`. Isolated runs only: the
    /// tool makes nothing in a person's own home folder.
    fn home(cx: &mut Cx) -> Flow<()> {
        if !cx.target.is_isolated() {
            return Ok(());
        }
        let home = cx.target.home.clone();
        let canonical = home.canonicalize().or_fail()?;
        // A name of the run's (the folder `cx.folder` made for it), for the bare repository in the home folder.
        let tag = cx.folder("home")?;
        let name = format!(
            "{}.git",
            tag.file_name().unwrap_or_default().to_string_lossy()
        );
        let out = fixture::git(&canonical, &["init", "-q", "--bare", "-b", "main", &name]);
        if out.code != 0 {
            return cx.fail(format!("git init --bare: {}", out.text().trim()));
        }
        let url = format!("file://{}", canonical.join(&name).display());
        let (repo, p) = project(cx, "home", &url)?;
        allow(cx, &repo)?;
        let o = cx.ok("git.outgoing", json!({"project": p}))?;
        let ex = push(cx, &p, &o, None)?;
        let text = streamed(&ex);
        cx.check("the push went", ex.result().is_some(), ex.summary());
        cx.check(
            "a remote in the home folder is streamed as file://~/…",
            text.contains(&format!("file://~/{name}")),
            text.clone(),
        );
        cx.check(
            "the home folder is nowhere in the stream",
            [&home, &canonical]
                .iter()
                .all(|h| !text.contains(h.to_string_lossy().as_ref())),
            text,
        );
        Ok(())
    }

    /// A remote's address with a character that turns text round (U+202E), which the companion's window would not
    /// show plainly: the page is told `devtab push-allow` (never a push to run instead), and `devtab push-allow`
    /// prints the address with the character written out.
    fn hidden_address(cx: &mut Cx) -> Flow<()> {
        let dir = cx.folder("hidden")?;
        let name = "re\u{202e}mote.git";
        let out = fixture::git(&dir, &["init", "-q", "--bare", "-b", "main", name]);
        if out.code != 0 {
            return cx.fail(format!("git init --bare: {}", out.text().trim()));
        }
        let remote = dir.join(name);
        let url = format!("file://{}", remote.display());
        let (repo, p) = project(cx, "hidden", &url)?;
        let o = cx.ok("git.outgoing", json!({"project": p}))?;
        let ex = push(cx, &p, &o, None)?;
        let data = ex
            .error()
            .and_then(|e| e.data.clone())
            .unwrap_or(Value::Null);
        let command = data["command"].as_str().unwrap_or_default();
        cx.check(
            "confirmation-unavailable names devtab push-allow, not a push",
            ex.error_code() == Some("confirmation-unavailable")
                && (data["reason"] == "no-window" || data["reason"] == "not-shown")
                && command.ends_with(" && devtab push-allow origin")
                && !command.contains("git push"),
            format!("{data}"),
        );
        cx.check(
            "nothing went before the permission",
            ref_of(&remote, "refs/heads/main").is_none(),
            "",
        );
        let undo = format!(
            "cd {} && devtab push-forget",
            shell_quote(&repo.root.to_string_lossy())
        );
        let out = cx.person(&["push-allow"], &repo.root, Some(undo))?;
        if cx.target.is_isolated() {
            let text = out.text();
            cx.check(
                "devtab push-allow prints the address with the character written out",
                out.code == 0 && text.contains("re\\u{202e}mote.git") && !text.contains('\u{202e}'),
                text.trim(),
            );
        }
        let o = cx.ok("git.outgoing", json!({"project": p}))?;
        let ex = push(cx, &p, &o, None)?;
        cx.check("then the push went", ex.result().is_some(), ex.summary());
        Ok(())
    }

    /// A push that wants to ask: a stand-in ssh (`core.sshCommand`) that fails as ssh does when a host key would
    /// need a person, and records what it was given. Nothing connects anywhere.
    fn asks(cx: &mut Cx) -> Flow<()> {
        let dir = cx.folder("ssh")?;
        let seen = dir.join("seen");
        let ssh = dir.join("fake-ssh");
        std::fs::write(
            &ssh,
            format!(
                "#!/bin/sh\nenv > '{s}.env'\nif ( : < /dev/tty ) 2>/dev/null; then echo yes; else echo no; fi > '{s}.tty'\n\
                 echo 'The authenticity of host example.invalid cannot be established.' >&2\n\
                 echo 'Host key verification failed.' >&2\nexit 255\n",
                s = seen.display()
            ),
        )
        .or_fail()?;
        fixture::set_executable(&ssh, true).or_fail()?;
        let (repo, p) = project(
            cx,
            "asks",
            &format!("ssh://probe:{SECRET}@example.invalid/r.git"),
        )?;
        repo.git(&["config", "core.sshCommand", &ssh.to_string_lossy()])
            .or_fail()?;
        allow(cx, &repo)?;
        let o = cx.ok("git.outgoing", json!({"project": p}))?;
        cx.check(
            "git.outgoing names the host, never the credential",
            o["host"] == "example.invalid" && !o.to_string().contains(SECRET),
            format!("{}", o["host"]),
        );
        let ex = push(cx, &p, &o, None)?;
        let command = ex
            .error()
            .and_then(|e| e.data.as_ref())
            .and_then(|d| d["command"].as_str())
            .unwrap_or_default()
            .to_owned();
        cx.check(
            "push-needs-input with the push for the terminal",
            ex.error_code() == Some("push-needs-input")
                && command.starts_with("git -C ")
                && command.ends_with(" push --set-upstream origin main"),
            ex.summary(),
        );
        cx.check(
            "the credential is nowhere in what the page got",
            !leaks(&ex),
            "",
        );
        let env = std::fs::read_to_string(seen.with_extension("env")).unwrap_or_default();
        cx.check(
            "ssh got GIT_TERMINAL_PROMPT=0 and SSH_ASKPASS_REQUIRE=never, no askpass program",
            env.lines().any(|l| l == "GIT_TERMINAL_PROMPT=0")
                && env.lines().any(|l| l == "SSH_ASKPASS_REQUIRE=never")
                && !env
                    .lines()
                    .any(|l| l.starts_with("GIT_ASKPASS=") || l.starts_with("SSH_ASKPASS=")),
            "",
        );
        let tty = std::fs::read_to_string(seen.with_extension("tty")).unwrap_or_default();
        cx.check(
            "ssh had no terminal to ask on",
            tty.trim() == "no",
            tty.trim(),
        );
        Ok(())
    }

    /// Cancel while the `pre-push` hook runs: `cancelled`, the hook's child stopped, nothing went.
    fn cancel(cx: &mut Cx) -> Flow<()> {
        let (remote, url) = bare(cx, "cancel")?;
        let (repo, p) = project(cx, "cancel", &url)?;
        let pid = cx.folder("pid")?.join("sleep");
        repo.hook(
            "pre-push",
            &format!(
                "#!/bin/sh\necho 'the probe waits'\nsleep 600 &\necho $! > '{}'\nwait\n",
                pid.display()
            ),
        )
        .or_fail()?;
        allow(cx, &repo)?;
        let o = cx.ok("git.outgoing", json!({"project": p}))?;
        let ex = push(cx, &p, &o, Some(1))?;
        cx.check(
            "cancelled",
            ex.cancelled && ex.error_code() == Some("cancelled"),
            ex.summary(),
        );
        let gone = std::fs::read_to_string(&pid).ok().is_none_or(|id| {
            !std::process::Command::new("/bin/kill")
                .args(["-0", id.trim()])
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        });
        cx.check("the hook's child was stopped", gone, "");
        cx.check(
            "nothing went",
            ref_of(&remote, "refs/heads/main").is_none(),
            "",
        );
        Ok(())
    }
}
