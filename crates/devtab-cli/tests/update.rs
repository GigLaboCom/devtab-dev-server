//! `devtab update …` with the real programs of this debug build in a temporary home, against a loopback stand-in of
//! the release service and GitHub (`devtab_update::testing::Server`) that serves releases signed by a key made for
//! the run. The supervisor is pointed there and told to trust that key by a debug build's variables
//! (`DEVTAB_UPDATE_BASE`, `DEVTAB_UPDATE_TEST_KEY`); it stands in for a release build with
//! `DEVTAB_UPDATE_TEST_RELEASE=1`, and its clock is the test's file (`DEVTAB_TEST_CLOCK`), which only the test moves.
//! The service manager is a stand-in on `PATH` (`launchctl` on macOS, `systemctl` and `systemd-run` on Linux) that
//! starts the supervisor as launchd would: apart, its parent gone. Nothing here reaches a network, launchd or systemd.
//!
//! The end to end test installs a "newer" version made of this build's programs: its `devtabd` and `devtab` are
//! scripts that say version 9.0.0 to `--version` and run this build's programs otherwise, `devtabd` with
//! `DEVTAB_TEST_COMPANION_VERSION=9.0.0` so that it says 9.0.0 on `admin.sock` — a debug build cannot be another
//! version, and only that answer tells the helper the new version runs.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use devtab_companion_api::layout::Layout;
use devtab_update::install::apply::{COMMAND_WAIT_MS, HEALTH_WAIT_MS};
use devtab_update::install::job::{Job, Step, helper_running};
use devtab_update::install::swap::{VERSION_MARKER, live_version};
use devtab_update::state::UpdateState;
use devtab_update::testing::install::{Entry, archive, release_entries};
use devtab_update::testing::{Release, Server, World};
use devtab_update::{Platform, Version};

/// A guard against a hang only, never the check (AGENTS.md: `PATIENCE`).
const PATIENCE: Duration = Duration::from_secs(120);

/// This build's version: what the programs in `bin` say.
const RUNNING: &str = env!("CARGO_PKG_VERSION");

fn executable(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn built(name: &str) -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_devtab")).with_file_name(name)
}

/// `devtab-git` next to the built programs, as the install puts it there (a link to `devtab`, D52): the "newer"
/// version runs this build's `devtabd`, whose server is not started without it, and no build makes it. Another test
/// making it at the same moment is as good.
fn devtab_git() {
    let link = built("devtab-git");
    if std::fs::symlink_metadata(&link).is_err() {
        let _ = std::os::unix::fs::symlink("devtab", &link);
    }
}

/// The public half of the key the stand-in sources sign with, as `DEVTAB_UPDATE_TEST_KEY` takes it (64 hex).
fn key_hex(world: &World) -> String {
    use std::fmt::Write as _;
    world
        .signer
        .public()
        .raw()
        .iter()
        .fold(String::new(), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        })
}

/// One test's home, stand-ins and loopback sources.
struct Stand {
    dir: PathBuf,
    layout: Layout,
    world: World,
    _server: Server,
}

impl Stand {
    /// The sources serve `versions` (archives made by `archive_of`); `release`: the supervisor stands in for a release
    /// build; `in_bin`: its programs are the state folder's `bin` (else this build's own, where nothing installs).
    fn new(label: &str, versions: &[&str], release: bool, in_bin: bool) -> Stand {
        Stand::of(label, versions, release, in_bin, newer_archive)
    }

