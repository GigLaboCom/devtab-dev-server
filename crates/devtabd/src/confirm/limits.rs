//! Limits against nagging (§3.3, §4.8): one confirmation at a time for the whole supervisor
//! (`confirmation-busy`); after a decline, no new request from the page about the same folder for 30 seconds
//! (`rate-limited`); three declines of the page's requests within ten minutes turn the page's requests off until
//! `devtab resume-requests` (`confirmation-unavailable`, `reason: requests-off`). A window not answered in time
//! counts as a decline. The window to choose a folder (`crate::folder_window`) proposes nothing to decline, and the
//! person opens it with a click of their own: closing it is counted apart, turns nothing else off, and only holds the next
//! one back after [`WINDOWS_CLOSED`] within the same time. Kept in memory: a restart of the supervisor forgets them.

use crate::clock::Clock;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// No new request about the same folder this long after a decline.
pub const AFTER_DECLINE_MS: u64 = 30_000;
/// Declines counted within this window …
pub const DECLINE_WINDOW_MS: u64 = 10 * 60_000;
/// … turn the page's requests off at this many.
pub const DECLINES_TO_TURN_OFF: usize = 3;
/// So many windows to choose a folder closed within [`DECLINE_WINDOW_MS`]: the next one waits until the first of them is
/// that old.
pub const WINDOWS_CLOSED: usize = 5;

pub struct RequestLimits {
    clock: Arc<dyn Clock>,
    busy: AtomicBool,
    off: AtomicBool,
    /// The page's declines: when, and about what.
    declines: Mutex<Vec<(u64, String)>>,
    /// When the person closed a window to choose a folder.
    closed: Mutex<Vec<u64>>,
}

/// The one confirmation running; dropping it frees the slot.
pub struct Busy<'a>(&'a RequestLimits);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::SeqCst);
    }
}

/// The command a page's `confirmation-unavailable` names; `null` when it cannot be written for this system's shells.
pub fn unavailable(reason: &str, command: Option<&str>) -> ErrorBody {
    let message = match reason {
        "requests-off" => {
            "the page's requests are off after three declines; run `devtab resume-requests` in a terminal"
        }
        _ => "the companion cannot show its window; run the command in a terminal instead",
    };
    ErrorBody::new(ErrorCode::ConfirmationUnavailable, message)
        .with_data(json!({"reason": reason, "command": command}))
}

