//! macOS: the helper in its own process group, and `codesign` for the team of the running program and the signature of
//! every unpacked Mach-O.

use std::io;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::install::Team;

/// `codesign`, from the system: never one a `PATH` names.
const CODESIGN: &str = "/usr/bin/codesign";

/// launchd ends what is left of a job's process group when the job's process ends (or `kickstart -k` ends it): the
/// helper gets a group of its own. Its stderr is the supervisor's (its log).
pub fn launch_detached(mut command: Command) -> io::Result<()> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .process_group(0)
        .spawn()
        .map(drop)
}

/// The team of the running program's signature, as `codesign --display` names it.
pub fn own_team() -> Team {
    let Ok(program) = std::env::current_exe() else {
        return Team::None;
    };
    team_of(&describe(&program).unwrap_or_default())
}

/// `codesign --display --verbose=2` of `file`: what it writes on stderr.
fn describe(file: &Path) -> Option<String> {
    let output = Command::new(CODESIGN)
        .args(["--display", "--verbose=2"])
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&output.stderr).into_owned())
}

/// The team in `codesign --display`'s words (`TeamIdentifier=ABCDE12345`; `not set` for an ad-hoc signature).
pub(crate) fn team_of(display: &str) -> Team {
    display
        .lines()
        .find_map(|line| line.strip_prefix("TeamIdentifier="))
        .map(str::trim)
        .filter(|team| super::is_team(team))
        .map_or(Team::None, |team| Team::Of(team.to_owned()))
}

/// `file` signed by a certificate Apple issued to `team`, its signature whole (`--strict`), with the hardened runtime.
pub fn signature(file: &Path, team: &str) -> Result<(), String> {
    if !super::is_team(team) {
        return Err(format!("{team:?} is not a team's identifier"));
    }
    let requirement =
        format!("=anchor apple generic and certificate leaf[subject.OU] = \"{team}\"");
    let output = Command::new(CODESIGN)
        .args(["--verify", "--strict", "-R", &requirement])
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    if !hardened(&describe(file).unwrap_or_default()) {
        return Err("it is not signed with the hardened runtime".to_owned());
    }
    Ok(())
}

/// Whether `codesign --display` says the hardened runtime (`flags=0x10000(runtime)`).
pub(crate) fn hardened(display: &str) -> bool {
    display
        .lines()
        .filter(|line| line.starts_with("CodeDirectory "))
        .any(|line| {
            line.split_whitespace()
                .filter_map(|word| word.strip_prefix("flags="))
                .any(|flags| flags.split(['(', ')', ',']).any(|flag| flag == "runtime"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_team_and_the_runtime_are_read_from_codesigns_words() {
        assert_eq!(
            team_of("Identifier=devtabd\nTeamIdentifier=ABCDE12345\n"),
            Team::Of("ABCDE12345".to_owned())
        );
        assert_eq!(team_of("TeamIdentifier=not set\n"), Team::None);
        assert_eq!(team_of("code object is not signed at all\n"), Team::None);
        assert!(hardened(
            "CodeDirectory v=20500 size=1 flags=0x10000(runtime) hashes=1+2 location=embedded\n"
        ));
        assert!(hardened(
            "CodeDirectory v=20400 size=1 flags=0x10002(adhoc,runtime) hashes=1\n"
        ));
        assert!(!hardened(
            "CodeDirectory v=20400 size=1 flags=0x2(adhoc) hashes=1\n"
        ));
        assert!(!hardened("Runtime Version=15.0.0\n"));
    }

    /// The real `codesign` on a file this test signs ad hoc: it is no team's, so it is refused, and a team's name that
    /// is not one never reaches a requirement. The running test program itself is no team's either.
    #[test]
    fn an_ad_hoc_signature_is_no_teams() {
        let dir = crate::testing::TempDir::new("codesign");
        let file = dir.path().join("program");
        std::fs::copy("/usr/bin/true", &file).unwrap();
        let signed = Command::new(CODESIGN)
            .args(["--force", "--sign", "-"])
            .arg(&file)
            .output()
            .unwrap();
        assert!(signed.status.success(), "{signed:?}");
        assert!(signature(&file, "ABCDE12345").is_err());
        assert!(signature(&file, "abc\" or true").is_err());
        let script = dir.path().join("script");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        assert!(signature(&script, "ABCDE12345").is_err());
        assert_eq!(team_of(&describe(&file).unwrap()), Team::None);
        assert_eq!(own_team(), Team::None);
    }
}
