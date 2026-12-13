//! The companion's own history (§7.2–§7.4): copies of files that the server's history does not keep.
//!
//! The server keeps its local history only while a project is open, at most 500 paths of one batch of file events,
//! files of at most 2 MiB that are UTF-8 text, and not what a restore overwrites; for a CRLF, BOM or
//! `windows-1252` file it saves it keeps a normalised text, not the bytes. The supervisor fills those holes itself,
//! behind one seam, [`HistorySource`] (implemented by [`CompanionSnapshots`]):
//!
//! 1. **baseline** — when a project is added or made writable: the files with uncommitted changes
//!    (`baseline.rs`);
//! 2. **reconciliation after a stop** — when the companion starts (also after its server failed): the files changed
//!    while nothing watched, with a gap in the history (`history.gap`; `reconcile.rs`);
//! 3. **top-up** — a batch of file events of more than 400 paths, and files the server leaves out (above 2 MiB,
//!    not UTF-8): copies of what the server did not keep (`topup.rs`);
//! 4. **before every write from the page** (save, create, rename, delete, rollback, restore): the bytes that were
//!    there (`api/files_write.rs`, `api/history.rs`).
//!
//! What the automatic copies leave out is in `exclude.rs` (`.git`, ignored files, secrets, binary, above 5 MiB, the
//! person's patterns). Files are read without following a symlink (`O_NOFOLLOW` through the system boundary) and
//! only when the path, folder by folder, is the path itself inside the project; copies are 0600 in 0700 folders.
//! Budgets (§7.4, S16): a hard budget for the whole store and a floor of free space; either one refuses a write
//! from the page (`disk-low`) and skips an automatic copy, and never pushes older copies out. Retention
//! (`retention.rs`) keeps by default five working days and 512 MiB per project — `devtab history keep` changes both,
//! for every project and per project; copies taken before a write from the page live at least a day. A purge (`purge.rs`) removes a project's history — the server's and the companion's.
//! The marks of a project's history (`marks.rs`) live beside its points and go with the points of their day.
//! A rename or move the page made is a link from the old path to the new one (`renames.rs`): a file's history goes on
//! across it, and the link lives as long as the copy taken before the rename.
//! The history's report (`report.rs`) counts working sessions, the gaps by their cause, large batches and dropped
//! ones, so that how often the history had a hole is known from numbers (`devtab history report`).
//! What the companion last saw of each file of a project, and when its own watching of the project began and last
//! checked the whole folder, are kept beside the points (`tree.rs`: `tree.json`, `watch.json`).
//! With `[history] watch = "own"` the companion watches each added project itself (`watch.rs`): every change of a file
//! outside the page becomes a point, and the server's batches are not topped up; the whole folder is checked against
//! what the companion last saw (`check.rs`) when the watching starts, after events were lost, after a burst and every
//! hour. What the page itself writes is told to the watching by the place that wrote it (`wrote.rs`: a point "Saved",
//! the index), never guessed.
//!
//! The work after an opening and after a batch of events runs on one thread of its own (`worker.rs`), never on the
//! thread that reads the server.

pub mod baseline;
pub mod blob;
pub mod check;
pub mod exclude;
pub mod known;
pub mod marks;
pub mod purge;
pub mod reconcile;
pub mod renames;
pub mod report;
pub mod retention;
pub mod store;
pub mod topup;
pub mod tree;
pub mod watch;
pub mod worker;
pub mod wrote;

use crate::state::Supervisor;
use crate::sys::MetadataExt as _;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::limits::Limits;
use serde_json::json;
use std::collections::HashMap;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

/// Most files one reconciliation or batch of the top-up looks at (a baseline looks at every one).
pub const MAX_AUTOMATIC_FILES: usize = 5000;

