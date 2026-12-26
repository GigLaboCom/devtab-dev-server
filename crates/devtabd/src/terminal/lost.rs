//! Sessions without a view: a running session of the page whose last view (attachment) left is kept, to be attached
//! to again, until the companion's setting says it has waited long enough — 24 hours by default, kept in
//! `terminal-lost.json`. Its clock runs from the moment the last view left, not from its last output; whether a
//! program runs in it does not matter (the owner's decision). It ends only once the machine was also awake
//! [`LOST_MIN_AWAKE_MS`] since then, so that after a sleep the page reconnects first. A session of the person has no
//! such clock: its view is the person's own terminal.
//!
//! The person sets it (`devtab terminal lost-after`, the menu bar) and so does the page (`terminal.setLostAfter`):
//! one file, the last writer wins, `by` and the journal say who wrote it. It guards nothing: a page that may keep a
//! shell may keep a view open as well.

pub use devtab_companion_api::admin::LostAfter;

use super::switch::SetBy;
use devtab_companion_api::later::write_keeping;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// The setting until someone changes it: 24 hours (the owner's decision).
pub const LOST_AFTER_DEFAULT_MS: u64 = 86_400_000;
/// How often the clocks of the sessions are looked at (the supervisor's minute).
pub const LOST_CHECK_MS: u64 = 60_000;
/// A session ends by the setting only once the companion was awake this long since its last view left.
pub const LOST_MIN_AWAKE_MS: u64 = 300_000;
/// How often the extension's background sends `terminal.lease`; an attachment younger than this is never dropped by
/// a lease that leaves it out.
pub const LEASE_INTERVAL_MS: u64 = 60_000;
/// A connection that sent a lease once and none for this long (on the awake clock) loses its attachments.
pub const LEASE_GRACE_MS: u64 = 180_000;

/// The problem `devtab status` and `devtab doctor` show for a `terminal-lost.json` that cannot be read.
pub const UNREADABLE: &str =
    "terminal-lost.json could not be read: sessions without a view end after 24 hours";

/// Since when a session has had no view: on the wall clock (the setting is hours on the clock) and on the awake
/// clock (`Clock::awake_ms`, which stands still while the machine sleeps).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WithoutView {
    pub since_wall_ms: u64,
    pub since_awake_ms: u64,
}

/// Whether a session without a view has run out of time: both the wall clock (the person's setting is in hours on
/// the clock) and the awake clock (at least `LOST_MIN_AWAKE_MS`, so that a page reconnects after the machine wakes).
pub fn ran_out(w: &WithoutView, after: LostAfter, now_wall_ms: u64, now_awake_ms: u64) -> bool {
    let Some(after_ms) = after.ms() else {
        return false;
    };
    now_wall_ms.saturating_sub(w.since_wall_ms) >= after_ms
        && now_awake_ms.saturating_sub(w.since_awake_ms) >= LOST_MIN_AWAKE_MS
}

/// When a session without a view ends by the setting, at the earliest: the wall clock's moment, or later while the
/// awake clock still has to run; `None` for never.
pub fn ends_at(
    w: &WithoutView,
    after: LostAfter,
    now_wall_ms: u64,
    now_awake_ms: u64,
) -> Option<u64> {
    let after_ms = after.ms()?;
    let by_wall = w.since_wall_ms.saturating_add(after_ms);
    let awake_left =
        LOST_MIN_AWAKE_MS.saturating_sub(now_awake_ms.saturating_sub(w.since_awake_ms));
    Some(by_wall.max(now_wall_ms.saturating_add(awake_left)))
}

/// The seam of when a session without a view ends by itself. The default ([`WallAndAwake`]): the setting on the
/// wall clock and `LOST_MIN_AWAKE_MS` awake, whether a program runs or not. Another: the awake clock alone.
pub trait LostPolicy: Send + Sync {
    fn ran_out(
        &self,
        w: &WithoutView,
        after: LostAfter,
        now_wall_ms: u64,
        now_awake_ms: u64,
    ) -> bool;
    fn ends_at(
        &self,
        w: &WithoutView,
        after: LostAfter,
        now_wall_ms: u64,
        now_awake_ms: u64,
    ) -> Option<u64>;
}

/// [`ran_out`] and [`ends_at`].
pub struct WallAndAwake;

