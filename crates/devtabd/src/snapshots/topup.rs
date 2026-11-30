//! The top-up (§7.2 source 3): the server's history takes the first 500 created and modified paths of a batch of
//! file events, and of those only files of at most 2 MiB that are UTF-8 text. For each batch the companion copies
//! what the server leaves out: every path from the 401st on when a batch has more than 400 (a margin below the
//! server's 500), and any file above 2 MiB (up to the 5 MiB text limit) or not UTF-8. It also notes each path it saw
//! as a regular file or as something else — what serves the history of deleted files (S6).

use super::{At, Batch, CompanionSnapshots, Counts, OnDisk, copy, exclude, read_for_copy};
use crate::policy::paths::server_path_to_rel;
use crate::state::Supervisor;

/// A batch above this many created and modified paths is topped up from this index on.
pub const AFTER_PATHS: usize = 400;
/// The server leaves out files larger than this (bytes).
pub const SERVER_FILE_LIMIT: u64 = 2 * 1024 * 1024;
/// The label of a top-up copy: the change the server did not keep.
pub const LABEL: &str = "External change";

/// Whether the server's history leaves out the file at `index` of a batch of `len` paths, with these bytes.
pub fn server_leaves_out(index: usize, len: usize, bytes: &[u8]) -> bool {
    (len > AFTER_PATHS && index >= AFTER_PATHS)
        || bytes.len() as u64 > SERVER_FILE_LIMIT
        || std::str::from_utf8(bytes).is_err()
}

/// Copies what the server's history left out of one batch.
pub fn run(sup: &Supervisor, source: &CompanionSnapshots, at: &At, batch: &Batch) -> Counts {
    let now = sup.clock.now_ms();
    let len = batch.changed.len();
    let mut last = None;
    let mut counts = Counts::default();
    let mut regular = Vec::new();
    let mut other = Vec::new();
    for (index, abs) in batch
        .changed
        .iter()
        .enumerate()
        .take(super::MAX_AUTOMATIC_FILES)
    {
        let Some(rel) = server_path_to_rel(&at.root, abs) else {
            continue;
        };
        match read_for_copy(&at.root, &rel, &sup.limits) {
            OnDisk::File { bytes, .. } => {
                if server_leaves_out(index, len, &bytes)
                    && exclude::left_out(&rel, &at.patterns, &at.secrets).is_none()
                {
                    let last = last.get_or_insert_with(|| sup.snapshots.last_contents(&at.id));
                    counts.add(copy(sup, at, &rel, &bytes, LABEL, "top-up", last));
                }
                regular.push(rel);
            }
            OnDisk::Left(_) => regular.push(rel),
            OnDisk::Other => other.push(rel),
            OnDisk::Missing | OnDisk::Folder => {}
        }
    }
    if !regular.is_empty() || !other.is_empty() {
        let _ = source.known.update(&at.id, |k| {
            for rel in &regular {
                k.saw_regular(rel, now);
            }
            for rel in &other {
                k.saw_other(rel);
            }
        });
    }
    counts.log(sup, "top-up", &at.id);
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_server_leaves_out() {
        assert!(!server_leaves_out(0, 1, b"text\n"));
        assert!(!server_leaves_out(399, 401, b"text\n"));
        assert!(server_leaves_out(400, 401, b"text\n"));
        assert!(!server_leaves_out(450, 400, b"text\n"));
        assert!(server_leaves_out(0, 1, b"caf\xe9\n"));
        assert!(server_leaves_out(
            0,
            1,
            &vec![b'a'; usize::try_from(SERVER_FILE_LIMIT).unwrap() + 1]
        ));
    }
}
