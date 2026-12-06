//! `devtab run -- <program> [args…]`: runs the program in a pseudo terminal of `devtab`'s own, in the person's
//! terminal — their keys go to it, its output to their screen, its size is their terminal's — and, while the terminal
//! is set to `watch` or `allow`, sends the companion a copy of its output (`mirror`), so that the extension's page
//! shows it. The companion starts nothing and can type nothing: there is no way back from it but `closed`.

use crate::cli::RunArgs;
use crate::mirror::{Lost, Mirror, NotOpened, WAIT_SLICE_MS, WaitClock};
use crate::run::{EXIT_NOT_RUNNING, admin};
use crate::tty;
use devtab_companion_api::admin::{
    AdminRequest, MIRROR_TITLE_CHARS, TerminalPosition, TerminalShown, mirror_title_ok,
};
use devtab_companion_api::cursor::{CURSOR_ANSWER, CursorRequests};
use devtab_companion_api::layout::Layout;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::borrow::Cow;
use std::ffi::OsStr;
use std::io::{IsTerminal as _, Read as _, Write as _};
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

/// How often `devtab run` compares its terminal's size (no signal handler).
pub const SIZE_POLL_MS: u64 = 250;
/// After the program's end, its output is read until its terminal closes, or until nothing came for this long (a
/// program it started in the background may keep the terminal open), on the [`WaitClock`].
const EXIT_DRAIN_MS: u64 = 1_000;
/// After the program's end, the copy gets this long without moving to reach the companion, on the [`WaitClock`].
const MIRROR_FLUSH_MS: u64 = 1_000;
/// The size when stdout is not a terminal.
const DEFAULT_SIZE: (u16, u16) = (80, 24);
/// The program could not be started (as a shell says it).
const EXIT_NOT_STARTED: u8 = 127;

pub const OFF_LINE: &str = "The terminal is off: this session is not shown in the browser (devtab terminal watch shows it).";
pub const NOT_RUNNING_LINE: &str =
    "The companion is not running: this session is not shown in the browser.";
pub const TURNED_OFF_LINE: &str =
    "The browser no longer shows this session (the terminal was turned off).";
pub const STOPPED_LINE: &str = "The browser no longer shows this session (the companion stopped).";

/// Lines on stderr; `\r\n` while the terminal is raw (it moves to the line's start by itself no longer).
#[derive(Clone)]
struct Say {
    raw: Arc<AtomicBool>,
}

impl Say {
    fn line(&self, text: &str) {
        let end = if self.raw.load(Ordering::SeqCst) {
            "\r\n"
        } else {
            "\n"
        };
        let mut err = std::io::stderr().lock();
        let _ = write!(err, "{text}{end}");
        let _ = err.flush();
    }
}

/// The session's title: `--title` when it is 1 to 64 characters without control characters, else the name of the
/// program without its folder.
pub fn title(asked: Option<&str>, program: &OsStr) -> String {
    if let Some(asked) = asked.filter(|t| mirror_title_ok(t)) {
        return asked.to_owned();
    }
    let name: String = Path::new(program)
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
        .chars()
        .filter(|c| !c.is_control())
        .take(MIRROR_TITLE_CHARS)
        .collect();
    if name.is_empty() {
        "program".to_owned()
    } else {
        name
    }
}

