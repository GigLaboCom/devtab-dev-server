//! "Open With": the socket `open.sock` on a socket pair with the harness's supervisor (the one request, every
//! refusal — an unknown field, a second request, another entry, a peer that is not the helper, a hostile path, a
//! type not accepted, the flow limits — the mode by place, `via` and the journal, a page told, the browser started
//! for no page), and `devtab integrate on|off|status` of both entries ("Open With" and links) on fake roots with a
//! scripted registrar: what is copied, which registration call is made, and that `off` undoes exactly what `on` did.
//! Nothing is registered with the system. What a link opens is `links.rs`.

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

use common::Harness;
use devtab_companion_api::admin::{
    AdminRequest, AdminResponse, BrowserKind, IntegrationEntry, LinkOutside,
};
use devtab_companion_api::frames::{read_frame, write_frame};
use devtab_companion_api::open::OpenAnswer;
use devtabd::integration::{IntegrationRoots, IntegrationSystem};
use devtabd::sys::UnixStream;
use devtabd::sys::{Registrar, integration as item};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const ID: &str = "abcdefghijklmnopabcdefghijklmnop";
const EXT: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
/// Chrome's data folder, relative to the home folder, where this system keeps it.
fn chrome_data() -> &'static str {
    devtabd::sys::browsers::data_in_home(devtab_companion_api::admin::BrowserKind::Chrome)
}
/// The real files that give each helper its identifier: the bundles' `Info.plist` on macOS, the desktop entries on
/// Linux.
#[cfg(target_os = "macos")]
const PLIST: &str = include_str!("../../../packaging/app/open/Info.plist.in");
#[cfg(target_os = "macos")]
const LINK_PLIST: &str = include_str!("../../../packaging/app/link/Info.plist.in");
#[cfg(target_os = "linux")]
const PLIST: &str = include_str!("../../../packaging/desktop/open.desktop.in");
#[cfg(target_os = "linux")]
const LINK_PLIST: &str = include_str!("../../../packaging/desktop/link.desktop.in");
#[cfg(target_os = "windows")]
const PLIST: &str = include_str!("../../../packaging/app/open/devtab-item.txt.in");
#[cfg(target_os = "windows")]
const LINK_PLIST: &str = include_str!("../../../packaging/app/link/devtab-item.txt.in");

/// Where `on` puts a helper, relative to the home folder, and as the person reads it (`~/` and the rest with `/` on
/// every system).
fn placed_rel(name: &str) -> PathBuf {
    Path::new(item::PLACE_IN_HOME).join(name)
}
fn shown_at(name: &str) -> String {
    format!("~/{}/{name}", item::PLACE_IN_HOME.replace('\\', "/"))
}
/// The folders `on` will create on the way to the place, outermost first: the ones not there yet (on Linux the
/// companion's own state is under `~/.local/share` already).
fn created_on_the_way(home: &Path) -> Vec<String> {
    let mut at = home.to_path_buf();
    Path::new(item::PLACE_IN_HOME)
        .components()
        .filter_map(|c| {
            at = at.join(c);
            (!at.exists()).then(|| at.to_string_lossy().into_owned())
        })
        .collect()
}

fn frame(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write_frame(&mut out, v.to_string().as_bytes(), 1 << 20).unwrap();
    out
}

/// Sends `bytes` on `open.sock` (a socket pair served by the supervisor's handler, as its accept loop would) and
/// returns every answer frame.
fn ask_bytes(h: &Harness, bytes: &[u8]) -> Vec<OpenAnswer> {
    let (mut client, server) = UnixStream::pair().unwrap();
    let sup = h.sup.clone();
    let handler = std::thread::spawn(move || devtabd::sockets::open_conn(&sup, server));
    // The supervisor may close before reading everything (a refusal): what was not read is lost on purpose.
    let _ = client.write_all(bytes);
    let _ = client.shutdown(std::net::Shutdown::Write);
    let mut answers = Vec::new();
    while let Ok(Some(f)) = read_frame(&mut client, 1 << 20) {
        answers.push(serde_json::from_slice(&f).unwrap());
    }
    handler.join().unwrap();
    answers
}

fn ask(h: &Harness, raw: &str) -> Vec<OpenAnswer> {
    ask_bytes(h, &frame(&json!({"entry": "file", "raw": raw})))
}

/// A harness whose `open.sock` accepts this test's own executable as the helper.
fn harness(label: &str, change: impl FnOnce(&mut devtabd::config::Config)) -> Harness {
    let h = Harness::with_config(label, change);
    h.sup
        .set_open_helpers(vec![std::env::current_exe().unwrap()]);
    h
}

fn note(h: &Harness, rel: &str, text: &str) -> PathBuf {
    let path = h.home().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path.canonical().unwrap()
}

fn refusal(answers: &[OpenAnswer]) -> (String, String) {
    match answers {
        [OpenAnswer::Refused { code, message }] => (code.clone(), message.clone()),
        other => panic!("expected one refusal, got {other:?}"),
    }
}

/// The accepted frame's browser and the final frame.
fn opened(answers: &[OpenAnswer]) -> (Option<String>, OpenAnswer) {
    match answers {
        [
            OpenAnswer::Accepted { activate },
            done @ OpenAnswer::Done { .. },
        ] => (activate.clone(), done.clone()),
        other => panic!("expected accepted then done, got {other:?}"),
    }
}