impl RequestLimits {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            busy: AtomicBool::new(false),
            off: AtomicBool::new(false),
            declines: Mutex::new(Vec::new()),
            closed: Mutex::new(Vec::new()),
        }
    }

    /// Whether a confirmation waits for the person's answer now.
    pub fn confirming(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    /// Whether the page's requests are off.
    pub fn requests_off(&self) -> bool {
        self.off.load(Ordering::SeqCst)
    }

    /// Before a page's request is looked at: refused while requests are off.
    pub fn page_allowed(&self) -> Result<(), ErrorBody> {
        if self.requests_off() {
            Err(unavailable("requests-off", Some("devtab resume-requests")))
        } else {
            Ok(())
        }
    }

    /// Takes the one slot, or `confirmation-busy`.
    pub fn begin(&self) -> Result<Busy<'_>, ErrorBody> {
        if self
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(ErrorBody::new(
                ErrorCode::ConfirmationBusy,
                "another confirmation is waiting for the person",
            ));
        }
        Ok(Busy(self))
    }

    /// A page's request about `key` (a canonical folder): `rate-limited` within 30 seconds of a decline of it.
    pub fn page_may_ask(&self, key: &str) -> Result<(), ErrorBody> {
        let now = self.clock.now_ms();
        let declines = self.declines.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, _)) = declines
            .iter()
            .rev()
            .find(|(at, k)| k == key && now.saturating_sub(*at) < AFTER_DECLINE_MS)
        {
            let wait = AFTER_DECLINE_MS - now.saturating_sub(*at);
            return Err(ErrorBody::new(
                ErrorCode::RateLimited,
                "the person declined this a moment ago; ask again later",
            )
            .with_data(json!({"retryAfterMs": wait})));
        }
        Ok(())
    }

    /// The person declined a page's request about `key` (or did not answer); the third in ten minutes turns the
    /// page's requests off. Returns whether they are off now.
    pub fn page_declined(&self, key: &str) -> bool {
        let now = self.clock.now_ms();
        let mut declines = self.declines.lock().unwrap_or_else(PoisonError::into_inner);
        declines.retain(|(at, _)| now.saturating_sub(*at) < DECLINE_WINDOW_MS);
        declines.push((now, key.to_owned()));
        if declines.len() >= DECLINES_TO_TURN_OFF {
            self.off.store(true, Ordering::SeqCst);
        }
        self.requests_off()
    }

    /// Before a window to choose a folder: `rate-limited` after too many closed ones.
    pub fn window_may_open(&self) -> Result<(), ErrorBody> {
        let now = self.clock.now_ms();
        let mut closed = self.closed.lock().unwrap_or_else(PoisonError::into_inner);
        closed.retain(|at| now.saturating_sub(*at) < DECLINE_WINDOW_MS);
        match closed.first() {
            Some(first) if closed.len() >= WINDOWS_CLOSED => {
                let wait = DECLINE_WINDOW_MS - now.saturating_sub(*first);
                Err(ErrorBody::new(
                    ErrorCode::RateLimited,
                    "the person closed this window several times; ask again later",
                )
                .with_data(json!({"retryAfterMs": wait})))
            }
            _ => Ok(()),
        }
    }

    /// The person closed a window to choose a folder without one.
    pub fn window_closed(&self) {
        self.closed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(self.clock.now_ms());
    }

    /// `devtab resume-requests`.
    pub fn resume(&self) {
        self.declines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.closed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.off.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ManualClock;

    #[test]
    fn one_at_a_time() {
        let limits = RequestLimits::new(Arc::new(ManualClock::at(0)));
        let first = limits.begin().unwrap();
        assert_eq!(
            limits.begin().err().unwrap().code,
            ErrorCode::ConfirmationBusy
        );
        drop(first);
        assert!(limits.begin().is_ok());
    }

    #[test]
    fn the_same_folder_waits_thirty_seconds_after_a_decline_another_does_not() {
        let clock = Arc::new(ManualClock::at(1_000_000));
        let limits = RequestLimits::new(clock.clone());
        limits.page_declined("/w/a");
        let e = limits.page_may_ask("/w/a").unwrap_err();
        assert_eq!(e.code, ErrorCode::RateLimited);
        assert_eq!(e.data.unwrap()["retryAfterMs"], 30_000);
        assert!(limits.page_may_ask("/w/b").is_ok());
        clock.advance(29_999);
        assert!(limits.page_may_ask("/w/a").is_err());
        clock.advance(1);
        assert!(limits.page_may_ask("/w/a").is_ok());
    }

    #[test]
    fn three_declines_in_ten_minutes_turn_the_page_off_until_resumed() {
        let clock = Arc::new(ManualClock::at(1_000_000));
        let limits = RequestLimits::new(clock.clone());
        assert!(!limits.page_declined("/a"));
        clock.advance(DECLINE_WINDOW_MS); // the first one falls out of the window
        assert!(!limits.page_declined("/b"));
        assert!(!limits.page_declined("/c"));
        assert!(limits.page_declined("/d"));
        let e = limits.page_allowed().unwrap_err();
        assert_eq!(e.code, ErrorCode::ConfirmationUnavailable);
        assert_eq!(e.data.as_ref().unwrap()["reason"], "requests-off");
        assert_eq!(
            e.data.as_ref().unwrap()["command"],
            "devtab resume-requests"
        );
        limits.resume();
        assert!(limits.page_allowed().is_ok());
        assert!(limits.page_may_ask("/d").is_ok());
    }

    #[test]
    fn five_closed_windows_hold_the_next_one_back_and_nothing_else() {
        let clock = Arc::new(ManualClock::at(1_000_000));
        let limits = RequestLimits::new(clock.clone());
        for _ in 0..WINDOWS_CLOSED {
            assert!(limits.window_may_open().is_ok());
            limits.window_closed();
            clock.advance(1_000);
        }
        let e = limits.window_may_open().unwrap_err();
        assert_eq!(e.code, ErrorCode::RateLimited);
        assert_eq!(
            e.data.unwrap()["retryAfterMs"],
            DECLINE_WINDOW_MS - 1_000 * WINDOWS_CLOSED as u64
        );
        assert!(limits.page_allowed().is_ok());
        assert!(limits.page_may_ask("/a").is_ok());
        // The first of them is ten minutes old: one more, not five.
        clock.advance(DECLINE_WINDOW_MS - 1_000 * WINDOWS_CLOSED as u64);
        assert!(limits.window_may_open().is_ok());
        limits.window_closed();
        assert!(limits.window_may_open().is_err());
        limits.resume();
        assert!(limits.window_may_open().is_ok());
    }
}