/// Refuses a write when the volume of the state folder or of the project has less free space than the floor, or
/// when the store reached its budget.
pub fn check_room(
    store: &store::Store,
    state_dir: &Path,
    project_root: &Path,
    limits: &Limits,
) -> Result<(), ErrorBody> {
    let free = [state_dir, project_root]
        .iter()
        .filter_map(|p| crate::sys::free_bytes(p).ok())
        .min()
        .unwrap_or(0);
    let used = store.used_bytes();
    if free < limits.disk_floor_bytes || used >= limits.snapshot_budget_bytes {
        return Err(ErrorBody::new(
            ErrorCode::DiskLow,
            "there is not enough free disk space (or room for the companion's copies of files) to write safely",
        )
        .with_data(json!({
            "freeBytes": free,
            "floorBytes": limits.disk_floor_bytes,
            "usedBytes": used,
            "budgetBytes": limits.snapshot_budget_bytes,
        })));
    }
    Ok(())
}

/// Why a project was opened, as its history sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    /// The companion started: reconcile (a baseline when the companion has never watched the project).
    Start,
    /// A project refused before in this run (its settings layer, S8) opens now: as `Start`; the gap's cause in the
    /// history's report is that the project could not be opened, not how the last run ended.
    Retried,
    /// The project was added (again: reconcile, the stretch since it was removed is a gap).
    Added,
    /// The project was made writable: a baseline of its uncommitted files.
    MadeWritable,
    /// The daily reopening while the companion runs: nothing was missed.
    Reopened,
}

/// A batch of the server's file events: created and modified paths in the server's order (the order its history
/// takes them in), removed paths; absolute, as the server reports them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Batch {
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

