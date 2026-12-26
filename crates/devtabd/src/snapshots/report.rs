//! The history's report (`history-report.json` in the state folder, `devtab history report`): how complete the local
//! history is, counted on this machine — how many working sessions had a hole, file events the system lost, changes
//! kept without their version. Nothing leaves the machine; the file holds project ids, days and numbers, never a path.
//!
//! A **working session** is a project's day (UTC) on which a batch of the server's file events named at least one of
//! its paths, or the companion recorded a point in its history (`Store::record_many`). A **hole** is a gap that found
//! changes (unless the project was added again), file events the system lost while the companion was running (a check
//! of the whole project with the cause `lost-events`: the system said so, or a check found changes no event reported),
//! or a change kept without its version for lack of room or because its point could not be written; each belongs to
//! the day it was noticed. A gap without changes and a project added again are counted, not holes. The batches of the
//! server's file events (above 400 and 500 paths, dropped by a full queue) are still counted: with `[history] watch =
//! "server"` they are printed, but they are holes no more — the companion's own watching records every path. This is
//! not the "working day" of retention (a day on which something was kept): one says how long to keep, the other
//! whether something could be lost, and neither changes the other.
//!
//! Counts are added in memory, on the thread where things happen, and written every minute (`maintain`), when the
//! companion starts, stops and when its server fails. Only the last 90 days (UTC) are kept, and the projects whose id
//! is no longer remembered go. A file that does not parse, or of a newer version, is put aside as `.bad`.

use crate::changes::ChangeError;
use crate::dirs::write_private;
use devtab_companion_api::admin::{
    HistoryGapCounts, HistoryReportBatches, HistoryReportChanges, HistoryReportGaps,
    HistoryReportProject, HistoryReportRule, HistoryReportShown,
};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The version of the file's format; a file of another one is put aside.
pub const VERSION: u32 = 1;
/// Days (UTC) kept, today included.
pub const WINDOW_DAYS: u64 = 90;
/// The server's history takes the first this many created and modified paths of a batch.
pub const SERVER_BATCH: usize = 500;
/// A batch above this many created and modified paths is topped up (`topup::AFTER_PATHS`).
pub const LARGE_BATCH: usize = super::topup::AFTER_PATHS;
const DAY_MS: u64 = 86_400_000;
/// A larger file is taken as broken.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// A file that cannot be written is said in the debug log at most this often.
const WARN_EVERY_MS: u64 = 3_600_000;

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's `skip_serializing_if` passes a reference
fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// `history-report.json`. Zeros and empty parts are not written; keys it does not know are kept as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportFile {
    pub version: u32,
    /// When counting began (ms since the epoch): the first start with a report, or the last reset.
    #[serde(default)]
    pub since_ms: u64,
    /// This run of the companion, or the last one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<Run>,
    /// Starts of the companion by day (`YYYY-MM-DD`, UTC).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub starts: BTreeMap<String, u32>,
    /// Project id → day → counts.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub projects: BTreeMap<String, BTreeMap<String, DayCounts>>,
    /// Keys of a later version, kept.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

/// A run of the companion: when it started and, once it ended through `devtab stop` or a failed server, how.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub started_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_ms: Option<u64>,
    /// `stop` or `server-failed` ([`RunEnd`]); absent while it runs, and after an end nothing recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
}

/// How a run ended, when it could say so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
    /// `devtab stop`, the menu bar's Quit (`lib::shutdown`).
    Stop,
    /// The server failed (`lib::fail`).
    ServerFailed,
}

impl RunEnd {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::ServerFailed => "server-failed",
        }
    }
}

/// The counts of one project on one day.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DayCounts {
    /// Batches of file events with at least one path.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub batches: u64,
    /// Points the companion recorded in the project's history.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub points: u64,
    /// Batches of more than 400 created and modified paths.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub over400: u64,
    /// Batches of more than 500 (a hole).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub over500: u64,
    /// Paths of those batches beyond the 500th: no point of the server.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub server_left_out: u64,
    /// Paths from the 501st on that have no point at all after the top-up.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub without_point: u64,
    /// Batches dropped because the history's queue was full (a hole), and their paths.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dropped: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dropped_paths: u64,
    /// Gaps by their cause ([`GapCause::key`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub gaps: BTreeMap<String, GapCounts>,
    /// Checks of the whole project while the companion's own watching ran: the system said it lost events, or a check
    /// found changes no event reported (gaps with the cause `lost-events`).
    #[serde(default, skip_serializing_if = "GapCounts::is_empty")]
    pub lost_events: GapCounts,
    /// Changes the companion's own watching or its checks kept without their version for lack of room.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub not_kept: u64,
    /// Points of the companion's own watching or its checks that could not be written.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub failed: u64,
    /// Keys of a later version, kept.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

impl DayCounts {
    fn add(&mut self, other: &Self) {
        self.batches += other.batches;
        self.points += other.points;
        self.over400 += other.over400;
        self.over500 += other.over500;
        self.server_left_out += other.server_left_out;
        self.without_point += other.without_point;
        self.dropped += other.dropped;
        self.dropped_paths += other.dropped_paths;
        for (cause, g) in &other.gaps {
            self.gaps.entry(cause.clone()).or_default().add(g);
        }
        self.lost_events.add(&other.lost_events);
        self.not_kept += other.not_kept;
        self.failed += other.failed;
    }

