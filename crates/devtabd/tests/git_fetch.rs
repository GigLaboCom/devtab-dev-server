//! The commit flow's steps 2 and 3 (D65): the fields the page asks for (`project.state.lastFetchMs`,
//! `git.status.head`, `StatusFile.secret`, `git.outgoing.commits[].mine`), `git.fetch` — only where a push may go,
//! no hook of the project, failures in one phrase, the rate, cancel and the time limit — and `git.pull`, a
//! fast-forward to what was fetched: each refusal, the "before" copies, no hook, the events and the journal.
//!
//! Remotes are only bare repositories in the test's folder (`file://`) or a stand-in `ssh` through
//! `core.sshCommand`: never the network. git here never reads the machine's configuration
//! (`Harness::git_isolated`, `common::plain_git`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines
)] // test code

mod common;
#[allow(unused_imports)]
use common::Canonical as _;

use common::{Harness, PROJECT, git_ok, plain_git};
use devtab_companion_api::admin::AdminRequest;
use devtab_companion_api::envelope::ServerFrame;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(70_000);

fn mine(label: &str) -> Harness {
    let h = Harness::mine(label);
    h.git_isolated(true);
    let _ = std::fs::remove_file(h.root.join(".git/hooks/pre-commit"));
    h
}

/// A bare repository in the test's folder, branch `main`; its `file://` address.
fn bare(h: &Harness, name: &str) -> (PathBuf, String) {
    let path = h.dir.path().join(name);
    git_ok(h.dir.path(), &["init", "-q", "--bare", "-b", "main", name]);
    let path = path.canonical().unwrap();
    let url = format!("file://{}", common::slashed(&path));
    (path, url)
}

