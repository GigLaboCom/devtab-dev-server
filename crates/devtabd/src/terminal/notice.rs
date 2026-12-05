//! The terminal's system notifications (`terminal.notify`): the companion's own words for what happened in a session
//! (a seam, `NoticeText`), the cleaning of a program's own words, and the notifications that wait for the menu bar
//! program, each with the id a click on it sends back (`terminal-reveal`).
//!
//! The menu bar program shows them: it asks the supervisor for its state every few seconds (`menu-bar`), and takes
//! the waiting notifications then. When it has not asked for `MENU_BAR_SEEN_MS`, it is absent and a notification
//! is not kept. Nothing of a notification is journaled but whether it had the program's words.

use crate::api::conn::Conn;
use crate::clock::Clock;
use devtab_companion_api::admin::Notice;
use devtab_companion_api::limits::Limits;
use devtab_companion_api::methods::{MenuBarPresence, NoticeKind, NoticeNeed};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

/// The menu bar program is running when it asked for its state within this time (it asks every three seconds).
pub const MENU_BAR_SEEN_MS: u64 = 10_000;
/// One session's notifications are at least this far apart.
pub const NOTICE_SESSION_GAP_MS: u64 = 10_000;
/// The window of `limits.terminalNoticesPerMinute`.
pub const NOTICE_WINDOW_MS: u64 = 60_000;
/// A notification the menu bar program has not taken in this time is dropped (it went away meanwhile).
pub const NOTICE_KEPT_MS: u64 = 30_000;
/// Notifications waiting for the menu bar program, at most; the oldest goes first.
pub const MAX_WAITING_NOTICES: usize = 20;
/// Ids a click may still name, at most (the latest); older ones reveal nothing.
pub const MAX_REVEALABLE_NOTICES: usize = 64;
/// The title of the companion's own words.
pub const NOTICE_TITLE: &str = "Terminal";
/// The name of a session whose program has no name left after cleaning.
pub const UNNAMED_PROGRAM: &str = "the terminal";

/// What happened in a session, as the companion words it: never a word of the page or of the program but the name
/// of the program in front, which the companion reads itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoticeEvent<'a> {
    pub kind: NoticeKind,
    pub need: Option<NoticeNeed>,
    pub seconds: Option<u32>,
    pub code: Option<i64>,
    /// The session's title: the name of the program in front (cleaned).
    pub program: &'a str,
}

/// The companion's words for a notification: its title and text.
pub trait NoticeText: Send + Sync {
    fn words(&self, event: &NoticeEvent<'_>) -> (String, String);
}

/// The default: short English sentences, the working texts until the product's own.
pub struct CompanionWords;

impl NoticeText for CompanionWords {
    fn words(&self, e: &NoticeEvent<'_>) -> (String, String) {
        let program = e.program;
        let body = match (e.kind, e.need) {
            (NoticeKind::Waiting, None) => format!("A program in {program} is waiting for you."),
            (NoticeKind::Waiting, Some(NoticeNeed::Permission)) => {
                format!("A program in {program} is waiting for a permission.")
            }
            (NoticeKind::Waiting, Some(NoticeNeed::Question)) => {
                format!("A program in {program} is waiting for an answer.")
            }
            (NoticeKind::Waiting, Some(NoticeNeed::Auth)) => {
                format!("A program in {program} is waiting for you to sign in.")
            }
            (NoticeKind::Finished, _) => match e.seconds {
                Some(seconds) => format!("A command finished in {program} after {seconds} s."),
                None => format!("A command finished in {program}."),
            },
            (NoticeKind::Failed, _) => match e.code {
                Some(code) => format!("A command failed in {program} with exit code {code}."),
                None => format!("A command failed in {program}."),
            },
            (NoticeKind::Message, _) => format!("A program in {program} sent a message."),
        };
        (NOTICE_TITLE.to_owned(), body)
    }
}

/// A program's words made plain: control characters (C0, DEL, C1) and the marks of direction (U+200E, U+200F,
/// U+202A to U+202E, U+2066 to U+2069) taken out, every run of white space one space, the ends trimmed.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            space = true;
        } else if c.is_control() || is_direction_mark(c) {
            // Taken out without a trace: "a\u{1b}[31m" is "a[31m".
        } else {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.push(c);
        }
    }
    out
}

fn is_direction_mark(c: char) -> bool {
    matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// The sizes of a program's words, in characters after cleaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoticeLimits {
    pub title_chars: usize,
    pub body_chars: usize,
    pub per_minute: usize,
}

impl NoticeLimits {
    pub fn from_limits(limits: &Limits) -> Self {
        let size = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
        Self {
            title_chars: size(limits.max_terminal_notice_title_chars),
            body_chars: size(limits.max_terminal_notice_body_chars),
            per_minute: size(limits.terminal_notices_per_minute),
        }
    }
}

