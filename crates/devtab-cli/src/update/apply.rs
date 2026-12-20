//! `devtab update apply <version>`: the helper of an update (`devtab_update::install::apply`), started by the
//! supervisor apart from itself when it leaves to be updated. Its seams are the command line's own: the service
//! manager as `devtab start` asks it (`run_service`), the supervisor's `status` on `admin.sock`, the menu bar program
//! as `devtab menubar on` starts it, the "Open With" helpers as `devtab init` renews them (`integrate-refresh`). Unlike
//! those commands the helper waits for none of them without a limit: it holds the lock the next update needs, and the
//! way back to the version before goes through it.
//!
//! What it says goes to stderr: the supervisor's log on macOS (the helper inherits it), the journal of the user's
//! systemd on Linux, nothing on Windows.

use std::io;
use std::path::Path;
use std::process::{Command, ExitCode, ExitStatus};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use devtab_companion_api::LAUNCHD_LABEL;
use devtab_companion_api::admin::{AdminRequest, Status};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::platform::ServiceAction;
use devtab_update::Version;
use devtab_update::install::apply::{
    self, Answer, Applied, ApplyError, Asked, Clock, Seams, Service, Supervisor, SystemClock,
};
use devtab_update::install::{Build, NeverInstalls, swap, sys};

use crate::run::{EXIT_FAILED, EXIT_USAGE};

/// `devtab update apply <version>`.
pub(crate) fn apply_command(layout: &Layout, version: &str) -> ExitCode {
    let refuse = |why: &dyn std::fmt::Display| {
        eprintln!("devtab update apply: {why}; nothing changed");
        ExitCode::from(EXIT_USAGE)
    };
    let Ok(version) = Version::parse(version) else {
        return refuse(&format!("{version} is not a version"));
    };
    if Build::this() != Build::Release {
        return refuse(&NeverInstalls::Development);
    }
    // The helper runs from the companion's own bin folder, or from its copy beside the download where a running
    // program's file cannot be replaced (Windows).
    let ours = std::env::current_exe().is_ok_and(|program| {
        program == apply::helper_program(layout, &version)
            || program
                .parent()
                .is_some_and(|folder| same(folder, &layout.bin()))
    });
    if !ours {
        return refuse(&NeverInstalls::NotThisInstall);
    }
    let clock = SystemClock::new();
    let world = Companion {
        layout,
        clock: &clock,
        looks: std::cell::Cell::new(0),
    };
    let seams = Seams {
        service: &world,
        supervisor: &world,
        clock: &clock,
        folders: &swap::System,
    };
    match apply::apply(layout, &version, sys::swap_mode(), &seams, &mut |_| false) {
        Ok(Applied::Installed { version }) => {
            eprintln!(
                "devtab update apply: {version} is installed (the companion was asked {} times)",
                world.looks.get()
            );
            ExitCode::SUCCESS
        }
        Ok(Applied::RolledBack { version, reason }) => {
            eprintln!(
                "devtab update apply: {version} was taken back ({}); the version before runs",
                reason.code()
            );
            ExitCode::from(EXIT_FAILED)
        }
        Err(error @ (ApplyError::Job(_) | ApplyError::Stopped(_))) => {
            eprintln!("devtab update apply: {error}");
            ExitCode::from(EXIT_FAILED)
        }
        Err(error) => refuse(&error),
    }
}

/// Whether two folders are the same as the system resolves them (`bin` may be a link).
fn same(a: &Path, b: &Path) -> bool {
    let canonical = devtab_companion_api::platform::canonicalize;
    matches!((canonical(a), canonical(b)), (Ok(a), Ok(b)) if a == b)
}

/// The companion around the helper; how many times it was asked (said when the update is installed: what a start
/// cost, in looks of [`apply::POLL_MS`]).
struct Companion<'a> {
    layout: &'a Layout,
    clock: &'a dyn Clock,
    looks: std::cell::Cell<u32>,
}

impl Companion<'_> {
    /// Runs another program within [`apply::COMMAND_WAIT_MS`] and says so when it had to be ended.
    fn run(&self, command: &mut Command) -> io::Result<ExitStatus> {
        status_within(command, self.clock, apply::COMMAND_WAIT_MS).inspect_err(|e| {
            if e.kind() == io::ErrorKind::TimedOut {
                eprintln!(
                    "devtab update apply: {} {e}",
                    Path::new(command.get_program()).display()
                );
            }
        })
    }
}

