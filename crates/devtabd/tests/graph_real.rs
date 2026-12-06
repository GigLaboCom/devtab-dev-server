//! The git graph against the pinned server, on the repository of `tests/fixtures/make-graph-repo.sh` (G-REAL, 49
//! commits) in a temporary folder: the snapshot in both orders with the lanes of the graph's second step, windows of
//! rows with their long edges, a commit found, the branches that hold a row, two rows compared, a snapshot gone stale
//! after a commit, and a repository whose configuration names programs (none runs). Commits are named as the
//! fixture names them and mapped to their ids with `git` on the same repository. Each test runs the server in a
//! process of its own (`common::test_server`); git here never reads the machine's configuration.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // test code

mod common;

use common::{TempDir, bash_arg, git_ok, hostile, marks_in, plain_git};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::methods::{ProjectClass, ProjectRunState, ServerRunState, Via};
use devtab_server_client::setup::ServerEnv;
use devtabd::api::conn::Conn;
use devtabd::api::handle_frame;
use devtabd::clock::{Clock, SystemClock};
use devtabd::config::{Config, ProjectEntry};
use devtabd::graph::layout::color_key;
use devtabd::server::{ServerApi, ServerManager};
use devtabd::state::Supervisor;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

const PROJECT: &str = "p_abcdefgh23";

/// G-REAL in the order `date`: (row, commit, lane), as the graph's first two steps give them.
fn date_rows() -> Vec<(u32, String, u32)> {
    let mut rows: Vec<(String, u32)> = [("M2", 6), ("O", 1), ("c1", 5), ("b1", 4), ("a1", 3)]
        .iter()
        .map(|(n, l)| ((*n).to_owned(), *l))
        .collect();
    rows.extend((6..=37).rev().map(|i| (format!("c{i:02}"), 1)));
    rows.extend(
        [
            ("L1", 6),
            ("M1", 1),
            ("c05", 1),
            ("f2", 2),
            ("c04", 1),
            ("f1", 2),
            ("p2", 7),
            ("c03", 1),
            ("p1", 7),
            ("c02", 1),
            ("c01", 1),
            ("c00", 1),
        ]
        .iter()
        .map(|(n, l)| ((*n).to_owned(), *l)),
    );
    rows.into_iter()
        .enumerate()
        .map(|(i, (n, l))| (u32::try_from(i).unwrap(), n, l))
        .collect()
}

/// The colour key of a lane of G-REAL.
fn lane_color(lane: u32) -> u32 {
    match lane {
        1 => 585_482_318,
        6 => 3_786_608_869,
        7 => 3_744_349_402,
        n => color_key(&format!("lane:{n}")),
    }
}

/// A supervisor whose project is G-REAL, on the pinned server; one connection.
struct Real {
    _dir: TempDir,
    repo: PathBuf,
    sup: Arc<Supervisor>,
    conn: Arc<Conn>,
    out: Receiver<Vec<u8>>,
    next: u64,
    /// Commit ids by the fixture's names.
    shas: HashMap<String, String>,
}

