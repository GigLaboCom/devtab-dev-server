//! Firefox for an opening no connected page took: the address its page names in `hello` and the shapes refused, the
//! command line exactly, which of two browsers is started, a page told instead of a second start when Firefox opened
//! another profile, what one of two Firefox profiles holds, the setting and its refusals, `devtab browser detect`,
//! `devtab doctor` and `devtab status`, and that the files an earlier companion reads name no browser it does not know.
//! Fake data folders under the harness's temporary home and a scripted launcher: nothing is ever started.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::needless_pass_by_value,
    clippy::too_many_lines
)] // test code

mod common;

use common::{Harness, Page};
use devtab_companion_api::admin::{AdminRequest, AdminResponse, BrowserKind, ExtensionChannel};
use devtab_companion_api::firefox::EXTENSION_ID;
use devtab_companion_api::platform::FIREFOX_DATA_IN_HOME;
use devtabd::browser::ProfileSearch;
use devtabd::firefox::Setting;
use devtabd::profiles::Thing;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const CHROME_ID: &str = "abcdefghijklmnopabcdefghijklmnop";
const CHROME: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
const ONE: &str = "moz-extension://0f8e7d6c-5b4a-4938-8271-605f4e3d2c1b/";
const TWO: &str = "moz-extension://1a2b3c4d-0000-4000-8000-0123456789ab/";
const INSTALL: &str = "3f2a9c1e-77b4-4c1d-9e0f-5a6b7c8d9e0f";
const OTHER: &str = "0b9f3a52-6a1d-4c1e-9b7a-3f1f0f6a2c11";

/// A harness whose Chromium extension is `CHROME_ID` and whose limits of openings do not get in the way.
fn harness(label: &str) -> Harness {
    let h = Harness::with_config(label, |c| {
        c.limits.opens_per_ten_seconds = 1000;
        c.limits.max_pending_opens = 1000;
    });
    std::fs::write(
        h.sup.layout.host_config(),
        format!("allowed_origins = [\"{CHROME}\"]\nmanifests = []\n"),
    )
    .unwrap();
    h
}

fn executable(h: &Harness, kind: BrowserKind) -> PathBuf {
    let path = h
        .dir
        .path()
        .join("Applications")
        .join(devtabd::sys::browsers::executable_in_apps(kind));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
    common::set_mode(&path, 0o755);
    path
}

/// Firefox as an installation leaves it: its folder of profiles and its executable.
fn firefox(h: &Harness) -> PathBuf {
    std::fs::create_dir_all(h.home().join(FIREFOX_DATA_IN_HOME[0])).unwrap();
    executable(h, BrowserKind::Firefox)
}

/// Chrome with the extension in its one profile.
fn chrome(h: &Harness) -> PathBuf {
    let profile = h
        .home()
        .join(devtabd::sys::browsers::data_in_home(BrowserKind::Chrome))
        .join("Default");
    std::fs::create_dir_all(profile.join("Local Extension Settings").join(CHROME_ID)).unwrap();
    std::fs::write(profile.join("Preferences"), "{}").unwrap();
    executable(h, BrowserKind::Chrome)
}

fn hello(install: &str, address: Option<&str>) -> Value {
    let mut hello = json!({"type": "hello", "extension": "test", "api": [1], "install": install});
    if let Some(address) = address {
        hello["address"] = json!(address);
    }
    hello
}

/// A page of Firefox at `address` connects and goes again.
fn seen(h: &Harness, id: u64, install: &str, address: &str) {
    drop(h.page_with(id, Some(EXTENSION_ID), hello(install, Some(address))));
}

fn ok(answer: AdminResponse) -> Value {
    match answer {
        AdminResponse::Ok { result } => result,
        other => panic!("{other:?}"),
    }
}

fn note(h: &Harness, name: &str) -> PathBuf {
    let path = h.home().join(name);
    std::fs::write(&path, "a note\n").unwrap();
    path
}

fn open(h: &Harness, path: &Path) -> Value {
    ok(h.open(path, false))
}

fn set(
    h: &Harness,
    kind: Option<BrowserKind>,
    path: Option<&Path>,
    profile: Option<&str>,
) -> AdminResponse {
    h.admin_no_tty(
        AdminRequest::BrowserSet {
            kind,
            path: path.map(|p| p.to_string_lossy().into_owned()),
            profile: profile.map(str::to_owned),
            extension: None,
            reset: kind.is_none(),
        },
        None,
    )
}

