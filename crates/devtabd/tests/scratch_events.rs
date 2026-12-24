//! Scratches told and shown (D63): `scratch.changed` to every page after each change the supervisor makes, after a
//! look at the folder for a change made outside the page, never twice for the same state, and from the real watcher
//! of the folder; a scratch made from the terminal or the menu bar goes to a connected page that claims scratches
//! (`page.activity.opens`) as `open.requested`, its claim answering `kind: scratch`, and only without such a page, or
//! when the page does not claim it in time (the manual clock moved by the test), is the browser started.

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

use common::{Harness, Page};
use devtab_companion_api::admin::{AdminRequest, AdminResponse, BrowserKind};
use devtab_companion_api::envelope::ServerFrame;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

const ID: &str = "abcdefghijklmnopabcdefghijklmnop";
const EXT: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";

fn harness(label: &str) -> Harness {
    let h = Harness::with_config(label, |c| {
        c.limits.opens_per_ten_seconds = 1000;
        c.limits.max_pending_opens = 1000;
    });
    std::fs::write(
        h.sup.layout.host_config(),
        format!("allowed_origins = [\"{EXT}\"]\nmanifests = []\n"),
    )
    .unwrap();
    h
}

/// A Chrome profile holding the extension and Chrome's executable (never run: the launcher is scripted).
fn chrome(h: &Harness) {
    let data = devtabd::sys::browsers::data_in_home(BrowserKind::Chrome);
    let dir = h.home().join(data).join("Profile 1");
    std::fs::create_dir_all(dir.join("Extensions").join(ID).join("1.0.0_0")).unwrap();
    std::fs::write(dir.join("Preferences"), "{}").unwrap();
    let exe = h
        .dir
        .path()
        .join("Applications")
        .join(devtabd::sys::browsers::executable_in_apps(
            BrowserKind::Chrome,
        ));
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
    common::set_mode(&exe, 0o755);
}

fn ok(answer: AdminResponse) -> Value {
    match answer {
        AdminResponse::Ok { result } => result,
        other => panic!("{other:?}"),
    }
}

/// The `scratch.changed` events waiting on a page now, in order (other events are not expected).
fn told(page: &Page) -> Vec<Value> {
    let mut out = Vec::new();
    while let Some(frame) = page.waiting() {
        match frame {
            ServerFrame::Event {
                name,
                project,
                data,
            } if name == "scratch.changed" => {
                assert_eq!(project, None);
                out.push(data);
            }
            other => panic!("not scratch.changed: {other:?}"),
        }
    }
    out
}

/// The same for the harness's own connection.
fn told_harness(h: &Harness) -> Vec<Value> {
    let mut out = Vec::new();
    while let Ok(bytes) = h.out.try_recv() {
        let frame: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(frame["name"], "scratch.changed", "{frame}");
        out.push(frame["data"].clone());
    }
    out
}

fn state(s: &Value) -> Value {
    json!({"id": s["id"], "deleted": false, "version": s["version"], "name": s["name"], "language": s["language"]})
}

fn gone(id: &Value) -> Value {
    json!({"id": id, "deleted": true, "version": null, "name": null, "language": null})
}

