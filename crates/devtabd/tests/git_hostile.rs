//! F13 (gate З6): a read-only ("view") project whose repository configuration names programs — fsmonitor, clean,
//! smudge and process filters, an external diff, text conversion, hooks (a hooks folder and hooks defined in the
//! config), and a signature verifier with `log.showSignature` on a commit with a forged signature — is read through
//! every method that sends an allowed `vcs_*` command to the pinned server (§4.10), and none of those programs runs.
//! Plain git on the same repository runs them (checked first, so that the test proves something). The server runs in
//! a process of its own (`common::test_server`); git here never reads the machine's configuration.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // test code

mod common;

use common::{TempDir, git_ok, plain_git};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::methods::{ProjectClass, ProjectRunState, ServerRunState, Via};
use devtab_server_client::setup::ServerEnv;
use devtabd::api::conn::Conn;
use devtabd::api::handle_frame;
use devtabd::clock::{Clock, SystemClock};
use devtabd::config::{Config, ProjectEntry};
use devtabd::server::{ServerApi, ServerManager};
use devtabd::state::Supervisor;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PROJECT: &str = "p_abcdefgh23";

fn marks_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// Makes the fixture's configuration hostile; the programs touch a file named after themselves in `marks`.
fn hostile(dir: &Path, root: &Path, marks: &Path) {
    std::fs::create_dir_all(marks).unwrap();
    // A commit-graph, which the count of ahead / behind reads too (HEAD, made below, is outside it).
    git_ok(root, &["commit-graph", "write", "--reachable"]);
    let program = |name: &str| {
        let p = dir.join(format!("prog-{name}"));
        std::fs::write(
            &p,
            format!("#!/bin/sh\ntouch '{}/{name}'\ncat\n", marks.display()),
        )
        .unwrap();
        common::set_mode(&p, 0o755);
        // git runs these through its shell, which reads `\` as an escape: `/` on Windows.
        common::slashed(&p)
    };
    for (key, name) in [
        ("core.fsmonitor", "fsmonitor"),
        ("filter.x.clean", "clean"),
        ("filter.x.smudge", "smudge"),
        ("filter.x.process", "process"),
        ("diff.external", "external-diff"),
        ("diff.x.textconv", "textconv"),
        ("gpg.program", "gpg"),
        ("gpg.ssh.program", "gpg-ssh"),
        ("hook.cfg.command", "config-hook"),
    ] {
        git_ok(root, &["config", key, &program(name)]);
    }
    git_ok(root, &["config", "hook.cfg.event", "post-index-change"]);
    git_ok(root, &["config", "log.showSignature", "true"]);
    let hooks = dir.join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    for name in [
        "post-index-change",
        "reference-transaction",
        "post-checkout",
        "pre-commit",
        "fsmonitor-watchman",
    ] {
        let h = hooks.join(name);
        std::fs::write(
            &h,
            format!("#!/bin/sh\ntouch '{}/hook-{name}'\n", marks.display()),
        )
        .unwrap();
        common::set_mode(&h, 0o755);
    }
    git_ok(
        root,
        &["config", "core.hooksPath", &common::slashed(&hooks)],
    );
    std::fs::write(root.join(".git/info/attributes"), "* filter=x diff=x\n").unwrap();
    // HEAD: a commit with a forged signature (its tree is the old HEAD's).
    let tree = git_ok(root, &["rev-parse", "HEAD^{tree}"]);
    let parent = git_ok(root, &["rev-parse", "HEAD"]);
    let forged = format!(
        "tree {}\nparent {}\nauthor A <a@example.invalid> 1767225600 +0000\ncommitter A <a@example.invalid> \
         1767225600 +0000\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n forged\n -----END PGP SIGNATURE-----\n\nForged\n",
        tree.trim(),
        parent.trim()
    );
    let file = dir.join("forged");
    std::fs::write(&file, forged).unwrap();
    let sha = git_ok(
        root,
        &["hash-object", "-t", "commit", "-w", file.to_str().unwrap()],
    );
    git_ok(root, &["update-ref", "refs/heads/main", sha.trim()]);
    // An upstream one commit behind (the forged one), on a remote that is never reached: `project.state` reads it
    // from the repository's files, also with this configuration.
    git_ok(
        root,
        &["remote", "add", "origin", "file:///nonexistent/remote.git"],
    );
    git_ok(root, &["config", "branch.main.remote", "origin"]);
    git_ok(root, &["config", "branch.main.merge", "refs/heads/main"]);
    git_ok(
        root,
        &["update-ref", "refs/remotes/origin/main", parent.trim()],
    );
}

