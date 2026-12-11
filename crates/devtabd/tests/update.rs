//! The companion's update in the supervisor, on the manual clock and a scripted system: signed releases served by a
//! scripted transport (never a network), the archives and checks of `devtab_update::testing`, a hand-over and an exit
//! that are only recorded, notifications that are only recorded. The clock's ticks are called by the test
//! (`Supervisor::update_tick`); nothing waits.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::needless_pass_by_value
)] // test code

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use common::Harness;
use devtab_companion_api::layout::Layout;
use devtab_companion_api::updates::{UpdateBuilt, UpdateMode};
use devtab_update::check::Offer;
use devtab_update::install::apply::{HandOverError, Recovered, Rollback};
use devtab_update::install::prepare::{self, PrepareError, Prepared};
use devtab_update::install::{NeverInstalls, Team, unpack};
use devtab_update::settings::Settings;
use devtab_update::state::{Handed, UpdateState};
use devtab_update::testing::install::{FakeChecks, HERE, archive, release_entries};
use devtab_update::testing::{Release, Scripted, World};
use devtab_update::{Network, Platform, Refusal, Updater, Version};
use devtabd::state::Supervisor;
use devtabd::update::{Asker, UpdateSystem};
use serde_json::{Value, json};

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

/// The scripted system: what is served, this program's facts, what was handed over, told and left with.
struct Stand {
    world: Mutex<World>,
    online: AtomicBool,
    release: AtomicBool,
    running: Mutex<Version>,
    never: Mutex<Option<NeverInstalls>>,
    transports: Mutex<Vec<Arc<Scripted>>>,
    handed: Mutex<Vec<Version>>,
    told: Mutex<Vec<String>>,
    left: Mutex<Vec<u8>>,
    free: std::sync::atomic::AtomicU64,
}

impl Stand {
    fn new(versions: &[&str]) -> Arc<Stand> {
        Arc::new(Stand {
            world: Mutex::new(World::https(releases(versions))),
            online: AtomicBool::new(true),
            release: AtomicBool::new(true),
            running: Mutex::new(v("0.1.1")),
            never: Mutex::new(None),
            transports: Mutex::new(Vec::new()),
            handed: Mutex::new(Vec::new()),
            told: Mutex::new(Vec::new()),
            left: Mutex::new(Vec::new()),
            free: std::sync::atomic::AtomicU64::new(u64::MAX),
        })
    }

    /// The sources serve these versions from now on (signed by the same key).
    fn serve(&self, versions: &[&str]) {
        self.world.lock().unwrap().releases = releases(versions);
    }

    /// How many requests the sources got.
    fn requests(&self) -> usize {
        self.transports
            .lock()
            .unwrap()
            .iter()
            .map(|t| t.asked().len())
            .sum()
    }

    fn handed(&self) -> Vec<Version> {
        self.handed.lock().unwrap().clone()
    }

    fn told(&self) -> Vec<String> {
        self.told.lock().unwrap().clone()
    }

    fn left(&self) -> Vec<u8> {
        self.left.lock().unwrap().clone()
    }
}

fn releases(versions: &[&str]) -> Vec<Release> {
    versions
        .iter()
        .map(|version| {
            Release::new(
                version,
                HERE,
                &archive(&release_entries(version, HERE), HERE),
            )
        })
        .collect()
}

impl UpdateSystem for Stand {
    fn running(&self) -> Version {
        self.running.lock().unwrap().clone()
    }

    fn platform(&self) -> Result<Platform, Refusal> {
        Ok(HERE)
    }

    fn release(&self) -> bool {
        self.release.load(Ordering::SeqCst)
    }

    fn source_variable(&self) -> Option<String> {
        None
    }

    fn updater(&self, settings: &Settings, _network: &Network) -> Result<Updater, Refusal> {
        let world = self.world.lock().unwrap();
        let transport = Arc::new(if self.online.load(Ordering::SeqCst) {
            Scripted::of(&world.routes())
        } else {
            Scripted::new()
        });
        self.transports.lock().unwrap().push(transport.clone());
        Ok(world.updater(settings.source.source, transport))
    }

