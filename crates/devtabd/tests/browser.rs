//! Starting the browser for an opening no connected page took, on fake data-folder trees under the harness's
//! temporary home and a scripted launcher (nothing is ever started): the lookup of the profile (one candidate, two
//! told apart by the install number, none, only the unpacked extension, a profile folder gone between detect and
//! start), the command line exactly, the repeat after five seconds and giving up on the manual clock,
//! `when_closed = notify`, the settings and their refusals, `Local State` names, `devtab doctor`, and journal lines
//! without paths.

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
use devtab_companion_api::admin::{
    AdminRequest, AdminResponse, BrowserKind, ExtensionChannel, WhenClosed,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const ID: &str = "abcdefghijklmnopabcdefghijklmnop";
const EXT: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
const OTHER: &str = "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/";
const INSTALL: &str = "3f2a9c1e-77b4-4c1d-9e0f-5a6b7c8d9e0f";
/// Chrome's data folder, relative to the home folder, where this system keeps it.
fn chrome_data() -> &'static str {
    devtabd::sys::browsers::data_in_home(BrowserKind::Chrome)
}

/// A harness whose development extension is `ID` (`host.toml`) and whose limits of openings do not get in the way.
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

/// A profile folder of a browser's data folder: `Preferences`, and the extension from a store or unpacked.
fn profile(h: &Harness, data: &str, folder: &str, extension: Option<bool>) -> PathBuf {
    let dir = h.home().join(data).join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Preferences"), "{}").unwrap();
    match extension {
        Some(true) => {
            std::fs::create_dir_all(dir.join("Extensions").join(ID).join("1.0.0_0")).unwrap();
            std::fs::create_dir_all(dir.join("Local Extension Settings").join(ID)).unwrap();
        }
        Some(false) => {
            std::fs::create_dir_all(dir.join("Local Extension Settings").join(ID)).unwrap();
        }
        None => {}
    }
    dir
}

/// Writes bytes into the extension's own settings folder of a profile, as the browser's log would hold them.
fn settings_log(profile: &Path, bytes: &[u8]) {
    let dir = profile.join("Local Extension Settings").join(ID);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("000003.log"), bytes).unwrap();
}

/// A browser's executable in the harness's applications folder (never run: the launcher is scripted).
fn executable(h: &Harness, rel: &str) -> PathBuf {
    let path = h.dir.path().join("Applications").join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
    common::set_mode(&path, 0o755);
    path
}

fn chrome(h: &Harness) -> PathBuf {
    executable(
        h,
        devtabd::sys::browsers::executable_in_apps(BrowserKind::Chrome),
    )
}

fn note(h: &Harness, rel: &str) -> PathBuf {
    let path = h.home().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "a note\n").unwrap();
    path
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
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn open(h: &Harness, path: &Path) -> Value {
    ok(h.open(path, false))
}

fn token_of(args: &[String]) -> String {
    args[1].rsplit('/').next().unwrap().to_owned()
}

/// A page started by the browser: on the launch, it connects (its `hello` given) and claims the opening.
fn claims_on_launch(h: &Harness, origin: &'static str, hello: Value) -> Arc<Mutex<Option<Value>>> {
    let page: Mutex<Page> = Mutex::new(h.page_with(9, Some(origin), hello));
    let claimed = Arc::new(Mutex::new(None));
    let out = claimed.clone();
    h.browser.on_launch(move |_, args| {
        let page = page.lock().unwrap();
        let pending = page.result("openFile.pending", json!({}));
        assert!(
            pending["tokens"]
                .as_array()
                .unwrap()
                .contains(&json!(token_of(args))),
            "{pending}"
        );
        *out.lock().unwrap() =
            Some(page.result("openFile.claim", json!({"token": token_of(args)})));
    });
    claimed
}

fn hello(install: Option<&str>) -> Value {
    match install {
        Some(i) => json!({"type": "hello", "extension": "test", "api": [1], "install": i}),
        None => json!({"type": "hello", "extension": "test", "api": [1]}),
    }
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
            reset: false,
        },
        None,
    )
}

/// No line of the journal names a path, a profile's folder or a label.
fn journal_is_clean(h: &Harness, words: &[&str]) {
    let home = h.home().to_string_lossy().into_owned();
    for line in h.journal() {
        assert!(
            !line.contains(&home) && !line.contains(chrome_data()),
            "{line}"
        );
        for w in words {
            assert!(!line.contains(w), "{w} in {line}");
        }
    }
}

