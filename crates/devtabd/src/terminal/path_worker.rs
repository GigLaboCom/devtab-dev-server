//! The thread that reads the disk for a terminal's paths, one per session for the hover (`terminal.findPath`,
//! `terminal.resolvePath`), another for its clicks (`terminal.openPath`), one per image read (`terminal.readImage`): the connection's thread hands it the
//! walk and waits no longer than the method's time, so a folder on a disk that hangs holds neither the connection
//! nor more than one thread per session. A session's thread that is still busy takes no new question: the question
//! is answered `too-slow` at once, never queued — but a click and an image wait for their turn (`PathWorkers::ask`),
//! within their own time. The thread ends when its session is gone (`PathWorkers::retain`).

use crate::clock::Clock;
use crate::state::lock;
use crate::terminal::find_path::{DirSource, Entry, Kind, Listing, Volume};
use crate::terminal::local_path::Resolver;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

type Job = Box<dyn FnOnce() + Send>;

/// How often a wait looks at the clock.
const LOOK: Duration = Duration::from_millis(20);

/// Questions that wait for one thread's turn at once; one more is `Busy`.
const MAX_WAITING: usize = 8;

struct Worker {
    jobs: Sender<Job>,
    busy: Arc<AtomicBool>,
    waiting: usize,
}

impl Worker {
    fn start() -> Option<Worker> {
        let (jobs, inbox) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("terminal-paths".into())
            .spawn(move || {
                while let Ok(job) = inbox.recv() {
                    job();
                }
            })
            .ok()?;
        Some(Worker {
            jobs,
            busy: Arc::new(AtomicBool::new(false)),
            waiting: 0,
        })
    }
}

/// The session's thread is still on its previous question.
#[derive(Debug, PartialEq, Eq)]
pub struct Busy;

/// A question handed to a session's thread.
pub struct Pending<T> {
    answer: Receiver<T>,
}

