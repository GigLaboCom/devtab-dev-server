//! The real helper, `devtab update apply`, end to end in a temporary home: the debug build of `devtab` in the state
//! folder's `bin` (a stand-in `devtabd` beside it), version 0.2.0 prepared and handed over, a stand-in service manager on
//! `PATH` that records what it is asked, and the test's clock in a file (`DEVTAB_TEST_CLOCK`). No companion answers on
//! `admin.sock`, so the new version never does: once the helper has restarted the service and waits, the test moves
//! the clock past the 120 seconds (`HEALTH_WAIT_MS`), and the helper must take the update back — for real, on this
//! machine's file system. The same when the new version takes the connection and then says nothing, and when the
//! service manager's command never ends.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use devtab_companion_api::frames::{read_frame, write_frame};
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
        refused: None,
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

/// A stand-in companion's `admin.sock`, bound by its name inside its folder (a socket's path is short): one test at a
/// time, the current folder is the process's.
fn listen(layout: &Layout) -> UnixListener {
    static FOLDER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = FOLDER.lock().unwrap();
    std::fs::create_dir_all(layout.run()).unwrap();
    std::env::set_current_dir(layout.run()).unwrap();
    let listener = UnixListener::bind(ADMIN_SOCKET).unwrap();
    std::env::set_current_dir(env!("CARGO_MANIFEST_DIR")).unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}

/// The next question on `listener`.
fn accepted(listener: &UnixListener) -> UnixStream {
    let started = Instant::now();
    loop {
        match listener.accept() {
            Ok((asked, _)) => {
                asked.set_nonblocking(false).unwrap();
                return asked;
            }
            Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::WouldBlock, "{e}"),
        }
        assert!(started.elapsed() < PATIENCE, "the helper never asked");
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
    let silent = listen(&layout);
    let _asked = accepted(&silent);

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

/// The commands the stand-in service manager was asked and did not end, by pid, once there are `count`.
fn hung(file: &Path, count: usize, helper: &mut Child) -> Vec<String> {
    let started = Instant::now();
    loop {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        if text.ends_with('\n') && text.lines().count() >= count {
            return text.lines().map(str::to_owned).collect();
        }
        if let Some(status) = helper.try_wait().unwrap() {
            panic!("the helper ended: {status}: {}", said(helper));
        }
        assert!(
            started.elapsed() < PATIENCE,
            "command {count} was never run"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn runs(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success()
}

/// The service manager's restart never ends, neither for the new version nor for the old one again: each is ended at
/// its limit, the version is taken back as one the service manager did not start, and that is written down before the
/// second restart, so that a helper lost in it has nothing left to say. Red by a command that is waited for without a
/// limit, and by a refusal written after the restart.
#[test]
fn a_restart_that_never_ends_is_ended_and_the_version_taken_back() {
    let dir = home("update-restart-hangs");
    let layout = Layout::for_home(&dir);
    installed(&layout);
    let version = handed_over(&layout);
    let tools = dir.join("tools");
    let pids = dir.join("pids");
    std::fs::create_dir_all(&tools).unwrap();
    // The pid stays the program's through `exec`; 10 minutes only so that a failed test leaves nothing for long.
    executable(
        &tools.join(devtab_companion_api::platform::SERVICE_TOOL),
        &format!(
            "#!/bin/sh\necho $$ >> '{}'\nexec sleep 600\n",
            pids.display()
        ),
    );
    let clock = dir.join("clock");
    devtab_companion_api::test_clock::write(&clock, "1000000").unwrap();
    let limit = devtab_update::install::apply::COMMAND_WAIT_MS + 1_000;

    let mut helper = start_helper(&dir, &layout, &tools, &clock);
    let first = hung(&pids, 1, &mut helper);
    assert_eq!(live_version(&layout).as_deref(), Some("0.2.0"));
    let refused_at = 1_000_000 + limit;
    devtab_companion_api::test_clock::write(&clock, &refused_at.to_string()).unwrap();

    // The old version is being started again, and that hangs too: everything else is over.
    let both = hung(&pids, 2, &mut helper);
    assert!(!runs(&first[0]), "the first command still runs");
    assert!(runs(&both[1]), "the second command is waited for");
    assert_eq!(live_version(&layout).as_deref(), Some("0.1.0"));
    assert_eq!(Job::read(&layout, &version).unwrap(), None);
    let refused = UpdateState::read(&layout.root).unwrap();
    assert_eq!(refused.refused_versions.len(), 1);
    assert_eq!(refused.refused_versions[0].version, version);
    assert_eq!(refused.refused_versions[0].reason, "restart-failed");
    assert_eq!(refused.refused_versions[0].at_ms, refused_at);

    devtab_companion_api::test_clock::write(&clock, &(refused_at + limit).to_string()).unwrap();
    let (status, err) = ended(helper);
    assert_eq!(status.code(), Some(1), "{err}");
    assert!(
        err.contains("0.2.0 was taken back (restart-failed)"),
        "{err}"
    );
    assert_eq!(
        err.matches("did not end in 120 seconds and was ended")
            .count(),
        2,
        "{err}"
    );
    assert!(!runs(&both[1]), "the second command still runs");
    assert_eq!(UpdateState::read(&layout.root).unwrap(), refused);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The new version runs and never answers the request to renew the "Open With" helpers: it stays installed, and the
/// helper ends at its limit instead of holding the lock the next update needs. Red by a question without a limit.
#[test]
fn a_version_that_never_renews_open_with_is_installed() {
    let dir = home("update-refresh-hangs");
    let layout = Layout::for_home(&dir);
    installed(&layout);
    let version = handed_over(&layout);
    let tools = dir.join("tools");
    stand_in_service(&tools, &dir.join("service.log"));
    executable(&tools.join("pgrep"), "#!/bin/sh\nexit 1\n");
    let clock = dir.join("clock");
    devtab_companion_api::test_clock::write(&clock, "1000000").unwrap();
    let companion = listen(&layout);
    let helper = start_helper(&dir, &layout, &tools, &clock);

    let _renewing = loop {
        let mut asked = accepted(&companion);
        let question = read_frame(&mut asked, 1 << 20).unwrap().unwrap();
        let question = String::from_utf8(question).unwrap();
        if question.contains("integrate-refresh") {
            break asked;
        }
        assert!(question.contains("status"), "{question}");
        let answer = serde_json::json!({ "outcome": "ok", "result": {
            "companion": version.to_string(), "pid": 4242, "startedBy": "terminal", "serverState": "running",
            "serverVersion": null, "projects": 0, "browserConnections": 0, "problems": [],
        }});
        write_frame(&mut asked, answer.to_string().as_bytes(), 1 << 20).unwrap();
    };
    let after = 1_000_000 + devtab_update::install::apply::COMMAND_WAIT_MS + 1_000;
    devtab_companion_api::test_clock::write(&clock, &after.to_string()).unwrap();
    let (status, err) = ended(helper);
    assert_eq!(status.code(), Some(0), "{err}");
    assert!(
        err.contains("were not compared: the companion did not answer in 120 seconds"),
        "{err}"
    );
    assert!(err.contains("0.2.0 is installed"), "{err}");
    assert_eq!(live_version(&layout).as_deref(), Some("0.2.0"));
    assert_eq!(Job::read(&layout, &version).unwrap(), None);
    let _ = std::fs::remove_dir_all(&dir);
}
