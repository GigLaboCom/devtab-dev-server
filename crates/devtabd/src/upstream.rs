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
//! The repository is found as git finds it ([`open`]): from the project's root up to the first folder holding `.git`
//! — the root itself, or a folder above it when the project is a folder inside a larger repository.
//!
//! Read on every call, never kept: a push, a fetch or `git branch --set-upstream-to` shows at the next read. The
//! counts stop at [`LIMIT`] after a walk of a bounded number of commits, so a call costs about the same however far
//! a branch is from its upstream.

use std::path::Path;

/// The current branch's upstream and the commits between it and HEAD.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tracking {
    /// The upstream as git names it (`origin/main`); `None` without one or on a detached HEAD.
    pub upstream: Option<String>,
    /// Commits on HEAD that the upstream's remote-tracking branch does not have, at most [`LIMIT`].
    pub ahead: u32,
    /// Commits on the upstream's remote-tracking branch (as of the person's last fetch) that HEAD does not have, at
    /// most [`LIMIT`].
    pub behind: u32,
}

/// The repository of the project at `root`, found as git finds it: the first folder from `root` up that holds `.git`
/// (a folder, or the file of a linked worktree), not across a file system's boundary — `root` itself, or a folder
/// above it when the project is a folder inside a larger repository. Opened from its own files only
/// (`gix::open::Options::isolated`); nothing runs. `None` when there is none or it cannot be read.
pub fn open(root: &Path) -> Option<gix::Repository> {
    let options = gix::discover::upwards::Options {
        dot_git_only: true,
        ..Default::default()
    };
    let (path, _) = gix::discover::upwards_opts(root, options).ok()?;
    let (git_dir, work_tree) = path.into_repository_and_work_tree_directories();
    gix::open_opts(work_tree.unwrap_or(git_dir), gix::open::Options::isolated()).ok()
}

/// The short name of the branch HEAD is on in the repository of the project at `root` ([`open`]); `None` on a detached
/// HEAD or when it cannot be read this way. Nothing runs.
pub fn current_branch(root: &Path) -> Option<String> {
    let repo = open(root)?;
    let head = repo.head_name().ok()??;
    Some(head.as_ref().shorten().to_string())
}

/// What the repository of the project at `root` ([`open`]) says; `None` when it cannot be read this way (the caller
/// keeps the server's answer).
pub fn read(root: &Path) -> Option<Tracking> {
    let repo = open(root)?;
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

/// When the working tree of the project at `root` ([`open`]) was last fetched: the time `FETCH_HEAD` of its own git
/// folder (a linked worktree has its own) was written, in ms since the epoch; `None` when there is none, when it is empty (git empties it at
/// the start of a fetch, so a fetch that failed leaves it empty) or it cannot be told. Only the file's metadata is
/// read (`lstat`): nothing runs, nothing is followed.
pub fn last_fetch_ms(root: &Path) -> Option<u64> {
    let repo = open(root)?;
    let meta = std::fs::symlink_metadata(repo.git_dir().join("FETCH_HEAD")).ok()?;
    if !meta.file_type().is_file() || meta.len() == 0 {
        return None;
    }
    let since = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    u64::try_from(since.as_millis()).ok()
}

/// One local branch's upstream and how far the branch is from it, for `git.refs`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BranchTracking {
    /// The upstream as git names it (`origin/main`); `None` without one.
    pub upstream: Option<String>,
    /// (ahead, behind), each at most [`LIMIT`]; `None` when the upstream's remote-tracking branch is not there (never
    /// fetched) or the branch was past the ones counted.
    pub counts: Option<(u32, u32)>,
}