impl LostPolicy for WallAndAwake {
    fn ran_out(
        &self,
        w: &WithoutView,
        after: LostAfter,
        now_wall_ms: u64,
        now_awake_ms: u64,
    ) -> bool {
        ran_out(w, after, now_wall_ms, now_awake_ms)
    }

    fn ends_at(
        &self,
        w: &WithoutView,
        after: LostAfter,
        now_wall_ms: u64,
        now_awake_ms: u64,
    ) -> Option<u64> {
        ends_at(w, after, now_wall_ms, now_awake_ms)
    }
}

/// The setting as kept in `terminal-lost.json`. Fields it does not know are passed over and stay in the file, so that
/// a later companion's file still reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LostChosen {
    pub lost_after: LostAfter,
    /// Milliseconds since the epoch; 0 for the default.
    pub since_ms: u64,
    #[serde(deserialize_with = "super::switch::set_by")]
    pub by: SetBy,
}

const DEFAULT: LostChosen = LostChosen {
    lost_after: LostAfter::DEFAULT,
    since_ms: 0,
    by: SetBy::Default,
};

/// What a change of the setting did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostSwitched {
    pub before: LostAfter,
    pub after: LostAfter,
    pub changed: bool,
    /// The setting could not be kept on disk.
    pub warning: Option<String>,
}

/// The setting, in memory and in its file.
pub struct LostSetting {
    path: PathBuf,
    chosen: Mutex<LostChosen>,
}

