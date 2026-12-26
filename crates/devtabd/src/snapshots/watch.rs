//! The companion's own watching of each added project (`[history] watch = "own"`): a watcher of the project's folder
//! (`devtab_watch`, its thread) hands over batches of paths; they are only noted, as the project's waiting paths, and a
//! token is queued for the history's thread, which takes the paths that are due and turns each into a point of the
//! history — filter, read, hash, compare with what the companion last saw of the file (the index, `tree.rs`), record.
//!
//! - **Filter before the disk:** a path the copies leave out (`exclude::left_out`: `.git`, a secret, a built-in name, the
//!   person's patterns) is never opened; it leaves the index.
//! - **Read:** only through `read_for_copy`; a file the same as the index says gets no point, a changed or new one an
//!   "External change" with its bytes; a binary file or one above the text limit a point without its text, at most one
//!   every [`NO_TEXT_GAP_MS`]; a path gone from a file the index knew a "Deleted" without content (every file the index
//!   knew under a folder that went); a folder that appeared is walked by the rules of the watching; a link or a special
//!   file where a file was is a "Deleted" too, and noted for S6; a regular file that cannot be read now is tried again
//!   twice, [`FILE_GAP_MS`] apart, and is never taken for deleted.
//! - **At most one point with text per file every [`FILE_GAP_MS`]:** a path changed sooner waits, and its latest state is
//!   recorded then; nothing waiting is dropped.
//! - **One group per batch:** the points of one turn, when two or more, are one group (`group` = the label, the time of
//!   `Store::begin_group`); the turns of a stream the watcher cut by its longest wait (`continued`) join it, until a turn
//!   of a batch that is not continued, or [`GROUP_MAX_MS`].
//! - **No limit on the number of paths, nothing dropped:** the waiting paths are a set; past [`PENDING_MAX`] of them, or
//!   when the watcher says events were lost, the project's whole folder is checked against the index instead.
//! - **Room:** automatic points stop with text [`AUTOMATIC_RESERVE_BYTES`] before the store's budget (the page's writes
//!   go on to the budget itself); a point without text is kept instead. A project that grew by
//!   [`EARLY_RETENTION_BYTES`] since its last retention is retained at once.
//! - **The page's own writes:** a path the page is writing (a folder: everything under it) waits until the write told
//!   the index what it left (`Watching::page_writes`); a pass that looked at a path a write touched meanwhile records
//!   nothing for it and leaves it to the next look, which compares the disk with that index.
//!
//! Every outcome is counted ([`WatchCounts`]); the debug log gets the counts and the project's id, never a path.

use super::check::{BURST_PATHS, BURST_QUIET_MS, CHECK_EVERY_MS, CheckWhy};
use super::report::GapCause;
use super::store::{Before, NewPoint};
use super::tree::Entry;
use super::worker::{Job, Jobs};
use super::{
    At, CompanionSnapshots, HistorySource as _, OnDisk, blob, check_room, exclude, look,
    read_for_copy,
};
use crate::clock::Clock;
use crate::state::Supervisor;
use devtab_companion_api::admin::HistoryWatch;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The label of a point of a file changed or created outside the page.
pub const CHANGED: &str = "External change";
/// The label of a point of a file gone (no content: its last one is in an earlier point, or in git).
pub const DELETED: &str = "Deleted";
/// What records the points of the watching.
pub const METHOD: &str = "watch";
/// At most one point with text per file this often (ms); a later change waits for it.
pub const FILE_GAP_MS: u64 = 2_000;
/// At most one point without text per file this often (ms): a binary file that changes every second.
pub const NO_TEXT_GAP_MS: u64 = 10 * 60_000;
/// A group of a stream of batches is closed after this long (ms) however the stream goes on.
pub const GROUP_MAX_MS: u64 = 60_000;
/// Most paths waiting in a project; past it they are forgotten and the whole folder is checked instead.
pub const PENDING_MAX: usize = 100_000;
/// Most points recorded with one write of the index.
pub const PART_POINTS: usize = 200;
/// Most bytes of contents held for one write of the index.
pub const PART_BYTES: usize = 64 << 20;
/// Tries to read a regular file that cannot be read now before it is counted as failed.
pub const READ_TRIES: u8 = 3;
/// Automatic copies keep their text only while the store is this far below its budget: the rest is the page's.
pub const AUTOMATIC_RESERVE_BYTES: u64 = 256 << 20;
/// A project whose store grew by this much through its automatic points since its last retention is retained at once.
pub const EARLY_RETENTION_BYTES: u64 = 64 << 20;
/// Most paths taken from a project in one job: between them the job checks for a stop and for room.
pub const TURN_PATHS: usize = super::MAX_AUTOMATIC_FILES;
const DAY_MS: u64 = 86_400_000;

/// What the watching did with a project's paths on one day (UTC), for `devtab history status` and the debug log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WatchCounts {
    /// The day, as days since the epoch.
    pub day: u64,
    /// Points recorded (a change kept with its text, a point without text, a deletion).
    pub kept: u64,
    /// Files read and found the same as the companion last saw them.
    pub unchanged: u64,
    /// Paths left out by rule (and paths that are not the project's), never opened.
    pub left_out: u64,
    /// Changes of binary files and files above the text limit (recorded without text, at most one every ten minutes).
    pub no_text: u64,
    /// Changes whose text was not kept for lack of room.
    pub no_room: u64,
    /// Points that could not be written, and files that could not be read after every try.
    pub failed: u64,
}

impl WatchCounts {
    fn add(&mut self, other: &Self) {
        self.kept += other.kept;
        self.unchanged += other.unchanged;
        self.left_out += other.left_out;
        self.no_text += other.no_text;
        self.no_room += other.no_room;
        self.failed += other.failed;
    }
}

/// A path waiting, with its tries to read a file that could not be read.
#[derive(Debug, Clone, Copy, Default)]
struct Waiting {
    tries: u8,
    /// Not taken before this time (a try to read again).
    not_before_ms: u64,
}

/// The open group of a stream of batches.
#[derive(Debug, Clone, Copy)]
struct Group {
    /// The group's time (`Store::begin_group`): every point of it has it.
    time_ms: u64,
    /// When it was begun, on the supervisor's clock.
    opened_ms: u64,
}