    fn built(&self) -> UpdateBuilt {
        UpdateBuilt {
            release: true,
            service: Some("releases.example".into()),
            github: Some("owner/companion".into()),
            keys: 1,
            loopback: None,
        }
    }

    fn never_installs(&self, _layout: &Layout) -> Option<NeverInstalls> {
        self.never.lock().unwrap().clone()
    }

    fn free_bytes(&self, _path: &std::path::Path) -> std::io::Result<u64> {
        Ok(self.free.load(Ordering::SeqCst))
    }

    fn prepare(
        &self,
        layout: &Layout,
        offer: &Offer,
        archive: &std::path::Path,
    ) -> Result<Prepared, PrepareError> {
        let checks = FakeChecks {
            signed: std::cell::RefCell::new(Vec::new()),
            unsigned: Vec::new(),
        };
        prepare::prepare(
            layout,
            offer,
            archive,
            &Team::NotNeeded,
            &checks,
            unpack::Limits::default(),
        )
    }

    fn hand_over(
        &self,
        _layout: &Layout,
        offer: &Offer,
        _from: &Version,
    ) -> Result<u8, HandOverError> {
        self.handed.lock().unwrap().push(offer.version.clone());
        Ok(75)
    }

    fn notify(&self, _title: &str, body: &str) {
        self.told.lock().unwrap().push(body.to_owned());
    }

    fn chance(&self, _span: u64) -> u64 {
        0
    }

    fn leave(&self, _sup: &Supervisor, code: u8) {
        self.left.lock().unwrap().push(code);
    }
}

/// A harness whose update is the stand's, in `mode`.
fn harness(label: &str, versions: &[&str], mode: Option<&str>) -> (Harness, Arc<Stand>) {
    let h = Harness::with_config(label, |c| c.update.mode = mode.map(str::to_owned));
    let stand = Stand::new(versions);
    h.sup.set_update_system(stand.clone());
    (h, stand)
}

/// The first look sets the first tick (5 minutes on with the stand's chance); this moves to it and looks.
fn first_tick(h: &Harness) {
    h.sup.update_tick();
    h.clock.advance(5 * MINUTE);
    h.sup.update_tick();
}

/// The next hourly tick.
fn next_tick(h: &Harness) {
    h.clock.advance(HOUR);
    h.sup.update_tick();
}

/// The journal's update lines, parsed.
fn lines(h: &Harness, method: &str) -> Vec<Value> {
    h.journal()
        .iter()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|l| l["method"] == method)
        .collect()
}

fn state(h: &Harness) -> UpdateState {
    UpdateState::read(&h.sup.layout.root).unwrap()
}

/// 5 to 15 minutes after the start, then not before a day has passed since the answer.
#[test]
fn the_clock_asks_after_the_start_and_then_once_a_day() {
    let (h, stand) = harness("update-clock", &[], None);
    h.sup.update_tick();
    h.clock.advance(5 * MINUTE - 1);
    h.sup.update_tick();
    assert_eq!(stand.requests(), 0, "not before the first tick");
    h.clock.advance(1);
    h.sup.update_tick();
    let after_first = stand.requests();
    assert!(after_first > 0);
    let checks = lines(&h, "update-check");
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0]["channel"], "companion");
    assert_eq!(checks[0]["outcome"], "ok");
    assert_eq!(checks[0]["detail"]["verdict"], "nothing-newer");
    for _ in 0..23 {
        next_tick(&h);
    }
    assert_eq!(stand.requests(), after_first, "the day has not passed");
    next_tick(&h);
    assert!(stand.requests() > after_first, "a day later");
    assert_eq!(lines(&h, "update-check").len(), 2);
    assert!(state(&h).last_check.is_some());
}

