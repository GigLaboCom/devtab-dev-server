//! The history with the pinned server (§7, rows 7.1–7.4, gate З7, probe К3 repeated): the companion's copies fill
//! what the server's history misses — what a restore overwrites, what changes while the companion is stopped, a
//! batch of more than 400 paths — so that the repeat of probe К3 loses nothing; a CRLF file restored from an
//! "External change" stays CRLF; a purge empties the project's history folders and the server opens the project
//! again. Every wait polls with a generous limit: nothing depends on how fast the machine is. The server runs in a
//! process of its own (`common::test_server`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // test code

mod common;

use common::TempDir;
use devtab_companion_api::admin::{AdminRequest, HistoryWatch};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::methods::{ProjectClass, ProjectRunState, ServerRunState, Via};
use devtab_server_client::setup::ServerEnv;
use devtabd::api::conn::Conn;
use devtabd::api::{handle_frame, text_hash};
use devtabd::clock::{Clock, SystemClock};
use devtabd::config::{Config, ProjectEntry};
use devtabd::server::{ServerApi, ServerManager};
use devtabd::state::Supervisor;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

const PROJECT: &str = "p_abcdefgh23";
/// How long anything may take on a busy machine.
const LIMIT: Duration = common::PATIENCE;

/// A supervisor as `devtabd` runs it: the real server, its events, the history's worker.
struct Live {
    sup: Arc<Supervisor>,
    conn: Arc<Conn>,
    out: Receiver<Vec<u8>>,
    next: u64,
}

impl Live {
    fn start(binary: &Path, home: &Path, root: &Path) -> Self {
        let layout = Layout::for_home(home);
        devtabd::dirs::prepare(&layout).unwrap();
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let server_log = layout.logs().join("server.log");
        let env = ServerEnv {
            home: home.to_path_buf(),
            tmpdir: std::env::temp_dir(),
            server_home: layout.server_home(),
            git: None,
        };
        let slot: Arc<OnceLock<Weak<Supervisor>>> = Arc::new(OnceLock::new());
        let events = slot.clone();
        let manager = ServerManager::new(
            common::stdio_server(binary, env, server_log),
            Arc::new(move |window, event| {
                if let Some(sup) = events.get().and_then(Weak::upgrade) {
                    devtabd::api::events::on_server_event(&sup, window.as_deref(), &event);
                }
            }),
        );
        let mut config = Config::default();
        // The server's own history records the changes made outside the page, as before the companion's own watching
        // (`[history] watch = "server"`, kept for one release): these are its tests; the companion's own watching
        // has its own in `history_watch.rs`.
        config.history.watch = HistoryWatch::Server;
        config.limits.writes_per_second = 1000;
        config.limits.min_save_interval_ms = 0;
        config.limits.disk_floor_bytes = 0;
        config.limits.reads_per_second = 100_000;
        config.projects.push(ProjectEntry {
            id: PROJECT.into(),
            root: root.to_path_buf(),
            class: ProjectClass::Mine,
            via: Via::Terminal,
            added_ms: 0,
            env: devtabd::config::ProjectEnv::default(),
        });
        let server: Arc<dyn ServerApi> = manager.clone();
        let sup = Supervisor::new(layout, config, server, clock, None);
        let _ = slot.set(Arc::downgrade(&sup));
        let weak = Arc::downgrade(&sup);
        manager.set_on_ready(Box::new(move || {
            if let Some(s) = weak.upgrade() {
                s.open_all();
            }
        }));
        sup.start_history_worker();
        manager.start();
        let deadline = Instant::now() + LIMIT;
        while sup.server.status().state != ServerRunState::Running
            || sup.project_state(PROJECT) != ProjectRunState::Open
        {
            assert!(Instant::now() < deadline, "the server did not start");
            std::thread::sleep(Duration::from_millis(100));
        }
        let (tx, out) = mpsc::sync_channel(4096);
        let conn = Arc::new(Conn::new(1, tx, 900 * 1024, Some(false)));
        let live = Self {
            sup,
            conn,
            out,
            next: 1,
        };
        handle_frame(
            &live.sup,
            &live.conn,
            json!({"type": "hello", "extension": "test", "api": [1]})
                .to_string()
                .as_bytes(),
        );
        live.out.recv_timeout(common::PATIENCE).unwrap();
        live
    }