fn detect(h: &Harness) -> Value {
    ok(h.admin_no_tty(AdminRequest::BrowserDetect, None))
}

/// The browser an opening would start now.
fn chosen(h: &Harness) -> Option<BrowserKind> {
    let found = h.sup.choose_browser().ok()?;
    found.choice.ok().map(|c| c.kind)
}

/// On every launch for an opening, a page of Firefox (`hello`) that is there by then claims it, by the token of the
/// address it was started on.
fn claims_on_launch(h: &Harness, hello: Value) {
    let page: Mutex<Page> = Mutex::new(h.page_with(9, Some(EXTENSION_ID), hello));
    h.browser.on_launch(move |_, args| {
        if let Some((_, token)) = args[0].split_once("#/projects/open/") {
            page.lock()
                .unwrap()
                .result("openFile.claim", json!({"token": token}));
        }
    });
}

#[test]
fn firefox_is_started_with_exactly_one_argument_the_address_its_page_named() {
    let h = harness("firefox-one");
    let exe = firefox(&h);
    // Nothing is known before a page has connected: the person is told what to do, and nothing is started.
    let answer = open(&h, &note(&h, "a.md"));
    assert_eq!(answer["browser"]["outcome"], json!("not-started"));
    let message = answer["browser"]["message"].as_str().unwrap();
    assert!(
        message.contains("connected from Firefox") && message.ends_with("yourself once."),
        "{message}"
    );
    assert!(h.browser.launches().is_empty());

    claims_on_launch(&h, hello(INSTALL, Some(ONE)));
    let answer = open(&h, &note(&h, "b.md"));
    assert_eq!(
        answer["browser"],
        json!({"outcome": "claimed", "attempts": 1, "browser": "firefox", "profile": null, "message": null})
    );
    let launches = h.browser.launches();
    assert_eq!(launches.len(), 1);
    let (path, args, _) = &launches[0];
    assert_eq!(path, &exe);
    let [argument] = args.as_slice() else {
        panic!("{args:?}");
    };
    let token = argument
        .strip_prefix(&format!("{ONE}src/app/index.html#/projects/open/"))
        .unwrap();
    assert!(devtabd::open_files::valid_token(token), "{token}");
    let journal = h.journal().join("\n");
    assert!(
        journal.contains("\"browser\":\"firefox\"") && !journal.contains("moz-extension"),
        "{journal}"
    );

    // The page itself, and a scratch, on the same address.
    assert_eq!(
        ok(h.admin_no_tty(AdminRequest::BrowserOpen, None))["browser"],
        json!("firefox")
    );
    assert_eq!(
        h.browser.launches()[1].1,
        [format!("{ONE}src/app/index.html")]
    );
    h.sup.open_page(Some("s_abcdefgh23")).unwrap();
    assert_eq!(
        h.browser.launches()[2].1,
        [format!(
            "{ONE}src/app/index.html#/projects/scratches/s_abcdefgh23"
        )]
    );
}

#[test]
fn an_address_counts_only_from_the_extension_in_firefox_and_only_in_its_shape() {
    let h = harness("firefox-address");
    firefox(&h);
    let kept = |h: &Harness| h.sup.firefox.pages().len();
    for (id, bad) in (20..).zip([
        "--profile=/tmp/x",
        "https://example.com/",
        "moz-extension://0f8e7d6c-5b4a-4938-8271-605f4e3d2c1b/src/app/index.html",
        "moz-extension://0F8E7D6C-5B4A-4938-8271-605F4E3D2C1B/",
        "",
    ]) {
        // The connection goes on: the page is greeted all the same.
        let page = h.page_with(id, Some(EXTENSION_ID), hello(INSTALL, Some(bad)));
        assert_eq!(
            page.result("openFile.pending", json!({}))["tokens"],
            json!([])
        );
        assert_eq!(kept(&h), 0, "{bad}");
    }
    // From a Chromium page, from another add-on, from a relay that named nobody.
    for (id, origin) in (40..).zip([Some(CHROME), Some("other@example.com"), None]) {
        drop(h.page_with(id, origin, hello(INSTALL, Some(ONE))));
        assert_eq!(kept(&h), 0, "{origin:?}");
    }
    assert!(!h.sup.layout.firefox().exists());
    seen(&h, 50, INSTALL, ONE);
    assert_eq!(kept(&h), 1);
    assert_eq!(chosen(&h), Some(BrowserKind::Firefox));
}

