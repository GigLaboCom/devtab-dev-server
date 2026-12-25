//! Open files (one file outside the added projects that a person opened with `devtab open`): the places (secrets,
//! a symlink to a secret, files that run by themselves under both settings), the file's own limits (binary, too
//! large, not UTF-8, read-only on disk), a file replaced, moved or turned into a symlink, the flow of openings,
//! tokens (once, expiry, another extension, the page with the latest focus), reading, saving with its conflict,
//! history and restore, the 20 files and the 30 days, a file inside an added project, pause, forgetting, the journal
//! — and that the server is never asked anything. Every file lives in the harness's temporary home.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::unnecessary_wraps,
    clippy::match_same_arms,
    clippy::many_single_char_names
)] // test code

mod common;
#[allow(unused_imports)]
use common::Canonical as _;

use common::{Harness, PROJECT, Page};
use devtab_companion_api::admin::{AdminRequest, AdminResponse};
use serde_json::{Value, json};

use std::path::{Path, PathBuf};

const EXT: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
const OTHER: &str = "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/";
const MINUTE: u64 = 60_000;
const DAY: u64 = 24 * 60 * MINUTE;

/// A file under the harness's home folder.
fn file(h: &Harness, rel: &str, bytes: &[u8]) -> PathBuf {
    let path = h.home().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    path
}

/// A harness whose limits of openings do not get in the way (tests of those limits set their own).
fn harness(label: &str) -> Harness {
    Harness::with_config(label, |c| {
        c.limits.opens_per_ten_seconds = 1000;
        c.limits.max_pending_opens = 1000;
        c.limits.min_save_interval_ms = 0;
    })
}

/// Opens a file and claims it from a page: the claim's answer.
fn open_and_claim(h: &Harness, page: &Page, path: &Path) -> Value {
    h.opened(path);
    let token = page.open_requested().expect("open.requested");
    page.result("openFile.claim", json!({"token": token}))
}

fn read(page: &Page, id: &str) -> Value {
    page.result("openFile.read", json!({"file": id}))
}

fn save(
    page: &Page,
    id: &str,
    base: &str,
    text: &str,
) -> devtab_companion_api::envelope::ServerFrame {
    page.call(
        "openFile.save",
        json!({"file": id, "baseHash": base, "text": text}),
    )
}

fn focused_page(h: &Harness) -> Page {
    let page = h.page(7, Some(EXT));
    page.focused(true, 500);
    page
}

fn code_of(answer: &AdminResponse) -> String {
    match answer {
        AdminResponse::Ok { .. } => "ok".into(),
        AdminResponse::Error { code, .. } => code.clone(),
        AdminResponse::Confirm { .. } => "confirm".into(),
    }
}

#[test]
fn a_person_opens_a_file_and_the_page_with_the_latest_focus_claims_it_once() {
    let h = harness("open-claim");
    let note = file(&h, "notes/todo.md", b"- one\n- two\n");
    let a = h.page(7, Some(EXT));
    let b = h.page(8, Some(EXT));
    let hidden = h.page(9, Some(EXT));
    a.focused(true, 100);
    b.focused(true, 200);
    hidden.focused(false, 900);
    let opened = h.opened(&note);
    assert_eq!(opened["target"], "file");
    assert_eq!(opened["mode"], "edit");
    assert_eq!(opened["delivered"], true);
    assert_eq!(opened["displayPath"], "~/notes/todo.md");
    // The visible page focused last gets the event; the others nothing.
    let token = b.open_requested().expect("the latest focus is told");
    assert!(a.waiting().is_none() && hidden.waiting().is_none());
    assert_eq!(token.len(), 32);
    let claimed = b.result("openFile.claim", json!({"token": token}));
    assert_eq!(claimed["kind"], "file");
    assert_eq!(claimed["mode"], "edit");
    assert_eq!(claimed["name"], "todo.md");
    assert_eq!(claimed["displayPath"], "~/notes/todo.md");
    assert_eq!(claimed["executes"], false);
    assert_eq!(claimed["reason"], Value::Null);
    assert_eq!(claimed["file"], opened["id"]);
    // Once.
    assert_eq!(
        b.code("openFile.claim", json!({"token": token})),
        "not-found"
    );
    assert_eq!(
        a.code("openFile.claim", json!({"token": token})),
        "not-found"
    );
    assert_eq!(
        b.code("openFile.claim", json!({"token": "x"})),
        "invalid-params"
    );
    // The list names it; the text is the file's.
    let list = b.result("openFile.list", json!({}));
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["via"], "terminal");
    assert_eq!(
        read(&b, claimed["file"].as_str().unwrap())["text"],
        "- one\n- two\n"
    );
    assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
}