impl LostSetting {
    /// The setting as `terminal-lost.json` left it: no file — 24 hours (by `Default`, since 0); a file that cannot be
    /// read — the same, with the problem for `devtab status`.
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let (chosen, problem) = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<LostChosen>(&bytes) {
                Ok(c) => (c, None),
                Err(_) => (DEFAULT, Some(UNREADABLE.to_owned())),
            },
            Err(_) => (DEFAULT, None),
        };
        (
            Self {
                path,
                chosen: Mutex::new(chosen),
            },
            problem,
        )
    }

    pub fn current(&self) -> LostChosen {
        *self.chosen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets it and keeps it in `terminal-lost.json` (0600, a new file renamed over the old); in memory at once even
    /// when the file cannot be written (then `warning`). The same value again changes nothing.
    pub fn set(&self, after: LostAfter, by: SetBy, now_ms: u64) -> LostSwitched {
        let mut chosen = self.chosen.lock().unwrap_or_else(PoisonError::into_inner);
        let before = chosen.lost_after;
        if before == after {
            return LostSwitched {
                before,
                after,
                changed: false,
                warning: None,
            };
        }
        let next = LostChosen {
            lost_after: after,
            since_ms: now_ms,
            by,
        };
        *chosen = next;
        let before_it = std::fs::read(&self.path).ok();
        let warning = write_keeping(&next, before_it.as_deref())
            .ok()
            .and_then(|bytes| crate::dirs::write_private(&self.path, &bytes).ok())
            .is_none()
            .then(|| {
                "terminal-lost.json could not be written: the setting of sessions without a view lasts only until \
                 the companion stops"
                    .to_owned()
            });
        LostSwitched {
            before,
            after,
            changed: true,
            warning,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3_600_000;
    const MINUTE: u64 = 60_000;

    fn left_at(wall: u64, awake: u64) -> WithoutView {
        WithoutView {
            since_wall_ms: wall,
            since_awake_ms: awake,
        }
    }

    #[test]
    fn ran_out_needs_both_clocks() {
        let w = left_at(1_000_000, 5_000);
        // An hour and a minute on the wall clock, four minutes awake (the machine slept): not yet.
        let wall = 1_000_000 + 61 * MINUTE;
        assert!(!ran_out(&w, LostAfter::Hour1, wall, 5_000 + 4 * MINUTE));
        // Five more minutes awake: now.
        let wall = wall + 5 * MINUTE;
        assert!(ran_out(&w, LostAfter::Hour1, wall, 5_000 + 9 * MINUTE));
        // Awake long enough but the wall clock is short of the hour: not yet.
        assert!(!ran_out(
            &w,
            LostAfter::Hour1,
            1_000_000 + 59 * MINUTE,
            5_000 + 59 * MINUTE
        ));
    }

    #[test]
    fn never_has_no_end() {
        let w = left_at(0, 0);
        let week = 7 * 24 * HOUR;
        assert!(!ran_out(&w, LostAfter::Never, 10 * week, 10 * week));
        assert_eq!(ends_at(&w, LostAfter::Never, week, week), None);
    }

    #[test]
    fn the_end_is_the_wall_clock_s_moment_unless_the_awake_clock_is_behind() {
        let w = left_at(1_000_000, 0);
        // Just left: the setting's moment.
        assert_eq!(
            ends_at(&w, LostAfter::Hours24, 1_000_000, 0),
            Some(1_000_000 + 24 * HOUR)
        );
        // After a sleep of 30 hours with one minute awake: four more minutes from now.
        let now = 1_000_000 + 30 * HOUR;
        assert_eq!(
            ends_at(&w, LostAfter::Hours24, now, MINUTE),
            Some(now + 4 * MINUTE)
        );
    }

    #[test]
    fn the_default_is_24_hours() {
        assert_eq!(LostAfter::DEFAULT.ms(), Some(LOST_AFTER_DEFAULT_MS));
        assert_eq!(DEFAULT.lost_after, LostAfter::Hours24);
    }

    #[test]
    fn the_words_go_both_ways() {
        for a in LostAfter::ALL {
            assert_eq!(LostAfter::parse(a.word()), Some(a));
            assert_eq!(LostAfter::from_ms(a.ms()), Some(a));
            assert_eq!(
                serde_json::to_value(a).unwrap(),
                serde_json::Value::String(a.word().to_owned())
            );
        }
        assert_eq!(LostAfter::parse("2h"), None);
        assert_eq!(LostAfter::parse("24H"), None);
        assert_eq!(LostAfter::from_ms(Some(1)), None);
    }

    struct Dir(PathBuf);

    impl Dir {
        fn new(label: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("devtabd-lost-{label}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join("terminal-lost.json")
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_setting_is_kept_and_read_again() {
        let dir = Dir::new("kept");
        let (setting, problem) = LostSetting::load(dir.file());
        assert_eq!(problem, None);
        assert_eq!(setting.current(), DEFAULT);
        let s = setting.set(LostAfter::Hours8, SetBy::Page, 5_000);
        assert_eq!(
            (s.before, s.after, s.changed, s.warning),
            (LostAfter::Hours24, LostAfter::Hours8, true, None)
        );
        let kept: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.file()).unwrap()).unwrap();
        assert_eq!(
            kept,
            serde_json::json!({"lostAfter": "8h", "sinceMs": 5_000, "by": "page"})
        );
        // The same again changes nothing, not even since when.
        assert!(
            !setting
                .set(LostAfter::Hours8, SetBy::Terminal, 9_000)
                .changed
        );
        let (again, problem) = LostSetting::load(dir.file());
        assert_eq!(problem, None);
        assert_eq!(
            again.current(),
            LostChosen {
                lost_after: LostAfter::Hours8,
                since_ms: 5_000,
                by: SetBy::Page
            }
        );
    }

    #[test]
    fn a_file_that_cannot_be_read_means_24_hours_and_a_problem() {
        let dir = Dir::new("bad");
        std::fs::write(dir.file(), "x").unwrap();
        let (setting, problem) = LostSetting::load(dir.file());
        assert_eq!(setting.current().lost_after, LostAfter::Hours24);
        assert_eq!(problem.as_deref(), Some(UNREADABLE));
        // A later companion's field is passed over.
        std::fs::write(
            dir.file(),
            r#"{"lostAfter":"1w","sinceMs":1,"by":"terminal","later":true}"#,
        )
        .unwrap();
        let (setting, problem) = LostSetting::load(dir.file());
        assert_eq!(problem, None);
        assert_eq!(setting.current().lost_after, LostAfter::Week1);
    }

    #[test]
    fn a_later_version_s_words_stay_in_the_file() {
        let dir = Dir::new("later");
        std::fs::write(
            dir.file(),
            r#"{"lostAfter":"1w","sinceMs":1,"by":"a-later-one","later":true}"#,
        )
        .unwrap();
        let (setting, problem) = LostSetting::load(dir.file());
        assert_eq!(problem, None);
        assert_eq!(setting.current().lost_after, LostAfter::Week1);
        assert!(setting.set(LostAfter::Hour1, SetBy::Page, 5).changed);
        let kept: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.file()).unwrap()).unwrap();
        assert_eq!(
            kept,
            serde_json::json!({"lostAfter": "1h", "sinceMs": 5, "by": "page", "later": true})
        );
    }
}
