//! The terminal on Windows, through the console's API: raw mode is the input without line input, echo and Ctrl+C
//! handling, with virtual terminal input (keys as the escape sequences a program in the pseudo console reads), and
//! the output with virtual terminal processing; the size is the console window's.

#![allow(unsafe_code)]

use super::Ended;
use std::borrow::Cow;
use std::io;
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Console::{
    CONSOLE_MODE, CONSOLE_SCREEN_BUFFER_INFO, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT,
    ENABLE_PROCESSED_INPUT, ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
    GetConsoleMode, GetConsoleScreenBufferInfo, GetStdHandle, STD_HANDLE, STD_INPUT_HANDLE,
    STD_OUTPUT_HANDLE, SetConsoleMode,
};

fn std_handle(which: STD_HANDLE) -> Option<HANDLE> {
    // SAFETY: GetStdHandle takes one of the constants and only returns the process's handle (or none).
    let handle = unsafe { GetStdHandle(which) };
    (!handle.is_null() && handle != INVALID_HANDLE_VALUE).then_some(handle)
}

/// The console's mode of `handle`; none when it is not a console.
fn mode_of(handle: HANDLE) -> Option<CONSOLE_MODE> {
    let mut mode: CONSOLE_MODE = 0;
    // SAFETY: `mode` is a valid place for the answer; a handle that is not a console makes the call fail.
    (unsafe { GetConsoleMode(handle, &raw mut mode) } != 0).then_some(mode)
}

fn set_mode(handle: HANDLE, mode: CONSOLE_MODE) -> io::Result<()> {
    // SAFETY: a handle GetStdHandle gave and a mode built from the one GetConsoleMode read.
    if unsafe { SetConsoleMode(handle, mode) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub struct Raw {
    input: HANDLE,
    input_mode: CONSOLE_MODE,
    output: Option<(HANDLE, CONSOLE_MODE)>,
}

impl Raw {
    pub fn enter() -> io::Result<Raw> {
        let not_console = || io::Error::other("the input is not a console");
        let input = std_handle(STD_INPUT_HANDLE).ok_or_else(not_console)?;
        let input_mode = mode_of(input).ok_or_else(not_console)?;
        let raw = (input_mode & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT))
            | ENABLE_VIRTUAL_TERMINAL_INPUT;
        set_mode(input, raw)?;
        let output = std_handle(STD_OUTPUT_HANDLE).and_then(|handle| {
            let mode = mode_of(handle)?;
            set_mode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING).ok()?;
            Some((handle, mode))
        });
        Ok(Raw {
            input,
            input_mode,
            output,
        })
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        let _ = set_mode(self.input, self.input_mode);
        if let Some((handle, mode)) = self.output {
            let _ = set_mode(handle, mode);
        }
    }
}

pub fn size() -> Option<(u16, u16)> {
    let handle = std_handle(STD_OUTPUT_HANDLE)?;
    // SAFETY: a plain structure of integers, which the call fills.
    let mut info: CONSOLE_SCREEN_BUFFER_INFO = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a valid place for the answer; a handle that is not a console makes the call fail.
    if unsafe { GetConsoleScreenBufferInfo(handle, &raw mut info) } == 0 {
        return None;
    }
    let window = info.srWindow;
    let columns = u16::try_from(i32::from(window.Right) - i32::from(window.Left) + 1).ok()?;
    let rows = u16::try_from(i32::from(window.Bottom) - i32::from(window.Top) + 1).ok()?;
    (columns > 0 && rows > 0).then_some((columns, rows))
}

/// Ctrl+Z.
const SUB: u8 = 0x1a;

#[allow(clippy::unnecessary_wraps)] // the same as on unix, where a terminal may have no end-of-input character
pub fn piped(_master: &dyn portable_pty::MasterPty) -> Option<u8> {
    Some(SUB)
}