#[test]
fn line_and_column_travel_with_the_token() {
    let h = harness("open-line");
    let note = file(&h, "notes/a.txt", b"a\nb\nc\n");
    let page = focused_page(&h);
    let answer = h.admin_no_tty(
        AdminRequest::Open {
            path: note.to_string_lossy().into_owned(),
            line: Some(2),
            column: Some(0),
            read_only: false,
        },
        None,
    );
    assert_eq!(code_of(&answer), "ok");
    let token = page.open_requested().unwrap();
    let claimed = page.result("openFile.claim", json!({"token": token}));
    assert_eq!(
        (claimed["line"].clone(), claimed["column"].clone()),
        (json!(2), json!(0))
    );
}

#[test]
fn a_token_is_bound_to_its_extension_and_lives_two_minutes() {
    let h = harness("open-token");
    let note = file(&h, "notes/a.txt", b"a\n");
    let ours = focused_page(&h);
    let other = h.page(8, Some(OTHER));
    let without = h.page(9, None);
    // A connection whose origin no relay named is never chosen, however recent its focus.
    without.focused(true, 900_000);
    h.opened(&note);
    assert!(without.waiting().is_none());
    assert_eq!(
        without.result("openFile.pending", json!({})),
        json!({"tokens": []})
    );
    let token = ours.open_requested().unwrap();
    // Another extension, or a connection whose origin no relay told, cannot claim it — nor use it up.
    assert_eq!(
        other.code("openFile.claim", json!({"token": token})),
        "not-found"
    );
    assert_eq!(
        without.code("openFile.claim", json!({"token": token})),
        "not-found"
    );
    assert_eq!(
        other.result("openFile.pending", json!({})),
        json!({"tokens": []})
    );
    assert_eq!(ours.code("openFile.claim", json!({"token": token})), "ok");
    // Not claimed within two minutes: gone.
    h.opened(&note);
    let late = ours.open_requested().unwrap();
    h.clock.advance(2 * MINUTE);
    assert_eq!(
        ours.code("openFile.claim", json!({"token": late})),
        "not-found"
    );
    assert_eq!(
        ours.result("openFile.pending", json!({})),
        json!({"tokens": []})
    );
}

#[test]
fn without_a_page_the_opening_waits_and_a_page_that_connects_later_asks_for_it() {
    let h = harness("open-pending");
    let note = file(&h, "notes/a.txt", b"a\n");
    // A page older than open files (no `page.activity`) is never sent the event.
    let old = h.page(5, Some(EXT));
    let opened = h.opened(&note);
    assert_eq!(opened["delivered"], false);
    assert_eq!(opened["waitMs"], 120_000);
    assert!(old.waiting().is_none());
    let later = h.page(6, Some(EXT));
    let pending = later.result("openFile.pending", json!({}));
    let token = pending["tokens"][0].as_str().unwrap().to_owned();
    // Given to this extension now: another one does not see it.
    let other = h.page(7, Some(OTHER));
    assert_eq!(
        other.result("openFile.pending", json!({})),
        json!({"tokens": []})
    );
    let claimed = later.result("openFile.claim", json!({"token": token}));
    assert_eq!(claimed["file"], opened["id"]);
    assert_eq!(
        later.result("openFile.pending", json!({})),
        json!({"tokens": []})
    );
}

#[test]
fn the_browser_comes_forward_once_for_the_page_that_claimed_the_opening() {
    let h = harness("open-forward");
    let note = file(&h, "notes/a.txt", b"a\n");
    let page = focused_page(&h);
    let other = h.page(8, Some(EXT));
    let forward = || h.opener.forward.lock().unwrap().clone();
    let call = |page: &Page| page.code("page.bringForward", json!({}));
    let offered = || {
        h.sup
            .offered_methods()
            .contains(&"page.bringForward".to_owned())
    };
    // The browser brings its own window forward here (macOS, Linux): the method does not exist.
    open_and_claim(&h, &page, &note);
    assert!(!offered());
    assert_eq!(call(&page), "unknown-method");
    h.opener
        .brings_forward
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(offered());
    // The browser of the page that claimed the opening, once; not another page's.
    assert_eq!(call(&other), "not-found");
    assert_eq!(forward(), Vec::<i32>::new());
    assert_eq!(call(&page), "ok");
    assert_eq!(forward(), vec![page.conn.relay]);
    assert_eq!(call(&page), "not-found");
    // Not before the claim, and not long after the opening.
    h.opened(&note);
    let token = page.open_requested().unwrap();
    assert_eq!(call(&page), "not-found");
    page.result("openFile.claim", json!({"token": token}));
    h.clock.advance(4_999);
    assert_eq!(call(&page), "ok");
    open_and_claim(&h, &page, &note);
    h.clock.advance(5_000);
    assert_eq!(call(&page), "not-found");
    assert_eq!(forward().len(), 2);
}