/// A failed check is asked again at the next tick; a run of failures is one line; the answer after it is said.
#[test]
fn a_failed_check_is_asked_again_and_said_once() {
    let (h, stand) = harness("update-failing", &[], None);
    stand.online.store(false, Ordering::SeqCst);
    first_tick(&h);
    let first = stand.requests();
    assert!(first > 0);
    next_tick(&h);
    next_tick(&h);
    assert!(stand.requests() > first, "asked again at the next tick");
    let checks = lines(&h, "update-check");
    assert_eq!(checks.len(), 1, "one line for the run of failures");
    assert_eq!(checks[0]["outcome"], "failed");
    assert_eq!(checks[0]["detail"]["verdict"], "failed");
    assert!(h.sup.update_line().failed_ms.is_some());
    assert!(
        h.sup
            .update_line()
            .words()
            .contains("the last check failed")
    );
    stand.online.store(true, Ordering::SeqCst);
    next_tick(&h);
    let checks = lines(&h, "update-check");
    assert_eq!(checks.len(), 2);
    assert_eq!(checks[1]["outcome"], "ok");
    assert!(h.sup.update_line().failed_ms.is_none());
}

/// `off` asks nothing by itself, and neither does a development build.
#[test]
fn off_and_a_development_build_ask_nothing() {
    for (label, mode, release) in [
        ("update-off", Some("off"), true),
        ("update-dev", None, false),
    ] {
        let (h, stand) = harness(label, &["0.2.0"], mode);
        stand.release.store(release, Ordering::SeqCst);
        first_tick(&h);
        for _ in 0..30 {
            next_tick(&h);
        }
        assert_eq!(stand.requests(), 0, "{label}");
        assert!(lines(&h, "update-check").is_empty(), "{label}");
        assert!(stand.handed().is_empty());
    }
}

/// `auto`: checked, downloaded, unpacked and checked, handed over at the quiet moment, and the supervisor leaves.
#[test]
fn auto_installs_at_the_quiet_moment() {
    let (h, stand) = harness("update-auto", &["0.2.0"], None);
    first_tick(&h);
    assert_eq!(stand.handed(), [v("0.2.0")]);
    assert_eq!(stand.left(), [75]);
    assert!(h.sup.layout.versions().join("0.2.0").join("bin").is_dir());
    let handed = state(&h).handed.unwrap();
    assert_eq!(
        (handed.from, handed.to, handed.by.as_str()),
        (v("0.1.1"), v("0.2.0"), "companion")
    );
    let download = &lines(&h, "update-download")[0];
    assert_eq!(download["outcome"], "ok");
    assert_eq!(download["detail"]["version"], "0.2.0");
    let install = &lines(&h, "update-install")[0];
    assert_eq!(install["outcome"], "handed-over");
    assert_eq!(install["detail"]["to"], "0.2.0");
    assert_eq!(h.sup.update_line().state.as_deref(), Some("installing"));
    assert!(stand.told().is_empty(), "auto tells after the installation");
}

/// Each kind of "busy" holds the installation and says so; its end lets it go.
#[test]
fn each_kind_of_busy_holds_the_installation_until_it_ends() {
    let (h, stand) = harness("update-busy", &["0.2.0"], None);
    // The page asks to write: ten quiet minutes from now.
    h.sup.update_activity();
    {
        let _git = h.sup.git_turn(common::PROJECT).unwrap();
        let _confirming = h.sup.requests.begin().unwrap();
        first_tick(&h);
        assert!(stand.handed().is_empty(), "held");
        let line = h.sup.update_line();
        assert_eq!(line.state.as_deref(), Some("ready"));
        let waits = line.waits_for.unwrap();
        assert_eq!((waits.git, waits.confirmation), (1, true));
        assert!(
            line.words()
                .contains("waits for a git operation, a confirmation"),
            "{}",
            line.words()
        );
    }
    // The git operation and the confirmation ended; the page was active five minutes ago.
    h.sup.update_tick();
    assert!(stand.handed().is_empty(), "the page's ten minutes");
    assert!(h.sup.update_waits().page_active);
    h.clock.advance(5 * MINUTE);
    h.sup.update_tick();
    assert_eq!(stand.handed(), [v("0.2.0")]);
}