pub fn typed(data: &[u8], before: Option<u8>) -> Cow<'_, [u8]> {
    if !data.contains(&b'\n') {
        return Cow::Borrowed(data);
    }
    let mut out = Vec::with_capacity(data.len());
    let mut previous = before;
    for &byte in data {
        match (byte, previous) {
            (b'\n', Some(b'\r')) => {}
            (b'\n', _) => out.push(b'\r'),
            _ => out.push(byte),
        }
        previous = Some(byte);
    }
    Cow::Owned(out)
}

pub fn end_of_input(last: Option<u8>, end: u8) -> Vec<u8> {
    match last {
        None | Some(b'\n' | b'\r') => vec![end, b'\r'],
        Some(_) => vec![b'\r', end, b'\r'],
    }
}

/// The whole code, an unsigned 32-bit number. `std`'s `ExitCode` holds a byte, so a larger code ends the process here
/// (`devtab run` asks last, after its console is set back), `std` handing `ExitProcess` the same 32 bits. Anything
/// outside an unsigned 32-bit number is 1.
pub fn exit(code: i64) -> std::process::ExitCode {
    match u8::try_from(code) {
        Ok(byte) => std::process::ExitCode::from(byte),
        Err(_) => std::process::exit(u32::try_from(code).unwrap_or(1).cast_signed()),
    }
}