#[test]
fn one_profile_with_the_extension_is_started_with_exactly_this_command_line_and_the_page_claims() {
    let h = harness("browser-one");
    profile(&h, chrome_data(), "Default", None);
    profile(&h, chrome_data(), "Profile 1", Some(true));
    let exe = chrome(&h);
    let claimed = claims_on_launch(&h, EXT, hello(None));
    let file = note(&h, "notes/todo.md");
    let answer = open(&h, &file);
    assert_eq!(answer["delivered"], json!(false));
    assert_eq!(
        answer["browser"],
        json!({"outcome": "claimed", "attempts": 1, "browser": "chrome", "profile": "Profile 1", "message": null})
    );
    let launches = h.browser.launches();
    assert_eq!(launches.len(), 1);
    let (path, args, _) = &launches[0];
    assert_eq!(path, &exe);
    let token = token_of(args);
    assert!(devtabd::open_files::valid_token(&token), "{token}");
    assert_eq!(
        args,
        &vec![
            "--profile-directory=Profile 1".to_owned(),
            format!("chrome-extension://{ID}/src/app/index.html#/projects/open/{token}"),
        ]
    );
    let claimed = claimed.lock().unwrap().clone().unwrap();
    assert_eq!(claimed["kind"], json!("file"));
    // The page took it at once: no repeat, nobody told.
    assert!(h.browser.notes().is_empty());
    let journal = h.journal().join("\n");
    assert!(
        journal.contains("\"method\":\"browser.start\"") && journal.contains("\"how\":\"only\""),
        "{journal}"
    );
    journal_is_clean(&h, &["Profile 1", "todo.md"]);
}

#[test]
fn not_claimed_in_five_seconds_the_same_command_line_runs_once_more_then_the_person_is_told() {
    let h = harness("browser-retry");
    profile(&h, chrome_data(), "Default", Some(true));
    chrome(&h);
    let file = note(&h, "notes/todo.md");
    let answer = open(&h, &file);
    let launches = h.browser.launches();
    assert_eq!(launches.len(), 2, "{launches:?}");
    assert_eq!(launches[0].1, launches[1].1, "the same command line");
    assert_eq!(
        launches[1].2 - launches[0].2,
        5_000,
        "the repeat after five seconds"
    );
    assert_eq!(answer["browser"]["outcome"], json!("not-claimed"));
    assert_eq!(answer["browser"]["attempts"], json!(2));
    let message = answer["browser"]["message"].as_str().unwrap();
    assert!(
        message.starts_with("The DevTab.Dev page did not open in Google Chrome")
            && message.contains("`devtab doctor`"),
        "{message}"
    );
    // Told once, ten seconds after the first start; the opening still waits for a page.
    assert_eq!(h.browser.notes(), vec![message.to_owned()]);
    let slept: u64 = h.clock.sleeps().iter().sum();
    assert_eq!(slept, 10_000);
    let late = h.page(4, Some(EXT));
    assert_eq!(
        late.result("openFile.pending", json!({}))["tokens"],
        json!([token_of(&launches[0].1)])
    );
    let journal = h.journal().join("\n");
    assert!(journal.contains("\"why\":\"not-claimed\""), "{journal}");
    journal_is_clean(&h, &["Default", "todo.md"]);
}

#[test]
fn a_page_claiming_after_the_repeat_ends_the_wait() {
    let h = harness("browser-second");
    profile(&h, chrome_data(), "Default", Some(true));
    chrome(&h);
    let page: Mutex<Page> = Mutex::new(h.page(9, Some(EXT)));
    h.browser.on_launch(move |n, args| {
        if n == 2 {
            page.lock()
                .unwrap()
                .result("openFile.claim", json!({"token": token_of(args)}));
        }
    });
    let answer = open(&h, &note(&h, "a.md"));
    assert_eq!(answer["browser"]["outcome"], json!("claimed"));
    assert_eq!(answer["browser"]["attempts"], json!(2));
    assert!(h.browser.notes().is_empty());
}

#[test]
fn a_page_that_connected_meanwhile_is_told_instead_of_a_second_start() {
    let h = harness("browser-meanwhile");
    profile(&h, chrome_data(), "Default", Some(true));
    chrome(&h);
    let page = Arc::new(Mutex::new(None::<Page>));
    let slot = page.clone();
    let made: Mutex<Option<Page>> = Mutex::new(Some(h.page(9, Some(EXT))));
    h.browser.on_launch(move |_, _| {
        // The started page reports its focus but does not claim by itself.
        let p = made.lock().unwrap().take().unwrap();
        p.focused(true, 1);
        *slot.lock().unwrap() = Some(p);
    });
    let answer = open(&h, &note(&h, "a.md"));
    assert_eq!(h.browser.launches().len(), 1, "no second start");
    assert_eq!(answer["browser"]["outcome"], json!("not-claimed"));
    let p = page.lock().unwrap().take().unwrap();
    let token = p.open_requested().expect("told with open.requested");
    assert_eq!(
        p.result("openFile.claim", json!({"token": token}))["kind"],
        json!("file")
    );
}

