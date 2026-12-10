//! The thread that reads the disk for a terminal's paths, one per session for the hover (`terminal.findPath`,
//! `terminal.resolvePath`), another for its clicks (`terminal.openPath`), one per image read (`terminal.readImage`): the
//! connection's thread hands it the walk and waits no longer than the method's time, so a folder on a disk that
//! hangs does not hold the connection. A session's thread that is still busy takes no new question: the question
//! is answered `too-slow` at once, never queued — but a click and an image wait for their turn (`PathWorkers::ask`),
//! within their own time. The thread ends when its session is gone (`PathWorkers::retain`).
//!
//! A drive whose server is gone holds a lookup for over a minute on Windows. Cancelling it there is no way out
//! (`CancelSynchronousIo` waits itself, for up to twenty seconds, and for as long as the read of an open file). So:
//!
//! - **Few threads go there.** Before a thread asks the disk about a name it says so ([`may_touch`]). On a network drive
//!   no more than [`MAX_AT_DRIVE`] are at once, those whose time is out included. The next click or image waits for its
//!   turn there, within its own time, while the drive may still answer, and is told that the disk is busy as soon as a
//!   question there ran out of time; a hover does not wait. Elsewhere than on Windows a path does not tell what it is on:
//!   there, only the folder a thread is stuck in is not asked about again, and at most [`MAX_LEFT`] threads are left.
//! - **It is nobody else's trouble.** A thread whose question ran out of time is left to itself, and so is one that is on
//!   a network drive when its session asks the next question: that one gets a new thread. No question is refused a thread
//!   because others are stuck, and one about a drive of this computer is refused nothing.
//! - **No answer is not "no such file".** After a while Windows takes the server for gone and says so at once, as one kind
//!   of "not found": such an error is noted ([`note`]), and what was not found may be there ([`unanswered`]).

use crate::clock::Clock;
use crate::state::lock;
use crate::sys;
use crate::terminal::find_path::{DirSource, Entry, Kind, Listing, Volume};
use crate::terminal::local_path::Resolver;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{self, ErrorKind};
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

/// Questions on one network drive at once, late ones included.
const MAX_AT_DRIVE: usize = 2;

/// Hovers among them: the other place is a click's.
const MAX_HOVERS_AT_DRIVE: usize = 1;

/// Clicks and images that wait for a place on one network drive; one more is `Busy`.
const MAX_WAITING_AT_DRIVE: usize = 32;

/// Threads left on a question that ran out of time elsewhere than on a network drive, in the whole companion. At the
/// limit a session keeps its thread, busy, and nobody else notices.
const MAX_LEFT: usize = 32;

/// What hangs together on the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceKind {
    /// A drive of this computer (Windows).
    OwnDrive,
    /// Any other drive: a mapped one, or one that cannot be told.
    NetworkDrive,
    /// A folder, on whatever it is (macOS, Linux).
    Folder,
}

/// A question on a thread.
#[derive(Default)]
struct Question {
    /// One that waits for a slow disk (a click, an image), not a hover.
    patient: bool,
    /// It came to a place that takes no more: its answer tells nothing.
    blocked: AtomicBool,
    /// The disk gave no answer about some name ([`no_answer`]).
    unanswered: AtomicBool,
}

/// Where on the disk a question is.
struct At {
    place: PathBuf,
    kind: PlaceKind,
    /// It waits for its turn there.
    waits: bool,
}

/// A question a thread is on, from the moment it is handed over until it is answered.
struct Asked {
    question: Arc<Question>,
    /// `None` before it asks the disk about anything, and on a drive of this computer.
    at: Option<At>,
    /// Its time is out: nobody waits for the answer.
    late: bool,
    /// Its thread is no session's any more.
    left: bool,
}

impl Asked {
    fn is(&self, question: &Arc<Question>) -> bool {
        Arc::ptr_eq(&self.question, question)
    }

