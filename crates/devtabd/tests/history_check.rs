//! The check of a project's whole folder against what the companion last saw of it (`snapshots::check`), with the
//! companion's own watching (`[history] watch = "own"`): when the watching starts, after events were lost or too many
//! paths waited, after a burst, every hour. Checks are queued as the supervisor queues them and run on the test's
//! thread (`Supervisor::run_history_jobs`); batches are fed by hand; time is the supervisor's manual clock.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines
)] // test code

mod common;

use common::{Harness, PROJECT};
use devtab_companion_api::admin::HistoryWatch;
use devtab_companion_api::methods::GapCause as ApiGapCause;
use devtabd::clock::Clock as _;
use devtabd::snapshots::check::{CHECK_EVERY_MS, CheckWhy};
use devtabd::snapshots::report::GapCause;
use devtabd::snapshots::store::Point;
use devtabd::snapshots::watch::{FILE_GAP_MS, PENDING_MAX};
use devtabd::snapshots::worker::Job;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;

/// A supervisor whose history is the companion's own watching, its clock moved to the machine's time (ten seconds on):
/// the files' times, which the check compares, are the machine's.
fn own(label: &str) -> Harness {
    let h = Harness::with_config(label, |c| c.history.watch = HistoryWatch::Own);
    let machine = u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    h.clock.advance(machine + 10_000 - now(&h));
    h
}

fn now(h: &Harness) -> u64 {
    h.clock.now_ms()
}

