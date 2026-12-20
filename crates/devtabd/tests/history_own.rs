//! The companion's own watching of a project (`[history] watch = "own"`, `snapshots::watch`): batches are fed by hand
//! through the seam (`HistorySource::watched`), as the watcher of the project would hand them over, and the history's
//! work runs on the test's thread (`Supervisor::run_history_jobs`); time is the supervisor's manual clock. Only what
//! happened is checked: the points, their groups, the index, the counts — never how fast.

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
use devtabd::snapshots::store::{Before, Point};
use devtabd::snapshots::watch::{
    AUTOMATIC_RESERVE_BYTES, EARLY_RETENTION_BYTES, FILE_GAP_MS, GROUP_MAX_MS, NO_TEXT_GAP_MS,
    PART_POINTS,
};
use std::path::{Path, PathBuf};

/// A supervisor whose history is the companion's own watching.
fn own(label: &str) -> Harness {
    own_with(label, |_| {})
}

fn own_with(label: &str, change: impl FnOnce(&mut devtabd::config::Config)) -> Harness {
    Harness::with_config(label, |c| {
        c.history.watch = HistoryWatch::Own;
        change(c);
    })
}

/// A batch as the watcher hands it over: absolute paths under the root.
#[derive(Default)]
struct Feed {
    created: Vec<String>,
    modified: Vec<String>,
    removed: Vec<String>,
    continued: bool,
}

fn abs(h: &Harness, rels: &[String]) -> Vec<PathBuf> {
    rels.iter().map(|r| h.root.join(r)).collect()
}

fn feed(h: &Harness, f: Feed) {
    let batch = devtab_watch::Batch {
        created: abs(h, &f.created),
        modified: abs(h, &f.modified),
        removed: abs(h, &f.removed),
        rescan: false,
        continued: f.continued,
    };
    h.sup.history.watched(&h.sup, PROJECT, &batch);
}

fn strings(rels: &[&str]) -> Vec<String> {
    rels.iter().map(|s| (*s).to_owned()).collect()
}

fn modified(h: &Harness, rels: &[&str]) {
    feed(
        h,
        Feed {
            modified: strings(rels),
            ..Feed::default()
        },
    );
    h.sup.run_history_jobs();
}

fn created(h: &Harness, rels: &[&str]) {
    feed(
        h,
        Feed {
            created: strings(rels),
            ..Feed::default()
        },
    );
    h.sup.run_history_jobs();
}

fn removed(h: &Harness, rels: &[&str]) {
    feed(
        h,
        Feed {
            removed: strings(rels),
            ..Feed::default()
        },
    );
    h.sup.run_history_jobs();
}

fn write(h: &Harness, rel: &str, text: &str) {
    let path = h.root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn points(h: &Harness) -> Vec<Point> {
    h.sup.snapshots.points(PROJECT)
}

fn of(h: &Harness, rel: &str) -> Vec<Point> {
    points(h).into_iter().filter(|p| p.path == rel).collect()
}

fn sha(bytes: &[u8]) -> String {
    devtabd::snapshots::blob::sha256_hex(bytes)
}

fn indexed(h: &Harness, rel: &str) -> Option<devtabd::snapshots::tree::Entry> {
    // The index is the implementation's; tests read it through the store's own folder after it is written.
    h.sup.history.keep_index(h.clock_now());
    let file = h
        .sup
        .layout
        .snapshots()
        .join(PROJECT)
        .join(devtabd::snapshots::tree::TREE_FILE);
    let text = std::fs::read_to_string(file).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    serde_json::from_value(v["files"][rel].clone()).ok()
}

fn counts(h: &Harness) -> devtabd::snapshots::watch::WatchCounts {
    h.sup.history.watch().counts(PROJECT, h.clock_now())
}

trait Now {
    fn clock_now(&self) -> u64;
    fn later(&self, ms: u64);
}

impl Now for Harness {
    fn clock_now(&self) -> u64 {
        devtabd::clock::Clock::now_ms(&*self.clock)
    }

    fn later(&self, ms: u64) {
        self.clock.advance(ms);
    }
}

#[cfg(unix)]
fn mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn a_changed_file_gets_an_external_change_with_its_bytes() {
    let h = own("own-changed");
    write(&h, "w/a.txt", "one\n");
    modified(&h, &["w/a.txt"]);
    let p = of(&h, "w/a.txt");
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(
        (
            p[0].label.as_str(),
            p[0].method.as_str(),
            p[0].kind.as_str()
        ),
        ("External change", "watch", "file")
    );
    assert_eq!(p[0].sha256.as_deref(), Some(sha(b"one\n").as_str()));
    assert_eq!(p[0].group, None);
    assert_eq!(
        h.sup
            .snapshots
            .content(PROJECT, p[0].sha256.as_deref().unwrap())
            .unwrap(),
        b"one\n"
    );
    let entry = indexed(&h, "w/a.txt").unwrap();
    assert_eq!(entry.size, 4);
    assert_eq!(entry.sha256.as_deref(), Some(sha(b"one\n").as_str()));
    assert_eq!(counts(&h).kept, 1);
}

#[test]
fn the_same_bytes_again_get_no_point() {
    let h = own("own-same");
    write(&h, "w/a.txt", "one\n");
    modified(&h, &["w/a.txt"]);
    h.later(FILE_GAP_MS);
    // Written again with the same bytes (a touch, a save that changed nothing).
    write(&h, "w/a.txt", "one\n");
    modified(&h, &["w/a.txt"]);
    assert_eq!(of(&h, "w/a.txt").len(), 1);
    let c = counts(&h);
    assert_eq!((c.kept, c.unchanged), (1, 1));
}

#[test]
fn a_created_file_gets_an_external_change() {
    let h = own("own-created");
    write(&h, "w/new.txt", "fresh\n");
    created(&h, &["w/new.txt"]);
    let p = of(&h, "w/new.txt");
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].label, "External change");
    assert_eq!(p[0].sha256.as_deref(), Some(sha(b"fresh\n").as_str()));
}