    /// A gap that found changes, of a cause that is a hole.
    fn gap_hole(&self) -> bool {
        self.gaps
            .iter()
            .any(|(cause, g)| cause != GapCause::Readded.key() && g.with_changes > 0)
    }

    /// Lost events, or changes kept without their version: holes while the companion was running.
    fn running_loss(&self) -> bool {
        self.lost_events.count > 0 || self.not_kept > 0 || self.failed > 0
    }

    /// Whether the day had a hole: a gap that found changes, lost events, a change kept without its version.
    pub fn hole(&self) -> bool {
        self.gap_hole() || self.running_loss()
    }

    /// Whether the day had a hole while the companion was running: lost events, a change kept without its version, a
    /// project opened late that found changes.
    pub fn running_hole(&self) -> bool {
        self.running_loss()
            || self
                .gaps
                .get(GapCause::NotOpen.key())
                .is_some_and(|g| g.with_changes > 0)
    }

    /// Whether the day is a working session.
    pub fn session(&self) -> bool {
        self.batches > 0 || self.points > 0 || self.hole()
    }
}

/// Why the companion did not watch a project for a while, as the reconciliation that closed the gap found it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GapCause {
    /// The last run ended with `devtab stop` or the menu bar's Quit.
    Stopped,
    /// The last run ended because its server failed.
    ServerFailed,
    /// The last run's end was not recorded: the system's shutdown or log out, a crash, a kill.
    NotStopped,
    /// No last run is known: the first start that counts, or the file was put aside.
    Unknown,
    /// The project opened later in this run, after it was refused (its settings layer, S8).
    NotOpen,
    /// The project was removed by the person and added again: not a hole.
    Readded,
}

impl GapCause {
    /// Every cause, in the order the report prints them.
    pub const ALL: [Self; 6] = [
        Self::Stopped,
        Self::NotStopped,
        Self::ServerFailed,
        Self::NotOpen,
        Self::Unknown,
        Self::Readded,
    ];

    /// The cause's key in the file and in the answers.
    pub fn key(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::ServerFailed => "serverFailed",
            Self::NotStopped => "notStopped",
            Self::Unknown => "unknown",
            Self::NotOpen => "notOpen",
            Self::Readded => "readded",
        }
    }
}

/// The gaps of one cause.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GapCounts {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub count: u64,
    /// Of them, those whose reconciliation recorded at least one point.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub with_changes: u64,
    /// Their length together, and the longest (`to − from`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ms: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub longest_ms: u64,
    /// Points the reconciliation recorded: copies "Changed while away" and points "Deleted while away".
    #[serde(default, skip_serializing_if = "is_zero")]
    pub paths: u64,
    /// Files changed meanwhile that could not be kept (no room, or the copy failed).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub not_kept: u64,
    /// Candidates beyond the 5000 a reconciliation looks at.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unchecked: u64,
}

impl GapCounts {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn add(&mut self, other: &Self) {
        self.count += other.count;
        self.with_changes += other.with_changes;
        self.ms += other.ms;
        self.longest_ms = self.longest_ms.max(other.longest_ms);
        self.paths += other.paths;
        self.not_kept += other.not_kept;
        self.unchecked += other.unchecked;
    }
}

/// One gap a reconciliation closed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GapSeen {
    /// `to − from`.
    pub ms: u64,
    pub paths: u64,
    pub not_kept: u64,
    pub unchecked: u64,
}

/// What became of a path of a batch from the 501st on, after the top-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathFate {
    /// It has a point: kept now, or the latest one holds the same content.
    Kept,
    /// Not kept: no room.
    NoRoom,
    /// Not kept: the copy failed.
    Failed,
    /// Nothing at the path any more.
    Missing,
    /// Left out on purpose (outside the root, a secret, `.git`, a pattern, binary, too large, a link, a folder).
    LeftOut,
}

/// Paths of a batch of `len` created and modified paths without any point after the top-up: every one past the
/// 5000 it looks at, and those from the 501st on it could not keep or found gone (`fates`, in order).
pub fn without_point(len: usize, fates: &[PathFate]) -> u64 {
    let not_looked = len.saturating_sub(super::MAX_AUTOMATIC_FILES) as u64;
    let lost = fates
        .iter()
        .filter(|f| matches!(f, PathFate::NoRoom | PathFate::Failed | PathFate::Missing))
        .count() as u64;
    not_looked + lost
}

/// The day (`YYYY-MM-DD`, UTC) of a time.
pub fn day_key(ms: u64) -> String {
    devtab_log::record::at_ms(ms, devtab_log::config::Time::Utc)
        .and_then(|t| t.get(..10).map(str::to_owned))
        .unwrap_or_else(|| "1970-01-01".to_owned())
}

/// The first day kept on `now_ms`'s day: today and the 89 before.
pub fn first_kept_day(now_ms: u64) -> String {
    day_key((now_ms / DAY_MS).saturating_sub(WINDOW_DAYS - 1) * DAY_MS)
}

/// The sums over some days.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tally {
    pub sessions: u64,
    pub hole_sessions: u64,
    pub running_hole_sessions: u64,
    pub counts: DayCounts,
}