pub fn run(layout: &Layout, args: &RunArgs) -> ExitCode {
    let Some((program, rest)) = args.command.split_first() else {
        eprintln!("devtab: name the program after --: devtab run -- vim notes.md");
        return ExitCode::from(crate::run::EXIT_USAGE);
    };
    let say = Say {
        raw: Arc::new(AtomicBool::new(false)),
    };
    let size = tty::size().unwrap_or(DEFAULT_SIZE);
    let shown = shown(layout, &say);
    let piped = !std::io::stdin().is_terminal();
    // A terminal answers a program's request for the cursor's position on the input it gave `devtab`: only with both
    // on one. Without, `devtab` answers (Windows's pseudo console asks first and starts no program until told).
    let answer_cursor = piped || !std::io::stdout().is_terminal();
    let Some(Started {
        master,
        mut child,
        from_program,
        to_program,
        end_of_input,
    }) = start(program, rest, size, piped)
    else {
        return ExitCode::from(EXIT_NOT_STARTED);
    };

    let mirror = if shown {
        open_mirror(layout, &title(args.title.as_deref(), program), size, &say)
    } else {
        None
    };
    let mirror = Arc::new(mirror);

    // Raw only when the input is a terminal; a pipe or a file is copied as it is.
    let raw = (!piped).then(tty::Raw::enter).and_then(Result::ok);
    say.raw.store(raw.is_some(), Ordering::SeqCst);

    // Never dropped: portable-pty's writer sends a line end and an end of file when it goes, bytes the input did not
    // have (the end of a person's terminal is not the program's either).
    let to_program = Arc::new(Mutex::new(to_program));
    std::mem::forget(Arc::clone(&to_program));
    let answers = answer_cursor.then(|| Arc::clone(&to_program));
    spawn("devtab-run-input", move || {
        copy_input(&to_program, piped, end_of_input);
    });
    let (read_tx, read_rx) = mpsc::channel::<bool>();
    let copy = mirror.clone();
    spawn("devtab-run-output", move || {
        copy_output(
            from_program,
            Option::as_ref(&copy),
            answers.as_deref(),
            &read_tx,
        );
    });
    let done = Arc::new(AtomicBool::new(false));
    if size_known() {
        let master = Mutex::new(master);
        let (copy, stop) = (mirror.clone(), done.clone());
        spawn("devtab-run-size", move || {
            follow_size(&master, Option::as_ref(&copy), &stop, size);
        });
    } else {
        // Kept open until the end: the program's terminal lives as long as its master side.
        std::mem::forget(master);
    }

    let ended = tty::wait(child.as_mut());
    done.store(true, Ordering::SeqCst);
    // What the program wrote before its end is still on its way.
    let clock = WaitClock::from_env();
    let mut quiet_since = clock.now_ms();
    loop {
        match read_rx.recv_timeout(Duration::from_millis(WAIT_SLICE_MS)) {
            Ok(true) => quiet_since = clock.now_ms(),
            Ok(false) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if clock.now_ms().saturating_sub(quiet_since) >= EXIT_DRAIN_MS {
                    break;
                }
            }
        }
    }
    let (code, shell_code) = match ended {
        Ok(ended) => (ended.code, ended.shell_code()),
        Err(_) => (None, 1),
    };
    if let Some(m) = Option::as_ref(&mirror) {
        m.finish(code, MIRROR_FLUSH_MS, &clock);
    }
    drop(raw);
    // `devtab` ends with the program's code: its low byte on macOS and Linux, the whole code on Windows.
    tty::exit(shell_code)
}

/// Whether the terminal shows sessions: off, or no companion, says so on stderr and runs the program without a mirror.
fn shown(layout: &Layout, say: &Say) -> bool {
    match admin(layout, &AdminRequest::TerminalStatus) {
        Ok(value) => match serde_json::from_value::<TerminalShown>(value) {
            Ok(shown) if shown.position == TerminalPosition::Off => {
                say.line(OFF_LINE);
                false
            }
            Ok(_) => true,
            Err(_) => {
                say.line(NOT_RUNNING_LINE);
                false
            }
        },
        Err(crate::run::Fail(code, _)) if code == EXIT_NOT_RUNNING => {
            say.line(NOT_RUNNING_LINE);
            false
        }
        Err(crate::run::Fail(_, message)) => {
            say.line(&format!("devtab: {message}"));
            false
        }
    }
}

fn open_mirror(layout: &Layout, title: &str, size: (u16, u16), say: &Say) -> Option<Mirror> {
    let tell = say.clone();
    let lost = Box::new(move |why| {
        tell.line(match why {
            Lost::Position => TURNED_OFF_LINE,
            Lost::Stopped => STOPPED_LINE,
        });
    });
    match Mirror::open(layout, title, size, lost) {
        Ok(mirror) => Some(mirror),
        Err(NotOpened::NotRunning) => {
            say.line(NOT_RUNNING_LINE);
            None
        }
        Err(NotOpened::Refused { code, .. }) if code == "terminal-not-allowed" => {
            say.line(OFF_LINE);
            None
        }
        Err(NotOpened::Refused { message, .. }) => {
            say.line(&format!("devtab: {message}"));
            None
        }
    }
}

/// The program in its pseudo terminal, and the ends `devtab run` keeps of it.
struct Started {
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    from_program: Box<dyn std::io::Read + Send>,
    to_program: Box<dyn std::io::Write + Send>,
    /// For input that is not a terminal: the program's terminal's end-of-input character ([`tty::piped`]).
    end_of_input: Option<u8>,
}

