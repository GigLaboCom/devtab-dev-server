//! The real helper, `devtab update apply`, end to end in a temporary home: the debug build of `devtab` in the state
//! folder's `bin` (a stand-in `devtabd` beside it), version 0.2.0 prepared and handed over, a stand-in service manager on
//! `PATH` that records what it is asked, and the test's clock in a file (`DEVTAB_TEST_CLOCK`). No companion answers on
//! `admin.sock`, so the new version never does: once the helper has restarted the service and waits, the test moves
//! the clock past the 120 seconds (`HEALTH_WAIT_MS`), and the helper must take the update back — for real, on this
//! machine's file system. The same when the new version takes the connection and then says nothing.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use devtab_companion_api::layout::{ADMIN_SOCKET, Layout};
use devtab_update::install::job::{Job, Step};
use devtab_update::install::swap::{VERSION_MARKER, live_version};
use devtab_update::install::{Team, prepare, unpack};
use devtab_update::state::UpdateState;
use devtab_update::testing::install::{FakeChecks, archive, offer_of, program, release_entries};
use devtab_update::{Platform, Version};

/// A guard against a hang only, never the check (AGENTS.md: `PATIENCE`).
const PATIENCE: Duration = Duration::from_secs(120);

fn home(label: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.state/test-tmp")
        .join(format!("cli-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn executable(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// 0.1.0 installed in `layout`: the real devtab (the helper), a stand-in devtabd, the marker of an earlier update.
fn installed(layout: &Layout) {
    let bin = layout.bin();
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_devtab"), bin.join("devtab")).unwrap();
    executable(
        &bin.join("devtabd"),
        &String::from_utf8(program("devtabd", "0.1.0")).unwrap(),
    );
    std::fs::write(bin.join(VERSION_MARKER), "0.1.0\n").unwrap();
}

/// 0.2.0 downloaded, prepared and handed over by a supervisor that has gone.
fn handed_over(layout: &Layout) -> Version {
    let platform = Platform::LinuxX64;
    let bytes = archive(&release_entries("0.2.0", platform), platform);
    let offer = offer_of("0.2.0", platform, &bytes);
    let path = devtab_update::download::place(&layout.root, &offer);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    prepare::prepare(
        layout,
        &offer,
        &path,
        &Team::NotNeeded,
        &FakeChecks::default(),
        unpack::Limits::default(),
    )
    .unwrap();
    let version = Version::new(0, 2, 0);
    Job {
        version: version.clone(),
        from: Version::new(0, 1, 0),
        file: offer.file().to_owned(),
        sha256: offer.statement.sha256.clone(),
        supervisor_pid: 1,
        step: Step::HandedOver,
        mode: None,
        replaced: Vec::new(),
        added: Vec::new(),
    }
    .write(layout)
    .unwrap();
    version
}

/// The stand-in service manager in `tools`: records its arguments in `log`; no agent is loaded (`print` and
/// `is-enabled` fail).
fn stand_in_service(tools: &Path, log: &Path) {
    std::fs::create_dir_all(tools).unwrap();
    executable(
        &tools.join(devtab_companion_api::platform::SERVICE_TOOL),
        &format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\ncase \"$1 $2\" in print*|*is-enabled*) exit 1 ;; esac\nexit 0\n",
            log.display()
        ),
    );
}

/// The helper, `devtab update apply 0.2.0`, on the test's clock.
fn start_helper(dir: &Path, layout: &Layout, tools: &Path, clock: &Path) -> Child {
    Command::new(layout.bin().join("devtab"))
        .args(["update", "apply", "0.2.0"])
        .env("HOME", dir)
        .env("PATH", format!("{}:/usr/bin:/bin", tools.display()))
        .env(devtab_update::install::TEST_RELEASE_VARIABLE, "1")
        .env(devtab_companion_api::test_clock::VAR, clock)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn said(helper: &mut Child) -> String {
    let mut err = String::new();
    std::io::Read::read_to_string(helper.stderr.as_mut().unwrap(), &mut err).unwrap();
    err
}

/// The helper put the new version in place, restarted the service and waits for an answer.
fn wait_for_restarted(layout: &Layout, version: &Version, helper: &mut Child) {
    let started = Instant::now();
    loop {
        let step = Job::read(layout, version)
            .ok()
            .flatten()
            .map(|job| job.step);
        if step == Some(Step::Restarted) {
            return;
        }
        if let Some(status) = helper.try_wait().unwrap() {
            panic!(
                "the helper ended before it waited: {status}: {}",
                said(helper)
            );
        }
        assert!(
            started.elapsed() < PATIENCE,
            "the helper never reached its wait"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// How the helper ended, and what it said.
fn ended(mut helper: Child) -> (ExitStatus, String) {
    let started = Instant::now();
    loop {
        if let Some(status) = helper.try_wait().unwrap() {
            let err = said(&mut helper);
            return (status, err);
        }
        if started.elapsed() > PATIENCE {
            let _ = helper.kill();
            let _ = helper.wait();
            panic!("the helper did not end");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_helper_takes_back_a_version_that_never_answers() {
    let dir = home("update-apply");
    let layout = Layout::for_home(&dir);
    installed(&layout);
    let bin = layout.bin();
    let version = handed_over(&layout);
    let tools = dir.join("tools");
    let log = dir.join("service.log");
    stand_in_service(&tools, &log);
    let clock = dir.join("clock");
    std::fs::write(&clock, "1000000").unwrap();

    // It swapped, restarted the service and waits: the new version is live in bin.
    let mut helper = start_helper(&dir, &layout, &tools, &clock);
    wait_for_restarted(&layout, &version, &mut helper);
    assert_eq!(live_version(&layout).as_deref(), Some("0.2.0"));
    assert_eq!(
        std::fs::read_to_string(layout.bin_previous().join("devtabd")).unwrap(),
        "#!/bin/sh\necho 'devtabd 0.1.0'\n"
    );

    // The health wait passes on its clock, and nothing answered.
    let after = 1_000_000 + devtab_update::install::apply::HEALTH_WAIT_MS + 1_000;
    devtab_companion_api::test_clock::write(&clock, &after.to_string()).unwrap();
    let (status, err) = ended(helper);
    assert_eq!(status.code(), Some(1), "{err}");
    assert!(err.contains("0.2.0 was taken back (not-healthy)"), "{err}");

    // The old bin is back and works; the version is refused at that time; nothing of it is left.
    assert_eq!(live_version(&layout).as_deref(), Some("0.1.0"));
    assert!(bin.join("devtab").is_file());
    let state = UpdateState::read(&layout.root).unwrap();
    assert_eq!(state.refused_versions.len(), 1);
    assert_eq!(state.refused_versions[0].version, version);
    assert_eq!(state.refused_versions[0].reason, "not-healthy");
    assert_eq!(state.refused_versions[0].at_ms, after);
    assert!(!layout.versions().join("0.2.0").exists());
    assert!(!layout.updates().join("0.2.0").exists());

    // The service manager was asked to restart the companion twice: the new version, then the old one again.
    let asked = std::fs::read_to_string(&log).unwrap();
    let restarts = asked
        .lines()
        .filter(|line| {
            line.contains("dev.devtab.companion")
                && (line.contains("kickstart -k") || line.contains("restart"))
        })
        .count();
    assert_eq!(restarts, 2, "{asked}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The new version takes the connection on `admin.sock` and then says nothing (it hangs): that is no answer, and the
/// update is taken back as when none listens. Red by a question that waits for its answer without a limit.
#[test]
fn the_helper_takes_back_a_version_that_takes_the_question_and_says_nothing() {
    let dir = home("update-silent");
    let layout = Layout::for_home(&dir);
    installed(&layout);
    let version = handed_over(&layout);
    let tools = dir.join("tools");
    stand_in_service(&tools, &dir.join("service.log"));
    let clock = dir.join("clock");
    devtab_companion_api::test_clock::write(&clock, "1000000").unwrap();

    let mut helper = start_helper(&dir, &layout, &tools, &clock);
    wait_for_restarted(&layout, &version, &mut helper);
    // Bound by its name inside its folder: a socket's path is short. Nothing else here uses the current folder.
    std::fs::create_dir_all(layout.run()).unwrap();
    std::env::set_current_dir(layout.run()).unwrap();
    let silent = std::os::unix::net::UnixListener::bind(ADMIN_SOCKET).unwrap();
    silent.set_nonblocking(true).unwrap();
    let started = Instant::now();
    let _asked = loop {
        match silent.accept() {
            Ok((asked, _)) => break asked,
            Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::WouldBlock, "{e}"),
        }
        assert!(started.elapsed() < PATIENCE, "the helper never asked");
        std::thread::sleep(Duration::from_millis(20));
    };

    // The helper has asked and has no answer; the health wait passes on its clock.
    let after = 1_000_000 + devtab_update::install::apply::HEALTH_WAIT_MS + 1_000;
    devtab_companion_api::test_clock::write(&clock, &after.to_string()).unwrap();
    let (status, err) = ended(helper);
    assert_eq!(status.code(), Some(1), "{err}");
    assert!(err.contains("0.2.0 was taken back (not-healthy)"), "{err}");
    assert_eq!(live_version(&layout).as_deref(), Some("0.1.0"));
    let state = UpdateState::read(&layout.root).unwrap();
    assert_eq!(state.refused_versions.len(), 1);
    assert_eq!(state.refused_versions[0].reason, "not-healthy");
    let _ = std::fs::remove_dir_all(&dir);
}