fn files(h: &Harness) -> Vec<Value> {
    match h.admin_no_tty(AdminRequest::FilesList, None) {
        AdminResponse::Ok { result } => result.as_array().unwrap().clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_one_request_opens_the_file_with_via_open_with_tells_the_page_and_is_journaled() {
    let h = harness("ow-one", |c| c.browser.kind = Some(BrowserKind::Chrome));
    let page = h.page(5, Some(EXT));
    page.focused(true, 1_000);
    let file = note(&h, "notes/todo.md", "- one\n");
    let (activate, done) = opened(&ask(&h, file.to_str().unwrap()));
    // The browser to yield activation to: the one set (none is installed in the harness to be found).
    assert_eq!(
        activate.as_deref(),
        Some(devtabd::sys::browsers::bundle_id(
            devtab_companion_api::admin::BrowserKind::Chrome
        ))
    );
    let OpenAnswer::Done {
        message,
        target,
        display_path,
        mode,
        delivered,
        ..
    } = done
    else {
        unreachable!()
    };
    assert_eq!(
        (
            target.as_str(),
            display_path.as_str(),
            mode.as_str(),
            delivered
        ),
        ("file", "~/notes/todo.md", "edit", true)
    );
    assert_eq!(
        message,
        "Opened ~/notes/todo.md on the DevTab.Dev page: editable."
    );
    let token = page.open_requested().expect("the page is told");
    let claimed = page.result("openFile.claim", json!({ "token": token }));
    assert_eq!(claimed["kind"], json!("file"));
    assert_eq!(claimed["mode"], json!("edit"));
    let list = page.result("openFile.list", json!({}));
    assert_eq!(list[0]["via"], json!("open-with"));
    assert_eq!(files(&h)[0]["via"], json!("open-with"));
    let journal = h.journal().join("\n");
    let line = h
        .journal()
        .into_iter()
        .find(|l| l.contains("\"channel\":\"open-with\""))
        .unwrap_or_else(|| panic!("{journal}"));
    assert!(
        line.contains("\"method\":\"open\"")
            && line.contains("\"outcome\":\"ok\"")
            && line.contains("\"entry\":\"open-with\"")
            && line.contains("\"confirmed\":\"open-with\"")
            && line.contains("\"file\":\"f_"),
        "{line}"
    );
    assert!(!journal.contains("todo.md") && !journal.contains(&*h.home().to_string_lossy()));
}

#[test]
fn without_a_browser_known_no_activation_is_named() {
    let h = harness("ow-noact", |_| {});
    let file = note(&h, "notes/a.txt", "a\n");
    let (activate, done) = opened(&ask(&h, file.to_str().unwrap()));
    assert_eq!(activate, None);
    let OpenAnswer::Done {
        delivered,
        message,
        browser,
        ..
    } = done
    else {
        unreachable!()
    };
    assert!(!delivered);
    assert_eq!(browser.unwrap().outcome, "not-started");
    assert!(
        message.ends_with(
            "~/notes/a.txt waits two minutes for the DevTab.Dev page to be opened (editable)."
        ),
        "{message}"
    );
}

#[test]
fn an_unknown_field_another_entry_or_not_a_request_is_refused_and_opens_nothing() {
    let h = harness("ow-shape", |_| {});
    let file = note(&h, "notes/a.md", "a\n");
    let raw = file.to_str().unwrap();
    for bad in [
        json!({"entry": "file", "raw": raw, "line": 3}),
        json!({"entry": "file", "raw": raw, "mode": "edit"}),
        json!({"entry": "file"}),
        json!({"raw": raw}),
        json!([raw]),
        json!("open"),
    ] {
        let (code, _) = refusal(&ask_bytes(&h, &frame(&bad)));
        assert_eq!(code, "invalid-params", "{bad}");
    }
    let (code, message) = refusal(&ask_bytes(
        &h,
        &frame(&json!({"entry": "folder", "raw": raw})),
    ));
    assert_eq!(code, "invalid-params");
    assert!(
        message.contains("only a file (entry \"file\") or a link (entry \"url\")"),
        "{message}"
    );
    // A path is not a link (written with `/`: a `\\` of Windows is refused before, as a character no link holds).
    let (code, message) = refusal(&ask_bytes(
        &h,
        &frame(&json!({"entry": "url", "raw": common::slashed(&file)})),
    ));
    assert_eq!(code, "invalid-params");
    assert!(message.contains("only devtab://file/"), "{message}");
    // Not JSON, and a frame above the limit.
    assert_eq!(
        refusal(&ask_bytes(&h, &frame(&json!(null))[..4])).0,
        "invalid-params"
    );
    let huge = json!({"entry": "file", "raw": format!("/{}", "a".repeat(4200))});
    assert_eq!(refusal(&ask_bytes(&h, &frame(&huge))).0, "invalid-params");
    assert!(files(&h).is_empty());
}

#[test]
fn a_second_request_on_the_connection_is_refused_and_neither_opens() {
    let h = harness("ow-second", |_| {});
    let a = note(&h, "notes/a.md", "a\n");
    let b = note(&h, "notes/b.md", "b\n");
    let mut bytes = frame(&json!({"entry": "file", "raw": a.to_str().unwrap()}));
    bytes.extend(frame(&json!({"entry": "file", "raw": b.to_str().unwrap()})));
    let (code, message) = refusal(&ask_bytes(&h, &bytes));
    assert_eq!(code, "invalid-params");
    assert!(message.contains("one request per connection"), "{message}");
    assert!(files(&h).is_empty());
}

#[test]
fn a_peer_that_is_not_the_helper_is_refused() {
    let h = harness("ow-peer", |_| {});
    h.sup
        .set_open_helpers(vec![PathBuf::from("/nonexistent/devtab-open")]);
    let file = note(&h, "notes/a.md", "a\n");
    let (code, message) = refusal(&ask(&h, file.to_str().unwrap()));
    assert_eq!(code, "peer-not-allowed");
    assert!(message.contains("may not use"), "{message}");
    assert!(files(&h).is_empty());
    let journal = h.journal().join("\n");
    assert!(
        journal.contains("\"channel\":\"open-with\"")
            && journal.contains("\"outcome\":\"peer-not-allowed\""),
        "{journal}"
    );
    // The helper `devtab integrate on` placed is always among the accepted ones.
    assert!(h.sup.open_helpers().iter().any(|p| {
        p.ends_with(item::helper_in(Path::new(&placed_rel(
            item::OPEN_WITH_ITEM,
        ))))
    }));
}

#[test]
fn a_sandboxed_peer_is_refused() {
    use devtabd::peer::{Refusal, Role, decide};
    let cred = devtabd::sys::PeerCred {
        uid: devtabd::sys::uid(),
        pid: 42,
        token: devtabd::sys::AuditToken::default(),
    };
    let me = std::env::current_exe().unwrap();
    assert_eq!(
        decide(
            Role::Open,
            &cred,
            devtabd::sys::uid(),
            Some(true),
            Some(&me),
            std::slice::from_ref(&me)
        ),
        Err(Refusal::Sandboxed)
    );
    assert!(
        decide(
            Role::Open,
            &cred,
            devtabd::sys::uid(),
            Some(false),
            Some(&me),
            std::slice::from_ref(&me)
        )
        .is_ok()
    );
}

#[test]
fn hostile_paths_are_refused_again_by_the_supervisor() {
    let h = harness("ow-paths", |_| {});
    // Absolute on this system: from the root of the test's file system (`/`, or a drive's root on Windows).
    let root = common::file_system_root(h.dir.path());
    let abs = |rest: &str| root.join(rest).to_string_lossy().into_owned();
    for bad in [
        "relative/a.md".to_owned(),
        "-rf".to_owned(),
        String::new(),
        abs("a/line\nbreak.md"),
        abs("a/\u{202E}dm.txt"),
        abs(&"a".repeat(1100)),
    ] {
        let (code, _) = refusal(&ask(&h, &bad));
        assert_eq!(code, "invalid-params", "{bad:?}");
    }
    let (code, _) = refusal(&ask(&h, &abs("nonexistent/x.md")));
    assert_eq!(code, "not-found");
    let dir = h.home().join("notes");
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(refusal(&ask(&h, dir.to_str().unwrap())).0, "not-found");
    assert!(files(&h).is_empty());
}

#[test]
fn a_file_of_a_type_not_accepted_is_refused_in_a_sentence() {
    let h = harness("ow-types", |c| {
        c.integration.open_with.types = Some(vec!["md".into(), "txt".into()]);
    });
    let png = note(&h, "notes/photo.png", "not really a picture\n");
    let (code, message) = refusal(&ask(&h, png.to_str().unwrap()));
    assert_eq!(code, "not-accepted");
    assert_eq!(
        message,
        "~/notes/photo.png is not a type of file Open With opens here (`devtab integrate on open-with --types …` \
         changes the types)"
    );
    let py = note(&h, "notes/a.py", "print(1)\n");
    assert_eq!(refusal(&ask(&h, py.to_str().unwrap())).0, "not-accepted");
    // A symlink is judged by its target.
    common::symlink(&png, h.home().join("notes/looks.md")).unwrap();
    assert_eq!(
        refusal(&ask(&h, h.home().join("notes/looks.md").to_str().unwrap())).0,
        "not-accepted"
    );
    let md = note(&h, "notes/a.MD", "a\n");
    opened(&ask(&h, md.to_str().unwrap()));
    assert_eq!(files(&h).len(), 1);
    // `*` accepts any file the page can show; a binary one is still refused by the rules of open files.
    let h = harness("ow-any", |c| {
        c.integration.open_with.types = Some(vec!["*".into()]);
    });
    let png = note(&h, "notes/photo.png", "text after all\n");
    opened(&ask(&h, png.to_str().unwrap()));
    let bin = h.home().join("notes/real.png");
    std::fs::write(&bin, b"\x89PNG\x00\x01").unwrap();
    assert_eq!(refusal(&ask(&h, bin.to_str().unwrap())).0, "binary");
}

#[test]
fn files_without_an_extension_are_accepted_and_judged_by_the_places_unless_turned_off() {
    let h = harness("ow-noext", |c| {
        c.limits.opens_per_ten_seconds = 100;
        c.limits.max_pending_opens = 100;
    });
    scripted(&h, true);
    let mode_of = |path: &Path| -> (String, Option<String>) {
        let (_, done) = opened(&ask(&h, path.to_str().unwrap()));
        let OpenAnswer::Done { mode, reason, .. } = done else {
            unreachable!()
        };
        (mode, reason)
    };
    // D42: a file that runs by itself opens editable, with the mark.
    let zshrc = note(&h, ".zshrc", "export A=1\n");
    assert_eq!(mode_of(&zshrc), ("edit".into(), None));
    let entry = files(&h)
        .into_iter()
        .find(|f| f["displayPath"] == json!("~/.zshrc"))
        .unwrap();
    assert_eq!(entry["executes"], json!(true));
    // A secret: read-only.
    let key = note(&h, ".ssh/id_rsa", "-----BEGIN DUMMY KEY-----\n");
    assert_eq!(mode_of(&key), ("read".into(), Some("secret".into())));
    let license = note(&h, "work/LICENSE", "MIT\n");
    assert_eq!(mode_of(&license), ("edit".into(), None));
    // A binary without an extension: refused by the content rule, not by its type.
    let tool = h.home().join("bin/tool");
    std::fs::create_dir_all(tool.parent().unwrap()).unwrap();
    std::fs::write(&tool, b"\xcf\xfa\xed\xfe\x00\x00\x01").unwrap();
    assert_eq!(refusal(&ask(&h, tool.to_str().unwrap())).0, "binary");
    // A type that is not listed is still refused.
    let png = note(&h, "notes/photo.png", "text\n");
    assert_eq!(refusal(&ask(&h, png.to_str().unwrap())).0, "not-accepted");
    // Turned off: refused by name, in a sentence; turned on again: accepted.
    let shown = integrate(
        &h,
        AdminRequest::IntegrateOn {
            entry: IntegrationEntry::OpenWith,
            types: None,
            no_extension: Some(false),
            outside: None,
        },
    )
    .unwrap();
    assert_eq!(shown["openWith"]["noExtension"], json!(false));
    assert!(shown["done"].as_array().unwrap().contains(&json!(
        "It refuses files without an extension (.zshrc, LICENSE)."
    )));
    let (code, message) = refusal(&ask(&h, zshrc.to_str().unwrap()));
    assert_eq!(code, "not-accepted");
    assert_eq!(
        message,
        "~/.zshrc has no file name extension, and Open With opens such files only after `devtab integrate on \
         open-with --no-extension accept`"
    );
    let config = std::fs::read_to_string(h.sup.layout.config()).unwrap();
    assert!(config.contains("no_extension = false"), "{config}");
    // `*` still takes any file.
    let h2 = harness("ow-noext-any", |c| {
        c.integration.open_with.types = Some(vec!["*".into()]);
        c.integration.open_with.no_extension = false;
    });
    let z = note(&h2, ".zshrc", "export A=1\n");
    opened(&ask(&h2, z.to_str().unwrap()));
    integrate(
        &h,
        AdminRequest::IntegrateOn {
            entry: IntegrationEntry::OpenWith,
            types: None,
            no_extension: Some(true),
            outside: None,
        },
    )
    .unwrap();
    assert_eq!(mode_of(&zshrc), ("edit".into(), None));
}

#[test]
fn the_flow_limits_of_openings_hold_for_open_with_too() {
    let h = harness("ow-flow", |_| {});
    for n in 0..5 {
        let f = note(&h, &format!("notes/{n}.txt"), "x\n");
        opened(&ask(&h, f.to_str().unwrap()));
    }
    let f = note(&h, "notes/6.txt", "x\n");
    let (code, message) = refusal(&ask(&h, f.to_str().unwrap()));
    assert_eq!(code, "rate-limited");
    assert!(message.contains("too many files"), "{message}");
    // Shared with `devtab open`: the terminal is refused as well.
    assert_eq!(h.admin_code(&h.open(&f, false)), "rate-limited");
    h.clock.advance(10_000);
    opened(&ask(&h, f.to_str().unwrap()));
}

#[test]
fn the_mode_follows_the_places_as_for_a_person_s_own_opening() {
    let h = harness("ow-places", |c| {
        c.limits.opens_per_ten_seconds = 100;
        c.limits.max_pending_opens = 100;
        c.integration.open_with.types = Some(vec!["*".into()]);
    });
    let mode_of = |path: &Path| -> (String, Option<String>) {
        let (_, done) = opened(&ask(&h, path.to_str().unwrap()));
        let OpenAnswer::Done { mode, reason, .. } = done else {
            unreachable!()
        };
        (mode, reason)
    };
    let plain = note(&h, "notes/a.md", "a\n");
    assert_eq!(mode_of(&plain), ("edit".into(), None));
    let key = note(&h, ".ssh/id_ed25519", "secret\n");
    assert_eq!(mode_of(&key), ("read".into(), Some("secret".into())));
    let env = note(&h, "work/.env", "TOKEN=x\n");
    assert_eq!(mode_of(&env), ("read".into(), Some("secret".into())));
    let zshrc = note(&h, ".zshrc", "export A=1\n");
    assert_eq!(mode_of(&zshrc), ("edit".into(), None));
    let list = files(&h);
    let entry = list
        .iter()
        .find(|f| f["displayPath"] == json!("~/.zshrc"))
        .unwrap();
    assert_eq!(entry["executes"], json!(true));
    let ro = note(&h, "notes/ro.md", "r\n");
    common::set_mode(&ro, 0o444);
    assert_eq!(mode_of(&ro), ("read".into(), Some("read-only-file".into())));
    // A symlink to a secret: the rules of the target.
    common::symlink(&key, h.home().join("notes/k.md")).unwrap();
    assert_eq!(
        mode_of(&h.home().join("notes/k.md")),
        ("read".into(), Some("secret".into()))
    );
    // Inside the added project: the project's file, with the project's class.
    let (_, done) = opened(&ask(&h, h.root.join("docs/readme.md").to_str().unwrap()));
    let OpenAnswer::Done { target, mode, .. } = done else {
        unreachable!()
    };
    assert_eq!((target.as_str(), mode.as_str()), ("project", "view"));
}

#[test]
fn with_no_page_the_browser_is_started_and_its_page_claims() {
    let h = harness("ow-browser", |_| {});
    std::fs::write(
        h.sup.layout.host_config(),
        format!("allowed_origins = [\"{EXT}\"]\nmanifests = []\n"),
    )
    .unwrap();
    let profile = h.home().join(chrome_data()).join("Default");
    std::fs::create_dir_all(profile.join("Extensions").join(ID).join("1.0.0_0")).unwrap();
    std::fs::write(profile.join("Preferences"), "{}").unwrap();
    let exe = h
        .dir
        .path()
        .join("Applications")
        .join(devtabd::sys::browsers::executable_in_apps(
            devtab_companion_api::admin::BrowserKind::Chrome,
        ));
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
    common::set_mode(&exe, 0o755);
    let page = Mutex::new(h.page(9, Some(EXT)));
    let claimed = Arc::new(Mutex::new(None));
    let out = claimed.clone();
    h.browser.on_launch(move |_, args| {
        let token = args[1].rsplit('/').next().unwrap().to_owned();
        *out.lock().unwrap() = Some(
            page.lock()
                .unwrap()
                .result("openFile.claim", json!({ "token": token })),
        );
    });
    let file = note(&h, "notes/todo.md", "- one\n");
    let (activate, done) = opened(&ask(&h, file.to_str().unwrap()));
    assert_eq!(
        activate.as_deref(),
        Some(devtabd::sys::browsers::bundle_id(
            devtab_companion_api::admin::BrowserKind::Chrome
        ))
    );
    let OpenAnswer::Done {
        message,
        browser,
        delivered,
        ..
    } = done
    else {
        unreachable!()
    };
    assert!(!delivered);
    assert_eq!(browser.unwrap().outcome, "claimed");
    assert_eq!(
        message,
        "Started Google Chrome; the DevTab.Dev page opened ~/notes/todo.md: editable."
    );
    assert_eq!(h.browser.launches().len(), 1);
    assert_eq!(
        claimed.lock().unwrap().clone().unwrap()["kind"],
        json!("file")
    );
}

// ---- devtab integrate on fake roots ----

/// A registrar that records every call; `register` fails when told to; `handlers` is what it says claims a scheme.
/// With `by_command`, it names a handler as Windows does, by a command line, and the companion's own is
/// [`own_command`] of the item asked about; else by the identifier, as macOS does (the trait's default).
#[derive(Default)]
struct Recorder {
    calls: Mutex<Vec<String>>,
    fail: std::sync::atomic::AtomicBool,
    known: Mutex<Option<bool>>,
    handlers: Mutex<Option<Vec<String>>>,
    by_command: std::sync::atomic::AtomicBool,
}

/// The command line a registrar that names handlers by their command lines lists for the helper of `item`.
fn own_command(item: &Path) -> String {
    format!("\"{}\" --url -- \"%1\"", item::helper_in(item).display())
}

impl Registrar for Recorder {
    fn register(&self, item: &Path) -> std::io::Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("register {}", item.display()));
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            Err(std::io::Error::other("scripted refusal"))
        } else {
            *self.known.lock().unwrap() = Some(true);
            Ok(())
        }
    }

    fn unregister(&self, item: &Path) -> std::io::Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("unregister {}", item.display()));
        *self.known.lock().unwrap() = Some(false);
        Ok(())
    }

    fn known(&self, _item: &Path) -> Option<bool> {
        *self.known.lock().unwrap()
    }

    fn scheme_handlers(&self, scheme: &str) -> Option<Vec<String>> {
        assert_eq!(scheme, "devtab");
        self.handlers.lock().unwrap().clone()
    }

    fn is_own_handler(&self, handler: &str, item: &Path, id: &str) -> bool {
        if self.by_command.load(std::sync::atomic::Ordering::SeqCst) {
            handler == own_command(item)
        } else {
            handler.eq_ignore_ascii_case(id)
        }
    }
}

