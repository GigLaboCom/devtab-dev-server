//! The person's real index after a commit (§6.1 step 7): for each committed path, its entry moves to the new HEAD
//! only when it was the old HEAD's (nothing was staged for it) or exactly what was committed; any other entry — a
//! version staged from a terminal — stays, and the path is reported in `indexKept`. Entries of other paths are not
//! touched. Every call is guarded (S12): the move is `reset -q HEAD -- <paths>`, which runs nothing a repository's
//! configuration names under the guard.

use super::{Entry, Git, GitError, parse_entries};

/// What happened to the committed paths' entries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Moved {
    /// Paths whose entry now is the new HEAD's.
    pub moved: Vec<String>,
    /// Paths whose entry was left as the person staged it.
    pub kept: Vec<String>,
}

fn same(a: Option<&Entry>, b: Option<&Entry>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.mode == b.mode && a.oid == b.oid,
        _ => false,
    }
}

fn find<'a>(entries: &'a [Entry], path: &str) -> Option<&'a Entry> {
    entries.iter().find(|e| e.path == path)
}

/// Moves the entries of `paths` from `old` (the HEAD before the commit; `None` on an unborn branch) to the new HEAD
/// where the rule above allows it.
pub fn after_commit(
    git: &Git,
    old: Option<&str>,
    new: &str,
    paths: &[String],
) -> Result<Moved, GitError> {
    if paths.is_empty() {
        return Ok(Moved::default());
    }
    let real_all = parse_entries(
        &git.guarded_paths(&["ls-files", "-s", "-z"], paths, None)?,
        true,
    );
    let old_entries = match old {
        Some(old) => parse_entries(
            &git.guarded_paths(&["ls-tree", "-z", "--full-tree", old], paths, None)?,
            false,
        ),
        None => Vec::new(),
    };
    let new_entries = parse_entries(
        &git.guarded_paths(&["ls-tree", "-z", "--full-tree", new], paths, None)?,
        false,
    );
    let mut result = Moved::default();
    for path in paths {
        let real: Vec<&Entry> = real_all.iter().filter(|e| &e.path == path).collect();
        if real.iter().any(|e| e.stage != 0) {
            result.kept.push(path.clone());
            continue;
        }
        let real = real.first().copied();
        let committed = find(&new_entries, path);
        if same(real, find(&old_entries, path)) || same(real, committed) {
            result.moved.push(path.clone());
        } else {
            result.kept.push(path.clone());
        }
    }
    if !result.moved.is_empty() {
        git.guarded_paths(&["reset", "-q", new], &result.moved, None)?;
    }
    Ok(result)
}