/// A terminal session whose shell runs another program holds it (unix: the program in front; the stand-in PTY of
/// Windows has no child processes to count).
#[cfg(unix)]
#[test]
fn a_busy_terminal_session_holds_the_installation() {
    use devtabd::terminal::switch::SetBy;
    let (h, stand) = harness("update-busy-session", &["0.2.0"], None);
    let host = h.fake_terminals();
    h.sup
        .set_terminal_position(
            devtab_companion_api::admin::TerminalPosition::Allow,
            SetBy::Terminal,
            true,
        )
        .unwrap();
    h.result(
        "terminal.open",
        json!({"columns": 80, "rows": 24, "start": {"kind": "home"}}),
    );
    let pty = host.last().unwrap();
    pty.set_foreground(Some(pty.pid() + 500_000));
    first_tick(&h);
    assert!(stand.handed().is_empty());
    assert_eq!(h.sup.update_waits().sessions, 1);
    assert!(
        h.sup
            .update_line()
            .words()
            .ends_with("waits for 1 busy terminal session")
    );
    // The program ended: the shell is in front again.
    pty.set_foreground(Some(pty.pid()));
    h.sup.update_tick();
    assert_eq!(stand.handed(), [v("0.2.0")]);
}

/// `notify`: checked, downloaded and prepared, told once, never handed over by itself; the person's command installs.
#[test]
fn notify_tells_once_and_waits_for_the_person() {
    let (h, stand) = harness("update-notify", &["0.2.0"], Some("notify"));
    first_tick(&h);
    for _ in 0..30 {
        next_tick(&h);
    }
    assert!(stand.handed().is_empty());
    assert_eq!(stand.told().len(), 1, "{:?}", stand.told());
    assert!(stand.told()[0].contains("0.2.0 is ready to install"));
    assert_eq!(state(&h).told, Some(v("0.2.0")));
    assert!(
        h.sup
            .update_line()
            .words()
            .contains("`devtab update` installs it")
    );
    let started = h.sup.update_now(Asker::via(None), false).unwrap();
    assert_eq!(
        (started.outcome.as_str(), started.version.as_deref()),
        ("handed-over", Some("0.2.0"))
    );
    assert_eq!(stand.handed(), [v("0.2.0")]);
    assert_eq!(h.sup.updates.take_leave(), Some(75), "after the answer");
    assert_eq!(state(&h).handed.unwrap().by, "cli");
}

/// An installation that never installs itself is told once, with what to do, and downloads nothing.
#[test]
fn what_never_installs_is_told_once_and_downloads_nothing() {
    let (h, stand) = harness("update-never", &["0.2.0"], None);
    *stand.never.lock().unwrap() = Some(NeverInstalls::NoServiceManager);
    first_tick(&h);
    for _ in 0..50 {
        next_tick(&h);
    }
    assert_eq!(stand.told().len(), 1);
    assert!(
        stand.told()[0].contains("run `devtab init` to start the companion as a service"),
        "{:?}",
        stand.told()
    );
    assert!(!h.sup.layout.updates().join("0.2.0").exists());
    assert!(stand.handed().is_empty());
    assert_eq!(
        h.sup.update_line().never.as_deref(),
        Some("no-service-manager")
    );
    let refused = h.sup.update_now(Asker::via(None), true).unwrap_err();
    assert_eq!(refused.code(), "refused");
    assert!(refused.sentence().contains("devtab init"));
}

/// A version made ready that then waited: asked again before it is handed over.
fn ready_and_held(label: &str, versions: &[&str]) -> (Harness, Arc<Stand>) {
    let (h, stand) = harness(label, versions, None);
    h.sup.update_activity();
    first_tick(&h);
    assert!(stand.handed().is_empty());
    assert_eq!(h.sup.update_line().state.as_deref(), Some("ready"));
    (h, stand)
}

