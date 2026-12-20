//! Windows: the helper detached and out of the Task Scheduler's job, and no code signature (Authenticode is not decided
//! yet: the statement's signature is the only one). Not built on the machine this was written on: see the report's
//! "What another machine must verify".

use std::io;
use std::os::windows::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::install::Team;

const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
const ERROR_ACCESS_DENIED: i32 = 5;

/// The Task Scheduler keeps a task's processes in a job object and may end the whole job: the helper asks to leave it
/// (`CREATE_BREAKAWAY_FROM_JOB`). A job that does not allow it refuses the start with "access denied"; the helper is
/// then started inside it, detached, and the report says what that leaves to try.
#[allow(clippy::needless_pass_by_value)] // the same signature as on macOS and Linux, which take the command
pub fn launch_detached(helper: Command) -> io::Result<()> {
    let start = |flags: u32| {
        let mut command = Command::new(helper.get_program());
        command.args(helper.get_args());
        if helper.get_envs().next().is_some() {
            command.env_clear();
            for (name, value) in helper.get_envs() {
                if let Some(value) = value {
                    command.env(name, value);
                }
            }
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(flags)
            .spawn()
            .map(drop)
    };
    match start(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB) {
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED) => {
            start(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        }
        other => other,
    }
}

pub fn own_team() -> Team {
    Team::NotNeeded
}

#[allow(clippy::unnecessary_wraps)] // the same signature as on macOS, where the check can fail
pub fn signature(_file: &Path, _team: &str) -> Result<(), String> {
    Ok(())
}
