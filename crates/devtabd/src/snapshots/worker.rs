//! The queue of the history's work in the background: after a project opens (baseline, reconciliation), after a
//! batch of file events (top-up), and the companion's own watching (a project's paths to look at, its early
//! retention). One thread of its own takes the jobs in order (`Supervisor::start_history_worker`);
//! a supervisor without it — in tests — runs them when told (`Supervisor::run_history_jobs`). The thread that reads
//! the server only queues.

use super::{Batch, Opened};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

/// Most jobs waiting; a batch of events beyond it is dropped (the next reconciliation covers it after a restart).
pub const MAX_QUEUED: usize = 10_000;

/// One job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// A project opened; when the companion last watched it before (taken when the job was queued).
    Opened(String, Opened, Option<u64>),
    Changed(String, Batch),
    /// The project's own watching has paths due (one token per project at a time).
    Watched(String),
    /// The project's store grew through its automatic points: its retention now.
    Retain(String),
    /// A check of the project's whole folder against what the companion last saw of it.
    Check(String, super::check::CheckWhy),
}

impl Job {
    fn project(&self) -> &str {
        match self {
            Job::Opened(p, ..)
            | Job::Changed(p, _)
            | Job::Watched(p)
            | Job::Retain(p)
            | Job::Check(p, _) => p,
        }
    }
}

/// The jobs waiting.
#[derive(Default)]
pub struct Jobs {
    queue: Mutex<VecDeque<Job>>,
    ready: Condvar,
    /// Jobs queued and not finished yet.
    pending: AtomicUsize,
}

impl Jobs {
    /// Queues a job; false when the queue is full.
    pub fn push(&self, job: Job) -> bool {
        let mut q = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        if q.len() >= MAX_QUEUED {
            return false;
        }
        q.push_back(job);
        self.pending.fetch_add(1, Ordering::SeqCst);
        self.ready.notify_one();
        true
    }

    /// The next job, waiting at most `limit` for one. Call [`Self::done`] when it is finished.
    pub fn next(&self, limit: Duration) -> Option<Job> {
        let mut q = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        if q.is_empty() {
            q = self
                .ready
                .wait_timeout(q, limit)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        q.pop_front()
    }

    /// Takes every job waiting (call [`Self::done`] for each when finished).
    pub fn take_all(&self) -> Vec<Job> {
        self.queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect()
    }

    /// A job taken is finished.
    pub fn done(&self) {
        let _ = self
            .pending
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    }

    /// Drops the jobs waiting for a project (its history was purged).
    pub fn forget_project(&self, project: &str) {
        let mut q = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        let before = q.len();
        q.retain(|j| j.project() != project);
        for _ in q.len()..before {
            self.done();
        }
    }

    /// No job waiting or running.
    pub fn idle(&self) -> bool {
        self.pending.load(Ordering::SeqCst) == 0
    }
}