#[test]
fn a_connected_page_of_firefox_takes_the_opening_before_any_start() {
    let h = harness("firefox-connected");
    firefox(&h);
    let page = h.page_with(3, Some(EXTENSION_ID), hello(INSTALL, Some(ONE)));
    page.focused(true, 1);
    let file = note(&h, "a.md");
    let answer = open(&h, &file);
    assert_eq!(answer["delivered"], json!(true));
    let token = page.open_requested().expect("told with open.requested");
    assert_eq!(
        page.result("openFile.claim", json!({"token": token}))["kind"],
        json!("file")
    );
    assert!(h.browser.launches().is_empty());
    let status = ok(h.admin_no_tty(AdminRequest::Status, None));
    assert_eq!(status["firefoxConnections"], json!(1));
}

#[test]
fn the_extension_of_another_firefox_profile_that_connected_meanwhile_is_told_instead() {
    let h = harness("firefox-meanwhile");
    firefox(&h);
    seen(&h, 3, INSTALL, ONE);
    let slot = Arc::new(Mutex::new(None::<Page>));
    let made = Mutex::new(Some(h.page_with(
        9,
        Some(EXTENSION_ID),
        hello(OTHER, Some(TWO)),
    )));
    let out = slot.clone();
    h.browser.on_launch(move |_, args| {
        // Firefox opened another profile, where the address of the first is no page: only its own worker is there.
        assert!(args[0].starts_with(TWO), "{args:?}");
        let page = made.lock().unwrap().take().unwrap();
        page.focused(false, 1);
        *out.lock().unwrap() = Some(page);
    });
    open(&h, &note(&h, "a.md"));
    assert_eq!(h.browser.launches().len(), 1, "no second start");
    let page = slot.lock().unwrap().take().unwrap();
    let token = page.open_requested().expect("told with open.requested");
    assert_eq!(
        page.result("openFile.claim", json!({"token": token}))["kind"],
        json!("file")
    );
}

#[test]
fn of_two_browsers_the_one_whose_page_connected_last_is_started_unless_one_is_set() {
    let h = harness("firefox-and-chrome");
    chrome(&h);
    firefox(&h);
    // Firefox installed, no page of it seen: Chrome as ever, and nothing is written.
    assert_eq!(chosen(&h), Some(BrowserKind::Chrome));
    drop(h.page_with(3, Some(CHROME), hello(INSTALL, None)));
    assert_eq!(chosen(&h), Some(BrowserKind::Chrome));
    assert!(!h.sup.layout.firefox().exists());
    seen(&h, 4, OTHER, ONE);
    assert_eq!(chosen(&h), Some(BrowserKind::Firefox));
    assert_eq!(
        detect(&h)["chosen"],
        json!({"kind": "firefox", "folder": null, "how": "last-connected"})
    );
    drop(h.page_with(5, Some(CHROME), hello(INSTALL, None)));
    assert_eq!(chosen(&h), Some(BrowserKind::Chrome));
    // Set, it is started whoever was last; the other way round too.
    ok(set(&h, Some(BrowserKind::Firefox), None, None));
    assert_eq!(chosen(&h), Some(BrowserKind::Firefox));
    seen(&h, 6, OTHER, ONE);
    ok(set(&h, Some(BrowserKind::Chrome), None, None));
    assert_eq!(chosen(&h), Some(BrowserKind::Chrome));
    assert_eq!(h.sup.firefox.setting(), None);
    ok(set(&h, None, None, None));
    assert_eq!(chosen(&h), Some(BrowserKind::Firefox));
    // Without its executable Firefox is no choice any more.
    std::fs::remove_file(executable(&h, BrowserKind::Firefox)).unwrap();
    assert_eq!(chosen(&h), Some(BrowserKind::Chrome));
}

