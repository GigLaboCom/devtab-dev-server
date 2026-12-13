//! The check of a project's whole folder against what the companion last saw of it (the index, `tree.rs`), with the
//! companion's own watching (`[history] watch = "own"`): the folder is walked by the rules of the watching
//! (`devtab_watch::scan`, names and `lstat` only), and a file is read only when its size or modification time differs
//! from the index, when the index does not know it, or when its time is so close to the index's last write that the
//! two could not tell a change apart ([`RACY_MS`]); a file the index knew that is no longer there is gone. What was
//! read goes through the watching's own steps (`watch::Pass`): a changed file gets a point, an unchanged one only its
//! new size and time in the index.
//!
//! | When | Points | Gap |
//! |---|---|---|
//! | the watching starts (the companion started, the project was added again, its folder came back), with an index | "Changed while away", "Deleted while away", method `reconcile` | from when the companion last watched, as the reconciliation after a stop; no cause |
//! | the watching starts without an index | none: the walk fills the index (the reconciliation after a stop, `reconcile.rs`, looks at what changed) | — |
//! | the watching is turned on again (from the server's history) | "External change", "Deleted", method `check` | none: the server's history recorded the stretch |
//! | events were lost, or too many paths waited | the same | always, with the cause `lost-events` |
//! | a burst of more than [`BURST_PATHS`] paths ended and the project was quiet for two seconds; an hour without a check | the same | only when it found something, with the cause `lost-events` |
//!
//! The points of one check are one group when two or more. A file the index knew that the rules leave out now (a new
//! `.gitignore` line, a pattern) leaves the index without a point: it is not gone.

use super::known::GapEntry;
use super::report::{GapCause, GapSeen};
use super::watch::{Labels, Pass};
use super::{At, CompanionSnapshots, OnDisk, exclude, look, reconcile};
use crate::state::Supervisor;
use devtab_companion_api::events::HistoryGap;
use devtab_companion_api::methods::GapCause as ApiGapCause;
use std::collections::HashSet;
use std::ops::ControlFlow;
use std::path::Path;

/// A file whose modification time is this close to the index's last write (ms) is read again however it looks.
pub const RACY_MS: u64 = 2_000;
/// A stream of batches of more than this many paths is checked when it ended and the project was quiet.
pub const BURST_PATHS: usize = 500;
/// How long a project must be quiet after a burst before it is checked (ms).
pub const BURST_QUIET_MS: u64 = 2_000;
/// A project is checked when it was not for this long (ms, the supervisor's wall clock).
pub const CHECK_EVERY_MS: u64 = 3_600_000;
/// What a check of the companion's own watching records with.
pub const METHOD: &str = "check";

/// Why the whole project is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckWhy {
    /// The project's watching started: when the companion started, when the project was added (again) and when its
    /// folder came back; the gap's cause in the history's report.
    Start(GapCause),
    /// The companion's own watching was turned on again, after the server's history.
    Switched,
    /// The watcher said events were lost, or more paths waited than it keeps.
    Lost,
    /// A burst ended.
    Burst,
    /// An hour without a check.
    Hourly,
}

impl CheckWhy {
    fn labels(self) -> Labels {
        match self {
            Self::Start(_) => Labels {
                changed: reconcile::CHANGED,
                deleted: reconcile::DELETED,
                method: "reconcile",
            },
            _ => Labels {
                changed: super::watch::CHANGED,
                deleted: super::watch::DELETED,
                method: METHOD,
            },
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Start(_) => "start",
            Self::Switched => "switch",
            Self::Lost => "lost events",
            Self::Burst => "burst",
            Self::Hourly => "hourly",
        }
    }
}

/// What a walk saw: each entry, and the folders it could not read (relative to the root).
struct Walked {
    entries: Vec<(String, Seen)>,
    unread: Vec<String>,
}

/// What the walk found against the index: files to read, files new to an index that was not whole (noted without a
/// point: path, size, time), and paths of the index it did not see.
#[derive(Default)]
struct Compared {
    to_read: Vec<String>,
    remember: Vec<(String, u64, u64)>,
    gone: Vec<String>,
}

/// What the walk saw of an entry.
enum Seen {
    File { size: u64, mtime_ms: u64 },
    Other,
}