#[test]
fn every_page_is_told_of_each_change_after_its_answer_and_never_twice_of_the_same_state() {
    let h = harness("scratch-told");
    let one = h.page(1, Some(EXT));
    let other = h.page(2, None);
    // Made: the answer first, then the event, to the page that wrote it and to every other one.
    one.send(json!({"type": "call", "id": 99, "method": "scratch.write",
                    "params": {"name": "notes", "language": "rust", "text": "fn main() {}\n"}}));
    let made = match one.recv() {
        ServerFrame::Result { result, .. } => result,
        other => panic!("the answer comes before the event: {other:?}"),
    };
    assert_eq!(told(&one), vec![state(&made)]);
    assert_eq!(told(&other), vec![state(&made)]);
    assert_eq!(told_harness(&h), vec![state(&made)]);
    // Written: a new version.
    let written = one.result(
        "scratch.write",
        json!({"id": made["id"], "baseVersion": made["version"], "text": "fn main() { }\n"}),
    );
    assert_ne!(written["version"], made["version"]);
    assert_eq!(told(&other), vec![state(&written)]);
    // A stale write and a refused name change nothing and tell nothing.
    assert_eq!(
        one.code(
            "scratch.write",
            json!({"id": made["id"], "baseVersion": made["version"], "text": "lost\n"})
        ),
        "conflict"
    );
    assert_eq!(
        one.code("scratch.rename", json!({"id": made["id"], "name": "a/b"})),
        "invalid-params"
    );
    // Renamed: the same version, a new name and language.
    let renamed = one.result(
        "scratch.rename",
        json!({"id": made["id"], "name": "readme", "language": "markdown"}),
    );
    assert_eq!(renamed["version"], written["version"]);
    // Deleted: the id, and nothing else.
    one.result("scratch.delete", json!({"id": made["id"]}));
    assert_eq!(
        told(&other),
        vec![state(&renamed), gone(&made["id"])],
        "the stale write and the refused name told nothing"
    );
    told(&one);
    told_harness(&h);
    // A look at the folder that finds what was told tells nothing (the first look only remembers).
    h.sup.rescan_scratches();
    h.sup.rescan_scratches();
    assert!(told(&other).is_empty());
    // `devtab scratch new` without the page: told as well.
    let answer = ok(h.admin_no_tty(
        AdminRequest::ScratchNew {
            open: false,
            language: Some("python".into()),
            profile: None,
        },
        None,
    ));
    assert_eq!(answer["opened"], json!(false));
    assert_eq!(answer["claimed"], json!(false));
    assert_eq!(told(&other), vec![state(&answer["scratch"]["scratch"])]);
    h.sup.rescan_scratches();
    assert!(
        told(&other).is_empty(),
        "told once, by the supervisor itself"
    );
}

#[test]
fn a_change_made_outside_the_page_is_told_by_the_next_look_at_the_folder() {
    let h = harness("scratch-outside");
    let page = h.page(1, Some(EXT));
    let made = page.result(
        "scratch.write",
        json!({"name": "notes", "language": "python", "text": "a = 1\n"}),
    );
    // The first look remembers what is there.
    h.sup.rescan_scratches();
    told(&page);
    let dir = h.sup.scratches.dir();
    let file = dir.join(format!("{}.py", made["id"].as_str().unwrap()));
    // Edited in another editor: a new version, the same name.
    std::fs::write(&file, "a = 1\nb = 2\n").unwrap();
    h.sup.rescan_scratches();
    let events = told(&page);
    let edited = page.result("scratch.read", json!({"id": made["id"]}));
    assert_eq!(events, vec![state(&edited)]);
    h.sup.rescan_scratches();
    assert!(told(&page).is_empty(), "the same state is not told twice");
    // A scratch file put there by hand (no record beside it): listed under its id, in its extension's language.
    std::fs::write(dir.join("s_abcdefgh23.rs"), "fn x() {}\n").unwrap();
    // Its file removed outside the page.
    std::fs::remove_file(&file).unwrap();
    h.sup.rescan_scratches();
    let events = told(&page);
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[0]["id"], "s_abcdefgh23");
    assert_eq!(events[0]["name"], "s_abcdefgh23");
    assert_eq!(events[0]["language"], "rust");
    assert_eq!(events[0]["deleted"], false);
    assert_eq!(events[1], gone(&made["id"]));
    // A file that is not a scratch's (another name, a folder, a temporary file) tells nothing.
    std::fs::write(dir.join("notes.txt"), "x").unwrap();
    std::fs::write(dir.join(".s_abcdefgh23.rs.0123456789abcdef.tmp"), "x").unwrap();
    std::fs::create_dir_all(dir.join("s_bbbbbbbbbb.md")).unwrap();
    h.sup.rescan_scratches();
    assert!(told(&page).is_empty());
}

#[test]
fn a_change_of_folder_tells_what_moved_differently() {
    let h = harness("scratch-folder");
    let page = h.page(1, Some(EXT));
    let made = page.result(
        "scratch.write",
        json!({"name": "notes", "language": "text", "text": "x\n"}),
    );
    h.sup.rescan_scratches();
    told(&page);
    let to: PathBuf = h.home().join("scratches-elsewhere");
    let shown = ok(h.admin_no_tty(
        AdminRequest::ScratchDir {
            dir: Some(to.to_string_lossy().into_owned()),
            reset: false,
        },
        None,
    ));
    assert_eq!(shown["moved"], json!(1), "{shown}");
    // Moved on one volume: the same file, the same version — nothing to tell. Then a change in the new folder is
    // seen there.
    assert!(told(&page).is_empty());
    std::fs::write(
        to.join(format!("{}.txt", made["id"].as_str().unwrap())),
        "x\ny\n",
    )
    .unwrap();
    h.sup.rescan_scratches();
    let events = told(&page);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_ne!(events[0]["version"], made["version"]);
}

