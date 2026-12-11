//! The installation of a verified version: from "its archive lies in `<state>/updates/<version>/`" to "the new version
//! runs and answers, or the old one is back" (spec §3 steps 7–8, §4.1–§4.4; on Windows the mechanism of §4.3's second
//! sentence, the owner's decision of 2026-12-11 that all three systems install themselves).
//!
//! 1. [`may_install`]: what never installs (§4.4) — a development build, a program that does not run from the
//!    state folder's `bin` (a package manager's, `cargo run`), a state folder that cannot be written, a supervisor no
//!    service manager started, and on macOS a program no Developer ID team signed.
//! 2. [`prepare::prepare`] (the supervisor, in the background): the archive unpacked with its checks
//!    ([`unpack`]) into `versions/<version>/`, then the system's checks (step 8): `devtabd --version` and
//!    `devtab --version` are the statement's version; on macOS every Mach-O is signed by the running program's own
//!    team with the hardened runtime. The version is then ready.
//! 3. [`apply::hand_over`] (the supervisor, at the quiet moment): the job written (`updates/<version>/job.json`), the
//!    helper `devtab update apply <version>` started apart ([`sys::launch_detached`]); the supervisor leaves with
//!    [`EXIT_RESTART_FOR_UPDATE`].
//! 4. [`apply::apply`] (the helper): it waits for that supervisor to be gone, checks the archive's sha256 again, keeps
//!    the small state files ([`state_before`]), swaps `bin` ([`swap`]: the exchange of two folders on macOS and Linux,
//!    a link switched where the file system cannot, program by program on Windows), restarts the service and waits
//!    up to 120 seconds for the new version to answer with its server running. Healthy: the highest installed
//!    version rises, the menu bar program and the "Open With" helpers are renewed, the kept files and the leftovers
//!    of older updates go. Not healthy: the swap goes back, the kept files are put back, the service starts again,
//!    the version is refused from then on (`refused_versions`).
//! 5. [`apply::recover`] (the supervisor, at every start): what a helper that died left — finished one way or the
//!    other, never a state folder without a working `bin`.
//!
//! Every step's seam is a trait the callers fill ([`prepare::SystemCheck`], [`apply::Service`],
//! [`apply::Supervisor`], [`apply::Clock`], [`apply::Launch`]); what depends on the system is [`sys`].

use std::path::Path;

use devtab_companion_api::layout::Layout;

use crate::build_input;

pub mod apply;
pub mod job;
pub mod prepare;
pub mod state_before;
pub mod swap;
pub mod sys;
pub mod unpack;

/// The supervisor's exit code when it leaves for its helper's update: non-zero, so that a service manager that starts
/// it again on a failure does (the old program, until the helper's restart takes the new one).
pub const EXIT_RESTART_FOR_UPDATE: u8 = 75;

/// A debug build's stand-in for `DEVTAB_RELEASE`: `1` makes it act as a release build, for the tests that run the real
/// helper. A release build never reads it.
pub const TEST_RELEASE_VARIABLE: &str = "DEVTAB_UPDATE_TEST_RELEASE";

/// What kind of build this program is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Build {
    /// The release workflow's (`DEVTAB_RELEASE=1`).
    Release,
    /// Any other: `packaging/install-dev.*`, `cargo run`, the tests.
    Development,
}

impl Build {
    /// This program's, with the stand-in read from this process's environment.
    pub fn this() -> Build {
        Build::with_stand_in(std::env::var_os(TEST_RELEASE_VARIABLE).as_deref())
    }

    /// This program's, `stand_in` being the value of [`TEST_RELEASE_VARIABLE`] as the caller read it (the
    /// supervisor reads the environment it was started with, not the one it made for its server).
    pub fn with_stand_in(stand_in: Option<&std::ffi::OsStr>) -> Build {
        if Build::released() || Build::stands_in(stand_in) {
            Build::Release
        } else {
            Build::Development
        }
    }

    /// Whether the release workflow built this program (`DEVTAB_RELEASE=1`).
    pub fn released() -> bool {
        option_env!("DEVTAB_RELEASE").is_some_and(|value| build_input::release(value) == Ok(true))
    }

