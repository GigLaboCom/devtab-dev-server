//! How far HEAD is from its upstream (`project.state`'s `ahead` and `behind`, `devtabd::upstream`): the same counts as
//! git on a history with merges, and on a branch far from its upstream counts that stop at the limit after a bounded
//! walk (a count of the limit means that many or more; the other count is at least what it says). Histories are made
//! with `git fast-import`; git here never reads the machine's configuration.

#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

mod common;

use common::{Harness, PROJECT, TempDir, git_ok};
use devtabd::upstream::{LIMIT, Tracking, read};
use serde_json::json;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

/// Commits for `git fast-import`: each changes one file, at `time` seconds (marks and times are the caller's).
#[derive(Default)]
struct Stream(String);

impl Stream {
    fn commit(&mut self, branch: &str, mark: u32, parents: &[&str], time: u64) -> &mut Self {
        let msg = format!("Commit {mark}\n");
        let data = format!("{mark}\n");
        write!(
            self.0,
            "commit refs/heads/{branch}\nmark :{mark}\ncommitter Fixture <fixture@example.invalid> {time} +0000\n\
             data {}\n{msg}",
            msg.len()
        )
        .unwrap();
        for (i, p) in parents.iter().enumerate() {
            let verb = if i == 0 { "from" } else { "merge" };
            writeln!(self.0, "{verb} {p}").unwrap();
        }
        write!(self.0, "M 644 inline f\ndata {}\n{data}\n", data.len()).unwrap();
        self
    }

    /// `count` commits in a line on `branch` after `parent`, marks from `first`, times from `time` a second apart.
    fn line(
        &mut self,
        branch: &str,
        parent: Option<&str>,
        first: u32,
        count: u32,
        time: u64,
    ) -> &mut Self {
        for i in 0..count {
            let previous = format!(":{}", first + i - 1);
            let parents: Vec<&str> = match (i, parent) {
                (0, None) => vec![],
                (0, Some(p)) => vec![p],
                _ => vec![previous.as_str()],
            };
            self.commit(branch, first + i, &parents, time + u64::from(i));
        }
        self
    }

    fn import(&self, root: &Path) {
        let mut child = Command::new("/usr/bin/git")
            .args(["fast-import", "--quiet"])
            .current_dir(root)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", root.join(".no-home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(self.0.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success(), "fast-import failed");
    }
}

/// An empty repository whose branch `local` tracks `origin/<upstream>` (the remote-tracking branch is the local
/// branch `remote-<upstream>` copied there, as a fetch would leave it).
fn repo(dir: &TempDir) -> std::path::PathBuf {
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    git_ok(&root, &["init", "-q", "-b", "local"]);
    git_ok(
        &root,
        &["remote", "add", "origin", "/nonexistent/remote.git"],
    );
    git_ok(&root, &["config", "branch.local.remote", "origin"]);
    git_ok(&root, &["config", "branch.local.merge", "refs/heads/main"]);
    root
}

/// Makes `refs/heads/remote` the upstream `origin/main`, and HEAD the branch `local`.
fn track(root: &Path) {
    git_ok(
        root,
        &[
            "update-ref",
            "refs/remotes/origin/main",
            "refs/heads/remote",
        ],
    );
    git_ok(root, &["update-ref", "-d", "refs/heads/remote"]);
}

fn git_counts(root: &Path) -> (u32, u32) {
    let out = git_ok(
        root,
        &["rev-list", "--left-right", "--count", "local...origin/main"],
    );
    let mut n = out.split_whitespace().map(|n| n.parse().unwrap());
    (n.next().unwrap(), n.next().unwrap())
}

fn counts(root: &Path) -> (u32, u32) {
    let t: Tracking = read(root).unwrap();
    assert_eq!(t.upstream.as_deref(), Some("origin/main"));
    (t.ahead, t.behind)
}

#[test]
fn the_counts_are_git_s_on_a_history_with_merges() {
    let dir = TempDir::new("upstream-merges");
    let root = repo(&dir);
    let mut s = Stream::default();
    // A base of 5; the local branch: 3 commits, a side branch of 2 merged, 1 more; the upstream: 2 commits, a side
    // branch of 3 from the base's second commit merged, 1 more; then a merge of the upstream's first commit locally.
    s.line("local", None, 1, 5, 1_000)
        .line("local", Some(":5"), 10, 3, 2_000)
        .line("side", Some(":5"), 20, 2, 2_100)
        .commit("local", 30, &[":12", ":21"], 2_200)
        .commit("local", 31, &[":30"], 2_300)
        .line("remote", Some(":5"), 40, 2, 3_000)
        .line("other", Some(":2"), 50, 3, 3_100)
        .commit("remote", 60, &[":41", ":52"], 3_200)
        .commit("remote", 61, &[":60"], 3_300)
        .commit("local", 70, &[":31", ":40"], 3_400);
    s.import(&root);
    track(&root);
    let (ahead, behind) = git_counts(&root);
    assert_eq!((ahead, behind), (8, 6), "the history is not the one meant");
    assert_eq!(counts(&root), (ahead, behind));
    // HEAD on the upstream, and HEAD an ancestor of it.
    git_ok(
        &root,
        &["update-ref", "refs/heads/local", "refs/remotes/origin/main"],
    );
    assert_eq!(counts(&root), (0, 0));
    git_ok(
        &root,
        &[
            "update-ref",
            "refs/heads/local",
            "refs/remotes/origin/main~2",
        ],
    );
    assert_eq!(counts(&root), git_counts(&root));
    assert_eq!(counts(&root), (0, 5));
}

