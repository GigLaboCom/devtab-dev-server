//! Rate and concurrency limits (§4.8, §5.5, S16): counted for the whole supervisor, not per connection, so that
//! opening more connections buys nothing.

use crate::clock::Clock;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// A token bucket: `rate` calls per second, bursts up to `rate`.
pub struct RateLimiter {
    rate: u64,
    clock: Arc<dyn Clock>,
    state: Mutex<(f64, u64)>,
}

impl RateLimiter {
    pub fn new(rate: u64, clock: Arc<dyn Clock>) -> Self {
        let now = clock.now_ms();
        #[allow(clippy::cast_precision_loss)]
        let full = rate as f64;
        Self {
            rate,
            clock,
            state: Mutex::new((full, now)),
        }
    }

    /// Takes one token, or answers `rate-limited` with the time until the next one.
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    pub fn take(&self) -> Result<(), ErrorBody> {
        let now = self.clock.now_ms();
        let rate = self.rate as f64;
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let (tokens, last) = *state;
        let refilled = (tokens + (now.saturating_sub(last) as f64) * rate / 1000.0).min(rate);
        if refilled >= 1.0 {
            *state = (refilled - 1.0, now);
            Ok(())
        } else {
            *state = (refilled, now);
            let wait = ((1.0 - refilled) * 1000.0 / rate).ceil() as u64;
            Err(
                ErrorBody::new(ErrorCode::RateLimited, "too many calls; retry shortly")
                    .with_data(json!({"retryAfterMs": wait.max(1)})),
            )
        }
    }
}

/// A counted resource (browser connections).
pub struct Slots {
    max: usize,
    used: AtomicUsize,
}

/// A held slot; released on drop.
pub struct Slot<'a> {
    slots: &'a Slots,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.slots.used.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Slots {
    pub fn new(max: usize) -> Self {
        Self {
            max,
            used: AtomicUsize::new(0),
        }
    }

    pub fn try_take(&self) -> Option<Slot<'_>> {
        self.used
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n < self.max).then_some(n + 1)
            })
            .ok()
            .map(|_| Slot { slots: self })
    }

    pub fn in_use(&self) -> usize {
        self.used.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ManualClock;

    #[test]
    fn fifty_reads_a_second_then_rate_limited_until_time_passes() {
        let clock = Arc::new(ManualClock::at(1_000_000));
        let limiter = RateLimiter::new(50, clock.clone());
        for _ in 0..50 {
            limiter.take().unwrap();
        }
        let err = limiter.take().unwrap_err();
        assert_eq!(err.code, ErrorCode::RateLimited);
        assert_eq!(err.data.unwrap()["retryAfterMs"], 20);
        clock.advance(20);
        limiter.take().unwrap();
        assert!(limiter.take().is_err());
        clock.advance(1000);
        for _ in 0..50 {
            limiter.take().unwrap();
        }
    }

    #[test]
    fn slots_are_counted_and_released() {
        let slots = Slots::new(4);
        let held: Vec<_> = (0..4).map(|_| slots.try_take().unwrap()).collect();
        assert!(slots.try_take().is_none());
        drop(held);
        assert_eq!(slots.in_use(), 0);
        assert!(slots.try_take().is_some());
    }
}