    fn of(
        label: &str,
        versions: &[&str],
        release: bool,
        in_bin: bool,
        archive_of: fn(&str, Platform) -> Vec<u8>,
    ) -> Stand {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.state/test-tmp")
            .join(format!("cli-update-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        std::fs::create_dir_all(dir.join("sbin")).unwrap();
        std::fs::create_dir_all(dir.join("Applications")).unwrap();
        devtab_git();
        let dir = dir.canonicalize().unwrap();
        let layout = Layout::for_home(&dir.join("home"));
        let platform = Platform::this().unwrap();
        let server = Server::start();
        let world = World::loopback(
            server.port(),
            versions
                .iter()
                .map(|v| Release::new(v, platform, &archive_of(v, platform)))
                .collect(),
        );
        server.routes(&world.routes());
        devtab_companion_api::test_clock::write(&dir.join("clock"), "1000000").unwrap();
        let stand = Stand {
            dir,
            layout,
            world,
            _server: server,
        };
        let programs = if in_bin {
            stand.install_bin()
        } else {
            built("devtabd")
        };
        stand.write_stand_ins(&programs, release);
        stand
    }

    /// This build's `devtabd` and `devtab` in the state folder's `bin` (hard links: the same files), marked as the
    /// version they are.
    fn install_bin(&self) -> PathBuf {
        let bin = self.layout.bin();
        std::fs::create_dir_all(&bin).unwrap();
        for name in ["devtabd", "devtab"] {
            std::fs::hard_link(built(name), bin.join(name)).unwrap();
        }
        std::fs::write(bin.join(VERSION_MARKER), format!("{RUNNING}\n")).unwrap();
        bin.join("devtabd")
    }

    /// `start.sh` (the supervisor started apart, after the one before ended; another program than the installed one
    /// when it is given) and the service manager that runs it, through `restart.sh`.
    fn write_stand_ins(&self, devtabd: &Path, release: bool) {
        let dir = self.dir.display();
        let key = key_hex(&self.world);
        let cgroup = self.dir.join("cgroup");
        std::fs::write(
            &cgroup,
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/dev.devtab.companion.service\n",
        )
        .unwrap();
        executable(
            &self.dir.join("start.sh"),
            &format!(
                "#!/bin/sh\nif [ -f '{dir}/pid' ]; then old=$(cat '{dir}/pid'); kill \"$old\" 2>/dev/null; \
                 while kill -0 \"$old\" 2>/dev/null; do sleep 0.1; done; fi\ncd /\n\
                 HOME='{home}' PATH='{dir}/sbin:/usr/bin:/bin' SHELL=/bin/sh DEVTAB_APPLICATIONS='{dir}/Applications' \
                 DEVTAB_TEST_CLOCK='{dir}/clock' DEVTAB_UPDATE_BASE='http://127.0.0.1:{port}' \
                 DEVTAB_UPDATE_TEST_KEY='{key}' DEVTAB_UPDATE_TEST_RELEASE='{release}' DEVTAB_CGROUP='{cgroup}' \
                 DEVTAB_SYSTEMD_RUN='{dir}/sbin/systemd-run' DEVTAB_BUSCTL=/bin/false nohup \"${{1:-{devtabd}}}\" >> '{dir}/devtabd.out' 2>&1 &\necho $! > '{dir}/pid'\n",
                home = self.layout.home.display(),
                port = self.world.endpoints.manifest_url().unwrap().port().unwrap(),
                release = u8::from(release),
                cgroup = cgroup.display(),
                devtabd = devtabd.display(),
            ),
        );
        executable(
            &self.dir.join("restart.sh"),
            &format!("#!/bin/sh\nexec '{dir}/start.sh'\n"),
        );
        // macOS: `kickstart` of the companion's agent starts it again; `print` says the menu bar's is not loaded.
        executable(
            &self.dir.join("sbin/launchctl"),
            &format!(
                "#!/bin/sh\necho \"$@\" >> '{dir}/service.log'\ncase \"$1 $*\" in\n  kickstart*dev.devtab.companion) \
                 exec '{dir}/restart.sh' ;;\n  print*) exit 113 ;;\nesac\nexit 0\n"
            ),
        );
        // Linux: `systemctl --user restart` of the companion's unit, and the helper's scope run in place.
        executable(
            &self.dir.join("sbin/systemctl"),
            &format!(
                "#!/bin/sh\necho \"$@\" >> '{dir}/service.log'\ncase \"$*\" in\n  *restart*dev.devtab.companion.service*) \
                 exec '{dir}/restart.sh' ;;\n  *is-active*|*is-enabled*) exit 3 ;;\nesac\nexit 0\n"
            ),
        );
        executable(
            &self.dir.join("sbin/systemd-run"),
            "#!/bin/sh\nwhile [ \"$1\" != \"--\" ]; do shift; done\nshift\nexec \"$@\"\n",
        );
    }

    /// The service manager starts the old version again before the new one, as it does when the supervisor left and
    /// its helper has not replaced the programs yet: the old one answers until the test writes the file `go`
    /// ([`Stand::the_old_one_answered`]).
    fn starts_the_old_one_first(&self) {
        let dir = self.dir.display();
        executable(
            &self.dir.join("restart.sh"),
            &format!(
                "#!/bin/sh\nif [ ! -f '{dir}/go' ]; then\n  '{dir}/start.sh' '{old}'\n  : > '{dir}/old'\n  \
                 while [ ! -f '{dir}/go' ]; do sleep 0.05; done\nfi\nexec '{dir}/start.sh'\n",
                old = built("devtabd").display(),
            ),
        );
    }

    /// The first command the helper runs for the menu bar program never ends (Linux: `pgrep`; macOS: `launchctl print`
    /// of its agent); it writes its pid into the file `tray`.
    fn the_tray_hangs(&self) {
        let dir = self.dir.display();
        let hangs = format!("echo $$ > '{dir}/tray'\nexec sleep 600\n");
        if cfg!(target_os = "macos") {
            let launchctl = self.dir.join("sbin/launchctl");
            let text = std::fs::read_to_string(&launchctl).unwrap();
            let body = text.strip_prefix("#!/bin/sh\n").unwrap();
            executable(
                &launchctl,
                &format!(
                    "#!/bin/sh\ncase \"$*\" in print*dev.devtab.menubar)\n{hangs};;\nesac\n{body}"
                ),
            );
        } else {
            executable(&self.dir.join("sbin/pgrep"), &format!("#!/bin/sh\n{hangs}"));
        }
    }

    /// Waits until `devtab update` (the only one that asks meanwhile: the helper waits for the service manager) has
    /// asked the old version, started again, how it is, and asked once more; then lets the new version start.
    fn the_old_one_answered(&self, update: &mut Child) {
        let asked = || self.journal().matches("\"method\":\"status\"").count();
        let started = Instant::now();
        let mut before = None;
        while before.is_none_or(|before| asked() < before + 2) {
            if before.is_none() && self.dir.join("old").exists() {
                before = Some(asked());
            }
            assert!(
                update.try_wait().unwrap().is_none(),
                "devtab update ended before the new version was started"
            );
            assert!(
                started.elapsed() < PATIENCE,
                "devtab update never asked the old version"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        std::fs::write(self.dir.join("go"), "").unwrap();
    }

    /// `version` taken back by an earlier installation.
    fn taken_back_before(&self, version: &str) {
        let mut state = UpdateState::default();
        state.refuse(&Version::parse(version).unwrap(), "interrupted", 1);
        state.write(&self.layout.root).unwrap();
    }

    /// `devtab` with this home, the stand-ins first on `PATH`, and the debug build's variables of the stand-in
    /// sources (for the check without a supervisor).
    fn devtab(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(built("devtab"));
        command
            .args(args)
            .env("HOME", &self.layout.home)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.dir.join("sbin").display()),
            )
            .env(
                "DEVTAB_UPDATE_BASE",
                format!(
                    "http://127.0.0.1:{}",
                    self.world.endpoints.manifest_url().unwrap().port().unwrap()
                ),
            )
            .env("DEVTAB_UPDATE_TEST_KEY", key_hex(&self.world))
            .env_remove("DEVTAB_UPDATE_SOURCE")
            .env_remove("XDG_RUNTIME_DIR")
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .stdin(std::process::Stdio::null());
        command
    }

    /// The supervisor started apart; returns once it answers.
    fn start(&self) {
        let status = Command::new(self.dir.join("start.sh")).status().unwrap();
        assert!(status.success());
        let started = Instant::now();
        while !self.devtab(&["status"]).status.success() {
            assert!(
                started.elapsed() < PATIENCE,
                "the companion never answered: {}",
                std::fs::read_to_string(self.dir.join("devtabd.out")).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn state(&self) -> UpdateState {
        UpdateState::read(&self.layout.root).unwrap()
    }

    fn journal(&self) -> String {
        std::fs::read_to_string(self.layout.journal().join("actions.jsonl")).unwrap_or_default()
    }
}

impl Drop for Stand {
    fn drop(&mut self) {
        let _ = self.devtab(&["stop"]);
        if let Ok(pid) = std::fs::read_to_string(self.dir.join("pid")) {
            let pid = pid.trim();
            let started = Instant::now();
            while Command::new("kill")
                .args(["-0", pid])
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
                && started.elapsed() < PATIENCE
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = Command::new("kill")
                .args(["-9", pid])
                .stderr(std::process::Stdio::null())
                .status();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A release's archive whose `devtabd` and `devtab` say `version` and run this build's programs.
fn newer_archive(version: &str, platform: Platform) -> Vec<u8> {
    archive_with(version, platform, "")
}

/// One whose `devtabd` says its version and ends at once when it is started.
fn failing_archive(version: &str, platform: Platform) -> Vec<u8> {
    archive_with(version, platform, "exit 1; ")
}

/// `first`: what its `devtabd` does when it is started, before it runs this build's.
fn archive_with(version: &str, platform: Platform, first: &str) -> Vec<u8> {
    let script = |name: &str, extra: &str| {
        format!(
            "#!/bin/sh\ncase \"$1\" in --version) echo '{name} {version}' ;; *) {extra}exec '{}' \"$@\" ;; esac\n",
            built(name).display()
        )
        .into_bytes()
    };
    let entries: Vec<Entry> = release_entries(version, platform)
        .into_iter()
        .map(|entry| match entry {
            Entry::File(path, _, true) if path.ends_with("/bin/devtabd") => Entry::File(
                path,
                script(
                    "devtabd",
                    &format!("{first}DEVTAB_TEST_COMPANION_VERSION={version} "),
                ),
                true,
            ),
            Entry::File(path, _, true) if path.ends_with("/bin/devtab") => {
                Entry::File(path, script("devtab", ""), true)
            }
            other => other,
        })
        .collect();
    archive(&entries, platform)
}

fn out(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// `devtab update --check`: 0 nothing newer, 1 a newer version, 2 refused; with the supervisor and without it.
#[test]
fn the_check_exits_with_what_it_found() {
    let stand = Stand::new("check", &["9.0.0"], false, false);
    // No supervisor: the command line asks itself.
    let found = stand.devtab(&["update", "--check"]);
    assert_eq!(found.status.code(), Some(1), "{}", out(&found));
    assert!(out(&found).contains("DevTab.Dev companion 9.0.0 is available"));
    stand.start();
    let found = stand.devtab(&["update", "--check", "--json"]);
    assert_eq!(found.status.code(), Some(1), "{}", out(&found));
    let json: serde_json::Value = serde_json::from_slice(&found.stdout).unwrap();
    assert_eq!(
        (
            json["verdict"].clone(),
            json["version"].clone(),
            json["running"].clone()
        ),
        (
            serde_json::json!("newer"),
            serde_json::json!("9.0.0"),
            serde_json::json!(RUNNING)
        )
    );
    // This build installs nothing itself, and says why.
    assert_eq!(json["never"], "development");
    let journal = stand.journal();
    assert!(journal.contains("\"method\":\"update-check\""), "{journal}");

    let none = Stand::new("check-none", &[], false, false);
    let nothing = none.devtab(&["update", "--check"]);
    assert_eq!(nothing.status.code(), Some(0), "{}", out(&nothing));
    assert!(out(&nothing).contains("no newer version"));

    // A build that trusts no key asks nothing.
    let nothing = Command::new(built("devtab"))
        .args(["update", "--check", "--json"])
        .env("HOME", &none.layout.home)
        .env_remove("DEVTAB_UPDATE_TEST_KEY")
        .env_remove("DEVTAB_UPDATE_BASE")
        .output()
        .unwrap();
    assert_eq!(nothing.status.code(), Some(2), "{}", out(&nothing));
    let json: serde_json::Value = serde_json::from_slice(&nothing.stdout).unwrap();
    assert_eq!(json["verdict"], "refused");
}

/// `devtab update` refuses where nothing installs itself (2) and says there is nothing newer (0); `status`, `mode`,
/// `channel` and `source` show and set, and a word that is not one is refused by the command line (2).
#[test]
fn the_persons_commands_exit_with_what_they_did() {
    let stand = Stand::new("commands", &["9.0.0"], false, false);
    stand.start();
    let refused = stand.devtab(&["update", "--yes"]);
    assert_eq!(refused.status.code(), Some(2), "{}", out(&refused));
    assert!(
        out(&refused).contains("a development build never installs an update"),
        "{}",
        out(&refused)
    );
    let set = stand.devtab(&["update", "mode", "notify"]);
    assert_eq!(set.status.code(), Some(0), "{}", out(&set));
    let config = std::fs::read_to_string(stand.layout.config()).unwrap();
    assert!(
        config.contains("[update]") && config.contains("mode = \"notify\""),
        "{config}"
    );
    assert_eq!(
        stand.devtab(&["update", "channel", "beta"]).status.code(),
        Some(0)
    );
    assert_eq!(
        stand.devtab(&["update", "source", "github"]).status.code(),
        Some(0)
    );
    assert_eq!(
        stand.devtab(&["update", "mode", "sometimes"]).status.code(),
        Some(2)
    );
    let status = stand.devtab(&["update", "status"]);
    assert_eq!(status.status.code(), Some(0), "{}", out(&status));
    let text = out(&status);
    for line in [
        "mode       notify (config.toml)",
        "channel    beta (config.toml)",
        "source     github (config.toml)",
        "the test stand-in on 127.0.0.1:",
        "warning    the beta channel has no versions yet",
    ] {
        assert!(text.contains(line), "{line} in {text}");
    }
    let journal = stand.journal();
    assert!(
        journal.matches("\"method\":\"update-setting\"").count() >= 3,
        "{journal}"
    );
    let line = stand.devtab(&["status"]);
    assert!(out(&line).contains("updates    notify"), "{}", out(&line));

    let none = Stand::new("commands-none", &[], false, false);
    none.start();
    let nothing = none.devtab(&["update"]);
    assert_eq!(nothing.status.code(), Some(0), "{}", out(&nothing));
    assert!(out(&nothing).contains("the newest version"));
}

/// The whole update: offered, downloaded, unpacked and checked, handed over, swapped by the real helper, started by
/// the stand-in service manager, the new "version" answering with its server running, the state saying installed.
#[test]
fn an_update_is_installed_end_to_end() {
    let stand = Stand::new("e2e", &["9.0.0"], true, true);
    stand.start();
    let update = stand.devtab(&["update", "--yes"]);
    let said = out(&update);
    assert_eq!(
        update.status.code(),
        Some(0),
        "{said}\n{}",
        std::fs::read_to_string(stand.dir.join("devtabd.out")).unwrap_or_default()
    );
    assert!(
        said.contains("DevTab.Dev companion 9.0.0 is installed and running"),
        "{said}"
    );
    // The helper ends after the menu bar and the helpers' copies: wait for its line.
    let started = Instant::now();
    let log = loop {
        let log = std::fs::read_to_string(stand.dir.join("devtabd.out")).unwrap_or_default();
        if log.contains("9.0.0 is installed") {
            break log;
        }
        assert!(started.elapsed() < PATIENCE, "the helper never said: {log}");
        std::thread::sleep(Duration::from_millis(50));
    };
    eprintln!(
        "{}",
        log.lines()
            .find(|l| l.contains("was asked"))
            .unwrap_or_default()
    );
    assert_eq!(live_version(&stand.layout).as_deref(), Some("9.0.0"));
    assert_eq!(
        std::fs::read_to_string(stand.layout.bin_previous().join(VERSION_MARKER)).unwrap(),
        format!("{RUNNING}\n")
    );
    // The new version says how the hand-over ended once its helper has ended (its clock's thread looks every second).
    let started = Instant::now();
    let state = loop {
        let state = stand.state();
        if state.handed.is_none() {
            break state;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "the new version never said how it ended"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(
        state.highest_installed.map(|v| v.to_string()).as_deref(),
        Some("9.0.0")
    );
    assert!(state.refused_versions.is_empty());
    assert!(
        !stand.layout.updates().join("9.0.0").exists(),
        "nothing left behind"
    );
    let journal = stand.journal();
    assert!(journal.contains("\"outcome\":\"handed-over\""), "{journal}");
    assert!(
        journal.contains("\"method\":\"update-install\",\"project\":null,\"outcome\":\"ok\""),
        "{journal}"
    );
    let service = std::fs::read_to_string(stand.dir.join("service.log")).unwrap_or_default();
    assert!(service.contains("dev.devtab.companion"), "{service}");
}

/// A version taken back before and installed again by hand, taken back again: the command waits for this
/// installation's end, though the old version answers meanwhile and the refusal from before is still there.
#[test]
fn a_version_taken_back_again_is_waited_for() {
    let stand = Stand::of("again-back", &["9.0.0"], true, true, failing_archive);
    stand.taken_back_before("9.0.0");
    stand.starts_the_old_one_first();
    stand.start();
    let mut update = stand
        .command(&["update", "--yes"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    stand.the_old_one_answered(&mut update);
    // The helper waits for the new version once the service manager's command ended; that wait passes on its clock.
    let started = Instant::now();
    while Job::find(&stand.layout)
        .unwrap()
        .is_none_or(|job| job.step != Step::Restarted)
    {
        assert!(
            started.elapsed() < PATIENCE,
            "the helper never waited for the new version"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let after = 1_000_000 + HEALTH_WAIT_MS + 1_000;
    devtab_companion_api::test_clock::write(&stand.dir.join("clock"), &after.to_string()).unwrap();
    let update = update.wait_with_output().unwrap();
    let said = out(&update);
    assert_eq!(update.status.code(), Some(2), "{said}");
    assert!(
        said.contains(&format!(
            "9.0.0 was taken back (not-healthy); {RUNNING} runs again"
        )),
        "{said}"
    );
    assert_eq!(live_version(&stand.layout).as_deref(), Some(RUNNING));
}

/// A version taken back before and installed again by hand, which starts this time: the command says it is installed,
/// and it is not among the versions taken back any more.
#[test]
fn a_version_taken_back_before_is_installed_again() {
    let stand = Stand::new("again-ok", &["9.0.0"], true, true);
    stand.taken_back_before("9.0.0");
    stand.starts_the_old_one_first();
    stand.start();
    let mut update = stand
        .command(&["update", "--yes"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    stand.the_old_one_answered(&mut update);
    let update = update.wait_with_output().unwrap();
    let said = out(&update);
    assert_eq!(update.status.code(), Some(0), "{said}");
    assert!(
        said.contains("DevTab.Dev companion 9.0.0 is installed and running"),
        "{said}"
    );
    // The helper writes the state once it saw the new version too.
    let started = Instant::now();
    while stand.state().highest_installed.is_none() {
        assert!(
            started.elapsed() < PATIENCE,
            "the helper never said it is installed"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(stand.state().refused_versions.is_empty());
    let status = stand.devtab(&["update", "status"]);
    assert!(!out(&status).contains("taken back"), "{}", out(&status));
}

/// The new version runs, and the command that looks for the menu bar program never ends: it is ended at its limit, the
/// version stays installed, and the helper comes to its end and lets go of its lock, which the next update needs. Red by
/// a command that is waited for without a limit.
#[test]
fn a_menu_bar_program_that_hangs_does_not_hold_the_helper() {
    let stand = Stand::new("tray-hangs", &["9.0.0"], true, true);
    stand.the_tray_hangs();
    stand.start();
    let update = stand.devtab(&["update", "--yes"]);
    assert_eq!(update.status.code(), Some(0), "{}", out(&update));
    let wait = |what: &str, until: &dyn Fn() -> bool| {
        let started = Instant::now();
        while !until() {
            assert!(
                started.elapsed() < PATIENCE,
                "{what}: {}",
                std::fs::read_to_string(stand.dir.join("devtabd.out")).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    wait("the tray was never looked for", &|| {
        std::fs::read_to_string(stand.dir.join("tray")).is_ok_and(|pid| pid.ends_with('\n'))
    });
    assert!(helper_running(&stand.layout));
    let after = 1_000_000 + COMMAND_WAIT_MS + 1_000;
    devtab_companion_api::test_clock::write(&stand.dir.join("clock"), &after.to_string()).unwrap();
    wait("the helper never ended", &|| !helper_running(&stand.layout));
    let log = std::fs::read_to_string(stand.dir.join("devtabd.out")).unwrap();
    assert!(
        log.contains("did not end in 120 seconds and was ended"),
        "{log}"
    );
    assert!(log.contains("9.0.0 is installed"), "{log}");
    assert_eq!(live_version(&stand.layout).as_deref(), Some("9.0.0"));
    assert_eq!(Job::find(&stand.layout).unwrap(), None);
    let state = stand.state();
    assert_eq!(
        state.highest_installed.map(|v| v.to_string()).as_deref(),
        Some("9.0.0")
    );
    assert!(state.refused_versions.is_empty());
}
