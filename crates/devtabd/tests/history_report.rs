//! The history's report (`history-report.json`, `devtab history report`): working sessions, the gaps by their cause,
//! batches above 400 and 500 paths with the paths left without a point, batches dropped by a full queue. The server is
//! a fake that records what it is sent; time is the supervisor's manual clock; nothing waits.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines
)] // test code

mod common;

use common::{Harness, PROJECT};
use devtabd::clock::Clock as _;
use devtabd::snapshots::report::DayCounts;
use devtabd::snapshots::worker::{Job, MAX_QUEUED};
use serde_json::json;

/// A server event of created paths, as the server sends it.
fn created(h: &Harness, rels: &[String]) {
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

/// `n` new text files under `folder`, by their paths relative to the root.
fn files(h: &Harness, folder: &str, n: usize) -> Vec<String> {
    std::fs::create_dir_all(h.root.join(folder)).unwrap();
    (0..n)
        .map(|i| {
            let rel = format!("{folder}/f{i:04}.txt");
            std::fs::write(h.root.join(&rel), format!("{rel}\n")).unwrap();
            rel
        })
        .collect()
}

/// The project's counts of today, summed.
fn today(h: &Harness) -> DayCounts {
    h.sup
        .history_report
        .tally(Some(PROJECT), h.clock.now_ms())
        .counts
}

#[test]
fn a_batch_above_500_is_counted_with_the_paths_left_without_a_point() {
    let h = Harness::mine("report-batches");
    let rels = files(&h, "many", 620);
    // Five of the paths the server does not take are gone before the top-up looks at them.
    for rel in &rels[600..605] {
        std::fs::remove_file(h.root.join(rel)).unwrap();
    }
    created(&h, &rels);
    h.sup.run_history_jobs();
    let d = today(&h);
    assert_eq!(
        (
            d.batches,
            d.over400,
            d.over500,
            d.server_left_out,
            d.without_point
        ),
        (1, 1, 1, 120, 5)
    );
    // The top-up kept the rest from the 401st on: a working session with a hole.
    assert_eq!(d.points, 220 - 5);
    let t = h.sup.history_report.tally(None, h.clock.now_ms());
    assert_eq!(
        (t.sessions, t.hole_sessions, t.running_hole_sessions),
        (1, 1, 1)
    );
    // 450 paths: above 400, not a hole.
    let more = files(&h, "more", 450);
    created(&h, &more);
    h.sup.run_history_jobs();
    let d = today(&h);
    assert_eq!(
        (
            d.batches,
            d.over400,
            d.over500,
            d.server_left_out,
            d.without_point
        ),
        (2, 2, 1, 120, 5)
    );
    // Written with the minute's work: ids and numbers only.
    h.sup.maintain();
    let written = std::fs::read_to_string(h.sup.layout.history_report()).unwrap();
    assert!(
        !written.contains("many/") && !written.contains(".txt"),
        "{written}"
    );
    let file: serde_json::Value = serde_json::from_str(&written).unwrap();
    assert_eq!(file["projects"][PROJECT]["1970-01-01"]["over500"], 1);
}

#[test]
fn a_full_queue_counts_the_dropped_batch() {
    let h = Harness::mine("report-dropped");
    for _ in 0..MAX_QUEUED {
        assert!(h.sup.history_jobs.push(Job::Changed(
            PROJECT.into(),
            devtabd::snapshots::Batch::default()
        )));
    }
    let rels = files(&h, "late", 3);
    created(&h, &rels);
    let d = today(&h);
    assert_eq!((d.batches, d.dropped, d.dropped_paths), (1, 1, 3));
    let t = h.sup.history_report.tally(None, h.clock.now_ms());
    assert_eq!(
        (t.sessions, t.hole_sessions, t.running_hole_sessions),
        (1, 1, 1)
    );
    h.sup.run_history_jobs();
}