struct Scripted {
    roots: IntegrationRoots,
    registrar: Arc<Recorder>,
}

impl IntegrationSystem for Scripted {
    fn roots(&self) -> IntegrationRoots {
        self.roots.clone()
    }

    fn registrar(&self) -> Arc<dyn Registrar> {
        self.registrar.clone()
    }
}

/// The assembled helpers in a fake build folder: both bundles of `assembled_one`.
fn assembled(dir: &Path) -> PathBuf {
    assembled_one(dir, item::LINK_ITEM, item::LINK_ID, LINK_PLIST);
    assembled_one(dir, item::OPEN_WITH_ITEM, item::OPEN_WITH_ID, PLIST)
}

/// One assembled helper: the bundle's identifier from its real `Info.plist`, but no document types and no URL types
/// (were the system to notice the stand-in, it would list it nowhere and send it no link), and a stand-in executable.
#[cfg(target_os = "macos")]
fn assembled_one(dir: &Path, name: &str, id: &str, plist: &str) -> PathBuf {
    let app = dir.join(item::ASSEMBLED_IN).join(name);
    std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
    let real = plist.replace("@VERSION@", "0.1.0");
    let id_line = real
        .lines()
        .skip_while(|l| !l.contains("<key>CFBundleIdentifier</key>"))
        .take(2)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(id_line.contains(id), "{id_line}");
    std::fs::write(
        app.join("Contents/Info.plist"),
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n{id_line}\n</dict>\n</plist>\n"),
    )
    .unwrap();
    std::fs::write(app.join("Contents/PkgInfo"), "APPL????").unwrap();
    let exe = app.join("Contents/MacOS/devtab-open");
    std::fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
    common::set_mode(&exe, 0o755);
    app
}

