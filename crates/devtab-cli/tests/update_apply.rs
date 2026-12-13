//! The real helper, `devtab update apply`, end to end in a temporary home: the debug build of `devtab` in the state
//! folder's `bin` (a stand-in `devtabd` beside it), version 0.2.0 prepared and handed over, a stand-in service manager on
//! `PATH` that records what it is asked, and the test's clock in a file (`DEVTAB_TEST_CLOCK`). No companion answers on
//! `admin.sock`, so the new version never does: once the helper has restarted the service and waits, the test moves
//! the clock past the 120 seconds (`HEALTH_WAIT_MS`), and the helper must take the update back — for real, on this machine's file system.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use devtab_companion_api::layout::Layout;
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

    let mut helper = Command::new(bin.join("devtab"))
        .args(["update", "apply", "0.2.0"])
        .env("HOME", &dir)
        .env("PATH", format!("{}:/usr/bin:/bin", tools.display()))
        .env(devtab_update::install::TEST_RELEASE_VARIABLE, "1")
        .env(devtab_companion_api::test_clock::VAR, &clock)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // It swapped, restarted the service and waits: the new version is live in bin.
    let started = Instant::now();
    loop {
        let step = Job::read(&layout, &version)
            .ok()
            .flatten()
            .map(|job| job.step);
        if step == Some(Step::Restarted) {
            break;
        }
        if let Some(status) = helper.try_wait().unwrap() {
            let mut err = String::new();
            std::io::Read::read_to_string(helper.stderr.as_mut().unwrap(), &mut err).unwrap();
            panic!("the helper ended before it waited: {status}: {err}");
        }
        assert!(
            started.elapsed() < PATIENCE,
            "the helper never reached its wait"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(live_version(&layout).as_deref(), Some("0.2.0"));
    assert_eq!(
        std::fs::read_to_string(layout.bin_previous().join("devtabd")).unwrap(),
        "#!/bin/sh\necho 'devtabd 0.1.0'\n"
    );

    // The health wait passes on its clock, and nothing answered.
    let after = 1_000_000 + devtab_update::install::apply::HEALTH_WAIT_MS + 1_000;
    devtab_companion_api::test_clock::write(&clock, &after.to_string()).unwrap();
    let status = loop {
        if let Some(status) = helper.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > PATIENCE {
            let _ = helper.kill();
            panic!("the helper did not end");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut err = String::new();
    std::io::Read::read_to_string(helper.stderr.as_mut().unwrap(), &mut err).unwrap();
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