/// Still offered: installed. Not offered any more: dropped, with its line. No source answers: installed anyway.
/// Another offered: that one prepared and installed, the waiting one dropped.
#[test]
fn a_version_that_waited_is_asked_about_again() {
    let (h, stand) = ready_and_held("update-again-same", &["0.2.0"]);
    let before = stand.requests();
    h.clock.advance(10 * MINUTE);
    h.sup.update_tick();
    assert!(stand.requests() > before, "asked again");
    assert_eq!(stand.handed(), [v("0.2.0")]);

    let (h, stand) = ready_and_held("update-again-gone", &["0.2.0"]);
    stand.serve(&[]);
    h.clock.advance(10 * MINUTE);
    h.sup.update_tick();
    assert!(stand.handed().is_empty());
    assert!(!h.sup.layout.versions().join("0.2.0").exists());
    assert!(!h.sup.layout.updates().join("0.2.0").exists());
    let dropped = lines(&h, "update-refused");
    assert_eq!(dropped.last().unwrap()["outcome"], "withdrawn");
    assert_eq!(dropped.last().unwrap()["detail"]["version"], "0.2.0");

    let (h, stand) = ready_and_held("update-again-offline", &["0.2.0"]);
    stand.online.store(false, Ordering::SeqCst);
    h.clock.advance(10 * MINUTE);
    h.sup.update_tick();
    assert_eq!(stand.handed(), [v("0.2.0")], "offline: the verified one");

    let (h, stand) = ready_and_held("update-again-newer", &["0.2.0"]);
    stand.serve(&["0.2.0", "0.2.1"]);
    h.clock.advance(10 * MINUTE);
    h.sup.update_tick();
    assert_eq!(stand.handed(), [v("0.2.1")]);
    assert!(!h.sup.layout.versions().join("0.2.0").exists());
    assert_eq!(
        lines(&h, "update-refused").last().unwrap()["outcome"],
        "superseded"
    );
}

/// The person's check: answered whatever the mode; in `off` nothing follows it, in `auto` the clock's thread
/// downloads what it found.
#[test]
fn the_persons_check_and_what_follows_it() {
    let (h, stand) = harness("update-person-off", &["0.2.0"], Some("off"));
    let checked = h.sup.update_check_now(Asker::via(Some("menu-bar")));
    assert_eq!(
        (checked.verdict.as_str(), checked.version.as_deref()),
        ("newer", Some("0.2.0"))
    );
    assert_eq!(checked.exit_code(), 1);
    let line = &lines(&h, "update-check")[0];
    assert_eq!(
        (line["channel"].clone(), line["detail"]["via"].clone()),
        (json!("devtab"), json!("menu-bar"))
    );
    first_tick(&h);
    assert!(!h.sup.layout.updates().join("0.2.0").exists(), "off");
    assert!(stand.handed().is_empty());

    let (h, stand) = harness("update-person-auto", &[], None);
    assert_eq!(h.sup.update_check_now(Asker::via(None)).exit_code(), 0);
    stand.online.store(false, Ordering::SeqCst);
    assert_eq!(h.sup.update_check_now(Asker::via(None)).exit_code(), 2);
    stand.online.store(true, Ordering::SeqCst);
    stand.serve(&["0.2.0"]);
    h.sup.update_activity();
    assert_eq!(h.sup.update_check_now(Asker::via(None)).exit_code(), 1);
    h.sup.update_tick();
    assert_eq!(h.sup.update_line().state.as_deref(), Some("ready"));
}

/// The person's update: busy sessions refuse it unless they said yes; the page's typing does not hold it.
#[test]
fn the_persons_update_asks_about_busy_sessions() {
    let (h, stand) = harness("update-person-busy", &["0.2.0"], Some("notify"));
    h.sup.update_activity();
    let git = h.sup.git_turn(common::PROJECT).unwrap();
    let refused = h.sup.update_now(Asker::via(None), false).unwrap_err();
    assert_eq!(refused.code(), "busy");
    assert!(
        refused.sentence().contains("a git operation") && refused.sentence().contains("--yes"),
        "{}",
        refused.sentence()
    );
    assert!(stand.handed().is_empty());
    let started = h.sup.update_now(Asker::via(None), true).unwrap();
    assert_eq!(started.outcome, "handed-over");
    drop(git);
    assert_eq!(stand.handed(), [v("0.2.0")]);
    // Nothing newer: nothing handed over, and nothing to leave for.
    let (h, _) = harness("update-person-none", &[], None);
    let started = h.sup.update_now(Asker::via(None), false).unwrap();
    assert_eq!(started.outcome, "nothing-newer");
    assert_eq!(h.sup.updates.take_leave(), None);
}