/// Linux: one assembled helper, its folder with a desktop entry that has the identifier of the real one but no
/// types and no scheme (were a desktop to notice the stand-in, it would list it nowhere), and a stand-in executable.
#[cfg(target_os = "linux")]
fn assembled_one(dir: &Path, name: &str, id: &str, entry: &str) -> PathBuf {
    let item_dir = dir.join(item::ASSEMBLED_IN).join(name);
    std::fs::create_dir_all(&item_dir).unwrap();
    let id_line = entry
        .lines()
        .find(|l| l.starts_with("X-DevTab-Id="))
        .unwrap();
    assert!(id_line.ends_with(id), "{id_line}");
    let entry_file = item_dir.join(item::ENTRY_IN_ITEM);
    std::fs::write(
        &entry_file,
        format!("[Desktop Entry]\nType=Application\nName=stand-in\nExec=devtab-open --file -- %f\nNoDisplay=true\n{id_line}\n"),
    )
    .unwrap();
    // As the build makes it, whatever the test's umask.
    common::set_mode(&entry_file, 0o644);
    let exe = item::helper_in(&item_dir);
    std::fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
    common::set_mode(&exe, 0o755);
    item_dir
}

/// Windows: one assembled helper, its folder with a description that has the identifier of the real one but no
/// types and no scheme (were the stand-in registered, it would claim nothing), and a stand-in executable.
#[cfg(target_os = "windows")]
fn assembled_one(dir: &Path, name: &str, id: &str, description: &str) -> PathBuf {
    let item_dir = dir.join(item::ASSEMBLED_IN).join(name);
    std::fs::create_dir_all(&item_dir).unwrap();
    let id_line = description.lines().find(|l| l.starts_with("id=")).unwrap();
    assert!(id_line.ends_with(id), "{id_line}");
    std::fs::write(item_dir.join(item::DESCRIPTION), format!("{id_line}\n")).unwrap();
    std::fs::write(item::helper_in(&item_dir), "MZ stand-in\n").unwrap();
    item_dir
}

fn scripted(h: &Harness, with_source: bool) -> Arc<Recorder> {
    let source = h.dir.path().join("build");
    if with_source {
        assembled(&source);
    }
    let registrar = Arc::new(Recorder::default());
    h.sup.set_integration_system(Arc::new(Scripted {
        roots: IntegrationRoots {
            home: h.home(),
            source: Some(source),
        },
        registrar: registrar.clone(),
    }));
    registrar
}

/// What `on` places for the assembled helper `source` at `placed`: the same files; on Linux the desktop entry's
/// `Exec=` names the placed helper by its absolute path.
fn placed_tree(source: &Path, placed: &Path) -> BTreeMap<String, (u32, Vec<u8>)> {
    #[allow(unused_mut)] // changed on Linux only
    let mut expected = tree(source);
    #[cfg(target_os = "linux")]
    if let Some((_, text)) = expected.get_mut(item::ENTRY_IN_ITEM) {
        let fixed = String::from_utf8(text.clone()).unwrap().replace(
            "Exec=devtab-open ",
            &format!("Exec={} ", item::helper_in(placed).display()),
        );
        *text = fixed.into_bytes();
    }
    let _ = placed;
    expected
}

