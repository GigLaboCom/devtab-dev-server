//! Trusted folders (§3.7, §3.7а, row 4.3, gate З4): every rule of the guard; canonical folders and roots (a
//! symlink inside a folder that leads to a repository outside does not make it writable); names; removing a
//! folder lowers exactly the projects that were writable only through it; a read-only folder; the page reads the
//! list and has no way to change it; the journal records it all without paths.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::unnecessary_wraps,
    clippy::match_same_arms
)] // test code

mod common;
#[allow(unused_imports)]
use common::Canonical as _;

use common::{Harness, repo};
use devtab_companion_api::admin::{AdminRequest, AdminResponse, HistoryWatch};
use devtab_companion_api::methods::{CreatedVia, LocationMode};
use devtabd::policy::locations::{FolderRules, check_folder, check_name};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn trust(
    h: &Harness,
    folder: &Path,
    name: Option<&str>,
    mode: Option<LocationMode>,
) -> AdminResponse {
    h.admin_no_tty(
        AdminRequest::Trust {
            path: folder.to_string_lossy().into_owned(),
            name: name.map(str::to_owned),
            mode,
            origin: CreatedVia::Terminal,
            tty: false,
        },
        Some(folder),
    )
}

fn ok(h: &Harness, answer: &AdminResponse) -> Value {
    match answer {
        AdminResponse::Ok { result } => result.clone(),
        other => panic!("{other:?} ({})", h.admin_code(other)),
    }
}

fn refused(answer: &AdminResponse) -> String {
    match answer {
        AdminResponse::Error { code, message } => {
            assert_eq!(code, "refused", "{message}");
            message.clone()
        }
        other => panic!("not refused: {other:?}"),
    }
}

fn add(h: &Harness, root: &Path, write: bool) -> Value {
    let a = h.admin_no_tty(
        AdminRequest::Add {
            path: root.to_string_lossy().into_owned(),
            write,
            tty: false,
            profiles: Vec::new(),
        },
        Some(root),
    );
    ok(h, &a)
}

#[test]
fn folders_too_broad_are_refused_one_rule_at_a_time() {
    let h = Harness::new("guard");
    let home = h.home();
    let private_x = format!("{}/x", common::private_folder());
    for sub in [
        private_x.as_str(),
        "Desktop",
        "Documents/code",
        "Downloads",
        ".ssh",
        ".gnupg",
        ".config/x",
        ".aws",
        ".kube",
    ] {
        std::fs::create_dir_all(home.join(sub)).unwrap();
    }
    let rules_home = home.canonical().unwrap();
    let state = h.sup.layout.root.clone();
    let rules = FolderRules {
        home: &rules_home,
        state_dir: &state,
    };
    let refused_folders: Vec<PathBuf> = [
        PathBuf::from("/"),
        home.clone(),
        h.dir.path().to_path_buf(), // above the home folder
        PathBuf::from("/Users"),
        PathBuf::from("/Volumes"),
        PathBuf::from("/System"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/private/tmp"),
        PathBuf::from("/Library"),
        PathBuf::from("/Applications"),
        PathBuf::from("/etc"),
        home.join(common::private_folder()),
        home.join(common::private_folder()).join("x"),
        home.join("Desktop"),
        home.join("Documents"),
        home.join("Downloads"),
        state.clone(),
        home.join(".ssh"),
        home.join(".gnupg"),
        home.join(".config/x"),
        home.join(".aws"),
        home.join(".kube"),
    ]
    .into_iter()
    .collect();
    for folder in &refused_folders {
        let r = check_folder(folder, &rules);
        assert!(r.is_err(), "{} was not refused", folder.display());
        // And through the command, with the reason in words.
        if folder.exists() {
            let message = refused(&trust(&h, folder, Some("X"), None));
            assert!(!message.is_empty());
        }
    }
    // A volume root, when this machine has one under /Volumes that is not the system volume's link to /.
    if let Some(volume) = std::fs::read_dir("/Volumes")
        .ok()
        .and_then(|mut d| d.find_map(|e| e.ok().map(|e| e.path())))
    {
        assert!(
            check_folder(&volume, &rules).is_err(),
            "{}",
            volume.display()
        );
    }
    // Allowed: a folder inside ~/Documents (named, not the whole), a folder of projects outside the home folder.
    for fine in [home.join("Documents/code"), h.dir.path().join("work")] {
        std::fs::create_dir_all(&fine).unwrap();
        assert!(check_folder(&fine, &rules).is_ok(), "{}", fine.display());
    }
    // No such folder, a file.
    assert!(check_folder(&h.dir.path().join("missing"), &rules).is_err());
    std::fs::write(h.dir.path().join("f"), "x").unwrap();
    assert!(check_folder(&h.dir.path().join("f"), &rules).is_err());
    assert!(
        devtabd::state::lock(&h.sup.config).locations.is_empty(),
        "nothing refused was stored"
    );
}

#[test]
fn many_repositories_are_a_warning_not_a_refusal() {
    let h = Harness::new("many");
    let work = h.dir.path().join("work");
    for i in 0..51 {
        repo(&work, &format!("r{i}"));
    }
    let t = ok(&h, &trust(&h, &work, None, None));
    assert_eq!(t["action"], "created");
    let warnings = t["warnings"].as_array().unwrap();
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("more than 50")),
        "{warnings:?}"
    );
}