#[test]
fn the_watcher_of_the_folder_tells_an_edit_made_outside_the_page() {
    let h = harness("scratch-watch");
    let page = h.page(1, Some(EXT));
    let made = page.result(
        "scratch.write",
        json!({"name": "notes", "language": "text", "text": "x\n"}),
    );
    told(&page);
    h.sup.start_scratch_watch();
    let file = h
        .sup
        .scratches
        .dir()
        .join(format!("{}.txt", made["id"].as_str().unwrap()));
    // Written again now and then until told: the watcher's first look may come after a write, and remembers it
    // then. The wait is a guard against a hang only (`common::PATIENCE`).
    let mut n = 0_u32;
    let mut written: Option<std::time::Instant> = None;
    let mut events = Vec::new();
    common::wait_until("the watcher never told the edit", || {
        events.extend(told(&page));
        if !events.is_empty() {
            return true;
        }
        if written.is_none_or(|w| w.elapsed() >= std::time::Duration::from_secs(1)) {
            n += 1;
            std::fs::write(&file, "y\n".repeat(n as usize + 1)).unwrap();
            written = Some(std::time::Instant::now());
        }
        false
    });
    assert_eq!(events[0]["id"], made["id"]);
    assert_eq!(events[0]["deleted"], false);
    assert_ne!(events[0]["version"], made["version"]);
    // Removed outside the page: told gone.
    std::fs::remove_file(&file).unwrap();
    let mut last = Vec::new();
    common::wait_until("the watcher never told the removal", || {
        last.extend(told(&page));
        last.iter().any(|e| e == &gone(&made["id"]))
    });
}

/// `devtab scratch new --language rust`, run on a thread of its own (it waits for the page's claim): its answer.
fn scratch_new_on_a_thread(h: &Harness) -> std::thread::JoinHandle<AdminResponse> {
    let sup = Arc::clone(&h.sup);
    std::thread::spawn(move || {
        let none = devtabd::confirm::TtyConfirmer::new(false, Box::new(common::NoPrompt));
        devtabd::admin::handle(
            &sup,
            &AdminRequest::ScratchNew {
                open: true,
                language: Some("rust".into()),
                profile: None,
            },
            &devtabd::admin::AdminCaller {
                cwd: None,
                sandboxed: Some(false),
            },
            &none,
        )
    })
}

/// Waits for `open.requested` on a page (a `scratch.changed` may come first): its token.
fn requested(page: &Page) -> String {
    loop {
        match page.recv() {
            ServerFrame::Event { name, data, .. } if name == "open.requested" => {
                return data["token"].as_str().unwrap().to_owned();
            }
            ServerFrame::Event { name, .. } if name == "scratch.changed" => {}
            other => panic!("not open.requested: {other:?}"),
        }
    }
}

fn activity(page: &Page, opens: Value) {
    assert_eq!(
        page.code(
            "page.activity",
            json!({"visible": true, "focusedAt": 1_000_000, "opens": opens})
        ),
        "ok"
    );
}

#[test]
fn a_new_scratch_goes_to_the_connected_page_that_claims_scratches_and_no_browser_starts() {
    let h = harness("scratch-claim");
    chrome(&h);
    // An older page (no `opens`) and one that claims scratches, hidden: the scratch goes to the one that can read it.
    let old = h.page(1, Some(EXT));
    old.focused(true, 1_000_500);
    let new = h.page(2, Some(EXT));
    assert_eq!(
        new.code(
            "page.activity",
            json!({"visible": false, "focusedAt": 1_000_000, "opens": ["scratch", "something-later"]})
        ),
        "ok"
    );
    let answer = scratch_new_on_a_thread(&h);
    let token = requested(&new);
    // The older page was told of the scratch, and nothing else.
    let events = told(&old);
    assert_eq!(events.len(), 1, "{events:?}");
    // The older page asks for what waits: a scratch's opening is not among it.
    assert_eq!(
        old.result("openFile.pending", json!({}))["tokens"],
        json!([])
    );
    assert_eq!(
        new.result("openFile.pending", json!({}))["tokens"],
        json!([token])
    );
    let claimed = new.result("openFile.claim", json!({"token": token}));
    let answer = ok(answer.join().unwrap());
    assert_eq!(claimed["kind"], "scratch", "{claimed}");
    assert_eq!(claimed["scratch"], answer["scratch"]["scratch"]);
    assert_eq!(claimed["scratch"]["language"], "rust");
    assert_eq!(answer["opened"], json!(true), "{answer}");
    assert_eq!(answer["claimed"], json!(true), "{answer}");
    assert!(h.browser.launches().is_empty(), "no browser was started");
    // Claimed once.
    assert_eq!(
        new.code("openFile.claim", json!({"token": token})),
        "not-found"
    );
    assert_eq!(events[0]["id"], answer["scratch"]["scratch"]["id"]);
    let journal = h.journal().join("\n");
    assert!(journal.contains("\"claimed\":true"), "{journal}");
    assert!(journal.contains("\"target\":\"scratch\""), "{journal}");
}

