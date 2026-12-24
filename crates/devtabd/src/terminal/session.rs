//! A session: its PTY (or the mirror that feeds it), the ring of its output, its attachments, and the threads of a
//! page's session — the reader, which reads the PTY only while the gate is open, and the waiter, which waits for
//! the program's end, reads what is left and closes the session.

use super::pty::Pty;
use super::ring::Ring;
use super::{
    AttachEnd, AttachPart, EndReason, Inner, MirrorClosed, Origin, TerminalLimits, lock, wait_ms,
};
use devtab_companion_api::cursor::{CURSOR_ANSWER, CursorRequests};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

/// How often a wait on the supervisor's clock looks at it again: a test's clock moves without telling anyone.
pub(crate) const LOOK_MS: u64 = 10;

/// At most this many arrival times are kept for a session's unsent output; older ones merge (their bytes count as
/// older, so they are sent sooner, never later).
const MAX_MARKS: usize = 1024;

pub(crate) struct Session {
    pub id: String,
    pub origin: Origin,
    /// The browser profile (its id) of the page that started it: the only one that sees it. `None` for a person's
    /// session and a page without a profile: every page sees it.
    pub owner: Option<String>,
    pub started_ms: u64,
    /// The shell's name (a page's session) or the mirror's title.
    pub title: String,
    pub pty: Option<Arc<dyn Pty>>,
    pub state: Mutex<State>,
    pub changed: Condvar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Life {
    Running,
    Exited { code: Option<i64>, at_ms: u64 },
}

/// The reader thread of a page's session: none (a mirror) or done, reading, or waiting at the closed gate. While
/// it runs its buffer counts in the memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reader {
    Off,
    Reading,
    AtGate,
}

pub(crate) struct State {
    pub ring: Ring,
    pub marks: Marks,
    pub columns: u16,
    pub rows: u16,
    pub viewers: Vec<Viewer>,
    pub lead: Option<String>,
    pub life: Life,
    /// The program was asked to end (hang-up, then a kill after the grace).
    pub ending: bool,
    /// Out of the registry: nothing more is read or kept.
    pub removed: bool,
    pub reader: Reader,
    pub mirror_closed: Option<MirrorClosed>,
    /// Since when a running session of the page has had no view (`lost`): set when it opens and when its last view
    /// leaves, taken away when one attaches. Never for a person's session.
    pub without_view: Option<super::lost::WithoutView>,
}

/// One attachment's state in its session.
pub(crate) struct Viewer {
    pub id: String,
    pub sent: u64,
    pub acked: u64,
    pub lagging: bool,
    /// Since when its credit holds the gate closed (the supervisor's clock).
    pub held_since: Option<u64>,
    pub input: bool,
    /// Parts to give before more output: `Start` first, then size, typing, lead and lagging changes.
    pub parts: VecDeque<AttachPart>,
    /// How its stream ends: `Exited` after the rest of the output, any other at once.
    pub end: Option<AttachEnd>,
}

/// When each piece of output came: (offset of its first byte, time), one mark per time.
#[derive(Default)]
pub(crate) struct Marks {
    marks: VecDeque<(u64, u64)>,
}

impl Marks {
    fn note(&mut self, offset: u64, now: u64) {
        if self.marks.back().is_some_and(|&(_, t)| t == now) {
            return;
        }
        self.marks.push_back((offset, now));
        if self.marks.len() > MAX_MARKS {
            self.marks.remove(1);
        }
    }

    /// When the byte at `offset` came; 0 (long ago) for a byte older than every mark.
    pub fn time_at(&self, offset: u64) -> u64 {
        let after = self.marks.partition_point(|&(o, _)| o <= offset);
        after
            .checked_sub(1)
            .and_then(|i| self.marks.get(i))
            .map_or(0, |&(_, t)| t)
    }

    /// Forgets the marks no byte at or after `offset` needs.
    fn forget_before(&mut self, offset: u64) {
        while self.marks.len() >= 2 && self.marks[1].0 <= offset {
            self.marks.pop_front();
        }
    }

    pub fn heap_bytes(&self) -> usize {
        self.marks.capacity() * std::mem::size_of::<(u64, u64)>()
    }
}