/// The next start says how the hand-over ended, and in `auto` tells the person.
#[test]
fn the_next_start_says_how_it_ended() {
    let handed = |h: &Harness, to: &str| {
        let mut s = state(h);
        s.handed = Some(Handed {
            from: v("0.1.1"),
            to: v(to),
            at_ms: 1,
            by: "companion".into(),
        });
        s.write(&h.sup.layout.root).unwrap();
    };
    let (h, stand) = harness("update-started-ok", &[], None);
    *stand.running.lock().unwrap() = v("0.2.0");
    handed(&h, "0.2.0");
    assert_eq!(h.sup.update_started(Ok(Recovered::Nothing)), None);
    assert_eq!(lines(&h, "update-install")[0]["outcome"], "ok");
    assert_eq!(stand.told(), ["DevTab.Dev Companion was updated to 0.2.0."]);
    assert_eq!(state(&h).handed, None);

    let (h, stand) = harness("update-started-back", &[], None);
    handed(&h, "0.2.0");
    let mut s = state(&h);
    s.refuse(&v("0.2.0"), "not-healthy", 2);
    s.write(&h.sup.layout.root).unwrap();
    assert_eq!(h.sup.update_started(Ok(Recovered::Nothing)), None);
    let back = &lines(&h, "update-rollback")[0];
    assert_eq!(
        (back["outcome"].clone(), back["detail"]["version"].clone()),
        (json!("not-healthy"), json!("0.2.0"))
    );
    assert!(stand.told()[0].contains("0.2.0 did not start properly"));

    // Windows: the version running was taken back under it — it leaves for the one in bin.
    let (h, stand) = harness("update-started-leave", &[], None);
    *stand.running.lock().unwrap() = v("0.2.0");
    let recovered = Recovered::RolledBack {
        version: v("0.2.0"),
        reason: Rollback::Interrupted,
    };
    assert_eq!(h.sup.update_started(Ok(recovered)), Some(75));
    assert_eq!(lines(&h, "update-rollback")[0]["outcome"], "interrupted");
}

/// The settings: set by the person's programs into `config.toml` and journaled; a word that is not one refused;
/// what the file says that is not understood said once and replaced.
#[test]
fn the_settings_are_set_said_and_replaced() {
    let (h, _) = harness("update-settings", &[], None);
    let shown = h
        .sup
        .update_set(
            Some(UpdateMode::Notify),
            Some("beta"),
            Some("github"),
            Asker::via(Some("menu-bar")),
        )
        .unwrap();
    assert_eq!(
        (
            shown.line.mode,
            shown.channel.as_str(),
            shown.source.as_str()
        ),
        (UpdateMode::Notify, "beta", "github")
    );
    assert_eq!(shown.source_from, "config");
    let text = std::fs::read_to_string(h.sup.layout.config()).unwrap();
    assert!(
        text.contains("[update]") && text.contains("mode = \"notify\""),
        "{text}"
    );
    let set = lines(&h, "update-setting");
    assert_eq!(set.len(), 3);
    assert!(set.iter().all(|l| l["detail"]["via"] == "menu-bar"));
    let (code, _) = h
        .sup
        .update_set(None, Some("nightly"), None, Asker::via(None))
        .unwrap_err();
    assert_eq!(code, "invalid-params");
    // beta is said once, however many ticks.
    first_tick(&h);
    next_tick(&h);
    let warned: Vec<Value> = lines(&h, "update-setting")
        .into_iter()
        .filter(|l| l["outcome"] == "beta-not-built")
        .collect();
    assert_eq!(warned.len(), 1);

    let (h, _) = harness("update-settings-odd", &[], Some("of"));
    assert_eq!(h.sup.update_settings().mode, UpdateMode::Notify);
    h.sup.update_tick();
    h.sup.update_tick();
    let odd: Vec<Value> = lines(&h, "update-setting")
        .into_iter()
        .filter(|l| l["outcome"] == "not-understood")
        .collect();
    assert_eq!(odd.len(), 1);
    assert_eq!(odd[0]["detail"]["what"], "mode");
    assert!(!h.sup.update_shown().warnings.is_empty());
}

