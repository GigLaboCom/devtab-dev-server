//! Running git (§6.7): in a process group of its own, with the composed environment and nothing else, stdin from
//! `/dev/null` or the bytes given, stdout and stderr read as they come (and handed to the caller for streaming),
//! within a time limit and cancellable. Stopping is SIGTERM to the whole group — git removes its lock files when it
//! gets it — and SIGKILL five seconds later if anything of the group is still there; the run ends only when the
//! group is gone, so a hook that hangs leaves no process behind. Descriptors other than 0–2 are not passed on, to
//! git nor to the hooks it runs (S19): the child marks every other descriptor close-on-exec before exec
//! (`sys::new_process_group`, `sys::new_session`), so a pipe or socket another thread is opening at that moment,
//! not yet close-on-exec, does not get through either.

use crate::clock::Clock;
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
    /// The clock `limit` is on (the supervisor's): a test moves it past the limit instead of waiting for it.
    pub clock: &'a dyn Clock,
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
    let started = spec.clock.now_ms();
    let mut child = sys::spawn(&mut command)?;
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
    let deadline =
        started.saturating_add(u64::try_from(spec.limit.as_millis()).unwrap_or(u64::MAX));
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
            if cancelled || spec.clock.now_ms() >= deadline {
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
    output.ms = spec.clock.now_ms().saturating_sub(started);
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

// Unix only: the child lists its descriptors through `/dev/fd` from a shell (the Windows sweep has its own test in
// `devtab-fds`, and the jobs theirs in `sys/windows.rs`).
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd as _;
    use std::os::unix::fs::PermissionsExt as _;

    /// A shell that prints the number of each descriptor it has, one a line.
    const LIST: &str = "for n in $(seq 0 255); do if [ -e /dev/fd/$n ]; then echo $n; fi; done";

    fn listed(text: &[u8]) -> Vec<String> {
        String::from_utf8_lossy(text)
            .split_whitespace()
            .map(str::to_owned)
            .collect()
    }

    fn spec<'a>(
        args: &[&str],
        env: &'a [(String, String)],
        cwd: &'a Path,
        session: bool,
    ) -> Spec<'a> {
        Spec {
            args: args.iter().map(OsString::from).collect(),
            env,
            cwd,
            stdin: None,
            limit: Duration::from_secs(60),
            cancel: None,
            keep: 64 * 1024,
            session,
            clock: &crate::clock::SystemClock,
        }
    }

    #[test]
    fn a_child_and_the_hooks_its_git_runs_get_only_descriptors_0_to_2() {
        // Held without close-on-exec for the whole test, as a pipe or socket another thread has just made is for a
        // moment on macOS (S19).
        let (r, w) = sys::inheritable_pipe();
        let held = [r.as_raw_fd().to_string(), w.as_raw_fd().to_string()];
        // A child started without the sweep gets both: what this test would see if the sweep were gone.
        let plain = Command::new("/bin/sh")
            .args(["-c", LIST])
            .env_clear()
            .output()
            .unwrap();
        let seen = listed(&plain.stdout);
        assert!(held.iter().all(|fd| seen.contains(fd)), "{held:?} {seen:?}");

        let env = vec![("PATH".to_owned(), "/usr/bin:/bin".to_owned())];
        for session in [false, true] {
            let out = run(
                Path::new("/bin/sh"),
                &spec(&["-c", LIST], &env, Path::new("/"), session),
                &mut |_| {},
            )
            .unwrap();
            assert!(out.ok(), "{out:?}");
            assert_eq!(listed(&out.stdout), ["0", "1", "2"], "session: {session}");
        }

        // git passes on to a hook whatever it got; the hook's own shell lists its descriptors (`exec`, so that the
        // descriptor of the script it reads is not among them). git reads no configuration of the machine.
        let dir = std::env::temp_dir().join(format!("devtab-run-fds-{}", std::process::id()));
        let (hooks, repo) = (dir.join("hooks"), dir.join("repo"));
        std::fs::create_dir_all(&hooks).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        let hook = hooks.join("pre-commit");
        std::fs::write(&hook, format!("#!/bin/sh\nexec /bin/sh -c '{LIST}'\n")).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let git_env = vec![
            ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
            ("HOME".to_owned(), dir.to_string_lossy().into_owned()),
            ("GIT_CONFIG_NOSYSTEM".to_owned(), "1".to_owned()),
            ("GIT_CONFIG_GLOBAL".to_owned(), "/dev/null".to_owned()),
        ];
        let git = Path::new(sys::folders::DEFAULT_GIT);
        let init = run(
            git,
            &spec(&["init", "-q"], &git_env, &repo, false),
            &mut |_| {},
        )
        .unwrap();
        assert!(init.ok(), "{init:?}");
        let hooks_path = format!("core.hooksPath={}", hooks.display());
        let args = ["-c", hooks_path.as_str(), "hook", "run", "pre-commit"];
        for session in [false, true] {
            let out = run(git, &spec(&args, &git_env, &repo, session), &mut |_| {}).unwrap();
            assert!(out.ok(), "{out:?}");
            // `git hook run` sends a hook's stdout to its stderr.
            assert_eq!(listed(&out.combined), ["0", "1", "2"], "session: {session}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
        drop((r, w));
    }

    #[test]
    fn a_program_that_cannot_be_started_is_still_an_error() {
        // The sweep leaves the standard library's own pipe, which reports a failed exec, as it was.
        let env = vec![("PATH".to_owned(), "/usr/bin:/bin".to_owned())];
        for session in [false, true] {
            let err = run(
                Path::new("/nonexistent/devtab-no-such-program"),
                &spec(&[], &env, Path::new("/"), session),
                &mut |_| {},
            )
            .unwrap_err();
            assert_eq!(
                err.kind(),
                std::io::ErrorKind::NotFound,
                "session: {session}"
            );
        }
    }
}