impl Tally {
    fn add_days(&mut self, days: &BTreeMap<String, DayCounts>) {
        for d in days.values() {
            if d.session() {
                self.sessions += 1;
            }
            if d.hole() {
                self.hole_sessions += 1;
            }
            if d.running_hole() {
                self.running_hole_sessions += 1;
            }
            self.counts.add(d);
        }
    }
}

struct Inner {
    file: ReportFile,
    /// The run before this one, as the file had it when this one started (`None`: not known).
    last: Option<Run>,
    /// Changed since it was last written.
    dirty: bool,
    /// Projects not remembered are kept all the same: `config.toml` was not read, so what is remembered is not known.
    keep_all: bool,
    /// When a failed write was last said.
    warned_ms: Option<u64>,
    /// This process began a run ([`Report::start`]).
    started: bool,
}

/// The counts, in memory and in `history-report.json`.
pub struct Report {
    /// `None`: never written (a store built on its own, in tests).
    path: Option<PathBuf>,
    inner: Mutex<Inner>,
}

impl Report {
    /// A report that is never written.
    pub fn in_memory(now_ms: u64) -> Self {
        Self::with(None, fresh(now_ms))
    }

    /// Reads `path`. A missing file starts counting at `now_ms`; a broken one, or one of another version, is renamed
    /// to `<path>.bad` (an earlier one replaced) and counting starts again.
    pub fn load(path: PathBuf, now_ms: u64) -> Self {
        let file = match read(&path) {
            Ok(Some(file)) => file,
            Ok(None) => fresh(now_ms),
            Err(()) => {
                let mut bad = path.clone().into_os_string();
                bad.push(".bad");
                let _ = std::fs::rename(&path, PathBuf::from(bad));
                tracing::warn!(
                    "history-report.json did not parse; kept as history-report.json.bad, counting starts again"
                );
                fresh(now_ms)
            }
        };
        let report = Self::with(Some(path), file);
        report.lock().dirty = true;
        report
    }

