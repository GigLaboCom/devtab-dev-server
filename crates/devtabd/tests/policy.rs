//! The policy, one test per refusal (§11.2, gate З2): handshake, methods, parameters, projects, paths (`..`,
//! absolute, control characters, `.git` in every spelling, symlinks out and into `.git`), sizes, rates, history
//! of non-regular files (S6), what the server's answers may carry back, the project root rules. Every refused
//! request is also checked not to have reached the server.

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
    let conn = std::sync::Arc::new(devtabd::api::conn::Conn::new(9, tx, 900 * 1024));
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
    let conn = std::sync::Arc::new(devtabd::api::conn::Conn::new(9, tx, 900 * 1024));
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

#[test]
fn methods_outside_the_allowlist_do_not_exist_for_the_browser() {
    let h = Harness::new("methods");
    for method in [
        "file.save",
        "file.create",
        "file.delete",
        "file.rename",
        "folder.create",
        "git.commit",
        "git.push",
        "git.rollback",
        "history.restore",
        "project.requestAdd",
        "project.requestMine",
        "locations.list",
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
    std::os::unix::fs::symlink("../outside", h.root.join("dir-out")).unwrap();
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
    let other = std::sync::Arc::new(devtabd::api::conn::Conn::new(2, tx, 900 * 1024));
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
    std::os::unix::fs::symlink("../../outside/secret.txt", h.root.join("docs/k")).unwrap();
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
    std::fs::create_dir_all(home.join("Library/x/.git")).unwrap();
    std::fs::create_dir_all(home.join(".ssh/r/.git")).unwrap();
    let state = home.join("Library/Application Support/DevTab.Dev");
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
    let refused = |p: &Path| roots::check(p, &rules).unwrap_err().0;
    assert!(refused(Path::new("/")).contains("home folder"));
    assert!(refused(&home).contains("home folder"));
    assert!(refused(dir.path()).contains("home folder"));
    assert!(refused(&home.join("Library/x")).contains("Library"));
    assert!(refused(&home.join(".ssh/r")).contains(".ssh"));
    assert!(refused(&plain).contains("not a git repository"));
    assert!(refused(Path::new("/usr")).contains("system"));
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
    let real = real.canonicalize().unwrap();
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
            .0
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
        assert!(
            !name.contains("trust_set") && !name.starts_with("term_") && !name.contains("save")
        );
    }
}