/// Every file and folder under `root` (relative path → mode and contents), leaving out the companion's state.
fn tree(root: &Path) -> BTreeMap<String, (u32, Vec<u8>)> {
    let mut out = BTreeMap::new();
    let state = root.join(devtab_companion_api::platform::STATE_IN_HOME);
    fn walk(root: &Path, dir: &Path, state: &Path, out: &mut BTreeMap<String, (u32, Vec<u8>)>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p == state {
                continue;
            }
            let meta = std::fs::symlink_metadata(&p).unwrap();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            let mode = devtabd::sys::mode_of(&meta);
            if meta.is_dir() {
                out.insert(format!("{rel}/"), (mode, Vec::new()));
                walk(root, &p, state, out);
            } else {
                out.insert(rel, (mode, std::fs::read(&p).unwrap_or_default()));
            }
        }
    }
    walk(root, root, &state, &mut out);
    out
}

fn integrate(h: &Harness, request: AdminRequest) -> Result<Value, (String, String)> {
    match h.admin_no_tty(request, None) {
        AdminResponse::Ok { result } => Ok(result),
        AdminResponse::Error { code, message } => Err((code, message)),
        other @ AdminResponse::Confirm { .. } => panic!("{other:?}"),
    }
}

fn on(h: &Harness, types: Option<&str>) -> Result<Value, (String, String)> {
    integrate(
        h,
        AdminRequest::IntegrateOn {
            entry: IntegrationEntry::OpenWith,
            types: types.map(|t| vec![t.to_owned()]),
            no_extension: None,
            outside: None,
        },
    )
}

fn off(h: &Harness) -> Result<Value, (String, String)> {
    integrate(
        h,
        AdminRequest::IntegrateOff {
            entry: IntegrationEntry::OpenWith,
        },
    )
}

#[test]
fn status_is_off_by_default_and_names_where_the_helper_would_go() {
    let h = harness("int-status", |_| {});
    let registrar = scripted(&h, true);
    let shown = integrate(&h, AdminRequest::IntegrateStatus).unwrap();
    let o = &shown["openWith"];
    assert_eq!(o["on"], json!(false));
    assert_eq!(o["present"], json!(false));
    assert_eq!(o["known"], Value::Null);
    assert_eq!(o["place"], json!(shown_at(item::OPEN_WITH_ITEM)));
    assert_eq!(o["defaultTypes"], json!(true));
    assert_eq!(o["noExtension"], json!(true));
    assert!(o["types"].as_array().unwrap().contains(&json!("md")));
    // Part by part: the path has the system's separator.
    assert!(
        Path::new(o["source"].as_str().unwrap()).ends_with(
            Path::new("build")
                .join(item::ASSEMBLED_IN)
                .join(item::OPEN_WITH_ITEM)
        )
    );
    assert_eq!(shown["whenClosed"], json!("start"));
    assert!(
        registrar.calls.lock().unwrap().is_empty(),
        "status registers nothing"
    );
}

#[test]
fn on_copies_the_helper_and_registers_it_and_off_undoes_exactly_that() {
    let h = harness("int-onoff", |_| {});
    let registrar = scripted(&h, true);
    let before = tree(&h.home());
    let created_by_on = created_on_the_way(&h.home());
    let shown = on(&h, None).unwrap();
    let placed = h.home().join(placed_rel(item::OPEN_WITH_ITEM));
    // What was copied: the assembled bundle, file for file, the executable still executable.
    let source = h
        .dir
        .path()
        .join("build")
        .join(item::ASSEMBLED_IN)
        .join(item::OPEN_WITH_ITEM);
    assert_eq!(tree(&placed), placed_tree(&source, &placed));
    #[cfg(unix)]
    assert_eq!(common::mode_bits(item::helper_in(&placed)), 0o755);
    assert_eq!(item::item_id(&placed).as_deref(), Some(item::OPEN_WITH_ID));
    // Which registration call: one, for the placed bundle.
    assert_eq!(
        *registrar.calls.lock().unwrap(),
        vec![format!("register {}", placed.display())]
    );
    assert_eq!(shown["openWith"]["on"], json!(true));
    assert_eq!(shown["openWith"]["present"], json!(true));
    assert_eq!(shown["openWith"]["known"], json!(true));
    let done: Vec<String> = serde_json::from_value(shown["done"].clone()).unwrap();
    assert_eq!(
        done,
        vec![
            format!("Copied the helper {}.", shown_at(item::OPEN_WITH_ITEM)),
            format!(
                "Registered it with the system: {} lists DevTab.Dev for text and source files; the system's \
                 default applications do not change.",
                devtab_companion_api::platform::OPEN_WITH_MENU
            )
        ]
    );
    let config = std::fs::read_to_string(h.sup.layout.config()).unwrap();
    assert!(
        config.contains("[integration.open_with]") && config.contains("on = true"),
        "{config}"
    );
    let record: Value =
        serde_json::from_str(&std::fs::read_to_string(h.sup.layout.integration()).unwrap())
            .unwrap();
    assert_eq!(record["open_with"]["created"], json!(created_by_on));
    assert_eq!(
        devtabd::sys::privacy_mode(
            &h.sup.layout.integration(),
            &std::fs::metadata(h.sup.layout.integration()).unwrap()
        ),
        0o600
    );
    // The placed helper is one `open.sock` accepts.
    assert!(h.sup.open_helpers().contains(&item::helper_in(&placed)));
    // On again: copied anew, registered again.
    let again = on(&h, None).unwrap();
    assert!(
        again["done"][0]
            .as_str()
            .unwrap()
            .starts_with("Replaced the helper")
    );
    assert_eq!(registrar.calls.lock().unwrap().len(), 2);
    // Off: unregistered, removed, and the home folder as it was.
    let shown = off(&h).unwrap();
    assert_eq!(
        registrar.calls.lock().unwrap().last().unwrap(),
        &format!("unregister {}", placed.display())
    );
    assert_eq!(tree(&h.home()), before);
    assert_eq!(shown["openWith"]["on"], json!(false));
    assert_eq!(shown["openWith"]["present"], json!(false));
    assert!(shown["changed"].as_bool().unwrap());
    let done: Vec<String> = serde_json::from_value(shown["done"].clone()).unwrap();
    // Unregistered, removed, and each folder `on` created on the way removed again.
    assert_eq!(done.len(), 2 + created_by_on.len(), "{done:?}");
    assert!(done[0].starts_with(&format!(
        "Unregistered the helper {}",
        shown_at(item::OPEN_WITH_ITEM)
    )));
    assert!(done[1].starts_with(&format!("Removed {}", shown_at(item::OPEN_WITH_ITEM))));
    let record: Value =
        serde_json::from_str(&std::fs::read_to_string(h.sup.layout.integration()).unwrap())
            .unwrap();
    assert_eq!(record.get("open_with"), None);
    // Off again: nothing to undo, nothing called.
    let calls = registrar.calls.lock().unwrap().len();
    let shown = off(&h).unwrap();
    assert_eq!(registrar.calls.lock().unwrap().len(), calls);
    assert!(!shown["changed"].as_bool().unwrap());
    assert_eq!(
        shown["done"],
        json!(["Open With was off: nothing of the companion was in the system."])
    );
    let journal = h.journal().join("\n");
    assert!(
        journal.contains("\"method\":\"integrate-on\"")
            && journal.contains("\"method\":\"integrate-off\""),
        "{journal}"
    );
    assert!(!journal.contains(item::PLACE_IN_HOME), "{journal}");
}

