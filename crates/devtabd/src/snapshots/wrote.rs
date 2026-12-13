//! What the page (or the companion itself, for the page) wrote into a project, told to the companion's own watching by
//! the place that wrote it (`[history] watch = "own"`), never guessed by time: once the write is done, a written file
//! gets a point "Saved" with the bytes now on disk and the index takes them; a rename moves what the index knew, a
//! delete forgets it. When the watcher's event comes, the file is what the index says — the pipeline records nothing,
//! and a rename or delete from the page is never a "Deleted" or an "External change". The place that writes holds
//! `Watching::page_writes` for the whole write, so the pipeline does not look in between.
//!
//! With `[history] watch = "server"` nothing is done here: the server's history keeps its own "Saved".

use super::store::Before;
use super::tree::Entry;
use super::{At, CompanionSnapshots, OnDisk, blob, check_room, exclude, read_for_copy};
use crate::state::Supervisor;

/// The label of the point of a file after a write from the page.
pub const SAVED: &str = "Saved";

/// A write done in a project, as the history is told of it (paths canonical, relative to the root).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrote<'a> {
    /// A file was written (saved, created, restored, rolled back through the server's documents) by the API method
    /// `method`.
    File { rel: &'a str, method: &'a str },
    /// A file or folder was renamed or moved.
    Renamed { from: &'a str, to: &'a str },
    /// A file or folder was deleted.
    Deleted { rel: &'a str },
}

/// Tells the index (and the history, for a written file) what the write left.
pub fn wrote(sup: &Supervisor, source: &CompanionSnapshots, at: &At, what: Wrote<'_>) {
    match what {
        Wrote::File { rel, method } => saved(sup, source, at, rel, method),
        Wrote::Renamed { from, to } => moved(sup, source, at, from, to),
        Wrote::Deleted { rel } => {
            let _ = source.tree.with(&at.id, |t, _| {
                t.remove(rel);
            });
        }
    }
}

/// A point "Saved" with the bytes on disk, unless the index already holds them, and the index takes them. A path the
/// automatic copies leave out gets neither (it is not in the index). Without room, or when the point cannot be
/// written, the index keeps what it had: the watching records the file itself then.
fn saved(sup: &Supervisor, source: &CompanionSnapshots, at: &At, rel: &str, method: &str) {
    if exclude::left_out(rel, &at.patterns, &at.secrets).is_some() {
        let _ = source.tree.with(&at.id, |t, _| {
            t.remove(rel);
        });
        return;
    }
    // Not a text file within the limit (or gone again): the watching looks at what is there.
    let OnDisk::File { bytes, mtime_ms } = read_for_copy(&at.root, rel, &sup.limits) else {
        return;
    };
    let sha = blob::sha256_hex(&bytes);
    let known = source
        .tree
        .with(&at.id, |t, _| t.get(rel).and_then(|e| e.sha256.clone()))
        .ok()
        .flatten();
    if known.as_deref() != Some(sha.as_str()) {
        if check_room(&sup.snapshots, &sup.layout.root, &at.root, &sup.limits).is_err() {
            tracing::warn!(
                "{method}: no room for the point after the write; the watching records the file"
            );
            return;
        }
        if sup
            .snapshots
            .record(
                &at.id,
                rel,
                SAVED,
                method,
                &Before::Bytes(&bytes),
                sup.clock.now_ms(),
            )
            .is_err()
        {
            tracing::warn!(
                "{method}: the point after the write failed; the watching records the file"
            );
            return;
        }
    }
    let entry = Entry {
        size: bytes.len() as u64,
        mtime_ms,
        sha256: Some(sha),
    };
    let _ = source.tree.with(&at.id, |t, _| {
        t.put(rel, entry);
    });
}

/// What the index knew at `from` (and under it as a folder) moves to `to`. A file the companion never read (no hash)
/// that is as the index saw it (size and time) is read once at its new path, so that the watching finds it unchanged
/// there; one that changed since is left to the watching, which records the change. A file the index did not know at
/// all, renamed alone, is taken as it is (its bytes are in the copy "Before rename"). A path the automatic copies leave
/// out at its new name leaves the index.
fn moved(sup: &Supervisor, source: &CompanionSnapshots, at: &At, from: &str, to: &str) {
    let Ok(moved) = source.tree.with(&at.id, |t, _| {
        t.rename(from, to);
        t.get(to)
            .map(|e| (to.to_owned(), e.clone()))
            .into_iter()
            .chain(t.under(to).map(|(k, e)| (k.clone(), e.clone())))
            .collect::<Vec<(String, Entry)>>()
    }) else {
        return;
    };
    let mut put: Vec<(String, Entry)> = Vec::new();
    let mut gone: Vec<String> = Vec::new();
    let read = |rel: &str| match read_for_copy(&at.root, rel, &sup.limits) {
        OnDisk::File { bytes, mtime_ms } => Some(Entry {
            size: bytes.len() as u64,
            mtime_ms,
            sha256: Some(blob::sha256_hex(&bytes)),
        }),
        _ => None,
    };
    if moved.is_empty()
        && exclude::left_out(to, &at.patterns, &at.secrets).is_none()
        && let Some(entry) = read(to)
    {
        put.push((to.to_owned(), entry));
    }
    for (rel, entry) in moved {
        if exclude::left_out(&rel, &at.patterns, &at.secrets).is_some() {
            gone.push(rel);
        } else if entry.sha256.is_none()
            && let Some(seen) = read(&rel)
            && seen.size == entry.size
            && seen.mtime_ms == entry.mtime_ms
        {
            put.push((rel, seen));
        }
    }
    if put.is_empty() && gone.is_empty() {
        return;
    }
    let _ = source.tree.with(&at.id, |t, _| {
        for rel in &gone {
            t.remove(rel);
        }
        for (rel, entry) in put {
            t.put(&rel, entry);
        }
    });
}