impl Real {
    /// G-REAL in a temporary folder, `prepare` run on it (the folder, the repository) before the server starts.
    fn start(label: &str, prepare: impl FnOnce(&Path, &Path)) -> Self {
        let binary = common::test_server();
        let dir = TempDir::new(label);
        let out = std::process::Command::new("bash")
            .arg(bash_arg(
                &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/make-graph-repo.sh"),
            ))
            .arg(bash_arg(&dir.path().join("fx")))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "make-graph-repo.sh: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let repo = dir.path().join("fx/repo");
        let shas = names(&repo);
        assert_eq!(shas.len(), 49);
        prepare(dir.path(), &repo);
        let layout = Layout::for_home(dir.path());
        devtabd::dirs::prepare(&layout).unwrap();
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let server_log = layout.logs().join("server.log");
        let env = ServerEnv {
            home: dir.path().to_path_buf(),
            tmpdir: std::env::temp_dir(),
            server_home: layout.server_home(),
            git: Some(common::devtab_git()),
        };
        let manager = ServerManager::new(
            common::stdio_server(&binary, env, server_log),
            Arc::new(|_, _| {}),
        );
        let mut config = Config::default();
        config.limits.disk_floor_bytes = 0;
        config.limits.reads_per_second = 1000;
        config.projects.push(ProjectEntry {
            id: PROJECT.into(),
            root: repo.clone(),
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
        let conn = Arc::new(Conn::new(1, tx, 900 * 1024, Some(false)));
        handle_frame(
            &sup,
            &conn,
            json!({"type": "hello", "extension": "test", "api": [1]})
                .to_string()
                .as_bytes(),
        );
        out.recv_timeout(common::PATIENCE).unwrap();
        Self {
            _dir: dir,
            repo,
            sup,
            conn,
            out,
            next: 1,
            shas,
        }
    }

    /// One call; its final frame.
    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        let request = json!({"type": "call", "id": id, "method": method, "params": params});
        handle_frame(&self.sup, &self.conn, request.to_string().as_bytes());
        loop {
            let frame: Value = serde_json::from_slice(
                &self.out.recv_timeout(common::PATIENCE).expect("an answer"),
            )
            .unwrap();
            if frame["type"] == "result" || frame["type"] == "error" {
                return frame;
            }
        }
    }

    fn result(&mut self, method: &str, mut params: Value) -> Value {
        params["project"] = json!(PROJECT);
        let frame = self.call(method, params.clone());
        assert_eq!(frame["type"], "result", "{method} {params}: {frame}");
        frame["result"].clone()
    }

    fn open(&mut self, order: &str) -> (String, Value) {
        let opened = self.result("git.graph.open", json!({"order": order}));
        (opened["snapshot"].as_str().unwrap().to_owned(), opened)
    }

    /// Every row of the snapshot `snap` of 49 rows (one window: the core of 19 rows and its margin).
    fn all_rows(&mut self, snap: &str) -> Vec<Value> {
        let rows = self.result(
            "git.graph.rows",
            json!({"snapshot": snap, "start": 0, "count": 19}),
        );
        rows["rows"].as_array().unwrap().clone()
    }

    fn sha(&self, name: &str) -> &str {
        &self.shas[name]
    }

    /// The fixture's name of a row.
    fn name_of(&self, row: &Value) -> String {
        let sha = row["sha"].as_str().unwrap();
        self.shas
            .iter()
            .find_map(|(n, s)| (s.as_str() == sha).then(|| n.clone()))
            .unwrap_or_else(|| panic!("{sha} is no commit of the fixture"))
    }

    fn stop(&self) {
        self.sup.server.stop();
    }
}

/// The fixture's commits by name (`Commit c00` → `c00`, `Merge M1` → `M1`).
fn names(repo: &Path) -> HashMap<String, String> {
    let out = plain_git(repo, &["log", "--all", "--format=%H %s"]);
    assert!(out.status.success());
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| {
            let (sha, subject) = l.split_once(' ').unwrap();
            let name = subject.rsplit(' ').next().unwrap();
            (name.to_owned(), sha.to_owned())
        })
        .collect()
}