/// The upstreams of the local branches `names` (short names, in the order given) of the repository whose working
/// tree is `root`, with their counts for the first `max_counts` that have an upstream that was fetched; `None` when
/// the repository cannot be read this way. Read as [`read`] reads: the repository's own files only, nothing runs.
pub fn branches<'a>(
    root: &Path,
    names: impl IntoIterator<Item = &'a str>,
    max_counts: usize,
) -> Option<std::collections::HashMap<String, BranchTracking>> {
    let repo = gix::open_opts(root, gix::open::Options::isolated()).ok()?;
    let mut out = std::collections::HashMap::new();
    let mut counted = 0;
    for name in names {
        let Ok(full) = gix::refs::FullName::try_from(format!("refs/heads/{name}")) else {
            continue;
        };
        let Some(tracking) = repo
            .branch_remote_tracking_ref_name(full.as_ref(), gix::remote::Direction::Fetch)
            .and_then(Result::ok)
        else {
            out.insert(name.to_owned(), BranchTracking::default());
            continue;
        };
        let upstream = tracking.as_ref().shorten().to_string();
        let mut counts = None;
        if counted < max_counts {
            let id = |n: &gix::refs::FullNameRef| {
                repo.try_find_reference(n)
                    .ok()
                    .flatten()
                    .and_then(|mut r| r.peel_to_id().ok().map(gix::Id::detach))
            };
            if let (Some(local), Some(up)) = (id(full.as_ref()), id(tracking.as_ref())) {
                counted += 1;
                counts = ahead_behind(&repo, local, up);
            }
        }
        out.insert(
            name.to_owned(),
            BranchTracking {
                upstream: Some(upstream),
                counts,
            },
        );
    }
    Some(out)
}

/// How many entries of HEAD's reflog [`recent`] reads at most, newest first.
const RECENT_ENTRIES: usize = 1000;

/// The local branches HEAD was switched to, newest first: the `B` of each `checkout: moving from A to B` (written by
/// `checkout` and `switch`) among the last [`RECENT_ENTRIES`] entries of HEAD's reflog, each once, only those
/// `exists` says are branches, at most `max`. Empty when there is no reflog or the repository cannot be read this
/// way. The reflog is read as the repository's own file, nothing runs.
pub fn recent(root: &Path, max: usize, exists: &dyn Fn(&str) -> bool) -> Vec<String> {
    let Ok(repo) = gix::open_opts(root, gix::open::Options::isolated()) else {
        return Vec::new();
    };
    let Ok(head) = repo.find_reference("HEAD") else {
        return Vec::new();
    };
    let mut platform = head.log_iter();
    let Ok(Some(lines)) = platform.rev() else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for line in lines.take(RECENT_ENTRIES) {
        let Ok(line) = line else {
            break;
        };
        if let Some(to) = switched_to(&line.message.to_string())
            && !out.iter().any(|b| b == to)
            && exists(to)
        {
            out.push(to.to_owned());
            if out.len() >= max {
                break;
            }
        }
    }
    out
}

/// The branch (or commit) a reflog message of a switch names as where HEAD went.
fn switched_to(message: &str) -> Option<&str> {
    let rest = message.strip_prefix("checkout: moving from ")?;
    let (_, to) = rest.rsplit_once(" to ")?;
    (!to.is_empty()).then_some(to)
}

/// How far `ahead` and `behind` are counted: a count stops there, and then means that many or more.
pub const LIMIT: u32 = 10_000;

/// How many commits one reading visits at most, whatever the repository holds (the contract's descriptions of
/// `ahead` and `behind` say 20 000): a branch hundreds of thousands of commits from its upstream, or a repository made
/// to be slow, costs this much and no more (without a bound such a branch held every `project.state` for seconds).
const WALK: u32 = 2 * LIMIT;

/// Marks on a commit of the walk: the sides it is reachable from, and whether it waits in the queue.
const LOCAL: u8 = 1;
const UPSTREAM: u8 = 2;
const BOTH: u8 = LOCAL | UPSTREAM;
const QUEUED: u8 = 4;

type Graph<'repo, 'cache> = gix::revwalk::Graph<'repo, 'cache, gix::revwalk::graph::Commit<u8>>;
/// Newest first: by generation where the repository's commit-graph has one (a commit outside it is newer than every
/// commit in it), then by commit time.
type Queue = std::collections::BinaryHeap<(u32, i64, gix::ObjectId)>;

