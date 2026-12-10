//! The thread that reads the disk for a terminal's paths, one per session for the hover (`terminal.findPath`,
//! `terminal.resolvePath`), another for its clicks (`terminal.openPath`), one per image read (`terminal.readImage`): the
//! connection's thread hands it the walk and waits no longer than the method's time, so a folder on a disk that
//! hangs does not hold the connection. A session's thread that is still busy takes no new question: the question
//! is answered `too-slow` at once, never queued — but a click and an image wait for their turn (`PathWorkers::ask`),
//! within their own time. The thread ends when its session is gone (`PathWorkers::retain`).
//!
//! A thread whose question ran out of time is left to itself ([`Stuck`]): the next question gets a new one, so a drive
//! whose server is gone (Windows holds a lookup there for over a minute) does not hold the session's other files.
//! What it answers later goes nowhere. While it is held, the place it is held in is not asked about again
//! ([`may_touch`]), and no more than [`MAX_STUCK`] such threads are left in the companion: then no new thread starts.

use crate::clock::Clock;
use crate::state::lock;
use crate::terminal::find_path::{DirSource, Entry, Kind, Listing, Volume};
use crate::terminal::local_path::Resolver;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

type Job = Box<dyn FnOnce() + Send>;

/// How often a wait looks at the clock.
const LOOK: Duration = Duration::from_millis(20);

/// Questions that wait for one thread's turn at once; one more is `Busy`.
const MAX_WAITING: usize = 8;

/// Threads left on a question that ran out of time, in the whole companion.
const MAX_STUCK: usize = 8;

/// A question on a thread.
struct Question {
    /// One that waits for a slow disk (a click, an image), not a hover.
    patient: bool,
    /// The place the disk is asked about now ([`place`]).
    at: Mutex<Option<PathBuf>>,
    /// It came to a place where another thread is stuck: its answer tells nothing.
    blocked: AtomicBool,
    /// Changed with [`Stuck`]'s list locked.
    done: AtomicBool,
}

/// The questions that ran out of time and whose threads the disk still holds: one list for the whole companion.
#[derive(Default)]
pub struct Stuck(Mutex<Vec<Arc<Question>>>);

impl Stuck {
    fn full(&self) -> bool {
        lock(&self.0).len() >= MAX_STUCK
    }
}

thread_local! {
    /// The question this thread is on.
    static ASKED: RefCell<Option<(Arc<Question>, Arc<Stuck>)>> = const { RefCell::new(None) };
}

/// Told by whoever asks the disk, before each name: false when a thread is stuck in the same place. A hover gives way
/// to any such thread, a click only to another click (or an image): a hover's time is so short that a disk which is
/// merely slow runs over it. True on a thread with no question.
pub fn may_touch(path: &Path) -> bool {
    ASKED.with_borrow(|asked| {
        let Some((question, stuck)) = asked else {
            return true;
        };
        let path = comparable(path);
        // Nothing of the disk is asked with the list locked.
        let held = lock(&stuck.0).iter().any(|other| {
            !Arc::ptr_eq(other, question)
                && (other.patient || !question.patient)
                && lock(&other.at)
                    .as_ref()
                    .is_some_and(|at| path.starts_with(at))
        });
        if held {
            question.blocked.store(true, Ordering::SeqCst);
        } else {
            *lock(&question.at) = Some(place(&path));
        }
        !held
    })
}

fn comparable(path: &Path) -> PathBuf {
    if cfg!(windows) {
        path.as_os_str().to_ascii_lowercase().into()
    } else {
        path.to_path_buf()
    }
}

/// What hangs together with `path`: its drive on Windows; elsewhere the folder it is in (but for the root, which
/// would be everything).
fn place(path: &Path) -> PathBuf {
    let at = if cfg!(windows) {
        path.ancestors().last()
    } else {
        path.parent().filter(|p| p.parent().is_some())
    };
    at.unwrap_or(path).to_path_buf()
}

struct Worker {
    jobs: Sender<Job>,
    busy: Arc<AtomicBool>,
    waiting: usize,
    /// The question it is, or was last, on.
    on: Option<Arc<Question>>,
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
            on: None,
        })
    }
}

/// The session's thread is still on its previous question.
#[derive(Debug, PartialEq, Eq)]
pub struct Busy;