#[test]
fn a_deleted_file_the_index_knew_gets_deleted_once() {
    let h = own("own-deleted");
    write(&h, "w/a.txt", "one\n");
    created(&h, &["w/a.txt"]);
    h.later(FILE_GAP_MS);
    std::fs::remove_file(h.root.join("w/a.txt")).unwrap();
    removed(&h, &["w/a.txt"]);
    let p = of(&h, "w/a.txt");
    assert_eq!(p.len(), 2, "{p:?}");
    assert_eq!(
        (
            p[1].label.as_str(),
            p[1].kind.as_str(),
            p[1].sha256.as_deref()
        ),
        ("Deleted", "none", None)
    );
    assert!(p[1].point.starts_with("c:none@"));
    assert!(indexed(&h, "w/a.txt").is_none());
    // Again: the index no longer knows it, nothing more.
    h.later(FILE_GAP_MS);
    removed(&h, &["w/a.txt"]);
    assert_eq!(of(&h, "w/a.txt").len(), 2);
}

#[test]
fn a_deleted_path_the_index_never_knew_gets_nothing() {
    let h = own("own-never");
    removed(&h, &["w/never.txt", "w/never/inside.txt"]);
    assert!(points(&h).is_empty());
    // A path named as removed that is there all the same is a change.
    removed(&h, &["docs/readme.md"]);
    assert_eq!(of(&h, "docs/readme.md")[0].label, "External change");
}

#[test]
fn a_folder_gone_deletes_every_file_the_index_knew_under_it_in_one_group() {
    let h = own("own-folder-gone");
    write(&h, "w/dir/x.txt", "x\n");
    write(&h, "w/dir/deep/y.txt", "y\n");
    write(&h, "w/dirt.txt", "next to it\n");
    created(&h, &["w/dir/x.txt", "w/dir/deep/y.txt", "w/dirt.txt"]);
    std::fs::remove_dir_all(h.root.join("w/dir")).unwrap();
    removed(&h, &["w/dir"]);
    let deleted: Vec<Point> = points(&h)
        .into_iter()
        .filter(|p| p.label == "Deleted")
        .collect();
    let mut paths: Vec<&str> = deleted.iter().map(|p| p.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["w/dir/deep/y.txt", "w/dir/x.txt"]);
    assert_eq!(deleted[0].group.as_deref(), Some("External change"));
    assert_eq!(deleted[0].group, deleted[1].group);
    assert_eq!(deleted[0].time_ms, deleted[1].time_ms);
    assert!(indexed(&h, "w/dirt.txt").is_some());
}

#[test]
fn a_folder_that_appears_is_walked_and_each_of_its_files_gets_a_point() {
    let h = own("own-folder-new");
    write(&h, "w/moved/a.txt", "a\n");
    write(&h, "w/moved/sub/b.txt", "b\n");
    write(&h, "w/moved/node_modules/m/index.js", "m\n");
    write(&h, "w/moved/x.pyc", "compiled\n");
    // Moved in with one rename: only the folder is named.
    created(&h, &["w/moved"]);
    let mut paths: Vec<String> = points(&h).into_iter().map(|p| p.path).collect();
    paths.sort();
    assert_eq!(paths, ["w/moved/a.txt", "w/moved/sub/b.txt"]);
}

#[test]
fn a_rename_the_system_reported_is_deleted_and_changed_without_a_link() {
    let h = own("own-rename");
    write(&h, "w/old.txt", "same content\n");
    created(&h, &["w/old.txt"]);
    h.later(FILE_GAP_MS);
    std::fs::rename(h.root.join("w/old.txt"), h.root.join("w/new.txt")).unwrap();
    feed(
        &h,
        Feed {
            created: strings(&["w/new.txt"]),
            removed: strings(&["w/old.txt"]),
            ..Feed::default()
        },
    );
    h.sup.run_history_jobs();
    let old = of(&h, "w/old.txt");
    let new = of(&h, "w/new.txt");
    assert_eq!(old.last().unwrap().label, "Deleted");
    assert_eq!(new.len(), 1);
    assert_eq!(new[0].label, "External change");
    // One content in the store for both paths.
    assert_eq!(new[0].sha256, old[0].sha256);
    let blobs = h.sup.layout.snapshots().join(PROJECT).join("blobs");
    let stored = walk_files(&blobs);
    assert_eq!(stored, 1, "one content");
    assert!(h.sup.snapshots.renames(PROJECT).is_empty());
}

fn walk_files(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |entries| {
        entries
            .flatten()
            .map(|e| {
                if e.file_type().unwrap().is_dir() {
                    walk_files(&e.path())
                } else {
                    1
                }
            })
            .sum()
    })
}

#[cfg(unix)]
#[test]
fn secrets_git_patterns_and_built_in_names_are_never_opened() {
    let h = own_with("own-left-out", |c| {
        c.history_exclude
            .insert(PROJECT.into(), vec!["notes".into()]);
    });
    let rels = [
        ".env",
        "w/keys/server.key",
        "notes/a.md",
        "w/node_modules/m/index.js",
        "w/x.pyc",
    ];
    for rel in rels {
        write(&h, rel, "never to be read\n");
        // If any were opened, the read would fail and the path wait for another try.
        mode(&h.root.join(rel), 0o000);
    }
    write(&h, ".git/description", "inside git\n");
    let mut all = strings(&rels);
    all.push(".git/description".into());
    feed(
        &h,
        Feed {
            modified: all,
            ..Feed::default()
        },
    );
    h.sup.run_history_jobs();
    assert!(points(&h).is_empty());
    let c = counts(&h);
    assert_eq!((c.left_out, c.failed, c.kept), (6, 0, 0), "{c:?}");
    assert_eq!(h.sup.history.watch().waiting(PROJECT), 0);
    for rel in rels {
        mode(&h.root.join(rel), 0o600);
    }
}

