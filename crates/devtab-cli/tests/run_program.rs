//! `devtab run` against a temporary `HOME`: without a companion, and with a stand-in supervisor on `admin.sock` that
//! answers `terminal-status` and `terminal-mirror` and records the mirror's frames (or reads none of them). The
//! programs are `sh -c` with `printf` and `head` only; stdin is not a terminal, so `devtab run` copies and does not
//! touch any terminal's mode.

#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::unnecessary_wraps,
    clippy::match_same_arms
)] // test code

use devtab_companion_api::admin::{AdminRequest, MirrorFrame};
use devtab_companion_api::frames::{read_frame, write_frame};
use devtab_companion_api::layout::{ADMIN_SOCKET, Layout};
use serde_json::{Value, json};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::thread::JoinHandle;

/// What `devtab`'s stdin is: a pipe with these bytes, then closed; `/dev/null`; a pipe that stays open until it ends.
enum Fed {
    Bytes(&'static [u8]),
    Null,
    Open,
}

/// A guard against a hang only.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(120);

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// A temporary home, and a short folder for the stand-in's socket (a socket's path holds 104 bytes; the state folder's
/// `run/admin.sock` is a link to it); with [`Home::still_clock`], the test clock `devtab` gets.
struct Home {
    dir: PathBuf,
    socket_dir: PathBuf,
    clock: Option<PathBuf>,
}

impl Home {
    fn new(label: &str) -> Self {
        let dir = workspace()
            .join(".state/test-tmp")
            .join(format!("run-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        let socket_dir = std::env::temp_dir().join(format!("dtr-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&socket_dir);
        std::fs::create_dir_all(&socket_dir).unwrap();
        Self {
            dir,
            socket_dir,
            clock: None,
        }
    }

    /// A test clock that stands still (`DEVTAB_TEST_CLOCK`): `devtab run`'s waits after the program's end then end only
    /// by what they wait for, whatever the machine's speed.
    fn still_clock(mut self) -> Self {
        let clock = self.dir.join("clock");
        devtab_companion_api::test_clock::write(&clock, "1764806400000").unwrap();
        self.clock = Some(clock);
        self
    }

    fn home(&self) -> PathBuf {
        self.dir.join("home")
    }

    /// `devtab` with the variables of this home: `HOME`, a short `PATH`, the test clock if there is one.
    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_devtab"));
        command
            .env("HOME", self.home())
            .env("PATH", "/usr/bin:/bin")
            .current_dir(self.home());
        if let Some(clock) = &self.clock {
            command.env(devtab_companion_api::test_clock::VAR, clock);
        }
        command
    }