/// A program on Windows ends with a code (no signals): the code is all of it, the unsigned number Windows gives.
pub fn wait(child: &mut dyn portable_pty::Child) -> io::Result<Ended> {
    let status = child.wait()?;
    Ok(Ended {
        code: Some(i64::from(status.exit_code())),
        signal: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use portable_pty::{CommandBuilder, PtySize, native_pty_system};
    use std::io::{Read as _, Write as _};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    /// The variable that makes [`console_helper`] run.
    const HELPER: &str = "DEVTAB_TEST_TTY_HELPER";
    /// A guard against a hang only.
    const PATIENCE: Duration = Duration::from_secs(120);

    /// The helper of `raw_mode_restores`: in a pseudo console of its own (a console without a window), the modes of
    /// its input and output before, in and after raw mode, and the console's size; for each line that comes, the size
    /// again, until a line `q`.
    #[test]
    #[ignore = "a process of its own for raw_mode_restores, which starts it"]
    fn console_helper() {
        if std::env::var_os(HELPER).is_none() {
            return;
        }
        let input = std_handle(STD_INPUT_HANDLE).expect("a console input");
        let output = std_handle(STD_OUTPUT_HANDLE).expect("a console output");
        let modes = || (mode_of(input).unwrap(), mode_of(output).unwrap());
        let before = modes();
        let raw = Raw::enter().unwrap();
        let during = modes();
        drop(raw);
        let after = modes();
        let (columns, rows) = size().unwrap();
        println!(
            "modes {} {} {} {} {} {} size {columns} {rows} end",
            before.0, before.1, during.0, during.1, after.0, after.1
        );
        std::io::stdout().flush().unwrap();
        loop {
            let mut line = String::new();
            if std::io::stdin().read_line(&mut line).unwrap_or(0) == 0 || line.trim() == "q" {
                break;
            }
            let (columns, rows) = size().unwrap();
            println!("resized {columns} {rows} end");
            std::io::stdout().flush().unwrap();
        }
    }

    /// Text without the pseudo console's escape sequences.
    fn visible(bytes: &[u8]) -> String {
        let text = String::from_utf8_lossy(bytes);
        let mut out = String::new();
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            if c != '\u{1b}' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('[') => {
                    for n in chars.by_ref() {
                        if ('@'..='~').contains(&n) {
                            break;
                        }
                    }
                }
                // To BEL or ESC \.
                Some(']') => {
                    let mut last = ' ';
                    for n in chars.by_ref() {
                        if n == '\u{7}' || (last == '\u{1b}' && n == '\\') {
                            break;
                        }
                        last = n;
                    }
                }
                _ => {}
            }
            out.push(' ');
        }
        out
    }

    /// The numbers between `word` and `end` on the helper's output.
    fn numbers(text: &str, word: &str) -> Option<Vec<u32>> {
        let start = text.find(word)? + word.len();
        let rest = &text[start..];
        let stop = rest.find("end")?;
        rest[..stop]
            .split_whitespace()
            .filter(|w| *w != "size")
            .map(|w| w.parse().ok())
            .collect()
    }

    #[test]
    fn the_input_ends_with_ctrl_z_on_a_line_of_its_own() {
        assert_eq!(end_of_input(None, SUB), b"\x1a\r");
        assert_eq!(end_of_input(Some(b'\n'), SUB), b"\x1a\r");
        assert_eq!(end_of_input(Some(b'x'), SUB), b"\r\x1a\r");
    }

    #[test]
    fn piped_lines_end_with_enter() {
        assert_eq!(typed(b"two\nlines\n", None), &b"two\rlines\r"[..]);
        assert_eq!(typed(b"two\r\nlines\r\n", None), &b"two\rlines\r"[..]);
        assert_eq!(typed(b"\r\r\n\n", None), &b"\r\r\r"[..]);
        // A line end cut between two reads.
        assert_eq!(typed(b"\nb", Some(b'\r')), &b"b"[..]);
        assert_eq!(typed(b"\nb", Some(b'a')), &b"\rb"[..]);
        assert!(matches!(typed(b"no line end\r", None), Cow::Borrowed(_)));
    }

    #[test]
    fn raw_mode_restores() {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 30,
                cols: 160,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let mut command = CommandBuilder::new(std::env::current_exe().unwrap());
        command.args([
            "--exact",
            "tty::windows::tests::console_helper",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ]);
        command.env(HELPER, "1");
        let mut child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut writer = pair.master.take_writer().unwrap();
        let (tx, chunks) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let deadline = Instant::now() + PATIENCE;
        let mut seen = Vec::new();
        // Answers the pseudo console's request for the cursor's position, as a terminal does, until `word` comes after
        // the first `from` bytes.
        let until =
            |word: &str, from: usize, seen: &mut Vec<u8>, writer: &mut dyn std::io::Write| loop {
                if let Some(found) = numbers(&visible(&seen[from..]), word) {
                    return found;
                }
                assert!(Instant::now() < deadline, "{word} in {:?}", visible(seen));
                if let Ok(chunk) = chunks.recv_timeout(Duration::from_millis(100)) {
                    if chunk.windows(4).any(|w| w == b"\x1b[6n") {
                        writer.write_all(b"\x1b[1;1R").unwrap();
                    }
                    seen.extend(chunk);
                }
            };
        let found = until("modes", 0, &mut seen, &mut *writer);
        let [
            before_in,
            before_out,
            during_in,
            during_out,
            after_in,
            after_out,
            columns,
            rows,
        ] = found[..]
        else {
            panic!("{found:?}");
        };
        assert_eq!(
            during_in & (ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT),
            0,
            "raw: no line input, no echo, Ctrl+C to the program"
        );
        assert_ne!(
            during_in & ENABLE_VIRTUAL_TERMINAL_INPUT,
            0,
            "keys as sequences"
        );
        assert_ne!(during_out & ENABLE_VIRTUAL_TERMINAL_PROCESSING, 0);
        assert_eq!(
            (after_in, after_out),
            (before_in, before_out),
            "the modes come back"
        );
        assert_eq!((columns, rows), (160, 30), "the console's size");
        pair.master
            .resize(PtySize {
                rows: 40,
                cols: 132,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        // The new size reaches the console on a path of its own, not with the input: asked again until it is there.
        loop {
            let from = seen.len();
            writer.write_all(b"\r").unwrap();
            if until("resized", from, &mut seen, &mut *writer) == [132, 40] {
                break;
            }
        }
        writer.write_all(b"q\r").unwrap();
        assert!(child.wait().unwrap().success());
    }
}