#[test]
fn binary_and_large_files_get_a_point_without_text_at_most_every_ten_minutes() {
    let h = own("own-no-text");
    // The fixture's: binary, and 6 MiB of text above the read limit.
    modified(&h, &["image.bin", "big.txt"]);
    let p = points(&h);
    assert_eq!(p.len(), 2, "{p:?}");
    for point in &p {
        assert_eq!(
            (
                point.label.as_str(),
                point.kind.as_str(),
                point.sha256.as_deref()
            ),
            ("External change", "file", None)
        );
        assert!(point.size.unwrap() > 0);
    }
    assert!(indexed(&h, "image.bin").unwrap().sha256.is_none());
    // Changed again soon: counted, no point.
    h.later(FILE_GAP_MS);
    std::fs::write(h.root.join("image.bin"), b"BIN\0again\0and longer\n").unwrap();
    modified(&h, &["image.bin"]);
    assert_eq!(of(&h, "image.bin").len(), 1);
    assert_eq!(counts(&h).no_text, 3);
    // Ten minutes later: a point again.
    h.later(NO_TEXT_GAP_MS);
    std::fs::write(h.root.join("image.bin"), b"BIN\0once more\0\n").unwrap();
    modified(&h, &["image.bin"]);
    let p = of(&h, "image.bin");
    assert_eq!(p.len(), 2);
    assert_eq!(p[1].size, Some(15));
}

#[cfg(unix)]
#[test]
fn a_link_where_a_file_was_is_deleted_and_a_file_that_cannot_be_read_is_tried_three_times() {
    let h = own("own-link");
    write(&h, "w/a.txt", "a\n");
    write(&h, "w/b.txt", "b\n");
    write(&h, "w/c.txt", "c\n");
    created(&h, &["w/a.txt", "w/b.txt", "w/c.txt"]);
    h.later(FILE_GAP_MS);
    // A link where a file was.
    std::fs::remove_file(h.root.join("w/a.txt")).unwrap();
    std::os::unix::fs::symlink(h.root.join("w/b.txt"), h.root.join("w/a.txt")).unwrap();
    modified(&h, &["w/a.txt"]);
    assert_eq!(of(&h, "w/a.txt").last().unwrap().label, "Deleted");
    assert!(h.sup.history.known(PROJECT).tainted.contains("w/a.txt"));
    // A regular file that cannot be read now: not deleted, tried again.
    let before = indexed(&h, "w/c.txt").unwrap();
    std::fs::write(h.root.join("w/c.txt"), "c, changed\n").unwrap();
    mode(&h.root.join("w/c.txt"), 0o000);
    modified(&h, &["w/c.txt"]);
    assert_eq!(of(&h, "w/c.txt").len(), 1);
    assert_eq!(h.sup.history.watch().waiting(PROJECT), 1);
    h.later(FILE_GAP_MS);
    h.sup.run_history_jobs();
    assert_eq!(h.sup.history.watch().waiting(PROJECT), 1);
    assert_eq!(counts(&h).failed, 0);
    h.later(FILE_GAP_MS);
    h.sup.run_history_jobs();
    // The third try failed: counted, no longer waiting, the index as it was.
    assert_eq!(h.sup.history.watch().waiting(PROJECT), 0);
    assert_eq!(counts(&h).failed, 1);
    assert_eq!(of(&h, "w/c.txt").len(), 1);
    assert_eq!(indexed(&h, "w/c.txt"), Some(before));
    mode(&h.root.join("w/c.txt"), 0o600);
}

#[test]
fn two_points_of_a_file_closer_than_two_seconds_wait_and_keep_the_latest() {
    let h = own("own-two-seconds");
    write(&h, "w/log.txt", "1\n");
    modified(&h, &["w/log.txt"]);
    write(&h, "w/log.txt", "2\n");
    modified(&h, &["w/log.txt"]);
    write(&h, "w/log.txt", "3\n");
    modified(&h, &["w/log.txt"]);
    // Within two seconds of its point: waiting.
    assert_eq!(of(&h, "w/log.txt").len(), 1);
    assert_eq!(h.sup.history.watch().waiting(PROJECT), 1);
    h.later(FILE_GAP_MS - 1);
    h.sup.run_history_jobs();
    assert_eq!(of(&h, "w/log.txt").len(), 1);
    h.later(1);
    h.sup.run_history_jobs();
    let p = of(&h, "w/log.txt");
    assert_eq!(p.len(), 2);
    assert_eq!(p[1].sha256.as_deref(), Some(sha(b"3\n").as_str()));
    assert_eq!(h.sup.history.watch().waiting(PROJECT), 0);
}

#[test]
fn a_batch_of_two_points_is_one_group_and_of_one_none() {
    let h = own("own-group");
    write(&h, "w/one.txt", "1\n");
    created(&h, &["w/one.txt"]);
    assert_eq!(of(&h, "w/one.txt")[0].group, None);
    write(&h, "w/a.txt", "a\n");
    write(&h, "w/b.txt", "b\n");
    created(&h, &["w/a.txt", "w/b.txt"]);
    let (a, b) = (&of(&h, "w/a.txt")[0], &of(&h, "w/b.txt")[0]);
    assert_eq!(a.group.as_deref(), Some("External change"));
    assert_eq!(
        (a.group.as_deref(), a.time_ms),
        (b.group.as_deref(), b.time_ms)
    );
}

