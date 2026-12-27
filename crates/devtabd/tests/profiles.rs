//! Browser profiles (`profiles.json`): one companion, several browser profiles, each with its own projects and
//! scratches. Two pages with different install numbers see only their own (lists, calls, subscriptions, events,
//! terminal sessions, openings); what the first start, a new number, a rollback and a broken file do; the names from
//! both sides; `devtab profile` and `--profile`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines
)] // test code

mod common;

use common::{Harness, MenuBar, PROJECT, Page};
use devtab_companion_api::admin::{AdminRequest, AdminResponse, TerminalPosition};
use devtab_companion_api::envelope::ServerFrame;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const EXT: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
const OTHER_EXT: &str = "chrome-extension://ponmlkjihgfedcbaponmlkjihgfedcba/";
const ONE: &str = "11111111-aaaa-4aaa-8aaa-111111111111";
const TWO: &str = "22222222-bbbb-4bbb-8bbb-222222222222";
const THREE: &str = "33333333-cccc-4ccc-8ccc-333333333333";

/// The `hello` of a page of the install number, older than profiles (`None`) or with `profile`.
fn hello(install: &str, profile: Option<Value>) -> Value {
    let mut hello = json!({"type": "hello", "extension": "test", "api": [1], "install": install});
    if let Some(p) = profile {
        hello["profile"] = p;
    }
    hello
}

/// A page that can ask the person, and `welcome.profile`.
fn new_page(h: &Harness, id: u64, install: &str) -> (Page, Value) {
    page_saying(h, id, install, json!({}))
}

fn page_saying(h: &Harness, id: u64, install: &str, profile: Value) -> (Page, Value) {
    let (page, welcome) = h.page_welcomed(id, Some(EXT), hello(install, Some(profile)));
    (page, serde_json::to_value(welcome.profile).unwrap())
}

/// A page of an extension older than profiles, and `welcome.profile`.
fn old_page(h: &Harness, id: u64, install: &str) -> (Page, Value) {
    let (page, welcome) = h.page_welcomed(id, Some(EXT), hello(install, None));
    (page, serde_json::to_value(welcome.profile).unwrap())
}

/// Two profiles: the first with everything there was, the second new and empty.
fn two(h: &Harness) -> (Page, Page) {
    let (one, chosen) = new_page(h, 11, ONE);
    assert_eq!(chosen["state"], "chosen");
    let (second, choose) = new_page(h, 12, TWO);
    assert_eq!(choose["state"], "choose");
    second.result("profile.choose", json!({}));
    drain(&one);
    drain(&second);
    (one, second)
}

fn ok(answer: AdminResponse) -> Value {
    match answer {
        AdminResponse::Ok { result } => result,
        other => panic!("{other:?}"),
    }
}

fn refused(answer: AdminResponse) -> (String, String) {
    match answer {
        AdminResponse::Error { code, message } => (code, message),
        other => panic!("not refused: {other:?}"),
    }
}

fn admin(h: &Harness, request: AdminRequest) -> AdminResponse {
    h.admin_no_tty(request, None)
}

/// `devtab add <root> --profile …`.
fn add(h: &Harness, root: &Path, profiles: &[&str]) -> AdminResponse {
    admin(
        h,
        AdminRequest::Add {
            path: root.to_string_lossy().into_owned(),
            write: false,
            tty: false,
            profiles: profiles.iter().map(|p| (*p).to_owned()).collect(),
        },
    )
}

fn remove(h: &Harness, project: &str, profile: Option<&str>) -> AdminResponse {
    admin(
        h,
        AdminRequest::Remove {
            project: project.to_owned(),
            profile: profile.map(str::to_owned),
        },
    )
}

fn rename(h: &Harness, profile: &str, name: &str) -> AdminResponse {
    admin(
        h,
        AdminRequest::ProfileRename {
            profile: profile.to_owned(),
            name: name.to_owned(),
        },
    )
}

fn new_scratch(h: &Harness, profile: Option<&str>) -> AdminResponse {
    admin(
        h,
        AdminRequest::ScratchNew {
            open: false,
            language: None,
            profile: profile.map(str::to_owned),
        },
    )
}

/// Another repository in the harness's folder.
fn repo(h: &Harness, name: &str) -> PathBuf {
    common::repo(h.dir.path(), name)
}