#[test]
fn two_profiles_are_told_apart_by_the_install_number_and_the_answer_is_remembered() {
    let h = harness("browser-install");
    let work = profile(&h, chrome_data(), "Default", Some(false));
    let home = profile(&h, chrome_data(), "Profile 2", Some(false));
    settings_log(
        &work,
        b"\x01\x02companionInstall\"other-install-number-0000\"",
    );
    settings_log(
        &home,
        format!("\x01\x02companionInstall\"{INSTALL}\"").as_bytes(),
    );
    chrome(&h);
    // Without an install number nothing tells them apart.
    let answer = open(&h, &note(&h, "a.md"));
    assert_eq!(answer["browser"]["outcome"], json!("not-started"));
    let message = answer["browser"]["message"].as_str().unwrap();
    assert!(
        message.contains("in 2 browser profiles") && message.contains("`devtab browser detect`"),
        "{message}"
    );
    assert!(h.browser.launches().is_empty());
    // A page names its install number once; it disconnects.
    drop(h.page_with(3, Some(EXT), hello(Some(INSTALL))));
    let detected = ok(h.admin_no_tty(AdminRequest::BrowserDetect, None));
    assert_eq!(
        detected["chosen"],
        json!({"kind": "chrome", "folder": "Profile 2", "how": "install"})
    );
    let profiles = &detected["browsers"][0]["profiles"];
    assert_eq!(profiles[0]["install"], json!(false));
    assert_eq!(profiles[1]["install"], json!(true));
    assert_eq!(profiles[1]["extension"], json!("unpacked"));
    let claimed = claims_on_launch(&h, EXT, hello(Some(INSTALL)));
    let answer = open(&h, &note(&h, "b.md"));
    assert_eq!(answer["browser"]["profile"], json!("Profile 2"));
    assert!(claimed.lock().unwrap().is_some());
    // Remembered: found again without its bytes.
    settings_log(&home, b"compacted elsewhere");
    let detected = ok(h.admin_no_tty(AdminRequest::BrowserDetect, None));
    assert_eq!(detected["chosen"]["how"], json!("remembered"));
    let stored = std::fs::read_to_string(h.sup.layout.browser()).unwrap();
    assert!(
        stored.contains(INSTALL) && stored.contains("Profile 2"),
        "{stored}"
    );
    journal_is_clean(&h, &["Profile 2", INSTALL]);
}

#[test]
fn a_malformed_install_number_or_one_without_a_named_origin_is_not_kept() {
    let h = harness("browser-install-shape");
    drop(h.page_with(3, Some(EXT), hello(Some("short"))));
    drop(h.page_with(4, None, hello(Some(INSTALL))));
    assert!(h.sup.browser_memory.installs(&[EXT.to_owned()]).is_empty());
    drop(h.page_with(5, Some(EXT), hello(Some(INSTALL))));
    assert_eq!(
        h.sup.browser_memory.installs(&[EXT.to_owned()]),
        vec![INSTALL.to_owned()]
    );
}

#[test]
fn no_profile_with_the_extension_no_browser_and_no_executable_each_say_what_fixes_them() {
    let h = harness("browser-none");
    let file = note(&h, "a.md");
    let message = |h: &Harness| {
        let a = open(h, &file);
        assert_eq!(a["browser"]["outcome"], json!("not-started"));
        a["browser"]["message"].as_str().unwrap().to_owned()
    };
    assert!(message(&h).starts_with("No supported browser"));
    profile(&h, chrome_data(), "Default", None);
    assert!(
        message(&h).starts_with("The DevTab.Dev extension was not found in any browser profile")
    );
    profile(&h, chrome_data(), "Profile 1", Some(true));
    let m = message(&h);
    assert!(
        m.starts_with("Google Chrome was not found") && m.contains("--browser chrome --path"),
        "{m}"
    );
    assert!(h.browser.launches().is_empty());
    // Each was told.
    assert_eq!(h.browser.notes().len(), 3);
    for n in h.browser.notes() {
        assert!(n.contains("`devtab browser detect`"), "{n}");
    }
}

#[test]
fn the_unpacked_extension_alone_makes_a_candidate() {
    let h = harness("browser-unpacked");
    profile(&h, chrome_data(), "Default", Some(false));
    chrome(&h);
    let detected = ok(h.admin_no_tty(AdminRequest::BrowserDetect, None));
    assert_eq!(
        detected["browsers"][0]["profiles"][0]["extension"],
        json!("unpacked")
    );
    assert_eq!(detected["chosen"]["how"], json!("only"));
}