/// Nothing private in the update's lines: no path, no address, no file name.
#[test]
fn the_journal_lines_carry_nothing_private() {
    let (h, _) = harness("update-private", &["0.2.0"], None);
    first_tick(&h);
    let home = h.home().to_string_lossy().into_owned();
    let update_lines: Vec<String> = h
        .journal()
        .into_iter()
        .filter(|l| l.contains("\"update-"))
        .collect();
    assert!(update_lines.len() >= 3, "{update_lines:?}");
    for line in update_lines {
        for private in [
            &home as &str,
            "http",
            ".example",
            "devtab-0.2.0-",
            "/",
            "\\\\",
        ] {
            assert!(!line.contains(private), "{private} in {line}");
        }
    }
}

/// The proxy is the environment snapshot's, when the person kept its names; none otherwise.
#[test]
fn the_proxy_is_the_snapshots() {
    use std::collections::BTreeMap;
    assert_eq!(devtabd::update::proxy_of(None), None);
    let vars: BTreeMap<String, String> = [
        (
            "https_proxy".to_owned(),
            "http://proxy.example:3128".to_owned(),
        ),
        ("NO_PROXY".to_owned(), "localhost".to_owned()),
    ]
    .into();
    let proxy = devtabd::update::proxy_of(Some(&vars)).unwrap();
    assert_eq!(proxy.url, "http://proxy.example:3128");
    assert_eq!(proxy.no_proxy.as_deref(), Some("localhost"));
}

/// `status` and `doctor` carry the line.
#[test]
fn status_and_doctor_carry_the_line() {
    let (h, _) = harness("update-status", &[], Some("off"));
    let status = h.admin_no_tty(devtab_companion_api::admin::AdminRequest::Status, None);
    let devtab_companion_api::admin::AdminResponse::Ok { result } = status else {
        panic!("{status:?}");
    };
    assert_eq!(result["update"]["mode"], "off");
    let doctor = h.admin_no_tty(devtab_companion_api::admin::AdminRequest::Doctor, None);
    let devtab_companion_api::admin::AdminResponse::Ok { result } = doctor else {
        panic!("{doctor:?}");
    };
    let line = result
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "updates")
        .unwrap()
        .clone();
    assert_eq!(line["detail"], "off — run `devtab update --check` to check");
}

/// The person's update when no source answers, and when the disk cannot hold the download: refused with their codes,
/// nothing handed over, the download's line saying why.
#[test]
fn the_persons_update_refused_by_the_network_or_the_disk() {
    let (h, stand) = harness("update-person-refused", &["0.2.0"], None);
    stand.online.store(false, Ordering::SeqCst);
    let refused = h.sup.update_now(Asker::via(None), true).unwrap_err();
    assert_eq!(refused.code(), "update-failed");
    assert!(refused.sentence().contains("no update source answered"));
    stand.online.store(true, Ordering::SeqCst);
    stand.free.store(10, Ordering::SeqCst);
    let refused = h.sup.update_now(Asker::via(None), true).unwrap_err();
    assert_eq!(refused.code(), "update-not-ready");
    assert!(
        refused.sentence().contains("disk-low"),
        "{}",
        refused.sentence()
    );
    assert_eq!(lines(&h, "update-download")[0]["outcome"], "disk-low");
    assert!(stand.handed().is_empty());
    assert_eq!(h.sup.updates.take_leave(), None);
}
