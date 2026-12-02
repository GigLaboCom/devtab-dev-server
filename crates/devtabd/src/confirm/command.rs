//! A debug build's stand-in for the companion's window, for passes from the terminal (`DEVTAB_CONFIRMER`, read by
//! [`super::for_link`] only when `debug_assertions` are on): the program runs as `<program> <title>` with the lines
//! of the confirmation on its standard input; exit 0 is "Open", 1 "Cancel", 2 "not answered in time", anything
//! else "no window". It is stopped after the two minutes a window waits, or when the call is cancelled.

use super::{ANSWER_WITHIN_MS, Confirmer, Outcome, Request};
use std::ffi::OsString;
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub struct CommandConfirmer(pub OsString);

impl Confirmer for CommandConfirmer {
    fn available(&self) -> bool {
        true
    }

    fn confirm(&self, request: &Request, cancel: &AtomicBool) -> Outcome {
        let mut command = Command::new(&self.0);
        crate::sys::pass_only_standard_descriptors(&mut command);
        let Ok(mut child) = crate::env::inherited::restore(&mut command)
            .arg(&request.prompt.title)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return Outcome::Unavailable;
        };
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(request.prompt.lines.join("\n").as_bytes());
        }
        let deadline = Instant::now() + Duration::from_millis(ANSWER_WITHIN_MS);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return match status.code() {
                        Some(0) => Outcome::YES,
                        Some(1) => Outcome::No,
                        Some(2) => Outcome::TimedOut,
                        _ => Outcome::Unavailable,
                    };
                }
                Ok(None) => {}
                Err(_) => return Outcome::Unavailable,
            }
            let gone = cancel.load(Ordering::SeqCst);
            if gone || Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return if gone {
                    Outcome::Cancelled
                } else {
                    Outcome::TimedOut
                };
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::confirm::{Asked, Origin, Prompt};
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt as _;

    #[cfg(unix)]
    fn request() -> Request {
        Request {
            origin: Origin::Link,
            asked: Asked::OpenLink,
            prompt: Prompt {
                title: "Open a file from a link?".into(),
                lines: vec!["  File:           ~/notes/a.md".into()],
                answer: "a.md".into(),
            },
        }
    }

    #[test]
    #[cfg(unix)] // its stand-in is a shell script
    fn the_stand_in_answers_by_its_exit_code_and_reads_the_lines() {
        let dir = std::env::temp_dir().join(format!("devtab-confirm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let seen = dir.join("seen");
        let cancel = AtomicBool::new(false);
        for (code, outcome) in [
            (0, Outcome::YES),
            (1, Outcome::No),
            (2, Outcome::TimedOut),
            (7, Outcome::Unavailable),
        ] {
            let program = dir.join(format!("answer-{code}"));
            std::fs::write(
                &program,
                format!(
                    "#!/bin/sh\necho \"$1\" > '{}'\ncat >> '{}'\nexit {code}\n",
                    seen.display(),
                    seen.display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(
                CommandConfirmer(program.into_os_string()).confirm(&request(), &cancel),
                outcome
            );
            let text = std::fs::read_to_string(&seen).unwrap();
            assert!(
                text.starts_with("Open a file from a link?\n") && text.contains("~/notes/a.md"),
                "{text}"
            );
        }
        let missing = CommandConfirmer(dir.join("missing").into_os_string());
        assert_eq!(missing.confirm(&request(), &cancel), Outcome::Unavailable);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