#[test]
fn a_profile_folder_gone_between_detect_and_start_is_not_started() {
    let h = harness("browser-gone");
    let dir = profile(&h, chrome_data(), "Profile 1", Some(true));
    chrome(&h);
    assert_eq!(
        ok(set(&h, Some(BrowserKind::Chrome), None, Some("Profile 1")))["profile"],
        json!("Profile 1")
    );
    std::fs::remove_dir_all(&dir).unwrap();
    let answer = open(&h, &note(&h, "a.md"));
    assert_eq!(answer["browser"]["outcome"], json!("not-started"));
    let message = answer["browser"]["message"].as_str().unwrap();
    assert!(
        message.contains("\"Profile 1\" of Google Chrome does not exist"),
        "{message}"
    );
    assert!(
        h.browser.launches().is_empty(),
        "never --profile-directory of a missing folder"
    );
    // Gone after the first start: the repeat looks again and does not start.
    let h = harness("browser-gone-later");
    let dir = profile(&h, chrome_data(), "Default", Some(true));
    chrome(&h);
    h.browser.on_launch(move |_, _| {
        let _ = std::fs::remove_dir_all(&dir);
    });
    let answer = open(&h, &note(&h, "a.md"));
    assert_eq!(h.browser.launches().len(), 1);
    assert_eq!(answer["browser"]["outcome"], json!("not-started"));
    assert_eq!(answer["browser"]["attempts"], json!(1));
    // The extension removed from the profile set: the same.
    let h = harness("browser-no-extension");
    let dir = profile(&h, chrome_data(), "Default", Some(true));
    chrome(&h);
    ok(set(&h, Some(BrowserKind::Chrome), None, Some("Default")));
    std::fs::remove_dir_all(dir.join("Extensions")).unwrap();
    std::fs::remove_dir_all(dir.join("Local Extension Settings")).unwrap();
    let answer = open(&h, &note(&h, "a.md"));
    assert!(
        answer["browser"]["message"]
            .as_str()
            .unwrap()
            .contains("not in the profile \"Default\""),
        "{answer}"
    );
    assert!(h.browser.launches().is_empty());
}

#[test]
fn the_opening_is_bound_to_the_extension_whose_page_was_started() {
    let h = harness("browser-bound");
    std::fs::write(
        h.sup.layout.host_config(),
        format!("allowed_origins = [\"{EXT}\", \"{OTHER}\"]\nmanifests = []\n"),
    )
    .unwrap();
    profile(&h, chrome_data(), "Default", Some(true));
    chrome(&h);
    let other = h.page(5, Some(OTHER));
    let result = Arc::new(Mutex::new(String::new()));
    let out = result.clone();
    let other = Mutex::new(other);
    h.browser.on_launch(move |n, args| {
        if n == 1 {
            *out.lock().unwrap() = other
                .lock()
                .unwrap()
                .code("openFile.claim", json!({"token": token_of(args)}));
        }
    });
    open(&h, &note(&h, "a.md"));
    assert_eq!(*result.lock().unwrap(), "not-found");
}

#[test]
fn when_closed_notify_starts_nothing_and_tells() {
    let h = harness("browser-notify");
    profile(&h, chrome_data(), "Default", Some(true));
    chrome(&h);
    let shown = ok(h.admin_no_tty(
        AdminRequest::Integrate {
            when_closed: Some(WhenClosed::Notify),
        },
        None,
    ));
    assert_eq!(shown, json!({"whenClosed": "notify", "changed": true}));
    let answer = open(&h, &note(&h, "a.md"));
    assert_eq!(answer["browser"]["outcome"], json!("notify"));
    assert!(h.browser.launches().is_empty());
    assert_eq!(h.browser.notes().len(), 1);
    assert!(h.journal().join("\n").contains("\"why\":\"when-closed\""));
    // A connected page still gets the opening at once, whatever the setting.
    let page = h.page(6, Some(EXT));
    page.focused(true, 1);
    assert_eq!(open(&h, &note(&h, "b.md"))["delivered"], json!(true));
    assert!(page.open_requested().is_some());
    let back = ok(h.admin_no_tty(
        AdminRequest::Integrate {
            when_closed: Some(WhenClosed::Start),
        },
        None,
    ));
    assert_eq!(back["changed"], json!(true));
    assert!(
        !std::fs::read_to_string(h.sup.layout.config())
            .unwrap()
            .contains("[integration]")
    );
}