fn ref_names(refs: &Value) -> Vec<String> {
    refs.as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn real_open_date() {
    let mut real = Real::start("graph-real-date", |_, _| {});
    let (snap, opened) = real.open("date");
    for (key, value) in [
        ("rows", json!(49)),
        ("headRow", json!(0)),
        ("current", json!("main")),
        ("detached", json!(false)),
        ("truncated", json!(false)),
        ("filtered", json!(false)),
        ("reused", json!(false)),
        ("shallow", json!(false)),
        ("order", json!("date")),
    ] {
        assert_eq!(opened[key], value, "{key}: {opened}");
    }
    let rows = real.all_rows(&snap);
    assert_eq!(rows.len(), 49);
    for (row, name, lane) in date_rows() {
        let r = &rows[row as usize];
        assert_eq!(r["row"], row);
        assert_eq!(r["sha"], real.sha(&name), "row {row} is {name}");
        assert_eq!(r["lane"], lane, "{name}");
        assert_eq!(r["color"], lane_color(lane), "{name}");
    }
    assert_eq!(ref_names(&rows[0]["refs"]), ["HEAD", "main", "v1.0"]);
    assert_eq!(rows[0]["summary"], "Merge M2");
    assert_eq!(rows[0]["author"], "Fixture");
    // The fixture's author is not the repository's `user.email` (it has none).
    assert_eq!(rows[0]["mine"], false);
    assert_eq!(rows[0]["timeMs"], 1_767_225_600_000_u64 + 2_760_000);
    assert_eq!(rows[1]["parentCount"], 4);
    // Every ref of the snapshot, by row.
    assert_eq!(
        ref_names(&opened["refs"]),
        [
            "HEAD",
            "main",
            "v1.0",
            "origin/main",
            "c",
            "b",
            "a",
            "long",
            "topic",
            "gh-pages",
            "v0.1"
        ]
    );
    real.stop();
}

#[test]
fn real_open_grouped() {
    let mut real = Real::start("graph-real-grouped", |_, _| {});
    let (snap, opened) = real.open("grouped");
    assert_eq!(opened["rows"], 49);
    assert_eq!(opened["order"], "grouped");
    let rows = real.all_rows(&snap);
    let at: HashMap<String, usize> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| (real.name_of(r), i))
        .collect();
    for r in &rows {
        for p in r["parents"].as_array().unwrap() {
            assert!(p["row"].as_u64() > r["row"].as_u64(), "{r}");
        }
    }
    assert_eq!((at["f2"], at["f1"]), (at["M1"] + 1, at["M1"] + 2));
    let mut under_o = vec![at["a1"], at["b1"], at["c1"]];
    under_o.sort_unstable();
    assert_eq!(under_o, [at["O"] + 1, at["O"] + 2, at["O"] + 3]);
    assert_eq!(at["L1"], at["M2"] + 1);
    // The lanes and colour keys of each commit are those of the order `date`.
    for (_, name, lane) in date_rows() {
        let r = &rows[at[&name]];
        assert_eq!(
            (&r["lane"], &r["color"]),
            (&json!(lane), &json!(lane_color(lane))),
            "{name}"
        );
    }
    real.stop();
}

