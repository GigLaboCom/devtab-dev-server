//! `commit`: the companion's own git as the page uses it — changed files, hunks, messages, a commit of a whole file
//! and of one hunk, a stale selection, nothing selected, a hook that refuses, `runHooks: false`, undo, rollback, and
//! git without an identity.

use crate::fixture::Repo;
use crate::scenario::{Cx, Flow, Kind, Meta, OrFail, Scenario};
use serde_json::{Value, json};

pub struct Commit;

fn ten_lines() -> String {
    use std::fmt::Write as _;
    (1..=10).fold(String::new(), |mut s, i| {
        let _ = writeln!(s, "line {i:02}");
        s
    })
}

impl Scenario for Commit {
    fn meta(&self) -> Meta {
        Meta::new(
            "commit",
            None,
            Kind::Auto,
            "changed files, hunks, messages, commit of a file and of a hunk, a stale selection, a refusing hook, runHooks false, undo, rollback; git without an identity",
        )
        .methods(&["git.status", "git.hunks", "git.commit", "git.undoCommit", "git.rollback", "git.messages", "git.identity"])
        .needs(&["server", "git"])
        .tags(&["git"])
        .changes()
    }

    #[allow(clippy::too_many_lines)] // a scenario's steps, in their order
    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let repo = cx.repo("shop")?;
        repo.write("a.txt", ten_lines()).or_fail()?;
        repo.write("b.txt", "to be deleted\n").or_fail()?;
        repo.write("c.txt", "unchanged\n").or_fail()?;
        let first = repo.commit_all("First commit").or_fail()?;
        repo.write(
            "a.txt",
            ten_lines()
                .replace("line 02", "line 02 changed")
                .replace("line 09", "line 09 changed"),
        )
        .or_fail()?;
        repo.remove("b.txt").or_fail()?;
        repo.write("new.txt", "not yet in git\n").or_fail()?;
        let p = cx.add(&repo, true)?;

        if cx.target.is_isolated() {
            let id = cx.ok("git.identity", json!({"project": p}))?;
            cx.check(
                "git.identity is the isolated home's",
                id["name"] == "Probe Person",
                format!("{id}"),
            );
        } else {
            cx.call("git.identity", json!({"project": p}))?;
        }
        let (status, _) = cx.expect_for(&p, &[])?;
        let change = |path: &str| -> Value {
            status["files"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|f| f["path"] == path)
                .map_or(Value::Null, |f| f["change"].clone())
        };
        cx.check(
            "a.txt is modified",
            change("a.txt") == "modified",
            format!("{}", change("a.txt")),
        );
        cx.check(
            "b.txt is deleted",
            change("b.txt") == "deleted",
            format!("{}", change("b.txt")),
        );
        cx.check(
            "new.txt is untracked",
            change("new.txt") == "untracked",
            format!("{}", change("new.txt")),
        );
        cx.check(
            "HEAD is the first commit",
            status["headSha"] == json!(first),
            "",
        );
        let hunks = cx.ok("git.hunks", json!({"project": p, "path": "a.txt"}))?;
        let n = hunks["hunks"].as_array().map_or(0, Vec::len);
        cx.check(
            "a.txt has two hunks and can be committed by hunk",
            n == 2 && hunks["chunkable"] == true,
            format!("{n} hunks, chunkable {}", hunks["chunkable"]),
        );
        let new_hunks = cx.ok("git.hunks", json!({"project": p, "path": "new.txt"}))?;
        cx.check(
            "a new file is committed whole",
            new_hunks["chunkable"] == false && new_hunks["reason"] == "new-file",
            format!("{new_hunks}"),
        );

