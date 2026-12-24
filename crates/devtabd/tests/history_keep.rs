//! How long and how much local history is kept (`[history]` in config.toml, `devtab history keep`): the hourly
//! retention by the values in effect for each store, open files by those of all projects; each project's values in
//! the server's settings right before the server opens it, and a project not opened while they cannot be written.
//! `devtab history keep`: the question when versions would go, the copies pruned at once, the open projects opened
//! again when their term got shorter, a removed project's own term. The server is a fake that records what it is
//! sent; time is the supervisor's manual clock.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines
)] // test code

mod common;

use common::{Canonical as _, FakeServer, Harness, PROJECT};
use devtab_companion_api::admin::{AdminRequest, AdminResponse, HistoryKeepFrom, HistoryKept};
use devtab_companion_api::methods::{ProjectClass, ProjectRunState, Via};
use devtab_server_client::{Command, ServerError};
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
    let root = root.canonical().unwrap();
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

#[test]
fn a_project_the_server_did_not_open_once_is_opened_within_a_minute() {
    let h = Harness::new("se-open-again");
    let fail = Arc::new(Mutex::new(Some(ServerError::Timeout)));
    let answer = fail.clone();
    h.server.set_answer(move |command| match command {
        Command::OpenProject { .. } => match answer.lock().unwrap().clone() {
            Some(e) => Err(e),
            None => Ok(serde_json::Value::Null),
        },
        other => FakeServer::default_answer(other),
    });
    let openings = || {
        let calls = h.server.calls();
        calls.iter().filter(|c| *c == "open_project").count()
    };
    h.sup.open_all();
    assert_eq!(h.sup.project_state(PROJECT), ProjectRunState::Error);
    // Still failing a minute later: tried once more.
    h.sup.maintain();
    assert_eq!(h.sup.project_state(PROJECT), ProjectRunState::Error);
    assert_eq!(openings(), 2);
    // The server opens it now: the minute's look is enough, nothing else has to happen.
    *fail.lock().unwrap() = None;
    h.sup.maintain();
    assert_eq!(h.sup.project_state(PROJECT), ProjectRunState::Open);
    // Open: not opened again before its daily reopening.
    h.sup.maintain();
    assert_eq!(openings(), 3);
}

fn keep_request(project: Option<&str>, days: Option<u32>, yes: bool) -> AdminRequest {
    AdminRequest::HistoryKeep {
        project: project.map(str::to_owned),
        all: project.is_none(),
        days,
        max_mib: None,
        reset: false,
        yes,
        tty: true,
    }
}

fn kept(h: &Harness, answer: AdminResponse) -> HistoryKept {
    match answer {
        AdminResponse::Ok { result } => serde_json::from_value(result).unwrap(),
        other => panic!("{}: {other:?}", h.admin_code(&other)),
    }
}

/// The name of the harness's project folder, as the person types it.
fn folder_name(h: &Harness) -> &'static str {
    Box::leak(
        h.root
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
            .into_boxed_str(),
    )
}

