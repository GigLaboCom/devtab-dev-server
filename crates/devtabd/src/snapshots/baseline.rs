//! The baseline (§7.2 source 1): when a project is added, and when it is made writable, a copy of every file with
//! uncommitted changes — what git does not hold. The server's status names them (tracked files changed, files git
//! does not ignore and does not track); deleted files have nothing to copy. What is left out: `exclude.rs`.

use super::{At, CompanionSnapshots, Counts, OnDisk, copy, exclude, read_for_copy, status_paths};
use crate::state::Supervisor;

/// The label of a baseline copy taken when the project was added.
pub const ADDED: &str = "Uncommitted when added";
/// The label of a baseline copy taken when the project was made writable.
pub const MADE_WRITABLE: &str = "Uncommitted when made writable";

/// Copies the project's uncommitted files; the companion watches the project from now on.
pub fn run(sup: &Supervisor, source: &CompanionSnapshots, at: &At, label: &str) -> Counts {
    let now = sup.clock.now_ms();
    let mut last = sup.snapshots.last_contents(&at.id);
    let mut counts = Counts::default();
    let mut regular = Vec::new();
    let mut other = Vec::new();
    for (rel, deleted) in status_paths(sup, at) {
        if deleted {
            continue;
        }
        match read_for_copy(&at.root, &rel, &sup.limits) {
            OnDisk::File { bytes, .. } => {
                if exclude::left_out(&rel, &at.patterns, &at.secrets).is_none() {
                    counts.add(copy(sup, at, &rel, &bytes, label, "baseline", &mut last));
                }
                regular.push(rel);
            }
            OnDisk::Left(_) => regular.push(rel),
            OnDisk::Other => other.push(rel),
            OnDisk::Missing | OnDisk::Folder => {}
        }
    }
    let _ = source.known.update(&at.id, |k| {
        for rel in &regular {
            k.saw_regular(rel, now);
        }
        for rel in &other {
            k.saw_other(rel);
        }
        k.seen_ms = Some(now);
    });
    counts.log(sup, "baseline", &at.id);
    counts
}