impl<T> Pending<T> {
    /// The answer, or `None` once `ms` of `clock` went by without it. A clock that does not move (a test's) waits
    /// for the answer.
    pub fn wait(self, clock: &dyn Clock, ms: u64) -> Option<T> {
        let began = clock.now_ms();
        loop {
            let spent = clock.now_ms().saturating_sub(began);
            if spent > ms {
                return self.answer.try_recv().ok();
            }
            match self
                .answer
                .recv_timeout(Duration::from_millis((ms - spent).max(1)).min(LOOK))
            {
                Ok(answer) => return Some(answer),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    }
}

/// The threads of the sessions, by session id.
#[derive(Default)]
pub struct PathWorkers {
    workers: Mutex<HashMap<String, Worker>>,
    /// Told when a thread has answered.
    freed: Arc<Condvar>,
}

impl PathWorkers {
    /// Hands `job` to the session's thread (started on the first question); `Busy` while it is on another.
    pub fn submit<T: Send + 'static>(
        &self,
        session: &str,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Pending<T>, Busy> {
        self.hand(&mut lock(&self.workers), session, job)
    }

    /// Asks the thread of `key` and waits for the answer, `ms` of `clock` in all: for the thread's turn, when it is on
    /// another question, then for the answer. `None` past that time, or when too many wait already.
    pub fn ask<T: Send + 'static>(
        &self,
        key: &str,
        clock: &dyn Clock,
        ms: u64,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let began = clock.now_ms();
        let spent = || clock.now_ms().saturating_sub(began);
        let mut workers = lock(&self.workers);
        let busy =
            |w: &HashMap<String, Worker>| w.get(key).is_some_and(|w| w.busy.load(Ordering::SeqCst));
        if busy(&workers) {
            let worker = workers.get_mut(key)?;
            if worker.waiting >= MAX_WAITING {
                return None;
            }
            worker.waiting += 1;
            while busy(&workers) && spent() <= ms {
                workers = self
                    .freed
                    .wait_timeout(workers, LOOK)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
            if let Some(worker) = workers.get_mut(key) {
                worker.waiting = worker.waiting.saturating_sub(1);
            }
        }
        let pending = self.hand(&mut workers, key, job).ok()?;
        drop(workers);
        pending.wait(clock, ms.saturating_sub(spent()))
    }

    /// Lets the thread of `key` go: it ends once its question is answered.
    pub fn forget(&self, key: &str) {
        lock(&self.workers).remove(key);
    }

    fn hand<T: Send + 'static>(
        &self,
        workers: &mut MutexGuard<'_, HashMap<String, Worker>>,
        session: &str,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Pending<T>, Busy> {
        if !workers.contains_key(session) {
            let worker = Worker::start().ok_or(Busy)?;
            workers.insert(session.to_owned(), worker);
        }
        let worker = &workers[session];
        if worker.busy.swap(true, Ordering::SeqCst) {
            return Err(Busy);
        }
        let (tell, answer) = mpsc::channel();
        let busy = Arc::clone(&worker.busy);
        let freed = Arc::clone(&self.freed);
        let run: Job = Box::new(move || {
            let answer = job();
            // Free before the answer goes: whoever has the answer may ask again.
            busy.store(false, Ordering::SeqCst);
            freed.notify_all();
            let _ = tell.send(answer);
        });
        if worker.jobs.send(run).is_err() {
            // A thread that is gone is started again by the next question.
            workers.remove(session);
            return Err(Busy);
        }
        Ok(Pending { answer })
    }

    /// Keeps the threads of the sessions `alive` says are there; the others end once their question is answered.
    pub fn retain(&self, alive: impl Fn(&str) -> bool) {
        lock(&self.workers).retain(|session, _| alive(session));
    }

    /// The sessions with a thread.
    pub fn sessions(&self) -> Vec<String> {
        let mut out: Vec<String> = lock(&self.workers).keys().cloned().collect();
        out.sort();
        out
    }
}

/// The disk as `find_path` reads it: the system's own calls, the time on the supervisor's clock. Every path goes
/// through `local_path::Resolver` first: its links followed, never to another computer.
pub struct FsSource {
    local: Resolver,
    clock: Arc<dyn Clock>,
    began: u64,
}

impl FsSource {
    pub fn new(clock: Arc<dyn Clock>, local: Resolver) -> FsSource {
        let began = clock.now_ms();
        FsSource {
            local,
            clock,
            began,
        }
    }
}

impl DirSource for FsSource {
    fn stat(&mut self, path: &Path) -> Option<Kind> {
        let meta = std::fs::metadata(self.local.resolve(path)?).ok()?;
        Some(if meta.is_file() {
            Kind::File
        } else if meta.is_dir() {
            Kind::Folder
        } else {
            Kind::Other
        })
    }

    fn list(&mut self, dir: &Path, cap: usize) -> Listing {
        let Some(Ok(read)) = self.local.resolve(dir).map(std::fs::read_dir) else {
            return Listing::Unreadable;
        };
        let mut entries = Vec::new();
        for entry in read {
            let Ok(entry) = entry else { continue };
            if entries.len() == cap {
                return Listing::TooMany;
            }
            // A link is looked up when it matters.
            let folder = entry
                .file_type()
                .ok()
                .filter(|t| !t.is_symlink())
                .map(|t| t.is_dir());
            entries.push(Entry {
                name: entry.file_name(),
                folder,
            });
        }
        Listing::Entries(entries)
    }

    fn volume(&mut self, dir: &Path) -> Volume {
        let Some(dir) = self.local.resolve(dir) else {
            return Volume {
                local: false,
                case_sensitive: cfg!(target_os = "linux"),
            };
        };
        Volume {
            // A volume the system cannot tell is taken as a network one: only looked up.
            local: crate::sys::is_local_volume(&dir).unwrap_or(false),
            case_sensitive: crate::sys::case_sensitive(&dir).unwrap_or(cfg!(target_os = "linux")),
        }
    }

    fn elapsed_ms(&mut self) -> u64 {
        self.clock.now_ms().saturating_sub(self.began)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ManualClock;

    #[test]
    fn a_busy_thread_takes_no_question_and_a_late_answer_is_dropped() {
        let workers = PathWorkers::default();
        let clock = ManualClock::at(1000);
        let (release, gate) = mpsc::channel::<()>();
        let first = workers
            .submit("t_a", move || {
                let _ = gate.recv();
                1
            })
            .unwrap();
        // The session's thread is on the first question: the second is refused at once, not queued.
        assert!(matches!(workers.submit("t_a", || 2), Err(Busy)));
        // Another session has a thread of its own.
        assert_eq!(
            workers.submit("t_b", || 3).unwrap().wait(&clock, 30),
            Some(3)
        );
        // Once the first is answered, the thread takes the next question.
        release.send(()).unwrap();
        assert_eq!(first.wait(&clock, 30), Some(1));
        assert_eq!(
            workers.submit("t_a", || 4).unwrap().wait(&clock, 30),
            Some(4)
        );
        assert_eq!(workers.sessions(), ["t_a", "t_b"]);
        workers.retain(|s| s == "t_b");
        assert_eq!(workers.sessions(), ["t_b"]);
    }

    #[test]
    fn a_question_waits_for_its_turn_within_its_time() {
        let workers = Arc::new(PathWorkers::default());
        let clock = Arc::new(ManualClock::at(0));
        let hang = || {
            let (release, gate) = mpsc::channel::<()>();
            let held = workers.submit("t_a", move || gate.recv().is_ok()).unwrap();
            (release, held)
        };
        let asking = |answer: u32| {
            let (workers, clock) = (Arc::clone(&workers), Arc::clone(&clock));
            std::thread::spawn(move || workers.ask("t_a", &*clock, 2000, move || answer))
        };
        // In its turn once the thread is free.
        let (release, held) = hang();
        let asked = asking(7);
        release.send(()).unwrap();
        assert_eq!(held.wait(&*clock, 30), Some(true));
        assert_eq!(asked.join().unwrap(), Some(7));
        // Its time runs out first.
        let (release, _held) = hang();
        let asked = asking(8);
        while !asked.is_finished() {
            clock.advance(100);
            std::thread::yield_now();
        }
        assert_eq!(asked.join().unwrap(), None);
        // No more than so many wait: the next has its answer at once, on a clock that stands still.
        lock(&workers.workers).get_mut("t_a").unwrap().waiting = MAX_WAITING;
        assert_eq!(workers.ask("t_a", &*clock, 2000, || 9), None);
        release.send(()).unwrap();
        workers.forget("t_a");
        assert!(workers.sessions().is_empty());
        assert_eq!(workers.ask("t_a", &*clock, 2000, || 10), Some(10));
    }

    #[test]
    fn a_wait_ends_on_the_clock_not_on_the_answer() {
        let workers = PathWorkers::default();
        let clock = Arc::new(ManualClock::at(0));
        let (release, gate) = mpsc::channel::<()>();
        let pending = workers
            .submit("t_a", move || {
                let _ = gate.recv();
                1
            })
            .unwrap();
        // The clock moves while the wait is on, until the wait gives up; the job answers only once released.
        let done = Arc::new(AtomicBool::new(false));
        let (other, stop) = (Arc::clone(&clock), Arc::clone(&done));
        let mover = std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                other.advance(1);
                std::thread::yield_now();
            }
        });
        assert_eq!(pending.wait(&*clock, 30), None);
        done.store(true, Ordering::SeqCst);
        mover.join().unwrap();
        release.send(()).unwrap();
    }
}