#[test]
fn names_are_checked_unique_and_change_nothing_about_inside() {
    for bad in [
        "",
        "   ",
        &"x".repeat(41),
        "a\nb",
        "Wo\u{200B}rk",
        "x\u{202E}y",
    ] {
        assert!(check_name(bad).is_err(), "{bad:?}");
    }
    assert_eq!(check_name("  Work  ").unwrap(), "Work");
    let h = Harness::new("names");
    let work = h.dir.path().join("work");
    let self_ = h.dir.path().join("self");
    let a = repo(&work, "a");
    let b = repo(&self_, "b");
    ok(&h, &trust(&h, &work, Some("Work"), None));
    let message = refused(&trust(&h, &self_, Some("work"), None));
    assert!(message.contains("named"), "{message}");
    // The default name is the folder's own; a name like another folder's changes nothing about which projects
    // are inside.
    let t = ok(&h, &trust(&h, &self_, Some("self-but-not"), None));
    assert_eq!(t["location"]["name"], "self-but-not");
    let renamed = ok(&h, &trust(&h, &work, Some("self"), None));
    assert_eq!(renamed["action"], "changed");
    add(&h, &a, false);
    add(&h, &b, false);
    let list = h.result("projects.list", json!({}));
    let of = |root: &Path| {
        let id = h.id_of(root).unwrap();
        list.as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id.as_str())
            .unwrap()
            .clone()
    };
    assert_eq!(of(&a)["locationName"], "self");
    assert_eq!(of(&b)["locationName"], "self-but-not");
    let locations = h.result("locations.list", json!({}));
    let names: Vec<&str> = locations
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["self", "self-but-not"]);
}

#[test]
fn inside_means_the_canonical_root_inside_the_canonical_folder() {
    let h = Harness::new("canonical");
    let work = h.dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let outside = repo(&h.dir.path().join("elsewhere"), "outside-repo");
    common::symlink(&outside, work.join("link")).unwrap();
    let deep = repo(&work, "client/a/shop");
    let one = repo(&work, "one");
    // Trusted through a symlink to the folder: stored canonical.
    let alias = h.dir.path().join("alias");
    common::symlink(&work, &alias).unwrap();
    let t = ok(&h, &trust(&h, &alias, Some("Work"), None));
    assert_eq!(
        t["location"]["displayPath"],
        h.sup.layout.display(&work.canonical().unwrap()),
        "{t}"
    );
    // Depth 1 and 3: writable at once.
    assert_eq!(add(&h, &one, false)["class"], "mine");
    assert_eq!(add(&h, &deep, false)["class"], "mine");
    // A symlink inside the folder to a repository outside it: not writable, from the terminal...
    let linked = add(&h, &work.join("link"), false);
    assert_eq!(linked["class"], "view");
    assert_eq!(linked["location"], Value::Null);
    // ... and from the page it needs the window (none here).
    let e = h.error(
        "project.requestAdd",
        json!({"path": work.join("link").join(".")}),
    );
    assert_eq!(
        e.code.as_str(),
        "not-found",
        "a . segment is refused as text"
    );
    h.result(
        "project.remove",
        json!({"project": h.id_of(&outside).unwrap()}),
    );
    let e = h.error("project.requestAdd", json!({"path": work.join("link")}));
    assert_eq!(e.code.as_str(), "confirmation-unavailable");
    // A trusted folder does not weaken the rules of a root: not a repository inside it is refused.
    std::fs::create_dir_all(work.join("plain")).unwrap();
    let message = refused(&h.admin_no_tty(
        AdminRequest::Add {
            path: work.join("plain").to_string_lossy().into_owned(),
            write: false,
            tty: false,
            profiles: Vec::new(),
        },
        Some(&work),
    ));
    assert!(message.contains("not a git repository"), "{message}");
}

