//! What the installation needs of the operating system, behind one boundary (`AGENTS.md`): this file names it,
//! `unix.rs` (macOS and Linux), `macos.rs`, `linux.rs` and `windows.rs` implement it. Nothing outside it names a
//! system's call or tool. No `unsafe`: `rustix` on macOS and Linux, the standard library on Windows.
//!
//! - [`exchange`]: two folders swapped in one step — `renameatx_np(RENAME_SWAP)` on macOS, `renameat2(RENAME_EXCHANGE)`
//!   on Linux; [`Exchange::Unsupported`] where the file system cannot, and always on Windows (whose installation
//!   replaces program by program instead: [`super::swap::Mode::Files`]).
//! - [`symlink`]: the archive's `bin/devtab-git` and the link-switched `bin` of a file system without the exchange.
//! - [`launch_detached`]: the helper, started apart from the supervisor so that it outlives it — its own process group
//!   on macOS (launchd ends a job's process group with it), a transient scope of `systemd --user` on Linux (systemd
//!   ends a unit's whole control group), a detached process out of the Task Scheduler's job on Windows.
//! - [`own_team`] and [`Checks`]: step 8 of §3 — the programs' `--version`, and on macOS their code signature by the
//!   running program's own team with the hardened runtime.
//! - [`swap_mode`]: how this system swaps `bin`.

use std::io;
use std::path::Path;

use super::Team;
use super::prepare::SystemCheck;
use super::swap::Mode;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as imp;
#[cfg(target_os = "macos")]
use macos as imp;
#[cfg(windows)]
use windows as imp;

/// Why two folders were not exchanged.
#[derive(Debug)]
pub enum Exchange {
    /// The file system (or the system) cannot exchange in one step: nothing changed.
    Unsupported,
    /// The exchange failed: nothing changed.
    Failed(io::Error),
}

/// Exchanges the folders (or links) at `a` and `b` in one step: what was at `a` is at `b`, and the other way round.
pub fn exchange(a: &Path, b: &Path) -> Result<(), Exchange> {
    #[cfg(unix)]
    {
        unix::exchange(a, b)
    }
    #[cfg(windows)]
    {
        let _ = (a, b);
        Err(Exchange::Unsupported)
    }
}

/// A symbolic link at `link` to `target` (relative as given).
pub fn symlink(target: &Path, link: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        let _ = (target, link);
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

/// Starts `program` with `args` apart from this process, so that it outlives it and the service manager's end of it.
/// Returns once it is started.
pub fn launch_detached(
    program: &Path,
    args: &[String],
    env: Option<&[(std::ffi::OsString, std::ffi::OsString)]>,
) -> io::Result<()> {
    let mut command = std::process::Command::new(program);
    command.args(args);
    if let Some(env) = env {
        command.env_clear().envs(env.iter().map(|(k, v)| (k, v)));
    }
    imp::launch_detached(command)
}

/// The team whose signature the running program carries: [`Team::Of`] on macOS when it is signed by a Developer ID
/// team, [`Team::None`] when it is not (a development build, an ad-hoc signature); [`Team::NotNeeded`] on Linux and
/// Windows, where the statement's signature is the only one.
pub fn own_team() -> Team {
    imp::own_team()
}

/// Whether the helper runs from a copy of `devtab` in `updates/<version>/` rather than from `bin/devtab`: on Windows,
/// where the running program's file could not take its new version's place.
pub const HELPER_COPIED: bool = cfg!(windows);

/// How this system swaps `bin`: the exchange on macOS and Linux, program by program on Windows.
pub fn swap_mode() -> Mode {
    if cfg!(windows) {
        Mode::Files
    } else {
        Mode::Exchange
    }
}

/// The real step 8: runs the unpacked programs, and on macOS asks `codesign`.
pub struct Checks;

impl SystemCheck for Checks {
    fn version_line(&self, program: &Path) -> Result<String, String> {
        let output = std::process::Command::new(program)
            .arg("--version")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!("it ended with {}", output.status));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned())
    }

    fn signature(&self, file: &Path, team: &str) -> Result<(), String> {
        imp::signature(file, team)
    }
}

/// Whether `team` is a team's identifier as Apple gives them: ten capital letters and digits. Nothing else is ever put
/// into a requirement.
pub fn is_team(team: &str) -> bool {
    team.len() == 10
        && team
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_team_is_ten_capitals_and_digits() {
        assert!(is_team("ABCDE12345"));
        for bad in [
            "",
            "abcde12345",
            "ABCDE1234",
            "ABCDE123456",
            "ABCDE 2345",
            "ABC\"E12345",
        ] {
            assert!(!is_team(bad), "{bad}");
        }
    }

    /// The real exchange on this machine's file system: two folders trade places, their contents with them.
    #[cfg(unix)]
    #[test]
    fn two_folders_exchange_in_one_step() {
        let dir = crate::testing::TempDir::new("exchange");
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("which"), "a").unwrap();
        std::fs::write(b.join("which"), "b").unwrap();
        match exchange(&a, &b) {
            Ok(()) => {
                assert_eq!(std::fs::read_to_string(a.join("which")).unwrap(), "b");
                assert_eq!(std::fs::read_to_string(b.join("which")).unwrap(), "a");
            }
            // A file system without it: nothing changed.
            Err(Exchange::Unsupported) => {
                assert_eq!(std::fs::read_to_string(a.join("which")).unwrap(), "a");
            }
            Err(Exchange::Failed(e)) => panic!("{e}"),
        }
        // A side that is not there: a failure, nothing changed.
        assert!(matches!(
            exchange(&a, &dir.path().join("none")),
            Err(Exchange::Failed(_) | Exchange::Unsupported)
        ));
        assert!(a.join("which").is_file());
    }
}