/// The state of one project's watching.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // flags of their own, set and taken apart
struct Project {
    waiting: HashMap<String, Waiting>,
    /// The whole folder is to be checked against the index (events were lost, the waiting paths overflowed).
    rescan: bool,
    /// A token of the project is in the history's queue.
    queued: bool,
    /// The last batch was cut by the watcher's longest wait: more of its stream follows.
    continued: bool,
    group: Option<Group>,
    /// When each path last got a point with text from the watching (the rule of [`FILE_GAP_MS`]).
    last_point: HashMap<String, u64>,
    /// When each path last got a point without text (the rule of [`NO_TEXT_GAP_MS`]).
    last_no_text: HashMap<String, u64>,
    /// Bytes of contents recorded since the project's last retention.
    added_bytes: u64,
    counts: WatchCounts,
    /// Paths of the stream of batches going on (cut by the watcher's longest wait).
    stream_paths: usize,
    /// A stream of more than [`BURST_PATHS`] paths ended: the folder is checked once the project is quiet.
    burst: bool,
    /// When the last batch came.
    last_batch_ms: u64,
    /// When the last check of the whole folder ended (the next one is due [`CHECK_EVERY_MS`] later); `None` before
    /// the first.
    last_check_ms: Option<u64>,
    /// What the last check of the whole folder found, for `devtab history status`.
    last_check: Option<LastCheck>,
    /// What the project's watching found when it started.
    start: Option<StartFacts>,
}

/// What the last check of a project's whole folder in this run found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastCheck {
    /// When it ended, on the supervisor's clock.
    pub at_ms: u64,
    /// Points it recorded: changes no event reported (or, at the start of the watching, changes made while the
    /// companion did not watch); `None` for a first walk, which only filled the index.
    pub found: Option<u64>,
    /// It was the check at the start of the project's watching.
    pub at_start: bool,
}

/// What a project's watching found when it started: whether there was an index, and when the companion last watched
/// the project before (the start of the gap the first check closes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartFacts {
    pub had_index: bool,
    pub seen_ms: Option<u64>,
    /// The reconciliation of a project opened in the server took these already (`HistorySource::opened`).
    pub used: bool,
}

/// Whether a waiting path may be taken at `now_ms`: its try is due, and its last point is [`FILE_GAP_MS`] old (or in the
/// future: the clock went back, and it waits no longer).
fn due(w: &Waiting, last_point: Option<u64>, now_ms: u64) -> bool {
    now_ms >= w.not_before_ms
        && last_point.is_none_or(|t| now_ms >= t.saturating_add(FILE_GAP_MS) || now_ms < t)
}

/// The waiting paths of every project, shared with the watchers' callbacks (which hold no supervisor).
#[derive(Default)]
pub struct Waits {
    projects: Mutex<HashMap<String, Project>>,
    /// The page's writes: the pipeline leaves the paths they touch waiting.
    writes: Mutex<Writes>,
}

/// Whether `rel` is the path `written` or under it as a folder.
fn covers(written: &str, rel: &str) -> bool {
    rel.strip_prefix(written)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The page's writes into the projects, as the pipeline must know them: the paths being written now (a folder's
/// covers everything under it), and the writes done while a pass of the watching ran — what such a write touched, the
/// pass leaves to the next look, which compares the disk with the index the write left.
#[derive(Default)]
struct Writes {
    /// (project, path) being written, with how many guards hold each.
    now: HashMap<(String, String), usize>,
    /// The writes done while a pass ran: (number, project, path).
    done: Vec<(u64, String, String)>,
    /// The number of the last write done.
    last: u64,
    /// The passes running, each by the number of the last write done when it began.
    passes: Vec<u64>,
}

impl Writes {
    fn writing(&self, project: &str, rel: &str) -> bool {
        self.now.keys().any(|(p, w)| p == project && covers(w, rel))
    }

    /// Whether a write touches `rel` now, or touched it since the pass that began at `since`.
    fn touched(&self, project: &str, rel: &str, since: u64) -> bool {
        self.writing(project, rel)
            || self
                .done
                .iter()
                .any(|(n, p, w)| *n > since && p == project && covers(w, rel))
    }

    /// Forgets the writes done before every pass running began.
    fn prune(&mut self) {
        match self.passes.iter().min().copied() {
            Some(first) => self.done.retain(|(n, _, _)| *n > first),
            None => self.done.clear(),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Waits {
    /// Notes a batch of the project's watcher — nothing is read — and queues the project's token when it has
    /// none queued. Paths that are not the project's (outside the root, `.git`, not UTF-8, a control character) are
    /// counted as left out.
    fn note(
        &self,
        jobs: &Jobs,
        now_ms: u64,
        project: &str,
        root: &Path,
        batch: &devtab_watch::Batch,
    ) {
        let mut outside = 0u64;
        let rels: Vec<String> = batch
            .created
            .iter()
            .chain(&batch.modified)
            .chain(&batch.removed)
            .filter_map(|p| {
                let rel = p
                    .to_str()
                    .and_then(|s| crate::policy::paths::server_path_to_rel(root, s));
                if rel.is_none() {
                    outside += 1;
                }
                rel
            })
            .collect();
        let paths = rels.len() + usize::try_from(outside).unwrap_or(usize::MAX);
        let token = {
            let mut projects = lock(&self.projects);
            let p = projects.entry(project.to_owned()).or_default();
            p.counts.left_out += outside;
            p.last_batch_ms = now_ms;
            if batch.continued {
                p.stream_paths = p.stream_paths.saturating_add(paths);
            } else {
                p.burst |= p.stream_paths.saturating_add(paths) > BURST_PATHS;
                p.stream_paths = 0;
            }
            for rel in rels {
                p.waiting.entry(rel).or_default();
            }
            if p.waiting.len() > PENDING_MAX {
                p.waiting.clear();
                p.rescan = true;
            }
            p.rescan |= batch.rescan;
            p.continued = batch.continued;
            let token = !p.queued && (p.rescan || !p.waiting.is_empty());
            p.queued |= token;
            token
        };
        if token {
            self.queue(jobs, project);
        }
    }

    /// Queues the project's token; when the queue is full, the project keeps its paths and the next look at what is due
    /// queues it again.
    fn queue(&self, jobs: &Jobs, project: &str) {
        if !jobs.push(Job::Watched(project.to_owned()))
            && let Some(p) = lock(&self.projects).get_mut(project)
        {
            p.queued = false;
        }
    }

    fn writing(&self, project: &str, rel: &str) -> bool {
        lock(&self.writes).writing(project, rel)
    }

    /// A pass of the watching begins: the number it compares the writes done later with.
    fn begin_pass(&self) -> u64 {
        let mut writes = lock(&self.writes);
        let since = writes.last;
        writes.passes.push(since);
        since
    }

    fn end_pass(&self, since: u64) {
        let mut writes = lock(&self.writes);
        if let Some(i) = writes.passes.iter().position(|s| *s == since) {
            writes.passes.swap_remove(i);
        }
        writes.prune();
    }

    fn touched(&self, project: &str, rel: &str, since: u64) -> bool {
        lock(&self.writes).touched(project, rel, since)
    }

    /// Puts paths back among the project's waiting ones, to be looked at again (a write of the page touched them while
    /// a pass looked).
    fn wait_again(&self, project: &str, rels: Vec<String>) {
        let mut projects = lock(&self.projects);
        let p = projects.entry(project.to_owned()).or_default();
        for rel in rels {
            p.waiting.entry(rel).or_default();
        }
    }
}

/// A path the page is writing — a folder with everything under it: the pipeline leaves it waiting until this is
/// dropped, and a pass that looked at it meanwhile leaves it to the next look (`Watching::page_writes`).
pub struct PageWrite<'a> {
    waits: &'a Waits,
    key: (String, String),
}

impl Drop for PageWrite<'_> {
    fn drop(&mut self) {
        let mut writes = lock(&self.waits.writes);
        if let Some(n) = writes.now.get_mut(&self.key) {
            *n -= 1;
            if *n == 0 {
                writes.now.remove(&self.key);
            }
        }
        writes.last += 1;
        if !writes.passes.is_empty() {
            let n = writes.last;
            writes
                .done
                .push((n, self.key.0.clone(), self.key.1.clone()));
        }
    }
}

/// A pass of the watching running (`Pass`): the writes done meanwhile are kept for it until it ends.
struct PassMark<'a> {
    waits: &'a Waits,
    since: u64,
}

impl Drop for PassMark<'_> {
    fn drop(&mut self) {
        self.waits.end_pass(self.since);
    }
}

