//! The pause before the server starts again after it failed (D51). A failed server ends `devtabd`
//! (`server::EXIT_SERVER_FAILED`) and launchd or the relay starts a new one; a server that fails at every start would
//! so go round as fast as they allow. As before the server moved inside, the pause grows: 1, 2, 4 … 60 seconds after
//! the first, second, third … failure in a row, counted from that failure. The count is kept across processes in
//! `server-failures.json` (the count and a time, nothing else) and starts again when the server ran longer than
//! [`RESET_AFTER_MS`] before it failed, or when it failed more than [`FORGET_AFTER_MS`] after the previous failure (a
//! count left from last week does not make today's first failure wait a minute). A `devtabd` started within the
//! pause waits out the rest of it before it starts its server, with its sockets open: the server is `restarting`
//! meanwhile and the page told `server-restarting`.

use crate::clock::Clock;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

/// A server that ran longer than this before it failed starts the count again.
pub const RESET_AFTER_MS: u64 = 60_000;

/// A failure more than this after the previous one starts the count again: ten minutes.
pub const FORGET_AFTER_MS: u64 = 600_000;

/// The pause after the `failures`-th failure in a row (1-based): 1, 2, 4 … 60 seconds; none before the first.
pub fn backoff_ms(failures: u32) -> u64 {
    match failures {
        0 => 0,
        n => 1000u64.saturating_mul(1u64 << (n - 1).min(6)).min(60_000),
    }
}

/// `server-failures.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    /// Failures in a row.
    failures: u32,
    /// When the last one happened (milliseconds since the Unix epoch).
    last_ms: u64,
}

/// The count of failures in a row, kept in the state folder.
pub struct Restarts {
    path: PathBuf,
    clock: Arc<dyn Clock>,
}

impl Restarts {
    pub fn new(path: PathBuf, clock: Arc<dyn Clock>) -> Self {
        Self { path, clock }
    }

    /// A file that cannot be read counts as no failure: the pause is a courtesy, never a reason not to start.
    fn read(&self) -> Option<Record> {
        serde_json::from_slice(&std::fs::read(&self.path).ok()?).ok()
    }

    /// Failures in a row so far.
    pub fn failures(&self) -> u32 {
        self.read().map_or(0, |r| r.failures)
    }

    /// What is left of the pause after the last failure: 0 when there was none or the pause is over.
    pub fn pause_ms(&self) -> u64 {
        let Some(record) = self.read() else { return 0 };
        let since = self.clock.now_ms().saturating_sub(record.last_ms);
        backoff_ms(record.failures).saturating_sub(since)
    }

    /// Waits out [`Restarts::pause_ms`] and returns how long that was.
    pub fn wait(&self) -> u64 {
        let pause = self.pause_ms();
        if pause > 0 {
            self.clock.sleep_ms(pause);
        }
        pause
    }