#[test]
fn the_settings_round_trip_and_their_refusals() {
    let h = harness("browser-settings");
    profile(&h, chrome_data(), "Profile 1", None);
    let brave = executable(
        &h,
        devtabd::sys::browsers::executable_in_apps(BrowserKind::Brave),
    );
    let not_executable = h.dir.path().join("plain-file");
    std::fs::write(&not_executable, "x").unwrap();
    // Refusals change nothing.
    assert_eq!(
        refused(set(&h, Some(BrowserKind::Chrome), None, Some("Profile 9"))).0,
        "not-found"
    );
    assert_eq!(
        refused(set(
            &h,
            Some(BrowserKind::Chrome),
            None,
            Some("../Profile 1")
        ))
        .0,
        "invalid-params"
    );
    assert_eq!(
        refused(set(
            &h,
            Some(BrowserKind::Chrome),
            Some(&not_executable),
            None
        ))
        .0,
        "not-found"
    );
    assert_eq!(
        refused(set(&h, None, None, Some("Profile 1"))).0,
        "invalid-params"
    );
    assert!(
        !std::fs::read_to_string(h.sup.layout.config())
            .unwrap_or_default()
            .contains("[browser]")
    );
    // A profile without the extension is set, with a note.
    let shown = ok(set(&h, Some(BrowserKind::Chrome), None, Some("Profile 1")));
    assert_eq!(shown["changed"], json!(true));
    assert!(
        shown["notes"][0]
            .as_str()
            .unwrap()
            .contains("not in \"Profile 1\""),
        "{shown}"
    );
    // Another browser forgets the profile set for the first.
    let shown = ok(set(&h, Some(BrowserKind::Brave), Some(&brave), None));
    assert_eq!(
        (shown["kind"].clone(), shown["profile"].clone()),
        (json!("brave"), Value::Null)
    );
    let shown = ok(h.admin_no_tty(
        AdminRequest::BrowserSet {
            kind: None,
            path: None,
            profile: None,
            extension: Some(ExtensionChannel::Dev),
            reset: false,
        },
        None,
    ));
    assert_eq!(shown["extension"], json!("dev"));
    assert_eq!(shown["devBuild"], json!(true));
    let text = std::fs::read_to_string(h.sup.layout.config()).unwrap();
    let config = devtabd::config::Config::parse(&text).unwrap();
    assert_eq!(config.browser.kind, Some(BrowserKind::Brave));
    assert_eq!(config.browser.path.as_deref(), Some(brave.as_path()));
    assert_eq!(config.browser.extension, Some(ExtensionChannel::Dev));
    let shown = ok(h.admin_no_tty(AdminRequest::BrowserShow, None));
    assert_eq!(shown["kind"], json!("brave"));
    assert_eq!(shown["whenClosed"], json!("start"));
    let reset = ok(h.admin_no_tty(
        AdminRequest::BrowserSet {
            kind: None,
            path: None,
            profile: None,
            extension: None,
            reset: true,
        },
        None,
    ));
    assert_eq!(
        (reset["kind"].clone(), reset["changed"].clone()),
        (Value::Null, json!(true))
    );
    assert!(
        !std::fs::read_to_string(h.sup.layout.config())
            .unwrap()
            .contains("[browser]")
    );
    // The journal names what was set, never the path or the folder.
    journal_is_clean(&h, &["Profile 1", "Brave Browser.app", "plain-file"]);
    assert!(
        h.journal()
            .join("\n")
            .contains("\"method\":\"browser-set\"")
    );
}

#[test]
fn the_executable_set_is_the_one_started() {
    let h = harness("browser-path");
    profile(
        &h,
        devtabd::sys::browsers::data_in_home(BrowserKind::Brave),
        "Default",
        Some(true),
    );
    // A program file of this system (`Brave Browser.exe` on Windows), never run: the launcher is scripted.
    let exe = h
        .dir
        .path()
        .join("elsewhere")
        .join(devtabd::sys::executable_name("Brave Browser").as_ref());
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, "#!/bin/sh\n").unwrap();
    common::set_mode(&exe, 0o755);
    ok(set(&h, Some(BrowserKind::Brave), Some(&exe), None));
    open(&h, &note(&h, "a.md"));
    let launches = h.browser.launches();
    assert_eq!(launches[0].0, exe);
    assert_eq!(launches[0].1[0], "--profile-directory=Default");
}

#[test]
fn a_launch_that_fails_is_reported_and_not_repeated() {
    let h = harness("browser-fails");
    profile(&h, chrome_data(), "Default", Some(true));
    chrome(&h);
    h.browser
        .fail
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let answer = open(&h, &note(&h, "a.md"));
    assert_eq!(h.browser.launches().len(), 1);
    assert_eq!(answer["browser"]["outcome"], json!("not-started"));
    assert!(h.journal().join("\n").contains("\"outcome\":\"failed\""));
}

