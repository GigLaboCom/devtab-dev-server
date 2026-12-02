//! Time through a clock: the real one, or a manual one in tests, so that rate limits, back-off and schedules are
//! tested without sleeping. A debug build's `devtabd` takes the time of a file instead when `DEVTAB_TEST_CLOCK` names
//! one ([`FileClock`]): the tests that run the real `devtabd` move its time themselves, never wait for it.

use devtab_companion_api::test_clock;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub trait Clock: Send + Sync {
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> u64;
    /// Waits `ms` milliseconds (the manual clock advances instead).
    fn sleep_ms(&self, ms: u64);
}

impl std::fmt::Debug for dyn Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Clock({} ms)", self.now_ms())
    }
}

/// The system clock.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        test_clock::system_ms()
    }

    fn sleep_ms(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

/// The clock of the `devtabd` process: the system clock, or in a debug build the [`FileClock`] that
/// `DEVTAB_TEST_CLOCK` names.
pub fn for_process() -> Arc<dyn Clock> {
    match test_clock::file_of(crate::env::inherited::var_os(test_clock::VAR)) {
        Some(path) => Arc::new(FileClock { path }),
        None => Arc::new(SystemClock),
    }
}

/// A test's clock in a file, read at every look (`devtab_companion_api::test_clock`, which says what the file
/// holds). A sleep ends when the time the file gives has moved on by that much: with a still time, only when the
/// test moves it.
pub struct FileClock {
    path: PathBuf,
}

impl Clock for FileClock {
    fn now_ms(&self) -> u64 {
        test_clock::read(&self.path)
    }

    fn sleep_ms(&self, ms: u64) {
        self.sleep_until(self.now_ms().saturating_add(ms));
    }
}

impl FileClock {
    /// Returns once the time the file gives is `until` or later.
    fn sleep_until(&self, until: u64) {
        loop {
            let now = self.now_ms();
            if now >= until {
                return;
            }
            std::thread::sleep(Duration::from_millis((until - now).min(10)));
        }
    }
}

/// A clock that moves only when told to.
#[derive(Default)]
pub struct ManualClock {
    now: AtomicU64,
    slept: Mutex<Vec<u64>>,
}

impl ManualClock {
    pub fn at(ms: u64) -> Self {
        Self {
            now: AtomicU64::new(ms),
            slept: Mutex::new(Vec::new()),
        }
    }

    pub fn advance(&self, ms: u64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }

    /// Every sleep asked for, in order.
    pub fn sleeps(&self) -> Vec<u64> {
        self.slept.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.now.load(Ordering::SeqCst)
    }

    fn sleep_ms(&self, ms: u64) {
        if let Ok(mut s) = self.slept.lock() {
            s.push(ms);
        }
        self.advance(ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sleep_on_a_still_test_clock_ends_when_the_test_moves_the_time() {
        let dir = std::env::temp_dir().join(format!("devtabd-clock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clock");
        test_clock::write(&path, "1000").unwrap();
        let clock = Arc::new(FileClock { path: path.clone() });
        assert_eq!(clock.now_ms(), 1000);
        let (done_tx, done) = std::sync::mpsc::channel();
        let sleeper = clock.clone();
        std::thread::spawn(move || {
            sleeper.sleep_until(1500);
            let _ = done_tx.send(sleeper.now_ms());
        });
        test_clock::write(&path, "1499").unwrap();
        test_clock::write(&path, "1500").unwrap();
        // The sleep ends only on the time the file gives: whenever it ends, the clock says 1500.
        assert_eq!(done.recv().unwrap(), 1500);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