#[test]
fn init_copies_again_only_a_helper_that_is_on_placed_and_another_build_s() {
    let h = harness("int-refresh", |_| {});
    let registrar = scripted(&h, true);
    let build = h.dir.path().join("build").join(item::ASSEMBLED_IN);
    let refresh = |h: &Harness| -> Vec<String> {
        let shown = integrate(h, AdminRequest::IntegrateRefresh).unwrap();
        assert_eq!(
            shown["changed"],
            json!(!shown["done"].as_array().unwrap().is_empty())
        );
        serde_json::from_value(shown["done"].clone()).unwrap()
    };
    let copied = |name: &str| {
        format!(
            "Copied the helper {} again and registered it: it was another build's.",
            shown_at(name)
        )
    };
    // Nothing on: nothing placed, nothing registered.
    assert!(refresh(&h).is_empty());
    assert!(registrar.calls.lock().unwrap().is_empty());
    assert!(!h.home().join(placed_rel(item::OPEN_WITH_ITEM)).exists());
    // On, and the build's: left as it is.
    on(&h, None).unwrap();
    let placed = h.home().join(placed_rel(item::OPEN_WITH_ITEM));
    assert!(refresh(&h).is_empty());
    assert_eq!(registrar.calls.lock().unwrap().len(), 1);
    // What the registration wrote into the placed helper (Windows: its note of the keys it created) is not the
    // build's: still the build's.
    std::fs::write(placed.join("devtab-registry.txt"), "keys\n").unwrap();
    assert!(refresh(&h).is_empty());
    // Another build next to devtabd: copied again where the system's helpers are compared, with the note.
    std::fs::write(
        item::helper_in(&build.join(item::OPEN_WITH_ITEM)),
        "build 2\n",
    )
    .unwrap();
    let link = h.home().join(placed_rel(item::LINK_ITEM));
    if item::COPIED_AGAIN_BY_INIT {
        assert_eq!(refresh(&h), vec![copied(item::OPEN_WITH_ITEM)]);
        assert_eq!(
            registrar.calls.lock().unwrap().last().unwrap(),
            &format!("register {}", placed.display())
        );
        assert_eq!(
            std::fs::read(item::helper_in(&placed)).unwrap(),
            b"build 2\n"
        );
        // The registrar's note goes into the new copy where the system has one (Windows); elsewhere the copy is the
        // build's alone.
        assert_eq!(
            std::fs::read_to_string(placed.join("devtab-registry.txt")).ok(),
            item::REGISTRAR_NOTES
                .contains(&"devtab-registry.txt")
                .then(|| "keys\n".to_owned())
        );
        // Linux: the new copy's desktop entry names the helper's place, as `on` writes it.
        #[cfg(target_os = "linux")]
        assert!(
            std::fs::read_to_string(placed.join(item::ENTRY_IN_ITEM))
                .unwrap()
                .contains(&format!("Exec={} ", item::helper_in(&placed).display()))
        );
        // Once: now it is the build's.
        assert!(refresh(&h).is_empty());
        assert_eq!(registrar.calls.lock().unwrap().len(), 2);
    } else {
        assert!(refresh(&h).is_empty());
        assert_eq!(registrar.calls.lock().unwrap().len(), 1);
        assert_ne!(
            std::fs::read(item::helper_in(&placed)).unwrap(),
            b"build 2\n"
        );
    }
    // Links are off: their helper is never placed, whichever build it is.
    std::fs::write(item::helper_in(&build.join(item::LINK_ITEM)), "build 2\n").unwrap();
    assert!(refresh(&h).is_empty());
    assert!(!link.exists());
    // On, then stopped by cancels: copied again, and still stopped.
    on_entry(&h, IntegrationEntry::Url, None).unwrap();
    h.sup.stop_links();
    std::fs::write(item::helper_in(&build.join(item::LINK_ITEM)), "build 3\n").unwrap();
    let calls = registrar.calls.lock().unwrap().len();
    if item::COPIED_AGAIN_BY_INIT {
        assert_eq!(refresh(&h), vec![copied(item::LINK_ITEM)]);
        assert_eq!(registrar.calls.lock().unwrap().len(), calls + 1);
    } else {
        assert!(refresh(&h).is_empty());
    }
    assert!(h.sup.links_stopped());
    // On, but gone from its place, or something else there: not placed again (`devtab integrate on` does that).
    std::fs::write(item::helper_in(&build.join(item::LINK_ITEM)), "build 4\n").unwrap();
    std::fs::remove_dir_all(&link).unwrap();
    assert!(refresh(&h).is_empty());
    assert!(!link.exists());
    std::fs::create_dir_all(&link).unwrap();
    std::fs::write(link.join("theirs.txt"), "theirs\n").unwrap();
    assert!(refresh(&h).is_empty());
    assert_eq!(tree(&link).len(), 1);
    std::fs::remove_dir_all(&link).unwrap();
    // Off: not placed again.
    off(&h).unwrap();
    std::fs::write(
        item::helper_in(&build.join(item::OPEN_WITH_ITEM)),
        "build 3\n",
    )
    .unwrap();
    let calls = registrar.calls.lock().unwrap().len();
    assert!(refresh(&h).is_empty());
    assert!(!placed.exists());
    assert_eq!(registrar.calls.lock().unwrap().len(), calls);
    let journal = h.journal().join("\n");
    assert!(
        journal.contains("\"method\":\"integrate-refresh\""),
        "{journal}"
    );
    assert!(!journal.contains(item::PLACE_IN_HOME), "{journal}");
}

