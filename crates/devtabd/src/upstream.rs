//! The upstream of a project's current branch and how far HEAD is from it, for `project.state` (any project, also a
//! read-only one).
//!
//! The pinned server cannot say: in its restricted mode it opens a repository with every section of its
//! configuration filtered out, so it never sees `branch.<name>.remote` and answers no upstream (and 0 ahead, 0
//! behind) for every branch, also right after a push that set one. The supervisor reads it itself, with gitoxide,
//! from the repository's own files only: its own `config` (no file it includes, no global or system configuration,
//! no environment — `gix::open::Options::isolated`), its refs and its objects. Nothing runs: no git, no hook, no
//! filter, no program a configuration names; a view project still runs no git of the companion's.
//!
//! Read on every call, never kept: a push, a fetch or `git branch --set-upstream-to` shows at the next read.

use std::path::Path;

/// The current branch's upstream and the commits between it and HEAD.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tracking {
    /// The upstream as git names it (`origin/main`); `None` without one or on a detached HEAD.
    pub upstream: Option<String>,
    /// Commits on HEAD that the upstream's remote-tracking branch does not have.
    pub ahead: u32,
    /// Commits on the upstream's remote-tracking branch (as of the person's last fetch) that HEAD does not have.
    pub behind: u32,
}

/// What the repository at `root` says; `None` when it cannot be read this way (the caller keeps the server's answer).
pub fn read(root: &Path) -> Option<Tracking> {
    let repo = gix::open_opts(root, gix::open::Options::isolated()).ok()?;
    let Some(head) = repo.head_name().ok()? else {
        return Some(Tracking::default());
    };
    let Some(tracking) = repo
        .branch_remote_tracking_ref_name(head.as_ref(), gix::remote::Direction::Fetch)
        .and_then(Result::ok)
    else {
        return Some(Tracking::default());
    };
    let upstream = tracking.as_ref().shorten().to_string();
    let up = repo
        .try_find_reference(tracking.as_ref())
        .ok()
        .flatten()
        .and_then(|mut r| r.peel_to_id().ok().map(gix::Id::detach));
    let local = repo.head_id().ok().map(gix::Id::detach);
    let (ahead, behind) = match (local, up) {
        (Some(local), Some(up)) => ahead_behind(&repo, local, up)?,
        _ => (0, 0),
    };
    Some(Tracking {
        upstream: Some(upstream),
        ahead,
        behind,
    })
}

/// Commits in `local` not in `upstream`, and the other way round.
fn ahead_behind(
    repo: &gix::Repository,
    local: gix::ObjectId,
    upstream: gix::ObjectId,
) -> Option<(u32, u32)> {
    if local == upstream {
        return Some((0, 0));
    }
    let count = |tip: gix::ObjectId, hide: gix::ObjectId| -> Option<u32> {
        let walk = repo.rev_walk([tip]).with_hidden([hide]).all().ok()?;
        let mut n = 0u32;
        for info in walk {
            info.ok()?;
            n = n.saturating_add(1);
        }
        Some(n)
    };
    Some((count(local, upstream)?, count(upstream, local)?))
}