/// The project pushed to a bare `origin` with its upstream set, and a clone of it (`other`) where the "colleague"
/// commits; the clone's folder.
fn with_upstream(h: &Harness) -> PathBuf {
    let (_, url) = bare(h, "remote.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    git_ok(&h.root, &["push", "-q", "-u", "origin", "main"]);
    git_ok(h.dir.path(), &["clone", "-q", &url, "other"]);
    h.dir.path().join("other")
}

/// A commit in the clone, pushed: `files` written (path, text) or removed (text `None`).
fn colleague_commits(other: &Path, message: &str, files: &[(&str, Option<&str>)]) {
    for (path, text) in files {
        let full = other.join(path);
        match text {
            Some(t) => {
                std::fs::create_dir_all(full.parent().unwrap()).unwrap();
                std::fs::write(&full, t).unwrap();
            }
            None => {
                let _ = std::fs::remove_file(&full);
            }
        }
    }
    git_ok(other, &["add", "-A", "-f"]);
    git_ok(other, &["commit", "-q", "-m", message]);
    git_ok(other, &["push", "-q", "origin", "main"]);
}

/// No copy was taken by a pull: neither a "Before pull" nor any point of `git.pull` (points of the history's own
/// top-up may come and go).
fn no_pull_copies(h: &Harness) -> bool {
    !h.sup
        .snapshots
        .points(PROJECT)
        .iter()
        .any(|p| p.label == "Before pull" || p.method == "git.pull")
}

fn rev(dir: &Path, what: &str) -> Option<String> {
    let out = plain_git(dir, &["rev-parse", "--verify", "-q", what]);
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn allow(h: &Harness) -> String {
    let answer = h.admin_no_tty(AdminRequest::PushAllow { remote: None }, Some(&h.root));
    h.admin_code(&answer)
}

/// One call: its final frame (events skipped).
fn call(h: &Harness, method: &str, params: Value) -> ServerFrame {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    h.send(json!({"type": "call", "id": id, "method": method, "params": params}));
    loop {
        match h.recv() {
            ServerFrame::Event { .. } | ServerFrame::Stream { .. } => {}
            other => return other,
        }
    }
}

/// The next event `name` (an event about what a call did comes after its answer); its data.
fn event(h: &Harness, name: &str) -> Value {
    loop {
        if let ServerFrame::Event { name: n, data, .. } = h.recv()
            && n == name
        {
            return data;
        }
    }
}

/// The fake server answers `git.status`'s `vcs_status` with these changes (path, kind), the rest as by default.
fn status_of(h: &Harness, changes: &[(&str, &str)]) {
    let entries: Vec<Value> = changes
        .iter()
        .map(|(p, kind)| json!({"path": h.root.join(p), "renamedFrom": null, "staged": null, "unstaged": kind}))
        .collect();
    h.server.set_answer(move |c| match c {
        devtab_server_client::Command::VcsStatus => Ok(Value::Array(entries.clone())),
        other => common::FakeServer::default_answer(other),
    });
}

fn fetch(h: &Harness) -> ServerFrame {
    call(h, "git.fetch", json!({"project": PROJECT}))
}

fn pull(h: &Harness) -> ServerFrame {
    call(h, "git.pull", json!({"project": PROJECT}))
}

fn error(frame: ServerFrame) -> devtab_companion_api::errors::ErrorBody {
    match frame {
        ServerFrame::Error { error, .. } => error,
        other => panic!("expected an error, got {other:?}"),
    }
}

fn result(frame: ServerFrame) -> Value {
    match frame {
        ServerFrame::Result { result, .. } => result,
        other => panic!("expected a result, got {other:?}"),
    }
}

fn reason(frame: ServerFrame) -> (String, Value) {
    let e = error(frame);
    let data = e.data.unwrap_or_default();
    (
        format!(
            "{}:{}",
            e.code.as_str(),
            data["reason"].as_str().unwrap_or_default()
        ),
        data,
    )
}

fn file_in(status: &Value, path: &str) -> Value {
    status["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == path)
        .cloned()
        .unwrap_or(Value::Null)
}

#[test]
fn the_fields_of_the_commit_flow() {
    let h = mine("cf-fields");
    // Never fetched: null.
    let state = h.result("project.state", json!({"project": PROJECT}));
    assert_eq!(state["lastFetchMs"], Value::Null, "{state}");
    // HEAD, for the window that undoes it: the fixture's commit, by "Fixture", not the person (Test Person).
    let head = rev(&h.root, "HEAD").unwrap();
    std::fs::write(h.root.join("keys/id_rsa"), "changed\n").unwrap();
    status_of(
        &h,
        &[
            ("keys/id_rsa", "modified"),
            ("src/app.txt", "modified"),
            ("gone.txt", "deleted"),
        ],
    );
    let status = h.result("git.status", json!({"project": PROJECT}));
    let shown = &status["head"];
    assert_eq!(shown["sha"], head.as_str());
    assert_eq!(shown["summary"], "Second commit");
    assert_eq!(shown["author"], "Fixture");
    assert_eq!(shown["timeMs"], 1_767_312_000_000_u64);
    assert_eq!(shown["mine"], false);
    assert!(head.starts_with(shown["short"].as_str().unwrap()));
    // Secrets by name, the policy of `tree.list`: a changed key is one, the app is not.
    assert_eq!(file_in(&status, "keys/id_rsa")["secret"], true, "{status}");
    assert_eq!(file_in(&status, "src/app.txt")["secret"], false);
    assert_eq!(file_in(&status, "gone.txt")["secret"], false);
    // `mine`: the repository's `user.email`, without case.
    git_ok(
        &h.root,
        &["config", "user.email", "FIXTURE@example.invalid"],
    );
    let status = h.result("git.status", json!({"project": PROJECT}));
    assert_eq!(status["head"]["mine"], true);
    // The outgoing commits too.
    let (_, url) = bare(&h, "remote.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    let o = h.result("git.outgoing", json!({"project": PROJECT}));
    let commits = o["commits"].as_array().unwrap();
    assert_eq!(commits.len(), 2);
    assert!(commits.iter().all(|c| c["mine"] == true), "{o}");
    git_ok(&h.root, &["config", "user.email", "test@example.invalid"]);
    let o = h.result("git.outgoing", json!({"project": PROJECT}));
    assert!(
        o["commits"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["mine"] == false)
    );
    // A person's own fetch shows in `lastFetchMs`.
    git_ok(&h.root, &["push", "-q", "origin", "main"]);
    git_ok(&h.root, &["fetch", "-q", "origin"]);
    let state = h.result("project.state", json!({"project": PROJECT}));
    assert!(state["lastFetchMs"].as_u64().unwrap() > 0, "{state}");
}

#[test]
fn a_read_only_project_gets_no_head_but_its_secrets() {
    let h = Harness::new("cf-view");
    h.git_isolated(true);
    std::fs::write(h.root.join("keys/id_rsa"), "changed\n").unwrap();
    status_of(&h, &[("keys/id_rsa", "modified")]);
    let status = h.result("git.status", json!({"project": PROJECT}));
    assert_eq!(status["head"], Value::Null, "{status}");
    assert_eq!(file_in(&status, "keys/id_rsa")["secret"], true);
    for method in ["git.fetch", "git.pull"] {
        assert_eq!(h.code(method, json!({"project": PROJECT})), "not-mine");
    }
}

#[test]
fn a_fetch_goes_only_where_a_push_may_and_says_what_came() {
    let h = mine("cf-fetch");
    let other = with_upstream(&h);
    colleague_commits(
        &other,
        "From a colleague",
        &[("incoming.txt", Some("new\n"))],
    );
    // Pushes to origin not allowed yet: nothing runs, the command allows them.
    let (r, data) = reason(fetch(&h));
    assert_eq!(r, "fetch-unavailable:not-allowed");
    assert_eq!(data["remote"], "origin");
    assert_eq!(
        data["command"],
        h.devtab_command(&h.root, "push-allow origin"),
        "{data}"
    );
    assert!(!h.root.join(".git/FETCH_HEAD").exists());
    assert_eq!(allow(&h), "ok");
    // Allowed: the fetch goes, says what came, and tells the page.
    h.result("events.subscribe", json!({"project": PROJECT}));
    let fetched = result(fetch(&h));
    assert_eq!(fetched["remote"], "origin");
    assert_eq!(fetched["upstream"], "origin/main");
    assert_eq!(fetched["behind"], 1, "{fetched}");
    assert_eq!(fetched["ahead"], 0);
    assert_eq!(fetched["received"], 1);
    assert!(fetched["lastFetchMs"].as_u64().unwrap() > 0);
    assert_eq!(event(&h, "project.changed"), json!({}));
    let state = h.result("project.state", json!({"project": PROJECT}));
    assert_eq!(state["behind"], 1);
    assert_eq!(state["lastFetchMs"], fetched["lastFetchMs"]);
    // One fetch per project in `limits.minFetchIntervalMs`.
    let e = error(fetch(&h));
    assert_eq!(e.code.as_str(), "rate-limited");
    assert!(e.data.unwrap()["retryAfterMs"].as_u64().unwrap() <= 10_000);
    h.clock.advance(10_000);
    let again = result(fetch(&h));
    assert_eq!(again["behind"], 1);
    assert_eq!(again["received"], 0);
    // The journal: the remote's name and the counts, never an address.
    let lines: Vec<String> = h
        .journal()
        .into_iter()
        .filter(|l| l.contains("git.fetch"))
        .collect();
    assert!(
        lines.iter().any(|l| l.contains("\"received\":1")),
        "{lines:?}"
    );
    assert!(
        !lines
            .iter()
            .any(|l| l.contains("file://") || l.contains("remote.git")),
        "{lines:?}"
    );
    // A remote named that is not one, a name that is not a name.
    h.clock.advance(10_000);
    let (r, data) = reason(call(
        &h,
        "git.fetch",
        json!({"project": PROJECT, "remote": "nope"}),
    ));
    assert_eq!(r, "fetch-unavailable:no-remote");
    assert_eq!(data["remote"], "nope");
    assert_eq!(
        h.code(
            "git.fetch",
            json!({"project": PROJECT, "remote": "a\u{7}b"})
        ),
        "invalid-params"
    );
    // A fetch that fails leaves `lastFetchMs` at the last one that worked (git empties `FETCH_HEAD` as it starts;
    // the companion puts it back).
    let last = h.result("project.state", json!({"project": PROJECT}))["lastFetchMs"].clone();
    let gone = format!("file://{}", common::slashed(&h.dir.path().join("gone.git")));
    git_ok(&h.root, &["remote", "set-url", "origin", &gone]);
    assert_eq!(allow(&h), "ok");
    h.clock.advance(10_000);
    assert_eq!(reason(fetch(&h)).0, "fetch-failed:other");
    let state = h.result("project.state", json!({"project": PROJECT}));
    assert_eq!(state["lastFetchMs"], last);
}

#[test]
fn a_fetch_from_another_address_than_the_push_one_is_refused() {
    let h = mine("cf-address");
    let (_, push_url) = bare(&h, "push.git");
    let (_, fetch_url) = bare(&h, "fetch.git");
    git_ok(&h.root, &["remote", "add", "origin", &fetch_url]);
    git_ok(&h.root, &["config", "remote.origin.pushurl", &push_url]);
    assert_eq!(allow(&h), "ok");
    let (r, data) = reason(fetch(&h));
    assert_eq!(r, "fetch-unavailable:address");
    assert_eq!(
        data["command"],
        h.git_command(&h.root, "fetch origin"),
        "{data}"
    );
    assert!(!h.root.join(".git/FETCH_HEAD").exists());
    // No remote at all.
    let h = mine("cf-no-remote");
    let (r, data) = reason(fetch(&h));
    assert_eq!(r, "fetch-unavailable:no-remote");
    assert_eq!(data["remote"], Value::Null);
    // Several, and nothing chooses: no `origin`, no upstream.
    let (_, a) = bare(&h, "a.git");
    let (_, b) = bare(&h, "b.git");
    git_ok(&h.root, &["remote", "add", "one", &a]);
    git_ok(&h.root, &["remote", "add", "two", &b]);
    assert_eq!(reason(fetch(&h)).0, "fetch-unavailable:no-remote");
}

#[test]
fn a_fetch_runs_no_hook_of_the_project() {
    let h = mine("cf-hooks");
    let other = with_upstream(&h);
    colleague_commits(
        &other,
        "From a colleague",
        &[("incoming.txt", Some("new\n"))],
    );
    assert_eq!(allow(&h), "ok");
    let ran = h.dir.path().join("ran");
    for name in ["reference-transaction", "post-checkout", "post-merge"] {
        let path = h.root.join(".git/hooks").join(name);
        std::fs::write(
            &path,
            format!("#!/bin/sh\necho {name} >> '{}'\n", ran.display()),
        )
        .unwrap();
        common::set_mode(&path, 0o755);
    }
    // A plain git in a terminal would run it: the hook is real.
    git_ok(&h.root, &["update-ref", "refs/heads/probe", "HEAD"]);
    assert!(ran.exists(), "the hook does not run even in a terminal");
    std::fs::remove_file(&ran).unwrap();
    let fetched = result(fetch(&h));
    assert_eq!(fetched["received"], 1);
    assert!(
        !ran.exists(),
        "a hook ran: {}",
        std::fs::read_to_string(&ran).unwrap_or_default()
    );
    let pulled = result(pull(&h));
    assert_eq!(pulled["pulled"], 1);
    assert!(
        !ran.exists(),
        "a hook ran: {}",
        std::fs::read_to_string(&ran).unwrap_or_default()
    );
}

/// A stand-in ssh through `core.sshCommand` that writes `lines` to stderr and fails as ssh does; the project's
/// origin an ssh address with credentials in it.
fn fake_ssh(h: &Harness, body: &str) {
    let ssh = h.dir.path().join("fake-ssh");
    std::fs::write(&ssh, format!("#!/bin/sh\n{body}\n")).unwrap();
    common::set_mode(&ssh, 0o755);
    git_ok(
        &h.root,
        &["config", "core.sshCommand", &common::slashed(&ssh)],
    );
    git_ok(
        &h.root,
        &[
            "remote",
            "add",
            "origin",
            "ssh://user:ssh-token@example.invalid/r.git",
        ],
    );
    assert_eq!(allow(h), "ok");
}

#[test]
fn fetch_failures_are_one_phrase_with_the_fetch_for_a_terminal() {
    for (label, body, want) in [
        (
            "cf-network",
            "echo 'ssh: Could not resolve hostname example.invalid: nodename nor servname provided' >&2\nexit 255",
            "network",
        ),
        (
            "cf-auth",
            "echo 'git@example.invalid: Permission denied (publickey).' >&2\nexit 255",
            "auth",
        ),
        (
            "cf-asks",
            "echo 'Host key verification failed.' >&2\nexit 255",
            "needs-input",
        ),
    ] {
        let h = mine(label);
        fake_ssh(&h, body);
        let (r, data) = reason(fetch(&h));
        assert_eq!(r, format!("fetch-failed:{want}"), "{data}");
        assert_eq!(
            data["command"],
            h.git_command(&h.root, "fetch origin"),
            "{data}"
        );
        let output = data["output"].as_str().unwrap();
        assert!(!output.contains("ssh-token"), "{output}");
        // Never fetched: git emptied `FETCH_HEAD` as it started, which is not a fetch.
        let state = h.result("project.state", json!({"project": PROJECT}));
        assert_eq!(state["lastFetchMs"], Value::Null, "{label}");
    }
}

fn alive(pid: &str) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
fn cancel_and_the_time_limit_stop_a_fetch_with_everything_it_started() {
    let h = Harness::mine_with("cf-cancel", |c| c.limits.fetch_timeout_ms = 1500);
    h.git_isolated(true);
    let pids = h.dir.path().join("pids");
    std::fs::create_dir_all(&pids).unwrap();
    fake_ssh(
        &h,
        &format!(
            "sleep 600 &\necho $! > '{p}/sleep'\nwait",
            p = pids.display()
        ),
    );
    // The time limit, on the supervisor's clock: it runs out when the test moves the time on, once ssh runs.
    h.send(
        json!({"type": "call", "id": 7200, "method": "git.fetch", "params": {"project": PROJECT}}),
    );
    common::wait_until("ssh did not start", || pids.join("sleep").exists());
    h.clock.advance(1500);
    let e = loop {
        match h.recv() {
            ServerFrame::Error {
                id: Some(7200),
                error,
            } => break error,
            ServerFrame::Result { id: 7200, .. } => panic!("fetched"),
            _ => {}
        }
    };
    assert_eq!(e.code.as_str(), "fetch-failed");
    assert_eq!(e.data.unwrap()["reason"], "timeout");
    let pid = std::fs::read_to_string(pids.join("sleep")).unwrap();
    assert!(!alive(&pid), "ssh's child was stopped");
    std::fs::remove_file(pids.join("sleep")).unwrap();
    // Cancel.
    h.clock.advance(10_000);
    h.send(
        json!({"type": "call", "id": 7201, "method": "git.fetch", "params": {"project": PROJECT}}),
    );
    common::wait_until("ssh did not start", || pids.join("sleep").exists());
    h.send(json!({"type": "cancel", "id": 7201}));
    let e = loop {
        match h.recv() {
            ServerFrame::Error {
                id: Some(7201),
                error,
            } => break error,
            ServerFrame::Result { id: 7201, .. } => panic!("fetched"),
            _ => {}
        }
    };
    assert_eq!(e.code.as_str(), "cancelled");
    assert!(!alive(
        &std::fs::read_to_string(pids.join("sleep")).unwrap()
    ));
}

#[test]
fn a_pull_fast_forwards_without_copies_of_committed_files_and_tells_the_page() {
    let h = mine("cf-pull");
    let other = with_upstream(&h);
    colleague_commits(
        &other,
        "Two files",
        &[
            ("incoming.txt", Some("new\n")),
            (
                "docs/readme.md",
                Some("# Readme\n\nChanged by a colleague.\n"),
            ),
        ],
    );
    colleague_commits(&other, "And one gone", &[("crlf.txt", None)]);
    // Before a fetch, nothing came: up to date.
    let up = result(pull(&h));
    assert_eq!(up["pulled"], 0);
    assert_eq!(up["files"], 0);
    assert_eq!(allow(&h), "ok");
    assert_eq!(result(fetch(&h))["behind"], 2);
    h.result("events.subscribe", json!({"project": PROJECT}));
    let pulled = result(pull(&h));
    assert_eq!(pulled["branch"], "main");
    assert_eq!(pulled["upstream"], "origin/main");
    assert_eq!(pulled["pulled"], 2);
    assert_eq!(pulled["files"], 3);
    let upstream = rev(&h.root, "origin/main").unwrap();
    assert_eq!(pulled["headSha"], upstream.as_str());
    assert_eq!(rev(&h.root, "HEAD").unwrap(), upstream);
    assert_eq!(event(&h, "project.changed"), json!({}));
    // On disk: the incoming versions; what the person had changed stays.
    assert_eq!(
        std::fs::read_to_string(h.root.join("docs/readme.md")).unwrap(),
        "# Readme\n\nChanged by a colleague.\n"
    );
    assert!(h.root.join("incoming.txt").exists());
    assert!(!h.root.join("crlf.txt").exists());
    assert!(
        std::fs::read_to_string(h.root.join("src/app.txt"))
            .unwrap()
            .contains("line 03 changed")
    );
    assert!(h.root.join("src/new.txt").exists());
    // No copy of what it wrote or deleted: each was a committed version git keeps.
    assert!(no_pull_copies(&h));
    // The journal: counts only.
    let line = h
        .journal()
        .into_iter()
        .rfind(|l| l.contains("git.pull"))
        .unwrap();
    assert!(
        line.contains("\"commits\":2") && line.contains("\"files\":3"),
        "{line}"
    );
    assert!(!line.contains("readme"), "{line}");
    // Nothing more: up to date.
    assert_eq!(result(pull(&h))["pulled"], 0);
}

#[test]
fn a_pull_refuses_what_is_not_a_fast_forward_with_nothing_changed() {
    let h = mine("cf-pull-refused");
    // No upstream yet.
    let (r, data) = reason(pull(&h));
    assert_eq!(r, "pull-unavailable:no-upstream");
    assert_eq!(
        data["command"],
        h.git_command(&h.root, "pull --ff-only"),
        "{data}"
    );
    let other = with_upstream(&h);
    assert_eq!(allow(&h), "ok");
    // Local changes the pull would overwrite: the changed app, an ignored file it would replace.
    colleague_commits(
        &other,
        "Touches the app",
        &[
            ("src/app.txt", Some("their app\n")),
            ("build/out.txt", Some("theirs\n")),
        ],
    );
    result(fetch(&h));
    let head = rev(&h.root, "HEAD").unwrap();
    let (r, data) = reason(pull(&h));
    assert_eq!(r, "pull-unavailable:local-changes");
    let paths: Vec<&str> = data["paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert!(paths.contains(&"src/app.txt"), "{paths:?}");
    assert!(paths.contains(&"build/out.txt"), "{paths:?}");
    assert_eq!(rev(&h.root, "HEAD").unwrap(), head);
    assert_eq!(
        std::fs::read_to_string(h.root.join("build/out.txt")).unwrap(),
        "ignored build output\n"
    );
    // A commit of the branch's own: not a fast-forward.
    git_ok(&h.root, &["checkout", "-q", "--", "src/app.txt"]);
    std::fs::remove_file(h.root.join("build/out.txt")).unwrap();
    git_ok(&h.root, &["commit", "-q", "--allow-empty", "-m", "Mine"]);
    let (r, data) = reason(pull(&h));
    assert_eq!(r, "pull-unavailable:diverged");
    assert_eq!(data["command"], h.git_command(&h.root, "pull"), "{data}");
    git_ok(&h.root, &["reset", "-q", "--hard", &head]);
    // An operation in progress.
    std::fs::write(h.root.join(".git/MERGE_HEAD"), format!("{head}\n")).unwrap();
    assert_eq!(reason(pull(&h)).0, "pull-unavailable:operation");
    std::fs::remove_file(h.root.join(".git/MERGE_HEAD")).unwrap();
    // A detached HEAD.
    git_ok(&h.root, &["checkout", "-q", "--detach"]);
    assert_eq!(reason(pull(&h)).0, "pull-unavailable:detached");
    git_ok(&h.root, &["checkout", "-q", "main"]);
    assert_eq!(rev(&h.root, "HEAD").unwrap(), head);
}

#[test]
fn a_pull_writes_committed_secrets_and_runs_no_filter() {
    let h = mine("cf-pull-policy");
    let other = with_upstream(&h);
    assert_eq!(allow(&h), "ok");
    // A secret by its name comes in as any file: git writes what was committed.
    colleague_commits(
        &other,
        "A key",
        &[
            ("keys/id_rsa", Some("theirs\n")),
            ("certs/test.pem", Some("a committed test certificate\n")),
        ],
    );
    result(fetch(&h));
    let pulled = result(pull(&h));
    assert_eq!(pulled["pulled"], 1, "{pulled}");
    assert_eq!(pulled["files"], 2, "{pulled}");
    assert_eq!(
        std::fs::read_to_string(h.root.join("keys/id_rsa")).unwrap(),
        "theirs\n"
    );
    assert_eq!(
        std::fs::read_to_string(h.root.join("certs/test.pem")).unwrap(),
        "a committed test certificate\n"
    );
    // A secret changed on disk is still in the way, as any file.
    colleague_commits(&other, "Another key", &[("keys/id_rsa", Some("newer\n"))]);
    h.clock.advance(10_000);
    result(fetch(&h));
    std::fs::write(h.root.join("keys/id_rsa"), "mine\n").unwrap();
    let head = rev(&h.root, "HEAD").unwrap();
    let (r, data) = reason(pull(&h));
    assert_eq!(r, "pull-unavailable:local-changes", "{data}");
    assert_eq!(data["paths"], json!(["keys/id_rsa"]), "{data}");
    assert_eq!(rev(&h.root, "HEAD").unwrap(), head);
    assert_eq!(
        std::fs::read_to_string(h.root.join("keys/id_rsa")).unwrap(),
        "mine\n"
    );
    // A file a filter of the repository would smudge, by the attributes that come with it.
    let h = mine("cf-pull-filter");
    let other = with_upstream(&h);
    assert_eq!(allow(&h), "ok");
    colleague_commits(
        &other,
        "Large files",
        &[
            (
                ".gitattributes",
                Some("*.psd filter=lfs diff=lfs merge=lfs -text\n"),
            ),
            ("art.psd", Some("pointer\n")),
        ],
    );
    result(fetch(&h));
    let head = rev(&h.root, "HEAD").unwrap();
    assert_eq!(reason(pull(&h)).0, "pull-unavailable:filter");
    assert_eq!(rev(&h.root, "HEAD").unwrap(), head);
    assert!(!h.root.join("art.psd").exists());
}

#[test]
fn a_pull_in_a_project_inside_a_larger_repository_checks_the_projects_own_files() {
    // The fixture's repository is the larger one; the project is its folder `docs`.
    let h = Harness::mine_with("cf-pull-nested", |c| {
        c.projects[0].root = c.projects[0].root.join("docs");
    });
    h.git_isolated(true);
    let _ = std::fs::remove_file(h.root.join(".git/hooks/pre-commit"));
    let top = h.root.clone();
    let docs = top.join("docs");
    let other = with_upstream(&h);
    let answer = h.admin_no_tty(AdminRequest::PushAllow { remote: None }, Some(&docs));
    assert_eq!(h.admin_code(&answer), "ok");
    colleague_commits(
        &other,
        "The docs and the app",
        &[
            (
                "docs/readme.md",
                Some("# Readme\n\nChanged by a colleague.\n"),
            ),
            ("docs/guide.md", Some("# Guide\n")),
            ("docs/build/notes.txt", Some("theirs\n")),
            ("src/app.txt", Some("their app\n")),
        ],
    );
    result(fetch(&h));
    let head = rev(&top, "HEAD").unwrap();
    // An ignored file of the project that the pull would replace is named by the project's path; the app changed
    // on disk outside the project (the fixture's) is counted, never named.
    std::fs::create_dir_all(docs.join("build")).unwrap();
    std::fs::write(docs.join("build/notes.txt"), "mine, ignored\n").unwrap();
    let (r, data) = reason(pull(&h));
    assert_eq!(r, "pull-unavailable:local-changes", "{data}");
    assert_eq!(data["paths"], json!(["build/notes.txt"]), "{data}");
    assert_eq!(data["outside"], 1, "{data}");
    // The project's own folder, `docs`, given to git with `-C`, as this system's shells take it.
    assert_eq!(
        data["command"],
        h.git_command(&docs, "pull --ff-only"),
        "{data}"
    );
    let command = data["command"].as_str().unwrap();
    assert!(command.starts_with("git -C "), "{command}");
    #[cfg(unix)]
    assert!(command.ends_with("/docs pull --ff-only"), "{command}");
    #[cfg(windows)]
    assert!(
        command.ends_with("\\docs pull --ff-only") || command.ends_with("\\docs\" pull --ff-only"),
        "{command}"
    );
    assert_eq!(rev(&top, "HEAD").unwrap(), head);
    assert_eq!(
        std::fs::read_to_string(docs.join("build/notes.txt")).unwrap(),
        "mine, ignored\n"
    );
    // Only the change outside: counted, and still nothing named. (The folder goes too: an ignored folder is
    // listed by `status` as a whole, empty or not.)
    std::fs::remove_dir_all(docs.join("build")).unwrap();
    let (r, data) = reason(pull(&h));
    assert_eq!(r, "pull-unavailable:local-changes", "{data}");
    assert_eq!(data["paths"], json!([]), "{data}");
    assert_eq!(data["outside"], 1, "{data}");
    // With the change outside put away, the pull goes, with no copies (what it writes is committed).
    git_ok(&top, &["checkout", "-q", "--", "src/app.txt"]);
    let pulled = result(pull(&h));
    assert_eq!(pulled["pulled"], 1);
    assert_eq!(pulled["files"], 4);
    assert_eq!(
        rev(&top, "HEAD").unwrap(),
        rev(&top, "origin/main").unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(docs.join("readme.md")).unwrap(),
        "# Readme\n\nChanged by a colleague.\n"
    );
    assert_eq!(
        std::fs::read_to_string(top.join("src/app.txt")).unwrap(),
        "their app\n"
    );
    assert!(no_pull_copies(&h));
}

#[test]
fn a_fetch_and_the_state_of_a_project_inside_a_larger_repository_see_its_upstream_and_hooks() {
    // The fixture's repository is the larger one; the project is its folder `docs`.
    let h = Harness::mine_with("cf-fetch-nested", |c| {
        c.projects[0].root = c.projects[0].root.join("docs");
    });
    h.git_isolated(true);
    let top = h.root.clone();
    let docs = top.join("docs");
    let _ = std::fs::remove_file(top.join(".git/hooks/pre-commit"));
    let other = with_upstream(&h);
    let answer = h.admin_no_tty(AdminRequest::PushAllow { remote: None }, Some(&docs));
    assert_eq!(h.admin_code(&answer), "ok");
    let state = || h.result("project.state", json!({"project": PROJECT}));
    // The upstream the push set, before any fetch.
    let before = state();
    assert_eq!(before["upstream"], "origin/main", "{before}");
    assert_eq!(before["behind"], 0, "{before}");
    assert_eq!(before["lastFetchMs"], Value::Null, "{before}");
    // A colleague's commit: the fetch says it came, and the state says how far behind.
    colleague_commits(
        &other,
        "From a colleague",
        &[("docs/incoming.md", Some("new\n"))],
    );
    let fetched = result(fetch(&h));
    assert_eq!(fetched["upstream"], "origin/main", "{fetched}");
    assert_eq!(fetched["behind"], 1, "{fetched}");
    assert_eq!(fetched["ahead"], 0, "{fetched}");
    assert_eq!(fetched["received"], 1, "{fetched}");
    assert!(fetched["lastFetchMs"].as_u64().unwrap() > 0, "{fetched}");
    let after = state();
    assert_eq!(after["upstream"], "origin/main", "{after}");
    assert_eq!(after["behind"], 1, "{after}");
    assert_eq!(after["lastFetchMs"], fetched["lastFetchMs"], "{after}");
    // A commit of the person's own: one ahead too.
    git_ok(&top, &["commit", "-q", "--allow-empty", "-m", "Mine"]);
    let after = state();
    assert_eq!(
        (&after["ahead"], &after["behind"]),
        (&json!(1), &json!(1)),
        "{after}"
    );
    // The hooks are the repository's, in its `.git` above the project.
    let hook = |path: &Path| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
        common::set_mode(path, 0o755);
    };
    hook(&top.join(".git/hooks/pre-push"));
    let hooks = state();
    assert!(
        hooks["hooks"]
            .as_array()
            .unwrap()
            .contains(&json!("pre-push")),
        "{hooks}"
    );
    assert_eq!(hooks["hooksPath"], false, "{hooks}");
    // `core.hooksPath` relative to the top of the working tree, naming a folder of the project: its hooks are the
    // ones, and the project's writes there are marked as such.
    git_ok(&top, &["config", "core.hooksPath", "docs/hooks"]);
    hook(&docs.join("hooks/pre-commit"));
    let hooks = state();
    let names = hooks["hooks"].as_array().unwrap();
    assert!(names.contains(&json!("pre-commit")), "{hooks}");
    assert!(!names.contains(&json!("pre-push")), "{hooks}");
    assert_eq!(hooks["hooksPath"], true, "{hooks}");
    let created = h.result(
        "file.create",
        json!({"project": PROJECT, "path": "hooks/commit-msg", "text": "#!/bin/sh\n"}),
    );
    assert_eq!(created["protected"], "hooks-path", "{created}");
}

#[test]
fn fetch_and_pull_stop_while_writing_is_paused() {
    let h = mine("cf-paused");
    let _other = with_upstream(&h);
    assert_eq!(allow(&h), "ok");
    h.sup.pause_writes(devtabd::pause::PausedBy::Terminal);
    for method in ["git.fetch", "git.pull"] {
        assert_eq!(
            h.code(method, json!({"project": PROJECT})),
            "paused",
            "{method}"
        );
    }
    assert!(!h.root.join(".git/FETCH_HEAD").exists());
}

/// A mark of a pull: (name, sha, branch, from, commits).
type PullMark = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<u32>,
);

/// The marks of the companion's pulls, oldest first.
fn pull_marks(h: &Harness) -> Vec<PullMark> {
    h.sup
        .snapshots
        .marks(PROJECT)
        .into_iter()
        .filter(|m| m.kind == "system")
        .map(|m| {
            assert_eq!(m.operation.as_deref(), Some("pull"), "{m:?}");
            (m.name, m.sha, m.branch, m.from, m.commits)
        })
        .collect()
}

#[test]
fn a_pull_that_brings_commits_leaves_a_mark_and_one_that_brings_none_does_not() {
    let h = mine("cf-pull-mark");
    let other = with_upstream(&h);
    colleague_commits(&other, "One", &[("incoming.txt", Some("new\n"))]);
    colleague_commits(&other, "Two", &[("second.txt", Some("two\n"))]);
    // Up to date before a fetch: no mark; a fetch brings nothing to the files: no mark.
    assert_eq!(result(pull(&h))["pulled"], 0);
    assert_eq!(allow(&h), "ok");
    assert_eq!(result(fetch(&h))["behind"], 2);
    assert!(pull_marks(&h).is_empty());
    let pulled = result(pull(&h));
    assert_eq!(pulled["pulled"], 2);
    assert_eq!(
        pull_marks(&h),
        [(
            "Pull of 2 commits from origin/main".to_owned(),
            rev(&h.root, "HEAD"),
            Some("main".to_owned()),
            Some("origin/main".to_owned()),
            Some(2)
        )]
    );
    // Nothing more to bring: no mark.
    assert_eq!(result(pull(&h))["pulled"], 0);
    // One commit: "Pull of 1 commit".
    colleague_commits(&other, "Three", &[("third.txt", Some("three\n"))]);
    h.clock.advance(60_000);
    assert_eq!(result(fetch(&h))["behind"], 1);
    assert_eq!(result(pull(&h))["pulled"], 1);
    let marks = pull_marks(&h);
    assert_eq!(marks.len(), 2);
    assert_eq!(marks[1].0, "Pull of 1 commit from origin/main");
}