#[test]
fn what_only_one_browser_profile_holds_opens_there() {
    let h = harness("firefox-holders");
    chrome(&h);
    firefox(&h);
    let asking = |install: &str, address: Option<&str>| {
        let mut hello = hello(install, address);
        hello["profile"] = json!({});
        hello
    };
    let write = |page: &Page, name: &str| {
        page.result(
            "scratch.write",
            json!({"name": name, "language": "plaintext", "text": name}),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    // Chrome's profile holds the project; each of Firefox's two a scratch of its own.
    drop(h.page_with(3, Some(CHROME), asking("chrome-install-number-00", None)));
    let first = h.page_with(4, Some(EXTENSION_ID), asking(INSTALL, Some(ONE)));
    first.result("profile.choose", json!({}));
    let one = write(&first, "one");
    let second = h.page_with(5, Some(EXTENSION_ID), asking(OTHER, Some(TWO)));
    second.result("profile.choose", json!({}));
    let two = write(&second, "two");
    // Neither sees the other's, nor the project.
    for (page, own) in [(&first, &one), (&second, &two)] {
        let list = page.result("scratch.list", json!({}));
        let ids: Vec<&str> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, [own.as_str()]);
        assert_eq!(page.result("projects.list", json!({})), json!([]));
    }
    drop((first, second));
    let held = |thing, id: &str| {
        let found = h.sup.choose_browser_for(Some((thing, id))).unwrap();
        let choice = found.choice.unwrap();
        (choice.kind, choice.address)
    };
    assert_eq!(
        held(Thing::Scratch, &one),
        (BrowserKind::Firefox, Some(ONE.to_owned()))
    );
    assert_eq!(
        held(Thing::Scratch, &two),
        (BrowserKind::Firefox, Some(TWO.to_owned()))
    );
    // Firefox was the last to connect, and does not hold the project.
    assert_eq!(chosen(&h), Some(BrowserKind::Firefox));
    assert_eq!(
        held(Thing::Project, common::PROJECT),
        (BrowserKind::Chrome, None)
    );
    // Chrome was the last, and does not hold the scratch.
    drop(h.page_with(6, Some(CHROME), asking("chrome-install-number-00", None)));
    assert_eq!(chosen(&h), Some(BrowserKind::Chrome));
    assert_eq!(
        held(Thing::Scratch, &one),
        (BrowserKind::Firefox, Some(ONE.to_owned()))
    );
}

/// Other browsers are on the machine and none of them holds the extension: the answer names Firefox too, until a page of
/// it has connected; without a Firefox it does not. The same however the system lets profiles be looked for.
#[test]
fn an_extension_no_other_browser_holds_may_be_in_firefox() {
    for (label, search) in [
        ("firefox-beside-list", ProfileSearch::List),
        ("firefox-beside-names", ProfileSearch::ByName),
    ] {
        let h = harness(label);
        h.browser.search(search);
        for kind in [BrowserKind::Chrome, BrowserKind::Edge] {
            executable(&h, kind);
            let profile = h
                .home()
                .join(devtabd::sys::browsers::data_in_home(kind))
                .join("Default");
            std::fs::create_dir_all(&profile).unwrap();
            std::fs::write(profile.join("Preferences"), "{}").unwrap();
        }
        let path = note(&h, "note.txt");
        let problem = |h: &Harness| detect(h)["problem"].as_str().unwrap().to_owned();
        let without = problem(&h);
        assert!(without.contains("The DevTab.Dev extension"), "{without}");
        assert!(!without.contains("If it is in Firefox"), "{without}");
        firefox(&h);
        let with = problem(&h);
        assert!(with.starts_with(&without), "{with}");
        assert!(with.contains("If it is in Firefox"), "{with}");
        let said = open(&h, &path).to_string();
        assert!(said.contains("If it is in Firefox"), "{said}");
        assert!(h.browser.launches().is_empty(), "{label}");
        seen(&h, 3, INSTALL, ONE);
        assert_eq!(chosen(&h), Some(BrowserKind::Firefox), "{label}");
    }
}

#[test]
fn firefox_set_says_what_is_missing_and_takes_no_profile() {
    let h = harness("firefox-set");
    let shown = ok(set(&h, Some(BrowserKind::Firefox), None, None));
    assert_eq!(shown["kind"], json!("firefox"));
    assert_eq!(shown["changed"], json!(true));
    assert!(
        shown["notes"][0]
            .as_str()
            .unwrap()
            .contains("connected from Firefox"),
        "{shown}"
    );
    // No executable, then no page: each with what fixes it.
    let problem = |h: &Harness| detect(h)["problem"].as_str().unwrap().to_owned();
    assert!(problem(&h).starts_with("Firefox was not found"));
    let exe = firefox(&h);
    assert!(problem(&h).contains("has connected from Firefox yet"));
    seen(&h, 3, INSTALL, ONE);
    let detected = detect(&h);
    assert_eq!(
        detected["chosen"],
        json!({"kind": "firefox", "folder": null, "how": "setting"})
    );
    // The browser set is the only one listed, as for the others; nothing is claimed of its profiles.
    let listed = detected["browsers"].as_array().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["kind"], json!("firefox"));
    assert_eq!(listed[0]["pageKnown"], json!(true));
    assert_eq!(listed[0]["profiles"], json!([]));

    let refused = |answer: AdminResponse| match answer {
        AdminResponse::Error { code, message } => (code, message),
        other => panic!("{other:?}"),
    };
    let (code, message) = refused(set(&h, Some(BrowserKind::Firefox), None, Some("Default")));
    assert_eq!(code, "invalid-params");
    assert!(
        message.contains("the profile it chooses itself"),
        "{message}"
    );
    let (code, message) = refused(set(
        &h,
        Some(BrowserKind::Firefox),
        Some(&h.home().join("nothing")),
        None,
    ));
    assert_eq!(code, "not-found");
    assert!(
        message.contains(devtabd::sys::browsers::executable_in_apps(
            BrowserKind::Firefox
        )),
        "{message}"
    );
    // An executable of its own, kept in `firefox.json`; the same again changes nothing.
    let other = h
        .dir
        .path()
        .join(format!("firefox-esr{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(&exe, &other).unwrap();
    common::set_mode(&other, 0o755);
    ok(set(&h, Some(BrowserKind::Firefox), Some(&other), None));
    assert_eq!(h.sup.choose_browser().unwrap().choice.unwrap().exe, other);
    assert_eq!(
        ok(set(&h, Some(BrowserKind::Firefox), None, None))["changed"],
        json!(false)
    );
    assert!(
        ok(h.admin_no_tty(AdminRequest::BrowserShow, None))["path"]
            .as_str()
            .unwrap()
            .ends_with(&format!("firefox-esr{}", std::env::consts::EXE_SUFFIX))
    );
    let shown = ok(set(&h, None, None, None));
    assert_eq!(shown["kind"], json!(null));
    assert_eq!(shown["path"], json!(null));
}

/// An earlier companion refuses the whole of `config.toml` and of `browser.json` for a browser it does not know, and
/// the whole of `host.toml` for a field it does not know.
#[test]
fn the_files_an_earlier_companion_reads_never_name_firefox_as_a_browser() {
    let h = harness("firefox-files");
    firefox(&h);
    chrome(&h);
    claims_on_launch(&h, hello(INSTALL, Some(ONE)));
    ok(set(&h, Some(BrowserKind::Firefox), None, None));
    assert_eq!(
        open(&h, &note(&h, "a.md"))["browser"]["outcome"],
        json!("claimed")
    );
    ok(h.admin_no_tty(
        AdminRequest::BrowserSet {
            kind: None,
            path: None,
            profile: None,
            extension: Some(ExtensionChannel::Store),
            reset: false,
        },
        None,
    ));
    assert_eq!(h.sup.firefox.setting(), Some(Setting::default()));
    let config = std::fs::read_to_string(h.sup.layout.config()).unwrap();
    let (_, settings) = config.split_once("[browser]\n").unwrap();
    assert_eq!(settings.trim(), "extension = \"store\"");
    let browser: Value =
        serde_json::from_slice(&std::fs::read(h.sup.layout.browser()).unwrap()).unwrap();
    for list in ["profiles", "started"] {
        assert_eq!(browser[list], json!([]), "{browser}");
    }
    // The install number stands there under the extension's id, a word like any origin.
    assert_eq!(browser["installs"][0]["origin"], json!(EXTENSION_ID));
    if cfg!(unix) {
        assert_eq!(common::mode_bits(h.sup.layout.firefox()) & 0o777, 0o600);
    }
}

#[test]
fn doctor_says_firefox_is_started_and_claims_nothing_of_its_profiles() {
    let h = harness("firefox-doctor");
    firefox(&h);
    let line = |name: &str| {
        ok(h.admin_no_tty(AdminRequest::Doctor, None))
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == json!(name))
            .cloned()
            .unwrap_or_default()
    };
    let browser = line("browser");
    assert_eq!(browser["level"], json!("warn"));
    assert!(browser["detail"].as_str().unwrap().contains("Firefox"));
    seen(&h, 3, INSTALL, ONE);
    assert_eq!(line("browser")["level"], json!("ok"));
    let profile = line("browser profile");
    assert_eq!(profile["level"], json!("ok"));
    assert!(
        profile["detail"]
            .as_str()
            .unwrap()
            .starts_with("the one Firefox chooses itself"),
        "{profile}"
    );
    assert_eq!(line("extension in the profile"), json!(null));
}
