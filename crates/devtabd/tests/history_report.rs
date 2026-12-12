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

/// The project's gaps of one cause, over every day kept.
fn gaps(h: &Harness, cause: &str) -> devtabd::snapshots::report::GapCounts {
    h.sup
        .history_report
        .tally(Some(PROJECT), h.clock.now_ms())
        .counts
        .gaps
        .get(cause)
        .copied()
        .unwrap_or_default()
}

/// A file the companion saw as a regular file (through a batch of events), with `text`.
fn seen_file(h: &Harness, rel: &str, text: &str) {
    std::fs::write(h.root.join(rel), text).unwrap();
    created(h, &[rel.to_owned()]);
    h.sup.run_history_jobs();
}

const HOURS_10: u64 = 10 * 3600 * 1000;

#[test]
fn a_stop_and_a_start_count_one_gap_by_its_cause() {
    use devtabd::snapshots::report::RunEnd;
    let h = Harness::mine("report-causes");
    // Opened and watched: a baseline, then a file the companion saw.
    h.sup.open_all();
    h.sup.run_history_jobs();
    seen_file(&h, "notes.txt", "0\n");
    for (i, end, cause) in [
        (1, Some(RunEnd::Stop), "stopped"),
        (2, None, "notStopped"),
        (3, Some(RunEnd::ServerFailed), "serverFailed"),
    ] {
        // What `shutdown` and `fail` do (a kill does neither), the file changes, ten hours later `run` starts again.
        h.sup.history_watching();
        if let Some(end) = end {
            h.sup.history_run_ended(end);
        }
        std::fs::write(h.root.join("notes.txt"), format!("{i}\n")).unwrap();
        h.clock.advance(HOURS_10);
        h.sup.history_run_started();
        h.sup.open_all();
        h.sup.run_history_jobs();
        let g = gaps(&h, cause);
        assert_eq!(
            (g.count, g.with_changes, g.ms, g.longest_ms, g.paths),
            (1, 1, HOURS_10, HOURS_10, 1),
            "{cause}"
        );
    }
    // Three holes on two days (UTC): two working sessions with a hole, none while the companion ran.
    let t = h.sup.history_report.tally(None, h.clock.now_ms());
    assert_eq!(t.hole_sessions, 2);
    assert_eq!(t.running_hole_sessions, 0);
    // The run in the file: the last start, and the starts of each day.
    let file = h.sup.history_report.file();
    assert_eq!(file.run.unwrap().started_ms, h.clock.now_ms());
    assert_eq!(file.starts.values().sum::<u32>(), 3);
    // Started again at once, nothing changed: a gap without changes, not a hole.
    h.sup.history_watching();
    h.sup.history_run_ended(RunEnd::Stop);
    h.clock.advance(1000);
    h.sup.history_run_started();
    h.sup.open_all();
    h.sup.run_history_jobs();
    let g = gaps(&h, "stopped");
    assert_eq!((g.count, g.with_changes), (2, 1));
    assert_eq!(
        h.sup
            .history_report
            .tally(None, h.clock.now_ms())
            .hole_sessions,
        2
    );
}

#[test]
fn a_project_opened_after_a_refusal_counts_its_gap_as_not_open() {
    let h = Harness::mine("report-not-open");
    h.sup.open_all();
    h.sup.run_history_jobs();
    seen_file(&h, "notes.txt", "0\n");
    // A layer that names another term: the project is not opened.
    h.sup.history_watching();
    let layer = h.root.join(".openidea/settings.toml");
    std::fs::create_dir_all(layer.parent().unwrap()).unwrap();
    std::fs::write(&layer, "[files]\nlocalHistoryDays = 1\n").unwrap();
    h.sup.open_all();
    assert_eq!(
        h.sup.project_state(PROJECT),
        devtab_companion_api::methods::ProjectRunState::Error
    );
    // Meanwhile the file changes; the key goes; the minute's work opens the project.
    std::fs::write(h.root.join("notes.txt"), "changed while refused\n").unwrap();
    h.clock.advance(3600 * 1000);
    std::fs::remove_file(&layer).unwrap();
    h.sup.maintain();
    h.sup.run_history_jobs();
    assert_eq!(
        h.sup.project_state(PROJECT),
        devtab_companion_api::methods::ProjectRunState::Open
    );
    let g = gaps(&h, "notOpen");
    assert_eq!((g.count, g.with_changes, g.paths), (1, 1, 1));
    assert_eq!(gaps(&h, "unknown").count, 0);
    let t = h.sup.history_report.tally(None, h.clock.now_ms());
    assert_eq!((t.hole_sessions, t.running_hole_sessions), (1, 1));
}
