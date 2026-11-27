//! Confirming on `devtab`'s terminal (§3.3: no window — the person types the folder's name; no terminal — refused).
//! The supervisor writes the question to `devtab` over `admin.sock` (a `confirm` frame) and waits for the line the
//! person typed. Whether there is a terminal is what the system says about the `devtab` process (it has a
//! controlling terminal) and what `devtab` says about its own input; both must hold. A process that fakes a
//! terminal gets through — the remaining risk the specification names, the same as for any terminal.

use super::{ANSWER_WITHIN_MS, Confirmer, Outcome, Request};
use devtab_companion_api::admin::{AdminResponse, ConfirmAnswer};
use devtab_companion_api::frames::{read_frame, write_frame};
use std::os::unix::net::UnixStream;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// Asks one question and returns the line typed, or `None` (end of input, an error, time out).
pub trait Prompter: Send {
    fn ask(&mut self, lines: &[String], answer: &str) -> Option<String>;
}

/// The question over a `devtab` connection.
pub struct AdminPrompter {
    pub stream: UnixStream,
}

impl Prompter for AdminPrompter {
    fn ask(&mut self, lines: &[String], answer: &str) -> Option<String> {
        let question = AdminResponse::Confirm {
            lines: lines.to_vec(),
            answer: answer.to_owned(),
        };
        let bytes = serde_json::to_vec(&question).ok()?;
        write_frame(&mut self.stream, &bytes, 1 << 20).ok()?;
        self.stream
            .set_read_timeout(Some(Duration::from_millis(ANSWER_WITHIN_MS)))
            .ok()?;
        let reply = read_frame(&mut self.stream, 64 * 1024).ok()??;
        let _ = self.stream.set_read_timeout(None);
        serde_json::from_slice::<ConfirmAnswer>(&reply)
            .ok()
            .map(|a| a.typed)
    }
}

pub struct TtyConfirmer {
    tty: bool,
    prompter: Mutex<Box<dyn Prompter>>,
}

impl TtyConfirmer {
    /// `tty`: the caller has a terminal to ask on (by the system and by its own word).
    pub fn new(tty: bool, prompter: Box<dyn Prompter>) -> Self {
        Self {
            tty,
            prompter: Mutex::new(prompter),
        }
    }
}

impl Confirmer for TtyConfirmer {
    fn available(&self) -> bool {
        self.tty
    }

    fn confirm(&self, request: &Request, _cancel: &AtomicBool) -> Outcome {
        if !self.tty {
            return Outcome::Unavailable;
        }
        let mut lines = request.prompt.lines.clone();
        lines.push(String::new());
        lines.push(format!(
            "Type {} to confirm, or press Enter to cancel:",
            request.prompt.answer
        ));
        let typed = self
            .prompter
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ask(&lines, &request.prompt.answer);
        match typed {
            Some(t) if t.trim() == request.prompt.answer => Outcome::YES,
            Some(_) => Outcome::No,
            None => Outcome::TimedOut,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Asked, Origin, Prompt};
    use super::*;

    struct Typed(Option<&'static str>, Vec<String>);

    impl Prompter for Typed {
        fn ask(&mut self, lines: &[String], _answer: &str) -> Option<String> {
            self.1 = lines.to_vec();
            self.0.map(str::to_owned)
        }
    }

    fn request() -> Request {
        Request {
            origin: Origin::Terminal,
            asked: Asked::MakeWritable,
            prompt: Prompt {
                title: "t".into(),
                lines: vec!["Make writable: ~/w/shop".into()],
                answer: "shop".into(),
            },
        }
    }

    #[test]
    fn the_folder_name_confirms_anything_else_declines_and_no_terminal_refuses() {
        let cancel = AtomicBool::new(false);
        let yes = TtyConfirmer::new(true, Box::new(Typed(Some("shop\n"), Vec::new())));
        assert_eq!(yes.confirm(&request(), &cancel), Outcome::YES);
        let no = TtyConfirmer::new(true, Box::new(Typed(Some("y"), Vec::new())));
        assert_eq!(no.confirm(&request(), &cancel), Outcome::No);
        let gone = TtyConfirmer::new(true, Box::new(Typed(None, Vec::new())));
        assert_eq!(gone.confirm(&request(), &cancel), Outcome::TimedOut);
        let none = TtyConfirmer::new(false, Box::new(Typed(Some("shop"), Vec::new())));
        assert!(!none.available());
        assert_eq!(none.confirm(&request(), &cancel), Outcome::Unavailable);
    }
}
