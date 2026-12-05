//! An attachment: one stream of a session's output to one viewer. Its next part is decided by the pure
//! `coalesce` within its credit; a viewer whose bytes left the ring gets `Skip` and goes on from the ring's start.

use super::coalesce::{Decision, coalesce};
use super::session::{LOOK_MS, Session, State};
use super::{AttachEnd, AttachPart, AttachStep, EndReason, Inner, TerminalLimits, lock, wait_ms};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// How often a wait without a deadline looks at the call's cancellation.
const CANCEL_LOOK_MS: u64 = 200;

/// One attachment to a session; dropping it detaches.
pub struct Attachment {
    pub id: String,
    pub(crate) inner: Arc<Inner>,
    pub(crate) session: Arc<Session>,
}

/// What an attachment waits for when it has nothing to give.
pub(crate) enum Wait {
    /// A time of the supervisor's clock (the coalescing of small pieces), or a signal before it.
    Until(u64),
    /// New output, an acknowledgement, a change of the session, the end.
    Signal,
}

impl Attachment {
    /// The next part, blocking; `cancelled` is the call's flag (the page's `cancel`, a closed connection).
    pub fn next(&self, cancelled: &AtomicBool) -> AttachStep {
        let mut st = lock(&self.session.state);
        loop {
            if cancelled.load(Ordering::SeqCst) {
                drop(st);
                self.inner.detach(&self.id);
                return AttachStep::End(AttachEnd {
                    reason: EndReason::Ended,
                    code: None,
                });
            }
            let now = self.inner.clock.now_ms();
            match self.step(&mut st, now) {
                Ok(step) => {
                    drop(st);
                    self.after(&step);
                    return step;
                }
                Err(Wait::Until(at)) => {
                    st = wait_ms(
                        &self.session.changed,
                        st,
                        at.saturating_sub(now).min(LOOK_MS),
                    );
                }
                Err(Wait::Signal) => {
                    st = wait_ms(&self.session.changed, st, CANCEL_LOOK_MS);
                }
            }
        }
    }

    /// The next part if there is one now, without waiting.
    #[cfg(test)]
    pub(crate) fn try_next(&self) -> Option<AttachStep> {
        let mut st = lock(&self.session.state);
        let now = self.inner.clock.now_ms();
        let step = self.step(&mut st, now).ok();
        drop(st);
        if let Some(step) = &step {
            self.after(step);
        }
        step
    }

    /// After an end, outside the session's lock: the registry forgets the attachment.
    fn after(&self, step: &AttachStep) {
        if let AttachStep::End(_) = step {
            self.inner.forget_attachment(&self.id);
        }
    }

    /// One decision; an end takes the attachment away.
    fn step(&self, st: &mut State, now: u64) -> Result<AttachStep, Wait> {
        let Some(i) = st.viewers.iter().position(|v| v.id == self.id) else {
            return Ok(AttachStep::End(AttachEnd {
                reason: EndReason::Ended,
                code: None,
            }));
        };
        let step = decide(st, i, now, &self.inner.limits)?;
        if let AttachStep::End(_) = step {
            st.remove_viewer(&self.id);
            self.session.changed.notify_all();
        }
        Ok(step)
    }
}

impl Drop for Attachment {
    fn drop(&mut self) {
        self.inner.detach(&self.id);
    }
}

/// What attachment `i` gets next: its queued parts, an end that does not wait for output, a skip past bytes the ring
/// no longer holds, output as `coalesce` decides (at once once nothing more can come), then the end after the
/// output.
fn decide(st: &mut State, i: usize, now: u64, limits: &TerminalLimits) -> Result<AttachStep, Wait> {
    let finished = !st.running();
    let (start, end) = (st.ring.start(), st.ring.end());
    let v = &mut st.viewers[i];
    if let Some(part) = v.parts.pop_front() {
        return Ok(AttachStep::Part(part));
    }
    if let Some(e) = v.end
        && e.reason != EndReason::Exited
    {
        return Ok(AttachStep::End(e));
    }
    let credit = limits.credit_window_bytes.saturating_sub(v.sent - v.acked);
    if v.sent < start {
        if credit == 0 {
            return Err(Wait::Signal);
        }
        v.sent = start;
        v.acked = start;
        return Ok(AttachStep::Part(AttachPart::Skip { to: start }));
    }
    let pending = end - v.sent;
    let first = st.marks.time_at(v.sent);
    let decision = match coalesce(now, pending, Some(first), credit, limits) {
        Decision::WaitUntil(_) if finished => {
            Decision::Send(usize::try_from(pending.min(credit)).unwrap_or(limits.frame_data_bytes))
        }
        other => other,
    };
    match decision {
        Decision::Send(n) => {
            let (offset, data) = st.ring.read(v.sent, n);
            v.sent = offset + data.len() as u64;
            Ok(AttachStep::Part(AttachPart::Output { offset, data }))
        }
        Decision::WaitData => v.end.map(AttachStep::End).ok_or(Wait::Signal),
        Decision::WaitUntil(at) => Err(Wait::Until(at)),
        Decision::WaitCredit => Err(Wait::Signal),
    }
}