/// Why a question has no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Late {
    /// It was not asked: its thread, or the place on the disk, is still busy with another.
    Busy,
    /// The disk did not answer in time.
    Time,
}

/// A question handed to a session's thread.
pub struct Pending<T> {
    answer: Receiver<Result<T, Busy>>,
    question: Arc<Question>,
    key: String,
    workers: Arc<Mutex<HashMap<String, Worker>>>,
    freed: Arc<Condvar>,
    stuck: Arc<Stuck>,
}

impl<T> Pending<T> {
    /// The answer, or [`Pending::give_up`] once `ms` of `clock` went by without it. A clock that does not move (a
    /// test's) waits for the answer.
    pub fn wait(self, clock: &dyn Clock, ms: u64) -> Result<T, Late> {
        let began = clock.now_ms();
        loop {
            let spent = clock.now_ms().saturating_sub(began);
            if spent > ms {
                if let Ok(answer) = self.answer.try_recv() {
                    return answer.map_err(|Busy| Late::Busy);
                }
                self.give_up();
                return Err(Late::Time);
            }
            match self
                .answer
                .recv_timeout(Duration::from_millis((ms - spent).max(1)).min(LOOK))
            {
                Ok(answer) => return answer.map_err(|Busy| Late::Busy),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(Late::Time),
            }
        }
    }

    /// Leaves the thread to its question, whose answer goes nowhere: the session's next question gets a new thread.
    /// With [`MAX_STUCK`] left already the session keeps this one, busy.
    pub fn give_up(self) {
        let mut workers = lock(&self.workers);
        let mut stuck = lock(&self.stuck.0);
        if self.question.done.load(Ordering::SeqCst) {
            return;
        }
        let full = stuck.len() >= MAX_STUCK;
        stuck.push(Arc::clone(&self.question));
        let its = workers
            .get(&self.key)
            .and_then(|w| w.on.as_ref())
            .is_some_and(|on| Arc::ptr_eq(on, &self.question));
        if its && !full {
            workers.remove(&self.key);
            self.freed.notify_all();
        }
    }
}

/// The threads of the sessions, by session id.
pub struct PathWorkers {
    workers: Arc<Mutex<HashMap<String, Worker>>>,
    /// Told when a thread has answered, or was left to itself.
    freed: Arc<Condvar>,
    stuck: Arc<Stuck>,
    patient: bool,
}

impl PathWorkers {
    /// `patient`: for clicks and images. `stuck` is shared by all of a companion's.
    pub fn new(stuck: &Arc<Stuck>, patient: bool) -> PathWorkers {
        PathWorkers {
            workers: Arc::default(),
            freed: Arc::default(),
            stuck: Arc::clone(stuck),
            patient,
        }
    }

    /// Hands `job` to the session's thread (started on the first question); `Busy` while it is on another.
    pub fn submit<T: Send + 'static>(
        &self,
        session: &str,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Pending<T>, Busy> {
        self.hand(&mut lock(&self.workers), session, job)
    }