#[test]
fn history_keep_shortens_now_after_the_question_and_journals_counts() {
    let h = Harness::new("hk-shorten");
    for day in 1..=7 {
        record(&h, PROJECT, "src/app.txt", day);
    }
    h.clock.advance(8 * DAY);
    // A wrong name: declined, nothing removed, nothing written.
    let (wrong, asked) = common::tty(&["app-typo"]);
    let answer = h.admin(keep_request(Some(PROJECT), Some(3), false), None, &wrong);
    assert_eq!(h.admin_code(&answer), "confirmation-declined");
    assert_eq!(days_of(&h, PROJECT), [1, 2, 3, 4, 5, 6, 7]);
    assert!(lock(&h.sup.config).history.is_default());
    let question = asked.lock().unwrap()[0].join("\n");
    assert!(
        question.contains("will keep 3 working days and 512 MiB per store")
            && question.contains(&format!("({PROJECT})"))
            && question.contains("4 versions")
            && question.contains("This cannot be undone.")
            && question.contains(&format!("Type {} to confirm", folder_name(&h))),
        "{question}"
    );
    // The folder's name: the four oldest days go at once.
    let (right, _) = common::tty(&[folder_name(&h)]);
    let done = kept(
        &h,
        h.admin(keep_request(Some(PROJECT), Some(3), false), None, &right),
    );
    assert_eq!(
        (done.removed_points, done.changed, done.shorter),
        (4, true, true)
    );
    assert!(done.removed_bytes > 0);
    assert_eq!(done.keep.days, 3);
    assert_eq!(done.keep.days_from, HistoryKeepFrom::Project);
    assert_eq!(days_of(&h, PROJECT), [5, 6, 7]);
    assert_eq!(lock(&h.sup.config).history.projects[PROJECT].days, Some(3));
    assert!(h.journal_has_detail(&json!({
        "scope": "project", "days": 3, "maxMib": 512, "reset": false, "removedPoints": 4, "reopened": 0,
        "by": "confirmed"
    })));
    let root = h.root.to_string_lossy().into_owned();
    assert!(
        h.journal()
            .iter()
            .filter(|l| l.contains("history.keep"))
            .all(|l| !l.contains(&root) && l.contains(PROJECT)),
        "{:?}",
        h.journal()
    );
    // No terminal and no --yes: refused, with the command that does it.
    let answer = h.admin_no_tty(keep_request(Some(PROJECT), Some(2), false), None);
    assert_eq!(h.admin_code(&answer), "confirmation-unavailable");
    match &answer {
        AdminResponse::Error { message, .. } => assert!(
            message.contains("removing versions needs your answer on a terminal")
                && message.contains(&format!(
                    "devtab history keep --project {PROJECT} --days 2 --yes"
                )),
            "{message}"
        ),
        other => panic!("{other:?}"),
    }
    assert_eq!(days_of(&h, PROJECT), [5, 6, 7]);
    // --yes: without the question.
    let done = kept(
        &h,
        h.admin_no_tty(keep_request(Some(PROJECT), Some(2), true), None),
    );
    assert_eq!(done.removed_points, 1);
    assert_eq!(days_of(&h, PROJECT), [6, 7]);
    assert!(h.journal_has_detail(&json!({"scope": "project", "days": 2, "by": "yes"})));
}

