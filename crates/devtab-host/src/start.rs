//! When the supervisor is not running (S15): the relay never starts `devtabd` itself — that process would inherit
//! Chrome's environment and, likely, its privacy attribution. It asks launchd to start the registered agent
//! (`launchctl kickstart gui/<uid>/dev.devtab.companion`), at most once in 10 seconds (of the test clock in a debug
//! build that is given one), and waits for the socket.
//! The helper of "Open With" (`devtab-open`) reaches the supervisor the same way, with [`connect`].

use devtab_companion_api::LAUNCHD_LABEL;
use devtab_companion_api::layout::{Layout, connect_in};
use devtab_companion_api::test_clock;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Asks at most once in this many seconds.
pub const KICKSTART_EVERY_S: u64 = 10;

/// The launchctl to run: `/bin/launchctl` (`platform::SERVICE_MANAGER`); debug builds (tests) may name another with
/// `DEVTAB_LAUNCHCTL`.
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

/// Asks launchd to start the agent (if the rate allows); true when launchctl was run.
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
    // The user is the owner of the home folder (the relay runs as that user).
    let Ok(uid) = std::fs::metadata(&layout.home).map(|m| m.uid()) else {
        return false;
    };
    std::process::Command::new(launchctl())
        .arg("kickstart")
        .arg(format!("gui/{uid}/{LAUNCHD_LABEL}"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok()
}

/// How long to wait for the socket after a kickstart.
pub const WAIT: Duration = Duration::from_secs(5);

/// Connects to the supervisor's socket `name` in `run/`; when it is not there, asks launchd to start the supervisor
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
