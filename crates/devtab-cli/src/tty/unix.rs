//! The terminal on unix, through `rustix::termios` (`tcgetattr`, `cfmakeraw`, `tcsetattr`, `tcgetwinsize`), and the
//! program's end through `waitpid`, which keeps the signal's number.

use super::Ended;
use rustix::termios::{OptionalActions, Termios, tcgetattr, tcgetwinsize, tcsetattr};
use std::borrow::Cow;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

pub struct Raw {
    fd: OwnedFd,
    saved: Termios,
}

impl Raw {
    pub fn enter() -> io::Result<Raw> {
        Self::enter_on(io::stdin().as_fd())
    }

    /// Raw mode on the terminal `fd`.
    pub(super) fn enter_on(fd: BorrowedFd<'_>) -> io::Result<Raw> {
        let fd = fd.try_clone_to_owned()?;
        let saved = tcgetattr(&fd)?;
        let mut raw = saved.clone();
        raw.make_raw();
        tcsetattr(&fd, OptionalActions::Now, &raw)?;
        Ok(Raw { fd, saved })
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        let _ = tcsetattr(&self.fd, OptionalActions::Now, &self.saved);
    }
}

pub fn size() -> Option<(u16, u16)> {
    let size = tcgetwinsize(io::stdout()).ok()?;
    (size.ws_col > 0 && size.ws_row > 0).then_some((size.ws_col, size.ws_row))
}

/// The program's terminal is opened by its name for this alone and closed again (`O_NOCTTY`: it never becomes
/// `devtab`'s own terminal; held open, it would keep the output from ending with the program).
pub fn piped(master: &dyn portable_pty::MasterPty) -> Option<u8> {
    use rustix::fs::{Mode, OFlags, open};
    use rustix::termios::{LocalModes, SpecialCodeIndex};
    let name = master.tty_name()?;
    let fd = open(
        &name,
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let mut modes = tcgetattr(&fd).ok()?;
    modes.local_modes -=
        LocalModes::ECHO | LocalModes::ECHOE | LocalModes::ECHOK | LocalModes::ECHONL;
    tcsetattr(&fd, OptionalActions::Now, &modes).ok()?;
    let end = modes.special_codes[SpecialCodeIndex::VEOF];
    // Turned off (`_POSIX_VDISABLE`): 0 on Linux, 0xff on macOS.
    (!matches!(end, 0 | 0xff)).then_some(end)
}

pub fn typed(data: &[u8], _before: Option<u8>) -> Cow<'_, [u8]> {
    Cow::Borrowed(data)
}

pub fn end_of_input(last: Option<u8>, end: u8) -> Vec<u8> {
    match last {
        None | Some(b'\n' | b'\r') => vec![end],
        Some(_) => vec![end, end],
    }
}

/// The low byte: what a unix process's exit status holds (a code of 256 is 0 there too).
pub fn exit(code: i64) -> std::process::ExitCode {
    std::process::ExitCode::from(u8::try_from(code.rem_euclid(256)).unwrap_or(1))
}

pub fn wait(child: &mut dyn portable_pty::Child) -> io::Result<Ended> {
    use rustix::process::{Pid, WaitOptions, waitpid};
    let pid = child
        .process_id()
        .and_then(|p| i32::try_from(p).ok())
        .and_then(Pid::from_raw);
    let Some(pid) = pid else {
        // The program is gone already: what portable-pty says, without the signal's number.
        let status = child.wait()?;
        return Ok(Ended {
            code: status
                .signal()
                .is_none()
                .then(|| i64::from(status.exit_code())),
            signal: None,
        });
    };
    loop {
        match waitpid(Some(pid), WaitOptions::empty()) {
            Ok(Some((_, status))) => {
                if let Some(code) = status.exit_status() {
                    return Ok(Ended {
                        code: Some(i64::from(code)),
                        signal: None,
                    });
                }
                if let Some(signal) = status.terminating_signal() {
                    return Ok(Ended {
                        code: None,
                        signal: Some(signal),
                    });
                }
            }
            Ok(None) | Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use portable_pty::{PtySize, native_pty_system};

    /// The modes that make a terminal raw or not, comparable. `PENDIN` is left out: it is no mode but the kernel's
    /// note that input waits to be typed again, which a BSD kernel sets itself when line editing comes back on.
    fn modes(fd: &std::fs::File) -> String {
        use rustix::termios::{LocalModes, SpecialCodeIndex as I};
        let t = tcgetattr(fd).unwrap();
        let codes = &t.special_codes;
        format!(
            "{:?} {:?} {:?} {:?} {:?}",
            t.input_modes,
            t.output_modes,
            t.control_modes,
            t.local_modes - LocalModes::PENDIN,
            (
                codes[I::VMIN],
                codes[I::VTIME],
                codes[I::VINTR],
                codes[I::VEOF]
            )
        )
    }

    #[test]
    fn the_input_ends_at_a_line_s_start() {
        assert_eq!(end_of_input(None, 4), vec![4]);
        assert_eq!(end_of_input(Some(b'\n'), 4), vec![4]);
        assert_eq!(end_of_input(Some(b'\r'), 4), vec![4]);
        assert_eq!(end_of_input(Some(b'x'), 4), vec![4, 4]);
    }

    #[test]
    fn piped_input_goes_as_it_is() {
        assert!(matches!(
            typed(b"two\r\nlines\n", Some(b'\r')),
            Cow::Borrowed(b"two\r\nlines\n")
        ));
    }

    #[test]
    fn piped_input_has_no_echo_and_an_end() {
        use rustix::termios::LocalModes;
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        // Ctrl+D, a terminal's own.
        assert_eq!(piped(pair.master.as_ref()), Some(4));
        let name = pair.master.tty_name().expect("the terminal's name");
        let terminal = std::fs::File::open(name).unwrap();
        let local = tcgetattr(&terminal).unwrap().local_modes;
        assert!(!local.contains(LocalModes::ECHO), "no echo");
        assert!(local.contains(LocalModes::ICANON), "line input as it was");
    }

    #[test]
    fn raw_mode_restores() {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let name = pair.master.tty_name().expect("the terminal's name");
        let terminal = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(name)
            .unwrap();
        let before = modes(&terminal);
        let raw = Raw::enter_on(terminal.as_fd()).unwrap();
        let during = tcgetattr(&terminal).unwrap();
        assert!(
            !during.local_modes.intersects(
                rustix::termios::LocalModes::ICANON | rustix::termios::LocalModes::ECHO
            ),
            "raw: no line editing, no echo"
        );
        assert_ne!(modes(&terminal), before);
        drop(raw);
        assert_eq!(modes(&terminal), before);
    }
}
