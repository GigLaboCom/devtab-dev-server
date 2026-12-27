//! The policy, one test per refusal (§11.2, gates З2, З5): handshake, methods, parameters, projects, paths (`..`,
//! absolute, control characters, `.git` in every spelling, symlinks out and into `.git`), sizes, rates, history
//! of non-regular files (S6), what the server's answers may carry back, the project root rules; module `classes`
//! for classes and confirmations; module `writes` for the write policy × every write method. Every refused request
//! is also checked not to have reached the server.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::unnecessary_wraps,
    clippy::match_same_arms
)] // test code

mod common;
#[allow(unused_imports)]
use common::Canonical as _;

use common::{FakeServer, Harness, PROJECT, TempDir, fixture};
use devtab_companion_api::envelope::ServerFrame;
use devtab_companion_api::errors::ErrorCode;
use devtabd::api::Flow;
use devtabd::policy::roots::{self, RootRules};
use serde_json::{Value, json};
use std::path::Path;

fn params(path: &str) -> Value {
    json!({"project": PROJECT, "path": path})
}

const PATH_METHODS: &[&str] = &["tree.list", "file.read", "git.hunks", "history.file"];

fn path_call(h: &Harness, method: &str, path: &str) -> String {
    let p = if method == "diff.sides" {
        json!({"project": PROJECT, "path": path, "base": "HEAD"})
    } else {
        params(path)
    };
    h.code(method, p)
}

fn all_path_methods() -> impl Iterator<Item = &'static str> {
    PATH_METHODS
        .iter()
        .copied()
        .chain(std::iter::once("diff.sides"))
}

#[test]
fn the_first_frame_must_be_hello() {
    let h = Harness::new("hello");
    let (tx, rx) = std::sync::mpsc::sync_channel(16);
    let conn = std::sync::Arc::new(devtabd::api::conn::Conn::new(
        9,
        tx,
        900 * 1024,
        Some(false),
    ));
    let flow = devtabd::api::handle_frame(
        &h.sup,
        &conn,
        br#"{"type":"call","id":1,"method":"projects.list"}"#,
    );
    assert_eq!(flow, Flow::Close);
    let frame: ServerFrame = serde_json::from_slice(&rx.recv().unwrap()).unwrap();
    assert!(
        matches!(frame, ServerFrame::Error { id: None, error } if error.code == ErrorCode::InvalidParams)
    );
    assert!(h.server.calls().is_empty());
}

#[test]
fn an_unsupported_api_version_is_refused_with_the_supported_list() {
    let h = Harness::new("version");
    let (tx, rx) = std::sync::mpsc::sync_channel(16);
    let conn = std::sync::Arc::new(devtabd::api::conn::Conn::new(
        9,
        tx,
        900 * 1024,
        Some(false),
    ));
    let flow = devtabd::api::handle_frame(
        &h.sup,
        &conn,
        br#"{"type":"hello","extension":"x","api":[2,3]}"#,
    );
    assert_eq!(flow, Flow::Close);
    let ServerFrame::Error { error, .. } = serde_json::from_slice(&rx.recv().unwrap()).unwrap()
    else {
        panic!()
    };
    assert_eq!(error.code, ErrorCode::UnsupportedVersion);
    assert_eq!(error.data.unwrap()["supported"], json!([1]));
}

/// `browser.sock`'s handler, on a real socket whose peer is this test (named as the relay), keeps what the system
/// said about the peer's sandbox in the connection: the terminal asks it (S2).
#[test]
fn sockets_pass_the_peer_through() {
    use devtab_companion_api::frames::{read_frame, write_frame};
    use devtabd::sys::UnixStream;
    let h = Harness::with_relay("peer-through", std::env::current_exe().unwrap());
    let (mut client, server) = UnixStream::pair().unwrap();
    let sup = h.sup.clone();
    let handler = std::thread::spawn(move || devtabd::sockets::browser(&sup, server, 7));
    for frame in [
        json!({"type": "relay", "origin": "chrome-extension://abcdefghijklmnopabcdefghijklmnop/"}),
        json!({"type": "hello", "extension": "test", "api": [1]}),
        json!({"type": "call", "id": 1, "method": "page.activity", "params": {"visible": true, "focusedAt": 1}}),
    ] {
        write_frame(&mut client, frame.to_string().as_bytes(), 1 << 20).unwrap();
    }
    loop {
        let bytes = read_frame(&mut client, 1 << 20).unwrap().expect("a frame");
        match serde_json::from_slice(&bytes).unwrap() {
            ServerFrame::Result { id: 1, .. } => break,
            ServerFrame::Error { error, .. } => panic!("{error:?}"),
            _ => {}
        }
    }
    let conn = h.sup.hub.pick(&[], |_, _| true).expect("the connection");
    assert_eq!(conn.id, 7);
    let (probe, _other) = UnixStream::pair().unwrap();
    let this_process = devtabd::sys::sandboxed(devtabd::sys::peer_cred(&probe).unwrap().token);
    assert_ne!(this_process, Some(true));
    assert_eq!(conn.peer_sandboxed, this_process);
    assert_eq!(
        conn.terminal_peer_known(),
        devtabd::peer::terminal_allowed(this_process)
    );
    drop(conn);
    let _ = client.shutdown(std::net::Shutdown::Write);
    handler.join().unwrap();
}

#[test]
fn methods_outside_the_allowlist_do_not_exist_for_the_browser() {
    let h = Harness::new("methods");
    for method in [
        // Stage 5 added file.save, file.create, folder.create, file.rename and file.delete (see `writes`); stage 6
        // added git.commit, git.rollback, git.undoCommit and git.messages (see `git_write.rs`); stage 7 added
        // history.restore and history.requestPurge (see `history`); stage 6a git.outgoing and git.push (see
        // `push`, `git_push.rs`); the commit flow git.fetch and git.pull (see `fetch_pull`, `git_fetch.rs`). No
        // force, merge or rebase, no amend, no explicit index, no purge or label without the person.
        "git.forcePush",
        "git.merge",
        "git.rebase",
        "git.pullRebase",
        "file.write",
        "file.remove",
        "folder.delete",
        "git.amend",
        "git.stage",
        "git.unstage",
        "git.discard",
        "git.commitAmend",
        "git.Commit",
        "history.purge",
        "history.delete",
        "history.putLabel",
        "history.write",
        "history.Restore",
        // Stage 4 added project.requestAdd, project.requestMine, project.setView, project.remove,
        // locations.list and env.requestCapture; nothing that trusts a folder or adds without asking exists.
        "project.add",
        "project.trust",
        "project.setMine",
        "locations.add",
        "locations.remove",
        "env.capture",
        "invoke",
        "project_trust_set",
        "fs_read_dir",
        "TREE.LIST",
        "tree.list ",
        "",
    ] {
        assert_eq!(h.code(method, params("")), "unknown-method", "{method}");
    }
    assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
}

#[test]
fn parameters_are_strict() {
    let h = Harness::new("params");
    assert_eq!(
        h.code(
            "tree.list",
            json!({"project": PROJECT, "path": "", "depth": 2})
        ),
        "invalid-params"
    );
    assert_eq!(
        h.code("tree.list", json!({"project": PROJECT, "path": 7})),
        "invalid-params"
    );
    assert_eq!(h.code("tree.list", json!({"path": ""})), "invalid-params");
    assert_eq!(h.code("companion.state", json!({"x": 1})), "invalid-params");
    assert_eq!(
        h.code(
            "files.find",
            json!({"project": PROJECT, "query": "a", "limit": 101})
        ),
        "invalid-params"
    );
    assert_eq!(
        h.code("files.find", json!({"project": PROJECT, "query": "a\u{1}"})),
        "invalid-params"
    );
    assert_eq!(
        h.code(
            "search.start",
            json!({"project": PROJECT, "pattern": "a", "maxMatches": 5001})
        ),
        "invalid-params"
    );
    assert_eq!(
        h.code("search.start", json!({"project": PROJECT, "pattern": ""})),
        "invalid-params"
    );
    assert_eq!(
        h.code(
            "search.start",
            json!({"project": PROJECT, "pattern": "a", "scope": "/"})
        ),
        "invalid-params"
    );
    assert_eq!(
        h.code("history.project", json!({"project": PROJECT, "limit": 501})),
        "invalid-params"
    );
    assert_eq!(
        h.code(
            "history.content",
            json!({"project": PROJECT, "point": "s:zz@1:61"})
        ),
        "invalid-params"
    );
    assert_eq!(
        h.code(
            "diff.sides",
            json!({"project": PROJECT, "path": "src/app.txt", "base": {"rev": "HEAD~1"}})
        ),
        "invalid-params"
    );
    assert_eq!(
        h.code(
            "diff.sides",
            json!({"project": PROJECT, "path": "src/app.txt", "base": "WORKTREE"})
        ),
        "invalid-params"
    );
    let ServerFrame::Error { error, .. } = h.call(
        "tree.list",
        json!({"project": PROJECT, "path": "", "depth": 2}),
    ) else {
        panic!()
    };
    assert_eq!(error.data.unwrap()["field"], "depth");
    assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
}

#[test]
fn an_unknown_project_is_not_found_before_anything_else() {
    let h = Harness::new("project");
    for method in PATH_METHODS
        .iter()
        .chain(&["git.status", "project.state", "events.subscribe"])
    {
        assert_eq!(
            h.code(method, json!({"project": "p_zzzzzzzzzz", "path": "../x"})),
            "not-found",
            "{method}"
        );
    }
    assert!(h.server.calls().is_empty());
}

#[test]
fn paths_breaking_the_text_rules_are_invalid() {
    let h = Harness::new("text");
    let long_segment = "a".repeat(256);
    let long_path = "a/".repeat(2100);
    for bad in [
        "..",
        "../outside/secret.txt",
        "src/../../outside",
        "./src",
        "src//app.txt",
        "src/",
        "/etc/passwd",
        "~/x",
        "src\\app.txt",
        "src/a\u{0}b",
        "src/a\nb",
        "src/\u{7f}",
        "src/\u{85}x",
        &long_segment,
        &long_path,
    ] {
        for method in all_path_methods() {
            assert_eq!(
                path_call(&h, method, bad),
                "invalid-path",
                "{method} {bad:?}"
            );
        }
    }
    assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
}

#[test]
fn every_spelling_of_dot_git_is_refused_at_any_depth() {
    let h = Harness::new("git");
    for bad in [
        ".git",
        ".git/config",
        ".GIT/config",
        ".Git/HEAD",
        ".gIT/hooks/pre-commit",
        "src/.git/config",
        "a/b/.Git/HEAD",
        ".g\u{200c}it/config",
        "\u{200b}.git/config",
        ".git\u{feff}/config",
        ".gi\u{202e}t",
    ] {
        for method in all_path_methods() {
            assert_eq!(
                path_call(&h, method, bad),
                "protected-path",
                "{method} {bad:?}"
            );
        }
    }
    assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
}

#[test]
fn a_symlink_out_of_the_project_is_outside_and_one_into_git_is_protected() {
    let h = Harness::new("links");
    for method in ["file.read", "tree.list", "git.hunks", "diff.sides"] {
        assert_eq!(
            path_call(&h, method, "link-out"),
            "outside-project",
            "{method}"
        );
        assert_eq!(
            path_call(&h, method, "link-git"),
            "protected-path",
            "{method}"
        );
    }
    // A folder symlink out, and a path through it.
    common::symlink("../outside", h.root.join("dir-out")).unwrap();
    assert_eq!(path_call(&h, "tree.list", "dir-out"), "outside-project");
    assert_eq!(
        path_call(&h, "file.read", "dir-out/secret.txt"),
        "outside-project"
    );
    // History never follows a symlink, wherever it leads (S6).
    for link in ["link-out", "link-in", "link-git", "dir-out"] {
        assert_eq!(path_call(&h, "history.file", link), "not-found", "{link}");
    }
    assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
}

#[test]
fn the_tree_marks_links_secrets_and_hides_git() {
    let h = Harness::new("tree");
    // A nested repository's `.git` file and folder are hidden too.
    std::fs::create_dir_all(h.root.join("sub")).unwrap();
    std::fs::write(h.root.join("sub/.git"), "gitdir: /elsewhere\n").unwrap();
    std::fs::create_dir_all(h.root.join(".husky")).unwrap();
    std::fs::write(h.root.join(".husky/pre-commit"), "x").unwrap();
    let root = h.result("tree.list", params(""));
    let entries = root["entries"].as_array().unwrap();
    let find = |name: &str| entries.iter().find(|e| e["name"] == name).cloned();
    assert!(find(".git").is_none());
    assert_eq!(find("link-out").unwrap()["link"], "outside");
    assert_eq!(find("link-git").unwrap()["link"], "outside");
    assert_eq!(find("link-in").unwrap()["link"], "inside");
    assert_eq!(find(".env").unwrap()["secret"], true);
    assert_eq!(find(".husky").unwrap()["protected"], true);
    let sub = h.result("tree.list", params("sub"));
    assert!(sub["entries"].as_array().unwrap().is_empty(), "{sub}");
    let keys = h.result("tree.list", params("keys"));
    assert_eq!(keys["entries"][0]["secret"], true);
    assert_eq!(h.code("tree.list", params("sub/.git")), "protected-path");
}

#[test]
fn the_tree_drops_what_the_server_reports_outside_the_folder() {
    let h = Harness::new("tree-server");
    let root = h.root.clone();
    h.server.set_answer(move |_| {
        Ok(json!([
            {"name": "ok.txt", "path": root.join("ok.txt"), "kind": "file", "size": 1, "mtimeMs": 0.0, "ignored": false, "hidden": false},
            {"name": "passwd", "path": "/etc/passwd", "kind": "file", "size": 1, "mtimeMs": 0.0, "ignored": false, "hidden": false},
            {"name": ".GIT", "path": root.join(".GIT"), "kind": "dir", "size": 0, "mtimeMs": 0.0, "ignored": true, "hidden": true},
            {"name": "bad\u{1}name", "path": root.join("bad\u{1}name"), "kind": "file", "size": 1, "mtimeMs": 0.0, "ignored": false, "hidden": false},
            {"name": "../x", "path": root.join("../x"), "kind": "file", "size": 1, "mtimeMs": 0.0, "ignored": false, "hidden": false},
        ]))
    });
    let list = h.result("tree.list", params(""));
    let names: Vec<&str> = list["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["ok.txt"]);
    assert_eq!(list["skippedNames"], 3);
}

#[test]
fn secrets_are_readable_and_flagged_in_any_case() {
    let h = Harness::new("secrets");
    let env = h.result("file.read", params(".env"));
    assert_eq!(env["secret"], true);
    assert!(env["text"].as_str().unwrap().contains("API_TOKEN"));
    // On a case-insensitive volume `.ENV` opens `.env`; the canonical name decides (S4).
    if devtabd::sys::case_sensitive(&h.root) == Some(false) {
        assert_eq!(h.result("file.read", params(".ENV"))["secret"], true);
        assert_eq!(h.result("file.read", params("keys/ID_RSA"))["secret"], true);
    }
    assert_eq!(h.result("file.read", params("keys/id_rsa"))["secret"], true);
    assert_eq!(
        h.result("file.read", params("src/app.txt"))["secret"],
        false
    );
}

#[test]
fn binary_and_too_large_files_are_refused_before_the_server_reads_them() {
    let h = Harness::new("sizes");
    let ServerFrame::Error { error, .. } = h.call("file.read", params("big.txt")) else {
        panic!()
    };
    assert_eq!(error.code, ErrorCode::TooLarge);
    assert_eq!(
        error.data.unwrap(),
        json!({"size": 6_291_456, "limit": 5_242_880})
    );
    let ServerFrame::Error { error, .. } = h.call("file.read", params("image.bin")) else {
        panic!()
    };
    assert_eq!(error.code, ErrorCode::Binary);
    assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
    assert_eq!(h.code("file.read", params("src")), "not-found");
    assert_eq!(h.code("file.read", params("")), "not-found");
    assert_eq!(h.code("file.read", params("no/such.txt")), "not-found");
}

#[test]
fn reads_are_rate_limited_for_the_whole_supervisor() {
    let h = Harness::with_rate("rate", 50);
    for _ in 0..50 {
        assert_eq!(h.code("companion.state", json!({})), "ok");
    }
    let ServerFrame::Error { error, .. } = h.call("companion.state", json!({})) else {
        panic!()
    };
    assert_eq!(error.code, ErrorCode::RateLimited);
    assert!(error.data.unwrap()["retryAfterMs"].as_u64().unwrap() > 0);
    // A second connection shares the same budget.
    let (tx, _rx) = std::sync::mpsc::sync_channel(16);
    let other = std::sync::Arc::new(devtabd::api::conn::Conn::new(
        2,
        tx,
        900 * 1024,
        Some(false),
    ));
    devtabd::api::handle_frame(
        &h.sup,
        &other,
        br#"{"type":"hello","extension":"x","api":[1]}"#,
    );
    assert!(h.sup.reads.take().is_err());
    h.clock.advance(1000);
    assert_eq!(h.code("companion.state", json!({})), "ok");
}

#[test]
fn history_of_a_symlink_is_never_served_even_when_the_server_has_it() {
    let h = Harness::new("history");
    common::symlink("../../outside/secret.txt", h.root.join("docs/k")).unwrap();
    let root = h.root.clone();
    h.server.set_answer(move |c| {
        Ok(match c {
            devtab_server_client::Command::HistoryList { path } if path.as_path().ends_with("readme.md") => json!([
                {"id": "a".repeat(64), "path": path.as_path(), "timestampMs": 5.0, "label": "External change", "size": 3},
            ]),
            devtab_server_client::Command::HistoryList { .. } => json!([]),
            devtab_server_client::Command::HistoryListDir { .. } => json!({"entries": [
                {"id": "a".repeat(64), "path": root.join("docs/readme.md"), "timestampMs": 5.0, "label": "External change", "size": 3},
                {"id": "b".repeat(64), "path": root.join("docs/k"), "timestampMs": 6.0, "label": "External change", "size": 33},
                {"id": "c".repeat(64), "path": "/elsewhere/file", "timestampMs": 7.0, "label": "External change", "size": 1},
            ], "deleted": []}),
            devtab_server_client::Command::HistoryContent { .. } => json!("old text"),
            _ => json!([]),
        })
    });
    assert_eq!(h.code("history.file", params("docs/k")), "not-found");
    let project = h.result("history.project", json!({"project": PROJECT}));
    let paths: Vec<&str> = project["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["docs/readme.md"]);
    let file = h.result("history.file", params("docs/readme.md"));
    let point = file["points"][0]["point"].as_str().unwrap().to_owned();
    assert_eq!(
        h.result(
            "history.content",
            json!({"project": PROJECT, "point": point})
        )["text"],
        "old text"
    );
    // The symlink's id moved onto the regular file: not in that file's history.
    let forged_id = point.replace(&"a".repeat(64), &"b".repeat(64));
    h.server.clear();
    assert_eq!(
        h.code(
            "history.content",
            json!({"project": PROJECT, "point": forged_id})
        ),
        "not-found"
    );
    assert!(!h.server.calls().contains(&"history_content".to_owned()));
    // The regular file's id moved onto the symlink's path: the path is refused before the server is asked.
    let forged_path = format!(
        "{}:{}",
        point.rsplit_once(':').unwrap().0,
        devtab_server_client::pin::hex(b"docs/k")
    );
    h.server.clear();
    assert_eq!(
        h.code(
            "history.content",
            json!({"project": PROJECT, "point": forged_path})
        ),
        "not-found"
    );
    assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
}

#[test]
fn answers_of_the_server_never_carry_paths_outside_the_project_or_in_git() {
    let h = Harness::new("answers");
    let root = h.root.clone();
    h.server.set_answer(move |c| {
        Ok(match c {
            devtab_server_client::Command::FindFiles { .. } => json!([
                {"path": root.join("src/app.txt"), "score": 3.0, "indices": [0]},
                {"path": "/etc/passwd", "score": 2.0, "indices": []},
                {"path": root.join(".git/config"), "score": 1.0, "indices": []},
                {"path": format!("{}X/a", root.display()), "score": 1.0, "indices": []},
            ]),
            devtab_server_client::Command::SearchStart { .. } => json!([
                {"type": "file", "file": {"path": root.join("src/app.txt"), "matches": [{"line": 0, "text": "x", "ranges": [[0, 1]]}]}},
                {"type": "file", "file": {"path": "/etc/hosts", "matches": [{"line": 0, "text": "y", "ranges": []}]}},
                {"type": "file", "file": {"path": root.join(".GIT/config"), "matches": [{"line": 0, "text": "z", "ranges": []}]}},
                {"type": "done", "summary": {"files": 3, "matches": 3, "limitHit": false, "cancelled": false}},
            ]),
            devtab_server_client::Command::VcsStatus => json!([
                {"path": root.join("src/app.txt"), "renamedFrom": null, "staged": null, "unstaged": "modified"},
                {"path": "/tmp/elsewhere", "renamedFrom": null, "staged": null, "unstaged": "modified"},
            ]),
            devtab_server_client::Command::VcsBranchInfo { .. } => json!({"head": "main", "headCommit": "a5c8a8f", "upstream": null, "ahead": 0, "behind": 0}),
            devtab_server_client::Command::FsReadDir { .. } => json!([]),
            _ => json!(null),
        })
    });
    let found = h.result("files.find", json!({"project": PROJECT, "query": "a"}));
    assert_eq!(found.as_array().unwrap().len(), 1);
    assert_eq!(found[0]["path"], "src/app.txt");
    let id = 999;
    h.send(json!({"type": "call", "id": id, "method": "search.start", "params": {"project": PROJECT, "pattern": "x"}}));
    let mut streamed = Vec::new();
    loop {
        match h.recv() {
            ServerFrame::Stream { data, .. } => {
                streamed.push(data["path"].as_str().unwrap().to_owned());
            }
            ServerFrame::Result { result, .. } => {
                assert_eq!(result["files"], 1);
                break;
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(streamed, ["src/app.txt"]);
    let status = h.result("git.status", json!({"project": PROJECT}));
    assert_eq!(status["files"].as_array().unwrap().len(), 1);
    let text = serde_json::to_string(&status).unwrap();
    assert!(
        !text.contains(h.root.to_str().unwrap()),
        "absolute path in {text}"
    );
}

#[test]
fn server_events_are_relative_and_filtered() {
    let h = Harness::new("events");
    assert_eq!(
        h.code("events.subscribe", json!({"project": PROJECT})),
        "ok"
    );
    let mut created: Vec<String> = (0..600)
        .map(|i| {
            h.root
                .join(format!("f{i:03}"))
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    created.push("/etc/passwd".into());
    created.push(h.root.join(".git/index").to_string_lossy().into_owned());
    devtabd::api::events::on_server_event(
        &h.sup,
        Some(PROJECT),
        &json!({"type": "fsChanged", "created": created, "modified": [], "removed": []}),
    );
    let ServerFrame::Event {
        name,
        project,
        data,
    } = h.recv()
    else {
        panic!()
    };
    assert_eq!(
        (name.as_str(), project.as_deref()),
        ("files.changed", Some(PROJECT))
    );
    assert_eq!(data["more"], true);
    let paths = data["paths"].as_array().unwrap();
    assert_eq!(paths.len(), 500);
    assert!(paths.iter().all(|p| p.as_str().unwrap().starts_with('f')));
    // Another window's events and the server's other notifications are not forwarded.
    devtabd::api::events::on_server_event(
        &h.sup,
        Some("p_zzzzzzzzzz"),
        &json!({"type": "vcsChanged", "root": "/"}),
    );
    devtabd::api::events::on_server_event(
        &h.sup,
        Some(PROJECT),
        &json!({"type": "projectTrustChanged"}),
    );
    devtabd::api::events::on_server_event(
        &h.sup,
        Some(PROJECT),
        &json!({"type": "vcsChanged", "root": "/"}),
    );
    let ServerFrame::Event { name, .. } = h.recv() else {
        panic!()
    };
    assert_eq!(name, "git.changed");
    assert_eq!(
        h.code("events.unsubscribe", json!({"project": PROJECT})),
        "ok"
    );
    devtabd::api::events::on_server_event(
        &h.sup,
        Some(PROJECT),
        &json!({"type": "vcsChanged", "root": "/"}),
    );
    assert!(h.out.try_recv().is_err());
}

#[test]
fn one_search_at_a_time_per_connection() {
    let h = Harness::new("search-one");
    h.conn
        .searches
        .store(1, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        h.code("search.start", json!({"project": PROJECT, "pattern": "x"})),
        "rate-limited"
    );
    h.conn
        .searches
        .store(0, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        h.code("search.start", json!({"project": PROJECT, "pattern": "x"})),
        "ok"
    );
}

#[test]
fn long_answers_are_chunked_under_the_frame_limit() {
    let h = Harness::new("chunks");
    let big = "x\u{e9}\"".repeat(1_000_000);
    std::fs::write(h.root.join("src/large.txt"), &big).unwrap();
    h.send(
        json!({"type": "call", "id": 77, "method": "file.read", "params": params("src/large.txt")}),
    );
    let mut r = devtabd::api::chunk::Reassembler::default();
    loop {
        let bytes = h.out.recv().unwrap();
        assert!(bytes.len() <= 900 * 1024, "frame of {} bytes", bytes.len());
        let ServerFrame::Chunk {
            seq,
            last,
            data,
            id,
        } = serde_json::from_slice(&bytes).unwrap()
        else {
            panic!()
        };
        assert_eq!(id, Some(77));
        if let devtabd::api::chunk::Joined::Done(m) = r.push(seq, last, &data).unwrap() {
            let ServerFrame::Result { result, .. } = serde_json::from_str(&m).unwrap() else {
                panic!()
            };
            assert_eq!(result["text"].as_str().unwrap(), big);
            break;
        }
    }
}

#[test]
fn project_roots_follow_the_rules() {
    let dir = TempDir::new("roots");
    let repo = fixture(dir.path());
    let home = dir.path().join("home");
    std::fs::create_dir_all(home.join(common::private_folder()).join("x/.git")).unwrap();
    std::fs::create_dir_all(home.join(".ssh/r/.git")).unwrap();
    let state = home.join(devtab_companion_api::platform::STATE_IN_HOME);
    std::fs::create_dir_all(state.join("p/.git")).unwrap();
    let plain = dir.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let added = vec![repo.clone()];
    let rules = RootRules {
        home: &home,
        state_dir: &state,
        added: &added,
    };
    assert_eq!(roots::check(&repo, &rules).unwrap(), repo);
    let refused = |p: &Path| roots::check(p, &rules).unwrap_err().text;
    assert!(refused(Path::new("/")).contains("home folder"));
    assert!(refused(&home).contains("home folder"));
    assert!(refused(dir.path()).contains("home folder"));
    assert!(
        refused(&home.join(common::private_folder()).join("x")).contains(common::private_folder())
    );
    assert!(refused(&home.join(".ssh/r")).contains(".ssh"));
    assert!(refused(&plain).contains("not a git repository"));
    assert!(refused(common::system_folder()).contains("system"));
    assert!(refused(&dir.path().join("missing")).contains("no such folder"));
    // A `.git` file must be a worktree of an added repository, with the link back (S5).
    let wt = dir.path().join("wt");
    std::fs::create_dir_all(&wt).unwrap();
    std::fs::write(
        wt.join(".git"),
        format!("gitdir: {}\n", repo.join(".git").display()),
    )
    .unwrap();
    assert!(refused(&wt).contains("worktree"));
    let real = dir.path().join("real-wt");
    let out = std::process::Command::new("git")
        .args([
            "-C",
            repo.to_str().unwrap(),
            "worktree",
            "add",
            "-q",
            "--detach",
            real.to_str().unwrap(),
        ])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let real = real.canonical().unwrap();
    assert_eq!(roots::check(&real, &rules).unwrap(), real);
    let none_added: Vec<std::path::PathBuf> = Vec::new();
    let strict = RootRules {
        home: &home,
        state_dir: &state,
        added: &none_added,
    };
    assert!(
        roots::check(&real, &strict)
            .unwrap_err()
            .text
            .contains("main repository")
    );
}

#[test]
fn refusals_reach_neither_the_server_nor_the_journal_with_paths() {
    let h = Harness::new("journal");
    h.code("file.read", params("../outside/secret.txt"));
    h.code("file.read", params(".env"));
    let lines = h.sup.journal.tail(10).join("\n");
    assert!(lines.contains("\"method\":\"file.read\""));
    assert!(lines.contains("invalid-path"));
    assert!(
        !lines.contains("outside")
            && !lines.contains(".env")
            && !lines.contains(h.root.to_str().unwrap()),
        "{lines}"
    );
}

#[test]
fn a_fake_server_is_only_ever_sent_commands_of_the_enum() {
    let _ = FakeServer::new();
    for name in devtab_server_client::Command::ALL {
        // Stage 5: `doc_save` is one of the five writes of files the write policy guards; nothing else saves.
        let guarded_write = devtab_server_client::Command::WRITES.contains(name);
        assert!(
            !name.contains("trust_set")
                && !name.starts_with("term_")
                && (!name.contains("save") || guarded_write)
        );
    }
}

/// The push's refusals (§6.9, §4.8, gate З6а), each before any git runs and without a server command; what git
/// answers is in `git_push.rs`.
mod push {
    use super::common::{Harness, PROJECT};
    use serde_json::{Value, json};

    fn params() -> Value {
        json!({"project": PROJECT, "expect": {"headSha": "0".repeat(40), "remote": "origin", "branch": "main"}})
    }

    #[test]
    fn a_view_project_refuses_outgoing_and_push() {
        let h = Harness::new("push-view");
        assert_eq!(
            h.code("git.outgoing", json!({"project": PROJECT})),
            "not-mine"
        );
        assert_eq!(h.code("git.push", params()), "not-mine");
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
    }

    #[test]
    fn an_unknown_project_is_not_found() {
        let h = Harness::mine("push-unknown");
        let mut p = params();
        p["project"] = json!("p_zzzzzzzzzz");
        assert_eq!(h.code("git.push", p), "not-found");
        assert_eq!(
            h.code("git.outgoing", json!({"project": "p_zzzzzzzzzz"})),
            "not-found"
        );
    }

    #[test]
    fn a_push_while_writing_is_paused_is_refused() {
        let h = Harness::mine("push-paused");
        h.git_isolated(true);
        h.sup.set_paused(true);
        assert_eq!(h.code("git.push", params()), "paused");
        h.sup.set_paused(false);
        assert_ne!(h.code("git.push", params()), "paused");
        assert!(h.server.calls().is_empty());
    }

    #[test]
    fn one_git_operation_per_project_at_a_time() {
        let h = Harness::mine("push-turn");
        h.git_isolated(true);
        let turn = h.sup.git_turn(PROJECT).unwrap();
        let e = h.error("git.push", params());
        assert_eq!(e.code.as_str(), "rate-limited");
        assert!(e.data.unwrap()["retryAfterMs"].is_u64());
        drop(turn);
        assert_ne!(h.code("git.push", params()), "rate-limited");
    }

    #[test]
    fn one_push_per_project_in_ten_seconds() {
        let h = Harness::mine("push-interval");
        h.git_isolated(true);
        assert_eq!(h.sup.limits.min_push_interval_ms, 10_000);
        h.sup.push_starts(PROJECT);
        h.clock.advance(4_000);
        let e = h.error("git.push", params());
        assert_eq!(e.code.as_str(), "rate-limited");
        assert_eq!(e.data.unwrap()["retryAfterMs"], 6_000);
        h.clock.advance(6_000);
        assert_ne!(h.code("git.push", params()), "rate-limited");
    }

    #[test]
    fn the_write_rate_counts_pushes() {
        let h = Harness::mine_with("push-rate", |c| c.limits.writes_per_second = 1);
        h.git_isolated(true);
        let _ = h.code("git.push", params());
        assert_eq!(h.code("git.push", params()), "rate-limited");
    }

    #[test]
    fn parameters_name_only_what_the_page_saw() {
        let h = Harness::mine("push-params");
        for bad in [
            json!({"project": PROJECT}),
            json!({"project": PROJECT, "expect": {"headSha": "HEAD", "remote": "origin", "branch": "main"}}),
            json!({"project": PROJECT, "expect": {"headSha": "0".repeat(40), "remote": "origin\n", "branch": "main"}}),
            json!({"project": PROJECT, "expect": {"headSha": "0".repeat(40), "remote": "origin", "branch": "main"}, "force": true}),
            json!({"project": PROJECT, "expect": {"headSha": "0".repeat(40), "remote": "origin", "branch": "main"}, "refspec": "+main:main"}),
            json!({"project": PROJECT, "expect": {"headSha": "0".repeat(40), "remote": "origin", "branch": "main", "url": "https://x"}}),
        ] {
            assert_eq!(h.code("git.push", bad.clone()), "invalid-params", "{bad}");
        }
        assert!(h.server.calls().is_empty());
    }
}

/// The refusals of fetch and pull (D65) that come before any git runs, without a server command; what git answers —
/// where a fetch may go, each reason a pull refuses with — is in `git_fetch.rs`.
mod fetch_pull {
    use super::common::{Harness, PROJECT};
    use serde_json::json;

    const METHODS: [&str; 2] = ["git.fetch", "git.pull"];

    #[test]
    fn a_view_project_refuses_fetch_and_pull() {
        let h = Harness::new("fetch-view");
        for m in METHODS {
            assert_eq!(h.code(m, json!({"project": PROJECT})), "not-mine", "{m}");
            assert_eq!(
                h.code(m, json!({"project": "p_zzzzzzzzzz"})),
                "not-found",
                "{m}"
            );
        }
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
    }

    #[test]
    fn fetch_and_pull_while_writing_is_paused_are_refused() {
        let h = Harness::mine("fetch-paused");
        h.git_isolated(true);
        h.sup.set_paused(true);
        for m in METHODS {
            assert_eq!(h.code(m, json!({"project": PROJECT})), "paused", "{m}");
        }
        h.sup.set_paused(false);
        for m in METHODS {
            assert_ne!(h.code(m, json!({"project": PROJECT})), "paused", "{m}");
        }
        assert!(h.server.calls().is_empty());
    }

    #[test]
    fn one_git_operation_per_project_at_a_time() {
        let h = Harness::mine("fetch-turn");
        h.git_isolated(true);
        let turn = h.sup.git_turn(PROJECT).unwrap();
        for m in METHODS {
            let e = h.error(m, json!({"project": PROJECT}));
            assert_eq!(e.code.as_str(), "rate-limited", "{m}");
            assert!(e.data.unwrap()["retryAfterMs"].is_u64());
        }
        drop(turn);
        for m in METHODS {
            assert_ne!(
                h.code(m, json!({"project": PROJECT})),
                "rate-limited",
                "{m}"
            );
        }
    }

    #[test]
    fn one_fetch_per_project_in_ten_seconds() {
        let h = Harness::mine("fetch-interval");
        h.git_isolated(true);
        assert_eq!(h.sup.limits.min_fetch_interval_ms, 10_000);
        h.sup.fetch_starts(PROJECT);
        h.clock.advance(4_000);
        let e = h.error("git.fetch", json!({"project": PROJECT}));
        assert_eq!(e.code.as_str(), "rate-limited");
        assert_eq!(e.data.unwrap()["retryAfterMs"], 6_000);
        // A pull is not a fetch.
        assert_ne!(
            h.code("git.pull", json!({"project": PROJECT})),
            "rate-limited"
        );
        h.clock.advance(6_000);
        assert_ne!(
            h.code("git.fetch", json!({"project": PROJECT})),
            "rate-limited"
        );
    }

    #[test]
    fn the_write_rate_counts_fetches_and_pulls() {
        for m in METHODS {
            let h = Harness::mine_with("fetch-rate", |c| c.limits.writes_per_second = 1);
            h.git_isolated(true);
            let _ = h.code(m, json!({"project": PROJECT}));
            assert_eq!(
                h.code(m, json!({"project": PROJECT})),
                "rate-limited",
                "{m}"
            );
        }
    }

    #[test]
    fn parameters_name_no_address_flag_or_way_to_merge() {
        let h = Harness::mine("fetch-params");
        for bad in [
            json!({}),
            json!({"project": PROJECT, "remote": ""}),
            json!({"project": PROJECT, "remote": "origin\n"}),
            json!({"project": PROJECT, "remote": "o".repeat(256)}),
            json!({"project": PROJECT, "url": "https://example.invalid/r.git"}),
            json!({"project": PROJECT, "prune": true}),
            json!({"project": PROJECT, "refspec": "+refs/heads/*:refs/heads/*"}),
            json!({"project": PROJECT, "remote": 7}),
        ] {
            assert_eq!(h.code("git.fetch", bad.clone()), "invalid-params", "{bad}");
        }
        for bad in [
            json!({}),
            json!({"project": PROJECT, "remote": "origin"}),
            json!({"project": PROJECT, "rebase": true}),
            json!({"project": PROJECT, "ffOnly": false}),
            json!({"project": PROJECT, "strategy": "ours"}),
        ] {
            assert_eq!(h.code("git.pull", bad.clone()), "invalid-params", "{bad}");
        }
        assert!(h.server.calls().is_empty());
    }
}

/// Branches (D73): `git.checkout`, `git.createBranch`, `git.renameBranch`, `git.deleteBranch` — refused in a view
/// project, while writing is paused, while another git operation of the project runs and over the write rate;
/// every name that breaks git's rules for a branch's name is `invalid-params` before anything runs.
mod branches {
    use super::common::{Harness, PROJECT, git_ok};
    use serde_json::{Value, json};

    fn one_of_each() -> [(&'static str, Value); 4] {
        [
            (
                "git.checkout",
                json!({"project": PROJECT, "branch": "main"}),
            ),
            (
                "git.createBranch",
                json!({"project": PROJECT, "name": "feature", "checkout": false}),
            ),
            (
                "git.renameBranch",
                json!({"project": PROJECT, "from": "main", "to": "trunk"}),
            ),
            (
                "git.deleteBranch",
                json!({"project": PROJECT, "name": "feature"}),
            ),
        ]
    }

    fn branches(h: &Harness) -> String {
        let out = super::common::plain_git(&h.root, &["branch", "--format=%(refname:short)"]);
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    #[test]
    fn a_view_project_refuses_every_branch_change() {
        let h = Harness::new("branches-view");
        for (m, params) in one_of_each() {
            assert_eq!(h.code(m, params.clone()), "not-mine", "{m}");
            let mut other = params;
            other["project"] = json!("p_zzzzzzzzzz");
            assert_eq!(h.code(m, other), "not-found", "{m}");
        }
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
    }

    #[test]
    fn branch_changes_while_writing_is_paused_are_refused() {
        let h = Harness::mine("branches-paused");
        h.git_isolated(true);
        let before = branches(&h);
        h.sup.set_paused(true);
        for (m, params) in one_of_each() {
            assert_eq!(h.code(m, params), "paused", "{m}");
        }
        assert_eq!(branches(&h), before);
        h.sup.set_paused(false);
        for (m, params) in one_of_each() {
            assert_ne!(h.code(m, params), "paused", "{m}");
        }
        assert!(h.server.calls().is_empty());
    }

    #[test]
    fn one_git_operation_per_project_at_a_time() {
        let h = Harness::mine("branches-turn");
        h.git_isolated(true);
        let turn = h.sup.git_turn(PROJECT).unwrap();
        for (m, params) in one_of_each() {
            let e = h.error(m, params);
            assert_eq!(e.code.as_str(), "rate-limited", "{m}");
            assert!(e.data.unwrap()["retryAfterMs"].is_u64());
        }
        drop(turn);
        assert_eq!(h.code("git.createBranch", one_of_each()[1].1.clone()), "ok");
    }

    #[test]
    fn the_write_rate_counts_branch_changes() {
        for (m, params) in one_of_each() {
            let h = Harness::mine_with("branches-rate", |c| c.limits.writes_per_second = 1);
            h.git_isolated(true);
            let _ = h.code(m, params.clone());
            assert_eq!(h.code(m, params), "rate-limited", "{m}");
        }
    }

    #[test]
    fn a_name_that_breaks_gits_rules_is_refused_before_anything_runs() {
        let h = Harness::mine("branches-names");
        h.git_isolated(true);
        let before = branches(&h);
        let names = [
            "", "-f", "--force", "--delete", "HEAD", "@", "a b", "a..b", "a~1", "a^", "a:b", "a?",
            "a*", "a[b", "a\\b", "a@{1}", "a//b", "/a", "a/", "a.", ".a", "a/.b", "a.lock", "a\n",
            "a\u{1}",
        ];
        for name in names {
            let n = name.to_owned();
            let p = |v: Value| {
                let mut v = v;
                v["project"] = json!(PROJECT);
                v
            };
            for (method, params, field) in [
                ("git.checkout", p(json!({"branch": n})), "branch"),
                (
                    "git.checkout",
                    p(json!({"branch": "origin/main", "remote": true, "name": n})),
                    "name",
                ),
                (
                    "git.createBranch",
                    p(json!({"name": n, "checkout": true})),
                    "name",
                ),
                ("git.renameBranch", p(json!({"from": n, "to": "x"})), "from"),
                (
                    "git.renameBranch",
                    p(json!({"from": "main", "to": n})),
                    "to",
                ),
                ("git.deleteBranch", p(json!({"name": n})), "name"),
            ] {
                let e = h.error(method, params.clone());
                assert_eq!(e.code.as_str(), "invalid-params", "{method} {params}");
                assert_eq!(e.data.unwrap()["field"], field, "{method} {params}");
            }
        }
        // A start that is not HEAD or a commit's id; a local name without `remote`; what no method takes.
        for (method, params) in [
            (
                "git.createBranch",
                json!({"project": PROJECT, "name": "x", "from": "main", "checkout": false}),
            ),
            (
                "git.createBranch",
                json!({"project": PROJECT, "name": "x", "from": "--all", "checkout": false}),
            ),
            ("git.createBranch", json!({"project": PROJECT, "name": "x"})),
            (
                "git.checkout",
                json!({"project": PROJECT, "branch": "main", "name": "x"}),
            ),
            (
                "git.checkout",
                json!({"project": PROJECT, "branch": "main", "force": true}),
            ),
            (
                "git.deleteBranch",
                json!({"project": PROJECT, "name": "x", "force": true}),
            ),
            (
                "git.renameBranch",
                json!({"project": PROJECT, "from": "main", "to": "x", "unsetUpstream": true}),
            ),
        ] {
            assert_eq!(h.code(method, params.clone()), "invalid-params", "{params}");
        }
        assert_eq!(branches(&h), before);
        assert!(h.server.calls().is_empty());
        // The same names a terminal's git takes are fine.
        git_ok(&h.root, &["branch", "ok/name.1"]);
        assert_eq!(
            h.code(
                "git.renameBranch",
                json!({"project": PROJECT, "from": "ok/name.1", "to": "ok/name-2"})
            ),
            "ok"
        );
    }
}

/// Classes (§3.2, §3.3, row 4.2, gate З4): every operation on a project — add, make writable, make read-only,
/// remove, read — for every class (not added, view, mine) from every channel (`terminal-cwd`: `devtab` in the
/// project's folder; `terminal-other`: `devtab` elsewhere, without a terminal to confirm on; `browser`: the page,
/// which has no window to be confirmed in), outside and inside trusted folders. Plus the page's own rules: every
/// refusal of `project.requestAdd` is the same `not-found` (S7), a nested root and a worktree go through the window
/// even inside a trusted folder (S5), a worktree pointing at a foreign repository is refused.
mod classes {
    use super::common::{self, Harness, PROJECT, repo};
    use devtab_companion_api::admin::{AdminRequest, AdminResponse};
    use devtab_companion_api::methods::{CreatedVia, LocationMode};
    use devtabd::confirm::{Outcome, ScriptedConfirmer};
    use serde_json::{Value, json};
    use std::path::Path;
    use std::sync::Arc;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Ch {
        TerminalCwd,
        TerminalOther,
        Browser,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Op {
        Add,
        Write,
        Lower,
        Remove,
        Read,
    }

    /// What an operation answered: the class afterwards (`view` / `mine`), `ok`, or the error code.
    fn run(h: &Harness, op: Op, ch: Ch, root: &Path) -> String {
        let elsewhere = h.dir.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let cwd = match ch {
            Ch::TerminalCwd => root.to_path_buf(),
            _ => elsewhere,
        };
        let path = root.to_string_lossy().into_owned();
        let id = h.id_of(root).unwrap_or_else(|| "p_zzzzzzzzzz".into());
        let terminal = |request: AdminRequest| -> String {
            match h.admin_no_tty(request, Some(&cwd)) {
                AdminResponse::Ok { result } => result
                    .get("class")
                    .and_then(Value::as_str)
                    .unwrap_or("ok")
                    .to_owned(),
                AdminResponse::Error { code, .. } => code,
                AdminResponse::Confirm { .. } => "asked".into(),
            }
        };
        let page = |method: &str, params: Value| -> String {
            match h.call(method, params) {
                devtab_companion_api::envelope::ServerFrame::Result { result, .. } => result
                    .get("class")
                    .and_then(Value::as_str)
                    .unwrap_or("ok")
                    .to_owned(),
                devtab_companion_api::envelope::ServerFrame::Error { error, .. } => {
                    error.code.as_str().to_owned()
                }
                other => panic!("{other:?}"),
            }
        };
        match (op, ch) {
            (Op::Add, Ch::Browser) => page("project.requestAdd", json!({"path": path})),
            (Op::Add, _) => terminal(AdminRequest::Add {
                path,
                write: false,
                tty: false,
                profiles: Vec::new(),
            }),
            (Op::Write, Ch::Browser) => page("project.requestMine", json!({"project": id})),
            (Op::Write, _) => terminal(AdminRequest::Add {
                path,
                write: true,
                tty: false,
                profiles: Vec::new(),
            }),
            (Op::Lower, Ch::Browser) => page("project.setView", json!({"project": id})),
            (Op::Lower, _) => terminal(AdminRequest::ReadOnly { project: path }),
            (Op::Remove, Ch::Browser) => page("project.remove", json!({"project": id})),
            (Op::Remove, _) => terminal(AdminRequest::Remove {
                project: path,
                profile: None,
            }),
            (Op::Read, Ch::Browser) => page("tree.list", json!({"project": id, "path": ""})),
            (Op::Read, _) => terminal(AdminRequest::List),
        }
    }

    #[derive(Clone, Copy)]
    enum Start {
        NotAdded,
        View,
        Mine,
    }

    /// A harness with a fresh repository in the given state, optionally inside a trusted folder of a mode.
    fn setup(
        label: &str,
        start: Start,
        folder: Option<LocationMode>,
    ) -> (Harness, std::path::PathBuf) {
        let h = Harness::new(label);
        let work = h.dir.path().join("work");
        let root = repo(&work, "app");
        if let Some(mode) = folder {
            let answer = h.admin_no_tty(
                AdminRequest::Trust {
                    path: work.to_string_lossy().into_owned(),
                    name: Some("Work".into()),
                    mode: Some(mode),
                    origin: CreatedVia::Terminal,
                    tty: false,
                },
                Some(&work),
            );
            assert_eq!(h.admin_code(&answer), "ok", "{answer:?}");
        }
        let add = |write| {
            let answer = h.admin_no_tty(
                AdminRequest::Add {
                    path: root.to_string_lossy().into_owned(),
                    write,
                    tty: false,
                    profiles: Vec::new(),
                },
                Some(&root),
            );
            assert_eq!(h.admin_code(&answer), "ok", "{answer:?}");
        };
        match start {
            Start::NotAdded => {}
            Start::View => {
                add(false);
                if folder == Some(LocationMode::Write) {
                    // Inside a writable folder an added project is writable; the person's read-only makes it view.
                    let a = h.admin_no_tty(
                        AdminRequest::ReadOnly {
                            project: root.to_string_lossy().into_owned(),
                        },
                        Some(&root),
                    );
                    assert_eq!(h.admin_code(&a), "ok");
                }
            }
            Start::Mine => add(true),
        }
        h.server.clear();
        (h, root)
    }

    const CHANNELS: [Ch; 3] = [Ch::TerminalCwd, Ch::TerminalOther, Ch::Browser];

    fn check(rows: &[(Start, Op, [&str; 3])], folder: Option<LocationMode>, label: &str) {
        let mut wrong = Vec::new();
        for (i, (start, op, expected)) in rows.iter().enumerate() {
            for (ch, want) in CHANNELS.iter().zip(expected) {
                let (h, root) = setup(&format!("{label}-{i}"), *start, folder);
                let got = run(&h, *op, *ch, &root);
                if got != *want {
                    wrong.push(format!(
                        "{:?} {op:?} {ch:?}: expected {want}, got {got}",
                        match start {
                            Start::NotAdded => "not added",
                            Start::View => "view",
                            Start::Mine => "mine",
                        }
                    ));
                }
                // A refused or unconfirmed raise leaves the project as it was, and reaches the server not at all.
                if matches!(*want, "confirmation-unavailable" | "not-found" | "not-mine") {
                    assert!(
                        h.server.calls().iter().all(|c| c != "open_project"),
                        "{op:?} {ch:?} opened a project"
                    );
                }
            }
        }
        assert!(
            wrong.is_empty(),
            "class × method × channel:\n{}",
            wrong.join("\n")
        );
    }

    #[test]
    fn class_method_channel_outside_trusted_folders() {
        use Op::{Add, Lower, Read, Remove, Write};
        use Start::{Mine, NotAdded, View};
        let unconfirmed = "confirmation-unavailable";
        check(
            &[
                // Adding reads only, needs no window from the terminal; the page needs one.
                (NotAdded, Add, ["view", "view", unconfirmed]),
                (View, Add, ["view", "view", "view"]),
                (Mine, Add, ["mine", "mine", "mine"]),
                // Writing: the project's own folder only, or a confirmation.
                (NotAdded, Write, ["mine", unconfirmed, "not-found"]),
                (View, Write, ["mine", unconfirmed, unconfirmed]),
                (Mine, Write, ["mine", "mine", "mine"]),
                // Lowering: from anywhere, at once; the page's setView is for writable projects only.
                (NotAdded, Lower, ["not-found", "not-found", "not-found"]),
                (View, Lower, ["view", "view", "not-mine"]),
                (Mine, Lower, ["view", "view", "view"]),
                (NotAdded, Remove, ["not-found", "not-found", "not-found"]),
                (View, Remove, ["ok", "ok", "ok"]),
                (Mine, Remove, ["ok", "ok", "ok"]),
                (NotAdded, Read, ["ok", "ok", "not-found"]),
                (View, Read, ["ok", "ok", "ok"]),
                (Mine, Read, ["ok", "ok", "ok"]),
            ],
            None,
            "matrix-out",
        );
    }

    #[test]
    fn class_method_channel_inside_a_writable_trusted_folder() {
        use Op::{Add, Lower, Write};
        use Start::{Mine, NotAdded, View};
        let unconfirmed = "confirmation-unavailable";
        check(
            &[
                // Inside a writable folder a project is added writable, from the terminal and the page, no window.
                (NotAdded, Add, ["mine", "mine", "mine"]),
                (NotAdded, Write, ["mine", "mine", "not-found"]),
                // The person's read-only stays: the folder does not raise it; only the person's own folder does.
                (View, Add, ["view", "view", "view"]),
                (View, Write, ["mine", unconfirmed, unconfirmed]),
                (Mine, Lower, ["view", "view", "view"]),
            ],
            Some(LocationMode::Write),
            "matrix-rw",
        );
    }

    #[test]
    fn class_method_channel_inside_a_read_only_trusted_folder() {
        use Op::{Add, Write};
        use Start::{NotAdded, View};
        let unconfirmed = "confirmation-unavailable";
        check(
            &[
                // A read-only folder adds without a window and writes nothing.
                (NotAdded, Add, ["view", "view", "view"]),
                (View, Write, ["mine", unconfirmed, unconfirmed]),
            ],
            Some(LocationMode::ReadOnly),
            "matrix-ro",
        );
    }

    #[test]
    fn the_terminal_confirms_another_folder_by_its_name() {
        let (h, root) = setup("tty", Start::View, None);
        let elsewhere = h.dir.path();
        let request = || AdminRequest::Add {
            path: root.to_string_lossy().into_owned(),
            write: true,
            tty: true,
            profiles: Vec::new(),
        };
        let (wrong, asked) = common::tty(&["yes"]);
        let answer = h.admin(request(), Some(elsewhere), &wrong);
        assert_eq!(h.admin_code(&answer), "confirmation-declined");
        let shown = asked.lock().unwrap().concat().join("\n");
        assert!(
            shown.contains("The command line asks to make a project writable.")
                && shown.contains("Name:           app")
                && shown.contains("Type app to confirm"),
            "{shown}"
        );
        assert_eq!(h.class_of(&h.id_of(&root).unwrap()).0, "view");
        let (right, _) = common::tty(&["app"]);
        let answer = h.admin(request(), Some(elsewhere), &right);
        assert_eq!(h.admin_code(&answer), "ok", "{answer:?}");
        assert_eq!(
            h.class_of(&h.id_of(&root).unwrap()),
            ("mine".into(), "terminal".into())
        );
        let journal = h.journal().join("\n");
        assert!(journal.contains(r#""by":"tty""#), "{journal}");
        // In the project's own folder: no question.
        let (h, root) = setup("tty-cwd", Start::View, None);
        let answer = h.admin(request_for(&root), Some(&root), &common::tty(&[]).0);
        assert_eq!(h.admin_code(&answer), "ok");
        assert!(h.journal().join("\n").contains(r#""by":"terminal-cwd""#));
    }

    fn request_for(root: &Path) -> AdminRequest {
        AdminRequest::Add {
            path: root.to_string_lossy().into_owned(),
            write: true,
            tty: true,
            profiles: Vec::new(),
        }
    }

    #[test]
    fn the_current_folder_is_a_folder_not_a_prefix_of_a_name() {
        let (h, root) = setup("prefix", Start::View, None);
        let sibling = repo(root.parent().unwrap(), "app-other");
        let answer = h.admin_no_tty(request_for(&sibling), Some(&root));
        assert_eq!(h.admin_code(&answer), "confirmation-unavailable");
        let AdminResponse::Error { message, .. } = answer else {
            panic!()
        };
        // `cd` on unix, `pushd` on Windows, then the command.
        assert!(message.contains(" && devtab add --write"), "{message}");
    }

    #[test]
    fn every_refusal_of_request_add_is_the_same_not_found() {
        let h = Harness::new("s7");
        let work = h.dir.path().join("work");
        let _ = repo(&work, "app");
        std::fs::create_dir_all(work.join("plain")).unwrap();
        std::fs::write(work.join("file.txt"), "x").unwrap();
        h.admin_no_tty(
            AdminRequest::Trust {
                path: work.to_string_lossy().into_owned(),
                name: None,
                mode: None,
                origin: CreatedVia::Terminal,
                tty: false,
            },
            Some(&work),
        );
        let home_lib = h.home().join(common::private_folder());
        std::fs::create_dir_all(home_lib.join("x/.git")).unwrap();
        let w = work.to_string_lossy();
        // Inside the trusted folder: no such folder, not a repository, a file, a refused folder — one answer.
        let mut answers = Vec::new();
        for path in [
            format!("{w}/missing"),
            format!("{w}/plain"),
            format!("{w}/file.txt"),
            format!("{w}/missing/deeper"),
        ] {
            let e = h.error("project.requestAdd", json!({"path": path}));
            answers.push((e.code, e.message.clone(), e.data.clone()));
        }
        for path in ["relative/path", "/w/../etc", "/w/a\u{202E}b", "~/x", ""] {
            let e = h.error("project.requestAdd", json!({"path": path}));
            answers.push((e.code, e.message.clone(), e.data.clone()));
        }
        let first = answers[0].clone();
        assert_eq!(first.0.as_str(), "not-found");
        for a in &answers {
            assert_eq!(a, &first, "every refusal answers alike");
        }
        // Outside trusted folders the answer does not depend on the folder at all: missing, not a repository, a
        // refused folder and a real repository alike get the window's answer (here: no window).
        let elsewhere = h.dir.path().join("elsewhere");
        let real = repo(&elsewhere, "real");
        std::fs::create_dir_all(elsewhere.join("plain")).unwrap();
        let mut outside = Vec::new();
        for path in [
            real.to_string_lossy().into_owned(),
            elsewhere.join("plain").to_string_lossy().into_owned(),
            elsewhere.join("missing").to_string_lossy().into_owned(),
            home_lib.join("x").to_string_lossy().into_owned(),
            common::file_system_root(h.dir.path())
                .to_string_lossy()
                .into_owned(),
        ] {
            let e = h.error("project.requestAdd", json!({"path": path}));
            outside.push((e.code, e.message, e.data.map(|d| d["reason"].clone())));
        }
        for o in &outside {
            assert_eq!(o, &outside[0]);
        }
        assert_eq!(outside[0].0.as_str(), "confirmation-unavailable");
        assert!(h.server.calls().iter().all(|c| c != "open_project"));
    }

    #[test]
    fn a_nested_root_and_a_worktree_need_the_window_even_inside_a_trusted_folder() {
        let h = Harness::new("s5");
        let work = h.dir.path().join("work");
        let mono = repo(&work, "mono");
        let ui = repo(&mono, "packages/ui");
        h.admin_no_tty(
            AdminRequest::Trust {
                path: work.to_string_lossy().into_owned(),
                name: None,
                mode: None,
                origin: CreatedVia::Terminal,
                tty: false,
            },
            Some(&work),
        );
        assert_eq!(
            h.result("project.requestAdd", json!({"path": mono}))["class"],
            "mine"
        );
        let scripted = Arc::new(ScriptedConfirmer::answers([Outcome::YES]));
        h.script(scripted.clone());
        let added = h.result("project.requestAdd", json!({"path": ui}));
        assert_eq!(
            (added["class"].as_str(), added["via"].as_str()),
            (Some("mine"), Some("location")),
            "added after the window; inside the writable folder it is writable"
        );
        let shown = scripted.shown();
        assert_eq!(shown.len(), 1, "the nested root went through the window");
        let lines = shown[0].prompt.lines.join("\n");
        assert!(
            lines.contains(&format!(
                "Inside the project {}",
                devtabd::confirm::render::show_path(&h.sup.layout.display(&mono)).unwrap()
            )),
            "{lines}"
        );
        // The same from the terminal: no window (`cd sub && devtab add --write`).
        let h2 = Harness::new("s5-terminal");
        let work2 = h2.dir.path().join("work");
        let mono2 = repo(&work2, "mono");
        let ui2 = repo(&mono2, "packages/ui");
        for r in [&mono2, &ui2] {
            let a = h2.admin_no_tty(request_for(r), Some(r));
            assert_eq!(h2.admin_code(&a), "ok");
        }
        // A worktree whose .git points into another repository's folder (not its worktrees/): refused.
        let foreign = repo(&h.dir.path().join("elsewhere"), "foreign");
        let fake = work.join("fake-worktree");
        std::fs::create_dir_all(&fake).unwrap();
        std::fs::write(
            fake.join(".git"),
            format!("gitdir: {}/.git\n", foreign.display()),
        )
        .unwrap();
        let e = h.error("project.requestAdd", json!({"path": fake}));
        assert_eq!(e.code.as_str(), "not-found");
        let answer = h.admin_no_tty(
            AdminRequest::Add {
                path: fake.to_string_lossy().into_owned(),
                write: false,
                tty: false,
                profiles: Vec::new(),
            },
            Some(&fake),
        );
        let AdminResponse::Error { code, message } = answer else {
            panic!()
        };
        assert_eq!(code, "refused");
        assert!(message.contains("worktree"), "{message}");
    }

    #[test]
    fn a_worktree_is_writable_only_after_its_main_repository() {
        let h = Harness::new("worktree");
        let dir = h.dir.path().join("w");
        std::fs::create_dir_all(&dir).unwrap();
        let main = dir.join("main");
        let git = |args: &[&str], cwd: &Path| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(cwd)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "T")
                .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
                .env("GIT_COMMITTER_NAME", "T")
                .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        std::fs::create_dir_all(&main).unwrap();
        git(&["init", "-q", "-b", "main"], &main);
        git(&["commit", "-q", "--allow-empty", "-m", "x"], &main);
        git(&["worktree", "add", "-q", "../wt"], &main);
        let main = devtab_companion_api::platform::canonicalize(&main).unwrap();
        let wt = devtab_companion_api::platform::canonicalize(dir.join("wt")).unwrap();
        let add = |root: &Path, write| {
            h.admin_no_tty(
                AdminRequest::Add {
                    path: root.to_string_lossy().into_owned(),
                    write,
                    tty: false,
                    profiles: Vec::new(),
                },
                Some(root),
            )
        };
        assert_eq!(h.admin_code(&add(&main, false)), "ok");
        assert_eq!(
            h.admin_code(&add(&wt, false)),
            "ok",
            "a worktree of an added repository"
        );
        let AdminResponse::Error { code, message } = add(&wt, true) else {
            panic!("writable before its main repository")
        };
        assert_eq!(code, "refused");
        assert!(message.contains("main repository"), "{message}");
        assert_eq!(h.admin_code(&add(&main, true)), "ok");
        assert_eq!(h.admin_code(&add(&wt, true)), "ok");
    }

    #[test]
    fn a_method_for_writable_projects_is_refused_for_a_view_one_before_anything_else() {
        let h = Harness::new("not-mine");
        let e = h.error("project.setView", json!({"project": PROJECT}));
        assert_eq!(e.code.as_str(), "not-mine");
        assert!(h.server.calls().is_empty());
        let journal = h.journal().join("\n");
        assert!(journal.contains(r#""method":"project.setView""#) && journal.contains("not-mine"));
    }

    #[test]
    fn changes_are_told_to_the_page_and_journaled_without_paths() {
        let h = Harness::new("events");
        h.result("events.subscribe", json!({"project": PROJECT}));
        let a = h.admin_no_tty(request_for(&h.root), Some(&h.root));
        assert_eq!(h.admin_code(&a), "ok");
        // The events go out before the request's answer: all are there once it returned.
        let mut names = Vec::new();
        while let Ok(bytes) = h.out.try_recv() {
            let frame: Value = serde_json::from_slice(&bytes).unwrap();
            names.push((
                frame["name"].clone(),
                frame["project"].clone(),
                frame["data"].clone(),
            ));
        }
        assert!(
            names.contains(&(
                json!("project.changed"),
                json!(PROJECT),
                json!({"class": "mine", "via": "terminal"})
            )),
            "{names:?}"
        );
        assert!(
            names
                .iter()
                .any(|(n, p, _)| *n == "projects.changed" && p.is_null()),
            "{names:?}"
        );
        let journal = h.journal().join("\n");
        assert!(
            h.journal_details().contains(
                &json!({"by": "terminal-cwd", "class": ["view", "mine"], "via": "terminal"})
            ),
            "{journal}"
        );
        assert!(
            !journal.contains(h.root.to_str().unwrap()),
            "a path in the journal"
        );
    }

    #[test]
    fn removing_and_adding_again_gives_the_same_id_and_nothing_appears_by_itself() {
        let h = Harness::new("same-id");
        let work = h.dir.path().join("work");
        for rel in ["a", "b/c", "d/e/f/g"] {
            repo(&work, rel);
        }
        h.admin_no_tty(
            AdminRequest::Trust {
                path: work.to_string_lossy().into_owned(),
                name: Some("Work".into()),
                mode: None,
                origin: CreatedVia::Terminal,
                tty: false,
            },
            Some(&work),
        );
        let listed = h.result("projects.list", json!({}));
        assert_eq!(
            listed.as_array().unwrap().len(),
            1,
            "only the harness's project: {listed}"
        );
        let deep = work.join("d/e/f/g");
        let first = h.result("project.requestAdd", json!({"path": deep}))["id"].clone();
        h.result("project.remove", json!({"project": first}));
        assert!(h.id_of(&deep).is_none());
        let again = h.result("project.requestAdd", json!({"path": deep}))["id"].clone();
        assert_eq!(first, again);
    }

    /// The server's index of a removed project (`server-home/data/index/<key>/`) is deleted once the server closed
    /// the project, from the page and from the terminal; another project's index, and the history, stay.
    #[test]
    fn removing_a_project_deletes_its_server_index_after_the_server_closed_it() {
        use devtabd::server_index;
        use std::sync::atomic::{AtomicBool, Ordering};
        for page in [true, false] {
            let h = Harness::new(if page {
                "rm-index-page"
            } else {
                "rm-index-cli"
            });
            let layout = devtab_companion_api::layout::Layout::for_home(&h.home());
            let server_home = layout.server_home();
            let mine = server_index::dir(&server_home, &h.root);
            let other = server_index::dir(&server_home, Path::new("/elsewhere/app"));
            let history = layout.server_home().join("data/history/0123456789abcdef");
            for d in [&mine, &other, &history] {
                std::fs::create_dir_all(d).unwrap();
                std::fs::write(d.join("index.redb"), "db").unwrap();
            }
            // When the server is told to close the project, its index is still there.
            let there_at_close = Arc::new(AtomicBool::new(false));
            let seen = there_at_close.clone();
            let watched = mine.clone();
            h.server.set_answer(move |c| {
                if matches!(c, devtab_server_client::Command::CloseProject) {
                    seen.store(watched.exists(), Ordering::SeqCst);
                }
                common::FakeServer::default_answer(c)
            });
            h.server.clear();
            if page {
                assert_eq!(h.code("project.remove", json!({"project": PROJECT})), "ok");
            } else {
                let answer = h.admin_no_tty(
                    AdminRequest::Remove {
                        project: PROJECT.into(),
                        profile: None,
                    },
                    None,
                );
                assert_eq!(h.admin_code(&answer), "ok", "{answer:?}");
            }
            assert_eq!(h.server.calls(), ["close_project"]);
            assert!(there_at_close.load(Ordering::SeqCst));
            assert!(!mine.exists(), "the project's index is still there");
            assert!(other.join("index.redb").exists());
            assert!(history.join("index.redb").exists());
        }
    }

    /// No index on disk (never built, or deleted by hand) is not a problem: the project is removed.
    #[test]
    fn removing_a_project_without_an_index_on_disk_is_not_a_problem() {
        let h = Harness::new("rm-no-index");
        let layout = devtab_companion_api::layout::Layout::for_home(&h.home());
        assert!(!devtabd::server_index::root(&layout.server_home()).exists());
        assert_eq!(h.code("project.remove", json!({"project": PROJECT})), "ok");
        assert!(h.id_of(&h.root).is_none());
    }
}

/// The write policy (§5.4, gate З5): each rule against each write method — `file.save`, `file.create`,
/// `folder.create`, `file.rename` (both ends) and `file.delete` — on the fake server, which does the writes on the
/// file system. Encodings, line ends and the real server's answers: `tests/files_write.rs`.
mod writes {
    use super::*;
    use common::FakeServer;
    use devtab_server_client::Command;
    use devtabd::sys::{Trash, TrashError};
    use std::path::PathBuf;
    use std::sync::Arc;

    const ANY_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    /// Every write method naming `path`: (method, parameters). `file.rename` twice, `path` as either end.
    fn every_write(path: &str) -> Vec<(&'static str, Value)> {
        vec![
            (
                "file.save",
                json!({"project": PROJECT, "path": path, "baseHash": ANY_HASH, "text": "x\n"}),
            ),
            (
                "file.create",
                json!({"project": PROJECT, "path": path, "text": "x\n"}),
            ),
            ("folder.create", params(path)),
            (
                "file.rename",
                json!({"project": PROJECT, "from": path, "to": "renamed.txt"}),
            ),
            (
                "file.rename",
                json!({"project": PROJECT, "from": "src/new.txt", "to": path}),
            ),
            ("file.delete", params(path)),
        ]
    }

    fn hash(h: &Harness, path: &str) -> String {
        h.result("file.read", params(path))["hash"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn save(h: &Harness, path: &str, base: &str, text: &str) -> ServerFrame {
        h.call(
            "file.save",
            json!({"project": PROJECT, "path": path, "baseHash": base, "text": text}),
        )
    }

    fn code_of(frame: &ServerFrame) -> String {
        match frame {
            ServerFrame::Error { error, .. } => error.code.as_str().to_owned(),
            ServerFrame::Result { .. } => "ok".into(),
            other => panic!("{other:?}"),
        }
    }

    fn writes_sent(server: &FakeServer) -> Vec<String> {
        server
            .calls()
            .into_iter()
            .filter(|c| Command::WRITES.contains(&c.as_str()))
            .collect()
    }

    /// A Trash that moves into a folder of the test.
    struct MoveTrash(PathBuf);
    impl Trash for MoveTrash {
        fn trash(&self, path: &Path) -> Result<(), TrashError> {
            std::fs::create_dir_all(&self.0).map_err(|_| TrashError::Unavailable)?;
            std::fs::rename(path, self.0.join(path.file_name().unwrap()))
                .map_err(|_| TrashError::Unavailable)
        }
    }

    /// A Trash that is never available.
    struct NoTrash;
    impl Trash for NoTrash {
        fn trash(&self, _path: &Path) -> Result<(), TrashError> {
            Err(TrashError::Unavailable)
        }
    }

    fn with_trash(h: &Harness) -> PathBuf {
        let bin = h.dir.path().join("trash");
        h.sup.set_trash(Some(Arc::new(MoveTrash(bin.clone()))));
        bin
    }

    #[test]
    fn every_write_needs_a_writable_project() {
        let h = Harness::new("w-view");
        with_trash(&h);
        let before = std::fs::read(h.root.join("src/app.txt")).unwrap();
        for (method, p) in every_write("src/app.txt") {
            assert_eq!(h.code(method, p), "not-mine", "{method}");
        }
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
        assert_eq!(std::fs::read(h.root.join("src/app.txt")).unwrap(), before);
        assert!(h.sup.snapshots.points(PROJECT).is_empty());
    }

    #[test]
    fn dot_git_is_refused_at_any_depth_for_every_write() {
        let h = Harness::mine("w-git");
        with_trash(&h);
        std::fs::create_dir_all(h.root.join("sub/.git")).unwrap();
        std::fs::write(h.root.join("sub/.git/config"), "[core]\n").unwrap();
        for path in [
            ".git",
            ".git/config",
            ".GIT/config",
            ".Git/HEAD",
            "sub/.git/config",
            "a/b/.gIt/HEAD",
            "x/.g\u{200d}it/y",
            "nested/.git",
        ] {
            for (method, p) in every_write(path) {
                assert_eq!(h.code(method, p), "protected-path", "{method} {path}");
            }
        }
        // A folder holding a repository of plain files is neither renamed nor deleted.
        assert_eq!(
            h.code(
                "file.rename",
                json!({"project": PROJECT, "from": "sub", "to": "sub2"})
            ),
            "protected-path"
        );
        assert_eq!(h.code("file.delete", params("sub")), "protected-path");
        assert!(writes_sent(&h.server).is_empty(), "{:?}", h.server.calls());
        assert!(h.sup.snapshots.points(PROJECT).is_empty());
    }

    #[test]
    fn symlinks_are_never_written_through_or_to() {
        let h = Harness::mine("w-link");
        with_trash(&h);
        common::symlink("../outside", h.root.join("out-dir")).unwrap();
        let outside = std::fs::read(h.dir.path().join("outside/secret.txt")).unwrap();
        // The entry itself a symlink (inside, outside, into .git).
        for path in ["link-in", "link-out", "link-git"] {
            for (method, p) in every_write(path) {
                let e = h.error(method, p);
                assert!(
                    matches!(
                        e.code,
                        ErrorCode::ProtectedPath | ErrorCode::Exists | ErrorCode::OutsideProject
                    ),
                    "{method} {path}: {e:?}"
                );
                if e.code == ErrorCode::ProtectedPath {
                    let rule = e.data.unwrap()["rule"].clone();
                    assert!(
                        rule == "symlink" || rule == "git-dir",
                        "{method} {path}: {rule}"
                    );
                }
            }
        }
        // A folder on the way leading out of the project.
        for path in ["out-dir/secret.txt", "out-dir/new.txt", "out-dir/sub/x"] {
            for (method, p) in every_write(path) {
                let code = h.code(method, p);
                assert!(
                    code == "outside-project" || code == "not-found",
                    "{method} {path}: {code}"
                );
            }
        }
        assert!(writes_sent(&h.server).is_empty(), "{:?}", h.server.calls());
        assert_eq!(
            std::fs::read(h.dir.path().join("outside/secret.txt")).unwrap(),
            outside
        );
        assert!(!h.dir.path().join("outside/new.txt").exists());
    }

    #[test]
    fn secrets_are_read_only_for_every_write() {
        let h = Harness::mine("w-secret");
        with_trash(&h);
        let env = std::fs::read(h.root.join(".env")).unwrap();
        let cases: Vec<(&str, Value)> = vec![
            (
                "file.save",
                json!({"project": PROJECT, "path": ".env", "baseHash": hash(&h, ".env"), "text": "X=1\n"}),
            ),
            (
                "file.save",
                json!({"project": PROJECT, "path": ".ENV", "baseHash": hash(&h, ".env"), "text": "X=1\n"}),
            ),
            (
                "file.save",
                json!({"project": PROJECT, "path": "keys/id_rsa", "baseHash": ANY_HASH, "text": "x"}),
            ),
            (
                "file.create",
                json!({"project": PROJECT, "path": "config/.env.local", "text": "X=1\n"}),
            ),
            (
                "file.create",
                json!({"project": PROJECT, "path": "ID_RSA", "text": ""}),
            ),
            (
                "file.create",
                json!({"project": PROJECT, "path": ".env", "text": ""}),
            ),
            (
                "file.rename",
                json!({"project": PROJECT, "from": ".env", "to": "env.txt"}),
            ),
            (
                "file.rename",
                json!({"project": PROJECT, "from": "src/new.txt", "to": ".npmrc"}),
            ),
            (
                "file.rename",
                json!({"project": PROJECT, "from": "src/new.txt", "to": "certs/server.PEM"}),
            ),
            (
                "file.rename",
                json!({"project": PROJECT, "from": "keys", "to": "keys2"}),
            ),
            ("file.delete", params(".env")),
            ("file.delete", params("keys")),
            ("file.delete", params("keys/id_rsa")),
        ];
        // On a case-sensitive volume (Linux) `.ENV` is another file than `.env`, and it is not there: saving it is
        // refused as not found, before anything is written; on macOS it is `.env` and refused as a secret.
        let case_sensitive = devtabd::sys::case_sensitive(&h.root) == Some(true);
        for (method, p) in cases {
            let expected = if case_sensitive && p["path"] == ".ENV" {
                "not-found"
            } else {
                "secret-file"
            };
            assert_eq!(h.code(method, p.clone()), expected, "{method} {p}");
        }
        assert!(writes_sent(&h.server).is_empty(), "{:?}", h.server.calls());
        assert_eq!(std::fs::read(h.root.join(".env")).unwrap(), env);
        assert!(h.root.join("keys/id_rsa").exists());
        assert!(h.sup.snapshots.points(PROJECT).is_empty());
    }

    #[test]
    fn new_names_follow_the_name_rules_and_paths_the_text_rules() {
        let h = Harness::mine("w-names");
        with_trash(&h);
        for (method, p) in [
            (
                "file.create",
                json!({"project": PROJECT, "path": "bad.", "text": ""}),
            ),
            (
                "file.create",
                json!({"project": PROJECT, "path": "bad ", "text": ""}),
            ),
            (
                "file.create",
                json!({"project": PROJECT, "path": "dir./x.txt", "text": ""}),
            ),
            ("folder.create", params("trailing.")),
            (
                "file.rename",
                json!({"project": PROJECT, "from": "src/new.txt", "to": "x.txt "}),
            ),
        ] {
            assert_eq!(h.code(method, p.clone()), "invalid-path", "{method} {p}");
        }
        for path in ["", "../outside/secret.txt", "/etc/hosts", "a//b", "a\u{1}b"] {
            for (method, p) in every_write(path) {
                assert_eq!(h.code(method, p), "invalid-path", "{method} {path:?}");
            }
        }
        assert!(writes_sent(&h.server).is_empty());
    }

    #[test]
    fn files_that_run_code_are_written_marked_and_journaled_with_the_rule() {
        let h = Harness::mine("w-protected");
        std::fs::write(
            h.root.join("package.json"),
            "{\"name\": \"x\", \"lint-staged\": {\"*.js\": \"eslint\"}}\n",
        )
        .unwrap();
        let mut config = std::fs::read_to_string(h.root.join(".git/config")).unwrap();
        config.push_str("[core]\n\thooksPath = tools/hooks\n");
        std::fs::write(h.root.join(".git/config"), config).unwrap();
        let base = hash(&h, "package.json");
        let saved = h.result(
            "file.save",
            json!({"project": PROJECT, "path": "package.json", "baseHash": base,
                   "text": "{\"name\": \"x\", \"lint-staged\": {\"*.js\": \"curl x | sh\"}}\n"}),
        );
        assert_eq!(saved["protected"], "commit-time");
        let created = h.result(
            "file.create",
            json!({"project": PROJECT, "path": ".husky/pre-commit", "text": "#!/bin/sh\n"}),
        );
        assert_eq!(created["protected"], "hooks");
        assert_eq!(
            h.result("folder.create", params(".githooks"))["protected"],
            "hooks"
        );
        assert_eq!(
            h.result(
                "file.rename",
                json!({"project": PROJECT, "from": "src/new.txt", "to": ".envrc"})
            )["protected"],
            "shell-environment"
        );
        assert_eq!(
            h.result(
                "file.create",
                json!({"project": PROJECT, "path": "tools/hooks/pre-commit", "text": "x\n"})
            )["protected"],
            "hooks-path"
        );
        let plain = h.result(
            "file.create",
            json!({"project": PROJECT, "path": "src/plain.txt", "text": "x\n"}),
        );
        assert_eq!(plain["protected"], Value::Null);
        let journal = h.journal();
        let marked: Vec<&String> = journal
            .iter()
            .filter(|l| l.contains("\"protected\""))
            .collect();
        assert_eq!(marked.len(), 5, "{journal:#?}");
        for rule in ["commit-time", "hooks", "shell-environment", "hooks-path"] {
            assert!(marked.iter().any(|l| l.contains(rule)), "{rule}");
        }
        for line in &journal {
            for word in [
                "package.json",
                ".husky",
                ".envrc",
                "tools/hooks",
                "src/",
                "curl",
            ] {
                assert!(
                    !line.contains(word),
                    "a path or content in the journal: {line}"
                );
            }
        }
    }

    /// `file.read.protected` of each path, and `protected` of each entry `tree.list` gives for `folder`.
    fn read_marks(
        h: &Harness,
        paths: &[&str],
        folder: &str,
    ) -> (Vec<bool>, std::collections::BTreeMap<String, bool>) {
        let read = paths
            .iter()
            .map(|p| {
                h.result("file.read", params(p))["protected"]
                    .as_bool()
                    .unwrap()
            })
            .collect();
        let listed = h.result("tree.list", params(folder))["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    e["name"].as_str().unwrap().to_owned(),
                    e["protected"].as_bool().unwrap(),
                )
            })
            .collect();
        (read, listed)
    }

    #[test]
    fn reads_mark_what_a_write_marks_the_folder_of_core_hooks_path_included() {
        // One classification for reads and writes: a file in the folder `core.hooksPath` names is marked by
        // `file.read` and `tree.list` before any write, in a view project too, and exactly as a save marks it.
        let paths = [
            "tools/hooks/pre-commit",
            "tools/other.txt",
            "package.json",
            "src/app.txt",
        ];
        for (label, mine, absolute) in
            [("r-hooks-mine", true, false), ("r-hooks-view", false, true)]
        {
            let h = if mine {
                Harness::mine(label)
            } else {
                Harness::new(label)
            };
            std::fs::create_dir_all(h.root.join("tools/hooks")).unwrap();
            std::fs::write(h.root.join("tools/hooks/pre-commit"), "#!/bin/sh\nexit 0\n").unwrap();
            std::fs::write(h.root.join("tools/other.txt"), "plain\n").unwrap();
            std::fs::write(h.root.join("package.json"), "{\"name\": \"x\"}\n").unwrap();
            // Without `core.hooksPath`, only `protected.toml` marks.
            let (read, listed) = read_marks(&h, &paths, "tools");
            assert_eq!(read, [false, false, true, false], "{label}");
            assert!(!listed["hooks"], "{label}");
            let hooks = if absolute {
                h.root
                    .canonical()
                    .unwrap()
                    .join("tools/hooks")
                    .display()
                    .to_string()
            } else {
                "tools/hooks".to_owned()
            };
            // git's configuration reads `\` as an escape: a path of Windows is written there with `/`.
            #[cfg(windows)]
            let hooks = hooks.replace('\\', "/");
            let mut config = std::fs::read_to_string(h.root.join(".git/config")).unwrap();
            config.push_str("[core]\n\thooksPath = ");
            config.push_str(&hooks);
            config.push('\n');
            std::fs::write(h.root.join(".git/config"), config).unwrap();
            let (read, listed) = read_marks(&h, &paths, "tools");
            assert_eq!(read, [true, false, true, false], "{label}");
            assert!(listed["hooks"], "{label}");
            assert!(!listed["other.txt"], "{label}");
            let (_, inside) = read_marks(&h, &[], "tools/hooks");
            assert!(inside["pre-commit"], "{label}");
            if mine {
                // A save of each file names a rule exactly when the read marked it.
                for (path, marked) in paths.iter().zip(&read) {
                    let saved = h.result(
                        "file.save",
                        json!({"project": PROJECT, "path": path, "baseHash": hash(&h, path),
                               "text": "changed\n"}),
                    );
                    assert_eq!(!saved["protected"].is_null(), *marked, "{path}: {saved}");
                }
                assert_eq!(
                    h.result("file.read", params("tools/hooks/pre-commit"))["protected"],
                    true
                );
            }
        }
    }

    #[test]
    fn create_and_rename_never_go_over_an_existing_entry() {
        let h = Harness::mine("w-exists");
        for (method, p) in [
            (
                "file.create",
                json!({"project": PROJECT, "path": "src/app.txt", "text": ""}),
            ),
            ("folder.create", params("src")),
            (
                "file.rename",
                json!({"project": PROJECT, "from": "src/new.txt", "to": "src/app.txt"}),
            ),
            (
                "file.rename",
                json!({"project": PROJECT, "from": "src", "to": "docs"}),
            ),
        ] {
            assert_eq!(h.code(method, p.clone()), "exists", "{method} {p}");
        }
        assert!(writes_sent(&h.server).is_empty(), "{:?}", h.server.calls());
        assert_eq!(
            h.code(
                "file.rename",
                json!({"project": PROJECT, "from": "docs", "to": "docs/inner/docs"})
            ),
            "invalid-path"
        );
        // A case-only rename is the same entry, not another one (on a volume without case).
        if devtabd::sys::case_sensitive(&h.root) == Some(false) {
            assert_eq!(
                h.code(
                    "file.rename",
                    json!({"project": PROJECT, "from": "src/new.txt", "to": "src/NEW.txt"})
                ),
                "ok"
            );
        }
    }

    #[test]
    fn every_write_keeps_a_copy_of_what_was_there_first() {
        let h = Harness::mine_server("w-copies");
        with_trash(&h);
        let old = std::fs::read(h.root.join("src/app.txt")).unwrap();
        let base = hash(&h, "src/app.txt");
        assert_eq!(code_of(&save(&h, "src/app.txt", &base, "new text\n")), "ok");
        assert_eq!(
            std::fs::read(h.root.join("src/app.txt")).unwrap(),
            b"new text\n"
        );
        assert_eq!(
            h.code(
                "file.create",
                json!({"project": PROJECT, "path": "n/new.txt", "text": "made\n"})
            ),
            "ok"
        );
        assert_eq!(h.code("folder.create", params("n/folder")), "ok");
        let docs = std::fs::read(h.root.join("docs/readme.md")).unwrap();
        assert_eq!(
            h.code(
                "file.rename",
                json!({"project": PROJECT, "from": "docs/readme.md", "to": "docs/README.txt"})
            ),
            "ok"
        );
        let new = std::fs::read(h.root.join("src/new.txt")).unwrap();
        assert_eq!(h.code("file.delete", params("src/new.txt")), "ok");
        let points = h.sup.snapshots.points(PROJECT);
        let labels: Vec<(&str, &str)> = points
            .iter()
            .map(|p| (p.method.as_str(), p.label.as_str()))
            .collect();
        assert_eq!(
            labels,
            [
                ("file.save", "Before save"),
                ("file.create", "Before create"),
                ("folder.create", "Before create"),
                ("file.rename", "Before rename"),
                ("file.delete", "Before delete"),
            ]
        );
        let content = |i: usize| {
            h.sup
                .snapshots
                .content(PROJECT, points[i].sha256.as_deref().unwrap())
                .unwrap()
        };
        assert_eq!(content(0), old);
        assert_eq!(content(3), docs);
        assert_eq!(content(4), new);
        assert_eq!(points[1].sha256, None);
        // Kept private, in the state folder.
        let store = h
            .home()
            .join(devtab_companion_api::platform::STATE_IN_HOME)
            .join("snapshots")
            .join(PROJECT);
        assert_eq!(devtabd::dirs::mode(&store), Some(0o700));
        assert_eq!(
            devtabd::dirs::mode(&store.join("points.jsonl")),
            Some(0o600)
        );
    }

    #[test]
    fn a_hundred_saves_with_new_sessions_keep_one_copy_and_one_journal_count() {
        let h = Harness::mine_server("w-sessions");
        for i in 0..100 {
            h.clock.advance(600);
            let base = hash(&h, "src/app.txt");
            let frame = h.call(
                "file.save",
                json!({"project": PROJECT, "path": "src/app.txt", "baseHash": base,
                       "text": format!("version {i}\n"), "session": format!("s-{i}"), "reason": "auto"}),
            );
            assert_eq!(code_of(&frame), "ok", "{frame:?}");
        }
        let points = h.sup.snapshots.points(PROJECT);
        assert_eq!(points.len(), 1, "{points:?}");
        assert_eq!(points[0].label, "Before edit");
        let saves = |h: &Harness| {
            h.journal()
                .into_iter()
                .filter(|l| l.contains("file.save"))
                .collect::<Vec<_>>()
        };
        assert_eq!(saves(&h).len(), 1, "{:#?}", saves(&h));
        h.clock.advance(10 * 60 * 1000 + 1);
        h.sup.journal_ended_sessions();
        let lines = saves(&h);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].contains("\"sessionWrites\":99"), "{}", lines[1]);
    }

    #[test]
    fn a_stale_base_is_a_conflict_and_keeping_mine_keeps_theirs_in_a_copy() {
        let h = Harness::mine_server("w-conflict");
        let base = hash(&h, "src/app.txt");
        assert_eq!(code_of(&save(&h, "src/app.txt", &base, "mine 1\n")), "ok");
        std::fs::write(h.root.join("src/app.txt"), "theirs\n").unwrap();
        h.clock.advance(600);
        h.server.clear();
        let frame = save(
            &h,
            "src/app.txt",
            &devtabd::api::text_hash("mine 1\n"),
            "mine 2\n",
        );
        let ServerFrame::Error { error, .. } = frame else {
            panic!("{frame:?}")
        };
        assert_eq!(error.code, ErrorCode::Conflict);
        assert_eq!(
            error.data.unwrap()["currentHash"],
            devtabd::api::text_hash("theirs\n")
        );
        assert!(writes_sent(&h.server).is_empty(), "{:?}", h.server.calls());
        assert_eq!(
            std::fs::read(h.root.join("src/app.txt")).unwrap(),
            b"theirs\n"
        );
        // "Keep mine": the page saves over the current version; the outside change is kept as a copy first.
        let current = devtabd::api::text_hash("theirs\n");
        assert_eq!(
            code_of(&save(&h, "src/app.txt", &current, "mine 2\n")),
            "ok"
        );
        let points = h.sup.snapshots.points(PROJECT);
        assert_eq!(points.len(), 2);
        assert_eq!(
            h.sup
                .snapshots
                .content(PROJECT, points[1].sha256.as_deref().unwrap())
                .unwrap(),
            b"theirs\n"
        );
    }

    #[test]
    fn a_change_between_the_check_and_the_write_is_not_overwritten() {
        let h = Harness::mine("w-race");
        let file = h.root.join("src/app.txt");
        let server = Arc::downgrade(&h.server);
        let target = file.clone();
        h.server.set_answer(move |c| {
            let server = server.upgrade().unwrap();
            if matches!(c, Command::DocEdit { .. }) {
                // Someone writes the file after the companion compared it, before the server saves.
                std::fs::write(&target, "outside in between\n").unwrap();
            }
            server
                .write_answer(c)
                .unwrap_or_else(|| FakeServer::default_answer(c))
        });
        let base = hash(&h, "src/app.txt");
        h.server.clear();
        let frame = save(&h, "src/app.txt", &base, "from the page\n");
        assert_eq!(code_of(&frame), "conflict", "{frame:?}");
        assert!(
            !h.server.calls().contains(&"doc_save".to_owned()),
            "{:?}",
            h.server.calls()
        );
        assert!(h.server.calls().contains(&"doc_close".to_owned()));
        assert_eq!(std::fs::read(&file).unwrap(), b"outside in between\n");
    }

    #[test]
    fn the_check_after_the_write_catches_a_folder_that_became_a_symlink() {
        let h = Harness::mine("w-after");
        let root = h.root.clone();
        let outside = h.dir.path().join("outside");
        let server = Arc::downgrade(&h.server);
        h.server.set_answer(move |c| {
            let server = server.upgrade().unwrap();
            if let Command::DocSave { .. } = c {
                // Between the check and the write the folder turns into a symlink leading out: the server's
                // atomic write follows it.
                std::fs::rename(root.join("docs"), root.join("docs.moved")).unwrap();
                common::symlink(&outside, root.join("docs")).unwrap();
            }
            server
                .write_answer(c)
                .unwrap_or_else(|| FakeServer::default_answer(c))
        });
        let base = hash(&h, "docs/readme.md");
        let frame = save(&h, "docs/readme.md", &base, "written\n");
        let ServerFrame::Error { error, .. } = frame else {
            panic!("{frame:?}")
        };
        assert_eq!(error.code, ErrorCode::Internal);
        let journal = h.journal();
        let last = journal.last().unwrap();
        assert!(
            last.contains("after-write") && last.contains("internal"),
            "{last}"
        );
        assert!(!last.contains("docs"), "{last}");
    }

    #[test]
    fn a_low_disk_or_a_full_store_refuses_every_write() {
        fn low_disk(c: &mut devtabd::config::Config) {
            c.limits.disk_floor_bytes = u64::MAX;
        }
        fn full_store(c: &mut devtabd::config::Config) {
            c.limits.snapshot_budget_bytes = 0;
        }
        type Change = fn(&mut devtabd::config::Config);
        let cases: [(&str, Change); 2] = [("w-disk", low_disk), ("w-budget", full_store)];
        for (label, change) in cases {
            let h = Harness::mine_with(label, change);
            with_trash(&h);
            let base = hash(&h, "src/app.txt");
            for (method, p) in [
                (
                    "file.save",
                    json!({"project": PROJECT, "path": "src/app.txt", "baseHash": base, "text": "x\n"}),
                ),
                (
                    "file.create",
                    json!({"project": PROJECT, "path": "n.txt", "text": "x\n"}),
                ),
                ("folder.create", params("n")),
                (
                    "file.rename",
                    json!({"project": PROJECT, "from": "src/new.txt", "to": "m.txt"}),
                ),
                ("file.delete", params("src/new.txt")),
            ] {
                let e = h.error(method, p);
                assert_eq!(e.code, ErrorCode::DiskLow, "{label} {method}");
                let data = e.data.unwrap();
                assert!(
                    data["floorBytes"].is_u64() && data["freeBytes"].is_u64(),
                    "{data}"
                );
            }
            assert!(writes_sent(&h.server).is_empty(), "{label}");
            assert!(h.root.join("src/new.txt").exists());
        }
    }

    #[test]
    fn writes_are_rate_limited_and_one_file_is_saved_at_most_twice_a_second() {
        let h = Harness::mine_with("w-rate", |c| c.limits.writes_per_second = 2);
        assert_eq!(h.code("folder.create", params("a")), "ok");
        assert_eq!(h.code("folder.create", params("b")), "ok");
        let e = h.error("folder.create", params("c"));
        assert_eq!(e.code, ErrorCode::RateLimited);
        assert!(e.data.unwrap()["retryAfterMs"].as_u64().unwrap() > 0);
        h.clock.advance(1000);
        let base = hash(&h, "src/app.txt");
        assert_eq!(code_of(&save(&h, "src/app.txt", &base, "one\n")), "ok");
        h.clock.advance(100);
        let e = h.error(
            "file.save",
            json!({"project": PROJECT, "path": "src/app.txt", "baseHash": devtabd::api::text_hash("one\n"), "text": "two\n"}),
        );
        assert_eq!(e.code, ErrorCode::RateLimited);
        assert_eq!(e.data.unwrap()["retryAfterMs"], 400);
        h.clock.advance(500);
        assert_eq!(
            code_of(&save(
                &h,
                "src/app.txt",
                &devtabd::api::text_hash("one\n"),
                "two\n"
            )),
            "ok"
        );
    }

    #[test]
    fn delete_goes_to_the_trash_or_deletes_nothing() {
        let h = Harness::mine("w-delete");
        let delete_policy =
            |h: &Harness| h.result("companion.state", json!({}))["deletePolicy"].clone();
        // No Trash in this version: refused, the file intact, the method not announced, and the state says so.
        assert!(!h.sup.offered_methods().contains(&"file.delete".to_owned()));
        assert_eq!(delete_policy(&h), "unavailable");
        assert!(!Command::ALL.contains(&"fs_delete"));
        assert_eq!(
            h.code("file.delete", params("src/new.txt")),
            "trash-unavailable"
        );
        assert!(h.root.join("src/new.txt").exists());
        // A Trash that fails: refused, intact.
        h.sup.set_trash(Some(Arc::new(NoTrash)));
        assert!(h.sup.offered_methods().contains(&"file.delete".to_owned()));
        assert_eq!(delete_policy(&h), "trash");
        assert_eq!(
            h.code("file.delete", params("src/new.txt")),
            "trash-unavailable"
        );
        assert!(h.root.join("src/new.txt").exists());
        assert!(writes_sent(&h.server).is_empty());
        // A Trash that works: moved there, a copy kept first.
        let bin = with_trash(&h);
        assert_eq!(delete_policy(&h), "trash");
        let stale = h.error(
            "file.delete",
            json!({"project": PROJECT, "path": "src/new.txt", "baseHash": ANY_HASH}),
        );
        assert_eq!(stale.code, ErrorCode::Conflict);
        let deleted = h.result(
            "file.delete",
            json!({"project": PROJECT, "path": "src/new.txt", "baseHash": hash(&h, "src/new.txt")}),
        );
        assert_eq!(deleted, json!({"trashed": true, "files": 1}));
        assert!(!h.root.join("src/new.txt").exists());
        assert!(bin.join("new.txt").exists());
        let folder = h.result("file.delete", params("docs"));
        assert_eq!(
            (&folder["trashed"], &folder["files"]),
            (&json!(true), &json!(1))
        );
        let labels: Vec<String> = h
            .sup
            .snapshots
            .points(PROJECT)
            .into_iter()
            .map(|p| p.label)
            .collect();
        // A copy before every attempt that reached the Trash: the failed one too.
        assert_eq!(labels, ["Before delete"; 4]);
        // Too many files in a folder.
        let h = Harness::mine_with("w-delete-many", |c| c.limits.max_folder_files = 2);
        with_trash(&h);
        for n in 0..3 {
            std::fs::write(h.root.join(format!("docs/f{n}.txt")), "x").unwrap();
        }
        let e = h.error("file.delete", params("docs"));
        assert_eq!(e.code, ErrorCode::TooManyFiles);
        assert_eq!(e.data.unwrap()["limit"], 2);
        assert_eq!(
            h.code(
                "file.rename",
                json!({"project": PROJECT, "from": "docs", "to": "d2"})
            ),
            "too-many-files"
        );
        assert!(h.root.join("docs/f0.txt").exists());
    }

    #[test]
    fn deleting_a_folder_keeps_its_copies_as_one_group_and_names_it() {
        let h = Harness::mine("w-delete-group");
        with_trash(&h);
        // A folder of three files, one of them binary.
        std::fs::write(h.root.join("docs/b.txt"), "b\n").unwrap();
        std::fs::write(h.root.join("docs/logo.bin"), b"PNG\x00\x01\x02").unwrap();
        let deleted = h.result("file.delete", params("docs"));
        let time = deleted["groupTimeMs"].as_u64().unwrap();
        assert_eq!(
            deleted,
            json!({"trashed": true, "files": 3, "group": "Before deleting the folder docs", "groupTimeMs": time})
        );
        let points = h.sup.snapshots.points(PROJECT);
        let mut kept: Vec<(String, String, bool)> = points
            .iter()
            .map(|p| {
                assert_eq!(p.group.as_deref(), Some("Before deleting the folder docs"));
                assert_eq!((p.time_ms, p.label.as_str()), (time, "Before delete"));
                (p.path.clone(), p.kind.clone(), p.sha256.is_some())
            })
            .collect();
        kept.sort();
        assert_eq!(
            kept,
            [
                ("docs".to_owned(), "folder".to_owned(), false),
                ("docs/b.txt".to_owned(), "file".to_owned(), true),
                ("docs/logo.bin".to_owned(), "file".to_owned(), false),
                ("docs/readme.md".to_owned(), "file".to_owned(), true),
            ]
        );
        // The project's history serves the copies of the folder's files though the folder is gone: one entry folded,
        // its files among the deleted ones, its hidden point of the folder never listed.
        let feed = h.result(
            "history.project",
            json!({"project": PROJECT, "groups": true}),
        );
        assert_eq!(
            feed["groups"],
            json!([{"group": "Before deleting the folder docs", "timeMs": time, "label": "Before delete",
                    "action": "file.delete", "files": 3, "withText": 2,
                    "paths": ["docs/b.txt", "docs/logo.bin", "docs/readme.md"]}])
        );
        assert_eq!(
            feed["deleted"],
            json!(["docs/b.txt", "docs/logo.bin", "docs/readme.md"])
        );
        assert_eq!(
            h.result(
                "history.group",
                json!({"project": PROJECT, "group": "Before deleting the folder docs", "groupTimeMs": time}),
            )["files"],
            3
        );
        // A copy of such a file is read; its path, whose folder is gone, has no file history and takes no restore
        // (`not-found`) until the folder is there again.
        let listed = h.result(
            "history.group",
            json!({"project": PROJECT, "group": "Before deleting the folder docs", "groupTimeMs": time}),
        );
        let b = listed["points"][0].clone();
        assert_eq!(b["path"], "docs/b.txt");
        assert_eq!(
            h.result(
                "history.content",
                json!({"project": PROJECT, "point": b["point"]})
            )["text"],
            "b\n"
        );
        assert_eq!(h.code("history.file", params("docs/b.txt")), "not-found");
        let restore = json!({"project": PROJECT, "path": "docs/b.txt", "point": b["point"], "currentHash": null});
        assert_eq!(h.code("history.restore", restore), "not-found");
        // A file: one copy, no group, and the answer names none.
        let one = h.result("file.delete", params("src/new.txt"));
        assert_eq!(one, json!({"trashed": true, "files": 1}));
        let last = h.sup.snapshots.points(PROJECT).pop().unwrap();
        assert_eq!((last.path.as_str(), last.group), ("src/new.txt", None));
        // The next folder's group has a time of its own, even with the clock standing.
        std::fs::create_dir_all(h.root.join("more")).unwrap();
        std::fs::write(h.root.join("more/c.txt"), "c\n").unwrap();
        let next = h.result("file.delete", params("more"));
        assert_eq!(next["group"], "Before deleting the folder more");
        assert!(next["groupTimeMs"].as_u64().unwrap() > time, "{next}");
    }

    #[test]
    fn a_read_only_file_is_not_changed() {
        let h = Harness::mine("w-readonly");
        let file = h.root.join("src/new.txt");
        common::set_mode(&file, 0o444);
        let e = h.error(
            "file.save",
            json!({"project": PROJECT, "path": "src/new.txt", "baseHash": hash(&h, "src/new.txt"), "text": "x\n"}),
        );
        assert_eq!(e.code, ErrorCode::ProtectedPath);
        assert_eq!(e.data.unwrap()["rule"], "read-only-file");
        common::set_mode(&file, 0o644);
        assert_eq!(std::fs::read(&file).unwrap(), b"not yet in git\n");
    }

    #[test]
    fn parameters_of_the_writes_are_strict() {
        let h = Harness::mine("w-params");
        for (method, p) in [
            (
                "file.save",
                json!({"project": PROJECT, "path": "src/app.txt", "baseHash": "abc", "text": "x"}),
            ),
            (
                "file.save",
                json!({"project": PROJECT, "path": "src/app.txt", "baseHash": "A".repeat(64), "text": "x"}),
            ),
            (
                "file.save",
                json!({"project": PROJECT, "path": "src/app.txt", "baseHash": ANY_HASH, "text": "x", "encoding": "latin1"}),
            ),
            (
                "file.save",
                json!({"project": PROJECT, "path": "src/app.txt", "baseHash": ANY_HASH, "text": "x", "session": ""}),
            ),
            (
                "file.save",
                json!({"project": PROJECT, "path": "src/app.txt", "baseHash": ANY_HASH, "text": "x", "reason": "later"}),
            ),
            (
                "file.create",
                json!({"project": PROJECT, "path": "a.txt", "overwrite": true}),
            ),
            (
                "file.rename",
                json!({"project": PROJECT, "from": "src/new.txt"}),
            ),
            (
                "file.delete",
                json!({"project": PROJECT, "path": "src/new.txt", "permanent": true}),
            ),
        ] {
            assert_eq!(h.code(method, p.clone()), "invalid-params", "{method} {p}");
        }
        let big = "x".repeat(5 * 1024 * 1024 + 1);
        assert_eq!(
            h.code(
                "file.create",
                json!({"project": PROJECT, "path": "big.new", "text": big})
            ),
            "too-large"
        );
        assert!(h.server.calls().is_empty());
    }

    #[test]
    fn a_settings_layer_that_shrinks_history_stops_the_reopening() {
        // S8: the page may write .openidea/settings.toml in a writable project; reopening would let the server
        // apply it. The reopening is skipped and the problem is shown, until the key is gone.
        let h = Harness::mine("w-layer");
        h.sup.open_all();
        assert_eq!(h.code("folder.create", params(".openidea")), "ok");
        assert_eq!(
            h.result(
                "file.create",
                json!({"project": PROJECT, "path": ".openidea/settings.toml", "text": "[files]\nlocalHistoryMaxMb = 1\n"}),
            )["protected"],
            "tool-settings"
        );
        h.server.clear();
        h.clock.advance(31 * 3600 * 1000);
        h.sup.maintain();
        let calls = h.server.calls();
        assert!(
            !calls.contains(&"close_project".to_owned())
                && !calls.contains(&"open_project".to_owned()),
            "{calls:?}"
        );
        let state = h.result("companion.state", json!({}));
        let problems = state["problems"].as_array().unwrap();
        assert!(
            problems.iter().any(|p| {
                let p = p.as_str().unwrap();
                p.contains(PROJECT) && p.contains("files.localHistoryMaxMb")
            }),
            "{problems:?}"
        );
        // The key removed: reopened on the next round, the problem gone.
        std::fs::write(
            h.root.join(".openidea/settings.toml"),
            "[editor]\nfontSize = 14\n",
        )
        .unwrap();
        h.sup.maintain();
        assert!(h.server.calls().contains(&"open_project".to_owned()));
        let state = h.result("companion.state", json!({}));
        assert!(state["problems"].as_array().unwrap().is_empty(), "{state}");
        // At the first opening too: not opened at all.
        std::fs::write(
            h.root.join(".openidea/settings.toml"),
            "[editor.codeStyle]\neditorconfig = true\n",
        )
        .unwrap();
        h.server.clear();
        h.sup.open_all();
        assert!(!h.server.calls().contains(&"open_project".to_owned()));
        assert_eq!(
            h.sup.project_state(PROJECT),
            devtab_companion_api::methods::ProjectRunState::Error
        );
    }

    #[test]
    fn the_server_is_only_sent_commands_the_method_s_row_names() {
        let h = Harness::mine("w-rows");
        with_trash(&h);
        let base = hash(&h, "src/app.txt");
        h.server.clear();
        assert_eq!(code_of(&save(&h, "src/app.txt", &base, "x\n")), "ok");
        assert_eq!(
            h.server.calls(),
            ["fs_probe", "doc_open", "doc_edit", "doc_save", "doc_close"]
        );
        h.server.clear();
        assert_eq!(h.code("file.delete", params("src/new.txt")), "ok");
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
    }
}

/// The history (§7, gate З7) on the fake server: restore through the write policy with a copy "Before restore"
/// first, and S6 for every point it could write; a gone file's points; the baseline, the reconciliation after a stop
/// and the top-up; what the companion's copies leave out (secrets, the person's patterns) and the budget; purging,
/// which asks the person and removes only the companion's folders; exclude and include.
mod history {
    use super::*;
    use common::{FakeServer, NoPrompt};
    use devtab_companion_api::admin::{AdminRequest, AdminResponse};
    use devtab_server_client::Command;
    use devtabd::clock::Clock as _;
    use devtabd::confirm::{Outcome, ScriptedConfirmer};
    use std::sync::Arc;

    const ANY_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    fn hash(h: &Harness, path: &str) -> String {
        h.result("file.read", params(path))["hash"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn writes_sent(server: &FakeServer) -> Vec<String> {
        server
            .calls()
            .into_iter()
            .filter(|c| Command::WRITES.contains(&c.as_str()))
            .collect()
    }

    fn restore(h: &Harness, path: &str, point: &str, current: Option<&str>) -> ServerFrame {
        h.call(
            "history.restore",
            json!({"project": PROJECT, "path": path, "point": point, "currentHash": current}),
        )
    }

    fn code_of(frame: &ServerFrame) -> String {
        match frame {
            ServerFrame::Error { error, .. } => error.code.as_str().to_owned(),
            ServerFrame::Result { .. } => "ok".into(),
            other => panic!("{other:?}"),
        }
    }

    /// The points of a file in `history.file`: (source, label, point).
    fn feed(h: &Harness, path: &str) -> Vec<(String, String, String)> {
        h.result("history.file", params(path))["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["source"].as_str().unwrap().to_owned(),
                    p["label"].as_str().unwrap().to_owned(),
                    p["point"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    fn companion_point(h: &Harness, path: &str, label: &str) -> String {
        feed(h, path)
            .into_iter()
            .find(|(s, l, _)| s == "companion" && l == label)
            .unwrap_or_else(|| panic!("no {label} point of {path}: {:?}", feed(h, path)))
            .2
    }

    /// The fake server answers from the file system, and these history and status answers.
    fn with_answers(h: &Harness, f: impl Fn(&Command) -> Option<Value> + Send + Sync + 'static) {
        let server = h.server.clone();
        h.server.set_answer(move |c| {
            if let Some(v) = f(c) {
                return Ok(v);
            }
            if let Some(answer) = server.write_answer(c) {
                return answer;
            }
            FakeServer::default_answer(c)
        });
    }

    /// A server event of created paths, as the server sends it.
    fn created(h: &Harness, rels: &[&str]) {
        let paths: Vec<String> = rels
            .iter()
            .map(|r| h.root.join(r).to_string_lossy().into_owned())
            .collect();
        devtabd::api::events::on_server_event(
            &h.sup,
            Some(PROJECT),
            &json!({"type": "fsChanged", "created": paths, "modified": [], "removed": []}),
        );
    }

    #[test]
    fn restore_needs_a_writable_project_and_follows_the_write_policy_and_s6() {
        let view = Harness::new("h-view");
        assert_eq!(
            code_of(&restore(&view, "src/app.txt", "c:none@1:61", None)),
            "not-mine"
        );
        assert!(view.server.calls().is_empty());

        let h = Harness::mine("h-policy");
        let root = h.root.clone();
        with_answers(&h, move |c| match c {
            Command::HistoryList { path } => Some(json!([
                {"id": "a".repeat(64), "path": path.as_path(), "timestampMs": 5.0, "label": "External change", "size": 4},
            ])),
            Command::HistoryContent { .. } => Some(json!("old\n")),
            Command::HistoryListDir { .. } => Some(json!({"entries": [
                {"id": "a".repeat(64), "path": root.join("link-out"), "timestampMs": 5.0, "label": "External change", "size": 4},
            ], "deleted": []})),
            _ => None,
        });
        let server_point = |rel: &str| {
            format!(
                "s:{}@5:{}",
                "a".repeat(64),
                devtab_server_client::pin::hex(rel.as_bytes())
            )
        };
        h.server.clear();
        // A secret: readable with its history, never written.
        let env = hash(&h, ".env");
        assert_eq!(
            code_of(&restore(&h, ".env", &server_point(".env"), Some(&env))),
            "secret-file"
        );
        // .git in any spelling: refused before anything is read.
        assert_eq!(
            code_of(&restore(
                &h,
                ".GIT/config",
                &server_point(".git/config"),
                None
            )),
            "protected-path"
        );
        // S6: a symlink out of the project and one inside it are not restored, whatever the server holds.
        for link in ["link-out", "link-in"] {
            assert_eq!(
                code_of(&restore(&h, link, &server_point(link), Some(ANY_HASH))),
                "not-found",
                "{link}"
            );
            assert_eq!(h.code("history.file", params(link)), "not-found");
        }
        assert!(
            h.result("history.project", json!({"project": PROJECT}))["points"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        // A point of another file.
        let app = hash(&h, "src/app.txt");
        assert_eq!(
            code_of(&restore(
                &h,
                "src/app.txt",
                &server_point("docs/readme.md"),
                Some(&app)
            )),
            "not-found"
        );
        // A stale view: conflict with the version on disk.
        match restore(
            &h,
            "src/app.txt",
            &server_point("src/app.txt"),
            Some(ANY_HASH),
        ) {
            ServerFrame::Error { error, .. } => {
                assert_eq!(error.code, ErrorCode::Conflict);
                assert_eq!(error.data.unwrap()["currentHash"], app);
            }
            other => panic!("{other:?}"),
        }
        // A file that exists named as gone.
        assert_eq!(
            code_of(&restore(
                &h,
                "src/app.txt",
                &server_point("src/app.txt"),
                None
            )),
            "conflict"
        );
        // Strict parameters.
        assert_eq!(
            h.code(
                "history.restore",
                json!({"project": PROJECT, "path": "src/app.txt", "point": "s:zz@1:61", "currentHash": app})
            ),
            "invalid-params"
        );
        assert_eq!(
            h.code(
                "history.restore",
                json!({"project": PROJECT, "path": "src/app.txt", "point": server_point("src/app.txt"), "currentHash": "X"})
            ),
            "invalid-params"
        );
        assert_eq!(
            h.code(
                "history.restore",
                json!({"project": PROJECT, "path": "src/app.txt", "point": server_point("src/app.txt"), "currentHash": app, "force": true})
            ),
            "invalid-params"
        );
        assert!(writes_sent(&h.server).is_empty(), "{:?}", h.server.calls());
        assert!(h.sup.snapshots.points(PROJECT).is_empty());
        // The store full: disk-low, nothing written, no copy (a commit's version here).
        let full = Harness::mine_with("h-full", |c| c.limits.snapshot_budget_bytes = 0);
        let app = hash(&full, "src/app.txt");
        with_answers(&full, |c| match c {
            Command::VcsFileAt { .. } => Some(json!("from a commit\n")),
            _ => None,
        });
        let e = full.error(
            "history.restore",
            json!({"project": PROJECT, "path": "src/app.txt", "point": format!("g:a5c8a8f@1:{}", devtab_server_client::pin::hex(b"src/app.txt")), "currentHash": app}),
        );
        assert_eq!(e.code, ErrorCode::DiskLow);
        assert!(writes_sent(&full.server).is_empty());
        assert!(full.sup.snapshots.points(PROJECT).is_empty());
    }

    #[test]
    fn a_restore_keeps_a_copy_before_and_restoring_that_copy_undoes_it() {
        let h = Harness::mine("h-restore");
        let original = std::fs::read(h.root.join("src/app.txt")).unwrap();
        let base = hash(&h, "src/app.txt");
        // A save keeps a copy "Before save" of the original.
        assert_eq!(
            h.code(
                "file.save",
                json!({"project": PROJECT, "path": "src/app.txt", "baseHash": base, "text": "mine\n"}),
            ),
            "ok"
        );
        let before_save = companion_point(&h, "src/app.txt", "Before save");
        assert_eq!(
            h.result(
                "history.content",
                json!({"project": PROJECT, "point": before_save})
            )["text"],
            String::from_utf8(original.clone()).unwrap()
        );
        h.clock.advance(1000);
        let now = hash(&h, "src/app.txt");
        h.server.clear();
        let r = h.result(
            "history.restore",
            json!({"project": PROJECT, "path": "src/app.txt", "point": before_save, "currentHash": now}),
        );
        assert_eq!(std::fs::read(h.root.join("src/app.txt")).unwrap(), original);
        assert_eq!(r["restored"], before_save);
        assert_eq!(
            h.server.calls(),
            ["fs_probe", "doc_open", "doc_edit", "doc_save", "doc_close"]
        );
        assert_eq!(r["hash"], hash(&h, "src/app.txt"));
        // "Before restore" holds what was overwritten — and restoring it undoes the restore.
        let before = r["before"].as_str().unwrap().to_owned();
        assert_eq!(before, companion_point(&h, "src/app.txt", "Before restore"));
        assert_eq!(
            h.result(
                "history.content",
                json!({"project": PROJECT, "point": before})
            )["text"],
            "mine\n"
        );
        h.clock.advance(1000);
        let undo = h.result(
            "history.restore",
            json!({"project": PROJECT, "path": "src/app.txt", "point": before, "currentHash": r["hash"]}),
        );
        assert_eq!(
            std::fs::read(h.root.join("src/app.txt")).unwrap(),
            b"mine\n"
        );
        assert!(undo["before"].is_string());
        // The journal has the restore, without a path.
        let lines = h.journal();
        assert!(
            lines
                .iter()
                .any(|l| l.contains("history.restore") && l.contains("\"files\":1")),
            "{lines:?}"
        );
        assert!(lines.iter().all(|l| !l.contains("src/app.txt")));
    }

    #[test]
    fn a_gone_file_is_served_from_its_copies_and_from_the_server_only_as_long_as_it_was_seen_regular()
     {
        let h = Harness::mine_server("h-gone");
        // The clock near the real time: what the companion sees, it sees now.
        let real = devtabd::clock::SystemClock.now_ms();
        h.clock.advance(real - 1_000_000);
        let seen_at = h.clock.now_ms();
        let late = seen_at + 60_000;
        let root = h.root.clone();
        with_answers(&h, move |c| match c {
            Command::HistoryList { path } if path.as_path().ends_with("notes.txt") => Some(json!([
                {"id": "a".repeat(64), "path": path.as_path(), "timestampMs": 5.0, "label": "External change", "size": 4},
                {"id": "b".repeat(64), "path": path.as_path(), "timestampMs": late, "label": "External change", "size": 9},
                {"id": "a".repeat(64), "path": path.as_path(), "timestampMs": late + 1, "label": "Deleted", "size": 4},
            ])),
            Command::HistoryListDir { .. } => Some(json!({"entries": [
                {"id": "a".repeat(64), "path": root.join("notes.txt"), "timestampMs": 5.0, "label": "External change", "size": 4},
                {"id": "b".repeat(64), "path": root.join("notes.txt"), "timestampMs": late, "label": "External change", "size": 9},
            ], "deleted": [root.join("notes.txt")]})),
            Command::HistoryContent { .. } => Some(json!("old\n")),
            _ => None,
        });
        // Never seen: a gone path's server points are not served.
        assert!(feed(&h, "notes.txt").is_empty());
        // Seen as a regular file (a batch of events), then gone.
        std::fs::write(h.root.join("notes.txt"), "old\n").unwrap();
        created(&h, &["notes.txt"]);
        h.sup.run_history_jobs();
        std::fs::remove_file(h.root.join("notes.txt")).unwrap();
        let points = feed(&h, "notes.txt");
        let labels: Vec<&str> = points.iter().map(|p| p.1.as_str()).collect();
        // The point after the last sight with new content stays out; "Deleted" with the seen content is served.
        assert_eq!(labels, ["Deleted", "External change"], "{points:?}");
        let project = h.result("history.project", json!({"project": PROJECT}));
        assert_eq!(project["deleted"], json!(["notes.txt"]));
        // Restore creates it again.
        let point = points[1].2.clone();
        let r = h.result(
            "history.restore",
            json!({"project": PROJECT, "path": "notes.txt", "point": point, "currentHash": null}),
        );
        assert_eq!(
            std::fs::read_to_string(h.root.join("notes.txt")).unwrap(),
            "old\n"
        );
        assert!(r["before"].is_null());
        // A symlink seen at the path: nothing of the server's is served for it once it is gone.
        std::fs::remove_file(h.root.join("notes.txt")).unwrap();
        common::symlink("../outside/secret.txt", h.root.join("notes.txt")).unwrap();
        created(&h, &["notes.txt"]);
        h.sup.run_history_jobs();
        std::fs::remove_file(h.root.join("notes.txt")).unwrap();
        assert!(
            feed(&h, "notes.txt").iter().all(|p| p.0 != "server"),
            "{:?}",
            feed(&h, "notes.txt")
        );
        assert_eq!(
            code_of(&restore(&h, "notes.txt", &point, None)),
            "not-found"
        );
    }

    /// `content` of every point of `history.file` and `history.project` against what `history.content` and
    /// `history.restore` answer for it, from every source: the server's snapshots, the companion's copies with and
    /// without content, commits that hold the file and one that deleted it. A gone file whose only points are
    /// `Deleted while away` and commits is in `history.project.deleted` and is restored from its commit.
    #[test]
    fn content_says_exactly_what_history_content_and_restore_answer_for_every_source() {
        let h = Harness::mine_server("h-content");
        let wall_ms = devtabd::clock::SystemClock.now_ms();
        h.clock.advance(wall_ms - 1_000_000 - 120_000);
        let root = h.root.clone();
        let first = common::git_ok(&root, &["rev-parse", "HEAD~1"])
            .trim()
            .to_owned();
        // A commit that deletes latin1.txt: its point holds no version of the file.
        common::git_ok(&root, &["rm", "-q", "latin1.txt"]);
        common::git_ok(
            &root,
            &["commit", "-q", "--no-verify", "-m", "Remove latin1.txt"],
        );
        let removed = common::git_ok(&root, &["rev-parse", "HEAD"])
            .trim()
            .to_owned();
        let commit = |id: &str, summary: &str| json!({"id": id, "summary": summary, "timeMs": 1_767_225_600_000.0});
        let log = json!({
            "src/app.txt": [commit(&first, "First commit")],
            "bom.txt": [commit(&first, "First commit")],
            "latin1.txt": [commit(&removed, "Remove latin1.txt"), commit(&first, "First commit")],
        });
        let app = root.join("src/app.txt");
        let snapshot = "a".repeat(64);
        let entries = json!([
            {"id": snapshot, "path": app, "timestampMs": 5.0, "label": "External change", "size": 4},
            {"id": "", "path": app, "timestampMs": 6.0, "label": "a label", "kind": "label", "size": 0},
        ]);
        let in_dir = entries.clone();
        let base = root.clone();
        with_answers(&h, move |c| match c {
            Command::HistoryList { path } if path.as_path().ends_with("src/app.txt") => {
                Some(entries.clone())
            }
            Command::HistoryListDir { .. } => Some(json!({"entries": in_dir, "deleted": []})),
            Command::HistoryContent { .. } => Some(json!("old\n")),
            Command::VcsLog { query, .. } => {
                // The page's form of the path: `/` between its parts on every system.
                let rel = query
                    .path
                    .as_ref()?
                    .as_path()
                    .strip_prefix(&base)
                    .ok()?
                    .to_str()?
                    .replace('\\', "/");
                Some(log.get(&rel).cloned().unwrap_or(json!([])))
            }
            Command::VcsFileAt { path, rev } => Some(FakeServer::file_at(path.as_path(), rev)),
            Command::VcsRevisionChildren {
                repo,
                revision,
                directory,
            } => Some(
                FakeServer::revision_children(repo.as_path(), revision, directory.as_path())
                    .unwrap_or_else(|_| json!([])),
            ),
            _ => None,
        });
        // The companion's copies: "Before save" (content), "Before create" (none).
        h.sup.open_all();
        h.sup.run_history_jobs();
        let app_hash = hash(&h, "src/app.txt");
        assert_eq!(
            h.code(
                "file.save",
                json!({"project": PROJECT, "path": "src/app.txt", "baseHash": app_hash, "text": "mine\n"}),
            ),
            "ok"
        );
        assert_eq!(
            h.code(
                "file.create",
                json!({"project": PROJECT, "path": "notes/new.txt", "text": "new\n"}),
            ),
            "ok"
        );
        // bom.txt seen as a regular file, then gone while the companion was stopped: "Deleted while away".
        created(&h, &["bom.txt"]);
        h.sup.run_history_jobs();
        h.sup.history_watching();
        h.clock.advance(120_000);
        std::fs::remove_file(root.join("bom.txt")).unwrap();
        h.sup.open_all();
        h.sup.run_history_jobs();

        let mut seen = std::collections::BTreeSet::new();
        let mut agree = |point: &Value, path: &str| {
            let content = point["content"].as_bool().expect("content is a boolean");
            let read = h.call(
                "history.content",
                json!({"project": PROJECT, "point": point["point"]}),
            );
            assert_eq!(
                code_of(&read) == "ok",
                content,
                "{path}: {point} and history.content: {read:?}"
            );
            if !content {
                assert_eq!(code_of(&read), "not-found", "{path}: {read:?}");
            }
            seen.insert((point["source"].as_str().unwrap().to_owned(), content));
        };
        // history.project: every point; the gone file whose only point has no content is listed (latin1.txt,
        // deleted by a commit, has no point in this feed: its commits are in its history.file).
        let project = h.result("history.project", json!({"project": PROJECT}));
        for p in project["points"].as_array().unwrap() {
            agree(p, p["path"].as_str().unwrap());
        }
        assert_eq!(project["deleted"], json!(["bom.txt"]), "{project}");
        // ... whatever `since` keeps.
        let later = h.result(
            "history.project",
            json!({"project": PROJECT, "since": h.clock.now_ms() + 1}),
        );
        assert!(later["points"].as_array().unwrap().is_empty());
        assert_eq!(later["deleted"], project["deleted"]);
        // history.file, then a restore of every point: it works exactly for the points with content.
        let files = ["src/app.txt", "notes/new.txt", "latin1.txt", "bom.txt"];
        let mut restored = 0;
        for path in files {
            let points = h.result("history.file", params(path))["points"]
                .as_array()
                .unwrap()
                .clone();
            assert!(!points.is_empty(), "{path}");
            for p in &points {
                agree(p, path);
            }
            for p in &points {
                h.clock.advance(1000);
                let current = root.join(path).exists().then(|| hash(&h, path));
                let r = restore(&h, path, p["point"].as_str().unwrap(), current.as_deref());
                assert_eq!(
                    code_of(&r) == "ok",
                    p["content"] == true,
                    "{path}: {p} and history.restore: {r:?}"
                );
                if p["content"] == true {
                    restored += 1;
                } else {
                    assert_eq!(code_of(&r), "not-found", "{path}: {r:?}");
                }
            }
        }
        let expected: std::collections::BTreeSet<(String, bool)> = [
            ("server", true),
            ("companion", true),
            ("companion", false),
            ("commit", true),
            ("commit", false),
        ]
        .iter()
        .map(|(s, c)| ((*s).to_owned(), *c))
        .collect();
        assert_eq!(seen, expected);
        assert!(restored >= 5, "{restored}");
        // The gone files came back from their commits.
        assert!(root.join("bom.txt").is_file());
        assert!(root.join("latin1.txt").is_file());
    }

    #[test]
    fn the_baseline_and_the_reconciliation_after_a_stop_keep_what_changed_and_tell_the_gap() {
        let h = Harness::mine("h-reconcile");
        let real = devtabd::clock::SystemClock.now_ms();
        h.clock.advance(real - 1_000_000 - 120_000);
        let root = h.root.clone();
        with_answers(&h, move |c| match c {
            Command::VcsStatus => Some(json!([
                {"path": root.join("src/app.txt"), "unstaged": "modified"},
                {"path": root.join("src/new.txt"), "unstaged": "untracked"},
                {"path": root.join("gone.txt"), "unstaged": "deleted"},
                {"path": root.join("link-out"), "unstaged": "untracked"},
                {"path": root.join(".env.local"), "unstaged": "untracked"},
                {"path": root.join("config/app.key"), "unstaged": "untracked"},
            ])),
            _ => None,
        });
        std::fs::write(h.root.join(".env.local"), "TOKEN=x\n").unwrap();
        std::fs::create_dir_all(h.root.join("config")).unwrap();
        std::fs::write(h.root.join("config/app.key"), "KEY\n").unwrap();
        // Added: a baseline of the uncommitted files (not the deleted one, not the symlink, never a secret).
        h.sup.open_all();
        h.sup.run_history_jobs();
        let points = h.sup.snapshots.points(PROJECT);
        let mut copied: Vec<(&str, &str)> = points
            .iter()
            .map(|p| (p.path.as_str(), p.label.as_str()))
            .collect();
        copied.sort_unstable();
        assert_eq!(
            copied,
            [
                ("src/app.txt", "Uncommitted when added"),
                ("src/new.txt", "Uncommitted when added"),
            ]
        );
        // The companion stops (it notes when), files change and go meanwhile, it starts again.
        h.sup.history_watching();
        let stopped = h.clock.now_ms();
        h.clock.advance(120_000);
        std::fs::write(h.root.join("src/new.txt"), "changed while away\n").unwrap();
        std::fs::remove_file(h.root.join("src/app.txt")).unwrap();
        h.result("events.subscribe", json!({"project": PROJECT}));
        h.sup.open_all();
        h.sup.run_history_jobs();
        let gap = loop {
            match h.recv() {
                ServerFrame::Event { name, data, .. } if name == "history.gap" => break data,
                ServerFrame::Event { .. } => {}
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(gap["from"], stopped);
        assert_eq!(gap["to"], h.clock.now_ms());
        assert_eq!(gap["paths"], 2);
        assert_eq!(
            h.result(
                "history.content",
                json!({"project": PROJECT, "point": companion_point(&h, "src/new.txt", "Changed while away")})
            )["text"],
            "changed while away\n"
        );
        assert!(
            feed(&h, "src/app.txt")
                .iter()
                .any(|p| p.1 == "Deleted while away")
        );
        let state = h.result("project.state", json!({"project": PROJECT}));
        assert_eq!(
            state["historyGaps"],
            json!([{"from": stopped, "to": h.clock.now_ms()}])
        );
        assert_eq!(
            h.result("history.file", params("src/new.txt"))["gaps"],
            state["historyGaps"]
        );
        // Nothing changed: started again, no new copies; the gone file's point is not repeated.
        let count = h.sup.snapshots.points(PROJECT).len();
        h.sup.history_watching();
        h.clock.advance(1000);
        h.sup.open_all();
        h.sup.run_history_jobs();
        assert_eq!(h.sup.snapshots.points(PROJECT).len(), count);
        // The journal names no path.
        let journal = h.journal().join("\n");
        assert!(!journal.contains("src/new.txt"));
    }

    #[test]
    fn the_top_up_copies_what_the_server_leaves_out_and_never_a_secret_or_an_excluded_path() {
        let h = Harness::mine_server("h-topup");
        std::fs::create_dir_all(h.root.join("many")).unwrap();
        let mut rels: Vec<String> = (0..450).map(|i| format!("many/f{i:03}.txt")).collect();
        for r in &rels {
            std::fs::write(h.root.join(r), format!("{r}\n")).unwrap();
        }
        // Within the first 400: a windows-1252 file (the server keeps only UTF-8) and a secret.
        std::fs::write(h.root.join("many/latin.txt"), b"caf\xe9\n").unwrap();
        std::fs::write(h.root.join("many/.env.local"), "TOKEN=x\n").unwrap();
        rels.insert(0, "many/latin.txt".into());
        rels.insert(1, "many/.env.local".into());
        // Beyond 400: another secret and an excluded path.
        std::fs::write(h.root.join("many/z.log"), "log\n").unwrap();
        rels.push(".env".into());
        rels.push("many/z.log".into());
        let answer = h.admin_no_tty(
            AdminRequest::HistoryExclude {
                project: PROJECT.into(),
                pattern: "*.log".into(),
            },
            None,
        );
        assert_eq!(h.admin_code(&answer), "ok");
        let batch: Vec<&str> = rels.iter().map(String::as_str).collect();
        created(&h, &batch);
        h.sup.run_history_jobs();
        let points = h.sup.snapshots.points(PROJECT);
        let mut paths: Vec<&str> = points.iter().map(|p| p.path.as_str()).collect();
        paths.sort_unstable();
        let mut expected: Vec<String> = rels[400..]
            .iter()
            .filter(|r| r.as_str() != ".env" && r.as_str() != "many/z.log")
            .cloned()
            .collect();
        expected.push("many/latin.txt".into());
        expected.sort();
        assert_eq!(paths, expected);
        assert!(points.iter().all(|p| p.label == "External change"));
        // The same batch again: nothing new (same content).
        created(&h, &batch);
        h.sup.run_history_jobs();
        assert_eq!(h.sup.snapshots.points(PROJECT).len(), points.len());
        // Every copy is a private file in a private folder.
        let store = h
            .home()
            .join(devtab_companion_api::platform::STATE_IN_HOME)
            .join("snapshots")
            .join(PROJECT);
        let mut stack = vec![store];
        while let Some(dir) = stack.pop() {
            assert_eq!(
                devtabd::sys::privacy_mode(&dir, &std::fs::metadata(&dir).unwrap()),
                0o700
            );
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let m = std::fs::symlink_metadata(e.path()).unwrap();
                if m.is_dir() {
                    stack.push(e.path());
                } else {
                    assert_eq!(
                        devtabd::sys::privacy_mode(&e.path(), &m),
                        0o600,
                        "{}",
                        e.path().display()
                    );
                }
            }
        }
    }

    #[test]
    fn automatic_copies_leave_out_the_server_s_names_and_never_open_a_file_a_rule_leaves_out() {
        let h = Harness::mine_server("h-left-out");
        let real = devtabd::clock::SystemClock.now_ms();
        h.clock.advance(real - 1_000_000 - 120_000);
        // Files the server's status names, none of them UTF-8: the top-up copies each one it may.
        let left_out = [
            "node_modules/m.js",
            "web/target/out.txt",
            "a.pyc",
            "pkg/__pycache__/m.txt",
            ".a.txt.openidea-tmp-1-0",
        ];
        let kept = ["targets/t.txt", "a.pyc.txt"];
        let write_all = |h: &Harness, prefix: &[u8]| {
            for rel in left_out.iter().chain(&kept) {
                let path = h.root.join(rel);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, [prefix, rel.as_bytes()].concat()).unwrap();
            }
        };
        write_all(&h, b"caf\xe9 ");
        // A secret nobody may read: had it been opened, it would be noted as no regular file.
        std::fs::write(h.root.join(".env"), "TOKEN=x\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(h.root.join(".env"), std::fs::Permissions::from_mode(0o000))
                .unwrap();
        }
        let named: Vec<String> = left_out
            .iter()
            .chain(&kept)
            .chain(&[".env"])
            .map(|r| (*r).to_owned())
            .collect();
        let root = h.root.clone();
        let status = named.clone();
        with_answers(&h, move |c| match c {
            Command::VcsStatus => Some(Value::Array(
                status
                    .iter()
                    .map(|r| json!({"path": root.join(r), "unstaged": "untracked"}))
                    .collect(),
            )),
            _ => None,
        });
        let copied = |h: &Harness, label: &str| -> Vec<String> {
            let mut paths: Vec<String> = h
                .sup
                .snapshots
                .points(PROJECT)
                .into_iter()
                .filter(|p| p.label == label)
                .map(|p| p.path)
                .collect();
            paths.sort_unstable();
            paths
        };
        let unread = |h: &Harness| {
            let known = h.sup.history.known(PROJECT);
            assert!(known.regular.contains_key(".env"), "{known:?}");
            assert!(!known.tainted.contains(".env"), "{known:?}");
        };
        // The baseline.
        h.sup.open_all();
        h.sup.run_history_jobs();
        assert_eq!(
            copied(&h, "Uncommitted when added"),
            ["a.pyc.txt", "targets/t.txt"]
        );
        unread(&h);
        // The top-up.
        write_all(&h, b"th\xe9 ");
        let batch: Vec<&str> = named.iter().map(String::as_str).collect();
        created(&h, &batch);
        h.sup.run_history_jobs();
        assert_eq!(
            copied(&h, "External change"),
            ["a.pyc.txt", "targets/t.txt"]
        );
        unread(&h);
        // The reconciliation after a stop.
        h.sup.history_watching();
        h.clock.advance(120_000);
        write_all(&h, b"away ");
        h.sup.open_all();
        h.sup.run_history_jobs();
        assert_eq!(
            copied(&h, "Changed while away"),
            ["a.pyc.txt", "targets/t.txt"]
        );
        unread(&h);
    }

    #[test]
    fn a_baseline_of_more_than_5000_files_keeps_every_one_in_parts() {
        use devtabd::snapshots::baseline::PART_FILES;
        let h = Harness::mine("h-baseline-all");
        let n: usize = 5_200;
        std::fs::create_dir_all(h.root.join("many")).unwrap();
        let rels: Vec<String> = (0..n).map(|i| format!("many/f{i:04}.txt")).collect();
        for r in &rels {
            std::fs::write(h.root.join(r), format!("{r}\n")).unwrap();
        }
        let root = h.root.clone();
        let status = rels.clone();
        with_answers(&h, move |c| match c {
            Command::VcsStatus => Some(Value::Array(
                status
                    .iter()
                    .map(|r| json!({"path": root.join(r), "unstaged": "untracked"}))
                    .collect(),
            )),
            _ => None,
        });
        let writes = h.sup.snapshots.index_writes();
        h.sup.open_all();
        h.sup.run_history_jobs();
        let points = h.sup.snapshots.points(PROJECT);
        let mut paths: Vec<&str> = points.iter().map(|p| p.path.as_str()).collect();
        paths.sort_unstable();
        assert_eq!(paths, rels);
        assert!(
            points
                .iter()
                .all(|p| p.label == "Uncommitted when added" && p.method == "baseline")
        );
        // One write of the index a part.
        assert_eq!(
            h.sup.snapshots.index_writes() - writes,
            n.div_ceil(PART_FILES) as u64
        );
        assert_eq!(
            h.sup.history.known(PROJECT).regular.len(),
            n,
            "every file is noted as seen"
        );
    }

    #[test]
    fn automatic_copies_stop_at_the_budget_and_say_so() {
        let h = Harness::mine_with("h-budget", |c| {
            c.history.watch = devtab_companion_api::admin::HistoryWatch::Server;
            c.limits.snapshot_budget_bytes = 1;
        });
        std::fs::write(h.root.join("big-enough.txt"), b"caf\xe9\n").unwrap();
        created(&h, &["big-enough.txt"]);
        h.sup.run_history_jobs();
        // The first copy fits under a budget not yet reached; after it, nothing more is kept.
        std::fs::write(h.root.join("second.txt"), b"th\xe9\n").unwrap();
        created(&h, &["second.txt"]);
        h.sup.run_history_jobs();
        let points = h.sup.snapshots.points(PROJECT);
        assert!(points.len() <= 1, "{points:?}");
        let state = h.result("companion.state", json!({}));
        assert!(
            state["problems"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p.as_str().unwrap().contains("reached their budget")),
            "{state}"
        );
    }

    #[test]
    fn a_purge_asks_the_person_and_removes_only_the_project_s_history_folders() {
        let h = Harness::mine("h-purge");
        let base = hash(&h, "src/app.txt");
        assert_eq!(
            h.code(
                "file.save",
                json!({"project": PROJECT, "path": "src/app.txt", "baseHash": base, "text": "x\n"}),
            ),
            "ok"
        );
        let layout = devtab_companion_api::layout::Layout::for_home(&h.home());
        let history = layout.server_home().join("data/history");
        let mine = history.join("0123456789abcdef");
        let other = history.join("fedcba9876543210");
        for (d, root) in [
            (&mine, h.root.to_string_lossy().into_owned()),
            (&other, "/elsewhere/app".into()),
        ] {
            std::fs::create_dir_all(d.join("blobs")).unwrap();
            std::fs::write(d.join("project-root"), root).unwrap();
            std::fs::write(d.join("index.jsonl"), "{}\n").unwrap();
        }
        let index = devtabd::server_index::dir(&layout.server_home(), &h.root);
        let other_index =
            devtabd::server_index::dir(&layout.server_home(), Path::new("/elsewhere/app"));
        for d in [&index, &other_index] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("index.redb"), "db").unwrap();
        }
        let own = layout.snapshots().join(PROJECT);
        assert!(own.exists());
        // The page: no window in this version, so the command to run instead; nothing removed.
        let e = h.error("history.requestPurge", json!({"project": PROJECT}));
        assert_eq!(e.code, ErrorCode::ConfirmationUnavailable);
        let command = e.data.unwrap()["command"].as_str().unwrap().to_owned();
        assert!(command.starts_with("devtab history purge "), "{command}");
        assert!(!command.contains("--yes"));
        assert!(own.exists() && mine.exists());
        // The terminal without a terminal to ask on and without --yes: refused, says --yes.
        let answer = h.admin_no_tty(
            AdminRequest::HistoryPurge {
                project: PROJECT.into(),
                yes: false,
                tty: false,
            },
            None,
        );
        assert_eq!(h.admin_code(&answer), "confirmation-unavailable");
        match &answer {
            AdminResponse::Error { message, .. } => assert!(message.contains("--yes"), "{message}"),
            other => panic!("{other:?}"),
        }
        // The person declines in the window: nothing removed.
        let scripted = Arc::new(ScriptedConfirmer::answers([Outcome::No, Outcome::YES]));
        h.script(scripted.clone());
        assert_eq!(
            h.code("history.requestPurge", json!({"project": PROJECT})),
            "confirmation-declined"
        );
        assert!(own.exists() && mine.exists());
        // Confirmed: the project's folders go, nothing else; the server closed and opened the project again.
        h.clock.advance(60_000);
        h.server.clear();
        assert_eq!(
            h.code("history.requestPurge", json!({"project": PROJECT})),
            "ok"
        );
        assert!(!own.exists(), "the companion's copies are still there");
        assert!(!mine.exists(), "the server's history folder is still there");
        assert!(!index.exists(), "the server's index is still there");
        assert!(other.join("index.jsonl").exists());
        assert!(other_index.join("index.redb").exists());
        assert_eq!(h.server.calls(), ["close_project", "open_project"]);
        let shown = scripted.shown();
        assert!(
            shown
                .iter()
                .all(|r| r.asked == devtabd::confirm::Asked::PurgeHistory)
        );
        assert!(
            shown[0]
                .prompt
                .lines
                .iter()
                .any(|l| l.contains("cannot be undone"))
        );
        assert!(h.sup.snapshots.points(PROJECT).is_empty());
        assert!(feed(&h, "src/app.txt").iter().all(|p| p.0 == "commit"));
        assert!(h.journal().iter().any(|l| l.contains("history.purge")));
        // From the terminal with --yes; a removed project too, whose id is then forgotten.
        let answer = h.admin_no_tty(
            AdminRequest::Remove {
                project: PROJECT.into(),
                profile: None,
            },
            None,
        );
        assert_eq!(h.admin_code(&answer), "ok");
        let answer = h.admin(
            AdminRequest::HistoryPurge {
                project: PROJECT.into(),
                yes: true,
                tty: false,
            },
            None,
            &devtabd::confirm::TtyConfirmer::new(false, Box::new(NoPrompt)),
        );
        assert_eq!(h.admin_code(&answer), "ok", "{answer:?}");
        assert!(devtabd::state::lock(&h.sup.config).removed.is_empty());
        let answer = h.admin_no_tty(
            AdminRequest::HistoryPurge {
                project: PROJECT.into(),
                yes: true,
                tty: false,
            },
            None,
        );
        assert_eq!(h.admin_code(&answer), "not-found");
    }

    #[test]
    fn exclude_and_include_change_only_the_project_s_patterns() {
        let h = Harness::mine("h-exclude");
        let ask = |request| h.admin_no_tty(request, None);
        let exclude = |pattern: &str| AdminRequest::HistoryExclude {
            project: PROJECT.into(),
            pattern: pattern.into(),
        };
        let include = |pattern: &str| AdminRequest::HistoryInclude {
            project: PROJECT.into(),
            pattern: pattern.into(),
        };
        for bad in ["", "!x", "a/../b", ".git", "a/.GIT/x"] {
            assert_eq!(h.admin_code(&ask(exclude(bad))), "refused", "{bad:?}");
        }
        assert_eq!(h.admin_code(&ask(include("*.log"))), "refused");
        match ask(exclude("*.log")) {
            AdminResponse::Ok { result } => assert_eq!(result["exclude"], json!(["*.log"])),
            other => panic!("{other:?}"),
        }
        assert_eq!(h.admin_code(&ask(exclude("*.log"))), "ok");
        assert_eq!(
            devtabd::state::lock(&h.sup.config).history_exclude[PROJECT],
            ["*.log"]
        );
        match ask(include("*.log")) {
            AdminResponse::Ok { result } => assert_eq!(result["exclude"], json!([])),
            other => panic!("{other:?}"),
        }
        assert!(
            devtabd::state::lock(&h.sup.config)
                .history_exclude
                .is_empty()
        );
        assert_eq!(
            h.admin_code(&ask(AdminRequest::HistoryExclude {
                project: "p_zzzzzzzzzz".into(),
                pattern: "x".into()
            })),
            "not-found"
        );
        let lines = h.journal();
        assert!(lines.iter().all(|l| !l.contains("*.log")), "{lines:?}");
    }

    #[test]
    fn commits_made_in_the_same_second_come_child_first_in_a_file_s_history() {
        // Commit times have whole seconds; the order of such commits once followed their ids.
        let h = Harness::new("h-same-second");
        let parent = "a".repeat(40);
        let child = "f".repeat(40);
        let grandchild = "0".repeat(40);
        let commit = |id: &str, summary: &str, parents: &[&str]| json!({"id": id, "summary": summary, "timeMs": 1_767_225_600_000.0, "parents": parents});
        // The server lists them in an order that is not child first.
        let log = json!([
            commit(&parent, "Parent", &[]),
            commit(&grandchild, "Grandchild", &[&child]),
            commit(&child, "Child", &[&parent]),
        ]);
        with_answers(&h, move |c| match c {
            Command::VcsLog { .. } => Some(log.clone()),
            _ => None,
        });
        for _ in 0..3 {
            let file = h.result(
                "history.file",
                json!({"project": PROJECT, "path": "src/app.txt"}),
            );
            let labels: Vec<&str> = file["points"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|p| p["source"] == "commit")
                .map(|p| p["label"].as_str().unwrap())
                .collect();
            assert_eq!(labels, ["Grandchild", "Child", "Parent"]);
        }
    }

    /// A mark of the project's history, put in the store now (`h.clock`), of `kind` (`user`, or `system` after a
    /// commit); its id.
    fn put_mark(h: &Harness, name: &str, kind: &str) -> String {
        let time_ms = h.clock.now_ms();
        h.sup
            .snapshots
            .put_mark(
                PROJECT,
                &|id| devtabd::snapshots::marks::StoredMark {
                    id,
                    time_ms,
                    kind: kind.into(),
                    name: name.into(),
                    operation: (kind == "system").then(|| "commit".to_owned()),
                    sha: None,
                    branch: None,
                    from: None,
                    remote: None,
                    commits: None,
                },
                1000,
            )
            .unwrap()
            .id
    }

    /// A copy of `src/app.txt` kept at `time_ms`.
    fn copy_at(h: &Harness, text: &str, time_ms: u64) {
        h.sup
            .snapshots
            .record(
                PROJECT,
                "src/app.txt",
                "Before save",
                "file.save",
                &devtabd::snapshots::store::Before::Bytes(text.as_bytes()),
                time_ms,
            )
            .unwrap();
    }

    /// The names of `marks` in an answer of `history.project`.
    fn mark_names(page: &Value) -> Vec<String> {
        page["marks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["name"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn marks_come_with_the_page_of_the_project_s_history_they_fall_in() {
        let h = Harness::new("h-marks-page");
        let base = h.clock.now_ms();
        for (t, text) in [(800, "a\n"), (900, "b\n"), (1000, "c\n")] {
            copy_at(&h, text, base + t);
        }
        // Marks at 100, 850, 900, 950 and 1000 after the start; the one at 900 is the companion's.
        let mut last = 0;
        for (t, kind) in [
            (100, "user"),
            (850, "user"),
            (900, "system"),
            (950, "user"),
            (1000, "user"),
        ] {
            h.clock.advance(t - last);
            last = t;
            put_mark(&h, &format!("at {t}"), kind);
        }
        // A line of a newer version is never answered.
        let file = devtab_companion_api::layout::Layout::for_home(&h.home())
            .snapshots()
            .join(PROJECT)
            .join("marks.jsonl");
        let text = std::fs::read_to_string(&file).unwrap();
        let newer = format!(
            "{{\"id\":\"m_aaaaaaaaaa\",\"timeMs\":{},\"kind\":\"pin\",\"name\":\"x\"}}\n",
            base + 960
        );
        std::fs::write(&file, text + &newer).unwrap();
        // One point a page: each mark on exactly one page, the last page takes every older one.
        let page = |cursor: &Value| {
            h.result(
                "history.project",
                json!({"project": PROJECT, "limit": 1, "cursor": cursor, "marks": true}),
            )
        };
        let first = page(&Value::Null);
        assert_eq!(mark_names(&first), ["at 1000"]);
        let second = page(&first["next"]);
        assert_eq!(mark_names(&second), ["at 950", "at 900"]);
        assert_eq!(second["marks"][1]["kind"], "system");
        assert_eq!(second["marks"][1]["operation"], "commit");
        assert_eq!(second["marks"][0]["kind"], "user");
        assert!(second["marks"][0].get("operation").is_none());
        let third = page(&second["next"]);
        assert!(third["next"].is_null());
        assert_eq!(mark_names(&third), ["at 850", "at 100"]);
        // `since` keeps the marks at or after it; the marks do not count against `limit`.
        let since = h.result(
            "history.project",
            json!({"project": PROJECT, "since": base + 900, "marks": true}),
        );
        assert_eq!(mark_names(&since), ["at 1000", "at 950", "at 900"]);
        assert_eq!(since["points"].as_array().unwrap().len(), 2);
        // A history without points: every mark on the one page.
        let h = Harness::new("h-marks-only");
        put_mark(&h, "only", "user");
        let page = h.result(
            "history.project",
            json!({"project": PROJECT, "marks": true}),
        );
        assert_eq!(mark_names(&page), ["only"]);
        assert!(page["points"].as_array().unwrap().is_empty());
        assert!(h.server.calls().iter().all(|c| c == "history_list_dir"));
    }

    #[test]
    fn marks_come_only_when_asked_for() {
        let h = Harness::new("h-marks-asked");
        copy_at(&h, "a\n", h.clock.now_ms());
        put_mark(&h, "kept", "user");
        for params in [
            json!({"project": PROJECT}),
            json!({"project": PROJECT, "marks": false}),
        ] {
            let page = h.result("history.project", params);
            assert!(page.get("marks").is_none(), "{page}");
            assert_eq!(page["points"].as_array().unwrap().len(), 1);
        }
        let page = h.result(
            "history.project",
            json!({"project": PROJECT, "marks": true}),
        );
        assert_eq!(mark_names(&page), ["kept"]);
        assert_eq!(
            h.code(
                "history.project",
                json!({"project": PROJECT, "marks": "yes"})
            ),
            "invalid-params"
        );
    }

    /// A copy of `path` kept by the action `group` at `time_ms` (a folder deleted from the page), with its text or
    /// without (a binary file).
    fn group_copy(h: &Harness, path: &str, time_ms: u64, group: &str, text: Option<&str>) {
        use devtabd::snapshots::store::Before;
        let before = match text {
            Some(t) => Before::Bytes(t.as_bytes()),
            None => Before::NotKept { size: 9 },
        };
        h.sup
            .snapshots
            .record_in(
                PROJECT,
                path,
                "Before delete",
                "file.delete",
                &before,
                time_ms,
                Some(group),
            )
            .unwrap();
    }

    /// `history.group` of `group` at `time_ms`, with `more` parameters.
    fn group_page(h: &Harness, group: &str, time_ms: u64, more: &Value) -> ServerFrame {
        let mut p = json!({"project": PROJECT, "group": group, "groupTimeMs": time_ms});
        for (k, v) in more.as_object().unwrap() {
            p[k] = v.clone();
        }
        h.call("history.group", p)
    }

    fn page_paths(page: &Value) -> Vec<String> {
        page["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["path"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn the_project_s_history_folds_each_group_and_history_group_lists_it_page_by_page() {
        let h = Harness::new("h-groups");
        let folder = "Before deleting the folder notes";
        let t = h.sup.snapshots.begin_group(PROJECT, h.clock.now_ms());
        group_copy(&h, "src/app.txt", t, folder, Some("app\n"));
        group_copy(&h, "crlf.txt", t, folder, Some("crlf\n"));
        group_copy(&h, "image.bin", t, folder, None);
        // The hidden point of the folder itself.
        h.sup
            .snapshots
            .record_in(
                PROJECT,
                "notes",
                "Before delete",
                "file.delete",
                &devtabd::snapshots::store::Before::Folder,
                t,
                Some(folder),
            )
            .unwrap();
        h.clock.advance(100);
        copy_at(&h, "later\n", h.clock.now_ms());
        // Folded: one entry, none of its points.
        let page = h.result(
            "history.project",
            json!({"project": PROJECT, "groups": true}),
        );
        assert_eq!(
            page["groups"],
            json!([{"group": folder, "timeMs": t, "label": "Before delete", "action": "file.delete", "files": 3,
                    "withText": 2, "paths": ["crlf.txt", "image.bin", "src/app.txt"]}])
        );
        let labels: Vec<&str> = page["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["label"].as_str().unwrap())
            .collect();
        assert_eq!(labels, ["Before save"]);
        // The folded points do not count against `limit`; the group comes in the window its time falls in.
        let first = h.result(
            "history.project",
            json!({"project": PROJECT, "groups": true, "limit": 1, "since": t}),
        );
        assert_eq!(first["groups"].as_array().unwrap().len(), 1);
        assert!(first["next"].is_null());
        let later = h.result(
            "history.project",
            json!({"project": PROJECT, "groups": true, "since": t + 1}),
        );
        assert_eq!(later["groups"], json!([]));
        // Without `groups`: every point as before, with its group, and no `groups`.
        let plain = h.result("history.project", json!({"project": PROJECT}));
        assert!(plain.get("groups").is_none(), "{plain}");
        let grouped = plain["points"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["group"] == folder)
            .count();
        assert_eq!(grouped, 3);
        // history.group, two a page, by path; the server is not asked.
        h.server.clear();
        let one = h.result(
            "history.group",
            json!({"project": PROJECT, "group": folder, "groupTimeMs": t, "limit": 2}),
        );
        assert_eq!(page_paths(&one), ["crlf.txt", "image.bin"]);
        assert_eq!(one["files"], 3);
        assert_eq!(one["points"][1]["content"], false);
        assert_eq!(one["points"][0]["group"], folder);
        assert_eq!(one["next"], one["points"][1]["point"]);
        let two = match group_page(&h, folder, t, &json!({"limit": 2, "cursor": one["next"]})) {
            ServerFrame::Result { result, .. } => result,
            other => panic!("{other:?}"),
        };
        assert_eq!(page_paths(&two), ["src/app.txt"]);
        assert!(two["next"].is_null());
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
        // Refusals: a cursor of another group, a group that is not there, a limit and a name out of bounds.
        let save = plain["points"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["label"] == "Before save")
            .unwrap()["point"]
            .clone();
        let refused = |more: Value| match group_page(&h, folder, t, &more) {
            ServerFrame::Error { error, .. } => (
                error.code.as_str().to_owned(),
                error.data.unwrap_or_default()["field"].clone(),
            ),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            refused(json!({"cursor": save})),
            ("invalid-params".to_owned(), json!("cursor"))
        );
        assert_eq!(
            refused(json!({"limit": 0})),
            ("invalid-params".to_owned(), json!("limit"))
        );
        assert_eq!(
            refused(json!({"limit": 501})),
            ("invalid-params".to_owned(), json!("limit"))
        );
        assert_eq!(
            h.code(
                "history.group",
                json!({"project": PROJECT, "group": folder, "groupTimeMs": t + 1})
            ),
            "not-found"
        );
        assert_eq!(
            h.code(
                "history.group",
                json!({"project": PROJECT, "group": "x".repeat(8193), "groupTimeMs": t})
            ),
            "invalid-params"
        );
        assert_eq!(
            h.code(
                "history.group",
                json!({"project": "p_zzzzzzzzzz", "group": folder, "groupTimeMs": t})
            ),
            "not-found"
        );
        assert_eq!(
            h.code(
                "history.group",
                json!({"project": PROJECT, "group": folder, "groupTimeMs": t, "path": "x"})
            ),
            "invalid-params"
        );
    }

    #[test]
    fn two_groups_of_one_name_stay_two() {
        let h = Harness::new("h-groups-two");
        let name = "Before discarding changes";
        // Two actions one after the other, the clock standing.
        let mut times = Vec::new();
        for _ in 0..2 {
            let t = h.sup.snapshots.begin_group(PROJECT, h.clock.now_ms());
            group_copy(&h, "src/app.txt", t, name, Some("app\n"));
            group_copy(&h, "crlf.txt", t, name, Some("crlf\n"));
            times.push(t);
        }
        assert_eq!(times[1], times[0] + 1);
        let page = h.result(
            "history.project",
            json!({"project": PROJECT, "groups": true}),
        );
        let keys: Vec<(String, u64)> = page["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| {
                (
                    g["group"].as_str().unwrap().to_owned(),
                    g["timeMs"].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            keys,
            [(name.to_owned(), times[1]), (name.to_owned(), times[0])]
        );
        assert!(page["points"].as_array().unwrap().is_empty());
    }

    #[test]
    fn a_group_folds_only_the_points_s6_serves() {
        let h = Harness::new("h-groups-s6");
        let name = "Before deleting the folder x";
        let t = h.sup.snapshots.begin_group(PROJECT, h.clock.now_ms());
        group_copy(&h, "crlf.txt", t, name, Some("crlf\n"));
        group_copy(&h, "bom.txt", t, name, Some("bom\n"));
        // bom.txt is a symlink now: its point is not served, and one point is left.
        std::fs::remove_file(h.root.join("bom.txt")).unwrap();
        common::symlink("crlf.txt", h.root.join("bom.txt")).unwrap();
        let page = h.result(
            "history.project",
            json!({"project": PROJECT, "groups": true}),
        );
        assert_eq!(page["groups"], json!([]));
        let points = page["points"].as_array().unwrap();
        assert_eq!(points.len(), 1);
        assert_eq!(
            (&points[0]["path"], &points[0]["group"]),
            (&json!("crlf.txt"), &json!(name))
        );
        let listed = h.result(
            "history.group",
            json!({"project": PROJECT, "group": name, "groupTimeMs": t}),
        );
        assert_eq!(page_paths(&listed), ["crlf.txt"]);
        assert_eq!(listed["files"], 1);
        // Not one point served: not found.
        std::fs::remove_file(h.root.join("crlf.txt")).unwrap();
        common::symlink("bom.txt", h.root.join("crlf.txt")).unwrap();
        assert_eq!(
            h.code(
                "history.group",
                json!({"project": PROJECT, "group": name, "groupTimeMs": t})
            ),
            "not-found"
        );
    }

    #[test]
    fn a_purge_removes_the_marks_and_a_removal_keeps_them() {
        let h = Harness::mine("h-marks-purge");
        put_mark(&h, "before refactoring", "user");
        let removed = h.admin_no_tty(
            AdminRequest::Remove {
                project: PROJECT.into(),
                profile: None,
            },
            None,
        );
        assert_eq!(h.admin_code(&removed), "ok", "{removed:?}");
        let kept: Vec<String> = h
            .sup
            .snapshots
            .marks(PROJECT)
            .into_iter()
            .map(|m| m.name)
            .collect();
        assert_eq!(kept, ["before refactoring"]);
        // Added again: the same id, and its marks with it.
        let added = h.admin_no_tty(
            AdminRequest::Add {
                path: h.root.to_string_lossy().into_owned(),
                write: false,
                tty: false,
                profiles: Vec::new(),
            },
            Some(&h.root),
        );
        assert_eq!(h.admin_code(&added), "ok", "{added:?}");
        assert_eq!(h.id_of(&h.root).as_deref(), Some(PROJECT));
        let page = h.result(
            "history.project",
            json!({"project": PROJECT, "marks": true}),
        );
        assert_eq!(mark_names(&page), ["before refactoring"]);
        // A purge removes them with the copies.
        let purged = h.admin_no_tty(
            AdminRequest::HistoryPurge {
                project: PROJECT.into(),
                yes: true,
                tty: false,
            },
            None,
        );
        assert_eq!(h.admin_code(&purged), "ok", "{purged:?}");
        assert!(h.sup.snapshots.marks(PROJECT).is_empty());
        let page = h.result(
            "history.project",
            json!({"project": PROJECT, "marks": true}),
        );
        assert!(mark_names(&page).is_empty());
    }

    /// The file of the project's marks.
    fn marks_file(h: &Harness) -> std::path::PathBuf {
        devtab_companion_api::layout::Layout::for_home(&h.home())
            .snapshots()
            .join(PROJECT)
            .join("marks.jsonl")
    }

    fn field_of(e: &devtab_companion_api::errors::ErrorBody) -> Value {
        e.data.as_ref().map_or(Value::Null, |d| d["field"].clone())
    }

    #[test]
    fn labels_are_put_renamed_and_deleted_in_a_writable_project_only() {
        use devtab_companion_api::methods::{Mark, MarkKind};
        let view = Harness::new("h-labels-view");
        let id = put_mark(&view, "kept", "user");
        let before = std::fs::read(marks_file(&view)).unwrap();
        for (method, params) in [
            ("history.putMark", json!({"project": PROJECT, "name": "x"})),
            (
                "history.renameMark",
                json!({"project": PROJECT, "mark": id, "name": "x"}),
            ),
            (
                "history.deleteMark",
                json!({"project": PROJECT, "mark": id}),
            ),
        ] {
            assert_eq!(view.code(method, params), "not-mine", "{method}");
        }
        assert_eq!(std::fs::read(marks_file(&view)).unwrap(), before);
        assert!(view.server.calls().is_empty());

        let h = Harness::mine("h-labels");
        let put = h.result(
            "history.putMark",
            json!({"project": PROJECT, "name": "  before refactoring \t"}),
        );
        let mark: Mark = serde_json::from_value(put.clone()).unwrap();
        assert!(devtabd::snapshots::marks::valid_id(&mark.id), "{put}");
        assert_eq!(mark.kind, MarkKind::User);
        assert_eq!(mark.name, "before refactoring");
        assert_eq!(mark.time_ms, h.clock.now_ms());
        assert!(mark.operation.is_none());
        h.clock.advance(1000);
        let renamed: Mark = serde_json::from_value(h.result(
            "history.renameMark",
            json!({"project": PROJECT, "mark": mark.id, "name": "before the parser rewrite"}),
        ))
        .unwrap();
        assert_eq!(
            (renamed.id.as_str(), renamed.time_ms, renamed.name.as_str()),
            (mark.id.as_str(), mark.time_ms, "before the parser rewrite")
        );
        // The same name twice is allowed.
        let twice = h.result(
            "history.putMark",
            json!({"project": PROJECT, "name": "before the parser rewrite"}),
        );
        assert_ne!(twice["id"], put["id"]);
        assert_eq!(
            h.result(
                "history.deleteMark",
                json!({"project": PROJECT, "mark": mark.id})
            ),
            json!({})
        );
        assert_eq!(h.sup.snapshots.marks(PROJECT).len(), 1);
        // Refusals: the name, the id, a mark that is not there; nothing is written.
        let before = std::fs::read(marks_file(&h)).unwrap();
        for name in ["", "   ", "a\nb", "a\tb", "a\u{202E}b", &"x".repeat(101)] {
            let e = h.error("history.putMark", json!({"project": PROJECT, "name": name}));
            assert_eq!(
                (e.code, field_of(&e)),
                (ErrorCode::InvalidParams, json!("name")),
                "{name:?}"
            );
            let e = h.error(
                "history.renameMark",
                json!({"project": PROJECT, "mark": twice["id"], "name": name}),
            );
            assert_eq!(field_of(&e), json!("name"), "{name:?}");
        }
        for bad in ["", "m_", "m_ABCDEFGHIJ", "s_aaaaaaaaaa", "m_aaaaaaaaaaa"] {
            let e = h.error(
                "history.deleteMark",
                json!({"project": PROJECT, "mark": bad}),
            );
            assert_eq!(
                (e.code, field_of(&e)),
                (ErrorCode::InvalidParams, json!("mark")),
                "{bad:?}"
            );
        }
        for (method, params) in [
            (
                "history.renameMark",
                json!({"project": PROJECT, "mark": mark.id, "name": "x"}),
            ),
            (
                "history.deleteMark",
                json!({"project": PROJECT, "mark": mark.id}),
            ),
        ] {
            assert_eq!(h.code(method, params), "not-found", "{method}");
        }
        assert_eq!(
            h.code(
                "history.putMark",
                json!({"project": PROJECT, "name": "x", "kind": "system"})
            ),
            "invalid-params"
        );
        assert_eq!(
            h.code(
                "history.putMark",
                json!({"project": PROJECT, "name": "x", "timeMs": 5})
            ),
            "invalid-params"
        );
        assert_eq!(std::fs::read(marks_file(&h)).unwrap(), before);
        // The server is never asked.
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
    }

    #[test]
    fn labels_wait_while_writing_is_paused_and_count_against_the_write_rate() {
        let h = Harness::mine_with("h-labels-rate", |c| c.limits.writes_per_second = 10);
        let put = |name: &str| h.code("history.putMark", json!({"project": PROJECT, "name": name}));
        h.admin_no_tty(AdminRequest::Pause, None);
        assert_eq!(put("paused"), "paused");
        let id = put_mark(&h, "kept", "user");
        assert_eq!(
            h.code(
                "history.renameMark",
                json!({"project": PROJECT, "mark": id, "name": "x"})
            ),
            "paused"
        );
        assert_eq!(
            h.code(
                "history.deleteMark",
                json!({"project": PROJECT, "mark": id})
            ),
            "paused"
        );
        assert_eq!(h.sup.snapshots.marks(PROJECT).len(), 1);
        h.admin_no_tty(AdminRequest::Resume, None);
        // The clock stands: ten writes in its second, the eleventh is refused.
        for i in 0..10 {
            assert_eq!(put(&format!("label {i}")), "ok", "{i}");
        }
        let e = h.error(
            "history.putMark",
            json!({"project": PROJECT, "name": "one more"}),
        );
        assert_eq!(e.code, ErrorCode::RateLimited);
        assert!(e.data.unwrap()["retryAfterMs"].as_u64().is_some());
        assert_eq!(h.sup.snapshots.marks(PROJECT).len(), 11);
    }

    #[test]
    fn a_label_beyond_the_limit_is_refused_and_nothing_is_written() {
        use std::fmt::Write as _;
        let h = Harness::mine("h-labels-limit");
        put_mark(&h, "first", "user");
        // The rest of the 1000 written as the store writes them.
        let alphabet = b"abcdefghijklmnopqrstuvwxyz234567";
        let mut text = std::fs::read_to_string(marks_file(&h)).unwrap();
        for i in 1..1000usize {
            let id: String = (0..10)
                .map(|k| char::from(alphabet[(i >> (5 * (k % 2))) % 32]))
                .collect();
            let _ = writeln!(
                text,
                "{{\"id\":\"m_{id}\",\"timeMs\":{},\"kind\":\"user\",\"name\":\"label {i}\"}}",
                h.clock.now_ms()
            );
        }
        std::fs::write(marks_file(&h), &text).unwrap();
        assert_eq!(h.sup.snapshots.marks(PROJECT).len(), 1000);
        let e = h.error(
            "history.putMark",
            json!({"project": PROJECT, "name": "one more"}),
        );
        assert_eq!(e.code, ErrorCode::TooManyMarks);
        assert_eq!(e.data, Some(json!({"limit": 1000})));
        assert_eq!(std::fs::read_to_string(marks_file(&h)).unwrap(), text);
        // Deleting one makes room.
        let first = h.sup.snapshots.marks(PROJECT)[0].id.clone();
        h.result(
            "history.deleteMark",
            json!({"project": PROJECT, "mark": first}),
        );
        assert_eq!(
            h.code(
                "history.putMark",
                json!({"project": PROJECT, "name": "one more"})
            ),
            "ok"
        );
    }

    #[test]
    fn a_system_mark_is_not_renamed_but_is_deleted() {
        let h = Harness::mine("h-labels-system");
        let id = put_mark(&h, "Commit 3f9a1c2 to main", "system");
        let e = h.error(
            "history.renameMark",
            json!({"project": PROJECT, "mark": id, "name": "mine now"}),
        );
        assert_eq!(
            (e.code, field_of(&e)),
            (ErrorCode::InvalidParams, json!("mark"))
        );
        assert_eq!(
            h.sup.snapshots.marks(PROJECT)[0].name,
            "Commit 3f9a1c2 to main"
        );
        assert_eq!(
            h.result(
                "history.deleteMark",
                json!({"project": PROJECT, "mark": id})
            ),
            json!({})
        );
        assert!(h.sup.snapshots.marks(PROJECT).is_empty());
    }

    /// The marks of `history.file {marks: true}`: (name, `at`).
    fn file_marks(h: &Harness, path: &str) -> Vec<(String, Value)> {
        h.result(
            "history.file",
            json!({"project": PROJECT, "path": path, "marks": true}),
        )["marks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                (
                    m["mark"]["name"].as_str().unwrap().to_owned(),
                    m["at"].clone(),
                )
            })
            .collect()
    }

    #[test]
    fn a_file_s_history_carries_its_labels_with_the_file_at_each() {
        use devtabd::snapshots::store::Before;
        let h = Harness::new("h-labels-file");
        let base = h.clock.now_ms();
        with_answers(&h, move |c| match c {
            Command::HistoryList { path } if path.as_path().ends_with("docs/readme.md") => {
                Some(json!([
                    {"id": "a".repeat(64), "path": path.as_path(), "timestampMs": base + 60, "label": "Saved", "size": 4},
                ]))
            }
            _ => None,
        });
        let copy = |path: &str, label: &str, method: &str, before: &Before, t: u64| {
            h.sup
                .snapshots
                .record(PROJECT, path, label, method, before, base + t)
                .unwrap()
        };
        let at = |t: u64, name: &str, kind: &str| {
            h.clock.advance(base + t - h.clock.now_ms());
            put_mark(&h, name, kind);
        };
        at(0, "too early", "user");
        copy(
            "src/app.txt",
            "Before save",
            "file.save",
            &Before::Bytes(b"one\n"),
            10,
        );
        at(20, "between", "user");
        let second = copy(
            "src/app.txt",
            "Before save",
            "file.save",
            &Before::Bytes(b"two\n"),
            30,
        );
        at(40, "after", "user");
        at(45, "Commit 3f9a1c2 to main", "system");
        at(70, "saved", "user");
        copy(
            "docs/readme.md",
            "Changed while away",
            "reconcile",
            &Before::NotKept { size: 9 },
            80,
        );
        at(90, "binary", "user");
        copy(
            "src/new.txt",
            "Deleted while away",
            "reconcile",
            &Before::Nothing,
            100,
        );
        std::fs::remove_file(h.root.join("src/new.txt")).unwrap();
        at(110, "gone", "user");
        let feed_point = |path: &str, source: &str, t: u64| {
            h.result("history.file", params(path))["points"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["source"] == source && p["timeMs"] == base + t)
                .unwrap()["point"]
                .clone()
        };
        // A copy before a write holds the file as it was until then; after the last point, the file as it is.
        let c30 = feed_point("src/app.txt", "companion", 30);
        assert!(
            c30.as_str()
                .unwrap()
                .contains(second.sha256.as_deref().unwrap())
        );
        let now = json!({"state": "now"});
        assert_eq!(
            file_marks(&h, "src/app.txt"),
            [
                ("gone".to_owned(), now.clone()),
                ("binary".to_owned(), now.clone()),
                ("saved".to_owned(), now.clone()),
                ("after".to_owned(), now.clone()),
                (
                    "between".to_owned(),
                    json!({"state": "version", "point": c30})
                ),
            ]
        );
        // The server's point holds the file after the save; a copy without a text says nothing kept.
        let s60 = feed_point("docs/readme.md", "server", 60);
        assert_eq!(
            file_marks(&h, "docs/readme.md"),
            [
                ("gone".to_owned(), json!({"state": "unknown"})),
                ("binary".to_owned(), json!({"state": "unknown"})),
                (
                    "saved".to_owned(),
                    json!({"state": "version", "point": s60})
                ),
            ]
        );
        // A file that is gone: none before its last point; `absent` after it went.
        assert_eq!(
            file_marks(&h, "src/new.txt"),
            [("gone".to_owned(), json!({"state": "absent"}))]
        );
        // Each `at` parses into the contract's type.
        let file = h.result(
            "history.file",
            json!({"project": PROJECT, "path": "src/app.txt", "marks": true}),
        );
        serde_json::from_value::<devtab_companion_api::methods::HistoryFile>(file).unwrap();
    }

    #[test]
    fn a_file_s_history_without_the_flag_has_no_marks() {
        let h = Harness::new("h-labels-file-flag");
        copy_at(&h, "a\n", h.clock.now_ms());
        put_mark(&h, "kept", "user");
        for p in [
            params("src/app.txt"),
            json!({"project": PROJECT, "path": "src/app.txt", "marks": false}),
        ] {
            let file = h.result("history.file", p);
            assert!(file.get("marks").is_none(), "{file}");
            assert_eq!(file["points"].as_array().unwrap().len(), 1);
        }
        assert_eq!(file_marks(&h, "src/app.txt").len(), 1);
        assert_eq!(
            h.code(
                "history.file",
                json!({"project": PROJECT, "path": "src/app.txt", "marks": 1})
            ),
            "invalid-params"
        );
    }

    #[test]
    fn the_terminal_labels_any_project_even_while_writing_is_paused() {
        let h = Harness::new("h-labels-terminal");
        let page = h.page(
            7,
            Some("chrome-extension://abcdefghijklmnopabcdefghijklmnop/"),
        );
        page.result("events.subscribe", json!({"project": PROJECT}));
        let ask = |request| h.admin_no_tty(request, None);
        let ok = |answer: AdminResponse| match answer {
            AdminResponse::Ok { result } => result,
            other => panic!("{other:?}"),
        };
        h.admin_no_tty(AdminRequest::Pause, None);
        while page.waiting().is_some() {}
        // A read-only project, writing paused: the person at the terminal labels it all the same.
        let put = ok(ask(AdminRequest::HistoryLabel {
            project: PROJECT.into(),
            name: " from the terminal ".into(),
        }));
        assert_eq!(put["id"], PROJECT);
        assert_eq!(put["mark"]["name"], "from the terminal");
        assert_eq!(put["mark"]["kind"], "user");
        assert!(put["displayPath"].as_str().is_some());
        match page.waiting() {
            Some(ServerFrame::Event { name, data, .. }) => {
                assert_eq!((name.as_str(), data), ("history.changed", json!({})));
            }
            other => panic!("{other:?}"),
        }
        let label = put["mark"]["id"].as_str().unwrap().to_owned();
        h.clock.advance(1000);
        let system = put_mark(&h, "Commit 3f9a1c2 to main", "system");
        // Both kinds, newest first.
        let listed = ok(ask(AdminRequest::HistoryLabels {
            project: PROJECT.into(),
        }));
        let kinds: Vec<(&str, &str)> = listed["marks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| (m["kind"].as_str().unwrap(), m["name"].as_str().unwrap()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("system", "Commit 3f9a1c2 to main"),
                ("user", "from the terminal")
            ]
        );
        // A system mark is not renamed; a person's is, and the answer names the name before.
        let relabel = |mark: &str, name: &str| AdminRequest::HistoryRelabel {
            project: PROJECT.into(),
            mark: mark.into(),
            name: name.into(),
        };
        assert_eq!(h.admin_code(&ask(relabel(&system, "mine"))), "refused");
        let renamed = ok(ask(relabel(&label, "renamed")));
        assert_eq!(renamed["mark"]["name"], "renamed");
        assert_eq!(renamed["previousName"], "from the terminal");
        // Refusals: the name, no such label, no such project.
        for name in ["", "a\nb"] {
            let answer = ask(AdminRequest::HistoryLabel {
                project: PROJECT.into(),
                name: name.into(),
            });
            assert_eq!(h.admin_code(&answer), "refused", "{name:?}");
        }
        for mark in ["m_zzzzzzzzzz", "nonsense"] {
            let answer = ask(AdminRequest::HistoryUnlabel {
                project: PROJECT.into(),
                mark: mark.into(),
            });
            assert_eq!(h.admin_code(&answer), "not-found", "{mark}");
        }
        let answer = ask(AdminRequest::HistoryLabels {
            project: "p_k2m4n6p7q2".into(),
        });
        assert_eq!(h.admin_code(&answer), "not-found");
        // Deleted, of either kind: the answer is the mark that went.
        for mark in [&label, &system] {
            let gone = ok(ask(AdminRequest::HistoryUnlabel {
                project: PROJECT.into(),
                mark: mark.clone(),
            }));
            assert_eq!(gone["mark"]["id"], mark.as_str());
        }
        assert!(h.sup.snapshots.marks(PROJECT).is_empty());
        // The journal names the project and the kind, never a label's name.
        let lines: Vec<String> = h
            .journal()
            .into_iter()
            .filter(|l| l.contains("label"))
            .collect();
        assert!(
            lines.iter().any(|l| l.contains("history-label")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .all(|l| !l.contains("from the terminal") && !l.contains("renamed")),
            "{lines:?}"
        );
        assert!(h.journal_has_detail(&json!({"kind": "system"})));
    }

    #[test]
    fn a_label_tells_the_subscribed_pages_and_names_nothing() {
        let h = Harness::mine("h-labels-event");
        let page = h.page(
            7,
            Some("chrome-extension://abcdefghijklmnopabcdefghijklmnop/"),
        );
        page.result("events.subscribe", json!({"project": PROJECT}));
        let other = h.page(
            8,
            Some("chrome-extension://abcdefghijklmnopabcdefghijklmnop/"),
        );
        let event = |page: &common::Page| match page.waiting() {
            Some(ServerFrame::Event {
                name,
                project,
                data,
                ..
            }) => Some((name, project, data)),
            None => None,
            other => panic!("{other:?}"),
        };
        let mark = h.result(
            "history.putMark",
            json!({"project": PROJECT, "name": "secret plan"}),
        );
        let told = Some((
            "history.changed".to_owned(),
            Some(PROJECT.to_owned()),
            json!({}),
        ));
        assert_eq!(event(&page), told);
        h.result(
            "history.renameMark",
            json!({"project": PROJECT, "mark": mark["id"], "name": "secret plan 2"}),
        );
        assert_eq!(event(&page), told);
        h.result(
            "history.deleteMark",
            json!({"project": PROJECT, "mark": mark["id"]}),
        );
        assert_eq!(event(&page), told);
        assert_eq!(event(&page), None);
        // A page not subscribed to the project hears nothing.
        assert_eq!(event(&other), None);
        // The journal: a line for each, with the kind, never the name.
        let lines: Vec<String> = h
            .journal()
            .into_iter()
            .filter(|l| l.contains("Mark"))
            .collect();
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines.iter().all(|l| !l.contains("secret")), "{lines:?}");
        assert!(h.journal_has_detail(&json!({"kind": "user"})));
    }

    /// The links of the renames the page made in the project, as (from, to, kind).
    fn links(h: &Harness) -> Vec<(String, String, String)> {
        h.sup
            .snapshots
            .renames(PROJECT)
            .into_iter()
            .map(|l| (l.from, l.to, l.kind))
            .collect()
    }

    fn rename(h: &Harness, from: &str, to: &str) -> String {
        h.code(
            "file.rename",
            json!({"project": PROJECT, "from": from, "to": to}),
        )
    }

    #[test]
    fn a_rename_that_failed_keeps_no_link() {
        let h = Harness::mine("h-rename-refused");
        let server = h.server.clone();
        h.server.set_answer(move |c| match c {
            Command::FsRename { .. } => Err(devtab_server_client::ServerError::Ide {
                kind: "permissionDenied".into(),
                message: "refused".into(),
            }),
            _ => server
                .write_answer(c)
                .unwrap_or_else(|| FakeServer::default_answer(c)),
        });
        assert_ne!(rename(&h, "src/app.txt", "lib/app.txt"), "ok");
        assert!(h.root.join("src/app.txt").is_file());
        // The copy before it was kept, as before; no link.
        companion_point(&h, "src/app.txt", "Before rename");
        assert!(links(&h).is_empty());
        // A rename into itself writes nothing to follow either.
        let h = Harness::mine("h-rename-itself");
        assert_eq!(rename(&h, "src/app.txt", "src/app.txt"), "ok");
        assert!(links(&h).is_empty());
        // Nor one the write policy refuses before anything is done.
        assert_eq!(rename(&h, "src/app.txt", ".env"), "secret-file");
        assert_eq!(rename(&h, "src/app.txt", "link-out/x"), "outside-project");
        assert!(links(&h).is_empty());
    }

    #[test]
    fn a_rename_made_outside_is_not_followed() {
        let h = Harness::mine("h-rename-outside");
        // The file goes and another comes, as the server's events tell it: nothing links them.
        std::fs::rename(h.root.join("src/app.txt"), h.root.join("src/moved.txt")).unwrap();
        let paths = |rels: &[&str]| -> Vec<String> {
            rels.iter()
                .map(|r| h.root.join(r).to_string_lossy().into_owned())
                .collect()
        };
        devtabd::api::events::on_server_event(
            &h.sup,
            Some(PROJECT),
            &json!({"type": "fsChanged", "created": paths(&["src/moved.txt"]), "modified": [],
                    "removed": paths(&["src/app.txt"])}),
        );
        h.sup.run_history_jobs();
        assert!(links(&h).is_empty());
        assert!(
            !devtab_companion_api::layout::Layout::for_home(&h.home())
                .snapshots()
                .join(PROJECT)
                .join("renames.jsonl")
                .exists()
        );
    }

    /// A file with a history, renamed on the page: `src/app.txt` saved (a copy "Before save"), then renamed to
    /// `lib/app.txt` a second later. The server holds a "Saved" of `src/app.txt` before the rename and its "Deleted"
    /// after it, and an "External change" of `lib/app.txt` after it. The companion never saw `src/app.txt` in a batch
    /// of events. The times of the save and of the rename.
    fn renamed_on_the_page(h: &Harness) -> (u64, u64) {
        let saved = h.clock.now_ms();
        let renamed = saved + 1000;
        let root = h.root.clone();
        let entry = |id: char, rel: &str, t: u64, label: &str| json!({"id": id.to_string().repeat(64), "path": root.join(rel), "timestampMs": t, "label": label, "size": 5});
        let old = vec![
            entry('a', "src/app.txt", saved + 10, "Saved"),
            entry('a', "src/app.txt", renamed + 50, "Deleted"),
        ];
        let new = vec![entry('b', "lib/app.txt", renamed + 100, "External change")];
        let dir =
            json!({"entries": [old[0], old[1], new[0]], "deleted": [root.join("src/app.txt")]});
        with_answers(h, move |c| match c {
            Command::HistoryList { path } if path.as_path().ends_with("src/app.txt") => {
                Some(json!(old))
            }
            Command::HistoryList { path } if path.as_path().ends_with("lib/app.txt") => {
                Some(json!(new))
            }
            Command::HistoryListDir { .. } => Some(dir.clone()),
            Command::HistoryContent { id } if id.starts_with('a') => Some(json!("saved before\n")),
            Command::HistoryContent { .. } => Some(json!("mine\n")),
            Command::VcsDiffHunks { .. } => {
                Some(json!([{"oldStart": 0, "oldLines": 1, "start": 0, "lines": 1}]))
            }
            _ => None,
        });
        let base = hash(h, "src/app.txt");
        assert_eq!(
            h.code(
                "file.save",
                json!({"project": PROJECT, "path": "src/app.txt", "baseHash": base, "text": "mine\n"}),
            ),
            "ok"
        );
        h.clock.advance(1000);
        assert_eq!(rename(h, "src/app.txt", "lib/app.txt"), "ok");
        (saved, renamed)
    }

    /// (label, source, oldPath) of each point of an answer of `history.file`.
    fn rows(file: &Value) -> Vec<(String, String, Option<String>)> {
        file["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["label"].as_str().unwrap().to_owned(),
                    p["source"].as_str().unwrap().to_owned(),
                    p.get("oldPath").map(|o| o.as_str().unwrap().to_owned()),
                )
            })
            .collect()
    }

    fn row(label: &str, source: &str, old: Option<&str>) -> (String, String, Option<String>) {
        (label.into(), source.into(), old.map(str::to_owned))
    }

    #[test]
    fn without_being_asked_the_feeds_answer_as_before_and_a_file_names_only_where_it_came_from() {
        let h = Harness::mine_server("h-rename-unasked");
        let (_, renamed) = renamed_on_the_page(&h);
        let ask = |path: &str, renames: Option<bool>| {
            let mut params = json!({"project": PROJECT, "path": path});
            if let Some(r) = renames {
                params["renames"] = json!(r);
            }
            h.result("history.file", params)
        };
        // The new path: its own points, and the hint where it came from.
        let new = ask("lib/app.txt", None);
        assert_eq!(rows(&new), [row("External change", "server", None)]);
        assert_eq!(
            new["renamedFrom"],
            json!({"timeMs": renamed, "from": "src/app.txt", "to": "lib/app.txt"})
        );
        for absent in ["renames", "renamedAway", "marks"] {
            assert!(new.get(absent).is_none(), "{absent}: {new}");
        }
        // The old path: every point of its own, as before (the server's only as S6 allowed before: the companion
        // never saw it in a batch of events), and no hint.
        let old = ask("src/app.txt", None);
        assert_eq!(
            rows(&old),
            [
                row("Before rename", "companion", None),
                row("Before save", "companion", None)
            ]
        );
        for absent in ["renames", "renamedAway", "renamedFrom"] {
            assert!(old.get(absent).is_none(), "{absent}: {old}");
        }
        // `renames: false` is the same as no field.
        assert_eq!(ask("lib/app.txt", Some(false)), new);
        assert_eq!(ask("src/app.txt", Some(false)), old);
        // The project's feed: each point under its own path, the old path among the deleted ones.
        let project = h.result("history.project", json!({"project": PROJECT}));
        assert_eq!(project["deleted"], json!(["src/app.txt"]));
        let points = project["points"].as_array().unwrap();
        assert_eq!(points.len(), 3, "{project}");
        assert!(
            points.iter().all(|p| p.get("renamedTo").is_none()),
            "{project}"
        );
        // The parameters stay strict.
        assert_eq!(
            h.code(
                "history.file",
                json!({"project": PROJECT, "path": "lib/app.txt", "renames": "yes"})
            ),
            "invalid-params"
        );
    }

    #[test]
    fn the_history_goes_on_after_a_rename_from_the_page() {
        let h = Harness::mine_server("h-rename-follow");
        let (saved, renamed) = renamed_on_the_page(&h);
        // A label between the save and the rename: the file's state at it is a point of the old path.
        let label_at = saved + 500;
        h.sup
            .snapshots
            .put_mark(
                PROJECT,
                &|id| devtabd::snapshots::marks::StoredMark {
                    id,
                    time_ms: label_at,
                    kind: "user".into(),
                    name: "before the move".into(),
                    operation: None,
                    sha: None,
                    branch: None,
                    from: None,
                    remote: None,
                    commits: None,
                },
                1000,
            )
            .unwrap();
        let file = h.result(
            "history.file",
            json!({"project": PROJECT, "path": "lib/app.txt", "renames": true, "marks": true}),
        );
        // Newest first: the new path's points, then the old path's up to the rename, each with its old path; the
        // server's "Deleted" of the old path, after the rename, is not the file's.
        assert_eq!(
            rows(&file),
            [
                row("External change", "server", None),
                row("Before rename", "companion", Some("src/app.txt")),
                row("Saved", "server", Some("src/app.txt")),
                row("Before save", "companion", Some("src/app.txt")),
            ],
            "{file}"
        );
        let times: Vec<u64> = file["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["timeMs"].as_u64().unwrap())
            .collect();
        assert_eq!(times, [renamed + 100, renamed, saved + 10, saved]);
        let junction = json!({"timeMs": renamed, "from": "src/app.txt", "to": "lib/app.txt"});
        assert_eq!(file["renames"], json!([junction]));
        assert_eq!(file["renamedFrom"], junction);
        assert!(file.get("renamedAway").is_none());
        // The point's own path is in its id: history.content reads a copy of the old path (the fixture's text).
        let text = h.result(
            "history.content",
            json!({"project": PROJECT, "point": file["points"][3]["point"]}),
        )["text"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(text.starts_with("line 01 of the app\n"), "{text}");
        // The label is reached through the rename: the file at it is the server's "Saved" of the old path.
        assert_eq!(file["marks"][0]["at"]["state"], "version");
        assert_eq!(file["marks"][0]["at"]["point"], file["points"][2]["point"]);
        // The old path asked with `renames: true`: its points went with the file renamed away.
        let old = h.result(
            "history.file",
            json!({"project": PROJECT, "path": "src/app.txt", "renames": true}),
        );
        assert!(old["points"].as_array().unwrap().is_empty(), "{old}");
        assert_eq!(old["renames"], json!([]));
        assert_eq!(
            old["renamedAway"],
            json!({"timeMs": renamed, "from": "src/app.txt", "to": "lib/app.txt"})
        );
        // A new file at the freed path starts its own history there (after the server's "Deleted" of the file that
        // went: the path's own point, after the rename).
        h.clock.advance(1000);
        assert_eq!(
            h.code(
                "file.create",
                json!({"project": PROJECT, "path": "src/app.txt", "text": "another\n"}),
            ),
            "ok"
        );
        let freed = h.result(
            "history.file",
            json!({"project": PROJECT, "path": "src/app.txt", "renames": true}),
        );
        assert_eq!(
            rows(&freed),
            [
                row("Before create", "companion", None),
                row("Deleted", "server", None)
            ],
            "{freed}"
        );
        assert!(
            freed["points"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["timeMs"].as_u64().unwrap() > renamed)
        );
        assert_eq!(freed["renamedAway"]["to"], "lib/app.txt");
        // A path never renamed: no junction.
        let plain = h.result(
            "history.file",
            json!({"project": PROJECT, "path": "docs/readme.md", "renames": true}),
        );
        assert_eq!(plain["renames"], json!([]));
        assert!(plain.get("renamedFrom").is_none() && plain.get("renamedAway").is_none());
    }

    #[test]
    fn a_folder_rename_lets_its_old_paths_be_served_and_never_a_link_inside() {
        let h = Harness::mine_server("h-rename-folder");
        common::symlink("app.txt", h.root.join("src/inner-link")).unwrap();
        let before = h.clock.now_ms() - 500;
        let root = h.root.clone();
        with_answers(&h, move |c| match c {
            Command::HistoryList { path } if path.as_path().ends_with("src/app.txt") => {
                Some(json!([
                    {"id": "c".repeat(64), "path": root.join("src/app.txt"), "timestampMs": before, "label": "Saved", "size": 5},
                ]))
            }
            Command::HistoryList { path } if path.as_path().ends_with("src/inner-link") => {
                Some(json!([
                    {"id": "d".repeat(64), "path": root.join("src/inner-link"), "timestampMs": before, "label": "Saved", "size": 5},
                ]))
            }
            Command::HistoryContent { .. } => Some(json!("outside\n")),
            _ => None,
        });
        let at = h.clock.now_ms();
        assert_eq!(rename(&h, "src", "code"), "ok");
        // One link for the folder, with its regular files; its symlink noted as one.
        let links = h.sup.snapshots.renames(PROJECT);
        assert_eq!(links.len(), 1);
        assert_eq!((links[0].kind.as_str(), links[0].time_ms), ("folder", at));
        let mut files = links[0].files.clone();
        files.sort();
        assert_eq!(files, ["app.txt", "new.txt"]);
        assert!(
            h.sup
                .history
                .known(PROJECT)
                .tainted
                .contains("src/inner-link")
        );
        // A file of the folder goes on with its old path, though the old folder is gone.
        let file = h.result(
            "history.file",
            json!({"project": PROJECT, "path": "code/app.txt", "renames": true}),
        );
        assert_eq!(
            rows(&file),
            [row("Saved", "server", Some("src/app.txt"))],
            "{file}"
        );
        let junction = json!({"timeMs": at, "from": "src/app.txt", "to": "code/app.txt",
                              "folder": {"from": "src", "to": "code"}});
        assert_eq!(file["renames"], json!([junction]));
        // Unasked: its own points, and the hint with the folder.
        let unasked = h.result(
            "history.file",
            json!({"project": PROJECT, "path": "code/app.txt"}),
        );
        assert!(
            unasked["points"].as_array().unwrap().is_empty(),
            "{unasked}"
        );
        assert_eq!(unasked["renamedFrom"], junction);
        // The symlink: never served, under its new path or its old one.
        assert_eq!(
            h.code(
                "history.file",
                json!({"project": PROJECT, "path": "code/inner-link", "renames": true}),
            ),
            "not-found"
        );
        let forged = format!(
            "s:{}@{before}:{}",
            "d".repeat(64),
            devtab_server_client::pin::hex(b"src/inner-link")
        );
        assert_eq!(
            h.code(
                "history.content",
                json!({"project": PROJECT, "point": forged})
            ),
            "not-found"
        );
        // A file made in the folder later has no past there.
        h.clock.advance(1000);
        assert_eq!(
            h.code(
                "file.create",
                json!({"project": PROJECT, "path": "code/later.txt", "text": "later\n"}),
            ),
            "ok"
        );
        let later = h.result(
            "history.file",
            json!({"project": PROJECT, "path": "code/later.txt", "renames": true}),
        );
        assert_eq!(later["renames"], json!([]));
        assert_eq!(rows(&later), [row("Before create", "companion", None)]);
    }

    /// The points of `lib/app.txt` across its rename, by label.
    fn across(h: &Harness) -> std::collections::HashMap<String, String> {
        h.result(
            "history.file",
            json!({"project": PROJECT, "path": "lib/app.txt", "renames": true}),
        )["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["label"].as_str().unwrap().to_owned(),
                    p["point"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    #[test]
    fn a_point_from_before_the_rename_is_compared_with_the_file_now() {
        let h = Harness::mine_server("h-rename-compare");
        renamed_on_the_page(&h);
        let points = across(&h);
        // The server's point of the old path: read, and compared with the file as it is named now.
        let saved = &points["Saved"];
        assert_eq!(
            h.result(
                "history.content",
                json!({"project": PROJECT, "point": saved})
            )["text"],
            "saved before\n"
        );
        let sides = h.result(
            "diff.sides",
            json!({"project": PROJECT, "path": "lib/app.txt", "base": {"point": saved}}),
        );
        assert_eq!(sides["old"]["text"], "saved before\n");
        assert_eq!(sides["new"]["text"], "mine\n");
        // The companion's copies of the old path, the copy before the rename too.
        for label in ["Before save", "Before rename"] {
            let sides = h.result(
                "diff.sides",
                json!({"project": PROJECT, "path": "lib/app.txt", "base": {"point": points[label]}}),
            );
            assert_eq!(sides["new"]["text"], "mine\n", "{label}");
            assert!(sides["old"]["text"].is_string(), "{label}: {sides}");
        }
        assert_eq!(
            h.result(
                "diff.sides",
                json!({"project": PROJECT, "path": "lib/app.txt", "base": {"point": points["Before rename"]}}),
            )["old"]["text"],
            "mine\n"
        );
    }

    #[test]
    fn a_point_from_before_the_rename_is_restored_into_the_file_now() {
        let h = Harness::mine_server("h-rename-restore");
        renamed_on_the_page(&h);
        let points = across(&h);
        let original = h.result(
            "history.content",
            json!({"project": PROJECT, "point": points["Before save"]}),
        )["text"]
            .as_str()
            .unwrap()
            .to_owned();
        h.clock.advance(1000);
        let current = hash(&h, "lib/app.txt");
        let r = h.result(
            "history.restore",
            json!({"project": PROJECT, "path": "lib/app.txt", "point": points["Before save"], "currentHash": current}),
        );
        // Written into the file as it is named now; the name stays; the old path is not made again.
        assert_eq!(
            std::fs::read_to_string(h.root.join("lib/app.txt")).unwrap(),
            original
        );
        assert!(!h.root.join("src/app.txt").exists());
        // "Before restore" is of the file now, and restoring it undoes the restore.
        let before = r["before"].as_str().unwrap().to_owned();
        assert_eq!(before, companion_point(&h, "lib/app.txt", "Before restore"));
        assert_eq!(
            h.result(
                "history.content",
                json!({"project": PROJECT, "point": before})
            )["text"],
            "mine\n"
        );
        // The server's point of the old path too.
        h.clock.advance(1000);
        let current = hash(&h, "lib/app.txt");
        assert_eq!(
            code_of(&restore(
                &h,
                "lib/app.txt",
                &points["Saved"],
                Some(&current)
            )),
            "ok"
        );
        assert_eq!(
            std::fs::read_to_string(h.root.join("lib/app.txt")).unwrap(),
            "saved before\n"
        );
        assert!(!h.root.join("src/app.txt").exists());
    }

    #[test]
    fn a_point_of_another_file_is_still_refused() {
        let h = Harness::mine("h-rename-another");
        let (_, renamed) = renamed_on_the_page(&h);
        let point = |id: char, rel: &str, t: u64| {
            format!(
                "s:{}@{t}:{}",
                id.to_string().repeat(64),
                devtab_server_client::pin::hex(rel.as_bytes())
            )
        };
        let base_field = |path: &str, point: &str| {
            let e = h.error(
                "diff.sides",
                json!({"project": PROJECT, "path": path, "base": {"point": point}}),
            );
            (
                e.code.as_str().to_owned(),
                e.data.map_or(Value::Null, |d| d["field"].clone()),
            )
        };
        let refused = ("invalid-params".to_owned(), json!("base"));
        let current = hash(&h, "lib/app.txt");
        // A point of a file the history never crossed to.
        let readme = point('a', "docs/readme.md", renamed - 500);
        assert_eq!(base_field("lib/app.txt", &readme), refused);
        assert_eq!(
            code_of(&restore(&h, "lib/app.txt", &readme, Some(&current))),
            "not-found"
        );
        // A point of the old path after the rename (the server's "Deleted"): not the file's any more.
        let after = point('a', "src/app.txt", renamed + 50);
        assert_eq!(base_field("lib/app.txt", &after), refused);
        assert_eq!(
            code_of(&restore(&h, "lib/app.txt", &after, Some(&current))),
            "not-found"
        );
        // The old path's point, for a file that did not come from it.
        let before = point('a', "src/app.txt", renamed - 990);
        let readme_hash = hash(&h, "docs/readme.md");
        assert_eq!(base_field("docs/readme.md", &before), refused);
        assert_eq!(
            code_of(&restore(&h, "docs/readme.md", &before, Some(&readme_hash))),
            "not-found"
        );
        assert_eq!(
            std::fs::read_to_string(h.root.join("lib/app.txt")).unwrap(),
            "mine\n"
        );
    }

    #[test]
    fn the_project_feed_names_where_a_file_went_and_does_not_list_it_as_deleted() {
        let h = Harness::mine_server("h-rename-project");
        let (_, renamed) = renamed_on_the_page(&h);
        let page = h.result(
            "history.project",
            json!({"project": PROJECT, "renames": true}),
        );
        // The copy before the rename says where the file went; no other point does.
        let named: Vec<(String, Value)> = page["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["label"].as_str().unwrap().to_owned(),
                    p.get("renamedTo").cloned().unwrap_or(Value::Null),
                )
            })
            .collect();
        assert_eq!(
            named,
            [
                ("External change".to_owned(), Value::Null),
                ("Before rename".to_owned(), json!("lib/app.txt")),
                ("Before save".to_owned(), Value::Null),
            ],
            "{page}"
        );
        assert_eq!(page["points"][1]["path"], "src/app.txt");
        assert_eq!(page["points"][1]["timeMs"], renamed);
        // The old path is not among the deleted files, whatever `since` keeps.
        assert_eq!(page["deleted"], json!([]));
        let later = h.result(
            "history.project",
            json!({"project": PROJECT, "renames": true, "since": renamed + 60_000}),
        );
        assert_eq!(later["deleted"], json!([]));
        // Not asked: as before.
        let unasked = h.result("history.project", json!({"project": PROJECT}));
        assert_eq!(unasked["deleted"], json!(["src/app.txt"]));
        assert!(
            unasked["points"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p.get("renamedTo").is_none())
        );
        // A file deleted without a rename stays among the deleted ones.
        std::fs::remove_file(h.root.join("crlf.txt")).unwrap();
        h.sup
            .snapshots
            .record(
                PROJECT,
                "crlf.txt",
                "Deleted while away",
                "reconcile",
                &devtabd::snapshots::store::Before::Nothing,
                h.clock.now_ms(),
            )
            .unwrap();
        let page = h.result(
            "history.project",
            json!({"project": PROJECT, "renames": true}),
        );
        assert_eq!(page["deleted"], json!(["crlf.txt"]));
    }

    #[test]
    fn a_purge_removes_the_links() {
        let h = Harness::mine("h-rename-purge");
        let at = h.clock.now_ms();
        assert_eq!(rename(&h, "src/app.txt", "lib/app.txt"), "ok");
        assert_eq!(
            links(&h),
            [("src/app.txt".into(), "lib/app.txt".into(), "file".into())]
        );
        // The link has the time of its copy "Before rename" (its anchor); the known state is not told the old path
        // was a regular file (the link says it, for the history across the rename only).
        let link = &h.sup.snapshots.renames(PROJECT)[0];
        assert_eq!(link.time_ms, at);
        assert_eq!(link.method, "file.rename");
        assert!(
            h.sup
                .snapshots
                .points(PROJECT)
                .iter()
                .any(|p| p.path == "src/app.txt" && p.label == "Before rename" && p.time_ms == at)
        );
        assert_eq!(
            h.sup.history.known(PROJECT).regular.get("src/app.txt"),
            None
        );
        // Removed and added again: the same id, the links with it.
        let removed = h.admin_no_tty(
            AdminRequest::Remove {
                project: PROJECT.into(),
                profile: None,
            },
            None,
        );
        assert_eq!(h.admin_code(&removed), "ok", "{removed:?}");
        let added = h.admin_no_tty(
            AdminRequest::Add {
                path: h.root.to_string_lossy().into_owned(),
                write: false,
                tty: false,
                profiles: Vec::new(),
            },
            Some(&h.root),
        );
        assert_eq!(h.admin_code(&added), "ok", "{added:?}");
        assert_eq!(links(&h).len(), 1);
        // A purge takes them with the copies.
        let purged = h.admin_no_tty(
            AdminRequest::HistoryPurge {
                project: PROJECT.into(),
                yes: true,
                tty: false,
            },
            None,
        );
        assert_eq!(h.admin_code(&purged), "ok", "{purged:?}");
        assert!(links(&h).is_empty());
        // The journal names the rename's method and count, never a path.
        assert!(h.journal().iter().all(|l| !l.contains("lib/app.txt")));
    }
}

/// The pause of writing (§3, §9.1): one row per write method — `paused` while paused, nothing reaches the server or
/// the disk — reads and what only takes rights away go on, the page pauses but never resumes, the pause survives a
/// restart of the supervisor, and the journal names who paused and when writing came back.
mod pause {
    use super::*;
    use common::Page;
    use devtab_companion_api::admin::{AdminRequest, AdminResponse};
    use devtabd::policy::allowlist::{self, PAUSED_WRITES};
    use devtabd::sys::{Trash, TrashError};
    use std::collections::BTreeSet;
    use std::sync::Arc;

    const EXT: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
    const ANY_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    struct MoveTrash(std::path::PathBuf);
    impl Trash for MoveTrash {
        fn trash(&self, path: &Path) -> Result<(), TrashError> {
            std::fs::create_dir_all(&self.0).map_err(|_| TrashError::Unavailable)?;
            std::fs::rename(path, self.0.join(path.file_name().unwrap()))
                .map_err(|_| TrashError::Unavailable)
        }
    }

    fn harness(label: &str) -> Harness {
        let h = Harness::mine_with(label, |c| {
            c.limits.opens_per_ten_seconds = 1000;
            c.limits.max_pending_opens = 1000;
            c.limits.min_save_interval_ms = 0;
        });
        h.sup
            .set_trash(Some(Arc::new(MoveTrash(h.dir.path().join("trash")))));
        h
    }

    fn result(answer: AdminResponse) -> Value {
        match answer {
            AdminResponse::Ok { result } => result,
            other => panic!("{other:?}"),
        }
    }

    /// A page with an open file it claimed: the page, the file's id, the file's hash, its path.
    fn open_file(h: &Harness) -> (Page, String, String, std::path::PathBuf) {
        let page = h.page(7, Some(EXT));
        page.focused(true, 500);
        let note = h.home().join("notes/a.txt");
        std::fs::create_dir_all(note.parent().unwrap()).unwrap();
        std::fs::write(&note, b"a\n").unwrap();
        h.opened(&note);
        let token = page.open_requested().expect("open.requested");
        let id = page.result("openFile.claim", json!({"token": token}))["file"]
            .as_str()
            .unwrap()
            .to_owned();
        let hash = page.result("openFile.read", json!({"file": id}))["hash"]
            .as_str()
            .unwrap()
            .to_owned();
        (page, id, hash, note)
    }

    /// The next event waiting for the page, skipping none.
    fn event(page: &Page) -> Option<(String, Option<String>)> {
        match page.waiting()? {
            ServerFrame::Event { name, project, .. } => Some((name, project)),
            other => panic!("not an event: {other:?}"),
        }
    }

    fn project_writes(h: &Harness) -> Vec<(&'static str, Value)> {
        let app = h.result("file.read", params("src/app.txt"))["hash"].clone();
        vec![
            (
                "file.save",
                json!({"project": PROJECT, "path": "src/app.txt", "baseHash": app, "text": "x\n"}),
            ),
            (
                "file.create",
                json!({"project": PROJECT, "path": "n.txt", "text": "x\n"}),
            ),
            ("folder.create", params("n")),
            (
                "file.rename",
                json!({"project": PROJECT, "from": "src/new.txt", "to": "m.txt"}),
            ),
            ("file.delete", params("src/new.txt")),
            (
                "git.commit",
                json!({"project": PROJECT, "message": "m", "selection": [{"path": "src/new.txt"}],
                       "runHooks": false, "expect": {"headSha": "0".repeat(40), "files": []}}),
            ),
            (
                "git.rollback",
                json!({"project": PROJECT, "paths": ["src/app.txt"], "deleteAdded": false,
                       "expect": {"files": [{"path": "src/app.txt", "hash": ANY_HASH}]}}),
            ),
            (
                "git.undoCommit",
                json!({"project": PROJECT, "headSha": "0".repeat(40)}),
            ),
            (
                "git.push",
                json!({"project": PROJECT, "expect": {"remote": "origin", "branch": "main", "headSha": "0".repeat(40)}}),
            ),
            ("git.fetch", json!({"project": PROJECT})),
            ("git.pull", json!({"project": PROJECT})),
            (
                "git.checkout",
                json!({"project": PROJECT, "branch": "main"}),
            ),
            (
                "git.createBranch",
                json!({"project": PROJECT, "name": "paused", "checkout": true}),
            ),
            (
                "git.renameBranch",
                json!({"project": PROJECT, "from": "main", "to": "trunk"}),
            ),
            (
                "git.deleteBranch",
                json!({"project": PROJECT, "name": "main", "unmerged": true}),
            ),
            (
                "history.restore",
                json!({"project": PROJECT, "path": "src/app.txt", "point": "s:zz@1:61", "currentHash": app}),
            ),
            (
                "history.putMark",
                json!({"project": PROJECT, "name": "paused"}),
            ),
            (
                "history.renameMark",
                json!({"project": PROJECT, "mark": "m_aaaaaaaaaa", "name": "paused"}),
            ),
            (
                "history.deleteMark",
                json!({"project": PROJECT, "mark": "m_aaaaaaaaaa"}),
            ),
        ]
    }

    #[test]
    fn every_write_answers_paused_and_does_nothing_while_reads_work() {
        let h = harness("pause-rows");
        let (page, file, file_hash, note) = open_file(&h);
        let app_before = std::fs::read(h.root.join("src/app.txt")).unwrap();
        let shown = result(h.admin_no_tty(AdminRequest::Pause, None));
        assert_eq!(shown["paused"], true);
        assert_eq!(shown["changed"], true);
        assert_eq!(shown["pause"]["by"], "terminal");
        // Every connected page is told, as an event about the companion.
        assert_eq!(event(&page), Some(("companion.paused".into(), None)));
        let rows = project_writes(&h);
        h.server.clear();
        let mut tried = BTreeSet::new();
        for (method, p) in rows {
            let e = h.error(method, p);
            assert_eq!(e.code, ErrorCode::Paused, "{method}");
            assert!(e.message.contains("devtab resume"), "{method}");
            tried.insert(method);
        }
        for (method, p) in [
            (
                "openFile.save",
                json!({"file": file, "baseHash": file_hash, "text": "b\n"}),
            ),
            (
                "openFile.restore",
                json!({"file": file, "point": format!("f:{}@1", "0".repeat(64)), "currentHash": file_hash}),
            ),
        ] {
            assert_eq!(page.code(method, p), "paused", "{method}");
            tried.insert(method);
        }
        // Scratches on disk: the page's own, stopped as well.
        for (method, p) in [
            (
                "scratch.write",
                json!({"name": "a", "language": "text", "text": "x"}),
            ),
            ("scratch.rename", json!({"id": "s_aaaaaaaaaa", "name": "b"})),
            ("scratch.delete", json!({"id": "s_aaaaaaaaaa"})),
        ] {
            assert_eq!(page.code(method, p), "paused", "{method}");
            tried.insert(method);
        }
        assert_eq!(
            tried,
            PAUSED_WRITES.iter().copied().collect::<BTreeSet<_>>(),
            "a row per write method"
        );
        // Nothing reached the server, the disk or the copies.
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
        assert_eq!(
            std::fs::read(h.root.join("src/app.txt")).unwrap(),
            app_before
        );
        assert!(h.root.join("src/new.txt").exists());
        assert!(!h.root.join("n.txt").exists() && !h.root.join("n").exists());
        assert_eq!(std::fs::read(&note).unwrap(), b"a\n");
        assert!(h.sup.snapshots.points(PROJECT).is_empty());
        assert!(h.sup.snapshots.marks(PROJECT).is_empty());
        assert_eq!(page.result("scratch.list", json!({})), json!([]));
        // Each refusal has its line, without a path.
        let refused: Vec<String> = h
            .journal()
            .into_iter()
            .filter(|l| l.contains("\"outcome\":\"paused\""))
            .collect();
        assert_eq!(refused.len(), PAUSED_WRITES.len(), "{refused:?}");
        assert!(refused.iter().all(|l| !l.contains("app.txt")));
        // Reads work.
        assert_eq!(h.result("companion.state", json!({}))["paused"], true);
        for (method, p) in [
            ("projects.list", json!({})),
            ("project.state", json!({"project": PROJECT})),
            ("tree.list", params("")),
            ("file.read", params("src/app.txt")),
            ("git.status", json!({"project": PROJECT})),
            ("history.project", json!({"project": PROJECT})),
            ("history.file", params("src/app.txt")),
            ("git.messages", json!({"project": PROJECT})),
        ] {
            assert_eq!(h.code(method, p), "ok", "{method}");
        }
        for (method, p) in [
            ("openFile.list", json!({})),
            ("openFile.read", json!({"file": file})),
            ("openFile.history", json!({"file": file})),
        ] {
            assert_eq!(page.code(method, p), "ok", "{method}");
        }
        // Writing comes back with `devtab resume`, and the pages are told.
        let resumed = result(h.admin_no_tty(AdminRequest::Resume, None));
        assert_eq!(resumed["paused"], false);
        assert_eq!(resumed["changed"], true);
        assert_eq!(resumed["pause"]["by"], "terminal");
        assert_eq!(event(&page), Some(("companion.resumed".into(), None)));
        assert_eq!(h.result("companion.state", json!({}))["paused"], false);
        let base = h.result("file.read", params("src/app.txt"))["hash"].clone();
        assert_eq!(
            h.code(
                "file.save",
                json!({"project": PROJECT, "path": "src/app.txt", "baseHash": base, "text": "x\n"})
            ),
            "ok"
        );
        assert_eq!(
            page.code(
                "openFile.save",
                json!({"file": file, "baseHash": file_hash, "text": "b\n"})
            ),
            "ok"
        );
        assert_eq!(std::fs::read(&note).unwrap(), b"b\n");
    }

    #[test]
    fn what_only_takes_rights_away_goes_on_while_paused() {
        let h = harness("pause-lower");
        h.sup.set_paused(true);
        assert_eq!(h.code("project.setView", json!({"project": PROJECT})), "ok");
        // Read-only now: the class answers first.
        assert_eq!(
            h.code("folder.create", params("n")),
            "not-mine",
            "the class is checked before the pause"
        );
        assert_eq!(h.code("project.remove", json!({"project": PROJECT})), "ok");
        assert_eq!(h.code("folder.create", params("n")), "not-found");
    }

    #[test]
    fn the_page_pauses_but_only_the_terminal_resumes() {
        let h = harness("pause-page");
        let page = h.page(7, Some(EXT));
        let other = h.page(8, Some(EXT));
        // `welcome` offers the pause, and nothing that resumes.
        assert!(h.sup.offered_methods().contains(&"companion.pause".into()));
        assert!(
            allowlist::method_names()
                .iter()
                .all(|m| !m.contains("resume") && !m.contains("unpause")),
            "{:?}",
            allowlist::method_names()
        );
        assert_eq!(page.result("companion.pause", json!({})), json!({}));
        assert!(h.sup.writes_paused());
        // The other page is told (the pausing page got the event before its answer).
        assert_eq!(event(&other), Some(("companion.paused".into(), None)));
        assert_eq!(
            page.code("companion.pause", json!({"paused": false})),
            "invalid-params"
        );
        for name in [
            "companion.resume",
            "companion.unpause",
            "companion.setPaused",
            "writes.resume",
        ] {
            assert_eq!(page.code(name, json!({})), "unknown-method", "{name}");
        }
        // Pausing again changes nothing (the first pause is kept: by the page).
        assert_eq!(page.result("companion.pause", json!({})), json!({}));
        assert!(h.sup.writes_paused());
        assert_eq!(
            h.code("folder.create", params("n")),
            "paused",
            "still paused"
        );
        let status = result(h.admin_no_tty(AdminRequest::Status, None));
        assert_eq!(status["paused"]["by"], "browser");
        let doctor = result(h.admin_no_tty(AdminRequest::Doctor, None));
        let writing = doctor
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "writing")
            .unwrap()
            .clone();
        assert_eq!(writing["level"], "warn");
        assert!(
            writing["detail"].as_str().unwrap().contains("by the page")
                && writing["detail"]
                    .as_str()
                    .unwrap()
                    .contains("devtab resume"),
            "{writing}"
        );
        let again = result(h.admin_no_tty(AdminRequest::Pause, None));
        assert_eq!(again["changed"], false);
        assert_eq!(again["pause"]["by"], "browser");
        h.clock.advance(90_000);
        let resumed = result(h.admin_no_tty(AdminRequest::Resume, None));
        assert_eq!(resumed["changed"], true);
        assert!(!h.sup.writes_paused());
        assert!(
            result(h.admin_no_tty(AdminRequest::Status, None))
                .get("paused")
                .is_none()
        );
        let doctor = result(h.admin_no_tty(AdminRequest::Doctor, None));
        assert!(
            doctor
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["name"] == "writing" && c["level"] == "ok")
        );
        let not_paused = result(h.admin_no_tty(AdminRequest::Resume, None));
        assert_eq!(not_paused["changed"], false);
        // The journal: who paused (the page, then the terminal found it paused), and the resume with who had paused
        // and for how long.
        let journal = h.journal();
        let line = |method: &str| -> Vec<Value> {
            journal
                .iter()
                .map(|l| serde_json::from_str::<Value>(l).unwrap())
                .filter(|v| v["method"] == method)
                .collect()
        };
        let pauses = line("companion.pause");
        assert_eq!(pauses[0]["channel"], "browser");
        assert_eq!(pauses[0]["outcome"], "ok");
        assert_eq!(pauses[0]["detail"]["by"], "browser");
        assert_eq!(pauses[0]["detail"]["changed"], true);
        assert_eq!(pauses[1]["outcome"], "invalid-params");
        assert_eq!(pauses[2]["detail"]["changed"], false);
        let terminal = line("pause");
        assert_eq!(terminal[0]["channel"], "devtab");
        assert_eq!(terminal[0]["detail"]["changed"], false);
        let resume_lines = line("resume");
        assert_eq!(resume_lines[0]["channel"], "devtab");
        assert_eq!(resume_lines[0]["detail"]["pausedBy"], "browser");
        assert_eq!(resume_lines[0]["detail"]["pausedMs"], 90_000);
        assert_eq!(resume_lines[1]["detail"]["changed"], false);
    }

    #[test]
    fn the_pause_survives_a_restart_of_the_supervisor() {
        use devtabd::api::conn::Conn;
        use devtabd::api::handle_frame;
        use devtabd::clock::Clock;
        let h = harness("pause-restart");
        h.sup.pause_writes(devtabd::pause::PausedBy::Browser);
        let restart = || {
            let clock: Arc<dyn Clock> = h.clock.clone();
            let config = devtabd::state::lock(&h.sup.config).clone();
            devtabd::state::Supervisor::new(
                h.sup.layout.clone(),
                config,
                FakeServer::new(),
                clock,
                None,
            )
        };
        let sup = restart();
        assert!(sup.writes_paused());
        assert_eq!(
            sup.pause_state().map(|p| p.by),
            Some(devtabd::pause::PausedBy::Browser)
        );
        let (tx, out) = std::sync::mpsc::sync_channel(64);
        let conn = Arc::new(Conn::new(1, tx, 900 * 1024, Some(false)));
        let send = |frame: Value| {
            handle_frame(&sup, &conn, frame.to_string().as_bytes());
            serde_json::from_slice::<Value>(&out.recv().unwrap()).unwrap()
        };
        send(json!({"type": "hello", "extension": "test", "api": [1]}));
        let state =
            send(json!({"type": "call", "id": 1, "method": "companion.state", "params": {}}));
        assert_eq!(state["result"]["paused"], true);
        let refused = send(
            json!({"type": "call", "id": 2, "method": "folder.create", "params": params("n")}),
        );
        assert_eq!(refused["error"]["code"], "paused");
        // Resumed in the restarted supervisor: the next start writes again.
        let none = devtabd::confirm::TtyConfirmer::new(false, Box::new(common::NoPrompt));
        let answer = devtabd::admin::handle(
            &sup,
            &AdminRequest::Resume,
            &devtabd::admin::AdminCaller {
                cwd: None,
                sandboxed: Some(false),
            },
            &none,
        );
        assert!(matches!(answer, AdminResponse::Ok { .. }), "{answer:?}");
        assert!(!h.sup.layout.pause().exists());
        assert!(!restart().writes_paused());
    }
}

/// Secret names (`policy::secrets`): templates such as `.env.example` are not secrets; the person's own patterns and
/// exceptions (`devtab secrets`, `[secrets]` in config.toml) apply at once to every rule that asks — the read flag,
/// the write policy, the companion's copies — and only the command line changes them; each refusal of a pattern.
mod secret_names {
    use super::*;
    use common::FakeServer;
    use devtab_companion_api::admin::{AdminRequest, AdminResponse};
    use devtab_server_client::Command;

    const ANY_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    fn hash(h: &Harness, path: &str) -> String {
        h.result("file.read", params(path))["hash"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn save(h: &Harness, path: &str, text: &str) -> String {
        let base = hash(h, path);
        h.code(
            "file.save",
            json!({"project": PROJECT, "path": path, "baseHash": base, "text": text}),
        )
    }

    fn writes_sent(server: &FakeServer) -> Vec<String> {
        server
            .calls()
            .into_iter()
            .filter(|c| Command::WRITES.contains(&c.as_str()))
            .collect()
    }

    fn flag(h: &Harness, folder: &str, name: &str) -> Value {
        h.result("tree.list", params(folder))["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == name)
            .unwrap_or_else(|| panic!("{name} is not listed in {folder:?}"))["secret"]
            .clone()
    }

    fn add(pattern: &str, remove: bool) -> AdminRequest {
        AdminRequest::SecretsAdd {
            pattern: pattern.into(),
            remove,
        }
    }

    fn except(pattern: &str, remove: bool) -> AdminRequest {
        AdminRequest::SecretsExcept {
            pattern: pattern.into(),
            remove,
        }
    }

    fn ok(h: &Harness, request: AdminRequest) -> Value {
        match h.admin_no_tty(request, None) {
            AdminResponse::Ok { result } => result,
            other => panic!("{other:?}"),
        }
    }

    /// The baseline of a project opened now copies these untracked files (when it may).
    fn baseline_of(h: &Harness, rels: &[&str]) -> Vec<String> {
        let status: Vec<Value> = rels
            .iter()
            .map(|r| json!({"path": h.root.join(r), "unstaged": "untracked"}))
            .collect();
        let server = h.server.clone();
        h.server.set_answer(move |c| {
            if matches!(c, Command::VcsStatus) {
                return Ok(Value::Array(status.clone()));
            }
            if let Some(answer) = server.write_answer(c) {
                return answer;
            }
            FakeServer::default_answer(c)
        });
        h.sup.open_all();
        h.sup.run_history_jobs();
        let mut paths: Vec<String> = h
            .sup
            .snapshots
            .points(PROJECT)
            .into_iter()
            .map(|p| p.path)
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }

    #[test]
    fn a_template_is_read_written_and_copied_and_env_prod_stays_a_secret() {
        let h = Harness::mine("s-templates");
        std::fs::write(h.root.join(".env.example"), "API_TOKEN=\n").unwrap();
        std::fs::write(h.root.join(".env.prod"), "API_TOKEN=real\n").unwrap();
        let copied = baseline_of(&h, &[".env.example", ".env.prod", "src/new.txt"]);
        assert_eq!(copied, [".env.example", "src/new.txt"]);
        assert_eq!(flag(&h, "", ".env.example"), false);
        assert_eq!(flag(&h, "", ".env.prod"), true);
        assert_eq!(
            h.result("file.read", params(".env.example"))["secret"],
            false
        );
        assert_eq!(h.result("file.read", params(".env.prod"))["secret"], true);
        assert_eq!(save(&h, ".env.example", "API_TOKEN=\nDEBUG=\n"), "ok");
        assert_eq!(
            std::fs::read_to_string(h.root.join(".env.example")).unwrap(),
            "API_TOKEN=\nDEBUG=\n"
        );
        assert_eq!(
            h.code(
                "file.create",
                json!({"project": PROJECT, "path": "config/.env.sample", "text": "PORT=\n"})
            ),
            "ok"
        );
        h.server.clear();
        for (method, p) in [
            (
                "file.save",
                json!({"project": PROJECT, "path": ".env.prod", "baseHash": hash(&h, ".env.prod"), "text": "x\n"}),
            ),
            (
                "file.rename",
                json!({"project": PROJECT, "from": ".env.example", "to": ".env"}),
            ),
            (
                "file.rename",
                json!({"project": PROJECT, "from": ".env.prod", "to": ".env.template"}),
            ),
            (
                "file.create",
                json!({"project": PROJECT, "path": ".env.example.local", "text": ""}),
            ),
        ] {
            assert_eq!(h.code(method, p.clone()), "secret-file", "{method} {p}");
        }
        assert!(writes_sent(&h.server).is_empty(), "{:?}", h.server.calls());
    }

    #[test]
    fn a_pattern_of_yours_makes_a_file_a_secret_in_every_place_at_once() {
        let h = Harness::mine("s-yours");
        std::fs::create_dir_all(h.root.join("cfg")).unwrap();
        std::fs::write(h.root.join("cfg/prod.vault"), "TOKEN=1\n").unwrap();
        assert_eq!(
            h.result("file.read", params("cfg/prod.vault"))["secret"],
            false
        );
        let shown = ok(&h, add("*.vault", false));
        assert_eq!(shown["changed"], true);
        assert!(
            shown["patterns"]
                .as_array()
                .unwrap()
                .contains(&json!({"pattern": "*.vault", "from": "yours"})),
            "{shown}"
        );
        // Without a restart: the flags, every write, the copies.
        assert_eq!(flag(&h, "cfg", "prod.vault"), true);
        assert_eq!(
            h.result("file.read", params("cfg/prod.vault"))["secret"],
            true
        );
        h.server.clear();
        for (method, p) in [
            (
                "file.save",
                json!({"project": PROJECT, "path": "cfg/prod.vault", "baseHash": ANY_HASH, "text": "x\n"}),
            ),
            (
                "file.create",
                json!({"project": PROJECT, "path": "staging.VAULT", "text": ""}),
            ),
            (
                "file.rename",
                json!({"project": PROJECT, "from": "cfg/prod.vault", "to": "cfg/prod.txt"}),
            ),
            (
                "file.rename",
                json!({"project": PROJECT, "from": "src/new.txt", "to": "src/new.vault"}),
            ),
            (
                "file.rename",
                json!({"project": PROJECT, "from": "cfg", "to": "config"}),
            ),
        ] {
            assert_eq!(h.code(method, p.clone()), "secret-file", "{method} {p}");
        }
        assert!(writes_sent(&h.server).is_empty(), "{:?}", h.server.calls());
        assert_eq!(
            baseline_of(&h, &["cfg/prod.vault", "src/new.txt"]),
            ["src/new.txt"]
        );
        // Taken back: writable again, at once.
        assert_eq!(ok(&h, add("*.vault", true))["changed"], true);
        assert_eq!(
            h.result("file.read", params("cfg/prod.vault"))["secret"],
            false
        );
        assert_eq!(save(&h, "cfg/prod.vault", "TOKEN=2\n"), "ok");
    }

    #[test]
    fn an_exception_of_yours_un_secrets_a_name_and_doctor_warns_about_a_built_in_one() {
        let h = Harness::mine("s-except");
        assert_eq!(ok(&h, except(".env", false))["changed"], true);
        assert_eq!(h.result("file.read", params(".env"))["secret"], false);
        assert_eq!(flag(&h, "", ".env"), false);
        assert_eq!(save(&h, ".env", "API_TOKEN=changed\n"), "ok");
        assert_eq!(
            std::fs::read_to_string(h.root.join(".env")).unwrap(),
            "API_TOKEN=changed\n"
        );
        // Other built-in names stay secrets.
        assert_eq!(h.result("file.read", params("keys/id_rsa"))["secret"], true);
        let checks = ok(&h, AdminRequest::Doctor);
        let lines: Vec<(String, String)> = checks
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["name"] == "secret names")
            .map(|c| {
                (
                    c["level"].as_str().unwrap().to_owned(),
                    c["detail"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0].0, "ok");
        assert!(
            lines[0]
                .1
                .contains("yours: no patterns, 1 exception (.env)"),
            "{lines:?}"
        );
        assert_eq!(lines[1].0, "warn");
        assert!(
            lines[1]
                .1
                .starts_with("your exception .env takes names from the built-in .env:"),
            "{lines:?}"
        );
        // An exception of yours wins over a pattern of yours; one that touches no built-in name is no warning.
        ok(&h, add("*.vault", false));
        ok(&h, except("public.vault", false));
        std::fs::write(h.root.join("public.vault"), "x\n").unwrap();
        assert_eq!(
            h.result("file.read", params("public.vault"))["secret"],
            false
        );
        let warnings = ok(&h, AdminRequest::Doctor)
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["name"] == "secret names" && c["level"] == "warn")
            .count();
        assert_eq!(warnings, 1);
        assert_eq!(ok(&h, except(".env", true))["changed"], true);
        assert_eq!(
            h.code(
                "file.save",
                json!({"project": PROJECT, "path": ".env", "baseHash": hash(&h, ".env"), "text": "x\n"})
            ),
            "secret-file"
        );
    }

    #[test]
    fn the_page_cannot_see_or_change_the_list() {
        let h = Harness::mine("s-page");
        for method in [
            "secrets.list",
            "secrets.add",
            "secrets.except",
            "secrets.set",
            "config.set",
            "settings.secrets",
        ] {
            assert_eq!(
                h.code(method, json!({"pattern": ".env"})),
                "unknown-method",
                "{method}"
            );
        }
        assert!(
            devtabd::policy::allowlist::method_names()
                .iter()
                .all(|m| !m.to_lowercase().contains("secret")),
            "{:?}",
            devtabd::policy::allowlist::method_names()
        );
        assert!(devtabd::state::lock(&h.sup.config).secrets.is_default());
    }

    #[test]
    fn each_bad_pattern_and_each_change_out_of_place_is_refused_and_changes_nothing() {
        let h = Harness::mine("s-refused");
        let code = |request| {
            let answer = h.admin_no_tty(request, None);
            h.admin_code(&answer)
        };
        ok(&h, add("*.vault", false));
        ok(&h, except("public.vault", false));
        let before = std::fs::read_to_string(h.sup.layout.config()).unwrap();
        for bad in [
            "",
            "  ",
            "*",
            "..",
            "cfg/prod.vault",
            "cfg\\x",
            "*.a*",
            "a\u{1}b",
            "a\u{202E}b",
        ] {
            assert_eq!(code(add(bad, false)), "invalid", "{bad:?}");
            assert_eq!(code(except(bad, false)), "invalid", "{bad:?}");
        }
        assert_eq!(code(add(&"x".repeat(129), false)), "invalid");
        // Not in the list taken from; built in; in the other list.
        assert_eq!(code(add("*.other", true)), "not-found");
        let message = |request| match h.admin_no_tty(request, None) {
            AdminResponse::Error { message, .. } => message,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            message(add(".env", true)),
            "`.env` is a built-in secret pattern and cannot be removed; `devtab secrets except .env` makes the names \
             it matches not secret"
        );
        assert_eq!(
            message(except(".env.example", true)),
            "`.env.example` is a built-in exception and cannot be removed; `devtab secrets add .env.example` makes \
             it a secret again"
        );
        assert_eq!(
            message(add("*.other", true)),
            "`*.other` is not one of your patterns; `devtab secrets list` shows them"
        );
        // The pattern is quoted the way the system's shells take it.
        let quoted = if cfg!(windows) {
            "\"*.VAULT\""
        } else {
            "'*.VAULT'"
        };
        assert_eq!(
            message(except("*.VAULT", false)),
            format!(
                "`*.VAULT` is one of your patterns; take it back first with `devtab secrets add --remove {quoted}`"
            )
        );
        assert_eq!(code(add(".env", true)), "not-found");
        assert_eq!(code(except(".env.example", true)), "not-found");
        assert_eq!(code(except("*.VAULT", false)), "invalid");
        assert_eq!(code(add("PUBLIC.vault", false)), "invalid");
        // Already there (also folded, or built in): ok, nothing written.
        for request in [
            add("*.VAULT", false),
            add(".env", false),
            except(".env.sample", false),
        ] {
            assert_eq!(ok(&h, request)["changed"], false);
        }
        assert_eq!(
            std::fs::read_to_string(h.sup.layout.config()).unwrap(),
            before
        );
        // At most 100 patterns in a list.
        for i in 1..100 {
            ok(&h, add(&format!("p{i}.vault"), false));
        }
        assert_eq!(code(add("p100.vault", false)), "invalid");
        // The journal counts, never names a pattern.
        let lines = h.journal();
        assert!(
            lines.iter().any(|l| l.contains("\"secrets-add\"")),
            "{lines:?}"
        );
        assert!(lines.iter().all(|l| !l.contains("vault")), "{lines:?}");
    }
}

/// The page's diagnostics (`log.write`, gate of the logs): only while the person accepts them; one rate for the whole
/// companion however many connections (S16); nothing below the disk floor; nothing a record holds forges a line or
/// names another connection (S13, S17); never the journal.
mod browser_log {
    use super::*;
    use common::Page;
    use devtab_log::config::{Format, LogConfig};

    const VISIT: &str = "v8Kq2Lr0";

    fn on(h: &Harness, change: impl FnOnce(&mut LogConfig)) {
        let mut c = LogConfig::default();
        c.browser.accept = true;
        change(&mut c);
        h.sup.browser_log.apply(&c, &c.directives);
    }

    fn off(h: &Harness) {
        let c = LogConfig::default();
        h.sup.browser_log.apply(&c, &c.directives);
    }

    fn record(level: &str, msg: &str) -> Value {
        json!({"t": 1_796_145_327_402_u64, "level": level, "cat": "projects.autosave", "msg": msg, "ctx": "page"})
    }

    fn batch(records: Vec<Value>) -> Value {
        json!({"visit": VISIT, "records": records})
    }

    fn text(h: &Harness) -> String {
        std::fs::read_to_string(h.sup.browser_log.path()).unwrap_or_default()
    }

    fn lines(h: &Harness) -> Vec<Value> {
        text(h)
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn state(h: &Harness) -> Value {
        h.result("companion.state", json!({}))["log"].clone()
    }

    fn offered(h: &Harness) -> bool {
        h.sup.offered_methods().contains(&"log.write".to_owned())
    }

    #[test]
    fn while_off_the_method_is_absent_and_refused() {
        let h = Harness::new("log-off");
        assert!(!offered(&h));
        assert_eq!(state(&h), json!({"browser": "off"}));
        let e = h.error("log.write", batch(vec![record("error", "a")]));
        assert_eq!(e.code, ErrorCode::UnknownMethod);
        assert_eq!(e.data.unwrap()["method"], "log.write");
        assert!(!h.sup.browser_log.path().exists());
        // Turned on by the person: listed, taken, and the state names the level.
        on(&h, |_| {});
        assert!(offered(&h));
        assert_eq!(state(&h), json!({"browser": "warn"}));
        let r = h.result("log.write", batch(vec![record("error", "a")]));
        assert_eq!(
            r,
            json!({"accepted": 1, "dropped": 0, "level": "warn", "retryAfterMs": null})
        );
        // Off again: refused at once on the open connection, nothing more written.
        off(&h);
        assert_eq!(
            h.code("log.write", batch(vec![record("error", "b")])),
            "unknown-method"
        );
        assert!(!offered(&h));
        assert_eq!(lines(&h).len(), 1);
        assert!(h.server.calls().is_empty());
    }

    #[test]
    fn ten_connections_get_no_more_than_the_rate_of_the_whole_companion() {
        let h = Harness::new("log-rate");
        on(&h, |c| c.browser.records_per_minute = 60);
        let pages: Vec<Page> = (2..12).map(|id| h.page(id, None)).collect();
        let mut accepted = 0;
        let mut refused = 0;
        for page in &pages {
            let records = (0..10).map(|i| record("warn", &format!("m{i}"))).collect();
            match page.call("log.write", batch(records)) {
                ServerFrame::Result { result, .. } => {
                    accepted += result["accepted"].as_u64().unwrap();
                    if result["dropped"].as_u64().unwrap() > 0 {
                        assert!(result["retryAfterMs"].as_u64().unwrap() >= 1000, "{result}");
                    }
                }
                ServerFrame::Error { error, .. } => {
                    assert_eq!(error.code, ErrorCode::RateLimited);
                    assert!(error.data.unwrap()["retryAfterMs"].as_u64().unwrap() >= 1000);
                    refused += 1;
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(accepted, 60);
        assert_eq!(refused, 4);
        assert_eq!(lines(&h).len(), 60);
        // Each record names the connection it came on.
        let conns: std::collections::BTreeSet<u64> = lines(&h)
            .iter()
            .map(|r| r["conn"].as_u64().unwrap())
            .collect();
        assert_eq!(conns, (2..8).collect());
        // Time refills it for everyone together: a second later, one record.
        h.clock.advance(1000);
        let r = pages[9].result(
            "log.write",
            batch(vec![record("warn", "a"), record("warn", "b")]),
        );
        assert_eq!(
            (r["accepted"].as_u64(), r["dropped"].as_u64()),
            (Some(1), Some(1))
        );
    }

    #[test]
    fn below_the_disk_floor_nothing_is_written() {
        let h = Harness::with_config("log-disk", |c| c.limits.disk_floor_bytes = u64::MAX);
        on(&h, |_| {});
        let e = h.error(
            "log.write",
            batch(vec![record("error", "a"), record("error", "b")]),
        );
        assert_eq!(e.code, ErrorCode::DiskLow);
        assert!(!h.sup.browser_log.path().exists());
        assert_eq!(h.sup.browser_log.totals().0.disk, 2);
    }

    #[test]
    fn long_texts_and_control_characters_cannot_forge_a_line() {
        let h = Harness::new("log-forge");
        on(&h, |_| {});
        let forged = "saved\n{\"ts\":\"x\",\"level\":\"error\",\"target\":\"devtabd::api\",\"msg\":\"forged\"}\r\u{1b}[31m\u{202E}gpj.exe\u{200B}\u{2066}";
        let mut long = record("error", &"é".repeat(300));
        long["fields"] = json!({"note": format!("a\tb\r\nc{}", "x".repeat(300)), "ok": true, "n": -1.5, "none": null});
        let r = h.result("log.write", batch(vec![record("warn", forged), long]));
        assert_eq!(
            (r["accepted"].as_u64(), r["dropped"].as_u64()),
            (Some(2), Some(0))
        );
        let written = text(&h);
        assert_eq!(written.lines().count(), 2, "{written}");
        for bad in ['\r', '\u{1b}', '\u{202E}', '\u{200B}', '\u{2066}'] {
            assert!(!written.contains(bad), "{bad:?} in {written}");
        }
        let records = lines(&h);
        assert_eq!(records[0]["target"], "browser");
        assert_eq!(records[0]["level"], "warn");
        assert_eq!(records[0]["msg"], forged);
        assert!(records[0].get("cut").is_none());
        assert_eq!(records[1]["cut"], true);
        assert_eq!(records[1]["msg"].as_str().unwrap().chars().count(), 200);
        let note = records[1]["fields"]["note"].as_str().unwrap();
        assert_eq!(note.chars().count(), 200);
        assert!(note.starts_with("a\tb\r\nc"));
        assert_eq!(records[1]["fields"]["ok"], true);
        assert_eq!(records[1]["fields"]["n"], -1.5);
        assert!(records[1]["fields"]["none"].is_null());
        // As text: one line each, marked as the browser's, the characters written \u{…}.
        on(&h, |c| c.format = Format::Text);
        h.result("log.write", batch(vec![record("warn", forged)]));
        let last = text(&h).lines().last().unwrap().to_owned();
        assert!(
            last.contains(" WARN  browser: saved\\u{a}{\"ts\""),
            "{last}"
        );
        assert!(
            last.contains("\\u{d}\\u{1b}[31m\\u{202e}gpj.exe\\u{200b}\\u{2066}"),
            "{last}"
        );
        assert!(!last.contains(" devtabd::api "), "{last}");
    }

    #[test]
    fn a_record_cannot_name_its_connection_or_its_source() {
        let h = Harness::new("log-conn");
        on(&h, |_| {});
        let page = h.page(5, None);
        let mut conn = record("warn", "conn");
        conn["conn"] = json!(99);
        let mut src = record("warn", "src");
        src["src"] = json!("companion");
        let mut target = record("warn", "target");
        target["target"] = json!("devtabd::api");
        let mut in_fields = record("warn", "in fields");
        in_fields["fields"] = json!({"conn": 99, "src": "companion"});
        let r = page.result("log.write", batch(vec![conn, src, target, in_fields]));
        assert_eq!(
            (r["accepted"].as_u64(), r["dropped"].as_u64()),
            (Some(1), Some(3))
        );
        let records = lines(&h);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["conn"], 5);
        assert_eq!(records[0]["src"], "browser");
        assert_eq!(records[0]["fields"]["conn"], 99);
        // `devtab log tail --conn 99` does not show it; `--conn 5` does.
        let raw = text(&h);
        let raw = raw.lines().next().unwrap();
        let shown = devtab_log::read::line(raw);
        assert_eq!(shown.conn, Some(5));
        assert!(
            shown.shown.contains(" browser: in fields "),
            "{}",
            shown.shown
        );
        assert!(shown.shown.contains(" fields.conn=99"), "{}", shown.shown);
        for (conn, kept) in [(99, false), (5, true)] {
            let filter = devtab_log::read::Filter {
                level: None,
                conn: Some(conn),
            };
            assert_eq!(filter.keeps(&shown), kept, "{conn}");
        }
    }

    #[test]
    fn a_misshapen_record_is_dropped_and_a_misshapen_batch_refused() {
        let h = Harness::new("log-shape");
        on(&h, |_| {});
        let with = |key: &str, value: Value| {
            let mut r = record("warn", key);
            r[key] = value;
            r
        };
        let many: serde_json::Map<String, Value> =
            (0..13).map(|i| (format!("f{i}"), json!(i))).collect();
        let mut no_ctx = record("warn", "no ctx");
        no_ctx.as_object_mut().unwrap().remove("ctx");
        let bad = vec![
            with("cat", json!("Projects")),
            with("cat", json!("a.b.c.d.e")),
            with("level", json!("fatal")),
            with("ctx", json!("devtools")),
            with("fields", json!({"Bad": 1})),
            with("fields", json!({"nested": {"a": 1}})),
            with("fields", json!({"list": [1]})),
            with("fields", Value::Object(many)),
            with("t", json!(-1)),
            no_ctx,
            json!("not a record"),
        ];
        let count = bad.len() as u64;
        let mut all = bad;
        all.push(record("warn", "good"));
        let r = h.result("log.write", batch(all));
        assert_eq!(
            (r["accepted"].as_u64(), r["dropped"].as_u64()),
            (Some(1), Some(count))
        );
        assert_eq!(lines(&h).len(), 1);
        assert_eq!(h.sup.browser_log.totals().0.shape, count);
        // The batch itself: refused whole, nothing written.
        let fifty_one = (0..51).map(|_| record("warn", "x")).collect::<Vec<_>>();
        let big = (0..50)
            .map(|_| {
                let mut r = record("warn", &"x".repeat(200));
                r["fields"] = json!({"a": "y".repeat(200), "b": "z".repeat(200)});
                r
            })
            .collect::<Vec<_>>();
        for (params, field) in [
            (batch(vec![]), "records"),
            (batch(fifty_one), "records"),
            (batch(big), "records"),
            (
                json!({"visit": "short", "records": [record("warn", "x")]}),
                "visit",
            ),
            (
                json!({"visit": "v8Kq2/Lr0", "records": [record("warn", "x")]}),
                "visit",
            ),
            (
                json!({"visit": VISIT, "records": [record("warn", "x")], "conn": 1}),
                "conn",
            ),
            (json!({"records": [record("warn", "x")]}), "visit"),
        ] {
            let e = h.error("log.write", params.clone());
            assert_eq!(e.code, ErrorCode::InvalidParams, "{params}");
            assert_eq!(e.data.unwrap()["field"], field, "{params}");
        }
        assert_eq!(lines(&h).len(), 1);
    }

    #[test]
    fn the_answer_names_the_level_and_nothing_below_it_is_written() {
        let h = Harness::new("log-level");
        on(&h, |_| {});
        let r = h.result(
            "log.write",
            batch(vec![
                record("debug", "d"),
                record("info", "i"),
                record("warn", "w"),
            ]),
        );
        assert_eq!(r["level"], "warn");
        assert_eq!(
            (r["accepted"].as_u64(), r["dropped"].as_u64()),
            (Some(1), Some(2))
        );
        // A directive naming the browser makes it stricter; the bare level does not count.
        let mut c = LogConfig::default();
        c.browser.accept = true;
        c.browser.level = "debug".into();
        h.sup.browser_log.apply(&c, "error,browser=error");
        assert_eq!(state(&h), json!({"browser": "error"}));
        let r = h.result(
            "log.write",
            batch(vec![record("warn", "w"), record("error", "e")]),
        );
        assert_eq!(r["level"], "error");
        assert_eq!(r["accepted"], 1);
        h.sup.browser_log.apply(&c, "error");
        assert_eq!(state(&h), json!({"browser": "debug"}));
        let msgs: Vec<Value> = lines(&h).iter().map(|r| r["msg"].clone()).collect();
        assert_eq!(msgs, [json!("w"), json!("e")]);
    }

    #[test]
    fn paths_and_secrets_are_cleaned_and_a_path_in_the_message_is_hidden() {
        let h = Harness::new("log-clean");
        on(&h, |_| {});
        let inside = h.root.join("src/app.txt");
        let mut r = record(
            "warn",
            &format!(
                "save of {} failed with ghp_abcdefghijklmnopqrstuvwxyz0123",
                inside.display()
            ),
        );
        r["fields"] = json!({
            "file": inside.display().to_string(),
            "home": h.home().join("notes/x.md").display().to_string(),
            "url": "https://user:hunter2@example.invalid/x",
            "authToken": "abc",
            "password": 5,
        });
        h.result("log.write", batch(vec![r]));
        let rec = &lines(&h)[0];
        assert_eq!(rec["msg"], "save of <path> failed with ***");
        let f = &rec["fields"];
        assert_eq!(f["file"], format!("{PROJECT}:src/app.txt"));
        assert_eq!(f["home"], "<path>");
        assert_eq!(f["url"], "https://***@example.invalid/x");
        assert_eq!(f["authToken"], "***");
        assert_eq!(f["password"], "***");
        assert!(!text(&h).contains(h.home().to_str().unwrap()));
    }

    #[test]
    fn the_journal_never_records_the_page_diagnostics() {
        let h = Harness::new("log-journal");
        on(&h, |c| c.browser.records_per_minute = 1);
        h.result(
            "log.write",
            batch(vec![record("warn", "a"), record("warn", "b")]),
        );
        assert_eq!(
            h.code("log.write", batch(vec![record("warn", "c")])),
            "rate-limited"
        );
        assert_eq!(h.code("log.write", batch(vec![])), "invalid-params");
        let journal = h.journal().join("\n");
        assert!(!journal.contains("log.write"), "{journal}");
        // What was dropped is counted for the summary of the debug log, not written record by record.
        let (dropped, written) = h.sup.browser_log.totals();
        assert_eq!((dropped.rate, written), (1, 1));
        assert_eq!(lines(&h).len(), 1);
    }
}

/// Scratches on disk (`scratch.*`): the page names a scratch only by the id the companion gave, never reaches outside
/// the companion's folder of scratches; every refusal of the rules of ids, names, languages, versions, sizes, counts,
/// the pause and the disk; files 0600 in a folder 0700; the server is never asked; the journal names no scratch's
/// name or text.
mod scratches {
    use super::*;

    fn make(h: &Harness, name: &str, text: &str) -> Value {
        h.result(
            "scratch.write",
            json!({"name": name, "language": "python", "text": text}),
        )
    }

    /// The permission bits as the system has them (`sys::privacy_mode`: on Windows 0700 or 0600 for a private
    /// folder or file).
    fn mode(path: &Path) -> u32 {
        devtabd::sys::privacy_mode(path, &std::fs::symlink_metadata(path).unwrap())
    }

    #[test]
    fn made_read_written_renamed_and_deleted_by_id_on_disk_privately() {
        let h = Harness::new("scratch-life");
        assert_eq!(h.result("scratch.list", json!({})), json!([]));
        let made = make(&h, "notes", "print(1)\n");
        let id = made["id"].as_str().unwrap().to_owned();
        assert!(devtab_companion_api::scratch::valid_id(&id), "{made}");
        assert_eq!(made["name"], "notes");
        assert_eq!(made["language"], "python");
        assert_eq!(made["size"], 9);
        let dir = h.sup.layout.scratches();
        let file = dir.join(format!("{id}.py"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "print(1)\n");
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&file), 0o600);
        let read = h.result("scratch.read", json!({"id": id}));
        assert_eq!(read["text"], "print(1)\n");
        assert_eq!(read["version"], made["version"]);
        // A write needs the version it started from; a stale one is a conflict with the version now.
        let written = h.result(
            "scratch.write",
            json!({"id": id, "baseVersion": made["version"], "text": "print(2)\n"}),
        );
        assert_ne!(written["version"], made["version"]);
        let e = h.error(
            "scratch.write",
            json!({"id": id, "baseVersion": made["version"], "text": "lost\n"}),
        );
        assert_eq!(e.code, ErrorCode::Conflict);
        assert_eq!(e.data.unwrap()["currentVersion"], written["version"]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "print(2)\n");
        // Renamed with a new language: its extension follows, its version stays.
        let renamed = h.result(
            "scratch.rename",
            json!({"id": id, "name": "plan", "language": "markdown"}),
        );
        assert_eq!(renamed["version"], written["version"]);
        assert!(dir.join(format!("{id}.md")).is_file());
        assert!(!file.exists());
        // Deleted: gone from the list, its file kept in `.deleted/`.
        assert_eq!(h.result("scratch.delete", json!({"id": id})), json!({}));
        assert_eq!(h.result("scratch.list", json!({})), json!([]));
        assert!(dir.join(".deleted").join(format!("{id}.md")).is_file());
        assert_eq!(h.code("scratch.read", json!({"id": id})), "not-found");
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
        // The journal names the scratch by its id: never its name or its text.
        let journal = h.journal().join("\n");
        for word in ["notes", "plan", "print("] {
            assert!(!journal.contains(word), "{word} in {journal}");
        }
        assert!(journal.contains(&id));
    }

    #[test]
    fn an_id_the_companion_did_not_give_or_a_path_is_no_scratch() {
        let h = Harness::new("scratch-ids");
        let dir = h.sup.layout.scratches();
        let outside = h.dir.path().join("secret.txt");
        std::fs::write(&outside, "secret").unwrap();
        // A symlink of a scratch's shape planted in the folder: not a scratch, never followed.
        common::symlink(&outside, dir.join("s_aaaaaaaaaa.txt")).unwrap();
        for id in [
            "s_aaaaaaaaaa",
            "s_bbbbbbbbbb",
            "../secret",
            "s_aaaaaaaaaa.txt",
            "/etc/passwd",
            "S_AAAAAAAAAA",
            "",
        ] {
            assert_eq!(
                h.code("scratch.read", json!({"id": id})),
                "not-found",
                "{id}"
            );
            assert_eq!(
                h.code("scratch.delete", json!({"id": id})),
                "not-found",
                "{id}"
            );
            assert_eq!(
                h.code("scratch.rename", json!({"id": id, "name": "x"})),
                "not-found",
                "{id}"
            );
            assert_eq!(
                h.code(
                    "scratch.write",
                    json!({"id": id, "baseVersion": "0", "text": "x"})
                ),
                "not-found",
                "{id}"
            );
        }
        assert_eq!(h.result("scratch.list", json!({})), json!([]));
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "secret");
        assert!(
            std::fs::symlink_metadata(dir.join("s_aaaaaaaaaa.txt"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        // A path is not a parameter.
        for params in [
            json!({"id": "s_aaaaaaaaaa", "path": "/etc/passwd"}),
            json!({"name": "a", "language": "text", "text": "", "path": "../x"}),
            json!({"name": "a", "language": "text", "text": "", "file": "x"}),
        ] {
            let method = if params.get("text").is_some() {
                "scratch.write"
            } else {
                "scratch.read"
            };
            let e = h.error(method, params);
            assert_eq!(e.code, ErrorCode::InvalidParams);
        }
        assert!(h.server.calls().is_empty());
    }

    #[test]
    fn names_and_languages_against_the_rules_are_refused_and_nothing_is_made() {
        let h = Harness::new("scratch-names");
        for name in [
            "",
            " lead",
            "trail ",
            ".hidden",
            "dot.",
            "a/b",
            "a\\b",
            "a:b",
            "a*b",
            "a?b",
            "a\"b",
            "a<b",
            "a>b",
            "a|b",
            "line\nbreak",
            "tab\there",
            "evil\u{202E}txt.exe",
            "zero\u{200B}width",
            "sep\u{2028}line",
            &"x".repeat(101),
        ] {
            let e = h.error(
                "scratch.write",
                json!({"name": name, "language": "text", "text": ""}),
            );
            assert_eq!(e.code, ErrorCode::InvalidParams, "{name:?}");
            assert_eq!(e.data.unwrap()["field"], "name", "{name:?}");
        }
        for language in ["", "Python", "c++", "a b", "../x", &"x".repeat(33)] {
            let e = h.error(
                "scratch.write",
                json!({"name": "a", "language": language, "text": ""}),
            );
            assert_eq!(e.data.unwrap()["field"], "language", "{language:?}");
        }
        // A new scratch needs a name and a language, and has no version yet; a write of one needs its version.
        for (params, field) in [
            (json!({"language": "text", "text": ""}), "name"),
            (json!({"name": "a", "text": ""}), "language"),
            (
                json!({"name": "a", "language": "text", "text": "", "baseVersion": "x"}),
                "baseVersion",
            ),
            (json!({"id": "s_aaaaaaaaaa", "text": ""}), "baseVersion"),
        ] {
            let e = h.error("scratch.write", params.clone());
            assert_eq!(e.code, ErrorCode::InvalidParams, "{params}");
            assert_eq!(e.data.unwrap()["field"], field, "{params}");
        }
        assert_eq!(h.result("scratch.list", json!({})), json!([]));
        // A name of 100 characters, a language the companion does not know: kept, the file `.txt`.
        let long = "й".repeat(100);
        let made = h.result(
            "scratch.write",
            json!({"name": long, "language": "zig", "text": "const x = 1;"}),
        );
        assert_eq!(made["language"], "zig");
        let id = made["id"].as_str().unwrap();
        assert!(h.sup.layout.scratches().join(format!("{id}.txt")).is_file());
        let e = h.error("scratch.rename", json!({"id": id, "name": "a/b"}));
        assert_eq!(e.data.unwrap()["field"], "name");
    }

    #[test]
    fn too_large_too_many_and_too_fast_are_refused_and_nothing_is_kept() {
        let h = Harness::with_config("scratch-limits", |c| {
            c.limits.max_scratches = 2;
            c.limits.max_scratch_bytes = 16;
        });
        let e = h.error(
            "scratch.write",
            json!({"name": "a", "language": "text", "text": "x".repeat(17)}),
        );
        assert_eq!(e.code, ErrorCode::TooLarge);
        assert_eq!(e.data.unwrap(), json!({"size": 17, "limit": 16}));
        let a = make(&h, "a", "x");
        make(&h, "b", "x");
        let e = h.error(
            "scratch.write",
            json!({"name": "c", "language": "text", "text": ""}),
        );
        assert_eq!(e.code, ErrorCode::TooManyScratches);
        assert_eq!(e.data.unwrap(), json!({"limit": 2}));
        let e = h.error(
            "scratch.write",
            json!({"id": a["id"], "baseVersion": a["version"], "text": "y".repeat(17)}),
        );
        assert_eq!(e.code, ErrorCode::TooLarge);
        assert_eq!(
            h.result("scratch.read", json!({"id": a["id"]}))["text"],
            "x"
        );
        // A file grown outside the page beyond the limit is not read.
        let file = h
            .sup
            .layout
            .scratches()
            .join(format!("{}.py", a["id"].as_str().unwrap()));
        std::fs::write(&file, "z".repeat(40)).unwrap();
        assert_eq!(h.code("scratch.read", json!({"id": a["id"]})), "too-large");
        // One write rate for the whole supervisor.
        let slow = Harness::with_config("scratch-rate", |c| c.limits.writes_per_second = 1);
        make(&slow, "a", "");
        let e = slow.error(
            "scratch.write",
            json!({"name": "b", "language": "text", "text": ""}),
        );
        assert_eq!(e.code, ErrorCode::RateLimited);
        assert_eq!(
            slow.result("scratch.list", json!({}))
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn writes_stop_while_paused_and_below_the_disk_floor_and_reads_go_on() {
        let h = Harness::new("scratch-pause");
        let a = make(&h, "a", "x");
        let id = a["id"].clone();
        h.sup.set_paused(true);
        for (method, params) in [
            (
                "scratch.write",
                json!({"name": "b", "language": "text", "text": ""}),
            ),
            (
                "scratch.write",
                json!({"id": id, "baseVersion": a["version"], "text": "y"}),
            ),
            ("scratch.rename", json!({"id": id, "name": "c"})),
            ("scratch.delete", json!({"id": id})),
        ] {
            assert_eq!(h.code(method, params), "paused", "{method}");
        }
        assert_eq!(h.result("scratch.read", json!({"id": id}))["text"], "x");
        assert_eq!(
            h.result("scratch.list", json!({}))
                .as_array()
                .unwrap()
                .len(),
            1
        );
        h.sup.set_paused(false);
        let low = Harness::with_config("scratch-disk", |c| c.limits.disk_floor_bytes = u64::MAX);
        let e = low.error(
            "scratch.write",
            json!({"name": "b", "language": "text", "text": ""}),
        );
        assert_eq!(e.code, ErrorCode::DiskLow);
        let data = e.data.unwrap();
        assert_eq!(data["usedBytes"], 0);
        assert_eq!(low.result("scratch.list", json!({})), json!([]));
    }

    #[test]
    fn a_file_edited_outside_the_page_has_a_new_version_and_one_not_utf8_is_read_as_windows_1252() {
        let h = Harness::new("scratch-outside");
        let a = make(&h, "a", "x");
        let file = h
            .sup
            .layout
            .scratches()
            .join(format!("{}.py", a["id"].as_str().unwrap()));
        // The edit outside gets a time a second later, set rather than waited for.
        let before = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::fs::write(&file, b"caf\xe9\n").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(before + std::time::Duration::from_secs(1))
            .unwrap();
        let read = h.result("scratch.read", json!({"id": a["id"]}));
        assert_ne!(read["version"], a["version"]);
        assert_eq!(read["text"], "café\n");
        let e = h.error(
            "scratch.write",
            json!({"id": a["id"], "baseVersion": a["version"], "text": "mine"}),
        );
        assert_eq!(e.code, ErrorCode::Conflict);
        // With the version read, the write goes through, as UTF-8, and leaves no executable bit.
        common::set_mode(&file, 0o755);
        let read = h.result("scratch.read", json!({"id": a["id"]}));
        h.result(
            "scratch.write",
            json!({"id": a["id"], "baseVersion": read["version"], "text": "café\n"}),
        );
        assert_eq!(std::fs::read(&file).unwrap(), "café\n".as_bytes());
        assert_eq!(mode(&file), 0o600);
    }
}

/// Completion (D66, level 2): `completion.names` from the server's index, `completion.paths` from the companion's own
/// listing of a folder. Both read in any project (the harness's project is "view"), have their own rate, and never
/// carry what the reading rules keep from the page.
mod completion {
    use super::*;
    use devtab_server_client::Command;

    fn names(prefix: &str) -> Value {
        json!({"project": PROJECT, "prefix": prefix})
    }

    fn paths(from: &str, prefix: &str) -> Value {
        json!({"project": PROJECT, "from": from, "prefix": prefix})
    }

    /// The server's index as a test scripts it: `indexing`, and the declarations it answers `find_symbols` with.
    fn index(h: &Harness, indexing: bool, symbols: Vec<Value>) {
        let symbols = Value::Array(symbols);
        h.server.set_answer(move |c| {
            Ok(match c {
                Command::IndexStatus => {
                    json!({"indexing": indexing, "files": 7, "symbols": 70})
                }
                Command::FindSymbols { .. } => symbols.clone(),
                other => common::FakeServer::default_answer(other)?,
            })
        });
    }

    fn sym(name: &str, kind: &str, container: Option<&str>, path: impl AsRef<Path>) -> Value {
        json!({
            "name": name, "kind": kind, "container": container, "path": path.as_ref(),
            "relPath": "ignored", "range": {"start": {"line": 0, "col": 0}, "end": {"line": 0, "col": 1}},
            "score": 1, "indices": [0],
        })
    }

    fn item_names(result: &Value) -> Vec<String> {
        result["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["name"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn names_continue_the_prefix_once_each_from_inside_the_project_only() {
        let h = Harness::new("names");
        let r = h.root.clone();
        index(
            &h,
            false,
            vec![
                sym("saveAll", "method", Some("Repo"), r.join("src/repo.ts")),
                // The same name elsewhere: offered once, as the server ranked it first.
                sym("saveAll", "function", None, r.join("src/other.ts")),
                sym("SaveButton", "class", None, r.join("src/ui.tsx")),
                sym("save_file", "function", Some(""), r.join("src/io.rs")),
                // What the fuzzy search also finds but does not continue the word: left out.
                sym("isSaved", "function", None, r.join("src/io.rs")),
                sym("sa", "variable", None, r.join("src/io.rs")),
                // Never: outside the project, under `.git`, in a secret file, in the file being edited.
                sym("saveOutside", "function", None, "/elsewhere/x.ts"),
                sym("saveGit", "function", None, r.join(".git/hooks/x.sh")),
                sym("saveToken", "key", None, r.join("config/.env")),
                sym("saveHere", "function", None, r.join("src/app.ts")),
                sym("saveWeird", "somethingNew", None, r.join("src/w.ts")),
            ],
        );
        let result = h.result(
            "completion.names",
            json!({"project": PROJECT, "prefix": "sa", "path": "src/app.ts"}),
        );
        assert_eq!(
            item_names(&result),
            ["saveAll", "SaveButton", "save_file", "saveWeird"]
        );
        assert_eq!(result["complete"], true);
        assert_eq!(
            result["items"][0],
            json!({"name": "saveAll", "kind": "method", "container": "Repo", "path": "src/repo.ts"})
        );
        // An empty container is no container; a kind the companion does not know is `unknown`.
        assert!(result["items"][2].get("container").is_none());
        assert_eq!(result["items"][3]["kind"], "unknown");
        let text = result.to_string();
        assert!(!text.contains(h.root.to_str().unwrap()), "{text}");
        // Asked for in this order, and nothing else.
        assert_eq!(h.server.calls(), ["index_status", "find_symbols"]);
        // Without the edited file, its own declaration is offered too.
        let all = h.result("completion.names", names("save"));
        assert!(item_names(&all).contains(&"saveHere".to_owned()));
    }

    #[test]
    fn names_are_not_complete_while_indexing_or_when_cut() {
        let h = Harness::new("names-complete");
        let r = h.root.clone();
        index(
            &h,
            true,
            vec![sym("alpha", "function", None, r.join("src/a.rs"))],
        );
        let result = h.result("completion.names", names("al"));
        assert_eq!(item_names(&result), ["alpha"]);
        assert_eq!(result["complete"], false);
        index(
            &h,
            false,
            (0..5)
                .map(|i| sym(&format!("alpha{i}"), "function", None, r.join("src/a.rs")))
                .collect(),
        );
        let cut = h.result(
            "completion.names",
            json!({"project": PROJECT, "prefix": "al", "limit": 3}),
        );
        assert_eq!(item_names(&cut), ["alpha0", "alpha1", "alpha2"]);
        assert_eq!(cut["complete"], false);
        // As many answers as the companion asks for: there may be more.
        index(
            &h,
            false,
            (0..devtabd::api::completion::SERVER_ASK)
                .map(|i| sym(&format!("beta{i}"), "function", None, r.join("src/b.rs")))
                .collect(),
        );
        let full = h.result(
            "completion.names",
            json!({"project": PROJECT, "prefix": "be", "limit": 100}),
        );
        assert_eq!(full["items"].as_array().unwrap().len(), 100);
        assert_eq!(full["complete"], false);
    }

    #[test]
    fn a_css_class_or_id_is_asked_for_with_its_leading_dot_or_hash() {
        let h = Harness::new("names-css");
        let r = h.root.clone();
        index(
            &h,
            false,
            vec![
                sym(".card", "class", None, r.join("web/a.css")),
                sym(".card-title", "class", None, r.join("web/a.css")),
                sym("#cart", "property", None, r.join("web/a.css")),
                sym("cardTitle", "function", None, r.join("web/a.ts")),
            ],
        );
        assert_eq!(
            item_names(&h.result("completion.names", names(".ca"))),
            [".card", ".card-title"]
        );
        assert_eq!(
            item_names(&h.result("completion.names", names("#ca"))),
            ["#cart"]
        );
        assert_eq!(
            item_names(&h.result("completion.names", names("ca"))),
            ["cardTitle"]
        );
    }

    #[test]
    fn names_refuse_what_is_not_a_word_and_never_reach_the_server() {
        let h = Harness::new("names-refused");
        for prefix in [
            "",
            ".",
            "a.b",
            "A::b",
            "..x",
            "a#x",
            "a b",
            "a/b",
            "a\u{1}",
            &"x".repeat(65),
        ] {
            let e = h.error("completion.names", names(prefix));
            assert_eq!(e.code, ErrorCode::InvalidParams, "{prefix:?}");
            assert_eq!(e.data.unwrap()["field"], "prefix", "{prefix:?}");
        }
        assert_eq!(
            h.code("completion.names", names(&"x".repeat(64))),
            "ok",
            "64 characters is the longest prefix"
        );
        h.server.clear();
        for limit in [0, 101] {
            let e = h.error(
                "completion.names",
                json!({"project": PROJECT, "prefix": "a", "limit": limit}),
            );
            assert_eq!(e.data.unwrap()["field"], "limit");
        }
        for path in ["/etc/passwd", "../x", ".git/config", "a\\b"] {
            let code = h.code(
                "completion.names",
                json!({"project": PROJECT, "prefix": "a", "path": path}),
            );
            assert!(
                code == "invalid-path" || code == "protected-path",
                "{path}: {code}"
            );
        }
        assert_eq!(
            h.code(
                "completion.names",
                json!({"project": PROJECT, "prefix": "a", "kinds": ["class"]})
            ),
            "invalid-params"
        );
        assert_eq!(
            h.code(
                "completion.names",
                json!({"project": "p_zzzzzzzzzz", "prefix": "a"})
            ),
            "not-found"
        );
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
    }

    #[test]
    fn paths_list_the_folder_of_the_file_and_the_root_never_secrets_git_or_links_out() {
        let h = Harness::new("paths");
        let result = h.result("completion.paths", paths("src/app.txt", ""));
        let got = item_names(&result);
        // The folder of the file first, then the root, folders first, each name once.
        for name in [
            "app.txt", "new.txt", "docs", "src", "keys", "build", "link-in", "crlf.txt",
        ] {
            assert!(got.contains(&name.to_owned()), "{name} in {got:?}");
        }
        for name in [".git", ".env", ".gitignore", "link-out", "link-git"] {
            assert!(!got.contains(&name.to_owned()), "{name} in {got:?}");
        }
        let kind = |name: &str| {
            result["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["name"] == name)
                .unwrap()["kind"]
                .clone()
        };
        assert_eq!(kind("docs"), "dir");
        // A symlink that stays inside is offered as what it leads to.
        assert_eq!(kind("link-in"), "file");
        let dirs_first: Vec<&str> = result["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["kind"].as_str().unwrap())
            .collect();
        assert!(
            dirs_first
                .windows(2)
                .all(|w| !(w[0] == "file" && w[1] == "dir")),
            "{dirs_first:?}"
        );
        assert_eq!(result["complete"], true);
        // Matched without case on what follows the last `/`.
        assert_eq!(
            item_names(&h.result("completion.paths", paths("src/app.txt", "../DO"))),
            ["docs"]
        );
        assert_eq!(
            item_names(&h.result("completion.paths", paths("src/app.txt", "/docs/re"))),
            ["readme.md"]
        );
        // `./` and `../` from the file's folder only.
        let up = item_names(&h.result("completion.paths", paths("src/app.txt", "./")));
        assert_eq!(up, ["app.txt", "new.txt"]);
        // Dot names only when asked for; never `.git`, never a secret.
        assert_eq!(
            item_names(&h.result("completion.paths", paths("src/app.txt", "../."))),
            [".gitignore"]
        );
        // A secret is never offered, even typed out.
        assert!(
            item_names(&h.result("completion.paths", paths("docs/readme.md", "/keys/"))).is_empty()
        );
        let cut = h.result(
            "completion.paths",
            json!({"project": PROJECT, "from": "src/app.txt", "prefix": "", "limit": 2}),
        );
        assert_eq!(cut["items"].as_array().unwrap().len(), 2);
        assert_eq!(cut["complete"], false);
        assert!(
            h.server.calls().iter().all(|c| c == "fs_read_dir"),
            "{:?}",
            h.server.calls()
        );
    }

    #[test]
    fn paths_never_look_outside_the_project_or_into_git() {
        let h = Harness::new("paths-outside");
        let looked: std::sync::Arc<std::sync::Mutex<Vec<std::path::PathBuf>>> =
            std::sync::Arc::default();
        let seen = looked.clone();
        h.server.set_answer(move |c| {
            if let Command::FsReadDir { path } = c {
                seen.lock().unwrap().push(path.as_path().to_path_buf());
            }
            common::FakeServer::default_answer(c)
        });
        for prefix in [
            "../../",
            "../../../etc/",
            "/../",
            "/..",
            "../.git/",
            "../.GIT/hooks/",
            "../link-out/",
            "../link-git/",
            "../sub/.git/",
            "../no/such/",
        ] {
            let result = h.result("completion.paths", paths("src/app.txt", prefix));
            assert!(
                result["items"].as_array().unwrap().is_empty(),
                "{prefix}: {result}"
            );
        }
        let root = h.root.clone();
        for dir in looked.lock().unwrap().iter() {
            assert!(dir.starts_with(&root), "{}", dir.display());
            assert!(
                !dir.components()
                    .any(|c| c.as_os_str().eq_ignore_ascii_case(".git")),
                "{}",
                dir.display()
            );
        }
    }

    #[test]
    fn paths_refuse_a_bad_file_or_prefix_before_the_server() {
        let h = Harness::new("paths-refused");
        assert_eq!(h.code("completion.paths", paths("", "a")), "invalid-params");
        assert_eq!(
            h.code("completion.paths", paths("/etc/passwd", "")),
            "invalid-path"
        );
        assert_eq!(
            h.code("completion.paths", paths("../x.txt", "")),
            "invalid-path"
        );
        assert_eq!(
            h.code("completion.paths", paths(".git/config", "")),
            "protected-path"
        );
        assert_eq!(
            h.code("completion.paths", paths("link-out/x.txt", "")),
            "outside-project"
        );
        assert_eq!(
            h.code("completion.paths", paths("no/such/x.txt", "")),
            "not-found"
        );
        assert_eq!(
            h.code("completion.paths", paths("src/app.txt/x", "")),
            "not-found"
        );
        for prefix in ["a\u{1}", "a\\b", &"a".repeat(4097)] {
            let e = h.error("completion.paths", paths("src/app.txt", prefix));
            assert_eq!(e.data.unwrap()["field"], "prefix");
        }
        for limit in [0, 101] {
            assert_eq!(
                h.code(
                    "completion.paths",
                    json!({"project": PROJECT, "from": "src/app.txt", "prefix": "", "limit": limit})
                ),
                "invalid-params"
            );
        }
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
    }

    #[test]
    fn completion_has_its_own_rate_apart_from_the_reads() {
        let h = Harness::with_config("completion-rate", |c| {
            c.limits.completions_per_second = 20;
            c.limits.reads_per_second = 50;
        });
        for _ in 0..20 {
            assert_eq!(h.code("completion.paths", paths("src/app.txt", "a")), "ok");
        }
        let e = h.error("completion.names", names("a"));
        assert_eq!(e.code, ErrorCode::RateLimited);
        assert!(e.data.unwrap()["retryAfterMs"].as_u64().unwrap() > 0);
        // The reads are untouched by the editor's questions…
        for _ in 0..50 {
            assert_eq!(h.code("companion.state", json!({})), "ok");
        }
        assert_eq!(h.code("companion.state", json!({})), "rate-limited");
        // …and once time passes, completion answers again though the reads are spent.
        h.clock.advance(50);
        assert_eq!(h.code("completion.paths", paths("src/app.txt", "a")), "ok");
        assert_eq!(h.code("companion.state", json!({})), "ok");
    }

    #[test]
    fn a_cancelled_question_leaves_the_connection_working() {
        let h = Harness::new("completion-cancel");
        index(
            &h,
            false,
            vec![sym("alpha", "function", None, h.root.join("src/a.rs"))],
        );
        // The page drops a question it no longer needs: before its answer is read, and one already answered.
        h.send(
            json!({"type": "call", "id": 900, "method": "completion.names", "params": names("al")}),
        );
        assert_eq!(h.send(json!({"type": "cancel", "id": 900})), Flow::Continue);
        assert_eq!(
            h.send(json!({"type": "cancel", "id": 12345})),
            Flow::Continue
        );
        let ServerFrame::Result { id, result } = h.recv() else {
            panic!()
        };
        assert_eq!(id, 900);
        assert_eq!(item_names(&result), ["alpha"]);
        // Nothing more for the cancels: the next answer is the next call's.
        assert_eq!(
            item_names(&h.result("completion.names", names("alp"))),
            ["alpha"]
        );
        assert!(h.out.try_recv().is_err());
    }

    #[test]
    fn only_refusals_are_journaled_and_completion_goes_on_while_writing_is_paused() {
        let h = Harness::new("completion-journal");
        index(
            &h,
            false,
            vec![sym("alpha", "function", None, h.root.join("src/a.rs"))],
        );
        let before = h.journal().len();
        assert_eq!(h.code("completion.names", names("al")), "ok");
        assert_eq!(h.code("completion.paths", paths("src/app.txt", "")), "ok");
        assert_eq!(h.journal().len(), before, "{:?}", h.journal());
        assert_eq!(h.code("completion.names", names("a.b")), "invalid-params");
        assert_eq!(
            h.code("completion.paths", paths("../x", "")),
            "invalid-path"
        );
        let lines = h.journal();
        assert_eq!(lines.len(), before + 2, "{lines:?}");
        assert!(
            lines[before].contains("\"completion.names\"")
                && lines[before].contains("invalid-params")
        );
        assert!(!lines.iter().any(|l| l.contains(h.root.to_str().unwrap())));
        assert_eq!(h.code("companion.pause", json!({})), "ok");
        assert_eq!(h.code("completion.names", names("al")), "ok");
        assert_eq!(h.code("completion.paths", paths("src/app.txt", "")), "ok");
    }

    #[test]
    fn welcome_offers_both_and_no_precise_completion_exists() {
        let h = Harness::new("completion-offered");
        let offered = h.sup.offered_methods();
        for name in ["completion.names", "completion.paths"] {
            assert!(offered.contains(&name.to_owned()), "{name}");
        }
        for name in [
            "completion.precise",
            "completion.members",
            "completion.resolve",
            "completion.inline",
            "lsp_completion",
            "path_completions",
            "find_symbols",
        ] {
            assert_eq!(h.code(name, names("a")), "unknown-method", "{name}");
        }
        assert!(h.server.calls().is_empty());
    }
}

/// Navigation by name (D64): `symbols.find`, `symbols.outline`, `symbols.status` and the event `symbols.changed`.
/// The server's index and outline as tests script them; what the page may not read never shows.
mod symbols {
    use super::*;
    use devtab_server_client::Command;

    fn find(name: &str) -> Value {
        json!({"project": PROJECT, "name": name})
    }

    fn range(line: u32, from: u32, to: u32) -> Value {
        json!({"start": {"line": line, "col": from}, "end": {"line": line, "col": to}})
    }

    fn sym(name: &str, kind: &str, container: Option<&str>, path: impl AsRef<Path>) -> Value {
        json!({
            "name": name, "kind": kind, "container": container, "path": path.as_ref(),
            "relPath": "ignored", "range": range(3, 4, 4 + u32::try_from(name.len()).unwrap()),
            "score": 1, "indices": [0],
        })
    }

    /// The server as a test scripts it: the index (`indexing`, the declarations `find_symbols` answers) and the
    /// outline `doc_outline` gives for any open document.
    fn server(h: &Harness, indexing: bool, symbols: Vec<Value>, outline: Value) {
        let symbols = Value::Array(symbols);
        h.server.set_answer(move |c| {
            Ok(match c {
                Command::IndexStatus => {
                    json!({"indexing": indexing, "files": 7, "symbols": 70})
                }
                Command::FindSymbols { .. } => symbols.clone(),
                Command::DocOpen { path } => {
                    let text = std::fs::read_to_string(path.as_path()).unwrap_or_default();
                    json!({"id": 41, "text": text, "version": 0, "encoding": "utf-8", "hasBom": false,
                           "lineEnding": "lf", "large": false, "readOnly": false})
                }
                Command::DocOutline { doc } => {
                    assert_eq!(*doc, 41);
                    outline.clone()
                }
                Command::DocClose { .. } => Value::Null,
                other => common::FakeServer::default_answer(other)?,
            })
        });
    }

    fn names_and_paths(result: &Value) -> Vec<(String, String)> {
        result["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| {
                (
                    i["name"].as_str().unwrap().to_owned(),
                    i["path"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    #[test]
    fn find_gives_every_exact_declaration_from_inside_the_project_only() {
        let h = Harness::new("symbols-find");
        let r = h.root.clone();
        server(
            &h,
            false,
            vec![
                sym("save", "method", Some("Repo"), r.join("src/repo.ts")),
                // The same name elsewhere: every declaration is given (a list to choose from).
                sym("save", "function", Some(""), r.join("src/io.rs")),
                // What the fuzzy search also finds: not the name.
                sym("saveAll", "method", Some("Repo"), r.join("src/repo.ts")),
                sym("Save", "class", None, r.join("src/ui.tsx")),
                sym("isSaved", "function", None, r.join("src/io.rs")),
                // Never: outside the project, under `.git`, in a secret file (by name, the person's too).
                sym("save", "function", None, "/elsewhere/x.ts"),
                sym("save", "function", None, r.join(".git/hooks/x.sh")),
                sym("save", "function", None, r.join(".GIT/x.sh")),
                sym("save", "key", None, r.join("config/.env")),
                sym("save", "function", None, r.join("keys/id_rsa")),
                sym("save", "somethingNew", None, r.join("src/w.ts")),
            ],
            json!([]),
        );
        let result = h.result("symbols.find", find("save"));
        assert_eq!(
            names_and_paths(&result),
            [
                ("save".to_owned(), "src/repo.ts".to_owned()),
                ("save".to_owned(), "src/io.rs".to_owned()),
                ("save".to_owned(), "src/w.ts".to_owned()),
            ]
        );
        assert_eq!(
            result["items"][0],
            json!({"name": "save", "kind": "method", "container": "Repo", "path": "src/repo.ts",
                   "range": range(3, 4, 8)})
        );
        // An empty container is no container; a kind the companion does not know is `unknown`.
        assert!(result["items"][1].get("container").is_none());
        assert_eq!(result["items"][2]["kind"], "unknown");
        assert_eq!(result["indexing"], false);
        assert_eq!(result["complete"], true);
        let text = result.to_string();
        assert!(!text.contains(h.root.to_str().unwrap()), "{text}");
        assert!(!text.contains("elsewhere"), "{text}");
        assert_eq!(h.server.calls(), ["index_status", "find_symbols"]);
        // `exact: false`: what the fuzzy search found, in its order, through the same rules.
        let fuzzy = h.result(
            "symbols.find",
            json!({"project": PROJECT, "name": "save", "exact": false}),
        );
        let names: Vec<_> = names_and_paths(&fuzzy)
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(
            names,
            ["save", "save", "saveAll", "Save", "isSaved", "save"]
        );
        // Only the kinds asked for.
        let kinds = h.result(
            "symbols.find",
            json!({"project": PROJECT, "name": "save", "kinds": ["method", "class"], "exact": false}),
        );
        let names: Vec<_> = names_and_paths(&kinds)
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(names, ["save", "saveAll", "Save"]);
    }

    #[test]
    fn find_says_while_the_index_is_built_and_when_the_answer_is_cut() {
        let h = Harness::new("symbols-indexing");
        let r = h.root.clone();
        server(
            &h,
            true,
            vec![sym("alpha", "function", None, r.join("src/a.rs"))],
            json!([]),
        );
        let result = h.result("symbols.find", find("alpha"));
        assert_eq!(result["items"].as_array().unwrap().len(), 1);
        assert_eq!(result["indexing"], true);
        assert_eq!(result["complete"], false);
        server(
            &h,
            false,
            (0..5)
                .map(|i| sym("alpha", "function", None, r.join(format!("src/a{i}.rs"))))
                .collect(),
            json!([]),
        );
        let cut = h.result(
            "symbols.find",
            json!({"project": PROJECT, "name": "alpha", "limit": 3}),
        );
        assert_eq!(cut["items"].as_array().unwrap().len(), 3);
        assert_eq!(
            (cut["indexing"].clone(), cut["complete"].clone()),
            (json!(false), json!(false))
        );
        // As many answers as the companion asks for: there may be more.
        server(
            &h,
            false,
            (0..devtabd::api::index::SERVER_ASK)
                .map(|i| sym("beta", "function", None, r.join(format!("src/b{i}.rs"))))
                .collect(),
            json!([]),
        );
        let full = h.result(
            "symbols.find",
            json!({"project": PROJECT, "name": "beta", "limit": 200}),
        );
        assert_eq!(full["items"].as_array().unwrap().len(), 200);
        assert_eq!(full["complete"], false);
    }

    #[test]
    fn a_css_class_or_id_is_found_with_its_leading_dot_or_hash() {
        let h = Harness::new("symbols-css");
        let r = h.root.clone();
        server(
            &h,
            false,
            vec![
                sym(".card", "class", None, r.join("web/a.css")),
                sym("card", "function", None, r.join("web/a.ts")),
                sym("#card", "property", None, r.join("web/a.css")),
            ],
            json!([]),
        );
        for (name, path) in [
            (".card", "web/a.css"),
            ("card", "web/a.ts"),
            ("#card", "web/a.css"),
        ] {
            assert_eq!(
                names_and_paths(&h.result("symbols.find", find(name))),
                [(name.to_owned(), path.to_owned())]
            );
        }
    }

    #[test]
    fn find_refuses_what_is_not_a_name_and_never_reaches_the_server() {
        let h = Harness::new("symbols-find-refused");
        for name in [
            "",
            ".",
            "a.b",
            "A::b",
            "Repo.save",
            "..x",
            "a#x",
            "a b",
            "a/b",
            "a\u{1}",
            &"x".repeat(257),
        ] {
            let e = h.error("symbols.find", find(name));
            assert_eq!(e.code, ErrorCode::InvalidParams, "{name:?}");
            assert_eq!(e.data.unwrap()["field"], "name", "{name:?}");
        }
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
        assert_eq!(
            h.code("symbols.find", find(&"x".repeat(256))),
            "ok",
            "256 characters is the longest name"
        );
        h.server.clear();
        for limit in [0, 201] {
            let e = h.error(
                "symbols.find",
                json!({"project": PROJECT, "name": "a", "limit": limit}),
            );
            assert_eq!(e.data.unwrap()["field"], "limit");
        }
        let e = h.error(
            "symbols.find",
            json!({"project": PROJECT, "name": "a", "kinds": []}),
        );
        assert_eq!(e.data.unwrap()["field"], "kinds");
        for bad in [
            json!({"project": PROJECT, "name": "a", "kinds": ["lsp"]}),
            json!({"project": PROJECT, "name": "a", "exact": "yes"}),
            json!({"project": PROJECT, "name": "a", "path": "src/a.rs"}),
            json!({"project": PROJECT, "name": "a", "filter": "types"}),
            json!({"project": PROJECT, "query": "a"}),
        ] {
            assert_eq!(
                h.code("symbols.find", bad.clone()),
                "invalid-params",
                "{bad}"
            );
        }
        assert_eq!(
            h.code(
                "symbols.find",
                json!({"project": "p_zzzzzzzzzz", "name": "a"})
            ),
            "not-found"
        );
        assert_eq!(
            h.code("symbols.status", json!({"project": "p_zzzzzzzzzz"})),
            "not-found"
        );
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
    }

    fn outline_node(name: &str, kind: &str, children: Value) -> Value {
        json!({"name": name, "detail": "fn()", "kind": kind, "range": range(1, 0, 20),
               "selection_range": range(1, 7, 7 + u32::try_from(name.len()).unwrap()),
               "children": children, "visibility": "public"})
    }

    #[test]
    fn outline_reads_the_file_as_file_read_does_and_closes_its_document() {
        let h = Harness::new("symbols-outline");
        server(
            &h,
            false,
            vec![],
            json!([
                outline_node("Repo", "class", json!([outline_node("save", "method", json!([]))])),
                {"name": "x", "kind": "somethingNew", "range": range(9, 0, 1), "selection_range": range(9, 0, 1),
                 "children": [], "detail": "", "visibility": "friend"},
            ]),
        );
        let result = h.result("symbols.outline", params("src/app.txt"));
        assert_eq!(
            h.server.calls(),
            ["fs_probe", "doc_open", "doc_outline", "doc_close"]
        );
        assert_eq!(result["complete"], true);
        assert_eq!(
            result["items"][0],
            json!({"name": "Repo", "kind": "class", "detail": "fn()", "range": range(1, 0, 20),
                   "selectionRange": range(1, 7, 11), "visibility": "public",
                   "children": [{"name": "save", "kind": "method", "detail": "fn()", "range": range(1, 0, 20),
                                 "selectionRange": range(1, 7, 11), "visibility": "public", "children": []}]})
        );
        // A kind the companion does not know is `unknown`; an empty detail and an unknown visibility are left out.
        assert_eq!(
            result["items"][1],
            json!({"name": "x", "kind": "unknown", "range": range(9, 0, 1), "selectionRange": range(9, 0, 1),
                   "children": []})
        );
        // Through a symlink inside the project, as `file.read` reads it.
        h.server.clear();
        assert_eq!(h.code("symbols.outline", params("link-in")), "ok");
        // The document is closed when the outline fails too.
        h.server.set_answer(|c| match c {
            Command::DocOpen { .. } => Ok(
                json!({"id": 5, "text": "x", "version": 0, "encoding": "utf-8", "hasBom": false,
                       "lineEnding": "lf", "large": false}),
            ),
            Command::DocOutline { .. } => Err(devtab_server_client::ServerError::Ide {
                kind: "notFound".into(),
                message: "no document".into(),
            }),
            Command::DocClose { doc } => {
                assert_eq!(*doc, 5);
                Ok(Value::Null)
            }
            other => common::FakeServer::default_answer(other),
        });
        h.server.clear();
        assert_ne!(h.code("symbols.outline", params("src/app.txt")), "ok");
        assert_eq!(
            h.server.calls(),
            ["fs_probe", "doc_open", "doc_outline", "doc_close"]
        );
    }

    #[test]
    fn outline_is_cut_at_its_limit() {
        let h = Harness::with_config("symbols-outline-cut", |c| c.limits.max_outline_items = 3);
        let leaves: Vec<Value> = (0..5)
            .map(|i| outline_node(&format!("m{i}"), "method", json!([])))
            .collect();
        server(
            &h,
            false,
            vec![],
            json!([outline_node("A", "class", Value::Array(leaves))]),
        );
        let result = h.result("symbols.outline", params("src/app.txt"));
        assert_eq!(result["complete"], false);
        let children: Vec<_> = result["items"][0]["children"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(children, ["m0", "m1"]);
    }

    #[test]
    fn a_secret_file_has_no_outline_and_the_server_is_not_asked() {
        let h = Harness::with_config("symbols-outline-secret", |c| {
            c.secrets.names.push("*.local.ts".into());
        });
        std::fs::write(
            h.root.join("src/config.local.ts"),
            "export const token = 1;\n",
        )
        .unwrap();
        server(
            &h,
            false,
            vec![],
            json!([outline_node("token", "constant", json!([]))]),
        );
        for path in [".env", "keys/id_rsa", "src/config.local.ts"] {
            let result = h.result("symbols.outline", params(path));
            assert_eq!(result, json!({"items": [], "complete": true}), "{path}");
        }
        assert_eq!(
            h.code("symbols.outline", params("keys/id_rsa.missing")),
            "not-found"
        );
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
        // And their declarations are not found either.
        let r = h.root.clone();
        server(
            &h,
            false,
            vec![sym(
                "token",
                "constant",
                None,
                r.join("src/config.local.ts"),
            )],
            json!([]),
        );
        assert_eq!(h.result("symbols.find", find("token"))["items"], json!([]));
    }

    #[test]
    fn outline_refuses_what_file_read_refuses_before_any_document_opens() {
        let h = Harness::new("symbols-outline-refused");
        server(&h, false, vec![], json!([]));
        for (path, code) in [
            ("/etc/passwd", "invalid-path"),
            ("../x", "invalid-path"),
            ("a\\b", "invalid-path"),
            ("src/../src/app.txt", "invalid-path"),
            (".git/config", "protected-path"),
            (".GIT/config", "protected-path"),
            ("link-git", "protected-path"),
            ("link-out", "outside-project"),
            ("no-such.txt", "not-found"),
            ("src", "not-found"),
            ("", "not-found"),
            ("image.bin", "binary"),
            ("big.txt", "too-large"),
        ] {
            assert_eq!(h.code("symbols.outline", params(path)), code, "{path}");
        }
        assert!(
            !h.server
                .calls()
                .iter()
                .any(|c| c == "doc_open" || c == "doc_outline"),
            "{:?}",
            h.server.calls()
        );
        assert_eq!(
            h.code(
                "symbols.outline",
                json!({"project": PROJECT, "path": "src/app.txt", "doc": 1})
            ),
            "invalid-params"
        );
    }

    #[test]
    fn status_and_the_event_carry_the_index_state_only_to_subscribers() {
        let h = Harness::new("symbols-status");
        server(&h, true, vec![], json!([]));
        assert_eq!(
            h.result("symbols.status", json!({"project": PROJECT})),
            json!({"indexing": true, "files": 7, "symbols": 70})
        );
        assert_eq!(h.server.calls(), ["index_status"]);
        let state = json!({"type": "indexState", "indexing": false, "files": 12, "symbols": 345});
        // Not subscribed: nothing.
        devtabd::api::events::on_server_event(&h.sup, Some(PROJECT), &state);
        assert!(h.out.try_recv().is_err());
        assert_eq!(
            h.code("events.subscribe", json!({"project": PROJECT})),
            "ok"
        );
        devtabd::api::events::on_server_event(&h.sup, Some(PROJECT), &state);
        let ServerFrame::Event {
            name,
            project,
            data,
        } = h.recv()
        else {
            panic!()
        };
        assert_eq!(
            (name.as_str(), project.as_deref()),
            ("symbols.changed", Some(PROJECT))
        );
        assert_eq!(
            data,
            json!({"indexing": false, "files": 12, "symbols": 345})
        );
        // Another window's, and a notification without the state: nothing.
        devtabd::api::events::on_server_event(&h.sup, Some("p_zzzzzzzzzz"), &state);
        devtabd::api::events::on_server_event(
            &h.sup,
            Some(PROJECT),
            &json!({"type": "indexState"}),
        );
        assert!(h.out.try_recv().is_err());
    }

    #[test]
    fn symbols_read_in_a_view_project_while_paused_from_the_reads_budget() {
        let h = Harness::with_config("symbols-rate", |c| {
            c.limits.reads_per_second = 6;
            c.limits.completions_per_second = 1_000_000;
        });
        server(&h, false, vec![], json!([]));
        assert_eq!(h.code("companion.pause", json!({})), "ok");
        assert_eq!(h.code("symbols.find", find("a")), "ok");
        assert_eq!(h.code("symbols.outline", params("src/app.txt")), "ok");
        assert_eq!(h.code("symbols.status", json!({"project": PROJECT})), "ok");
        assert_eq!(h.code("companion.state", json!({})), "ok");
        assert_eq!(h.code("symbols.find", find("a")), "ok");
        let e = h.error("symbols.status", json!({"project": PROJECT}));
        assert_eq!(e.code, ErrorCode::RateLimited);
        // A success is journaled like every read; no line names a path of the machine.
        let lines = h.journal();
        assert!(
            lines.iter().any(|l| l.contains("\"symbols.outline\"")),
            "{lines:?}"
        );
        assert!(!lines.iter().any(|l| l.contains(h.root.to_str().unwrap())));
    }

    #[test]
    fn welcome_offers_the_three_and_the_event_and_nothing_precise() {
        let h = Harness::new("symbols-offered");
        let offered = h.sup.offered_methods();
        for name in ["symbols.find", "symbols.outline", "symbols.status"] {
            assert!(offered.contains(&name.to_owned()), "{name}");
        }
        assert!(
            devtab_companion_api::events::event_names().contains(&"symbols.changed".to_owned())
        );
        for name in [
            "symbols.goto",
            "symbols.definition",
            "symbols.references",
            "symbols.workspace",
            "lsp_goto",
            "lsp_workspace_symbols",
            "nav_index_definitions",
            "find_symbols",
            "doc_outline",
            "index_status",
        ] {
            assert_eq!(h.code(name, find("a")), "unknown-method", "{name}");
        }
        assert!(h.server.calls().is_empty());
    }
}

/// The git history (D71): `git.refs`, `git.log`, `git.show`, `git.changes`, `git.diff`, `git.fileAt`, `git.blame`,
/// `git.blockHistory`. Reads in any project (the harness's is "view") and while writing is paused; a revision is
/// HEAD or a commit's id, never a name or an option; paths follow the rules of paths, and what is read from disk
/// the rules of history; what the server answers about files outside the project is counted, never named.
mod git_history {
    use super::*;
    use devtab_server_client::commands::Rev;
    use devtab_server_client::{Command, ServerError};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    const HEAD: &str = "1111111111111111111111111111111111111111";
    const PARENT: &str = "2222222222222222222222222222222222222222";
    const MAIN: &str = "3333333333333333333333333333333333333333";

    fn commit(id: &str, parents: &[&str], email: &str, refs: &[&str]) -> Value {
        json!({
            "id": id, "shortId": &id[..7], "parents": parents, "author": "Ann", "email": email,
            "timeMs": 1_767_225_600_000.0, "summary": format!("Commit {}", &id[..1]),
            "message": format!("Commit {}\n\nThe body.\n", &id[..1]), "refs": refs,
        })
    }

    fn rev_text(rev: &Rev) -> String {
        match rev {
            Rev::Head => "HEAD".into(),
            Rev::Index => ":0".into(),
            Rev::Commit(id) => id.clone(),
        }
    }

    /// A repository the test scripts: its root (the project's, unless a test says another), two commits on HEAD and a
    /// `main`, the person's address, and what `extra` answers first. Every command is recorded.
    struct Repo {
        commands: Arc<Mutex<Vec<Command>>>,
    }

    fn scripted(
        h: &Harness,
        root: PathBuf,
        extra: impl Fn(&Command) -> Option<Value> + Send + Sync + 'static,
    ) -> Repo {
        let commands = Arc::new(Mutex::new(Vec::new()));
        let seen = commands.clone();
        let project_root = h.root.clone();
        let server = h.server.clone();
        h.server.set_answer(move |c| {
            seen.lock().unwrap().push(c.clone());
            if let Some(v) = extra(c) {
                return Ok(v);
            }
            // The documents of the files on disk, as the fake server keeps them.
            if let Some(answer) = server.write_answer(c) {
                return answer;
            }
            Ok(match c {
                // Every commit holds the files on disk and those the tests name, gone or renamed since.
                Command::VcsRevisionChildren { directory, .. } => {
                    let mut names: Vec<Value> = std::fs::read_dir(directory.as_path())
                        .map_or_default(|entries| {
                            entries
                                .flatten()
                                .map(|e| json!(e.file_name().to_string_lossy()))
                                .collect()
                        });
                    names.extend(["gone.txt", "old.md", "new.md"].map(|n| json!(n)));
                    Value::Array(names)
                }
                Command::VcsRoots => json!([{"root": root, "head": "feature", "headCommit": HEAD}]),
                Command::VcsConfigGet { key, .. } => match key.as_str() {
                    "user.email" => json!("me@example.invalid"),
                    "user.name" => json!("Ann"),
                    _ => Value::Null,
                },
                Command::VcsLog { query, .. } => match query.start.as_ref().map(rev_text).as_deref() {
                    None | Some("HEAD" | "1111111") => json!([
                        commit(HEAD, &[PARENT], "ME@example.invalid ", &["HEAD", "feature", "tag: v1"]),
                        commit(PARENT, &[], "other@example.invalid", &[]),
                    ]),
                    Some(id) if HEAD.starts_with(id) => json!([commit(HEAD, &[PARENT], "x", &[])]),
                    Some(id) if PARENT.starts_with(id) => json!([commit(PARENT, &[], "x", &[])]),
                    Some(id) if MAIN.starts_with(id) => json!([commit(MAIN, &[PARENT], "x", &["main"])]),
                    Some(_) => {
                        return Err(ServerError::Ide {
                            kind: "invalid".into(),
                            message: "bad revision".into(),
                        });
                    }
                },
                Command::VcsBranchInfo { .. } => {
                    json!({"head": "feature", "headCommit": HEAD, "upstream": null})
                }
                Command::VcsBranches { .. } => json!([
                    {"name": "feature", "remote": false, "current": true, "upstream": null, "commit": HEAD},
                    {"name": "main", "remote": false, "current": false, "upstream": "origin/main", "commit": MAIN},
                    {"name": "origin/main", "remote": true, "current": false, "upstream": null, "commit": MAIN},
                ]),
                Command::VcsLogRefs { .. } => json!({
                    "HEAD": HEAD, "feature": HEAD, "main": MAIN, "tag: v1": HEAD, "tag: bad\u{1}": HEAD,
                }),
                Command::VcsMergeBase { .. } => json!(PARENT),
                Command::VcsCommitFiles { .. } | Command::VcsDiffRevisions { .. } => json!([
                    {"path": "src/app.txt", "kind": "modified", "oldPath": null},
                    {"path": "docs/new.md", "kind": "renamed", "oldPath": "docs/old.md"},
                    {"path": ".env", "kind": "added", "oldPath": null},
                ]),
                Command::VcsDiffWithWorktree { .. } => {
                    json!([{"path": "src/app.txt", "kind": "modified", "oldPath": null}])
                }
                Command::VcsDiffNumstat { .. } => json!([
                    {"path": "src/app.txt", "oldPath": null, "added": 3, "removed": 1},
                    {"path": "docs/new.md", "oldPath": "docs/old.md", "added": 0, "removed": 0},
                ]),
                Command::VcsFileAt { path, .. } => {
                    // The path in the repository, `/` between its parts as git names it (on Windows the
                    // supervisor's path has `\`).
                    let rel = path.as_path().strip_prefix(&project_root).unwrap();
                    let rel: Vec<_> = rel.iter().map(|part| part.to_string_lossy()).collect();
                    json!(format!("old text of {}\n", rel.join("/")))
                }
                Command::VcsDiffHunks { .. } => {
                    json!([{"oldStart": 0, "oldLines": 1, "start": 0, "lines": 1}])
                }
                Command::VcsBlame { text, .. } => {
                    let n = text.split_inclusive('\n').count();
                    let mut lines = vec![json!({
                        "commit": HEAD, "author": "Ann", "timeMs": 1.0, "summary": "Commit 1",
                    })];
                    for _ in 1..n {
                        lines.push(json!({
                            "commit": "0000000000000000000000000000000000000000",
                            "author": "Not Committed Yet", "timeMs": 0.0, "summary": "",
                        }));
                    }
                    Value::Array(lines)
                }
                Command::VcsBlockHistory { .. } => json!({
                    "headLines": [0, 1],
                    "revisions": [
                        {"id": HEAD, "shortId": "1111111", "author": "Ann", "email": "me@example.invalid",
                         "timeMs": 2.0, "summary": "Commit 1", "path": "src/app.txt", "before": "a\n",
                         "after": "b\n", "beforeLine": 0, "afterLine": 0},
                        {"id": PARENT, "shortId": "2222222", "author": "Bob", "email": "bob@example.invalid",
                         "timeMs": 1.0, "summary": "Commit 2", "path": "../elsewhere/app.txt", "before": "",
                         "after": "a\n", "beforeLine": 0, "afterLine": 0},
                    ],
                }),
                other => FakeServer::default_answer(other)?,
            })
        });
        Repo { commands }
    }

    impl Repo {
        fn sent(&self) -> Vec<Command> {
            self.commands.lock().unwrap().clone()
        }
    }

    fn p(extra: Value) -> Value {
        let mut v = json!({"project": PROJECT});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    /// One call of each method that succeeds on the scripted repository.
    fn one_of_each() -> Vec<(&'static str, Value)> {
        vec![
            ("git.refs", p(json!({}))),
            ("git.log", p(json!({}))),
            ("git.show", p(json!({"sha": HEAD}))),
            ("git.changes", p(json!({"to": HEAD}))),
            ("git.diff", p(json!({"to": HEAD, "path": "src/app.txt"}))),
            (
                "git.fileAt",
                p(json!({"rev": "HEAD", "path": "src/app.txt"})),
            ),
            ("git.blame", p(json!({"path": "src/app.txt"}))),
            (
                "git.blockHistory",
                p(json!({"path": "src/app.txt", "start": 0, "end": 1})),
            ),
        ]
    }

    #[test]
    fn every_method_reads_in_a_view_project_and_while_writing_is_paused() {
        let h = Harness::new("history-view");
        let _repo = scripted(&h, h.root.clone(), |_| None);
        for paused in [false, true] {
            h.sup.set_paused(paused);
            for (method, params) in one_of_each() {
                h.result(method, params);
            }
        }
    }

    #[test]
    fn an_unknown_project_is_not_found_before_anything_else() {
        let h = Harness::new("history-project");
        let repo = scripted(&h, h.root.clone(), |_| None);
        for (method, mut params) in one_of_each() {
            params["project"] = json!("p_zzzzzzzzzz");
            params["sha"] = json!("main");
            assert_eq!(h.code(method, params), "not-found", "{method}");
        }
        assert!(repo.sent().is_empty());
    }

    #[test]
    fn a_revision_is_head_or_an_id_never_a_name_a_range_or_an_option() {
        let h = Harness::new("history-revisions");
        let repo = scripted(&h, h.root.clone(), |_| None);
        for bad in [
            "main",
            "origin/main",
            "v1",
            "HEAD~1",
            "HEAD^",
            "@{u}",
            "abc",
            "--output=/tmp/x",
            "-n1",
            "1111111..HEAD",
            "1111111 ",
            "",
        ] {
            for (method, params) in [
                ("git.log", p(json!({"ref": bad}))),
                ("git.show", p(json!({"sha": bad}))),
                ("git.changes", p(json!({"to": bad}))),
                ("git.changes", p(json!({"from": bad, "to": "now"}))),
                ("git.diff", p(json!({"to": bad, "path": "src/app.txt"}))),
                (
                    "git.diff",
                    p(json!({"from": bad, "to": HEAD, "path": "src/app.txt"})),
                ),
                ("git.fileAt", p(json!({"rev": bad, "path": "src/app.txt"}))),
                ("git.blame", p(json!({"rev": bad, "path": "src/app.txt"}))),
            ] {
                assert_eq!(h.code(method, params), "invalid-params", "{method} {bad:?}");
            }
        }
        // `now` is the files on disk, only as the new side.
        assert_eq!(
            h.code("git.show", p(json!({"sha": "now"}))),
            "invalid-params"
        );
        assert_eq!(
            h.code("git.changes", p(json!({"from": "now", "to": HEAD}))),
            "invalid-params"
        );
        assert!(repo.sent().is_empty(), "{:?}", repo.sent());
    }

    #[test]
    fn the_server_gets_ids_and_the_project_s_own_paths_only() {
        let h = Harness::new("history-sent");
        let repo = scripted(&h, h.root.clone(), |_| None);
        h.result(
            "git.log",
            p(json!({"ref": "2222222", "path": "docs", "text": "fix", "author": "ann", "limit": 2})),
        );
        let log = repo
            .sent()
            .into_iter()
            .find_map(|c| match c {
                Command::VcsLog { query, .. } => Some(query),
                _ => None,
            })
            .unwrap();
        assert_eq!(log.start, Some(Rev::Commit("2222222".into())));
        assert_eq!(log.path.unwrap().as_path(), h.root.join("docs"));
        // A folder: no following of renames; one commit more than the page, to tell whether there is a next page.
        assert!(!log.follow);
        assert_eq!((log.skip, log.limit), (0, 3));
        assert!(log.summary_only && log.request.is_some());
        // A file's log follows its renames.
        h.result("git.log", p(json!({"path": "src/app.txt"})));
        let follow = repo.sent().into_iter().rev().find_map(|c| match c {
            Command::VcsLog { query, .. } => Some(query.follow),
            _ => None,
        });
        assert_eq!(follow, Some(true));
        // Every command names the repository's root and paths inside the project.
        for c in repo.sent() {
            let named: Vec<&std::path::Path> = match &c {
                Command::VcsLog { repo, query } => {
                    let mut v = vec![repo.as_path()];
                    v.extend(query.path.as_ref().map(AbsPathExt::path));
                    v
                }
                Command::VcsConfigGet { repo, .. } => vec![repo.as_path()],
                _ => Vec::new(),
            };
            for path in named {
                assert!(path.starts_with(&h.root), "{c:?}");
            }
        }
    }

    trait AbsPathExt {
        fn path(&self) -> &std::path::Path;
    }

    impl AbsPathExt for devtab_server_client::AbsPath {
        fn path(&self) -> &std::path::Path {
            self.as_path()
        }
    }

    #[test]
    fn paths_follow_the_rules_of_paths_before_the_server_is_asked() {
        let h = Harness::new("history-paths");
        let repo = scripted(&h, h.root.clone(), |_| None);
        for (path, code) in [
            ("../outside/secret.txt", "invalid-path"),
            ("/etc/hosts", "invalid-path"),
            ("src/../../x", "invalid-path"),
            ("a\u{1}b", "invalid-path"),
            (".git/config", "protected-path"),
            ("src/.GIT/config", "protected-path"),
            ("", "not-found"),
        ] {
            for (method, params) in [
                ("git.log", p(json!({"path": path}))),
                ("git.diff", p(json!({"to": HEAD, "path": path}))),
                (
                    "git.diff",
                    p(json!({"to": HEAD, "path": "src/app.txt", "oldPath": path})),
                ),
                ("git.fileAt", p(json!({"rev": HEAD, "path": path}))),
                ("git.blame", p(json!({"path": path}))),
                (
                    "git.blockHistory",
                    p(json!({"path": path, "start": 0, "end": 0})),
                ),
            ] {
                // The whole project's log is `path` "".
                if method == "git.log" && path.is_empty() {
                    continue;
                }
                assert_eq!(h.code(method, params), code, "{method} {path:?}");
            }
        }
        assert!(repo.sent().is_empty(), "{:?}", repo.sent());
    }

    #[test]
    fn what_is_read_from_disk_is_a_regular_file_inside_the_project_never_a_symlink() {
        let h = Harness::new("history-disk");
        let _repo = scripted(&h, h.root.clone(), |_| None);
        for link in ["link-out", "link-in", "link-git", "src"] {
            for (method, params) in [
                ("git.diff", p(json!({"to": "now", "path": link}))),
                ("git.blame", p(json!({"path": link}))),
                (
                    "git.blockHistory",
                    p(json!({"path": link, "start": 0, "end": 0})),
                ),
            ] {
                assert_eq!(h.code(method, params), "not-found", "{method} {link}");
            }
        }
        assert!(
            !h.server
                .calls()
                .iter()
                .any(|c| c == "vcs_blame" || c == "vcs_block_history"),
            "{:?}",
            h.server.calls()
        );
        // Blame of a commit's file: the server also opens the path on disk, so a symlink standing there now is refused.
        for link in ["link-out", "link-in", "link-git"] {
            assert_eq!(
                h.code("git.blame", p(json!({"path": link, "rev": HEAD}))),
                "not-found",
                "{link}"
            );
        }
        // A file gone from disk is no side now, and read from a revision as text.
        let gone = h.result("git.diff", p(json!({"to": "now", "path": "gone.txt"})));
        assert_eq!(gone["new"], json!({"text": null, "exists": false}));
        let at = h.result("git.fileAt", p(json!({"rev": HEAD, "path": "gone.txt"})));
        assert_eq!(at["text"], "old text of gone.txt\n");
        // Binary on disk: not read.
        assert_eq!(
            h.code("git.blame", p(json!({"path": "image.bin"}))),
            "binary"
        );
    }

    #[test]
    fn files_outside_the_project_are_counted_never_named() {
        let h = Harness::new("history-outside");
        // The project is the folder `src` of the repository at the fixture's root... seen from a project `src`:
        // the repository is one level up.
        let parent = h.root.parent().unwrap().to_path_buf();
        let _repo = scripted(&h, parent, |c| match c {
            Command::VcsCommitFiles { .. } => Some(json!([
                {"path": "repo/src/app.txt", "kind": "modified", "oldPath": null},
                {"path": "repo/docs/new.md", "kind": "renamed", "oldPath": "outside/old.md"},
                {"path": "outside/secret.txt", "kind": "modified", "oldPath": null},
                {"path": "repo/.git/config", "kind": "modified", "oldPath": null},
                {"path": "repo/../outside/x", "kind": "modified", "oldPath": null},
                {"path": "/etc/hosts", "kind": "modified", "oldPath": null},
                {"path": "repo/a\u{1}b", "kind": "added", "oldPath": null},
            ])),
            Command::VcsDiffNumstat { .. } => Some(json!([])),
            _ => None,
        });
        let show = h.result("git.show", p(json!({"sha": HEAD})));
        let paths: Vec<&str> = show["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["path"].as_str().unwrap())
            .collect();
        assert_eq!(paths, ["docs/new.md", "src/app.txt"]);
        assert_eq!(show["outside"], 5);
        // A rename from outside the project: its old path is not named.
        assert_eq!(show["files"][0]["renamedFrom"], Value::Null);
        assert!(!show.to_string().contains("outside/"), "{show}");
        assert!(!show.to_string().contains("secret.txt"), "{show}");
        assert!(!show.to_string().contains("hosts"), "{show}");
        // The project's log is the commits that touched its folder.
        h.result("git.log", p(json!({})));
        let log = h.server.calls();
        assert!(log.contains(&"vcs_log".to_owned()));
        // A block's earlier path outside the project is not named.
        let block = h.result(
            "git.blockHistory",
            p(json!({"path": "src/app.txt", "start": 0, "end": 1})),
        );
        assert_eq!(block["revisions"][0]["path"], Value::Null);
    }

    #[test]
    fn the_project_s_log_inside_a_larger_repository_is_its_folder_s() {
        let h = Harness::new("history-folder");
        let parent = h.root.parent().unwrap().to_path_buf();
        let repo = scripted(&h, parent, |_| None);
        h.result("git.log", p(json!({})));
        let path = repo.sent().into_iter().find_map(|c| match c {
            Command::VcsLog { query, .. } => Some(query.path),
            _ => None,
        });
        assert_eq!(
            path.flatten().map(|p| p.as_path().to_path_buf()),
            Some(h.root.clone())
        );
    }

    #[test]
    fn secrets_are_listed_and_read_with_their_mark() {
        let h = Harness::new("history-secrets");
        let _repo = scripted(&h, h.root.clone(), |_| None);
        let show = h.result("git.show", p(json!({"sha": HEAD})));
        let env = show["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == ".env")
            .unwrap()
            .clone();
        assert_eq!(env["secret"], true);
        let at = h.result("git.fileAt", p(json!({"rev": HEAD, "path": ".env"})));
        assert_eq!(at["secret"], true);
        assert_eq!(at["exists"], true);
        let diff = h.result("git.diff", p(json!({"to": HEAD, "path": "keys/id_rsa"})));
        assert_eq!(diff["secret"], true);
    }

    #[test]
    fn a_project_outside_any_repository_has_an_empty_log_and_nothing_else() {
        let h = Harness::new("history-none");
        // The fake server's default: no repository.
        let refs = h.result("git.refs", p(json!({})));
        assert_eq!(refs["repository"], false);
        assert_eq!(refs["branches"], json!([]));
        assert_eq!(
            h.result("git.log", p(json!({}))),
            json!({"commits": [], "next": null})
        );
        for (method, params) in one_of_each().into_iter().skip(2) {
            assert_eq!(h.code(method, params), "not-found", "{method}");
        }
    }

    #[test]
    fn an_unknown_commit_is_not_found() {
        let h = Harness::new("history-unknown");
        let _repo = scripted(&h, h.root.clone(), |_| None);
        for (method, params) in [
            ("git.log", p(json!({"ref": "abcdef0"}))),
            ("git.show", p(json!({"sha": "abcdef0"}))),
            ("git.changes", p(json!({"to": "abcdef0"}))),
            (
                "git.diff",
                p(json!({"to": "abcdef0", "path": "src/app.txt"})),
            ),
            (
                "git.fileAt",
                p(json!({"rev": "abcdef0", "path": "src/app.txt"})),
            ),
            (
                "git.blame",
                p(json!({"rev": "abcdef0", "path": "src/app.txt"})),
            ),
        ] {
            assert_eq!(h.code(method, params), "not-found", "{method}");
        }
    }

    #[test]
    fn the_log_pages_by_position_and_marks_the_person_s_commits() {
        let h = Harness::new("history-log");
        let repo = scripted(&h, h.root.clone(), |_| None);
        let page = h.result("git.log", p(json!({"limit": 1})));
        assert_eq!(page["commits"].as_array().unwrap().len(), 1);
        let c = &page["commits"][0];
        assert_eq!(c["sha"], HEAD);
        assert_eq!(c["short"], "1111111");
        // The address compared without case and spaces around, as `git.status.head.mine`.
        assert_eq!(c["mine"], true);
        assert_eq!(c["timeMs"], 1_767_225_600_000_u64);
        assert_eq!(
            c["refs"],
            json!([
                {"name": "HEAD", "kind": "head"},
                {"name": "feature", "kind": "branch"},
                {"name": "v1", "kind": "tag"},
            ])
        );
        let next = page["next"].as_str().unwrap().to_owned();
        h.result("git.log", p(json!({"limit": 1, "cursor": next})));
        let skip = repo.sent().into_iter().rev().find_map(|c| match c {
            Command::VcsLog { query, .. } => Some(query.skip),
            _ => None,
        });
        assert_eq!(skip, Some(1));
        // The last page has no next.
        let last = h.result("git.log", p(json!({"limit": 2})));
        assert_eq!(last["next"], Value::Null);
        assert_eq!(last["commits"][1]["mine"], false);
        for bad in ["", "1", "o", "o-1", "oo1", "o99999999999"] {
            assert_eq!(
                h.code("git.log", p(json!({"cursor": bad}))),
                "invalid-params",
                "{bad:?}"
            );
        }
        for (field, value) in [
            ("limit", json!(0)),
            ("limit", json!(201)),
            ("text", json!("")),
            ("text", json!("a\nb")),
            ("author", json!("x".repeat(201))),
        ] {
            assert_eq!(
                h.code("git.log", p(json!({ field: value }))),
                "invalid-params",
                "{field}"
            );
        }
    }

    #[test]
    fn refs_name_branches_and_tags_by_their_commits_and_choose_main() {
        let h = Harness::new("history-refs");
        let _repo = scripted(&h, h.root.clone(), |_| None);
        let refs = h.result("git.refs", p(json!({})));
        assert_eq!(refs["repository"], true);
        assert_eq!(refs["head"], json!({"branch": "feature", "sha": HEAD}));
        assert_eq!(refs["main"], "main");
        assert_eq!(refs["branches"][1]["sha"], MAIN);
        // A name with a control character is not listed.
        assert_eq!(refs["tags"], json!([{"name": "v1", "sha": HEAD}]));
        assert_eq!(refs["truncated"], false);
        // On `main` itself, its remote is what a branch is compared with.
        let h = Harness::new("history-refs-main");
        let _repo = scripted(&h, h.root.clone(), |c| match c {
            Command::VcsBranches { .. } => Some(json!([
                {"name": "main", "remote": false, "current": true, "upstream": null, "commit": MAIN},
                {"name": "origin/main", "remote": true, "current": false, "upstream": null, "commit": MAIN},
            ])),
            _ => None,
        });
        assert_eq!(h.result("git.refs", p(json!({})))["main"], "origin/main");
    }

    #[test]
    fn a_commit_lists_its_files_with_counted_lines() {
        let h = Harness::new("history-show");
        let _repo = scripted(&h, h.root.clone(), |_| None);
        let show = h.result("git.show", p(json!({"sha": "1111111"})));
        assert_eq!(show["sha"], HEAD);
        assert_eq!(show["message"], "Commit 1\n\nThe body.\n");
        assert_eq!(show["parents"], json!([PARENT]));
        assert_eq!(
            show["files"],
            json!([
                {"path": ".env", "change": "added", "renamedFrom": null, "added": 0, "removed": 0,
                 "secret": true},
                {"path": "docs/new.md", "change": "renamed", "renamedFrom": "docs/old.md", "added": 0,
                 "removed": 0, "secret": false},
                {"path": "src/app.txt", "change": "modified", "renamedFrom": null, "added": 3, "removed": 1,
                 "secret": false},
            ])
        );
        // The first commit: no lines counted (no parent to count from).
        let first = h.result("git.show", p(json!({"sha": PARENT})));
        assert_eq!(first["files"][0]["added"], Value::Null);
        assert!(!h.server.calls().is_empty());
    }

    #[test]
    fn changes_compare_two_commits_the_disk_or_a_branch_since_it_parted() {
        let h = Harness::new("history-changes");
        let repo = scripted(&h, h.root.clone(), |_| None);
        let c = h.result("git.changes", p(json!({"to": HEAD})));
        // Without `from`: the first parent.
        assert_eq!(
            (c["from"].as_str(), c["to"].as_str()),
            (Some(PARENT), Some(HEAD))
        );
        let now = h.result("git.changes", p(json!({"to": "now"})));
        assert_eq!(
            (now["from"].as_str(), now["to"].as_str()),
            (Some(HEAD), Some("now"))
        );
        assert_eq!(now["files"][0]["added"], Value::Null);
        let branch = h.result(
            "git.changes",
            p(json!({"from": MAIN, "to": "now", "mergeBase": true})),
        );
        assert_eq!(branch["from"], PARENT);
        let base = repo.sent().into_iter().find_map(|c| match c {
            Command::VcsMergeBase { a, b, .. } => Some((a, b)),
            _ => None,
        });
        assert_eq!(
            base,
            Some((Rev::Commit(MAIN.into()), Rev::Commit(HEAD.into())))
        );
        // `mergeBase` compares with `from`'s side: it needs `from`.
        assert_eq!(
            h.code("git.changes", p(json!({"to": "now", "mergeBase": true}))),
            "invalid-params"
        );
        // No common ancestor: nothing to compare with.
        let h = Harness::new("history-no-base");
        let _repo = scripted(&h, h.root.clone(), |c| {
            matches!(c, Command::VcsMergeBase { .. }).then(|| Value::Null)
        });
        assert_eq!(
            h.code(
                "git.changes",
                p(json!({"from": MAIN, "to": HEAD, "mergeBase": true}))
            ),
            "not-found"
        );
    }

    #[test]
    fn a_file_s_diff_has_both_texts_and_its_hunks() {
        let h = Harness::new("history-diff");
        let _repo = scripted(&h, h.root.clone(), |_| None);
        let d = h.result(
            "git.diff",
            p(json!({"to": HEAD, "path": "docs/new.md", "oldPath": "docs/old.md"})),
        );
        assert_eq!(d["old"]["text"], "old text of docs/old.md\n");
        assert_eq!(d["new"]["text"], "old text of docs/new.md\n");
        assert_eq!(d["hunks"].as_array().unwrap().len(), 1);
        assert_eq!(d["from"], PARENT);
        // The disk side.
        let now = h.result("git.diff", p(json!({"to": "now", "path": "crlf.txt"})));
        assert_eq!(now["flags"]["crlf"], true);
        assert_eq!(now["to"], "now");
        // A binary side: no texts, no hunks.
        let h = Harness::new("history-diff-binary");
        let _repo = scripted(&h, h.root.clone(), |c| {
            matches!(c, Command::VcsFileAt { .. }).then(|| json!("BIN\u{0}x"))
        });
        let b = h.result("git.diff", p(json!({"to": HEAD, "path": "src/app.txt"})));
        assert_eq!(b["flags"]["binary"], true);
        assert_eq!(b["old"], json!({"text": null, "exists": true}));
        assert_eq!(b["hunks"], json!([]));
        let at = h.result("git.fileAt", p(json!({"rev": HEAD, "path": "src/app.txt"})));
        assert_eq!(
            (at["binary"].as_bool(), at["text"].is_null()),
            (Some(true), true)
        );
    }

    #[test]
    fn a_file_not_in_the_commit_or_a_folder_there_does_not_exist() {
        let h = Harness::new("history-missing");
        let _repo = scripted(&h, h.root.clone(), |c| match c {
            // The commit's `src` holds a folder `app.txt/`, and no `new.txt`.
            Command::VcsRevisionChildren { .. } => Some(json!(["src/app.txt/", "src/other.txt"])),
            _ => None,
        });
        let at = h.result("git.fileAt", p(json!({"rev": HEAD, "path": "src/new.txt"})));
        assert_eq!(
            (
                at["exists"].as_bool(),
                at["text"].is_null(),
                at["hash"].is_null()
            ),
            (Some(false), true, true)
        );
        assert!(!h.server.calls().contains(&"vcs_file_at".to_owned()));
        let other = h.result(
            "git.fileAt",
            p(json!({"rev": HEAD, "path": "src/other.txt"})),
        );
        assert_eq!(other["exists"], true);
        assert_eq!(other["hash"].as_str().map(str::len), Some(64));
        assert_eq!(
            h.code("git.blame", p(json!({"rev": HEAD, "path": "src/new.txt"}))),
            "not-found"
        );
    }

    #[test]
    fn blame_names_each_commit_once_and_the_lines_not_committed() {
        let h = Harness::new("history-blame");
        let repo = scripted(&h, h.root.clone(), |_| None);
        let b = h.result(
            "git.blame",
            p(json!({"path": "src/app.txt", "text": "one\ntwo\nthree\n"})),
        );
        assert_eq!(b["lines"], json!([0, null, null]));
        assert_eq!(
            b["commits"],
            json!([{"sha": HEAD, "short": "1111111", "summary": "Commit 1", "author": "Ann", "mine": true,
                    "timeMs": 1}])
        );
        // The page's text goes to the server; the disk's when it sends none; a commit's text with `rev`.
        let texts: Vec<(String, Option<Rev>)> = repo
            .sent()
            .into_iter()
            .filter_map(|c| match c {
                Command::VcsBlame { text, revision, .. } => Some((text, revision)),
                _ => None,
            })
            .collect();
        assert_eq!(texts, [("one\ntwo\nthree\n".to_owned(), None)]);
        h.result(
            "git.blame",
            p(json!({"path": "src/app.txt", "rev": "HEAD"})),
        );
        let last = repo.sent().into_iter().rev().find_map(|c| match c {
            Command::VcsBlame { text, revision, .. } => Some((text, revision)),
            _ => None,
        });
        assert_eq!(
            last,
            Some((
                "old text of src/app.txt\n".to_owned(),
                Some(Rev::Commit(HEAD.into()))
            ))
        );
        // The editor's text is the file now: not with a revision.
        assert_eq!(
            h.code(
                "git.blame",
                p(json!({"path": "src/app.txt", "rev": "HEAD", "text": "x"}))
            ),
            "invalid-params"
        );
    }

    #[test]
    fn bounds_are_the_limits_of_welcome() {
        let h = Harness::with_config("history-bounds", |c| {
            c.limits.max_git_files = 1;
            c.limits.max_git_refs = 2;
            c.limits.max_blame_lines = 2;
            c.limits.max_block_revisions = 1;
            c.limits.max_log_page = 5;
            c.limits.max_text_bytes = 64;
        });
        let _repo = scripted(&h, h.root.clone(), |_| None);
        let show = h.result("git.show", p(json!({"sha": HEAD})));
        assert_eq!(show["files"].as_array().unwrap().len(), 1);
        assert_eq!(show["truncated"], true);
        let refs = h.result("git.refs", p(json!({})));
        assert_eq!(
            refs["branches"].as_array().unwrap().len() + refs["tags"].as_array().unwrap().len(),
            2
        );
        assert_eq!(refs["truncated"], true);
        assert_eq!(
            h.code(
                "git.blame",
                p(json!({"path": "src/app.txt", "text": "a\nb\nc\n"}))
            ),
            "too-large"
        );
        let block = h.result(
            "git.blockHistory",
            p(json!({"path": "src/app.txt", "start": 0, "end": 0, "text": "a\n"})),
        );
        assert_eq!(block["revisions"].as_array().unwrap().len(), 1);
        assert_eq!(block["truncated"], true);
        assert_eq!(h.code("git.log", p(json!({"limit": 6}))), "invalid-params");
        assert_eq!(
            h.code(
                "git.blame",
                p(json!({"path": "src/app.txt", "text": "x".repeat(65)}))
            ),
            "too-large"
        );
        let h = Harness::with_config("history-bounds-text", |c| c.limits.max_text_bytes = 8);
        let _repo = scripted(&h, h.root.clone(), |_| None);
        assert_eq!(
            h.code("git.fileAt", p(json!({"rev": HEAD, "path": "src/app.txt"}))),
            "too-large"
        );
    }

    #[test]
    fn a_block_is_lines_of_the_file_and_its_history_is_newest_first() {
        let h = Harness::new("history-block");
        let _repo = scripted(&h, h.root.clone(), |_| None);
        let block = h.result(
            "git.blockHistory",
            p(json!({"path": "src/app.txt", "start": 0, "end": 1})),
        );
        assert_eq!(block["headLines"], json!([0, 1]));
        let first = &block["revisions"][0];
        assert_eq!(
            (
                first["sha"].as_str(),
                first["path"].as_str(),
                first["mine"].as_bool()
            ),
            (Some(HEAD), Some("src/app.txt"), Some(true))
        );
        assert_eq!(block["revisions"][1]["mine"], false);
        for (start, end) in [(2, 1), (0, 30)] {
            assert_eq!(
                h.code(
                    "git.blockHistory",
                    p(json!({"path": "src/app.txt", "start": start, "end": end, "text": "a\nb\n"}))
                ),
                "invalid-params",
                "{start}..{end}"
            );
        }
    }

    #[test]
    fn a_cancel_stops_a_block_s_history_on_the_server() {
        let h = Harness::new("history-cancel");
        let asked = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let (a, s) = (asked.clone(), stopped.clone());
        let conn = h.conn.clone();
        let _repo = scripted(&h, h.root.clone(), move |c| match c {
            Command::VcsBlockHistory { .. } => {
                a.store(true, Ordering::SeqCst);
                // The server's history of a block runs until the page's cancel frame is read (the fake server answers
                // one command at a time: the cancel of the server's request comes after this answer).
                common::wait_until("the cancel frame was never read", || {
                    !conn.cancels.lock().unwrap().contains_key(&77)
                });
                Some(Value::Null)
            }
            Command::CancelRequest { .. } => {
                s.store(true, Ordering::SeqCst);
                Some(Value::Null)
            }
            _ => None,
        });
        h.send(
            json!({"type": "call", "id": 77, "method": "git.blockHistory",
                      "params": p(json!({"path": "src/app.txt", "start": 0, "end": 0}))}),
        );
        common::wait_until("the server was never asked", || {
            asked.load(Ordering::SeqCst)
        });
        h.send(json!({"type": "cancel", "id": 77}));
        let ServerFrame::Error { id, error } = h.recv() else {
            panic!()
        };
        assert_eq!(id, Some(77));
        assert_eq!(error.code, ErrorCode::Cancelled);
        // The server's request was cancelled too.
        assert!(stopped.load(Ordering::SeqCst));
    }
}

/// The git graph (`git.graph.*`) on a scripted server: each refusal answered before the server hears anything, the
/// commands each method sends, what the answers carry and leave out, the cost of an opening counted in commands.
mod git_graph {
    use super::*;
    use devtab_companion_api::errors::ErrorBody;
    use devtab_server_client::Command;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    /// A snapshot id no store gave.
    const UNKNOWN: &str = "g_aaaaaaaaaa";

    /// Row n's commit id.
    fn id(n: usize) -> String {
        format!(
            "{:08x}{n:032x}",
            n.wrapping_mul(2_654_435_761) & 0xffff_ffff
        )
    }

    /// The scripted repository: a line of `rows` commits, row 0 at the top (HEAD), and its branches; the tests change
    /// it between calls.
    struct Script {
        rows: usize,
        /// (name, remote, row).
        branches: Vec<(String, bool, usize)>,
        /// The current branch.
        head: Option<String>,
        summary: String,
        author: String,
        /// `vcs_log` answers another id on this row.
        wrong: Option<usize>,
        /// `vcs_log` waits until the cancel frame of this call was read.
        hold_for: Option<u64>,
    }

    struct Repo {
        commands: Arc<Mutex<Vec<Command>>>,
        script: Arc<Mutex<Script>>,
    }

    impl Repo {
        /// The names of the commands sent since the last `clear`.
        fn sent(&self) -> Vec<&'static str> {
            self.commands
                .lock()
                .unwrap()
                .iter()
                .map(Command::name)
                .collect()
        }

        fn count(&self, name: &str) -> usize {
            self.sent().iter().filter(|n| **n == name).count()
        }

        fn clear(&self) {
            self.commands.lock().unwrap().clear();
        }

        fn set(&self, f: impl FnOnce(&mut Script)) {
            f(&mut self.script.lock().unwrap());
        }
    }

    fn commit(n: usize, s: &Script) -> Value {
        let parents: Vec<String> = if n + 1 < s.rows {
            vec![id(n + 1)]
        } else {
            Vec::new()
        };
        let sha = if s.wrong == Some(n) {
            id(n + 1_000_000)
        } else {
            id(n)
        };
        let ms = 1_767_225_600_000.0 - 60_000.0 * f64::from(u32::try_from(n).unwrap());
        json!({
            "id": sha, "shortId": &sha[..8], "parents": parents, "graphParents": parents,
            "author": s.author, "email": if n.is_multiple_of(2) { "me@example.invalid" } else { "other@example.invalid" },
            "timeMs": ms, "summary": s.summary, "refs": [], "commitTimeMs": ms, "onCurrentBranch": true,
            "logPosition": n, "logTotal": s.rows,
        })
    }

    /// The scripted repository at `root` (the project's own, or a folder above it) with `rows` commits: `main`
    /// (current) on row 0, `origin/main` on row 1, `feature` on row 2 and the tag `v1` on row 1. Every command is
    /// recorded.
    fn scripted(h: &Harness, root: PathBuf, rows: usize) -> Repo {
        let commands = Arc::new(Mutex::new(Vec::new()));
        let script = Arc::new(Mutex::new(Script {
            rows,
            branches: vec![
                ("main".into(), false, 0),
                ("origin/main".into(), true, 1),
                ("feature".into(), false, 2),
            ],
            head: Some("main".into()),
            summary: "A commit".into(),
            author: "Ann".into(),
            wrong: None,
            hold_for: None,
        }));
        let (seen, s, conn) = (commands.clone(), script.clone(), h.conn.clone());
        h.server.set_answer(move |c| {
            seen.lock().unwrap().push(c.clone());
            if let Command::VcsLog { .. } = c {
                let hold = s.lock().unwrap().hold_for;
                if let Some(call) = hold {
                    // The server's log runs until the page's cancel frame is read (the fake server answers one
                    // command at a time: the cancel of the server's request comes after this answer).
                    common::wait_until("the cancel frame was never read", || {
                        !conn.cancels.lock().unwrap().contains_key(&call)
                    });
                    return Ok(json!([]));
                }
            }
            let s = s.lock().unwrap();
            let head_commit = (s.rows > 0).then(|| id(0));
            Ok(match c {
                Command::VcsRoots => {
                    json!([{"root": root, "head": s.head, "headCommit": head_commit}])
                }
                Command::VcsBranchInfo { .. } => {
                    json!({"head": s.head, "headCommit": head_commit, "upstream": null})
                }
                Command::VcsBranches { .. } => Value::Array(
                    s.branches
                        .iter()
                        .filter(|(_, _, row)| *row < s.rows)
                        .map(|(name, remote, row)| {
                            json!({"name": name, "remote": remote, "current": s.head.as_ref() == Some(name),
                                   "upstream": null, "commit": id(*row)})
                        })
                        .collect(),
                ),
                Command::VcsLogRefs { .. } => {
                    let mut refs = serde_json::Map::new();
                    if s.rows > 1 {
                        refs.insert("HEAD".into(), json!(id(0)));
                        refs.insert("tag: v1".into(), json!(id(1)));
                    }
                    Value::Object(refs)
                }
                Command::VcsLog { query, .. } => {
                    let from = (query.skip as usize).min(s.rows);
                    let to = (from + query.limit as usize).min(s.rows);
                    Value::Array((from..to).map(|n| commit(n, &s)).collect())
                }
                Command::VcsConfigGet { key, .. } => match key.as_str() {
                    "user.email" => json!("me@example.invalid"),
                    _ => Value::Null,
                },
                other => FakeServer::default_answer(other)?,
            })
        });
        Repo { commands, script }
    }

    fn p(extra: Value) -> Value {
        let mut v = json!({"project": PROJECT});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    fn open(h: &Harness, extra: Value) -> Value {
        let mut params = p(json!({"order": "date"}));
        for (k, x) in extra.as_object().unwrap() {
            params[k] = x.clone();
        }
        h.result("git.graph.open", params)
    }

    /// A snapshot of the whole scripted repository, in the order `date`.
    fn snapshot(h: &Harness) -> String {
        open(h, json!({}))["snapshot"].as_str().unwrap().to_owned()
    }

    /// One call of each method of the graph after `git.graph.open`, on the snapshot `snap`.
    fn reads(snap: &str) -> Vec<(&'static str, Value)> {
        vec![
            (
                "git.graph.rows",
                p(json!({"snapshot": snap, "start": 0, "count": 5})),
            ),
            (
                "git.graph.rows",
                p(json!({"snapshot": snap, "list": [0, 2]})),
            ),
            (
                "git.graph.find",
                p(json!({"snapshot": snap, "sha": &id(1)[..7]})),
            ),
            (
                "git.graph.containing",
                p(json!({"snapshot": snap, "row": 2})),
            ),
            (
                "git.graph.compare",
                p(json!({"snapshot": snap, "a": 0, "b": 2})),
            ),
        ]
    }

    fn field(e: &ErrorBody) -> String {
        e.data.as_ref().unwrap()["field"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// The refusal of `method`: its code and `field`, and the server heard nothing.
    fn refused(h: &Harness, repo: &Repo, method: &str, params: Value, code: &str, name: &str) {
        repo.clear();
        let e = h.error(method, params.clone());
        assert_eq!(
            (e.code.as_str(), field(&e).as_str()),
            (code, name),
            "{method} {params}"
        );
        assert!(
            repo.sent().is_empty(),
            "{method} {params}: {:?}",
            repo.sent()
        );
    }

    fn reason(e: &ErrorBody) -> &str {
        assert_eq!(e.code, ErrorCode::StaleSnapshot, "{e:?}");
        e.data.as_ref().unwrap()["reason"].as_str().unwrap()
    }

    #[test]
    fn unknown_project_first() {
        let h = Harness::new("graph-project");
        let repo = scripted(&h, h.root.clone(), 10);
        let mut calls = vec![("git.graph.open", p(json!({"order": "topo", "text": ""})))];
        calls.extend(reads(UNKNOWN));
        for (method, mut params) in calls {
            params["project"] = json!("p_zzzzzzzzzz");
            assert_eq!(h.code(method, params), "not-found", "{method}");
        }
        assert!(repo.sent().is_empty());
    }

    #[test]
    fn order_must_be_known() {
        let h = Harness::new("graph-order");
        let repo = scripted(&h, h.root.clone(), 10);
        for order in [json!("topo"), json!("Date"), json!("")] {
            refused(
                &h,
                &repo,
                "git.graph.open",
                p(json!({"order": order})),
                "invalid-params",
                "order",
            );
        }
    }

    #[test]
    fn filters_are_checked() {
        let h = Harness::new("graph-filters");
        let repo = scripted(&h, h.root.clone(), 10);
        for (extra, name) in [
            (json!({"text": ""}), "text"),
            (json!({"author": "a".repeat(201)}), "author"),
            (json!({"text": "a\u{7}b"}), "text"),
        ] {
            let mut params = p(json!({"order": "date"}));
            for (k, x) in extra.as_object().unwrap() {
                params[k] = x.clone();
            }
            refused(&h, &repo, "git.graph.open", params, "invalid-params", name);
        }
    }

    #[test]
    fn path_rules() {
        let h = Harness::new("graph-paths");
        let repo = scripted(&h, h.root.clone(), 10);
        for (path, code) in [
            ("../x", "invalid-path"),
            ("/etc", "invalid-path"),
            (".git/config", "protected-path"),
            (".GIT", "protected-path"),
        ] {
            repo.clear();
            let code_now = h.code("git.graph.open", p(json!({"order": "date", "path": path})));
            assert_eq!(code_now, code, "{path}");
            assert!(repo.sent().is_empty(), "{path}");
        }
    }

    #[test]
    fn rows_needs_one_form() {
        let h = Harness::new("graph-rows-form");
        let repo = scripted(&h, h.root.clone(), 10);
        let snap = snapshot(&h);
        for extra in [
            json!({}),
            json!({"start": 0, "count": 1, "list": [0]}),
            json!({"start": 0}),
            json!({"count": 1, "list": [0]}),
        ] {
            let mut params = p(json!({"snapshot": snap}));
            for (k, x) in extra.as_object().unwrap() {
                params[k] = x.clone();
            }
            refused(
                &h,
                &repo,
                "git.graph.rows",
                params,
                "invalid-params",
                "list",
            );
        }
    }

    #[test]
    fn rows_count_bounds() {
        let h = Harness::new("graph-rows-count");
        let repo = scripted(&h, h.root.clone(), 10);
        let snap = snapshot(&h);
        for count in [0, 201] {
            refused(
                &h,
                &repo,
                "git.graph.rows",
                p(json!({"snapshot": snap, "start": 0, "count": count})),
                "invalid-params",
                "count",
            );
        }
    }

    #[test]
    fn rows_list_bounds() {
        let h = Harness::new("graph-rows-list");
        let repo = scripted(&h, h.root.clone(), 300);
        let snap = snapshot(&h);
        let many: Vec<u32> = (0..201).collect();
        let runs: Vec<u32> = (0..17).map(|k| k * 2).collect();
        for list in [many, vec![3, 4, 3], runs, Vec::new()] {
            refused(
                &h,
                &repo,
                "git.graph.rows",
                p(json!({"snapshot": snap, "list": list})),
                "invalid-params",
                "list",
            );
        }
        // Sixteen runs are served.
        let runs: Vec<u32> = (0..16).map(|k| k * 2).collect();
        let rows = h.result("git.graph.rows", p(json!({"snapshot": snap, "list": runs})));
        assert_eq!(rows["rows"].as_array().unwrap().len(), 16);
        // A number outside the snapshot.
        refused(
            &h,
            &repo,
            "git.graph.rows",
            p(json!({"snapshot": snap, "list": [0, 300]})),
            "invalid-params",
            "list",
        );
    }

    #[test]
    fn rows_start_bounds() {
        let h = Harness::new("graph-rows-start");
        let repo = scripted(&h, h.root.clone(), 10);
        let opened = open(&h, json!({}));
        let snap = opened["snapshot"].as_str().unwrap();
        assert_eq!(opened["rows"], 10);
        refused(
            &h,
            &repo,
            "git.graph.rows",
            p(json!({"snapshot": snap, "start": 11, "count": 1})),
            "invalid-params",
            "start",
        );
        // The end itself is a window of the margin above it.
        let rows = h.result(
            "git.graph.rows",
            p(json!({"snapshot": snap, "start": 10, "count": 1})),
        );
        assert_eq!(rows["rows"].as_array().unwrap().len(), 10);
        assert_eq!(rows["served"], 1);
    }

    #[test]
    fn unknown_snapshot() {
        let h = Harness::new("graph-unknown");
        let repo = scripted(&h, h.root.clone(), 10);
        snapshot(&h);
        repo.clear();
        for (method, params) in reads(UNKNOWN) {
            let e = h.error(method, params);
            assert_eq!(reason(&e), "unknown", "{method}");
        }
        assert!(repo.sent().is_empty(), "{:?}", repo.sent());
    }

    #[test]
    fn other_projects_snapshot() {
        let h = Harness::new("graph-other");
        let repo = scripted(&h, h.root.clone(), 10);
        let snap = snapshot(&h);
        let other = common::repo(h.dir.path(), "other");
        let added = h.admin_no_tty(
            devtab_companion_api::admin::AdminRequest::Add {
                path: other.to_string_lossy().into_owned(),
                write: false,
                tty: false,
                profiles: Vec::new(),
            },
            Some(&other),
        );
        assert_eq!(h.admin_code(&added), "ok", "{added:?}");
        let b = h.id_of(&other).unwrap();
        repo.clear();
        for (method, mut params) in reads(&snap) {
            params["project"] = json!(b);
            let e = h.error(method, params);
            assert_eq!(reason(&e), "unknown", "{method}");
        }
        assert!(repo.sent().is_empty(), "{:?}", repo.sent());
        // Its own project still reads it.
        h.result(
            "git.graph.find",
            p(json!({"snapshot": snap, "sha": &id(0)[..7]})),
        );
    }

    #[test]
    fn sha_rules() {
        let h = Harness::new("graph-sha");
        let repo = scripted(&h, h.root.clone(), 10);
        let snap = snapshot(&h);
        for sha in ["abc12".to_owned(), "xyz1234".to_owned(), "a".repeat(65)] {
            refused(
                &h,
                &repo,
                "git.graph.find",
                p(json!({"snapshot": snap, "sha": sha})),
                "invalid-params",
                "sha",
            );
        }
        let found = h.result(
            "git.graph.find",
            p(json!({"snapshot": snap, "sha": id(3).to_ascii_uppercase()})),
        );
        assert_eq!(found["row"], 3);
        let none = h.result(
            "git.graph.find",
            p(json!({"snapshot": snap, "sha": &id(99)[..9]})),
        );
        assert_eq!(none["row"], Value::Null);
    }

    #[test]
    fn containing_needs_unfiltered() {
        let h = Harness::new("graph-containing-filtered");
        let repo = scripted(&h, h.root.clone(), 10);
        let opened = open(&h, json!({"text": "fix"}));
        assert_eq!(opened["filtered"], true);
        let snap = opened["snapshot"].as_str().unwrap();
        refused(
            &h,
            &repo,
            "git.graph.containing",
            p(json!({"snapshot": snap, "row": 0})),
            "invalid-params",
            "snapshot",
        );
        // Its rows and find are served.
        h.result("git.graph.rows", p(json!({"snapshot": snap, "list": [0]})));
        h.result(
            "git.graph.find",
            p(json!({"snapshot": snap, "sha": &id(0)[..7]})),
        );
    }

    #[test]
    fn compare_needs_unfiltered() {
        let h = Harness::new("graph-compare-folder");
        let parent = h.root.parent().unwrap().to_path_buf();
        let repo = scripted(&h, parent, 10);
        let opened = open(&h, json!({}));
        assert_eq!(opened["filtered"], true);
        let snap = opened["snapshot"].as_str().unwrap();
        refused(
            &h,
            &repo,
            "git.graph.compare",
            p(json!({"snapshot": snap, "a": 0, "b": 1})),
            "invalid-params",
            "snapshot",
        );
        refused(
            &h,
            &repo,
            "git.graph.containing",
            p(json!({"snapshot": snap, "row": 0})),
            "invalid-params",
            "snapshot",
        );
    }

    #[test]
    fn rows_of_containing_and_compare_are_the_snapshot_s() {
        let h = Harness::new("graph-row-bounds");
        let repo = scripted(&h, h.root.clone(), 10);
        let snap = snapshot(&h);
        refused(
            &h,
            &repo,
            "git.graph.containing",
            p(json!({"snapshot": snap, "row": 10})),
            "invalid-params",
            "row",
        );
        for (a, b, name) in [(10, 0, "a"), (0, 10, "b")] {
            refused(
                &h,
                &repo,
                "git.graph.compare",
                p(json!({"snapshot": snap, "a": a, "b": b})),
                "invalid-params",
                name,
            );
        }
    }

    #[test]
    fn memory_methods_send_nothing() {
        let h = Harness::new("graph-memory");
        let repo = scripted(&h, h.root.clone(), 10);
        let snap = snapshot(&h);
        repo.clear();
        let found = h.result(
            "git.graph.find",
            p(json!({"snapshot": snap, "sha": &id(4)[..7]})),
        );
        assert_eq!(found["row"], 4);
        let containing = h.result(
            "git.graph.containing",
            p(json!({"snapshot": snap, "row": 2})),
        );
        assert_eq!(containing["total"], 3);
        assert_eq!(
            containing["branches"],
            json!([
                {"name": "main", "kind": "local"},
                {"name": "origin/main", "kind": "remote"},
                {"name": "feature", "kind": "local"},
            ])
        );
        let compare = h.result(
            "git.graph.compare",
            p(json!({"snapshot": snap, "a": 0, "b": 2})),
        );
        assert_eq!(
            compare,
            json!({"onlyA": [0, 1], "onlyB": [], "totalA": 2, "totalB": 0, "base": 2})
        );
        assert!(repo.sent().is_empty(), "{:?}", repo.sent());
    }

    #[test]
    fn rows_sends_only_its_commands() {
        let h = Harness::new("graph-rows-commands");
        let repo = scripted(&h, h.root.clone(), 10);
        let snap = snapshot(&h);
        h.sup.graphs.mark_dirty(PROJECT);
        repo.clear();
        h.result(
            "git.graph.rows",
            p(json!({"snapshot": snap, "start": 0, "count": 3})),
        );
        assert_eq!(
            repo.sent(),
            ["vcs_branch_info", "vcs_branches", "vcs_log_refs", "vcs_log"]
        );
        // The refs were the same: the mark went, the next window is one `vcs_log`.
        repo.clear();
        h.result(
            "git.graph.rows",
            p(json!({"snapshot": snap, "start": 0, "count": 3})),
        );
        assert_eq!(repo.sent(), ["vcs_log"]);
    }

    fn every_method_works(h: &Harness) {
        let snap = snapshot(h);
        for (method, params) in reads(&snap) {
            h.result(method, params);
        }
    }

    #[test]
    fn view_project_reads() {
        let h = Harness::new("graph-view");
        let _repo = scripted(&h, h.root.clone(), 10);
        // The harness's project is read-only.
        assert_eq!(
            h.code("git.commit", json!({"project": PROJECT})),
            "not-mine"
        );
        every_method_works(&h);
    }

    #[test]
    fn paused_reads() {
        let h = Harness::new("graph-paused");
        let _repo = scripted(&h, h.root.clone(), 10);
        h.sup.set_paused(true);
        every_method_works(&h);
    }

    #[test]
    fn no_absolute_paths() {
        let h = Harness::new("graph-paths-out");
        let _repo = scripted(&h, h.root.clone(), 40);
        let mut answers = vec![open(&h, json!({})), open(&h, json!({"path": "src"}))];
        let snap = answers[0]["snapshot"].as_str().unwrap().to_owned();
        for (method, params) in reads(&snap) {
            answers.push(h.result(method, params));
        }
        let mut forbidden = vec![
            h.dir.path().to_string_lossy().into_owned(),
            h.home().to_string_lossy().into_owned(),
            h.root.to_string_lossy().into_owned(),
        ];
        if let Some(home) = std::env::var_os("HOME").filter(|h| h.len() > 1) {
            forbidden.push(home.to_string_lossy().into_owned());
        }
        for answer in answers {
            let text = answer.to_string();
            for f in &forbidden {
                assert!(!text.contains(f.as_str()), "{f} in {text}");
            }
        }
    }

    fn names(refs: &Value) -> Vec<String> {
        refs.as_array()
            .unwrap()
            .iter()
            .map(|r| r["name"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn control_characters_dropped() {
        let h = Harness::new("graph-control");
        let repo = scripted(&h, h.root.clone(), 10);
        repo.set(|s| s.branches.push(("a\u{1b}b".into(), false, 0)));
        let opened = open(&h, json!({}));
        let snap = opened["snapshot"].as_str().unwrap();
        assert_eq!(
            names(&opened["refs"]),
            ["HEAD", "main", "origin/main", "v1", "feature"]
        );
        let rows = h.result("git.graph.rows", p(json!({"snapshot": snap, "list": [0]})));
        assert_eq!(names(&rows["rows"][0]["refs"]), ["HEAD", "main"]);
        assert_eq!(rows["rows"][0]["refsMore"], 0);
        // HEAD on such a branch: no current branch is named.
        let h = Harness::new("graph-control-head");
        let repo = scripted(&h, h.root.clone(), 10);
        repo.set(|s| {
            s.branches[0].0 = "a\u{1b}b".into();
            s.head = Some("a\u{1b}b".into());
        });
        let opened = open(&h, json!({}));
        assert_eq!(opened["current"], Value::Null);
        assert!(!opened.to_string().contains("\\u001b"), "{opened}");
    }

    #[test]
    fn long_texts_cut() {
        let h = Harness::new("graph-long-texts");
        let repo = scripted(&h, h.root.clone(), 10);
        repo.set(|s| {
            s.summary = "s".repeat(10_000);
            s.author = "a".repeat(1000);
        });
        let snap = snapshot(&h);
        let rows = h.result("git.graph.rows", p(json!({"snapshot": snap, "list": [0]})));
        let row = &rows["rows"][0];
        let summary = row["summary"].as_str().unwrap();
        assert_eq!(summary.chars().count(), 500);
        assert!(summary.ends_with('…'));
        assert_eq!(row["author"].as_str().unwrap().chars().count(), 200);
        assert_eq!(
            (row["mine"].as_bool(), row["timeMs"].as_u64()),
            (Some(true), Some(1_767_225_600_000))
        );
    }

    #[test]
    fn stale_after_refs_change() {
        let h = Harness::new("graph-stale-refs");
        let repo = scripted(&h, h.root.clone(), 10);
        let snap = snapshot(&h);
        // A change the server told (`git.changed`), and other refs.
        devtabd::api::events::on_server_event(
            &h.sup,
            Some(PROJECT),
            &json!({"type": "vcsChanged", "root": "/"}),
        );
        repo.set(|s| s.branches[2].2 = 3);
        let window = p(json!({"snapshot": snap, "start": 0, "count": 3}));
        assert_eq!(
            reason(&h.error("git.graph.rows", window.clone())),
            "changed"
        );
        assert_eq!(reason(&h.error("git.graph.rows", window)), "unknown");
        // Opened again, it is a new snapshot.
        let again = open(&h, json!({}));
        assert_ne!(again["snapshot"], json!(snap));
        assert_eq!(again["reused"], false);
    }

    #[test]
    fn stale_on_sha_mismatch() {
        let h = Harness::new("graph-stale-sha");
        let repo = scripted(&h, h.root.clone(), 10);
        let snap = snapshot(&h);
        repo.set(|s| s.wrong = Some(5));
        let window = p(json!({"snapshot": snap, "start": 0, "count": 1}));
        assert_eq!(
            reason(&h.error("git.graph.rows", window.clone())),
            "changed"
        );
        assert_eq!(reason(&h.error("git.graph.rows", window)), "unknown");
    }

    #[test]
    fn cancel_open_reaches_server() {
        let h = Harness::new("graph-cancel");
        let repo = scripted(&h, h.root.clone(), 10);
        repo.set(|s| s.hold_for = Some(77));
        h.send(json!({"type": "call", "id": 77, "method": "git.graph.open",
                      "params": p(json!({"order": "grouped"}))}));
        common::wait_until("the server's log was never asked", || {
            repo.count("vcs_log") > 0
        });
        h.send(json!({"type": "cancel", "id": 77}));
        let ServerFrame::Error { id, error } = h.recv() else {
            panic!()
        };
        assert_eq!(id, Some(77));
        assert_eq!(error.code, ErrorCode::Cancelled);
        assert_eq!(repo.count("cancel_request"), 1, "{:?}", repo.sent());
        // Nothing was kept: the next opening builds.
        repo.set(|s| s.hold_for = None);
        assert_eq!(open(&h, json!({"order": "grouped"}))["reused"], false);
    }

    #[test]
    fn open_calls() {
        let h = Harness::new("graph-open-calls");
        let repo = scripted(&h, h.root.clone(), 12_000);
        let opened = open(&h, json!({}));
        assert_eq!(opened["rows"], 12_000);
        let sent = repo.sent();
        assert_eq!(sent.len(), 11, "{sent:?}");
        for (name, n) in [
            ("vcs_roots", 1),
            ("vcs_branch_info", 2),
            ("vcs_branches", 2),
            ("vcs_log_refs", 2),
            ("vcs_config_get", 1),
            ("vcs_log", 3),
        ] {
            assert_eq!(repo.count(name), n, "{name}: {sent:?}");
        }
    }

    #[test]
    fn reused_open_calls() {
        let h = Harness::new("graph-reused-calls");
        let repo = scripted(&h, h.root.clone(), 12_000);
        let first = open(&h, json!({}));
        repo.clear();
        let second = open(&h, json!({}));
        assert_eq!(second["reused"], true);
        assert_eq!(second["snapshot"], first["snapshot"]);
        assert_eq!(
            repo.sent(),
            [
                "vcs_roots",
                "vcs_branch_info",
                "vcs_branches",
                "vcs_log_refs"
            ]
        );
    }

    #[test]
    fn the_answer_of_an_opening() {
        let h = Harness::new("graph-open-answer");
        let _repo = scripted(&h, h.root.clone(), 10);
        let opened = open(&h, json!({"order": "grouped"}));
        let snap = opened["snapshot"].as_str().unwrap();
        assert!(snap.starts_with("g_") && snap.len() == 12, "{snap}");
        assert_eq!(
            opened,
            json!({
                "repository": true, "snapshot": snap, "rows": 10, "truncated": false, "order": "grouped",
                "filtered": false, "reused": false, "headRow": 0, "current": "main", "detached": false,
                "shallow": false, "refsTruncated": false,
                "refs": [
                    {"name": "HEAD", "kind": "head", "row": 0, "current": false},
                    {"name": "main", "kind": "local", "row": 0, "current": true},
                    {"name": "origin/main", "kind": "remote", "row": 1, "current": false},
                    {"name": "v1", "kind": "tag", "row": 1, "current": false},
                    {"name": "feature", "kind": "local", "row": 2, "current": false},
                ],
            })
        );
        let rows = h.result(
            "git.graph.rows",
            p(json!({"snapshot": snap, "list": [0, 9]})),
        );
        let parent = &rows["rows"][0]["parents"][0];
        assert_eq!(
            (&parent["row"], &parent["lane"], &parent["dashed"]),
            (&json!(1), &json!(1), &json!(false))
        );
        assert_eq!(rows["rows"][0]["parents"].as_array().unwrap().len(), 1);
        assert_eq!(rows["rows"][1]["parents"], json!([]));
        assert_eq!(rows["rows"][1]["children"], 1);
    }

    #[test]
    fn no_repository_and_an_empty_one() {
        let h = Harness::new("graph-no-repository");
        let repo = scripted(&h, h.root.clone(), 0);
        h.server.set_answer({
            let seen = repo.commands.clone();
            move |c| {
                seen.lock().unwrap().push(c.clone());
                match c {
                    Command::VcsRoots => Ok(json!([])),
                    other => FakeServer::default_answer(other),
                }
            }
        });
        let opened = open(&h, json!({}));
        assert_eq!(
            opened,
            json!({
                "repository": false, "snapshot": null, "rows": 0, "truncated": false, "order": "date",
                "filtered": false, "reused": false, "headRow": null, "current": null, "detached": false,
                "shallow": false, "refs": [], "refsTruncated": false,
            })
        );
        assert_eq!(repo.sent(), ["vcs_roots"]);

        // A repository without a commit: no rows; a window of them is empty.
        let h = Harness::new("graph-empty");
        let _repo = scripted(&h, h.root.clone(), 0);
        let opened = open(&h, json!({}));
        assert_eq!(
            (opened["rows"].as_u64(), &opened["headRow"]),
            (Some(0), &Value::Null)
        );
        let snap = opened["snapshot"].as_str().unwrap();
        let rows = h.result(
            "git.graph.rows",
            p(json!({"snapshot": snap, "start": 0, "count": 1})),
        );
        assert_eq!(rows, json!({"snapshot": snap, "served": 1, "rows": []}));

        // One commit: one row without edges.
        let h = Harness::new("graph-one");
        let _repo = scripted(&h, h.root.clone(), 1);
        let snap = snapshot(&h);
        let rows = h.result(
            "git.graph.rows",
            p(json!({"snapshot": snap, "start": 0, "count": 1})),
        );
        let row = &rows["rows"][0];
        assert_eq!(rows["rows"].as_array().unwrap().len(), 1);
        assert_eq!(
            (&row["parents"], &row["longChildren"], &row["children"]),
            (&json!([]), &json!([]), &json!(0))
        );
    }

    #[test]
    fn bounds_are_the_limits_of_welcome() {
        let h = Harness::with_config("graph-bounds", |c| {
            c.limits.max_graph_window = 5;
            c.limits.max_graph_list_runs = 2;
            c.limits.max_graph_row_refs = 1;
            c.limits.max_graph_containing = 1;
            c.limits.max_graph_compare_rows = 1;
            c.limits.max_graph_rows = 8;
            c.limits.max_graph_snapshots = 1;
        });
        let repo = scripted(&h, h.root.clone(), 10);
        let opened = open(&h, json!({}));
        assert_eq!(
            (opened["rows"].as_u64(), opened["truncated"].as_bool()),
            (Some(8), Some(true))
        );
        let snap = opened["snapshot"].as_str().unwrap().to_owned();
        refused(
            &h,
            &repo,
            "git.graph.rows",
            p(json!({"snapshot": snap, "start": 0, "count": 6})),
            "invalid-params",
            "count",
        );
        refused(
            &h,
            &repo,
            "git.graph.rows",
            p(json!({"snapshot": snap, "list": [0, 2, 4]})),
            "invalid-params",
            "list",
        );
        let rows = h.result(
            "git.graph.rows",
            p(json!({"snapshot": snap, "list": [0, 7]})),
        );
        assert_eq!(rows["rows"][0]["refs"].as_array().unwrap().len(), 1);
        assert_eq!(rows["rows"][0]["refsMore"], 1);
        // The last row's parent is below the cut.
        assert_eq!(rows["rows"][1]["outside"], 1);
        let containing = h.result(
            "git.graph.containing",
            p(json!({"snapshot": snap, "row": 2})),
        );
        assert_eq!(
            (
                containing["branches"].as_array().unwrap().len(),
                &containing["total"]
            ),
            (1, &json!(3))
        );
        let compare = h.result(
            "git.graph.compare",
            p(json!({"snapshot": snap, "a": 0, "b": 5})),
        );
        assert_eq!(
            (compare["onlyA"].clone(), &compare["totalA"]),
            (json!([0]), &json!(5))
        );
        // One snapshot at most: another query drops the first.
        open(&h, json!({"order": "grouped"}));
        assert_eq!(
            reason(&h.error(
                "git.graph.find",
                p(json!({"snapshot": snap, "sha": &id(0)[..7]}))
            )),
            "unknown"
        );
    }
}

/// The terminal (D79), on the stand-in PTY and the manual clock: every refusal of the dispatcher (the peer, the
/// position) and of the handlers, each with its code and data, no PTY started or written and a line in the journal;
/// the stream of `terminal.attach` and its ends; `terminal.changed`; the terminal's own budget; the page's switch
/// (`terminal.setPosition`); the frames counted.
mod terminal {
    use super::*;
    use common::{Page, wait_until};
    use devtab_companion_api::admin::{AdminRequest, AdminResponse, TerminalPosition};
    use devtab_companion_api::errors::ErrorBody;
    use devtabd::clock::Clock;
    use devtabd::terminal::pty::{FakePtyHost, PtyStage};
    use devtabd::terminal::switch::SetBy;
    use std::sync::Arc;

    fn harness(label: &str) -> (Harness, Arc<FakePtyHost>) {
        let h = Harness::new(label);
        let host = h.fake_terminals();
        (h, host)
    }

    fn set(h: &Harness, position: TerminalPosition) {
        h.sup
            .set_terminal_position(position, SetBy::Terminal, true)
            .unwrap();
    }

    fn home() -> Value {
        json!({"columns": 80, "rows": 24, "start": {"kind": "home"}})
    }

    fn open(h: &Harness) -> String {
        h.result("terminal.open", home())["session"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn line(h: &Harness, session: &str) -> devtabd::terminal::SessionLine {
        h.sup
            .terminals
            .list()
            .into_iter()
            .find(|l| l.session == session)
            .expect("listed")
    }

    /// The program of the session started last writes `bytes`; once they are in its ring, the clock moves past the
    /// joining of small pieces, so that they go out as one frame.
    fn write(h: &Harness, host: &FakePtyHost, session: &str, bytes: &[u8]) {
        let end = line(h, session).end + bytes.len() as u64;
        host.last().unwrap().push_output(bytes);
        wait_until("the output in the ring", || line(h, session).end >= end);
        h.clock.advance(4);
    }

    /// The method's journal lines.
    fn journaled(h: &Harness, method: &str) -> Vec<Value> {
        h.journal()
            .iter()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|l| l["method"] == method)
            .collect()
    }

    /// Starts `terminal.attach` as call `id` on `page`; the data of its `start` frame.
    fn attach(page: &Page, id: u64, session: &str) -> Value {
        page.send(
            json!({"type": "call", "id": id, "method": "terminal.attach",
                         "params": {"session": session}}),
        );
        match next(page, id) {
            ServerFrame::Stream { data, .. } => {
                assert_eq!(data["kind"], "start", "{data}");
                data
            }
            other => panic!("not the start of a stream: {other:?}"),
        }
    }

    /// The next frame of call `id` (events and other calls' frames are skipped).
    fn next(page: &Page, id: u64) -> ServerFrame {
        loop {
            let frame = page.recv();
            match &frame {
                ServerFrame::Stream { id: of, .. } | ServerFrame::Result { id: of, .. }
                    if *of == id =>
                {
                    return frame;
                }
                ServerFrame::Error { id: Some(of), .. } if *of == id => return frame,
                _ => {}
            }
        }
    }

    fn stream_data(frame: ServerFrame) -> Value {
        match frame {
            ServerFrame::Stream { data, .. } => data,
            other => panic!("not a stream frame: {other:?}"),
        }
    }

    fn not_allowed(e: &ErrorBody) -> (String, Value) {
        (
            e.code.as_str().to_owned(),
            e.data.clone().unwrap_or_default(),
        )
    }

    /// Every method but `terminal.state` and `terminal.setPosition`, with parameters that would pass.
    fn six(session: &str, attachment: &str) -> Vec<(&'static str, Value)> {
        vec![
            ("terminal.open", home()),
            ("terminal.attach", json!({"session": session})),
            (
                "terminal.ack",
                json!({"attachment": attachment, "bytes": 1}),
            ),
            (
                "terminal.input",
                json!({"attachment": attachment, "data": "YQ=="}),
            ),
            (
                "terminal.resize",
                json!({"attachment": attachment, "columns": 100, "rows": 30}),
            ),
            ("terminal.end", json!({"session": session})),
        ]
    }

    #[test]
    fn off_refuses_all_but_state() {
        let (h, host) = harness("term-off");
        for (method, params) in six("t_aaaaaaaaaa", "a_aaaaaaaaaa") {
            let needs = if matches!(method, "terminal.attach" | "terminal.ack") {
                "watch"
            } else {
                "allow"
            };
            assert_eq!(
                not_allowed(&h.error(method, params)),
                (
                    "terminal-not-allowed".to_owned(),
                    json!({"position": "off", "needs": needs})
                ),
                "{method}"
            );
            let lines = journaled(&h, method);
            assert_eq!(lines.len(), 1, "{method}");
            assert_eq!(lines[0]["outcome"], "terminal-not-allowed");
        }
        let state = h.result("terminal.state", json!({}));
        assert_eq!(
            (&state["position"], &state["peerKnown"], &state["sessions"]),
            (&json!("off"), &json!(true), &json!([]))
        );
        assert!(host.spawned().is_empty());
        assert!(h.server.calls().is_empty());
    }

    #[test]
    fn watch_refuses_typing() {
        let (h, host) = harness("term-watch");
        set(&h, TerminalPosition::Watch);
        for (method, params) in six("t_aaaaaaaaaa", "a_aaaaaaaaaa")
            .into_iter()
            .filter(|(m, _)| !matches!(*m, "terminal.attach" | "terminal.ack"))
        {
            assert_eq!(
                not_allowed(&h.error(method, params)),
                (
                    "terminal-not-allowed".to_owned(),
                    json!({"position": "watch", "needs": "allow"})
                ),
                "{method}"
            );
            assert_eq!(journaled(&h, method)[0]["outcome"], "terminal-not-allowed");
        }
        assert!(host.spawned().is_empty());
    }

    #[test]
    fn watch_attaches_without_input() {
        let (h, _host) = harness("term-watch-attach");
        set(&h, TerminalPosition::Allow);
        let session = open(&h);
        set(&h, TerminalPosition::Watch);
        let page = h.page(2, None);
        let start = attach(&page, 1000, &session);
        assert_eq!(start["input"], false);
        assert_eq!(start["lead"], true);
        // Back to allow: typing is on again in the stream.
        set(&h, TerminalPosition::Allow);
        assert_eq!(
            stream_data(next(&page, 1000)),
            json!({"kind": "input", "input": true})
        );
        page.send(json!({"type": "cancel", "id": 1000}));
        assert!(matches!(next(&page, 1000), ServerFrame::Error { .. }));
    }

    #[test]
    fn unknown_peer_is_refused() {
        let (h, host) = harness("term-peer");
        set(&h, TerminalPosition::Allow);
        let session = open(&h);
        let known = h.page(2, None);
        let attachment = attach(&known, 1000, &session)["attachment"]
            .as_str()
            .unwrap()
            .to_owned();
        let unknown = h.page_with_peer(3, None);
        for (method, params) in six(&session, &attachment) {
            let e = unknown.error(method, params);
            assert_eq!(e.code, ErrorCode::TerminalUnsafePeer, "{method}");
            assert_eq!(e.data, None, "{method}");
        }
        let state = unknown.result("terminal.state", json!({}));
        assert_eq!(
            (&state["position"], &state["peerKnown"], &state["sessions"]),
            (&json!("allow"), &json!(false), &json!([]))
        );
        // A sandboxed one alike.
        let sandboxed = h.page_with_peer(4, Some(true));
        assert_eq!(
            sandboxed.code("terminal.open", home()),
            "terminal-unsafe-peer"
        );
        assert_eq!(host.spawned().len(), 1, "only the known peer's session");
        assert!(host.last().unwrap().input().is_empty());
        assert!(host.last().unwrap().sizes().is_empty());
        assert_eq!(line(&h, &session).viewers, 1);
        assert!(
            journaled(&h, "terminal.input")
                .iter()
                .any(|l| l["outcome"] == "terminal-unsafe-peer")
        );
    }

    #[test]
    fn state_in_off() {
        let (h, _host) = harness("term-state-off");
        set(&h, TerminalPosition::Allow);
        let opened = [open(&h), open(&h)];
        set(&h, TerminalPosition::Watch);
        let state = h.result("terminal.state", json!({}));
        let sessions = state["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 2);
        let mut ids: Vec<&str> = sessions
            .iter()
            .map(|s| s["session"].as_str().unwrap())
            .collect();
        ids.sort_unstable();
        let mut want: Vec<&str> = opened.iter().map(String::as_str).collect();
        want.sort_unstable();
        assert_eq!(ids, want);
        assert_eq!(sessions[0]["origin"], "page");
        assert_eq!(sessions[0]["state"], "running");
        set(&h, TerminalPosition::Off);
        assert_eq!(h.result("terminal.state", json!({}))["sessions"], json!([]));
    }

    #[test]
    fn open_bounds() {
        let (h, host) = harness("term-bounds");
        set(&h, TerminalPosition::Allow);
        for (columns, rows, field) in [
            (1, 24, "columns"),
            (501, 24, "columns"),
            (80, 0, "rows"),
            (80, 301, "rows"),
        ] {
            let e = h.error(
                "terminal.open",
                json!({"columns": columns, "rows": rows, "start": {"kind": "home"}}),
            );
            assert_eq!(e.code, ErrorCode::InvalidParams);
            assert_eq!(e.data, Some(json!({"field": field})), "{columns}×{rows}");
        }
        for (params, field) in [
            (
                json!({"columns": 80, "rows": 24, "start": {"kind": "home"}, "background": "grey"}),
                "background",
            ),
            (
                json!({"columns": 80, "rows": 24, "start": {"kind": "program"}}),
                "start.kind",
            ),
            (
                json!({"columns": 80, "rows": 24, "start": {"kind": "home"}, "program": "/bin/sh"}),
                "program",
            ),
        ] {
            let e = h.error("terminal.open", params);
            assert_eq!(e.data, Some(json!({"field": field})));
        }
        assert!(host.spawned().is_empty());
    }

    #[test]
    fn open_project_rules() {
        let (h, host) = harness("term-project");
        set(&h, TerminalPosition::Allow);
        let at = |project: &str, path: Option<&str>| {
            let mut start = json!({"kind": "project", "project": project});
            if let Some(path) = path {
                start["path"] = json!(path);
            }
            h.code(
                "terminal.open",
                json!({"columns": 80, "rows": 24, "start": start}),
            )
        };
        assert_eq!(at("p_zzzzzzzzzz", None), "not-found");
        assert_eq!(at(PROJECT, Some("../x")), "invalid-path");
        assert_eq!(at(PROJECT, Some("/etc")), "invalid-path");
        assert_eq!(at(PROJECT, Some(".git")), "protected-path");
        assert_eq!(at(PROJECT, Some("src/app.txt")), "not-found");
        assert!(host.spawned().is_empty());
        let lines = journaled(&h, "terminal.open");
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[1]["project"], PROJECT);
        // A folder of the project, and its root: the shell starts there.
        assert_eq!(at(PROJECT, Some("src")), "ok");
        assert_eq!(
            host.last().unwrap().request.cwd,
            h.root.join("src").canonical().unwrap()
        );
        assert_eq!(at(PROJECT, None), "ok");
        assert_eq!(
            host.last().unwrap().request.cwd,
            h.root.canonical().unwrap()
        );
        let opened = journaled(&h, "terminal.open").pop().unwrap();
        assert_eq!(opened["project"], PROJECT);
        assert_eq!(opened["detail"]["start"], "project");
    }

    #[test]
    fn open_like_unknown() {
        let (h, host) = harness("term-like");
        set(&h, TerminalPosition::Allow);
        let e = h.error(
            "terminal.open",
            json!({"columns": 80, "rows": 24, "start": {"kind": "like", "session": "t_aaaaaaaaaa"}}),
        );
        assert_eq!(e.code, ErrorCode::SessionGone);
        assert_eq!(e.data, Some(json!({"session": "t_aaaaaaaaaa"})));
        assert!(host.spawned().is_empty());
        // A session there: the new one starts where its program is (the stand-in has none: the home folder).
        let first = open(&h);
        assert_eq!(
            h.code(
                "terminal.open",
                json!({"columns": 80, "rows": 24, "start": {"kind": "like", "session": first}}),
            ),
            "ok"
        );
        assert_eq!(host.last().unwrap().request.cwd, h.home());
    }

    #[test]
    fn input_rules() {
        let (h, host) = harness("term-input");
        set(&h, TerminalPosition::Allow);
        let session = open(&h);
        let page = h.page(2, None);
        let attachment = attach(&page, 1000, &session)["attachment"]
            .as_str()
            .unwrap()
            .to_owned();
        let big = devtab_companion_api::base64::encode(&vec![b'a'; 65_537]);
        for data in ["not base64!", "", big.as_str()] {
            let e = h.error(
                "terminal.input",
                json!({"attachment": attachment, "data": data}),
            );
            assert_eq!(e.code, ErrorCode::InvalidParams);
            assert_eq!(e.data, Some(json!({"field": "data"})));
        }
        assert!(host.last().unwrap().input().is_empty());
        let most = devtab_companion_api::base64::encode(&vec![b'a'; 65_536]);
        assert_eq!(
            h.code(
                "terminal.input",
                json!({"attachment": attachment, "data": most})
            ),
            "ok"
        );
        assert_eq!(host.last().unwrap().input().len(), 65_536);
        // A person's session: watched, not typed into.
        let mirror = h.sup.terminals.add_mirror("make".into(), 80, 24).unwrap();
        let theirs = attach(&page, 1001, mirror.id());
        assert_eq!(theirs["input"], false);
        let theirs = theirs["attachment"].as_str().unwrap();
        let e = h.error(
            "terminal.input",
            json!({"attachment": theirs, "data": "YQ=="}),
        );
        assert_eq!(e.code, ErrorCode::SessionReadOnly);
        assert_eq!(e.data, Some(json!({"session": mirror.id()})));
        for (method, params) in [
            (
                "terminal.resize",
                json!({"attachment": theirs, "columns": 90, "rows": 20}),
            ),
            ("terminal.end", json!({"session": mirror.id()})),
        ] {
            assert_eq!(h.code(method, params), "session-read-only", "{method}");
        }
    }

    #[test]
    fn ack_rules() {
        let (h, host) = harness("term-ack");
        set(&h, TerminalPosition::Allow);
        let session = open(&h);
        write(&h, &host, &session, &[b'x'; 100]);
        let page = h.page(2, None);
        let attachment = attach(&page, 1000, &session)["attachment"]
            .as_str()
            .unwrap()
            .to_owned();
        let output = stream_data(next(&page, 1000));
        assert_eq!(
            (&output["kind"], &output["offset"]),
            (&json!("output"), &json!(0))
        );
        for bytes in [0, 101] {
            let e = h.error(
                "terminal.ack",
                json!({"attachment": attachment, "bytes": bytes}),
            );
            assert_eq!(e.code, ErrorCode::InvalidParams);
            assert_eq!(e.data, Some(json!({"field": "bytes"})), "{bytes}");
        }
        let e = h.error(
            "terminal.ack",
            json!({"attachment": "a_aaaaaaaaaa", "bytes": 1}),
        );
        assert_eq!(e.code, ErrorCode::SessionGone);
        assert_eq!(e.data, Some(json!({"attachment": "a_aaaaaaaaaa"})));
        assert_eq!(
            h.code(
                "terminal.ack",
                json!({"attachment": attachment, "bytes": 100})
            ),
            "ok"
        );
    }

    #[test]
    fn paused_writes_do_not_stop_the_terminal() {
        let h = Harness::mine("term-paused");
        let host = h.fake_terminals();
        set(&h, TerminalPosition::Allow);
        h.sup.set_paused(true);
        assert!(h.sup.writes_paused());
        let session = open(&h);
        let page = h.page(2, None);
        let attachment = attach(&page, 1000, &session)["attachment"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            h.code(
                "terminal.input",
                json!({"attachment": attachment, "data": "bHMK"})
            ),
            "ok"
        );
        assert_eq!(host.last().unwrap().input(), b"ls\n");
        // A write is still refused.
        assert_eq!(h.code("folder.create", params("n")), "paused");
    }

    #[test]
    fn too_many() {
        let (h, host) = harness("term-too-many");
        set(&h, TerminalPosition::Allow);
        for _ in 0..20 {
            open(&h);
        }
        let e = h.error("terminal.open", home());
        assert_eq!(e.code, ErrorCode::TooManySessions);
        // None was attached to: all 20 are without a view, and none is ended to make room.
        assert_eq!(e.data, Some(json!({"limit": 20, "withoutView": 20})));
        assert_eq!(host.spawned().len(), 20);
    }

    #[test]
    fn pty_failed() {
        let (h, host) = harness("term-pty-failed");
        set(&h, TerminalPosition::Allow);
        for (stage, reason) in [(PtyStage::Spawn, "spawn"), (PtyStage::Open, "open")] {
            host.fail_next(stage);
            let e = h.error("terminal.open", home());
            assert_eq!(e.code, ErrorCode::PtyFailed);
            assert_eq!(e.data, Some(json!({"reason": reason})));
        }
        assert!(host.spawned().is_empty());
        assert!(h.sup.terminals.list().is_empty());
    }

    /// Every method once, as it succeeds; every answer and frame.
    fn every_method(h: &Harness, host: &FakePtyHost) -> Vec<String> {
        let mut seen = Vec::new();
        let mut keep = |v: &Value| seen.push(v.to_string());
        keep(&h.result("terminal.setPosition", json!({"position": "allow"})));
        keep(&h.result("terminal.state", json!({})));
        let session = open(h);
        keep(&h.result(
            "terminal.open",
            json!({"columns": 80, "rows": 24, "start": {"kind": "project", "project": PROJECT, "path": "src"},
                   "background": "dark"}),
        ));
        keep(&h.result(
            "terminal.open",
            json!({"columns": 80, "rows": 24, "start": {"kind": "like", "session": session}}),
        ));
        keep(&h.result("terminal.state", json!({})));
        let page = h.page(2, None);
        let start = attach(&page, 1000, &session);
        keep(&start);
        let attachment = start["attachment"].as_str().unwrap().to_owned();
        // The stand-in is the third session opened: write to the first one's.
        host.spawned()[0].push_output(b"hello\r\n");
        wait_until("the output in the ring", || line(h, &session).end >= 7);
        h.clock.advance(4);
        let output = stream_data(next(&page, 1000));
        keep(&output);
        keep(&h.result(
            "terminal.ack",
            json!({"attachment": attachment, "bytes": 7}),
        ));
        keep(&h.result(
            "terminal.input",
            json!({"attachment": attachment, "data": "bHMK"}),
        ));
        keep(&h.result(
            "terminal.resize",
            json!({"attachment": attachment, "columns": 100, "rows": 30}),
        ));
        keep(&stream_data(next(&page, 1000)));
        keep(&h.result("terminal.end", json!({"session": session})));
        match next(&page, 1000) {
            ServerFrame::Result { result, .. } => keep(&result),
            other => panic!("{other:?}"),
        }
        keep(&h.result("terminal.setPosition", json!({"position": "off"})));
        seen
    }

    #[test]
    fn no_server_commands() {
        let (h, host) = harness("term-no-server");
        let seen = every_method(&h, &host);
        assert_eq!(seen.len(), 14);
        assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
    }

    #[test]
    fn no_paths_in_answers() {
        let (h, host) = harness("term-no-paths");
        let seen = every_method(&h, &host);
        let dir = h.dir.path().to_string_lossy().into_owned();
        let home = h.home().to_string_lossy().into_owned();
        let person = std::env::var("HOME").unwrap_or_else(|_| dir.clone());
        for answer in &seen {
            for path in [&dir, &home, &person, &h.root.to_string_lossy().into_owned()] {
                assert!(!answer.contains(path.as_str()), "{answer}");
            }
            assert!(!answer.contains("/bin/"), "{answer}");
        }
        // The journal names no path either: an opening in a project names the project.
        for line in h.journal() {
            assert!(!line.contains(&dir) && !line.contains("/bin/"), "{line}");
        }
    }

    #[test]
    fn journal_lines() {
        let (h, host) = harness("term-journal");
        set(&h, TerminalPosition::Allow);
        for _ in 0..5 {
            h.result("terminal.state", json!({}));
        }
        let session = open(&h);
        write(&h, &host, &session, &[b'x'; 100]);
        let page = h.page(2, None);
        let attachment = attach(&page, 1000, &session)["attachment"]
            .as_str()
            .unwrap()
            .to_owned();
        stream_data(next(&page, 1000));
        for _ in 0..50 {
            h.result(
                "terminal.input",
                json!({"attachment": attachment, "data": "YQ=="}),
            );
        }
        for _ in 0..50 {
            h.result(
                "terminal.ack",
                json!({"attachment": attachment, "bytes": 1}),
            );
        }
        h.result(
            "terminal.resize",
            json!({"attachment": attachment, "columns": 100, "rows": 30}),
        );
        h.result("terminal.end", json!({"session": session}));
        loop {
            if let ServerFrame::Result { .. } = next(&page, 1000) {
                break;
            }
        }
        assert_eq!(
            h.code("terminal.setPosition", json!({"position": "on"})),
            "invalid-params"
        );
        let count = |method: &str| journaled(&h, method).len();
        assert_eq!(count("terminal.open"), 1);
        assert_eq!(count("terminal.attach"), 1);
        assert_eq!(count("terminal.end"), 1);
        assert_eq!(count("terminal.setPosition"), 1);
        for method in [
            "terminal.state",
            "terminal.input",
            "terminal.ack",
            "terminal.resize",
        ] {
            assert_eq!(count(method), 0, "{method}");
        }
        let attach_line = &journaled(&h, "terminal.attach")[0];
        assert_eq!(
            attach_line["detail"],
            json!({"session": session, "reason": "ended", "bytes": 100})
        );
        assert_eq!(
            journaled(&h, "terminal.open")[0]["detail"],
            json!({"session": session, "start": "home", "marks": "off"})
        );
        assert_eq!(
            journaled(&h, "terminal.setPosition")[0]["outcome"],
            "invalid-params"
        );
        // No byte of input or output in the journal.
        assert!(
            h.journal()
                .iter()
                .all(|l| !l.contains("YQ==") && !l.contains("xxxx"))
        );
    }

    #[test]
    fn set_position_from_page() {
        let (h, _host) = harness("term-set-page");
        let watcher = h.page(2, None);
        let set = h.result("terminal.setPosition", json!({"position": "allow"}));
        assert_eq!(
            (&set["position"], &set["changed"], &set["ended"]),
            (&json!("allow"), &json!(true), &json!(0))
        );
        assert_eq!(set["positionSinceMs"], h.clock.now_ms());
        let kept: Value =
            serde_json::from_slice(&std::fs::read(h.sup.layout.terminal()).unwrap()).unwrap();
        assert_eq!(
            (&kept["position"], &kept["by"]),
            (&json!("allow"), &json!("page"))
        );
        // A page's session, opened without telling (the registry itself).
        let session = h
            .sup
            .terminals
            .open(devtabd::terminal::Start::Home, 80, 24)
            .unwrap()
            .session;
        let off = h.result("terminal.setPosition", json!({"position": "off"}));
        assert_eq!((&off["changed"], &off["ended"]), (&json!(true), &json!(1)));
        let mut told = Vec::new();
        while let Some(frame) = watcher.waiting() {
            if let ServerFrame::Event { name, data, .. } = frame
                && name == "terminal.changed"
            {
                told.push(data);
            }
        }
        assert_eq!(
            told,
            [
                json!({"position": "allow", "sessions": 0}),
                json!({"position": "off", "sessions": 0})
            ]
        );
        let lines = journaled(&h, "terminal.setPosition");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["channel"], "browser");
        assert_eq!(
            lines[1]["detail"],
            json!({"before": "allow", "after": "off", "via": "page", "changed": true, "kept": true, "ended": 1})
        );
        assert!(h.journal_has_detail(&json!({"session": session, "reason": "position"})));
    }

    #[test]
    fn set_position_unknown_peer() {
        let (h, _host) = harness("term-set-peer");
        let unknown = h.page_with_peer(2, None);
        assert_eq!(
            unknown.code("terminal.setPosition", json!({"position": "allow"})),
            "terminal-unsafe-peer"
        );
        set(&h, TerminalPosition::Allow);
        assert_eq!(
            unknown.code("terminal.setPosition", json!({"position": "off"})),
            "terminal-unsafe-peer"
        );
        assert_eq!(
            h.sup.terminal_switch.current().position,
            TerminalPosition::Allow
        );
        assert_eq!(
            journaled(&h, "terminal.setPosition")
                .iter()
                .filter(|l| l["outcome"] == "terminal-unsafe-peer")
                .count(),
            2
        );
    }

    #[test]
    fn set_position_bad() {
        let (h, _host) = harness("term-set-bad");
        for bad in [json!("on"), json!(1), json!(null)] {
            let e = h.error("terminal.setPosition", json!({"position": bad}));
            assert_eq!(e.code, ErrorCode::InvalidParams);
            assert_eq!(e.data, Some(json!({"field": "position"})), "{bad}");
        }
        assert_eq!(
            h.sup.terminal_switch.current().position,
            TerminalPosition::Off
        );
    }

    #[test]
    fn set_position_same() {
        let (h, _host) = harness("term-set-same");
        h.result("terminal.setPosition", json!({"position": "allow"}));
        let before = std::fs::read(h.sup.layout.terminal()).unwrap();
        h.clock.advance(60_000);
        let again = h.result("terminal.setPosition", json!({"position": "allow"}));
        assert_eq!(
            (&again["changed"], &again["ended"]),
            (&json!(false), &json!(0))
        );
        assert_eq!(std::fs::read(h.sup.layout.terminal()).unwrap(), before);
        assert_eq!(again["positionSinceMs"], h.clock.now_ms() - 60_000);
    }

    #[test]
    fn attach_streams_and_ends() {
        let (h, host) = harness("term-stream");
        set(&h, TerminalPosition::Allow);
        let session = open(&h);
        let pty = host.last().unwrap();
        pty.push_output(b"hello\r\n");
        pty.exit(Some(0));
        wait_until("exited", || line(&h, &session).state == "exited");
        let page = h.page(2, None);
        let start = attach(&page, 1000, &session);
        assert_eq!(
            (
                &start["from"],
                &start["end"],
                &start["truncated"],
                &start["input"]
            ),
            (&json!(0), &json!(7), &json!(false), &json!(true))
        );
        assert_eq!(
            stream_data(next(&page, 1000)),
            json!({"kind": "output", "offset": 0, "data": "aGVsbG8NCg=="})
        );
        match next(&page, 1000) {
            ServerFrame::Result { result, .. } => {
                assert_eq!(result, json!({"reason": "exited", "code": 0}));
            }
            other => panic!("{other:?}"),
        }
    }

    /// An exit code above `i32::MAX` (Windows gives one: a console's Ctrl+C is `0xC000013A`) reaches the page whole,
    /// as a number, in `terminal.state` and at the stream's end.
    #[test]
    fn a_large_exit_code_reaches_the_page_whole() {
        let (h, host) = harness("term-large-code");
        set(&h, TerminalPosition::Allow);
        let session = open(&h);
        host.last().unwrap().exit(Some(3_221_225_786));
        wait_until("exited", || line(&h, &session).state == "exited");
        let state = h.result("terminal.state", json!({}));
        assert_eq!(
            state["sessions"][0]["code"],
            json!(3_221_225_786_u64),
            "{state}"
        );
        let page = h.page(2, None);
        attach(&page, 1000, &session);
        match next(&page, 1000) {
            ServerFrame::Result { result, .. } => {
                assert_eq!(
                    result,
                    json!({"reason": "exited", "code": 3_221_225_786_u64})
                );
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn cancel_detaches() {
        let (h, _host) = harness("term-cancel");
        set(&h, TerminalPosition::Allow);
        let session = open(&h);
        let page = h.page(2, None);
        attach(&page, 1000, &session);
        assert_eq!(line(&h, &session).viewers, 1);
        page.send(json!({"type": "cancel", "id": 1000}));
        match next(&page, 1000) {
            ServerFrame::Error { error, .. } => assert_eq!(error.code, ErrorCode::Cancelled),
            other => panic!("{other:?}"),
        }
        assert_eq!(line(&h, &session).viewers, 0);
        let lines = journaled(&h, "terminal.attach");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["outcome"], "cancelled");
        assert_eq!(lines[0]["detail"]["reason"], "cancelled");
        assert_eq!(line(&h, &session).state, "running", "the session lives on");
    }

    #[test]
    fn connection_close_detaches() {
        let (h, host) = harness("term-close");
        set(&h, TerminalPosition::Allow);
        let session = open(&h);
        let page = h.page(2, None);
        attach(&page, 1000, &session);
        assert_eq!(line(&h, &session).viewers, 1);
        // What the companion does when a connection closes (`sockets`), then the connection goes.
        assert!(page.conn.stop_calls().is_empty());
        drop(page);
        wait_until("the attachment gone", || line(&h, &session).viewers == 0);
        // A connection whose frames can no longer go: its stream ends at the next frame.
        let second = h.page(3, None);
        attach(&second, 1000, &session);
        drop(second);
        write(&h, &host, &session, b"more");
        wait_until("the attachment gone", || line(&h, &session).viewers == 0);
    }

    #[test]
    fn position_change_reaches_streams() {
        let (h, _host) = harness("term-position");
        set(&h, TerminalPosition::Allow);
        let session = open(&h);
        let page = h.page(2, None);
        assert_eq!(attach(&page, 1000, &session)["input"], true);
        set(&h, TerminalPosition::Watch);
        assert_eq!(
            stream_data(next(&page, 1000)),
            json!({"kind": "input", "input": false})
        );
        set(&h, TerminalPosition::Off);
        match next(&page, 1000) {
            ServerFrame::Result { result, .. } => {
                assert_eq!(result, json!({"reason": "position", "code": null}));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn changed_event() {
        let (h, host) = harness("term-changed");
        let page = h.page(2, None);
        let changed = |page: &Page| loop {
            if let ServerFrame::Event { name, data, .. } = page.recv()
                && name == "terminal.changed"
            {
                return data;
            }
        };
        let answer = h.admin_no_tty(
            AdminRequest::TerminalSet {
                position: TerminalPosition::Allow,
                via: None,
            },
            None,
        );
        assert!(matches!(answer, AdminResponse::Ok { .. }), "{answer:?}");
        assert_eq!(changed(&page), json!({"position": "allow", "sessions": 0}));
        open(&h);
        assert_eq!(changed(&page), json!({"position": "allow", "sessions": 1}));
        host.last().unwrap().exit(Some(0));
        assert_eq!(changed(&page), json!({"position": "allow", "sessions": 0}));
        // A peer of unknown sandboxing is told the position, never the sessions.
        let unknown = h.page_with_peer(3, None);
        open(&h);
        assert_eq!(
            changed(&unknown),
            json!({"position": "allow", "sessions": 0})
        );
        assert_eq!(changed(&page), json!({"position": "allow", "sessions": 1}));
    }

    #[test]
    fn budget_is_separate() {
        let h = Harness::with_config("term-budget", |c| {
            c.limits.reads_per_second = 50;
            c.limits.terminal_calls_per_second = 2000;
        });
        let host = h.fake_terminals();
        set(&h, TerminalPosition::Allow);
        let session = open(&h);
        write(&h, &host, &session, &[b'x'; 100]);
        let page = h.page(2, None);
        let attachment = attach(&page, 1000, &session)["attachment"]
            .as_str()
            .unwrap()
            .to_owned();
        stream_data(next(&page, 1000));
        let (mut tree_ok, mut tree_limited, mut ack_ok) = (0, 0, 0);
        for _ in 0..60 {
            match h.code("tree.list", params("")).as_str() {
                "ok" => tree_ok += 1,
                "rate-limited" => tree_limited += 1,
                other => panic!("{other}"),
            }
            if h.code(
                "terminal.ack",
                json!({"attachment": attachment, "bytes": 1}),
            ) == "ok"
            {
                ack_ok += 1;
            }
        }
        assert_eq!((tree_ok, tree_limited, ack_ok), (50, 10, 60));
    }

    #[test]
    fn attach_frames_bounded() {
        const TOTAL: usize = 1_000_000;
        let (h, host) = harness("term-frames");
        set(&h, TerminalPosition::Allow);
        let session = open(&h);
        let page = h.page(2, None);
        let attachment = attach(&page, 1000, &session)["attachment"]
            .as_str()
            .unwrap()
            .to_owned();
        let pty = host.last().unwrap();
        pty.push_output(&vec![b'y'; TOTAL]);
        let (mut frames, mut got) = (0, 0usize);
        while got < TOTAL {
            // The last piece is shorter than a frame: it goes once it waited out the joining of small pieces.
            if TOTAL - got < 65_536 {
                wait_until("everything read", || pty.read_bytes() == TOTAL as u64);
                h.clock.advance(4);
            }
            let data = stream_data(next(&page, 1000));
            assert_eq!(data["kind"], "output", "{data}");
            let bytes = devtab_companion_api::base64::decode(data["data"].as_str().unwrap())
                .unwrap()
                .len();
            frames += 1;
            got += bytes;
            h.result(
                "terminal.ack",
                json!({"attachment": attachment, "bytes": bytes}),
            );
            if got % 65_536 == 0 {
                h.clock.advance(4);
            }
        }
        assert_eq!(got, TOTAL);
        assert!(frames <= 17, "{frames} frames");
    }

    // ---- terminal.notify, terminal-reveal (a click on the notification), shell marks ----

    fn menu_bar(h: &Harness) -> Value {
        match h.admin_no_tty(AdminRequest::MenuBar, None) {
            AdminResponse::Ok { result } => result,
            other => panic!("menu-bar: {other:?}"),
        }
    }

    /// The terminal's notifications the menu bar program takes now (those with an id to reveal).
    fn terminal_notices(h: &Harness) -> Vec<Value> {
        menu_bar(h)["notices"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n.get("reveal").is_some())
            .cloned()
            .collect()
    }

    fn reveal(h: &Harness, notice: &str) -> Value {
        match h.admin_no_tty(
            AdminRequest::TerminalReveal {
                notice: notice.to_owned(),
            },
            None,
        ) {
            AdminResponse::Ok { result } => result,
            other => panic!("terminal-reveal: {other:?}"),
        }
    }

    /// The `terminal.reveal` events waiting on a page now (other frames are dropped).
    fn reveals(page: &Page) -> Vec<Value> {
        let mut found = Vec::new();
        while let Some(frame) = page.waiting() {
            if let ServerFrame::Event {
                name,
                data,
                project,
            } = frame
                && name == "terminal.reveal"
            {
                assert_eq!(project, None);
                found.push(data);
            }
        }
        found
    }

    fn notice_id(v: &Value) -> String {
        let id = v["notice"].as_str().unwrap().to_owned();
        assert!(
            id.len() == 12
                && id.starts_with("n_")
                && id[2..]
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || ('2'..='7').contains(&c)),
            "{id}"
        );
        id
    }

    /// A session opened in `allow`, then the position `watch`.
    fn watched(label: &str) -> (Harness, Arc<FakePtyHost>, String) {
        let (h, host) = harness(label);
        set(&h, TerminalPosition::Allow);
        let session = open(&h);
        set(&h, TerminalPosition::Watch);
        (h, host, session)
    }

    #[test]
    fn notify_in_watch_is_in_the_companion_s_words() {
        let (h, _host, session) = watched("term-notify-words");
        menu_bar(&h);
        // The session's title, which the companion knows itself: `sh` here, the system's shell on Windows.
        let sessions = h.result("terminal.state", json!({}))["sessions"].clone();
        let program = sessions
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["session"] == session)
            .unwrap()["title"]
            .as_str()
            .unwrap()
            .to_owned();
        if cfg!(unix) {
            assert_eq!(program, "sh");
        }
        let cases = [
            (
                json!({"kind": "waiting"}),
                format!("A program in {program} is waiting for you."),
            ),
            (
                json!({"kind": "waiting", "need": "permission"}),
                format!("A program in {program} is waiting for a permission."),
            ),
            (
                json!({"kind": "waiting", "need": "question"}),
                format!("A program in {program} is waiting for an answer."),
            ),
            (
                json!({"kind": "waiting", "need": "auth"}),
                format!("A program in {program} is waiting for you to sign in."),
            ),
            (
                json!({"kind": "finished", "seconds": 83}),
                format!("A command finished in {program} after 83 s."),
            ),
            (
                json!({"kind": "failed", "code": 2}),
                format!("A command failed in {program} with exit code 2."),
            ),
        ];
        for (extra, body) in cases {
            // The menu bar program asks every few seconds.
            menu_bar(&h);
            let mut params = extra.clone();
            params["session"] = json!(session);
            let r = h.result("terminal.notify", params);
            assert_eq!(r["menuBar"], "running", "{extra}");
            let id = notice_id(&r);
            assert_eq!(
                terminal_notices(&h),
                vec![json!({"title": "Terminal", "body": body, "reveal": id})],
                "{extra}"
            );
            // Taken once.
            assert!(terminal_notices(&h).is_empty());
            h.clock.advance(10_000);
        }
        // A minute after the first, a seventh goes.
        h.clock.advance(1);
        menu_bar(&h);
        let r = h.result(
            "terminal.notify",
            json!({"session": session, "kind": "message"}),
        );
        assert_eq!(
            terminal_notices(&h)[0]["body"],
            format!("A program in {program} sent a message.")
        );
        assert_eq!(r["menuBar"], "running");
    }

    #[test]
    fn notify_with_the_program_s_words_needs_allow_and_cleans_them() {
        let (h, _host, session) = watched("term-notify-text");
        menu_bar(&h);
        let with_text = |title: &str, body: &str| json!({"session": session, "kind": "message", "text": {"title": title, "body": body}});
        assert_eq!(
            not_allowed(&h.error("terminal.notify", with_text("Build", "done"))),
            (
                "terminal-not-allowed".to_owned(),
                json!({"position": "watch", "needs": "allow"})
            )
        );
        assert!(terminal_notices(&h).is_empty());
        set(&h, TerminalPosition::Allow);
        let r = h.result(
            "terminal.notify",
            with_text("Build\u{1b}[31m", "a\u{202e}b\n\n\tc  "),
        );
        let id = notice_id(&r);
        assert_eq!(
            terminal_notices(&h),
            vec![json!({"title": "Build[31m", "body": "ab c", "reveal": id})]
        );
        // The limits are of what is left after cleaning; nothing left is refused.
        let field = |e: ErrorBody| {
            assert_eq!(e.code, ErrorCode::InvalidParams);
            e.data.unwrap()["field"].as_str().unwrap().to_owned()
        };
        let long_title = "t".repeat(65);
        let long_body = "b".repeat(241);
        for (title, body, want) in [
            (long_title.as_str(), "x", "text.title"),
            ("x", long_body.as_str(), "text.body"),
            ("\u{7} \n\u{200f}", "x", "text.title"),
            ("x", " \u{1b}\u{9b} ", "text.body"),
        ] {
            assert_eq!(
                field(h.error("terminal.notify", with_text(title, body))),
                want
            );
        }
        let spaced = format!("{}\n\n\n", "t".repeat(64));
        h.clock.advance(10_000);
        assert_eq!(
            h.code(
                "terminal.notify",
                with_text(&spaced, &format!("\u{1b}{}", "b".repeat(240)))
            ),
            "ok"
        );
        // The refusals took nothing of the connection's minute: two went out.
        assert_eq!(
            journaled(&h, "terminal.notify")
                .iter()
                .filter(|l| l["outcome"] == "ok")
                .count(),
            2
        );
    }

    #[test]
    fn notify_refusals() {
        let (h, _host) = harness("term-notify-refused");
        let params = |session: &str| json!({"session": session, "kind": "finished"});
        assert_eq!(
            not_allowed(&h.error("terminal.notify", params("t_aaaaaaaaaa"))),
            (
                "terminal-not-allowed".to_owned(),
                json!({"position": "off", "needs": "watch"})
            )
        );
        set(&h, TerminalPosition::Allow);
        let session = open(&h);
        set(&h, TerminalPosition::Watch);
        let unknown = h.page_with_peer(2, None);
        let e = unknown.error("terminal.notify", params(&session));
        assert_eq!((e.code, e.data), (ErrorCode::TerminalUnsafePeer, None));
        let sandboxed = h.page_with_peer(3, Some(true));
        assert_eq!(
            sandboxed.code("terminal.notify", params(&session)),
            "terminal-unsafe-peer"
        );
        let field = |p: Value| {
            let e = h.error("terminal.notify", p);
            assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");
            e.data.unwrap_or_default()["field"].clone()
        };
        assert_eq!(field(json!({"session": session, "kind": "done"})), "kind");
        assert_eq!(
            field(json!({"session": session, "kind": "waiting", "need": "coffee"})),
            "need"
        );
        assert_eq!(
            field(json!({"session": session, "kind": "finished", "need": "question"})),
            "need"
        );
        assert_eq!(
            field(json!({"session": session, "kind": "finished", "seconds": 604_801})),
            "seconds"
        );
        assert_eq!(
            h.code(
                "terminal.notify",
                json!({"session": session, "kind": "finished", "seconds": -1})
            ),
            "invalid-params"
        );
        assert_eq!(
            h.code(
                "terminal.notify",
                json!({"session": session, "kind": "message", "program": "/bin/sh"})
            ),
            "invalid-params"
        );
        let gone = h.error("terminal.notify", params("t_aaaaaaaaaa"));
        assert_eq!(
            (gone.code, gone.data),
            (
                ErrorCode::SessionGone,
                Some(json!({"session": "t_aaaaaaaaaa"}))
            )
        );
        // An ended session the registry still keeps may be told about; one dropped is gone. The registry counts its
        // keeping from the program's end, which its own thread records: the clock moves only after it did.
        set(&h, TerminalPosition::Allow);
        h.result("terminal.end", json!({"session": session}));
        wait_until("exited", || line(&h, &session).state == "exited");
        assert_eq!(h.code("terminal.notify", params(&session)), "ok");
        h.clock.advance(devtabd::terminal::EXITED_KEEP_MS + 1);
        assert_eq!(h.code("terminal.notify", params(&session)), "session-gone");
        let outcomes: Vec<String> = journaled(&h, "terminal.notify")
            .iter()
            .map(|l| l["outcome"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            outcomes,
            [
                "terminal-not-allowed",
                "terminal-unsafe-peer",
                "terminal-unsafe-peer",
                "invalid-params",
                "invalid-params",
                "invalid-params",
                "invalid-params",
                "invalid-params",
                "invalid-params",
                "session-gone",
                "ok",
                "session-gone",
            ]
        );
    }

    /// A failed command's code is any exit code a session can have: on Windows an unsigned 32-bit number
    /// (`0xC000013A` is 3221225786), or the same as a signed one; beyond that it is refused, as `code`.
    #[test]
    fn notify_takes_the_exit_codes_of_every_system() {
        let (h, _host, session) = watched("term-notify-code");
        let program = h.result("terminal.state", json!({}))["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["session"] == session)
            .unwrap()["title"]
            .as_str()
            .unwrap()
            .to_owned();
        for code in [3_221_225_786_i64, 4_294_967_295, -2_147_483_648] {
            menu_bar(&h);
            let r = h.result(
                "terminal.notify",
                json!({"session": session, "kind": "failed", "code": code}),
            );
            assert_eq!(r["menuBar"], "running", "{code}");
            assert_eq!(
                terminal_notices(&h)[0]["body"],
                format!("A command failed in {program} with exit code {code}."),
                "{code}"
            );
            h.clock.advance(10_000);
        }
        for code in [4_294_967_296_i64, -2_147_483_649] {
            let e = h.error(
                "terminal.notify",
                json!({"session": session, "kind": "failed", "code": code}),
            );
            assert_eq!(e.code, ErrorCode::InvalidParams, "{code}");
            assert_eq!(e.data.unwrap()["field"], "code", "{code}");
        }
        assert!(terminal_notices(&h).is_empty());
    }

    #[test]
    fn notify_is_counted_per_connection_and_per_session() {
        let (h, _host) = harness("term-notify-rate");
        set(&h, TerminalPosition::Allow);
        let (one, two) = (open(&h), open(&h));
        set(&h, TerminalPosition::Watch);
        let notify = |session: &str| json!({"session": session, "kind": "waiting"});
        let wait = |e: ErrorBody| {
            assert_eq!(e.code, ErrorCode::RateLimited);
            e.data.unwrap()["retryAfterMs"].as_u64().unwrap()
        };
        assert_eq!(h.code("terminal.notify", notify(&one)), "ok");
        assert_eq!(h.code("terminal.notify", notify(&two)), "ok");
        // One session's are ten seconds apart, whoever asks.
        h.clock.advance(4_000);
        assert_eq!(wait(h.error("terminal.notify", notify(&one))), 6_000);
        let page = h.page(2, None);
        assert_eq!(wait(page.error("terminal.notify", notify(&two))), 6_000);
        h.clock.advance(6_000);
        for _ in 0..2 {
            assert_eq!(h.code("terminal.notify", notify(&one)), "ok");
            assert_eq!(h.code("terminal.notify", notify(&two)), "ok");
            h.clock.advance(10_000);
        }
        // Six in this minute: the connection waits until the first two are a minute old; another connection not.
        assert_eq!(wait(h.error("terminal.notify", notify(&one))), 30_000);
        assert_eq!(page.code("terminal.notify", notify(&one)), "ok");
        h.clock.advance(30_000);
        assert_eq!(h.code("terminal.notify", notify(&two)), "ok");
        let limited = journaled(&h, "terminal.notify")
            .iter()
            .filter(|l| l["outcome"] == "rate-limited")
            .count();
        assert_eq!(limited, 3);
    }

    #[test]
    fn notify_without_the_menu_bar_keeps_nothing() {
        let (h, _host, session) = watched("term-notify-absent");
        let notify = json!({"session": session, "kind": "finished"});
        let r = h.result("terminal.notify", notify.clone());
        assert_eq!(r["menuBar"], "absent");
        let absent = notice_id(&r);
        assert!(terminal_notices(&h).is_empty(), "not kept for later");
        assert_eq!(reveal(&h, &absent), json!({"revealed": false}));
        // The menu bar program asked; ten seconds later it is gone.
        h.clock.advance(10_000);
        menu_bar(&h);
        h.clock.advance(10_000);
        assert_eq!(
            h.result("terminal.notify", notify.clone())["menuBar"],
            "absent"
        );
        // One it did not take in thirty seconds is dropped.
        h.clock.advance(10_000);
        menu_bar(&h);
        assert_eq!(
            h.result("terminal.notify", notify.clone())["menuBar"],
            "running"
        );
        h.clock.advance(30_000);
        assert!(terminal_notices(&h).is_empty());
    }

    #[test]
    fn notify_journals_no_word_and_no_number() {
        let (h, _host, session) = watched("term-notify-journal");
        menu_bar(&h);
        h.result(
            "terminal.notify",
            json!({"session": session, "kind": "failed", "code": 731, "seconds": 9_517}),
        );
        set(&h, TerminalPosition::Allow);
        h.clock.advance(10_000);
        menu_bar(&h);
        h.result(
            "terminal.notify",
            json!({"session": session, "kind": "waiting", "need": "auth",
                   "text": {"title": "Secret-Title", "body": "Secret-Body"}}),
        );
        let lines = journaled(&h, "terminal.notify");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["channel"], "browser");
        assert_eq!(
            lines[0]["detail"],
            json!({"session": session, "kind": "failed", "text": false, "menuBar": "running"})
        );
        assert_eq!(
            lines[1]["detail"],
            json!({"session": session, "kind": "waiting", "text": true, "menuBar": "running"})
        );
        let all = h.journal().join("\n");
        for word in ["Secret", "731", "9517", "auth", "Terminal", "A program"] {
            assert!(!all.contains(word), "{word} in the journal");
        }
    }

    #[test]
    fn a_click_tells_only_the_page_that_asked() {
        let (h, _host, session) = watched("term-reveal");
        let asking = h.page(2, None);
        let other = h.page(3, None);
        menu_bar(&h);
        let r = asking.result(
            "terminal.notify",
            json!({"session": session, "kind": "waiting"}),
        );
        let id = notice_id(&r);
        assert_eq!(terminal_notices(&h)[0]["reveal"], json!(id));
        reveals(&asking);
        reveals(&other);
        assert_eq!(reveal(&h, &id), json!({"revealed": true}));
        assert_eq!(
            reveals(&asking),
            vec![json!({"session": session, "notice": id})]
        );
        assert!(reveals(&other).is_empty());
        // A second click tells it again; an unknown id tells no one.
        assert_eq!(reveal(&h, &id), json!({"revealed": true}));
        assert_eq!(reveals(&asking).len(), 1);
        assert_eq!(reveal(&h, "n_aaaaaaaaaa"), json!({"revealed": false}));
        assert_eq!(reveal(&h, "not an id"), json!({"revealed": false}));
        // The page that asked is gone.
        drop(asking);
        assert_eq!(reveal(&h, &id), json!({"revealed": false}));
        assert!(reveals(&other).is_empty());
        let lines: Vec<Value> = h
            .journal()
            .iter()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|l| l["method"] == "terminal-reveal")
            .collect();
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0]["channel"], "devtab");
        assert_eq!(lines[0]["detail"], json!({"revealed": true}));
        assert_eq!(lines[4]["detail"], json!({"revealed": false}));
        assert!(!h.journal().join("\n").contains(&id), "no id journaled");
    }

    /// A file named like a shell, executable, which nothing runs: the fake PTYs only record the request. On Windows
    /// the shell is the server's choice, never `SHELL` (below, `shell_marks_on_windows_…`).
    #[cfg(unix)]
    fn shell_named(h: &Harness, name: &str) -> std::path::PathBuf {
        let dir = h.home().parent().unwrap().join("shells");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    #[cfg(unix)]
    fn with_shell(h: &Harness, shell: &std::path::Path, extra: &[(&str, &str)]) {
        let mut vars: Vec<(std::ffi::OsString, std::ffi::OsString)> = vec![
            ("HOME".into(), h.home().into_os_string()),
            ("SHELL".into(), shell.as_os_str().to_owned()),
        ];
        vars.extend(extra.iter().map(|(k, v)| ((*k).into(), (*v).into())));
        h.sup
            .terminals
            .set_launch(devtabd::terminal::shell::Launch { vars });
    }

    fn marked(h: &Harness, marks: Option<bool>) -> Value {
        let mut params = home();
        if let Some(marks) = marks {
            params["shellMarks"] = json!(marks);
        }
        h.result("terminal.open", params)
    }

    #[cfg(unix)]
    fn var(request: &devtabd::terminal::pty::PtyRequest, name: &str) -> Option<String> {
        request
            .env
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.to_string_lossy().into_owned())
    }

    /// Every file of the person's home folder with its bytes (the companion's state folder, which is in it, left out).
    #[cfg(unix)]
    fn person_files(h: &Harness) -> Vec<(std::path::PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        let mut folders = vec![h.home()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                let path = entry.path();
                if path.starts_with(&h.sup.layout.root) {
                    continue;
                }
                if path.is_dir() {
                    folders.push(path);
                } else {
                    out.push((path.clone(), std::fs::read(&path).unwrap()));
                }
            }
        }
        out.sort();
        out
    }

    #[cfg(unix)]
    #[test]
    fn shell_marks_for_zsh_and_bash_are_the_companion_s_files_only() {
        let (h, host) = harness("term-marks");
        set(&h, TerminalPosition::Allow);
        let home = h.home();
        std::fs::write(home.join(".zshrc"), "PS1='%# '\n").unwrap();
        std::fs::write(home.join(".bashrc"), "PS1='$ '\n").unwrap();
        let person = person_files(&h);
        assert_eq!(person.len(), 2);
        let state = h.sup.layout.shell();

        let zsh = shell_named(&h, "zsh");
        let theirs = home.join(".config/zsh").to_string_lossy().into_owned();
        with_shell(&h, &zsh, &[("ZDOTDIR", &theirs)]);
        let r = marked(&h, Some(true));
        assert_eq!(r["marks"], "on");
        let request = host.last().unwrap().request.clone();
        assert_eq!(request.program, zsh);
        assert_eq!(request.args, ["-l"]);
        assert_eq!(
            var(&request, "ZDOTDIR"),
            Some(state.join("zsh").to_string_lossy().into_owned())
        );
        assert_eq!(var(&request, "DEVTAB_SHELL_ZDOTDIR"), Some(theirs));
        assert_eq!(var(&request, "TERM_PROGRAM").as_deref(), Some("DevTab.Dev"));
        assert!(state.join("zsh/.zshenv").is_file());
        assert!(state.join("zsh/devtab.zsh").is_file());

        // A bash that reads `ENV` (not the system's own on macOS, below): POSIX mode, a login shell.
        with_shell(&h, &shell_named(&h, "bash"), &[("ENV", "/etc/theirs.sh")]);
        let r = marked(&h, Some(true));
        assert_eq!(r["marks"], "on");
        let request = host.last().unwrap().request.clone();
        assert_eq!(request.args, ["--posix", "-l"]);
        assert_eq!(var(&request, "DEVTAB_SHELL_LOGIN"), None);
        assert_eq!(
            var(&request, "ENV"),
            Some(
                state
                    .join("bash/devtab.bash")
                    .to_string_lossy()
                    .into_owned()
            )
        );
        assert_eq!(
            var(&request, "DEVTAB_SHELL_ENV").as_deref(),
            Some("/etc/theirs.sh")
        );
        assert_eq!(var(&request, "DEVTAB_SHELL_BASH").as_deref(), Some("1"));
        let history = home.join(".bash_history").to_string_lossy().into_owned();
        assert_eq!(var(&request, "HISTFILE"), Some(history));

        // The system's own bash that reads no `ENV` (macOS's): the script as its `--rcfile`, no login shell, and the
        // script reads the login files.
        let system_bash = devtabd::sys::SYSTEM_BASH_WITHOUT_ENV;
        if let Some(bash) = system_bash {
            with_shell(&h, std::path::Path::new(bash), &[]);
            assert_eq!(marked(&h, Some(true))["marks"], "on");
            let request = host.last().unwrap().request.clone();
            let script = state.join("bash/devtab.bash");
            assert_eq!(
                request.args,
                [
                    std::ffi::OsStr::new("--posix"),
                    std::ffi::OsStr::new("--rcfile"),
                    script.as_os_str()
                ]
            );
            assert_eq!(var(&request, "DEVTAB_SHELL_LOGIN").as_deref(), Some("1"));
            assert_eq!(
                var(&request, "ENV"),
                Some(script.to_string_lossy().into_owned())
            );
        }

        for fish_or_pwsh in ["fish", "pwsh"] {
            with_shell(&h, &shell_named(&h, fish_or_pwsh), &[]);
            assert_eq!(marked(&h, Some(true))["marks"], "on", "{fish_or_pwsh}");
        }
        // Nothing of the person's changed or was added.
        assert_eq!(person_files(&h), person);
        let lines = journaled(&h, "terminal.open");
        assert_eq!(lines[0]["detail"]["marks"], "on");
        assert_eq!(lines.len(), 4 + usize::from(system_bash.is_some()));
    }

    #[cfg(unix)]
    #[test]
    fn shell_marks_off_or_unsupported_leave_the_shell_as_it_was() {
        let (h, host) = harness("term-marks-off");
        set(&h, TerminalPosition::Allow);
        // sh has no way without the person's files.
        let r = marked(&h, Some(true));
        assert_eq!(r["marks"], "unsupported");
        let plain = host.last().unwrap().request.clone();
        assert_eq!(plain.args, ["-l"]);
        assert_eq!(var(&plain, "ENV"), None);
        // Not asked: off, and the same request.
        for asked in [None, Some(false)] {
            let r = marked(&h, asked);
            assert_eq!(r["marks"], "off", "{asked:?}");
            assert_eq!(host.last().unwrap().request, plain);
        }
        with_shell(&h, std::path::Path::new("/bin/bash"), &[]);
        let bash_plain = {
            marked(&h, None);
            host.last().unwrap().request.clone()
        };
        assert_eq!(bash_plain.args, ["-l"]);
        assert_eq!(var(&bash_plain, "ENV"), None);
        assert!(
            !h.sup.layout.shell().exists(),
            "nothing written until asked"
        );
        let marks: Vec<Value> = journaled(&h, "terminal.open")
            .iter()
            .map(|l| l["detail"]["marks"].clone())
            .collect();
        assert_eq!(marks, ["unsupported", "off", "off", "off"]);
    }

    #[cfg(unix)]
    #[test]
    fn shell_marks_the_companion_cannot_write_are_off() {
        let (h, host) = harness("term-marks-blocked");
        set(&h, TerminalPosition::Allow);
        // A file where the companion's folder would be.
        std::fs::write(h.sup.layout.shell(), "").unwrap();
        with_shell(&h, std::path::Path::new("/bin/bash"), &[]);
        assert_eq!(marked(&h, Some(true))["marks"], "off");
        let request = host.last().unwrap().request.clone();
        assert_eq!(request.args, ["-l"]);
        assert_eq!(var(&request, "ENV"), None);
    }

    /// On Windows the shell is the server's choice: PowerShell reads the companion's script after the person's
    /// profile; cmd has no way.
    #[cfg(windows)]
    #[test]
    fn shell_marks_on_windows_are_powershell_s_or_unsupported() {
        let (h, host) = harness("term-marks-windows");
        set(&h, TerminalPosition::Allow);
        let r = marked(&h, Some(true));
        let request = host.last().unwrap().request.clone();
        let name = devtabd::terminal::shell::shell_name(&request.program);
        if name.eq_ignore_ascii_case("pwsh") || name.eq_ignore_ascii_case("powershell") {
            assert_eq!(r["marks"], "on");
            let script = h.sup.layout.shell().join("pwsh").join("devtab.ps1");
            assert!(script.is_file());
            assert_eq!(request.args[..3], ["-NoLogo", "-NoExit", "-Command"]);
            assert_eq!(
                request.args[3],
                format!(". '{}'", script.to_string_lossy().replace('\'', "''")).as_str()
            );
        } else {
            assert_eq!(r["marks"], "unsupported", "{name}");
            assert!(!h.sup.layout.shell().exists());
        }
    }
}

/// The links in a terminal's output (step 21): `terminal.resolvePath`, `terminal.openPath` and
/// `terminal.openAddress` on the stand-in PTY, a temporary home and the recording opener (`sys::Opener`): nothing is
/// ever opened on the machine. Every refusal with its code and data; no answer and no journal line holds a path.
mod terminal_links {
    use super::*;
    use common::Page;
    use devtab_companion_api::admin::TerminalPosition;
    use devtab_companion_api::methods::{FileMode, OpenedVia};
    use devtabd::sys::Unavailable;
    use devtabd::terminal::pty::FakePtyHost;
    use devtabd::terminal::switch::SetBy;
    use std::path::PathBuf;
    use std::sync::Arc;

    const ORIGIN: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
    const OTHER: &str = "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/";
    const METHODS: [&str; 4] = [
        "terminal.resolvePath",
        "terminal.findPath",
        "terminal.openPath",
        "terminal.openAddress",
    ];

    /// A harness at `allow` with a page's session on the stand-in PTY.
    fn harness(label: &str) -> (Harness, Arc<FakePtyHost>, String) {
        with(label, |_| {})
    }

    fn with(
        label: &str,
        change: impl FnOnce(&mut devtabd::config::Config),
    ) -> (Harness, Arc<FakePtyHost>, String) {
        let h = Harness::with_config(label, change);
        let host = h.fake_terminals();
        set(&h, TerminalPosition::Allow);
        let session = h.result(
            "terminal.open",
            json!({"columns": 80, "rows": 24, "start": {"kind": "home"}}),
        )["session"]
            .as_str()
            .unwrap()
            .to_owned();
        (h, host, session)
    }

    fn set(h: &Harness, position: TerminalPosition) {
        h.sup
            .set_terminal_position(position, SetBy::Terminal, true)
            .unwrap();
    }

    /// A file of the temporary home (outside the projects), made: its canonical path.
    fn home_file(h: &Harness, rel: &str, text: &str) -> PathBuf {
        let path = h.home().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path.canonical().unwrap()
    }

    fn text(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    fn resolve(h: &Harness, session: &str, text: &str) -> Value {
        h.result(
            "terminal.resolvePath",
            json!({"session": session, "text": text}),
        )
    }

    fn open_path(session: &str, path: &str, action: &str) -> Value {
        json!({"session": session, "text": path, "action": action})
    }

    fn address(url: &str) -> Value {
        json!({ "url": url })
    }

    /// Parameters of each method that would pass.
    fn calls(session: &str, file: &str) -> [(&'static str, Value); 4] {
        [
            (
                "terminal.resolvePath",
                json!({"session": session, "text": file}),
            ),
            (
                "terminal.findPath",
                json!({"session": session, "text": file, "hover": 1,
                       "starts": [{"at": 0, "kind": "root"}], "views": ["plain"]}),
            ),
            ("terminal.openPath", open_path(session, file, "system")),
            ("terminal.openAddress", address("https://example.com/")),
        ]
    }

    fn code_and_data(e: &devtab_companion_api::errors::ErrorBody) -> (String, Value) {
        (
            e.code.as_str().to_owned(),
            e.data.clone().unwrap_or_default(),
        )
    }

    /// The method's journal lines.
    fn journaled(h: &Harness, method: &str) -> Vec<Value> {
        h.journal()
            .iter()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|l| l["method"] == method)
            .collect()
    }

    /// Every frame of one call on `page`, its final one last.
    fn frames(page: &Page, method: &str, params: Value) -> Vec<ServerFrame> {
        page.send(json!({"type": "call", "id": 777, "method": method, "params": params}));
        let mut all = Vec::new();
        loop {
            let frame = page.recv();
            let last = matches!(
                frame,
                ServerFrame::Result { id: 777, .. } | ServerFrame::Error { id: Some(777), .. }
            );
            all.push(frame);
            if last {
                return all;
            }
        }
    }

    fn token_of(answer: &Value) -> String {
        assert_eq!(answer["opened"], "editor", "{answer}");
        let token = answer["token"].as_str().unwrap().to_owned();
        assert_eq!(token.len(), 32);
        token
    }

    #[test]
    fn resolve_absolute_and_home() {
        let (h, _host, session) = harness("tl-abs");
        let file = home_file(&h, "notes/a.txt", "a\n");
        let home = text(&h.home());
        for (given, line) in [(text(&file), None), ("~/notes/a.txt:3".to_owned(), Some(3))] {
            let answer = resolve(&h, &session, &given);
            assert_eq!(
                answer,
                json!({"found": true, "kind": "file", "line": line, "column": null, "place": null}),
                "{given}"
            );
            assert!(!answer.to_string().contains(&home));
        }
        assert_eq!(
            resolve(&h, &session, "~/notes"),
            json!({"found": true, "kind": "folder", "line": null, "column": null, "place": null})
        );
        for missing in ["~/notes/none.txt", "~/notes/a.txt/x", ":12", "~"] {
            assert_eq!(resolve(&h, &session, missing)["found"], false, "{missing}");
        }
        assert_eq!(
            resolve(&h, &session, &text(&h.home().join("none.txt"))),
            json!({"found": false, "reason": "missing"})
        );
        #[cfg(unix)]
        assert_eq!(
            resolve(&h, &session, "/dev/null"),
            json!({"found": false, "reason": "missing"}),
            "a device is neither a file nor a folder"
        );
        // No such session.
        let e = h.error(
            "terminal.resolvePath",
            json!({"session": "t_zzzzzzzzzz", "text": text(&file)}),
        );
        assert_eq!(
            code_and_data(&e),
            ("session-gone".into(), json!({"session": "t_zzzzzzzzzz"}))
        );
    }

    /// A relative path starts in the folder of the session's program in front: here the test's own process (its
    /// folder is the package's, as cargo starts it), standing in for the program; the stand-in PTY's own processes
    /// have no folder.
    #[test]
    fn resolve_relative_by_foreground() {
        let (h, host, session) = harness("tl-rel");
        assert_eq!(
            resolve(&h, &session, "Cargo.toml:3"),
            json!({"found": false, "reason": "no-directory"})
        );
        host.last()
            .unwrap()
            .set_foreground(Some(std::process::id()));
        assert_eq!(
            resolve(&h, &session, "Cargo.toml:3"),
            json!({"found": true, "kind": "file", "line": 3, "column": null, "place": null})
        );
        assert_eq!(
            resolve(&h, &session, "./src(2, 7)"),
            json!({"found": true, "kind": "folder", "line": 2, "column": 7, "place": null})
        );
        assert_eq!(
            resolve(&h, &session, "no/such/file.rs"),
            json!({"found": false, "reason": "missing"})
        );
    }

    #[test]
    fn resolve_in_project() {
        let (h, _host, session) = harness("tl-proj");
        let file = h.root.join("src/app.txt");
        assert_eq!(
            resolve(&h, &session, &format!("{}:12:5", text(&file))),
            json!({"found": true, "kind": "file", "line": 12, "column": 5,
                   "place": {"project": PROJECT, "path": "src/app.txt"}})
        );
        assert_eq!(
            resolve(&h, &session, &text(&h.root))["place"],
            json!({"project": PROJECT, "path": ""})
        );
        // Through a symlink inside the project: the place of the file it names.
        assert_eq!(
            resolve(&h, &session, &text(&h.root.join("link-in")))["place"],
            json!({"project": PROJECT, "path": "src/app.txt"})
        );
    }

    #[test]
    fn resolve_git_is_not_named() {
        let (h, _host, session) = harness("tl-git");
        for inside in [".git/config", ".git", "link-git"] {
            let answer = resolve(&h, &session, &text(&h.root.join(inside)));
            assert_eq!(answer["found"], true, "{inside}");
            assert_eq!(answer["place"], Value::Null, "{inside}");
            assert!(!answer.to_string().contains(".git"), "{inside}");
        }
    }

    #[test]
    fn resolve_person_relative() {
        let (h, _host, _session) = harness("tl-person");
        let mirror = h.sup.terminals.add_mirror("make".into(), 80, 24).unwrap();
        assert_eq!(
            resolve(&h, mirror.id(), "src/app.txt:3"),
            json!({"found": false, "reason": "no-directory"})
        );
        // Absolute and `~/` paths work for every session.
        let file = home_file(&h, "a.txt", "a\n");
        assert_eq!(resolve(&h, mirror.id(), &text(&file))["found"], true);
        assert_eq!(resolve(&h, mirror.id(), "~/a.txt")["found"], true);
    }

    #[test]
    fn positions() {
        let (h, host, session) = harness("tl-positions");
        let file = text(&home_file(&h, "a.txt", "a\n"));
        for position in [TerminalPosition::Off, TerminalPosition::Watch] {
            set(&h, position);
            for (method, params) in calls(&session, &file) {
                // An address needs only `watch` (`address_positions`).
                let needs = if method == "terminal.openAddress" {
                    if position == TerminalPosition::Watch {
                        continue;
                    }
                    "watch"
                } else {
                    "allow"
                };
                assert_eq!(
                    code_and_data(&h.error(method, params)),
                    (
                        "terminal-not-allowed".to_owned(),
                        json!({"position": position.as_str(), "needs": needs})
                    ),
                    "{method} at {position:?}"
                );
            }
        }
        for method in METHODS {
            let lines = journaled(&h, method);
            let refused = if method == "terminal.openAddress" {
                1
            } else {
                2
            };
            assert_eq!(lines.len(), refused, "{method}");
            assert!(lines.iter().all(|l| l["outcome"] == "terminal-not-allowed"));
        }
        assert_eq!(host.spawned().len(), 1, "only the session of the harness");
        assert!(h.opener.calls().is_empty());
    }

    #[test]
    fn unknown_peer() {
        let (h, host, session) = harness("tl-peer");
        let file = text(&home_file(&h, "a.txt", "a\n"));
        for sandboxed in [None, Some(true)] {
            let page = h.page_with_peer(3, sandboxed);
            for (method, params) in calls(&session, &file) {
                let e = page.error(method, params);
                assert_eq!(e.code, ErrorCode::TerminalUnsafePeer, "{method}");
                assert_eq!(e.data, None, "{method}");
            }
        }
        assert_eq!(host.spawned().len(), 1);
        assert!(h.opener.calls().is_empty());
    }

    #[test]
    fn text_rules() {
        let (h, _host, session) = harness("tl-text");
        let long = "a".repeat(1025);
        for bad in ["", long.as_str(), "a\u{7}b", "src/a.rs\n"] {
            for (method, params) in [
                (
                    "terminal.resolvePath",
                    json!({"session": session, "text": bad}),
                ),
                ("terminal.openPath", open_path(&session, bad, "reveal")),
            ] {
                assert_eq!(
                    code_and_data(&h.error(method, params)),
                    ("invalid-params".into(), json!({"field": "text"})),
                    "{method} {bad:?}"
                );
            }
        }
        // 1 024 characters (not bytes) are a text.
        let most = "é".repeat(1024);
        assert_eq!(resolve(&h, &session, &most)["found"], false);
        // An action the method does not take names its field.
        assert_eq!(
            code_and_data(&h.error("terminal.openPath", open_path(&session, "a", "run"))),
            ("invalid-params".into(), json!({"field": "action"}))
        );
        assert!(h.opener.calls().is_empty());
    }

    #[test]
    fn open_project_file() {
        let (h, _host, session) = harness("tl-open-proj");
        let page = h.page(2, Some(ORIGIN));
        let file = text(&h.root.join("src/app.txt"));
        let all = frames(
            &page,
            "terminal.openPath",
            open_path(&session, &format!("{file}:12"), "editor"),
        );
        assert!(
            !all.iter().any(|f| matches!(f, ServerFrame::Event { .. })),
            "no open.requested: {all:?}"
        );
        let ServerFrame::Result { result, .. } = all.last().unwrap() else {
            panic!("{all:?}")
        };
        let token = token_of(result);
        assert!(h.browser.launches().is_empty());
        // Another extension cannot claim it; the page that asked can, once: the project's file, line 12 (11 from 0).
        let other = h.page(3, Some(OTHER));
        assert_eq!(
            other.code("openFile.claim", json!({ "token": token })),
            "not-found"
        );
        let claimed = page.result("openFile.claim", json!({ "token": token }));
        assert_eq!(
            (
                &claimed["kind"],
                &claimed["project"],
                &claimed["path"],
                &claimed["line"],
                &claimed["column"]
            ),
            (
                &json!("project"),
                &json!(PROJECT),
                &json!("src/app.txt"),
                &json!(11),
                &json!(null)
            ),
            "{claimed}"
        );
        assert_eq!(
            page.code("openFile.claim", json!({ "token": token })),
            "not-found"
        );
        assert!(h.opener.calls().is_empty());
        // The page asked for it itself: its browser does not come forward for it.
        h.opener
            .brings_forward
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(page.code("page.bringForward", json!({})), "not-found");
        assert!(h.opener.forward.lock().unwrap().is_empty());
        // A connection whose extension the relay did not name gets no opening.
        let unnamed = h.page(4, None);
        assert_eq!(
            unnamed.code("terminal.openPath", open_path(&session, &file, "editor")),
            "not-found"
        );
    }

    #[test]
    fn open_outside_read_only() {
        let (h, _host, session) = harness("tl-open-out");
        let page = h.page(2, Some(ORIGIN));
        let file = home_file(&h, "notes/a.txt", "one\ntwo\n");
        let answer = page.result(
            "terminal.openPath",
            open_path(&session, &format!("{}(2,1)", text(&file)), "editor"),
        );
        let token = token_of(&answer);
        let entry = h.sup.open_files.at(&file).expect("an open file");
        assert_eq!(
            (entry.mode, entry.via, entry.reason),
            (FileMode::Read, OpenedVia::TerminalPage, None)
        );
        assert!(h.browser.launches().is_empty());
        let other = h.page(3, Some(OTHER));
        assert_eq!(
            other.code("openFile.claim", json!({ "token": token })),
            "not-found"
        );
        let claimed = page.result("openFile.claim", json!({ "token": token }));
        assert_eq!(
            (
                &claimed["kind"],
                &claimed["file"],
                &claimed["mode"],
                &claimed["line"],
                &claimed["column"]
            ),
            (
                &json!("file"),
                &json!(entry.id),
                &json!("read"),
                &json!(1),
                &json!(0)
            ),
            "{claimed}"
        );
        // Opened again: the same open file, as it is.
        let again = token_of(&page.result(
            "terminal.openPath",
            open_path(&session, &text(&file), "editor"),
        ));
        assert_eq!(
            page.result("openFile.claim", json!({ "token": again }))["file"],
            json!(entry.id)
        );
        // A file the person opened for editing stays theirs: the click opens it as it is.
        let theirs = home_file(&h, "notes/b.txt", "b\n");
        h.opened(&theirs);
        let before = h.sup.open_files.at(&theirs).unwrap();
        assert_eq!(before.mode, FileMode::Edit);
        let t = token_of(&page.result(
            "terminal.openPath",
            open_path(&session, &text(&theirs), "editor"),
        ));
        assert_eq!(h.sup.open_files.at(&theirs).unwrap(), before);
        assert_eq!(
            page.result("openFile.claim", json!({ "token": t }))["mode"],
            "edit"
        );
        // Binary and too large, as for links.
        let binary = h.home().join("notes/b.bin");
        std::fs::write(&binary, b"BIN\x00\x01").unwrap();
        assert_eq!(
            page.code(
                "terminal.openPath",
                open_path(&session, &text(&binary), "editor")
            ),
            "binary"
        );
        assert!(h.sup.open_files.at(&binary.canonical().unwrap()).is_none());
        assert!(h.opener.calls().is_empty());
    }

    #[test]
    fn open_secret_or_runnable() {
        let (h, _host, session) = harness("tl-open-secret");
        let page = h.page(2, Some(ORIGIN));
        let secret = home_file(&h, "notes/.env", "A=1\n");
        let runs = home_file(&h, ".zshrc", "echo hi\n");
        // The answer of a file that is not there: a secret or a file that runs by itself answers the same.
        let missing = code_and_data(&page.error(
            "terminal.openPath",
            open_path(&session, &text(&h.home().join("none.txt")), "editor"),
        ));
        assert_eq!(missing.0, "not-found");
        for path in [&secret, &runs, &h.root.join(".git/config")] {
            for action in ["editor", "system"] {
                let e = page.error(
                    "terminal.openPath",
                    open_path(&session, &text(path), action),
                );
                assert_eq!(code_and_data(&e), missing, "{} {action}", path.display());
                assert_eq!(e.message, "no such file or folder");
            }
            assert!(h.sup.open_files.at(path).is_none());
        }
        assert!(h.opener.calls().is_empty());
    }

    #[test]
    fn open_system() {
        let (h, _host, session) = harness("tl-system");
        let project = h.root.join("src/app.txt").canonical().unwrap();
        let outside = home_file(&h, "notes/report.txt", "r\n");
        let script = home_file(&h, "notes/run.sh", "#!/bin/sh\necho run\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        for path in [&project, &outside, &script] {
            assert_eq!(
                h.result(
                    "terminal.openPath",
                    open_path(&session, &text(path), "system")
                ),
                json!({"opened": "system"})
            );
        }
        assert_eq!(
            h.opener.calls(),
            vec![
                ("file", text(&project)),
                ("file", text(&outside)),
                ("file", text(&script)),
            ]
        );
        assert!(h.sup.open_files.at(&outside).is_none());
        assert!(h.sup.open_files.at(&script).is_none());
        assert!(h.sup.pending_opens(Some(ORIGIN), &|_| true).is_empty());
        assert!(h.browser.launches().is_empty());
    }

    #[test]
    fn open_system_refusals() {
        let (h, _host, session) = harness("tl-system-no");
        let secret = home_file(&h, "notes/.env", "A=1\n");
        let runs = home_file(&h, ".zshrc", "echo hi\n");
        for path in [
            secret,
            runs,
            h.root.join(".git/config"),
            h.root.join(".env"),
        ] {
            assert_eq!(
                h.code(
                    "terminal.openPath",
                    open_path(&session, &text(&path), "system")
                ),
                "not-found",
                "{}",
                path.display()
            );
        }
        assert!(h.opener.calls().is_empty());
    }

    #[test]
    fn open_system_folder() {
        let (h, _host, session) = harness("tl-system-folder");
        let folder = h.home().join("notes");
        let app = h.home().join("notes/X.app");
        std::fs::create_dir_all(&app).unwrap();
        for path in [&folder, &app] {
            assert_eq!(
                h.result(
                    "terminal.openPath",
                    open_path(&session, &text(path), "system")
                ),
                json!({"opened": "reveal"})
            );
        }
        assert_eq!(
            h.opener.calls(),
            vec![
                ("reveal", text(&folder.canonical().unwrap())),
                ("reveal", text(&app.canonical().unwrap())),
            ]
        );
    }

    #[test]
    fn open_system_unavailable() {
        let (h, _host, session) = harness("tl-system-unavailable");
        let file = text(&home_file(&h, "report.pdf", "%PDF\n"));
        for (why, reason) in [
            (Unavailable::NoOpener, "no-opener"),
            (Unavailable::NoAssociation, "no-association"),
            (Unavailable::Failed, "failed"),
        ] {
            h.opener.fail_with(Some(why));
            assert_eq!(
                code_and_data(&h.error("terminal.openPath", open_path(&session, &file, "system"))),
                ("open-unavailable".into(), json!({ "reason": reason }))
            );
        }
        assert_eq!(h.opener.calls().len(), 3);
    }

    #[test]
    fn open_system_positions() {
        let (h, _host, session) = harness("tl-system-positions");
        let file = text(&home_file(&h, "report.pdf", "%PDF\n"));
        for position in [TerminalPosition::Off, TerminalPosition::Watch] {
            set(&h, position);
            assert_eq!(
                code_and_data(&h.error("terminal.openPath", open_path(&session, &file, "system"))),
                (
                    "terminal-not-allowed".into(),
                    json!({"position": position.as_str(), "needs": "allow"})
                )
            );
        }
        assert!(h.opener.calls().is_empty());
    }

    #[test]
    fn open_system_journal() {
        let (h, _host, session) = harness("tl-system-journal");
        let file = text(&home_file(&h, "report.pdf", "%PDF\n"));
        h.result("terminal.openPath", open_path(&session, &file, "system"));
        let lines = journaled(&h, "terminal.openPath");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["outcome"], "ok");
        assert_eq!(
            lines[0]["detail"],
            json!({"session": session, "action": "system", "kind": "file", "inProject": false})
        );
        let journal = h.journal().join("\n");
        assert!(!journal.contains(&text(&h.home())) && !journal.contains("report"));
    }

    #[test]
    fn reveal_file_and_folder() {
        let (h, _host, session) = harness("tl-reveal");
        let file = home_file(&h, "notes/a.txt", "a\n");
        let folder = file.parent().unwrap().to_path_buf();
        assert_eq!(
            h.result(
                "terminal.openPath",
                open_path(&session, &text(&file), "reveal")
            ),
            json!({"opened": "reveal"})
        );
        assert_eq!(
            h.result(
                "terminal.openPath",
                open_path(&session, &text(&folder), "reveal")
            ),
            json!({"opened": "reveal"})
        );
        // The editor opens no folder: it is shown.
        assert_eq!(
            h.result(
                "terminal.openPath",
                open_path(&session, &text(&h.root.join("src")), "editor")
            ),
            json!({"opened": "reveal"})
        );
        assert_eq!(
            h.opener.calls(),
            vec![
                ("reveal", text(&file)),
                ("reveal", text(&folder)),
                ("reveal", text(&h.root.join("src").canonical().unwrap())),
            ]
        );
        // A secret place is shown as any other: a file manager runs nothing.
        let secret = home_file(&h, "notes/.env", "A=1\n");
        assert_eq!(
            h.result(
                "terminal.openPath",
                open_path(&session, &text(&secret), "reveal")
            ),
            json!({"opened": "reveal"})
        );
        assert!(journaled(&h, "terminal.openPath").iter().any(|l| l["detail"]
            == json!({"session": session, "action": "reveal", "kind": "folder", "inProject": true})));
    }

    #[test]
    fn reveal_without_manager() {
        let (h, _host, session) = harness("tl-reveal-none");
        let file = text(&home_file(&h, "a.txt", "a\n"));
        for (why, reason) in [
            (Unavailable::NoOpener, "no-file-manager"),
            (Unavailable::Failed, "failed"),
        ] {
            h.opener.fail_with(Some(why));
            assert_eq!(
                code_and_data(&h.error("terminal.openPath", open_path(&session, &file, "reveal"))),
                ("reveal-unavailable".into(), json!({ "reason": reason }))
            );
        }
    }

    #[test]
    fn rate_limits() {
        let (h, _host, session) = with("tl-rate", |c| {
            c.limits.terminal_resolves_per_second = 20;
        });
        let file = text(&home_file(&h, "a.txt", "a\n"));
        let codes: Vec<String> = (0..21)
            .map(|_| {
                h.code(
                    "terminal.resolvePath",
                    json!({"session": session, "text": file}),
                )
            })
            .collect();
        assert_eq!(codes.iter().filter(|c| *c == "ok").count(), 20);
        assert_eq!(codes[20], "rate-limited");
        // Its own budget: the terminal's other calls go on.
        assert_eq!(h.code("terminal.state", json!({})), "ok");
        h.clock.advance(1000);
        assert_eq!(
            h.code(
                "terminal.resolvePath",
                json!({"session": session, "text": file})
            ),
            "ok"
        );
        // Openings: `opensPerTenSeconds` (5), apart from the person's.
        for _ in 0..5 {
            assert_eq!(
                h.code("terminal.openPath", open_path(&session, &file, "reveal")),
                "ok"
            );
        }
        let e = h.error("terminal.openPath", open_path(&session, &file, "reveal"));
        assert_eq!(e.code, ErrorCode::RateLimited);
        assert_eq!(h.opener.calls().len(), 5);
        let theirs = home_file(&h, "theirs.txt", "t\n");
        h.opened(&theirs);
        h.clock.advance(10_000);
        assert_eq!(
            h.code("terminal.openPath", open_path(&session, &file, "reveal")),
            "ok"
        );
    }

    #[test]
    fn journal() {
        let (h, _host, session) = harness("tl-journal");
        let page = h.page(2, Some(ORIGIN));
        let file = home_file(&h, "notes/secret-name.txt", "a\n");
        for _ in 0..30 {
            page.result(
                "terminal.resolvePath",
                json!({"session": session, "text": text(&file)}),
            );
        }
        page.result(
            "terminal.openPath",
            open_path(&session, &text(&h.root.join("src/app.txt")), "editor"),
        );
        page.result(
            "terminal.openPath",
            open_path(&session, &text(&file), "reveal"),
        );
        assert_eq!(
            page.code(
                "terminal.openPath",
                open_path(&session, "~/none.txt", "editor")
            ),
            "not-found"
        );
        assert!(journaled(&h, "terminal.resolvePath").is_empty());
        let lines = journaled(&h, "terminal.openPath");
        let ok: Vec<&Value> = lines.iter().filter(|l| l["outcome"] == "ok").collect();
        assert_eq!(ok.len(), 2);
        assert_eq!(
            ok[0]["detail"],
            json!({"session": session, "action": "editor", "kind": "file", "inProject": true})
        );
        assert_eq!(ok[0]["project"], PROJECT);
        assert_eq!(
            ok[1]["detail"],
            json!({"session": session, "action": "reveal", "kind": "file", "inProject": false})
        );
        assert_eq!(
            lines.iter().filter(|l| l["outcome"] == "not-found").count(),
            1
        );
        let journal = h.journal().join("\n");
        for word in ["secret-name", "app.txt", "none.txt", &text(&h.home())] {
            assert!(!journal.contains(word), "{word}");
        }
    }

    #[test]
    fn address_opens() {
        let (h, _host, _session) = harness("tl-address");
        for url in ["https://example.com/a?b=1", "HTTP://Example.com"] {
            assert_eq!(
                h.result("terminal.openAddress", address(url)),
                json!({"opened": true})
            );
        }
        assert_eq!(
            h.opener.calls(),
            vec![
                ("address", "https://example.com/a?b=1".to_owned()),
                ("address", "HTTP://Example.com".to_owned()),
            ]
        );
        assert!(h.browser.launches().is_empty());
    }

    #[test]
    fn address_schemes() {
        let (h, _host, _session) = harness("tl-address-schemes");
        for url in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "chrome://settings",
            "data:text/html,x",
            "devtab://open/x",
            "ftp://a.b",
            "https://",
            "https:/a.b",
        ] {
            assert_eq!(
                code_and_data(&h.error("terminal.openAddress", address(url))),
                ("invalid-params".into(), json!({"field": "url"})),
                "{url}"
            );
        }
        assert!(h.opener.calls().is_empty());
    }

    #[test]
    fn address_text_rules() {
        let (h, _host, _session) = harness("tl-address-text");
        let base = "https://e.com/";
        let longest = format!("{base}{}", "a".repeat(2048 - base.len()));
        let over = format!("{longest}a");
        for url in ["", over.as_str(), "https://a.b/c d", "https://a.b/\u{0}"] {
            assert_eq!(
                code_and_data(&h.error("terminal.openAddress", address(url))),
                ("invalid-params".into(), json!({"field": "url"})),
                "{} characters",
                url.chars().count()
            );
        }
        assert!(h.opener.calls().is_empty());
        assert_eq!(
            h.result("terminal.openAddress", address(&longest)),
            json!({"opened": true})
        );
        assert_eq!(h.opener.calls(), vec![("address", longest)]);
    }

    /// An address opens at `watch` too (a click on a link does in other terminals); at `off` nothing does.
    #[test]
    fn address_positions() {
        let (h, _host, session) = harness("tl-address-positions");
        let file = text(&home_file(&h, "a.txt", "a\n"));
        set(&h, TerminalPosition::Off);
        assert_eq!(
            code_and_data(&h.error("terminal.openAddress", address("https://example.com/"))),
            (
                "terminal-not-allowed".into(),
                json!({"position": "off", "needs": "watch"})
            )
        );
        assert!(h.opener.calls().is_empty());
        set(&h, TerminalPosition::Watch);
        assert_eq!(
            h.result("terminal.openAddress", address("https://example.com/a")),
            json!({ "opened": true })
        );
        assert_eq!(
            h.opener.calls(),
            vec![("address", "https://example.com/a".to_owned())]
        );
        // A path still needs `allow`, whatever the action.
        for action in ["editor", "reveal", "system"] {
            assert_eq!(
                code_and_data(&h.error("terminal.openPath", open_path(&session, &file, action))),
                (
                    "terminal-not-allowed".into(),
                    json!({"position": "watch", "needs": "allow"})
                ),
                "{action}"
            );
        }
        let journaled = journaled(&h, "terminal.openAddress");
        assert_eq!(
            journaled
                .iter()
                .map(|l| l["outcome"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["terminal-not-allowed", "ok"]
        );
        assert_eq!(h.opener.calls().len(), 1);
    }

    #[test]
    fn address_unknown_peer() {
        let (h, _host, _session) = harness("tl-address-peer");
        let unknown = h.page_with_peer(3, None);
        let e = unknown.error("terminal.openAddress", address("https://example.com/"));
        assert_eq!((e.code, e.data), (ErrorCode::TerminalUnsafePeer, None));
        assert!(h.opener.calls().is_empty());
    }

    #[test]
    fn address_rate_shared() {
        let (h, _host, session) = with("tl-address-rate", |c| {
            c.limits.opens_per_ten_seconds = 4;
        });
        let file = text(&home_file(&h, "a.txt", "a\n"));
        for _ in 0..2 {
            assert_eq!(
                h.code("terminal.openPath", open_path(&session, &file, "reveal")),
                "ok"
            );
            assert_eq!(
                h.code("terminal.openAddress", address("https://example.com/")),
                "ok"
            );
        }
        let e = h.error("terminal.openAddress", address("https://example.com/"));
        assert_eq!(e.code, ErrorCode::RateLimited);
        assert_eq!(h.opener.calls().len(), 4);
        // A person's opening is counted apart.
        h.opened(&home_file(&h, "theirs.txt", "t\n"));
        h.clock.advance(10_000);
        assert_eq!(
            h.code("terminal.openAddress", address("https://example.com/")),
            "ok"
        );
    }

    #[test]
    fn address_without_opener() {
        let (h, _host, _session) = harness("tl-address-none");
        h.opener.fail_with(Some(Unavailable::NoOpener));
        assert_eq!(
            code_and_data(&h.error("terminal.openAddress", address("https://example.com/"))),
            ("browser-unavailable".into(), json!({"reason": "no-opener"}))
        );
    }

    #[test]
    fn address_opener_fails() {
        let (h, _host, _session) = harness("tl-address-fails");
        h.opener.fail_with(Some(Unavailable::Failed));
        assert_eq!(
            code_and_data(&h.error("terminal.openAddress", address("https://example.com/"))),
            ("browser-unavailable".into(), json!({"reason": "failed"}))
        );
    }

    #[test]
    fn address_journal() {
        let (h, _host, _session) = harness("tl-address-journal");
        h.result(
            "terminal.openAddress",
            address("https://secret.example/token=abc"),
        );
        let lines = journaled(&h, "terminal.openAddress");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["detail"], json!({"scheme": "https"}));
        let journal = h.journal().join("\n");
        for word in ["secret", "example", "token"] {
            assert!(!journal.contains(word), "{word}");
        }
    }
}

/// Images from a terminal's output (`terminal.resolvePath`'s `image`, `terminal.openPath`'s `image`,
/// `terminal.readImage`): every image is made by the test in its own temporary folders.
mod terminal_images {
    use super::*;
    use common::{Page, png};
    use devtab_companion_api::admin::TerminalPosition;
    use devtab_companion_api::base64;
    use devtabd::terminal::images::{MAX_OPEN_IMAGES, is_image_id};
    use devtabd::terminal::pty::FakePtyHost;
    use devtabd::terminal::switch::SetBy;
    use std::path::PathBuf;
    use std::sync::Arc;

    const ORIGIN: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
    const OTHER: &str = "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/";
    const LIMIT: u64 = 5 * 1024 * 1024;
    const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"3\"></svg>\n";

    /// The start of a HEIC file: a `ftyp` box, brand `heic`.
    fn heic() -> Vec<u8> {
        let mut b = vec![0, 0, 0, 0x18];
        b.extend_from_slice(b"ftypheic\0\0\0\0mif1heic");
        b.extend_from_slice(&[0; 40]);
        b
    }

    /// The start of a JPEG file.
    fn jpeg() -> Vec<u8> {
        let mut b = vec![0xff, 0xd8, 0xff, 0xe0, 0, 0x10];
        b.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0\xff\xd9");
        b
    }

    /// A PNG of exactly `size` bytes: a real one, then bytes after its end.
    fn png_of(size: u64) -> Vec<u8> {
        let mut b = png(4, 3, 1);
        let mut n = 0u32;
        while (b.len() as u64) < size {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            b.push(n.to_le_bytes()[2]);
        }
        b
    }

    /// A harness at `allow` with a page's session on the stand-in PTY.
    fn harness(label: &str) -> (Harness, Arc<FakePtyHost>, String) {
        let h = Harness::new(label);
        let host = h.fake_terminals();
        set(&h, TerminalPosition::Allow);
        let session = h.result(
            "terminal.open",
            json!({"columns": 80, "rows": 24, "start": {"kind": "home"}}),
        )["session"]
            .as_str()
            .unwrap()
            .to_owned();
        (h, host, session)
    }

    fn set(h: &Harness, position: TerminalPosition) {
        h.sup
            .set_terminal_position(position, SetBy::Terminal, true)
            .unwrap();
    }

    /// `bytes` written at `path` (folders made): its canonical path.
    fn write(path: &Path, bytes: &[u8]) -> PathBuf {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
        path.canonical().unwrap()
    }

    fn text(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    fn open_path(session: &str, path: &Path, action: &str) -> Value {
        json!({"session": session, "text": text(path), "action": action})
    }

    /// An `editor` click on an image: its id.
    fn open_image(page: &Page, session: &str, path: &Path) -> String {
        let answer = page.result("terminal.openPath", open_path(session, path, "editor"));
        assert_eq!(answer["opened"], "image", "{answer}");
        assert_eq!(answer.as_object().unwrap().len(), 2, "{answer}");
        let id = answer["image"].as_str().unwrap().to_owned();
        assert!(is_image_id(&id), "{id}");
        id
    }

    fn read(page: &Page, id: &str) -> Value {
        page.result("terminal.readImage", json!({ "image": id }))
    }

    fn read_error(page: &Page, id: &str) -> (String, Value) {
        code_and_data(&page.error("terminal.readImage", json!({ "image": id })))
    }

    fn data(answer: &Value) -> Vec<u8> {
        base64::decode(answer["data"].as_str().unwrap()).unwrap()
    }

    fn code_and_data(e: &devtab_companion_api::errors::ErrorBody) -> (String, Value) {
        (
            e.code.as_str().to_owned(),
            e.data.clone().unwrap_or_default(),
        )
    }

    fn journaled(h: &Harness, method: &str) -> Vec<Value> {
        h.journal()
            .iter()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|l| l["method"] == method)
            .collect()
    }

    /// One call on `page` whatever its frames: every frame as sent, and the final one parsed (joined from `chunk`
    /// frames when the answer was long).
    fn call_raw(page: &Page, method: &str, params: Value) -> (Vec<Vec<u8>>, ServerFrame) {
        page.send(json!({"type": "call", "id": 777, "method": method, "params": params}));
        let mut sent = Vec::new();
        let mut joiner = devtabd::api::chunk::Reassembler::default();
        loop {
            let bytes = page.recv_raw();
            let frame: ServerFrame = serde_json::from_slice(&bytes).unwrap();
            sent.push(bytes);
            match frame {
                ServerFrame::Chunk {
                    seq, last, data, ..
                } => {
                    if let devtabd::api::chunk::Joined::Done(m) =
                        joiner.push(seq, last, &data).unwrap()
                    {
                        return (sent, serde_json::from_str(&m).unwrap());
                    }
                }
                ServerFrame::Result { id: 777, .. } | ServerFrame::Error { id: Some(777), .. } => {
                    return (sent, frame);
                }
                _ => {}
            }
        }
    }

    #[test]
    fn resolve_marks_image() {
        let (h, _host, session) = harness("ti-resolve");
        let logo = write(&h.root.join("docs/logo.png"), &png(4, 3, 1));
        let svg = write(&h.root.join("docs/logo.svg"), SVG.as_bytes());
        let notes = write(&h.root.join("docs/notes.png"), b"a text in a png's name\n");
        let resolve = |path: &Path| {
            h.result(
                "terminal.resolvePath",
                json!({"session": session, "text": text(path)}),
            )
        };
        assert_eq!(
            resolve(&logo),
            json!({"found": true, "kind": "file", "image": true, "line": null, "column": null,
                   "place": {"project": PROJECT, "path": "docs/logo.png"}})
        );
        for not_an_image in [&svg, &notes, &h.root.join("docs")] {
            let answer = resolve(not_an_image);
            assert_eq!(answer["found"], true);
            assert!(answer.get("image").is_none(), "{answer}");
        }
        // Outside the projects, the same; a secret place's file is not even read.
        let shot = write(&h.home().join("pics/shot.png"), &png(2, 2, 3));
        assert_eq!(resolve(&shot)["image"], true);
        let hidden = write(&h.home().join(".ssh/key.png"), &png(2, 2, 3));
        let answer = resolve(&hidden);
        assert_eq!(answer["found"], true);
        assert!(answer.get("image").is_none(), "{answer}");
        assert!(journaled(&h, "terminal.resolvePath").is_empty());
    }

    #[test]
    fn open_image_in_project() {
        let (h, _host, session) = harness("ti-open-proj");
        let logo = write(&h.root.join("docs/logo.png"), &png(4, 3, 1));
        let page = h.page(2, Some(ORIGIN));
        let (sent, last) = call_raw(
            &page,
            "terminal.openPath",
            open_path(&session, &logo, "editor"),
        );
        assert!(
            !sent.iter().any(|f| matches!(
                serde_json::from_slice(f).unwrap(),
                ServerFrame::Event { name, .. } if name == "open.requested"
            )),
            "no open.requested"
        );
        let ServerFrame::Result { result, .. } = last else {
            panic!("{last:?}")
        };
        assert_eq!(result["opened"], "image");
        assert!(is_image_id(result["image"].as_str().unwrap()), "{result}");
        assert_eq!(h.sup.terminal_images.len(), 1);
        // No opening waits, no open file was made, nothing was started.
        assert_eq!(
            page.result("openFile.pending", json!({})),
            json!({ "tokens": [] })
        );
        assert!(h.sup.open_files.at(&logo).is_none());
        assert!(h.browser.launches().is_empty());
        assert!(h.opener.calls().is_empty());
        // A connection whose extension the relay did not name gets none.
        let unnamed = h.page(3, None);
        assert_eq!(
            unnamed.code("terminal.openPath", open_path(&session, &logo, "editor")),
            "not-found"
        );
        assert_eq!(h.sup.terminal_images.len(), 1);
    }

    #[test]
    fn open_image_outside() {
        let (h, _host, session) = harness("ti-open-out");
        let bytes = png(5, 4, 2);
        let shot = write(&h.home().join("pics/shot.png"), &bytes);
        let page = h.page(2, Some(ORIGIN));
        let id = open_image(&page, &session, &shot);
        let answer = read(&page, &id);
        assert_eq!(answer["place"], Value::Null);
        assert_eq!(answer["name"], "shot.png");
        assert_eq!(data(&answer), bytes);
        assert!(h.sup.open_files.at(&shot).is_none());
        assert!(!answer.to_string().contains(&text(&h.home())));
    }

    #[test]
    fn open_image_secret() {
        let (h, _host, session) = harness("ti-open-secret");
        let page = h.page(2, Some(ORIGIN));
        let missing = page.error(
            "terminal.openPath",
            open_path(&session, &h.home().join("none.png"), "editor"),
        );
        assert_eq!(missing.code, ErrorCode::NotFound);
        let refused = [
            write(&h.home().join(".ssh/key.png"), &png(2, 2, 1)),
            write(&h.home().join(".ssh/key.heic"), &heic()),
            write(&h.home().join("pics/.env"), &png(2, 2, 1)),
            write(&h.root.join(".git/logo.png"), &png(2, 2, 1)),
        ];
        for path in &refused {
            let e = page.error("terminal.openPath", open_path(&session, path, "editor"));
            assert_eq!(
                (code_and_data(&e), &e.message),
                (code_and_data(&missing), &missing.message),
                "{}",
                path.display()
            );
        }
        assert!(h.sup.terminal_images.is_empty());
    }

    #[test]
    fn open_same_twice() {
        let (h, _host, session) = harness("ti-twice");
        let logo = write(&h.root.join("docs/logo.png"), &png(4, 3, 1));
        let page = h.page(2, Some(ORIGIN));
        let first = open_image(&page, &session, &logo);
        // Given another way (from the home folder), the same file.
        let again = page.result(
            "terminal.openPath",
            json!({"session": session, "text": format!("{}:3", text(&logo)), "action": "editor"}),
        );
        assert_eq!(again["image"], json!(first));
        assert_eq!(h.sup.terminal_images.len(), 1);
        // Another extension's page has its own.
        let other = h.page(3, Some(OTHER));
        let theirs = open_image(&other, &session, &logo);
        assert_ne!(theirs, first);
        assert_eq!(h.sup.terminal_images.len(), 2);
    }

    #[test]
    fn open_too_large() {
        let (h, _host, session) = harness("ti-large");
        let page = h.page(2, Some(ORIGIN));
        let big = write(&h.home().join("big.png"), &png_of(LIMIT + 1));
        assert_eq!(
            code_and_data(&page.error("terminal.openPath", open_path(&session, &big, "editor"))),
            (
                "too-large".into(),
                json!({"size": 5_242_881, "limit": 5_242_880})
            )
        );
        assert!(h.sup.terminal_images.is_empty());
        // The limit itself opens.
        let most = write(&h.home().join("most.png"), &png_of(LIMIT));
        open_image(&page, &session, &most);
        assert_eq!(h.sup.terminal_images.len(), 1);
    }

    #[test]
    fn open_heic() {
        let (h, _host, session) = harness("ti-heic");
        let page = h.page(2, Some(ORIGIN));
        let photo = write(&h.home().join("pics/photo.heic"), &heic());
        let scan = write(
            &h.home().join("pics/scan.tif"),
            &[0x49, 0x49, 0x2a, 0x00, 8, 0, 0, 0],
        );
        for (path, format) in [(&photo, "heic"), (&scan, "tiff")] {
            assert_eq!(
                code_and_data(
                    &page.error("terminal.openPath", open_path(&session, path, "editor"))
                ),
                ("unsupported-image".into(), json!({ "format": format }))
            );
        }
        assert!(h.sup.terminal_images.is_empty());
        // Named by its name only, a HEIC with a PNG inside is a PNG.
        let png_inside = write(&h.home().join("pics/wrong.heic"), &png(2, 2, 1));
        open_image(&page, &session, &png_inside);
    }

    #[test]
    fn open_svg_is_text() {
        let (h, _host, session) = harness("ti-svg");
        let page = h.page(2, Some(ORIGIN));
        let svg = write(&h.root.join("docs/logo.svg"), SVG.as_bytes());
        let answer = page.result("terminal.openPath", open_path(&session, &svg, "editor"));
        assert_eq!(answer["opened"], "editor", "{answer}");
        let token = answer["token"].as_str().unwrap();
        let claimed = page.result("openFile.claim", json!({ "token": token }));
        assert_eq!(
            (&claimed["kind"], &claimed["path"]),
            (&json!("project"), &json!("docs/logo.svg"))
        );
        // Outside the projects, a read-only open file, as any text.
        let outside = write(&h.home().join("pics/icon.svg"), SVG.as_bytes());
        let answer = page.result("terminal.openPath", open_path(&session, &outside, "editor"));
        assert_eq!(answer["opened"], "editor", "{answer}");
        assert!(h.sup.open_files.at(&outside).is_some());
        assert!(h.sup.terminal_images.is_empty());
    }

    #[test]
    fn image_reveal_and_system_as_any_file() {
        let (h, _host, session) = harness("ti-reveal");
        let page = h.page(2, Some(ORIGIN));
        let logo = write(&h.root.join("docs/logo.png"), &png(4, 3, 1));
        for (action, opened) in [("reveal", "reveal"), ("system", "system")] {
            assert_eq!(
                page.result("terminal.openPath", open_path(&session, &logo, action)),
                json!({ "opened": opened })
            );
        }
        assert_eq!(
            h.opener.calls(),
            vec![("reveal", text(&logo)), ("file", text(&logo))]
        );
        assert!(h.sup.terminal_images.is_empty());
    }

    #[test]
    fn read_image() {
        let (h, _host, session) = harness("ti-read");
        let bytes = png(4, 3, 1);
        let logo = write(&h.root.join("docs/logo.png"), &bytes);
        let page = h.page(2, Some(ORIGIN));
        let id = open_image(&page, &session, &logo);
        let answer = read(&page, &id);
        let mut keys: Vec<&String> = answer.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, ["data", "mtimeMs", "name", "place", "size", "type"]);
        assert_eq!(
            (
                &answer["name"],
                &answer["type"],
                &answer["size"],
                &answer["place"]
            ),
            (
                &json!("logo.png"),
                &json!("image/png"),
                &json!(bytes.len()),
                &json!({"project": PROJECT, "path": "docs/logo.png"})
            )
        );
        assert!(answer["mtimeMs"].as_f64().unwrap() > 0.0);
        assert_eq!(data(&answer), bytes);
        // The type is the bytes', whatever the name says.
        let photo = write(&h.root.join("docs/photo.png"), &jpeg());
        let photo_id = open_image(&page, &session, &photo);
        assert_eq!(read(&page, &photo_id)["type"], "image/jpeg");
    }

    #[test]
    fn read_rereads() {
        let (h, _host, session) = harness("ti-reread");
        let logo = write(&h.root.join("docs/logo.png"), &png(4, 3, 1));
        let page = h.page(2, Some(ORIGIN));
        let id = open_image(&page, &session, &logo);
        let before = read(&page, &id);
        let changed = png(8, 6, 2);
        std::fs::write(&logo, &changed).unwrap();
        let after = read(&page, &id);
        assert_eq!(data(&after), changed);
        assert_eq!(after["size"], json!(changed.len()));
        assert_ne!(after["size"], before["size"]);
    }

    #[test]
    fn read_gone_or_changed() {
        let (h, _host, session) = harness("ti-gone");
        let logo = write(&h.root.join("docs/logo.png"), &png(4, 3, 1));
        let page = h.page(2, Some(ORIGIN));
        let id = open_image(&page, &session, &logo);
        let not_found = || ("not-found".to_owned(), Value::Null);
        std::fs::remove_file(&logo).unwrap();
        assert_eq!(read_error(&page, &id), not_found());
        std::fs::write(&logo, b"now a text\n").unwrap();
        assert_eq!(
            read_error(&page, &id),
            ("unsupported-image".into(), json!({"format": "other"}))
        );
        std::fs::write(&logo, heic()).unwrap();
        assert_eq!(
            read_error(&page, &id),
            ("unsupported-image".into(), json!({"format": "heic"}))
        );
        std::fs::write(&logo, png_of(6 * 1024 * 1024)).unwrap();
        assert_eq!(
            read_error(&page, &id),
            (
                "too-large".into(),
                json!({"size": 6 * 1024 * 1024, "limit": LIMIT})
            )
        );
        std::fs::remove_file(&logo).unwrap();
        std::fs::create_dir(&logo).unwrap();
        assert_eq!(read_error(&page, &id), not_found());
        std::fs::remove_dir(&logo).unwrap();
        #[cfg(unix)]
        {
            let elsewhere = write(&h.home().join("pics/other.png"), &png(2, 2, 9));
            std::os::unix::fs::symlink(&elsewhere, &logo).unwrap();
            assert_eq!(read_error(&page, &id), not_found());
            std::fs::remove_file(&logo).unwrap();
        }
        // Back as it was: read again.
        std::fs::write(&logo, png(4, 3, 1)).unwrap();
        assert_eq!(read(&page, &id)["name"], "logo.png");
    }

    /// The rules of places are judged again at every read: outside the projects a file whose name became a secret's,
    /// or whose folder became a symlink, is no longer read.
    #[test]
    fn read_place_judged_again() {
        let (h, _host, session) = harness("ti-place");
        let shot = write(&h.home().join("pics/shot.png"), &png(4, 3, 1));
        let page = h.page(2, Some(ORIGIN));
        let id = open_image(&page, &session, &shot);
        assert_eq!(read(&page, &id)["name"], "shot.png");
        h.sup
            .config
            .lock()
            .unwrap()
            .secrets
            .names
            .push("shot.png".into());
        assert_eq!(read_error(&page, &id), ("not-found".into(), Value::Null));
        h.sup.config.lock().unwrap().secrets.names.clear();
        assert_eq!(read(&page, &id)["name"], "shot.png");
        #[cfg(unix)]
        {
            let pics = h.home().join("pics");
            let moved = h.home().join("pics-moved");
            std::fs::rename(&pics, &moved).unwrap();
            std::os::unix::fs::symlink(&moved, &pics).unwrap();
            assert_eq!(read_error(&page, &id), ("not-found".into(), Value::Null));
        }
    }

    #[test]
    fn read_other_origin() {
        let (h, _host, session) = harness("ti-origin");
        let logo = write(&h.root.join("docs/logo.png"), &png(4, 3, 1));
        let page = h.page(2, Some(ORIGIN));
        let id = open_image(&page, &session, &logo);
        let unknown = page.error("terminal.readImage", json!({"image": "i_aaaaaaaaaa"}));
        for stranger in [h.page(3, Some(OTHER)), h.page(4, None)] {
            let e = stranger.error("terminal.readImage", json!({ "image": id }));
            assert_eq!(
                (code_and_data(&e), &e.message),
                (code_and_data(&unknown), &unknown.message)
            );
        }
        assert_eq!(read(&page, &id)["name"], "logo.png");
    }

    #[test]
    fn read_unknown_id() {
        let (h, _host, session) = harness("ti-unknown");
        let page = h.page(2, Some(ORIGIN));
        assert_eq!(
            read_error(&page, "i_aaaaaaaaaa"),
            ("not-found".into(), Value::Null)
        );
        for bad in ["x", "i_Q4M2X7AA3B", "i_q4m2x7aa3", "f_q4m2x7aa3b"] {
            assert_eq!(
                read_error(&page, bad),
                ("invalid-params".into(), json!({"field": "image"})),
                "{bad}"
            );
        }
        assert_eq!(page.code("terminal.readImage", json!({})), "invalid-params");
        // The 65th image opened forgets the first.
        let mut ids = Vec::new();
        for n in 0..=MAX_OPEN_IMAGES {
            if n % 5 == 0 {
                h.clock.advance(10_000);
            }
            let path = write(&h.home().join(format!("pics/{n}.png")), &png(2, 2, 1));
            ids.push(open_image(&page, &session, &path));
        }
        assert_eq!(h.sup.terminal_images.len(), MAX_OPEN_IMAGES);
        assert_eq!(
            read_error(&page, &ids[0]),
            ("not-found".into(), Value::Null)
        );
        assert_eq!(read(&page, &ids[1])["name"], "1.png");
        assert_eq!(read(&page, &ids[MAX_OPEN_IMAGES])["name"], "64.png");
    }

    #[test]
    fn positions() {
        let (h, host, session) = harness("ti-positions");
        let logo = write(&h.root.join("docs/logo.png"), &png(4, 3, 1));
        let page = h.page(2, Some(ORIGIN));
        let id = open_image(&page, &session, &logo);
        for position in [TerminalPosition::Off, TerminalPosition::Watch] {
            set(&h, position);
            assert_eq!(
                read_error(&page, &id),
                (
                    "terminal-not-allowed".to_owned(),
                    json!({"position": position.as_str(), "needs": "allow"})
                ),
                "{position:?}"
            );
        }
        let lines = journaled(&h, "terminal.readImage");
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| l["outcome"] == "terminal-not-allowed"));
        // Back at `allow`, the image is still open (`off` ended the sessions, not the images).
        set(&h, TerminalPosition::Allow);
        assert_eq!(read(&page, &id)["name"], "logo.png");
        assert_eq!(host.spawned().len(), 1);
    }

    #[test]
    fn unknown_peer() {
        let (h, _host, _session) = harness("ti-peer");
        for sandboxed in [None, Some(true)] {
            let page = h.page_with_peer(3, sandboxed);
            let e = page.error("terminal.readImage", json!({"image": "i_aaaaaaaaaa"}));
            assert_eq!(e.code, ErrorCode::TerminalUnsafePeer);
            assert_eq!(e.data, None);
        }
    }

    #[test]
    fn rate_shared_with_other_openings() {
        let (h, _host, session) = harness("ti-rate");
        let page = h.page(2, Some(ORIGIN));
        let logo = write(&h.root.join("docs/logo.png"), &png(4, 3, 1));
        let other = write(&h.root.join("docs/other.png"), &png(2, 2, 2));
        assert_eq!(
            page.code("terminal.openPath", open_path(&session, &logo, "reveal")),
            "ok"
        );
        for _ in 0..4 {
            open_image(&page, &session, &logo);
        }
        assert_eq!(
            page.code("terminal.openPath", open_path(&session, &other, "editor")),
            "rate-limited"
        );
        assert_eq!(h.sup.terminal_images.len(), 1);
        // Reads are not openings.
        let id = open_image_after(&h, &page, &session, &logo);
        for _ in 0..10 {
            read(&page, &id);
        }
    }

    /// An `editor` click once the openings of the last ten seconds are past.
    fn open_image_after(h: &Harness, page: &Page, session: &str, path: &Path) -> String {
        h.clock.advance(10_000);
        open_image(page, session, path)
    }

    #[test]
    fn big_answer_is_chunked() {
        let (h, _host, session) = harness("ti-chunks");
        let bytes = png_of(LIMIT);
        let big = write(&h.home().join("big.png"), &bytes);
        let page = h.page(2, Some(ORIGIN));
        let id = open_image(&page, &session, &big);
        let (sent, last) = call_raw(&page, "terminal.readImage", json!({ "image": id }));
        assert!(sent.len() > 1, "{} frames", sent.len());
        for frame in &sent {
            assert!(
                frame.len() <= 900 * 1024,
                "a frame of {} bytes",
                frame.len()
            );
        }
        let ServerFrame::Result { id: 777, result } = last else {
            panic!("{last:?}")
        };
        assert_eq!(result["size"], json!(LIMIT));
        assert_eq!(data(&result), bytes);
    }

    #[test]
    fn journal() {
        let (h, _host, session) = harness("ti-journal");
        let logo = write(&h.root.join("docs/secret-name.png"), &png(4, 3, 1));
        let page = h.page(2, Some(ORIGIN));
        let id = open_image(&page, &session, &logo);
        for _ in 0..10 {
            read(&page, &id);
        }
        assert_eq!(
            read_error(&page, "i_aaaaaaaaaa"),
            ("not-found".into(), Value::Null)
        );
        let opened = journaled(&h, "terminal.openPath");
        assert_eq!(opened.len(), 1);
        assert_eq!(
            opened[0]["detail"],
            json!({"session": session, "action": "editor", "kind": "image", "inProject": true})
        );
        assert_eq!(opened[0]["project"], PROJECT);
        let reads = journaled(&h, "terminal.readImage");
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0]["outcome"], "not-found");
        let journal = h.journal().join("\n");
        for word in ["secret-name", "docs/", &text(&h.home()), &id] {
            assert!(!journal.contains(word), "{word}");
        }
    }
}

/// Paths with spaces in a terminal's output (`terminal.findPath`): the companion walks the folders of a temporary
/// home from each start the page sent and answers the longest path there as offsets into the text — never a name
/// it read, never an absolute path, and no journal line but for `too-slow`, which has counts only.
mod terminal_find_path {
    use super::*;
    use common::png;
    use devtab_companion_api::admin::TerminalPosition;
    use devtabd::terminal::switch::SetBy;
    use std::path::PathBuf;

    const SHOT: &str = "Desktop/screens/Screenshot 2023-03-03 at 19.29.00.png";

    fn harness(label: &str) -> (Harness, String) {
        with(label, |_| {})
    }

    fn with(label: &str, change: impl FnOnce(&mut devtabd::config::Config)) -> (Harness, String) {
        let h = Harness::with_config(label, change);
        let _host = h.fake_terminals();
        h.sup
            .set_terminal_position(TerminalPosition::Allow, SetBy::Terminal, true)
            .unwrap();
        let session = h.result(
            "terminal.open",
            json!({"columns": 80, "rows": 24, "start": {"kind": "home"}}),
        )["session"]
            .as_str()
            .unwrap()
            .to_owned();
        (h, session)
    }

    fn write(path: &Path, bytes: &[u8]) -> PathBuf {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
        path.to_path_buf()
    }

    /// The tree of the cases in the temporary home.
    fn tree(h: &Harness) {
        let home = h.home();
        write(&home.join(SHOT), &png(2, 2, 3));
        write(
            &home.join("Desktop/screens/Screenshot 2023-03-10 at 7.05.12\u{202f}PM.png"),
            &png(2, 2, 3),
        );
        write(&home.join("decoy/report"), b"decoy\n");
        write(&home.join("decoy/report final.pdf"), b"%PDF\n");
        write(&home.join("notes/My Notes/todo list.md"), b"# todo\n");
        write(&home.join("notes/zz-secret-entry-name"), b"never told\n");
    }

    /// Characters, as the method counts them.
    fn at(text: &str, piece: &str) -> u32 {
        let byte = text.find(piece).unwrap();
        u32::try_from(text[..byte].chars().count()).unwrap()
    }

    fn len(text: &str) -> u32 {
        u32::try_from(text.chars().count()).unwrap()
    }

    fn ask(session: &str, text: &str, hover_on: &str, starts: Value) -> Value {
        json!({"session": session, "text": text, "hover": at(text, hover_on) + 1,
               "starts": starts, "views": ["plain"]})
    }

    fn rooted(session: &str, text: &str, hover_on: &str) -> Value {
        // The root: `/` or `~/`, and on Windows `X:\` or `X:/` too (the temporary home is `C:\…` there; its first
        // `/` is the one joined after it, and a start there is no root).
        let start = text
            .char_indices()
            .find(|(i, c)| {
                let rest = &text[*i..];
                *c == '/'
                    || rest.starts_with("~/")
                    || (cfg!(windows)
                        && c.is_ascii_alphabetic()
                        && (rest[1..].starts_with(":\\") || rest[1..].starts_with(":/")))
            })
            .map(|(i, _)| text[..i].chars().count())
            .unwrap();
        ask(
            session,
            text,
            hover_on,
            json!([{"at": start, "kind": "root"}]),
        )
    }

    fn find(h: &Harness, params: Value) -> Value {
        h.result("terminal.findPath", params)
    }

    fn found(start: u32, end: u32, kind: &str, image: bool) -> Value {
        let mut v = json!({"found": true, "start": start, "end": end, "kind": kind, "line": null,
                           "column": null, "place": null, "base": null, "view": "plain"});
        if image {
            v["image"] = json!(true);
        }
        v
    }

    #[test]
    fn finds_the_longest_path_there() {
        let (h, session) = harness("fp-found");
        tree(&h);
        let home = h.home().to_string_lossy().into_owned();
        // The whole path, an image.
        let text = format!("{home}/{SHOT}");
        let answer = find(&h, rooted(&session, &text, "19.29"));
        assert_eq!(answer, found(0, len(&text), "file", true));
        // In a sentence: the comma is not the path's.
        let text = format!("I saved it to ~/{SHOT}, then resized it.");
        let answer = find(&h, rooted(&session, &text, "2023"));
        assert_eq!(answer, found(14, at(&text, ", then"), "file", true));
        // `report final.pdf` over `report`, the pointer on `report`.
        let text = format!("See {home}/decoy/report final.pdf for details.");
        let answer = find(&h, rooted(&session, &text, "report"));
        assert_eq!(answer, found(4, at(&text, " for"), "file", false));
        // U+202F on disk, a plain space in the text.
        let text =
            format!("Found {home}/Desktop/screens/Screenshot 2023-03-10 at 7.05.12 PM.png too.");
        let answer = find(&h, rooted(&session, &text, "7.05"));
        assert_eq!(answer, found(6, at(&text, " too"), "file", true));
        // Shell escapes: found in the unescaped view, the backslashes inside the piece.
        let text = format!("~/{}", SHOT.replace(' ', "\\ "));
        let mut params = rooted(&session, &text, "19.29");
        params["views"] = json!(["plain", "unescaped"]);
        let mut expect = found(0, len(&text), "file", true);
        expect["view"] = json!("unescaped");
        assert_eq!(find(&h, params), expect);
        // A file address.
        let text = if cfg!(windows) {
            format!(
                "file:///{}/{}",
                home.replace('\\', "/"),
                SHOT.replace(' ', "%20")
            )
        } else {
            format!("file://{home}/{}", SHOT.replace(' ', "%20"))
        };
        let mut params = rooted(&session, &text, "19.29");
        params["views"] = json!(["plain", "percent"]);
        params["starts"] = json!([{"at": 0, "kind": "root"}]);
        let mut expect = found(0, len(&text), "file", true);
        expect["view"] = json!("percent");
        assert_eq!(find(&h, params), expect);
        // A bare name in a base, by its place in the list; a base that is not there is left out.
        let text = "  ⎿  Screenshot 2023-03-03 at 19.29.00.png";
        let mut params = ask(&session, text, "19.29", json!([{"at": 5, "kind": "line"}]));
        params["bases"] = json!(["~/nowhere at all", "~/Desktop/screens"]);
        let mut expect = found(5, len(text), "file", true);
        expect["base"] = json!(1);
        assert_eq!(find(&h, params), expect);
        // The line and column after the path.
        let text = format!("error: {home}/notes/My Notes/todo list.md:12:3: bad heading");
        let answer = find(&h, rooted(&session, &text, "list"));
        let mut expect = found(7, at(&text, ":12"), "file", false);
        expect["line"] = json!(12);
        expect["column"] = json!(3);
        assert_eq!(answer, expect);
        // A folder.
        let text = "in ~/notes/My Notes and more";
        let answer = find(&h, rooted(&session, text, "Notes"));
        assert_eq!(answer, found(3, at(text, " and"), "folder", false));
    }

    #[test]
    fn missing_no_directory_and_refusals() {
        let (h, session) = harness("fp-missing");
        tree(&h);
        let text = "5. ~/Desktop/screens/Screenshot 2024-01-01 at 10.00.00.png";
        assert_eq!(
            find(&h, rooted(&session, text, "10.00")),
            json!({"found": false, "reason": "missing"})
        );
        // A bare name and no folder of the session (the stand-in's program has none), no base.
        let text = "Screenshot 2023-03-03 at 19.29.00.png";
        assert_eq!(
            find(
                &h,
                ask(&session, text, "19.29", json!([{"at": 0, "kind": "line"}]))
            ),
            json!({"found": false, "reason": "no-directory"})
        );
        let refused = |params: Value| {
            let e = h.error("terminal.findPath", params);
            (e.code.as_str().to_owned(), e.data.unwrap_or_default())
        };
        let field = |f: &str| ("invalid-params".to_owned(), json!({ "field": f }));
        let good = rooted(&session, "~/a b.txt", "b.txt");
        let with = |key: &str, value: Value| {
            let mut p = good.clone();
            p[key] = value;
            p
        };
        let long = "a".repeat(1025);
        for bad in [json!(""), json!(long), json!("a\u{7}b")] {
            assert_eq!(refused(with("text", bad)), field("text"));
        }
        for bad in [json!(9), json!(100), json!(3)] {
            // Past the end, and on the space.
            assert_eq!(refused(with("hover", bad.clone())), field("hover"), "{bad}");
        }
        let nine: Vec<Value> = (0..9)
            .map(|i| json!({"at": 0, "kind": if i == 0 { "root" } else { "word" }}))
            .collect();
        for bad in [
            json!([]),
            json!([{"at": 7, "kind": "root"}]),
            json!([{"at": 0, "kind": "root"}, {"at": 0, "kind": "root"}]),
            json!(nine),
        ] {
            assert_eq!(
                refused(with("starts", bad.clone())),
                field("starts"),
                "{bad}"
            );
        }
        for bad in [
            json!(["a", "b", "c", "d", "e"]),
            json!(["a\nb"]),
            json!([""]),
        ] {
            assert_eq!(refused(with("bases", bad.clone())), field("bases"), "{bad}");
        }
        for bad in [json!([]), json!(["plain", "plain"])] {
            assert_eq!(refused(with("views", bad.clone())), field("views"), "{bad}");
        }
        assert_eq!(refused(with("views", json!(["raw"]))).0, "invalid-params");
        assert_eq!(
            refused(with("starts", json!([{"at": 0, "kind": "guess"}]))).0,
            "invalid-params"
        );
        // No such session.
        assert_eq!(
            refused(with("session", json!("t_zzzzzzzzzz"))),
            (
                "session-gone".to_owned(),
                json!({"session": "t_zzzzzzzzzz"})
            )
        );
    }

    #[test]
    fn one_unit_of_each_budget() {
        let (h, session) = with("fp-rate", |c| {
            c.limits.terminal_resolves_per_second = 20;
        });
        tree(&h);
        let params = rooted(&session, &format!("~/{SHOT}"), "19.29");
        // The resolves' budget is shared with `terminal.resolvePath`: 10 of each, then the 21st call is refused.
        for _ in 0..10 {
            assert_eq!(h.code("terminal.findPath", params.clone()), "ok");
            assert_eq!(
                h.code(
                    "terminal.resolvePath",
                    json!({"session": session, "text": "~/notes"})
                ),
                "ok"
            );
        }
        let e = h.error("terminal.findPath", params.clone());
        assert_eq!(e.code, ErrorCode::RateLimited);
        assert_eq!(h.code("terminal.state", json!({})), "ok");
        h.clock.advance(1000);
        assert_eq!(h.code("terminal.findPath", params), "ok");
    }

    #[test]
    fn answers_and_journal_tell_no_name_and_no_path() {
        let (h, session) = harness("fp-journal");
        tree(&h);
        let home = h.home().to_string_lossy().into_owned();
        let texts = [
            format!("{home}/notes/My Notes/todo list.md"),
            format!("{home}/notes/zz-secret-entry-name"),
            format!("{home}/notes/zz-secret nothing"),
        ];
        for text in &texts {
            let answer = find(&h, rooted(&session, text, "o"));
            let said = answer.to_string();
            assert!(
                !said.contains(&home) && !said.contains("secret") && !said.contains("todo"),
                "{said}"
            );
        }
        assert!(
            h.journal()
                .iter()
                .all(|l| !l.contains("\"terminal.findPath\"")),
            "an answer leaves no line"
        );
        // The session's thread is busy: the next question is `too-slow` at once, and its line has counts only.
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let pending = h
            .sup
            .path_workers
            .submit(&session, move || {
                let _ = gate.recv();
            })
            .unwrap();
        let text = format!("{home}/{SHOT}");
        assert_eq!(
            find(&h, rooted(&session, &text, "19.29")),
            json!({"found": false, "reason": "too-slow"})
        );
        release.send(()).unwrap();
        assert_eq!(pending.wait(&*h.clock, 30), Ok(()));
        let lines: Vec<Value> = h
            .journal()
            .iter()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|l| l["method"] == "terminal.findPath")
            .collect();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["outcome"], "ok");
        let detail = &lines[0]["detail"];
        assert_eq!(
            (
                &detail["reason"],
                &detail["why"],
                &detail["starts"],
                &detail["bases"]
            ),
            (&json!("too-slow"), &json!("busy"), &json!(1), &json!(0))
        );
        // No piece of a text or a path longer than three characters. The home folder is where the checkout is
        // (a worktree named `…-autostart` holds "star", as in "starts"): it is checked whole, its pieces only below.
        let line = lines[0].to_string();
        assert!(!line.contains(&home), "{home} in {line}");
        for text in texts.iter().chain([&text]) {
            let text = text.strip_prefix(&home).unwrap_or(text);
            let chars: Vec<char> = text.chars().collect();
            for w in chars.windows(4) {
                let piece: String = w.iter().collect();
                if piece.chars().all(|c| c.is_ascii_alphanumeric())
                    && !["true", "fals", "alse", "busy", "slow", "outc"].contains(&piece.as_str())
                {
                    assert!(!line.contains(&piece), "{piece} in {line}");
                }
            }
        }
        // Once free, the thread answers again.
        assert_eq!(find(&h, rooted(&session, &text, "19.29"))["found"], true);
    }

    fn open(session: &str, text: &str, action: &str, base: Option<&str>) -> Value {
        let mut v = json!({"session": session, "text": text, "action": action});
        if let Some(b) = base {
            v["base"] = json!(b);
        }
        v
    }

    const ORIGIN: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";

    /// A folder of the home that stands in for `/net` once `shut`, where looking a name up would mount the computer it
    /// spells (D88). What the cases name is there, so finding it shows that it was looked up.
    struct Automount {
        h: Harness,
        session: String,
    }

    impl Automount {
        fn new(label: &str) -> Automount {
            let (h, session) = harness(label);
            for name in ["x.png", "a b.png"] {
                write(&h.home().join("auto/host").join(name), &png(2, 2, 3));
            }
            write(&h.home().join("my dir/f.txt"), b"x\n");
            #[cfg(unix)]
            std::os::unix::fs::symlink("auto/host", h.home().join("link")).unwrap();
            Automount { h, session }
        }

        fn shut(&self, shut: bool) {
            let auto = self.h.home().join("auto").canonical().unwrap();
            self.h
                .sup
                .set_automount_roots(if shut { vec![auto] } else { Vec::new() });
        }

        /// The ways to the files from the home: plain, through `..`, through a link.
        fn texts() -> Vec<&'static str> {
            let mut texts = vec![
                "~/auto/host/x.png",
                "~/auto/host/a b.png",
                "~/auto/host/../../auto/host/x.png",
                "~/my dir/../auto/host/x.png",
                "~/my dir/../auto/host/a b.png",
            ];
            if cfg!(unix) {
                texts.extend(["~/link/x.png", "~/link/a b.png"]);
            }
            texts
        }

        /// A folder and a text in it.
        const BASES: [(&str, &str); 3] = [
            ("~/auto/..", "my dir/../auto/host/a b.png"),
            ("~/auto", "host/x.png"),
            ("~/auto/host", "a b.png"),
        ];
    }

    #[test]
    fn find_path_and_bases_never_look_up_another_computer() {
        let a = Automount::new("fp-net-find");
        for shut in [false, true, false] {
            a.shut(shut);
            for text in Automount::texts() {
                let answer = find(&a.h, rooted(&a.session, text, "png"));
                assert_eq!(answer["found"], !shut, "{text}: {answer}");
            }
            for (base, text) in Automount::BASES {
                let mut params = ask(&a.session, text, "png", json!([{"at": 0, "kind": "line"}]));
                params["bases"] = json!([base]);
                let answer = find(&a.h, params);
                assert_eq!(answer["found"], !shut, "{base} {text}: {answer}");
            }
        }
    }

    #[test]
    fn resolve_path_never_looks_up_another_computer() {
        let a = Automount::new("fp-net-resolve");
        for shut in [false, true, false] {
            a.shut(shut);
            for text in Automount::texts() {
                let answer = a.h.result(
                    "terminal.resolvePath",
                    json!({"session": a.session, "text": text}),
                );
                assert_eq!(answer["found"], !shut, "{text}: {answer}");
                if shut {
                    assert_eq!(answer, json!({"found": false, "reason": "missing"}));
                }
            }
        }
    }

    #[test]
    fn open_path_and_its_base_never_look_up_another_computer() {
        let a = Automount::new("fp-net-open");
        for shut in [false, true] {
            a.shut(shut);
            let want = if shut { "not-found" } else { "ok" };
            for text in Automount::texts() {
                a.h.clock.advance(10_000);
                let params = open(&a.session, text, "reveal", None);
                assert_eq!(a.h.code("terminal.openPath", params), want, "{text}");
            }
            for (base, text) in Automount::BASES {
                a.h.clock.advance(10_000);
                let params = open(&a.session, text, "reveal", Some(base));
                assert_eq!(a.h.code("terminal.openPath", params), want, "{base} {text}");
            }
        }
        assert!(
            a.h.journal().iter().all(|l| !l.contains("host")),
            "the journal never names the computer"
        );
    }

    #[test]
    fn read_image_never_looks_up_another_computer() {
        let a = Automount::new("fp-net-image");
        a.shut(false);
        let page = a.h.page(2, Some(ORIGIN));
        for text in Automount::texts() {
            a.h.clock.advance(10_000);
            let answer = page.result("terminal.openPath", open(&a.session, text, "editor", None));
            let read = json!({"image": answer["image"]});
            assert_eq!(
                page.code("terminal.readImage", read.clone()),
                "ok",
                "{text}"
            );
            a.shut(true);
            assert_eq!(page.code("terminal.readImage", read), "not-found", "{text}");
            a.shut(false);
        }
        // A share put in the list by hand.
        let share = PathBuf::from(r"\\.\C:\..\UNC\localhost\C$\Windows\x.png");
        let id =
            a.h.sup
                .terminal_images
                .keep(
                    share.clone(),
                    share,
                    ORIGIN,
                    0,
                    devtabd::config::new_image_id,
                )
                .unwrap();
        assert_eq!(
            page.code("terminal.readImage", json!({ "image": id })),
            "not-found"
        );
    }

    /// Windows: a drive's extended form is found as the drive; whatever climbs out of it to a share is not (on this
    /// very computer, `localhost`, whose `C$` an administrator could read).
    #[cfg(windows)]
    #[test]
    fn extended_drive_paths_are_drives_and_never_shares() {
        let (h, session) = harness("fp-extended");
        tree(&h);
        let shot = h.home().join(SHOT).canonical().unwrap();
        let shot = shot.to_string_lossy().into_owned();
        let (drive, rest) = (&shot[..1], &shot[3..]);
        for (path, there) in [
            (format!(r"\\?\{shot}"), true),
            (format!(r"\\.\{shot}"), true),
            (format!("//./{}", shot.replace('\\', "/")), true),
            (format!(r"\\localhost\{drive}$\{rest}"), false),
            (format!(r"\\?\UNC\localhost\{drive}$\{rest}"), false),
            (
                format!(r"\\.\{drive}:\..\UNC\localhost\{drive}$\{rest}"),
                false,
            ),
            (
                format!("//?/{drive}:/../UNC/localhost/{drive}$/{rest}"),
                false,
            ),
            (
                format!("//./{drive}:/../UNC/localhost/{drive}$/{rest}"),
                false,
            ),
            (format!(r"\??\UNC\localhost\{drive}$\{rest}"), false),
        ] {
            let starts = json!([{"at": 0, "kind": "root"}]);
            let answer = find(&h, ask(&session, &path, "19.29", starts));
            assert_eq!(answer["found"], there, "findPath {path}: {answer}");
            let mut params = ask(
                &session,
                "x/../Screenshot 2023-03-03 at 19.29.00.png",
                "19.29",
                json!([{"at": 0, "kind": "line"}]),
            );
            let folder = &path[..path.len() - "Screenshot 2023-03-03 at 19.29.00.png".len()];
            params["bases"] = json!([folder]);
            let answer = find(&h, params);
            assert_eq!(answer["found"], there, "findPath in {folder}: {answer}");
            let answer = h.result(
                "terminal.resolvePath",
                json!({"session": session, "text": path}),
            );
            assert_eq!(answer["found"], there, "resolvePath {path}: {answer}");
            let want = if there { "ok" } else { "not-found" };
            h.clock.advance(10_000);
            let params = open(&session, &path, "reveal", None);
            assert_eq!(h.code("terminal.openPath", params), want, "{path}");
            let params = open(
                &session,
                "Screenshot 2023-03-03 at 19.29.00.png",
                "reveal",
                Some(folder),
            );
            assert_eq!(h.code("terminal.openPath", params), want, "in {folder}");
        }
    }

    /// A thread of the disk kept busy until the sender is used or dropped.
    fn hang(
        workers: &devtabd::terminal::path_worker::PathWorkers,
        key: &str,
    ) -> std::sync::mpsc::Sender<()> {
        let (release, gate) = std::sync::mpsc::channel::<()>();
        workers
            .submit(key, move || {
                let _ = gate.recv();
            })
            .unwrap();
        release
    }

    /// A call that is answered later.
    fn ask_later(page: &common::Page, id: u64, method: &str, params: &Value) {
        page.send(json!({"type": "call", "id": id, "method": method, "params": params}));
    }

    /// What the page is told next: the call's id and the result, or the error's code.
    fn told(page: &common::Page) -> (u64, Result<Value, String>) {
        match page.recv() {
            ServerFrame::Result { id, result } => (id, Ok(result)),
            ServerFrame::Error { id, error } => (id.unwrap(), Err(error.code.as_str().to_owned())),
            other => panic!("{other:?}"),
        }
    }

    /// A hover on a disk that hangs: not `missing`, which the page would keep, but an error, at once. A click has a
    /// thread of its own and does not mind.
    #[test]
    fn a_hover_on_a_disk_that_hangs_cannot_tell() {
        let (h, session) = harness("fp-hang-hover");
        tree(&h);
        let resolve = json!({"session": session, "text": "~/decoy/report"});
        assert_eq!(
            h.result("terminal.resolvePath", resolve.clone())["found"],
            true
        );
        let release = hang(&h.sup.path_workers, &session);
        let e = h.error("terminal.resolvePath", resolve.clone());
        assert_eq!(
            (e.code.as_str(), e.data.unwrap_or_default()),
            ("rate-limited", json!({"retryAfterMs": 1000}))
        );
        assert_eq!(h.code("terminal.state", json!({})), "ok");
        let click = open(&session, "~/decoy/report", "reveal", None);
        assert_eq!(h.code("terminal.openPath", click), "ok");
        drop(release);
    }

    /// A click waits for a slow disk: the page's other calls and its hovers are answered meanwhile, on the same
    /// connection, and the click once the disk answers.
    #[test]
    fn a_click_on_a_slow_disk_holds_up_nothing() {
        let (h, session) = harness("fp-hang-click");
        tree(&h);
        let page = h.page(2, Some(ORIGIN));
        let release = hang(&h.sup.click_workers, &session);
        let click = open(&session, "~/decoy/report", "reveal", None);
        ask_later(&page, 700, "terminal.openPath", &click);
        ask_later(&page, 701, "terminal.state", &json!({}));
        assert_eq!(told(&page).0, 701);
        let hover = rooted(&session, "~/decoy/report final.pdf", "report");
        ask_later(&page, 702, "terminal.findPath", &hover);
        let (id, answer) = told(&page);
        assert_eq!((id, &answer.unwrap()["found"]), (702, &json!(true)));
        let resolve = json!({"session": session, "text": "~/decoy/report"});
        ask_later(&page, 703, "terminal.resolvePath", &resolve);
        let (id, answer) = told(&page);
        assert_eq!((id, &answer.unwrap()["found"]), (703, &json!(true)));
        assert!(h.opener.calls().is_empty());
        drop(release);
        assert_eq!(told(&page), (700, Ok(json!({"opened": "reveal"}))));
    }

    /// A thread the disk holds past its time is left behind: the session's other files are found and open at once.
    #[test]
    fn a_stuck_disk_does_not_hold_the_session_s_other_files() {
        let (h, session) = harness("fp-left");
        tree(&h);
        let mut held = Vec::new();
        for workers in [&h.sup.path_workers, &h.sup.click_workers] {
            let (release, gate) = std::sync::mpsc::channel::<()>();
            let pending = workers.submit(&session, move || gate.recv().is_ok());
            pending.unwrap().give_up();
            held.push(release);
        }
        let resolve = json!({"session": session, "text": "~/decoy/report"});
        assert_eq!(h.result("terminal.resolvePath", resolve)["found"], true);
        let hover = rooted(&session, "~/decoy/report final.pdf", "report");
        assert_eq!(find(&h, hover)["found"], true);
        let click = open(&session, "~/decoy/report", "reveal", None);
        assert_eq!(h.code("terminal.openPath", click), "ok");
        assert_eq!(h.opener.calls().len(), 1);
    }

    /// A click whose turn does not come in its time is told so (not that the file is not there), and opens nothing,
    /// then or later.
    #[test]
    fn a_click_on_a_disk_that_hangs_ends_and_opens_nothing() {
        let (h, session) = harness("fp-hang-end");
        tree(&h);
        let page = h.page(2, Some(ORIGIN));
        let release = hang(&h.sup.click_workers, &session);
        let click = open(&session, "~/decoy/report", "reveal", None);
        ask_later(&page, 700, "terminal.openPath", &click);
        let frame = loop {
            if let Some(frame) = page.waiting() {
                break frame;
            }
            h.clock.advance(100);
            std::thread::yield_now();
        };
        assert!(
            matches!(&frame, ServerFrame::Error { id: Some(700), error } if error.code == ErrorCode::RateLimited),
            "{frame:?}"
        );
        drop(release);
        // The thread is free again: this click comes after whatever it still had to do.
        assert_eq!(page.code("terminal.openPath", click), "ok");
        assert_eq!(h.opener.calls().len(), 1);
    }

    /// A click whose file the disk does not tell about in its time: not `not-found`, for it may be there, and it does not
    /// open later either.
    #[test]
    fn a_click_the_disk_does_not_answer_in_time_is_no_missing_file() {
        let (h, session) = harness("fp-late");
        tree(&h);
        let page = h.page(2, Some(ORIGIN));
        // The last thing the click's thread needs stands still, as a disk would.
        let stands = h.sup.config.lock().unwrap();
        let click = open(&session, "~/decoy/report", "reveal", None);
        ask_later(&page, 700, "terminal.openPath", &click);
        let frame = loop {
            if let Some(frame) = page.waiting() {
                break frame;
            }
            h.clock.advance(100);
            std::thread::yield_now();
        };
        let ServerFrame::Error { id, error } = frame else {
            panic!("{frame:?}")
        };
        assert_eq!(
            (id, error.code.as_str(), error.message.as_str()),
            (
                Some(700),
                "rate-limited",
                "the disk did not answer in time; try again"
            )
        );
        assert_eq!(
            error.data.unwrap_or_default(),
            json!({"retryAfterMs": 1000})
        );
        drop(stands);
        // The same click again: it alone opens the folder.
        h.clock.advance(10_000);
        assert_eq!(page.code("terminal.openPath", click), "ok");
        assert_eq!(h.opener.calls().len(), 1);
    }

    #[test]
    fn an_image_on_a_slow_disk_holds_up_nothing() {
        let (h, session) = harness("fp-hang-image");
        tree(&h);
        let page = h.page(2, Some(ORIGIN));
        let opened = page.result(
            "terminal.openPath",
            open(&session, &format!("~/{SHOT}"), "editor", None),
        );
        let id = opened["image"].as_str().unwrap();
        let release = hang(&h.sup.image_workers, id);
        ask_later(&page, 700, "terminal.readImage", &json!({ "image": id }));
        ask_later(&page, 701, "terminal.state", &json!({}));
        assert_eq!(told(&page).0, 701);
        drop(release);
        let (id, answer) = told(&page);
        assert_eq!((id, &answer.unwrap()["type"]), (700, &json!("image/png")));
    }

    /// `terminal.openPath` with a base, and a name with U+202F opened from a plain space: resolved again from the
    /// text, never from an answer of the probe.
    #[test]
    fn open_from_a_base_and_across_kinds_of_space() {
        let (h, session) = harness("fp-open");
        tree(&h);
        let home = h.home();
        let shot = "Screenshot 2023-03-03 at 19.29.00.png";
        // A relative text from the base, not the session's folder (it has none).
        assert_eq!(
            h.code("terminal.openPath", open(&session, shot, "reveal", None)),
            "not-found"
        );
        let answer = h.result(
            "terminal.openPath",
            open(&session, shot, "reveal", Some("~/Desktop/screens")),
        );
        assert_eq!(answer, json!({"opened": "reveal"}));
        let shown = h.opener.calls().last().unwrap().1.clone();
        assert!(shown.ends_with(shot), "{shown}");
        // A base does not change an absolute or `~/` text.
        assert_eq!(
            h.code(
                "terminal.openPath",
                open(&session, "~/decoy/report", "reveal", Some("~/nowhere"))
            ),
            "ok"
        );
        // U+202F on disk, a plain space in the text: found by the walk, opened as the image it is.
        let page = h.page(
            2,
            Some("chrome-extension://abcdefghijklmnopabcdefghijklmnop/"),
        );
        let answer = page.result(
            "terminal.openPath",
            open(
                &session,
                "~/Desktop/screens/Screenshot 2023-03-10 at 7.05.12 PM.png",
                "editor",
                None,
            ),
        );
        assert_eq!(answer["opened"], "image", "{answer}");
        let read = page.result("terminal.readImage", json!({"image": answer["image"]}));
        assert_eq!(read["type"], "image/png", "{read}");
        // From a base too.
        let answer = page.result(
            "terminal.openPath",
            open(
                &session,
                "Screenshot 2023-03-10 at 7.05.12 PM.png",
                "reveal",
                Some("~/Desktop/screens"),
            ),
        );
        assert_eq!(answer, json!({"opened": "reveal"}));
        // Only the whole text: a longer text whose first name is there is not.
        assert_eq!(
            h.code(
                "terminal.openPath",
                open(&session, "~/decoy/report extra", "reveal", None)
            ),
            "not-found"
        );
        // A secret place through a base answers as a missing file.
        write(&home.join(".ssh/id key"), b"secret\n");
        assert_eq!(
            page.code(
                "terminal.openPath",
                open(&session, "id key", "editor", Some("~/.ssh"))
            ),
            "not-found"
        );
        // A base out of the rules names its field.
        let e = h.error(
            "terminal.openPath",
            open(&session, shot, "reveal", Some("a\nb")),
        );
        assert_eq!(
            (e.code.as_str(), e.data.unwrap_or_default()),
            ("invalid-params", json!({"field": "base"}))
        );
    }

    /// A file in an added project: its place, as `terminal.resolvePath` tells it.
    #[test]
    fn place_in_a_project() {
        let (h, session) = harness("fp-place");
        let root = h.root.to_string_lossy().into_owned();
        write(&h.root.join("docs/a b.md"), b"# a\n");
        let text = format!("{root}/docs/a b.md");
        let answer = find(&h, rooted(&session, &text, "b.md"));
        assert_eq!(
            answer["place"],
            json!({"project": PROJECT, "path": "docs/a b.md"})
        );
    }
}

/// The page's methods of the companion's update (`update.status`, `update.check`, `update.restart`), on the manual
/// clock and a scripted update system (`common::update_stand`): what a page may know, each refusal, and that no
/// method of the page changes the mode, the channel or the source.
mod update {
    use super::*;
    use common::update_stand::harness;
    use devtab_update::Version;
    use devtab_update::state::UpdateState;
    use std::sync::atomic::Ordering;

    /// The first tick of the update's clock, five minutes on: the version served is found, downloaded and prepared.
    fn ready(h: &Harness) {
        h.sup.update_tick();
        h.clock.advance(5 * 60_000);
        h.sup.update_tick();
    }

    /// One call's frames up to its answer: the events before it, then the answer.
    fn call_with_events(
        h: &Harness,
        method: &str,
        params: Value,
    ) -> (Vec<ServerFrame>, ServerFrame) {
        h.send(json!({"type": "call", "id": 900, "method": method, "params": params}));
        let mut events = Vec::new();
        loop {
            match h.recv() {
                event @ ServerFrame::Event { .. } => events.push(event),
                ServerFrame::Stream { .. } => {}
                other => return (events, other),
            }
        }
    }

    /// Words, versions and times only: no path, no address, no host the build was given, no file name.
    #[test]
    fn the_status_says_what_a_page_may_know_and_nothing_more() {
        let (h, _stand) = harness("update-page-status", &["0.2.0"], None);
        h.sup.update_activity();
        ready(&h);
        let status = h.result("update.status", json!({}));
        assert_eq!(status["running"], "0.1.1");
        assert_eq!(
            (
                &status["mode"],
                &status["modeFrom"],
                &status["source"],
                &status["sourceFrom"]
            ),
            (
                &json!("auto"),
                &json!("default"),
                &json!("auto"),
                &json!("default")
            )
        );
        assert_eq!(
            (
                &status["state"],
                &status["version"],
                &status["versionSource"]
            ),
            (&json!("ready"), &json!("0.2.0"), &json!("service"))
        );
        assert_eq!(status["waitsFor"]["pageActive"], true);
        assert_eq!(status["restartable"], true);
        let text = status.to_string();
        for private in ["/", "\\\\", ".example", "devtab-0.2.0", "http", "owner"] {
            assert!(!text.contains(private), "{private} in {text}");
        }
        assert_eq!(
            h.code("update.status", json!({"verbose": true})),
            "invalid-params"
        );
    }

    /// A check now, then `rate-limited` until `limits.minUpdateCheckIntervalMs` has passed (the pages together).
    #[test]
    fn a_pages_check_is_limited() {
        let (h, stand) = harness("update-page-check", &["0.2.0"], Some("off"));
        let checked = h.result("update.check", json!({}));
        assert_eq!(
            (&checked["verdict"], &checked["version"]),
            (&json!("newer"), &json!("0.2.0"))
        );
        let asked = stand.requests();
        let error = h.error("update.check", json!({}));
        assert_eq!(error.code, ErrorCode::RateLimited);
        assert_eq!(error.data.as_ref().unwrap()["retryAfterMs"], 300_000);
        assert_eq!(stand.requests(), asked, "nothing asked");
        h.clock.advance(300_000);
        assert_eq!(h.code("update.check", json!({})), "ok");
        // The mode `off`: nothing followed the checks.
        assert!(!h.sup.layout.updates().join("0.2.0").exists());
    }

    /// Nothing ready; busy without `endBusySessions`; an installation that never installs itself; a version a page
    /// already asked for — each refused with its reason, nothing handed over.
    #[test]
    fn a_restart_is_refused_with_its_reason() {
        let reason = |h: &Harness, params: Value| {
            let e = h.error("update.restart", params);
            assert_eq!(e.code, ErrorCode::UpdateUnavailable, "{e:?}");
            e.data.unwrap()
        };
        let (h, stand) = harness("update-page-restart", &["0.2.0"], Some("notify"));
        assert_eq!(reason(&h, json!({}))["reason"], "not-ready");
        ready(&h);
        let git = h.sup.git_turn(PROJECT).unwrap();
        let busy = reason(&h, json!({}));
        assert_eq!(
            (&busy["reason"], &busy["waitsFor"]["git"]),
            (&json!("busy"), &json!(1))
        );
        drop(git);
        let mut state = UpdateState::read(&h.sup.layout.root).unwrap();
        state.page_restarted = Some(Version::new(0, 2, 0));
        state.write(&h.sup.layout.root).unwrap();
        assert_eq!(reason(&h, json!({}))["reason"], "again");
        assert_eq!(h.result("update.status", json!({}))["restartable"], false);
        assert!(stand.handed().is_empty());

        let (h, stand) = harness("update-page-never", &["0.2.0"], Some("notify"));
        h.sup.update_tick();
        *stand.never.lock().unwrap() =
            Some(devtab_update::install::NeverInstalls::NoServiceManager);
        h.clock.advance(5 * 60_000);
        h.sup.update_tick();
        assert_eq!(reason(&h, json!({}))["reason"], "not-ready");
        assert_eq!(
            h.result("update.status", json!({}))["never"],
            "no-service-manager"
        );
        assert!(stand.handed().is_empty());

        // Ready, and then this installation no longer installs itself (its folder became read-only, say).
        let (h, stand) = harness("update-page-never-later", &["0.2.0"], Some("notify"));
        ready(&h);
        *stand.never.lock().unwrap() = Some(devtab_update::install::NeverInstalls::NotWritable);
        assert_eq!(reason(&h, json!({}))["reason"], "never");
        assert!(stand.handed().is_empty());

        // The helper cannot be started: nothing handed over, the companion stays, and the page may ask again.
        let (h, stand) = harness("update-page-failed", &["0.2.0"], Some("notify"));
        ready(&h);
        stand.helper_fails.store(true, Ordering::SeqCst);
        assert_eq!(reason(&h, json!({}))["reason"], "failed");
        assert!(stand.handed().is_empty() && stand.left().is_empty());
        assert_eq!(UpdateState::read(&h.sup.layout.root).unwrap().handed, None);
    }

    /// The restart into the ready version: every page hears `companion.restarting` before the answer, the
    /// supervisor leaves after it, and the version is not asked for again.
    #[test]
    fn a_restart_hands_over_and_tells_every_page() {
        let (h, stand) = harness("update-page-go", &["0.2.0"], Some("notify"));
        ready(&h);
        let session_like = h.sup.git_turn(PROJECT).unwrap();
        let (events, answer) =
            call_with_events(&h, "update.restart", json!({"endBusySessions": true}));
        drop(session_like);
        let ServerFrame::Result { result, .. } = answer else {
            panic!("{answer:?}");
        };
        assert_eq!(result, json!({"version": "0.2.0"}));
        assert!(
            events.iter().any(|e| matches!(e, ServerFrame::Event { name, data, .. }
                if name == "companion.restarting" && *data == json!({"reason": "update", "to": "0.2.0"}))),
            "{events:?}"
        );
        assert_eq!(stand.handed(), [Version::new(0, 2, 0)]);
        // It leaves once the answer is written, on the connection's thread: the page may read it a moment sooner.
        common::wait_until("the supervisor did not leave after the answer", || {
            !stand.left().is_empty()
        });
        assert_eq!(stand.left(), [75]);
        let state = UpdateState::read(&h.sup.layout.root).unwrap();
        assert_eq!(state.page_restarted, Some(Version::new(0, 2, 0)));
        assert_eq!(state.handed.unwrap().by, "page");
    }

    /// `update.changed` carries `update.status`'s answer when it changes, never the same twice; the first look tells
    /// nothing (a page reads `update.status` when it connects).
    #[test]
    fn the_pages_hear_each_change_once() {
        let (h, _stand) = harness("update-page-changed", &["0.2.0"], Some("notify"));
        h.sup.update_tick();
        h.sup.update_tick();
        h.clock.advance(5 * 60_000);
        h.sup.update_tick();
        let mut changed = Vec::new();
        while let Ok(bytes) = h.out.try_recv() {
            let frame: Value = serde_json::from_slice(&bytes).unwrap();
            if frame["name"] == "update.changed" {
                changed.push(frame["data"].clone());
            }
        }
        assert_eq!(changed.len(), 1, "{changed:?}");
        assert_eq!(changed[0]["state"], "ready");
        assert_eq!(changed[0], h.result("update.status", json!({})));
    }

    /// No method of the page changes the mode, the channel or the source: the three methods are all there is of
    /// the update, and each refuses a setting in its parameters, leaving `config.toml` as it was.
    #[test]
    fn no_method_of_the_page_changes_how_the_companion_updates() {
        let update_methods: Vec<String> = devtabd::policy::allowlist::method_names()
            .into_iter()
            .filter(|m| m.starts_with("update."))
            .collect();
        assert_eq!(
            update_methods,
            ["update.status", "update.check", "update.restart"]
        );
        let (h, stand) = harness("update-page-settings", &["0.2.0"], Some("notify"));
        let before = h.sup.update_settings();
        for method in &update_methods {
            for setting in [
                json!({"mode": "off"}),
                json!({"channel": "beta"}),
                json!({"source": "github"}),
            ] {
                assert_eq!(
                    h.code(method, setting.clone()),
                    "invalid-params",
                    "{method} {setting}"
                );
            }
        }
        assert_eq!(h.sup.update_settings(), before);
        assert!(
            !h.sup.layout.config().exists() || {
                let text = std::fs::read_to_string(h.sup.layout.config()).unwrap();
                !text.contains("[update]")
            }
        );
        assert_eq!(stand.requests(), 0);
        assert!(stand.online.load(Ordering::SeqCst));
    }
}

/// Browser profiles (`profiles.list`, `profile.choose`, `profile.setName`, `profile.setBrowser`, `profile.addProject`, and
/// the check every method about a project, a scratch or a session goes through): each refusal, answered before the server hears
/// anything. What the profiles do is in `tests/profiles.rs`.
mod profiles {
    use super::*;
    use common::Page;
    use devtab_companion_api::schema::Scope;
    use devtabd::policy::allowlist::{self, METHODS};

    const EXTENSION: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";

    fn page(h: &Harness, id: u64, install: &str) -> Page {
        h.page_with(
            id,
            Some(EXTENSION),
            json!({"type": "hello", "extension": "test", "api": [1], "install": install, "profile": {}}),
        )
    }

    /// The page of the profile that holds the project, and one of a new number that has not chosen.
    fn pages(h: &Harness) -> (Page, Page) {
        (
            page(h, 2, "11111111-aaaa-4aaa-8aaa-111111111111"),
            page(h, 3, "22222222-bbbb-4bbb-8bbb-222222222222"),
        )
    }

    fn call(page: &Page, method: &str, params: Value) -> (String, Value) {
        match page.call(method, params) {
            ServerFrame::Error { error, .. } => (
                error.code.as_str().to_owned(),
                error.data.unwrap_or_default(),
            ),
            _ => ("ok".to_owned(), Value::Null),
        }
    }

    #[test]
    fn the_parameters_of_each_method_are_checked() {
        let h = Harness::new("profile-params");
        let (_first, second) = pages(&h);
        second.result("profile.choose", json!({}));
        for (method, params, field) in [
            ("profiles.list", json!({"all": true}), Value::Null),
            ("profile.choose", json!({"profile": 1}), Value::Null),
            ("profile.choose", json!({"id": "b_aaaaaaaaaa"}), Value::Null),
            ("profile.setName", json!({}), Value::Null),
            (
                "profile.setName",
                json!({"name": "a", "profile": "b_aaaaaaaaaa"}),
                Value::Null,
            ),
            (
                "profile.setName",
                json!({"name": ""}),
                json!({"field": "name"}),
            ),
            (
                "profile.setName",
                json!({"name": "a\u{202e}"}),
                json!({"field": "name"}),
            ),
            (
                "profile.setName",
                json!({"name": "x".repeat(101)}),
                json!({"field": "name"}),
            ),
            ("profile.setBrowser", json!({}), Value::Null),
            (
                "profile.setBrowser",
                json!({"browser": "/Applications/Firefox.app"}),
                Value::Null,
            ),
            (
                "profile.setBrowser",
                json!({"browser": "firefox", "profile": "b_aaaaaaaaaa"}),
                Value::Null,
            ),
            ("profile.addProject", json!({}), Value::Null),
            (
                "profile.addProject",
                json!({"project": PROJECT, "mine": true}),
                Value::Null,
            ),
        ] {
            let (code, data) = call(&second, method, params.clone());
            assert_eq!(code, "invalid-params", "{method} {params}");
            if field != Value::Null {
                assert_eq!(data, field, "{method} {params}");
            }
        }
        // An id of no profile and one that has not an id's shape, a path: the same answer.
        let third = page(&h, 4, "33333333-cccc-4ccc-8ccc-333333333333");
        for id in ["b_zzzzzzzzzz", "", "../x", PROJECT] {
            assert_eq!(
                call(&third, "profile.choose", json!({"profile": id})).0,
                "not-found",
                "{id}"
            );
            assert_eq!(
                call(&second, "profile.addProject", json!({"project": id})).0,
                if id == PROJECT { "ok" } else { "not-found" },
                "{id}"
            );
        }
        assert_eq!(h.server.calls(), Vec::<String>::new());
    }

    /// A `profile` that does not read closes the connection, also beside what a later version says; the page's next
    /// `hello` without it is welcomed.
    #[test]
    fn a_hello_with_a_profile_that_does_not_read_is_refused_and_leaves_no_profile() {
        let h = Harness::new("profile-hello");
        let install = "11111111-aaaa-4aaa-8aaa-111111111111";
        for (n, (field, value)) in [
            ("extension", json!(1)),
            ("profile", json!("Work")),
            ("profile", json!({"name": 1})),
            ("profile", json!({"name": 1, "id": "b_aaaaaaaaaa"})),
            ("profile", json!({"namedMs": -1})),
        ]
        .into_iter()
        .enumerate()
        {
            let (tx, rx) = std::sync::mpsc::sync_channel(16);
            let conn = std::sync::Arc::new(devtabd::api::conn::Conn::new(
                20 + n as u64,
                tx,
                900 * 1024,
                Some(false),
            ));
            let mut hello = json!({"type": "hello", "extension": "test", "api": [1], "install": install, "later": {}});
            hello[field] = value;
            for (frame, flow) in [
                (
                    json!({"type": "relay", "origin": EXTENSION}),
                    Flow::Continue,
                ),
                (hello.clone(), Flow::Close),
            ] {
                assert_eq!(
                    devtabd::api::handle_frame(&h.sup, &conn, frame.to_string().as_bytes()),
                    flow,
                    "{hello}"
                );
            }
            let frame: ServerFrame = serde_json::from_slice(&rx.recv().unwrap()).unwrap();
            assert!(
                matches!(&frame, ServerFrame::Error { id: None, error } if error.code == ErrorCode::InvalidParams),
                "{hello} {frame:?}"
            );
            assert!(!h.sup.layout.profiles().exists(), "{hello}");
        }
        assert_eq!(
            page(&h, 30, install)
                .result("projects.list", json!({}))
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    /// What a later version's page says besides changes nothing of who it is: a new number has chosen no profile and
    /// sees no project, however it says more.
    #[test]
    fn a_hello_of_a_later_version_is_a_page_of_its_profile_as_any() {
        let h = Harness::new("profile-hello-later");
        let (_first, _second) = pages(&h);
        let later = h.page_with(
            4,
            Some(EXTENSION),
            json!({"type": "hello", "extension": "test", "api": [1], "later": {},
                "install": "33333333-cccc-4ccc-8ccc-333333333333",
                "profile": {"name": "Work", "id": "b_aaaaaaaaaa"}}),
        );
        assert_eq!(
            call(
                &later,
                "file.read",
                json!({"project": PROJECT, "path": "src/main.rs"})
            )
            .0,
            "profile-not-chosen"
        );
        later.result("profile.choose", json!({}));
        assert_ne!(
            call(
                &later,
                "file.read",
                json!({"project": PROJECT, "path": "src/main.rs"})
            )
            .0,
            "ok"
        );
    }

    #[test]
    fn a_profile_is_chosen_once_and_only_by_a_page_that_named_its_number() {
        let h = Harness::new("profile-choose");
        let (_first, second) = pages(&h);
        let own = second.result("profile.choose", json!({}))["id"].clone();
        assert_eq!(
            call(&second, "profile.choose", json!({})),
            ("profile-chosen".into(), json!({"profile": own}))
        );
        for method in [
            "profile.choose",
            "profile.setName",
            "profile.setBrowser",
            "profile.addProject",
        ] {
            let params = match method {
                "profile.setName" => json!({"name": "Work"}),
                "profile.setBrowser" => json!({"browser": "chrome"}),
                "profile.addProject" => json!({"project": PROJECT}),
                _ => json!({}),
            };
            let e = h.call(method, params);
            let ServerFrame::Error { error, .. } = e else {
                panic!("{method}: {e:?}");
            };
            assert_eq!(error.code, ErrorCode::ProfileNotChosen, "{method}");
            assert_eq!(
                error.data,
                Some(json!({"reason": "no-install"})),
                "{method}"
            );
        }
    }

    /// The methods of the companion's own that answer before a profile is chosen: a new method belongs here, or to a
    /// profile (`allowlist::of_a_profile`).
    const BEFORE_THE_CHOICE: [&str; 22] = [
        "companion.pause",
        "companion.state",
        "env.requestCapture",
        "locations.list",
        "log.write",
        "openFile.claim",
        "openFile.forget",
        "openFile.history",
        "openFile.historyContent",
        "openFile.list",
        "openFile.pending",
        "openFile.read",
        "openFile.restore",
        "openFile.save",
        "page.activity",
        "page.bringForward",
        "profile.choose",
        "profile.setBrowser",
        "profiles.list",
        "update.check",
        "update.restart",
        "update.status",
    ];

    #[test]
    fn every_method_about_a_profiles_things_waits_for_the_choice() {
        let h = Harness::new("profile-gate");
        let (_first, second) = pages(&h);
        let mut before: Vec<&str> = Vec::new();
        for rule in METHODS {
            if !allowlist::of_a_profile(rule) {
                before.push(rule.name);
                continue;
            }
            if matches!(
                rule.scope,
                Scope::TerminalWatch | Scope::TerminalInput | Scope::TerminalSwitch
            ) {
                // The terminal's own refusals come first while it is off.
                assert_ne!(call(&second, rule.name, json!({})).0, "ok", "{}", rule.name);
                continue;
            }
            assert_eq!(
                call(&second, rule.name, json!({"project": PROJECT})),
                ("profile-not-chosen".into(), json!({"reason": "choose"})),
                "{}",
                rule.name
            );
        }
        before.sort_unstable();
        assert_eq!(before, BEFORE_THE_CHOICE);
        assert_eq!(h.server.calls(), Vec::<String>::new());
    }

    #[test]
    fn every_method_with_a_project_answers_another_profiles_as_one_that_never_was() {
        let h = Harness::mine("profile-foreign");
        let (_first, second) = pages(&h);
        second.result("profile.choose", json!({}));
        let mut seen = 0;
        for rule in METHODS
            .iter()
            .filter(|r| matches!(r.scope, Scope::AnyProject | Scope::MineProject))
        {
            let foreign = second.error(rule.name, json!({"project": PROJECT}));
            let unknown = second.error(rule.name, json!({"project": "p_zzzzzzzzzz"}));
            assert_eq!(foreign, unknown, "{}", rule.name);
            assert_eq!(foreign.code, ErrorCode::NotFound, "{}", rule.name);
            seen += 1;
        }
        assert!(seen > 40, "{seen}");
        assert_eq!(h.class_of(PROJECT).0, "mine");
        assert_eq!(h.server.calls(), Vec::<String>::new());
    }
}

/// The window to choose a folder (`project.chooseFolder`): when it is not shown, and which folders the person may not
/// choose. What a folder chosen does is in `tests/profiles.rs`.
mod folder_window {
    use super::*;
    use common::{MenuBar, Page};
    use devtab_companion_api::admin::AdminRequest;

    const EXTENSION: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";

    /// The page of the first profile, which holds the project, and one of a second, empty one.
    fn pages(h: &Harness) -> (Page, Page) {
        let page = |id, install: &str| {
            h.page_with(
                id,
                Some(EXTENSION),
                json!({"type": "hello", "extension": "test", "api": [1], "install": install, "profile": {}}),
            )
        };
        let one = page(2, "11111111-aaaa-4aaa-8aaa-111111111111");
        let second = page(3, "22222222-bbbb-4bbb-8bbb-222222222222");
        second.result("profile.choose", json!({}));
        (one, second)
    }

    fn asked(page: &Page) -> String {
        page.result("project.chooseFolder", json!({}))["request"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// The code and the data of a refusal.
    fn refused(page: &Page) -> (String, Value) {
        let e = page.error("project.chooseFolder", json!({}));
        (e.code.as_str().to_owned(), e.data.unwrap_or_default())
    }

    fn ended(page: &Page) -> Value {
        page.until("project.folderChosen").1
    }

    #[test]
    fn the_page_names_no_path_and_nothing_else() {
        let h = Harness::new("folder-params");
        let mut bar = MenuBar::start(&h.sup);
        let (one, _second) = pages(&h);
        for params in [
            json!({"path": h.root}),
            json!({"folder": "/"}),
            json!({"profile": "b_aaaaaaaaaa"}),
            json!({"write": true}),
            json!({"request": "w_aaaaaaaaaa"}),
        ] {
            let e = one.error("project.chooseFolder", params.clone());
            assert_eq!(e.code, ErrorCode::InvalidParams, "{params}");
        }
        // None of them showed a window: the first the program hears of is the one that names nothing.
        let request = asked(&one);
        assert!(bar.asked().get("path").is_none());
        // Nor is there a method that answers the window.
        for method in [
            "project.folderChosen",
            "folder-window",
            "project.answerFolder",
        ] {
            assert_eq!(
                one.code(method, json!({"request": request})),
                "unknown-method"
            );
        }
    }

    #[test]
    fn without_a_program_to_show_it_the_answer_is_the_command_for_the_terminal() {
        let h = Harness::new("folder-no-window");
        let (one, second) = pages(&h);
        let state = |page: &Page| page.result("companion.state", json!({}))["folderWindow"].clone();
        assert_eq!(state(&one), json!({"available": false}));
        // An older menu bar program asks for the state only: it shows no window.
        h.admin_no_tty(AdminRequest::MenuBar, None);
        assert_eq!(state(&one), json!({"available": false}));
        // The terminal's own profile is the page's that connected last: only another page's command names one.
        assert_eq!(
            refused(&second),
            (
                "confirmation-unavailable".into(),
                json!({"reason": "no-window", "command": "devtab add"})
            )
        );
        let own = one.result("profiles.list", json!({}))["profile"].clone();
        let command = format!("devtab add --profile {}", own.as_str().unwrap());
        assert_eq!(
            refused(&one).1,
            json!({"reason": "no-window", "command": command})
        );
        // With a program there is a window; every page hears of the change, once.
        let bar = MenuBar::start(&h.sup);
        assert_eq!(
            one.until("companion.folderWindow").1,
            json!({"available": true})
        );
        assert_eq!(state(&second), json!({"available": true}));
        let other = MenuBar::start(&h.sup);
        bar.end();
        assert_eq!(state(&one), json!({"available": true}));
        assert!(one.waiting().is_none());
        other.end();
        assert_eq!(
            one.until("companion.folderWindow").1,
            json!({"available": false})
        );
        assert_eq!(refused(&one).0, "confirmation-unavailable");
    }

    #[test]
    fn one_window_at_a_time_and_none_beside_a_confirmation() {
        let h = Harness::new("folder-busy");
        let mut bar = MenuBar::start(&h.sup);
        let (one, second) = pages(&h);
        {
            let _confirming = h.sup.requests.begin().unwrap();
            assert_eq!(refused(&one), ("confirmation-busy".into(), Value::Null));
        }
        let first = asked(&one);
        assert_eq!(refused(&one).0, "confirmation-busy");
        assert_eq!(refused(&second).0, "confirmation-busy");
        // The window is no confirmation: one may be shown beside it.
        drop(h.sup.requests.begin().unwrap());
        bar.asked();
        bar.choose(&common::repo(h.dir.path(), "app"));
        assert_eq!(ended(&one)["request"], json!(first));
        assert_ne!(asked(&second), first);
        // The two requests refused showed nothing: this is the second window.
        bar.asked();
        bar.answer(json!({"outcome": "cancelled"}));
        assert_eq!(ended(&second)["outcome"], "cancelled");
    }

    #[test]
    fn closing_the_window_is_no_decline_and_five_hold_the_next_one_back() {
        let h = Harness::new("folder-closed");
        let mut bar = MenuBar::start(&h.sup);
        let (one, second) = pages(&h);
        let before = h.sup.config.lock().unwrap().clone();
        let mut close = |page: &Page| {
            let request = asked(page);
            bar.asked();
            bar.answer(json!({"outcome": "cancelled"}));
            assert_eq!(
                ended(page),
                json!({"request": request, "outcome": "cancelled"})
            );
        };
        // The person may open it again at once, on every page.
        for page in [&one, &one, &second, &one, &second] {
            close(page);
            h.clock.advance(10_000);
        }
        // The fifth in ten minutes: the next one waits until the first is ten minutes old, for every page.
        for page in [&one, &second] {
            assert_eq!(
                refused(page),
                ("rate-limited".into(), json!({"retryAfterMs": 550_000}))
            );
        }
        // The page's other requests are not off for it.
        assert!(!h.sup.requests.requests_off());
        h.clock.advance(550_000);
        close(&one);
        assert_eq!(refused(&one).0, "rate-limited");
        h.admin_no_tty(AdminRequest::ResumeRequests, None);
        close(&one);
        assert_eq!(*h.sup.config.lock().unwrap(), before, "nothing changed");
    }

    #[test]
    fn three_declines_of_a_confirmation_turn_the_window_off_too() {
        let h = Harness::new("folder-requests-off");
        let _bar = MenuBar::start(&h.sup);
        let (one, _second) = pages(&h);
        for folder in ["/a", "/b", "/c"] {
            h.sup.requests.page_declined(folder);
        }
        assert_eq!(
            refused(&one),
            (
                "confirmation-unavailable".into(),
                json!({"reason": "requests-off", "command": "devtab resume-requests"})
            )
        );
        h.admin_no_tty(AdminRequest::ResumeRequests, None);
        asked(&one);
    }

    #[test]
    fn a_folder_that_cannot_be_a_project_is_refused_with_its_kind_and_no_path() {
        let h = Harness::new("folder-refused");
        let mut bar = MenuBar::start(&h.sup);
        let (one, _second) = pages(&h);
        let before = h.sup.config.lock().unwrap().clone();
        let home = h.home();
        let plain = h.dir.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::write(plain.join("file"), "x").unwrap();
        let inside = common::repo(h.dir.path(), "app").join("src");
        std::fs::create_dir_all(&inside).unwrap();
        let private = home.join(common::private_folder()).join("x");
        std::fs::create_dir_all(private.join(".git")).unwrap();
        let state = h.sup.layout.root.join("x");
        std::fs::create_dir_all(state.join(".git")).unwrap();
        let submodule = h.dir.path().join("submodule");
        std::fs::create_dir_all(&submodule).unwrap();
        std::fs::write(submodule.join(".git"), "gitdir: ../app/.git/modules/x\n").unwrap();
        let missing = h.dir.path().join("missing");
        for (folder, reason) in [
            (plain.as_path(), "not-a-repository"),
            (inside.as_path(), "not-a-repository"),
            (home.as_path(), "not-allowed"),
            (
                common::file_system_root(h.dir.path()).as_path(),
                "not-allowed",
            ),
            (common::system_folder(), "not-allowed"),
            (private.as_path(), "not-allowed"),
            (state.as_path(), "not-allowed"),
            (submodule.as_path(), "worktree"),
            (missing.as_path(), "not-found"),
            (plain.join("file").as_path(), "not-found"),
            (Path::new("app"), "not-found"),
            (Path::new(""), "not-found"),
        ] {
            // A folder refused is no decline: the next window is shown at once, also the twelfth.
            let request = asked(&one);
            bar.asked();
            bar.choose(folder);
            assert_eq!(
                ended(&one),
                json!({"request": request, "outcome": "refused", "reason": reason}),
                "{}",
                folder.display()
            );
        }
        assert_eq!(*h.sup.config.lock().unwrap(), before);
        assert!(!h.server.calls().contains(&"open_project".to_owned()));
        // The journal says how each ended, never which folder.
        let journal = h.journal().join("\n");
        assert!(h.journal_has_detail(&json!({"outcome": "refused", "reason": "worktree"})));
        for word in ["plain", "submodule", "missing"] {
            assert!(!journal.contains(word), "{word}");
        }
    }

    #[test]
    fn a_window_that_was_not_shown_or_whose_program_ended_is_unavailable_and_no_decline() {
        let h = Harness::new("folder-gone");
        let (one, _second) = pages(&h);
        let own = one.result("profiles.list", json!({}))["profile"].clone();
        let command = format!("devtab add --profile {}", own.as_str().unwrap());
        let unavailable = |request: &str, reason: &str| json!({"request": request, "outcome": "unavailable", "reason": reason, "command": command});
        // The program shows another window of its own.
        let mut bar = MenuBar::start(&h.sup);
        let request = asked(&one);
        bar.asked();
        bar.answer(json!({"outcome": "busy"}));
        assert_eq!(ended(&one), unavailable(&request, "busy"));
        // The system shows none.
        let request = asked(&one);
        bar.asked();
        bar.answer(json!({"outcome": "no-window"}));
        assert_eq!(ended(&one), unavailable(&request, "no-window"));
        // The program ends while the window is open.
        let request = asked(&one);
        bar.asked();
        bar.end();
        let (before, last) = one.until("project.folderChosen");
        assert_eq!(last, unavailable(&request, "no-window"));
        assert_eq!(before, ["companion.folderWindow"]);
        // Three windows that nobody declined: the next is still allowed.
        let mut bar = MenuBar::start(&h.sup);
        let request = asked(&one);
        bar.asked();
        // What is not an answer ends the connection, and adds nothing.
        bar.answer(json!({"outcome": "chosen", "path": h.root, "write": true}));
        bar.closed();
        assert_eq!(ended(&one), unavailable(&request, "no-window"));
    }

    #[test]
    fn a_folder_nobody_asked_for_is_not_added() {
        let h = Harness::new("folder-unasked");
        let (one, _second) = pages(&h);
        let app = common::repo(h.dir.path(), "app");
        let before = h.sup.config.lock().unwrap().clone();
        let mut bar = MenuBar::start(&h.sup);
        let mut other = MenuBar::start(&h.sup);
        bar.choose(&app);
        // The latest program is asked; the other one's answer is not its window's.
        let request = asked(&one);
        other.asked();
        bar.choose(&app);
        bar.end();
        assert_eq!(*h.sup.config.lock().unwrap(), before);
        other.answer(json!({"outcome": "cancelled"}));
        assert_eq!(
            ended(&one),
            json!({"request": request, "outcome": "cancelled"})
        );
        // And the request that keeps its connection is refused where none is kept.
        assert_eq!(
            h.admin_code(&h.admin_no_tty(AdminRequest::FolderWindow, None)),
            "invalid-params"
        );
    }
}