fn write(h: &Harness, rel: &str, text: &str) {
    let path = h.root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn check(h: &Harness, why: CheckWhy) {
    assert!(h.sup.history_jobs.push(Job::Check(PROJECT.into(), why)));
    h.sup.run_history_jobs();
}

fn points(h: &Harness) -> Vec<Point> {
    h.sup.snapshots.points(PROJECT)
}

fn of(h: &Harness, rel: &str) -> Vec<Point> {
    points(h).into_iter().filter(|p| p.path == rel).collect()
}

fn feed(h: &Harness, modified: &[&str], rescan: bool) {
    let batch = devtab_watch::Batch {
        modified: modified.iter().map(|r| h.root.join(r)).collect(),
        rescan,
        ..devtab_watch::Batch::default()
    };
    h.sup.history.watched(&h.sup, PROJECT, &batch);
}

#[cfg(unix)]
fn mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// The first walk: the index is filled, no point is kept.
fn first_walk(h: &Harness) {
    check(h, CheckWhy::Start(GapCause::Unknown));
    assert!(points(h).is_empty(), "{:?}", points(h));
}

#[test]
fn the_first_walk_fills_the_index_and_keeps_no_point() {
    let h = own("chk-first");
    first_walk(&h);
    h.sup.history.keep_index(now(&h));
    let file = h
        .sup
        .layout
        .snapshots()
        .join(PROJECT)
        .join(devtabd::snapshots::tree::TREE_FILE);
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let names: Vec<&String> = v["files"].as_object().unwrap().keys().collect();
    // The walk's rules: no `.git`, nothing ignored (`build/`, `.env`), no built-in name; a link is no file.
    assert!(names.iter().any(|n| *n == "src/app.txt"), "{names:?}");
    assert!(names.iter().any(|n| *n == "image.bin"));
    for left in [".env", "build/out.txt", "link-in", ".git/config"] {
        assert!(!names.iter().any(|n| *n == left), "{left}: {names:?}");
    }
    // No hash: nothing was read.
    assert!(v["files"]["src/app.txt"].get("h").is_none());
    let watched: serde_json::Value = serde_json::from_slice(
        &std::fs::read(h.sup.layout.snapshots().join(PROJECT).join("watch.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(watched["complete"], true);
    assert_eq!(watched["checkedMs"], now(&h));
    assert!(h.sup.history.known(PROJECT).gaps.is_empty());
}

#[test]
fn at_start_changed_new_and_gone_files_are_while_away_in_one_group_with_a_gap_as_before() {
    let h = own("chk-start");
    first_walk(&h);
    h.sup.history.watching(PROJECT, now(&h));
    let seen = now(&h);
    // While nothing watched.
    h.clock.advance(60_000);
    write(&h, "docs/readme.md", "changed while away\n");
    write(&h, "fresh.txt", "new while away\n");
    std::fs::remove_file(h.root.join("crlf.txt")).unwrap();
    check(&h, CheckWhy::Start(GapCause::Stopped));
    let p = points(&h);
    let mut got: Vec<(&str, &str, &str)> = p
        .iter()
        .map(|p| (p.path.as_str(), p.label.as_str(), p.method.as_str()))
        .collect();
    got.sort_unstable();
    assert_eq!(
        got,
        [
            ("crlf.txt", "Deleted while away", "reconcile"),
            ("docs/readme.md", "Changed while away", "reconcile"),
            ("fresh.txt", "Changed while away", "reconcile"),
        ]
    );
    assert!(
        p.iter()
            .all(|x| x.group.as_deref() == Some("Changed while away") && x.time_ms == p[0].time_ms)
    );
    let known = h.sup.history.known(PROJECT);
    assert_eq!(known.gaps.len(), 1);
    let gap = &known.gaps[0];
    assert_eq!(
        (gap.from, gap.to, gap.paths, gap.known_cause()),
        (seen, now(&h), 3, None)
    );
    assert_eq!(known.seen_ms, Some(now(&h)));
    let report = h.sup.history_report.file();
    let day = report.projects[PROJECT].values().next().unwrap();
    assert_eq!(day.gaps["stopped"].paths, 3);
}

#[cfg(unix)]
#[test]
fn a_file_with_its_size_and_time_unchanged_is_not_read() {
    let h = own("chk-not-read");
    write(&h, "w/old.txt", "old\n");
    // An old modification time: far from the index's write.
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    std::fs::File::options()
        .write(true)
        .open(h.root.join("w/old.txt"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    first_walk(&h);
    h.sup.history.keep_index(now(&h));
    h.clock.advance(60_000);
    mode(&h.root.join("w/old.txt"), 0o000);
    check(&h, CheckWhy::Hourly);
    // Not opened: no try to read it again, nothing failed, no point.
    let c = h.sup.history.watch().counts(PROJECT, now(&h));
    assert_eq!((c.failed, c.kept), (0, 0), "{c:?}");
    assert!(points(&h).is_empty());
    mode(&h.root.join("w/old.txt"), 0o600);
}

#[test]
fn a_file_changed_within_two_seconds_of_the_index_s_write_is_read_again() {
    let h = own("chk-racy");
    let past = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(now(&h) - 500);
    write(&h, "w/racy.txt", "first\n");
    let set = |when| {
        std::fs::File::options()
            .write(true)
            .open(h.root.join("w/racy.txt"))
            .unwrap()
            .set_modified(when)
            .unwrap();
    };
    set(past);
    first_walk(&h);
    h.sup.history.keep_index(now(&h));
    // Changed with the same size and the same time, as within the clock's step.
    write(&h, "w/racy.txt", "other\n");
    set(past);
    h.clock.advance(60_000);
    check(&h, CheckWhy::Hourly);
    let p = of(&h, "w/racy.txt");
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].label, "External change");
}

#[test]
fn without_an_index_the_start_reconciles_as_before() {
    let h = own("chk-no-index");
    // Watched once before, by an earlier version: no index.
    h.sup.history.watching(PROJECT, now(&h) - 60_000);
    let seen = h.sup.history.known(PROJECT).seen_ms;
    let readme = h.root.join("docs/readme.md");
    h.server.set_answer(move |c| match c {
        devtab_server_client::Command::VcsStatus => {
            Ok(serde_json::json!([{"path": readme, "unstaged": "modified"}]))
        }
        other => common::FakeServer::default_answer(other),
    });
    write(&h, "docs/readme.md", "changed while away\n");
    check(&h, CheckWhy::Start(GapCause::Stopped));
    // The walk keeps nothing; the reconciliation after a stop runs when the project opens.
    assert!(points(&h).is_empty());
    h.sup
        .history
        .opened(&h.sup, PROJECT, devtabd::snapshots::Opened::Start, seen);
    let p = of(&h, "docs/readme.md");
    assert_eq!(p.len(), 1);
    assert_eq!(
        (p[0].label.as_str(), p[0].method.as_str()),
        ("Changed while away", "reconcile")
    );
    assert_eq!(h.sup.history.known(PROJECT).gaps.len(), 1);
}

#[test]
fn a_check_for_lost_events_records_external_changes_and_a_gap_with_its_cause() {
    let h = own("chk-lost");
    first_walk(&h);
    let checked = now(&h);
    h.clock.advance(30_000);
    write(&h, "docs/readme.md", "no event came\n");
    std::fs::remove_file(h.root.join("bom.txt")).unwrap();
    // The watcher says events were lost: a batch without paths.
    feed(&h, &[], true);
    h.sup.run_history_jobs();
    let mut got: Vec<(String, String, String)> = points(&h)
        .into_iter()
        .map(|p| (p.path, p.label, p.method))
        .collect();
    got.sort();
    assert_eq!(
        got,
        [
            ("bom.txt".into(), "Deleted".into(), "check".into()),
            (
                "docs/readme.md".into(),
                "External change".into(),
                "check".into()
            ),
        ]
    );
    let gaps = h.sup.history.known(PROJECT).gaps;
    assert_eq!(gaps.len(), 1);
    assert_eq!(
        (
            gaps[0].from,
            gaps[0].to,
            gaps[0].paths,
            gaps[0].known_cause()
        ),
        (checked, now(&h), 2, Some(ApiGapCause::LostEvents))
    );
    let report = h.sup.history_report.file();
    let day = report.projects[PROJECT].values().next().unwrap();
    assert_eq!((day.lost_events.count, day.lost_events.paths), (1, 2));
    // Lost again with nothing changed: a gap all the same — the system said so.
    h.clock.advance(1_000);
    feed(&h, &[], true);
    h.sup.run_history_jobs();
    let gaps = h.sup.history.known(PROJECT).gaps;
    assert_eq!(gaps.len(), 2);
    assert_eq!(gaps[1].paths, 0);
    assert_eq!(gaps[1].from, gaps[0].to);
}

#[test]
fn the_last_check_says_what_it_found() {
    use devtabd::snapshots::watch::LastCheck;
    let h = own("chk-last");
    assert_eq!(h.sup.history.watch().last_check(PROJECT), None);
    first_walk(&h);
    // A first walk only filled the index: nothing to say it found.
    assert_eq!(
        h.sup.history.watch().last_check(PROJECT),
        Some(LastCheck {
            at_ms: now(&h),
            found: None,
            at_start: true,
        })
    );
    h.clock.advance(30_000);
    write(&h, "docs/readme.md", "no event came\n");
    feed(&h, &[], true);
    h.sup.run_history_jobs();
    assert_eq!(
        h.sup.history.watch().last_check(PROJECT),
        Some(LastCheck {
            at_ms: now(&h),
            found: Some(1),
            at_start: false,
        })
    );
    h.clock.advance(CHECK_EVERY_MS);
    h.sup.run_history_jobs();
    assert_eq!(
        h.sup.history.watch().last_check(PROJECT),
        Some(LastCheck {
            at_ms: now(&h),
            found: Some(0),
            at_start: false,
        })
    );
}

#[test]
fn too_many_waiting_paths_are_forgotten_for_a_check_that_finds_every_change() {
    let h = own("chk-pending");
    first_walk(&h);
    h.clock.advance(10_000);
    write(&h, "docs/readme.md", "changed\n");
    write(&h, "src/new.txt", "changed too\n");
    let names: Vec<String> = (0..=PENDING_MAX)
        .map(|i| format!("nothing/{i}.txt"))
        .collect();
    let mut all: Vec<&str> = names.iter().map(String::as_str).collect();
    all.push("docs/readme.md");
    feed(&h, &all, false);
    assert_eq!(h.sup.history.watch().waiting(PROJECT), 0);
    assert!(h.sup.history.watch().rescan_due(PROJECT));
    h.sup.run_history_jobs();
    for rel in ["docs/readme.md", "src/new.txt"] {
        assert_eq!(of(&h, rel).len(), 1, "{rel}");
    }
    let gaps = h.sup.history.known(PROJECT).gaps;
    assert_eq!(
        gaps.last().unwrap().known_cause(),
        Some(ApiGapCause::LostEvents)
    );
}

#[test]
fn a_check_after_a_burst_that_found_nothing_keeps_no_gap() {
    let h = own("chk-burst");
    first_walk(&h);
    h.clock.advance(10_000);
    let rels: Vec<String> = (0..600).map(|i| format!("burst/f{i:03}.txt")).collect();
    for r in &rels {
        write(&h, r, r);
    }
    let all: Vec<&str> = rels.iter().map(String::as_str).collect();
    // Two cuts of one stream, then quiet.
    let half = all.len() / 2;
    let batch = |paths: &[&str], continued| devtab_watch::Batch {
        created: paths.iter().map(|r| h.root.join(r)).collect(),
        continued,
        ..devtab_watch::Batch::default()
    };
    h.sup
        .history
        .watched(&h.sup, PROJECT, &batch(&all[..half], true));
    h.sup
        .history
        .watched(&h.sup, PROJECT, &batch(&all[half..], false));
    h.sup.run_history_jobs();
    assert_eq!(points(&h).len(), 600);
    let checked_before = checked_ms(&h);
    // Not quiet long enough yet: no check.
    h.clock.advance(1_000);
    h.sup.run_history_jobs();
    assert_eq!(checked_ms(&h), checked_before);
    h.clock.advance(1_000);
    h.sup.run_history_jobs();
    assert_eq!(checked_ms(&h), Some(now(&h)));
    assert_eq!(points(&h).len(), 600);
    assert!(h.sup.history.known(PROJECT).gaps.is_empty());
}

fn checked_ms(h: &Harness) -> Option<u64> {
    let file = h.sup.layout.snapshots().join(PROJECT).join("watch.json");
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    v["checkedMs"].as_u64()
}

#[test]
fn the_hourly_check_runs_by_the_clock_and_not_after_another_check() {
    let h = own("chk-hourly");
    first_walk(&h);
    let first = checked_ms(&h);
    h.clock.advance(CHECK_EVERY_MS - 1);
    h.sup.run_history_jobs();
    assert_eq!(checked_ms(&h), first);
    // Another check within the hour moves the next one.
    feed(&h, &[], true);
    h.sup.run_history_jobs();
    let lost = checked_ms(&h);
    assert_eq!(lost, Some(now(&h)));
    h.clock.advance(2);
    h.sup.run_history_jobs();
    assert_eq!(checked_ms(&h), lost);
    h.clock.advance(CHECK_EVERY_MS);
    write(&h, "docs/readme.md", "found by the hour\n");
    h.sup.run_history_jobs();
    assert_eq!(checked_ms(&h), Some(now(&h)));
    let p = of(&h, "docs/readme.md");
    assert_eq!((p.len(), p[0].method.as_str()), (1, "check"));
    // It found something no event reported: a gap of lost events.
    assert_eq!(
        h.sup
            .history
            .known(PROJECT)
            .gaps
            .last()
            .unwrap()
            .known_cause(),
        Some(ApiGapCause::LostEvents)
    );
}

#[test]
fn after_a_sleep_the_check_runs_at_once_and_once() {
    let h = own("chk-sleep");
    first_walk(&h);
    let writes = h.sup.snapshots.index_writes();
    // The wall clock jumps three hours (the machine slept); the awake clock does not.
    h.clock.advance_asleep(3 * CHECK_EVERY_MS);
    h.sup.run_history_jobs();
    assert_eq!(checked_ms(&h), Some(now(&h)));
    let after = checked_ms(&h);
    h.sup.run_history_jobs();
    h.sup.run_history_jobs();
    assert_eq!(checked_ms(&h), after);
    assert_eq!(h.sup.snapshots.index_writes(), writes);
}

#[test]
fn the_watching_mark_is_written_for_projects_whose_watcher_runs() {
    let h = own("chk-seen");
    h.sup.history_watching();
    assert_eq!(h.sup.history.known(PROJECT).seen_ms, None);
    h.sup.history.sync_watching(&h.sup);
    h.clock.advance(5_000);
    h.sup.history_watching();
    assert_eq!(h.sup.history.known(PROJECT).seen_ms, Some(now(&h)));
    // Back to the server's history: the watcher stops, and the mark is the server's again (open projects).
    devtabd::state::lock(&h.sup.config).history.watch = HistoryWatch::Server;
    h.sup.history.sync_watching(&h.sup);
    let stopped = h.sup.history.known(PROJECT).seen_ms;
    h.clock.advance(5_000);
    h.sup.history_watching();
    assert_eq!(h.sup.history.known(PROJECT).seen_ms, stopped);
}

/// The invariant of the watching, with the page's saves among changes made outside: after every step, each file the
/// test changed that git does not hold as it is has a latest point holding exactly its bytes; and every state a step
/// left — written outside, saved from the page, renamed in — has exactly one point after the change ("External
/// change" or "Saved"), every file that went exactly one "Deleted".
#[test]
fn every_changed_file_s_latest_point_holds_its_bytes() {
    let h = own("chk-invariant");
    {
        let mut config = devtabd::state::lock(&h.sup.config);
        config.projects[0].class = devtab_companion_api::methods::ProjectClass::Mine;
        config.limits.min_save_interval_ms = 0;
    }
    first_walk(&h);
    let sha = devtabd::snapshots::blob::sha256_hex;
    // (path, content) of each state a step left, and each path a step took a file from.
    let mut left_states: Vec<(String, String)> = Vec::new();
    let mut gone: Vec<String> = Vec::new();
    let mut seed: u64 = 0x5eed_1234;
    let mut next = |n: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    let names: Vec<String> = (0..12).map(|i| format!("inv/f{i:02}.txt")).collect();
    let mut touched: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for step in 0..200u64 {
        let a = &names[usize::try_from(next(names.len() as u64)).unwrap()];
        let b = &names[usize::try_from(next(names.len() as u64)).unwrap()];
        let (pa, pb) = (h.root.join(a), h.root.join(b));
        let mut batch_paths: Vec<PathBuf> = Vec::new();
        match next(6) {
            0 | 1 => {
                let text = format!("{a} at step {step}\n");
                std::fs::create_dir_all(pa.parent().unwrap()).unwrap();
                std::fs::write(&pa, &text).unwrap();
                batch_paths.push(pa);
                touched.insert(a.clone());
                left_states.push((a.clone(), sha(text.as_bytes())));
            }
            2 => {
                if std::fs::remove_file(&pa).is_ok() {
                    gone.push(a.clone());
                }
                batch_paths.push(pa);
            }
            3 if pa.exists() && a != b => {
                // A file at `b` is replaced: a change there, not a deletion.
                let bytes = std::fs::read(&pa).unwrap();
                std::fs::rename(&pa, &pb).unwrap();
                batch_paths.push(pa);
                batch_paths.push(pb);
                touched.insert(b.clone());
                gone.push(a.clone());
                left_states.push((b.clone(), sha(&bytes)));
            }
            4 if pa.exists() => {
                // Saved from the page; the watcher reports the write as it reports any.
                let old = String::from_utf8(std::fs::read(&pa).unwrap()).unwrap();
                let text = format!("{a} saved by the page at step {step}\n");
                let saved = h.call(
                    "file.save",
                    serde_json::json!({"project": PROJECT, "path": a, "baseHash": devtabd::api::text_hash(&old), "text": text}),
                );
                assert!(
                    matches!(
                        saved,
                        devtab_companion_api::envelope::ServerFrame::Result { .. }
                    ),
                    "step {step}: {saved:?}"
                );
                batch_paths.push(pa);
                touched.insert(a.clone());
                left_states.push((a.clone(), sha(text.as_bytes())));
            }
            _ => {
                // Nothing to add before the first file: then git says so and nothing happens.
                let _ = common::plain_git(&h.root, &["add", "-A", "inv"]);
                // The fixture's hook refuses every commit: this one runs none.
                let _ = common::plain_git(
                    &h.root,
                    &[
                        "-c",
                        "core.hooksPath=/dev/null",
                        "commit",
                        "-q",
                        "-m",
                        "step",
                    ],
                );
            }
        }
        let batch = devtab_watch::Batch {
            modified: batch_paths,
            ..devtab_watch::Batch::default()
        };
        h.sup.history.watched(&h.sup, PROJECT, &batch);
        h.clock.advance(FILE_GAP_MS);
        h.sup.run_history_jobs();
        let status = common::git_ok(
            &h.root,
            &[
                "status",
                "--porcelain",
                "--untracked-files=all",
                "--",
                "inv",
            ],
        );
        for rel in &touched {
            let path = h.root.join(rel);
            let dirty = status.lines().any(|l| l.ends_with(rel.as_str()));
            if !dirty || !path.exists() {
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            let last = of(&h, rel).into_iter().last();
            assert_eq!(
                last.and_then(|p| p.sha256),
                Some(devtabd::snapshots::blob::sha256_hex(&bytes)),
                "step {step}: {rel}"
            );
        }
    }
    // Every state once, by whoever made it; the page's saves among them.
    let p = points(&h);
    let saved = p.iter().filter(|x| x.label == "Saved").count();
    assert!(saved > 10, "the run saved from the page {saved} times");
    let mut after: Vec<(String, String)> = p
        .iter()
        .filter(|x| x.label == "External change" || x.label == "Saved")
        .map(|x| (x.path.clone(), x.sha256.clone().unwrap_or_default()))
        .collect();
    after.sort();
    left_states.sort();
    assert_eq!(after, left_states);
    let mut deleted: Vec<String> = p
        .iter()
        .filter(|x| x.label == "Deleted")
        .map(|x| x.path.clone())
        .collect();
    deleted.sort();
    gone.sort();
    assert_eq!(deleted, gone);
}
