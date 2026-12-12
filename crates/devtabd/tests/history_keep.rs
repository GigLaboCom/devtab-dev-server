//! How long and how much local history is kept (`[history]` in config.toml, `devtab history keep`): the hourly
//! retention by the values in effect for each store, open files by those of all projects; each project's values in
//! the server's settings right before the server opens it, and a project not opened while they cannot be written.
//! The server is a fake that records what it is sent; time is the supervisor's manual clock.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines
)] // test code

mod common;

use common::{FakeServer, Harness, PROJECT};
use devtab_companion_api::methods::{ProjectClass, ProjectRunState, Via};
use devtab_server_client::Command;
use devtabd::config::{HistoryKeep, ProjectEntry};
use devtabd::snapshots::store::Before;
use devtabd::state::lock;
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const DAY: u64 = 24 * 3600 * 1000;

/// A copy of `path` in the store `id`, taken at noon of `day` (UTC).
fn record(h: &Harness, id: &str, path: &str, day: u64) {
    h.sup
        .snapshots
        .record(
            id,
            path,
            "Changed while away",
            "test",
            &Before::Bytes(format!("{path} on day {day}\n").as_bytes()),
            day * DAY + DAY / 2,
        )
        .unwrap();
}

/// The days of the store's points, oldest first.
fn days_of(h: &Harness, id: &str) -> Vec<u64> {
    h.sup
        .snapshots
        .points(id)
        .iter()
        .map(|p| p.time_ms / DAY)
        .collect()
}

#[test]
fn open_files_follow_the_term_for_all_projects() {
    let h = Harness::with_config("hk-files", |c| {
        c.history.days = Some(2);
        c.history.projects.insert(
            PROJECT.into(),
            HistoryKeep {
                days: Some(4),
                max_mib: None,
            },
        );
    });
    let file = h.home().join("notes/todo.md");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "todo\n").unwrap();
    let opened = h.opened(&file);
    let id = opened["id"].as_str().unwrap().to_owned();
    for day in 1..=6 {
        record(&h, &id, "", day);
        record(&h, PROJECT, "src/app.txt", day);
    }
    h.clock.advance(7 * DAY);
    h.sup.maintain();
    // The open file has no term of its own: the one of all projects. The project keeps its own.
    assert_eq!(days_of(&h, &id), [5, 6]);
    assert_eq!(days_of(&h, PROJECT), [3, 4, 5, 6]);
}

/// What the fake server saw in the server's settings at each opening: the project's root, the term and the size.
type Seen = Arc<Mutex<Vec<(String, i64, i64)>>>;

fn watch_openings(h: &Harness) -> Seen {
    let seen: Seen = Arc::default();
    let settings = h.sup.layout.server_home().join("config/settings.toml");
    let record = seen.clone();
    h.server.set_answer(move |command| {
        if let Command::OpenProject { path } = command {
            let table: toml::Table = std::fs::read_to_string(&settings).unwrap().parse().unwrap();
            let files = &table["files"];
            record.lock().unwrap().push((
                path.as_path().to_string_lossy().into_owned(),
                files["localHistoryDays"].as_integer().unwrap(),
                files["localHistoryMaxMb"].as_integer().unwrap(),
            ));
        }
        FakeServer::default_answer(command)
    });
    seen
}

/// A second project, `OTHER`, in a folder of its own.
fn add_other(h: &Harness) -> PathBuf {
    let root = h.dir.path().join("other");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    lock(&h.sup.config).projects.push(ProjectEntry {
        id: OTHER.into(),
        root: root.clone(),
        class: ProjectClass::View,
        via: Via::Terminal,
        added_ms: 0,
        env: devtabd::config::ProjectEnv::default(),
    });
    root
}

const OTHER: &str = "p_k2m4n6p7q2";

#[test]
fn the_server_is_given_each_project_s_term_before_its_opening() {
    let h = Harness::with_config("hk-open", |c| {
        c.history.days = Some(10);
        c.history.projects.insert(
            PROJECT.into(),
            HistoryKeep {
                days: Some(30),
                max_mib: Some(1024),
            },
        );
    });
    let other = add_other(&h);
    let seen = watch_openings(&h);
    h.sup.open_all();
    assert_eq!(
        *seen.lock().unwrap(),
        [
            (h.root.to_string_lossy().into_owned(), 30, 1024),
            (other.to_string_lossy().into_owned(), 10, 512),
        ]
    );
    assert_eq!(h.sup.project_state(PROJECT), ProjectRunState::Open);
    assert_eq!(h.sup.project_state(OTHER), ProjectRunState::Open);
}

#[test]
fn a_project_whose_settings_cannot_be_written_is_not_opened_and_is_tried_again() {
    let h = Harness::new("hk-unwritten");
    let config = h.sup.layout.server_home().join("config");
    let _ = std::fs::remove_dir_all(&config);
    std::fs::write(&config, "not a folder").unwrap();
    let entry = lock(&h.sup.config).project(PROJECT).cloned().unwrap();
    assert_eq!(h.sup.open_project(&entry), ProjectRunState::Error);
    assert!(!h.server.calls().contains(&"open_project".to_owned()));
    let problems = h.result("companion.state", json!({}))["problems"].clone();
    assert!(
        problems.as_array().unwrap().iter().any(|p| {
            let p = p.as_str().unwrap();
            p.contains(PROJECT)
                && p.contains("the server's settings could not be written before opening it")
                && p.contains("tries again within a minute")
        }),
        "{problems}"
    );
    // Still not writable a minute later: tried again, not opened.
    h.sup.maintain();
    assert_eq!(h.sup.project_state(PROJECT), ProjectRunState::Error);
    // Once it can be written, the minute's look opens it.
    std::fs::remove_file(&config).unwrap();
    h.sup.maintain();
    assert_eq!(h.sup.project_state(PROJECT), ProjectRunState::Open);
    let problems = h.result("companion.state", json!({}))["problems"].clone();
    assert_eq!(problems, json!([]), "{problems}");
}