#[test]
fn a_folder_that_moved_is_lost_and_trusts_nothing() {
    // Windows renames no folder while something in it is open, and the companion's own watching keeps the project's
    // folder open: there the folder moves while nothing watches it.
    let h = Harness::with_config("lost", |c| {
        if cfg!(windows) {
            c.history.watch = HistoryWatch::Server;
        }
    });
    let work = h.dir.path().join("work");
    let app = repo(&work, "app");
    ok(&h, &trust(&h, &work, Some("Work"), None));
    let id = add(&h, &app, false)["id"].as_str().unwrap().to_owned();
    assert_eq!(h.class_of(&id).0, "mine");
    // The folder moves; a symlink takes its place: the stored path now means another folder.
    let moved = h.dir.path().join("moved");
    std::fs::rename(&work, &moved).unwrap();
    common::symlink(&moved, &work).unwrap();
    let list = ok(&h, &h.admin_no_tty(AdminRequest::TrustList, None));
    assert_eq!(list[0]["lost"], true);
    assert_eq!(h.result("locations.list", json!({})), json!([]));
    let mut listed = h.result("projects.list", json!({}));
    let p = listed
        .as_array_mut()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id.as_str())
        .unwrap()
        .clone();
    assert_eq!(p["class"], "view");
    assert_eq!(p["location"], Value::Null);
}

#[test]
fn untrust_lowers_exactly_the_projects_writable_only_through_the_folder() {
    let h = Harness::new("untrust");
    let work = h.dir.path().join("work");
    let through = repo(&work, "through"); // writable only through the folder
    let own = repo(&work, "own"); // made writable on its own
    let person = repo(&work, "person"); // made read-only by the person
    let other = repo(&h.dir.path().join("other"), "other"); // outside, writable on its own
    let t = ok(&h, &trust(&h, &work, Some("Work"), None));
    let location_id = t["location"]["id"].as_str().unwrap().to_owned();
    add(&h, &through, false);
    add(&h, &own, true);
    add(&h, &person, false);
    ok(
        &h,
        &h.admin_no_tty(
            AdminRequest::ReadOnly {
                project: person.to_string_lossy().into_owned(),
            },
            None,
        ),
    );
    add(&h, &other, true);
    let id = |r: &Path| h.id_of(r).unwrap();
    assert_eq!(
        h.class_of(&id(&through)),
        ("mine".into(), "location".into())
    );
    let list = ok(&h, &h.admin_no_tty(AdminRequest::TrustList, None));
    assert_eq!(
        (
            list[0]["projects"].clone(),
            list[0]["mineThroughIt"].clone()
        ),
        (json!(3), json!(1))
    );
    let gone = ok(
        &h,
        &h.admin_no_tty(
            AdminRequest::Untrust {
                location: "work".into(),
            },
            None,
        ),
    );
    assert_eq!(
        (gone["lowered"].clone(), gone["action"].clone()),
        (json!(1), json!("removed"))
    );
    assert_eq!(h.class_of(&id(&through)).0, "view");
    assert_eq!(h.class_of(&id(&own)), ("mine".into(), "terminal".into()));
    assert_eq!(h.class_of(&id(&person)), ("view".into(), "person".into()));
    assert_eq!(h.class_of(&id(&other)), ("mine".into(), "terminal".into()));
    let journal = h.journal().join("\n");
    assert!(
        h.journal_has_detail(
            &json!({"by": format!("location-removed:{location_id}"), "class": ["mine", "view"]})
        ),
        "{journal}"
    );
    assert!(
        h.journal_has_detail(&json!({"action": "removed", "location": location_id})),
        "{journal}"
    );
    assert!(
        h.journal_has_detail(
            &json!({"by": format!("location:{location_id}"), "class": [null, "mine"]})
        ),
        "{journal}"
    );
    assert!(
        !journal.contains(work.to_str().unwrap()),
        "a path in the journal"
    );
}

#[test]
fn a_read_only_folder_adds_without_a_window_and_writes_nothing() {
    let h = Harness::new("read-only-folder");
    let work = h.dir.path().join("work");
    let a = repo(&work, "a");
    let b = repo(&work, "b");
    ok(&h, &trust(&h, &work, Some("Work"), None));
    add(&h, &a, false);
    assert_eq!(h.class_of(&h.id_of(&a).unwrap()).0, "mine");
    // Writable → read-only: lowers at once, without asking, from anywhere.
    let elsewhere = h.dir.path();
    let t = h.admin_no_tty(
        AdminRequest::Trust {
            path: work.to_string_lossy().into_owned(),
            name: None,
            mode: Some(LocationMode::ReadOnly),
            origin: CreatedVia::Terminal,
            tty: false,
        },
        Some(elsewhere),
    );
    assert_eq!(ok(&h, &t)["lowered"], 1);
    assert_eq!(
        h.class_of(&h.id_of(&a).unwrap()),
        ("view".into(), "location".into())
    );
    // The page adds inside without a window, read-only.
    let added = h.result("project.requestAdd", json!({"path": b}));
    assert_eq!(
        (added["class"].clone(), added["via"].clone()),
        (json!("view"), json!("location"))
    );
    // Read-only → writable is a raise: from another folder without a terminal, refused.
    let back = h.admin_no_tty(
        AdminRequest::Trust {
            path: work.to_string_lossy().into_owned(),
            name: None,
            mode: Some(LocationMode::Write),
            origin: CreatedVia::Terminal,
            tty: false,
        },
        Some(elsewhere),
    );
    assert_eq!(h.admin_code(&back), "confirmation-unavailable");
    let back = trust(&h, &work, None, Some(LocationMode::Write));
    assert_eq!(ok(&h, &back)["raised"], 2);
}