/// A watcher of the companion's own, running for a project.
struct Running {
    watcher: devtab_watch::Watcher,
    root: PathBuf,
}

/// The companion's own watching of the added projects: their watchers, their waiting paths, their counts.
#[derive(Default)]
pub struct Watching {
    waits: Arc<Waits>,
    running: Mutex<HashMap<String, Running>>,
    /// One start or stop of the watchers at a time.
    sync_turn: Mutex<()>,
    /// The setting the watchers were last matched to (`None` before the first time).
    last_setting: Mutex<Option<HistoryWatch>>,
    /// The projects added when the watchers were last matched: one not among them was added since.
    known_ids: Mutex<Option<HashSet<String>>>,
    /// Retentions queued early (a project grew by [`EARLY_RETENTION_BYTES`]), for the tests' counts.
    early_retentions: AtomicU64,
}

/// A project's watcher as `devtab history watch` and `status` show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatcherState {
    /// Why the folder is polled instead of watched by the system's events; `None` when it is not.
    pub polling: Option<String>,
}

impl Watching {
    /// Notes a batch of a project's watcher (the seam's `watched`, the watcher's callback): nothing is read.
    pub fn note(&self, sup: &Supervisor, project: &str, root: &Path, batch: &devtab_watch::Batch) {
        self.waits
            .note(&sup.history_jobs, sup.clock.now_ms(), project, root, batch);
    }