#[test]
fn a_longer_term_asks_nothing_and_removes_nothing() {
    let h = Harness::new("hk-longer");
    for day in 1..=7 {
        record(&h, PROJECT, "src/app.txt", day);
    }
    h.clock.advance(8 * DAY);
    let done = kept(
        &h,
        h.admin_no_tty(keep_request(None, Some(30), false), None),
    );
    assert_eq!(
        (done.changed, done.shorter, done.removed_points),
        (true, false, 0)
    );
    assert_eq!(done.keep.days_from, HistoryKeepFrom::AllProjects);
    assert_eq!(days_of(&h, PROJECT), [1, 2, 3, 4, 5, 6, 7]);
    assert!(h.journal_has_detail(&json!({"scope": "all", "days": 30, "by": "none"})));
    // The same value: nothing written, nothing asked.
    let same = kept(
        &h,
        h.admin_no_tty(keep_request(None, Some(30), false), None),
    );
    assert!(!same.changed);
    // A project with nothing of its own to take back.
    let reset = AdminRequest::HistoryKeep {
        project: Some(PROJECT.into()),
        all: false,
        days: None,
        max_mib: None,
        reset: true,
        yes: false,
        tty: false,
    };
    let none = kept(&h, h.admin_no_tty(reset, None));
    assert!(none.no_own && !none.changed);
    // Out of bounds, or wrong usage: refused, nothing changed.
    for (request, says) in [
        (
            keep_request(None, Some(0), true),
            "--days 0: a whole number of working days from 1 to 365",
        ),
        (keep_request(None, Some(366), true), "--days 366"),
        (
            AdminRequest::HistoryKeep {
                project: None,
                all: true,
                days: None,
                max_mib: Some(63),
                reset: false,
                yes: true,
                tty: false,
            },
            "a whole number of MiB from 64 MiB to 2 GiB",
        ),
        (
            keep_request(None, None, true),
            "say --days, --size or --reset",
        ),
    ] {
        match h.admin_no_tty(request, None) {
            AdminResponse::Error { code, message } => {
                assert_eq!(code, "invalid-params");
                assert!(message.contains(says), "{message}");
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(lock(&h.sup.config).history.days, Some(30));
    // Back to the default: the key goes.
    let back = AdminRequest::HistoryKeep {
        project: None,
        all: true,
        days: None,
        max_mib: None,
        reset: true,
        yes: true,
        tty: false,
    };
    assert!(kept(&h, h.admin_no_tty(back, None)).changed);
    assert!(lock(&h.sup.config).history.is_default());
}

#[test]
fn a_shorter_term_reopens_open_projects_and_a_longer_one_does_not() {
    let h = Harness::new("hk-reopen");
    h.sup.open_all();
    assert_eq!(h.sup.project_state(PROJECT), ProjectRunState::Open);
    let seen = watch_openings(&h);
    h.server.clear();
    let opened = |h: &Harness| {
        h.server
            .calls()
            .iter()
            .filter(|c| *c == "close_project" || *c == "open_project")
            .cloned()
            .collect::<Vec<_>>()
    };
    // Nothing kept yet, but the server's history of an open project gets shorter: asked, then reopened.
    let (none, _) = common::tty(&[]);
    let answer = h.admin(keep_request(None, Some(3), false), None, &none);
    assert_eq!(h.admin_code(&answer), "confirmation-declined");
    assert!(opened(&h).is_empty());
    let done = kept(&h, h.admin_no_tty(keep_request(None, Some(3), true), None));
    assert_eq!((done.reopened, done.removed_points), (1, 0));
    assert!(done.server_running);
    assert_eq!(opened(&h), ["close_project", "open_project"]);
    assert_eq!(seen.lock().unwrap().last().unwrap().1, 3);
    assert_eq!(h.sup.project_state(PROJECT), ProjectRunState::Open);
    // Longer: the server gets it at its next opening, nothing is reopened now.
    h.server.clear();
    let done = kept(
        &h,
        h.admin_no_tty(keep_request(None, Some(10), false), None),
    );
    assert_eq!(done.reopened, 0);
    assert!(opened(&h).is_empty());
}

#[test]
fn a_layer_naming_another_term_is_said_and_keeps_the_project_open_with_its_old_term() {
    let h = Harness::new("hk-layer");
    std::fs::create_dir_all(h.root.join(".openidea")).unwrap();
    std::fs::write(
        h.root.join(".openidea/settings.toml"),
        "[files]\nlocalHistoryDays = 5\n",
    )
    .unwrap();
    h.sup.open_all();
    assert_eq!(h.sup.project_state(PROJECT), ProjectRunState::Open);
    h.server.clear();
    let done = kept(
        &h,
        h.admin_no_tty(keep_request(Some(PROJECT), Some(3), true), None),
    );
    assert_eq!(done.layer_notes.len(), 1);
    let note = &done.layer_notes[0];
    assert_eq!(
        (note.key.as_str(), note.value.as_str(), note.ours),
        ("files.localHistoryDays", "5", 3)
    );
    // Not closed: open with the term the server had.
    assert_eq!(done.reopened, 0);
    assert_eq!(done.not_reopened.len(), 1);
    assert!(
        done.not_reopened[0]
            .why
            .contains("files.localHistoryDays = 5, but the companion keeps 3"),
        "{:?}",
        done.not_reopened
    );
    assert!(!h.server.calls().contains(&"close_project".to_owned()));
    assert_eq!(h.sup.project_state(PROJECT), ProjectRunState::Open);
    let problems = h.result("companion.state", json!({}))["problems"].to_string();
    assert!(
        problems.contains("files.localHistoryDays = 5"),
        "{problems}"
    );
}

#[test]
fn a_removed_project_keeps_its_term_until_its_id_is_forgotten() {
    let h = Harness::new("hk-removed");
    let removed = h.admin_no_tty(
        AdminRequest::Remove {
            project: PROJECT.into(),
            profile: None,
        },
        None,
    );
    assert_eq!(h.admin_code(&removed), "ok");
    // By its id and by its old folder.
    let done = kept(
        &h,
        h.admin_no_tty(keep_request(Some(PROJECT), Some(30), false), None),
    );
    assert_eq!(done.id.as_deref(), Some(PROJECT));
    let by_folder = AdminRequest::HistoryKeep {
        project: Some(h.root.to_string_lossy().into_owned()),
        all: false,
        days: None,
        max_mib: Some(1024),
        reset: false,
        yes: false,
        tty: false,
    };
    assert!(kept(&h, h.admin_no_tty(by_folder, None)).changed);
    assert_eq!(
        lock(&h.sup.config).history.projects[PROJECT],
        HistoryKeep {
            days: Some(30),
            max_mib: Some(1024)
        }
    );
    let status = match h.admin_no_tty(AdminRequest::HistoryStatus { project: None }, None) {
        AdminResponse::Ok { result } => result,
        other => panic!("{other:?}"),
    };
    assert_eq!(status["projects"][0]["id"], PROJECT);
    assert_eq!(status["projects"][0]["removed"], true);
    assert_eq!(status["projects"][0]["keep"]["days"], 30);
    // A purge forgets the id, and the values with it.
    let purged = h.admin_no_tty(
        AdminRequest::HistoryPurge {
            project: PROJECT.into(),
            yes: true,
            tty: false,
        },
        None,
    );
    assert_eq!(h.admin_code(&purged), "ok");
    assert!(lock(&h.sup.config).history.is_default());
}

#[test]
fn companion_state_says_the_term_size_and_projects_with_their_own() {
    let h = Harness::new("hk-state");
    let state = || h.result("companion.state", json!({}))["history"].clone();
    assert_eq!(
        state(),
        json!({"days": 5, "maxBytes": 536_870_912, "ownProjects": 0})
    );
    kept(
        &h,
        h.admin_no_tty(keep_request(None, Some(10), false), None),
    );
    let own = AdminRequest::HistoryKeep {
        project: Some(PROJECT.into()),
        all: false,
        days: None,
        max_mib: Some(1024),
        reset: false,
        yes: true,
        tty: false,
    };
    kept(&h, h.admin_no_tty(own, None));
    assert_eq!(
        state(),
        json!({"days": 10, "maxBytes": 536_870_912, "ownProjects": 1})
    );
    // A removed project's own values are not counted.
    let removed = h.admin_no_tty(
        AdminRequest::Remove {
            project: PROJECT.into(),
            profile: None,
        },
        None,
    );
    assert_eq!(h.admin_code(&removed), "ok");
    assert_eq!(state()["ownProjects"], 0);
}

#[test]
fn history_watch_says_who_records_and_writes_only_its_key() {
    use devtab_companion_api::admin::{
        HistoryWatch, HistoryWatchShown, NotWatchedReason, ProjectWatching,
    };
    // The person chose the server's own history before.
    let h = Harness::with_config("hk-watch", |c| c.history.watch = HistoryWatch::Server);
    let gone = h.dir.path().join("gone");
    lock(&h.sup.config).projects.push(ProjectEntry {
        id: OTHER.into(),
        root: gone.clone(),
        class: ProjectClass::View,
        via: Via::Terminal,
        added_ms: 0,
        env: devtabd::config::ProjectEnv::default(),
    });
    let watch = |set: Option<HistoryWatch>| -> HistoryWatchShown {
        match h.admin_no_tty(AdminRequest::HistoryWatch { set }, None) {
            AdminResponse::Ok { result } => serde_json::from_value(result).unwrap(),
            other => panic!("{other:?}"),
        }
    };
    let config_file = h.sup.layout.config();
    let config_text = || std::fs::read_to_string(&config_file).unwrap_or_default();
    // The server's own history, for every project; the default is the companion's own.
    let shown = watch(None);
    assert_eq!(
        (shown.setting, shown.default, shown.changed),
        (HistoryWatch::Server, HistoryWatch::Own, false)
    );
    let ids: Vec<&str> = shown.projects.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, [PROJECT, OTHER]);
    assert!(
        shown
            .projects
            .iter()
            .all(|p| p.watching == ProjectWatching::Server)
    );
    assert!(!config_text().contains("watch = "));
    // The companion's own, the default: config.toml names no key; a project whose folder is not there is not
    // watched.
    let shown = watch(Some(HistoryWatch::Own));
    assert_eq!((shown.setting, shown.changed), (HistoryWatch::Own, true));
    assert_eq!(lock(&h.sup.config).history.watch, HistoryWatch::Own);
    assert!(!config_text().contains("watch = "), "{}", config_text());
    // Its watcher started with the setting: watched since now, its files not walked yet.
    assert_eq!(
        shown.projects[0].watching,
        ProjectWatching::Events {
            since_ms: 1_000_000,
            files: 0,
            full: false
        }
    );
    assert_eq!(
        shown.projects[1].watching,
        ProjectWatching::NotWatched {
            reason: NotWatchedReason::FolderGone
        }
    );
    // The same again changes nothing.
    let shown = watch(Some(HistoryWatch::Own));
    assert_eq!((shown.setting, shown.changed), (HistoryWatch::Own, false));
    // Back: config.toml names the key.
    let shown = watch(Some(HistoryWatch::Server));
    assert_eq!((shown.setting, shown.changed), (HistoryWatch::Server, true));
    assert!(
        config_text().contains("[history]\nwatch = \"server\"\n"),
        "{}",
        config_text()
    );
    // The journal has the value and whether it changed, never a project or a path.
    for (watch, changed) in [
        ("server", false),
        ("own", true),
        ("own", false),
        ("server", true),
    ] {
        assert!(
            h.journal_has_detail(&json!({"watch": watch, "changed": changed})),
            "{watch} {changed}: {:?}",
            h.journal()
        );
    }
    let root = h.root.to_string_lossy().into_owned();
    let lines: Vec<String> = h
        .journal()
        .into_iter()
        .filter(|l| l.contains("history-watch") || l.contains("history.watch"))
        .collect();
    assert_eq!(lines.len(), 4, "{lines:?}");
    assert!(
        lines.iter().all(|l| !l.contains(&root)
            && !l.contains(&*gone.to_string_lossy())
            && !l.contains(PROJECT)),
        "{lines:?}"
    );
}

#[test]
fn history_status_and_doctor_say_how_each_project_is_watched() {
    use devtab_companion_api::admin::{
        HistoryStatusShown, HistoryWatch, HistoryWatchingCounts, ProjectWatching,
    };
    let h = Harness::with_config("hk-status-watch", |c| c.history.watch = HistoryWatch::Own);
    lock(&h.sup.config).projects.push(ProjectEntry {
        id: OTHER.into(),
        root: h.dir.path().join("gone"),
        class: ProjectClass::View,
        via: Via::Terminal,
        added_ms: 0,
        env: devtabd::config::ProjectEnv::default(),
    });
    h.sup.history.sync_watching(&h.sup);
    // The first walk of the watched project.
    h.sup.run_history_jobs();
    let status = |project: Option<&str>| -> HistoryStatusShown {
        let request = AdminRequest::HistoryStatus {
            project: project.map(str::to_owned),
        };
        match h.admin_no_tty(request, None) {
            AdminResponse::Ok { result } => serde_json::from_value(result).unwrap(),
            other => panic!("{other:?}"),
        }
    };
    let all = status(None);
    assert_eq!(all.watch, HistoryWatch::Own);
    assert_eq!(
        all.watching,
        HistoryWatchingCounts {
            events: 1,
            polling: 0,
            not_watched: 1
        }
    );
    assert!(matches!(
        all.projects[0].watching,
        Some(ProjectWatching::Events {
            since_ms: 1_000_000,
            ..
        })
    ));
    let one = status(Some(PROJECT));
    let detail = one.projects[0].detail.clone().unwrap();
    let last = detail.last_check.unwrap();
    assert_eq!((last.found, last.at_start), (None, true));
    assert_eq!(detail.today.unwrap().kept, 0);
    assert_eq!(detail.server_until_ms, Some(1_000_000));
    let checks = match h.admin_no_tty(AdminRequest::Doctor, None) {
        AdminResponse::Ok { result } => result,
        other => panic!("{other:?}"),
    };
    let watching: Vec<(String, String)> = checks
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["name"] == "history watching")
        .map(|c| {
            (
                c["level"].as_str().unwrap().to_owned(),
                c["detail"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        watching,
        [(
            "warn".to_owned(),
            format!("project {OTHER} is not watched: the folder is not there")
        )]
    );
    // With the server's own history: no detail of the companion's watching, all of the server's history served.
    lock(&h.sup.config).history.watch = HistoryWatch::Server;
    h.sup.history.sync_watching(&h.sup);
    let one = status(Some(PROJECT));
    let detail = one.projects[0].detail.clone().unwrap();
    assert_eq!(one.projects[0].watching, Some(ProjectWatching::Server));
    assert_eq!(
        (detail.last_check, detail.today, detail.server_until_ms),
        (None, None, None)
    );
}