#[test]
fn continued_batches_join_the_group_until_one_is_not_or_a_minute_passed() {
    let h = own("own-continued");
    let step = |rels: &[&str], continued: bool| {
        for r in rels {
            write(&h, r, r);
        }
        feed(
            &h,
            Feed {
                created: strings(rels),
                continued,
                ..Feed::default()
            },
        );
        h.sup.run_history_jobs();
        h.later(400);
    };
    let time = |rel: &str| {
        let p = of(&h, rel);
        (p[0].group.clone(), p[0].time_ms)
    };
    step(&["s/a.txt", "s/b.txt"], true);
    step(&["s/c.txt"], true);
    step(&["s/d.txt"], false);
    step(&["s/e.txt", "s/f.txt"], false);
    let g = time("s/a.txt");
    assert_eq!(g.0.as_deref(), Some("External change"));
    for rel in ["s/b.txt", "s/c.txt", "s/d.txt"] {
        assert_eq!(time(rel), g, "{rel}");
    }
    let next = time("s/e.txt");
    assert_ne!(next.1, g.1);
    assert_eq!(time("s/f.txt"), next);
    // A stream longer than a minute: a new group after it.
    step(&["t/a.txt", "t/b.txt"], true);
    let long = time("t/a.txt");
    h.later(GROUP_MAX_MS);
    step(&["t/c.txt"], true);
    assert_ne!(time("t/c.txt"), long);
}

#[test]
fn a_batch_of_12000_paths_is_recorded_whole_in_parts() {
    let h = own("own-12000");
    let n = 12_000usize;
    let rels: Vec<String> = (0..n)
        .map(|i| format!("many/d{:02}/f{i:05}.txt", i % 50))
        .collect();
    for r in &rels {
        write(&h, r, r);
    }
    let writes = h.sup.snapshots.index_writes();
    feed(
        &h,
        Feed {
            created: rels.clone(),
            ..Feed::default()
        },
    );
    h.sup.run_history_jobs();
    let p = points(&h);
    assert_eq!(p.len(), n);
    let mut paths: Vec<&str> = p.iter().map(|p| p.path.as_str()).collect();
    paths.sort_unstable();
    let mut want: Vec<&str> = rels.iter().map(String::as_str).collect();
    want.sort_unstable();
    assert_eq!(paths, want);
    // One group, one time.
    assert!(
        p.iter()
            .all(|x| x.group.as_deref() == Some("External change") && x.time_ms == p[0].time_ms)
    );
    assert!(h.sup.snapshots.index_writes() - writes <= n.div_ceil(PART_POINTS) as u64);
}

/// Content filling the store, kept as a page's copy: bytes that do not compress.
fn fill(h: &Harness, bytes: usize) {
    let mut seed: u64 = 7;
    let content: Vec<u8> = (0..bytes)
        .map(|_| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 56) as u8
        })
        .collect();
    h.sup
        .snapshots
        .record(
            PROJECT,
            "filler.txt",
            "Before save",
            "file.save",
            &Before::Bytes(&content),
            h.clock_now(),
        )
        .unwrap();
}

/// Drops the filler again.
fn unfill(h: &Harness) {
    h.sup
        .snapshots
        .retain(
            PROJECT,
            &|views| {
                views
                    .iter()
                    .map(|v| v.label.as_deref() != Some("Before save"))
                    .collect()
            },
            true,
        )
        .unwrap();
}

#[test]
fn without_room_a_point_has_no_text_and_the_index_no_hash() {
    let h = own_with("own-no-room", |c| {
        c.limits.snapshot_budget_bytes = AUTOMATIC_RESERVE_BYTES + (1 << 20);
    });
    fill(&h, 2 << 20);
    write(&h, "w/a.txt", "kept without text\n");
    modified(&h, &["w/a.txt"]);
    let p = of(&h, "w/a.txt");
    assert_eq!(p.len(), 1);
    assert_eq!((p[0].sha256.as_deref(), p[0].size), (None, Some(18)));
    assert!(indexed(&h, "w/a.txt").unwrap().sha256.is_none());
    let c = counts(&h);
    assert_eq!((c.no_room, c.kept), (1, 1));
    // Room again: the next change is kept whole.
    unfill(&h);
    h.later(FILE_GAP_MS);
    write(&h, "w/a.txt", "kept whole\n");
    modified(&h, &["w/a.txt"]);
    let p = of(&h, "w/a.txt");
    assert_eq!(p.len(), 2);
    assert_eq!(p[1].sha256.as_deref(), Some(sha(b"kept whole\n").as_str()));
    assert!(indexed(&h, "w/a.txt").unwrap().sha256.is_some());
}

#[test]
fn the_reserve_keeps_automatic_copies_out_but_not_the_page_s_writes() {
    let h = own_with("own-reserve", |c| {
        c.limits.snapshot_budget_bytes = AUTOMATIC_RESERVE_BYTES + (1 << 20);
    });
    fill(&h, 2 << 20);
    let at = devtabd::snapshots::At::of(&h.sup, PROJECT).unwrap();
    // Within the reserve: no automatic copy with text; the page may still write, and the problem says so.
    assert!(!devtabd::snapshots::watch::automatic_room(&h.sup, &at));
    assert!(
        devtabd::snapshots::check_room(
            &h.sup.snapshots,
            &h.sup.layout.root,
            &at.root,
            &h.sup.limits
        )
        .is_ok()
    );
    assert!(
        h.sup
            .all_problems()
            .iter()
            .any(|p| p.starts_with("automatic copies of changed files are not kept"))
    );
    unfill(&h);
    assert!(devtabd::snapshots::watch::automatic_room(&h.sup, &at));
    assert!(
        !h.sup
            .all_problems()
            .iter()
            .any(|p| p.starts_with("automatic copies"))
    );
}

