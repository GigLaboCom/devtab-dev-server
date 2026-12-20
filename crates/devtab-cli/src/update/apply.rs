//! `devtab update apply <version>`: the helper of an update (`devtab_update::install::apply`), started by the
//! supervisor apart from itself when it leaves to be updated. Its seams are the command line's own: the service
//! manager as `devtab start` asks it (`run_service`), the supervisor's `status` on `admin.sock`, the menu bar program
//! as `devtab menubar on` starts it, the "Open With" helpers as `devtab init` renews them (`integrate-refresh`).
//!
//! What it says goes to stderr: the supervisor's log on macOS (the helper inherits it), the journal of the user's
//! systemd on Linux, nothing on Windows.

use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use devtab_companion_api::LAUNCHD_LABEL;
use devtab_companion_api::admin::{AdminRequest, Status};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::platform::ServiceAction;
use devtab_update::Version;
use devtab_update::install::apply::{
    self, Answer, Applied, ApplyError, Asked, Seams, Service, Supervisor, SystemClock,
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
    let world = Companion {
        layout,
        looks: std::cell::Cell::new(0),
    };
    let clock = SystemClock::new();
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
    looks: std::cell::Cell<u32>,
}

impl Service for Companion<'_> {
    fn restart_companion(&self) -> Result<(), String> {
        let uid = crate::run::uid(self.layout).ok_or("the user's id is not known")?;
        match crate::run::run_service(uid, ServiceAction::Restart, LAUNCHD_LABEL, Path::new("")) {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!(
                "{} did not start the companion again",
                devtab_companion_api::platform::SERVICE_TOOL
            )),
            Err(crate::run::Fail(_, why)) => Err(why),
        }
    }

    fn restart_menu_bar(&self) {
        crate::run::restart_menu_bar(self.layout);
    }

    fn refresh_helpers(&self) {
        crate::run::refresh_helpers(self.layout);
    }
}

impl Supervisor for Companion<'_> {
    fn ask(&self) -> Asked {
        self.looks.set(self.looks.get() + 1);
        ask_within(self.layout, Duration::from_millis(apply::ASK_WAIT_MS))
    }
}

/// Asks the supervisor for its `status` and takes no longer than `limit` for all of it. The question runs on a thread
/// of its own that is left behind when the time is over: a limit on the socket would hold for one read only (an
/// answer that comes byte by byte passes it), not for the connection, and not in the same way on every system. The
/// helper asks every few seconds for two minutes at most and then ends, and the threads end with it.
pub fn ask_within(layout: &Layout, limit: Duration) -> Asked {
    let (tell, told) = mpsc::sync_channel(1);
    let asked = layout.clone();
    let asking = std::thread::Builder::new()
        .name("ask".into())
        .spawn(move || {
            let _ = tell.send(crate::run::admin(&asked, &AdminRequest::Status));
        });
    if asking.is_err() {
        return Asked::Silent;
    }
    match told.recv_timeout(limit) {
        Ok(Ok(status)) => {
            serde_json::from_value::<Status>(status).map_or(Asked::Nobody, |status| {
                Asked::Answered(Answer {
                    version: status.companion,
                    pid: status.pid,
                    server_running: status.server_state == "running",
                })
            })
        }
        Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => Asked::Nobody,
        Err(RecvTimeoutError::Timeout) => Asked::Silent,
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