    /// The page writes `rel` of the project — a file, or a folder with everything under it — until the guard is
    /// dropped: the pipeline leaves the paths waiting meanwhile, and takes them at its next look at what is due; a pass
    /// that looked at one of them before leaves it to that look.
    pub fn page_writes(&self, project: &str, rel: &str) -> PageWrite<'_> {
        let key = (project.to_owned(), rel.to_owned());
        *lock(&self.waits.writes).now.entry(key.clone()).or_default() += 1;
        PageWrite {
            waits: &self.waits,
            key,
        }
    }

    /// What the watching did with the project's paths today (UTC).
    pub fn counts(&self, project: &str, now_ms: u64) -> WatchCounts {
        lock(&self.waits.projects)
            .get(project)
            .map(|p| p.counts)
            .filter(|c| c.day == now_ms / DAY_MS)
            .unwrap_or(WatchCounts {
                day: now_ms / DAY_MS,
                ..WatchCounts::default()
            })
    }

    /// How many paths of the project wait.
    pub fn waiting(&self, project: &str) -> usize {
        lock(&self.waits.projects)
            .get(project)
            .map_or(0, |p| p.waiting.len())
    }

    /// Whether the project's whole folder is to be checked against the index.
    pub fn rescan_due(&self, project: &str) -> bool {
        lock(&self.waits.projects)
            .get(project)
            .is_some_and(|p| p.rescan)
    }

    /// Retentions queued early since the companion started.
    pub fn early_retentions(&self) -> u64 {
        self.early_retentions.load(Ordering::SeqCst)
    }

    /// Whether a watcher of the project runs, and why it polls if it does.
    pub fn running(&self, project: &str) -> Option<WatcherState> {
        lock(&self.running).get(project).map(|r| WatcherState {
            polling: r
                .watcher
                .polling()
                .map(str::to_owned)
                .or_else(|| r.watcher.unwatched_reason()),
        })
    }

    /// The projects whose watcher runs.
    pub fn watched_projects(&self) -> Vec<String> {
        lock(&self.running).keys().cloned().collect()
    }

    /// Queues the token of every project with waiting paths due now, and the checks due: after a burst once the
    /// project was quiet for [`BURST_QUIET_MS`], and [`CHECK_EVERY_MS`] after the last one; forgets what the rules of
    /// [`FILE_GAP_MS`] and [`NO_TEXT_GAP_MS`] no longer need.
    pub fn queue_due(&self, jobs: &Jobs, now_ms: u64) {
        let mut tokens = Vec::new();
        let mut checks = Vec::new();
        {
            let writing: Vec<(String, String)> =
                lock(&self.waits.writes).now.keys().cloned().collect();
            let mut projects = lock(&self.waits.projects);
            for (id, p) in projects.iter_mut() {
                p.last_point
                    .retain(|_, t| now_ms < t.saturating_add(FILE_GAP_MS) && *t <= now_ms);
                p.last_no_text
                    .retain(|_, t| now_ms < t.saturating_add(NO_TEXT_GAP_MS) && *t <= now_ms);
                if p.burst && now_ms >= p.last_batch_ms.saturating_add(BURST_QUIET_MS) {
                    p.burst = false;
                    checks.push((id.clone(), CheckWhy::Burst));
                } else if let Some(last) = p.last_check_ms
                    && (now_ms >= last.saturating_add(CHECK_EVERY_MS) || now_ms < last)
                {
                    // Taken as done now; the check notes when it ends.
                    p.last_check_ms = Some(now_ms);
                    checks.push((id.clone(), CheckWhy::Hourly));
                }
                if p.queued {
                    continue;
                }
                let ready = p.rescan
                    || p.waiting.iter().any(|(rel, w)| {
                        due(w, p.last_point.get(rel).copied(), now_ms)
                            && !writing.iter().any(|(wp, wr)| wp == id && covers(wr, rel))
                    });
                if ready {
                    p.queued = true;
                    tokens.push(id.clone());
                }
            }
        }
        for id in tokens {
            self.waits.queue(jobs, &id);
        }
        for (id, why) in checks {
            let _ = jobs.push(Job::Check(id, why));
        }
    }

    /// A check of the project's whole folder ended (`last.at_ms`): the next one without a cause is an hour later.
    pub fn checked(&self, project: &str, last: LastCheck) {
        let mut projects = lock(&self.waits.projects);
        let p = projects.entry(project.to_owned()).or_default();
        p.last_check_ms = Some(last.at_ms);
        p.last_check = Some(last);
    }

    /// What the last check of the project's whole folder in this run found; `None` before the first.
    pub fn last_check(&self, project: &str) -> Option<LastCheck> {
        lock(&self.waits.projects)
            .get(project)
            .and_then(|p| p.last_check)
    }

    /// What the project's watching found when it started; `None` when it did not start in this run.
    pub fn start_facts(&self, project: &str) -> Option<StartFacts> {
        lock(&self.waits.projects)
            .get(project)
            .and_then(|p| p.start)
    }

    /// The same for the reconciliation of the project opened in the server, once: `None` again afterwards.
    pub fn take_start_facts(&self, project: &str) -> Option<StartFacts> {
        let mut projects = lock(&self.waits.projects);
        let facts = projects.get_mut(project)?.start.as_mut()?;
        if facts.used {
            return None;
        }
        facts.used = true;
        Some(*facts)
    }

    /// Notes a new start of the project's watching (its history was purged): no index, nothing watched before.
    pub fn restart(&self, project: &str) {
        lock(&self.waits.projects)
            .entry(project.to_owned())
            .or_default()
            .start = Some(StartFacts {
            had_index: false,
            seen_ms: None,
            used: true,
        });
    }

    /// Takes the project's paths due at `now_ms` (at most [`TURN_PATHS`], in the order of the paths) and whether the
    /// whole folder is to be checked; the token is no longer queued.
    fn take_due(&self, project: &str, now_ms: u64) -> Taken {
        let mut projects = lock(&self.waits.projects);
        let Some(p) = projects.get_mut(project) else {
            return Taken::default();
        };
        p.queued = false;
        let rescan = std::mem::take(&mut p.rescan);
        let mut ready: Vec<String> = p
            .waiting
            .iter()
            .filter(|(rel, w)| {
                due(w, p.last_point.get(*rel).copied(), now_ms) && !self.waits.writing(project, rel)
            })
            .map(|(rel, _)| rel.clone())
            .collect();
        ready.sort();
        let more = ready.len() > TURN_PATHS;
        ready.truncate(TURN_PATHS);
        let paths = ready
            .into_iter()
            .filter_map(|rel| p.waiting.remove(&rel).map(|w| (rel, w)))
            .collect();
        let group = p
            .group
            .filter(|g| now_ms.saturating_sub(g.opened_ms) < GROUP_MAX_MS);
        Taken {
            paths,
            rescan,
            more,
            group,
        }
    }

    /// Puts back the paths to read again, notes the open group, adds the counts and queues the token again when more is
    /// due.
    fn after_turn(&self, jobs: &Jobs, project: &str, now_ms: u64, turn: Turn) {
        let token = {
            let mut projects = lock(&self.waits.projects);
            let p = projects.entry(project.to_owned()).or_default();
            for (rel, mut w) in turn.retry {
                w.tries += 1;
                if w.tries >= READ_TRIES {
                    p.counts.failed += 1;
                    continue;
                }
                w.not_before_ms = now_ms.saturating_add(FILE_GAP_MS);
                p.waiting
                    .entry(rel)
                    .and_modify(|later| {
                        later.tries = w.tries;
                        later.not_before_ms = w.not_before_ms;
                    })
                    .or_insert(w);
            }
            for rel in turn.pointed {
                p.last_point.insert(rel, now_ms);
            }
            // A stream goes on, or the job left paths due for the next one: the group stays open.
            p.group = if p.continued || turn.more {
                turn.group
            } else {
                None
            };
            if p.counts.day != now_ms / DAY_MS {
                p.counts = WatchCounts {
                    day: now_ms / DAY_MS,
                    ..WatchCounts::default()
                };
            }
            p.counts.add(&turn.counts);
            p.added_bytes = p.added_bytes.saturating_add(turn.added_bytes);
            let early = p.added_bytes >= EARLY_RETENTION_BYTES;
            if early {
                p.added_bytes = 0;
            }
            let token = turn.more && !p.queued;
            p.queued |= token;
            (token, early)
        };
        if token.1 {
            self.queue_retention(jobs, project);
        }
        if token.0 {
            self.waits.queue(jobs, project);
        }
    }

    /// Notes that the project's store grew by `bytes` through automatic points; past [`EARLY_RETENTION_BYTES`] since its
    /// last retention, the retention of the project is queued at once.
    pub fn note_added(&self, jobs: &Jobs, project: &str, bytes: u64) {
        let early = {
            let mut projects = lock(&self.waits.projects);
            let p = projects.entry(project.to_owned()).or_default();
            p.added_bytes = p.added_bytes.saturating_add(bytes);
            let early = p.added_bytes >= EARLY_RETENTION_BYTES;
            if early {
                p.added_bytes = 0;
            }
            early
        };
        if early {
            self.queue_retention(jobs, project);
        }
    }

    fn queue_retention(&self, jobs: &Jobs, project: &str) {
        if jobs.push(Job::Retain(project.to_owned())) {
            self.early_retentions.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Whether a point without text of `rel` may be kept at `now_ms` (none in the last [`NO_TEXT_GAP_MS`]); when it may,
    /// it is noted as kept.
    fn no_text_due(&self, project: &str, rel: &str, now_ms: u64) -> bool {
        let mut projects = lock(&self.waits.projects);
        let p = projects.entry(project.to_owned()).or_default();
        let due = p
            .last_no_text
            .get(rel)
            .is_none_or(|t| now_ms >= t.saturating_add(NO_TEXT_GAP_MS) || now_ms < *t);
        if due {
            p.last_no_text.insert(rel.to_owned(), now_ms);
        }
        due
    }

    /// Forgets what the project's watching noted (its history was purged, or it is no longer added).
    pub fn forget(&self, project: &str) {
        lock(&self.waits.projects).remove(project);
    }

    /// Starts a watcher for every added project the companion's own watching can watch, and stops the others (all of
    /// them with `[history] watch = "server"`), each with what it needs: a start notes when the project's own watching
    /// began (`watch.json`) and queues its first look at the folder; a stop writes the index and notes when the
    /// companion last watched.
    pub fn sync(&self, sup: &Supervisor, source: &CompanionSnapshots) {
        let _turn = lock(&self.sync_turn);
        let (setting, wanted, ids): (HistoryWatch, Vec<(String, PathBuf)>, HashSet<String>) = {
            let config = crate::state::lock(&sup.config);
            let setting = config.history.watch;
            let ids = config.projects.iter().map(|p| p.id.clone()).collect();
            let wanted = if setting == HistoryWatch::Own {
                config
                    .projects
                    .iter()
                    .filter(|p| config.not_understood(p).is_none())
                    .map(|p| (p.id.clone(), p.root.clone()))
                    .collect()
            } else {
                Vec::new()
            };
            (setting, wanted, ids)
        };
        let (first, switched) = {
            let mut last = lock(&self.last_setting);
            let first = last.is_none();
            let switched = *last == Some(HistoryWatch::Server) && setting == HistoryWatch::Own;
            *last = Some(setting);
            (first, switched)
        };
        let before = lock(&self.known_ids).replace(ids);
        let wanted: Vec<(String, PathBuf)> = wanted
            .into_iter()
            .filter(|(_, root)| super::unwatchable(root).is_none())
            .collect();
        let now = sup.clock.now_ms();
        // Stopped outside the lock: a watcher's drop waits for its thread, whose callback takes no lock of this.
        let stopped: Vec<(String, Running)> = {
            let mut running = lock(&self.running);
            let gone: Vec<String> = running
                .iter()
                .filter(|(id, r)| !wanted.iter().any(|(w, root)| w == *id && *root == r.root))
                .map(|(id, _)| id.clone())
                .collect();
            gone.into_iter()
                .filter_map(|id| running.remove(&id).map(|r| (id, r)))
                .collect()
        };
        for (id, running) in stopped {
            drop(running);
            source.watching(&id, now);
            let _ = source.tree.save(&id, now);
            self.forget(&id);
            tracing::info!("{id}: the companion's own watching stopped");
        }
        let starting: Vec<(String, PathBuf)> = {
            let running = lock(&self.running);
            wanted
                .into_iter()
                .filter(|(id, _)| !running.contains_key(id))
                .collect()
        };
        for (id, root) in starting {
            let why = if switched {
                CheckWhy::Switched
            } else if first {
                CheckWhy::Start(sup.history_report.cause_at_start())
            } else if before.as_ref().is_some_and(|b| !b.contains(&id)) {
                CheckWhy::Start(GapCause::Readded)
            } else {
                // Its folder came back (or its watcher could start only now): the companion did not watch it
                // meanwhile, though it ran.
                CheckWhy::Start(GapCause::NotOpen)
            };
            self.start(sup, source, &id, root, why);
        }
    }

    /// Starts the project's watcher; notes when its own watching began (anew after the server's history), what its
    /// first check compares with, and queues that check (`why`).
    fn start(
        &self,
        sup: &Supervisor,
        source: &CompanionSnapshots,
        id: &str,
        root: PathBuf,
        why: CheckWhy,
    ) {
        let now = sup.clock.now_ms();
        let waits = self.waits.clone();
        let jobs = sup.history_jobs.clone();
        let clock: Arc<dyn Clock> = sup.clock.clone();
        let (cb_id, cb_root) = (id.to_owned(), root.clone());
        let watcher = match devtab_watch::Watcher::start(
            &root,
            &exclude::built_in(),
            Box::new(move |batch| waits.note(&jobs, clock.now_ms(), &cb_id, &cb_root, batch)),
        ) {
            Ok(watcher) => watcher,
            Err(e) => {
                tracing::warn!(
                    "{id}: the companion's own watching did not start: {}",
                    e.message()
                );
                return;
            }
        };
        if let Some(reason) = watcher.polling() {
            tracing::warn!("{id}: the companion's own watching polls: {reason}");
        }
        let _ = source.tree.set_watched(id, |w| {
            if why == CheckWhy::Switched || w.since_ms.is_none() {
                w.since_ms = Some(now);
            }
        });
        lock(&self.running).insert(id.to_owned(), Running { watcher, root });
        // What the first check of the folder compares with, taken before anything moves it.
        let facts = StartFacts {
            had_index: source
                .tree
                .with(id, |t, _| t.found() || !t.is_empty())
                .unwrap_or(false),
            seen_ms: source.known(id).seen_ms,
            used: false,
        };
        lock(&self.waits.projects)
            .entry(id.to_owned())
            .or_default()
            .start = Some(facts);
        let _ = sup.history_jobs.push(Job::Check(id.to_owned(), why));
        tracing::info!("{id}: the companion's own watching started");
    }

    /// Stops every watcher (the companion stops).
    pub fn stop_all(&self) {
        let all: Vec<Running> = lock(&self.running).drain().map(|(_, r)| r).collect();
        drop(all);
    }
}

/// What a job took of a project's waiting paths.
#[derive(Default)]
struct Taken {
    paths: Vec<(String, Waiting)>,
    rescan: bool,
    more: bool,
    group: Option<Group>,
}

/// What one turn did, given back to the project's state.
#[derive(Default)]
struct Turn {
    retry: Vec<(String, Waiting)>,
    pointed: Vec<String>,
    group: Option<Group>,
    counts: WatchCounts,
    added_bytes: u64,
    more: bool,
}

/// The labels and method of the points of one pass: the watching's, or a check's.
#[derive(Debug, Clone, Copy)]
pub struct Labels {
    pub changed: &'static str,
    pub deleted: &'static str,
    pub method: &'static str,
}

/// The watching's own.
pub const WATCH_LABELS: Labels = Labels {
    changed: CHANGED,
    deleted: DELETED,
    method: METHOD,
};

/// What a point keeps.
enum Kept {
    Bytes(Vec<u8>),
    Nothing,
    NoText(u64),
}

/// What the index gets once the point is written.
enum After {
    Put(String, Entry),
    Remove(String),
}

/// A point to record, with what the index gets then.
struct Planned {
    rel: String,
    label: &'static str,
    kept: Kept,
    after: After,
}

/// Whether the store has room for an automatic point with text: the floor of free space, and the budget less
/// [`AUTOMATIC_RESERVE_BYTES`].
pub fn automatic_room(sup: &Supervisor, at: &At) -> bool {
    check_room(&sup.snapshots, &sup.layout.root, &at.root, &sup.limits).is_ok()
        && sup
            .snapshots
            .used_bytes()
            .saturating_add(AUTOMATIC_RESERVE_BYTES)
            < sup.limits.snapshot_budget_bytes
}

/// One pass over paths of a project: each is looked at (filter, read, compare with the index) and its point planned,
/// recorded in parts with one write of the index each; the index follows what was recorded.
pub struct Pass<'a> {
    sup: &'a Supervisor,
    source: &'a CompanionSnapshots,
    at: &'a At,
    labels: Labels,
    /// Whether names on the project's volume are told apart by case.
    folds: bool,
    queue: VecDeque<String>,
    looked: HashSet<String>,
    planned: Vec<Planned>,
    planned_bytes: usize,
    /// Index changes that need no point (an unchanged file, a file left out).
    quiet: Vec<After>,
    /// The group's time, once begun or taken over.
    group: Option<Group>,
    /// The points of the pass are one group however many they are (a stream's open group).
    grouped: bool,
    regular: Vec<String>,
    other: Vec<String>,
    retry: Vec<String>,
    pointed: Vec<String>,
    counts: WatchCounts,
    added_bytes: u64,
    recorded: u64,
    /// Paths a write of the page touched while the pass looked: neither a point nor the index for them; they wait to
    /// be looked at again.
    again: Vec<String>,
    mark: PassMark<'a>,
}

