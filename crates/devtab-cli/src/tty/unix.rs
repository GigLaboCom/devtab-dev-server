//! The terminal on unix, through `rustix::termios` (`tcgetattr`, `cfmakeraw`, `tcsetattr`, `tcgetwinsize`), and the
//! program's end through `waitpid`, which keeps the signal's number.

use super::Ended;
use rustix::termios::{OptionalActions, Termios, tcgetattr, tcgetwinsize, tcsetattr};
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
                .then(|| i32::try_from(status.exit_code()).unwrap_or(1)),
            signal: None,
        });
    };
    loop {
        match waitpid(Some(pid), WaitOptions::empty()) {
            Ok(Some((_, status))) => {
                if let Some(code) = status.exit_status() {
                    return Ok(Ended {
                        code: Some(code),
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
