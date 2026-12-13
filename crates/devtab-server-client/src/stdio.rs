//! A server in a process of its own, spoken to over its stdin and stdout — for the tests only. The companion runs its
//! server inside `devtabd`; the tests run the same start-up as the helper `devtab-server-stdio`, one process per
//! server, because the server's library keeps state for the whole process. The child gets the environment of
//! [`ServerEnv`] and nothing else, `/` as its folder, and only file descriptors 0–2.

use crate::rpc::Client;
use crate::setup::{NewLineEnds, ServerEnv, ServerKeep, prepare_home};
use serde_json::Value;
use std::fs::File;
use std::path::Path;
use std::process::{Child, Command, Stdio};

/// A running server process and its client.
pub struct Running {
    pub child: Child,
    pub client: Client,
}

/// Writes the server's settings into its state folder (new files with the default line ends, LF; the history's
/// default term and size), then starts
/// `<program> --stdio` with stderr to `stderr_log`.
pub fn spawn(
    program: &Path,
    env: &ServerEnv,
    stderr_log: &Path,
    on_event: Box<dyn Fn(Option<String>, Value) + Send + Sync>,
    on_close: Box<dyn FnOnce() + Send>,
) -> std::io::Result<Running> {
    std::fs::create_dir_all(&env.server_home)?;
    prepare_home(
        &env.server_home,
        NewLineEnds::default(),
        ServerKeep::default(),
    )?;
    let stderr = open_log(stderr_log)?;
    let mut command = child_command(program, &env.vars(), stderr);
    command.arg("--stdio");
    let mut child = command.spawn()?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err(std::io::Error::other("no stdio pipes"));
    };
    let client = Client::start(stdout, stdin, on_event, on_close);
    Ok(Running { child, client })
}

/// How a server process is started: the environment cleared and replaced, the working directory `/`, stdin and
/// stdout piped, stderr to `stderr`. The standard library opens every descriptor close-on-exec, so the child gets
/// only 0–2.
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
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    private(std::fs::OpenOptions::new().create(true).append(true)).open(path)
}

/// `options` that create a file only its owner may open: 0600 on unix. On Windows a file takes the access list of
/// the folder it is created in, and the companion's state folder lets only its user in (`devtabd`'s `sys`).
pub(crate) fn private(options: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600)
    }
    #[cfg(windows)]
    {
        options
    }
}