#[test]
fn a_branch_far_from_its_upstream_counts_up_to_the_limit() {
    let dir = TempDir::new("upstream-far");
    let root = repo(&dir);
    assert_eq!(
        LIMIT, 10_000,
        "the contract's descriptions of ahead and behind say 10 000"
    );
    let far = LIMIT + 5;
    let mut s = Stream::default();
    // From a common first commit: the local branch LIMIT + 5 commits on, the upstream 3 (older than all of them:
    // the walk meets them last), and a branch `up` LIMIT + 5 commits on from the first commit.
    s.line("local", None, 1, 1, 1_000)
        .line("local", Some(":1"), 100, far, 10_000)
        .line("remote", Some(":1"), 50, 3, 2_000)
        .line("up", Some(":1"), 100_000, far, 10_000);
    s.import(&root);
    track(&root);
    let tip = git_ok(&root, &["rev-parse", "local"]).trim().to_owned();
    assert_eq!(git_counts(&root), (far, 3));
    // Past the limit on one side, and the other side still counted exactly.
    assert_eq!(counts(&root), (LIMIT, 3));
    // Behind past the limit, nothing ahead.
    git_ok(
        &root,
        &["update-ref", "refs/remotes/origin/main", "refs/heads/up"],
    );
    git_ok(
        &root,
        &["update-ref", "refs/heads/local", "refs/heads/up~1"],
    );
    assert_eq!(counts(&root), (0, 1));
    git_ok(
        &root,
        &[
            "update-ref",
            "refs/heads/local",
            &format!("refs/heads/up~{far}"),
        ],
    );
    assert_eq!(git_counts(&root), (0, far));
    assert_eq!(counts(&root), (0, LIMIT));
    // Both past the limit.
    git_ok(&root, &["update-ref", "refs/heads/local", &tip]);
    assert_eq!(git_counts(&root), (far, far));
    assert_eq!(counts(&root), (LIMIT, LIMIT));
}

#[test]
fn the_walk_is_bounded_and_a_count_it_could_not_finish_is_at_least_what_it_says() {
    let dir = TempDir::new("upstream-bounded");
    let root = repo(&dir);
    let mut s = Stream::default();
    // One local commit, older than all of the upstream's 3 × LIMIT commits: deciding it would take a walk through
    // all of them.
    s.line("local", None, 1, 1, 1_000)
        .line("local", Some(":1"), 2, 1, 2_000)
        .line("remote", Some(":1"), 100, 3 * LIMIT, 10_000);
    s.import(&root);
    track(&root);
    assert_eq!(git_counts(&root), (1, 3 * LIMIT));
    let (ahead, behind) = counts(&root);
    assert_eq!(behind, LIMIT);
    assert!(ahead <= 1, "{ahead}");
}

#[test]
fn project_state_gives_the_limit_for_a_branch_far_behind() {
    let h = Harness::new("upstream-state");
    let head = git_ok(&h.root, &["rev-parse", "HEAD"]).trim().to_owned();
    git_ok(
        &h.root,
        &["remote", "add", "origin", "/nonexistent/remote.git"],
    );
    git_ok(&h.root, &["config", "branch.main.remote", "origin"]);
    git_ok(&h.root, &["config", "branch.main.merge", "refs/heads/main"]);
    let mut s = Stream::default();
    s.line("remote", Some(&head), 1, LIMIT + 1, 2_000_000_000);
    s.import(&h.root);
    track(&h.root);
    let state = h.result("project.state", json!({"project": PROJECT}));
    assert_eq!(state["upstream"], "origin/main", "{state}");
    assert_eq!(
        (&state["ahead"], &state["behind"]),
        (&json!(0), &json!(LIMIT)),
        "{state}"
    );
    // One short of the limit is counted exactly.
    git_ok(
        &h.root,
        &[
            "update-ref",
            "refs/remotes/origin/main",
            "refs/remotes/origin/main~2",
        ],
    );
    let state = h.result("project.state", json!({"project": PROJECT}));
    assert_eq!(state["behind"], LIMIT - 1, "{state}");
}
