//! The terminal on Windows, through the console's API: raw mode is the input without line input, echo and Ctrl+C
//! handling, with virtual terminal input (keys as the escape sequences a program in the pseudo console reads), and
//! the output with virtual terminal processing; the size is the console window's.

#![allow(unsafe_code)]

use super::Ended;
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

pub fn piped(_master: &dyn portable_pty::MasterPty) -> Option<u8> {
    Some(SUB)
}

pub fn end_of_input(last: Option<u8>, end: u8) -> Vec<u8> {
    match last {
        None | Some(b'\n' | b'\r') => vec![end, b'\r'],
        Some(_) => vec![b'\r', end, b'\r'],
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