/// What a check did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Checked {
    /// The walk only filled the index (there was none): no points.
    pub first: bool,
    /// Points recorded.
    pub paths: u64,
    /// Files read because their size or time differed, or the index did not know them.
    pub read: u64,
}

/// Checks the project's whole folder against its index for `why`; `seen_ms` is when the companion last watched it
/// before (the start of a gap of [`CheckWhy::Start`]).
pub fn run(
    sup: &Supervisor,
    source: &CompanionSnapshots,
    at: &At,
    why: CheckWhy,
    seen_ms: Option<u64>,
) -> Checked {
    let now = sup.clock.now_ms();
    let watched = source
        .tree
        .watched(&at.id)
        .ok()
        .flatten()
        .unwrap_or_default();
    let Ok((had_index, saved_ms)) = source
        .tree
        .with(&at.id, |t, saved| (t.found() || !t.is_empty(), saved))
    else {
        return Checked::default();
    };
    // New files get points only when the index was whole: a first walk that did not end knew only some files.
    let first = !had_index;
    let points_for_new = had_index && watched.complete;
    // Begun before the walk: a write of the page done from now on leaves what it touched to a later look.
    let mut pass = Pass::new(sup, source, at, why.labels());
    let Some(walked) = walk(at) else {
        return Checked::default();
    };
    // The index's reference for a change too close to tell: when it was last written, else when the folder was last
    // checked.
    let reference = if saved_ms > 0 {
        saved_ms
    } else {
        watched.checked_ms.unwrap_or(0)
    };
    let Compared {
        to_read,
        remember,
        gone,
    } = compare(source, at, &walked, reference, points_for_new);
    let read = to_read.len() as u64;
    for (rel, size, mtime_ms) in remember {
        pass.remember(
            &rel,
            size,
            mtime_ms,
            mtime_ms.saturating_add(RACY_MS) >= now,
        );
    }
    pass.run(to_read);
    for rel in gone {
        // Not walked: gone, or left out by the rules now (then it leaves the index without a point, `Pass`).
        match look(&at.root, &rel) {
            OnDisk::Left(_) | OnDisk::Folder => pass.forget(&rel),
            OnDisk::Missing | OnDisk::Other => pass.deleted(rel),
            OnDisk::File { .. } => {}
        }
    }
    let done = pass.finish();
    let full = source.tree.with(&at.id, |t, _| t.full()).unwrap_or(false);
    let _ = source.tree.set_watched(&at.id, |w| {
        w.checked_ms = Some(now);
        w.complete = !full && !sup.stopping.load(std::sync::atomic::Ordering::SeqCst);
    });
    source.watch.checked(
        &at.id,
        super::watch::LastCheck {
            at_ms: now,
            found: (!first).then_some(done.recorded),
            at_start: matches!(why, CheckWhy::Start(_)),
        },
    );
    let checked = Checked {
        first,
        paths: done.recorded,
        read,
    };
    if !first {
        let lost_from = watched.checked_ms.or(watched.since_ms).unwrap_or(now);
        let not_kept = done.counts.no_room + done.counts.failed;
        close(
            sup,
            source,
            at,
            why,
            (seen_ms, lost_from),
            done.recorded,
            not_kept,
        );
    }
    tracing::info!(
        "check {} ({}): {} read, {} kept",
        at.id,
        why.as_str(),
        checked.read,
        checked.paths
    );
    checked
}