#[test]
fn local_state_gives_only_cleaned_names_to_detect() {
    let h = harness("browser-labels");
    profile(&h, chrome_data(), "Default", Some(true));
    profile(&h, chrome_data(), "Profile 1", None);
    let local_state = json!({
        "profile": {"info_cache": {
            "Default": {"name": "Work\u{1b}[2J\nrm -rf ~ \u{202E}gpj.exe", "user_name": "someone@example.com",
                        "gaia_id": "1234567890"},
            "Profile 1": {"name": 42},
            "../evil": {"name": "outside"}
        }},
        "account_info": [{"email": "someone@example.com"}]
    });
    std::fs::write(
        h.home().join(chrome_data()).join("Local State"),
        local_state.to_string(),
    )
    .unwrap();
    let detected = ok(h.admin_no_tty(AdminRequest::BrowserDetect, None));
    let text = detected.to_string();
    assert!(
        !text.contains("someone@example.com") && !text.contains("1234567890"),
        "{text}"
    );
    assert!(
        !text.contains("outside") && !text.contains('\u{1b}') && !text.contains('\u{202E}'),
        "{text}"
    );
    let profiles = &detected["browsers"][0]["profiles"];
    assert_eq!(profiles[0]["label"], json!("Work[2J rm -rf ~ gpj.exe"));
    assert_eq!(profiles[1]["label"], Value::Null);
    // Never kept, never journaled.
    let stored = std::fs::read_to_string(h.sup.layout.browser()).unwrap_or_default();
    assert!(!stored.contains("Work"));
    journal_is_clean(&h, &["Work", "someone@example.com"]);
    // A Local State that is not JSON, or huge, gives no names and no error.
    std::fs::write(
        h.home().join(chrome_data()).join("Local State"),
        "{not json",
    )
    .unwrap();
    let detected = ok(h.admin_no_tty(AdminRequest::BrowserDetect, None));
    assert_eq!(detected["browsers"][0]["profiles"][0]["label"], Value::Null);
}

#[test]
fn doctor_says_whether_the_browser_the_profile_and_the_extension_are_there() {
    let h = harness("browser-doctor");
    let line = |h: &Harness, name: &str| -> Value {
        let checks = ok(h.admin_no_tty(AdminRequest::Doctor, None));
        checks
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == name)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(line(&h, "browser")["level"], json!("warn"));
    profile(&h, chrome_data(), "Default", Some(true));
    let exe = chrome(&h);
    assert_eq!(line(&h, "browser")["level"], json!("ok"));
    assert!(
        line(&h, "browser")["detail"]
            .as_str()
            .unwrap()
            .contains("Google Chrome")
    );
    assert_eq!(
        line(&h, "browser profile")["detail"],
        json!("\"Default\" (only)")
    );
    assert_eq!(
        line(&h, "extension in the profile")["detail"],
        json!(format!("{ID} (store)"))
    );
    std::fs::remove_file(exe).unwrap();
    assert_eq!(line(&h, "browser")["level"], json!("warn"));
    profile(&h, chrome_data(), "Profile 1", Some(true));
    chrome(&h);
    let unknown = line(&h, "browser profile");
    assert_eq!(unknown["level"], json!("warn"));
    assert!(
        unknown["detail"]
            .as_str()
            .unwrap()
            .contains("in 2 browser profiles")
    );
    // Doctor never starts anything.
    assert!(h.browser.launches().is_empty());
}

#[test]
fn a_page_of_the_extension_set_takes_the_opening_before_any_start() {
    let h = harness("browser-connected");
    profile(&h, chrome_data(), "Default", Some(true));
    chrome(&h);
    // A page of an extension the settings do not name is not chosen: the browser is started instead.
    let stranger = h.page(5, Some(OTHER));
    stranger.focused(true, 10);
    let answer = open(&h, &note(&h, "a.md"));
    assert_eq!(answer["delivered"], json!(false));
    assert_eq!(h.browser.launches().len(), 2);
    assert!(stranger.waiting().is_none());
    let ours = h.page(6, Some(EXT));
    ours.focused(true, 5);
    assert_eq!(open(&h, &note(&h, "b.md"))["delivered"], json!(true));
    assert!(ours.open_requested().is_some());
}

#[test]
fn the_page_itself_opens_in_the_profile_an_opening_would_start_with_exactly_this_command_line() {
    let h = harness("browser-page");
    // Nothing to start yet: the sentence that fixes it, nothing started, nobody notified (the person asked).
    let (code, message) = refused(h.admin_no_tty(AdminRequest::BrowserOpen, None));
    assert_eq!(code, "not-started");
    assert!(message.starts_with("No supported browser"), "{message}");
    profile(&h, chrome_data(), "Default", None);
    profile(&h, chrome_data(), "Profile 1", Some(true));
    let exe = chrome(&h);
    let answer = ok(h.admin_no_tty(AdminRequest::BrowserOpen, None));
    assert_eq!(
        answer,
        json!({"outcome": "started", "attempts": 1, "browser": "chrome", "profile": "Profile 1", "message": null})
    );
    let launches = h.browser.launches();
    assert_eq!(launches.len(), 1);
    assert_eq!(launches[0].0, exe);
    assert_eq!(
        launches[0].1,
        vec![
            "--profile-directory=Profile 1".to_owned(),
            format!("chrome-extension://{ID}/src/app/index.html"),
        ]
    );
    // Started once: no opening waits, so no repeat.
    h.clock.advance(30_000);
    assert_eq!(h.browser.launches().len(), 1);
    // The browser fails to start: said, not notified.
    h.browser
        .fail
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let (code, message) = refused(h.admin_no_tty(AdminRequest::BrowserOpen, None));
    assert_eq!(code, "not-started");
    assert!(
        message.starts_with("Google Chrome could not be started"),
        "{message}"
    );
    assert!(h.browser.notes().is_empty());
    let journal = h.journal().join("\n");
    assert!(
        journal.contains("\"method\":\"browser-open\"") && journal.contains("\"why\":\"page\""),
        "{journal}"
    );
    journal_is_clean(&h, &["Profile 1"]);
}