/// Starts the program as typed, in the current folder, with `devtab`'s environment and `TERM` when there is none;
/// says on stderr why it could not. With `piped` input, the program's terminal is set for it first.
fn start(
    program: &OsStr,
    args: &[std::ffi::OsString],
    size: (u16, u16),
    piped: bool,
) -> Option<Started> {
    let pty = native_pty_system()
        .openpty(PtySize {
            rows: size.1,
            cols: size.0,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| eprintln!("devtab: no pseudo terminal could be opened: {e}"))
        .ok()?;
    // Before the program starts: what it sets on its terminal itself stays as it set it.
    let end_of_input = if piped {
        tty::piped(pty.master.as_ref())
    } else {
        None
    };
    let mut command = CommandBuilder::new(program);
    command.args(args);
    if std::env::var_os("TERM").is_none() {
        command.env("TERM", "xterm-256color");
    }
    if let Ok(here) = std::env::current_dir() {
        command.cwd(here);
    }
    let mut child = pty
        .slave
        .spawn_command(command)
        .map_err(|e| {
            eprintln!(
                "devtab: {} could not be started: {e}",
                program.to_string_lossy()
            );
        })
        .ok()?;
    // Only the program holds its side: its end closes the terminal, and the output ends.
    drop(pty.slave);
    let (Ok(from_program), Ok(to_program)) =
        (pty.master.try_clone_reader(), pty.master.take_writer())
    else {
        eprintln!("devtab: the program's terminal cannot be read");
        let _ = child.kill();
        return None;
    };
    Some(Started {
        master: pty.master,
        child,
        from_program,
        to_program,
        end_of_input,
    })
}

/// The program's output to stdout and to the mirror, until its terminal closes; `read` hears of each piece and, with
/// `false`, of the end. With `answers`, the program's requests for the cursor's position are answered there and
/// taken out of the output.
fn copy_output(
    mut from_program: Box<dyn std::io::Read + Send>,
    mirror: Option<&Mirror>,
    answers: Option<&ToProgram>,
    read: &mpsc::Sender<bool>,
) {
    let mut out = std::io::stdout().lock();
    let mut out_ok = true;
    let mut show = |data: &[u8]| {
        // A closed stdout stops the screen, not the program.
        out_ok = out_ok && out.write_all(data).and_then(|()| out.flush()).is_ok();
        if let Some(m) = mirror {
            m.output(data);
        }
    };
    let mut requests = CursorRequests::default();
    let mut buf = vec![0u8; devtab_companion_api::admin::MIRROR_DATA_BYTES];
    loop {
        match from_program.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let Some(to_program) = answers else {
                    show(&buf[..n]);
                    let _ = read.send(true);
                    continue;
                };
                let (data, asked) = requests.pass(&buf[..n], true);
                if !data.is_empty() {
                    show(&data);
                }
                for _ in 0..asked {
                    let mut to_program = lock(to_program);
                    let _ = to_program
                        .write_all(CURSOR_ANSWER)
                        .and_then(|()| to_program.flush());
                }
                let _ = read.send(true);
            }
        }
    }
    let rest = requests.rest();
    if !rest.is_empty() {
        show(&rest);
    }
    let _ = read.send(false);
}

/// The writer to the program's terminal: the input's copy and the answers to the cursor's position share it.
type ToProgram = Mutex<Box<dyn std::io::Write + Send>>;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn spawn(name: &str, body: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(body);
}

/// The person's keys to the program, until the input ends. Input that is not a terminal (`piped`) goes as its terminal
/// takes it typed ([`tty::typed`]) and ends for the program too: with `end`, what ends it for the program goes after
/// the last byte ([`tty::end_of_input`]).
fn copy_input(to_program: &ToProgram, piped: bool, end: Option<u8>) {
    let mut input = std::io::stdin().lock();
    let mut buf = [0u8; 8192];
    let mut last = None;
    let ended = loop {
        match input.read(&mut buf) {
            Ok(0) | Err(_) => break true,
            Ok(n) => {
                let read = &buf[..n];
                let typed = if piped {
                    tty::typed(read, last)
                } else {
                    Cow::Borrowed(read)
                };
                if lock(to_program).write_all(&typed).is_err() {
                    break false;
                }
                last = read.last().copied();
            }
        }
    };
    if let (true, Some(end)) = (ended, end) {
        let mut to_program = lock(to_program);
        let _ = to_program
            .write_all(&tty::end_of_input(last, end))
            .and_then(|()| to_program.flush());
    }
}

fn size_known() -> bool {
    tty::size().is_some()
}

/// Every `SIZE_POLL_MS`, the terminal's size; a new one goes to the program and to the mirror.
fn follow_size(
    master: &Mutex<Box<dyn MasterPty + Send>>,
    mirror: Option<&Mirror>,
    done: &AtomicBool,
    mut last: (u16, u16),
) {
    while !done.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(SIZE_POLL_MS));
        let Some(now) = tty::size() else {
            continue;
        };
        if now == last {
            continue;
        }
        last = now;
        let resized = master
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .resize(PtySize {
                rows: now.1,
                cols: now.0,
                pixel_width: 0,
                pixel_height: 0,
            });
        if resized.is_ok()
            && let Some(m) = mirror
        {
            m.resize(now.0, now.1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn the_title_is_the_asked_one_or_the_program_s_name() {
        let vim = OsString::from("/usr/bin/vim");
        assert_eq!(title(Some("build"), &vim), "build");
        assert_eq!(title(None, &vim), "vim");
        assert_eq!(title(Some(""), &vim), "vim");
        assert_eq!(title(Some(&"x".repeat(65)), &vim), "vim");
        assert_eq!(title(Some("a\u{1b}[31m"), &vim), "vim");
        assert_eq!(
            title(None, &OsString::from(&"y".repeat(80))),
            "y".repeat(64)
        );
        assert_eq!(title(None, &OsString::from("")), "program");
    }
}