    /// On a network drive, or about to be.
    fn on_network(&self) -> bool {
        self.at
            .as_ref()
            .is_some_and(|at| at.kind == PlaceKind::NetworkDrive)
    }

    fn waits(&self) -> bool {
        self.at.as_ref().is_some_and(|at| at.waits)
    }
}

/// The questions the threads are on: one list for the whole companion.
pub struct Disks {
    asked: Mutex<Vec<Asked>>,
    /// Told when a question has moved, was answered or is late.
    moved: Condvar,
    /// What a place ([`place`]) is.
    kind: fn(&Path) -> PlaceKind,
}

impl Default for Disks {
    fn default() -> Disks {
        Disks::told_by(system_kind)
    }
}

/// Whether a question may go on.
enum Room {
    Yes,
    /// When its turn comes.
    Wait,
    No,
}

impl Disks {
    /// `kind` tells what a place is; it must not ask the disk.
    pub fn told_by(kind: fn(&Path) -> PlaceKind) -> Disks {
        Disks {
            asked: Mutex::default(),
            moved: Condvar::new(),
            kind,
        }
    }

    /// Whether `question` may ask the disk about `path` now; its place is taken before anybody else is asked. May wait
    /// until its turn comes or its time is out.
    fn enter(&self, question: &Arc<Question>, path: &Path) -> bool {
        let path = comparable(path);
        let place = place(&path);
        // Nothing of the disk is asked with the list locked.
        let kind = (self.kind)(&place);
        let mut asked = lock(&self.asked);
        loop {
            // An answer nobody waits for needs no more of the disk.
            let Some(mine) = asked.iter().position(|a| a.is(question) && !a.late) else {
                return false;
            };
            let room = room(&asked, mine, &path, &place, kind);
            let at = |waits: bool| {
                Some(At {
                    place: place.clone(),
                    kind,
                    waits,
                })
            };
            let now = match room {
                Room::Yes if kind != PlaceKind::OwnDrive => at(false),
                Room::Wait => at(true),
                Room::Yes | Room::No => None,
            };
            let held = |at: &At| !at.waits;
            let before = std::mem::replace(&mut asked[mine].at, now);
            if before.filter(held).is_some_and(|b| {
                let now = asked[mine].at.as_ref().filter(|at| held(at));
                now.is_none_or(|now| now.place != b.place)
            }) {
                // It has left another place.
                self.moved.notify_all();
            }
            match room {
                Room::Yes => return true,
                Room::No => return false,
                Room::Wait => {
                    asked = self
                        .moved
                        .wait(asked)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }

    /// Whether `question` is on a network drive, or about to be.
    fn on_network(&self, question: &Arc<Question>) -> bool {
        lock(&self.asked)
            .iter()
            .any(|a| a.is(question) && a.on_network())
    }
}

/// Whether the question `mine` of `asked` may go on at `path`, which is in `place`.
fn room(asked: &[Asked], mine: usize, path: &Path, place: &Path, kind: PlaceKind) -> Room {
    let patient = asked[mine].question.patient;
    let others = || {
        asked
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != mine)
            .filter_map(|(_, a)| a.at.as_ref().map(|at| (a, at)))
    };
    // A hover gives way to whatever is stuck there, a click only to another click (or an image): a hover's time is so
    // short that a disk which is merely slow runs over it.
    let stuck = |a: &Asked, at: &At| a.late && !at.waits && (a.question.patient || !patient);
    match kind {
        PlaceKind::OwnDrive => Room::Yes,
        PlaceKind::Folder => {
            if others().any(|(a, at)| stuck(a, at) && path.starts_with(&at.place)) {
                Room::No
            } else {
                Room::Yes
            }
        }
        PlaceKind::NetworkDrive => {
            let there = || others().filter(|(_, at)| at.place == place);
            let inside = || there().filter(|(_, at)| !at.waits);
            let has_it = asked[mine]
                .at
                .as_ref()
                .is_some_and(|at| at.place == place && !at.waits);
            if there().any(|(a, at)| stuck(a, at)) {
                Room::No
            } else if has_it
                || (inside().count() < MAX_AT_DRIVE
                    && (patient
                        || inside().filter(|(a, _)| !a.question.patient).count()
                            < MAX_HOVERS_AT_DRIVE))
            {
                Room::Yes
            } else if patient && there().filter(|(_, at)| at.waits).count() < MAX_WAITING_AT_DRIVE {
                Room::Wait
            } else {
                Room::No
            }
        }
    }
}

thread_local! {
    /// The question this thread is on.
    static ASKED: RefCell<Option<(Arc<Question>, Arc<Disks>)>> = const { RefCell::new(None) };
}

/// Told by whoever asks the disk, before each name: false when the question must not go on, for its place takes no
/// more or its time is out. May wait. True on a thread with no question.
pub fn may_touch(path: &Path) -> bool {
    ASKED.with_borrow(|asked| {
        let Some((question, disks)) = asked else {
            return true;
        };
        let may = disks.enter(question, path);
        if !may {
            question.blocked.store(true, Ordering::SeqCst);
        }
        may
    })
}

/// What the disk said, `None` for an error ([`note`]).
pub fn heard<T>(said: io::Result<T>) -> Option<T> {
    said.inspect_err(note).ok()
}

/// Keeps for [`unanswered`] that an error of the disk is no answer.
pub fn note(error: &io::Error) {
    if no_answer(error.kind(), error.raw_os_error(), cfg!(windows)) {
        ASKED.with_borrow(|asked| {
            if let Some((question, _)) = asked {
                question.unanswered.store(true, Ordering::SeqCst);
            }
        });
    }
}

/// Whether the disk gave this thread's question no answer about some name: what it did not find may be there.
pub fn unanswered() -> bool {
    ASKED.with_borrow(|asked| {
        asked
            .as_ref()
            .is_some_and(|(question, _)| question.unanswered.load(Ordering::SeqCst))
    })
}

/// Whether an error of the disk (its kind, the system's code) tells nothing about the file: whoever holds it, another
/// computer, could not be asked. Windows has many codes for it, some of which Rust takes for "not found" (53 and 67).
fn no_answer(kind: ErrorKind, code: Option<i32>, windows: bool) -> bool {
    matches!(
        kind,
        ErrorKind::ConnectionAborted
            | ErrorKind::ConnectionRefused
            | ErrorKind::ConnectionReset
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkDown
            | ErrorKind::NetworkUnreachable
            | ErrorKind::NotConnected
            | ErrorKind::StaleNetworkFileHandle
            | ErrorKind::TimedOut
    ) || (windows
        && matches!(
            code,
            Some(
                51
                | 53..=55
                | 57..=59
                | 64
                | 67
                | 121
                | 240
                | 1203
                | 1222
                | 1225
                | 1231..=1233
                | 1236
                | 1256
                | 1460
                | 2250,
            )
        ))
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

/// What a place is, without asking the disk: Windows has a table of its drive letters.
#[cfg(windows)]
fn system_kind(place: &Path) -> PlaceKind {
    let root = place.to_string_lossy();
    let own = match root.chars().next() {
        Some(letter) if letter.is_ascii_alphabetic() => own_drive(letter, sys::drive_device),
        // A volume by its own name (`\\?\Volume{…}\`): only this computer's have one.
        _ => root.to_ascii_lowercase().starts_with(r"\\?\volume{"),
    };
    if own {
        PlaceKind::OwnDrive
    } else {
        PlaceKind::NetworkDrive
    }
}

#[cfg(not(windows))]
fn system_kind(_: &Path) -> PlaceKind {
    PlaceKind::Folder
}

/// Whether a drive letter of Windows is a disk of this computer; `device` tells what a letter stands for, text only, so
/// that it is tested on every system.
#[cfg(any(windows, test))]
fn own_drive(letter: char, device: impl Fn(char) -> Option<String>) -> bool {
    let mut letter = letter;
    // A letter may stand for a folder of another (`subst`).
    for _ in 0..4 {
        let Some(target) = device(letter) else {
            return false;
        };
        let Some(folder) = target.strip_prefix(r"\??\") else {
            return target.starts_with(r"\Device\HarddiskVolume");
        };
        let mut folder = folder.chars();
        match (folder.next(), folder.next()) {
            (Some(other), Some(':')) if other.is_ascii_alphabetic() => letter = other,
            _ => return false,
        }
    }
    false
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

/// A question being answered: dropped once it is (or its job panicked), it frees the thread and its place.
struct Answering {
    question: Arc<Question>,
    disks: Arc<Disks>,
    busy: Arc<AtomicBool>,
    freed: Arc<Condvar>,
}

impl Drop for Answering {
    fn drop(&mut self) {
        ASKED.set(None);
        lock(&self.disks.asked).retain(|a| !a.is(&self.question));
        self.busy.store(false, Ordering::SeqCst);
        self.disks.moved.notify_all();
        self.freed.notify_all();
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
    disks: Arc<Disks>,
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
                return Err(self.give_up());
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
    /// With [`MAX_LEFT`] left already (but for those on network drives) the session keeps this one, busy. Says why there
    /// is no answer.
    pub fn give_up(self) -> Late {
        let mut workers = lock(&self.workers);
        let mut asked = lock(&self.disks.asked);
        let left = asked.iter().filter(|a| a.left && !a.on_network()).count();
        let Some(mine) = asked.iter_mut().find(|a| a.is(&self.question)) else {
            return Late::Time;
        };
        mine.late = true;
        let why = if mine.waits() { Late::Busy } else { Late::Time };
        let its = workers
            .get(&self.key)
            .and_then(|w| w.on.as_ref())
            .is_some_and(|on| Arc::ptr_eq(on, &self.question));
        if its && (mine.on_network() || left < MAX_LEFT) {
            mine.left = true;
            workers.remove(&self.key);
            self.freed.notify_all();
        }
        self.disks.moved.notify_all();
        why
    }
}

/// The threads of the sessions, by session id.
pub struct PathWorkers {
    workers: Arc<Mutex<HashMap<String, Worker>>>,
    /// Told when a thread has answered, or was left to itself.
    freed: Arc<Condvar>,
    disks: Arc<Disks>,
    patient: bool,
}

impl PathWorkers {
    /// `patient`: for clicks and images. `disks` is shared by all of a companion's.
    pub fn new(disks: &Arc<Disks>, patient: bool) -> PathWorkers {
        PathWorkers {
            workers: Arc::default(),
            freed: Arc::default(),
            disks: Arc::clone(disks),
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
        if self.taken(&workers, key) {
            if let Some(worker) = workers.get_mut(key) {
                if worker.waiting >= MAX_WAITING {
                    return Err(Late::Busy);
                }
                worker.waiting += 1;
            }
            while self.taken(&workers, key) && spent() <= ms {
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

    /// Whether the thread of `key` takes no question now. One on a network drive is not waited for.
    fn taken(&self, workers: &HashMap<String, Worker>, key: &str) -> bool {
        workers.get(key).is_some_and(|w| {
            w.busy.load(Ordering::SeqCst)
                && !w.on.as_ref().is_some_and(|on| self.disks.on_network(on))
        })
    }

    /// Lets the threads go that are on no question (an image's, once it is read).
    pub fn let_go(&self) {
        lock(&self.workers).retain(|_, w| w.busy.load(Ordering::SeqCst) || w.waiting > 0);
    }

    fn hand<T: Send + 'static>(
        &self,
        workers: &mut MutexGuard<'_, HashMap<String, Worker>>,
        session: &str,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Pending<T>, Busy> {
        if self.taken(workers, session) {
            return Err(Busy);
        }
        // Left to its question on a network drive, whose asker has the answer all the same.
        if let Some(worker) = workers.get(session)
            && worker.busy.load(Ordering::SeqCst)
        {
            let on = worker.on.clone();
            let mut asked = lock(&self.disks.asked);
            if let Some(a) = asked
                .iter_mut()
                .find(|a| on.as_ref().is_some_and(|on| a.is(on)))
            {
                a.left = true;
            }
            workers.remove(session);
        }
        if !workers.contains_key(session) {
            let worker = Worker::start().ok_or(Busy)?;
            workers.insert(session.to_owned(), worker);
        }
        let Some(worker) = workers.get_mut(session) else {
            return Err(Busy);
        };
        worker.busy.store(true, Ordering::SeqCst);
        let question = Arc::new(Question {
            patient: self.patient,
            ..Question::default()
        });
        worker.on = Some(Arc::clone(&question));
        lock(&self.disks.asked).push(Asked {
            question: Arc::clone(&question),
            at: None,
            late: false,
            left: false,
        });
        let (tell, answer) = mpsc::channel();
        let answering = Answering {
            question: Arc::clone(&question),
            disks: Arc::clone(&self.disks),
            busy: Arc::clone(&worker.busy),
            freed: Arc::clone(&self.freed),
        };
        let run: Job = Box::new(move || {
            let question = Arc::clone(&answering.question);
            ASKED.set(Some((Arc::clone(&question), Arc::clone(&answering.disks))));
            let answer = job();
            // Free before the answer goes: whoever has the answer may ask again.
            drop(answering);
            let _ = tell.send(if question.blocked.load(Ordering::SeqCst) {
                Err(Busy)
            } else {
                Ok(answer)
            });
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
            disks: Arc::clone(&self.disks),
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
        let meta = heard(std::fs::metadata(self.local.resolve(path)?))?;
        Some(if meta.is_file() {
            Kind::File
        } else if meta.is_dir() {
            Kind::Folder
        } else {
            Kind::Other
        })
    }

    fn list(&mut self, dir: &Path, cap: usize) -> Listing {
        let folder = self.local.resolve(dir);
        let Some(read) = folder.and_then(|folder| heard(std::fs::read_dir(folder))) else {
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
            local: sys::is_local_volume(&dir).unwrap_or(false),
            case_sensitive: sys::case_sensitive(&dir).unwrap_or(cfg!(target_os = "linux")),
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

    /// A drive of another computer, and the rest of this one's, on every system.
    fn told(place: &Path) -> PlaceKind {
        if place.starts_with(if cfg!(windows) { r"z:\" } else { "/z" }) {
            PlaceKind::NetworkDrive
        } else {
            PlaceKind::OwnDrive
        }
    }

    fn pool() -> PathWorkers {
        PathWorkers::new(&Arc::default(), true)
    }

    /// The hovers and the clicks of a companion where Z is a network drive.
    fn with_a_network_drive() -> (Arc<Disks>, PathWorkers, PathWorkers) {
        let disks = Arc::new(Disks::told_by(told));
        let hovers = PathWorkers::new(&disks, false);
        let clicks = PathWorkers::new(&disks, true);
        (disks, hovers, clicks)
    }

    /// A question that is at `path` until the sender is used or dropped, and that it has begun.
    fn held(workers: &PathWorkers, key: &str, path: &'static str) -> (Sender<()>, Pending<bool>) {
        let (release, pending, begun) = going(workers, key, path);
        begun.recv().unwrap();
        (release, pending)
    }

    /// The same, perhaps waiting for its turn there: the receiver is told whether it may, once it knows.
    fn going(
        workers: &PathWorkers,
        key: &str,
        path: &'static str,
    ) -> (Sender<()>, Pending<bool>, Receiver<bool>) {
        let (release, gate) = mpsc::channel::<()>();
        let (tell, begun) = mpsc::channel();
        let pending = workers
            .submit(key, move || {
                let may = may_touch(Path::new(path));
                tell.send(may).unwrap();
                let _ = gate.recv();
                may
            })
            .unwrap();
        (release, pending, begun)
    }

    /// Waits until as many questions are late.
    fn late(disks: &Disks, n: usize) {
        while lock(&disks.asked).iter().filter(|a| a.late).count() != n {
            std::thread::yield_now();
        }
    }

    /// Waits until as many questions are on network drives, waiting or not: how many of them wait.
    fn at_drives(disks: &Disks, n: usize) -> usize {
        loop {
            let asked = lock(&disks.asked);
            if asked.iter().filter(|a| a.on_network()).count() == n {
                return asked.iter().filter(|a| a.waits()).count();
            }
            drop(asked);
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_stuck_thread_is_left_and_its_place_is_not_asked_again() {
        let disks = Arc::default();
        let hovers = PathWorkers::new(&disks, false);
        let clicks = PathWorkers::new(&disks, true);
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
        assert_eq!(pending.give_up(), Late::Time);
        assert_eq!(hover(HOME), Ok(true));
        assert_eq!(hover(Z_DEEP), Err(Late::Busy));
        assert_eq!(open(Z_TOO), Ok(true));
        // A click too: then the place is busy for both.
        let (release_click, pending) = held(&clicks, "t_a", Z);
        assert_eq!(pending.give_up(), Late::Time);
        assert_eq!(open(Z_TOO), Err(Late::Busy));
        assert_eq!(open(HOME), Ok(true));
        late(&disks, 2);
        // The disk answers at last: nobody hears it, and the place may be asked again.
        drop(release);
        drop(release_click);
        late(&disks, 0);
        assert_eq!(hover(Z_TOO), Ok(true));
        assert_eq!(open(Z_TOO), Ok(true));
    }

    /// Threads stuck in one place, however many, refuse nobody a thread; only the session at the limit keeps its own.
    #[test]
    fn so_many_threads_are_left_and_others_have_theirs() {
        let disks = Arc::new(Disks::told_by(|_| PlaceKind::Folder));
        let workers = PathWorkers::new(&disks, true);
        let clock = ManualClock::at(0);
        let mut releases = Vec::new();
        for _ in 0..=MAX_LEFT {
            let (release, pending) = held(&workers, "t_a", Z);
            pending.give_up();
            releases.push(release);
        }
        late(&disks, MAX_LEFT + 1);
        assert_eq!(workers.ask("t_new", &clock, 2000, || 2), Ok(2));
        assert_eq!(workers.sessions(), ["t_a", "t_new"]);
        assert!(matches!(workers.submit("t_a", || 3), Err(Busy)));
        drop(releases);
        late(&disks, 0);
        assert_eq!(workers.ask("t_a", &clock, 2000, || 4), Ok(4));
    }

    /// Clicks of twelve sessions at once on a drive that hangs: two go there, and once one of them is late the rest
    /// are told, having asked the drive nothing.
    #[test]
    fn no_more_than_two_at_once_at_a_network_drive() {
        let (disks, hovers, clicks) = with_a_network_drive();
        let clock = ManualClock::at(0);
        let mut going: Vec<_> = (0..12)
            .map(|n| going(&clicks, &format!("t_{n}"), Z))
            .collect();
        assert_eq!(at_drives(&disks, 12), 12 - MAX_AT_DRIVE);
        // Files of this computer, in any session, for either; a hover at the drive is told at once.
        for key in ["t_0", "t_11", "t_new"] {
            let open = clicks.ask(key, &clock, 2000, || may_touch(Path::new(HOME)));
            assert_eq!(open, Ok(true), "{key}");
            let hover = hovers.submit(key, || may_touch(Path::new(HOME))).unwrap();
            assert_eq!(hover.wait(&clock, 30), Ok(true), "{key}");
            let hover = hovers.submit(key, || may_touch(Path::new(Z_TOO))).unwrap();
            assert_eq!(hover.wait(&clock, 30), Err(Late::Busy), "{key}");
        }
        let inside: Vec<_> = going
            .extract_if(.., |g| g.2.try_recv() == Ok(true))
            .collect();
        assert_eq!(inside.len(), MAX_AT_DRIVE);
        let mut inside = inside.into_iter();
        let (release, pending, _) = inside.next().unwrap();
        assert_eq!(pending.give_up(), Late::Time);
        for (release, pending, may) in going {
            assert_eq!(may.recv(), Ok(false));
            drop(release);
            assert_eq!(pending.wait(&clock, 2000), Err(Late::Busy));
        }
        assert_eq!(at_drives(&disks, MAX_AT_DRIVE), 0);
        let again = || clicks.ask("t_new", &clock, 2000, || may_touch(Path::new(Z_TOO)));
        assert_eq!(again(), Err(Late::Busy));
        // The drive answers: the one in time has its answer, and the next may ask.
        drop(release);
        late(&disks, 0);
        let (release, pending, _) = inside.next().unwrap();
        drop(release);
        assert_eq!(pending.wait(&clock, 2000), Ok(true));
        assert_eq!(again(), Ok(true));
    }

    /// While a network drive answers, a click there waits for its turn; not past its time.
    #[test]
    fn a_click_waits_for_its_turn_at_a_network_drive() {
        let (disks, hovers, clicks) = with_a_network_drive();
        let clock = ManualClock::at(0);
        // One place at most is a hover's.
        let (release_hover, hover) = held(&hovers, "t_a", Z);
        let other = hovers.submit("t_b", || may_touch(Path::new(Z))).unwrap();
        assert_eq!(other.wait(&clock, 30), Err(Late::Busy));
        let (release_first, first) = held(&clicks, "t_a", Z);
        let (release_next, next, may) = going(&clicks, "t_b", Z_TOO);
        let (release_last, last, last_may) = going(&clicks, "t_c", Z_TOO);
        assert_eq!(at_drives(&disks, 4), 2);
        assert!(may.try_recv().is_err() && last_may.try_recv().is_err());
        // One goes away, and either of the two goes on.
        assert_eq!(last.give_up(), Late::Busy);
        assert_eq!(last_may.recv(), Ok(false));
        drop(release_first);
        assert_eq!(first.wait(&clock, 2000), Ok(true));
        assert_eq!(may.recv(), Ok(true));
        drop((release_next, release_last, release_hover));
        assert_eq!(next.wait(&clock, 2000), Ok(true));
        assert_eq!(hover.wait(&clock, 2000), Ok(true));
        assert_eq!(at_drives(&disks, 0), 0);
    }

    /// The session's next click has a thread of its own while the one before is on a network drive, in time or not.
    #[test]
    fn a_session_does_not_wait_for_its_thread_on_a_network_drive() {
        let (disks, _, clicks) = with_a_network_drive();
        let clock = ManualClock::at(0);
        let local = || clicks.ask("t_a", &clock, 2000, || may_touch(Path::new(HOME)));
        let (release, pending) = held(&clicks, "t_a", Z);
        assert_eq!(local(), Ok(true));
        assert_eq!(clicks.sessions(), ["t_a"]);
        drop(release);
        assert_eq!(pending.wait(&clock, 2000), Ok(true));
        let (release, pending) = held(&clicks, "t_a", Z);
        pending.give_up();
        assert_eq!(local(), Ok(true));
        drop(release);
        late(&disks, 0);
    }

    /// A question that goes on to another drive leaves its place to the next, and one whose time is out goes nowhere.
    #[test]
    fn a_place_is_left_for_the_next_and_a_late_question_goes_nowhere() {
        let (disks, _, clicks) = with_a_network_drive();
        let (went, gone) = mpsc::channel();
        let walks = |key: &str| {
            let (step, gate) = mpsc::channel::<()>();
            let went = went.clone();
            let pending = clicks.submit(key, move || {
                for path in [Z, HOME, Z_TOO] {
                    let _ = went.send(may_touch(Path::new(path)));
                    let _ = gate.recv();
                }
            });
            (step, pending.unwrap())
        };
        let (a, first) = walks("t_a");
        let (_b, _second) = walks("t_b");
        assert_eq!((gone.recv(), gone.recv()), (Ok(true), Ok(true)));
        let (_c, _third) = walks("t_c");
        assert_eq!(at_drives(&disks, 3), 1);
        assert!(gone.try_recv().is_err());
        // The first goes to this computer's own drive, the third to the place it left.
        a.send(()).unwrap();
        assert_eq!((gone.recv(), gone.recv()), (Ok(true), Ok(true)));
        assert_eq!(at_drives(&disks, 2), 0);
        assert_eq!(first.give_up(), Late::Time);
        a.send(()).unwrap();
        assert_eq!(gone.recv(), Ok(false));
    }

    #[test]
    fn what_no_answer_is() {
        // The codes of a server that is gone, with the kind Rust gives them there.
        for (kind, code) in [
            (ErrorKind::NotFound, 53),
            (ErrorKind::NotFound, 67),
            (ErrorKind::TimedOut, 121),
            (ErrorKind::Other, 64),
        ] {
            assert!(no_answer(kind, Some(code), true), "{code}");
        }
        for (kind, code) in [
            (ErrorKind::NotFound, 2),
            (ErrorKind::NotFound, 3),
            (ErrorKind::PermissionDenied, 5),
        ] {
            assert!(!no_answer(kind, Some(code), true), "{code}");
        }
        // Another system's numbers mean something else.
        assert!(!no_answer(ErrorKind::Other, Some(53), false));
        assert!(no_answer(ErrorKind::TimedOut, Some(110), false));
    }

    #[test]
    fn no_answer_is_noted_for_the_question_it_was_given_to() {
        let workers = pool();
        let clock = ManualClock::at(0);
        let ask = |said: ErrorKind| {
            workers.ask("t_a", &clock, 1000, move || {
                heard::<()>(Err(said.into()));
                // The next name is there; the one before may be.
                heard(Ok(()));
                unanswered()
            })
        };
        assert_eq!(ask(ErrorKind::HostUnreachable), Ok(true));
        assert_eq!(ask(ErrorKind::NotFound), Ok(false));
        assert!(!unanswered(), "no question");
    }

    #[test]
    fn a_drive_of_this_computer() {
        let device = |letter: char| {
            let target = match letter {
                'C' => r"\Device\HarddiskVolume3",
                'D' => r"\Device\CdRom0",
                // `subst`: of a folder, of another such letter, of a network drive, of a share, of itself.
                'S' => r"\??\C:\work",
                'T' => r"\??\S:\x",
                'U' => r"\??\Z:\x",
                'V' => r"\??\UNC\host\share",
                'W' => r"\??\W:\x",
                'Y' => r"\Device\Mup\;LanmanRedirector\;Y:0000000000012345\host\share",
                'Z' => r"\Device\LanmanRedirector\;Z:0000000000012345\host\share",
                _ => return None,
            };
            Some(target.to_owned())
        };
        let own: String = ('A'..='Z').filter(|&l| own_drive(l, device)).collect();
        assert_eq!(own, "CST");
        #[cfg(windows)]
        for (at, kind) in [
            (std::env::temp_dir().as_path(), PlaceKind::OwnDrive),
            (
                Path::new(r"\\?\Volume{0f2f5a6e-0000-0000-0000-100000000000}\a"),
                PlaceKind::OwnDrive,
            ),
            (Path::new(r"!:\a"), PlaceKind::NetworkDrive),
        ] {
            assert_eq!(system_kind(&place(&comparable(at))), kind, "{at:?}");
        }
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
        workers.let_go();
        assert_eq!(workers.sessions(), ["t_a"]);
        release.send(()).unwrap();
        assert_eq!(held.wait(&*clock, 30), Ok(true));
        lock(&workers.workers).get_mut("t_a").unwrap().waiting = 0;
        workers.let_go();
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