#[test]
fn reading_saving_and_a_conflict_keep_the_file_s_byte_order_mark_line_ends_and_permissions() {
    let h = harness("open-save");
    let note = file(&h, "notes/crlf.txt", b"\xEF\xBB\xBFfirst\r\nsecond\r\n");
    common::set_mode(&note, 0o640);
    let page = focused_page(&h);
    let id = open_and_claim(&h, &page, &note)["file"]
        .as_str()
        .unwrap()
        .to_owned();
    let text = read(&page, &id);
    assert_eq!(text["text"], "first\nsecond\n");
    assert_eq!(text["encoding"], "utf-8");
    assert_eq!(text["bom"], true);
    assert_eq!(text["lineEnding"], "crlf");
    assert_eq!(text["secret"], false);
    assert_eq!(text["protected"], false);
    let base = text["hash"].as_str().unwrap().to_owned();
    let saved = page.result(
        "openFile.save",
        json!({"file": id, "baseHash": base, "text": "first\nsecond\nthird\n"}),
    );
    assert_eq!(
        std::fs::read(&note).unwrap(),
        b"\xEF\xBB\xBFfirst\r\nsecond\r\nthird\r\n"
    );
    // The file's permission bits are kept (Windows has only "read-only").
    #[cfg(unix)]
    assert_eq!(common::mode_bits(&note), 0o640);
    assert_eq!(read(&page, &id)["hash"], saved["hash"]);
    // Nothing else was left in the folder (the temporary file was renamed over the file).
    let names: Vec<String> = std::fs::read_dir(note.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["crlf.txt"]);
    // The page's version is old now: a conflict, nothing written.
    let stale = save(&page, &id, &base, "lost\n");
    let devtab_companion_api::envelope::ServerFrame::Error { error, .. } = stale else {
        panic!("{stale:?}")
    };
    assert_eq!(error.code.as_str(), "conflict");
    assert_eq!(error.data.unwrap()["currentHash"], saved["hash"]);
    // Changed outside: a conflict too.
    std::fs::write(&note, b"\xEF\xBB\xBFoutside\r\n").unwrap();
    assert_eq!(
        page.code(
            "openFile.save",
            json!({"file": id, "baseHash": saved["hash"], "text": "x\n"})
        ),
        "conflict"
    );
    assert!(h.server.calls().is_empty());
}

