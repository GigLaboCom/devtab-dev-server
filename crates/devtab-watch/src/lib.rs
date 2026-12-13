//! The companion's own watching of a project's folder: the system's file events (`FSEvents` on macOS, inotify on
//! Linux, `ReadDirectoryChangesW` on Windows, a poll every two seconds where those cannot be had), filtered by the
//! rules of git and the excludes the caller gives, coalesced per path and handed over as a [`Batch`] of absolute
//! paths ([`Watcher`]). It knows nothing of the history: what a batch means, and what is kept of it, is the caller's.
//! [`scan`] walks the folder by the same rules, for a check of the whole folder against what the caller last saw;
//! [`scan_from`] walks a part of it.
//!
//! `watch.rs` and `rules.rs` are derived from the file watching of the `OpenIDEA` server (their headers say from where
//! and what changed; `licenses/openidea-server/` holds its licence and notices); the rest of the crate is the
//! companion's own.

#![forbid(unsafe_code)]

mod rules;
mod scan;
mod watch;

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

pub use rules::{ExcludeMatcher, GitignoreStack};
pub use scan::{Scanned, scan, scan_from};
pub use watch::{Due, WatchMode, Watcher, wait};

/// One batch of changes in the project's folder, as the watcher hands it to its callback. The paths are absolute,
/// under the canonical root, and passed the filter: no `.git` internals, nothing ignored by git or excluded, none of
/// the server's own temporary files. A batch is handed over only when it names a path or asks for a rescan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Batch {
    /// Paths that appeared (a file or a folder).
    pub created: Vec<PathBuf>,
    /// Paths that were there and changed (a folder renamed or replaced in one step is here too).
    pub modified: Vec<PathBuf>,
    /// Paths that went away (a file or a folder; a path the caller never knew may be among them).
    pub removed: Vec<PathBuf>,
    /// Changes may have been missed since the last batch — the system said it lost events, its watcher failed, or the
    /// queue of raw events was full and emptied: the caller checks the whole folder. Such a batch may name no path.
    pub rescan: bool,
    /// The batch was cut by the longest wait while events still came: more of the same stream follows.
    pub continued: bool,
}

/// The pauses of a watcher and the bound of its queue. The default is the server's: a batch after 100 ms without a
/// new event, at the latest 1 s after its first one, a poll every 2 s, at most 100,000 raw events held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    /// A batch is sent after this long without a new event.
    pub quiet: Duration,
    /// ...and at the latest this long after its first event, however the events go on (then it is `continued`).
    pub max_delay: Duration,
    /// How often a poll, where the system's events cannot be had, reads the folders again.
    pub poll: Duration,
    /// The most raw events held between batches; past it they are dropped and the next batch asks for a rescan.
    pub queue_max: usize,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            quiet: Duration::from_millis(100),
            max_delay: Duration::from_millis(1000),
            poll: Duration::from_secs(2),
            queue_max: 100_000,
        }
    }
}

/// Why a watcher did not start with the system's file events. [`Watcher::start`] falls back to a poll on either and
/// says why through [`Watcher::polling`]; the text names no folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchError {
    /// The system's watcher could not start, or the folder could not be watched.
    Start(String),
    /// The system refused a watch for its limit (inotify's instances or watches); the text names the limit and the
    /// `sysctl` that raises it.
    Limit(String),
}

impl WatchError {
    /// What a person reads: the kind of the error and, for a limit, how to raise it.
    pub fn message(&self) -> &str {
        match self {
            Self::Start(message) | Self::Limit(message) => message,
        }
    }
}

impl fmt::Display for WatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for WatchError {}

impl From<std::io::Error> for WatchError {
    fn from(error: std::io::Error) -> Self {
        Self::Start(error.to_string())
    }
}

// Derived from OpenIDEA (https://github.com/l0ng-ai/openidea), crates/ide-vfs/src/lib.rs (`FsBatch`) at commit
// bf36cc08019a1be78c151245c67dcd872a9c37b5. Copyright 2026 OpenIDEA contributors. Licensed under the Apache
// License, Version 2.0: licenses/openidea-server/LICENSE and NOTICE in this repository.
// Changed for the DevTab.Dev companion: a type of the crate's own, not handed out; the two flags of a batch.
#[derive(Clone, Debug, Default)]
pub(crate) struct FsBatch {
    pub created: Vec<PathBuf>,
    pub modified: Vec<PathBuf>,
    pub removed: Vec<PathBuf>,
    /// VCS metadata (`.git/HEAD`, `index`, `refs/**`): reported separately so
    /// generic `fsChanged` consumers do not treat the backend's own index
    /// refresh as a worktree edit and schedule another `vcs_status` (which
    /// writes `.git/index` again — an idle refresh loop).
    pub vcs: Vec<PathBuf>,
    /// Folders holding changes filtered out as excluded or ignored. Only a view already
    /// showing such a folder cares, so they don't count as worktree changes.
    pub excluded_dirs: Vec<PathBuf>,
    /// Files changed, created or removed that an ignore rule matches while their folder
    /// is not ignored (`.env`). Kept apart from the worktree changes above (no Local
    /// History, deployment or `fsChanged`), but the index lists them and open editors
    /// follow them, like IDEA, where only ignored folders leave the project.
    pub ignored: Vec<PathBuf>,
    /// Subtrees whose ignore rules changed (including repository-level rules).
    pub ignore_rules: Vec<PathBuf>,
    /// [`Batch::rescan`].
    pub rescan: bool,
    /// [`Batch::continued`].
    pub continued: bool,
}

impl FsBatch {
    pub fn is_empty(&self) -> bool {
        self.created.is_empty()
            && self.modified.is_empty()
            && self.removed.is_empty()
            && self.vcs.is_empty()
            && self.excluded_dirs.is_empty()
            && self.ignored.is_empty()
            && self.ignore_rules.is_empty()
            && !self.rescan
    }
}