    fn devtab(&self, args: &[&str]) -> Output {
        self.command()
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    /// `devtab` with `stdin`; a `devtab` that does not end by itself is a failure (the wait is guarded against a hang
    /// only: `PATIENCE`).
    fn devtab_fed(&self, args: &[&str], stdin: Fed) -> Output {
        use std::io::Write as _;
        let mut child = self
            .command()
            .args(args)
            .stdin(if matches!(stdin, Fed::Null) {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut open = child.stdin.take();
        if let (Fed::Bytes(input), Some(pipe)) = (&stdin, open.as_mut()) {
            pipe.write_all(input).unwrap();
        }
        if !matches!(stdin, Fed::Open) {
            drop(open.take());
        }
        let pid = child.id();
        let (tx, done) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(child.wait_with_output());
        });
        let Ok(out) = done.recv_timeout(PATIENCE) else {
            let _ = Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .status();
            panic!("devtab did not end by itself");
        };
        drop(open);
        out.unwrap()
    }

    /// A stand-in supervisor: `terminal-status` says `watch`; `terminal-mirror` is answered `ok`, then its frames
    /// are recorded until the connection ends — or, with `read: false`, none is read until the test says so.
    fn supervisor(&self, read: bool) -> Stand {
        let path = self.socket_dir.join("admin.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let run = Layout::for_home(&self.home()).run();
        std::fs::create_dir_all(&run).unwrap();
        std::os::unix::fs::symlink(&path, run.join(ADMIN_SOCKET)).unwrap();
        let (release, released) = mpsc::channel::<()>();
        let served = std::thread::spawn(move || {
            let mut seen = Seen::default();
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let request: AdminRequest =
                    serde_json::from_slice(&read_frame(&mut stream, 1 << 20).unwrap().unwrap())
                        .unwrap();
                match request {
                    AdminRequest::TerminalStatus => answer(
                        &mut stream,
                        json!({"position": "watch", "sinceMs": 0, "by": "terminal", "changed": false,
                               "ended": 0, "sessions": []}),
                    ),
                    AdminRequest::TerminalMirror {
                        title,
                        columns,
                        rows,
                    } => {
                        seen.mirror = Some((title, columns, rows));
                        answer(&mut stream, json!({"session": "t_aaaaaaaaaa"}));
                        if read {
                            while let Ok(Some(bytes)) = read_frame(&mut stream, 1 << 20) {
                                seen.frames.push(serde_json::from_slice(&bytes).unwrap());
                            }
                        } else {
                            let _ = released.recv();
                        }
                        return seen;
                    }
                    other => panic!("not a request of devtab run: {other:?}"),
                }
            }
            seen
        });
        Stand { served, release }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        let _ = std::fs::remove_dir_all(&self.socket_dir);
    }
}

fn answer(stream: &mut UnixStream, result: Value) {
    let body = json!({"outcome": "ok", "result": result}).to_string();
    write_frame(stream, body.as_bytes(), 1 << 20).unwrap();
}

#[derive(Default)]
struct Seen {
    mirror: Option<(String, u16, u16)>,
    frames: Vec<MirrorFrame>,
}

struct Stand {
    served: JoinHandle<Seen>,
    release: mpsc::Sender<()>,
}

impl Stand {
    fn seen(self) -> Seen {
        let _ = self.release.send(());
        self.served.join().unwrap()
    }
}

fn text(o: &Output) -> String {
    format!(
        "status {:?}\nstdout {:?}\nstderr {}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn cli_runs_without_companion() {
    let h = Home::new("alone");
    let out = h.devtab(&["run", "--", "sh", "-c", "printf ok; exit 3"]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    assert_eq!(out.stdout, b"ok", "{}", text(&out));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "The companion is not running: this session is not shown in the browser.\n"
    );
}

/// On a clock that stands still: the output reaches the screen and the companion because `devtab run` waits for the
/// program's terminal to close and for the end to be sent, not for a time.
#[test]
fn cli_mirrors() {
    let h = Home::new("mirrors").still_clock();
    let stand = h.supervisor(true);
    let out = h.devtab_fed(&["run", "--", "sh", "-c", "printf hello"], Fed::Null);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(out.stdout, b"hello", "{}", text(&out));
    assert!(out.stderr.is_empty(), "{}", text(&out));
    let seen = stand.seen();
    // stdout is not a terminal: the size of a terminal without one.
    assert_eq!(seen.mirror, Some(("sh".to_owned(), 80, 24)));
    let mut output = Vec::new();
    for frame in &seen.frames[..seen.frames.len() - 1] {
        match frame {
            MirrorFrame::Output { data } => {
                output.extend(devtab_companion_api::base64::decode(data).unwrap());
            }
            other => panic!("only output before the end: {other:?}"),
        }
    }
    assert_eq!(devtab_companion_api::base64::encode(&output), "aGVsbG8=");
    assert_eq!(
        seen.frames.last(),
        Some(&MirrorFrame::Exit { code: Some(0) })
    );
}

#[test]
fn cli_titles_and_codes() {
    let h = Home::new("titles");
    let stand = h.supervisor(true);
    let out = h.devtab(&["run", "--title", "build", "--", "sh", "-c", "kill -TERM $$"]);
    assert_eq!(out.status.code(), Some(128 + 15), "{}", text(&out));
    let seen = stand.seen();
    assert_eq!(seen.mirror.map(|m| m.0), Some("build".to_owned()));
    assert_eq!(seen.frames.last(), Some(&MirrorFrame::Exit { code: None }));
}

/// Input that is not a terminal ends for the program too, with no byte it did not have: `cat` ends by itself and
/// gives back what came (a line not ended too; a line's end as a terminal writes it, `\r\n`), and nothing for no
/// input or `/dev/null`.
#[test]
fn cli_input_ends_for_the_program() {
    let h = Home::new("input-end");
    for (input, want) in [
        (Fed::Bytes(b"x"), &b"x"[..]),
        (Fed::Bytes(b""), b""),
        (Fed::Bytes(b"two\nlines\n"), b"two\r\nlines\r\n"),
        (Fed::Null, b""),
    ] {
        let out = h.devtab_fed(&["run", "--", "cat"], input);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out));
        assert_eq!(out.stdout, want, "{}", text(&out));
    }
}

/// Without a terminal on both its input and its output, `devtab run` answers a program's request for the cursor's
/// position itself, and the request does not come out: here the program waits for the answer on an input that does
/// not end.
#[test]
fn cli_answers_the_cursor_without_a_terminal() {
    let h = Home::new("cursor");
    let out = h.devtab_fed(
        &[
            "run",
            "--",
            "sh",
            "-c",
            "stty raw -echo; printf 'a\\033[6nb'; head -c 6 | od -An -tx1; stty sane",
        ],
        Fed::Open,
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.starts_with("ab"), "{}", text(&out));
    // od's spacing between bytes differs between systems: compare the bytes only.
    let bytes = stdout.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(bytes.contains("1b 5b 31 3b 31 52"), "{}", text(&out));
}

#[test]
fn cli_queue_never_blocks() {
    let h = Home::new("stalls");
    let stand = h.supervisor(false);
    let out = h.devtab(&["run", "--", "sh", "-c", "head -c 3145728 /dev/zero; exit 0"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(out.stdout.len(), 3_145_728);
    assert!(out.stdout.iter().all(|&b| b == 0));
    let seen = stand.seen();
    assert!(seen.frames.is_empty());
}

#[test]
fn cli_names_a_program_that_cannot_start() {
    let h = Home::new("missing");
    let out = h.devtab(&["run", "--", "no-such-program-of-devtab"]);
    assert_eq!(out.status.code(), Some(127), "{}", text(&out));
    assert!(out.stdout.is_empty(), "{}", text(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("no-such-program-of-devtab could not be started"),
        "{}",
        text(&out)
    );
    let usage = h.devtab(&["run"]);
    assert_eq!(usage.status.code(), Some(2), "{}", text(&usage));
}