#[test]
fn off_keeps_what_was_there_before_on() {
    let h = harness("int-keep", |_| {});
    let registrar = scripted(&h, true);
    // Something of someone else's next to where the helpers go, so that the folder above the place is there.
    let place = h.home().join(item::PLACE_IN_HOME);
    let other = place.parent().unwrap().join("Other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("theirs.txt"), "theirs\n").unwrap();
    let before = tree(&h.home());
    on(&h, None).unwrap();
    let record: Value =
        serde_json::from_str(&std::fs::read_to_string(h.sup.layout.integration()).unwrap())
            .unwrap();
    assert_eq!(
        record["open_with"]["created"],
        json!([place.to_string_lossy()])
    );
    // Something else put into its folder meanwhile stays, and so does the folder.
    let theirs = place.join("notes.txt");
    std::fs::write(&theirs, "mine\n").unwrap();
    off(&h).unwrap();
    assert!(theirs.exists());
    std::fs::remove_file(&theirs).unwrap();
    std::fs::remove_dir(&place).unwrap();
    assert_eq!(tree(&h.home()), before);
    assert_eq!(registrar.calls.lock().unwrap().len(), 2);
}

#[test]
fn on_refuses_without_an_assembled_helper_or_with_something_else_in_its_place() {
    let h = harness("int-refuse", |_| {});
    let registrar = scripted(&h, false);
    let before = tree(&h.home());
    let (code, message) = on(&h, None).unwrap_err();
    assert_eq!(code, "not-found");
    assert!(
        message.contains(&format!(
            "{}/{} is not next to devtabd",
            item::ASSEMBLED_IN,
            item::OPEN_WITH_ITEM
        )),
        "{message}"
    );
    assert_eq!(tree(&h.home()), before);
    let registrar2 = scripted(&h, true);
    let theirs = h.home().join(placed_rel(item::OPEN_WITH_ITEM));
    std::fs::create_dir_all(&theirs).unwrap();
    let (code, message) = on(&h, None).unwrap_err();
    assert_eq!(code, "refused");
    assert!(
        message.contains("is not the companion's helper"),
        "{message}"
    );
    // Off leaves what is not the companion's.
    off(&h).unwrap();
    assert!(theirs.exists());
    assert!(registrar.calls.lock().unwrap().is_empty());
    assert!(registrar2.calls.lock().unwrap().is_empty());
}

#[test]
fn a_registration_the_system_refuses_leaves_nothing_behind() {
    let h = harness("int-fail", |_| {});
    let registrar = scripted(&h, true);
    registrar
        .fail
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let before = tree(&h.home());
    let (code, message) = on(&h, None).unwrap_err();
    assert_eq!(code, "failed");
    assert!(
        message.contains("the system did not register the helper"),
        "{message}"
    );
    assert_eq!(tree(&h.home()), before);
    let shown = integrate(&h, AdminRequest::IntegrateStatus).unwrap();
    assert_eq!(shown["openWith"]["on"], json!(false));
}

fn on_entry(
    h: &Harness,
    entry: IntegrationEntry,
    outside: Option<LinkOutside>,
) -> Result<Value, (String, String)> {
    integrate(
        h,
        AdminRequest::IntegrateOn {
            entry,
            types: None,
            no_extension: None,
            outside,
        },
    )
}

fn off_entry(h: &Harness, entry: IntegrationEntry) -> Result<Value, (String, String)> {
    integrate(h, AdminRequest::IntegrateOff { entry })
}

#[test]
fn url_copies_the_helper_of_links_registers_it_and_off_undoes_exactly_that() {
    let h = harness("int-url", |_| {});
    let registrar = scripted(&h, true);
    let before = tree(&h.home());
    let status = integrate(&h, AdminRequest::IntegrateStatus).unwrap();
    let u = &status["url"];
    assert_eq!(
        (&u["on"], &u["present"], &u["scheme"], &u["outside"]),
        (
            &json!(false),
            &json!(false),
            &json!("devtab"),
            &json!("refuse")
        )
    );
    assert_eq!(u["place"], json!(shown_at(item::LINK_ITEM)));
    // Part by part: the path has the system's separator.
    assert!(
        Path::new(u["source"].as_str().unwrap()).ends_with(
            Path::new("build")
                .join(item::ASSEMBLED_IN)
                .join(item::LINK_ITEM)
        )
    );
    assert_eq!(u["canConfirm"], json!(false));
    let shown = on_entry(&h, IntegrationEntry::Url, None).unwrap();
    let placed = h.home().join(placed_rel(item::LINK_ITEM));
    let source = h
        .dir
        .path()
        .join("build")
        .join(item::ASSEMBLED_IN)
        .join(item::LINK_ITEM);
    assert_eq!(tree(&placed), placed_tree(&source, &placed));
    assert_eq!(item::item_id(&placed).as_deref(), Some(item::LINK_ID));
    assert!(!h.home().join(placed_rel(item::OPEN_WITH_ITEM)).exists());
    assert_eq!(
        *registrar.calls.lock().unwrap(),
        vec![format!("register {}", placed.display())]
    );
    assert_eq!(shown["url"]["on"], json!(true));
    assert_eq!(shown["url"]["present"], json!(true));
    assert_eq!(shown["openWith"]["on"], json!(false));
    let done: Vec<String> = serde_json::from_value(shown["done"].clone()).unwrap();
    assert_eq!(
        done,
        vec![
            format!("Copied the helper {}.", shown_at(item::LINK_ITEM)),
            "Registered it with the system: links devtab://file/… come to the companion, which opens only what the \
             rules of links allow; the system's default applications do not change."
                .to_owned(),
            "A link opens only files of the added projects; a link to any other file is refused (`--outside \
             confirm` asks you first)."
                .to_owned(),
        ]
    );
    let config = std::fs::read_to_string(h.sup.layout.config()).unwrap();
    assert!(
        config.contains("[integration.url]") && config.contains("on = true"),
        "{config}"
    );
    // The placed helper of links is one `open.sock` accepts.
    assert!(h.sup.open_helpers().contains(&item::helper_in(&placed)));
    let shown = off_entry(&h, IntegrationEntry::Url).unwrap();
    assert_eq!(
        registrar.calls.lock().unwrap().last().unwrap(),
        &format!("unregister {}", placed.display())
    );
    assert_eq!(tree(&h.home()), before);
    assert_eq!(shown["url"]["on"], json!(false));
    assert!(
        shown["done"][0]
            .as_str()
            .unwrap()
            .ends_with("links devtab://file/… no longer come to the companion.")
    );
    let shown = off_entry(&h, IntegrationEntry::Url).unwrap();
    assert_eq!(
        shown["done"],
        json!(["Links were off: nothing of the companion was in the system."])
    );
    assert!(!shown["changed"].as_bool().unwrap());
}

#[test]
fn both_entries_share_their_folder_and_off_in_either_order_leaves_nothing_behind() {
    let h = harness("int-both", |_| {});
    let registrar = scripted(&h, true);
    let before = tree(&h.home());
    on_entry(&h, IntegrationEntry::All, None).unwrap();
    let place = h.home().join(item::PLACE_IN_HOME);
    assert!(place.join(item::OPEN_WITH_ITEM).is_dir() && place.join(item::LINK_ITEM).is_dir());
    assert_eq!(registrar.calls.lock().unwrap().len(), 2);
    // Open With off first: its folders still hold the helper of links, which removes them later.
    off_entry(&h, IntegrationEntry::OpenWith).unwrap();
    assert!(place.join(item::LINK_ITEM).is_dir() && !place.join(item::OPEN_WITH_ITEM).exists());
    off_entry(&h, IntegrationEntry::Url).unwrap();
    assert_eq!(tree(&h.home()), before);
    // And the other way round, one at a time.
    on_entry(&h, IntegrationEntry::OpenWith, None).unwrap();
    on_entry(&h, IntegrationEntry::Url, None).unwrap();
    off_entry(&h, IntegrationEntry::Url).unwrap();
    assert!(place.join(item::OPEN_WITH_ITEM).is_dir());
    off_entry(&h, IntegrationEntry::OpenWith).unwrap();
    assert_eq!(tree(&h.home()), before);
    on_entry(&h, IntegrationEntry::All, None).unwrap();
    off_entry(&h, IntegrationEntry::All).unwrap();
    assert_eq!(tree(&h.home()), before);
    let record: Value =
        serde_json::from_str(&std::fs::read_to_string(h.sup.layout.integration()).unwrap())
            .unwrap();
    assert_eq!(record, json!({"version": 1}));
}

#[test]
fn a_setting_of_one_entry_is_refused_for_the_other_and_all_needs_both_helpers() {
    let h = harness("int-mixed", |_| {});
    let registrar = scripted(&h, true);
    let before = tree(&h.home());
    let (code, message) = integrate(
        &h,
        AdminRequest::IntegrateOn {
            entry: IntegrationEntry::Url,
            types: Some(vec!["md".into()]),
            no_extension: None,
            outside: None,
        },
    )
    .unwrap_err();
    assert_eq!(code, "invalid-params");
    assert!(message.contains("settings of open-with"), "{message}");
    let (code, message) =
        on_entry(&h, IntegrationEntry::OpenWith, Some(LinkOutside::Confirm)).unwrap_err();
    assert_eq!(code, "invalid-params");
    assert!(message.contains("a setting of url"), "{message}");
    // Without the assembled helper of links, `all` places neither.
    std::fs::remove_dir_all(
        h.dir
            .path()
            .join("build")
            .join(item::ASSEMBLED_IN)
            .join(item::LINK_ITEM),
    )
    .unwrap();
    let (code, message) = on_entry(&h, IntegrationEntry::All, None).unwrap_err();
    assert_eq!(code, "not-found");
    assert!(
        message.contains(&format!(
            "{}/{} is not next to devtabd",
            item::ASSEMBLED_IN,
            item::LINK_ITEM
        )),
        "{message}"
    );
    assert_eq!(tree(&h.home()), before);
    assert!(registrar.calls.lock().unwrap().is_empty());
}

#[test]
fn outside_is_set_with_on_and_kept_by_off() {
    let h = harness("int-outside", |_| {});
    scripted(&h, true);
    let shown = on_entry(&h, IntegrationEntry::Url, Some(LinkOutside::Confirm)).unwrap();
    assert_eq!(shown["url"]["outside"], json!("confirm"));
    assert_eq!(
        shown["done"][2],
        json!(
            "A link to a file outside the added projects would ask you first in the companion's window; this \
             version has none, so such a link is refused."
        )
    );
    off_entry(&h, IntegrationEntry::Url).unwrap();
    let config = std::fs::read_to_string(h.sup.layout.config()).unwrap();
    assert!(
        config.contains("outside = \"confirm\"") && config.contains("on = false"),
        "{config}"
    );
    let shown = on_entry(&h, IntegrationEntry::Url, Some(LinkOutside::Refuse)).unwrap();
    assert_eq!(shown["url"]["outside"], json!("refuse"));
}

#[test]
fn doctor_says_whether_links_are_on_stopped_and_claimed_by_another_application() {
    let h = harness("int-doctor-url", |_| {});
    let registrar = scripted(&h, true);
    let line = |h: &Harness, name: &str| -> Value {
        let checks = match h.admin_no_tty(AdminRequest::Doctor, None) {
            AdminResponse::Ok { result } => result,
            other => panic!("{other:?}"),
        };
        checks
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == json!(name))
            .cloned()
            .unwrap_or_else(|| panic!("{name}: {checks}"))
    };
    assert_eq!(line(&h, "links")["level"], json!("ok"));
    assert!(
        line(&h, "links")["detail"]
            .as_str()
            .unwrap()
            .starts_with("off")
    );
    assert!(
        line(&h, "link scheme")["detail"]
            .as_str()
            .unwrap()
            .contains("cannot be told")
    );
    on_entry(&h, IntegrationEntry::Url, None).unwrap();
    let on = line(&h, "links");
    assert_eq!(on["level"], json!("ok"));
    assert!(
        on["detail"]
            .as_str()
            .unwrap()
            .ends_with("a link outside the added projects is refused"),
        "{on}"
    );
    *registrar.handlers.lock().unwrap() =
        Some(vec!["dev.devtab.link".into(), "com.example.other".into()]);
    let other = line(&h, "link scheme");
    assert_eq!(other["level"], json!("warn"));
    assert!(
        other["detail"]
            .as_str()
            .unwrap()
            .contains("(com.example.other)"),
        "{other}"
    );
    let shown = integrate(&h, AdminRequest::IntegrateStatus).unwrap();
    assert_eq!(shown["url"]["otherHandlers"], json!(["com.example.other"]));
    *registrar.handlers.lock().unwrap() = Some(vec!["dev.devtab.link".into()]);
    assert_eq!(line(&h, "link scheme")["level"], json!("ok"));
    h.sup.stop_links();
    let stopped = line(&h, "links");
    assert_eq!(stopped["level"], json!("warn"));
    assert!(
        stopped["detail"].as_str().unwrap().starts_with("stopped"),
        "{stopped}"
    );
    // `on url` turns them on again.
    on_entry(&h, IntegrationEntry::Url, None).unwrap();
    assert!(!h.sup.links_stopped());
    assert_eq!(line(&h, "links")["level"], json!("ok"));
    // Confirm without a window to ask in is a warning.
    on_entry(&h, IntegrationEntry::Url, Some(LinkOutside::Confirm)).unwrap();
    assert_eq!(line(&h, "links")["level"], json!("warn"));
}