#[test]
fn without_a_page_that_claims_scratches_the_browser_starts_on_the_scratch_as_before() {
    let h = harness("scratch-no-page");
    chrome(&h);
    // A page that named only words the companion does not know claims no scratch; one with a wrong type is refused.
    let page = h.page(1, Some(EXT));
    activity(&page, json!(["something-later"]));
    assert_eq!(
        page.code(
            "page.activity",
            json!({"visible": true, "focusedAt": 1_000_000, "opens": "scratch"})
        ),
        "invalid-params"
    );
    let answer = ok(scratch_new_on_a_thread(&h).join().unwrap());
    assert_eq!(answer["opened"], json!(true), "{answer}");
    assert_eq!(answer["claimed"], json!(false), "{answer}");
    let id = answer["scratch"]["scratch"]["id"].as_str().unwrap();
    let launches = h.browser.launches();
    assert_eq!(launches.len(), 1);
    assert!(
        launches[0].1[1].ends_with(&format!("#/projects/scratches/{id}")),
        "{launches:?}"
    );
    let events = told(&page);
    assert_eq!(events.len(), 1, "told, never offered: {events:?}");
}

#[test]
fn a_scratch_not_claimed_in_five_seconds_is_taken_back_and_the_browser_starts() {
    let h = harness("scratch-not-claimed");
    chrome(&h);
    let page = h.page(1, Some(EXT));
    activity(&page, json!(["scratch"]));
    let answer = scratch_new_on_a_thread(&h);
    let token = requested(&page);
    // The page does not claim; the time moves past the wait (the manual clock: nothing waits for real time).
    h.clock.advance(devtabd::browser::CLAIM_WAIT_MS);
    let answer = ok(answer.join().unwrap());
    assert_eq!(answer["opened"], json!(true), "{answer}");
    assert_eq!(answer["claimed"], json!(false), "{answer}");
    assert_eq!(h.browser.launches().len(), 1);
    // Taken back: a late claim finds nothing, and nothing waits.
    assert_eq!(
        page.code("openFile.claim", json!({"token": token})),
        "not-found"
    );
    assert_eq!(
        page.result("openFile.pending", json!({}))["tokens"],
        json!([])
    );
}

#[test]
fn devtab_scratch_open_goes_to_the_page_the_same_way() {
    let h = harness("scratch-open");
    let made = ok(h.admin_no_tty(
        AdminRequest::ScratchNew {
            open: false,
            language: None,
            profile: None,
        },
        None,
    ));
    let id = made["scratch"]["scratch"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let page = h.page(1, Some(EXT));
    activity(&page, json!(["scratch"]));
    let sup = Arc::clone(&h.sup);
    let scratch = id.clone();
    let answer = std::thread::spawn(move || {
        let none = devtabd::confirm::TtyConfirmer::new(false, Box::new(common::NoPrompt));
        devtabd::admin::handle(
            &sup,
            &AdminRequest::ScratchOpen { scratch },
            &devtabd::admin::AdminCaller {
                cwd: None,
                sandboxed: Some(false),
            },
            &none,
        )
    });
    let token = requested(&page);
    let claimed = page.result("openFile.claim", json!({"token": token}));
    assert_eq!(claimed["scratch"]["id"], json!(id));
    let answer = ok(answer.join().unwrap());
    assert_eq!(answer["claimed"], json!(true), "{answer}");
}