impl Service for Companion<'_> {
    fn restart_companion(&self) -> Result<(), String> {
        let uid = crate::run::uid(self.layout).ok_or("the user's id is not known")?;
        match crate::run::run_service_by(
            uid,
            ServiceAction::Restart,
            LAUNCHD_LABEL,
            Path::new(""),
            &|command| self.run(command),
        ) {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!(
                "{} did not start the companion again",
                devtab_companion_api::platform::SERVICE_TOOL
            )),
            Err(crate::run::Fail(_, why)) => Err(why),
        }
    }

    fn restart_menu_bar(&self) {
        crate::run::restart_menu_bar(self.layout, &|command| self.run(command));
    }

    fn refresh_helpers(&self) {
        let limit = apply::COMMAND_WAIT_MS;
        match answer_within(
            self.layout,
            &AdminRequest::IntegrateRefresh,
            self.clock,
            limit,
        ) {
            Some(answer) => crate::run::say_refreshed(answer),
            None => eprintln!(
                "devtab update apply: the helpers of `devtab integrate` were not compared: the companion did not \
                 answer in {} seconds",
                limit / 1000
            ),
        }
    }
}

impl Supervisor for Companion<'_> {
    fn ask(&self) -> Asked {
        self.looks.set(self.looks.get() + 1);
        ask_within(self.layout, self.clock, apply::ASK_WAIT_MS)
    }
}

/// How often a command that runs, or an answer that is due, is looked for.
const LOOK_MS: u64 = 20;

/// Runs `command` and waits for its end for at most `limit_ms` on `clock`. One that takes longer is ended, that process
/// and no other, and the error is of the kind `TimedOut`.
pub fn status_within(
    command: &mut Command,
    clock: &dyn Clock,
    limit_ms: u64,
) -> io::Result<ExitStatus> {
    let deadline = clock.now_ms().saturating_add(limit_ms);
    let mut child = command.spawn()?;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if clock.now_ms() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("did not end in {} seconds and was ended", limit_ms / 1000),
            ));
        }
        clock.pause(LOOK_MS);
    }
}

/// Asks the supervisor for its `status`, for at most `limit_ms` on `clock` ([`answer_within`]).
pub fn ask_within(layout: &Layout, clock: &dyn Clock, limit_ms: u64) -> Asked {
    match answer_within(layout, &AdminRequest::Status, clock, limit_ms) {
        None => Asked::Silent,
        Some(Err(_)) => Asked::Nobody,
        Some(Ok(status)) => {
            serde_json::from_value::<Status>(status).map_or(Asked::Nobody, |status| {
                Asked::Answered(Answer {
                    version: status.companion,
                    pid: status.pid,
                    server_running: status.server_state == "running",
                })
            })
        }
    }
}

/// Asks the supervisor `request` and takes at most `limit_ms` on `clock` for all of it; `None` when it did not answer
/// by then. The question runs on a thread of its own that is left behind when the time is over: a limit on the socket
/// would hold for one read only (an answer that comes byte by byte passes it), not for the connection, and not in the
/// same way on every system. The helper asks for a few minutes at most and then ends, and the threads end with it.
fn answer_within(
    layout: &Layout,
    request: &AdminRequest,
    clock: &dyn Clock,
    limit_ms: u64,
) -> Option<Result<serde_json::Value, crate::run::Fail>> {
    let deadline = clock.now_ms().saturating_add(limit_ms);
    let (tell, told) = mpsc::sync_channel(1);
    let (asked, request) = (layout.clone(), request.clone());
    std::thread::Builder::new()
        .name("ask".into())
        .spawn(move || {
            let _ = tell.send(crate::run::admin(&asked, &request));
        })
        .ok()?;
    loop {
        match told.recv_timeout(Duration::from_millis(LOOK_MS)) {
            Ok(answer) => return Some(answer),
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) if clock.now_ms() >= deadline => return None,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests' build is not a release: the helper refuses before it reads anything.
    #[test]
    fn a_development_build_refuses_to_apply() {
        // A home that is never made: nothing is read or written.
        let home =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.state/test-tmp/update-apply-none");
        let layout = Layout::for_home(&home);
        assert_eq!(apply_command(&layout, "0.2.0"), ExitCode::from(EXIT_USAGE));
        assert_eq!(
            apply_command(&layout, "not a version"),
            ExitCode::from(EXIT_USAGE)
        );
        assert!(!layout.root.exists());
    }
}