/// The walk against the index, in memory only: a file of another size or time, or one too close to the index's last
/// write (`reference`) to tell, is read; a new one is read when `points_for_new`, else noted without a point; a link or
/// a special file is looked at (a file the index knew there is gone); a path of the index the walk did not see, except
/// under a folder it could not read, is gone or left out now.
fn compare(
    source: &CompanionSnapshots,
    at: &At,
    walked: &Walked,
    reference: u64,
    points_for_new: bool,
) -> Compared {
    source
        .tree
        .with(&at.id, |t, _| {
            let mut out = Compared::default();
            let mut visited = HashSet::with_capacity(walked.entries.len());
            for (rel, seen) in &walked.entries {
                visited.insert(rel.as_str());
                match (seen, t.get(rel)) {
                    (Seen::File { size, mtime_ms }, Some(e)) => {
                        let same = e.size == *size && e.mtime_ms == *mtime_ms;
                        let racy = mtime_ms.saturating_add(RACY_MS) >= reference;
                        if !same || racy {
                            out.to_read.push(rel.clone());
                        }
                    }
                    (Seen::File { size, mtime_ms }, None) if !points_for_new => {
                        out.remember.push((rel.clone(), *size, *mtime_ms));
                    }
                    _ => out.to_read.push(rel.clone()),
                }
            }
            out.gone = t
                .iter()
                .map(|(k, _)| k.as_str())
                .filter(|k| !visited.contains(k))
                .filter(|k| !walked.unread.iter().any(|u| Path::new(k).starts_with(u)))
                .map(str::to_owned)
                .collect();
            out
        })
        .unwrap_or_default()
}

/// The walk of the project's folder by the rules of the watching: each entry it would report (a file with its size and
/// time), and the folders it could not read; `None` when the root cannot be resolved.
fn walk(at: &At) -> Option<Walked> {
    let mut walked: Vec<(String, Seen)> = Vec::new();
    let scanned = devtab_watch::scan(&at.root, &exclude::built_in(), |path, meta| {
        if let Some(rel) = path
            .to_str()
            .and_then(|s| crate::policy::paths::server_path_to_rel(&at.root, s))
        {
            let seen = if meta.file_type().is_file() {
                Seen::File {
                    size: meta.len(),
                    mtime_ms: super::mtime_ms(meta),
                }
            } else {
                Seen::Other
            };
            walked.push((rel, seen));
        }
        ControlFlow::Continue(())
    });
    let scanned = scanned.ok()?;
    let unread: Vec<String> = scanned
        .unread
        .iter()
        .filter_map(|p| {
            p.to_str()
                .and_then(|s| crate::policy::paths::server_path_to_rel(&at.root, s))
        })
        .collect();
    Some(Walked {
        entries: walked,
        unread,
    })
}

/// The gap a check closes, if any (the table of the module's text): from when the companion last watched (a start), or
/// from the last check (lost events); the stretch's points; the changes not kept.
fn close(
    sup: &Supervisor,
    source: &CompanionSnapshots,
    at: &At,
    why: CheckWhy,
    (seen_ms, lost_from): (Option<u64>, u64),
    recorded: u64,
    not_kept: u64,
) {
    let now = sup.clock.now_ms();
    match why {
        CheckWhy::Start(cause) => {
            if let Some(from) = seen_ms.filter(|from| now > *from) {
                let gap = GapEntry {
                    from,
                    to: now,
                    paths: recorded,
                    cause: None,
                };
                record_gap(sup, source, at, gap);
                sup.history_report.gap(
                    &at.id,
                    now,
                    cause,
                    GapSeen {
                        ms: now - from,
                        paths: recorded,
                        not_kept,
                        unchecked: 0,
                    },
                );
            }
            let _ = source.known.update(&at.id, |k| k.seen_ms = Some(now));
        }
        CheckWhy::Lost | CheckWhy::Burst | CheckWhy::Hourly
            if why == CheckWhy::Lost || recorded > 0 =>
        {
            let from = lost_from;
            let gap = GapEntry {
                from,
                to: now,
                paths: recorded,
                cause: Some(ApiGapCause::LostEvents),
            };
            record_gap(sup, source, at, gap);
            sup.history_report.lost_events(
                &at.id,
                now,
                GapSeen {
                    ms: now.saturating_sub(from),
                    paths: recorded,
                    not_kept,
                    unchecked: 0,
                },
            );
        }
        _ => {}
    }
}

/// Notes the gap in the project's known state and tells the pages subscribed to it (`history.gap`).
fn record_gap(sup: &Supervisor, source: &CompanionSnapshots, at: &At, gap: GapEntry) {
    let _ = source.known.update(&at.id, |k| k.add_gap(gap));
    if let Ok(data) = serde_json::to_value(HistoryGap {
        from: gap.from,
        to: gap.to,
        paths: gap.paths,
        cause: gap.cause,
    }) {
        sup.hub.publish(&at.id, "history.gap", data);
    }
}