/// Where the companion's own history points come from (§7.2). `CompanionSnapshots` is the store filled at the four
/// moments of the module's text; a watcher of the companion's own (as IDEs do) would be another implementation —
/// the feed, restore and cleanup do not change.
pub trait HistorySource: Send + Sync {
    /// A project was opened in the server; `seen_ms` is when the companion last watched it before.
    fn opened(&self, sup: &Supervisor, project: &str, why: Opened, seen_ms: Option<u64>);
    /// The server reported a batch of file events for a project.
    fn changed(&self, sup: &Supervisor, project: &str, batch: &Batch);
    /// The companion watches the project at `now_ms` (every minute, and when it stops watching).
    fn watching(&self, project: &str, now_ms: u64);
    /// The project's own points, oldest first.
    fn points(&self, sup: &Supervisor, project: &str) -> Vec<store::Point>;
    /// The bytes of an own point's content.
    fn content(&self, sup: &Supervisor, project: &str, sha: &str) -> io::Result<Vec<u8>>;
    /// What the companion itself knows about the project's files and the gaps in its history.
    fn known(&self, project: &str) -> known::Known;
    /// Applies retention to the project's own points with the values in effect for it.
    fn retain(&self, sup: &Supervisor, project: &str, keep: retention::Keep) -> store::Retained;
    /// Removes the project's own history.
    fn purge(&self, sup: &Supervisor, project: &str) -> io::Result<()>;
    /// The page renamed or moved `rename.from` to `rename.to` (`file.rename`, done): keep the link — which also says
    /// that the companion saw the old paths as regular files then (`rename.files` under a folder) — and note a folder's
    /// symlinks (`symlinks`, relative to the folder) as symlinks for S6.
    fn renamed(
        &self,
        sup: &Supervisor,
        project: &str,
        rename: &store::Rename,
        symlinks: &[String],
    ) -> io::Result<()>;
    /// The project's links, in the order they were kept.
    fn renames(&self, sup: &Supervisor, project: &str) -> Vec<store::Rename>;
    /// Writes what the companion last saw of each project's files where it changed, at `now_ms` (every minute, and
    /// when the companion stops).
    fn keep_index(&self, now_ms: u64);
    /// How the project's files are watched for its history now (`devtab history watch`): by the server's own history
    /// with `[history] watch = "server"`, otherwise by the companion's own watching, or not, and why.
    fn watch_state(
        &self,
        sup: &Supervisor,
        project: &str,
    ) -> devtab_companion_api::admin::ProjectWatching;
    /// The companion's own watcher of the project handed over a batch (or a test feeds one): its paths are noted and
    /// the project's token queued; nothing is read here.
    fn watched(&self, sup: &Supervisor, project: &str, batch: &devtab_watch::Batch);
    /// Works through what the project's own watching noted that is due now (a job of the history's thread).
    fn take_watched(&self, sup: &Supervisor, project: &str);
    /// Queues the work of the companion's own watching that is due now (the history's thread, about every second).
    fn watch_due(&self, sup: &Supervisor);
    /// Starts and stops the companion's own watchers to match `[history] watch` and the added projects.
    fn sync_watching(&self, sup: &Supervisor);
    /// The companion's own watching: its counts, its waiting paths, the paths the page is writing.
    fn watch(&self) -> &watch::Watching;
    /// Checks the project's whole folder against what the companion last saw of it (a job of the history's thread).
    fn check(&self, sup: &Supervisor, project: &str, why: check::CheckWhy);
    /// The page (or the companion for it) finished a write into the project: with the companion's own watching, a
    /// written file gets its point "Saved" and the index takes what the write left, so that the watching never records
    /// the write again. Called before the write's `Watching::page_writes` guard is dropped.
    fn wrote(&self, sup: &Supervisor, project: &str, what: wrote::Wrote<'_>);
    /// When the companion's own watching of the project began recording (`watch.json` `sinceMs`), while it is the one
    /// that records (`[history] watch = "own"`): the server's points from then on are not served, one writer per
    /// moment. `None` — the server's history records (or the project was never watched): all of its points are.
    fn own_since(&self, sup: &Supervisor, project: &str) -> Option<u64>;
}

/// Why the companion's own watching cannot watch a project's folder at `root`: it is not there (or no longer at this
/// canonical path), or it is on a network volume, which is neither watched nor polled; `None` when it can.
pub fn unwatchable(root: &Path) -> Option<devtab_companion_api::admin::NotWatchedReason> {
    use devtab_companion_api::admin::NotWatchedReason;
    let here = root.is_dir()
        && devtab_companion_api::platform::canonicalize(root)
            .ok()
            .as_deref()
            == Some(root);
    if !here {
        return Some(NotWatchedReason::FolderGone);
    }
    match crate::sys::is_local_volume(root) {
        Ok(false) => Some(NotWatchedReason::NetworkVolume),
        Ok(true) => None,
        Err(_) => Some(NotWatchedReason::FolderGone),
    }
}

/// The companion's snapshots: the store of `Supervisor::snapshots`, the known state of each project, and what the
/// companion last saw of each project's files with the state of its own watching (`tree`).
pub struct CompanionSnapshots {
    pub known: known::KnownStore,
    pub tree: tree::Trees,
    /// The companion's own watching of the projects (`[history] watch = "own"`).
    pub watch: watch::Watching,
}

impl CompanionSnapshots {
    pub fn new(root: PathBuf) -> Self {
        Self {
            known: known::KnownStore::new(root.clone()),
            tree: tree::Trees::new(root),
            watch: watch::Watching::default(),
        }
    }
}

/// Whether the companion watches the projects itself (`[history] watch = "own"`).
pub fn own_watching(sup: &Supervisor) -> bool {
    crate::state::lock(&sup.config).history.watch == devtab_companion_api::admin::HistoryWatch::Own
}

impl HistorySource for CompanionSnapshots {
    fn opened(&self, sup: &Supervisor, project: &str, why: Opened, seen: Option<u64>) {
        let Some(at) = At::of(sup, project) else {
            return;
        };
        match (why, seen) {
            (Opened::Reopened, _) => self.watching(project, sup.clock.now_ms()),
            (Opened::MadeWritable, _) => {
                baseline::run(sup, self, &at, baseline::MADE_WRITABLE);
            }
            // With its own watching, what the start of the project's watching found decides: an index — the check
            // by the index did it; none — the reconciliation after a stop, or a baseline of a project never watched.
            (Opened::Start | Opened::Retried | Opened::Added, _)
                if own_watching(sup) && self.watch.start_facts(project).is_some() =>
            {
                let Some(facts) = self.watch.take_start_facts(project) else {
                    return;
                };
                match (facts.had_index, facts.seen_ms) {
                    (true, _) => {}
                    (false, Some(seen)) => {
                        let cause = sup.history_report.cause(why);
                        reconcile::run(sup, self, &at, seen, cause);
                    }
                    (false, None) => {
                        baseline::run(sup, self, &at, baseline::ADDED);
                    }
                }
            }
            (Opened::Start | Opened::Retried | Opened::Added, None) => {
                baseline::run(sup, self, &at, baseline::ADDED);
            }
            (Opened::Start | Opened::Retried | Opened::Added, Some(seen)) => {
                let cause = sup.history_report.cause(why);
                reconcile::run(sup, self, &at, seen, cause);
            }
        }
    }