#[test]
fn history_and_restore_bring_back_the_bytes_and_can_be_undone() {
    let h = harness("open-history");
    let note = file(&h, "notes/a.txt", b"one\r\n");
    let page = focused_page(&h);
    let id = open_and_claim(&h, &page, &note)["file"]
        .as_str()
        .unwrap()
        .to_owned();
    let base = read(&page, &id)["hash"].as_str().unwrap().to_owned();
    let saved = page.result(
        "openFile.save",
        json!({"file": id, "baseHash": base, "text": "two\n"}),
    );
    let history = page.result("openFile.history", json!({"file": id}));
    let points = history["points"].as_array().unwrap();
    assert_eq!(points.len(), 1);
    assert_eq!(points[0]["label"], "Before save");
    assert_eq!(points[0]["source"], "companion");
    assert_eq!(points[0]["content"], true);
    let point = points[0]["point"].as_str().unwrap().to_owned();
    assert!(point.starts_with("f:"), "{point}");
    assert_eq!(
        page.result(
            "openFile.historyContent",
            json!({"file": id, "point": point})
        )["text"],
        "one\n"
    );
    // A stale view is a conflict; a point of nothing is not found.
    assert_eq!(
        page.code(
            "openFile.restore",
            json!({"file": id, "point": point, "currentHash": base})
        ),
        "conflict"
    );
    assert_eq!(
        page.code(
            "openFile.restore",
            json!({"file": id, "point": format!("f:{}@1", "0".repeat(64)), "currentHash": saved["hash"]})
        ),
        "not-found"
    );
    let restored = page.result(
        "openFile.restore",
        json!({"file": id, "point": point, "currentHash": saved["hash"]}),
    );
    assert_eq!(std::fs::read(&note).unwrap(), b"one\r\n");
    assert_eq!(restored["restored"], point);
    let before = restored["before"].as_str().unwrap().to_owned();
    assert_eq!(
        page.result(
            "openFile.historyContent",
            json!({"file": id, "point": before})
        )["text"],
        "two\n"
    );
    // Undo the restore with its "Before restore".
    page.result(
        "openFile.restore",
        json!({"file": id, "point": before, "currentHash": restored["hash"]}),
    );
    // The save had kept the file's CRLF; the copy kept those bytes.
    assert_eq!(std::fs::read(&note).unwrap(), b"two\r\n");
    let labels: Vec<String> = page.result("openFile.history", json!({"file": id}))["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["label"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(labels.iter().filter(|l| *l == "Before restore").count(), 2);
}

#[test]
fn secrets_and_symlinks_to_secrets_are_read_only() {
    let h = harness("open-secret");
    let page = focused_page(&h);
    let key = file(&h, ".ssh/id_ed25519", b"not a real key\n");
    let env = file(&h, "notes/.env", b"X=1\n");
    let state = h
        .home()
        .join(devtab_companion_api::platform::STATE_IN_HOME)
        .join("notes.txt");
    std::fs::write(&state, b"state\n").unwrap();
    let link = h.home().join("notes/innocent.txt");
    common::symlink(&key, &link).unwrap();
    let browser = file(&h, &common::chrome_file("Bookmarks"), b"{}\n");
    for path in [&key, &env, &state, &link, &browser] {
        let claimed = open_and_claim(&h, &page, path);
        assert_eq!(claimed["mode"], "read", "{}", path.display());
        assert_eq!(claimed["reason"], "secret", "{}", path.display());
        let id = claimed["file"].as_str().unwrap();
        let text = read(&page, id);
        assert_eq!(text["secret"], true);
        let error = page.error(
            "openFile.save",
            json!({"file": id, "baseHash": text["hash"], "text": "changed\n"}),
        );
        assert_eq!(error.code.as_str(), "not-editable");
        assert_eq!(error.data.unwrap()["reason"], "secret");
    }
    // The symlink resolves to the key: the page sees the key's canonical path, never a write through it.
    let claimed = open_and_claim(&h, &page, &link);
    assert_eq!(claimed["displayPath"], "~/.ssh/id_ed25519");
    assert_eq!(std::fs::read(&key).unwrap(), b"not a real key\n");
}

/// The secret names in effect decide too: a template is writable; a pattern of the person's makes a file read-only
/// (`secret`), also one open already; an exception un-secrets a name but never a secret place.
#[test]
fn the_person_s_secret_names_decide_how_a_file_opens() {
    let h = harness("open-secret-names");
    let page = focused_page(&h);
    let template = file(&h, "notes/.env.example", b"X=\n");
    assert_eq!(open_and_claim(&h, &page, &template)["mode"], "edit");
    let vault = file(&h, "notes/prod.vault", b"TOKEN=1\n");
    let claimed = open_and_claim(&h, &page, &vault);
    assert_eq!(claimed["mode"], "edit");
    let id = claimed["file"].as_str().unwrap().to_owned();
    let add = |pattern: &str, remove: bool| {
        h.admin_no_tty(
            AdminRequest::SecretsAdd {
                pattern: pattern.into(),
                remove,
            },
            None,
        )
    };
    assert_eq!(code_of(&add("*.vault", false)), "ok");
    // Open already: read-only from now on, flagged, and the save refused.
    let listed = page.result("openFile.list", json!({}));
    let entry = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["file"] == id.as_str())
        .unwrap()
        .clone();
    assert_eq!(
        (entry["mode"].clone(), entry["reason"].clone()),
        (json!("read"), json!("secret"))
    );
    let text = read(&page, &id);
    assert_eq!(text["secret"], true);
    let error = page.error(
        "openFile.save",
        json!({"file": id, "baseHash": text["hash"], "text": "TOKEN=2\n"}),
    );
    assert_eq!(error.code.as_str(), "not-editable");
    assert_eq!(error.data.unwrap()["reason"], "secret");
    assert_eq!(std::fs::read(&vault).unwrap(), b"TOKEN=1\n");
    // A new opening of another such file: read-only, reason secret.
    let other = file(&h, "notes/staging.VAULT", b"TOKEN=3\n");
    let opened = h.opened(&other);
    assert_eq!(
        (opened["mode"].clone(), opened["reason"].clone()),
        (json!("read"), json!("secret"))
    );
    page.open_requested();
    // Taken back: the open file is writable again.
    assert_eq!(code_of(&add("*.vault", true)), "ok");
    let text = read(&page, &id);
    assert_eq!(text["secret"], false);
    assert_eq!(
        page.code(
            "openFile.save",
            json!({"file": id, "baseHash": text["hash"], "text": "TOKEN=2\n"})
        ),
        "ok"
    );
    // An exception: a name in a plain folder opens writable; the same name in a secret place stays read-only.
    let answer = h.admin_no_tty(
        AdminRequest::SecretsExcept {
            pattern: "config".into(),
            remove: false,
        },
        None,
    );
    assert_eq!(code_of(&answer), "ok");
    let plain = file(&h, "notes/config", b"a\n");
    assert_eq!(h.opened(&plain)["mode"], "edit");
    page.open_requested();
    let ssh = file(&h, ".ssh/config", b"Host x\n");
    let opened = h.opened(&ssh);
    assert_eq!(
        (opened["mode"].clone(), opened["reason"].clone()),
        (json!("read"), json!("secret"))
    );
}

