//! Starting the server (D5 of the design): the pinned binary, verified first; an explicit environment and
//! nothing inherited (no `OPENIDEA_TRUSTED_ROOT`, no login shell); its own state directory; stderr to a log file.
//! The child gets only file descriptors 0–2: every descriptor this process opens through the standard library is
//! close-on-exec.

use crate::pin::{Pin, PinError};
use crate::rpc::Client;
use serde_json::Value;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// The fixed `PATH` of the server.
pub const SERVER_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// What the server's environment is made of.
#[derive(Debug, Clone)]
pub struct ServerEnv {
    /// The pinned binary.
    pub binary: PathBuf,
    /// `HOME` of the server (the person's home in production; a temporary one in tests).
    pub home: PathBuf,
    /// `TMPDIR`.
    pub tmpdir: PathBuf,
    /// `OPENIDEA_SERVER_HOME`: the server's own state (history, index, an always-empty trust list).
    pub server_home: PathBuf,
    /// Where the server's stderr goes (`OPENIDEA_LOG=warn`).
    pub stderr_log: PathBuf,
}

impl ServerEnv {
    /// The complete environment of the server, in order.
    pub fn vars(&self) -> Vec<(&'static str, String)> {
        vec![
            ("PATH", SERVER_PATH.to_owned()),
            ("HOME", self.home.to_string_lossy().into_owned()),
            ("TMPDIR", self.tmpdir.to_string_lossy().into_owned()),
            ("LANG", "en_US.UTF-8".to_owned()),
            (
                "OPENIDEA_SERVER_HOME",
                self.server_home.to_string_lossy().into_owned(),
            ),
            ("OPENIDEA_SKIP_SHELL_ENV", "1".to_owned()),
            ("OPENIDEA_LIFECYCLE_DONE", "1".to_owned()),
            ("OPENIDEA_LOG", "warn".to_owned()),
        ]
    }
}

/// Why the server did not start.
#[derive(Debug)]
pub enum SpawnError {
    Pin(PinError),
    Io(std::io::Error),
}

impl std::fmt::Display for SpawnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SpawnError::Pin(e) => e.fmt(f),
            SpawnError::Io(e) => write!(f, "cannot start the server: {e}"),
        }
    }
}

impl std::error::Error for SpawnError {}

/// A running server and its client.
pub struct Running {
    pub child: Child,
    pub client: Client,
}

/// Verifies the binary against the pin, then starts `<binary> --stdio`.
pub fn spawn(
    env: &ServerEnv,
    pin: &Pin,
    on_event: Box<dyn Fn(Option<String>, Value) + Send + Sync>,
    on_close: Box<dyn FnOnce() + Send>,
) -> Result<Running, SpawnError> {
    pin.verify(&env.binary).map_err(SpawnError::Pin)?;
    std::fs::create_dir_all(&env.server_home).map_err(SpawnError::Io)?;
    let stderr = open_log(&env.stderr_log).map_err(SpawnError::Io)?;
    let mut command = child_command(&env.binary, &env.vars(), stderr);
    command.arg("--stdio");
    let mut child = command.spawn().map_err(SpawnError::Io)?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err(SpawnError::Io(std::io::Error::other("no stdio pipes")));
    };
    let client = Client::start(stdout, stdin, on_event, on_close);
    Ok(Running { child, client })
}

/// How every child of the supervisor is started: the environment cleared and replaced, the working directory `/`,
/// stdin and stdout piped, stderr to `stderr`. The standard library opens every descriptor close-on-exec, so the
/// child gets only 0–2 (tested: `tests/children.rs`).
pub fn child_command(program: &Path, vars: &[(&'static str, String)], stderr: File) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .envs(vars.iter().map(|(k, v)| (*k, v.as_str())))
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(stderr));
    command
}

fn open_log(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_is_explicit_and_never_trusts() {
        let env = ServerEnv {
            binary: "/b".into(),
            home: "/h".into(),
            tmpdir: "/t".into(),
            server_home: "/s".into(),
            stderr_log: "/l".into(),
        };
        let vars = env.vars();
        let names: Vec<_> = vars.iter().map(|(k, _)| *k).collect();
        assert!(names.contains(&"OPENIDEA_SKIP_SHELL_ENV"));
        assert!(names.contains(&"OPENIDEA_LIFECYCLE_DONE"));
        assert!(!names.iter().any(|n| n.contains("TRUSTED")));
        assert_eq!(vars[0], ("PATH", SERVER_PATH.to_owned()));
    }
}
