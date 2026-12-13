//! The history's report (`history-report.json`, `devtab history report`): working sessions, the gaps by their cause,
//! file events lost and changes kept without their version with the companion's own watching; with the server's
//! history (`watch = "server"`) the batches above 400 and 500 paths with the paths left without a point and the
//! batches dropped by a full queue, counted but no holes. The server is a fake that records what it is sent; time is
//! the supervisor's manual clock; nothing waits.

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
    // The top-up kept the rest from the 401st on: a working session; the batch is counted, and is a hole no more
    // (the companion's own watching, the default, records every path).
    assert_eq!(d.points, 220 - 5);
    let t = h.sup.history_report.tally(None, h.clock.now_ms());
    assert_eq!(
        (t.sessions, t.hole_sessions, t.running_hole_sessions),
        (1, 0, 0)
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
    // Counted, a hole no more: with the companion's own watching a full queue ends in a check of the whole project.
    let t = h.sup.history_report.tally(None, h.clock.now_ms());
    assert_eq!(
        (t.sessions, t.hole_sessions, t.running_hole_sessions),
        (1, 0, 0)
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
    use devtab_companion_api::admin::HistoryWatch;
    let h = Harness::mine_server("report-answer");
    h.sup.history_run_started();
    seen_file(&h, "notes.txt", "0\n");
    let big = files(&h, "many", 501);
    created(&h, &big);
    h.sup.run_history_jobs();
    // All projects: one session; its batch above 500 is counted, and is no hole (no verdict is given).
    let all = report(&h, None, false).unwrap();
    assert_eq!((all.version, all.sessions, all.hole_sessions), (1, 1, 0));
    assert_eq!(
        (all.since.as_str(), all.until.as_str()),
        ("1970-01-01", "1970-01-01")
    );
    assert_eq!(
        (all.rule.window_days, all.watch),
        (90, HistoryWatch::Server)
    );
    assert!(all.changes.recorded > 0);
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
        "lostEvents",
    ] {
        assert_eq!(json["gaps"][cause]["count"], 0, "{cause}");
    }
    assert!(json.get("verdict").is_none(), "{json}");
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
        "0 working sessions since 1970-01-01, 0 with a hole (`devtab history report`)"
    );
    // Twenty working days, one with a change kept without its version for lack of room.
    for day in 0..20 {
        h.sup.history_report.batch(PROJECT, h.clock.now_ms(), 1, 0);
        if day == 0 {
            h.sup.history_report.not_kept(PROJECT, h.clock.now_ms(), 1);
        }
        h.clock.advance(24 * 3600 * 1000);
    }
    let line = doctor(&h);
    assert_eq!(
        line.detail,
        "20 working sessions since 1970-01-01, 1 with a hole (`devtab history report`)"
    );
}

#[test]
fn with_the_own_watching_lost_events_and_a_change_without_its_version_are_holes() {
    use devtab_companion_api::admin::HistoryWatch;
    let h = Harness::with_config("report-own", |c| {
        c.history.watch = HistoryWatch::Own;
        c.projects[0].class = devtab_companion_api::methods::ProjectClass::Mine;
    });
    // The clock at the machine's time: the check compares the files' times.
    let machine = devtabd::clock::SystemClock.now_ms();
    h.clock.advance(machine + 10_000 - h.clock.now_ms());
    assert!(h.sup.history_jobs.push(Job::Check(
        PROJECT.into(),
        devtabd::snapshots::check::CheckWhy::Start(devtabd::snapshots::report::GapCause::Unknown)
    )));
    h.sup.run_history_jobs();
    let day = today(&h);
    assert!(!day.hole(), "a first walk is no hole: {day:?}");
    // The system says it lost events; the check finds the change no event reported.
    h.clock.advance(30_000);
    std::fs::write(h.root.join("docs/readme.md"), "no event came\n").unwrap();
    h.sup.history.watched(
        &h.sup,
        PROJECT,
        &devtab_watch::Batch {
            rescan: true,
            ..devtab_watch::Batch::default()
        },
    );
    h.sup.run_history_jobs();
    let day = today(&h);
    assert_eq!((day.lost_events.count, day.lost_events.paths), (1, 1));
    let t = h.sup.history_report.tally(None, h.clock.now_ms());
    assert_eq!((t.hole_sessions, t.running_hole_sessions), (1, 1));
    // The answer: the cause and the changes, no verdict.
    let all = report(&h, None, false).unwrap();
    assert_eq!(all.gaps.lost_events.count, 1);
    assert_eq!((all.changes.no_room, all.changes.failed), (0, 0));
    assert!(all.changes.recorded >= 1);
}