#[test]
fn within_the_reserve_the_baseline_keeps_no_copy_with_the_own_watching_as_the_server_s_history_does()
 {
    for (watch, kept) in [(HistoryWatch::Own, 0), (HistoryWatch::Server, 1)] {
        let h = Harness::with_config("own-baseline-reserve", |c| {
            c.history.watch = watch;
            c.limits.snapshot_budget_bytes = AUTOMATIC_RESERVE_BYTES + (1 << 20);
        });
        let root = h.root.clone();
        let server = h.server.clone();
        h.server.set_answer(move |c| match c {
            devtab_server_client::Command::VcsStatus => Ok(serde_json::json!([
                {"path": root.join("src/new.txt"), "unstaged": "untracked"},
            ])),
            _ => server
                .write_answer(c)
                .unwrap_or_else(|| common::FakeServer::default_answer(c)),
        });
        fill(&h, 2 << 20);
        // Added: the baseline is an automatic copy — kept within the reserve only by the server's history's way.
        h.sup
            .history
            .opened(&h.sup, PROJECT, devtabd::snapshots::Opened::Added, None);
        let copies = h
            .sup
            .snapshots
            .points(PROJECT)
            .into_iter()
            .filter(|p| p.label == "Uncommitted when added")
            .count();
        assert_eq!(copies, kept, "{watch:?}");
    }
}

#[test]
fn a_project_grown_by_64_mib_is_retained_at_once() {
    let h = own("own-early-retention");
    let watching = h.sup.history.watch();
    // The size of the contents is given: no 64 MiB are written.
    watching.note_added(&h.sup.history_jobs, PROJECT, EARLY_RETENTION_BYTES - 1);
    assert_eq!(watching.early_retentions(), 0);
    watching.note_added(&h.sup.history_jobs, PROJECT, 1);
    assert_eq!(watching.early_retentions(), 1);
    h.sup.run_history_jobs();
    assert!(h.sup.history_jobs.idle());
    // Counted again from nothing.
    watching.note_added(&h.sup.history_jobs, PROJECT, EARLY_RETENTION_BYTES - 1);
    assert_eq!(watching.early_retentions(), 1);
}

#[test]
fn a_path_the_page_is_writing_waits_until_it_is_done() {
    let h = own("own-page-writes");
    write(&h, "w/a.txt", "the page's\n");
    {
        let _writing = h.sup.history.watch().page_writes(PROJECT, "w/a.txt");
        modified(&h, &["w/a.txt"]);
        assert!(of(&h, "w/a.txt").is_empty());
        assert_eq!(h.sup.history.watch().waiting(PROJECT), 1);
    }
    h.sup.run_history_jobs();
    assert_eq!(of(&h, "w/a.txt").len(), 1);
}

#[test]
fn a_folder_the_page_is_writing_holds_every_path_under_it() {
    let h = own("own-page-writes-folder");
    write(&h, "w/deep/a.txt", "a\n");
    write(&h, "wx/b.txt", "b\n");
    {
        let _writing = h.sup.history.watch().page_writes(PROJECT, "w");
        modified(&h, &["w/deep/a.txt", "wx/b.txt"]);
        // Only the path under the folder waits; a neighbour whose name begins the same does not.
        assert!(of(&h, "w/deep/a.txt").is_empty());
        assert_eq!(of(&h, "wx/b.txt").len(), 1);
        assert_eq!(h.sup.history.watch().waiting(PROJECT), 1);
    }
    h.sup.run_history_jobs();
    assert_eq!(of(&h, "w/deep/a.txt").len(), 1);
}

#[test]
fn a_check_that_looks_at_a_path_the_page_is_writing_leaves_it_to_a_later_look() {
    use devtabd::snapshots::check::CheckWhy;
    use devtabd::snapshots::report::GapCause;
    use devtabd::snapshots::worker::Job;
    let h = own("own-page-writes-check");
    let check = |why| {
        assert!(h.sup.history_jobs.push(Job::Check(PROJECT.into(), why)));
        h.sup.run_history_jobs();
    };
    check(CheckWhy::Start(GapCause::Unknown));
    assert!(points(&h).is_empty());
    write(&h, "w/new.txt", "being written\n");
    {
        let _writing = h.sup.history.watch().page_writes(PROJECT, "w/new.txt");
        check(CheckWhy::Hourly);
        // Neither a point nor the index: the check's look may be older than what the write leaves.
        assert!(of(&h, "w/new.txt").is_empty());
        assert_eq!(indexed(&h, "w/new.txt"), None);
        assert_eq!(h.sup.history.watch().waiting(PROJECT), 1);
    }
    // Nobody told the index otherwise: the later look records what is there.
    h.sup.run_history_jobs();
    let p = of(&h, "w/new.txt");
    assert_eq!(
        p.iter().map(|p| p.method.as_str()).collect::<Vec<_>>(),
        ["watch"]
    );
}

/// A supervisor whose history is the companion's own watching and whose project the page may write.
fn own_mine(label: &str) -> Harness {
    own_with(label, |c| {
        c.projects[0].class = devtab_companion_api::methods::ProjectClass::Mine;
        c.limits.min_save_interval_ms = 0;
    })
}

fn labels(points: &[Point]) -> Vec<(&str, &str)> {
    points
        .iter()
        .map(|p| (p.label.as_str(), p.method.as_str()))
        .collect()
}

fn page_save(h: &Harness, rel: &str, old: &str, new: &str) {
    h.result(
        "file.save",
        serde_json::json!({"project": PROJECT, "path": rel, "baseHash": devtabd::api::text_hash(old), "text": new}),
    );
}