#[test]
fn files_that_run_by_themselves_are_writable_with_a_mark_or_read_only_by_the_setting() {
    let h = harness("open-executes");
    let page = focused_page(&h);
    let zshrc = file(&h, ".zshrc", b"export A=1\n");
    let agent = file(&h, common::AGENT_FILE, b"<plist/>\n");
    let claimed = open_and_claim(&h, &page, &zshrc);
    assert_eq!(claimed["mode"], "edit");
    assert_eq!(claimed["executes"], true);
    let id = claimed["file"].as_str().unwrap().to_owned();
    let text = read(&page, &id);
    assert_eq!(text["protected"], true);
    page.result(
        "openFile.save",
        json!({"file": id, "baseHash": text["hash"], "text": "export A=2\n"}),
    );
    assert_eq!(std::fs::read(&zshrc).unwrap(), b"export A=2\n");
    // Its own journal line with the mark, and a copy before it.
    let journal = h.journal();
    let line = journal
        .iter()
        .rev()
        .find(|l| l.contains("\"openFile.save\""))
        .unwrap();
    assert!(
        line.contains("\"executes\":true") && line.contains(&id),
        "{line}"
    );
    assert!(!line.contains(".zshrc"), "{line}");
    assert_eq!(
        page.result("openFile.history", json!({"file": id}))["points"][0]["label"],
        "Before save"
    );
    let agent_id = open_and_claim(&h, &page, &agent)["file"]
        .as_str()
        .unwrap()
        .to_owned();
    // Read-only by the setting: every open file that runs by itself, now.
    let answer = h.admin_no_tty(
        AdminRequest::FilesPolicy {
            executes: Some(devtab_companion_api::methods::FileMode::Read),
        },
        None,
    );
    assert_eq!(code_of(&answer), "ok");
    for f in page.result("openFile.list", json!({})).as_array().unwrap() {
        assert_eq!(f["mode"], "read");
        assert_eq!(f["reason"], "executes");
    }
    let text = read(&page, &id);
    let error = page.error(
        "openFile.save",
        json!({"file": id, "baseHash": text["hash"], "text": "export A=3\n"}),
    );
    assert_eq!(error.code.as_str(), "not-editable");
    assert_eq!(error.data.unwrap()["reason"], "executes");
    assert_eq!(
        page.result("companion.state", json!({}))["openFiles"]["executes"],
        "read"
    );
    let reopened = h.opened(&agent);
    assert_eq!(reopened["mode"], "read");
    assert_eq!(reopened["reason"], "executes");
    assert_eq!(reopened["id"], agent_id);
    // Back to the default: writable again.
    h.admin_no_tty(
        AdminRequest::FilesPolicy {
            executes: Some(devtab_companion_api::methods::FileMode::Edit),
        },
        None,
    );
    assert_eq!(
        page.code(
            "openFile.save",
            json!({"file": id, "baseHash": text["hash"], "text": "export A=3\n"})
        ),
        "ok"
    );
    assert!(
        !std::fs::read_to_string(h.sup.layout.config())
            .unwrap()
            .contains("executes = \"read\"")
    );
}