#[test]
fn a_new_scratch_is_made_on_disk_and_the_page_starts_on_its_address() {
    let h = harness("browser-scratch");
    // No browser to start: the scratch is made all the same, and the answer says why the page did not open.
    let answer = ok(h.admin_no_tty(
        AdminRequest::ScratchNew {
            open: true,
            language: None,
        },
        None,
    ));
    assert_eq!(answer["opened"], json!(false));
    assert!(
        answer["problem"]
            .as_str()
            .unwrap()
            .starts_with("No supported browser"),
        "{answer}"
    );
    let first = answer["scratch"]["scratch"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(answer["scratch"]["scratch"]["name"], json!("scratch"));
    assert_eq!(answer["scratch"]["scratch"]["language"], json!("text"));
    assert!(
        answer["scratch"]["displayPath"]
            .as_str()
            .unwrap()
            .starts_with(&format!(
                "~/{}/scratches/s_",
                // `displayPath` is written with `/` on every system.
                devtab_companion_api::platform::STATE_IN_HOME.replace('\\', "/")
            )),
        "{answer}"
    );
    profile(&h, chrome_data(), "Profile 1", Some(true));
    let exe = chrome(&h);
    let answer = ok(h.admin_no_tty(
        AdminRequest::ScratchNew {
            open: true,
            language: None,
        },
        None,
    ));
    assert_eq!(answer["opened"], json!(true), "{answer}");
    assert_eq!(answer["scratch"]["scratch"]["name"], json!("scratch_1"));
    let id = answer["scratch"]["scratch"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let launches = h.browser.launches();
    assert_eq!(launches.len(), 1);
    assert_eq!(launches[0].0, exe);
    assert_eq!(
        launches[0].1,
        vec![
            "--profile-directory=Profile 1".to_owned(),
            format!("chrome-extension://{ID}/src/app/index.html#/projects/scratches/{id}"),
        ]
    );
    // Without `open`, nothing is started; `open` by id starts the page on that scratch.
    ok(h.admin_no_tty(
        AdminRequest::ScratchNew {
            open: false,
            language: None,
        },
        None,
    ));
    assert_eq!(h.browser.launches().len(), 1);
    let opened = ok(h.admin_no_tty(
        AdminRequest::ScratchOpen {
            scratch: first.clone(),
        },
        None,
    ));
    assert_eq!(opened["opened"], json!(true));
    assert!(h.browser.launches()[1].1[1].ends_with(&first));
    let (code, _) = refused(h.admin_no_tty(
        AdminRequest::ScratchOpen {
            scratch: "s_aaaaaaaaaa".into(),
        },
        None,
    ));
    assert_eq!(code, "not-found");
    let listed = ok(h.admin_no_tty(AdminRequest::ScratchList, None));
    assert_eq!(listed.as_array().unwrap().len(), 3);
    // The page sees the same scratches, by id and without a path.
    let page = h.result("scratch.list", json!({}));
    assert_eq!(page.as_array().unwrap().len(), 3);
    assert!(!page.to_string().contains("Library"), "{page}");
    // Writing paused stops the page, not the person.
    ok(h.admin_no_tty(AdminRequest::Pause, None));
    ok(h.admin_no_tty(
        AdminRequest::ScratchNew {
            open: false,
            language: None,
        },
        None,
    ));
    let journal = h.journal().join("\n");
    assert!(
        journal.contains("\"method\":\"scratch-new\"") && journal.contains("\"why\":\"scratch\""),
        "{journal}"
    );
    journal_is_clean(&h, &["Profile 1"]);
}

#[test]
fn a_new_scratch_takes_a_language_and_refuses_one_that_is_no_language_id() {
    let h = harness("browser-scratch-language");
    let answer = ok(h.admin_no_tty(
        AdminRequest::ScratchNew {
            open: false,
            language: Some("python".into()),
        },
        None,
    ));
    assert_eq!(answer["scratch"]["scratch"]["language"], json!("python"));
    assert_eq!(answer["scratch"]["scratch"]["name"], json!("scratch"));
    assert_eq!(
        std::path::Path::new(answer["scratch"]["displayPath"].as_str().unwrap())
            .extension()
            .and_then(|e| e.to_str()),
        Some("py"),
        "{answer}"
    );
    // A language the built-in table does not know is kept, its file `.txt` (D34: the page decides).
    let answer = ok(h.admin_no_tty(
        AdminRequest::ScratchNew {
            open: false,
            language: Some("zig".into()),
        },
        None,
    ));
    assert_eq!(answer["scratch"]["scratch"]["language"], json!("zig"));
    for bad in ["Python", "", "../x", "a b"] {
        let (code, message) = refused(h.admin_no_tty(
            AdminRequest::ScratchNew {
                open: false,
                language: Some(bad.into()),
            },
            None,
        ));
        assert_eq!(code, "invalid-params", "{bad}");
        assert!(message.contains("not a language id"), "{message}");
    }
    assert_eq!(
        ok(h.admin_no_tty(AdminRequest::ScratchList, None))
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let journal = h.journal().join("\n");
    assert!(journal.contains("\"language\":\"python\""), "{journal}");
}

#[test]
fn the_languages_of_scratches_are_the_last_list_a_page_named_in_hello_else_the_built_in_one() {
    let h = harness("browser-scratch-languages");
    let shown = ok(h.admin_no_tty(AdminRequest::ScratchLanguages, None));
    assert_eq!(shown["source"], json!("built-in"));
    assert_eq!(shown["languages"][0]["id"], json!("text"));
    assert_eq!(shown["languages"][0]["label"], json!("Plain text"));
    let origin = EXT;
    let list = json!([
        {"id": "text", "label": "Texte brut", "extensions": ["txt", "log"]},
        {"id": "zig", "label": "Zig", "extensions": ["zig"]}
    ]);
    let _page = h.page_with(
        2,
        Some(origin),
        json!({"type": "hello", "extension": "1.5.0", "api": [1], "languages": list}),
    );
    let shown = ok(h.admin_no_tty(AdminRequest::ScratchLanguages, None));
    assert_eq!(shown["source"], json!("page"));
    assert_eq!(shown["extension"], json!("1.5.0"));
    assert_eq!(shown["languages"], list);
    assert!(h.sup.layout.scratch_languages().exists());
    // An older page names none: the list stays.
    let _old = h.page(3, Some(origin));
    assert_eq!(
        ok(h.admin_no_tty(AdminRequest::ScratchLanguages, None))["languages"],
        list
    );
    // A list that breaks a rule is not kept, and the connection goes on (the page got its welcome).
    let _bad = h.page_with(
        4,
        Some(origin),
        json!({"type": "hello", "extension": "1.5.1", "api": [1],
               "languages": [{"id": "text", "label": "a\u{202e}b", "extensions": []}]}),
    );
    assert_eq!(
        ok(h.admin_no_tty(AdminRequest::ScratchLanguages, None))["extension"],
        json!("1.5.0")
    );
    // A connection whose relay named no origin is not listened to.
    let _anonymous = h.page_with(
        5,
        None,
        json!({"type": "hello", "extension": "9.9.9", "api": [1],
               "languages": [{"id": "text", "label": "Text", "extensions": ["txt"]}]}),
    );
    assert_eq!(
        ok(h.admin_no_tty(AdminRequest::ScratchLanguages, None))["extension"],
        json!("1.5.0")
    );
}

#[test]
fn the_menu_bar_gets_counts_and_the_messages_for_the_person_once_and_is_not_journaled() {
    let h = harness("browser-menu-bar");
    let before = h.journal().len();
    // The only test of this binary that touches the process's mailbox of messages.
    let _ = devtabd::sys::take_notifications();
    assert!(devtabd::sys::notify(
        "DevTab.Dev",
        "a message for the menu bar"
    ));
    let state = ok(h.admin_no_tty(AdminRequest::MenuBar, None));
    assert_eq!(state["serverState"], json!("running"));
    assert_eq!(state["browserConnections"], json!(0));
    assert_eq!(state["problems"], json!(0));
    assert!(state.get("paused").is_none(), "{state}");
    assert_eq!(
        state["notices"],
        json!([{"title": "DevTab.Dev", "body": "a message for the menu bar"}])
    );
    // Each message is given once; nothing names a path or a project.
    let again = ok(h.admin_no_tty(AdminRequest::MenuBar, None));
    assert_eq!(again["notices"], json!([]));
    let home = h.home().to_string_lossy().into_owned();
    assert!(!again.to_string().contains(&home), "{again}");
    assert!(!again.to_string().contains(common::PROJECT), "{again}");
    // Paused: said, by whom.
    ok(h.admin_no_tty(AdminRequest::Pause, None));
    let paused = ok(h.admin_no_tty(AdminRequest::MenuBar, None));
    assert_eq!(paused["paused"]["by"], json!("terminal"));
    // Only the pause is journaled, not the menu bar's asking.
    let journal = h.journal();
    assert_eq!(journal.len(), before + 1, "{journal:?}");
    assert!(!journal.join("\n").contains("menu-bar"));
}
