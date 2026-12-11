//! Linux: the helper in a scope of `systemd --user` of its own, and no code signature (the statement's is the only
//! one).

use std::io;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::install::Team;

/// systemd ends every process of a unit's control group when the unit stops or restarts, and the supervisor's restart
/// is the helper's own step: the helper runs in a transient scope of its own (`systemd-run --user --scope`, which
/// moves itself into the scope and runs the helper there). A scope, not a transient service: a service would end what
/// the helper starts (the tray program) when the helper ends; a scope lasts while anything in it runs. `systemd-run`
/// stays in the helper's place until it ends, so it is not waited for.
pub fn launch_detached(program: &Path, args: &[String]) -> io::Result<()> {
    Command::new("systemd-run")
        .args(["--user", "--scope", "--collect", "--quiet", "--"])
        .arg(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .process_group(0)
        .spawn()
        .map(drop)
}

pub fn own_team() -> Team {
    Team::NotNeeded
}

pub fn signature(_file: &Path, _team: &str) -> Result<(), String> {
    Ok(())
}
