//! `devtab run` on Windows when its stdin is not a console, against a temporary `HOME` without a companion: the program
//! starts (`devtab` answers the pseudo console's request for the cursor's position, which no terminal of its own
//! would), gets the end of its input (Ctrl+Z and Enter) and ends, and `devtab` ends with the program's whole code. The
//! programs are `cmd /d /c echo`, `cmd /d /c exit` and `findstr` only.

#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// A guard against a hang only.
const PATIENCE: Duration = Duration::from_secs(120);

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// `devtab run -- program…` in a temporary home, its stdin a pipe with `input` that is then closed (`None`: `NUL`);
/// a `devtab` that does not end by itself is a failure. Its exit status and its stdout without the pseudo console's
/// escape sequences.
fn devtab_run(label: &str, program: &[&str], input: Option<&[u8]>) -> (ExitStatus, String) {
    let home = workspace()
        .join(".state/test-tmp")
        .join(format!("run-windows-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_devtab"))
        .arg("run")
        .arg("--")
        .args(program)
        .env("HOME", &home)
        .current_dir(&home)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    if let (Some(input), Some(mut pipe)) = (input, child.stdin.take()) {
        pipe.write_all(input).unwrap();
    }
    let mut stdout = child.stdout.take().unwrap();
    let read = std::thread::spawn(move || {
        let mut out = Vec::new();
        stdout.read_to_end(&mut out).unwrap();
        out
    });
    let deadline = Instant::now() + PATIENCE;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("devtab did not end by itself");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let out = read.join().unwrap();
    let _ = std::fs::remove_dir_all(&home);
    (status, visible(&out))
}

/// Text without escape sequences: CSI (`ESC [` … a letter) and OSC (`ESC ]` … BEL or `ESC \`).
fn visible(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() || c == '@' || c == '~' {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The lines of `text`, without their ends and trailing blanks.
fn lines(text: &str) -> Vec<&str> {
    text.lines().map(str::trim_end).collect()
}

#[test]
fn cli_starts_the_program_without_a_console() {
    let (status, out) = devtab_run("echo", &["cmd", "/d", "/c", "echo hi"], None);
    assert!(status.success(), "{status:?}: {out:?}");
    assert!(lines(&out).contains(&"hi"), "{out:?}");
}

#[test]
fn cli_input_ends_for_the_program_windows() {
    // `findstr /n` numbers what it found, so its own lines tell from the console's echo of the input.
    let (status, out) = devtab_run("one", &["findstr", "/n", "x"], Some(b"x"));
    assert!(status.success(), "{status:?}: {out:?}");
    assert!(lines(&out).contains(&"1:x"), "{out:?}");

    let (status, out) = devtab_run("lines", &["findstr", "/n", "."], Some(b"two\r\nlines\r\n"));
    assert!(status.success(), "{status:?}: {out:?}");
    let found = lines(&out);
    assert!(
        found.contains(&"1:two") && found.contains(&"2:lines"),
        "{out:?}"
    );

    // Nothing found: `findstr` ends with 1, after the end of an empty input.
    let (status, out) = devtab_run("empty", &["findstr", "/n", "x"], Some(b""));
    assert_eq!(status.code(), Some(1), "{out:?}");
}

#[test]
fn cli_input_lines_may_end_in_a_line_feed_windows() {
    let (status, out) = devtab_run("feeds", &["findstr", "/n", "."], Some(b"two\nlines\n"));
    assert!(status.success(), "{status:?}: {out:?}");
    let found = lines(&out);
    assert!(
        found.contains(&"1:two") && found.contains(&"2:lines"),
        "{out:?}"
    );
}

#[test]
fn cli_ends_with_the_program_s_whole_code_windows() {
    // 0xC000013A (3221225786), a console's Ctrl+C, which `cmd` takes as the signed -1073741510: `devtab` ends with all
    // of it, as the page gets it, not its low byte.
    let (status, out) = devtab_run("code", &["cmd", "/d", "/c", "exit -1073741510"], None);
    assert_eq!(
        status.code(),
        Some(0xC000_013A_u32.cast_signed()),
        "{out:?}"
    );
    // A code that fits in a byte, and one just above it.
    let (status, out) = devtab_run("small", &["cmd", "/d", "/c", "exit 3"], None);
    assert_eq!(status.code(), Some(3), "{out:?}");
    let (status, out) = devtab_run("byte", &["cmd", "/d", "/c", "exit 256"], None);
    assert_eq!(status.code(), Some(256), "{out:?}");
}
