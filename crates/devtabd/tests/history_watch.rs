//! The companion's own watching with the real watcher and the pinned server (`[history] watch = "own"`, the
//! default): a file changed, a folder moved in and a file deleted outside the page get the companion's own points; a
//! save from the page is recorded once; changes made while the companion was stopped are found by the index; a
//! project the server did not open is watched all the same; the server's points from before the switch are still
//! served, its later ones are not; with `watch = "server"` the companion records as before.
//!
//! The supervisor's clock is the system's, as `devtabd` runs it: the server's points carry the system's time and the
//! cut compares them with the moment the companion's own watching of the project began (`watch.json` `sinceMs`) — a
//! clock of the test's would put every real point of the server after the cut. Every wait polls with the shared
//! patience; "this did not happen" is checked behind a later change that did. The server runs in a process of its own
//! (`common::test_server`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // test code

mod common;

use common::TempDir;
use devtab_companion_api::admin::{HistoryWatch, ProjectWatching};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::methods::{ProjectClass, ProjectRunState, ServerRunState, Via};
use devtab_server_client::setup::ServerEnv;
use devtabd::api::conn::Conn;
use devtabd::api::handle_frame;
use devtabd::clock::{Clock, SystemClock};
use devtabd::config::{Config, ProjectEntry};
use devtabd::server::{ServerApi, ServerManager};
use devtabd::snapshots::store::Point;
use devtabd::state::Supervisor;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

const PROJECT: &str = "p_abcdefgh23";

/// A supervisor as `devtabd` runs it: the real server and its events, the history's worker, the companion's own
/// watching started before the server (`lib::run`).
struct Live {
    sup: Arc<Supervisor>,
    root: PathBuf,
    conn: Arc<Conn>,
    out: Receiver<Vec<u8>>,
    next: u64,
}