/// The ids of a list's items.
fn ids(list: &Value) -> Vec<String> {
    let mut ids: Vec<String> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

fn projects(page: &Page) -> Vec<String> {
    ids(&page.result("projects.list", json!({})))
}

fn scratches(page: &Page) -> Vec<String> {
    ids(&page.result("scratch.list", json!({})))
}

/// The page's own profile's id.
fn own(page: &Page) -> String {
    page.result("profiles.list", json!({}))["profile"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Every event waiting on a page: its name and data.
fn drain(page: &Page) -> Vec<(String, Value)> {
    std::iter::from_fn(|| page.waiting())
        .map(|frame| match frame {
            ServerFrame::Event { name, data, .. } => (name, data),
            other => panic!("not an event: {other:?}"),
        })
        .collect()
}

fn names(events: &[(String, Value)]) -> Vec<&str> {
    events.iter().map(|(name, _)| name.as_str()).collect()
}

fn stored(h: &Harness) -> Value {
    serde_json::from_slice(&std::fs::read(h.sup.layout.profiles()).unwrap()).unwrap()
}

/// `scratch.write` of a new one: its id.
fn write_scratch(page: &Page, name: &str) -> String {
    page.result(
        "scratch.write",
        json!({"name": name, "language": "plaintext", "text": name}),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

// ---------------------------------------------------------------------------------------------------------------
// Two pages

#[test]
fn a_page_sees_only_the_projects_of_its_profile() {
    let h = Harness::new("profiles-projects");
    let (one, second) = two(&h);
    assert_eq!(projects(&one), [PROJECT]);
    assert_eq!(projects(&second), Vec::<String>::new());
    // What another profile holds is answered in the words of what was never there.
    for (method, params) in [
        ("project.state", json!({})),
        ("events.subscribe", json!({})),
        ("tree.list", json!({"path": ""})),
        ("file.read", json!({"path": "README.md"})),
        ("git.status", json!({})),
        ("history.project", json!({})),
        ("project.requestMine", json!({})),
        ("project.setView", json!({})),
        ("project.remove", json!({})),
        ("history.requestPurge", json!({})),
        (
            "file.save",
            json!({"path": "a", "baseHash": "", "text": ""}),
        ),
    ] {
        let with = |id: &str| {
            let mut p = params.clone();
            p["project"] = json!(id);
            p
        };
        let foreign = second.error(method, with(PROJECT));
        let unknown = second.error(method, with("p_zzzzzzzzzz"));
        assert_eq!(foreign, unknown, "{method}");
        assert_eq!(foreign.code.as_str(), "not-found", "{method}");
    }
    assert_eq!(projects(&one), [PROJECT]);
    // Subscribed only where it is held.
    one.result("events.subscribe", json!({"project": PROJECT}));
    ok(admin(
        &h,
        AdminRequest::ReadOnly {
            project: PROJECT.into(),
        },
    ));
    assert!(names(&drain(&one)).contains(&"project.changed"));
    assert_eq!(drain(&second), []);
}

#[test]
fn a_folder_added_in_the_terminal_reaches_the_open_page_of_its_profile_at_once() {
    let h = Harness::new("profiles-terminal-add");
    let (one, second) = two(&h);
    ok(rename(&h, &own(&one), "Work"));
    ok(rename(&h, &own(&second), "Home"));
    drain(&one);
    drain(&second);
    // The second page, by name: told without asking, and the folder is in its list.
    let added = ok(add(&h, &repo(&h, "home-app"), &["home"]));
    let id = added["id"].as_str().unwrap().to_owned();
    assert_eq!(
        (&added["profiles"], &added["joined"]),
        (&json!(["Home"]), &json!(["Home"]))
    );
    assert_eq!(names(&drain(&second)), ["projects.changed"]);
    assert_eq!(projects(&second), std::slice::from_ref(&id));
    assert_eq!(drain(&one), []);
    assert_eq!(projects(&one), [PROJECT]);
    // `--profile` twice, once by the id: both pages hear it, once each.
    let both = ok(add(&h, &repo(&h, "both"), &["Work", &own(&second), "Work"]));
    assert_eq!(both["profiles"], json!(["Work", "Home"]));
    assert_eq!(names(&drain(&one)), ["projects.changed"]);
    assert_eq!(names(&drain(&second)), ["projects.changed"]);
    let both = both["id"].as_str().unwrap().to_owned();
    assert!(projects(&one).contains(&both) && projects(&second).contains(&both));
    // A folder the companion knows joins the other profile with its id; again, nothing happens.
    let again = ok(add(&h, &repo(&h, "home-app"), &["Work"]));
    assert_eq!(
        (&again["id"], &again["new"], &again["joined"]),
        (&json!(id), &json!(false), &json!(["Work"]))
    );
    assert_eq!(names(&drain(&one)), ["projects.changed"]);
    assert_eq!(drain(&second), []);
    let nothing = ok(add(&h, &repo(&h, "home-app"), &["Work"]));
    assert_eq!(nothing.get("joined"), None);
    assert_eq!(drain(&one), []);
    // A profile that is not there: nothing is added anywhere.
    let before = std::fs::read_to_string(h.sup.layout.config()).unwrap();
    let (code, message) = refused(add(&h, &repo(&h, "third"), &["Work", "Play"]));
    assert_eq!(code, "not-found");
    assert!(message.contains("Play") && message.contains("devtab profile list"));
    assert_eq!(
        std::fs::read_to_string(h.sup.layout.config()).unwrap(),
        before
    );
    // `devtab list` names the profiles.
    let list = ok(admin(&h, AdminRequest::List));
    let line = list
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == json!(both))
        .unwrap();
    assert_eq!(line["profiles"], json!(["Work", "Home"]));
}

#[test]
fn without_a_name_a_folder_goes_to_the_chosen_profile_else_the_one_active_last() {
    let mut h = Harness::new("profiles-default");
    let (one, second) = two(&h);
    let (first_id, second_id) = (own(&one), own(&second));
    let joined = |h: &Harness, name: &str| -> Value {
        let id = ok(add(h, &repo(h, name), &[]))["id"].clone();
        let profiles = stored(h)["profiles"].clone();
        let holding: Vec<Value> = profiles
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["projects"].as_array().unwrap().contains(&id))
            .map(|p| p["id"].clone())
            .collect();
        json!(holding)
    };
    one.focused(true, 1_000_000);
    second.focused(true, 999_000);
    assert_eq!(joined(&h, "a"), json!([first_id]));
    second.focused(true, 1_000_000);
    one.focused(false, 999_500);
    assert_eq!(joined(&h, "b"), json!([second_id]));
    // Chosen: whatever is active.
    let line = ok(admin(
        &h,
        AdminRequest::ProfileUse {
            profile: Some(first_id.clone()),
            none: false,
        },
    ));
    assert_eq!(
        (&line["id"], &line["used"]),
        (&json!(first_id), &json!(true))
    );
    assert_eq!(joined(&h, "c"), json!([first_id]));
    assert_eq!(
        ok(new_scratch(&h, None))["scratch"]["profiles"][0],
        line["name"]
    );
    let line = ok(admin(
        &h,
        AdminRequest::ProfileUse {
            profile: None,
            none: true,
        },
    ));
    assert_eq!(
        (&line["id"], &line["used"], &line["target"]),
        (&json!(second_id), &json!(false), &json!(true))
    );
    // Neither and both are refused.
    for (profile, none) in [(None, false), (Some(first_id.clone()), true)] {
        let (code, _) = refused(admin(&h, AdminRequest::ProfileUse { profile, none }));
        assert_eq!(code, "refused");
    }
    // No page connected: the one seen last.
    h.clock.advance(10_000);
    drop(new_page(&h, 21, ONE));
    drop((one, second));
    assert_eq!(joined(&h, "d"), json!([first_id]));
    // The only one there is.
    std::fs::remove_file(h.sup.layout.profiles()).unwrap();
    std::fs::remove_file(h.sup.layout.browser()).unwrap();
    h.restart(true);
    let added = ok(add(&h, &repo(&h, "e"), &[]));
    assert_eq!(added.get("profiles"), None, "no profile is known yet");
    let (only, _) = new_page(&h, 22, THREE);
    assert_eq!(
        projects(&only).len(),
        6,
        "the first profile holds everything"
    );
    assert_eq!(joined(&h, "f"), json!([own(&only)]));
}

#[test]
fn a_known_folder_joins_the_pages_profile_with_its_id_and_rights_and_no_window() {
    let h = Harness::mine("profiles-join");
    let confirmer = std::sync::Arc::new(devtabd::confirm::ScriptedConfirmer::answers([]));
    h.script(confirmer.clone());
    let (one, second) = two(&h);
    let others = second.result("profiles.list", json!({}));
    let theirs = others["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] != others["profile"])
        .unwrap()["projects"]
        .clone();
    assert_eq!(theirs[0]["id"], PROJECT);
    // One call with the id. Another page of the same profile hears it.
    let (beside, _) = new_page(&h, 13, TWO);
    drain(&one);
    let added = second.result("profile.addProject", json!({"project": theirs[0]["id"]}));
    assert_eq!(
        added,
        json!({"id": PROJECT, "class": "mine", "via": "terminal"})
    );
    assert_eq!(names(&drain(&beside)), ["projects.changed"]);
    assert_eq!(drain(&one), []);
    assert_eq!(projects(&second), [PROJECT]);
    assert_eq!(h.class_of(PROJECT).0, "mine");
    // The same by its path.
    one.result("project.remove", json!({"project": PROJECT}));
    assert_eq!(projects(&one), Vec::<String>::new());
    let by_path = one.result("project.requestAdd", json!({"path": h.root}));
    assert_eq!(by_path["id"], PROJECT);
    assert_eq!(projects(&one), [PROJECT]);
    assert_eq!(confirmer.shown().len(), 0, "nothing was asked");
}

#[test]
fn a_project_of_two_profiles_leaves_one_and_then_the_companion() {
    let h = Harness::mine("profiles-remove");
    let (one, second) = two(&h);
    second.result("profile.addProject", json!({"project": PROJECT}));
    for page in [&one, &second] {
        page.result("events.subscribe", json!({"project": PROJECT}));
        drain(page);
    }
    // Out of one: only its page hears it, and nothing more of the project.
    assert_eq!(
        one.result("project.remove", json!({"project": PROJECT})),
        json!({})
    );
    assert_eq!(drain(&second), []);
    assert_eq!(projects(&one), Vec::<String>::new());
    assert_eq!(projects(&second), [PROJECT]);
    assert_eq!(h.class_of(PROJECT).0, "mine", "its rights stay");
    ok(admin(
        &h,
        AdminRequest::ReadOnly {
            project: PROJECT.into(),
        },
    ));
    assert_eq!(drain(&one), []);
    assert!(names(&drain(&second)).contains(&"project.changed"));
    // From the terminal, out of a profile that does not have it; then out of the last one: gone from the companion.
    let (first_id, second_id) = (own(&one), own(&second));
    let (code, _) = refused(remove(&h, PROJECT, Some(&first_id)));
    assert_eq!(code, "refused");
    let gone = ok(remove(&h, PROJECT, Some(&second_id)));
    assert_eq!(gone["stillIn"], json!([]));
    assert_eq!(h.id_of(&h.root), None);
    assert_eq!(names(&drain(&second)), ["projects.changed"]);
    assert_eq!(
        second.code("project.state", json!({"project": PROJECT})),
        "not-found"
    );
    // Added again it has its old id, in the profile that adds it only.
    ok(add(&h, &h.root, &[&second_id]));
    assert_eq!(projects(&second), [PROJECT]);
    assert_eq!(projects(&one), Vec::<String>::new());
    // Without a name, `devtab remove` takes it out of every one.
    one.result("profile.addProject", json!({"project": PROJECT}));
    let gone = ok(remove(&h, PROJECT, None));
    assert_eq!(gone["profiles"].as_array().unwrap().len(), 2);
    assert_eq!(h.id_of(&h.root), None);
    assert_eq!(
        stored(&h)["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["projects"] != json!([]))
            .count(),
        0
    );
}

#[test]
fn a_page_sees_only_the_scratches_of_its_profile() {
    let h = Harness::new("profiles-scratches");
    let (one, second) = two(&h);
    let mine = write_scratch(&one, "mine");
    assert_eq!(drain(&second), []);
    assert_eq!(scratches(&one), std::slice::from_ref(&mine));
    assert_eq!(scratches(&second), Vec::<String>::new());
    let version = one.result("scratch.list", json!({}))[0]["version"].clone();
    for (method, params) in [
        ("scratch.read", json!({})),
        (
            "scratch.write",
            json!({"baseVersion": version, "text": "x"}),
        ),
        ("scratch.rename", json!({"name": "x"})),
        ("scratch.delete", json!({})),
    ] {
        let with = |id: &str| {
            let mut p = params.clone();
            p["id"] = json!(id);
            p
        };
        let foreign = second.error(method, with(&mine));
        assert_eq!(
            foreign,
            second.error(method, with("s_zzzzzzzzzz")),
            "{method}"
        );
        assert_eq!(foreign.code.as_str(), "not-found", "{method}");
    }
    assert_eq!(
        one.result("scratch.read", json!({"id": mine}))["text"],
        "mine"
    );
    // From the terminal, into a profile: its open page hears it at once.
    drain(&one);
    let made = ok(new_scratch(&h, Some(&own(&second))));
    let made = made["scratch"]["scratch"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let told = drain(&second);
    assert_eq!(names(&told), ["scratch.changed"]);
    assert_eq!(told[0].1["id"], json!(made));
    assert_eq!(drain(&one), []);
    assert_eq!(scratches(&second), std::slice::from_ref(&made));
    // A look at the folder tells nobody what they do not see.
    h.sup.rescan_scratches();
    let entry = h.sup.scratches.find(&mine).unwrap();
    std::fs::write(&entry.path, "changed outside the page").unwrap();
    h.sup.rescan_scratches();
    assert_eq!(names(&drain(&one)), ["scratch.changed"]);
    assert_eq!(drain(&second), []);
    // `devtab scratch list --profile`, and all of them with their profiles.
    let listed = |profile: Option<String>| ok(admin(&h, AdminRequest::ScratchList { profile }));
    assert_eq!(
        ids_of_scratches(&listed(Some(own(&second)))),
        std::slice::from_ref(&made)
    );
    assert_eq!(listed(None).as_array().unwrap().len(), 2);
    assert_eq!(listed(None)[0]["profiles"].as_array().unwrap().len(), 1);
    let (code, _) = refused(admin(
        &h,
        AdminRequest::ScratchList {
            profile: Some("nobody".into()),
        },
    ));
    assert_eq!(code, "not-found");
}

fn ids_of_scratches(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|l| l["scratch"]["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_scratch_of_two_profiles_leaves_one_and_is_then_deleted() {
    let mut h = Harness::new("profiles-scratch-delete");
    h.sup.saw_install(EXT, ONE);
    h.sup.saw_install(EXT, TWO);
    let id = write_scratch(&h.page(9, Some(EXT)), "shared");
    h.restart(true);
    let (one, _) = new_page(&h, 11, ONE);
    let (second, _) = new_page(&h, 12, TWO);
    assert_eq!(scratches(&one), std::slice::from_ref(&id));
    let all = h.page(13, Some(EXT));
    let path = h.sup.scratches.find(&id).unwrap().path;
    assert_eq!(one.result("scratch.delete", json!({"id": id})), json!({}));
    // Only this profile's page is told it is gone: the others drop nothing of theirs.
    let told = drain(&one);
    assert_eq!(names(&told), ["scratch.changed"]);
    assert_eq!(
        told[0].1,
        json!({"id": id, "deleted": true, "version": null, "name": null, "language": null})
    );
    assert_eq!(drain(&second), []);
    assert_eq!(drain(&all), []);
    assert!(path.exists());
    assert_eq!(scratches(&one), Vec::<String>::new());
    assert_eq!(scratches(&second), std::slice::from_ref(&id));
    assert_eq!(one.code("scratch.delete", json!({"id": id})), "not-found");
    // The last one deletes the file.
    second.result("scratch.delete", json!({"id": id}));
    assert!(!path.exists());
    assert_eq!(names(&drain(&second)), ["scratch.changed"]);
    assert_eq!(drain(&one), []);
    assert_eq!(names(&drain(&all)), ["scratch.changed"]);
    assert!(
        !std::fs::read_to_string(h.sup.layout.profiles())
            .unwrap()
            .contains(&id)
    );
}

#[test]
fn a_terminal_session_is_seen_by_the_profile_it_was_started_in() {
    let h = Harness::new("profiles-terminal");
    let _host = h.fake_terminals();
    let (one, second) = two(&h);
    h.sup
        .set_terminal_position(
            TerminalPosition::Allow,
            devtabd::terminal::switch::SetBy::Terminal,
            true,
        )
        .unwrap();
    drain(&one);
    drain(&second);
    let open = |page: &Page, start: Value| {
        page.call(
            "terminal.open",
            json!({"start": start, "columns": 80, "rows": 24}),
        )
    };
    let ServerFrame::Result { result, .. } = open(&one, json!({"kind": "home"})) else {
        panic!("the session did not open");
    };
    let session = result["session"].clone();
    // Counted for each page as it sees them.
    assert_eq!(
        drain(&one)
            .last()
            .map(|(n, d)| (n.clone(), d["sessions"].clone())),
        Some(("terminal.changed".into(), json!(1)))
    );
    assert_eq!(drain(&second), []);
    let sessions = |page: &Page| page.result("terminal.state", json!({}))["sessions"].clone();
    assert_eq!(sessions(&one)[0]["session"], session);
    assert_eq!(sessions(&second), json!([]));
    let code = |frame: ServerFrame| match frame {
        ServerFrame::Error { error, .. } => error,
        other => panic!("not refused: {other:?}"),
    };
    for method in ["terminal.attach", "terminal.end"] {
        let foreign = second.error(method, json!({"session": session}));
        let mut unknown = second.error(method, json!({"session": "t_zzzzzzzzzz"}));
        assert_eq!(foreign.code.as_str(), "session-gone", "{method}");
        unknown.data = Some(json!({"session": session}));
        assert_eq!(foreign, unknown, "{method}");
    }
    let like = code(open(&second, json!({"kind": "like", "session": session})));
    assert_eq!(like.code.as_str(), "session-gone");
    let project = code(open(
        &second,
        json!({"kind": "project", "project": PROJECT}),
    ));
    assert_eq!(project.code.as_str(), "not-found");
    assert!(matches!(
        open(&one, json!({"kind": "project", "project": PROJECT})),
        ServerFrame::Result { .. }
    ));
    // What the person started in a terminal belongs to every profile, and the terminal sees all.
    let _mirror = h.sup.terminals.add_mirror("make".into(), 80, 24).unwrap();
    assert_eq!(sessions(&second).as_array().unwrap().len(), 1);
    assert_eq!(sessions(&one).as_array().unwrap().len(), 3);
    let shown = ok(admin(&h, AdminRequest::TerminalStatus));
    assert_eq!(shown["sessions"].as_array().unwrap().len(), 3);
}

#[test]
fn an_opening_goes_to_a_page_whose_profile_holds_it() {
    let h = Harness::new("profiles-openings");
    let (one, second) = two(&h);
    std::fs::write(h.root.join("README.md"), "a\n").unwrap();
    // The other page has the focus, and is passed over.
    one.focused(false, 900_000);
    second.focused(true, 1_000_000);
    drain(&one);
    drain(&second);
    let opened = h.opened(&h.root.join("README.md"));
    assert_eq!(opened["target"], "project");
    let token = one
        .open_requested()
        .expect("told to the page that holds the project");
    assert_eq!(drain(&second), []);
    assert_eq!(
        second.result("openFile.pending", json!({})),
        json!({"tokens": []})
    );
    assert_eq!(
        second.code("openFile.claim", json!({"token": token})),
        "not-found"
    );
    let claimed = one.result("openFile.claim", json!({"token": token}));
    assert_eq!(claimed["project"], PROJECT);
    // A file of no project goes to the page with the focus, as before.
    let note = h.home().join("note.md");
    std::fs::write(&note, "a\n").unwrap();
    assert_eq!(h.opened(&note)["target"], "file");
    assert!(second.open_requested().is_some());
    assert_eq!(drain(&one), []);
}

// ---------------------------------------------------------------------------------------------------------------
// Which profile a page is

#[test]
fn the_first_start_gives_each_known_browser_a_profile_that_holds_everything() {
    let mut h = Harness::new("profiles-first-start");
    h.sup.saw_install(EXT, ONE);
    h.clock.advance(5000);
    h.sup.saw_install(EXT, TWO);
    // The same number under another extension is the same profile.
    h.sup.saw_install(OTHER_EXT, ONE);
    let id = write_scratch(&h.page(9, Some(EXT)), "kept");
    assert!(!h.sup.layout.profiles().exists());
    h.restart(true);
    let file = stored(&h);
    assert_eq!(file["version"], 1);
    let profiles = file["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 2);
    for p in profiles {
        assert_eq!(p["projects"], json!([PROJECT]));
        assert_eq!(p["scratches"], json!([id]));
        assert_eq!(p["named"], false);
        let name = p["name"].as_str().unwrap();
        assert!(name.starts_with("DevTabDev-") && name.len() == 14, "{name}");
    }
    assert_ne!(profiles[0]["name"], profiles[1]["name"]);
    if cfg!(unix) {
        assert_eq!(common::mode_bits(h.sup.layout.profiles()), 0o600);
    }
    // Nothing is asked of them, whatever their extension's version, and nothing is hidden.
    for (n, (page, said)) in [new_page(&h, 11, ONE), old_page(&h, 12, TWO)]
        .iter()
        .enumerate()
    {
        assert_eq!(said["state"], "chosen", "{n}");
        assert_eq!(projects(page), [PROJECT]);
        assert_eq!(scratches(page), std::slice::from_ref(&id));
    }
    // The next start makes no more of them.
    let ids_before: Vec<Value> = profiles.iter().map(|p| p["id"].clone()).collect();
    h.restart(true);
    let after = stored(&h);
    let ids_after: Vec<Value> = after["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].clone())
        .collect();
    assert_eq!(ids_before, ids_after);
}

#[test]
fn a_new_number_gets_everything_or_the_person_is_asked() {
    let h = Harness::new("profiles-new-number");
    let id = write_scratch(&h.page(9, Some(EXT)), "there");
    // A new extension and no other profile: everything, and no question.
    let (one, said) = new_page(&h, 11, ONE);
    assert_eq!(said["state"], "chosen");
    assert_eq!(
        (projects(&one), scratches(&one)),
        (vec![PROJECT.to_owned()], vec![id.clone()])
    );
    // An older extension, another profile there: everything, as before.
    let (old, said) = old_page(&h, 12, TWO);
    assert_eq!(said["state"], "chosen");
    assert_eq!(
        (projects(&old), scratches(&old)),
        (vec![PROJECT.to_owned()], vec![id.clone()])
    );
    // A new extension, others there: the person is asked, and until then nothing is listed.
    let (third, said) = new_page(&h, 13, THREE);
    assert_eq!(said["state"], "choose");
    let choices = said["profiles"].as_array().unwrap();
    assert_eq!(choices.len(), 2);
    for c in choices {
        assert_eq!((&c["projects"], &c["scratches"]), (&json!(1), &json!(1)));
        assert_eq!(c["seenMs"], 1_000_000);
        assert!(c["name"].as_str().unwrap().starts_with("DevTabDev-"));
    }
    for (method, params) in [
        ("projects.list", json!({})),
        ("project.state", json!({"project": PROJECT})),
        ("events.subscribe", json!({"project": PROJECT})),
        ("project.requestAdd", json!({"path": h.root})),
        ("project.chooseFolder", json!({})),
        ("scratch.list", json!({})),
        (
            "scratch.write",
            json!({"name": "a", "language": "plaintext", "text": ""}),
        ),
        ("terminal.state", json!({})),
        ("profile.setName", json!({"name": "Work"})),
        ("profile.addProject", json!({"project": PROJECT})),
    ] {
        let e = third.error(method, params);
        assert_eq!(e.code.as_str(), "profile-not-chosen", "{method}");
        assert_eq!(e.data, Some(json!({"reason": "choose"})), "{method}");
    }
    for method in [
        "companion.state",
        "locations.list",
        "openFile.list",
        "update.status",
    ] {
        assert_eq!(third.code(method, json!({})), "ok", "{method}");
    }
    let listed = third.result("profiles.list", json!({}));
    assert_eq!(listed.get("profile"), None);
    assert_eq!(listed["profiles"].as_array().unwrap().len(), 2);
    // Events of projects and scratches do not reach it.
    drain(&third);
    write_scratch(&one, "more");
    ok(add(&h, &repo(&h, "more"), &[&own(&one)]));
    assert_eq!(drain(&third), []);
    // It continues as the first: the number joins it.
    let chosen = third.result("profile.choose", json!({"profile": own(&one)}));
    assert_eq!(chosen["id"], json!(own(&one)));
    assert_eq!(projects(&third), projects(&one));
    assert_eq!(scratches(&third), scratches(&one));
    // Said twice: the same answer; another one: refused, with the one it has.
    assert_eq!(
        third.result("profile.choose", json!({"profile": own(&one)})),
        chosen
    );
    for other in [json!({}), json!({"profile": own(&old)})] {
        let e = third.error("profile.choose", other);
        assert_eq!(e.code.as_str(), "profile-chosen");
        assert_eq!(e.data, Some(json!({"profile": own(&one)})));
    }
    // Next time it is known.
    let (again, said) = new_page(&h, 14, THREE);
    assert_eq!(
        (&said["state"], &said["id"]),
        (&json!("chosen"), &chosen["id"])
    );
    assert_eq!(projects(&again), projects(&one));
}

#[test]
fn a_page_without_a_number_or_a_named_origin_sees_everything_as_before() {
    let h = Harness::new("profiles-no-number");
    let (_one, second) = two(&h);
    let plain = json!({"type": "hello", "extension": "test", "api": [1]});
    let mut malformed = plain.clone();
    malformed["install"] = json!("short");
    for (n, origin, said) in [
        (21, Some(EXT), plain.clone()),
        (22, None, hello(TWO, Some(json!({})))),
        (23, Some(EXT), malformed),
    ] {
        let (page, welcome) = h.page_welcomed(n, origin, said);
        assert_eq!(welcome.profile, None, "{n}");
        assert_eq!(projects(&page), [PROJECT], "{n}");
        let e = page.error("profile.choose", json!({}));
        assert_eq!(e.code.as_str(), "profile-not-chosen", "{n}");
        assert_eq!(e.data, Some(json!({"reason": "no-install"})), "{n}");
        // It adds where the terminal does, and removes for everybody.
        assert_eq!(page.result("profiles.list", json!({})).get("profile"), None);
    }
    assert_eq!(projects(&second), Vec::<String>::new());
}

#[test]
fn the_later_name_counts_whichever_side_gave_it() {
    let h = Harness::new("profiles-names");
    let named = |name: &str, at: u64| json!({"name": name, "namedMs": at});
    // The page's name comes with its first `hello`.
    let (page, said) = page_saying(&h, 11, ONE, named("Work", 900_000));
    assert_eq!(
        (&said["name"], &said["named"], &said["namedMs"]),
        (&json!("Work"), &json!(true), &json!(900_000))
    );
    let id = own(&page);
    // Renamed in the terminal: the open page is told its own profile with the new name and time.
    ok(rename(&h, "work", "Office"));
    let told = drain(&page);
    assert_eq!(names(&told), ["profiles.changed"]);
    assert_eq!(
        told[0].1,
        json!({"profile": {"id": id, "name": "Office", "named": true, "namedMs": 1_000_000}})
    );
    // A closed page comes with the older name: the companion's counts, and `welcome` says it.
    let (_, said) = page_saying(&h, 12, ONE, named("Work", 900_000));
    assert_eq!(
        (&said["name"], &said["namedMs"]),
        (&json!("Office"), &json!(1_000_000))
    );
    // The page's is later (typed while the companion was not running): it counts.
    h.clock.advance(10_000);
    drain(&page);
    let (_, said) = page_saying(&h, 13, ONE, named("Desk", 1_005_000));
    assert_eq!(
        (&said["name"], &said["namedMs"]),
        (&json!("Desk"), &json!(1_005_000))
    );
    assert_eq!(names(&drain(&page)), ["profiles.changed"]);
    // A clock ahead does not make a name that nothing can change.
    let (_, said) = page_saying(&h, 14, ONE, named("Future", u64::MAX));
    assert_eq!(
        (&said["name"], &said["namedMs"]),
        (&json!("Future"), &json!(1_010_000))
    );
    // From the page's settings, in the same millisecond: the last word.
    let set = page.result("profile.setName", json!({"name": "Studio"}));
    assert_eq!(
        (&set["name"], &set["namedMs"]),
        (&json!("Studio"), &json!(1_010_001))
    );
    // A name against the rules is not kept, and the page goes on.
    for bad in ["", "a/b", " a", "a\u{202e}b", &"x".repeat(101)] {
        let (p, said) = page_saying(&h, 15, ONE, named(bad, u64::MAX));
        assert_eq!(said["name"], "Studio", "{bad:?}");
        let e = p.error("profile.setName", json!({"name": bad}));
        assert_eq!(e.code.as_str(), "invalid-params");
        assert_eq!(e.data, Some(json!({"field": "name"})));
        assert_eq!(refused(rename(&h, "Studio", bad)).0, "refused");
    }
    // Two of one name: the terminal needs the id.
    let (second, _) = page_saying(&h, 16, TWO, named("studio", 1));
    second.result("profile.choose", json!({}));
    let (code, message) = refused(rename(&h, "Studio", "x"));
    assert_eq!(code, "refused");
    assert!(
        message.contains(&id) && message.contains(&own(&second)),
        "{message}"
    );
    assert_eq!(ok(rename(&h, &id, "x"))["name"], "x");
    // The journal names no profile by its name.
    let journal = h.journal().join("\n");
    for name in ["Office", "Studio", "Desk", "Work"] {
        assert!(!journal.contains(name), "{name}");
    }
}

#[test]
fn a_default_name_grows_when_another_profile_has_it() {
    let h = Harness::new("profiles-default-name");
    let (one, said) = new_page(&h, 11, ONE);
    let short = said["name"].as_str().unwrap().to_owned();
    // The name the second would get, taken by the first.
    let hash = devtabd::api::text_hash(TWO);
    one.result(
        "profile.setName",
        json!({"name": format!("DevTabDev-{}", &hash[..4])}),
    );
    let (_, said) = old_page(&h, 12, TWO);
    assert_eq!(said["name"], json!(format!("DevTabDev-{}", &hash[..6])));
    assert_eq!(
        short,
        format!("DevTabDev-{}", &devtabd::api::text_hash(ONE)[..4])
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Updates, rollbacks, a file that cannot be read

#[test]
fn after_the_update_nothing_is_missing_and_what_is_new_stays_in_its_profile() {
    for old_extension in [true, false] {
        let mut h = Harness::new("profiles-update");
        h.sup.saw_install(EXT, ONE);
        h.sup.saw_install(EXT, TWO);
        let before = write_scratch(&h.page(9, Some(EXT)), "before");
        h.restart(true);
        let connect = |id: u64, install: &str| {
            if old_extension {
                old_page(&h, id, install).0
            } else {
                page_saying(&h, id, install, json!({"name": "Work", "namedMs": 900_000})).0
            }
        };
        let (one, second) = (connect(11, ONE), connect(12, TWO));
        for page in [&one, &second] {
            assert_eq!(projects(page), [PROJECT]);
            assert_eq!(scratches(page), std::slice::from_ref(&before));
            drain(page);
        }
        let made = write_scratch(&one, "new");
        let added = ok(add(&h, &repo(&h, "new-app"), &[&own(&one)]))["id"].clone();
        assert_eq!(drain(&second), []);
        assert_eq!(projects(&second), [PROJECT]);
        assert_eq!(scratches(&second), std::slice::from_ref(&before));
        assert!(json!(projects(&one)).as_array().unwrap().contains(&added));
        assert!(scratches(&one).contains(&made));
        // The name from the page's settings is the one the terminal shows.
        let shown = ok(admin(&h, AdminRequest::ProfileList))[0]["name"].clone();
        if old_extension {
            assert!(shown.as_str().unwrap().starts_with("DevTabDev-"), "{shown}");
        } else {
            assert_eq!(shown, "Work");
        }
    }
}

#[test]
fn the_version_before_reads_its_own_files_and_what_it_adds_gets_a_profile_afterwards() {
    let mut h = Harness::new("profiles-rollback");
    let (one, second) = two(&h);
    let (first_id, second_id) = (own(&one), own(&second));
    let mine = write_scratch(&one, "one");
    let theirs = write_scratch(&second, "two");
    ok(add(&h, &repo(&h, "second"), &[&second_id]));
    // Nothing of a profile in the files the version before reads: it refuses a field it does not know.
    let config = std::fs::read_to_string(h.sup.layout.config()).unwrap();
    let file: toml::Table = config.parse().unwrap();
    let names = |table: &toml::Table| table.keys().cloned().collect::<Vec<_>>();
    assert_eq!(
        names(&file),
        [
            "delete",
            "limits",
            "locations",
            "projects",
            "removed",
            "server",
            "version"
        ]
    );
    for project in file["projects"].as_array().unwrap() {
        assert_eq!(
            names(project.as_table().unwrap()),
            ["added_ms", "class", "id", "root", "via"]
        );
    }
    assert!(!config.contains("maxProfileNameChars"));
    assert!(!config.contains(&first_id) && !config.contains(&second_id));
    for id in [&mine, &theirs] {
        let meta = h
            .sup
            .scratches
            .dir()
            .join(".meta")
            .join(format!("{id}.json"));
        let record: Value = serde_json::from_slice(&std::fs::read(meta).unwrap()).unwrap();
        let mut keys: Vec<&String> = record.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, ["created", "language", "name"]);
    }
    assert_eq!(
        h.sup
            .scratches
            .dir()
            .read_dir()
            .unwrap()
            .filter(|e| {
                let name = e.as_ref().unwrap().file_name();
                !name.to_string_lossy().starts_with('.')
            })
            .count(),
        2,
        "one folder for all"
    );
    // The version before ran: it added a project and a scratch, and removed another; `profiles.json` lay untouched.
    drop((one, second));
    let left = {
        let mut config = h.sup.config.lock().unwrap();
        let mut other = config.projects[0].clone();
        other.id = "p_bbbbbbbbbb".into();
        other.root = repo(&h, "from-before");
        config.projects.push(other);
        config.projects.retain(|p| p.id != PROJECT);
        config.projects.len()
    };
    assert_eq!(left, 2);
    let outside = h
        .sup
        .scratches
        .create("before", "plaintext", b"x", 100, 1)
        .unwrap()
        .summary
        .id;
    h.sup.scratches.delete(&mine, 1).unwrap();
    h.restart(true);
    let (one, said) = new_page(&h, 21, ONE);
    assert_eq!(
        (&said["state"], &said["id"]),
        (&json!("chosen"), &json!(first_id))
    );
    let (second, _) = new_page(&h, 22, TWO);
    // Who held what holds it; what came without a profile is in all; what is no more is in none.
    assert_eq!(projects(&one), ["p_bbbbbbbbbb"]);
    assert_eq!(projects(&second).len(), 2);
    assert_eq!(scratches(&one), std::slice::from_ref(&outside));
    let mut both = vec![outside, theirs];
    both.sort();
    assert_eq!(scratches(&second), both);
    // The scratch the version before deleted is in no list and no count, though its id is still noted.
    let listed = one.result("profiles.list", json!({}));
    assert_eq!(listed["profiles"][0]["scratches"], 1);
    assert!(!scratches(&one).contains(&mine));
    // With a chosen profile, only there.
    ok(admin(
        &h,
        AdminRequest::ProfileUse {
            profile: Some(first_id),
            none: false,
        },
    ));
    let late = h
        .sup
        .scratches
        .create("late", "plaintext", b"x", 100, 1)
        .unwrap()
        .summary
        .id;
    // Also while it runs: given a profile before anybody hears of it.
    drain(&one);
    drain(&second);
    h.sup.rescan_scratches();
    h.sup.rescan_scratches();
    assert!(scratches(&one).contains(&late));
    assert!(!scratches(&second).contains(&late));
    assert_eq!(drain(&second), []);
}

#[test]
fn a_config_that_cannot_be_read_takes_no_project_out_of_a_profile() {
    let mut h = Harness::new("profiles-no-config");
    let (one, _) = new_page(&h, 11, ONE);
    drop(one);
    let before = stored(&h)["profiles"][0]["projects"].clone();
    let projects = std::mem::take(&mut h.sup.config.lock().unwrap().projects);
    h.restart(false);
    assert_eq!(stored(&h)["profiles"][0]["projects"], before);
    // Read again: as it was.
    h.sup.config.lock().unwrap().projects = projects;
    h.restart(true);
    assert_eq!(stored(&h)["profiles"][0]["projects"], before);
}

#[test]
fn a_file_that_cannot_be_read_gives_errors_and_is_never_written_over() {
    let mut h = Harness::new("profiles-broken");
    let _host = h.fake_terminals();
    let (one, second) = two(&h);
    write_scratch(&one, "kept");
    drop((one, second));
    let mut newer = stored(&h);
    newer["version"] = json!(2);
    let mut shapeless = stored(&h);
    shapeless["profiles"][0]["projects"] = json!("all");
    for (n, broken) in [
        "{\"version\": 1, \"profiles\": [".to_owned(),
        newer.to_string(),
        shapeless.to_string(),
        "{}".to_owned(),
        String::new(),
    ]
    .iter()
    .enumerate()
    {
        std::fs::write(h.sup.layout.profiles(), broken).unwrap();
        h.restart(true);
        for (at, install) in [(21, ONE), (22, THREE)] {
            let (page, said) = new_page(&h, at, install);
            assert_eq!(said, json!({"state": "unavailable"}), "{n}");
            for (method, params) in [
                ("projects.list", json!({})),
                ("scratch.list", json!({})),
                ("project.state", json!({"project": PROJECT})),
                ("terminal.state", json!({})),
                ("profiles.list", json!({})),
                ("profile.choose", json!({})),
                ("profile.setName", json!({"name": "Work"})),
                ("profile.addProject", json!({"project": PROJECT})),
            ] {
                let e = page.error(method, params);
                assert_eq!(e.code.as_str(), "internal", "{n} {method}");
                assert!(
                    e.message.contains("profiles.json"),
                    "{n} {method}: {}",
                    e.message
                );
            }
            // The page is told where to look.
            let state = page.result("companion.state", json!({}));
            assert!(
                state["problems"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|p| p.as_str().unwrap().starts_with("profiles.json")),
                "{n} {state}"
            );
        }
        // An older extension too: an error, never a list that is short.
        let (old, _) = old_page(&h, 23, TWO);
        assert_eq!(old.code("scratch.list", json!({})), "internal");
        // The terminal works, but for what needs a profile.
        assert_eq!(
            ok(admin(&h, AdminRequest::List)).as_array().unwrap().len(),
            n + 1
        );
        ok(add(&h, &repo(&h, &format!("added-{n}")), &[]));
        for refusal in [
            add(&h, &h.root, &["Work"]),
            admin(&h, AdminRequest::ProfileList),
            rename(&h, "Work", "x"),
            admin(
                &h,
                AdminRequest::ProfileClear {
                    profile: "Work".into(),
                },
            ),
        ] {
            assert_eq!(refused(refusal).0, "internal");
        }
        assert_eq!(
            &std::fs::read_to_string(h.sup.layout.profiles()).unwrap(),
            broken
        );
    }
    // Moved away: every known browser holds everything again.
    std::fs::remove_file(h.sup.layout.profiles()).unwrap();
    h.restart(true);
    let (page, said) = new_page(&h, 31, ONE);
    assert_eq!(said["state"], "chosen");
    assert_eq!(projects(&page).len(), 6);
    assert_eq!(scratches(&page).len(), 1);
}

#[test]
fn what_a_later_version_wrote_beside_is_kept() {
    let mut h = Harness::new("profiles-later-fields");
    let (one, _) = new_page(&h, 11, ONE);
    let mut file = stored(&h);
    file["later"] = json!({"a": 1});
    file["profiles"][0]["colour"] = json!("blue");
    std::fs::write(h.sup.layout.profiles(), file.to_string()).unwrap();
    drop(one);
    h.restart(true);
    let (one, _) = new_page(&h, 12, ONE);
    one.result("profile.setName", json!({"name": "Work"}));
    let after = stored(&h);
    assert_eq!(after["later"], json!({"a": 1}));
    assert_eq!(after["profiles"][0]["colour"], "blue");
    assert_eq!(after["profiles"][0]["name"], "Work");
}

// ---------------------------------------------------------------------------------------------------------------
// `devtab profile`

#[test]
fn clear_takes_out_only_what_another_profile_has() {
    let mut h = Harness::new("profiles-clear");
    h.sup.saw_install(EXT, ONE);
    h.sup.saw_install(EXT, TWO);
    let shared = write_scratch(&h.page(9, Some(EXT)), "shared");
    h.restart(true);
    let (one, _) = new_page(&h, 11, ONE);
    let (second, _) = new_page(&h, 12, TWO);
    let only = ok(add(&h, &repo(&h, "only"), &[&own(&one)]))["id"].clone();
    let own_scratch = write_scratch(&one, "own");
    one.result("events.subscribe", json!({"project": PROJECT}));
    drain(&one);
    drain(&second);
    let cleared = ok(admin(&h, AdminRequest::ProfileClear { profile: own(&one) }));
    assert_eq!(cleared["projects"].as_array().unwrap().len(), 1);
    assert_eq!(cleared["scratches"], json!(["shared"]));
    assert!(
        cleared["projectsLeft"][0]
            .as_str()
            .unwrap()
            .ends_with("only")
    );
    assert_eq!(cleared["scratchesLeft"], json!(["own"]));
    assert_eq!(
        (
            &cleared["profile"]["projects"],
            &cleared["profile"]["scratches"]
        ),
        (&json!(1), &json!(1))
    );
    // The open page of the profile hears it; the other keeps everything and hears no loss.
    let told = drain(&one);
    assert_eq!(
        names(&told),
        ["projects.changed", "scratch.changed", "profiles.changed"]
    );
    assert_eq!(told[1].1["id"], json!(shared));
    assert_eq!(told[1].1["deleted"], true);
    assert_eq!(names(&drain(&second)), ["profiles.changed"]);
    assert_eq!(json!(projects(&one)), json!([only]));
    assert_eq!(scratches(&one), [own_scratch]);
    assert_eq!(projects(&second), [PROJECT]);
    assert_eq!(scratches(&second), [shared]);
    assert_eq!(h.id_of(&h.root).as_deref(), Some(PROJECT));
    // Again there is nothing to take out.
    let cleared = ok(admin(&h, AdminRequest::ProfileClear { profile: own(&one) }));
    assert_eq!(
        (&cleared["projects"], &cleared["scratches"]),
        (&json!([]), &json!([]))
    );
}

#[test]
fn the_list_says_what_each_profile_has_and_where_the_next_folder_goes() {
    let h = Harness::new("profiles-list");
    assert_eq!(ok(admin(&h, AdminRequest::ProfileList)), json!([]));
    let (one, second) = two(&h);
    second.focused(true, 1_000_000);
    h.clock.advance(60_000);
    drop(one);
    let list = ok(admin(&h, AdminRequest::ProfileList));
    assert_eq!(
        (
            &list[0]["projects"],
            &list[0]["connected"],
            &list[0]["target"],
            &list[0]["seenMs"]
        ),
        (&json!(1), &json!(false), &json!(false), &json!(1_000_000))
    );
    assert_eq!(
        (
            &list[1]["projects"],
            &list[1]["connected"],
            &list[1]["target"],
            &list[1]["seenMs"]
        ),
        (&json!(0), &json!(true), &json!(true), &json!(1_060_000))
    );
    let doctor = ok(admin(&h, AdminRequest::Doctor)).to_string();
    assert!(doctor.contains("browser profiles"), "{doctor}");
}

// ---------------------------------------------------------------------------------------------------------------
// Which browser a profile is in

fn says(page: &Page, browser: &str) {
    page.result("profile.setBrowser", json!({ "browser": browser }));
}

/// `profiles.list`: each profile's name and browsers.
fn browsers(page: &Page) -> Vec<(String, Value)> {
    page.result("profiles.list", json!({}))["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["name"].as_str().unwrap().to_owned(),
                p.get("browsers").cloned().unwrap_or_default(),
            )
        })
        .collect()
}

#[test]
fn a_page_says_its_browser_on_each_connection_and_the_others_see_it() {
    let mut h = Harness::new("profiles-browser");
    // Both were there before the companion knew browsers.
    let (one, second) = two(&h);
    one.result("profile.setName", json!({"name": "Work"}));
    second.result("profile.setName", json!({"name": "Home"}));
    let known =
        |work: Value, home: Value| vec![("Work".to_owned(), work), ("Home".to_owned(), home)];
    assert_eq!(browsers(&one), known(Value::Null, Value::Null));
    says(&one, "chrome");
    assert_eq!(browsers(&second), known(json!(["chrome"]), Value::Null));
    says(&second, "firefox");
    assert_eq!(browsers(&one), known(json!(["chrome"]), json!(["firefox"])));
    let list = ok(admin(&h, AdminRequest::ProfileList));
    assert_eq!(
        (&list[0]["browsers"], &list[1]["browsers"]),
        (&json!(["chrome"]), &json!(["firefox"]))
    );
    // Said again on every connection: nothing is written, and the journal has one line for each that was new.
    let file = stored(&h);
    let lines = |h: &Harness| {
        h.journal()
            .iter()
            .filter(|l| l.contains("profile.setBrowser"))
            .count()
    };
    assert_eq!(lines(&h), 2);
    let (again, _) = new_page(&h, 13, ONE);
    says(&again, "chrome");
    assert_eq!((stored(&h), lines(&h)), (file, 2));
    drop((one, second, again));
    // Kept over a restart; the number is what it is kept with, so the last word counts.
    h.restart(true);
    let (again, _) = new_page(&h, 14, ONE);
    assert_eq!(
        browsers(&again),
        known(json!(["chrome"]), json!(["firefox"]))
    );
    says(&again, "chromium");
    assert_eq!(
        browsers(&again),
        known(json!(["chromium"]), json!(["firefox"]))
    );
}

#[test]
fn a_browser_said_before_the_choice_goes_with_it() {
    let h = Harness::new("profiles-browser-choice");
    let (one, _) = new_page(&h, 11, ONE);
    one.result("profile.setName", json!({"name": "Work"}));
    says(&one, "chrome");
    let (second, said) = new_page(&h, 12, TWO);
    assert_eq!(said["state"], "choose");
    says(&second, "firefox");
    let asked = stored(&h);
    assert_eq!(asked["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(asked["profiles"][0]["browsers"], json!({ONE: "chrome"}));
    // Continued as the first: two browsers are one profile, in the order they came.
    second.result("profile.choose", json!({"profile": own(&one)}));
    assert_eq!(
        browsers(&one),
        [("Work".to_owned(), json!(["chrome", "firefox"]))]
    );
    // A second Firefox of it is no third browser; a new profile has its own.
    let (third, _) = new_page(&h, 13, THREE);
    says(&third, "firefox");
    third.result("profile.choose", json!({}));
    assert_eq!(
        browsers(&one),
        [
            ("Work".to_owned(), json!(["chrome", "firefox"])),
            ("Firefox".to_owned(), json!(["firefox"]))
        ]
    );
}

#[test]
fn a_name_nobody_gave_is_the_browsers_and_no_name_changes_later() {
    let h = Harness::new("profiles-browser-name");
    // The first profile is made by `hello`, before the page can say its browser: it is named with it.
    let (one, said) = new_page(&h, 11, ONE);
    assert!(said["name"].as_str().unwrap().starts_with("DevTabDev-"));
    says(&one, "chrome");
    let told = drain(&one);
    assert_eq!(names(&told), ["profiles.changed"]);
    assert_eq!(
        (
            &told[0].1["profile"]["name"],
            &told[0].1["profile"]["named"]
        ),
        (&json!("Chrome"), &json!(false))
    );
    // Another word on the same connection, and a later connection: the name stays.
    says(&one, "edge");
    let (again, said) = new_page(&h, 12, ONE);
    says(&again, "brave");
    assert_eq!(said["name"], "Chrome");
    assert_eq!(browsers(&one), [("Chrome".to_owned(), json!(["brave"]))]);
    // The second of a browser has 4 characters of its number after the name, whatever the case of the other.
    ok(rename(&h, "Chrome", "chrome"));
    let hash = devtabd::api::text_hash(TWO);
    let (second, _) = new_page(&h, 13, TWO);
    says(&second, "chrome");
    let chosen = second.result("profile.choose", json!({}));
    assert_eq!(chosen["name"], json!(format!("Chrome-{}", &hash[..4])));

    // A profile there was before the companion knew browsers keeps the name it has.
    let h = Harness::new("profiles-browser-name-before");
    let (before, said) = new_page(&h, 11, ONE);
    drop(before);
    let (page, _) = new_page(&h, 12, ONE);
    says(&page, "chrome");
    assert_eq!(
        browsers(&page),
        [(said["name"].as_str().unwrap().to_owned(), json!(["chrome"]))]
    );
}

#[test]
fn an_older_extension_is_known_by_its_origin_where_that_tells_the_browser() {
    let h = Harness::new("profiles-browser-origin");
    let edge = format!(
        "chrome-extension://{}/",
        devtab_companion_api::EDGE_STORE_EXTENSION_ID
    );
    let from = |id: u64, origin: &str, install: &str| {
        h.page_welcomed(id, Some(origin), hello(install, Some(json!({}))))
            .0
    };
    let one = from(11, devtab_companion_api::firefox::EXTENSION_ID, ONE);
    assert_eq!(browsers(&one), [("Firefox".to_owned(), json!(["firefox"]))]);
    let second = from(12, &edge, TWO);
    second.result("profile.choose", json!({}));
    let third = from(13, EXT, THREE);
    third.result("profile.choose", json!({}));
    let hash = devtabd::api::text_hash(THREE);
    assert_eq!(
        browsers(&one),
        [
            ("Firefox".to_owned(), json!(["firefox"])),
            ("Edge".to_owned(), json!(["edge"])),
            (format!("DevTabDev-{}", &hash[..4]), Value::Null)
        ]
    );
}

#[test]
fn a_browser_of_a_later_version_is_kept_and_not_said() {
    let mut h = Harness::new("profiles-browser-later");
    let (one, _) = new_page(&h, 11, ONE);
    one.result("profile.setName", json!({"name": "Work"}));
    let mut file = stored(&h);
    file["profiles"][0]["browsers"] = json!({ONE: "ladybird", TWO: {"name": "servo"}});
    std::fs::write(h.sup.layout.profiles(), file.to_string()).unwrap();
    drop(one);
    h.restart(true);
    let (one, _) = new_page(&h, 12, ONE);
    assert_eq!(browsers(&one), [("Work".to_owned(), Value::Null)]);
    one.result("profile.setName", json!({"name": "Office"}));
    assert_eq!(
        stored(&h)["profiles"][0]["browsers"],
        file["profiles"][0]["browsers"]
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The folder the person chooses in the companion's window (its refusals are in `tests/policy.rs`)

fn asked(page: &Page) -> String {
    page.result("project.chooseFolder", json!({}))["request"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_folder_chosen_for_a_page_is_in_its_profile_when_the_page_hears_of_it() {
    let h = Harness::new("profiles-chosen");
    let (one, second) = two(&h);
    let beside = page_saying(&h, 13, TWO, json!({})).0;
    rename(&h, &own(&second), "Work");
    let mut bar = MenuBar::start(&h.sup);
    for page in [&one, &second, &beside] {
        drain(page);
    }
    // The answer comes before anything the window does, and the window says whose folder it will be.
    let request = asked(&second);
    assert!(
        request.starts_with("w_") && request.len() == 12,
        "{request}"
    );
    assert_eq!(bar.asked(), json!({"profile": "Work"}));
    let app = repo(&h, "app");
    bar.choose(&app);
    let (before, ended) = second.until("project.folderChosen");
    let id = h.id_of(&app).unwrap();
    assert_eq!(
        ended,
        json!({"request": request, "outcome": "added", "id": id, "class": "view", "via": "dialog"})
    );
    assert_eq!(before, ["projects.changed"], "the list has it by now");
    assert_eq!(projects(&second), std::slice::from_ref(&id));
    assert_eq!(h.class_of(&id), ("view".into(), "dialog".into()));
    // Another page of the profile hears of the project, not of the window; another profile's hears nothing.
    assert_eq!(names(&drain(&beside)), ["projects.changed"]);
    assert_eq!(names(&drain(&one)), Vec::<&str>::new());
    assert_eq!(projects(&one), [PROJECT]);
    assert!(h.server.calls().contains(&"open_project".to_owned()));
    assert!(!h.journal().join("\n").contains("/app"));
    // A folder the companion knows, chosen for a profile that does not hold it: its id and its rights as they are.
    asked(&one);
    assert_eq!(bar.asked().as_object().unwrap().len(), 1);
    bar.choose(&app);
    assert_eq!(one.until("project.folderChosen").1["id"], json!(id));
    assert_eq!(projects(&one).len(), 2);
    // And for one that holds it already: nothing changes, and it is no error.
    drain(&one);
    asked(&one);
    bar.asked();
    bar.choose(&app);
    let (before, again) = one.until("project.folderChosen");
    assert_eq!(
        (&again["outcome"], &again["id"]),
        (&json!("added"), &json!(id))
    );
    assert_eq!(before, Vec::<String>::new());
    assert_eq!(projects(&one).len(), 2);
}

/// The page has its answer before the window is asked for, so that no choice, however fast, can come before it: here
/// the program cannot be asked at all, and the answer comes all the same.
#[cfg(unix)]
#[test]
fn the_answer_does_not_wait_for_the_window() {
    let h = Harness::new("profiles-chosen-answer");
    let (one, _second) = two(&h);
    let (bar, way) = MenuBar::start_stuck(&h.sup);
    drain(&one);
    one.send(json!({"type": "call", "id": 7, "method": "project.chooseFolder", "params": {}}));
    let first = one.recv();
    assert!(
        matches!(first, ServerFrame::Result { id: 7, .. }),
        "{first:?}"
    );
    drop((bar, way));
}

/// However fast the person chooses, the page has its answer first, then the changed list, then how the window ended:
/// here the program answers in the instant it is asked.
#[test]
fn the_answer_the_list_and_the_end_of_the_window_come_in_this_order() {
    const ROUNDS: usize = 20;
    let h = Harness::new("profiles-chosen-order");
    let (one, _second) = two(&h);
    let mut bar = MenuBar::start(&h.sup);
    drain(&one);
    let folders: Vec<PathBuf> = (0..ROUNDS).map(|n| repo(&h, &format!("app-{n}"))).collect();
    let person = std::thread::spawn(move || {
        for folder in folders {
            bar.asked();
            bar.choose(&folder);
        }
        bar
    });
    for round in 0..ROUNDS {
        one.send(
            json!({"type": "call", "id": 1000 + round, "method": "project.chooseFolder", "params": {}}),
        );
        let ServerFrame::Result { result, .. } = one.recv() else {
            panic!("round {round}: the answer is not first");
        };
        let (before, ended) = one.until("project.folderChosen");
        assert_eq!(before, ["projects.changed"], "round {round}");
        assert_eq!(ended["request"], result["request"], "round {round}");
        // What the event says is there already.
        assert!(
            projects(&one).contains(&ended["id"].as_str().unwrap().to_owned()),
            "round {round}"
        );
    }
    person.join().unwrap().end();
}

#[test]
fn a_folder_chosen_has_the_rights_devtab_add_gives() {
    let h = Harness::new("profiles-chosen-rights");
    let (one, _second) = two(&h);
    let work = h.dir.path().join("work");
    let (chosen, typed) = (common::repo(&work, "chosen"), common::repo(&work, "typed"));
    ok(h.admin_no_tty(
        AdminRequest::Trust {
            path: work.to_string_lossy().into_owned(),
            name: None,
            mode: None,
            origin: devtab_companion_api::methods::CreatedVia::Terminal,
            tty: false,
        },
        Some(&work),
    ));
    let mut bar = MenuBar::start(&h.sup);
    asked(&one);
    bar.asked();
    bar.choose(&chosen);
    let ended = one.until("project.folderChosen").1;
    let added = ok(add(&h, &typed, &[]));
    for of in [&ended, &added] {
        assert_eq!(
            (&of["class"], &of["via"]),
            (&json!("mine"), &json!("location"))
        );
    }
    // A folder that was made read-only by the person stays so.
    let id = ended["id"].as_str().unwrap();
    one.result("project.setView", json!({"project": id}));
    asked(&one);
    bar.asked();
    bar.choose(&chosen);
    let again = one.until("project.folderChosen").1;
    assert_eq!(
        (&again["class"], &again["via"]),
        (&json!("view"), &json!("person"))
    );
}

#[test]
fn a_page_that_closed_meanwhile_still_gets_the_folder_and_the_person_hears_of_it() {
    let h = Harness::new("profiles-chosen-closed");
    let (one, second) = two(&h);
    rename(&h, &own(&second), "Work");
    let mut bar = MenuBar::start(&h.sup);
    asked(&second);
    bar.asked();
    drop(second);
    // The window is still the only one, also for the page that comes back.
    let second = page_saying(&h, 14, TWO, json!({})).0;
    assert_eq!(
        second.code("project.chooseFolder", json!({})),
        "confirmation-busy"
    );
    drain(&second);
    drain(&one);
    bar.choose(&repo(&h, "app"));
    // Nobody hears the window's event: the page that came back hears of the project.
    assert_eq!(second.until("projects.changed").0, Vec::<String>::new());
    common::wait_until("the person was told", || !h.browser.notes().is_empty());
    assert_eq!(
        h.browser.notes(),
        ["The project was added to the browser profile Work."]
    );
    assert_eq!(projects(&second).len(), 1);
    assert_eq!(names(&drain(&one)), Vec::<&str>::new());
    // A folder refused is said too, without its name; a window closed is not worth a word.
    let refused = h.dir.path().join("plain");
    std::fs::create_dir_all(&refused).unwrap();
    for (id, answer, outcome) in [
        (15, json!({"outcome": "chosen", "path": refused}), "refused"),
        (16, json!({"outcome": "cancelled"}), "cancelled"),
    ] {
        let page = page_saying(&h, id, TWO, json!({})).0;
        asked(&page);
        bar.asked();
        drop(page);
        bar.answer(answer);
        common::wait_until("the window ended", || {
            h.journal_has_detail(&json!({ "outcome": outcome }))
        });
    }
    common::wait_until("the person was told again", || h.browser.notes().len() == 2);
    assert_eq!(
        h.browser.notes()[1],
        "The folder was not added: not a git repository (no .git in the folder)."
    );
}

#[test]
fn the_menu_bar_is_told_the_profiles_only_when_there_are_several() {
    let h = Harness::new("profiles-menu-bar");
    let state = || ok(admin(&h, AdminRequest::MenuBar));
    assert!(state().get("profiles").is_none());
    let (one, chosen) = new_page(&h, 11, ONE);
    assert!(state().get("profiles").is_none(), "one asks nothing");
    let (second, _) = new_page(&h, 12, TWO);
    second.result("profile.choose", json!({}));
    let (one, second) = ((own(&one), chosen["name"].clone()), own(&second));
    rename(&h, &second, "Work");
    ok(admin(
        &h,
        AdminRequest::ProfileUse {
            profile: Some(one.0.clone()),
            none: false,
        },
    ));
    assert_eq!(
        state()["profiles"],
        json!([
            {"id": one.0, "name": one.1, "target": true},
            {"id": second, "name": "Work", "target": false}
        ])
    );
}

/// A chosen folder that was moved away is made anew, empty: each profile's scratches are its own again once it is
/// back.
#[test]
fn scratches_whose_folder_was_away_at_a_start_keep_their_profiles() {
    let mut h = Harness::new("profiles-folder-away");
    let dir = h.home().join("notes");
    ok(admin(
        &h,
        AdminRequest::ScratchDir {
            dir: Some(dir.to_string_lossy().into_owned()),
            reset: false,
        },
    ));
    let (one, second) = two(&h);
    let (mine, theirs) = (write_scratch(&one, "one"), write_scratch(&second, "two"));
    drop((one, second));
    let away = h.home().join("notes-away");
    std::fs::rename(&dir, &away).unwrap();
    h.restart(true);
    let (one, _) = new_page(&h, 21, ONE);
    let (second, _) = new_page(&h, 22, TWO);
    for page in [&one, &second] {
        assert_eq!(scratches(page), Vec::<String>::new());
    }
    assert!(dir.is_dir(), "made anew");
    // The same while it is away: nothing that is not there is counted.
    assert_eq!(
        one.result("profiles.list", json!({}))["profiles"][0]["scratches"],
        0
    );
    drop((one, second));
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::rename(&away, &dir).unwrap();
    h.restart(true);
    let (one, _) = new_page(&h, 31, ONE);
    let (second, _) = new_page(&h, 32, TWO);
    assert_eq!(scratches(&one), [mine]);
    assert_eq!(scratches(&second), [theirs]);
}