    /// Records a failure of a server started at `started_ms`, before the process ends. One that could not be written
    /// costs only the pause.
    pub fn record_failure(&self, started_ms: u64) {
        let now = self.clock.now_ms();
        let ran = now.saturating_sub(started_ms);
        let before = match self.read() {
            Some(last)
                if ran <= RESET_AFTER_MS && now.saturating_sub(last.last_ms) <= FORGET_AFTER_MS =>
            {
                last.failures
            }
            _ => 0,
        };
        let record = Record {
            failures: before.saturating_add(1),
            last_ms: now,
        };
        if let Ok(bytes) = serde_json::to_vec(&record) {
            let _ = crate::dirs::write_private(&self.path, &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ManualClock;

    fn restarts(name: &str) -> (Restarts, Arc<ManualClock>, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "devtabd-restarts-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let clock = Arc::new(ManualClock::at(1_000_000));
        let path = dir.join("server-failures.json");
        (Restarts::new(path.clone(), clock.clone()), clock, dir)
    }

    #[test]
    fn the_pause_doubles_up_to_a_minute() {
        let pauses: Vec<u64> = (0..=9).map(backoff_ms).collect();
        assert_eq!(
            pauses,
            [
                0, 1000, 2000, 4000, 8000, 16_000, 32_000, 60_000, 60_000, 60_000
            ]
        );
        assert_eq!(backoff_ms(u32::MAX), 60_000);
    }

    /// Each round is one `devtabd`: it waits, starts its server, the server fails two seconds later, the process
    /// ends, and the next one is started 100 ms after.
    #[test]
    fn a_server_that_fails_at_every_start_waits_longer_each_time_across_processes() {
        let (r, clock, dir) = restarts("rounds");
        assert_eq!(r.wait(), 0, "nothing failed yet");
        let mut waits = Vec::new();
        for _ in 0..9 {
            let started = clock.now_ms();
            clock.advance(2000);
            r.record_failure(started);
            clock.advance(100);
            // A new process, a new reader of the same file.
            let next = Restarts::new(r.path.clone(), clock.clone());
            waits.push(next.wait());
        }
        assert_eq!(
            waits,
            [
                900, 1900, 3900, 7900, 15_900, 31_900, 59_900, 59_900, 59_900
            ]
        );
        assert_eq!(r.failures(), 9);
        let text = std::fs::read_to_string(&r.path).unwrap();
        assert!(
            text.starts_with("{\"failures\":9,\"lastMs\":"),
            "the count and a time only: {text}"
        );
        assert_eq!(
            clock.sleeps(),
            [
                900, 1900, 3900, 7900, 15_900, 31_900, 59_900, 59_900, 59_900
            ]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_process_started_after_the_pause_does_not_wait() {
        let (r, clock, dir) = restarts("late");
        for _ in 0..3 {
            let started = clock.now_ms();
            clock.advance(10);
            r.record_failure(started);
        }
        assert_eq!(r.pause_ms(), 4000);
        clock.advance(3000);
        assert_eq!(r.pause_ms(), 1000);
        clock.advance(1000);
        assert_eq!(r.wait(), 0);
        assert!(clock.sleeps().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_server_that_ran_longer_than_a_minute_starts_the_count_again() {
        let (r, clock, dir) = restarts("reset");
        for _ in 0..5 {
            let started = clock.now_ms();
            clock.advance(1000);
            r.record_failure(started);
        }
        assert_eq!(r.failures(), 5);
        let started = clock.now_ms();
        clock.advance(RESET_AFTER_MS);
        r.record_failure(started);
        assert_eq!(r.failures(), 6, "a minute exactly is not longer");
        let started = clock.now_ms();
        clock.advance(RESET_AFTER_MS + 1);
        r.record_failure(started);
        assert_eq!(r.failures(), 1);
        assert_eq!(r.pause_ms(), 1000);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A count left from earlier: a week later the server fails in its first second, and only the pause of a first
    /// failure is waited.
    #[test]
    fn a_failure_long_after_the_previous_one_starts_the_count_again() {
        let (r, clock, dir) = restarts("forget");
        for _ in 0..7 {
            let started = clock.now_ms();
            clock.advance(1000);
            r.record_failure(started);
        }
        assert_eq!(r.failures(), 7);
        // Ten minutes after the previous failure exactly is not later: the count goes on.
        clock.advance(FORGET_AFTER_MS - 500);
        let started = clock.now_ms();
        clock.advance(500);
        r.record_failure(started);
        assert_eq!(r.failures(), 8, "ten minutes exactly is not later");
        // A week later, a server that ran half a second.
        clock.advance(7 * 24 * 3_600_000);
        let started = clock.now_ms();
        clock.advance(500);
        r.record_failure(started);
        assert_eq!(r.failures(), 1);
        assert_eq!(r.pause_ms(), 1000);
        clock.advance(100);
        let next = Restarts::new(r.path.clone(), clock.clone());
        assert_eq!(
            next.wait(),
            900,
            "the pause of a first failure, not a minute"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_read_is_no_reason_to_wait() {
        let (r, clock, dir) = restarts("broken");
        std::fs::write(&r.path, b"not json").unwrap();
        assert_eq!(r.wait(), 0);
        let started = clock.now_ms();
        r.record_failure(started);
        assert_eq!(r.failures(), 1, "written again from the start");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