#[test]
fn trusting_another_folder_needs_the_terminal_and_the_page_has_no_way_to_trust() {
    let h = Harness::new("trust-tty");
    let work = h.dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let elsewhere = h.dir.path();
    let request = || AdminRequest::Trust {
        path: work.to_string_lossy().into_owned(),
        name: Some("Work".into()),
        mode: None,
        origin: CreatedVia::Terminal,
        tty: true,
    };
    assert_eq!(
        h.admin_code(&h.admin_no_tty(request(), Some(elsewhere))),
        "confirmation-unavailable"
    );
    let (typed, asked) = common::tty(&["work"]);
    let answer = h.admin(request(), Some(elsewhere), &typed);
    assert_eq!(h.admin_code(&answer), "ok", "{answer:?}");
    let shown = asked.lock().unwrap().concat().join("\n");
    assert!(
        shown.contains("asks to trust a folder") && shown.contains("Trusted folder: Work"),
        "{shown}"
    );
    // `init` names its own origin; `dialog` is the window's alone.
    let answer = h.admin_no_tty(
        AdminRequest::Trust {
            path: work.to_string_lossy().into_owned(),
            name: None,
            mode: None,
            origin: CreatedVia::Dialog,
            tty: false,
        },
        Some(&work),
    );
    assert_eq!(h.admin_code(&answer), "refused");
    // The page: no method creates, changes or removes a trusted folder.
    for method in [
        "locations.add",
        "locations.remove",
        "locations.set",
        "location.trust",
        "trust",
        "project.trust",
        "project.trustFolder",
        "devtab.trust",
    ] {
        let err = h.error(method, json!({"path": work}));
        assert_eq!(err.code.as_str(), "unknown-method", "{method}");
    }
    let err = h.error("locations.list", json!({"path": work}));
    assert_eq!(err.code.as_str(), "invalid-params");
    let err = h.error("project.requestAdd", json!({"path": work, "trust": true}));
    assert_eq!(err.code.as_str(), "invalid-params");
    assert_eq!(devtabd::state::lock(&h.sup.config).locations.len(), 1);
    // The window's box "trust all projects in the parent folder" — only the companion's window ticks it.
    let parent_test = Harness::new("trust-box");
    let clients = parent_test.dir.path().join("clients");
    let x = repo(&clients, "x");
    let y = repo(&clients, "y");
    parent_test.script(std::sync::Arc::new(
        devtabd::confirm::ScriptedConfirmer::answers([devtabd::confirm::Outcome::Yes {
            trust_parent: true,
            capture_env: false,
        }]),
    ));
    let added = parent_test.result("project.requestAdd", json!({"path": x}));
    assert_eq!(
        (added["class"].clone(), added["via"].clone()),
        (json!("mine"), json!("location"))
    );
    let listed = parent_test.result("locations.list", json!({}));
    assert_eq!(listed[0]["createdVia"], "dialog");
    assert_eq!(listed[0]["mode"], "write");
    // The next project there needs no window.
    let added = parent_test.result("project.requestAdd", json!({"path": y}));
    assert_eq!(added["class"], "mine");
}

#[test]
fn locations_list_is_what_the_page_sees() {
    let h = Harness::new("locations-list");
    let work = h.dir.path().join("work");
    let a = repo(&work, "a");
    ok(
        &h,
        &trust(&h, &work, Some("Work"), Some(LocationMode::ReadOnly)),
    );
    add(&h, &a, false);
    let list = h.result("locations.list", json!({}));
    assert_eq!(list.as_array().unwrap().len(), 1);
    let l = &list[0];
    assert_eq!(l["name"], "Work");
    assert_eq!(l["mode"], "read-only");
    assert_eq!(l["projects"], 1);
    assert_eq!(l["createdVia"], "terminal");
    assert_eq!(
        l["displayPath"],
        h.sup.layout.display(&work.canonical().unwrap())
    );
    assert!(l.get("id").is_none() && l.get("path").is_none(), "{l}");
    let state = h.result("project.state", json!({"project": h.id_of(&a).unwrap()}));
    assert_eq!(state["locationName"], "Work");
    assert_eq!(state["via"], "location");
}