    fn changed(&self, sup: &Supervisor, project: &str, batch: &Batch) {
        // The companion's own watching records every change itself: nothing to top up.
        if own_watching(sup) {
            return;
        }
        if let Some(at) = At::of(sup, project) {
            topup::run(sup, self, &at, batch);
        }
    }

    fn watching(&self, project: &str, now_ms: u64) {
        let _ = self.known.update(project, |k| k.seen_ms = Some(now_ms));
    }

    fn points(&self, sup: &Supervisor, project: &str) -> Vec<store::Point> {
        sup.snapshots.points(project)
    }

    fn content(&self, sup: &Supervisor, project: &str, sha: &str) -> io::Result<Vec<u8>> {
        sup.snapshots.content(project, sha)
    }

    fn known(&self, project: &str) -> known::Known {
        self.known.get(project).unwrap_or_default()
    }

    fn retain(&self, sup: &Supervisor, project: &str, keep: retention::Keep) -> store::Retained {
        retention::run(sup, project, keep)
    }

    fn purge(&self, sup: &Supervisor, project: &str) -> io::Result<()> {
        let result = sup.snapshots.remove_project(project);
        self.known.forget(project);
        self.tree.forget(project);
        self.watch.forget(project);
        // Still watched: its own watching begins again now, with a first walk of the folder.
        if self.watch.running(project).is_some() {
            let now = sup.clock.now_ms();
            let _ = self.tree.set_watched(project, |w| w.since_ms = Some(now));
            self.watch.restart(project);
            let _ = sup.history_jobs.push(worker::Job::Check(
                project.to_owned(),
                check::CheckWhy::Start(report::GapCause::Readded),
            ));
        }
        result
    }

    fn keep_index(&self, now_ms: u64) {
        self.tree.save_all(now_ms);
    }

    fn watch_state(
        &self,
        sup: &Supervisor,
        project: &str,
    ) -> devtab_companion_api::admin::ProjectWatching {
        use devtab_companion_api::admin::{HistoryWatch, ProjectWatching};
        let (watch, root) = {
            let config = crate::state::lock(&sup.config);
            (
                config.history.watch,
                config.project(project).map(|p| p.root.clone()),
            )
        };
        if watch == HistoryWatch::Server {
            return ProjectWatching::Server;
        }
        match root.as_deref().map(unwatchable) {
            None => ProjectWatching::NotWatched {
                reason: devtab_companion_api::admin::NotWatchedReason::FolderGone,
            },
            Some(Some(reason)) => ProjectWatching::NotWatched { reason },
            Some(None) => {
                // Not started yet (the setting just changed, or the start failed and is tried again each minute).
                let Some(running) = self.watch.running(project) else {
                    return ProjectWatching::Starting;
                };
                let since_ms = self
                    .tree
                    .watched(project)
                    .ok()
                    .flatten()
                    .and_then(|w| w.since_ms)
                    .unwrap_or_else(|| sup.clock.now_ms());
                let (files, full) = self
                    .tree
                    .with(project, |t, _| (t.len() as u64, t.full()))
                    .unwrap_or_default();
                match running.polling {
                    Some(reason) => ProjectWatching::Polling {
                        since_ms,
                        files,
                        full,
                        reason,
                    },
                    None => ProjectWatching::Events {
                        since_ms,
                        files,
                        full,
                    },
                }
            }
        }
    }

    fn watched(&self, sup: &Supervisor, project: &str, batch: &devtab_watch::Batch) {
        let Some(root) = crate::state::lock(&sup.config)
            .project(project)
            .map(|p| p.root.clone())
        else {
            return;
        };
        if own_watching(sup) {
            self.watch.note(sup, project, &root, batch);
        }
    }

    fn take_watched(&self, sup: &Supervisor, project: &str) {
        watch::take(sup, self, project);
    }