impl State {
    pub fn new(ring_bytes: usize, columns: u16, rows: u16, reading: bool) -> Self {
        Self {
            ring: Ring::new(ring_bytes),
            marks: Marks::default(),
            columns,
            rows,
            viewers: Vec::new(),
            lead: None,
            life: Life::Running,
            ending: false,
            removed: false,
            reader: if reading {
                Reader::Reading
            } else {
                Reader::Off
            },
            mirror_closed: None,
            without_view: None,
        }
    }

    pub fn running(&self) -> bool {
        self.life == Life::Running && !self.removed
    }

    /// Output that came at `now`.
    pub fn push(&mut self, bytes: &[u8], now: u64) {
        self.marks.note(self.ring.end(), now);
        self.ring.push(bytes);
        let oldest = self
            .viewers
            .iter()
            .map(|v| v.sent)
            .min()
            .unwrap_or(self.ring.end());
        self.marks.forget_before(oldest);
    }

    /// Gives every attachment without an end this one.
    pub fn end_viewers(&mut self, end: AttachEnd) {
        for v in self.viewers.iter_mut().filter(|v| v.end.is_none()) {
            v.end = Some(end);
        }
    }

    /// How many views it has: attachments whose stream has not ended.
    pub fn views(&self) -> usize {
        self.viewers.iter().filter(|v| v.end.is_none()).count()
    }

    /// Takes an attachment away; when it led, the oldest one left leads.
    pub fn remove_viewer(&mut self, id: &str) -> bool {
        let Some(i) = self.viewers.iter().position(|v| v.id == id) else {
            return false;
        };
        self.viewers.remove(i);
        if self.lead.as_deref() == Some(id) {
            self.lead = None;
            if let Some(next) = self.viewers.iter_mut().find(|v| v.end.is_none()) {
                next.parts.push_back(AttachPart::Lead { lead: true });
                self.lead = Some(next.id.clone());
            }
        }
        true
    }

    /// How much the reader may read now: `None` while the gate is closed. Each attachment that is not lagging may
    /// be `CREDIT_WINDOW_BYTES` ahead of what it acknowledged; one that holds the gate longer than `VIEWER_STALL_MS`
    /// becomes lagging and no longer holds it. The second value: someone became lagging.
    pub fn gate(&mut self, limits: &TerminalLimits, now: u64) -> (Option<usize>, bool) {
        let end = self.ring.end();
        let mut least: Option<u64> = None;
        let mut lagged = false;
        for v in self
            .viewers
            .iter_mut()
            .filter(|v| !v.lagging && v.end.is_none())
        {
            let room = limits
                .credit_window_bytes
                .saturating_sub(end.saturating_sub(v.acked));
            if room == 0 {
                let since = *v.held_since.get_or_insert(now);
                if now.saturating_sub(since) >= limits.viewer_stall_ms {
                    v.lagging = true;
                    v.held_since = None;
                    v.parts.push_back(AttachPart::Lagging);
                    lagged = true;
                    continue;
                }
            } else {
                v.held_since = None;
            }
            least = Some(least.map_or(room, |l| l.min(room)));
        }
        let frame = limits.frame_data_bytes;
        let allowed = match least {
            None => Some(frame),
            Some(0) => None,
            Some(room) => Some(usize::try_from(room).map_or(frame, |r| r.min(frame))),
        };
        (allowed, lagged)
    }

    pub fn heap_bytes(&self, limits: &TerminalLimits) -> usize {
        let reader = if self.reader == Reader::Off {
            0
        } else {
            limits.frame_data_bytes
        };
        self.ring.heap_bytes() + self.marks.heap_bytes() + reader
    }
}

/// The reader of a page's session: reads at most what the gate allows, puts it into the ring; waits (without
/// reading, so the program stops on its own writes) while the gate is closed. While no attachment can type, the
/// companion answers the program's requests for the cursor's position ([`CursorRequests`]); an attachment that can
/// type answers them itself, as the page's terminal does. Once the session is done, a PTY that asks for it
/// ([`Pty::read_to_close`]) is still read, and what comes is dropped.
pub(crate) fn read_loop(inner: &Arc<Inner>, session: &Arc<Session>, pty: &Arc<dyn Pty>) {
    let mut buf = vec![0u8; inner.limits.frame_data_bytes];
    read_while_running(inner, session, pty.as_ref(), &mut buf);
    while pty.read_to_close() {
        match pty.read(&mut buf) {
            Ok(n) if n > 0 => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            _ => break,
        }
    }
}

