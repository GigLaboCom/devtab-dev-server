//! The history's graph in the supervisor: its snapshots follow the project (marked when its repository changes,
//! dropped with it), and the repository of the graph (`tests/fixtures/make-graph-repo.sh`), which the tests of the
//! real server read, has the same commits on every run and the history its header describes.

#![allow(clippy::unwrap_used, clippy::items_after_statements)] // test code

mod common;

use common::{Harness, PROJECT, TempDir, bash_arg, plain_git};
use devtab_companion_api::errors::ErrorBody;
use devtabd::graph::source::{GraphSource, ServerRow};
use devtabd::graph::{GraphOrder, GraphQuery, RefsSeen};
use serde_json::json;
use std::path::{Path, PathBuf};

/// A repository of one commit, on `main`.
struct OneCommit;

impl GraphSource for OneCommit {
    fn refs(&self) -> Result<RefsSeen, ErrorBody> {
        Ok(RefsSeen {
            head_branch: Some("main".into()),
            head_sha: Some("a".repeat(40)),
            entries: Vec::new(),
        })
    }

    fn chunk(&self, _: &GraphQuery, skip: u32, _: u32) -> Result<Vec<ServerRow>, ErrorBody> {
        Ok(if skip == 0 {
            vec![ServerRow {
                sha: "a".repeat(40),
                log_total: Some(1),
                ..ServerRow::default()
            }]
        } else {
            Vec::new()
        })
    }

    fn user_email(&self) -> Option<String> {
        None
    }

    fn cancelled(&self) -> bool {
        false
    }
}

#[test]
fn snapshots_are_marked_on_git_changed_and_dropped_with_the_project() {
    let h = Harness::new("graph-store");
    let query = GraphQuery {
        order: GraphOrder::Date,
        text: None,
        author: None,
        path: None,
    };
    let (snap, _) = h
        .sup
        .graphs
        .open(PROJECT, &query, &OneCommit, 1)
        .ok()
        .flatten()
        .unwrap();
    assert!(!h.sup.graphs.get(PROJECT, &snap.id, 2).unwrap().dirty);
    // Another project's change does not touch it; its own marks it, where `git.changed` is sent.
    devtabd::api::events::on_server_event(
        &h.sup,
        Some("p_zzzzzzzzzz"),
        &json!({"type": "vcsChanged", "root": "/"}),
    );
    assert!(!h.sup.graphs.get(PROJECT, &snap.id, 3).unwrap().dirty);
    devtabd::api::events::on_server_event(
        &h.sup,
        Some(PROJECT),
        &json!({"type": "vcsChanged", "root": "/"}),
    );
    assert!(h.sup.graphs.get(PROJECT, &snap.id, 4).unwrap().dirty);
    assert_eq!(h.code("project.remove", json!({"project": PROJECT})), "ok");
    assert!(h.sup.graphs.get(PROJECT, &snap.id, 5).is_none());
}

fn make(dir: &Path) -> PathBuf {
    let out = std::process::Command::new("bash")
        .arg(bash_arg(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/make-graph-repo.sh"),
        ))
        .arg(bash_arg(dir))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "make-graph-repo.sh: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    dir.join("repo")
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = plain_git(repo, args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn make_graph_repo_is_deterministic() {
    let (one, two) = (TempDir::new("graph-repo"), TempDir::new("graph-repo"));
    let (a, b) = (make(one.path()), make(two.path()));
    let ids = git(&a, &["rev-list", "--all"]);
    assert_eq!(ids, git(&b, &["rev-list", "--all"]));
    assert_eq!(ids.lines().count(), 49);

    // The shape: two roots, the octopus merge, HEAD on main at M2, the refs where the header says.
    let parents = git(&a, &["log", "--all", "--format=%s %P"]);
    let count = |subject: &str| {
        parents
            .lines()
            .find_map(|l| {
                l.strip_prefix(subject)
                    .map(|p| p.split_whitespace().count())
            })
            .unwrap()
    };
    assert_eq!(count("Commit c00 "), 0);
    assert_eq!(count("Commit p1 "), 0);
    assert_eq!(count("Merge M1 "), 2);
    assert_eq!(count("Merge O "), 4);
    assert_eq!(count("Merge M2 "), 2);
    assert_eq!(git(&a, &["symbolic-ref", "--short", "HEAD"]).trim(), "main");
    let at = |name: &str| {
        git(&a, &["log", "-1", "--format=%s", name])
            .trim()
            .to_owned()
    };
    assert_eq!(at("main"), "Merge M2");
    assert_eq!(at("v1.0"), "Merge M2");
    assert_eq!(at("v0.1"), "Commit c00");
    assert_eq!(at("origin/main"), "Merge O");
    assert_eq!(at("long"), "Commit L1");
    assert_eq!(at("topic"), "Commit f2");
    assert_eq!(at("gh-pages"), "Commit p2");
    // Fixed times: c03 at minute 2.5, M2 at minute 46, for the author and the committer.
    let times = git(&a, &["log", "--all", "--format=%s %at %ct"]);
    assert!(
        times
            .lines()
            .any(|l| l == "Commit c03 1767225750 1767225750")
    );
    assert!(times.lines().any(|l| l == "Merge M2 1767228360 1767228360"));
}
