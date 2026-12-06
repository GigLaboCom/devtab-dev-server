//! The person's terminal as `devtab run` uses it — raw mode on its input, its size — and the end of the program it
//! started, with the signal that ended it. What depends on the system is here and nowhere else in `devtab`: `unix.rs`
//! (`rustix`, no `unsafe`) and `windows.rs` (the console's API).

use std::borrow::Cow;
use std::io;
use std::process::ExitCode;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as imp;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as imp;

/// The terminal on stdin in raw mode: every key goes to the program at once, without line editing or echo.
pub struct Raw {
    _saved: imp::Raw,
}

impl Raw {
    /// Puts the terminal on stdin into raw mode; `Drop` puts back what was there.
    pub fn enter() -> io::Result<Raw> {
        imp::Raw::enter().map(|saved| Raw { _saved: saved })
    }
}

/// The terminal's size on stdout: (columns, rows); None — not a terminal.
pub fn size() -> Option<(u16, u16)> {
    imp::size()
}

/// Sets the program's terminal `master` for input that is not a terminal, before the program starts, and gives the
/// character that ends that input for the program; None — the input does not end for it. Unix: no echo (what comes
/// out is what the program writes, not the input again), line input as it was, and the terminal's end-of-input
/// character (`VEOF`). Windows: Ctrl+Z, a console's end of input; the console echoes what comes, as it does for keys.
pub fn piped(master: &dyn portable_pty::MasterPty) -> Option<u8> {
    imp::piped(master)
}

/// Bytes of input that is not a terminal as the program's terminal takes them typed, after the byte `before`. Unix: as
/// they are. Windows: a line ends with Enter, so `\r\n` and a lone `\n` (a pipe's line ends, either kind) become `\r`;
/// a console takes `\n` as Ctrl+J, which ends no line.
pub fn typed(data: &[u8], before: Option<u8>) -> Cow<'_, [u8]> {
    imp::typed(data, before)
}

/// What ends the input for the program after its last byte `last`, with `end` from [`piped`]. Unix: the end-of-input
/// character ends a read, and a read that ends with nothing is the end: once after a line's end (or no input), twice
/// after a line not ended (the first gives the program that line, without a line end). Windows: Ctrl+Z and Enter on
/// a line of their own, as a person types it (a line not ended is ended first).
pub fn end_of_input(last: Option<u8>, end: u8) -> Vec<u8> {
    imp::end_of_input(last, end)
}

/// How a program ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    /// Its exit code; none when a signal ended it. On Windows the process's code, an unsigned 32-bit number.
    pub code: Option<i64>,
    /// The signal's number.
    pub signal: Option<i32>,
}

impl Ended {
    /// The exit code a shell gives for it: the program's own, or 128 + the signal's number.
    pub fn shell_code(self) -> i64 {
        match (self.code, self.signal) {
            (Some(code), _) => code,
            (None, Some(signal)) => 128 + i64::from(signal),
            (None, None) => 1,
        }
    }
}

/// How `devtab run` itself ends, given the code a shell gives for the program's end ([`Ended::shell_code`]): on macOS
/// and Linux its low byte, all a process's exit status holds there; on Windows the whole code, as `ExitProcess` takes
/// it (`%ERRORLEVEL%` and `$LASTEXITCODE` show it as the program left it).
pub fn exit(code: i64) -> ExitCode {
    imp::exit(code)
}

/// Waits for the program to end.
pub fn wait(child: &mut dyn portable_pty::Child) -> io::Result<Ended> {
    imp::wait(child)
}

#[cfg(test)]
mod tests {
    use super::Ended;

    #[test]
    fn a_signal_is_128_and_its_number() {
        let ended = |code, signal| Ended { code, signal }.shell_code();
        assert_eq!(ended(Some(3), None), 3);
        assert_eq!(ended(None, Some(15)), 143);
        assert_eq!(ended(None, Some(2)), 130);
        assert_eq!(ended(None, None), 1);
        // Windows: the unsigned code, whole.
        assert_eq!(ended(Some(3_221_225_786), None), 3_221_225_786);
    }
}
