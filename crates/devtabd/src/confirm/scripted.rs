//! A confirmer for tests: answers as scripted (yes, no, time out, unavailable), or waits until the test releases
//! it or the call is cancelled; records every request it was shown.

use super::{Confirmer, Outcome, Request};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

/// One scripted answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Answer(Outcome),
    /// Wait until [`ScriptedConfirmer::release`] or the call's cancellation.
    Wait,
}

#[derive(Default)]
struct State {
    steps: VecDeque<Step>,
    shown: Vec<Request>,
    released: Option<Outcome>,
    waiting: bool,
}

pub struct ScriptedConfirmer {
    available: bool,
    state: Mutex<State>,
    changed: Condvar,
}

impl ScriptedConfirmer {
    /// A confirmer that can ask, with these answers in order (an exhausted script declines).
    pub fn new(steps: impl IntoIterator<Item = Step>) -> Self {
        Self {
            available: true,
            state: Mutex::new(State {
                steps: steps.into_iter().collect(),
                ..State::default()
            }),
            changed: Condvar::new(),
        }
    }

    /// A confirmer that answers every request with these outcomes.
    pub fn answers(outcomes: impl IntoIterator<Item = Outcome>) -> Self {
        Self::new(outcomes.into_iter().map(Step::Answer))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds answers at the end of the script.
    pub fn push(&self, step: Step) {
        self.lock().steps.push_back(step);
    }

    /// Every request shown so far.
    pub fn shown(&self) -> Vec<Request> {
        self.lock().shown.clone()
    }

    /// Whether a request is waiting for [`release`](Self::release).
    pub fn waiting(&self) -> bool {
        self.lock().waiting
    }

    /// Answers the request that waits.
    pub fn release(&self, outcome: Outcome) {
        self.lock().released = Some(outcome);
        self.changed.notify_all();
    }

    /// Blocks until a request waits (at most `limit`).
    pub fn wait_until_waiting(&self, limit: Duration) -> bool {
        let deadline = std::time::Instant::now() + limit;
        let mut state = self.lock();
        while !state.waiting {
            let now = std::time::Instant::now();
            if now >= deadline {
                return false;
            }
            state = self
                .changed
                .wait_timeout(state, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }
}

impl Confirmer for ScriptedConfirmer {
    fn available(&self) -> bool {
        self.available
    }

    fn confirm(&self, request: &Request, cancel: &AtomicBool) -> Outcome {
        let mut state = self.lock();
        state.shown.push(request.clone());
        match state.steps.pop_front() {
            Some(Step::Answer(outcome)) => outcome,
            None => Outcome::No,
            Some(Step::Wait) => {
                state.waiting = true;
                self.changed.notify_all();
                loop {
                    if let Some(outcome) = state.released.take() {
                        state.waiting = false;
                        return outcome;
                    }
                    if cancel.load(Ordering::SeqCst) {
                        state.waiting = false;
                        return Outcome::Cancelled;
                    }
                    state = self
                        .changed
                        .wait_timeout(state, Duration::from_millis(20))
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            }
        }
    }
}
