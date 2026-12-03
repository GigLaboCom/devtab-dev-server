//! When the supervisor is not running (S15): the relay never starts `devtabd` itself — that process would inherit
//! Chrome's environment and, likely, its privacy attribution. It asks the service manager to start the registered
//! agent (macOS: `launchctl kickstart gui/<uid>/dev.devtab.companion`; Linux: `systemctl --user start
//! dev.devtab.companion.service`; Windows: `schtasks /run /tn \DevTab.Dev\dev.devtab.companion`, without a console
//! window), at most once in 10 seconds (of the test clock in a debug build that is given one), and waits for the
//! socket.
//! The helper of "Open With" (`devtab-open`) reaches the supervisor the same way, with [`connect`].

use devtab_companion_api::LAUNCHD_LABEL;
use devtab_companion_api::layout::{Layout, connect_in};
use devtab_companion_api::platform::net::UnixStream;
use devtab_companion_api::test_clock;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Asks at most once in this many seconds.
pub const KICKSTART_EVERY_S: u64 = 10;

/// The service manager's program to run: `/bin/launchctl` or `/usr/bin/systemctl` (`platform::SERVICE_MANAGER`);
/// debug builds (tests) may name another with `DEVTAB_LAUNCHCTL`.
pub fn launchctl() -> PathBuf {
    if cfg!(debug_assertions)
        && let Some(p) = std::env::var_os("DEVTAB_LAUNCHCTL")
    {
        return PathBuf::from(p);
    }
    PathBuf::from(devtab_companion_api::platform::SERVICE_MANAGER)
}

/// The time in seconds: the system clock's, or in a debug build the test clock's that `DEVTAB_TEST_CLOCK` names
/// (`devtab_companion_api::test_clock`).
fn now_s() -> u64 {
    test_clock::file_of(std::env::var_os(test_clock::VAR))
        .map_or_else(test_clock::system_ms, |path| test_clock::read(&path))
        / 1000
}

/// Whether a kickstart is allowed now, given the time of the last one.
pub fn may_kickstart(last_s: Option<u64>, now_s: u64) -> bool {
    last_s.is_none_or(|last| now_s.saturating_sub(last) >= KICKSTART_EVERY_S)
}

/// Asks the service manager to start the agent (if the rate allows); true when its program was run.
pub fn kickstart(layout: &Layout) -> bool {
    let stamp = layout.kickstart_stamp();
    let last = std::fs::read_to_string(&stamp)
        .ok()
        .and_then(|t| t.trim().parse().ok());
    let now = now_s();
    if !may_kickstart(last, now) {
        return false;
    }
    if std::fs::create_dir_all(layout.run()).is_ok() {
        let _ = std::fs::write(&stamp, now.to_string());
    }
    // Started on purpose: a stop the person asked for is over (on Windows the file keeps the task's repetition from
    // starting the supervisor).
    let _ = std::fs::remove_file(layout.stop_marker());
    // The user is the owner of the home folder (the relay runs as that user).
    let Some(uid) = devtab_companion_api::platform::user_id(&layout.home) else {
        return false;
    };
    let commands = devtab_companion_api::platform::service_commands(
        devtab_companion_api::platform::ServiceAction::Start,
        LAUNCHD_LABEL,
        uid,
        "",
    );
    commands.iter().all(|args| {
        let mut command = std::process::Command::new(launchctl());
        command
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        user_manager_reachable(&mut command, uid);
        no_window(&mut command);
        command.status().is_ok()
    })
}

/// Windows: `schtasks.exe` is a program of the console subsystem. Started by the helper of "Open With", a program of
/// the Windows subsystem with no console to share, it would open a console window of its own for a moment; it gets
/// none (`CREATE_NO_WINDOW`). (The relay runs in the hidden console the browser gives it, which this changes nothing
/// for.)
#[cfg(windows)]
fn no_window(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt as _;
    /// `CREATE_NO_WINDOW`, from the Windows API's process creation flags.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

/// Elsewhere the service manager's program opens no window.
#[cfg(not(windows))]
fn no_window(_command: &mut std::process::Command) {}

/// `systemctl --user` finds the person's service manager through `XDG_RUNTIME_DIR`, which a browser started outside
/// the session (rare) may not pass on: then the session's usual folder, `/run/user/<uid>`, is given.
#[cfg(target_os = "linux")]
fn user_manager_reachable(command: &mut std::process::Command, uid: u32) {
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        let dir = PathBuf::from(format!("/run/user/{uid}"));
        if dir.is_dir() {
            command.env("XDG_RUNTIME_DIR", dir);
        }
    }
}

/// launchd needs nothing more.
#[cfg(not(target_os = "linux"))]
fn user_manager_reachable(_command: &mut std::process::Command, _uid: u32) {}

/// How long to wait for the socket after a kickstart.
pub const WAIT: Duration = Duration::from_secs(5);

/// Connects to the supervisor's socket `name` in `run/`; when it is not there, asks the service manager to start the
/// supervisor
/// ([`kickstart`]) and waits up to [`WAIT`] for it. Changes the working directory (`layout::connect_in`): for
/// single-threaded processes.
pub fn connect(layout: &Layout, name: &str) -> Option<UnixStream> {
    if let Ok(s) = connect_in(&layout.run(), name) {
        return Some(s);
    }
    kickstart(layout);
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
        if let Ok(s) = connect_in(&layout.run(), name) {
            return Some(s);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kickstarts_are_at_most_one_in_ten_seconds() {
        assert!(may_kickstart(None, 100));
        assert!(!may_kickstart(Some(95), 100));
        assert!(may_kickstart(Some(90), 100));
    }
}