#[test]
fn a_save_from_the_page_keeps_before_save_and_one_saved_and_its_event_adds_nothing() {
    let h = own_mine("own-page-save");
    write(&h, "w/a.txt", "one\n");
    page_save(&h, "w/a.txt", "one\n", "two\n");
    let p = of(&h, "w/a.txt");
    assert_eq!(
        labels(&p),
        [("Before save", "file.save"), ("Saved", "file.save")]
    );
    // The bytes on disk, and the index has them.
    let disk = std::fs::read(h.root.join("w/a.txt")).unwrap();
    assert_eq!(p[1].sha256.as_deref(), Some(sha(&disk).as_str()));
    assert_eq!(p[1].group, None);
    assert_eq!(
        indexed(&h, "w/a.txt").unwrap().sha256.as_deref(),
        Some(sha(&disk).as_str())
    );
    // The watcher's event of the same write comes: nothing more.
    modified(&h, &["w/a.txt"]);
    assert_eq!(of(&h, "w/a.txt").len(), 2);
    let c = counts(&h);
    assert_eq!((c.kept, c.unchanged), (0, 1));
}

#[test]
fn a_change_outside_after_a_save_from_the_page_is_an_external_change() {
    let h = own_mine("own-page-save-then-outside");
    write(&h, "w/a.txt", "one\n");
    page_save(&h, "w/a.txt", "one\n", "two\n");
    write(&h, "w/a.txt", "three, from another program\n");
    modified(&h, &["w/a.txt"]);
    let p = of(&h, "w/a.txt");
    assert_eq!(
        labels(&p),
        [
            ("Before save", "file.save"),
            ("Saved", "file.save"),
            ("External change", "watch")
        ]
    );
    assert_eq!(
        p[2].sha256.as_deref(),
        Some(sha(b"three, from another program\n").as_str())
    );
}

#[test]
fn a_restore_from_the_page_keeps_before_restore_and_saved() {
    let h = own_mine("own-page-restore");
    write(&h, "w/a.txt", "one\n");
    page_save(&h, "w/a.txt", "one\n", "two\n");
    let feed = h.result(
        "history.file",
        serde_json::json!({"project": PROJECT, "path": "w/a.txt"}),
    );
    let before = feed["points"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["label"] == "Before save")
        .unwrap()["point"]
        .clone();
    h.result(
        "history.restore",
        serde_json::json!({"project": PROJECT, "path": "w/a.txt", "point": before, "currentHash": devtabd::api::text_hash("two\n")}),
    );
    let p = of(&h, "w/a.txt");
    assert_eq!(
        labels(&p)[2..],
        [
            ("Before restore", "history.restore"),
            ("Saved", "history.restore")
        ]
    );
    assert_eq!(p[3].sha256.as_deref(), Some(sha(b"one\n").as_str()));
    modified(&h, &["w/a.txt"]);
    assert_eq!(of(&h, "w/a.txt").len(), 4);
}

#[test]
fn a_file_created_from_the_page_is_before_create_and_saved_even_when_empty() {
    let h = own_mine("own-page-create");
    h.result(
        "file.create",
        serde_json::json!({"project": PROJECT, "path": "w/empty.txt", "text": ""}),
    );
    h.result(
        "file.create",
        serde_json::json!({"project": PROJECT, "path": "w/new.txt", "text": "new\n"}),
    );
    for (rel, bytes) in [("w/empty.txt", &b""[..]), ("w/new.txt", &b"new\n"[..])] {
        let p = of(&h, rel);
        assert_eq!(
            labels(&p),
            [("Before create", "file.create"), ("Saved", "file.create")],
            "{rel}"
        );
        assert_eq!(p[1].sha256.as_deref(), Some(sha(bytes).as_str()), "{rel}");
    }
    created(&h, &["w", "w/empty.txt", "w/new.txt"]);
    assert_eq!(of(&h, "w/empty.txt").len(), 2);
    assert_eq!(of(&h, "w/new.txt").len(), 2);
}

#[test]
fn with_the_server_s_history_a_save_from_the_page_keeps_no_saved_of_the_companion() {
    let h = Harness::mine_with("own-page-save-server", |c| {
        c.history.watch = HistoryWatch::Server;
        c.limits.min_save_interval_ms = 0;
    });
    write(&h, "w/a.txt", "one\n");
    page_save(&h, "w/a.txt", "one\n", "two\n");
    // As before: the server's history keeps its own "Saved".
    assert_eq!(labels(&of(&h, "w/a.txt")), [("Before save", "file.save")]);
}

/// The first look at the folder: the index is filled; a file older than the walk is not read (no hash).
fn first_walk(h: &Harness) {
    use devtabd::snapshots::check::CheckWhy;
    use devtabd::snapshots::report::GapCause;
    assert!(
        h.sup
            .history_jobs
            .push(devtabd::snapshots::worker::Job::Check(
                PROJECT.into(),
                CheckWhy::Start(GapCause::Unknown)
            ))
    );
    h.sup.run_history_jobs();
}

/// Writes a file with a modification time long before the harness's clock.
fn write_old(h: &Harness, rel: &str, text: &str) {
    write(h, rel, text);
    std::fs::File::options()
        .write(true)
        .open(h.root.join(rel))
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(100))
        .unwrap();
}

/// A Trash that moves what it is given into a folder of the test.
struct MoveTrash(PathBuf);

impl devtabd::sys::Trash for MoveTrash {
    fn trash(&self, path: &Path) -> Result<(), devtabd::sys::TrashError> {
        std::fs::create_dir_all(&self.0).map_err(|_| devtabd::sys::TrashError::Unavailable)?;
        let to = self.0.join(format!(
            "{}-{}",
            std::fs::read_dir(&self.0).map_or(0, Iterator::count),
            path.file_name().unwrap().to_string_lossy()
        ));
        std::fs::rename(path, to).map_err(|_| devtabd::sys::TrashError::Unavailable)
    }
}