#[test]
fn a_view_project_s_reads_run_nothing_its_repository_configuration_names() {
    let binary = common::test_server();
    let dir = TempDir::new("hostile");
    let root = common::fixture(&dir.path().join("fx"));
    let marks = dir.path().join("marks");
    hostile(dir.path(), &root, &marks);
    // Plain git runs them: the configuration is hostile indeed.
    let _ = plain_git(&root, &["status"]);
    let _ = plain_git(&root, &["log", "-1"]);
    let seen = marks_in(&marks);
    for m in ["fsmonitor", "gpg"] {
        assert!(
            seen.contains(&m.to_owned()),
            "plain git did not run {m}: {seen:?}"
        );
    }
    for e in std::fs::read_dir(&marks).unwrap().flatten() {
        std::fs::remove_file(e.path()).unwrap();
    }

    let layout = Layout::for_home(dir.path());
    devtabd::dirs::prepare(&layout).unwrap();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let server_log = layout.logs().join("server.log");
    let env = ServerEnv {
        home: dir.path().to_path_buf(),
        tmpdir: std::env::temp_dir(),
        server_home: layout.server_home(),
        git: None,
    };
    let manager = ServerManager::new(
        common::stdio_server(&binary, env, server_log),
        Arc::new(|_, _| {}),
    );
    let mut config = Config::default();
    config.limits.disk_floor_bytes = 0;
    config.projects.push(ProjectEntry {
        id: PROJECT.into(),
        root: root.clone(),
        class: ProjectClass::View,
        via: Via::Terminal,
        added_ms: 0,
        env: devtabd::config::ProjectEnv::default(),
    });
    let server: Arc<dyn ServerApi> = manager.clone();
    let sup = Supervisor::new(layout, config, server, clock, None);
    let weak = Arc::downgrade(&sup);
    manager.set_on_ready(Box::new(move || {
        if let Some(s) = weak.upgrade() {
            s.open_all();
        }
    }));
    manager.start();
    let deadline = Instant::now() + common::PATIENCE;
    while sup.server.status().state != ServerRunState::Running
        || sup.project_state(PROJECT) != ProjectRunState::Open
    {
        assert!(Instant::now() < deadline, "the server did not start");
        std::thread::sleep(Duration::from_millis(100));
    }
    let (tx, out) = mpsc::sync_channel(4096);
    let conn = Arc::new(Conn::new(1, tx, 900 * 1024));
    handle_frame(
        &sup,
        &conn,
        json!({"type": "hello", "extension": "test", "api": [1]})
            .to_string()
            .as_bytes(),
    );
    out.recv_timeout(common::PATIENCE).unwrap();
    let mut next = 1;
    let mut call = |method: &str, params: Value| -> Value {
        let id = next;
        next += 1;
        let request = json!({"type": "call", "id": id, "method": method, "params": params});
        handle_frame(&sup, &conn, request.to_string().as_bytes());
        loop {
            let frame: Value =
                serde_json::from_slice(&out.recv_timeout(common::PATIENCE).expect("an answer"))
                    .unwrap();
            if frame["type"] == "result" || frame["type"] == "error" {
                return frame;
            }
        }
    };
    let p = |path: &str| json!({"project": PROJECT, "path": path});
    let head = git_ok(&root, &["rev-parse", "HEAD"]).trim().to_owned();
    // Every method that sends a vcs_* command (vcs_status, vcs_branch_info, vcs_config_get, vcs_file_at,
    // vcs_line_hunks, vcs_diff_hunks, vcs_log, and those of the git history), on files the filters and text
    // conversion apply to.
    let calls: Vec<(&str, Value)> = vec![
        ("projects.list", json!({})),
        ("project.state", json!({"project": PROJECT})),
        ("git.status", json!({"project": PROJECT})),
        ("git.identity", json!({"project": PROJECT})),
        (
            "diff.sides",
            json!({"project": PROJECT, "path": "src/app.txt", "base": "HEAD"}),
        ),
        (
            "diff.sides",
            json!({"project": PROJECT, "path": "src/app.txt", "base": "index"}),
        ),
        (
            "diff.sides",
            json!({"project": PROJECT, "path": "src/app.txt", "base": {"rev": head}}),
        ),
        (
            "diff.sides",
            json!({"project": PROJECT, "path": "gone.txt", "base": "HEAD"}),
        ),
        ("git.hunks", p("src/app.txt")),
        ("git.hunks", p("crlf.txt")),
        ("file.read", p("src/app.txt")),
        ("tree.list", p("")),
        ("history.file", p("docs/readme.md")),
        ("history.file", p("src/app.txt")),
        // The git history (D71): vcs_roots, vcs_log (also from the forged commit, whose signature it would check),
        // vcs_branches, vcs_log_refs, vcs_commit_files, vcs_diff_numstat, vcs_diff_revisions, vcs_diff_with_worktree,
        // vcs_merge_base, vcs_revision_children, vcs_blame, vcs_block_history.
        ("git.refs", json!({"project": PROJECT})),
        ("git.log", json!({"project": PROJECT})),
        (
            "git.log",
            json!({"project": PROJECT, "path": "src/app.txt"}),
        ),
        ("git.show", json!({"project": PROJECT, "sha": head})),
        ("git.changes", json!({"project": PROJECT, "to": head})),
        ("git.changes", json!({"project": PROJECT, "to": "now"})),
        (
            "git.changes",
            json!({"project": PROJECT, "from": "HEAD", "to": "now", "mergeBase": true}),
        ),
        (
            "git.diff",
            json!({"project": PROJECT, "from": "HEAD", "to": "now", "path": "src/app.txt"}),
        ),
        (
            "git.fileAt",
            json!({"project": PROJECT, "rev": head, "path": "src/app.txt"}),
        ),
        ("git.blame", p("src/app.txt")),
        (
            "git.blame",
            json!({"project": PROJECT, "path": "src/app.txt", "rev": head}),
        ),
        (
            "git.blockHistory",
            json!({"project": PROJECT, "path": "src/app.txt", "start": 0, "end": 4}),
        ),
    ];
    let mut commit_point = None;
    for (method, params) in calls {
        let frame = call(method, params.clone());
        assert_eq!(frame["type"], "result", "{method} {params}: {frame}");
        if method == "history.file" && commit_point.is_none() {
            commit_point = frame["result"]["points"]
                .as_array()
                .and_then(|a| a.iter().find(|p| p["source"] == "commit"))
                .and_then(|p| p["point"].as_str().map(str::to_owned));
        }
        let ran = marks_in(&marks);
        assert!(ran.is_empty(), "{method} {params} ran {ran:?}");
    }
    // The upstream, read by the supervisor from the files (the server in its restricted mode sees none).
    let state = call("project.state", json!({"project": PROJECT}));
    assert_eq!(state["result"]["upstream"], "origin/main", "{state}");
    assert_eq!(state["result"]["ahead"], 1, "{state}");
    assert_eq!(state["result"]["behind"], 0, "{state}");
    assert_eq!(marks_in(&marks), Vec::<String>::new());
    // The text of a file at a commit (vcs_file_at with a commit id).
    if let Some(point) = commit_point {
        let frame = call(
            "history.content",
            json!({"project": PROJECT, "point": point}),
        );
        assert_eq!(frame["type"], "result", "{frame}");
    }
    // The git writes are not even reached in a view project.
    let frame = call(
        "git.undoCommit",
        json!({"project": PROJECT, "headSha": head}),
    );
    assert_eq!(frame["error"]["code"], "not-mine");
    assert_eq!(marks_in(&marks), Vec::<String>::new());
    sup.server.stop();
}
