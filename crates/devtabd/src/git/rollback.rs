//! The git side of a rollback (§6.8): what a path is against HEAD, bringing back a file git must write itself
//! (deleted, binary, changed only in its line ends), and the index entry back to HEAD. Every call is guarded (S12):
//! `check-attr` first refuses a file whose restoring would run a filter of the repository (the guard empties
//! filters, so git would write the stored bytes, not the file), and `checkout` runs no hook. The text of a changed
//! file is written by the server's document layer instead (`api::git_write`), through the write policy.

use super::{Entry, Git, GitError, parse_entries, records};

/// What a path is, HEAD against the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// In HEAD and on disk.
    Changed(Entry),
    /// In HEAD, gone from disk.
    Deleted(Entry),
    /// Not in HEAD, on disk (untracked, or added to the index).
    Added,
    /// Neither in HEAD nor on disk (only in the index, if anywhere).
    Gone,
}

/// The state of `path` (`on_disk`: whether something is there, by `lstat`).
pub fn state(git: &Git, head: Option<&str>, path: &str, on_disk: bool) -> Result<State, GitError> {
    let entry = match head {
        Some(h) => super::tempindex::tree_entry(git, h, path)?,
        None => None,
    };
    Ok(match (entry, on_disk) {
        (Some(e), true) => State::Changed(e),
        (Some(e), false) => State::Deleted(e),
        (None, true) => State::Added,
        (None, false) => State::Gone,
    })
}

/// Whether a filter attribute applies to `path` (`check-attr` reads attributes and runs nothing).
pub fn filter_set(git: &Git, path: &str) -> Result<bool, GitError> {
    let out = git.guarded(&["check-attr", "-z", "filter", "--", path], None, None)?;
    let fields: Vec<&[u8]> = records(&out).collect();
    Ok(fields
        .chunks(3)
        .any(|f| f.len() == 3 && f[2] != b"unspecified" && f[2] != b"unset"))
}

/// Writes HEAD's version of `path` to disk and the index (`checkout <head> -- <path>`, guarded).
pub fn restore(git: &Git, head: &str, path: &str) -> Result<(), GitError> {
    git.guarded(&["checkout", "-q", head, "--", path], None, None)?;
    Ok(())
}

/// The index entries of `paths` back to HEAD; on a branch without commits, out of the index.
pub fn unstage(git: &Git, head: Option<&str>, paths: &[String]) -> Result<(), GitError> {
    match head {
        Some(h) => git.guarded_paths(&["reset", "-q", h], paths, None)?,
        None => git.guarded_paths(&["rm", "-q", "--cached", "--ignore-unmatch"], paths, None)?,
    };
    Ok(())
}

/// Whether the index holds `path`.
pub fn in_index(git: &Git, path: &str) -> Result<bool, GitError> {
    let out = git.guarded(&["ls-files", "-s", "-z", "--", path], None, None)?;
    Ok(parse_entries(&out, true).iter().any(|e| e.path == path))
}