#[test]
fn a_rename_from_the_page_is_neither_deleted_nor_changed_and_the_index_follows() {
    let h = own_mine("own-page-rename");
    // Known without its hash (older than the first walk), and known with it.
    write_old(&h, "w/old.txt", "never read\n");
    first_walk(&h);
    assert_eq!(indexed(&h, "w/old.txt").unwrap().sha256, None);
    write(&h, "w/read.txt", "read\n");
    modified(&h, &["w/read.txt"]);
    h.later(FILE_GAP_MS);
    let before = points(&h).len();
    for (from, to) in [("w/old.txt", "v/old.txt"), ("w/read.txt", "w/read2.txt")] {
        h.result(
            "file.rename",
            serde_json::json!({"project": PROJECT, "from": from, "to": to}),
        );
        feed(
            &h,
            Feed {
                removed: strings(&[from]),
                created: strings(&[to]),
                ..Feed::default()
            },
        );
        h.sup.run_history_jobs();
        assert_eq!(indexed(&h, from), None, "{from}");
        assert!(indexed(&h, to).unwrap().sha256.is_some(), "{to}");
    }
    // Only the copies taken before each rename.
    let p = &points(&h)[before..];
    assert_eq!(
        labels(p),
        [
            ("Before rename", "file.rename"),
            ("Before rename", "file.rename")
        ]
    );
    assert_eq!(counts(&h).kept, 1);
}

#[test]
fn a_folder_renamed_from_the_page_moves_every_file_of_the_index_without_a_point() {
    let h = own_mine("own-page-rename-folder");
    write_old(&h, "w/d/a.txt", "a\n");
    write_old(&h, "w/d/deep/b.txt", "b\n");
    first_walk(&h);
    let before = points(&h).len();
    h.result(
        "file.rename",
        serde_json::json!({"project": PROJECT, "from": "w/d", "to": "w/e"}),
    );
    // As the system may report it: the folders, or each file.
    feed(
        &h,
        Feed {
            removed: strings(&["w/d", "w/d/a.txt", "w/d/deep/b.txt"]),
            created: strings(&["w/e", "w/e/a.txt", "w/e/deep/b.txt"]),
            ..Feed::default()
        },
    );
    h.sup.run_history_jobs();
    let p = &points(&h)[before..];
    assert!(
        p.iter().all(|p| p.label == "Before rename"),
        "{:?}",
        labels(p)
    );
    for rel in ["w/e/a.txt", "w/e/deep/b.txt"] {
        assert!(indexed(&h, rel).unwrap().sha256.is_some(), "{rel}");
    }
    for rel in ["w/d/a.txt", "w/d/deep/b.txt"] {
        assert_eq!(indexed(&h, rel), None, "{rel}");
    }
    assert_eq!(counts(&h).kept, 0);
}

#[test]
fn a_file_or_folder_deleted_from_the_page_gets_no_deleted() {
    let h = own_mine("own-page-delete");
    h.sup.set_trash(Some(std::sync::Arc::new(MoveTrash(
        h.dir.path().join("trash"),
    ))));
    write(&h, "w/a.txt", "a\n");
    write(&h, "w/d/b.txt", "b\n");
    created(&h, &["w/a.txt", "w/d/b.txt"]);
    let before = points(&h).len();
    for rel in ["w/a.txt", "w/d"] {
        h.result(
            "file.delete",
            serde_json::json!({"project": PROJECT, "path": rel}),
        );
    }
    h.later(FILE_GAP_MS);
    removed(&h, &["w/a.txt", "w/d", "w/d/b.txt"]);
    let p = &points(&h)[before..];
    assert!(
        p.iter().all(|p| p.label == "Before delete"),
        "{:?}",
        labels(p)
    );
    assert_eq!(indexed(&h, "w/a.txt"), None);
    assert_eq!(indexed(&h, "w/d/b.txt"), None);
}

#[test]
fn the_server_s_points_are_served_only_from_before_the_project_s_own_watching_began() {
    use devtab_server_client::Command;
    let h = own("own-server-cut");
    let since = h.clock_now();
    // The project's own watching began at `since` (written before anything reads it).
    let folder = h.sup.layout.snapshots().join(PROJECT);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("watch.json"),
        format!(r#"{{"version":1,"sinceMs":{since},"complete":true}}"#),
    )
    .unwrap();
    let abs = h.root.join("docs/readme.md");
    let entries = serde_json::json!([
        {"id": "a".repeat(64), "path": abs, "timestampMs": since - 1000, "label": "External change", "size": 3},
        {"id": "b".repeat(64), "path": abs, "timestampMs": since + 1000, "label": "Saved", "size": 3},
    ]);
    let listed = entries.clone();
    h.server.set_answer(move |c| match c {
        Command::HistoryList { .. } => Ok(listed.clone()),
        Command::HistoryListDir { .. } => Ok(serde_json::json!({"entries": listed, "deleted": []})),
        Command::HistoryContent { id } => Ok(serde_json::json!(format!("text {}\n", &id[..1]))),
        other => common::FakeServer::default_answer(other),
    });
    let server_points = |method: &str, params: serde_json::Value| -> Vec<String> {
        h.result(method, params)["points"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["source"] == "server")
            .map(|p| p["point"].as_str().unwrap().to_owned())
            .collect()
    };
    let file = serde_json::json!({"project": PROJECT, "path": "docs/readme.md"});
    let whole = serde_json::json!({"project": PROJECT});
    let content = |point: &str| {
        h.code(
            "history.content",
            serde_json::json!({"project": PROJECT, "point": point}),
        )
    };
    // The server's history records: every point of it.
    devtabd::state::lock(&h.sup.config).history.watch = HistoryWatch::Server;
    let all = server_points("history.file", file.clone());
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(server_points("history.project", whole.clone()).len(), 2);
    let (newer, older) = (all[0].clone(), all[1].clone());
    assert!(newer.starts_with("s:bbbb"), "{newer}");
    assert_eq!(
        (content(&newer), content(&older)),
        ("ok".into(), "ok".into())
    );
    // The companion's own: only the older one, in the file's feed, the project's and the content.
    devtabd::state::lock(&h.sup.config).history.watch = HistoryWatch::Own;
    assert_eq!(server_points("history.file", file), vec![older.clone()]);
    assert_eq!(server_points("history.project", whole), vec![older.clone()]);
    assert_eq!(content(&older), "ok");
    // `history.restore` and `diff.sides` read a point through the same rule as `history.content`.
    assert_eq!(content(&newer), "not-found");
}

