//! The push (§6.9, gate З6а) with the companion's own git, only ever to a bare repository in the test's folder
//! (`file://`): what goes and where (the upstream, `--set-upstream`, the rules that choose a remote, several
//! remotes, a detached HEAD), refusals of the remote (not a fast-forward, a server hook), a failing `pre-push`,
//! a push that wants to ask (a stand-in `ssh` through `core.sshCommand`: never the network), credentials in
//! addresses redacted in the stream, the errors and the journal, the first push and its permission (the
//! companion's window on a scripted confirmer, `devtab push-allow` without one, a new address asks again, forgotten
//! when the project is made read-only, its trusted folder removed, the project removed, `devtab push-forget`), the
//! rate, cancel and the time limit.
//!
//! git here never reads the machine's configuration, keychain, agent or credentials (`Harness::git_isolated`,
//! `common::plain_git`), and no address leaves the test's folder.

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
use devtabd::confirm::{Outcome, ScriptedConfirmer};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(50_000);

fn mine(label: &str) -> Harness {
    let h = Harness::mine(label);
    h.git_isolated(true);
    // The fixture's pre-commit hook refuses every commit; the tests commit with their own git.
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

fn hook(root: &Path, name: &str, body: &str) {
    let path = root.join(".git/hooks").join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    common::set_mode(&path, 0o755);
}

fn rev(dir: &Path, what: &str) -> Option<String> {
    let out = plain_git(dir, &["rev-parse", "--verify", "-q", what]);
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// One call: its final frame and the text of its stream frames.
fn call(h: &Harness, method: &str, params: Value) -> (ServerFrame, String) {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    h.send(json!({"type": "call", "id": id, "method": method, "params": params}));
    let mut text = String::new();
    loop {
        match h.recv() {
            ServerFrame::Stream { id: i, data, .. } if i == id => {
                text.push_str(data["text"].as_str().unwrap_or_default());
            }
            ServerFrame::Stream { .. } | ServerFrame::Event { .. } => {}
            other => return (other, text),
        }
    }
}

/// `git.push` with `expect` from `git.outgoing`.
fn push(h: &Harness) -> (ServerFrame, String) {
    let o = h.result("git.outgoing", json!({"project": PROJECT}));
    call(h, "git.push", expect_of(&o))
}

fn expect_of(o: &Value) -> Value {
    json!({"project": PROJECT, "expect": {"headSha": o["headSha"], "remote": o["remote"], "branch": o["branch"]}})
}

fn code(frame: &ServerFrame) -> String {
    match frame {
        ServerFrame::Error { error, .. } => error.code.as_str().to_owned(),
        ServerFrame::Result { .. } => "ok".to_owned(),
        other => panic!("unexpected {other:?}"),
    }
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

fn allow(h: &Harness, remote: Option<&str>) -> String {
    let answer = h.admin_no_tty(
        AdminRequest::PushAllow {
            remote: remote.map(str::to_owned),
        },
        Some(&h.root),
    );
    h.admin_code(&answer)
}

/// The push lines of the journal.
fn push_lines(h: &Harness) -> Vec<String> {
    h.journal()
        .into_iter()
        .filter(|l| l.contains("git.push") || l.contains("push-allow") || l.contains("push-forget"))
        .collect()
}

#[test]
fn the_first_push_without_a_window_names_push_allow_then_goes_and_sets_the_upstream() {
    let h = mine("push-first");
    let (remote, url) = bare(&h, "remote.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    let head = rev(&h.root, "HEAD").unwrap();

    let state = h.result("project.state", json!({"project": PROJECT}));
    assert_eq!(state["upstream"], Value::Null, "{state}");

    let o = h.result("git.outgoing", json!({"project": PROJECT}));
    assert_eq!(o["branch"], "main");
    assert_eq!(o["remote"], "origin");
    assert_eq!(o["target"], "main");
    assert_eq!(o["upstream"], Value::Null);
    assert_eq!(o["setUpstream"], true);
    assert_eq!(o["host"], Value::Null, "a file:// remote has no host");
    assert_eq!(o["allowed"], false);
    assert_eq!(o["headSha"], head);
    assert_eq!(o["commits"].as_array().unwrap().len(), 2);
    assert_eq!(o["commits"][0]["summary"], "Second commit");
    assert_eq!(o["commits"][1]["summary"], "First commit");
    assert_eq!(o["more"], false);

    // This version has no window: the page is told the command, and nothing went.
    let e = error(call(&h, "git.push", expect_of(&o)).0);
    assert_eq!(e.code.as_str(), "confirmation-unavailable");
    let command = e.data.as_ref().unwrap()["command"].as_str().unwrap();
    assert_eq!(
        command,
        h.devtab_command(&h.root, "push-allow origin"),
        "{command}"
    );
    assert!(
        e.message.contains("devtab push-allow origin"),
        "{}",
        e.message
    );
    assert!(
        rev(&remote, "refs/heads/main").is_none(),
        "nothing was pushed"
    );

    // The person allows it in the project's folder; from elsewhere it is refused.
    let elsewhere = h.admin_no_tty(AdminRequest::PushAllow { remote: None }, Some(h.dir.path()));
    assert_eq!(h.admin_code(&elsewhere), "refused");
    assert_eq!(allow(&h, None), "ok");
    assert_eq!(
        h.result("git.outgoing", json!({"project": PROJECT}))["allowed"],
        true
    );
    let config = std::fs::read_to_string(h.sup.layout.config()).unwrap();
    assert!(
        config.contains("push_allowed") && !config.contains(&url),
        "no address in config.toml"
    );

    let (frame, stream) = call(&h, "git.push", expect_of(&o));
    let r = result(frame);
    assert_eq!(
        r,
        json!({"pushed": 2, "remote": "origin", "branch": "main", "setUpstream": true})
    );
    assert_eq!(
        rev(&remote, "refs/heads/main").as_deref(),
        Some(head.as_str())
    );
    assert_eq!(
        git_ok(&h.root, &["config", "branch.main.remote"]).trim(),
        "origin"
    );
    assert!(
        stream.contains("refs/heads/main:refs/heads/main"),
        "{stream}"
    );

    // Now the branch has an upstream and nothing to send; `project.state` says so at once (the server in its
    // restricted mode never sees an upstream: the supervisor reads it from the repository's files).
    let state = h.result("project.state", json!({"project": PROJECT}));
    assert_eq!(
        (&state["upstream"], &state["ahead"], &state["behind"]),
        (&json!("origin/main"), &json!(0), &json!(0)),
        "{state}"
    );
    h.clock.advance(10_000);
    let o = h.result("git.outgoing", json!({"project": PROJECT}));
    assert_eq!(o["upstream"], "origin/main");
    assert_eq!(o["setUpstream"], false);
    assert_eq!(o["commits"], json!([]));
    assert_eq!(o["behindAtLastFetch"], 0);
    let r = result(call(&h, "git.push", expect_of(&o)).0);
    assert_eq!(r["pushed"], 0);
    assert_eq!(r["setUpstream"], false);
    // A commit after the push is ahead of the upstream.
    std::fs::write(h.root.join("after-push.txt"), "after\n").unwrap();
    git_ok(&h.root, &["add", "after-push.txt"]);
    git_ok(&h.root, &["commit", "-q", "-m", "After the push"]);
    let state = h.result("project.state", json!({"project": PROJECT}));
    assert_eq!(
        (&state["ahead"], &state["behind"]),
        (&json!(1), &json!(0)),
        "{state}"
    );

    // The journal: branch, remote's name, commits, outcome; never an address or an output.
    let lines = push_lines(&h);
    assert!(
        lines.iter().any(|l| l.contains("confirmation-unavailable")),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("\"commits\":2") && l.contains("\"branch\":\"main\"")),
        "{lines:?}"
    );
    for l in &lines {
        assert!(
            !l.contains("file://") && !l.contains(&remote.display().to_string()),
            "{l}"
        );
        assert!(
            !l.contains("refs/heads/main:"),
            "no output in the journal: {l}"
        );
    }
}

#[test]
fn the_companion_s_window_asks_once_per_address_and_a_new_address_asks_again() {
    let h = mine("push-window");
    let (_, url) = bare(&h, "remote.git");
    let (other, other_url) = bare(&h, "moved.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    let confirmer = Arc::new(ScriptedConfirmer::answers([Outcome::YES]));
    h.script(confirmer.clone());
    assert_eq!(code(&push(&h).0), "ok");
    let shown = confirmer.shown();
    assert_eq!(shown.len(), 1);
    let lines = shown[0].prompt.lines.join("\n");
    assert_eq!(shown[0].prompt.title, "Push to a remote repository?");
    assert!(
        lines.contains("Remote:         origin") && lines.contains("Commits:        2"),
        "{lines}"
    );
    assert!(lines.contains("main → origin/main"), "{lines}");

    // The same address: no window. The rate: one push per ten seconds.
    std::fs::write(h.root.join("next.txt"), "next\n").unwrap();
    git_ok(&h.root, &["add", "next.txt"]);
    git_ok(&h.root, &["commit", "-q", "-m", "Next"]);
    let e = error(push(&h).0);
    assert_eq!(e.code.as_str(), "rate-limited");
    assert!(e.data.unwrap()["retryAfterMs"].as_u64().unwrap() <= 10_000);
    h.clock.advance(10_000);
    assert_eq!(code(&push(&h).0), "ok");
    assert_eq!(confirmer.shown().len(), 1, "no second window");

    // S14: the address changes (a file the configuration includes, `insteadOf`): a new window; declined, nothing goes.
    h.clock.advance(10_000);
    git_ok(&h.root, &["remote", "set-url", "origin", &other_url]);
    let e = error(push(&h).0);
    assert_eq!(e.code.as_str(), "confirmation-declined");
    assert_eq!(confirmer.shown().len(), 2);
    assert!(rev(&other, "refs/heads/main").is_none());
    // `url.<base>.insteadOf` counts: a name that resolves to the allowed address needs no window …
    let base = h.dir.path().canonical().unwrap();
    git_ok(
        &h.root,
        &["remote", "set-url", "origin", "mirror:remote.git"],
    );
    let insteadof = format!("url.file://{}/.insteadOf", common::slashed(&base));
    git_ok(&h.root, &["config", &insteadof, "mirror:"]);
    h.clock.advance(10_000);
    assert_eq!(code(&push(&h).0), "ok");
    assert_eq!(confirmer.shown().len(), 2);
    // … and the same name sent elsewhere by it asks again.
    std::fs::create_dir_all(base.join("elsewhere")).unwrap();
    git_ok(
        &base.join("elsewhere"),
        &["init", "-q", "--bare", "-b", "main", "remote.git"],
    );
    git_ok(&h.root, &["config", "--unset", &insteadof]);
    git_ok(
        &h.root,
        &[
            "config",
            &format!("url.file://{}/elsewhere/.insteadOf", common::slashed(&base)),
            "mirror:",
        ],
    );
    h.clock.advance(10_000);
    confirmer.push(devtabd::confirm::scripted::Step::Answer(Outcome::YES));
    assert_eq!(code(&push(&h).0), "ok");
    assert_eq!(confirmer.shown().len(), 3);
    assert!(rev(&base.join("elsewhere/remote.git"), "refs/heads/main").is_some());
}

#[test]
fn an_address_the_window_cannot_show_names_push_allow_which_prints_it_written_out() {
    let h = mine("push-not-shown");
    // A folder name with a character that turns the text round (U+202E): the window refuses to show the address.
    let (remote, url) = bare(&h, "re\u{202e}mote.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    let confirmer = Arc::new(ScriptedConfirmer::answers([Outcome::YES]));
    h.script(confirmer.clone());
    let e = error(push(&h).0);
    assert_eq!(e.code.as_str(), "confirmation-unavailable");
    let data = e.data.as_ref().unwrap();
    assert_eq!(data["reason"], "not-shown");
    let command = data["command"].as_str().unwrap();
    assert_eq!(
        command,
        h.devtab_command(&h.root, "push-allow origin"),
        "the command allows, it does not push: {command}"
    );
    assert!(!command.contains("git push"), "{command}");
    assert!(
        e.message.contains("devtab push-allow origin") && e.message.contains("git remote -v"),
        "{}",
        e.message
    );
    assert!(confirmer.shown().is_empty(), "no window");
    assert!(rev(&remote, "refs/heads/main").is_none(), "nothing went");

    // In the terminal the address is printed with the character written out, then the page's push goes.
    let answer = h.admin_no_tty(AdminRequest::PushAllow { remote: None }, Some(&h.root));
    let devtab_companion_api::admin::AdminResponse::Ok { result } = answer else {
        panic!("{answer:?}")
    };
    let address = result["address"].as_str().unwrap();
    assert!(
        address.contains("re\\u{202e}mote.git") && !address.contains('\u{202e}'),
        "{address}"
    );
    h.clock.advance(10_000);
    assert_eq!(code(&push(&h).0), "ok");
    assert!(confirmer.shown().is_empty(), "allowed: still no window");
    assert!(rev(&remote, "refs/heads/main").is_some());
}

#[test]
fn permissions_are_forgotten_when_the_project_stops_being_writable_or_by_push_forget() {
    let h = mine("push-forget");
    let (_, url) = bare(&h, "remote.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    let allowed = || h.result("git.outgoing", json!({"project": PROJECT}))["allowed"] == true;
    assert_eq!(allow(&h, Some("origin")), "ok");
    assert!(allowed());
    // `devtab push-forget`.
    let forgot = h.admin_no_tty(AdminRequest::PushForget { remote: None }, Some(&h.root));
    assert_eq!(h.admin_code(&forgot), "ok");
    assert!(!allowed());
    // Made read-only by the page, writable again: asked again.
    assert_eq!(allow(&h, None), "ok");
    assert_eq!(h.code("project.setView", json!({"project": PROJECT})), "ok");
    assert_eq!(
        h.code("git.outgoing", json!({"project": PROJECT})),
        "not-mine"
    );
    let again = h.admin_no_tty(
        AdminRequest::Add {
            path: h.root.display().to_string(),
            write: true,
            tty: false,
            profiles: Vec::new(),
        },
        Some(&h.root),
    );
    assert_eq!(h.admin_code(&again), "ok");
    assert!(!allowed());
    // A view project cannot be allowed at all.
    assert_eq!(allow(&h, None), "ok");
    let lowered = h.admin_no_tty(
        AdminRequest::ReadOnly {
            project: PROJECT.into(),
        },
        None,
    );
    assert_eq!(h.admin_code(&lowered), "ok");
    assert_eq!(allow(&h, None), "refused");
    assert!(devtabd::state::lock(&h.sup.config).push_allowed.is_empty());
    // An unknown remote is refused.
    let raise = h.admin_no_tty(
        AdminRequest::Add {
            path: h.root.display().to_string(),
            write: true,
            tty: false,
            profiles: Vec::new(),
        },
        Some(&h.root),
    );
    assert_eq!(h.admin_code(&raise), "ok");
    assert_eq!(allow(&h, Some("nowhere")), "refused");
    // Removed: forgotten.
    assert_eq!(allow(&h, None), "ok");
    assert_eq!(h.code("project.remove", json!({"project": PROJECT})), "ok");
    assert!(devtabd::state::lock(&h.sup.config).push_allowed.is_empty());
    assert!(push_lines(&h).iter().any(|l| l.contains("push-forget")));
}

#[test]
fn removing_the_trusted_folder_that_made_a_project_writable_forgets_its_permissions() {
    let h = Harness::with_config("push-untrust", |c| {
        let folder = c.projects[0].root.parent().unwrap().to_path_buf();
        c.projects[0].via = devtab_companion_api::methods::Via::Location;
        c.locations.push(devtabd::config::LocationEntry {
            id: "l_abcdefgh23".into(),
            path: folder,
            name: "Work".into(),
            mode: devtab_companion_api::methods::LocationMode::Write,
            created_ms: 0,
            created_via: devtab_companion_api::methods::CreatedVia::Terminal,
            unread: false,
        });
    });
    h.git_isolated(true);
    assert_eq!(h.class_of(PROJECT).0, "mine");
    let (_, url) = bare(&h, "remote.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    assert_eq!(allow(&h, None), "ok");
    assert!(!devtabd::state::lock(&h.sup.config).push_allowed.is_empty());
    let untrusted = h.admin_no_tty(
        AdminRequest::Untrust {
            location: "Work".into(),
        },
        None,
    );
    assert_eq!(h.admin_code(&untrusted), "ok");
    assert_eq!(h.class_of(PROJECT).0, "view");
    assert!(devtabd::state::lock(&h.sup.config).push_allowed.is_empty());
}

#[test]
fn a_push_that_is_not_a_fast_forward_is_rejected_and_nothing_goes() {
    let h = mine("push-nonff");
    let (remote, url) = bare(&h, "remote.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    assert_eq!(allow(&h, None), "ok");
    assert_eq!(code(&push(&h).0), "ok");
    // Someone else pushes first.
    git_ok(h.dir.path(), &["clone", "-q", "-b", "main", &url, "other"]);
    let other = h.dir.path().join("other");
    std::fs::write(other.join("theirs.txt"), "theirs\n").unwrap();
    git_ok(&other, &["add", "theirs.txt"]);
    git_ok(&other, &["commit", "-q", "-m", "Theirs"]);
    git_ok(&other, &["push", "-q", "origin", "main"]);
    let theirs = rev(&remote, "refs/heads/main").unwrap();
    std::fs::write(h.root.join("mine.txt"), "mine\n").unwrap();
    git_ok(&h.root, &["add", "mine.txt"]);
    git_ok(&h.root, &["commit", "-q", "-m", "Mine"]);
    h.clock.advance(10_000);
    let e = error(push(&h).0);
    assert_eq!(e.code.as_str(), "push-rejected");
    assert_eq!(
        e.data.unwrap(),
        json!({"remote": "origin", "branch": "main"})
    );
    assert_eq!(
        rev(&remote, "refs/heads/main").as_deref(),
        Some(theirs.as_str())
    );
    // A hook of the server: push-remote-rejected with its output.
    let receive = remote.join("hooks/pre-receive");
    std::fs::write(
        &receive,
        "#!/bin/sh\necho 'the server says no' >&2\nexit 1\n",
    )
    .unwrap();
    common::set_mode(&receive, 0o755);
    git_ok(&h.root, &["checkout", "-q", "-b", "feature"]);
    h.clock.advance(10_000);
    let e = error(push(&h).0);
    assert_eq!(e.code.as_str(), "push-remote-rejected");
    assert!(
        e.data.unwrap()["output"]
            .as_str()
            .unwrap()
            .contains("the server says no")
    );
    assert!(push_lines(&h).iter().any(|l| l.contains("push-rejected")));
}

#[test]
fn a_failing_pre_push_hook_stops_the_push_and_credentials_in_its_output_are_redacted() {
    let h = mine("push-hook");
    let (remote, url) = bare(&h, "remote.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    assert_eq!(allow(&h, None), "ok");
    hook(
        &h.root,
        "pre-push",
        "echo \"pre-push for $1 at https://user:hook-token@example.invalid/r.git\" >&2\nexit 3",
    );
    let (frame, stream) = push(&h);
    let e = error(frame);
    assert_eq!(e.code.as_str(), "hook-failed");
    let data = e.data.unwrap();
    assert_eq!(data["hook"], "pre-push");
    let output = data["output"].as_str().unwrap();
    assert!(
        output.contains("pre-push for origin at https://***@example.invalid/r.git"),
        "{output}"
    );
    assert!(
        !output.contains("hook-token") && !stream.contains("hook-token"),
        "{output}\n{stream}"
    );
    assert!(stream.contains("https://***@example.invalid"), "{stream}");
    assert!(rev(&remote, "refs/heads/main").is_none());
    // A hook that passes and prints a credential: the push goes, the stream and the journal hold no token.
    hook(
        &h.root,
        "pre-push",
        "echo 'checked https://u:pass-token@example.invalid/r.git'",
    );
    h.clock.advance(10_000);
    let (frame, stream) = push(&h);
    assert_eq!(code(&frame), "ok");
    assert!(
        !stream.contains("pass-token") && stream.contains("https://***@"),
        "{stream}"
    );
    for l in push_lines(&h) {
        assert!(
            !l.contains("token") && !l.contains("example.invalid"),
            "{l}"
        );
    }
    // The hook gets no question either: its stdin is git's list of refs, not a terminal.
    assert!(rev(&remote, "refs/heads/main").is_some());
}

#[test]
fn the_home_folder_is_written_as_a_tilde_in_the_stream_and_in_an_error_s_output() {
    let h = mine("push-home");
    // A remote in the home folder, named by its canonical path (the temporary folder's spelling differs).
    let home = h.sup.layout.home.clone();
    let spellings = [
        home.display().to_string(),
        home.canonical().unwrap().display().to_string(),
    ];
    git_ok(&home, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
    let url = format!(
        "file://{}",
        common::slashed(&home.canonical().unwrap().join("remote.git"))
    );
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    assert_eq!(allow(&h, None), "ok");
    // A hook that prints the project's folder and the address, as linters and hooks do.
    hook(
        &h.root,
        "pre-push",
        &format!("echo \"checked $2 from {}/work/app\"", spellings[1]),
    );
    let (frame, stream) = push(&h);
    assert_eq!(code(&frame), "ok", "{stream}");
    assert!(
        stream.contains("checked file://~/remote.git from ~/work/app"),
        "{stream}"
    );
    assert!(
        spellings.iter().all(|s| !stream.contains(s.as_str())),
        "{stream}"
    );

    // A remote that is not there: git's words name its path; the error's output says `~`.
    h.clock.advance(10_000);
    let gone = format!(
        "file://{}",
        common::slashed(&home.canonical().unwrap().join("gone.git"))
    );
    git_ok(&h.root, &["remote", "set-url", "origin", &gone]);
    assert_eq!(allow(&h, None), "ok");
    hook(&h.root, "pre-push", "exit 0");
    std::fs::write(h.root.join("next.txt"), "next\n").unwrap();
    git_ok(&h.root, &["add", "next.txt"]);
    git_ok(&h.root, &["commit", "-q", "-m", "Next"]);
    let (frame, stream) = push(&h);
    let e = error(frame);
    let output = e.data.as_ref().unwrap()["output"].as_str().unwrap();
    assert!(
        output.contains("~/gone.git"),
        "{}: {output}",
        e.code.as_str()
    );
    let all = format!("{} {output} {stream}", e.message);
    assert!(spellings.iter().all(|s| !all.contains(s.as_str())), "{all}");
}

#[test]
fn a_push_that_wants_to_ask_is_push_needs_input_and_nothing_can_ask() {
    let h = mine("push-asks");
    let seen = h.dir.path().join("seen");
    std::fs::create_dir_all(&seen).unwrap();
    // A stand-in ssh: records what it got, then fails as ssh does when a host key would need a person.
    let ssh = h.dir.path().join("fake-ssh");
    std::fs::write(
        &ssh,
        format!(
            "#!/bin/sh\nenv > '{s}/env'\nif [ -t 0 ]; then echo tty; else echo none; fi > '{s}/stdin'\n\
             if ( : < /dev/tty ) 2>/dev/null; then echo yes; else echo no; fi > '{s}/devtty'\n\
             echo \"ssh $*\" >&2\n\
             echo 'The authenticity of host example.invalid cannot be established.' >&2\n\
             echo 'Host key verification failed.' >&2\nexit 255\n",
            s = seen.display()
        ),
    )
    .unwrap();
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
    let o = h.result("git.outgoing", json!({"project": PROJECT}));
    assert_eq!(o["host"], "example.invalid");
    assert_eq!(allow(&h, None), "ok");
    let (frame, stream) = call(&h, "git.push", expect_of(&o));
    let e = error(frame);
    assert_eq!(e.code.as_str(), "push-needs-input");
    let data = e.data.unwrap();
    let command = data["command"].as_str().unwrap();
    assert_eq!(
        command,
        h.git_command(&h.root, "push --set-upstream origin main"),
        "{command}"
    );
    let output = data["output"].as_str().unwrap();
    assert!(output.contains("Host key verification failed"), "{output}");
    for text in [output, stream.as_str(), e.message.as_str()] {
        assert!(!text.contains("ssh-token"), "{text}");
    }
    let env = std::fs::read_to_string(seen.join("env")).unwrap();
    assert!(env.lines().any(|l| l == "GIT_TERMINAL_PROMPT=0"), "{env}");
    assert!(
        env.lines().any(|l| l == "SSH_ASKPASS_REQUIRE=never"),
        "{env}"
    );
    for name in ["GIT_ASKPASS=", "SSH_ASKPASS=", "SSH_AUTH_SOCK="] {
        assert!(!env.lines().any(|l| l.starts_with(name)), "{name} in {env}");
    }
    assert_eq!(
        std::fs::read_to_string(seen.join("stdin")).unwrap().trim(),
        "none"
    );
    assert_eq!(
        std::fs::read_to_string(seen.join("devtty")).unwrap().trim(),
        "no",
        "no controlling terminal to ask on"
    );
    for l in push_lines(&h) {
        assert!(
            !l.contains("ssh-token") && !l.contains("example.invalid"),
            "{l}"
        );
    }
}

#[test]
fn which_remote_a_branch_without_upstream_goes_to() {
    let h = mine("push-remotes");
    let (_, first_url) = bare(&h, "a.git");
    let (second_path, second_url) = bare(&h, "b.git");
    git_ok(&h.root, &["remote", "add", "first", &first_url]);
    git_ok(&h.root, &["remote", "add", "second", &second_url]);
    // Two remotes, none called origin, nothing chooses: ambiguous, with the names and a command.
    let e = h.error("git.outgoing", json!({"project": PROJECT}));
    assert_eq!(e.code.as_str(), "push-remote-ambiguous");
    let data = e.data.unwrap();
    assert_eq!(data["remotes"], json!(["first", "second"]));
    assert_eq!(
        data["command"],
        h.git_command(&h.root, "push --set-upstream REMOTE main"),
        "{data}"
    );
    let e = error(call(
        &h,
        "git.push",
        json!({"project": PROJECT, "expect": {"headSha": rev(&h.root, "HEAD"), "remote": "first", "branch": "main"}}),
    ).0);
    assert_eq!(e.code.as_str(), "push-remote-ambiguous");
    // remote.pushDefault chooses; branch.<name>.pushRemote comes first.
    git_ok(&h.root, &["config", "remote.pushDefault", "first"]);
    assert_eq!(
        h.result("git.outgoing", json!({"project": PROJECT}))["remote"],
        "first"
    );
    git_ok(&h.root, &["config", "branch.main.pushRemote", "second"]);
    assert_eq!(
        h.result("git.outgoing", json!({"project": PROJECT}))["remote"],
        "second"
    );
    assert_eq!(allow(&h, None), "ok");
    assert_eq!(code(&push(&h).0), "ok");
    assert!(rev(&second_path, "refs/heads/main").is_some());
    // Now the upstream decides (second/main), whatever pushRemote says.
    git_ok(&h.root, &["config", "branch.main.pushRemote", "first"]);
    let o = h.result("git.outgoing", json!({"project": PROJECT}));
    assert_eq!(o["remote"], "second");
    assert_eq!(o["upstream"], "second/main");
    // An origin among several is chosen when nothing else says.
    let h2 = mine("push-origin");
    let (_, origin_url) = bare(&h2, "c.git");
    let (_, backup_url) = bare(&h2, "d.git");
    git_ok(&h2.root, &["remote", "add", "origin", &origin_url]);
    git_ok(&h2.root, &["remote", "add", "backup", &backup_url]);
    assert_eq!(
        h2.result("git.outgoing", json!({"project": PROJECT}))["remote"],
        "origin"
    );
    // No remote at all.
    let h3 = mine("push-none");
    let e = h3.error("git.outgoing", json!({"project": PROJECT}));
    assert_eq!(e.code.as_str(), "push-remote-ambiguous");
    assert_eq!(e.data.unwrap()["remotes"], json!([]));
    // An upstream that is a local branch is not a remote.
    git_ok(&h3.root, &["config", "branch.main.remote", "."]);
    git_ok(
        &h3.root,
        &["config", "branch.main.merge", "refs/heads/main"],
    );
    assert_eq!(
        h3.code("git.outgoing", json!({"project": PROJECT})),
        "push-remote-ambiguous"
    );
}

#[test]
fn a_detached_head_and_a_stale_page_push_nothing() {
    let h = mine("push-detached");
    let (remote, url) = bare(&h, "remote.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    assert_eq!(allow(&h, None), "ok");
    let o = h.result("git.outgoing", json!({"project": PROJECT}));
    // HEAD moved since the page read it.
    std::fs::write(h.root.join("later.txt"), "later\n").unwrap();
    git_ok(&h.root, &["add", "later.txt"]);
    git_ok(&h.root, &["commit", "-q", "-m", "Later"]);
    let e = error(call(&h, "git.push", expect_of(&o)).0);
    assert_eq!(e.code.as_str(), "stale-selection");
    // Another remote or branch than the page saw.
    let o = h.result("git.outgoing", json!({"project": PROJECT}));
    let mut p = expect_of(&o);
    p["expect"]["remote"] = json!("elsewhere");
    assert_eq!(code(&call(&h, "git.push", p).0), "stale-selection");
    let mut p = expect_of(&o);
    p["expect"]["branch"] = json!("other");
    assert_eq!(code(&call(&h, "git.push", p).0), "stale-selection");
    assert!(rev(&remote, "refs/heads/main").is_none());
    // Bad parameters: the page cannot add a refspec, force or an address.
    for bad in [
        json!({"project": PROJECT, "expect": {"headSha": "HEAD", "remote": "origin", "branch": "main"}}),
        json!({"project": PROJECT, "expect": {"headSha": o["headSha"], "remote": "origin", "branch": "main"}, "force": true}),
        json!({"project": PROJECT, "expect": {"headSha": o["headSha"], "remote": "origin", "branch": "main", "url": "file:///x"}}),
        json!({"project": PROJECT, "expect": {"headSha": o["headSha"], "remote": "", "branch": "main"}}),
    ] {
        assert_eq!(
            code(&call(&h, "git.push", bad.clone()).0),
            "invalid-params",
            "{bad}"
        );
    }
    // Detached.
    git_ok(&h.root, &["checkout", "-q", "--detach"]);
    assert_eq!(
        h.code("git.outgoing", json!({"project": PROJECT})),
        "push-detached"
    );
    let e = error(call(
        &h,
        "git.push",
        json!({"project": PROJECT, "expect": {"headSha": rev(&h.root, "HEAD"), "remote": "origin", "branch": "main"}}),
    ).0);
    assert_eq!(e.code.as_str(), "push-detached");
    assert!(rev(&remote, "refs/heads/main").is_none());
}

#[test]
fn the_outgoing_list_is_bounded_and_counts_from_the_last_fetch() {
    let h = mine("push-outgoing");
    let (_, url) = bare(&h, "remote.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    assert_eq!(allow(&h, None), "ok");
    assert_eq!(code(&push(&h).0), "ok");
    for i in 0..102 {
        git_ok(
            &h.root,
            &["commit", "-q", "--allow-empty", "-m", &format!("Empty {i}")],
        );
    }
    let o = h.result("git.outgoing", json!({"project": PROJECT}));
    assert_eq!(o["commits"].as_array().unwrap().len(), 100);
    assert_eq!(o["more"], true);
    assert_eq!(o["commits"][0]["summary"], "Empty 101");
    assert_eq!(o["commits"][0]["author"], "Fixture");
    assert!(o["commits"][0]["timeMs"].as_u64().unwrap() > 1_000_000_000_000);
    h.clock.advance(10_000);
    let r = result(push(&h).0);
    assert_eq!(r["pushed"], 102);
    // Behind, as of the person's last fetch.
    git_ok(h.dir.path(), &["clone", "-q", "-b", "main", &url, "other"]);
    let other = h.dir.path().join("other");
    git_ok(&other, &["commit", "-q", "--allow-empty", "-m", "Theirs"]);
    git_ok(&other, &["push", "-q", "origin", "main"]);
    assert_eq!(
        h.result("git.outgoing", json!({"project": PROJECT}))["behindAtLastFetch"],
        0
    );
    git_ok(&h.root, &["fetch", "-q", "origin"]);
    assert_eq!(
        h.result("git.outgoing", json!({"project": PROJECT}))["behindAtLastFetch"],
        1
    );
}

#[test]
fn cancel_and_the_time_limit_stop_a_push_with_everything_it_started() {
    let h = Harness::mine_with("push-cancel", |c| c.limits.push_timeout_ms = 1500);
    h.git_isolated(true);
    let _ = std::fs::remove_file(h.root.join(".git/hooks/pre-commit"));
    let (remote, url) = bare(&h, "remote.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    assert_eq!(allow(&h, None), "ok");
    let pids = h.dir.path().join("pids");
    std::fs::create_dir_all(&pids).unwrap();
    hook(
        &h.root,
        "pre-push",
        &format!(
            "sleep 600 &\necho $! > '{p}/sleep'\nwait",
            p = pids.display()
        ),
    );
    // The time limit, on the supervisor's clock: it runs out when the test moves the time on, once the hook runs.
    let o = h.result("git.outgoing", json!({"project": PROJECT}));
    h.send(json!({"type": "call", "id": 7100, "method": "git.push", "params": expect_of(&o)}));
    common::wait_until("the hook did not start", || pids.join("sleep").exists());
    h.clock.advance(1500);
    let e = loop {
        match h.recv() {
            ServerFrame::Error {
                id: Some(7100),
                error,
            } => break error,
            ServerFrame::Result { id: 7100, .. } => panic!("pushed"),
            _ => {}
        }
    };
    assert_eq!(e.code.as_str(), "push-timeout");
    assert_eq!(e.data.unwrap()["afterMs"], 1500);
    let pid = std::fs::read_to_string(pids.join("sleep")).unwrap();
    assert!(!alive(&pid), "the hook's child was stopped");
    std::fs::remove_file(pids.join("sleep")).unwrap();
    // Cancel.
    h.clock.advance(10_000);
    let o = h.result("git.outgoing", json!({"project": PROJECT}));
    h.send(json!({"type": "call", "id": 7101, "method": "git.push", "params": expect_of(&o)}));
    common::wait_until("the hook did not start", || pids.join("sleep").exists());
    h.send(json!({"type": "cancel", "id": 7101}));
    let error = loop {
        match h.recv() {
            ServerFrame::Error {
                id: Some(7101),
                error,
            } => break error,
            ServerFrame::Result { id: 7101, .. } => panic!("pushed"),
            _ => {}
        }
    };
    assert_eq!(error.code.as_str(), "cancelled");
    assert!(!alive(
        &std::fs::read_to_string(pids.join("sleep")).unwrap()
    ));
    assert!(rev(&remote, "refs/heads/main").is_none());
}

#[test]
fn cancel_closes_the_window_of_a_first_push() {
    let h = mine("push-cancel-window");
    let (remote, url) = bare(&h, "remote.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    let confirmer = Arc::new(ScriptedConfirmer::new([
        devtabd::confirm::scripted::Step::Wait,
    ]));
    h.script(confirmer.clone());
    let o = h.result("git.outgoing", json!({"project": PROJECT}));
    h.send(json!({"type": "call", "id": 7201, "method": "git.push", "params": expect_of(&o)}));
    assert!(confirmer.wait_until_waiting(common::PATIENCE));
    h.send(json!({"type": "cancel", "id": 7201}));
    let error = loop {
        match h.recv() {
            ServerFrame::Error {
                id: Some(7201),
                error,
            } => break error,
            ServerFrame::Result { id: 7201, .. } => panic!("pushed"),
            _ => {}
        }
    };
    assert_eq!(error.code.as_str(), "cancelled");
    assert!(rev(&remote, "refs/heads/main").is_none());
    assert!(devtabd::state::lock(&h.sup.config).push_allowed.is_empty());
}

fn alive(pid: &str) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
fn git_outgoing_runs_nothing_a_repository_s_configuration_names() {
    // S12, P14: what would go is read with the guarded git; only the push itself runs the person's configuration.
    let h = mine("push-hostile");
    let (_, url) = bare(&h, "remote.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    let marks = h.dir.path().join("marks");
    std::fs::create_dir_all(&marks).unwrap();
    let program = |name: &str| {
        let p = h.dir.path().join(format!("prog-{name}"));
        std::fs::write(
            &p,
            format!("#!/bin/sh\ntouch '{}/{name}'\ncat\n", marks.display()),
        )
        .unwrap();
        common::set_mode(&p, 0o755);
        p.to_string_lossy().into_owned()
    };
    for (key, name) in [
        ("core.fsmonitor", "fsmonitor"),
        ("diff.external", "external-diff"),
        ("gpg.program", "gpg"),
        ("gpg.ssh.program", "gpg-ssh"),
        ("core.sshCommand", "ssh"),
        ("credential.helper", "credential"),
    ] {
        git_ok(&h.root, &["config", key, &program(name)]);
    }
    git_ok(&h.root, &["config", "log.showSignature", "true"]);
    hook(
        &h.root,
        "pre-push",
        &format!("touch '{}/pre-push'", marks.display()),
    );
    let o = h.result("git.outgoing", json!({"project": PROJECT}));
    assert_eq!(o["commits"].as_array().unwrap().len(), 2);
    let ran: Vec<String> = std::fs::read_dir(&marks)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(ran.is_empty(), "ran: {ran:?}");
    // The push itself runs the person's pre-push hook, as a terminal would.
    assert_eq!(allow(&h, None), "ok");
    assert_eq!(code(&push(&h).0), "ok");
    assert!(marks.join("pre-push").exists());
}

/// The marks of the companion's pushes: (name, sha, branch, from, remote, commits), oldest first.
type PushMark = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<u32>,
);

fn push_marks(h: &Harness) -> Vec<PushMark> {
    h.sup
        .snapshots
        .marks(PROJECT)
        .into_iter()
        .filter(|m| m.kind == "system" && m.operation.as_deref() == Some("push"))
        .map(|m| (m.name, m.sha, m.branch, m.from, m.remote, m.commits))
        .collect()
}

#[test]
fn a_push_leaves_a_mark_with_its_count() {
    let h = mine("push-mark");
    let (remote, url) = bare(&h, "remote.git");
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    assert_eq!(allow(&h, None), "ok");
    // The first push: the fixture's two commits.
    let first = result(push(&h).0);
    let head = rev(&h.root, "HEAD");
    assert_eq!(first["pushed"], 2);
    let main = || Some("main".to_owned());
    let origin = || Some("origin".to_owned());
    assert_eq!(
        push_marks(&h),
        [(
            "Push of 2 commits to origin/main".to_owned(),
            head.clone(),
            main(),
            main(),
            origin(),
            Some(2)
        )]
    );
    // One more commit: "Push of 1 commit".
    std::fs::write(h.root.join("mine.txt"), "mine\n").unwrap();
    git_ok(&h.root, &["add", "mine.txt"]);
    git_ok(&h.root, &["commit", "-q", "-m", "Mine"]);
    h.clock.advance(10_000);
    assert_eq!(code(&push(&h).0), "ok");
    let marks = push_marks(&h);
    assert_eq!(marks.len(), 2);
    assert_eq!(marks[1].0, "Push of 1 commit to origin/main");
    assert_eq!(marks[1].1, rev(&h.root, "HEAD"));
    // Rejected (someone else pushed first): no mark.
    git_ok(h.dir.path(), &["clone", "-q", "-b", "main", &url, "other"]);
    let other = h.dir.path().join("other");
    std::fs::write(other.join("theirs.txt"), "theirs\n").unwrap();
    git_ok(&other, &["add", "theirs.txt"]);
    git_ok(&other, &["commit", "-q", "-m", "Theirs"]);
    git_ok(&other, &["push", "-q", "origin", "main"]);
    std::fs::write(h.root.join("again.txt"), "again\n").unwrap();
    git_ok(&h.root, &["add", "again.txt"]);
    git_ok(&h.root, &["commit", "-q", "-m", "Again"]);
    h.clock.advance(10_000);
    assert_eq!(code(&push(&h).0), "push-rejected");
    assert_eq!(push_marks(&h).len(), 2);
    assert!(rev(&remote, "refs/heads/main").is_some());
    // The journal names no remote's branch for the marks: only the push lines' own fields.
    assert!(h.journal().iter().all(|l| !l.contains("Push of")));
}