/// A notification that went out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posted {
    pub notice: String,
    pub menu_bar: MenuBarPresence,
}

/// What a click on a notification names.
struct Revealable {
    notice: String,
    session: String,
    conn: Weak<Conn>,
}

#[derive(Default)]
struct State {
    menu_bar_seen: Option<u64>,
    /// For the menu bar program, with the time each was posted.
    waiting: VecDeque<(u64, Notice)>,
    revealable: VecDeque<Revealable>,
    /// The times of each connection's notifications in the last minute.
    by_conn: HashMap<u64, VecDeque<u64>>,
    /// The time of each session's last notification, while it is less than the gap ago.
    by_session: HashMap<String, u64>,
}

/// The supervisor's notifications of the terminal.
pub struct Notices {
    clock: Arc<dyn Clock>,
    limits: NoticeLimits,
    text: Mutex<Arc<dyn NoticeText>>,
    state: Mutex<State>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Notices {
    pub fn new(clock: Arc<dyn Clock>, limits: NoticeLimits) -> Self {
        Self {
            clock,
            limits,
            text: Mutex::new(Arc::new(CompanionWords)),
            state: Mutex::new(State::default()),
        }
    }

    /// The supervisor's: on its clock, with the limits it announces.
    pub fn system(clock: Arc<dyn Clock>, limits: &Limits) -> Self {
        Self::new(clock, NoticeLimits::from_limits(limits))
    }

    pub fn limits(&self) -> NoticeLimits {
        self.limits
    }

    /// Who words the companion's notifications.
    pub fn set_text(&self, text: Arc<dyn NoticeText>) {
        *lock(&self.text) = text;
    }

    pub fn words(&self, event: &NoticeEvent<'_>) -> (String, String) {
        let text = lock(&self.text).clone();
        text.words(event)
    }

    /// The menu bar program asked for its state.
    pub fn menu_bar_asked(&self) {
        lock(&self.state).menu_bar_seen = Some(self.clock.now_ms());
    }

    fn menu_bar_running(st: &State, now: u64) -> bool {
        st.menu_bar_seen
            .is_some_and(|seen| now.saturating_sub(seen) < MENU_BAR_SEEN_MS)
    }

    /// Posts a notification of `conn` about `session`, or says in how many milliseconds it may (the connection's
    /// minute is full, or the session's last notification is less than the gap ago). Shown only when the menu bar
    /// program is running.
    pub fn post(
        &self,
        conn: &Arc<Conn>,
        session: &str,
        title: String,
        body: String,
    ) -> Result<Posted, u64> {
        let now = self.clock.now_ms();
        let mut st = lock(&self.state);
        st.by_conn.retain(|_, times| {
            while times
                .front()
                .is_some_and(|t| now.saturating_sub(*t) >= NOTICE_WINDOW_MS)
            {
                times.pop_front();
            }
            !times.is_empty()
        });
        st.by_session
            .retain(|_, last| now.saturating_sub(*last) < NOTICE_SESSION_GAP_MS);
        let mut wait = 0;
        if let Some(times) = st.by_conn.get(&conn.id)
            && times.len() >= self.limits.per_minute
        {
            let oldest = times.front().copied().unwrap_or(now);
            wait = (oldest + NOTICE_WINDOW_MS).saturating_sub(now);
        }
        if let Some(last) = st.by_session.get(session) {
            wait = wait.max((last + NOTICE_SESSION_GAP_MS).saturating_sub(now));
        }
        if wait > 0 || self.limits.per_minute == 0 {
            return Err(wait.max(1));
        }
        st.by_conn.entry(conn.id).or_default().push_back(now);
        st.by_session.insert(session.to_owned(), now);
        let notice = new_notice_id(&st);
        if !Self::menu_bar_running(&st, now) {
            return Ok(Posted {
                notice,
                menu_bar: MenuBarPresence::Absent,
            });
        }
        st.waiting.push_back((
            now,
            Notice {
                title,
                body,
                reveal: Some(notice.clone()),
            },
        ));
        while st.waiting.len() > MAX_WAITING_NOTICES {
            st.waiting.pop_front();
        }
        st.revealable.push_back(Revealable {
            notice: notice.clone(),
            session: session.to_owned(),
            conn: Arc::downgrade(conn),
        });
        while st.revealable.len() > MAX_REVEALABLE_NOTICES {
            st.revealable.pop_front();
        }
        Ok(Posted {
            notice,
            menu_bar: MenuBarPresence::Running,
        })
    }

    /// The notifications waiting for the menu bar program, taken; those it did not take in time are dropped.
    pub fn take(&self) -> Vec<Notice> {
        let now = self.clock.now_ms();
        let mut st = lock(&self.state);
        st.waiting
            .drain(..)
            .filter(|(at, _)| now.saturating_sub(*at) < NOTICE_KEPT_MS)
            .map(|(_, n)| n)
            .collect()
    }

    /// The session and the connection a click on `notice` names, while that connection is open.
    pub fn reveal(&self, notice: &str) -> Option<(String, Arc<Conn>)> {
        let st = lock(&self.state);
        let one = st.revealable.iter().find(|r| r.notice == notice)?;
        Some((one.session.clone(), one.conn.upgrade()?))
    }
}

fn new_notice_id(st: &State) -> String {
    let taken = |id: &str| st.revealable.iter().any(|r| r.notice == id);
    crate::config::new_notice_id(&taken).unwrap_or_else(|_| {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let id = format!("n_{}", super::base32_10(n));
            if !taken(&id) {
                return id;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleaning_takes_out_controls_and_marks_of_direction_and_joins_white_space() {
        assert_eq!(clean("a\u{1b}[31m\u{202e}b\n\nc"), "a[31mb c");
        assert_eq!(clean("  \t tests\u{7}  passed \r\n"), "tests passed");
        assert_eq!(clean("\u{200e}\u{2066}x\u{2069}\u{9b}y\u{7f}"), "xy");
        assert_eq!(clean("\u{0}\u{1f}  \n"), "");
        assert_eq!(clean("Привет,   мир"), "Привет, мир");
    }

    #[test]
    fn the_menu_bar_takes_at_most_the_latest_and_a_click_names_only_the_latest_ids() {
        let clock = Arc::new(crate::clock::ManualClock::at(1_000_000));
        let notices = Notices::new(
            clock.clone(),
            NoticeLimits {
                title_chars: 64,
                body_chars: 240,
                per_minute: 1_000,
            },
        );
        let (tx, _rx) = std::sync::mpsc::sync_channel(16);
        let conn = Arc::new(Conn::new(7, tx, 1024, Some(false)));
        notices.menu_bar_asked();
        let ids: Vec<String> = (0..=MAX_REVEALABLE_NOTICES)
            .map(|n| {
                let posted = notices
                    .post(&conn, &format!("t_{n}"), "T".into(), format!("{n}"))
                    .unwrap();
                assert_eq!(posted.menu_bar, MenuBarPresence::Running);
                posted.notice
            })
            .collect();
        let taken = notices.take();
        assert_eq!(taken.len(), MAX_WAITING_NOTICES);
        assert_eq!(
            taken[0].body,
            format!("{}", MAX_REVEALABLE_NOTICES + 1 - MAX_WAITING_NOTICES)
        );
        assert_eq!(taken.last().unwrap().reveal.as_ref(), ids.last());
        assert!(notices.take().is_empty());
        // The first id is one too many ago; the second is still named.
        assert!(notices.reveal(&ids[0]).is_none());
        let (session, to) = notices.reveal(&ids[1]).unwrap();
        assert_eq!((session.as_str(), to.id), ("t_1", 7));
        // The same session again within the gap waits for the rest of it.
        clock.advance(3_000);
        assert_eq!(
            notices.post(&conn, "t_1", "T".into(), "b".into()),
            Err(7_000)
        );
        drop(to);
        drop(conn);
        assert!(notices.reveal(&ids[1]).is_none(), "the connection closed");
    }

    #[test]
    fn the_companion_words_each_kind_with_the_program_s_name_only() {
        let words = CompanionWords;
        let event = |kind, need, seconds, code| NoticeEvent {
            kind,
            need,
            seconds,
            code,
            program: "zsh",
        };
        let cases = [
            (
                event(NoticeKind::Waiting, None, None, None),
                "A program in zsh is waiting for you.",
            ),
            (
                event(
                    NoticeKind::Waiting,
                    Some(NoticeNeed::Permission),
                    None,
                    None,
                ),
                "A program in zsh is waiting for a permission.",
            ),
            (
                event(NoticeKind::Waiting, Some(NoticeNeed::Question), None, None),
                "A program in zsh is waiting for an answer.",
            ),
            (
                event(NoticeKind::Waiting, Some(NoticeNeed::Auth), None, None),
                "A program in zsh is waiting for you to sign in.",
            ),
            (
                event(NoticeKind::Finished, None, Some(83), None),
                "A command finished in zsh after 83 s.",
            ),
            (
                event(NoticeKind::Finished, None, None, None),
                "A command finished in zsh.",
            ),
            (
                event(NoticeKind::Failed, None, None, Some(2)),
                "A command failed in zsh with exit code 2.",
            ),
            (
                event(NoticeKind::Failed, None, None, None),
                "A command failed in zsh.",
            ),
            (
                event(NoticeKind::Message, None, None, None),
                "A program in zsh sent a message.",
            ),
        ];
        for (e, want) in cases {
            assert_eq!(
                words.words(&e),
                (NOTICE_TITLE.to_owned(), want.to_owned()),
                "{e:?}"
            );
        }
    }
}