#[test]
fn a_file_replaced_moved_or_turned_into_a_symlink_falls_to_read_only_until_opened_again() {
    let h = harness("open-replaced");
    let page = focused_page(&h);
    // Replaced by another inode between the claim and the save.
    let a = file(&h, "notes/a.txt", b"a\n");
    let id = open_and_claim(&h, &page, &a)["file"]
        .as_str()
        .unwrap()
        .to_owned();
    let base = read(&page, &id)["hash"].as_str().unwrap().to_owned();
    let other = h.home().join("notes/a.new");
    std::fs::write(&other, b"a\n").unwrap();
    std::fs::rename(&other, &a).unwrap();
    let error = page.error(
        "openFile.save",
        json!({"file": id, "baseHash": base, "text": "written?\n"}),
    );
    assert_eq!(error.code.as_str(), "not-editable");
    assert_eq!(error.data.unwrap()["reason"], "replaced");
    assert_eq!(std::fs::read(&a).unwrap(), b"a\n");
    let listed = page.result("openFile.list", json!({}));
    assert_eq!(listed[0]["mode"], "read");
    assert_eq!(listed[0]["reason"], "replaced");
    // Reading still shows what is at the path now (a regular file).
    assert_eq!(read(&page, &id)["text"], "a\n");
    // A person's opening makes it writable again.
    assert_eq!(h.opened(&a)["mode"], "edit");
    page.open_requested();
    assert!(matches!(
        save(&page, &id, &base, "b\n"),
        devtab_companion_api::envelope::ServerFrame::Result { .. }
    ));
    assert_eq!(std::fs::read(&a).unwrap(), b"b\n");

    // Moved away.
    let m = file(&h, "notes/m.txt", b"m\n");
    let mid = open_and_claim(&h, &page, &m)["file"]
        .as_str()
        .unwrap()
        .to_owned();
    std::fs::rename(&m, h.home().join("notes/elsewhere.txt")).unwrap();
    assert_eq!(
        page.code("openFile.read", json!({"file": mid})),
        "not-found"
    );
    let f = page.result("openFile.list", json!({}));
    let entry = f
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["file"] == mid)
        .unwrap();
    assert_eq!(entry["reason"], "replaced");

    // Turned into a symlink (to a secret): never read through it, never written.
    let s = file(&h, "notes/s.txt", b"s\n");
    let key = file(&h, ".ssh/id_rsa", b"key\n");
    let sid = open_and_claim(&h, &page, &s)["file"]
        .as_str()
        .unwrap()
        .to_owned();
    let sbase = read(&page, &sid)["hash"].as_str().unwrap().to_owned();
    std::fs::remove_file(&s).unwrap();
    common::symlink(&key, &s).unwrap();
    assert_eq!(
        page.code("openFile.read", json!({"file": sid})),
        "not-found"
    );
    assert_eq!(
        page.error(
            "openFile.save",
            json!({"file": sid, "baseHash": sbase, "text": "x\n"})
        )
        .data
        .unwrap()["reason"],
        "replaced"
    );
    assert_eq!(std::fs::read(&key).unwrap(), b"key\n");
    assert!(
        std::fs::symlink_metadata(&s)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn the_file_s_own_limits_binary_too_large_not_utf8_and_read_only_on_disk() {
    let h = harness("open-limits");
    let page = focused_page(&h);
    let binary = file(&h, "notes/a.bin", b"\x00\x01\x02");
    let answer = h.open(&binary, false);
    assert_eq!(code_of(&answer), "binary");
    let big = file(&h, "notes/big.txt", &vec![b'x'; 5 * 1024 * 1024 + 1]);
    assert_eq!(code_of(&h.open(&big, false)), "too-large");
    assert_eq!(
        code_of(&h.open(&h.home().join("notes"), false)),
        "not-found"
    );
    assert_eq!(
        code_of(&h.open(&h.home().join("nope.txt"), false)),
        "not-found"
    );
    assert_eq!(
        code_of(&h.open(Path::new("relative.txt"), false)),
        "not-found"
    );
    assert!(page.waiting().is_none());
    // Not UTF-8: shown as windows-1252, never written.
    let latin = file(&h, "notes/latin.txt", b"caf\xe9\n");
    let claimed = open_and_claim(&h, &page, &latin);
    assert_eq!(claimed["mode"], "read");
    assert_eq!(claimed["reason"], "not-utf8");
    let text = read(&page, claimed["file"].as_str().unwrap());
    assert_eq!(text["text"], "caf\u{e9}\n");
    assert_eq!(text["encoding"], "windows-1252");
    // Read-only on disk.
    let locked = file(&h, "notes/locked.txt", b"x\n");
    common::set_mode(&locked, 0o444);
    let claimed = open_and_claim(&h, &page, &locked);
    assert_eq!(claimed["reason"], "read-only-file");
    // Asked read-only, then opened again without: writable.
    let plain = file(&h, "notes/plain.txt", b"x\n");
    match h.open(&plain, true) {
        AdminResponse::Ok { result } => {
            assert_eq!(result["mode"], "read");
            assert_eq!(result["reason"], "requested");
        }
        other => panic!("{other:?}"),
    }
    page.open_requested();
    assert_eq!(h.opened(&plain)["mode"], "edit");
    // A file that grew above the limit after it was opened is not read.
    std::fs::write(&plain, vec![b'y'; 5 * 1024 * 1024 + 1]).unwrap();
    let list = page.result("openFile.list", json!({}));
    let id = list
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["displayPath"] == "~/notes/plain.txt")
        .unwrap()["file"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(page.code("openFile.read", json!({"file": id})), "too-large");
}

#[test]
fn openings_are_limited_to_five_in_ten_seconds_and_eight_waiting() {
    let h = Harness::new("open-flow");
    let notes: Vec<PathBuf> = (0..12)
        .map(|i| file(&h, &format!("notes/{i}.txt"), b"x\n"))
        .collect();
    for n in &notes[..5] {
        assert_eq!(code_of(&h.open(n, false)), "ok");
    }
    assert_eq!(code_of(&h.open(&notes[5], false)), "rate-limited");
    h.clock.advance(10_000);
    for n in &notes[5..8] {
        assert_eq!(code_of(&h.open(n, false)), "ok");
    }
    // Eight wait for a page now.
    assert_eq!(code_of(&h.open(&notes[8], false)), "rate-limited");
    // A page claims one: room for another.
    let page = h.page(7, Some(EXT));
    let tokens = page.result("openFile.pending", json!({}));
    assert_eq!(tokens["tokens"].as_array().unwrap().len(), 8);
    page.result("openFile.claim", json!({"token": tokens["tokens"][0]}));
    assert_eq!(code_of(&h.open(&notes[8], false)), "ok");
    // Two minutes later every waiting opening is gone.
    h.clock.advance(2 * MINUTE);
    assert_eq!(code_of(&h.open(&notes[9], false)), "ok");
    assert_eq!(
        page.result("openFile.pending", json!({}))["tokens"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn at_most_twenty_files_and_thirty_days_without_opening() {
    let h = harness("open-twenty");
    let page = focused_page(&h);
    let mut ids = Vec::new();
    // All in the same millisecond (the clock does not move): the order of the openings decides, not their times.
    for i in 0..21 {
        let path = file(&h, &format!("notes/{i}.txt"), b"x\n");
        ids.push(h.opened(&path)["id"].as_str().unwrap().to_owned());
        page.open_requested();
    }
    let list = page.result("openFile.list", json!({}));
    assert_eq!(list.as_array().unwrap().len(), 20);
    // The one opened longest ago fell out, with its right.
    assert_eq!(
        page.code("openFile.read", json!({"file": ids[0]})),
        "not-found"
    );
    assert_eq!(list[0]["file"], ids[20]);
    assert!(
        h.journal()
            .iter()
            .any(|l| l.contains("\"why\":\"full\"") && l.contains(&ids[0]))
    );
    // A file opened again renews its time; the others lapse after thirty days.
    let id1 = ids[1].clone();
    let base = read(&page, &id1)["hash"].as_str().unwrap().to_owned();
    page.result(
        "openFile.save",
        json!({"file": id1, "baseHash": base, "text": "y\n"}),
    );
    let copies = h.sup.layout.snapshots().join(&id1);
    assert!(copies.is_dir());
    h.clock.advance(29 * DAY);
    h.opened(&h.home().join("notes/5.txt"));
    page.open_requested();
    h.clock.advance(DAY + 1000);
    let list = page.result("openFile.list", json!({}));
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list[0]["file"], ids[5]);
    assert_eq!(
        page.code("openFile.read", json!({"file": id1})),
        "not-found"
    );
    assert!(!copies.exists(), "the copies of a lapsed file are deleted");
}

#[test]
fn a_file_inside_an_added_project_opens_as_the_project_s_file() {
    let h = harness("open-project");
    let page = focused_page(&h);
    let app = h.root.join("src").join("app.txt");
    let opened = h.opened(&app);
    assert_eq!(opened["target"], "project");
    assert_eq!(opened["id"], PROJECT);
    assert_eq!(opened["mode"], "view");
    let token = page.open_requested().unwrap();
    let claimed = page.result("openFile.claim", json!({"token": token}));
    assert_eq!(
        claimed,
        json!({"kind": "project", "project": PROJECT, "path": "src/app.txt", "name": "app.txt",
               "displayPath": h.sup.display(&app), "class": "view",
               "line": null, "column": null})
    );
    // Not an open file of its own.
    assert_eq!(page.result("openFile.list", json!({})), json!([]));
    // Through a symlink into the project too.
    let link = h.home().join("app-link.txt");
    common::symlink(h.root.join("src/app.txt"), &link).unwrap();
    assert_eq!(h.opened(&link)["target"], "project");
    // Never anything under .git.
    assert_eq!(
        code_of(&h.open(&h.root.join(".git/config"), false)),
        "protected-path"
    );
}

#[test]
fn a_pause_stops_the_writes_of_open_files() {
    let h = harness("open-pause");
    let page = focused_page(&h);
    let note = file(&h, "notes/a.txt", b"a\n");
    let id = open_and_claim(&h, &page, &note)["file"]
        .as_str()
        .unwrap()
        .to_owned();
    let base = read(&page, &id)["hash"].as_str().unwrap().to_owned();
    h.sup.set_paused(true);
    assert_eq!(page.result("companion.state", json!({}))["paused"], true);
    assert_eq!(
        page.code(
            "openFile.save",
            json!({"file": id, "baseHash": base, "text": "b\n"})
        ),
        "paused"
    );
    assert_eq!(
        page.code(
            "openFile.restore",
            json!({"file": id, "point": format!("f:{}@1", "0".repeat(64)), "currentHash": base})
        ),
        "paused"
    );
    assert_eq!(std::fs::read(&note).unwrap(), b"a\n");
    h.sup.set_paused(false);
    assert_eq!(
        page.code(
            "openFile.save",
            json!({"file": id, "baseHash": base, "text": "b\n"})
        ),
        "ok"
    );
}

#[test]
fn forgetting_takes_the_right_back_and_deletes_the_copies() {
    let h = harness("open-forget");
    let page = focused_page(&h);
    let a = file(&h, "notes/a.txt", b"a\n");
    let b = file(&h, "notes/b.txt", b"b\n");
    let c = file(&h, "notes/c.txt", b"c\n");
    let ida = open_and_claim(&h, &page, &a)["file"]
        .as_str()
        .unwrap()
        .to_owned();
    let base = read(&page, &ida)["hash"].as_str().unwrap().to_owned();
    page.result(
        "openFile.save",
        json!({"file": ida, "baseHash": base, "text": "aa\n"}),
    );
    assert!(h.sup.layout.snapshots().join(&ida).is_dir());
    assert_eq!(page.code("openFile.forget", json!({"file": ida})), "ok");
    assert_eq!(
        page.code("openFile.read", json!({"file": ida})),
        "not-found"
    );
    assert_eq!(
        page.code("openFile.forget", json!({"file": ida})),
        "not-found"
    );
    assert!(!h.sup.layout.snapshots().join(&ida).exists());
    assert_eq!(std::fs::read(&a).unwrap(), b"aa\n");
    // An opening still waiting goes with its file.
    h.opened(&b);
    let token = page.open_requested().unwrap();
    let answer = h.admin_no_tty(
        AdminRequest::FilesForget {
            file: Some(b.to_string_lossy().into_owned()),
            all: false,
        },
        None,
    );
    assert_eq!(code_of(&answer), "ok");
    assert_eq!(
        page.code("openFile.claim", json!({"token": token})),
        "not-found"
    );
    open_and_claim(&h, &page, &c);
    let answer = h.admin_no_tty(
        AdminRequest::FilesForget {
            file: None,
            all: true,
        },
        None,
    );
    assert_eq!(code_of(&answer), "ok");
    assert_eq!(page.result("openFile.list", json!({})), json!([]));
    assert_eq!(
        code_of(&h.admin_no_tty(
            AdminRequest::FilesForget {
                file: Some("f_abcdefgh23".into()),
                all: false
            },
            None
        )),
        "not-found"
    );
    // Ids that are not ids are not found, before anything is looked at.
    for bad in ["../x", "p_abcdefgh23", ""] {
        assert_eq!(
            page.code("openFile.read", json!({"file": bad})),
            "not-found"
        );
    }
    assert_eq!(page.code("openFile.read", json!({})), "invalid-params");
}

#[test]
fn the_journal_says_how_each_opening_came_and_never_names_a_path() {
    let h = harness("open-journal");
    let page = focused_page(&h);
    let note = file(&h, "notes/secret-name-free.txt", b"a\n");
    let id = open_and_claim(&h, &page, &note)["file"]
        .as_str()
        .unwrap()
        .to_owned();
    let base = read(&page, &id)["hash"].as_str().unwrap().to_owned();
    page.result(
        "openFile.save",
        json!({"file": id, "baseHash": base, "text": "b\n"}),
    );
    page.result("openFile.forget", json!({"file": id}));
    let journal = h.journal();
    let open = journal
        .iter()
        .find(|l| l.contains("\"method\":\"open\""))
        .unwrap();
    for part in [
        "\"entry\":\"terminal\"",
        "\"mode\":\"edit\"",
        "\"confirmed\":\"terminal\"",
        "\"channel\":\"devtab\"",
    ] {
        assert!(open.contains(part), "{open}");
    }
    assert!(open.contains(&id), "{open}");
    assert!(
        journal
            .iter()
            .any(|l| l.contains("\"openFile.claim\"") && l.contains(&id))
    );
    assert!(
        journal
            .iter()
            .any(|l| l.contains("\"openFile.save\"") && l.contains("\"files\":1"))
    );
    assert!(
        journal
            .iter()
            .any(|l| l.contains("\"openFile.forget\"") && l.contains("\"why\":\"page\""))
    );
    for line in &journal {
        assert!(!line.contains("secret-name-free"), "{line}");
        assert!(!line.contains("notes"), "{line}");
    }
}

#[test]
fn the_capability_is_announced_and_only_reported_pages_are_chosen() {
    let h = harness("open-announce");
    let (tx, out) = std::sync::mpsc::sync_channel(16);
    let conn = std::sync::Arc::new(devtabd::api::conn::Conn::new(
        3,
        tx,
        900 * 1024,
        Some(false),
    ));
    devtabd::api::handle_frame(
        &h.sup,
        &conn,
        br#"{"type":"hello","extension":"x","api":[1]}"#,
    );
    let devtab_companion_api::envelope::ServerFrame::Welcome(w) =
        serde_json::from_slice(&out.recv().unwrap()).unwrap()
    else {
        panic!()
    };
    for m in [
        "page.activity",
        "openFile.pending",
        "openFile.claim",
        "openFile.list",
        "openFile.read",
        "openFile.save",
        "openFile.history",
        "openFile.historyContent",
        "openFile.restore",
        "openFile.forget",
    ] {
        assert!(w.methods.contains(&m.to_owned()), "{m}");
    }
    assert_eq!(w.limits.max_open_files, 20);
    assert_eq!(w.limits.open_token_ms, 120_000);
    assert_eq!(
        h.result("companion.state", json!({}))["openFiles"],
        json!({"executes": "edit"})
    );
    // The relay's frame counts only as the first one: a page cannot name its own origin later.
    let page = h.page(4, None);
    assert_eq!(
        page.send(json!({"type": "relay", "origin": EXT})),
        devtabd::api::Flow::Continue
    );
    assert!(matches!(
        page.recv(),
        devtab_companion_api::envelope::ServerFrame::Error { id: None, .. }
    ));
    assert_eq!(page.conn.origin(), None);
}

#[test]
fn the_open_file_list_survives_a_restart_of_the_supervisor() {
    let h = harness("open-restart");
    let note = file(&h, "notes/a.txt", b"a\n");
    let id = h.opened(&note)["id"].as_str().unwrap().to_owned();
    let stored = std::fs::read_to_string(h.sup.layout.open_files()).unwrap();
    assert!(stored.contains(&id));
    assert_eq!(
        devtabd::sys::privacy_mode(
            &h.sup.layout.open_files(),
            &std::fs::metadata(h.sup.layout.open_files()).unwrap()
        ),
        0o600
    );
    let again = devtabd::open_files::OpenFiles::new(h.sup.layout.open_files());
    assert_eq!(again.get(&id).unwrap().path, note.canonical().unwrap());
}