impl<'a> Pass<'a> {
    /// A pass begins: a write of the page done from now on leaves what it touched to a later look.
    pub fn new(
        sup: &'a Supervisor,
        source: &'a CompanionSnapshots,
        at: &'a At,
        labels: Labels,
    ) -> Self {
        let waits = &*source.watch.waits;
        Self {
            again: Vec::new(),
            mark: PassMark {
                waits,
                since: waits.begin_pass(),
            },
            sup,
            source,
            at,
            labels,
            folds: crate::sys::case_sensitive(&at.root) == Some(false),
            queue: VecDeque::new(),
            looked: HashSet::new(),
            planned: Vec::new(),
            planned_bytes: 0,
            quiet: Vec::new(),
            group: None,
            grouped: false,
            regular: Vec::new(),
            other: Vec::new(),
            retry: Vec::new(),
            pointed: Vec::new(),
            counts: WatchCounts::default(),
            added_bytes: 0,
            recorded: 0,
        }
    }

    fn entry(&self, rel: &str) -> Option<Entry> {
        self.source
            .tree
            .with(&self.at.id, |t, _| t.get(rel).cloned())
            .ok()
            .flatten()
    }

    /// The paths of the index at `rel` and under it as a folder.
    fn indexed_at(&self, rel: &str) -> Vec<String> {
        self.source
            .tree
            .with(&self.at.id, |t, _| {
                t.get(rel)
                    .map(|_| rel.to_owned())
                    .into_iter()
                    .chain(t.under(rel).map(|(k, _)| k.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The paths of the index under `rel` as a folder.
    fn indexed_under(&self, rel: &str) -> Vec<String> {
        self.source
            .tree
            .with(&self.at.id, |t, _| {
                t.under(rel).map(|(k, _)| k.clone()).collect()
            })
            .unwrap_or_default()
    }

    /// Looks at each path, and at what they lead to (a folder's files), in order.
    pub fn run(&mut self, rels: impl IntoIterator<Item = String>) {
        self.queue.extend(rels);
        while let Some(rel) = self.queue.pop_front() {
            if self.sup.stopping.load(Ordering::SeqCst) {
                // Not looked at: the next start checks the folder.
                self.queue.clear();
                break;
            }
            if self.looked.insert(rel.clone()) {
                self.look_at(&rel);
            }
        }
    }

    /// Looks at one path as the watching does.
    fn look_at(&mut self, rel: &str) {
        // A path a rule leaves out is never opened; it leaves the index without a point (the file is not gone).
        if exclude::left_out(rel, &self.at.patterns, &self.at.secrets).is_some() {
            self.counts.left_out += 1;
            self.quiet.push(After::Remove(rel.to_owned()));
            return;
        }
        match read_for_copy(&self.at.root, rel, &self.sup.limits) {
            OnDisk::File { bytes, mtime_ms } => {
                let rel = self.disk_spelling(rel);
                self.gone_under(&rel);
                self.file(&rel, bytes, mtime_ms);
            }
            OnDisk::Left(_) => {
                let rel = self.disk_spelling(rel);
                self.gone_under(&rel);
                self.no_text(&rel);
            }
            OnDisk::Missing => self.missing(rel),
            OnDisk::Folder => {
                // A file the index knew here is gone; the folder's files are looked at as changed.
                if self.entry(rel).is_some() {
                    self.deleted(rel.to_owned());
                }
                let start = self.at.root.join(rel);
                let mut found = Vec::new();
                let _ = devtab_watch::scan_from(
                    &self.at.root,
                    &start,
                    &exclude::built_in(),
                    |path, _| {
                        if let Some(rel) = path.to_str().and_then(|s| {
                            crate::policy::paths::server_path_to_rel(&self.at.root, s)
                        }) {
                            found.push(rel);
                        }
                        ControlFlow::Continue(())
                    },
                );
                self.queue.extend(found);
            }
            OnDisk::Other => {
                if matches!(look(&self.at.root, rel), OnDisk::Left(_)) {
                    // A regular file that could not be opened now (no right to read it; held by another program):
                    // not gone.
                    self.retry.push(rel.to_owned());
                    return;
                }
                // A link, a special file, a path through a link: what was a file here is gone.
                self.other.push(rel.to_owned());
                for key in self.indexed_at(rel) {
                    self.deleted(key);
                }
            }
        }
    }

    /// The path as the disk spells it, on a volume that does not tell case apart: what the index knew in another
    /// spelling takes this one (a change of case alone is no change of content).
    fn disk_spelling(&self, rel: &str) -> String {
        if !self.folds {
            return rel.to_owned();
        }
        let disk = devtab_companion_api::platform::canonicalize(self.at.root.join(rel))
            .ok()
            .and_then(|p| {
                p.to_str()
                    .and_then(|s| crate::policy::paths::server_path_to_rel(&self.at.root, s))
            })
            .unwrap_or_else(|| rel.to_owned());
        let _ = self.source.tree.with(&self.at.id, |t, _| {
            if t.get(&disk).is_none()
                && let Some(old) = t.find_folded(&disk)
                && old != disk
            {
                t.rename(&old, &disk);
            }
        });
        disk
    }

    /// What the index knew under a path that is a file now (a folder replaced by a file) is gone.
    fn gone_under(&mut self, rel: &str) {
        for key in self.indexed_under(rel) {
            self.deleted(key);
        }
    }

    fn file(&mut self, rel: &str, bytes: Vec<u8>, mtime_ms: u64) {
        let sha = blob::sha256_hex(&bytes);
        let entry = Entry {
            size: bytes.len() as u64,
            mtime_ms,
            sha256: Some(sha.clone()),
        };
        self.regular.push(rel.to_owned());
        if self
            .entry(rel)
            .is_some_and(|e| e.sha256.as_deref() == Some(sha.as_str()))
        {
            self.counts.unchanged += 1;
            self.quiet.push(After::Put(rel.to_owned(), entry));
            return;
        }
        self.planned_bytes += bytes.len();
        self.planned.push(Planned {
            rel: rel.to_owned(),
            label: self.labels.changed,
            kept: Kept::Bytes(bytes),
            after: After::Put(rel.to_owned(), entry),
        });
        self.flush_if_full();
    }

    /// A regular file whose text is not kept (binary, above the limit): a point without text when its size or time
    /// changed, at most one every [`NO_TEXT_GAP_MS`].
    fn no_text(&mut self, rel: &str) {
        let Ok(meta) = std::fs::symlink_metadata(self.at.root.join(rel)) else {
            return;
        };
        let entry = Entry {
            size: meta.len(),
            mtime_ms: super::mtime_ms(&meta),
            sha256: None,
        };
        self.regular.push(rel.to_owned());
        let changed = self
            .entry(rel)
            .is_none_or(|e| e.size != entry.size || e.mtime_ms != entry.mtime_ms);
        if !changed {
            self.counts.unchanged += 1;
            return;
        }
        self.counts.no_text += 1;
        if self
            .watching()
            .no_text_due(&self.at.id, rel, self.sup.clock.now_ms())
        {
            self.planned.push(Planned {
                rel: rel.to_owned(),
                label: self.labels.changed,
                kept: Kept::NoText(entry.size),
                after: After::Put(rel.to_owned(), entry),
            });
            self.flush_if_full();
        } else {
            self.quiet.push(After::Put(rel.to_owned(), entry));
        }
    }

    fn missing(&mut self, rel: &str) {
        let known = self.indexed_at(rel);
        if !known.is_empty() {
            for key in known {
                self.deleted(key);
            }
            return;
        }
        if !self.folds {
            return;
        }
        // Gone in this spelling: the index may know it in another; there it is gone only if nothing is there either.
        let other = self
            .source
            .tree
            .with(&self.at.id, |t, _| t.find_folded(rel))
            .ok()
            .flatten();
        if let Some(other) = other
            && other != rel
            && look(&self.at.root, &other) == OnDisk::Missing
        {
            self.deleted(other);
        }
    }

    /// A path the index knew that the rules leave out now: it leaves the index without a point (it is not gone).
    pub fn forget(&mut self, rel: &str) {
        self.quiet.push(After::Remove(rel.to_owned()));
    }

    /// Notes a file the index does not know without a point (a first walk): its size and time, and its hash when its
    /// time is too close to now to tell a later change by them.
    pub fn remember(&mut self, rel: &str, size: u64, mtime_ms: u64, close: bool) {
        let mut entry = Entry {
            size,
            mtime_ms,
            sha256: None,
        };
        if close
            && exclude::left_out(rel, &self.at.patterns, &self.at.secrets).is_none()
            && let OnDisk::File { bytes, mtime_ms } =
                read_for_copy(&self.at.root, rel, &self.sup.limits)
        {
            entry = Entry {
                size: bytes.len() as u64,
                mtime_ms,
                sha256: Some(blob::sha256_hex(&bytes)),
            };
        }
        self.quiet.push(After::Put(rel.to_owned(), entry));
    }

    /// A "Deleted" of a path the index knew; the index forgets it once the point is written.
    pub fn deleted(&mut self, rel: String) {
        self.planned.push(Planned {
            rel: rel.clone(),
            label: self.labels.deleted,
            kept: Kept::Nothing,
            after: After::Remove(rel),
        });
        self.flush_if_full();
    }

    fn watching(&self) -> &Watching {
        &self.source.watch
    }

    fn flush_if_full(&mut self) {
        if self.planned.len() >= PART_POINTS || self.planned_bytes >= PART_BYTES {
            self.flush(false);
        }
    }

    /// Records the planned points with one write of the index; without room for their text, a point without text
    /// instead (at most one every [`NO_TEXT_GAP_MS`] per file) and the index does not get the hash.
    fn flush(&mut self, last: bool) {
        self.apply_quiet();
        if self.planned.is_empty() {
            return;
        }
        let now = self.sup.clock.now_ms();
        let (touched, mut planned): (Vec<Planned>, Vec<Planned>) =
            std::mem::take(&mut self.planned)
                .into_iter()
                .partition(|p| self.touched(&p.rel));
        self.again.extend(touched.into_iter().map(|p| p.rel));
        self.planned_bytes = 0;
        if planned.is_empty() {
            return;
        }
        if planned.iter().any(|p| matches!(p.kept, Kept::Bytes(_)))
            && !automatic_room(self.sup, self.at)
        {
            let mut kept = Vec::with_capacity(planned.len());
            for mut p in planned {
                if let Kept::Bytes(bytes) = &p.kept {
                    self.counts.no_room += 1;
                    if !self.watching().no_text_due(&self.at.id, &p.rel, now) {
                        continue;
                    }
                    p.kept = Kept::NoText(bytes.len() as u64);
                    if let After::Put(_, entry) = &mut p.after {
                        entry.sha256 = None;
                    }
                }
                kept.push(p);
            }
            planned = kept;
            if planned.is_empty() {
                return;
            }
        }
        let group = match self.group {
            Some(g) => Some(g),
            None if self.grouped || planned.len() >= 2 || !last => {
                let g = Group {
                    time_ms: self.sup.snapshots.begin_group(&self.at.id, now),
                    opened_ms: now,
                };
                self.group = Some(g);
                Some(g)
            }
            None => None,
        };
        let points: Vec<NewPoint<'_>> = planned
            .iter()
            .map(|p| NewPoint {
                path: &p.rel,
                label: p.label,
                method: self.labels.method,
                before: match &p.kept {
                    Kept::Bytes(b) => Before::Bytes(b),
                    Kept::Nothing => Before::Nothing,
                    Kept::NoText(size) => Before::NotKept { size: *size },
                },
                time_ms: group.map_or(now, |g| g.time_ms),
                group: group.map(|_| self.labels.changed),
            })
            .collect();
        let n = points.len() as u64;
        if self.sup.snapshots.record_many(&self.at.id, &points).is_ok() {
            drop(points);
            self.recorded += n;
            self.counts.kept += n;
            for p in planned {
                if let Kept::Bytes(b) = &p.kept {
                    self.added_bytes += b.len() as u64;
                    self.pointed.push(p.rel.clone());
                }
                self.apply(p.after);
            }
        } else {
            // Not written: the index keeps what it had, and the next check reads the files again.
            self.counts.failed += n;
            self.sup.history_report.failed(&self.at.id, now, n);
        }
    }

    fn apply_quiet(&mut self) {
        for after in std::mem::take(&mut self.quiet) {
            let rel = match &after {
                After::Put(rel, _) | After::Remove(rel) => rel,
            };
            if self.touched(rel) {
                self.again.push(rel.clone());
            } else {
                self.apply(after);
            }
        }
    }

    /// Whether a write of the page touches `rel` now or touched it since the pass began: what the pass saw of it may be
    /// older than what the write left in the index.
    fn touched(&self, rel: &str) -> bool {
        self.mark.waits.touched(&self.at.id, rel, self.mark.since)
    }

    fn apply(&self, after: After) {
        let _ = self.source.tree.with(&self.at.id, |t, _| match after {
            After::Put(rel, entry) => {
                t.put(&rel, entry);
            }
            After::Remove(rel) => {
                t.remove(&rel);
            }
        });
    }

    /// Records what is left, notes the files seen for S6 and logs the counts.
    pub fn finish(mut self) -> Done {
        self.flush(true);
        self.apply_quiet();
        if !self.again.is_empty() {
            let again = std::mem::take(&mut self.again);
            self.mark.waits.wait_again(&self.at.id, again);
        }
        let now = self.sup.clock.now_ms();
        if self.counts.no_room > 0 {
            self.sup
                .history_report
                .not_kept(&self.at.id, now, self.counts.no_room);
        }
        if !self.regular.is_empty() || !self.other.is_empty() {
            let _ = self.source.known.update(&self.at.id, |k| {
                for rel in &self.regular {
                    k.saw_regular(rel, now);
                }
                for rel in &self.other {
                    k.saw_other(rel);
                }
            });
        }
        let c = self.counts;
        if c.no_room > 0 || c.failed > 0 {
            tracing::warn!(
                "{} {}: {} kept, {} unchanged, {} left out, {} without text, {} no room, {} failed",
                self.labels.method,
                self.at.id,
                c.kept,
                c.unchanged,
                c.left_out,
                c.no_text,
                c.no_room,
                c.failed
            );
        } else if c.kept > 0 {
            tracing::info!(
                "{} {}: {} kept, {} unchanged, {} left out, {} without text",
                self.labels.method,
                self.at.id,
                c.kept,
                c.unchanged,
                c.left_out,
                c.no_text
            );
        }
        Done {
            counts: c,
            recorded: self.recorded,
            retry: self.retry,
            pointed: self.pointed,
            group: self.group,
            added_bytes: self.added_bytes,
        }
    }
}

/// What a pass did.
pub struct Done {
    pub counts: WatchCounts,
    /// Points recorded.
    pub recorded: u64,
    /// Regular files that could not be read now.
    pub retry: Vec<String>,
    /// Paths that got a point with text.
    pointed: Vec<String>,
    group: Option<Group>,
    added_bytes: u64,
}

/// One job of a project's watching: the paths due now become points, in parts; what cannot be read now waits again.
pub fn take(sup: &Supervisor, source: &CompanionSnapshots, project: &str) {
    let now = sup.clock.now_ms();
    let watching = &source.watch;
    let taken = watching.take_due(project, now);
    if crate::state::lock(&sup.config).history.watch != HistoryWatch::Own {
        return;
    }
    let Some(at) = At::of(sup, project) else {
        watching.forget(project);
        return;
    };
    if taken.rescan {
        // Events were lost, or too many paths waited: the whole folder against the index first.
        super::check::run(sup, source, &at, CheckWhy::Lost, None);
    }
    let mut waits: HashMap<String, Waiting> = taken.paths.iter().cloned().collect();
    let mut pass = Pass::new(sup, source, &at, WATCH_LABELS);
    pass.group = taken.group;
    pass.grouped = taken.group.is_some();
    pass.run(taken.paths.into_iter().map(|(rel, _)| rel));
    let done = pass.finish();
    let retry = done
        .retry
        .into_iter()
        .map(|rel| {
            let w = waits.remove(&rel).unwrap_or_default();
            (rel, w)
        })
        .collect();
    watching.after_turn(
        &sup.history_jobs,
        project,
        sup.clock.now_ms(),
        Turn {
            retry,
            pointed: done.pointed,
            group: done.group,
            counts: done.counts,
            added_bytes: done.added_bytes,
            more: taken.more,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: &str = "p_abcdefgh23";

    #[test]
    fn a_write_of_a_folder_covers_every_path_under_it() {
        assert!(covers("src", "src"));
        assert!(covers("src", "src/deep/a.txt"));
        assert!(!covers("src", "srcs/a.txt"));
        assert!(!covers("src/a.txt", "src"));
        let w = Watching::default();
        let guard = w.page_writes(P, "src");
        assert!(w.waits.writing(P, "src/deep/a.txt"));
        assert!(!w.waits.writing(P, "srcs/a.txt"));
        assert!(!w.waits.writing("p_k2m4n6p8q0", "src/a.txt"));
        drop(guard);
        assert!(!w.waits.writing(P, "src/a.txt"));
    }

    #[test]
    fn a_pass_leaves_what_a_write_done_meanwhile_touched_and_forgets_it_once_no_pass_runs() {
        let w = Watching::default();
        // Done while no pass ran: nothing to keep.
        drop(w.page_writes(P, "before.txt"));
        assert!(lock(&w.waits.writes).done.is_empty());
        let since = w.waits.begin_pass();
        assert!(!w.waits.touched(P, "before.txt", since));
        let guard = w.page_writes(P, "dir");
        assert!(w.waits.touched(P, "dir/a.txt", since));
        drop(guard);
        // Done since the pass began.
        assert!(w.waits.touched(P, "dir/a.txt", since));
        assert!(!w.waits.touched(P, "b.txt", since));
        // A pass that began after the write does not take it for its own.
        let later = w.waits.begin_pass();
        assert!(!w.waits.touched(P, "dir/a.txt", later));
        w.waits.end_pass(since);
        assert!(lock(&w.waits.writes).done.is_empty());
        w.waits.end_pass(later);
        assert!(lock(&w.waits.writes).passes.is_empty());
    }
}