    fn watch_due(&self, sup: &Supervisor) {
        if own_watching(sup) {
            self.watch.queue_due(&sup.history_jobs, sup.clock.now_ms());
        }
    }

    fn sync_watching(&self, sup: &Supervisor) {
        self.watch.sync(sup, self);
    }

    fn watch(&self) -> &watch::Watching {
        &self.watch
    }

    fn check(&self, sup: &Supervisor, project: &str, why: check::CheckWhy) {
        if !own_watching(sup) {
            return;
        }
        let Some(at) = At::of(sup, project) else {
            return;
        };
        // When the companion last watched it before its watching started (the stretch the first check closes).
        let seen = self
            .watch
            .start_facts(project)
            .map_or_else(|| self.known(project).seen_ms, |f| f.seen_ms);
        check::run(sup, self, &at, why, seen);
    }

    fn wrote(&self, sup: &Supervisor, project: &str, what: wrote::Wrote<'_>) {
        if !own_watching(sup) {
            return;
        }
        if let Some(at) = At::of(sup, project) {
            wrote::wrote(sup, self, &at, what);
        }
    }

    fn own_since(&self, sup: &Supervisor, project: &str) -> Option<u64> {
        if !own_watching(sup) {
            return None;
        }
        self.tree
            .watched(project)
            .ok()
            .flatten()
            .and_then(|w| w.since_ms)
    }

    fn renamed(
        &self,
        sup: &Supervisor,
        project: &str,
        rename: &store::Rename,
        symlinks: &[String],
    ) -> io::Result<()> {
        // The companion itself has just seen these paths as they were, without following a symlink. That the old
        // paths were regular files is the link's to say (S6 of the history across it): noted in the known state, it
        // would serve more of an old path in the answers that do not ask for the renames.
        if !symlinks.is_empty() {
            self.known.update(project, |k| {
                for l in symlinks {
                    k.saw_other(&format!("{}/{l}", rename.from));
                }
            })?;
        }
        sup.snapshots.record_rename(project, rename)
    }

    fn renames(&self, sup: &Supervisor, project: &str) -> Vec<store::Rename> {
        sup.snapshots.renames(project)
    }
}

/// Where a project is, for the work in the background (looked up without marking the project as used).
pub struct At {
    pub id: String,
    pub root: PathBuf,
    pub window: devtab_server_client::Window,
    /// The person's patterns of what automatic copies leave out.
    pub patterns: Vec<String>,
    /// The effective list of secret names, as `config.toml` holds it when the work starts.
    pub secrets: crate::policy::secrets::SecretNames,
}

impl At {
    pub fn of(sup: &Supervisor, project: &str) -> Option<Self> {
        let config = crate::state::lock(&sup.config);
        let entry = config.project(project)?;
        Some(Self {
            id: entry.id.clone(),
            root: entry.root.clone(),
            window: devtab_server_client::Window::for_project(&entry.id)?,
            patterns: config
                .history_exclude
                .get(&entry.id)
                .cloned()
                .unwrap_or_default(),
            secrets: config.secrets.effective(),
        })
    }
}

/// A file as an automatic copy sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnDisk {
    /// A regular file inside the project, read without following a symlink: its bytes and modification time.
    File { bytes: Vec<u8>, mtime_ms: u64 },
    /// A regular file whose content is not copied: `binary`, `too-large`, or [`LEFT_OUT`] (seen by [`look`]).
    Left(&'static str),
    /// Nothing at the path.
    Missing,
    /// A symlink, a special file, or a path whose folders do not lead to it inside the project.
    Other,
    /// A folder.
    Folder,
}

/// The regular file at `rel` and its `lstat`, or what else is there: every folder on the way must be the folder itself
/// (no symlink). Nothing is opened.
fn regular_file(root: &Path, rel: &str) -> Result<(PathBuf, std::fs::Metadata), OnDisk> {
    if rel.is_empty()
        || rel
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
    {
        return Err(OnDisk::Other);
    }
    let path = root.join(rel);
    if let Some(parent) = path.parent()
        && devtab_companion_api::platform::canonicalize(parent)
            .ok()
            .as_deref()
            != Some(parent)
    {
        return Err(if parent.exists() {
            OnDisk::Other
        } else {
            OnDisk::Missing
        });
    }
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(OnDisk::Missing),
        Err(_) => return Err(OnDisk::Other),
    };
    if meta.file_type().is_dir() {
        return Err(OnDisk::Folder);
    }
    if !meta.file_type().is_file() {
        return Err(OnDisk::Other);
    }
    Ok((path, meta))
}

