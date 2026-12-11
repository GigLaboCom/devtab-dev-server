//! When the update asks (research §3.2), as data and on the supervisor's clocks:
//!
//! - the first tick 5 to 15 minutes after the start, by chance: the server is up by then, and a supervisor that its
//!   server's failures start again and again does not ask each time;
//! - then a tick every hour, 50 to 70 minutes apart by chance, so that machines switched on at nine do not all ask
//!   at once;
//! - a tick asks only when 24 hours have passed since the last check a source answered (`update-state.json`, so it
//!   holds across restarts); a check that failed changes nothing there, so the next tick asks again.
//!
//! The ticks are counted on the awake clock (`Clock::awake_ms`), the 24 hours on the wall clock: a machine waking up
//! after a night does not ask the moment it wakes, and a day still passes while it sleeps.

const MINUTE_MS: u64 = 60_000;

/// The first tick: at least this long after the start…
pub const FIRST_AFTER_MS: u64 = 5 * MINUTE_MS;
/// …and at most this much later again.
pub const FIRST_SPREAD_MS: u64 = 10 * MINUTE_MS;
/// The ticks after it: this long apart, less half the spread, plus a share of it by chance.
pub const TICK_MS: u64 = 60 * MINUTE_MS;
pub const TICK_SPREAD_MS: u64 = 20 * MINUTE_MS;
/// A check a source answered holds this long.
pub const DAY_MS: u64 = 24 * 60 * MINUTE_MS;

/// The next tick, on the awake clock.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Schedule {
    next: Option<u64>,
}

impl Schedule {
    /// Whether a tick is due at `awake`; the first look sets the first tick. `chance(span)` is a number below `span`.
    pub fn due(&mut self, awake: u64, chance: &dyn Fn(u64) -> u64) -> bool {
        match self.next {
            None => {
                self.next = Some(awake + FIRST_AFTER_MS + chance(FIRST_SPREAD_MS));
                false
            }
            Some(next) if awake >= next => {
                self.next = Some(awake + TICK_MS - TICK_SPREAD_MS / 2 + chance(TICK_SPREAD_MS));
                true
            }
            Some(_) => false,
        }
    }

    /// When the next tick is, once the first look set it.
    pub fn next(&self) -> Option<u64> {
        self.next
    }
}

/// Whether a tick asks: no check a source answered yet, or 24 hours since the last (a wall clock that went back
/// counts as passed).
pub fn gate_open(last_ms: Option<u64>, now_ms: u64) -> bool {
    last_ms.is_none_or(|last| now_ms < last || now_ms - last >= DAY_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_tick_comes_five_to_fifteen_minutes_after_the_start() {
        for (chance, first) in [(0, 5), (FIRST_SPREAD_MS - 1, 15)] {
            let mut s = Schedule::default();
            assert!(!s.due(1_000, &|_| chance));
            let at = 1_000 + first * MINUTE_MS - u64::from(first == 15);
            assert_eq!(s.next(), Some(at));
            assert!(!s.due(at - 1, &|_| 0));
            assert!(s.due(at, &|_| 0));
        }
    }

    #[test]
    fn then_a_tick_every_fifty_to_seventy_minutes() {
        let mut s = Schedule::default();
        s.due(0, &|_| 0);
        let first = s.next().unwrap();
        assert!(s.due(first, &|_| 0));
        assert_eq!(s.next(), Some(first + 50 * MINUTE_MS));
        let second = s.next().unwrap();
        assert!(s.due(second + 3, &|_| TICK_SPREAD_MS - 1));
        assert_eq!(s.next(), Some(second + 3 + 70 * MINUTE_MS - 1));
    }

    #[test]
    fn a_day_after_the_last_answered_check() {
        assert!(gate_open(None, 5));
        assert!(!gate_open(Some(1_000), 1_000 + DAY_MS - 1));
        assert!(gate_open(Some(1_000), 1_000 + DAY_MS));
        // The wall clock was set back: asking is not held off for the difference.
        assert!(gate_open(Some(1_000), 999));
    }
}