/// Commits in `local` not in `upstream`, and the other way round, each at most [`LIMIT`].
///
/// One walk from both tips at once, newest first, marking each commit with the sides it is reachable from (git's own
/// way for `ahead-behind`); a commit is counted when it leaves the queue marked by one side only. The walk ends when
/// no commit marked by one side only is left for a count under the limit, or after [`WALK`] commits: then a count
/// under the limit is what was counted so far (at least that many).
fn ahead_behind(
    repo: &gix::Repository,
    local: gix::ObjectId,
    upstream: gix::ObjectId,
) -> Option<(u32, u32)> {
    if local == upstream {
        return Some((0, 0));
    }
    let cache = repo.commit_graph_if_enabled().ok().flatten();
    let mut graph: Graph<'_, '_> = repo.revision_graph(cache.as_ref());
    let mut walk = Walk::default();
    walk.mark(&mut graph, local, LOCAL)?;
    walk.mark(&mut graph, upstream, UPSTREAM)?;
    let mut visited = 0;
    while walk.undecided() && visited < WALK {
        let Some((_, _, id)) = walk.queue.pop() else {
            break;
        };
        visited += 1;
        let commit = graph.get_mut(&id)?;
        commit.data &= !QUEUED;
        let sides = commit.data & BOTH;
        let parents = commit.parents.clone();
        walk.leave(sides);
        for parent in parents {
            walk.mark(&mut graph, parent, sides)?;
        }
    }
    Some((walk.count[0].min(LIMIT), walk.count[1].min(LIMIT)))
}

/// The state of one walk: `count` (ahead, behind) of the commits that left the queue marked by one side only, and
/// `only` of the queued ones marked by that side only (a count is final when none is left).
#[derive(Default)]
struct Walk {
    queue: Queue,
    count: [u32; 2],
    only: [u32; 2],
}

/// `LOCAL` → 0, `UPSTREAM` → 1; neither or both → none.
fn side(sides: u8) -> Option<usize> {
    match sides {
        LOCAL => Some(0),
        UPSTREAM => Some(1),
        _ => None,
    }
}

impl Walk {
    /// A count is under the limit and could still grow.
    fn undecided(&self) -> bool {
        (0..2).any(|i| self.only[i] > 0 && self.count[i] < LIMIT)
    }

    fn leave(&mut self, sides: u8) {
        if let Some(i) = side(sides) {
            self.only[i] -= 1;
            self.count[i] = self.count[i].saturating_add(1);
        }
    }

    /// Marks `id` reachable from `sides`; queues it when that is new. A commit that already left the queue (its time
    /// out of order, or a commit-graph that lies) and turns out reachable from both is no longer counted and goes
    /// back to the queue, so that its parents learn it; marks only grow, so the walk ends whatever the repository
    /// holds. A commit the repository does not have (a shallow clone) is left out; one that cannot be read fails the
    /// whole reading.
    fn mark(&mut self, graph: &mut Graph<'_, '_>, id: gix::ObjectId, sides: u8) -> Option<()> {
        let Self { queue, count, only } = self;
        graph
            .get_or_insert_full_commit(id, |commit| {
                let old = commit.data & BOTH;
                let new = old | sides;
                if new == old {
                    return;
                }
                if commit.data & QUEUED != 0 {
                    if let Some(i) = side(old) {
                        only[i] -= 1;
                    }
                } else {
                    if let Some(i) = side(old) {
                        count[i] = count[i].saturating_sub(1);
                    }
                    queue.push((
                        commit.generation.unwrap_or(u32::MAX),
                        commit.commit_time,
                        id,
                    ));
                }
                if let Some(i) = side(new) {
                    only[i] += 1;
                }
                commit.data = new | QUEUED;
            })
            .ok()?;
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_in_the_reflog_names_where_head_went() {
        assert_eq!(
            switched_to("checkout: moving from main to feature/x"),
            Some("feature/x")
        );
        assert_eq!(
            switched_to("checkout: moving from feature to main"),
            Some("main")
        );
        assert_eq!(switched_to("commit: Add a file"), None);
        assert_eq!(switched_to("checkout: moving from main to "), None);
        assert_eq!(switched_to("clone: from somewhere to here"), None);
    }
}