    fn with(path: Option<PathBuf>, file: ReportFile) -> Self {
        Self {
            path,
            inner: Mutex::new(Inner {
                file,
                last: None,
                dirty: false,
                keep_all: false,
                warned_ms: None,
                started: false,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The counts as they are now (tests, the report).
    pub fn file(&self) -> ReportFile {
        self.lock().file.clone()
    }

    /// Projects not remembered stay in the file: `config.toml` was not used.
    pub fn keep_every_project(&self) {
        self.lock().keep_all = true;
    }

    fn day<'a>(inner: &'a mut Inner, project: &str, now_ms: u64) -> &'a mut DayCounts {
        inner.dirty = true;
        inner
            .file
            .projects
            .entry(project.to_owned())
            .or_default()
            .entry(day_key(now_ms))
            .or_default()
    }

    /// A batch of file events of `changed` created and modified paths and `removed` removed ones.
    pub fn batch(&self, project: &str, now_ms: u64, changed: usize, removed: usize) {
        if (changed == 0 && removed == 0) || !counted(project) {
            return;
        }
        let mut inner = self.lock();
        let d = Self::day(&mut inner, project, now_ms);
        d.batches += 1;
        if changed > LARGE_BATCH {
            d.over400 += 1;
        }
        if changed > SERVER_BATCH {
            d.over500 += 1;
            d.server_left_out += (changed - SERVER_BATCH) as u64;
        }
    }

    /// A point recorded in a project's history (an open file's are not counted).
    pub fn point(&self, project: &str, now_ms: u64) {
        if counted(project) {
            Self::day(&mut self.lock(), project, now_ms).points += 1;
        }
    }

    /// Paths of a batch left without any point after its top-up.
    pub fn without_point(&self, project: &str, now_ms: u64, paths: u64) {
        if paths > 0 && counted(project) {
            Self::day(&mut self.lock(), project, now_ms).without_point += paths;
        }
    }

    /// A batch of `paths` paths dropped: the history's queue was full.
    pub fn dropped(&self, project: &str, now_ms: u64, paths: u64) {
        if counted(project) {
            let mut inner = self.lock();
            let d = Self::day(&mut inner, project, now_ms);
            d.dropped += 1;
            d.dropped_paths += paths;
        }
    }

    /// A gap a reconciliation closed.
    pub fn gap(&self, project: &str, now_ms: u64, cause: GapCause, seen: GapSeen) {
        if !counted(project) {
            return;
        }
        let mut inner = self.lock();
        let g = Self::day(&mut inner, project, now_ms)
            .gaps
            .entry(cause.key().to_owned())
            .or_default();
        g.add(&GapCounts {
            count: 1,
            with_changes: u64::from(seen.paths > 0),
            ms: seen.ms,
            longest_ms: seen.ms,
            paths: seen.paths,
            not_kept: seen.not_kept,
            unchecked: seen.unchecked,
        });
    }

    /// A check of the whole project while the companion's own watching ran, with the cause `lost-events`.
    pub fn lost_events(&self, project: &str, now_ms: u64, seen: GapSeen) {
        if !counted(project) {
            return;
        }
        Self::day(&mut self.lock(), project, now_ms)
            .lost_events
            .add(&GapCounts {
                count: 1,
                with_changes: u64::from(seen.paths > 0),
                ms: seen.ms,
                longest_ms: seen.ms,
                paths: seen.paths,
                not_kept: seen.not_kept,
                unchecked: seen.unchecked,
            });
    }

    /// Changes the companion's own watching kept without their version for lack of room.
    pub fn not_kept(&self, project: &str, now_ms: u64, changes: u64) {
        if changes > 0 && counted(project) {
            Self::day(&mut self.lock(), project, now_ms).not_kept += changes;
        }
    }

    /// Points of the companion's own watching that could not be written.
    pub fn failed(&self, project: &str, now_ms: u64, points: u64) {
        if points > 0 && counted(project) {
            Self::day(&mut self.lock(), project, now_ms).failed += points;
        }
    }

    /// The cause of a gap closed when a project opened for `why`: added again, opened late in this run after a
    /// refusal, or at the start of this run — then how the last run ended ([`Self::cause_at_start`]).
    pub fn cause(&self, why: super::Opened) -> GapCause {
        match why {
            super::Opened::Added => GapCause::Readded,
            super::Opened::Retried => GapCause::NotOpen,
            _ => self.cause_at_start(),
        }
    }

    /// The cause of a gap closed when a project opened at the start of this run: how the last run ended.
    pub fn cause_at_start(&self) -> GapCause {
        match self.lock().last.as_ref() {
            None => GapCause::Unknown,
            Some(run) => match run.end.as_deref() {
                None => GapCause::NotStopped,
                Some("stop") => GapCause::Stopped,
                Some("server-failed") => GapCause::ServerFailed,
                Some(_) => GapCause::Unknown,
            },
        }
    }

    /// The companion starts at `now_ms`: the run in the file becomes the last one, a new run begins, the day's
    /// starts go up. Written by the caller ([`Self::write`]).
    pub fn start(&self, now_ms: u64) {
        let mut inner = self.lock();
        let last = inner.file.run.take();
        inner.last = last;
        inner.file.run = Some(Run {
            started_ms: now_ms,
            ended_ms: None,
            end: None,
        });
        *inner.file.starts.entry(day_key(now_ms)).or_default() += 1;
        inner.started = true;
        inner.dirty = true;
    }

    /// Whether this process began a run: a supervisor that leaves before (an update's version taken back, at its
    /// start) leaves the run in the file, the last one, as it was.
    pub fn started(&self) -> bool {
        self.lock().started
    }

    /// This run ends at `now_ms`, as `end` says. Written by the caller ([`Self::write`]).
    pub fn end(&self, end: RunEnd, now_ms: u64) {
        let mut inner = self.lock();
        let run = inner.file.run.get_or_insert_with(Run::default);
        run.ended_ms = Some(now_ms);
        run.end = Some(end.as_str().to_owned());
        inner.dirty = true;
    }

    /// Every count and start goes; counting begins again at `now_ms`; the run stays. The projects whose counts went.
    pub fn reset(&self, now_ms: u64) -> usize {
        let mut inner = self.lock();
        let projects = inner.file.projects.len();
        inner.file.projects.clear();
        inner.file.starts.clear();
        inner.file.since_ms = now_ms;
        inner.dirty = true;
        projects
    }

    /// Drops the days before the window (none when the clock is behind the newest day of the file) and the projects
    /// not in `remembered`.
    fn prune(inner: &mut Inner, now_ms: u64, remembered: &BTreeSet<String>) {
        let today = day_key(now_ms);
        let newest = inner
            .file
            .projects
            .values()
            .filter_map(|days| days.keys().next_back())
            .chain(inner.file.starts.keys().next_back())
            .max()
            .cloned();
        let size = |f: &ReportFile| {
            (
                f.starts.len(),
                f.projects.len(),
                f.projects.values().map(BTreeMap::len).sum::<usize>(),
            )
        };
        let before = size(&inner.file);
        if newest.is_none_or(|n| n <= today) {
            let first = first_kept_day(now_ms);
            inner.file.starts.retain(|day, _| *day >= first);
            for days in inner.file.projects.values_mut() {
                days.retain(|day, _| *day >= first);
            }
        }
        let keep_all = inner.keep_all;
        inner
            .file
            .projects
            .retain(|id, days| !days.is_empty() && (keep_all || remembered.contains(id)));
        if size(&inner.file) != before {
            inner.dirty = true;
        }
    }

    /// Prunes ([`Self::prune`]) and writes the file when something changed, or always with `now`. A file that cannot
    /// be written keeps the counts in memory (said in the debug log at most once an hour); the next write tries again.
    pub fn write(&self, now_ms: u64, remembered: &BTreeSet<String>, now: bool) {
        let mut inner = self.lock();
        Self::prune(&mut inner, now_ms, remembered);
        if !inner.dirty && !now {
            return;
        }
        let Some(path) = &self.path else {
            inner.dirty = false;
            return;
        };
        let written = serde_json::to_vec_pretty(&inner.file)
            .map_err(std::io::Error::other)
            .and_then(|bytes| write_private(path, &bytes));
        match written {
            Ok(()) => inner.dirty = false,
            Err(e) => {
                if inner
                    .warned_ms
                    .is_none_or(|w| now_ms.saturating_sub(w) >= WARN_EVERY_MS)
                {
                    inner.warned_ms = Some(now_ms);
                    tracing::warn!(
                        "history-report.json cannot be written ({}); counting goes on in memory",
                        e.kind()
                    );
                }
            }
        }
    }

    /// The sums of one project, or of all, over the days kept on `now_ms`'s day.
    pub fn tally(&self, project: Option<&str>, now_ms: u64) -> Tally {
        let inner = self.lock();
        let first = first_kept_day(now_ms);
        let mut tally = Tally::default();
        for (id, days) in &inner.file.projects {
            if project.is_some_and(|p| p != id) {
                continue;
            }
            let kept: BTreeMap<String, DayCounts> = days
                .iter()
                .filter(|(day, _)| **day >= first)
                .map(|(day, d)| (day.clone(), d.clone()))
                .collect();
            tally.add_days(&kept);
        }
        tally
    }
}

impl Report {
    /// When counting began, the first and the last day the counts cover on `now_ms`'s day — from the later of that
    /// beginning and the window's first day, to the later of today and the newest day counted (a clock set back) —
    /// and the starts in them.
    pub fn bounds(&self, now_ms: u64) -> (u64, String, String, u64) {
        let inner = self.lock();
        let first = first_kept_day(now_ms);
        let since = day_key(inner.file.since_ms).max(first.clone());
        let until = inner
            .file
            .projects
            .values()
            .filter_map(|days| days.keys().next_back())
            .chain(inner.file.starts.keys().next_back())
            .max()
            .cloned()
            .unwrap_or_default()
            .max(day_key(now_ms));
        let starts = inner
            .file
            .starts
            .iter()
            .filter(|(day, _)| **day >= first)
            .map(|(_, n)| u64::from(*n))
            .sum();
        (inner.file.since_ms, since, until, starts)
    }
}

/// Every cause's gaps, zeros too.
fn shown_gaps(d: &DayCounts) -> HistoryReportGaps {
    let of = |cause: GapCause| {
        let g = d.gaps.get(cause.key()).copied().unwrap_or_default();
        HistoryGapCounts {
            count: g.count,
            with_changes: g.with_changes,
            ms: g.ms,
            longest_ms: g.longest_ms,
            paths: g.paths,
            not_kept: g.not_kept,
            unchecked: g.unchecked,
        }
    };
    HistoryReportGaps {
        stopped: of(GapCause::Stopped),
        not_stopped: of(GapCause::NotStopped),
        server_failed: of(GapCause::ServerFailed),
        not_open: of(GapCause::NotOpen),
        unknown: of(GapCause::Unknown),
        readded: of(GapCause::Readded),
        lost_events: HistoryGapCounts {
            count: d.lost_events.count,
            with_changes: d.lost_events.with_changes,
            ms: d.lost_events.ms,
            longest_ms: d.lost_events.longest_ms,
            paths: d.lost_events.paths,
            not_kept: d.lost_events.not_kept,
            unchecked: d.lost_events.unchecked,
        },
    }
}

fn shown_changes(d: &DayCounts) -> HistoryReportChanges {
    HistoryReportChanges {
        recorded: d.points,
        no_room: d.not_kept,
        failed: d.failed,
    }
}

fn shown_batches(d: &DayCounts) -> HistoryReportBatches {
    HistoryReportBatches {
        count: d.batches,
        over400: d.over400,
        over500: d.over500,
        server_left_out: d.server_left_out,
        without_point: d.without_point,
        dropped: d.dropped,
        dropped_paths: d.dropped_paths,
    }
}

impl crate::state::Supervisor {
    /// `devtab history report`: the counts of one project (its root, absolute, or id; also a removed one) or of all,
    /// with each project (added, then removed ones still remembered). `reset` first starts counting again for every
    /// project (`project` must be `None`) and writes the file; with it, how many projects' counts went.
    pub fn history_report_shown(
        &self,
        key: Option<&str>,
        reset: bool,
    ) -> Result<(HistoryReportShown, usize), ChangeError> {
        if reset && key.is_some() {
            return Err(ChangeError::Api(ErrorBody::new(
                ErrorCode::InvalidParams,
                "--reset takes no --project or --json",
            )));
        }
        let one = key.map(|k| self.history_project(k)).transpose()?;
        let now = self.clock.now_ms();
        let cleared = if reset {
            let n = self.history_report.reset(now);
            self.write_history_report(true);
            n
        } else {
            0
        };
        let projects: Vec<(String, PathBuf, bool)> = if let Some((id, root, added)) = &one {
            vec![(id.clone(), root.clone(), !added)]
        } else {
            let config = crate::state::lock(&self.config);
            config
                .projects
                .iter()
                .map(|p| (p.id.clone(), p.root.clone(), false))
                .chain(
                    config
                        .removed
                        .iter()
                        .map(|r| (r.id.clone(), r.root.clone(), true)),
                )
                .collect()
        };
        let lines = projects
            .into_iter()
            .map(|(id, root, removed)| {
                let t = self.history_report.tally(Some(&id), now);
                HistoryReportProject {
                    display_path: Some(self.display(&root)),
                    id,
                    removed,
                    sessions: t.sessions,
                    hole_sessions: t.hole_sessions,
                    running_hole_sessions: t.running_hole_sessions,
                    gaps: shown_gaps(&t.counts),
                    changes: shown_changes(&t.counts),
                    batches: shown_batches(&t.counts),
                }
            })
            .collect();
        let total = self
            .history_report
            .tally(one.as_ref().map(|(id, _, _)| id.as_str()), now);
        let (began_ms, since, until, starts) = self.history_report.bounds(now);
        Ok((
            HistoryReportShown {
                version: VERSION,
                since,
                until,
                began_ms,
                rule: HistoryReportRule {
                    window_days: WINDOW_DAYS,
                },
                watch: crate::state::lock(&self.config).history.watch,
                sessions: total.sessions,
                hole_sessions: total.hole_sessions,
                running_hole_sessions: total.running_hole_sessions,
                starts,
                gaps: shown_gaps(&total.counts),
                changes: shown_changes(&total.counts),
                batches: shown_batches(&total.counts),
                projects: lines,
            },
            cleared,
        ))
    }
}

/// Only projects are counted, not open files.
fn counted(project: &str) -> bool {
    devtab_server_client::Window::for_project(project).is_some()
}

fn fresh(now_ms: u64) -> ReportFile {
    ReportFile {
        version: VERSION,
        since_ms: now_ms,
        ..ReportFile::default()
    }
}

/// The file, `None` when there is none; `Err` when it is broken, too large or of another version.
fn read(path: &std::path::Path) -> Result<Option<ReportFile>, ()> {
    let file = match crate::sys::open_read_nofollow(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(());
    }
    match serde_json::from_slice::<ReportFile>(&bytes) {
        Ok(file) if file.version == VERSION => Ok(Some(file)),
        _ => Err(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "p_abcdefgh23";
    const B: &str = "p_k2m4n6p7q2";
    /// A case of a test: what it is, what it does to a report on a day, what it should give.
    type Case = (&'static str, Box<dyn Fn(&Report, u64)>, bool);
    /// 2026-12-20 00:00:00 UTC.
    const DAY0: u64 = 1_797_724_800_000;

    fn remembered(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_run_is_started_only_by_start() {
        let r = Report::in_memory(DAY0);
        assert!(!r.started());
        r.start(DAY0 + 1000);
        assert!(r.started());
    }

    #[test]
    fn a_session_is_a_project_s_utc_day_with_a_batch_or_a_record() {
        let r = Report::in_memory(DAY0);
        // A batch at 23:59:59 and a point at 00:00:00 the next day: two sessions.
        r.batch(A, DAY0 + DAY_MS - 1000, 1, 0);
        r.point(A, DAY0 + DAY_MS);
        assert_eq!(r.tally(Some(A), DAY0 + DAY_MS).sessions, 2);
        assert_eq!(
            r.file().projects[A].keys().collect::<Vec<_>>(),
            ["2026-12-20", "2026-12-21"]
        );
        // Two projects on one day: two more.
        r.batch(B, DAY0 + DAY_MS + 5, 0, 1);
        assert_eq!(r.tally(None, DAY0 + DAY_MS).sessions, 3);
        // An empty batch and an open file's point count nothing.
        r.batch(A, DAY0 + 2 * DAY_MS, 0, 0);
        r.point("f_abcdefgh23", DAY0 + 2 * DAY_MS);
        assert_eq!(r.tally(None, DAY0 + 2 * DAY_MS).sessions, 3);
    }

    #[test]
    #[allow(clippy::too_many_lines)] // one table of cases
    fn a_hole_is_a_gap_with_changes_lost_events_or_a_change_kept_without_its_version() {
        let seen = |paths| GapSeen {
            ms: 1000,
            paths,
            ..GapSeen::default()
        };
        // Each day has a point or a batch: a session.
        let cases: [Case; 11] = [
            (
                "events lost, the check found changes",
                Box::new(move |r, t| {
                    r.point(A, t);
                    r.lost_events(A, t, seen(2));
                }),
                true,
            ),
            (
                "events lost, the check found nothing",
                Box::new(move |r, t| {
                    r.batch(A, t, 1, 0);
                    r.lost_events(A, t, seen(0));
                }),
                true,
            ),
            (
                "a change kept without its version for lack of room",
                Box::new(|r, t| {
                    r.point(A, t);
                    r.not_kept(A, t, 1);
                }),
                true,
            ),
            (
                "a point that could not be written",
                Box::new(|r, t| {
                    r.batch(A, t, 1, 0);
                    r.failed(A, t, 3);
                }),
                true,
            ),
            (
                "a gap with changes",
                Box::new(move |r, t| {
                    r.point(A, t);
                    r.gap(A, t, GapCause::NotStopped, seen(1));
                }),
                true,
            ),
            // The companion's own watching records every path: the server's batches are counted, not holes.
            (
                "a batch above 500",
                Box::new(|r, t| r.batch(A, t, 501, 0)),
                false,
            ),
            (
                "a dropped batch",
                Box::new(|r, t| {
                    r.batch(A, t, 3, 0);
                    r.dropped(A, t, 3);
                }),
                false,
            ),
            (
                "a gap without changes",
                Box::new(move |r, t| {
                    r.batch(A, t, 1, 0);
                    r.gap(A, t, GapCause::Stopped, seen(0));
                }),
                false,
            ),
            (
                "added again",
                Box::new(move |r, t| {
                    r.point(A, t);
                    r.gap(A, t, GapCause::Readded, seen(4));
                }),
                false,
            ),
            ("401 paths", Box::new(|r, t| r.batch(A, t, 401, 0)), false),
            ("500 paths", Box::new(|r, t| r.batch(A, t, 500, 0)), false),
        ];
        for (what, f, hole) in cases {
            let r = Report::in_memory(DAY0);
            f(&r, DAY0);
            let t = r.tally(None, DAY0);
            assert_eq!(t.sessions, 1, "{what}");
            assert_eq!(t.hole_sessions, u64::from(hole), "{what}");
        }
        // The batches' own counts.
        let r = Report::in_memory(DAY0);
        r.batch(A, DAY0, 401, 2);
        r.batch(A, DAY0, 620, 0);
        let d = &r.file().projects[A]["2026-12-20"];
        assert_eq!((d.batches, d.over400, d.over500), (2, 2, 1));
        assert_eq!(d.server_left_out, 120);
        // Lost events, a change without its version and a late opening are holes while the companion ran; a stop is
        // not.
        let r = Report::in_memory(DAY0);
        r.point(A, DAY0);
        r.gap(A, DAY0, GapCause::NotOpen, seen(2));
        r.point(A, DAY0 + DAY_MS);
        r.gap(A, DAY0 + DAY_MS, GapCause::NotStopped, seen(2));
        r.point(A, DAY0 + 2 * DAY_MS);
        r.lost_events(A, DAY0 + 2 * DAY_MS, seen(0));
        r.point(A, DAY0 + 3 * DAY_MS);
        r.not_kept(A, DAY0 + 3 * DAY_MS, 1);
        let t = r.tally(None, DAY0 + 3 * DAY_MS);
        assert_eq!((t.hole_sessions, t.running_hole_sessions), (4, 3));
    }

    #[test]
    fn the_cause_of_a_gap_follows_why_the_project_opened_and_how_the_last_run_ended() {
        use super::super::Opened;
        let dir = std::env::temp_dir().join(format!("devtabd-report-cause-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history-report.json");
        let ids = remembered(&[A]);
        // The first start that counts: no last run is known.
        let mut r = Report::load(path.clone(), DAY0);
        r.start(DAY0);
        assert_eq!(r.cause(Opened::Start), GapCause::Unknown);
        // Each way the last run ended, seen by the next start; then the same for a late opening and a project added
        // again, whatever the last run.
        for (i, end, want) in [
            (1, Some(RunEnd::Stop), GapCause::Stopped),
            (2, None, GapCause::NotStopped),
            (3, Some(RunEnd::ServerFailed), GapCause::ServerFailed),
        ] {
            if let Some(end) = end {
                r.end(end, DAY0 + i * 1000);
            }
            r.write(DAY0 + i * 1000, &ids, false);
            r = Report::load(path.clone(), DAY0 + i * 1000 + 500);
            r.start(DAY0 + i * 1000 + 500);
            assert_eq!(r.cause(Opened::Start), want, "{i}");
            assert_eq!(r.cause(Opened::Retried), GapCause::NotOpen, "{i}");
            assert_eq!(r.cause(Opened::Added), GapCause::Readded, "{i}");
            r.write(DAY0 + i * 1000 + 500, &ids, false);
        }
        let file = Report::load(path.clone(), DAY0).file();
        assert_eq!(file.starts["2026-12-20"], 4);
        assert_eq!(file.run.unwrap().started_ms, DAY0 + 3500);
        // An end this version does not know: not known.
        let mut newer = serde_json::to_value(Report::load(path.clone(), DAY0).file()).unwrap();
        newer["run"]["end"] = serde_json::json!("updated");
        std::fs::write(&path, newer.to_string()).unwrap();
        let r = Report::load(path.clone(), DAY0);
        r.start(DAY0 + 5000);
        assert_eq!(r.cause(Opened::Start), GapCause::Unknown);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sessions_with_a_hole_are_counted_whatever_their_share() {
        // Nothing is judged from the share any more (no condition, no verdict): 1 session of 1 with a hole, and 1 of
        // 100, are counted as they are, and the counts of each kind add up across the days.
        let r = Report::in_memory(DAY0);
        for day in 0..100 {
            r.point(A, DAY0 + day * DAY_MS);
        }
        r.not_kept(A, DAY0, 2);
        r.failed(A, DAY0 + DAY_MS, 1);
        r.lost_events(
            A,
            DAY0 + 2 * DAY_MS,
            GapSeen {
                ms: 500,
                paths: 3,
                ..GapSeen::default()
            },
        );
        let t = r.tally(Some(A), DAY0 + 99 * DAY_MS);
        assert_eq!((t.sessions, t.hole_sessions), (90, 0));
        let t = r.tally(Some(A), DAY0 + 89 * DAY_MS);
        // Days counted from the window's first day on (a clock set back keeps the later ones).
        assert_eq!(
            (t.sessions, t.hole_sessions, t.running_hole_sessions),
            (100, 3, 3)
        );
        assert_eq!(
            (
                t.counts.not_kept,
                t.counts.failed,
                t.counts.lost_events.paths
            ),
            (2, 1, 3)
        );
    }

    #[test]
    fn days_older_than_90_go_and_a_clock_set_back_removes_nothing() {
        let dir =
            std::env::temp_dir().join(format!("devtabd-report-window-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let r = Report::load(dir.join("history-report.json"), DAY0);
        r.start(DAY0);
        for day in 0..100 {
            r.point(A, DAY0 + day * DAY_MS);
        }
        // On day 99 the window starts on day 10.
        let now = DAY0 + 99 * DAY_MS;
        r.write(now, &remembered(&[A]), false);
        let days = r.file().projects[A].clone();
        assert_eq!(days.len(), 90);
        assert_eq!(days.keys().next().unwrap(), &day_key(DAY0 + 10 * DAY_MS));
        assert!(r.file().starts.is_empty());
        assert_eq!(r.tally(None, now).sessions, 90);
        // The clock set back by 200 days: nothing goes, the count goes into an earlier day.
        let back = DAY0 - 100 * DAY_MS;
        r.point(A, back);
        r.write(back, &remembered(&[A]), false);
        assert_eq!(r.file().projects[A].len(), 91);
        // Once it caught up, the window applies again.
        r.write(now, &remembered(&[A]), false);
        assert_eq!(r.file().projects[A].len(), 90);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_file_round_trips_leaves_zeros_out_and_a_broken_or_newer_one_is_put_aside() {
        let dir = std::env::temp_dir().join(format!("devtabd-report-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Private as the state folder is: on Windows a file has its folder's access, no mode of its own.
        crate::dirs::ensure_private_dir(&dir).unwrap();
        let path = dir.join("history-report.json");
        let r = Report::load(path.clone(), DAY0);
        r.start(DAY0 + 30_000);
        r.batch(A, DAY0 + 60_000, 2, 0);
        r.write(DAY0 + 60_000, &remembered(&[A]), false);
        let text = std::fs::read_to_string(&path).unwrap();
        let written: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            written,
            serde_json::json!({
                "version": 1,
                "sinceMs": DAY0,
                "run": {"startedMs": DAY0 + 30_000},
                "starts": {"2026-12-20": 1},
                "projects": {A: {"2026-12-20": {"batches": 1}}}
            })
        );
        assert_eq!(crate::dirs::mode(&path), Some(0o600));
        // Read again, with keys of a later version: the same counts, and the keys stay.
        let mut newer = written.clone();
        newer["projects"][A]["2026-12-20"]["later"] = serde_json::json!(7);
        newer["ofLater"] = serde_json::json!({"a": 1});
        std::fs::write(&path, newer.to_string()).unwrap();
        let again = Report::load(path.clone(), DAY0 + DAY_MS);
        assert_eq!(again.file().projects[A]["2026-12-20"].batches, 1);
        again.write(DAY0 + 61_000, &remembered(&[A]), true);
        let kept: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(kept["ofLater"], newer["ofLater"]);
        assert_eq!(kept["projects"][A]["2026-12-20"]["later"], 7);
        // Broken, and of version 2: put aside as .bad (the earlier one replaced), counting starts again now.
        let bad = dir.join("history-report.json.bad");
        for (contents, label) in [
            ("{not json".to_owned(), "broken"),
            (
                serde_json::json!({"version": 2, "sinceMs": 5}).to_string(),
                "newer",
            ),
        ] {
            std::fs::write(&path, &contents).unwrap();
            let later = DAY0 + 2 * DAY_MS;
            let r = Report::load(path.clone(), later);
            assert_eq!(std::fs::read_to_string(&bad).unwrap(), contents, "{label}");
            assert!(!path.exists(), "{label}");
            let file = r.file();
            assert_eq!(file.since_ms, later, "{label}");
            assert!(file.projects.is_empty() && file.run.is_none(), "{label}");
            assert_eq!(r.cause_at_start(), GapCause::Unknown, "{label}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn without_point_counts_from_the_501st_path_what_the_top_up_could_not_keep_and_all_past_5000() {
        let mut fates = vec![PathFate::Kept; 4500 - 7];
        fates.extend([
            PathFate::Missing,
            PathFate::Missing,
            PathFate::Missing,
            PathFate::NoRoom,
            PathFate::Failed,
            PathFate::LeftOut,
            PathFate::LeftOut,
        ]);
        assert_eq!(without_point(6200, &fates), 1200 + 5);
        assert_eq!(without_point(620, &[PathFate::Kept; 120]), 0);
    }

    #[test]
    fn ids_no_longer_remembered_leave_the_file_and_removed_ones_stay() {
        let r = Report::in_memory(DAY0);
        r.point(A, DAY0);
        r.point(B, DAY0);
        // B is removed and remembered; a third id is forgotten.
        r.point("p_zzzzzzzzzz", DAY0);
        r.write(DAY0, &remembered(&[A, B]), false);
        assert_eq!(
            r.file().projects.keys().collect::<Vec<_>>(),
            [A, B].iter().collect::<Vec<_>>()
        );
        // Without config.toml nothing is known to be forgotten: every project stays.
        r.keep_every_project();
        r.write(DAY0, &remembered(&[]), false);
        assert_eq!(r.file().projects.len(), 2);
    }
}