    /// Asks the thread of `key` and waits for the answer, `ms` of `clock` in all: for the thread's turn, when it is on
    /// another question, then for the answer. `Late::Busy` when its turn did not come, or too many wait already.
    pub fn ask<T: Send + 'static>(
        &self,
        key: &str,
        clock: &dyn Clock,
        ms: u64,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Late> {
        let began = clock.now_ms();
        let spent = || clock.now_ms().saturating_sub(began);
        let mut workers = lock(&self.workers);
        let busy =
            |w: &HashMap<String, Worker>| w.get(key).is_some_and(|w| w.busy.load(Ordering::SeqCst));
        if busy(&workers) {
            if let Some(worker) = workers.get_mut(key) {
                if worker.waiting >= MAX_WAITING {
                    return Err(Late::Busy);
                }
                worker.waiting += 1;
            }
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
        let pending = self
            .hand(&mut workers, key, job)
            .map_err(|Busy| Late::Busy)?;
        drop(workers);
        pending.wait(clock, ms.saturating_sub(spent()))
    }

    /// Lets the thread of `key` go, unless it is on a question.
    pub fn forget(&self, key: &str) {
        lock(&self.workers).retain(|k, w| k != key || w.busy.load(Ordering::SeqCst));
    }

    fn hand<T: Send + 'static>(
        &self,
        workers: &mut MutexGuard<'_, HashMap<String, Worker>>,
        session: &str,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Pending<T>, Busy> {
        if !workers.contains_key(session) {
            if self.stuck.full() {
                return Err(Busy);
            }
            let worker = Worker::start().ok_or(Busy)?;
            workers.insert(session.to_owned(), worker);
        }
        let Some(worker) = workers.get_mut(session) else {
            return Err(Busy);
        };
        if worker.busy.swap(true, Ordering::SeqCst) {
            return Err(Busy);
        }
        let question = Arc::new(Question {
            patient: self.patient,
            at: Mutex::new(None),
            blocked: AtomicBool::new(false),
            done: AtomicBool::new(false),
        });
        worker.on = Some(Arc::clone(&question));
        let (tell, answer) = mpsc::channel();
        let busy = Arc::clone(&worker.busy);
        let freed = Arc::clone(&self.freed);
        let (asked, stuck) = (Arc::clone(&question), Arc::clone(&self.stuck));
        let run: Job = Box::new(move || {
            ASKED.set(Some((Arc::clone(&asked), Arc::clone(&stuck))));
            let answer = job();
            ASKED.set(None);
            {
                let mut left = lock(&stuck.0);
                left.retain(|q| !Arc::ptr_eq(q, &asked));
                asked.done.store(true, Ordering::SeqCst);
            }
            let answer = if asked.blocked.load(Ordering::SeqCst) {
                Err(Busy)
            } else {
                Ok(answer)
            };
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
        Ok(Pending {
            answer,
            question,
            key: session.to_owned(),
            workers: Arc::clone(&self.workers),
            freed: Arc::clone(&self.freed),
            stuck: Arc::clone(&self.stuck),
        })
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

    /// Places on a drive that hangs (elsewhere, in a mounted folder), and one that does not.
    const Z: &str = if cfg!(windows) { r"Z:\a\x" } else { "/z/dir/x" };
    const Z_TOO: &str = if cfg!(windows) { r"z:\b" } else { "/z/dir/y" };
    const Z_DEEP: &str = if cfg!(windows) {
        r"Z:\"
    } else {
        "/z/dir/y/deep"
    };
    const HOME: &str = if cfg!(windows) { r"C:\x" } else { "/home-of/f" };

    fn pool() -> PathWorkers {
        PathWorkers::new(&Arc::default(), true)
    }

    /// A question that is at `path` until the sender is used or dropped, and that it has begun.
    fn held(workers: &PathWorkers, key: &str, path: &'static str) -> (Sender<()>, Pending<bool>) {
        let (release, gate) = mpsc::channel::<()>();
        let (tell, begun) = mpsc::channel();
        let pending = workers
            .submit(key, move || {
                let may = may_touch(Path::new(path));
                tell.send(()).unwrap();
                let _ = gate.recv();
                may
            })
            .unwrap();
        begun.recv().unwrap();
        (release, pending)
    }

    /// Waits until as many threads are left to themselves.
    fn left(stuck: &Stuck, n: usize) {
        while lock(&stuck.0).len() != n {
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_stuck_thread_is_left_and_its_place_is_not_asked_again() {
        let stuck = Arc::default();
        let hovers = PathWorkers::new(&stuck, false);
        let clicks = PathWorkers::new(&stuck, true);
        let clock = ManualClock::at(0);
        let hover = |path: &'static str| {
            hovers
                .submit("t_a", move || may_touch(Path::new(path)))
                .unwrap()
                .wait(&clock, 30)
        };
        let open = |path: &'static str| {
            clicks.ask("t_a", &clock, 2000, move || may_touch(Path::new(path)))
        };
        // A hover gives up: the session's next ones have a new thread, and only that place is busy, for hovers.
        let (release, pending) = held(&hovers, "t_a", Z);
        assert!(matches!(hovers.submit("t_a", || ()), Err(Busy)));
        pending.give_up();
        assert_eq!(hover(HOME), Ok(true));
        assert_eq!(hover(Z_DEEP), Err(Late::Busy));
        assert_eq!(open(Z_TOO), Ok(true));
        // A click too: then the place is busy for both.
        let (release_click, pending) = held(&clicks, "t_a", Z);
        pending.give_up();
        assert_eq!(open(Z_TOO), Err(Late::Busy));
        assert_eq!(open(HOME), Ok(true));
        left(&stuck, 2);
        // The disk answers at last: nobody hears it, and the place may be asked again.
        drop(release);
        drop(release_click);
        left(&stuck, 0);
        assert_eq!(hover(Z_TOO), Ok(true));
        assert_eq!(open(Z_TOO), Ok(true));
    }

    #[test]
    fn so_many_threads_are_left_and_no_more() {
        let stuck = Arc::default();
        let workers = PathWorkers::new(&stuck, true);
        let clock = ManualClock::at(0);
        let mut releases = Vec::new();
        // One thread more, that of another session, was there before.
        assert_eq!(workers.ask("t_old", &clock, 2000, || 1), Ok(1));
        for _ in 0..MAX_STUCK {
            let (release, pending) = held(&workers, "t_a", Z);
            pending.give_up();
            releases.push(release);
        }
        left(&stuck, MAX_STUCK);
        assert!(matches!(workers.submit("t_a", || 2), Err(Busy)));
        assert_eq!(workers.ask("t_a", &clock, 2000, || 2), Err(Late::Busy));
        // A thread that is there still serves, and is kept when it is stuck too.
        assert_eq!(workers.ask("t_old", &clock, 2000, || 3), Ok(3));
        let (release, pending) = held(&workers, "t_old", HOME);
        pending.give_up();
        assert!(matches!(workers.submit("t_old", || 4), Err(Busy)));
        assert_eq!(workers.sessions(), ["t_old"]);
        drop(release);
        releases.clear();
        left(&stuck, 0);
        assert_eq!(workers.ask("t_a", &clock, 2000, || 5), Ok(5));
    }

    #[test]
    fn a_place_on_the_disk() {
        let of = |p: &str| place(Path::new(p));
        if cfg!(windows) {
            assert_eq!(of(r"z:\a\b"), PathBuf::from(r"z:\"));
            assert_eq!(of(r"z:\"), PathBuf::from(r"z:\"));
        } else {
            assert_eq!(of("/mnt/x/a"), PathBuf::from("/mnt/x"));
            assert_eq!(of("/mnt"), PathBuf::from("/mnt"));
            assert_eq!(of("/"), PathBuf::from("/"));
        }
    }

    #[test]
    fn a_busy_thread_takes_no_question_and_a_late_answer_is_dropped() {
        let workers = pool();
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
        assert_eq!(workers.submit("t_b", || 3).unwrap().wait(&clock, 30), Ok(3));
        // Once the first is answered, the thread takes the next question.
        release.send(()).unwrap();
        assert_eq!(first.wait(&clock, 30), Ok(1));
        assert_eq!(workers.submit("t_a", || 4).unwrap().wait(&clock, 30), Ok(4));
        assert_eq!(workers.sessions(), ["t_a", "t_b"]);
        workers.retain(|s| s == "t_b");
        assert_eq!(workers.sessions(), ["t_b"]);
    }

    #[test]
    fn a_question_waits_for_its_turn_within_its_time() {
        let workers = Arc::new(pool());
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
        assert_eq!(held.wait(&*clock, 30), Ok(true));
        assert_eq!(asked.join().unwrap(), Ok(7));
        // Its time runs out first.
        let (release, held) = hang();
        let asked = asking(8);
        while !asked.is_finished() {
            clock.advance(100);
            std::thread::yield_now();
        }
        assert_eq!(asked.join().unwrap(), Err(Late::Busy));
        // No more than so many wait: the next has its answer at once, on a clock that stands still.
        lock(&workers.workers).get_mut("t_a").unwrap().waiting = MAX_WAITING;
        assert_eq!(workers.ask("t_a", &*clock, 2000, || 9), Err(Late::Busy));
        // One that is on a question is not let go; once it has answered, it is.
        workers.forget("t_a");
        assert_eq!(workers.sessions(), ["t_a"]);
        release.send(()).unwrap();
        assert_eq!(held.wait(&*clock, 30), Ok(true));
        workers.forget("t_a");
        assert!(workers.sessions().is_empty());
        assert_eq!(workers.ask("t_a", &*clock, 2000, || 10), Ok(10));
    }

    #[test]
    fn a_wait_ends_on_the_clock_not_on_the_answer() {
        let workers = pool();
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
        assert_eq!(pending.wait(&*clock, 30), Err(Late::Time));
        done.store(true, Ordering::SeqCst);
        mover.join().unwrap();
        release.send(()).unwrap();
    }
}
