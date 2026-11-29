//! Running git (§6.7): in a process group of its own, with the composed environment and nothing else, stdin from
//! `/dev/null` or the bytes given, stdout and stderr read as they come (and handed to the caller for streaming),
//! within a time limit and cancellable. Stopping is SIGTERM to the whole group — git removes its lock files when it
//! gets it — and SIGKILL five seconds later if anything of the group is still there; the run ends only when the
//! group is gone, so a hook that hangs leaves no process behind. Descriptors other than 0–2 are not passed on (the
//! standard library opens its own close-on-exec; the supervisor marks inherited ones at start, S19).

use crate::sys;
use std::ffi::OsString;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long the group has after SIGTERM before SIGKILL.
pub const GRACE: Duration = Duration::from_secs(5);

/// How long the output is read after git exited (a background process of a hook may hold the pipes open).
const AFTER_EXIT: Duration = Duration::from_secs(1);

/// Why a run was stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    TimedOut,
    Cancelled,
}

/// One run of git.
pub struct Spec<'a> {
    pub args: Vec<OsString>,
    pub env: &'a [(String, String)],
    pub cwd: &'a Path,
    pub stdin: Option<Vec<u8>>,
    pub limit: Duration,
    pub cancel: Option<&'a AtomicBool>,
    /// Most bytes kept of stdout and of stderr each (the rest is read and dropped).
    pub keep: usize,
    /// A session of its own, without a controlling terminal (a push: nothing may wait on `/dev/tty`), instead of
    /// a process group only.
    pub session: bool,
}

/// What a run gave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    /// Git's exit code; `None` when it was ended by a signal.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// stdout and stderr in the order they came, the last `keep` bytes.
    pub combined: Vec<u8>,
    /// Bytes dropped from the start of `combined`.
    pub combined_cut: bool,
    pub stopped: Option<Stopped>,
    pub ms: u64,
    /// When the run started (for lock files made by it).
    pub started: Option<std::time::SystemTime>,
}

impl Output {
    pub fn ok(&self) -> bool {
        self.code == Some(0) && self.stopped.is_none()
    }
}

fn keep_tail(buf: &mut Vec<u8>, keep: usize) -> bool {
    if buf.len() > keep {
        let cut = buf.len() - keep;
        buf.drain(..cut);
        true
    } else {
        false
    }
}

// One loop that reads, watches the limit and stops the group; split, it would hide that order.
#[allow(clippy::too_many_lines)]
/// Runs `program` as `spec` says; `on_output` gets every piece of output as it comes (stdout and stderr alike).
pub fn run(
    program: &Path,
    spec: &Spec<'_>,
    on_output: &mut dyn FnMut(&[u8]),
) -> std::io::Result<Output> {
    let mut command = Command::new(program);
    command
        .args(&spec.args)
        .env_clear()
        .envs(spec.env.iter().map(|(k, v)| (k, v)))
        .current_dir(spec.cwd)
        .stdin(if spec.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if spec.session {
        sys::new_session(&mut command);
    } else {
        sys::new_process_group(&mut command);
    }
    let started_wall = std::time::SystemTime::now();
    let started = Instant::now();
    let mut child = command.spawn()?;
    let group = i32::try_from(child.id()).unwrap_or(0);
    if let (Some(bytes), Some(mut stdin)) = (spec.stdin.clone(), child.stdin.take()) {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&bytes);
        });
    }
    let (tx, rx) = mpsc::channel::<(bool, Vec<u8>)>();
    let mut readers = 0;
    if let Some(out) = child.stdout.take() {
        readers += 1;
        spawn_reader(out, false, tx.clone());
    }
    if let Some(err) = child.stderr.take() {
        readers += 1;
        spawn_reader(err, true, tx.clone());
    }
    drop(tx);
    let mut output = Output {
        started: Some(started_wall),
        ..Output::default()
    };
    let deadline = started + spec.limit;
    let mut exited: Option<(ExitStatus, Instant)> = None;
    let mut stop_at: Option<Instant> = None;
    let mut killed = false;
    let mut readers_done = readers == 0;
    loop {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok((is_err, chunk)) => {
                on_output(&chunk);
                let stream = if is_err {
                    &mut output.stderr
                } else {
                    &mut output.stdout
                };
                stream.extend_from_slice(&chunk);
                keep_tail(stream, spec.keep);
                output.combined.extend_from_slice(&chunk);
                output.combined_cut |= keep_tail(&mut output.combined, spec.keep);
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => readers_done = true,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let now = Instant::now();
        if exited.is_none()
            && let Some(status) = child.try_wait()?
        {
            exited = Some((status, now));
        }
        if output.stopped.is_none() {
            let cancelled = spec.cancel.is_some_and(|c| c.load(Ordering::SeqCst));
            if cancelled || now >= deadline {
                output.stopped = Some(if cancelled {
                    Stopped::Cancelled
                } else {
                    Stopped::TimedOut
                });
                sys::term_group(group);
                stop_at = Some(now);
            }
        }
        match (output.stopped, exited) {
            (None, Some((_, at))) => {
                if readers_done || now.duration_since(at) >= AFTER_EXIT {
                    break;
                }
            }
            (Some(_), _) => {
                let since = stop_at.map_or(Duration::ZERO, |s| now.duration_since(s));
                if !killed && since >= GRACE {
                    sys::kill_group(group);
                    killed = true;
                }
                if exited.is_some() && !sys::group_alive(group) {
                    break;
                }
                if killed && since >= GRACE * 2 {
                    break;
                }
            }
            (None, None) => {}
        }
    }
    if exited.is_none() {
        let status = child.wait()?;
        exited = Some((status, Instant::now()));
    }
    while let Ok((is_err, chunk)) = rx.try_recv() {
        on_output(&chunk);
        let stream = if is_err {
            &mut output.stderr
        } else {
            &mut output.stdout
        };
        stream.extend_from_slice(&chunk);
        keep_tail(stream, spec.keep);
        output.combined.extend_from_slice(&chunk);
        output.combined_cut |= keep_tail(&mut output.combined, spec.keep);
    }
    output.code = exited.and_then(|(s, _)| s.code());
    output.ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(output)
}

fn spawn_reader(
    mut from: impl std::io::Read + Send + 'static,
    is_err: bool,
    tx: mpsc::Sender<(bool, Vec<u8>)>,
) {
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            match from.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send((is_err, buf[..n].to_vec())).is_err() {
                        break;
                    }
                }
            }
        }
    });
}
