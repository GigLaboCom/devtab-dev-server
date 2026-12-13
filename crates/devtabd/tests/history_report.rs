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
    let h = Harness::mine_server("report-batches");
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
    let h = Harness::mine_server("report-dropped");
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
    let h = Harness::mine_server("report-causes");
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
    let h = Harness::mine_server("report-not-open");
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

/// The answer of a `devtab history report` request, or its error code.
fn report(
    h: &Harness,
    project: Option<&str>,
    reset: bool,
) -> Result<devtab_companion_api::admin::HistoryReportShown, String> {
    use devtab_companion_api::admin::{AdminRequest, AdminResponse};
    match h.admin_no_tty(
        AdminRequest::HistoryReport {
            project: project.map(str::to_owned),
            reset,
        },
        None,
    ) {
        AdminResponse::Ok { result } => Ok(serde_json::from_value(result).unwrap()),
        other => Err(h.admin_code(&other)),
    }
}

#[test]
fn the_report_answers_for_one_project_and_for_all_and_a_reset_starts_again() {
    use devtab_companion_api::admin::HistoryVerdict;
    let h = Harness::mine_server("report-answer");
    h.sup.history_run_started();
    seen_file(&h, "notes.txt", "0\n");
    let big = files(&h, "many", 501);
    created(&h, &big);
    h.sup.run_history_jobs();
    // All projects: one session with a hole, too little data to decide.
    let all = report(&h, None, false).unwrap();
    assert_eq!((all.version, all.sessions, all.hole_sessions), (1, 1, 1));
    assert_eq!(all.verdict, HistoryVerdict::TooLittleData);
    assert_eq!(
        (all.since.as_str(), all.until.as_str()),
        ("1970-01-01", "1970-01-01")
    );
    assert_eq!(
        (all.rule.min_sessions, all.rule.one_in, all.rule.window_days),
        (20, 20, 90)
    );
    assert_eq!(
        (all.batches.count, all.batches.over500, all.starts),
        (2, 1, 1)
    );
    assert_eq!(all.projects.len(), 1);
    let p = &all.projects[0];
    assert_eq!(p.id, PROJECT);
    assert_eq!(
        p.display_path.as_deref(),
        Some(h.sup.display(&h.root).as_str())
    );
    assert!(!p.removed);
    // One project, by its id and by its folder; the same numbers.
    let one = report(&h, Some(PROJECT), false).unwrap();
    assert_eq!(one.sessions, 1);
    assert_eq!(one.projects.len(), 1);
    let by_folder = report(&h, Some(&h.root.to_string_lossy()), false).unwrap();
    assert_eq!(by_folder, one);
    // Every cause is there, zeros too.
    let json = serde_json::to_value(&all).unwrap();
    for cause in [
        "stopped",
        "notStopped",
        "serverFailed",
        "notOpen",
        "unknown",
        "readded",
    ] {
        assert_eq!(json["gaps"][cause]["count"], 0, "{cause}");
    }
    // No such project; a reset with a project.
    assert_eq!(
        report(&h, Some("p_zzzzzzzzzz"), false).unwrap_err(),
        "not-found"
    );
    assert_eq!(
        report(&h, Some(PROJECT), true).unwrap_err(),
        "invalid-params"
    );
    // A reset: zeros, counting from now, the run kept.
    h.clock.advance(5 * 24 * 3600 * 1000);
    let run = h.sup.history_report.file().run;
    let reset = report(&h, None, true).unwrap();
    assert_eq!(
        (reset.sessions, reset.hole_sessions, reset.starts),
        (0, 0, 0)
    );
    assert_eq!(reset.batches.count, 0);
    assert_eq!(reset.began_ms, h.clock.now_ms());
    assert_eq!(reset.since, "1970-01-06");
    assert_eq!(reset.projects[0].sessions, 0);
    assert_eq!(h.sup.history_report.file().run, run);
    let written: serde_json::Value =
        serde_json::from_slice(&std::fs::read(h.sup.layout.history_report()).unwrap()).unwrap();
    assert!(written.get("projects").is_none(), "{written}");
    assert_eq!(written["sinceMs"], h.clock.now_ms());
    // Journaled: the reset with how many projects' counts went, never a path.
    assert!(h.journal_has_detail(&json!({"projects": 1})));
    let journal = h.journal().join("\n");
    assert!(journal.contains("history-report-reset"), "{journal}");
    assert!(!journal.contains(&*h.root.to_string_lossy()), "{journal}");
}

#[test]
fn doctor_sums_the_report_up_in_one_line() {
    use devtab_companion_api::admin::{AdminRequest, AdminResponse, Check};
    let h = Harness::mine_server("report-doctor");
    let doctor = |h: &Harness| -> Check {
        let AdminResponse::Ok { result } = h.admin_no_tty(AdminRequest::Doctor, None) else {
            panic!("doctor answered no checks");
        };
        let checks: Vec<Check> = serde_json::from_value(result).unwrap();
        let mine: Vec<Check> = checks
            .into_iter()
            .filter(|c| c.name == "history report")
            .collect();
        assert_eq!(mine.len(), 1, "{mine:?}");
        mine[0].clone()
    };
    let line = doctor(&h);
    assert_eq!(line.level, "ok");
    assert_eq!(
        line.detail,
        "0 working sessions since 1970-01-01, 0 with a hole; the condition for the companion's own watcher is not \
         decided: too little data (`devtab history report`)"
    );
    // Twenty working days, one with a batch above 500: one in 20 is not more than one in 20.
    for day in 0..20 {
        let n = if day == 0 { 501 } else { 1 };
        h.sup.history_report.batch(PROJECT, h.clock.now_ms(), n, 0);
        h.clock.advance(24 * 3600 * 1000);
    }
    let line = doctor(&h);
    assert!(
        line.detail
            .starts_with("20 working sessions since 1970-01-01, 1 with a hole;")
            && line.detail.contains("watcher is not met"),
        "{}",
        line.detail
    );
}