    /// Stops as `devtab stop` does: notes when the companion stopped watching, stops the server.
    fn stop(self) {
        self.wait_idle();
        self.sup.stopping.store(true, Ordering::SeqCst);
        self.sup.history_watching();
        self.sup.server.stop();
    }

    /// Waits until the history's worker finished every job queued.
    fn wait_idle(&self) {
        let deadline = Instant::now() + LIMIT;
        loop {
            if self.sup.history_jobs.idle() {
                return;
            }
            assert!(Instant::now() < deadline, "the history's work did not end");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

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
            if (frame["type"] == "result" || frame["type"] == "error") && frame["id"] == id {
                return frame;
            }
        }
    }

    fn result(&mut self, method: &str, params: Value) -> Value {
        let f = self.call(method, params);
        assert_eq!(f["type"], "result", "{method}: {f}");
        f["result"].clone()
    }

    /// The feed of a file: (source, label, point).
    fn feed(&mut self, path: &str) -> Vec<(String, String, String)> {
        self.result("history.file", json!({"project": PROJECT, "path": path}))["points"]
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

    fn content(&mut self, point: &str) -> String {
        self.result(
            "history.content",
            json!({"project": PROJECT, "point": point}),
        )["text"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// Every text the feed of a file can give back.
    fn versions(&mut self, path: &str) -> Vec<String> {
        let points = self.feed(path);
        points
            .iter()
            .filter(|p| p.0 != "commit")
            .filter_map(|p| {
                let f = self.call("history.content", json!({"project": PROJECT, "point": p.2}));
                f["result"]["text"].as_str().map(str::to_owned)
            })
            .collect()
    }

    /// Polls until `ok` holds for the feed of a file.
    fn wait_feed(&mut self, path: &str, ok: impl Fn(&[(String, String, String)]) -> bool) {
        let deadline = Instant::now() + LIMIT;
        loop {
            let feed = self.feed(path);
            if ok(&feed) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the history of {path} is {feed:?}"
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn restore(&mut self, path: &str, point: &str, current: &str) -> Value {
        self.call(
            "history.restore",
            json!({"project": PROJECT, "path": path, "point": point, "currentHash": current}),
        )
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.sup.server.stop();
    }
}

fn server_point_with(
    feed: &[(String, String, String)],
    live: &mut Live,
    text: &str,
) -> Option<String> {
    feed.iter()
        .filter(|p| p.0 == "server")
        .find(|p| live.content(&p.2) == text)
        .map(|p| p.2.clone())
}

#[test]
fn k3_again_with_a_stop_in_between_nothing_is_lost() {
    let binary = common::test_server();
    let dir = TempDir::new("history-k3");
    let root = common::fixture(&dir.path().join("fx"));
    std::fs::write(root.join("r.txt"), "v1\n").unwrap();
    let mut live = Live::start(&binary, dir.path(), &root);
    live.wait_idle();
    // The baseline kept the uncommitted r.txt (v1).
    live.wait_feed("r.txt", |f| {
        f.iter()
            .any(|p| p.0 == "companion" && p.1 == "Uncommitted when added")
    });
    // v2 on disk: the server's history keeps it.
    std::thread::sleep(Duration::from_millis(1200));
    std::fs::write(root.join("r.txt"), "v2\n").unwrap();
    live.wait_feed("r.txt", |f| f.iter().any(|p| p.0 == "server"));
    let mut v2 = None;
    let deadline = Instant::now() + LIMIT;
    while v2.is_none() {
        let feed = live.feed("r.txt");
        v2 = server_point_with(&feed, &mut live, "v2\n");
        assert!(Instant::now() < deadline, "no server point of v2: {feed:?}");
        std::thread::sleep(Duration::from_millis(200));
    }
    let v2 = v2.unwrap();
    let v1 = live
        .feed("r.txt")
        .into_iter()
        .find(|p| p.1 == "Uncommitted when added")
        .unwrap()
        .2;
    // К3, first part: v3 written and at once v1 restored — v3 is kept "Before restore".
    std::fs::write(root.join("r.txt"), "v3\n").unwrap();
    let r = live.restore("r.txt", &v1, &text_hash("v3\n"));
    assert_eq!(r["type"], "result", "{r}");
    assert_eq!(std::fs::read(root.join("r.txt")).unwrap(), b"v1\n");
    let before = r["result"]["before"].as_str().unwrap().to_owned();
    assert_eq!(live.content(&before), "v3\n");
    // К3, second part: the companion stopped, v4 written meanwhile, started again — v4 is kept "Changed while away"
    // and the stretch is a gap.
    live.wait_idle();
    live.stop();
    std::thread::sleep(Duration::from_millis(1200));
    std::fs::write(root.join("r.txt"), "v4\n").unwrap();
    let mut live = Live::start(&binary, dir.path(), &root);
    live.result("events.subscribe", json!({"project": PROJECT}));
    live.wait_idle();
    live.wait_feed("r.txt", |f| {
        f.iter()
            .any(|p| p.0 == "companion" && p.1 == "Changed while away")
    });
    let state = live.result("project.state", json!({"project": PROJECT}));
    assert_eq!(state["historyGaps"].as_array().unwrap().len(), 1, "{state}");
    // Then v2 restored over v4: v4 is kept again "Before restore".
    let r = live.restore("r.txt", &v2, &text_hash("v4\n"));
    assert_eq!(r["type"], "result", "{r}");
    assert_eq!(std::fs::read(root.join("r.txt")).unwrap(), b"v2\n");
    assert_eq!(
        live.content(r["result"]["before"].as_str().unwrap()),
        "v4\n"
    );
    // Nothing is lost: every version can be read back from the feed.
    let versions = live.versions("r.txt");
    for v in ["v1\n", "v2\n", "v3\n", "v4\n"] {
        assert!(
            versions.iter().any(|t| t == v),
            "{v:?} is not in {versions:?}"
        );
    }
    // A CRLF file restored from an "External change" stays CRLF, byte for byte.
    std::fs::write(root.join("crlf.txt"), b"a\r\nb\r\n").unwrap();
    let mut crlf = None;
    let deadline = Instant::now() + LIMIT;
    while crlf.is_none() {
        let feed = live.feed("crlf.txt");
        crlf = server_point_with(&feed, &mut live, "a\r\nb\r\n");
        assert!(
            Instant::now() < deadline,
            "no server point of the CRLF text: {feed:?}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    std::thread::sleep(Duration::from_millis(1200));
    std::fs::write(root.join("crlf.txt"), b"c\r\n").unwrap();
    let r = live.restore("crlf.txt", &crlf.unwrap(), &text_hash("c\n"));
    assert_eq!(r["type"], "result", "{r}");
    assert_eq!(std::fs::read(root.join("crlf.txt")).unwrap(), b"a\r\nb\r\n");
    live.stop();
}

/// The server's index of a project is where the companion computes it (`server_index::key`, the pinned server's
/// own way), and removing the project deletes it once the server closed the project; the history stays.
#[test]
fn removing_a_project_deletes_the_index_the_pinned_server_built() {
    let binary = common::test_server();
    let dir = TempDir::new("index-remove");
    let root = common::fixture(&dir.path().join("fx"));
    let live = Live::start(&binary, dir.path(), &root);
    live.wait_idle();
    let server_home = Layout::for_home(dir.path()).server_home();
    let index = devtabd::server_index::dir(&server_home, &root);
    // The server opens its database while it opens the project, before it answers.
    assert!(
        index.join("index.redb").is_file(),
        "no index at {}: {:?}",
        index.display(),
        std::fs::read_dir(devtabd::server_index::root(&server_home))
            .map(|d| d.flatten().map(|e| e.file_name()).collect::<Vec<_>>())
    );
    let answer = devtabd::admin::handle(
        &live.sup,
        &AdminRequest::Remove {
            project: PROJECT.into(),
            profile: None,
        },
        &devtabd::admin::AdminCaller::default(),
        &devtabd::confirm::UnavailableConfirmer,
    );
    assert!(
        matches!(
            answer,
            devtab_companion_api::admin::AdminResponse::Ok { .. }
        ),
        "{answer:?}"
    );
    assert!(!index.exists(), "the server's index is still there");
    assert!(
        !devtabd::snapshots::purge::server_history_dirs(&server_home, &root).is_empty(),
        "the server's history went with the project"
    );
    live.stop();
}

#[test]
fn a_batch_of_more_than_400_paths_is_topped_up_and_a_purge_empties_the_history() {
    let binary = common::test_server();
    let dir = TempDir::new("history-topup");
    let root = common::fixture(&dir.path().join("fx"));
    let mut live = Live::start(&binary, dir.path(), &root);
    live.wait_idle();
    // 700 files at once: whatever batches the server makes, every file has a point — the server's for the first
    // 400 of a batch (its limit is 500), the companion's beyond.
    std::fs::create_dir_all(root.join("gen")).unwrap();
    let names: Vec<String> = (0..700).map(|i| format!("gen/f{i:03}.txt")).collect();
    for n in &names {
        std::fs::write(root.join(n), format!("{n}\n")).unwrap();
    }
    let deadline = Instant::now() + LIMIT;
    let mut companion;
    loop {
        let mut with_point = std::collections::HashSet::new();
        let mut cursor: Option<String> = None;
        companion = 0;
        loop {
            let page = live.result(
                "history.project",
                json!({"project": PROJECT, "cursor": cursor, "limit": 500}),
            );
            for p in page["points"].as_array().unwrap() {
                with_point.insert(p["path"].as_str().unwrap().to_owned());
                if p["source"] == "companion" && p["label"] == "External change" {
                    companion += 1;
                }
            }
            match page["next"].as_str() {
                Some(next) => cursor = Some(next.to_owned()),
                None => break,
            }
        }
        let missing: Vec<&String> = names.iter().filter(|n| !with_point.contains(*n)).collect();
        if missing.is_empty() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "{} files without a point, e.g. {:?}",
            missing.len(),
            missing.first()
        );
        std::thread::sleep(Duration::from_millis(500));
    }
    eprintln!("top-up: {companion} copies of the companion among 700 new files");
    // A purge: the project's folders are emptied, the server opens the project again.
    live.wait_idle();
    let layout = Layout::for_home(dir.path());
    let answer = devtabd::admin::handle(
        &live.sup,
        &AdminRequest::HistoryPurge {
            project: PROJECT.into(),
            yes: true,
            tty: false,
        },
        &devtabd::admin::AdminCaller::default(),
        &devtabd::confirm::UnavailableConfirmer,
    );
    assert!(
        matches!(
            answer,
            devtab_companion_api::admin::AdminResponse::Ok { .. }
        ),
        "{answer:?}"
    );
    assert!(!layout.snapshots().join(PROJECT).exists());
    let deadline = Instant::now() + LIMIT;
    while live.sup.project_state(PROJECT) != ProjectRunState::Open {
        assert!(
            Instant::now() < deadline,
            "the project was not opened again"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let history = devtabd::snapshots::purge::server_history_dirs(&layout.server_home(), &root);
    for d in &history {
        let index = d.join("index.jsonl");
        assert!(
            std::fs::read(&index).map_or(true, |b| b.is_empty()),
            "the server's index is not empty"
        );
        assert!(
            std::fs::read_dir(d.join("blobs")).map_or(true, |mut e| e.next().is_none()),
            "the server's contents are not empty"
        );
    }
    let page = live.result("history.project", json!({"project": PROJECT}));
    assert!(page["points"].as_array().unwrap().is_empty(), "{page}");
    // The project is open: reading works.
    assert_eq!(
        live.result(
            "file.read",
            json!({"project": PROJECT, "path": "docs/readme.md"})
        )["text"],
        "# Readme\n\nPlain text for the tree.\nsecond commit\n"
    );
    live.stop();
}

/// Each point's `content` against what `history.content` and `history.restore` answer for it, with the pinned
/// server: its snapshots, the companion's copies with and without content, commits holding the file and the commit
/// that deleted one (the commit's folder, as the server lists it, does not have the file).
#[test]
fn every_point_says_whether_its_text_is_kept_as_the_pinned_server_answers() {
    let binary = common::test_server();
    let dir = TempDir::new("history-content");
    let root = common::fixture(&dir.path().join("fx"));
    common::git_ok(&root, &["rm", "-q", "latin1.txt"]);
    common::git_ok(
        &root,
        &["commit", "-q", "--no-verify", "-m", "Remove latin1.txt"],
    );
    std::fs::write(root.join("r.txt"), "v1\n").unwrap();
    std::fs::write(root.join("w.txt"), "will go\n").unwrap();
    let mut live = Live::start(&binary, dir.path(), &root);
    live.wait_idle();
    // A snapshot of the server's: r.txt changed on disk.
    std::thread::sleep(Duration::from_millis(1200));
    std::fs::write(root.join("r.txt"), "v2\n").unwrap();
    live.wait_feed("r.txt", |f| f.iter().any(|p| p.0 == "server"));
    // A point without content: "Before create".
    live.result(
        "file.create",
        json!({"project": PROJECT, "path": "notes/new.txt", "text": "new\n"}),
    );
    // w.txt gone while the companion was stopped: "Deleted while away".
    live.wait_idle();
    live.stop();
    std::thread::sleep(Duration::from_millis(1200));
    std::fs::remove_file(root.join("w.txt")).unwrap();
    let mut live = Live::start(&binary, dir.path(), &root);
    live.wait_idle();
    live.wait_feed("w.txt", |f| f.iter().any(|p| p.1 == "Deleted while away"));

    let mut seen = std::collections::BTreeSet::new();
    let mut agree = |live: &mut Live, point: &Value, path: &str| {
        let content = point["content"].as_bool().expect("content is a boolean");
        let read = live.call(
            "history.content",
            json!({"project": PROJECT, "point": point["point"]}),
        );
        assert_eq!(
            read["type"] == "result",
            content,
            "{path}: {point} and history.content: {read}"
        );
        if !content {
            assert_eq!(read["error"]["code"], "not-found", "{path}: {read}");
        }
        seen.insert((point["source"].as_str().unwrap().to_owned(), content));
    };
    let project = live.result("history.project", json!({"project": PROJECT}));
    for p in project["points"].as_array().unwrap() {
        agree(&mut live, p, p["path"].as_str().unwrap());
    }
    assert!(
        project["deleted"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d == "w.txt"),
        "{project}"
    );
    let files = [
        "r.txt",
        "notes/new.txt",
        "w.txt",
        "latin1.txt",
        "docs/readme.md",
    ];
    for path in files {
        let points =
            live.result("history.file", json!({"project": PROJECT, "path": path}))["points"]
                .as_array()
                .unwrap()
                .clone();
        assert!(!points.is_empty(), "{path}");
        for p in &points {
            agree(&mut live, p, path);
        }
        for p in &points {
            let current = root
                .join(path)
                .is_file()
                .then(|| text_hash(&std::fs::read_to_string(root.join(path)).unwrap()));
            let r = live.call(
                "history.restore",
                json!({"project": PROJECT, "path": path, "point": p["point"], "currentHash": current}),
            );
            assert_eq!(
                r["type"] == "result",
                p["content"] == true,
                "{path}: {p} and history.restore: {r}"
            );
            if p["content"] != true {
                assert_eq!(r["error"]["code"], "not-found", "{path}: {r}");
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
    // The file deleted by a commit came back from the commit before.
    assert!(root.join("latin1.txt").is_file());
    live.stop();
}

/// The term the companion keeps for a project reaches the pinned server's own history: the server prunes it by
/// that term when the companion opens the project again (the server's history on days long past, written into its
/// index the way the server writes it; the server's time is not touched).
#[test]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::format_push_string,
    clippy::similar_names
)] // days of the server's float times
fn the_pinned_server_prunes_its_history_by_the_companion_s_term() {
    const DAY: f64 = 86_400_000.0;
    let binary = common::test_server();
    let dir = TempDir::new("history-keep-server");
    let root = common::fixture(&dir.path().join("fx"));
    let live = Live::start(&binary, dir.path(), &root);
    live.wait_idle();
    let layout = Layout::for_home(dir.path());
    let folders = devtabd::snapshots::purge::server_history_dirs(&layout.server_home(), &root);
    assert_eq!(folders.len(), 1, "{folders:?}");
    let folder = &folders[0];
    let window = devtab_server_client::Window::for_project(PROJECT).unwrap();
    live.sup
        .server
        .invoke(&window, &devtab_server_client::Command::CloseProject)
        .unwrap();
    // Seven versions of a file, one on each of seven days long past.
    let now_day = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as f64
        / DAY)
        .floor();
    let file = root.join("docs/readme.md");
    let mut index = std::fs::read_to_string(folder.join("index.jsonl")).unwrap_or_default();
    for back in 1..=7u32 {
        let text = format!("version {back} days back\n");
        let id = format!("{back:064x}");
        let blob = folder.join("blobs").join(&id[..2]).join(&id);
        std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
        std::fs::write(&blob, &text).unwrap();
        let line = json!({
            "id": id,
            "path": file.to_string_lossy(),
            "timestampMs": (now_day - 10.0 - f64::from(back)) * DAY + 3_600_000.0,
            "label": "Saved",
            "size": text.len(),
            "kind": "snapshot",
        });
        index.push_str(&format!("{line}\n"));
    }
    std::fs::write(folder.join("index.jsonl"), &index).unwrap();
    let days_of = |text: &str| -> std::collections::BTreeSet<i64> {
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                let v: Value = serde_json::from_str(l).unwrap();
                (v["timestampMs"].as_f64().unwrap() / DAY).floor() as i64
            })
            .collect()
    };
    let before = days_of(&index);
    assert!(before.len() >= 7, "{before:?}");
    let expected: std::collections::BTreeSet<i64> = before.iter().rev().take(3).copied().collect();
    // Three working days for this project, then the companion opens it again.
    devtabd::state::lock(&live.sup.config)
        .history
        .projects
        .insert(
            PROJECT.into(),
            devtabd::config::HistoryKeep {
                days: Some(3),
                max_mib: None,
            },
        );
    let entry = devtabd::state::lock(&live.sup.config)
        .project(PROJECT)
        .cloned()
        .unwrap();
    assert_eq!(live.sup.open_project(&entry), ProjectRunState::Open);
    let deadline = Instant::now() + LIMIT;
    loop {
        let now = std::fs::read_to_string(folder.join("index.jsonl")).unwrap_or_default();
        if days_of(&now) == expected {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the server kept the days {:?}, not {expected:?}",
            days_of(&now)
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    live.stop();
}

/// A rename from the page with the pinned server (`file.save` twice, `file.rename`, `file.save`): the file's history
/// with `renames: true` goes on with the old path's points — the copy "Before rename", the server's own points and
/// the commits — and leaves out the server's "Deleted" of the old path, taken after the rename; a point of the old
/// path is restored into the file as it is named now.
#[test]
fn a_page_rename_keeps_the_history_with_the_pinned_server() {
    let binary = common::test_server();
    let dir = TempDir::new("history-rename");
    let root = common::fixture(&dir.path().join("fx"));
    let mut live = Live::start(&binary, dir.path(), &root);
    live.wait_idle();
    let save = |live: &mut Live, path: &str, text: &str| {
        let read = live.result("file.read", json!({"project": PROJECT, "path": path}));
        let r = live.call(
            "file.save",
            json!({"project": PROJECT, "path": path, "baseHash": read["hash"], "text": text}),
        );
        assert_eq!(r["type"], "result", "{r}");
    };
    // Each save is in the server's history before the next one.
    for text in ["v1\n", "v2\n"] {
        save(&mut live, "docs/readme.md", text);
        let deadline = Instant::now() + LIMIT;
        while server_point_with(&live.feed("docs/readme.md"), &mut live, text).is_none() {
            assert!(Instant::now() < deadline, "no server point of {text:?}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let r = live.call(
        "file.rename",
        json!({"project": PROJECT, "from": "docs/readme.md", "to": "notes/readme.md"}),
    );
    assert_eq!(r["type"], "result", "{r}");
    save(&mut live, "notes/readme.md", "v3\n");
    let across = |live: &mut Live| {
        live.result(
            "history.file",
            json!({"project": PROJECT, "path": "notes/readme.md", "renames": true}),
        )
    };
    // The save of the new path in the server's history.
    let deadline = Instant::now() + LIMIT;
    let file = loop {
        let file = across(&mut live);
        let texts: Vec<String> = file["points"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["source"] == "server" && p.get("oldPath").is_none())
            .filter_map(|p| p["point"].as_str().map(|p| live.content(p)))
            .collect();
        if texts.iter().any(|t| t == "v3\n") {
            break file;
        }
        assert!(Instant::now() < deadline, "no server point of v3: {file}");
        std::thread::sleep(Duration::from_millis(100));
    };
    let points = file["points"].as_array().unwrap();
    let junction = &file["renames"][0];
    assert_eq!(file["renames"].as_array().unwrap().len(), 1, "{file}");
    assert_eq!(
        (&junction["from"], &junction["to"]),
        (&json!("docs/readme.md"), &json!("notes/readme.md"))
    );
    let at = junction["timeMs"].as_u64().unwrap();
    let old: Vec<&Value> = points
        .iter()
        .filter(|p| p["oldPath"] == "docs/readme.md")
        .collect();
    // Newer points first, all at or after the rename; then the old path's, all at or before it.
    let split = points
        .iter()
        .position(|p| p.get("oldPath").is_some())
        .unwrap();
    assert!(points[..split].iter().all(|p| p.get("oldPath").is_none()));
    assert!(
        points[..split]
            .iter()
            .all(|p| p["timeMs"].as_u64().unwrap() >= at)
    );
    assert!(old.iter().all(|p| p["timeMs"].as_u64().unwrap() <= at));
    assert_eq!(old.len(), points.len() - split, "{file}");
    // The copy before the rename holds v2; the server's points of the old path hold v1 and v2; its commits come too.
    let before_rename = old
        .iter()
        .find(|p| p["source"] == "companion" && p["label"] == "Before rename")
        .unwrap_or_else(|| panic!("no copy before the rename: {file}"));
    assert_eq!(
        live.content(before_rename["point"].as_str().unwrap()),
        "v2\n"
    );
    let mut old_server: Vec<String> = old
        .iter()
        .filter(|p| p["source"] == "server")
        .map(|p| live.content(p["point"].as_str().unwrap()))
        .collect();
    old_server.sort();
    old_server.dedup();
    assert!(
        old_server.contains(&"v1\n".to_owned()) && old_server.contains(&"v2\n".to_owned()),
        "{old_server:?}"
    );
    assert!(old.iter().any(|p| p["source"] == "commit"), "{file}");
    // The server's "Deleted" of the old path is not the file's.
    assert!(old.iter().all(|p| p["label"] != "Deleted"), "{file}");
    // Whether the server noted the new path when its watcher saw it (not relied on).
    let noted = points[..split]
        .iter()
        .any(|p| p["source"] == "server" && p["label"] == "External change");
    eprintln!("the server noted the renamed path as an External change: {noted}");
    // A version of the old path goes back into the file as it is named now; the old path is not made again.
    let v1 = old
        .iter()
        .filter(|p| p["source"] == "server")
        .find(|p| live.content(p["point"].as_str().unwrap()) == "v1\n")
        .unwrap()["point"]
        .as_str()
        .unwrap()
        .to_owned();
    let r = live.restore("notes/readme.md", &v1, &text_hash("v3\n"));
    assert_eq!(r["type"], "result", "{r}");
    assert_eq!(
        std::fs::read_to_string(root.join("notes/readme.md")).unwrap(),
        "v1\n"
    );
    assert!(!root.join("docs/readme.md").exists());
    assert_eq!(
        live.content(r["result"]["before"].as_str().unwrap()),
        "v3\n"
    );
    live.stop();
}
