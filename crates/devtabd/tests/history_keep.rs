//! How long and how much local history is kept (`[history]` in config.toml, `devtab history keep`): the hourly
//! retention by the values in effect for each store, open files by those of all projects. The server is a fake that
//! records what it is sent; time is the supervisor's manual clock.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines
)] // test code

mod common;

use common::{Harness, PROJECT};
use devtabd::config::HistoryKeep;
use devtabd::snapshots::store::Before;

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