    /// Whether a debug build stands in for a release build: `stand_in` is `1`. It stands in for the release's
    /// signature too: on macOS the tests' programs carry no team, so none is required of them
    /// ([`Team::NotNeeded`]). A release build never does.
    pub fn stands_in(stand_in: Option<&std::ffi::OsStr>) -> bool {
        cfg!(debug_assertions) && stand_in.is_some_and(|value| value == "1")
    }
}

/// Whose signature the programs must carry, on macOS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Team {
    /// Linux and Windows: the statement's signature is the only one.
    NotNeeded,
    /// The running program's team: every new program must be signed by it.
    Of(String),
    /// macOS, and the running program is signed by no team.
    None,
}

/// Why this installation never installs an update itself (spec §4.4). Each is said, never worked around: the check
/// still tells what it found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NeverInstalls {
    /// Not the release workflow's build.
    Development,
    /// The program does not run from the state folder's `bin`: a package manager's installation, `cargo run`.
    NotThisInstall,
    /// The state folder or its `bin` cannot be written.
    NotWritable,
    /// The supervisor was started by hand, not by launchd, `systemd --user` or the Task Scheduler: there is nothing
    /// to start the new one (§4.2: only the notice and the command).
    NoServiceManager,
    /// macOS: the running program is signed by no team, so no new program can be held to one.
    NotSigned,
}

impl NeverInstalls {
    /// The word of the journal and the status.
    pub fn code(&self) -> &'static str {
        match self {
            NeverInstalls::Development => "development",
            NeverInstalls::NotThisInstall => "not-this-install",
            NeverInstalls::NotWritable => "not-writable",
            NeverInstalls::NoServiceManager => "no-service-manager",
            NeverInstalls::NotSigned => "not-signed",
        }
    }
}

impl std::fmt::Display for NeverInstalls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NeverInstalls::Development => "a development build never installs an update",
            NeverInstalls::NotThisInstall => {
                "this program does not run from the companion's own bin folder"
            }
            NeverInstalls::NotWritable => "the companion's folder cannot be written",
            NeverInstalls::NoServiceManager => {
                "the companion was not started by the service manager"
            }
            NeverInstalls::NotSigned => "this program is signed by no Apple team",
        })
    }
}

/// What decides whether this installation installs an update itself.
#[derive(Debug, Clone)]
pub struct Situation<'a> {
    pub layout: &'a Layout,
    pub build: Build,
    /// The running program (`std::env::current_exe`).
    pub program: &'a Path,
    /// Whether the service manager started the supervisor (`status.startedBy`).
    pub service_manager: bool,
    pub team: Team,
}

/// Whether this installation may install an update itself, or the first reason it never does.
pub fn may_install(situation: &Situation<'_>) -> Result<(), NeverInstalls> {
    if situation.build != Build::Release {
        return Err(NeverInstalls::Development);
    }
    if !runs_from(situation.program, &situation.layout.bin()) {
        return Err(NeverInstalls::NotThisInstall);
    }
    if !situation.service_manager {
        return Err(NeverInstalls::NoServiceManager);
    }
    if situation.team == Team::None {
        return Err(NeverInstalls::NotSigned);
    }
    if !writable(&situation.layout.root) || !writable(&situation.layout.bin()) {
        return Err(NeverInstalls::NotWritable);
    }
    Ok(())
}

/// Whether `program` is a file directly in `folder` (both as the system resolves them: `bin` may be a link).
pub(crate) fn runs_from(program: &Path, folder: &Path) -> bool {
    let canonical = devtab_companion_api::platform::canonicalize;
    match (program.parent().map(canonical), canonical(folder)) {
        (Some(Ok(parent)), Ok(folder)) => parent == folder,
        _ => false,
    }
}

/// Whether a file can be made in `dir` now (made and removed again).
pub(crate) fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".devtab-write-check-{}", std::process::id()));
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    let _ = std::fs::remove_file(&probe);
    made
}

#[cfg(test)]
mod tests;