#[test]
fn real_rows_window() {
    let mut real = Real::start("graph-real-window", |_, _| {});
    let (snap, _) = real.open("date");
    let window = real.result(
        "git.graph.rows",
        json!({"snapshot": snap, "start": 0, "count": 10}),
    );
    let rows = window["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 40);
    assert_eq!(window["served"], 10);
    assert_eq!(rows[1]["longChildren"], json!([]));
    assert_eq!(
        rows[37]["longChildren"],
        json!([{"row": 0, "lane": 6, "color": 3_786_608_869_u32, "dashed": false}])
    );
    assert_eq!(rows[37]["children"], 1);
    let list = real.result(
        "git.graph.rows",
        json!({"snapshot": snap, "list": [0, 37, 38]}),
    );
    let numbers: Vec<u64> = list["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["row"].as_u64().unwrap())
        .collect();
    assert_eq!(numbers, [0, 37, 38]);
    real.stop();
}

#[test]
fn real_find() {
    let mut real = Real::start("graph-real-find", |_, _| {});
    let (snap, _) = real.open("date");
    let c00 = real.sha("c00")[..7].to_owned();
    let found = real.result("git.graph.find", json!({"snapshot": snap, "sha": c00}));
    assert_eq!(found["row"], 48);
    let none = real.result(
        "git.graph.find",
        json!({"snapshot": snap, "sha": "0000000000"}),
    );
    assert_eq!(none["row"], Value::Null);
    real.stop();
}

#[test]
fn real_containing() {
    let mut real = Real::start("graph-real-containing", |_, _| {});
    let (snap, _) = real.open("date");
    let answer = real.result("git.graph.containing", json!({"snapshot": snap, "row": 42}));
    assert_eq!(
        answer,
        json!({"total": 7, "branches": [
            {"name": "main", "kind": "local"}, {"name": "origin/main", "kind": "remote"},
            {"name": "a", "kind": "local"}, {"name": "b", "kind": "local"}, {"name": "c", "kind": "local"},
            {"name": "long", "kind": "local"}, {"name": "topic", "kind": "local"},
        ]})
    );
    real.stop();
}

#[test]
fn real_compare() {
    let mut real = Real::start("graph-real-compare", |_, _| {});
    let (snap, _) = real.open("date");
    let answer = real.result(
        "git.graph.compare",
        json!({"snapshot": snap, "a": 4, "b": 3}),
    );
    assert_eq!(
        answer,
        json!({"onlyA": [4], "onlyB": [3], "totalA": 1, "totalB": 1, "base": 5})
    );
    let answer = real.result(
        "git.graph.compare",
        json!({"snapshot": snap, "a": 0, "b": 40}),
    );
    assert_eq!(
        (&answer["totalA"], &answer["onlyB"], &answer["base"]),
        (&json!(41), &json!([]), &json!(40))
    );
    real.stop();
}

#[test]
fn real_stale_after_commit() {
    let mut real = Real::start("graph-real-stale", |_, _| {});
    let (snap, _) = real.open("date");
    let (again, reopened) = real.open("date");
    assert_eq!(
        (again.as_str(), &reopened["reused"]),
        (snap.as_str(), &json!(true))
    );
    git_ok(
        &real.repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Commit n1",
        ],
    );
    // The repository changed: `git.changed`, as the server's watcher tells it.
    devtabd::api::events::on_server_event(
        &real.sup,
        Some(PROJECT),
        &json!({"type": "vcsChanged", "root": "/"}),
    );
    let frame = real.call(
        "git.graph.rows",
        json!({"project": PROJECT, "snapshot": snap, "start": 0, "count": 5}),
    );
    assert_eq!(frame["error"]["code"], "stale-snapshot", "{frame}");
    assert_eq!(frame["error"]["data"]["reason"], "changed", "{frame}");
    let (fresh, opened) = real.open("date");
    assert_ne!(fresh, snap);
    assert_eq!(opened["rows"], 50);
    assert_eq!(opened["reused"], false);
    real.stop();
}

#[test]
fn real_hostile_config() {
    let marks = std::sync::Mutex::new(PathBuf::new());
    let mut real = Real::start("graph-real-hostile", |dir, repo| {
        let m = dir.join("marks");
        hostile(dir, repo, &m);
        // Plain git runs them: the configuration is hostile indeed.
        let _ = plain_git(repo, &["status"]);
        let _ = plain_git(repo, &["log", "-1"]);
        let seen = marks_in(&m);
        for p in ["fsmonitor", "gpg"] {
            assert!(
                seen.contains(&p.to_owned()),
                "plain git did not run {p}: {seen:?}"
            );
        }
        for e in std::fs::read_dir(&m).unwrap().flatten() {
            std::fs::remove_file(e.path()).unwrap();
        }
        *marks.lock().unwrap() = m;
    });
    let marks = marks.lock().unwrap().clone();
    for order in ["date", "grouped"] {
        let (snap, opened) = real.open(order);
        // The forged commit on main, above M2.
        assert_eq!(opened["rows"], 50, "{opened}");
        assert_eq!(
            marks_in(&marks),
            Vec::<String>::new(),
            "git.graph.open {order}"
        );
        real.result(
            "git.graph.rows",
            json!({"snapshot": snap, "start": 0, "count": 20}),
        );
        real.result("git.graph.rows", json!({"snapshot": snap, "list": [0, 49]}));
        assert_eq!(
            marks_in(&marks),
            Vec::<String>::new(),
            "git.graph.rows {order}"
        );
    }
    let (snap, _) = real.open("date");
    let filtered = real.result(
        "git.graph.open",
        json!({"order": "date", "text": "Commit", "path": "c00.txt"}),
    );
    assert_eq!(filtered["filtered"], true);
    real.result(
        "git.graph.rows",
        json!({"snapshot": snap, "start": 0, "count": 5}),
    );
    assert_eq!(marks_in(&marks), Vec::<String>::new(), "with filters");
    real.stop();
}
