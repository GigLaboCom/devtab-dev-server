//! What a push would send (§6.9, `git.outgoing`): the commits of `@{upstream}..HEAD`, or without an upstream (or
//! before the person's first fetch of it) `HEAD --not --remotes`, at most 100 — a bounded list for the push window,
//! not a log of commits (R21). Read with the guarded git and an explicit `--format` without `%G` (S12): nothing a
//! repository's configuration names runs, and nothing goes to the network.

use super::push::Target;
use super::{Git, GitError};
use devtab_companion_api::methods::{HeadCommit, OutgoingCommit};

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

/// The format of one commit in `log`: id, abbreviated id, summary, author's name, author's address, author's time.
const FORMAT: &str = "--format=%H%x1f%h%x1f%s%x1f%an%x1f%ae%x1f%at%x1e";

/// The repository's `user.email` (`config --get`, which runs nothing); `None` without one or when git cannot tell.
pub fn user_email(git: &Git) -> Option<String> {
    git.config_get("user.email", false).ok().flatten()
}

/// Whether an author's address is the person's (`user.email`): ASCII letters compared without case, spaces around
/// dropped; never without `user.email`.
pub fn is_mine(author_email: &str, user_email: Option<&str>) -> bool {
    let author = author_email.trim();
    user_email.is_some_and(|u| !u.trim().is_empty() && u.trim().eq_ignore_ascii_case(author))
}

/// The records of `log` with [`FORMAT`]: each commit, its `mine` against `user_email`.
fn parse(out: &[u8], user_email: Option<&str>) -> Vec<OutgoingCommit> {
    String::from_utf8_lossy(out)
        .split('\u{1e}')
        .filter_map(|record| {
            let record = record.trim_start_matches('\n');
            let mut f = record.split('\u{1f}');
            let sha = f.next()?.to_owned();
            if sha.is_empty() {
                return None;
            }
            let short = f.next()?.to_owned();
            let summary = f.next()?.to_owned();
            let author = f.next()?.to_owned();
            let email = f.next()?;
            Some(OutgoingCommit {
                sha,
                short,
                summary,
                author,
                time_ms: f.next()?.trim().parse::<u64>().ok()?.saturating_mul(1000),
                mine: is_mine(email, user_email),
            })
        })
        .collect()
}

/// HEAD for `git.status.head`: `None` on a branch without commits. Guarded, like every read here.
pub fn head_commit(git: &Git) -> Result<Option<HeadCommit>, GitError> {
    let Some(head) = git.head()? else {
        return Ok(None);
    };
    let out = git.guarded(
        &[
            "log",
            "-1",
            "--no-show-signature",
            "--no-color",
            FORMAT,
            &head,
            "--",
        ],
        None,
        None,
    )?;
    let email = user_email(git);
    Ok(parse(&out, email.as_deref())
        .into_iter()
        .next()
        .map(|c| HeadCommit {
            sha: c.sha,
            short: c.short,
            summary: c.summary,
            author: c.author,
            time_ms: c.time_ms,
            mine: c.mine,
        }))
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
    let mut args: Vec<&str> = vec!["log", "--no-show-signature", "--no-color", FORMAT, &max];
    args.extend(range.iter().map(String::as_str));
    args.push("--");
    let out = git.guarded(&args, None, None)?;
    let email = user_email(git);
    let mut commits = parse(&out, email.as_deref());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mine_is_the_address_of_user_email_without_case() {
        assert!(is_mine(
            "Des@Example.invalid",
            Some(" des@example.invalid ")
        ));
        assert!(!is_mine(
            "des@example.invalid",
            Some("other@example.invalid")
        ));
        assert!(!is_mine("des@example.invalid", None));
        assert!(!is_mine("", Some("")));
        assert!(!is_mine("", Some("  ")));
    }

    #[test]
    fn records_of_the_log() {
        let out = b"aaaa\x1fa\x1fFirst line\x1fDes\x1fdes@example.invalid\x1f1767225600\x1e\n\
                    bbbb\x1fb\x1fOther\x1fColleague\x1fc@example.invalid\x1f1767225601\x1e\n";
        let c = parse(out, Some("DES@example.invalid"));
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].summary, "First line");
        assert_eq!(c[0].time_ms, 1_767_225_600_000);
        assert!(c[0].mine);
        assert!(!c[1].mine);
        assert_eq!(c[1].author, "Colleague");
    }
}