/// What [`look`] calls a regular file whose path an automatic copy leaves out.
pub const LEFT_OUT: &str = "left-out";

/// What is at `rel` as [`read_for_copy`] sees it, without opening a file: for a path an automatic copy leaves out by
/// rule (`exclude::left_out`), whose content is never read. A regular file is `Left(LEFT_OUT)`.
pub fn look(root: &Path, rel: &str) -> OnDisk {
    match regular_file(root, rel) {
        Ok(_) => OnDisk::Left(LEFT_OUT),
        Err(other) => other,
    }
}

/// What an automatic copy of `rel` sees: [`look`] when a rule leaves the path out (`exclude::left_out`: the file is
/// not opened), [`read_for_copy`] otherwise.
pub fn read_unless_left_out(at: &At, rel: &str, limits: &Limits) -> OnDisk {
    if exclude::left_out(rel, &at.patterns, &at.secrets).is_some() {
        look(&at.root, rel)
    } else {
        read_for_copy(&at.root, rel, limits)
    }
}

/// Reads `rel` (canonical, relative to the canonical root) for a copy: every folder on the way must be the folder
/// itself (no symlink), the file is opened with `O_NOFOLLOW` and must be the one `lstat` saw.
pub fn read_for_copy(root: &Path, rel: &str, limits: &Limits) -> OnDisk {
    let (path, meta) = match regular_file(root, rel) {
        Ok(found) => found,
        Err(other) => return other,
    };
    if meta.len() > limits.max_text_bytes {
        return OnDisk::Left("too-large");
    }
    let Ok(file) = crate::sys::open_read_nofollow(&path) else {
        return OnDisk::Other;
    };
    let same = file.metadata().is_ok_and(|m| m.is_file())
        && crate::sys::file_id_of(&file).ok() == Some(crate::sys::file_id(&path, &meta));
    if !same {
        return OnDisk::Other;
    }
    let mut bytes = Vec::new();
    if file
        .take(limits.max_text_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .is_err()
    {
        return OnDisk::Other;
    }
    if bytes.len() as u64 > limits.max_text_bytes {
        return OnDisk::Left("too-large");
    }
    let sniffed = usize::try_from(limits.binary_sniff_bytes).unwrap_or(usize::MAX);
    if bytes.iter().take(sniffed).any(|&b| b == 0) {
        return OnDisk::Left("binary");
    }
    OnDisk::File {
        bytes,
        mtime_ms: mtime_ms(&meta),
    }
}

/// A file's modification time in ms (`lstat`).
pub fn mtime_ms(meta: &std::fs::Metadata) -> u64 {
    u64::try_from(meta.mtime())
        .unwrap_or(0)
        .saturating_mul(1000)
        .saturating_add(u64::try_from(meta.mtime_nsec() / 1_000_000).unwrap_or(0))
}

/// What one automatic copy did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copied {
    Kept,
    /// The latest point of the path holds the same content already.
    Same,
    /// Below the floor of free space or at the store's budget (with the companion's own watching, within the reserve
    /// below it): skipped.
    NoRoom,
    Failed,
}

/// Whether an automatic copy (the baseline, a reconciliation, a top-up) may be kept now: with the companion's own
/// watching, below the store's budget less the reserve kept for the page's writes, as the watching's own copies
/// (`watch::automatic_room`); with the server's history, below the budget, as before.
pub fn automatic_copy_room(sup: &Supervisor, at: &At) -> bool {
    if own_watching(sup) {
        watch::automatic_room(sup, at)
    } else {
        check_room(&sup.snapshots, &sup.layout.root, &at.root, &sup.limits).is_ok()
    }
}

