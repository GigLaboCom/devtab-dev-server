//! What a push would send (§6.9, `git.outgoing`): the commits of `@{upstream}..HEAD`, or without an upstream (or
//! before the person's first fetch of it) `HEAD --not --remotes`, at most 100 — a bounded list for the push window,
//! not a log of commits (R21). Read with the guarded git and an explicit `--format` without `%G` (S12): nothing a
//! repository's configuration names runs, and nothing goes to the network.

use super::push::Target;
use super::{Git, GitError};
use devtab_companion_api::methods::OutgoingCommit;

/// Most commits listed.
pub const MAX_LISTED: usize = 100;

/// What would go.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pending {
    pub commits: Vec<OutgoingCommit>,
    pub more: bool,
    /// How many commits would go in all.
    pub count: u32,
    /// Commits of the upstream the branch does not have (after the last fetch); `None` without an upstream.
    pub behind: Option<u32>,
}

/// The revision range of the outgoing commits.
fn range(t: &Target) -> Vec<String> {
    match &t.tracking {
        Some(tracking) => vec![format!("{tracking}..HEAD")],
        None => vec!["HEAD".into(), "--not".into(), "--remotes".into()],
    }
}

fn count_of(git: &Git, args: &[String]) -> Result<u32, GitError> {
    let mut all: Vec<&str> = vec!["rev-list", "--count"];
    all.extend(args.iter().map(String::as_str));
    all.push("--");
    let out = git.guarded(&all, None, None)?;
    Ok(String::from_utf8_lossy(&out).trim().parse().unwrap_or(0))
}

/// The commits a push of `t` would send.
pub fn pending(git: &Git, t: &Target) -> Result<Pending, GitError> {
    if t.head.is_none() {
        return Ok(Pending {
            behind: t.upstream.as_ref().map(|_| 0),
            ..Pending::default()
        });
    }
    let range = range(t);
    let max = format!("--max-count={}", MAX_LISTED + 1);
    let mut args: Vec<&str> = vec![
        "log",
        "--no-show-signature",
        "--no-color",
        "--format=%H%x1f%h%x1f%s%x1f%an%x1f%at%x1e",
        &max,
    ];
    args.extend(range.iter().map(String::as_str));
    args.push("--");
    let out = git.guarded(&args, None, None)?;
    let mut commits: Vec<OutgoingCommit> = String::from_utf8_lossy(&out)
        .split('\u{1e}')
        .filter_map(|record| {
            let record = record.trim_start_matches('\n');
            let mut f = record.split('\u{1f}');
            let sha = f.next()?.to_owned();
            if sha.is_empty() {
                return None;
            }
            Some(OutgoingCommit {
                sha,
                short: f.next()?.to_owned(),
                summary: f.next()?.to_owned(),
                author: f.next()?.to_owned(),
                time_ms: f.next()?.trim().parse::<u64>().ok()?.saturating_mul(1000),
            })
        })
        .collect();
    let more = commits.len() > MAX_LISTED;
    commits.truncate(MAX_LISTED);
    let count = if more {
        count_of(git, &range)?
    } else {
        u32::try_from(commits.len()).unwrap_or(u32::MAX)
    };
    let behind = match &t.tracking {
        Some(tracking) => Some(count_of(git, &[format!("HEAD..{tracking}")])?),
        None => t.upstream.as_ref().map(|_| 0),
    };
    Ok(Pending {
        commits,
        more,
        count,
        behind,
    })
}