        // What the page shows of b.txt now; committed after HEAD moves, it is stale.
        let (_, stale) = cx.expect_for(&p, &["b.txt"])?;
        // The first hunk of a.txt and the whole new.txt.
        let (_, expect) = cx.expect_for(&p, &["a.txt", "new.txt"])?;
        let commit = cx.ok(
            "git.commit",
            json!({
                "project": p, "message": "Probe: first hunk and a new file", "runHooks": true,
                "selection": [{"path": "a.txt", "chunks": [0]}, {"path": "new.txt"}],
                "expect": expect,
            }),
        )?;
        let head = repo.head().or_fail()?;
        cx.check(
            "HEAD is the new commit",
            commit["sha"] == json!(head),
            format!("{} / {head}", commit["sha"]),
        );
        let committed = repo.git(&["show", "HEAD:a.txt"]).or_fail()?;
        cx.check(
            "only the first hunk went in",
            committed.contains("line 02 changed") && !committed.contains("line 09 changed"),
            "",
        );
        let (status, _) = cx.expect_for(&p, &[])?;
        let still: Vec<&str> = status["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f["path"].as_str())
            .collect();
        cx.check(
            "a.txt (its second hunk) and b.txt are still changed",
            still.contains(&"a.txt") && still.contains(&"b.txt"),
            still.join(", "),
        );
        let messages = cx.ok("git.messages", json!({"project": p}))?;
        cx.check(
            "git.messages has the commit's message",
            messages
                .to_string()
                .contains("Probe: first hunk and a new file"),
            "",
        );

        // The page showed the status before that commit: stale.
        cx.err(
            "git.commit",
            json!({"project": p, "message": "stale", "runHooks": true, "selection": [{"path": "b.txt"}], "expect": stale}),
            "stale-selection",
        )?;
        // Nothing: an empty selection, and a file without a change.
        let (_, expect_c) = cx.expect_for(&p, &["c.txt"])?;
        cx.err(
            "git.commit",
            json!({"project": p, "message": "nothing", "runHooks": true, "selection": [{"path": "c.txt"}], "expect": expect_c}),
            "nothing-selected",
        )?;

        // A hook that refuses; then runHooks false.
        repo.hook(
            "pre-commit",
            "#!/bin/sh\necho 'the hook of the probe refuses this commit' >&2\nexit 1\n",
        )
        .or_fail()?;
        let (_, expect_b) = cx.expect_for(&p, &["b.txt"])?;
        let before = repo.head().or_fail()?;
        let params = json!({"project": p, "message": "Probe: delete b", "runHooks": true, "selection": [{"path": "b.txt"}], "expect": expect_b});
        if let Some(e) = cx.err("git.commit", params.clone(), "hook-failed")? {
            let data = e.data.unwrap_or(Value::Null);
            cx.check(
                "hook-failed names pre-commit and its output",
                data["hook"] == "pre-commit"
                    && data["output"]
                        .as_str()
                        .is_some_and(|o| o.contains("refuses")),
                format!("{data}"),
            );
        }
        cx.check(
            "nothing was committed",
            repo.head().or_fail()? == before,
            "",
        );
        let mut skip_hooks = params;
        skip_hooks["runHooks"] = json!(false);
        let done = cx.ok("git.commit", skip_hooks)?;
        cx.check(
            "runHooks false skips pre-commit",
            done["hooksSkipped"]
                .as_array()
                .is_some_and(|h| h.contains(&json!("pre-commit"))),
            format!("{}", done["hooksSkipped"]),
        );

        // Undo the last commit: its change is uncommitted again.
        let (status, _) = cx.expect_for(&p, &[])?;
        cx.check(
            "HEAD can be undone",
            status["headUndoable"] == true,
            format!("{}", status["headUndoReason"]),
        );
        let undone = cx.ok(
            "git.undoCommit",
            json!({"project": p, "headSha": status["headSha"]}),
        )?;
        cx.check(
            "the undone commit's message comes back",
            undone["message"]
                .as_str()
                .is_some_and(|m| m.contains("Probe: delete b")),
            format!("{}", undone["message"]),
        );
        cx.check("HEAD moved back", repo.head().or_fail()? == before, "");
        cx.check(
            "b.txt is still gone from disk",
            !repo.root.join("b.txt").exists(),
            "",
        );
        cx.err(
            "git.undoCommit",
            json!({"project": p, "headSha": "0000000000000000000000000000000000000000"}),
            "undo-unavailable",
        )?;

        // Roll back a.txt and b.txt to HEAD.
        let (_, expect_r) = cx.expect_for(&p, &["a.txt", "b.txt"])?;
        cx.ok("git.rollback", json!({"project": p, "paths": ["a.txt", "b.txt"], "deleteAdded": false, "expect": {"files": expect_r["files"]}}))?;
        let a = repo.read("a.txt").or_fail()?;
        cx.check(
            "a.txt is HEAD's again",
            String::from_utf8_lossy(&a) == repo.git(&["show", "HEAD:a.txt"]).or_fail()?,
            "",
        );
        cx.check("b.txt is back", repo.root.join("b.txt").is_file(), "");

        no_identity(cx)?;
        Ok(())
    }
}

/// git without `user.name` / `user.email`: refused before any hook runs. Only in the isolated home (its git
/// configuration is the tool's); with the installed companion the person's configuration is never changed.
fn no_identity(cx: &mut Cx) -> Flow<()> {
    if !cx.target.is_isolated() {
        cx.note("identity-missing is checked only in the isolated home (the person's git configuration is never changed)");
        return Ok(());
    }
    let gitconfig = cx.target.home.join(".gitconfig");
    let saved = std::fs::read_to_string(&gitconfig).or_fail()?;
    let repo: Repo = cx.repo("anon")?;
    repo.write("x.txt", "x\n").or_fail()?;
    repo.commit_all("First").or_fail()?;
    repo.write("y.txt", "y\n").or_fail()?;
    let mark = repo.root.join(".git/hook-ran");
    repo.hook(
        "pre-commit",
        &format!("#!/bin/sh\ntouch '{}'\n", mark.display()),
    )
    .or_fail()?;
    let p = cx.add(&repo, true)?;
    let (_, expect) = cx.expect_for(&p, &["y.txt"])?;
    std::fs::write(
        &gitconfig,
        "[user]\n\tuseConfigOnly = true\n[commit]\n\tgpgsign = false\n",
    )
    .or_fail()?;
    let result = cx.err(
        "git.commit",
        json!({"project": p, "message": "no identity", "runHooks": true, "selection": [{"path": "y.txt"}], "expect": expect}),
        "identity-missing",
    );
    std::fs::write(&gitconfig, saved).or_fail()?;
    if let Some(e) = result? {
        cx.note(format!("what the page is told: {}", e.message));
    }
    cx.check("no hook ran", !mark.exists(), "");
    Ok(())
}
