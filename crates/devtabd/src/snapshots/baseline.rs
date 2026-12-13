//! The baseline (§7.2 source 1): when a project is added, and when it is made writable, a copy of every file with
//! uncommitted changes — what git does not hold. The server's status names them (tracked files changed, files git
//! does not ignore and does not track); deleted files have nothing to copy. What is left out: `exclude.rs`. Every file
//! the status names is looked at, however many; the copies are kept in parts, each one write of the index.

use super::store::{Before, NewPoint};
use super::{At, CompanionSnapshots, Counts, OnDisk, blob, check_room, read_unless_left_out};
use crate::state::Supervisor;
use std::collections::HashMap;

/// The label of a baseline copy taken when the project was added.
pub const ADDED: &str = "Uncommitted when added";
/// The label of a baseline copy taken when the project was made writable.
pub const MADE_WRITABLE: &str = "Uncommitted when made writable";
/// Most copies kept with one write of the index.
pub const PART_FILES: usize = 200;
/// Most bytes of contents held for one write of the index.
pub const PART_BYTES: usize = 64 << 20;

/// Copies the project's uncommitted files; the companion watches the project from now on.
pub fn run(sup: &Supervisor, source: &CompanionSnapshots, at: &At, label: &str) -> Counts {
    let now = sup.clock.now_ms();
    let mut last = sup.snapshots.last_contents(&at.id);
    let mut counts = Counts::default();
    let mut regular = Vec::new();
    let mut other = Vec::new();
    let mut part: Vec<(String, Vec<u8>)> = Vec::new();
    let mut part_bytes = 0;
    for (rel, deleted) in super::status_paths_all(sup, at) {
        if deleted {
            continue;
        }
        // A path a rule leaves out is never opened.
        match read_unless_left_out(at, &rel, &sup.limits) {
            OnDisk::File { bytes, .. } => {
                let sha = blob::sha256_hex(&bytes);
                // The latest point of the path holds this content already.
                if last
                    .get(&rel)
                    .is_none_or(|l| l.as_deref() != Some(sha.as_str()))
                {
                    part_bytes += bytes.len();
                    part.push((rel.clone(), bytes));
                }
                regular.push(rel);
                if part.len() >= PART_FILES || part_bytes >= PART_BYTES {
                    keep(sup, at, label, &mut part, &mut last, &mut counts);
                    part_bytes = 0;
                }
            }
            OnDisk::Left(_) => regular.push(rel),
            OnDisk::Other => other.push(rel),
            OnDisk::Missing | OnDisk::Folder => {}
        }
    }
    keep(sup, at, label, &mut part, &mut last, &mut counts);
    let _ = source.known.update(&at.id, |k| {
        for rel in &regular {
            k.saw_regular(rel, now);
        }
        for rel in &other {
            k.saw_other(rel);
        }
        k.seen_ms = Some(now);
    });
    counts.log("baseline", &at.id);
    counts
}

/// Keeps one part of copies with one write of the index, unless there is no room for it; empties the part.
fn keep(
    sup: &Supervisor,
    at: &At,
    label: &str,
    part: &mut Vec<(String, Vec<u8>)>,
    last: &mut HashMap<String, Option<String>>,
    counts: &mut Counts,
) {
    if part.is_empty() {
        return;
    }
    let n = part.len() as u64;
    if check_room(&sup.snapshots, &sup.layout.root, &at.root, &sup.limits).is_err() {
        counts.no_room += n;
        part.clear();
        return;
    }
    let time_ms = sup.clock.now_ms();
    let points: Vec<NewPoint<'_>> = part
        .iter()
        .map(|(rel, bytes)| NewPoint {
            path: rel,
            label,
            method: "baseline",
            before: Before::Bytes(bytes),
            time_ms,
            group: None,
        })
        .collect();
    match sup.snapshots.record_many(&at.id, &points) {
        Ok(kept) => {
            for p in kept {
                last.insert(p.path, p.sha256);
            }
            counts.kept += n;
        }
        Err(_) => counts.failed += n,
    }
    part.clear();
}