fn read_while_running(inner: &Arc<Inner>, session: &Arc<Session>, pty: &dyn Pty, buf: &mut [u8]) {
    let limits = inner.limits;
    let mut requests = CursorRequests::default();
    loop {
        let max = {
            let mut st = lock(&session.state);
            loop {
                if !st.running() {
                    st.reader = Reader::Off;
                    session.changed.notify_all();
                    return;
                }
                let (allowed, lagged) = st.gate(&limits, inner.clock.now_ms());
                if lagged {
                    session.changed.notify_all();
                }
                if let Some(n) = allowed {
                    st.reader = Reader::Reading;
                    break n;
                }
                if st.reader != Reader::AtGate {
                    st.reader = Reader::AtGate;
                    session.changed.notify_all();
                }
                st = wait_ms(&session.changed, st, LOOK_MS);
            }
        };
        let read = pty.read(&mut buf[..max]);
        let mut st = lock(&session.state);
        match read {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Ok(n) if n > 0 && st.running() => {
                let answer = !st.viewers.iter().any(|v| v.input && v.end.is_none());
                let (data, asked) = requests.pass(&buf[..n], answer);
                if !data.is_empty() {
                    st.push(&data, inner.clock.now_ms());
                    session.changed.notify_all();
                }
                // Written without the session's lock: a program that does not read its input holds the write.
                drop(st);
                for _ in 0..asked {
                    let _ = pty.write(CURSOR_ANSWER);
                }
            }
            _ => {
                let rest = requests.rest();
                if !rest.is_empty() && st.running() {
                    st.push(&rest, inner.clock.now_ms());
                }
                st.reader = Reader::Off;
                session.changed.notify_all();
                return;
            }
        }
    }
}

/// The waiter of a page's session: the program's end, then what is left to read (until the reader is done or
/// `EXIT_DRAIN_MS` passed on the supervisor's clock), then the session closes.
pub(crate) fn wait_loop(inner: &Arc<Inner>, session: &Arc<Session>, pty: &Arc<dyn Pty>) {
    let code = pty.wait();
    let deadline = inner
        .clock
        .now_ms()
        .saturating_add(inner.limits.exit_drain_ms);
    {
        let mut st = lock(&session.state);
        while st.reader != Reader::Off && !st.removed && inner.clock.now_ms() < deadline {
            st = wait_ms(&session.changed, st, LOOK_MS);
        }
    }
    inner.finish(session, code);
}

/// After a hang-up: a kill once the supervisor's clock reaches `deadline` (the hang-up and `KILL_GRACE_MS`) and
/// the program still runs.
pub(crate) fn kill_after_grace(
    inner: &Arc<Inner>,
    session: &Arc<Session>,
    pty: &Arc<dyn Pty>,
    deadline: u64,
) {
    let mut st = lock(&session.state);
    loop {
        if !matches!(st.life, Life::Running) {
            return;
        }
        if inner.clock.now_ms() >= deadline {
            break;
        }
        st = wait_ms(&session.changed, st, LOOK_MS);
    }
    drop(st);
    pty.kill();
}

/// The end an attachment of a session dropped by the companion gets.
pub(crate) const DROPPED: AttachEnd = AttachEnd {
    reason: EndReason::Dropped,
    code: None,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_tell_when_each_byte_came() {
        let mut m = Marks::default();
        m.note(0, 10);
        m.note(100, 10);
        m.note(100, 14);
        m.note(250, 20);
        assert_eq!(m.time_at(0), 10);
        assert_eq!(m.time_at(99), 10);
        assert_eq!(m.time_at(100), 14);
        assert_eq!(m.time_at(1000), 20);
        m.forget_before(120);
        assert_eq!(m.time_at(120), 14);
        assert_eq!(m.time_at(50), 0);
    }
}
