//! Branches (D73): `git.checkout` (a local branch; a remote's branch through a local branch that tracks it),
//! `git.createBranch`, `git.renameBranch`, `git.deleteBranch` — with the companion's guarded git: the "before"
//! copies of a switch, each refusal with nothing changed, no hook, the events and the journal; and what `git.refs`
//! adds for the menu of branches (upstreams, how far each branch is from it, the recent branches).
//!
//! The fixture's working tree has changes on disk (`src/app.txt` changed, `gone.txt` deleted, `src/new.txt` new,
//! `build/out.txt` ignored): a switch that does not touch them carries them along. Commits on other branches are
//! made with git's plumbing in an index of their own, so the working tree is never touched by the test's git.
//! Remotes are only bare repositories in the test's folder (`file://`). git here never reads the machine's
//! configuration (`Harness::git_isolated`, `common::plain_git`).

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

use common::{Harness, PROJECT, git_ok, plain_git, plain_git_command};
use devtab_companion_api::envelope::ServerFrame;
use serde_json::{Value, json};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(90_000);

fn mine(label: &str) -> Harness {
    let h = Harness::mine(label);
    h.git_isolated(true);
    let _ = std::fs::remove_file(h.root.join(".git/hooks/pre-commit"));
    h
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

/// The next event `name`; its data.
fn event(h: &Harness, name: &str) -> Value {
    loop {
        if let ServerFrame::Event { name: n, data, .. } = h.recv()
            && n == name
        {
            return data;
        }
    }
}

fn result(frame: ServerFrame) -> Value {
    match frame {
        ServerFrame::Result { result, .. } => result,
        other => panic!("expected a result, got {other:?}"),
    }
}

/// `code:reason` of a refusal, and its data.
fn reason(frame: ServerFrame) -> (String, Value) {
    let ServerFrame::Error { error, .. } = frame else {
        panic!("expected an error, got {frame:?}");
    };
    let data = error.data.unwrap_or_default();
    (
        format!(
            "{}:{}",
            error.code.as_str(),
            data["reason"].as_str().unwrap_or_default()
        ),
        data,
    )
}

fn checkout(h: &Harness, branch: &str) -> ServerFrame {
    call(
        h,
        "git.checkout",
        json!({"project": PROJECT, "branch": branch}),
    )
}

fn create(h: &Harness, name: &str, from: Option<&str>, checkout: bool) -> ServerFrame {
    let mut p = json!({"project": PROJECT, "name": name, "checkout": checkout});
    if let Some(from) = from {
        p["from"] = json!(from);
    }
    call(h, "git.createBranch", p)
}

fn delete(h: &Harness, name: &str, unmerged: bool) -> ServerFrame {
    call(
        h,
        "git.deleteBranch",
        json!({"project": PROJECT, "name": name, "unmerged": unmerged}),
    )
}

fn rename(h: &Harness, from: &str, to: &str) -> ServerFrame {
    call(
        h,
        "git.renameBranch",
        json!({"project": PROJECT, "from": from, "to": to}),
    )
}

/// No copy was taken by a branch call: neither a "Before checkout" nor any point of `git.checkout` or
/// `git.createBranch` (points of the history's own top-up may come and go).
fn no_switch_copies(h: &Harness) -> bool {
    !h.sup.snapshots.points(PROJECT).iter().any(|p| {
        p.label == "Before checkout" || p.method == "git.checkout" || p.method == "git.createBranch"
    })
}

fn rev(dir: &Path, what: &str) -> Option<String> {
    let out = plain_git(dir, &["rev-parse", "--verify", "-q", what]);
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn current(root: &Path) -> String {
    git_ok(root, &["symbolic-ref", "--short", "HEAD"])
        .trim()
        .to_owned()
}

/// A commit on `branch` (made from HEAD when it does not exist) with `files` written (path, text) or removed (text
/// `None`), through an index of its own: the working tree and the real index are not touched. Its id.
fn commit_on(root: &Path, branch: &str, message: &str, files: &[(&str, Option<&str>)]) -> String {
    let full = format!("refs/heads/{branch}");
    let parent = rev(root, &full).unwrap_or_else(|| rev(root, "HEAD").unwrap());
    let index = root.join(".git/test-index");
    let _ = std::fs::remove_file(&index);
    let with_index = |args: &[&str], input: Option<&str>| -> String {
        let mut cmd = plain_git_command(root, args);
        cmd.env("GIT_INDEX_FILE", &index);
        cmd.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        if let Some(input) = input {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.as_bytes())
                .unwrap();
        } else {
            drop(child.stdin.take());
        }
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    with_index(&["read-tree", &parent], None);
    for (path, text) in files {
        match text {
            Some(t) => {
                let blob = with_index(&["hash-object", "-w", "--stdin"], Some(t));
                with_index(
                    &[
                        "update-index",
                        "--add",
                        "--cacheinfo",
                        &format!("100644,{blob},{path}"),
                    ],
                    None,
                );
            }
            None => {
                with_index(&["update-index", "--force-remove", path], None);
            }
        }
    }
    let tree = with_index(&["write-tree"], None);
    let commit = with_index(&["commit-tree", &tree, "-p", &parent, "-m", message], None);
    git_ok(root, &["update-ref", &full, &commit]);
    let _ = std::fs::remove_file(&index);
    commit
}

/// A bare repository in the test's folder, the project pushed to it as `origin` with its upstream set, and a clone
/// of it; the clone's folder.
fn with_origin(h: &Harness) -> PathBuf {
    let path = h.dir.path().join("remote.git");
    git_ok(
        h.dir.path(),
        &["init", "-q", "--bare", "-b", "main", "remote.git"],
    );
    let url = format!("file://{}", common::slashed(&path.canonical().unwrap()));
    git_ok(&h.root, &["remote", "add", "origin", &url]);
    git_ok(&h.root, &["push", "-q", "-u", "origin", "main"]);
    git_ok(h.dir.path(), &["clone", "-q", &url, "other"]);
    h.dir.path().join("other")
}

#[test]
fn a_branch_is_made_switched_to_renamed_deleted_and_made_again() {
    let h = mine("br-life");
    let main = rev(&h.root, "HEAD").unwrap();
    // Made at HEAD, not checked out.
    let made = result(create(&h, "feature/menu", None, false));
    assert_eq!(
        made,
        json!({"branch": "feature/menu", "sha": main, "checkedOut": false, "files": 0, "headSha": main})
    );
    assert_eq!(current(&h.root), "main");
    assert_eq!(rev(&h.root, "refs/heads/feature/menu").unwrap(), main);
    // It tracks nothing, even made from a branch's commit.
    let cfg = plain_git(&h.root, &["config", "--get", "branch.feature/menu.merge"]);
    assert!(!cfg.status.success());
    // A commit of its own that changes a file and adds one; the switch writes them and keeps the person's changes.
    let tip = commit_on(
        &h.root,
        "feature/menu",
        "Menu",
        &[
            ("docs/readme.md", Some("# Readme\n\nOn the branch.\n")),
            ("menu.txt", Some("a menu\n")),
        ],
    );
    let old_readme = std::fs::read_to_string(h.root.join("docs/readme.md")).unwrap();
    h.result("events.subscribe", json!({"project": PROJECT}));
    let switched = result(checkout(&h, "feature/menu"));
    assert_eq!(switched["branch"], "feature/menu");
    assert_eq!(switched["created"], false);
    assert_eq!(switched["upstream"], Value::Null);
    assert_eq!(switched["files"], 2);
    assert_eq!(switched["headSha"], tip.as_str());
    assert_eq!(event(&h, "project.changed"), json!({}));
    assert_eq!(current(&h.root), "feature/menu");
    assert_eq!(
        std::fs::read_to_string(h.root.join("docs/readme.md")).unwrap(),
        "# Readme\n\nOn the branch.\n"
    );
    assert!(h.root.join("menu.txt").exists());
    assert!(
        std::fs::read_to_string(h.root.join("src/app.txt"))
            .unwrap()
            .contains("line 03 changed"),
        "the person's change goes along"
    );
    assert!(h.root.join("src/new.txt").exists());
    assert!(!h.root.join("gone.txt").exists());
    // No copy of what it wrote: each was a committed version (the person's changes it carried along are not touched).
    assert!(no_switch_copies(&h));
    // The branch already checked out: nothing to do.
    let again = result(checkout(&h, "feature/menu"));
    assert_eq!(again["files"], 0);
    // Back to main.
    let back = result(checkout(&h, "main"));
    assert_eq!(back["files"], 2);
    assert!(!h.root.join("menu.txt").exists());
    assert_eq!(
        std::fs::read_to_string(h.root.join("docs/readme.md")).unwrap(),
        old_readme
    );
    // Renamed.
    let renamed = result(rename(&h, "feature/menu", "feature/nav"));
    assert_eq!(
        renamed,
        json!({"branch": "feature/nav", "upstream": null, "current": false})
    );
    assert!(rev(&h.root, "refs/heads/feature/menu").is_none());
    assert_eq!(rev(&h.root, "refs/heads/feature/nav").unwrap(), tip);
    // Not merged into main: refused, then deleted once the person confirmed.
    let (r, data) = reason(delete(&h, "feature/nav", false));
    assert_eq!(r, "branch-unavailable:not-merged");
    assert_eq!(data["commits"], 1);
    assert!(
        data["command"]
            .as_str()
            .unwrap()
            .ends_with("&& git branch -D feature/nav"),
        "{data}"
    );
    assert_eq!(rev(&h.root, "refs/heads/feature/nav").unwrap(), tip);
    let deleted = result(delete(&h, "feature/nav", true));
    assert_eq!(
        deleted,
        json!({"branch": "feature/nav", "sha": tip, "upstream": null, "unmerged": 1})
    );
    assert!(rev(&h.root, "refs/heads/feature/nav").is_none());
    // Made again from the commit the deletion answered ("Restore").
    let restored = result(create(&h, "feature/nav", Some(&tip), false));
    assert_eq!(restored["sha"], tip.as_str());
    // Made and checked out at once, from a short id.
    let made = result(create(&h, "topic", Some(&tip[..10]), true));
    assert_eq!(made["checkedOut"], true);
    assert_eq!(made["files"], 2);
    assert_eq!(made["headSha"], tip.as_str());
    assert_eq!(current(&h.root), "topic");
    // A merged branch goes without a word; the current one never.
    assert_eq!(result(checkout(&h, "main"))["files"], 2);
    let (r, _) = reason(delete(&h, "main", true));
    assert_eq!(r, "branch-unavailable:current");
    git_ok(&h.root, &["branch", "merged", "HEAD~1"]);
    let gone = result(delete(&h, "merged", false));
    assert_eq!(gone["unmerged"], 0);
    // The journal: counts only, never a name.
    let lines: Vec<String> = h
        .journal()
        .into_iter()
        .filter(|l| l.contains("git.") && l.contains("Branch") || l.contains("git.checkout"))
        .collect();
    assert!(lines.len() >= 8, "{lines:?}");
    for line in &lines {
        for name in ["feature", "topic", "readme"] {
            assert!(!line.contains(name), "{line}");
        }
    }
    assert!(lines.iter().any(|l| l.contains("\"unmerged\":1")));
    assert!(lines.iter().any(|l| l.contains("\"checkedOut\":true")));
}

#[test]
fn a_switch_of_a_clean_working_tree_keeps_no_copies() {
    let h = mine("br-clean");
    // Nothing uncommitted (the ignored build output is not a file of either branch).
    git_ok(&h.root, &["stash", "-q", "--include-untracked"]);
    assert_eq!(
        git_ok(&h.root, &["status", "--porcelain", "--untracked-files=all"]),
        ""
    );
    let main = rev(&h.root, "HEAD").unwrap();
    let tip = commit_on(
        &h.root,
        "wide",
        "Changes, adds and deletes",
        &[
            ("docs/readme.md", Some("# Readme\n\nOn the branch.\n")),
            ("src/app.txt", Some("their app\n")),
            ("added/one.txt", Some("one\n")),
            ("added/two.txt", Some("two\n")),
            ("gone.txt", None),
        ],
    );
    let switched = result(checkout(&h, "wide"));
    assert_eq!(switched["files"], 5);
    assert_eq!(switched["headSha"], tip.as_str());
    assert_eq!(
        std::fs::read_to_string(h.root.join("src/app.txt")).unwrap(),
        "their app\n"
    );
    assert!(h.root.join("added/two.txt").exists());
    assert!(!h.root.join("gone.txt").exists());
    assert!(no_switch_copies(&h), "a clean switch took copies");
    // Back, and made and checked out at once: no copies either.
    assert_eq!(result(checkout(&h, "main"))["files"], 5);
    assert!(
        !h.root.join("added").exists(),
        "git removes the emptied folder"
    );
    let made = result(create(&h, "wide2", Some(&tip), true));
    assert_eq!(made["files"], 5);
    assert_eq!(result(checkout(&h, "main"))["headSha"], main.as_str());
    assert!(no_switch_copies(&h), "a clean switch took copies");
}

#[test]
fn a_switch_refuses_what_it_would_overwrite_with_nothing_changed() {
    let h = mine("br-refused");
    let head = rev(&h.root, "HEAD").unwrap();
    commit_on(
        &h.root,
        "edit",
        "Edits",
        &[
            ("src/app.txt", Some("their app\n")),
            ("src/new.txt", Some("theirs\n")),
            ("build/out.txt", Some("theirs\n")),
            ("gone.txt", Some("back\n")),
        ],
    );
    // Changed, new, ignored and deleted on disk: each named; nothing changed.
    let (r, data) = reason(checkout(&h, "edit"));
    assert_eq!(r, "branch-unavailable:local-changes");
    let mut paths: Vec<&str> = data["paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    paths.sort_unstable();
    assert_eq!(
        paths,
        ["build/out.txt", "gone.txt", "src/app.txt", "src/new.txt"]
    );
    assert_eq!(data["outside"], 0);
    assert!(
        data["command"]
            .as_str()
            .unwrap()
            .ends_with("&& git switch edit")
    );
    assert_eq!(current(&h.root), "main");
    assert_eq!(rev(&h.root, "HEAD").unwrap(), head);
    assert_eq!(
        std::fs::read_to_string(h.root.join("build/out.txt")).unwrap(),
        "ignored build output\n"
    );
    assert!(
        !h.sup
            .snapshots
            .points(PROJECT)
            .iter()
            .any(|p| p.label == "Before checkout")
    );
    // The same for a branch made and checked out at once.
    let tip = rev(&h.root, "refs/heads/edit").unwrap();
    let (r, _) = reason(create(&h, "edit2", Some(&tip), true));
    assert_eq!(r, "branch-unavailable:local-changes");
    assert!(rev(&h.root, "refs/heads/edit2").is_none());
    // A secret by its name, a file a filter would smudge: refused before anything is looked at on disk.
    commit_on(&h.root, "key", "Key", &[("keys/id_rsa", Some("theirs\n"))]);
    assert_eq!(reason(checkout(&h, "key")).0, "branch-unavailable:secret");
    commit_on(
        &h.root,
        "lfs",
        "Large files",
        &[
            (
                ".gitattributes",
                Some("*.psd filter=lfs diff=lfs merge=lfs -text\n"),
            ),
            ("art.psd", Some("pointer\n")),
        ],
    );
    assert_eq!(reason(checkout(&h, "lfs")).0, "branch-unavailable:filter");
    assert!(!h.root.join("art.psd").exists());
    // A merge in progress.
    std::fs::write(h.root.join(".git/MERGE_HEAD"), format!("{head}\n")).unwrap();
    for frame in [
        checkout(&h, "key"),
        rename(&h, "key", "key2"),
        delete(&h, "key", true),
    ] {
        assert_eq!(reason(frame).0, "branch-unavailable:operation");
    }
    // Making a branch without checking it out does not touch the merge.
    assert_eq!(
        result(create(&h, "aside", None, false))["sha"],
        head.as_str()
    );
    std::fs::remove_file(h.root.join(".git/MERGE_HEAD")).unwrap();
    // Unknown branches and commits.
    assert_eq!(
        reason(checkout(&h, "nope")).0,
        "branch-unavailable:not-found"
    );
    assert_eq!(
        reason(rename(&h, "nope", "x")).0,
        "branch-unavailable:not-found"
    );
    assert_eq!(
        reason(delete(&h, "nope", true)).0,
        "branch-unavailable:not-found"
    );
    assert_eq!(
        reason(create(&h, "x", Some("0000000"), false)).0,
        "branch-unavailable:not-found"
    );
    // Names taken, folders of names.
    assert_eq!(
        reason(create(&h, "key", None, false)).0,
        "branch-unavailable:exists"
    );
    assert_eq!(
        reason(rename(&h, "lfs", "key")).0,
        "branch-unavailable:exists"
    );
    git_ok(&h.root, &["branch", "group/one"]);
    assert_eq!(
        reason(create(&h, "group", None, false)).0,
        "branch-unavailable:clash"
    );
    assert_eq!(
        reason(create(&h, "key/sub", None, false)).0,
        "branch-unavailable:clash"
    );
    assert_eq!(
        reason(rename(&h, "lfs", "group")).0,
        "branch-unavailable:clash"
    );
    assert_eq!(current(&h.root), "main");
    assert_eq!(rev(&h.root, "HEAD").unwrap(), head);
}

#[test]
fn a_branch_checked_out_in_another_working_tree_stays_there() {
    let h = mine("br-worktree");
    git_ok(&h.root, &["branch", "elsewhere"]);
    let wt = h.dir.path().join("wt");
    git_ok(
        &h.root,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "elsewhere"],
    );
    for frame in [
        checkout(&h, "elsewhere"),
        rename(&h, "elsewhere", "moved"),
        delete(&h, "elsewhere", true),
    ] {
        let (r, _) = reason(frame);
        assert_eq!(r, "branch-unavailable:worktree");
    }
    assert!(rev(&h.root, "refs/heads/elsewhere").is_some());
    assert_eq!(current(&wt), "elsewhere");
    assert_eq!(current(&h.root), "main");
}

#[test]
fn a_remote_branch_is_checked_out_through_a_local_branch_that_tracks_it() {
    let h = mine("br-remote");
    let other = with_origin(&h);
    // A colleague's branch, fetched by the person.
    git_ok(&other, &["switch", "-q", "-c", "topic/x"]);
    std::fs::write(other.join("topic.txt"), "the topic\n").unwrap();
    git_ok(&other, &["add", "topic.txt"]);
    git_ok(&other, &["commit", "-q", "-m", "Topic"]);
    git_ok(&other, &["push", "-q", "origin", "topic/x"]);
    git_ok(&other, &["push", "-q", "origin", "HEAD:taken"]);
    git_ok(&h.root, &["fetch", "-q", "origin"]);
    let remote_tip = rev(&h.root, "refs/remotes/origin/topic/x").unwrap();
    let p = |branch: &str, name: Option<&str>| {
        let mut v = json!({"project": PROJECT, "branch": branch, "remote": true});
        if let Some(n) = name {
            v["name"] = json!(n);
        }
        v
    };
    let made = result(call(&h, "git.checkout", p("origin/topic/x", None)));
    assert_eq!(made["branch"], "topic/x");
    assert_eq!(made["created"], true);
    assert_eq!(made["upstream"], "origin/topic/x");
    assert_eq!(made["ahead"], 0);
    assert_eq!(made["behind"], 0);
    assert_eq!(made["files"], 1);
    assert_eq!(made["headSha"], remote_tip.as_str());
    assert_eq!(current(&h.root), "topic/x");
    assert_eq!(
        git_ok(&h.root, &["config", "--get", "branch.topic/x.remote"]).trim(),
        "origin"
    );
    assert_eq!(
        git_ok(&h.root, &["config", "--get", "branch.topic/x.merge"]).trim(),
        "refs/heads/topic/x"
    );
    assert!(h.root.join("topic.txt").exists());
    // Again, from main: the local branch that tracks it is used as it is (not moved).
    assert_eq!(result(checkout(&h, "main"))["files"], 1);
    let again = result(call(&h, "git.checkout", p("origin/topic/x", None)));
    assert_eq!(again["created"], false);
    assert_eq!(again["branch"], "topic/x");
    // Under another name.
    assert_eq!(result(checkout(&h, "main"))["files"], 1);
    let named = result(call(
        &h,
        "git.checkout",
        p("origin/topic/x", Some("mine/topic")),
    ));
    assert_eq!(named["branch"], "mine/topic");
    assert_eq!(named["created"], true);
    assert_eq!(named["upstream"], "origin/topic/x");
    // A local branch of that name that tracks something else: refused.
    assert_eq!(result(checkout(&h, "main"))["files"], 1);
    git_ok(&h.root, &["branch", "taken"]);
    let (r, data) = reason(call(&h, "git.checkout", p("origin/taken", None)));
    assert_eq!(r, "branch-unavailable:exists");
    assert!(
        data["command"]
            .as_str()
            .unwrap()
            .ends_with("&& git switch --track -c taken origin/taken"),
        "{data}"
    );
    // Unknown remote branch; the main branch is already checked out, tracking origin/main.
    assert_eq!(
        reason(call(&h, "git.checkout", p("origin/nope", None))).0,
        "branch-unavailable:not-found"
    );
    let main = result(call(&h, "git.checkout", p("origin/main", None)));
    assert_eq!(main["files"], 0);
    assert_eq!(main["created"], false);
    // A deleted branch says what it tracked.
    let deleted = result(delete(&h, "mine/topic", true));
    assert_eq!(deleted["upstream"], "origin/topic/x");
    // Making a branch with a remote's branch's name would be ambiguous.
    assert_eq!(
        reason(create(&h, "origin/main", None, false)).0,
        "branch-unavailable:remote-name"
    );
}

#[test]
fn branches_run_no_hook_of_the_project() {
    let h = mine("br-hooks");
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
    // A plain git in a terminal would run them: the hooks are real.
    git_ok(&h.root, &["update-ref", "refs/heads/probe", "HEAD"]);
    assert!(ran.exists(), "the hook does not run even in a terminal");
    std::fs::remove_file(&ran).unwrap();
    commit_on(&h.root, "probe", "Probe", &[("probe.txt", Some("x\n"))]);
    std::fs::remove_file(&ran).ok();
    result(create(&h, "made", None, false));
    assert_eq!(result(checkout(&h, "probe"))["files"], 1);
    result(checkout(&h, "main"));
    result(rename(&h, "made", "renamed"));
    result(delete(&h, "renamed", false));
    result(create(&h, "at-once", None, true));
    assert!(
        !ran.exists(),
        "a hook ran: {}",
        std::fs::read_to_string(&ran).unwrap_or_default()
    );
}

#[test]
fn a_project_inside_a_larger_repository_names_its_own_files_and_counts_the_others() {
    // The fixture's repository is the larger one; the project is its folder `docs`.
    let h = Harness::mine_with("br-nested", |c| {
        c.projects[0].root = c.projects[0].root.join("docs");
    });
    h.git_isolated(true);
    let top = h.root.clone();
    commit_on(
        &top,
        "wide",
        "Wide",
        &[
            ("docs/readme.md", Some("wide readme\n")),
            ("src/app.txt", Some("wide app\n")),
        ],
    );
    let (r, data) = reason(checkout(&h, "wide"));
    assert_eq!(r, "branch-unavailable:local-changes");
    assert_eq!(data["paths"], json!([]));
    assert_eq!(data["outside"], 1);
    // With the change outside put away, the switch goes, with no copies (what it writes is committed).
    git_ok(&top, &["stash", "-q"]);
    let switched = result(checkout(&h, "wide"));
    assert_eq!(switched["files"], 2);
    assert_eq!(
        std::fs::read_to_string(top.join("docs/readme.md")).unwrap(),
        "wide readme\n"
    );
    assert!(no_switch_copies(&h));
}

#[test]
fn the_refs_give_upstreams_counts_times_and_the_recent_branches() {
    let h = mine("br-refs");
    let other = with_origin(&h);
    // The colleague is one commit ahead on main; the person has one of their own on main, and a branch with none.
    std::fs::write(other.join("theirs.txt"), "theirs\n").unwrap();
    git_ok(&other, &["add", "theirs.txt"]);
    git_ok(&other, &["commit", "-q", "-m", "Theirs"]);
    git_ok(&other, &["push", "-q", "origin", "main"]);
    git_ok(&h.root, &["fetch", "-q", "origin"]);
    let mine_commit = commit_on(&h.root, "main", "Mine", &[("mine.txt", Some("mine\n"))]);
    git_ok(&h.root, &["read-tree", "HEAD"]);
    git_ok(&h.root, &["branch", "plain"]);
    // Switches the reflog keeps: to plain, back to main, to plain, to main (so plain is the one came from).
    result(checkout(&h, "plain"));
    result(checkout(&h, "main"));
    result(create(&h, "made", None, true));
    result(checkout(&h, "plain"));
    result(checkout(&h, "main"));
    result(delete(&h, "made", false));
    let root = h.root.clone();
    let listing = git_ok(
        &h.root,
        &[
            "for-each-ref",
            "--format=%(refname:short) %(objectname)",
            "refs/heads",
            "refs/remotes/origin/main",
        ],
    );
    let branches: Vec<Value> = listing
        .lines()
        .map(|l| {
            let (name, sha) = l.split_once(' ').unwrap();
            json!({
                "name": name, "remote": name.starts_with("origin/"), "current": name == "main",
                "upstream": null, "commit": sha, "ahead": 0, "behind": 0, "lastCommitMs": 1_767_312_000_000.0_f64,
            })
        })
        .collect();
    let head = mine_commit.clone();
    h.server.set_answer(move |c| {
        use devtab_server_client::Command;
        Ok(match c {
            Command::VcsRoots => json!([{"root": root, "head": "main", "headCommit": head}]),
            Command::VcsBranchInfo { .. } => {
                json!({"head": "main", "headCommit": head, "upstream": null, "ahead": 0, "behind": 0})
            }
            Command::VcsBranches { .. } => Value::Array(branches.clone()),
            Command::VcsLogRefs { .. } => json!({}),
            other => return common::FakeServer::default_answer(other),
        })
    });
    let refs = h.result("git.refs", json!({"project": PROJECT}));
    let find = |name: &str| {
        refs["branches"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["name"] == name)
            .cloned()
            .unwrap()
    };
    let main = find("main");
    assert_eq!(main["upstream"], "origin/main", "{refs}");
    assert_eq!(main["ahead"], 1);
    assert_eq!(main["behind"], 1);
    assert_eq!(main["timeMs"], 1_767_312_000_000_u64);
    let plain = find("plain");
    assert_eq!(plain["upstream"], Value::Null);
    assert!(plain.get("ahead").is_none_or(Value::is_null), "{plain}");
    let remote = find("origin/main");
    assert!(remote.get("ahead").is_none_or(Value::is_null));
    // Newest first, each once, only branches that exist (made was deleted).
    assert_eq!(refs["recent"], json!(["main", "plain"]));
}

#[test]
fn branches_run_nothing_the_repository_configuration_names() {
    let h = mine("br-hostile");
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
        common::slashed(&p)
    };
    commit_on(&h.root, "other", "Other", &[("other.txt", Some("x\n"))]);
    for (key, name) in [
        ("core.fsmonitor", "fsmonitor"),
        ("filter.x.clean", "clean"),
        ("filter.x.smudge", "smudge"),
        ("filter.x.process", "process"),
        ("gpg.program", "gpg"),
        ("hook.cfg.command", "config-hook"),
    ] {
        git_ok(&h.root, &["config", key, &program(name)]);
    }
    git_ok(&h.root, &["config", "hook.cfg.event", "post-checkout"]);
    let hooks = h.dir.path().join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    for name in [
        "post-checkout",
        "reference-transaction",
        "post-index-change",
    ] {
        let path = hooks.join(name);
        std::fs::write(
            &path,
            format!("#!/bin/sh\ntouch '{}/hook-{name}'\n", marks.display()),
        )
        .unwrap();
        common::set_mode(&path, 0o755);
    }
    git_ok(
        &h.root,
        &["config", "core.hooksPath", &common::slashed(&hooks)],
    );
    // Plain git in a terminal runs them: the configuration is real.
    git_ok(&h.root, &["status", "--short"]);
    git_ok(&h.root, &["update-ref", "refs/heads/probe", "HEAD"]);
    let ran: Vec<String> = std::fs::read_dir(&marks)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(ran.iter().any(|m| m == "fsmonitor"), "{ran:?}");
    assert!(
        ran.iter().any(|m| m == "hook-reference-transaction"),
        "{ran:?}"
    );
    std::fs::remove_dir_all(&marks).unwrap();
    std::fs::create_dir_all(&marks).unwrap();
    result(create(&h, "made", None, false));
    assert_eq!(result(checkout(&h, "other"))["files"], 1);
    result(checkout(&h, "main"));
    result(rename(&h, "made", "renamed"));
    result(delete(&h, "renamed", false));
    result(create(&h, "at-once", None, true));
    let ran: Vec<String> = std::fs::read_dir(&marks)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(ran.is_empty(), "these ran: {ran:?}");
}