/// Records one automatic copy, unless the latest own point of the path holds the same content; `last` is the latest
/// content of each path (`Store::last_contents`), kept up to date.
pub fn copy<S: std::hash::BuildHasher>(
    sup: &Supervisor,
    at: &At,
    rel: &str,
    bytes: &[u8],
    label: &str,
    method: &str,
    last: &mut HashMap<String, Option<String>, S>,
) -> Copied {
    let sha = blob::sha256_hex(bytes);
    if last
        .get(rel)
        .is_some_and(|l| l.as_deref() == Some(sha.as_str()))
    {
        return Copied::Same;
    }
    if !automatic_copy_room(sup, at) {
        return Copied::NoRoom;
    }
    match sup.snapshots.record(
        &at.id,
        rel,
        label,
        method,
        &store::Before::Bytes(bytes),
        sup.clock.now_ms(),
    ) {
        Ok(_) => {
            last.insert(rel.to_owned(), Some(sha));
            Copied::Kept
        }
        Err(_) => Copied::Failed,
    }
}

/// Counts of one run of automatic copies, for the debug log (never a path).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub kept: u64,
    pub no_room: u64,
    pub failed: u64,
}

impl Counts {
    pub fn add(&mut self, c: Copied) {
        match c {
            Copied::Kept => self.kept += 1,
            Copied::NoRoom => self.no_room += 1,
            Copied::Failed => self.failed += 1,
            Copied::Same => {}
        }
    }

    pub fn log(&self, what: &str, project: &str) {
        if self.no_room > 0 || self.failed > 0 {
            tracing::warn!(
                "{what} {project}: {} kept, {} skipped (no room), {} failed",
                self.kept,
                self.no_room,
                self.failed
            );
        } else if self.kept > 0 {
            tracing::info!("{what} {project}: {} kept", self.kept);
        }
    }
}

/// The project-relative paths the server's status names, with whether each is deleted: the first
/// [`MAX_AUTOMATIC_FILES`].
pub fn status_paths(sup: &Supervisor, at: &At) -> Vec<(String, bool)> {
    let mut paths = status_paths_all(sup, at);
    paths.truncate(MAX_AUTOMATIC_FILES);
    paths
}

/// Every project-relative path the server's status names, with whether each is deleted.
pub fn status_paths_all(sup: &Supervisor, at: &At) -> Vec<(String, bool)> {
    let Ok(value) = sup
        .server
        .invoke(&at.window, &devtab_server_client::Command::VcsStatus)
    else {
        return Vec::new();
    };
    let entries: Vec<devtab_server_client::types::StatusEntry> =
        serde_json::from_value(value).unwrap_or_default();
    entries
        .into_iter()
        .filter_map(|e| {
            let rel = crate::policy::paths::server_path_to_rel(&at.root, &e.path)?;
            let kind = e.unstaged.or(e.staged).unwrap_or_default();
            Some((rel, kind == "deleted"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_never_follows_a_symlink_on_the_way_or_at_the_end() {
        let dir = std::env::temp_dir().join(format!("devtabd-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("root");
        let outside = dir.join("outside");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let root = devtab_companion_api::platform::canonicalize(&root).unwrap();
        std::fs::write(outside.join("secret.txt"), "outside\n").unwrap();
        std::fs::write(root.join("src/a.txt"), "inside\n").unwrap();
        std::fs::write(root.join("bin.dat"), b"a\0b").unwrap();
        crate::sys::symlink_file(&outside.join("secret.txt"), &root.join("link.txt")).unwrap();
        crate::sys::symlink_dir(&outside, &root.join("out")).unwrap();
        let limits = Limits::default();
        assert!(matches!(
            read_for_copy(&root, "src/a.txt", &limits),
            OnDisk::File { ref bytes, .. } if bytes == b"inside\n"
        ));
        assert_eq!(read_for_copy(&root, "link.txt", &limits), OnDisk::Other);
        assert_eq!(
            read_for_copy(&root, "out/secret.txt", &limits),
            OnDisk::Other
        );
        assert_eq!(
            read_for_copy(&root, "bin.dat", &limits),
            OnDisk::Left("binary")
        );
        assert_eq!(read_for_copy(&root, "gone.txt", &limits), OnDisk::Missing);
        assert_eq!(read_for_copy(&root, "src", &limits), OnDisk::Folder);
        assert_eq!(read_for_copy(&root, "../x", &limits), OnDisk::Other);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