impl Live {
    fn start(home: &Path, root: &Path, watch: HistoryWatch) -> Self {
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
            common::stdio_server(&common::test_server(), env, server_log),
            Arc::new(move |window, event| {
                if let Some(sup) = events.get().and_then(Weak::upgrade) {
                    devtabd::api::events::on_server_event(&sup, window.as_deref(), &event);
                }
            }),
        );
        let mut config = Config::default();
        assert_eq!(config.history.watch, HistoryWatch::Own, "the default");
        config.history.watch = watch;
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
        sup.history.sync_watching(&sup);
        manager.start();
        common::wait_until("the server did not start", || {
            sup.server.status().state == ServerRunState::Running
        });
        let (tx, out) = mpsc::sync_channel(4096);
        let conn = Arc::new(Conn::new(1, tx, 900 * 1024, Some(false)));
        let live = Self {
            sup,
            root: root.to_path_buf(),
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

    /// Waits until the server has the project open.
    fn wait_open(&self) {
        common::wait_until("the server did not open the project", || {
            self.sup.project_state(PROJECT) == ProjectRunState::Open
        });
    }

    /// Waits until the server has the project open and the companion took the copies of its uncommitted files
    /// (the fixture's `src/new.txt` is one): nothing later is mistaken for what they kept.
    fn wait_baseline(&self) {
        self.wait_open();
        common::wait_until("no copy of the uncommitted files", || {
            self.own("src/new.txt")
                .iter()
                .any(|p| p.label == "Uncommitted when added")
                && self.sup.history_jobs.idle()
        });
    }

    /// Waits until the project's own watcher runs and its first check of the whole folder ended.
    fn wait_watching(&self) {
        common::wait_until("the project's own watching did not start", || {
            self.sup.history.watch().last_check(PROJECT).is_some() && self.sup.history_jobs.idle()
        });
    }

    /// Stops as `devtab stop` does: notes when the companion stopped watching and writes the index, stops the
    /// watchers and the server.
    fn stop(self) {
        common::wait_until("the history's work did not end", || {
            self.sup.history_jobs.idle()
        });
        self.sup.stopping.store(true, Ordering::SeqCst);
        self.sup.history_watching();
        self.sup.history.watch().stop_all();
        self.sup.server.stop();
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

    /// The points of a file's feed as the page gets them.
    fn feed(&mut self, path: &str) -> Vec<Value> {
        self.result("history.file", json!({"project": PROJECT, "path": path}))["points"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn content(&mut self, point: &str) -> Option<String> {
        let f = self.call(
            "history.content",
            json!({"project": PROJECT, "point": point}),
        );
        f["result"]["text"].as_str().map(str::to_owned)
    }

    /// The companion's own points of a path, oldest first.
    fn own(&self, rel: &str) -> Vec<Point> {
        self.sup
            .snapshots
            .points(PROJECT)
            .into_iter()
            .filter(|p| p.path == rel)
            .collect()
    }

    /// Writes `text` into `rel` outside the page until the companion's own watching kept a point of it: the system's
    /// file events of a watcher just started may begin a moment later. The same bytes again make no second point.
    fn write_until_kept(&self, rel: &str, text: &str) {
        let path = self.root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut written: Option<Instant> = None;
        common::wait_until(&format!("no point of {rel} from the own watching"), || {
            if self.own(rel).iter().any(|p| p.label == "External change") {
                return true;
            }
            if written.is_none_or(|w| w.elapsed() >= Duration::from_secs(2)) {
                std::fs::write(&path, text).unwrap();
                written = Some(Instant::now());
            }
            false
        });
    }

    /// Whether the server's own history has kept a point of `rel` (its index names it).
    fn server_kept(&self, rel: &str) -> bool {
        let name = Path::new(rel).file_name().unwrap().to_string_lossy();
        devtabd::snapshots::purge::server_history_dirs(&self.sup.layout.server_home(), &self.root)
            .iter()
            .any(|d| {
                std::fs::read_to_string(d.join("index.jsonl")).is_ok_and(|t| t.contains(&*name))
            })
    }

    /// When the project's own watching began recording (`sinceMs`).
    fn since(&self) -> u64 {
        self.sup
            .history
            .own_since(&self.sup, PROJECT)
            .expect("the companion's own watching records")
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.sup.history.watch().stop_all();
        self.sup.server.stop();
    }
}

fn source(p: &Value) -> &str {
    p["source"].as_str().unwrap()
}

fn label(p: &Value) -> &str {
    p["label"].as_str().unwrap()
}

#[test]
fn a_file_written_outside_gets_a_point_from_the_companion_s_own_watching() {
    let dir = TempDir::new("hw-outside");
    let root = common::fixture(&dir.path().join("fx"));
    let mut live = Live::start(dir.path(), &root, HistoryWatch::Own);
    live.wait_baseline();
    live.wait_watching();
    live.write_until_kept("src/app.txt", "written outside\n");
    let point = live.own("src/app.txt").pop().unwrap();
    assert_eq!(
        (point.label.as_str(), point.method.as_str()),
        ("External change", "watch")
    );
    // The server keeps its own point of the same change; the page does not get it.
    common::wait_until("the server kept no point of the change", || {
        live.server_kept("src/app.txt")
    });
    let since = live.since();
    let feed = live.feed("src/app.txt");
    let companion: Vec<&Value> = feed
        .iter()
        .filter(|p| source(p) == "companion" && label(p) == "External change")
        .collect();
    assert_eq!(companion.len(), 1, "{feed:?}");
    let point = companion[0]["point"].as_str().unwrap().to_owned();
    assert_eq!(live.content(&point).as_deref(), Some("written outside\n"));
    // Its watching began before the server started: none of the server's points is older.
    assert!(since > 0);
    assert!(feed.iter().all(|p| source(p) != "server"), "{feed:?}");
}

#[test]
fn a_burst_of_700_files_is_one_group_and_every_file_has_a_point() {
    let dir = TempDir::new("hw-burst");
    let root = common::fixture(&dir.path().join("fx"));
    let live = Live::start(dir.path(), &root, HistoryWatch::Own);
    // Not before the copies of the uncommitted files: a burst they meet is "Uncommitted when added".
    live.wait_baseline();
    live.wait_watching();
    // The watching runs (a change of its own seen), then 700 files come into the project at once: a folder made
    // outside it and moved in with one rename, as a checkout or an unpacked archive brings them.
    live.write_until_kept("sentinel.txt", "watching\n");
    let outside = dir.path().join("made-outside");
    std::fs::create_dir_all(outside.join("deep")).unwrap();
    for i in 0..700 {
        let sub = if i % 2 == 0 { "" } else { "deep/" };
        std::fs::write(
            outside.join(format!("{sub}f{i:03}.txt")),
            format!("file {i}\n"),
        )
        .unwrap();
    }
    std::fs::rename(&outside, root.join("burst")).unwrap();
    let rels: Vec<String> = (0..700)
        .map(|i| {
            let sub = if i % 2 == 0 { "" } else { "deep/" };
            format!("burst/{sub}f{i:03}.txt")
        })
        .collect();
    common::wait_until("not every file of the burst has a point", || {
        let points = live.sup.snapshots.points(PROJECT);
        rels.iter().all(|r| points.iter().any(|p| &p.path == r))
    });
    let points: Vec<Point> = live
        .sup
        .snapshots
        .points(PROJECT)
        .into_iter()
        .filter(|p| p.path.starts_with("burst/"))
        .collect();
    assert_eq!(points.len(), 700);
    let odd: Vec<String> = points
        .iter()
        .filter(|p| {
            p.label != "External change"
                || p.method != "watch"
                || p.group.as_deref() != Some("External change")
        })
        .map(|p| {
            format!(
                "{} {} {} {:?} {}",
                p.path, p.label, p.method, p.group, p.time_ms
            )
        })
        .collect();
    assert!(odd.is_empty(), "{} points: {odd:?}", odd.len());
    let times: std::collections::BTreeSet<u64> = points.iter().map(|p| p.time_ms).collect();
    assert_eq!(times.len(), 1, "one group, one time");
}

#[test]
fn a_file_deleted_outside_gets_deleted_and_stays_restorable_from_its_last_version() {
    let dir = TempDir::new("hw-deleted");
    let root = common::fixture(&dir.path().join("fx"));
    let mut live = Live::start(dir.path(), &root, HistoryWatch::Own);
    live.wait_baseline();
    live.wait_watching();
    live.write_until_kept("notes/gone.txt", "the last version\n");
    std::fs::remove_file(root.join("notes/gone.txt")).unwrap();
    common::wait_until("no point Deleted", || {
        live.own("notes/gone.txt")
            .iter()
            .any(|p| p.label == "Deleted")
    });
    let deleted = live.own("notes/gone.txt").pop().unwrap();
    assert_eq!(
        (
            deleted.label.as_str(),
            deleted.kind.as_str(),
            deleted.sha256.as_deref()
        ),
        ("Deleted", "none", None)
    );
    let feed = live.feed("notes/gone.txt");
    let labels: Vec<(&str, &str)> = feed.iter().map(|p| (source(p), label(p))).collect();
    assert_eq!(
        labels,
        [("companion", "Deleted"), ("companion", "External change")],
        "{feed:?}"
    );
    assert_eq!(feed[0]["content"], false);
    let version = feed[1]["point"].as_str().unwrap().to_owned();
    let restored = live.call(
        "history.restore",
        json!({"project": PROJECT, "path": "notes/gone.txt", "point": version, "currentHash": null}),
    );
    assert_eq!(restored["type"], "result", "{restored}");
    assert_eq!(
        std::fs::read_to_string(root.join("notes/gone.txt")).unwrap(),
        "the last version\n"
    );
}

#[test]
fn a_save_from_the_page_is_recorded_once() {
    let dir = TempDir::new("hw-save");
    let root = common::fixture(&dir.path().join("fx"));
    let mut live = Live::start(dir.path(), &root, HistoryWatch::Own);
    live.wait_baseline();
    live.wait_watching();
    live.write_until_kept("sentinel.txt", "watching\n");
    let read = live.result(
        "file.read",
        json!({"project": PROJECT, "path": "docs/readme.md"}),
    );
    let saved = live.call(
        "file.save",
        json!({"project": PROJECT, "path": "docs/readme.md", "baseHash": read["hash"],
               "text": "saved from the page\n"}),
    );
    assert_eq!(saved["type"], "result", "{saved}");
    // The save's own file event has come and gone: a later change outside was recorded after it, and the server kept
    // its own point of the save.
    live.write_until_kept("sentinel-after.txt", "after the save\n");
    common::wait_until("the server kept no point of the save", || {
        live.server_kept("docs/readme.md")
    });
    common::wait_until("the history's work did not end", || {
        live.sup.history_jobs.idle()
    });
    let own: Vec<(String, String)> = live
        .own("docs/readme.md")
        .into_iter()
        .map(|p| (p.label, p.method))
        .collect();
    assert_eq!(
        own,
        [
            ("Before save".to_owned(), "file.save".to_owned()),
            ("Saved".to_owned(), "file.save".to_owned()),
        ]
    );
    let feed = live.feed("docs/readme.md");
    let since = live.since();
    assert!(
        feed.iter().all(|p| label(p) != "External change"),
        "{feed:?}"
    );
    // The server's "Saved" of the same save is later than the switch: not served.
    assert!(
        feed.iter()
            .filter(|p| source(p) == "server")
            .all(|p| p["timeMs"].as_u64().unwrap() < since),
        "{feed:?}"
    );
    let saved: Vec<&Value> = feed.iter().filter(|p| label(p) == "Saved").collect();
    assert_eq!(saved.len(), 1, "{feed:?}");
    assert_eq!(source(saved[0]), "companion");
    let point = saved[0]["point"].as_str().unwrap().to_owned();
    assert_eq!(
        live.content(&point).as_deref(),
        Some("saved from the page\n")
    );
}

#[test]
fn changes_made_while_the_companion_was_stopped_are_found_by_the_index() {
    let dir = TempDir::new("hw-stopped");
    let root = common::fixture(&dir.path().join("fx"));
    let live = Live::start(dir.path(), &root, HistoryWatch::Own);
    live.wait_baseline();
    live.wait_watching();
    live.write_until_kept("sentinel.txt", "watching\n");
    live.stop();
    assert!(
        Layout::for_home(dir.path())
            .snapshots()
            .join(PROJECT)
            .join("tree.json")
            .exists(),
        "the index is written when the companion stops"
    );
    std::fs::write(root.join("src/app.txt"), "changed while stopped\n").unwrap();
    std::fs::remove_file(root.join("bom.txt")).unwrap();
    std::fs::write(root.join("new-while-stopped.txt"), "new\n").unwrap();
    let live = Live::start(dir.path(), &root, HistoryWatch::Own);
    live.wait_watching();
    let away = |rel: &str| -> Vec<String> {
        live.own(rel)
            .into_iter()
            .map(|p| p.label)
            .filter(|l| l.ends_with("while away"))
            .collect()
    };
    assert_eq!(away("src/app.txt"), ["Changed while away"]);
    assert_eq!(away("bom.txt"), ["Deleted while away"]);
    assert_eq!(away("new-while-stopped.txt"), ["Changed while away"]);
    let gaps = live.sup.history.known(PROJECT).gaps;
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert_eq!((gaps[0].paths, gaps[0].known_cause()), (3, None));
}

#[test]
fn a_project_the_server_did_not_open_is_watched_all_the_same() {
    let dir = TempDir::new("hw-not-open");
    let root = common::fixture(&dir.path().join("fx"));
    // A settings layer that changes what the server leaves out: the companion does not open the project (S8).
    std::fs::create_dir_all(root.join(".openidea")).unwrap();
    std::fs::write(
        root.join(".openidea/settings.toml"),
        "[files]\nexclude = [\"build\"]\n",
    )
    .unwrap();
    let live = Live::start(dir.path(), &root, HistoryWatch::Own);
    live.wait_watching();
    common::wait_until("the project was opened", || {
        live.sup.project_state(PROJECT) == ProjectRunState::Error
    });
    assert!(matches!(
        live.sup.history.watch_state(&live.sup, PROJECT),
        ProjectWatching::Events { .. } | ProjectWatching::Polling { .. }
    ));
    live.write_until_kept("src/app.txt", "changed while the server has it closed\n");
    assert_eq!(live.own("src/app.txt").pop().unwrap().method, "watch");
}

#[test]
fn the_server_s_points_from_before_the_switch_are_still_served() {
    let dir = TempDir::new("hw-switch");
    let root = common::fixture(&dir.path().join("fx"));
    let mut live = Live::start(dir.path(), &root, HistoryWatch::Server);
    live.wait_baseline();
    // With the server's history: its point of a change outside.
    let readme = root.join("docs/readme.md");
    let mut written: Option<Instant> = None;
    common::wait_until("the server kept no point of the change", || {
        if live.server_kept("docs/readme.md") {
            return true;
        }
        if written.is_none_or(|w| w.elapsed() >= Duration::from_secs(2)) {
            std::fs::write(&readme, "before the switch\n").unwrap();
            written = Some(Instant::now());
        }
        false
    });
    let before = live.feed("docs/readme.md");
    let server: Vec<String> = before
        .iter()
        .filter(|p| source(p) == "server")
        .map(|p| p["point"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(server.len(), 1, "{before:?}");
    live.sup.history_watch(Some(HistoryWatch::Own)).unwrap();
    live.wait_watching();
    let since = live.since();
    // The change outside after the switch: the companion's point, and the server's point from before still served.
    live.write_until_kept("docs/readme.md", "after the switch\n");
    let feed = live.feed("docs/readme.md");
    let still: Vec<String> = feed
        .iter()
        .filter(|p| source(p) == "server")
        .map(|p| p["point"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(still, server, "{feed:?}");
    assert!(
        feed.iter()
            .filter(|p| source(p) == "server")
            .all(|p| p["timeMs"].as_u64().unwrap() < since)
    );
    assert_eq!(
        live.content(&server[0]).as_deref(),
        Some("before the switch\n")
    );
    assert!(
        feed.iter()
            .any(|p| source(p) == "companion" && label(p) == "External change"),
        "{feed:?}"
    );
}

#[test]
fn with_watch_server_everything_is_as_before() {
    let dir = TempDir::new("hw-server");
    let root = common::fixture(&dir.path().join("fx"));
    let mut live = Live::start(dir.path(), &root, HistoryWatch::Server);
    live.wait_baseline();
    assert_eq!(
        live.sup.history.watch_state(&live.sup, PROJECT),
        ProjectWatching::Server
    );
    assert!(live.sup.history.watch().running(PROJECT).is_none());
    let readme = root.join("docs/readme.md");
    let mut written: Option<Instant> = None;
    common::wait_until("the server kept no point of the change", || {
        if live.server_kept("docs/readme.md") {
            return true;
        }
        if written.is_none_or(|w| w.elapsed() >= Duration::from_secs(2)) {
            std::fs::write(&readme, "with the server's history\n").unwrap();
            written = Some(Instant::now());
        }
        false
    });
    common::wait_until("the history's work did not end", || {
        live.sup.history_jobs.idle()
    });
    let feed = live.feed("docs/readme.md");
    assert!(
        feed.iter()
            .any(|p| source(p) == "server" && label(p) == "External change"),
        "{feed:?}"
    );
    // The companion records nothing of its own for a small change: no watcher, no index, no switch.
    assert!(live.own("docs/readme.md").is_empty());
    assert_eq!(live.sup.history.own_since(&live.sup, PROJECT), None);
    assert!(
        !live
            .sup
            .layout
            .snapshots()
            .join(PROJECT)
            .join("watch.json")
            .exists()
    );
}
