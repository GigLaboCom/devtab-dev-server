//! The messages for the person a program of the companion has not taken yet (with the request `menu-bar`), and
//! when it last asked: the same rules as macOS's (`macos.rs` keeps its own copy, older than this one). Pure Rust,
//! no system call.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The program counts as there when it asked this recently (it asks every three seconds).
const LISTENING: Duration = Duration::from_secs(10);
/// A message not taken in this long is dropped: told late, it would be about something long over.
const KEPT: Duration = Duration::from_secs(120);
/// At most this many messages wait.
const MAX_WAITING: usize = 20;

struct Inner {
    waiting: Vec<(Instant, String, String)>,
    asked: Option<Instant>,
}

/// The messages waiting, for one process.
pub struct Mailbox(Mutex<Inner>);

impl Mailbox {
    pub const fn new() -> Self {
        Self(Mutex::new(Inner {
            waiting: Vec::new(),
            asked: None,
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps a message (the last 20); whether it will be shown: the program asked within ten seconds.
    pub fn notify(&self, title: &str, body: &str) -> bool {
        let now = Instant::now();
        let mut m = self.lock();
        m.waiting.push((now, title.to_owned(), body.to_owned()));
        let over = m.waiting.len().saturating_sub(MAX_WAITING);
        m.waiting.drain(..over);
        m.asked
            .is_some_and(|asked| now.saturating_duration_since(asked) <= LISTENING)
    }

    /// The messages waiting, oldest first, taken (each is given once); notes that the program asked.
    pub fn take(&self) -> Vec<(String, String)> {
        let now = Instant::now();
        let mut m = self.lock();
        m.asked = Some(now);
        std::mem::take(&mut m.waiting)
            .into_iter()
            .filter(|(at, _, _)| now.saturating_duration_since(*at) <= KEPT)
            .map(|(_, title, body)| (title, body))
            .collect()
    }

    /// The messages waiting, oldest first, left in place.
    pub fn recorded(&self) -> Vec<(String, String)> {
        self.lock()
            .waiting
            .iter()
            .map(|(_, title, body)| (title.clone(), body.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_wait_for_the_program_which_takes_each_once() {
        let m = Mailbox::new();
        assert!(!m.notify("DevTab.Dev", "a test message"));
        assert_eq!(m.recorded().len(), 1);
        assert_eq!(
            m.take(),
            vec![("DevTab.Dev".to_owned(), "a test message".to_owned())]
        );
        assert!(m.take().is_empty());
        assert!(m.notify("DevTab.Dev", "a second message"));
        m.lock().waiting[0].0 = Instant::now()
            .checked_sub(KEPT + Duration::from_secs(1))
            .unwrap();
        assert!(m.take().is_empty());
        for n in 0..MAX_WAITING + 5 {
            m.notify("DevTab.Dev", &format!("message {n}"));
        }
        let kept = m.take();
        assert_eq!(kept.len(), MAX_WAITING);
        assert_eq!(kept[0].1, "message 5");
    }
}