#[cfg(unix)]
#[test]
fn known_notes_regular_files_and_links() {
    let h = own("own-known");
    write(&h, "w/a.txt", "a\n");
    std::os::unix::fs::symlink(h.root.join("w/a.txt"), h.root.join("w/l.txt")).unwrap();
    created(&h, &["w/a.txt", "w/l.txt"]);
    let known = h.sup.history.known(PROJECT);
    assert!(known.regular.contains_key("w/a.txt"));
    assert!(!known.regular.contains_key("w/l.txt"));
    assert!(known.tainted.contains("w/l.txt"));
    assert!(of(&h, "w/l.txt").is_empty());
}

#[test]
fn the_project_s_own_watcher_hands_its_batches_to_the_pipeline() {
    let h = own("own-real-watcher");
    h.sup.history.sync_watching(&h.sup);
    assert!(h.sup.history.watch().running(PROJECT).is_some());
    // The first look at the folder: the index is filled, nothing kept.
    h.sup.run_history_jobs();
    assert!(points(&h).is_empty());
    // Written until its event came (the system's watch may begin a little after the start); each write is new
    // content, and the clock moves past the pause between two points of a file.
    let mut n = 0;
    common::wait_until("a point from the watcher", || {
        n += 1;
        write(&h, "w/outside.txt", &format!("written outside, {n}\n"));
        h.later(FILE_GAP_MS);
        h.sup.run_history_jobs();
        !of(&h, "w/outside.txt").is_empty()
    });
    let p = of(&h, "w/outside.txt");
    assert_eq!(
        (p[0].label.as_str(), p[0].method.as_str()),
        ("External change", "watch")
    );
    // The setting back to the server's history: the watcher stops.
    devtabd::state::lock(&h.sup.config).history.watch = HistoryWatch::Server;
    h.sup.history.sync_watching(&h.sup);
    assert!(h.sup.history.watch().running(PROJECT).is_none());
}

/// Every event of the debug log on this thread while `f` runs, as text. One subscriber for the whole process, set once:
/// a subscriber of one thread only (`with_default`) can miss events while other tests run, as the interest of each
/// place that logs is kept for every thread.
#[cfg(unix)] // as the one test that uses it
fn logged<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
    use std::cell::RefCell;
    thread_local! {
        static LINES: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    }
    struct Capture;
    struct Text(String);
    impl tracing::field::Visit for Text {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            use std::fmt::Write;
            let _ = write!(self.0, "{}={value:?} ", field.name());
        }
    }
    impl tracing::Subscriber for Capture {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            LINES.with(|lines| {
                if let Some(lines) = lines.borrow_mut().as_mut() {
                    let mut text = Text(String::new());
                    event.record(&mut text);
                    lines.push(text.0);
                }
            });
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }
    static SET: std::sync::Once = std::sync::Once::new();
    SET.call_once(|| tracing::subscriber::set_global_default(Capture).unwrap());
    LINES.with(|lines| *lines.borrow_mut() = Some(Vec::new()));
    let out = f();
    let lines = LINES
        .with(|lines| lines.borrow_mut().take())
        .unwrap_or_default();
    (out, lines)
}

#[cfg(unix)]
#[test]
fn the_debug_log_of_a_batch_names_no_path() {
    let h = own_with("own-log", |c| {
        // No room for text: the warning's line too.
        c.limits.snapshot_budget_bytes = AUTOMATIC_RESERVE_BYTES + (1 << 20);
    });
    let names = [
        "w/zebra-name.txt",
        "w/quokka/inner.txt",
        "w/locked-name.txt",
    ];
    for n in names {
        write(&h, n, n);
    }
    created(&h, &names);
    fill(&h, 2 << 20);
    h.later(FILE_GAP_MS);
    for n in names {
        write(&h, n, "changed\n");
    }
    mode(&h.root.join("w/locked-name.txt"), 0o000);
    std::fs::remove_file(h.root.join("w/zebra-name.txt")).unwrap();
    let ((), lines) = logged(|| {
        feed(
            &h,
            Feed {
                modified: strings(&names),
                ..Feed::default()
            },
        );
        h.sup.run_history_jobs();
        for _ in 0..3 {
            h.later(FILE_GAP_MS);
            h.sup.run_history_jobs();
        }
    });
    assert!(!lines.is_empty(), "the counts are logged");
    let root = h.root.to_string_lossy().into_owned();
    for line in &lines {
        for word in ["zebra", "quokka", "locked-name", "inner", root.as_str()] {
            assert!(!line.contains(word), "{line}");
        }
    }
    mode(&h.root.join("w/locked-name.txt"), 0o600);
}