#[test]
fn the_companion_s_own_registration_is_never_another_application_where_handlers_are_command_lines()
{
    let h = harness("int-own-handler", |_| {});
    let registrar = scripted(&h, true);
    registrar
        .by_command
        .store(true, std::sync::atomic::Ordering::SeqCst);
    on_entry(&h, IntegrationEntry::Url, None).unwrap();
    // The item `on url` placed, as the registrar was told.
    let placed = registrar
        .calls
        .lock()
        .unwrap()
        .iter()
        .find_map(|c| c.strip_prefix("register ").map(PathBuf::from))
        .unwrap();
    assert_eq!(item::item_id(&placed).as_deref(), Some(item::LINK_ID));
    let other = "\"C:\\Program Files\\Other\\other.exe\" \"%1\"".to_owned();
    // The identifier is no command line: where handlers are command lines, it is another application's name.
    *registrar.handlers.lock().unwrap() = Some(vec![
        own_command(&placed),
        other.clone(),
        item::LINK_ID.to_owned(),
    ]);
    let shown = integrate(&h, AdminRequest::IntegrateStatus).unwrap();
    assert_eq!(shown["url"]["otherHandlers"], json!([other, item::LINK_ID]));
    *registrar.handlers.lock().unwrap() = Some(vec![own_command(&placed)]);
    let shown = integrate(&h, AdminRequest::IntegrateStatus).unwrap();
    assert_eq!(shown["url"]["otherHandlers"], json!([]));
    let checks = match h.admin_no_tty(AdminRequest::Doctor, None) {
        AdminResponse::Ok { result } => result,
        other => panic!("{other:?}"),
    };
    let scheme = checks
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == json!("link scheme"))
        .cloned()
        .unwrap();
    assert_eq!(scheme["level"], json!("ok"), "{scheme}");
}

#[test]
fn the_types_are_set_with_on_kept_by_off_and_used_by_the_socket() {
    let h = harness("int-types", |_| {});
    scripted(&h, true);
    let shown = on(&h, Some("md,.TXT")).unwrap();
    assert_eq!(shown["openWith"]["types"], json!(["md", "txt"]));
    assert_eq!(shown["openWith"]["defaultTypes"], json!(false));
    assert_eq!(
        shown["done"][2],
        json!("It accepts these file types: md, txt.")
    );
    let py = note(&h, "notes/a.py", "print(1)\n");
    assert_eq!(refusal(&ask(&h, py.to_str().unwrap())).0, "not-accepted");
    off(&h).unwrap();
    let config = std::fs::read_to_string(h.sup.layout.config()).unwrap();
    assert!(
        config.contains("types = [") && config.contains("on = false"),
        "{config}"
    );
    let (code, message) = on(&h, Some("a/b")).unwrap_err();
    assert_eq!(code, "invalid-params");
    assert!(message.contains("is not a file type"), "{message}");
    let shown = on(&h, Some("default")).unwrap();
    assert_eq!(shown["openWith"]["defaultTypes"], json!(true));
    opened(&ask(&h, py.to_str().unwrap()));
}

#[test]
fn doctor_says_what_is_on_and_what_is_missing() {
    let h = harness("int-doctor", |_| {});
    let registrar = scripted(&h, true);
    let line = |h: &Harness| -> Value {
        let checks = match h.admin_no_tty(AdminRequest::Doctor, None) {
            AdminResponse::Ok { result } => result,
            other => panic!("{other:?}"),
        };
        checks
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == json!("open with"))
            .cloned()
            .unwrap()
    };
    let checks = match h.admin_no_tty(AdminRequest::Doctor, None) {
        AdminResponse::Ok { result } => result,
        other => panic!("{other:?}"),
    };
    for name in ["open-with socket", "open-with helper check"] {
        assert!(
            checks
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["name"] == json!(name)),
            "{name}: {checks}"
        );
    }
    assert_eq!(line(&h)["level"], json!("ok"));
    assert!(line(&h)["detail"].as_str().unwrap().starts_with("off"));
    on(&h, None).unwrap();
    assert_eq!(line(&h)["level"], json!("ok"));
    assert!(
        line(&h)["detail"]
            .as_str()
            .unwrap()
            .contains("known to the system")
    );
    *registrar.known.lock().unwrap() = Some(false);
    assert_eq!(line(&h)["level"], json!("warn"));
    std::fs::remove_dir_all(h.home().join(placed_rel(item::OPEN_WITH_ITEM))).unwrap();
    let gone = line(&h);
    assert_eq!(gone["level"], json!("warn"));
    assert!(
        gone["detail"].as_str().unwrap().contains("puts it back"),
        "{gone}"
    );
}
