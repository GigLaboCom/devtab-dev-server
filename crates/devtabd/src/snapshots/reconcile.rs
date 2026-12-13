//! The reconciliation after a stop (§7.2 source 2): when the companion starts (also after its server failed), and when
//! a removed project is added again, nothing watched the project since the companion last did (`seenMs`). The files
//! changed in between — modified after that time and not what the companion holds already (by modification time,
//! then by the hash of the content) — get a copy "Changed while away"; files the companion knew that are gone get a
//! point "Deleted while away" (without content: their last content is in earlier points). The stretch becomes a gap
//! of the project's history, and the event `history.gap` tells the pages subscribed to the project.
//!
//! The files looked at: those the server's status names (changed tracked files, files neither tracked nor ignored)
//! and those the companion saw as regular files before. A file changed and committed while nothing watched is in
//! git, and its commit is in the feed.

use super::known::GapEntry;
use super::report::{GapCause, GapSeen};
use super::{
    At, CompanionSnapshots, Counts, OnDisk, copy, exclude, read_unless_left_out, status_paths,
};
use crate::state::Supervisor;
use devtab_companion_api::events::HistoryGap;
use std::collections::BTreeSet;

/// The label of a copy of a file changed while nothing watched.
pub const CHANGED: &str = "Changed while away";
/// The label of the point of a file gone while nothing watched.
pub const DELETED: &str = "Deleted while away";

/// Reconciles the project with what was on disk when the companion last watched it, at `seen_ms`; the gap is counted
/// in the history's report with `cause`.
pub fn run(
    sup: &Supervisor,
    source: &CompanionSnapshots,
    at: &At,
    seen_ms: u64,
    cause: GapCause,
) -> Option<GapEntry> {
    let now = sup.clock.now_ms();
    let known = source.known.get(&at.id).unwrap_or_default();
    let mut candidates: BTreeSet<String> = status_paths(sup, at)
        .into_iter()
        .map(|(rel, _)| rel)
        .collect();
    candidates.extend(known.regular.keys().cloned());
    let unchecked = candidates.len().saturating_sub(super::MAX_AUTOMATIC_FILES) as u64;
    let mut last = sup.snapshots.last_contents(&at.id);
    let mut counts = Counts::default();
    let mut regular = Vec::new();
    let mut other = Vec::new();
    let mut gone = Vec::new();
    let mut paths = 0u64;
    for rel in candidates.into_iter().take(super::MAX_AUTOMATIC_FILES) {
        // A path a rule leaves out is never opened.
        match read_unless_left_out(at, &rel, &sup.limits) {
            OnDisk::File { bytes, mtime_ms } => {
                if mtime_ms >= seen_ms {
                    let c = copy(sup, at, &rel, &bytes, CHANGED, "reconcile", &mut last);
                    if c == super::Copied::Kept {
                        paths += 1;
                    }
                    counts.add(c);
                }
                regular.push(rel);
            }
            OnDisk::Left(_) => regular.push(rel),
            OnDisk::Other => other.push(rel),
            OnDisk::Missing => {
                let known_file = known.regular.contains_key(&rel) && !known.gone.contains(&rel);
                if known_file && exclude::left_out(&rel, &at.patterns, &at.secrets).is_none() {
                    let recorded = sup.snapshots.record(
                        &at.id,
                        &rel,
                        DELETED,
                        "reconcile",
                        &super::store::Before::Nothing,
                        now,
                    );
                    if recorded.is_ok() {
                        last.insert(rel.clone(), None);
                        paths += 1;
                    }
                }
                if known_file {
                    gone.push(rel);
                }
            }
            OnDisk::Folder => {}
        }
    }
    let gap = GapEntry {
        from: seen_ms,
        to: now,
        paths,
        // A stretch nothing watched: no cause, as before.
        cause: None,
    };
    let _ = source.known.update(&at.id, |k| {
        for rel in &regular {
            k.saw_regular(rel, now);
        }
        for rel in &other {
            k.saw_other(rel);
        }
        for rel in &gone {
            k.gone.insert(rel.clone());
        }
        if gap.to > gap.from {
            k.add_gap(gap);
        }
        k.seen_ms = Some(now);
    });
    counts.log("reconcile", &at.id);
    if gap.to <= gap.from {
        return None;
    }
    sup.history_report
        .gap(&at.id, now, cause, seen(&gap, counts, unchecked));
    tracing::info!(
        "{}: {} file(s) changed or gone while the companion did not watch",
        at.id,
        gap.paths
    );
    if let Ok(data) = serde_json::to_value(HistoryGap {
        from: gap.from,
        to: gap.to,
        paths: gap.paths,
        cause: gap.cause,
    }) {
        sup.hub.publish(&at.id, "history.gap", data);
    }
    Some(gap)
}

/// The history report's view of a gap: its length, the points recorded, the changed files not kept, and the candidates
/// not looked at.
fn seen(gap: &GapEntry, counts: Counts, unchecked: u64) -> GapSeen {
    GapSeen {
        ms: gap.to - gap.from,
        paths: gap.paths,
        not_kept: counts.no_room + counts.failed,
        unchecked,
    }
}
