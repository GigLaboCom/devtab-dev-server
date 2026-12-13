//! The git writes (§6, gate З6) with the companion's own git, on the fixture repository in a throwaway folder: the
//! environment hooks see (only the list of §6.3, descriptors 0–2), the temporary index in the supervisor's folder,
//! committing whole files and chosen hunks while the person's index keeps what they staged, CRLF, no newline at
//! the end and shifted hunks (probe K1 again), hooks that pass, fail, need a missing tool or hang (probe K2 again),
//! `runHooks: false`, identity, signing, locks, stale selections, undo, rollback, view projects, and a repository
//! whose configuration names programs (S12).
//!
//! git here never reads the machine's configuration: every run — the companion's (`Harness::git_isolated`) and
//! the test's own (`common::plain_git`) — has its home folder in the test's folder, no system file and a
//! test identity. The server is the fake one (the hunks are named by the test); the pinned server's part is in
//! `git_hostile.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::unnecessary_wraps,
    clippy::match_same_arms
)] // test code

mod common;
#[allow(unused_imports)]
use common::Canonical as _;

use common::{Harness, PROJECT, git_ok, plain_git};
use devtab_companion_api::envelope::ServerFrame;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

fn hex(bytes: &[u8]) -> String {
    devtab_server_client::pin::hex(&Sha256::digest(bytes))
}

/// What the page would have shown for `path`: the text hash, or the bytes hash of a binary file, or nothing.
fn expect_file(root: &Path, path: &str) -> Value {
    match std::fs::read(root.join(path)) {
        Ok(bytes) if bytes.iter().take(8192).any(|&b| b == 0) => {
            json!({"path": path, "diskHash": null, "diskBytesHash": hex(&bytes)})
        }
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
            json!({"path": path, "diskHash": hex(text.as_bytes())})
        }
        Err(_) => json!({"path": path, "diskHash": null}),
    }
}

fn head(root: &Path) -> Option<String> {
    let out = plain_git(root, &["rev-parse", "--verify", "-q", "HEAD"]);
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// `git.commit` of `selection` with `expect` taken from the disk now.
fn commit_params(h: &Harness, message: &str, selection: Value, run_hooks: bool) -> Value {
    let files: Vec<Value> = selection
        .as_array()
        .unwrap()
        .iter()
        .map(|s| expect_file(&h.root, s["path"].as_str().unwrap()))
        .collect();
    json!({
        "project": PROJECT,
        "message": message,
        "selection": selection,
        "runHooks": run_hooks,
        "expect": {"headSha": head(&h.root), "files": files},
    })
}

/// The fixture's three hunks of `src/app.txt`, as the server gives them: line 03 and line 15 changed, line 31 added.
fn app_hunks(h: &Harness) {
    h.line_hunks(
        "src/app.txt",
        json!([
            {"kind": "modified", "start": 2, "lines": 1, "oldStart": 2, "oldLines": 1, "oldText": ""},
            {"kind": "modified", "start": 14, "lines": 1, "oldStart": 14, "oldLines": 1, "oldText": ""},
            {"kind": "added", "start": 30, "lines": 1, "oldStart": 30, "oldLines": 0, "oldText": ""},
        ]),
    );
}

/// A path as a hook's shell writes it: as it is; on Windows as Git for Windows's shell does (`/d/a/b` for `D:\a\b`).
fn shell_path(path: &Path) -> String {
    let text = path.display().to_string();
    if cfg!(windows) && text.as_bytes().get(1) == Some(&b':') {
        format!(
            "/{}{}",
            text[..1].to_ascii_lowercase(),
            text[2..].replace('\\', "/")
        )
    } else {
        text
    }
}

fn hook(root: &Path, name: &str, body: &str) {
    let path = root.join(".git/hooks").join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    common::set_mode(&path, 0o755);
}

fn no_hooks(root: &Path) {
    for name in [
        "pre-commit",
        "prepare-commit-msg",
        "commit-msg",
        "post-commit",
    ] {
        let _ = std::fs::remove_file(root.join(".git/hooks").join(name));
    }
}

fn mine() -> Harness {
    let h = Harness::mine("gitw");
    h.git_isolated(true);
    no_hooks(&h.root);
    h
}

fn temp_indexes_left(h: &Harness) -> Vec<String> {
    std::fs::read_dir(h.sup.layout.git_run()).map_or_default(|d| {
        d.flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    })
}

#[test]
fn a_hook_sees_only_the_listed_environment_descriptors_0_to_2_and_the_temporary_index() {
    devtabd::sys::close_inherited_on_exec();
    devtabd::sys::set_umask(0o077);
    let h = mine();
    let out = h.dir.path().join("seen");
    std::fs::create_dir_all(&out).unwrap();
    let fds: String = (0..64).map(|n| n.to_string()).collect::<Vec<_>>().join(" ");
    hook(
        &h.root,
        "pre-commit",
        &format!(
            "env > '{o}/env'\n/bin/sh -c 'for n in {fds} 255; do if [ -e /dev/fd/$n ]; then echo $n; fi; done' > '{o}/fds'\n\
             {stat} \"$GIT_INDEX_FILE\" > '{o}/mode'\nprintf '%s' \"$GIT_INDEX_FILE\" > '{o}/index'\n\
             test -t 0 && echo tty > '{o}/stdin' || echo none > '{o}/stdin'
wc -c < /dev/stdin | tr -d ' ' > '{o}/stdin-bytes'",
            o = out.display(),
            stat = common::STAT_MODE
        ),
    );
    let r = h.result(
        "git.commit",
        commit_params(
            &h,
            "Add the new file",
            json!([{"path": "src/new.txt"}]),
            true,
        ),
    );
    assert_eq!(r["hooksSkipped"], json!([]));
    let env = std::fs::read_to_string(out.join("env")).unwrap();
    let names: Vec<&str> = env
        .lines()
        .filter_map(|l| l.split_once('=').map(|(k, _)| k))
        .collect();
    // §6.3, and what git and the shell add themselves; the two test-only variables keep git away from the
    // machine's configuration.
    let listed = [
        "PATH",
        "LANG",
        "LC_CTYPE",
        "GNUPGHOME",
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "TMPDIR",
        "SSH_AUTH_SOCK",
        "GIT_TERMINAL_PROMPT",
        "GIT_EDITOR",
        "GIT_PAGER",
        "SSH_ASKPASS_REQUIRE",
    ];
    // git adds the author and the index to a commit hook's environment; the shell its own; the system's git
    // (/usr/bin/git, the developer tools' launcher) adds the SDK's folders and CoreFoundation's text encoding.
    let by_git_and_shell = [
        "GIT_INDEX_FILE",
        "GIT_PREFIX",
        "GIT_EXEC_PATH",
        "GIT_DIR",
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_AUTHOR_DATE",
        "PWD",
        "SHLVL",
        "OLDPWD",
        "_",
        "__CF_USER_TEXT_ENCODING",
        "SDKROOT",
        "MANPATH",
        "LIBRARY_PATH",
        "CPATH",
    ];
    // Windows: Git for Windows's shell adds its own and the system's two it always passes on, and writes each
    // drive's current folder as `!D:`.
    let by_the_shell_of_windows = [
        "MSYSTEM",
        "TERM",
        "COLORTERM",
        "PLINK_PROTOCOL",
        "SYSTEMROOT",
        "WINDIR",
    ];
    let of_windows = |name: &str| {
        cfg!(windows) && (by_the_shell_of_windows.contains(&name) || name.starts_with('!'))
    };
    let test_only = ["GIT_CONFIG_NOSYSTEM", "GIT_CONFIG_GLOBAL"];
    for name in &names {
        assert!(
            listed.contains(name)
                || by_git_and_shell.contains(name)
                || test_only.contains(name)
                || of_windows(name),
            "a hook saw {name}, which §6.3 does not list:\n{env}"
        );
    }
    for must in [
        "PATH",
        "HOME",
        "USER",
        "GIT_TERMINAL_PROMPT",
        "GIT_EDITOR",
        "GIT_PAGER",
        "SSH_ASKPASS_REQUIRE",
        "GIT_INDEX_FILE",
    ] {
        assert!(names.contains(&must), "{must} missing:\n{env}");
    }
    assert!(!names.contains(&"LC_ALL"), "LC_ALL is not set (§6.3)");
    assert!(
        !names.contains(&"GIT_LITERAL_PATHSPECS"),
        "a hook's own git keeps its pathspecs"
    );
    assert!(env.contains("GIT_TERMINAL_PROMPT=0\n") && env.contains("GIT_EDITOR=:\n"));
    assert!(
        env.contains(&format!("HOME={}\n", shell_path(&h.home()))),
        "{env}"
    );
    // S19. Windows: the shell's `/dev/fd` lists its own descriptors, not handles; there a handle reaches a hook
    // only if git inherited it, and git inherits none but its standard three (`children`).
    #[cfg(unix)]
    {
        let fds = std::fs::read_to_string(out.join("fds")).unwrap();
        assert_eq!(
            fds.split_whitespace().collect::<Vec<_>>(),
            ["0", "1", "2"],
            "S19: {fds}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(out.join("stdin")).unwrap().trim(),
        "none"
    );
    assert_eq!(
        std::fs::read_to_string(out.join("stdin-bytes"))
            .unwrap()
            .trim(),
        "0",
        "a hook's input is empty"
    );
    let index = std::fs::read_to_string(out.join("index")).unwrap();
    assert!(
        Path::new(&index).starts_with(h.sup.layout.git_run()),
        "the temporary index lives in the supervisor's folder: {index}"
    );
    assert!(!index.contains("/.git/"));
    // Windows has no permission bits: the index takes the access list of its folder, private as asserted below.
    #[cfg(unix)]
    assert_eq!(
        std::fs::read_to_string(out.join("mode")).unwrap().trim(),
        "600"
    );
    assert_eq!(devtabd::dirs::mode(&h.sup.layout.git_run()), Some(0o700));
    assert!(
        temp_indexes_left(&h).is_empty(),
        "{:?}",
        temp_indexes_left(&h)
    );
}

#[test]
fn whole_files_and_chosen_hunks_are_committed_and_the_person_s_index_keeps_what_it_staged() {
    let h = mine();
    app_hunks(&h);
    let root = h.root.clone();
    // Staged from a terminal, not checked on the page.
    std::fs::write(
        root.join("docs/readme.md"),
        "# Readme\n\nstaged in a terminal\n",
    )
    .unwrap();
    git_ok(&root, &["add", "docs/readme.md"]);
    let staged_blob = git_ok(&root, &["rev-parse", ":docs/readme.md"]);
    let old_head = head(&root).unwrap();
    let r = h.result(
        "git.commit",
        commit_params(
            &h,
            "Change line 15, drop gone.txt, add new.txt",
            json!([
                {"path": "src/app.txt", "chunks": [1]},
                {"path": "gone.txt"},
                {"path": "src/new.txt"},
            ]),
            true,
        ),
    );
    let sha = r["sha"].as_str().unwrap();
    assert_eq!(head(&root).as_deref(), Some(sha));
    assert_eq!(
        git_ok(&root, &["rev-parse", &format!("{sha}^")]).trim(),
        old_head
    );
    // The commit: only hunk 1 of app.txt, gone.txt removed, new.txt added; readme.md not in it.
    let committed = git_ok(&root, &["show", &format!("{sha}:src/app.txt")]);
    assert!(committed.contains("line 15 changed of the app"));
    assert!(committed.contains("line 03 of the app"), "hunk 0 left out");
    assert!(!committed.contains("line 31"), "hunk 2 left out");
    let files = git_ok(
        &root,
        &["diff-tree", "-r", "--name-status", "--no-commit-id", sha],
    );
    assert_eq!(
        files.lines().collect::<Vec<_>>(),
        ["D\tgone.txt", "M\tsrc/app.txt", "A\tsrc/new.txt"]
    );
    // The person's index: readme.md still staged as they staged it; the committed paths at the new HEAD.
    assert_eq!(
        git_ok(&root, &["rev-parse", ":docs/readme.md"]),
        staged_blob
    );
    let status = git_ok(&root, &["status", "--porcelain", "--untracked-files=no"]);
    assert!(status.contains("M  docs/readme.md"), "{status}");
    assert!(
        status.contains(" M src/app.txt"),
        "the hunks left out stay uncommitted: {status}"
    );
    assert!(
        !status.contains("gone.txt") && !status.contains("new.txt"),
        "{status}"
    );
    assert_eq!(r["indexKept"], json!([]));
    assert_eq!(r["hookChangedCommit"], json!([]));
    assert!(
        std::fs::read_to_string(root.join("src/app.txt"))
            .unwrap()
            .contains("line 31 added"),
        "disk untouched"
    );
    // The message history.
    let m = h.result("git.messages", json!({"project": PROJECT}));
    assert_eq!(
        m["messages"],
        json!(["Change line 15, drop gone.txt, add new.txt"])
    );
    // A checked file staged from a terminal with another version: committed from the disk, its index entry kept.
    std::fs::write(root.join("docs/readme.md"), "# Readme\n\non disk now\n").unwrap();
    let r = h.result(
        "git.commit",
        commit_params(
            &h,
            "Readme from disk",
            json!([{"path": "docs/readme.md"}]),
            true,
        ),
    );
    assert_eq!(r["indexKept"], json!(["docs/readme.md"]));
    assert_eq!(
        git_ok(&root, &["rev-parse", ":docs/readme.md"]),
        staged_blob
    );
    let sha2 = r["sha"].as_str().unwrap();
    assert!(git_ok(&root, &["show", &format!("{sha2}:docs/readme.md")]).contains("on disk now"));
    let m = h.result("git.messages", json!({"project": PROJECT}));
    assert_eq!(m["messages"][0], "Readme from disk");
    // The journal: counts and the id, no paths, no message.
    let journal = h.journal().join("\n");
    assert!(journal.contains("\"method\":\"git.commit\"") && journal.contains(sha2));
    for private in [
        "readme",
        "app.txt",
        "Readme from disk",
        "test@example.invalid",
    ] {
        assert!(!journal.contains(private), "{private} in the journal");
    }
    assert!(temp_indexes_left(&h).is_empty());
}

/// Probe K1 again, through the companion's own git: patches of chosen hunks applied to a temporary index.
#[test]
fn chosen_hunks_apply_with_crlf_without_a_final_newline_and_after_a_hunk_left_out() {
    use devtabd::git::patch::{Range, build};
    use devtabd::git::tempindex::TempIndex;
    let h = mine();
    let root = h.root.clone();
    let lines = |n: usize| -> String {
        (1..=n)
            .map(|i| format!("l{i:02}\n"))
            .collect::<Vec<_>>()
            .concat()
    };
    std::fs::write(root.join("k1.txt"), lines(30)).unwrap();
    std::fs::write(root.join("crlf2.txt"), "a\r\nb\r\nc\r\nd\r\n").unwrap();
    std::fs::write(root.join("nonl.txt"), "one\ntwo").unwrap();
    git_ok(&root, &["add", "k1.txt", "crlf2.txt", "nonl.txt"]);
    git_ok(&root, &["commit", "-q", "-m", "k1"]);
    let head = head(&root).unwrap();
    // Two lines inserted after l02, l15 and l27 replaced.
    let mut disk: Vec<String> = (1..=30).map(|i| format!("l{i:02}\n")).collect();
    disk[26] = "L27\n".into();
    disk[14] = "L15\n".into();
    disk.insert(2, "new b\n".into());
    disk.insert(2, "new a\n".into());
    let disk = disk.concat();
    let hunks = [
        Range {
            old_start: 2,
            old_lines: 0,
            start: 2,
            lines: 2,
        },
        Range {
            old_start: 14,
            old_lines: 1,
            start: 16,
            lines: 1,
        },
        Range {
            old_start: 26,
            old_lines: 1,
            start: 28,
            lines: 1,
        },
    ];
    let (git, _) = h.sup.git_for(&h.sup.project(PROJECT).unwrap()).unwrap();
    let apply =
        |path: &str, old: &[u8], new: &[u8], hunks: &[Range], chosen: &[usize]| -> Vec<u8> {
            let temp = TempIndex::new(&h.sup.layout.git_run()).unwrap();
            temp.read_tree(&git, Some(&head)).unwrap();
            temp.apply(&git, build(path, old, new, hunks, chosen).unwrap())
                .unwrap();
            let entry = temp
                .entries(&git, &[path.to_owned()])
                .unwrap()
                .pop()
                .unwrap();
            devtabd::git::tempindex::blob(&git, &entry.oid).unwrap()
        };
    let old = lines(30);
    let only_second = apply("k1.txt", old.as_bytes(), disk.as_bytes(), &hunks, &[1]);
    assert_eq!(
        String::from_utf8(only_second).unwrap(),
        old.replace("l15\n", "L15\n")
    );
    // The third hunk alone, after two inserted lines were left out: its `+` position is recounted.
    let only_third = apply("k1.txt", old.as_bytes(), disk.as_bytes(), &hunks, &[2]);
    assert_eq!(
        String::from_utf8(only_third).unwrap(),
        old.replace("l27\n", "L27\n")
    );
    // The server's header as it came (`+29`, not recounted) applies too: git finds the place.
    let raw =
        b"diff --git a/k1.txt b/k1.txt\n--- a/k1.txt\n+++ b/k1.txt\n@@ -27 +29 @@\n-l27\n+L27\n"
            .to_vec();
    let temp = TempIndex::new(&h.sup.layout.git_run()).unwrap();
    temp.read_tree(&git, Some(&head)).unwrap();
    temp.apply(&git, raw).unwrap();
    // CRLF: the patch carries \r\n, the index keeps CRLF.
    let crlf = apply(
        "crlf2.txt",
        b"a\r\nb\r\nc\r\nd\r\n",
        b"a\r\nB\r\nc\r\nD\r\n",
        &[
            Range {
                old_start: 1,
                old_lines: 1,
                start: 1,
                lines: 1,
            },
            Range {
                old_start: 3,
                old_lines: 1,
                start: 3,
                lines: 1,
            },
        ],
        &[0],
    );
    assert_eq!(crlf, b"a\r\nB\r\nc\r\nd\r\n");
    // No newline at the end, on either side.
    let nonl = apply(
        "nonl.txt",
        b"one\ntwo",
        b"one\nTWO\nthree",
        &[Range {
            old_start: 1,
            old_lines: 1,
            start: 1,
            lines: 2,
        }],
        &[0],
    );
    assert_eq!(nonl, b"one\nTWO\nthree");
    assert_eq!(temp_indexes_left(&h).len(), 1, "only the one still alive");
    drop(temp);
    assert!(temp_indexes_left(&h).is_empty());
}

#[test]
fn a_crlf_file_and_a_file_without_a_final_newline_commit_by_hunks_through_the_api() {
    let h = mine();
    let root = h.root.clone();
    std::fs::write(root.join("nonl.txt"), "one\ntwo").unwrap();
    git_ok(&root, &["add", "nonl.txt"]);
    git_ok(&root, &["commit", "-q", "-m", "files"]);
    std::fs::write(
        root.join("crlf.txt"),
        "first\r\nSECOND\r\nthird\r\nfourth\r\n",
    )
    .unwrap();
    std::fs::write(root.join("nonl.txt"), "ONE\ntwo\nthree").unwrap();
    h.line_hunks(
        "crlf.txt",
        json!([
            {"kind": "modified", "start": 1, "lines": 1, "oldStart": 1, "oldLines": 1, "oldText": ""},
            {"kind": "added", "start": 3, "lines": 1, "oldStart": 3, "oldLines": 0, "oldText": ""},
        ]),
    );
    h.line_hunks(
        "nonl.txt",
        json!([
            {"kind": "modified", "start": 0, "lines": 1, "oldStart": 0, "oldLines": 1, "oldText": ""},
            {"kind": "modified", "start": 1, "lines": 2, "oldStart": 1, "oldLines": 1, "oldText": ""},
        ]),
    );
    let r = h.result(
        "git.commit",
        commit_params(
            &h,
            "Hunks of CRLF and no newline",
            json!([{"path": "crlf.txt", "chunks": [0]}, {"path": "nonl.txt", "chunks": [1]}]),
            true,
        ),
    );
    let sha = r["sha"].as_str().unwrap();
    let crlf = plain_git(&root, &["cat-file", "blob", &format!("{sha}:crlf.txt")]).stdout;
    assert_eq!(crlf, b"first\r\nSECOND\r\nthird\r\n");
    let nonl = plain_git(&root, &["cat-file", "blob", &format!("{sha}:nonl.txt")]).stdout;
    assert_eq!(nonl, b"one\ntwo\nthree");
}

#[test]
fn hooks_pass_fail_or_cannot_find_a_tool_and_nothing_is_committed_on_failure() {
    let h = mine();
    let root = h.root.clone();
    let before = head(&root);
    let index_before = std::fs::read(root.join(".git/index")).unwrap();
    // Hooks print absolute paths (linters do); the page gets the home folder as `~`, in both its spellings.
    let home = h.sup.layout.home.clone();
    let spellings = [
        home.display().to_string(),
        home.canonical().unwrap().display().to_string(),
    ];
    hook(
        &root,
        "pre-commit",
        &format!(
            "echo 'secret found in {}/work/app/src/new.txt' >&2\nexit 1",
            spellings[1]
        ),
    );
    let e = h.error(
        "git.commit",
        commit_params(&h, "Will fail", json!([{"path": "src/new.txt"}]), true),
    );
    assert_eq!(e.code.as_str(), "hook-failed");
    let data = e.data.unwrap();
    assert_eq!(data["hook"], "pre-commit");
    let output = data["output"].as_str().unwrap();
    assert!(
        output.contains("secret found in ~/work/app/src/new.txt"),
        "{output}"
    );
    assert!(
        spellings.iter().all(|s| !output.contains(s.as_str())),
        "{output}"
    );
    assert_eq!(head(&root), before, "nothing committed");
    assert_eq!(
        std::fs::read(root.join(".git/index")).unwrap(),
        index_before,
        "the index is untouched"
    );
    assert!(temp_indexes_left(&h).is_empty());
    // A hook that needs a program the companion's PATH lacks.
    hook(&root, "pre-commit", "needs-a-tool-here --check");
    let e = h.error(
        "git.commit",
        commit_params(&h, "Will fail", json!([{"path": "src/new.txt"}]), true),
    );
    assert_eq!(e.code.as_str(), "hook-tool-missing", "{e:?}");
    let data = e.data.unwrap();
    assert_eq!(data["tool"], "needs-a-tool-here");
    assert_eq!(data["hook"], "pre-commit");
    assert!(
        data["pathCapturedAt"].is_null(),
        "no capture: the default PATH"
    );
    assert!(e.message.contains("devtab env path-add"));
    // commit-msg fails after pre-commit passed.
    hook(&root, "pre-commit", "exit 0");
    hook(
        &root,
        "commit-msg",
        "grep -q '^feat' \"$1\" || { echo 'message must start with feat' >&2; exit 1; }",
    );
    let e = h.error(
        "git.commit",
        commit_params(&h, "Will fail", json!([{"path": "src/new.txt"}]), true),
    );
    assert_eq!(e.code.as_str(), "hook-failed");
    assert_eq!(e.data.unwrap()["hook"], "commit-msg");
    assert_eq!(head(&root), before);
    // Both pass.
    let r = h.result(
        "git.commit",
        commit_params(
            &h,
            "feat: add new.txt",
            json!([{"path": "src/new.txt"}]),
            true,
        ),
    );
    assert_ne!(head(&root), before);
    assert_eq!(r["sha"].as_str(), head(&root).as_deref());
    // The output of the hooks was streamed (the call's stream frames).
    hook(
        &root,
        "pre-commit",
        &format!(
            "echo 'checking with the linter in {}/work/app'",
            spellings[0]
        ),
    );
    std::fs::write(root.join("src/more.txt"), "more\n").unwrap();
    let params = commit_params(&h, "feat: more", json!([{"path": "src/more.txt"}]), true);
    h.send(json!({"type": "call", "id": 9001, "method": "git.commit", "params": params}));
    let mut streamed = String::new();
    loop {
        match h.recv() {
            ServerFrame::Stream { id: 9001, data, .. } => {
                streamed.push_str(data["text"].as_str().unwrap());
            }
            ServerFrame::Result { id: 9001, .. } => break,
            ServerFrame::Error {
                id: Some(9001),
                error,
            } => panic!("{error:?}"),
            _ => {}
        }
    }
    assert!(
        streamed.contains("checking with the linter in ~/work/app"),
        "{streamed}"
    );
    assert!(
        spellings.iter().all(|s| !streamed.contains(s.as_str())),
        "{streamed}"
    );
}

#[test]
fn a_hook_finds_a_tool_on_the_captured_path_and_the_doctor_says_what_is_missing() {
    let h = Harness::mine_with("gitw-tools", |_| {});
    h.git_isolated(true);
    no_hooks(&h.root);
    let tools = h.dir.path().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    hook(&h.root, "pre-commit", "faketool --lint");
    // No capture yet: the doctor runs the hook and names the missing program.
    let answer = h.admin_no_tty(
        devtab_companion_api::admin::AdminRequest::DoctorCommit {
            project: PROJECT.into(),
        },
        None,
    );
    let devtab_companion_api::admin::AdminResponse::Ok { result } = answer else {
        panic!("{answer:?}")
    };
    assert_eq!(result["ran"], true);
    assert_eq!(result["toolMissing"], "faketool");
    assert_ne!(result["exitCode"], 0);
    assert!(
        result["hooks"]
            .as_array()
            .unwrap()
            .contains(&json!("pre-commit"))
    );
    assert!(result["names"].as_array().unwrap().contains(&json!("PATH")));
    // A captured PATH with the tool on it.
    let tool = tools.join("faketool");
    std::fs::write(&tool, "#!/bin/sh\necho faketool ran\n").unwrap();
    common::set_mode(&tool, 0o755);
    devtabd::state::lock(&h.sup.config).env = Some(devtabd::config::CapturedEnv {
        captured_ms: 1_700_000_000_000,
        path: vec![
            tools.to_string_lossy().into_owned(),
            "/usr/bin".into(),
            "/bin".into(),
        ],
        vars: [("LANG".to_owned(), "en_US.UTF-8".to_owned())].into(),
        git: Some("/usr/bin/git".into()),
    });
    let devtab_companion_api::admin::AdminResponse::Ok { result } = h.admin_no_tty(
        devtab_companion_api::admin::AdminRequest::DoctorCommit {
            project: PROJECT.into(),
        },
        None,
    ) else {
        panic!()
    };
    assert_eq!(result["exitCode"], 0, "{result}");
    assert!(result["output"].as_str().unwrap().contains("faketool ran"));
    let r = h.result(
        "git.commit",
        commit_params(&h, "With the tool", json!([{"path": "src/new.txt"}]), true),
    );
    assert!(r["sha"].is_string());
    // A view project: the doctor runs nothing.
    let view = Harness::new("gitw-doctor-view");
    view.git_isolated(true);
    let answer = view.admin_no_tty(
        devtab_companion_api::admin::AdminRequest::DoctorCommit {
            project: PROJECT.into(),
        },
        None,
    );
    assert_eq!(view.admin_code(&answer), "refused");
}

#[test]
fn run_hooks_false_skips_pre_commit_and_commit_msg_only_and_the_journal_says_so() {
    let h = mine();
    let root = h.root.clone();
    let marks = h.dir.path().join("marks");
    std::fs::create_dir_all(&marks).unwrap();
    for name in [
        "pre-commit",
        "prepare-commit-msg",
        "commit-msg",
        "post-commit",
    ] {
        hook(&root, name, &format!("touch '{}/{name}'", marks.display()));
    }
    let r = h.result(
        "git.commit",
        commit_params(&h, "Without hooks", json!([{"path": "src/new.txt"}]), false),
    );
    assert_eq!(r["hooksSkipped"], json!(["pre-commit", "commit-msg"]));
    let ran: Vec<bool> = [
        "pre-commit",
        "prepare-commit-msg",
        "commit-msg",
        "post-commit",
    ]
    .iter()
    .map(|n| marks.join(n).exists())
    .collect();
    assert_eq!(
        ran,
        [false, true, false, true],
        "--no-verify skips only pre-commit and commit-msg"
    );
    let line = h
        .journal()
        .into_iter()
        .rfind(|l| l.contains("\"git.commit\""))
        .unwrap();
    assert!(
        line.contains("\"runHooks\":false") && line.contains("\"hooksSkipped\":true"),
        "{line}"
    );
    // With hooks: all four run, and the journal says so.
    for n in [
        "pre-commit",
        "prepare-commit-msg",
        "commit-msg",
        "post-commit",
    ] {
        let _ = std::fs::remove_file(marks.join(n));
    }
    std::fs::write(root.join("src/more.txt"), "more\n").unwrap();
    let r = h.result(
        "git.commit",
        commit_params(&h, "With hooks", json!([{"path": "src/more.txt"}]), true),
    );
    assert_eq!(r["hooksSkipped"], json!([]));
    assert!(
        [
            "pre-commit",
            "prepare-commit-msg",
            "commit-msg",
            "post-commit"
        ]
        .iter()
        .all(|n| marks.join(n).exists())
    );
    let line = h
        .journal()
        .into_iter()
        .rfind(|l| l.contains("\"git.commit\""))
        .unwrap();
    assert!(
        line.contains("\"runHooks\":true") && line.contains("\"hooksSkipped\":false"),
        "{line}"
    );
}

fn alive(pid: &str) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
fn a_hook_that_hangs_is_stopped_at_the_limit_leaving_no_lock_and_no_process() {
    let h = Harness::mine_with("gitw-hang", |c| c.limits.commit_timeout_ms = 2000);
    h.git_isolated(true);
    no_hooks(&h.root);
    let root = h.root.clone();
    let pids = h.dir.path().join("pids");
    std::fs::create_dir_all(&pids).unwrap();
    hook(
        &root,
        "pre-commit",
        &format!(
            "echo $$ > '{p}/hook'\nsleep 600 &\necho $! > '{p}/sleep'\nwait",
            p = pids.display()
        ),
    );
    let before = head(&root);
    // The limit is on the supervisor's clock: it runs out when the test moves the time on, once the hook runs —
    // however long the machine took to start it.
    let params = commit_params(&h, "Hangs", json!([{"path": "src/new.txt"}]), true);
    h.send(json!({"type": "call", "id": 7002, "method": "git.commit", "params": params}));
    common::wait_until("the hook did not start", || pids.join("sleep").exists());
    h.clock.advance(2000);
    let e = loop {
        match h.recv() {
            ServerFrame::Error {
                id: Some(7002),
                error,
            } => break error,
            ServerFrame::Result { id: 7002, .. } => panic!("committed"),
            _ => {}
        }
    };
    assert_eq!(e.code.as_str(), "hook-timeout", "{e:?}");
    assert_eq!(e.data.unwrap()["afterMs"], 2000);
    assert!(!root.join(".git/index.lock").exists(), "no index.lock left");
    assert!(!root.join(".git/refs/heads/main.lock").exists());
    for p in ["hook", "sleep"] {
        let pid = std::fs::read_to_string(pids.join(p)).unwrap();
        assert!(!alive(&pid), "the {p} process is still there");
    }
    assert_eq!(head(&root), before);
    assert!(temp_indexes_left(&h).is_empty());
    // The next commit goes through.
    no_hooks(&root);
    let r = h.result(
        "git.commit",
        commit_params(&h, "After the hang", json!([{"path": "src/new.txt"}]), true),
    );
    assert!(r["sha"].is_string());
}

#[test]
fn cancel_stops_a_commit_and_its_hook() {
    let h = mine();
    let root = h.root.clone();
    let pids = h.dir.path().join("pids");
    std::fs::create_dir_all(&pids).unwrap();
    hook(
        &root,
        "pre-commit",
        &format!(
            "sleep 600 &\necho $! > '{p}/sleep'\nwait",
            p = pids.display()
        ),
    );
    let params = commit_params(&h, "Cancelled", json!([{"path": "src/new.txt"}]), true);
    h.send(json!({"type": "call", "id": 7001, "method": "git.commit", "params": params}));
    common::wait_until("the hook did not start", || pids.join("sleep").exists());
    h.send(json!({"type": "cancel", "id": 7001}));
    let error = loop {
        match h.recv() {
            ServerFrame::Error {
                id: Some(7001),
                error,
            } => break error,
            ServerFrame::Result { id: 7001, .. } => panic!("committed"),
            _ => {}
        }
    };
    assert_eq!(error.code.as_str(), "cancelled");
    assert!(!alive(
        &std::fs::read_to_string(pids.join("sleep")).unwrap()
    ));
    assert!(!root.join(".git/index.lock").exists());
}

#[test]
fn identity_missing_is_told_before_any_hook_without_git_s_text() {
    let h = Harness::mine("gitw-ident");
    h.git_isolated(false);
    no_hooks(&h.root);
    let mark = h.dir.path().join("ran");
    hook(
        &h.root,
        "pre-commit",
        &format!("touch '{}'", mark.display()),
    );
    let e = h.error(
        "git.commit",
        commit_params(&h, "No identity", json!([{"path": "src/new.txt"}]), true),
    );
    assert_eq!(e.code.as_str(), "identity-missing");
    assert!(e.data.is_none());
    assert!(e.message.contains("git config --global user.email"));
    assert!(!e.message.contains('@') || e.message.contains("you@example.com"));
    assert!(!mark.exists(), "no hook ran");
    let journal = h.journal().join("\n");
    assert!(journal.contains("identity-missing") && !journal.contains("(none)"));
}

#[test]
fn signing_that_fails_is_signing_failed_and_commits_nothing() {
    let h = mine();
    let root = h.root.clone();
    let gpg = h.dir.path().join("fake-gpg");
    std::fs::write(
        &gpg,
        "#!/bin/sh\necho 'fake gpg: no secret key' >&2\nexit 2\n",
    )
    .unwrap();
    common::set_mode(&gpg, 0o755);
    git_ok(&root, &["config", "commit.gpgSign", "true"]);
    git_ok(&root, &["config", "gpg.program", gpg.to_str().unwrap()]);
    git_ok(&root, &["config", "user.signingKey", "TESTKEY"]);
    let before = head(&root);
    let e = h.error(
        "git.commit",
        commit_params(&h, "Signed", json!([{"path": "src/new.txt"}]), true),
    );
    assert_eq!(e.code.as_str(), "signing-failed", "{e:?}");
    assert!(e.data.unwrap()["output"].as_str().unwrap().contains("gpg"));
    assert_eq!(head(&root), before);
    // A signing program that works: the commit is signed with it.
    std::fs::write(
        &gpg,
        "#!/bin/sh\ncat > /dev/null\necho '[GNUPG:] SIG_CREATED ' >&2\nprintf -- '-----BEGIN PGP SIGNATURE-----\\n\\nfake\\n-----END PGP SIGNATURE-----\\n'\n",
    )
    .unwrap();
    let r = h.result(
        "git.commit",
        commit_params(&h, "Signed", json!([{"path": "src/new.txt"}]), true),
    );
    let sha = r["sha"].as_str().unwrap();
    assert!(
        git_ok(&root, &["cat-file", "commit", sha])
            .contains("gpgsig -----BEGIN PGP SIGNATURE-----")
    );
}

/// `gpg.format = ssh`: an ssh signing program that cannot sign (the agent lacks the key) is `signing-failed` with
/// its output, and nothing is committed; one that signs makes a signed commit.
#[test]
fn ssh_signing_that_fails_is_signing_failed_and_commits_nothing() {
    let h = mine();
    let root = h.root.clone();
    let program = h.dir.path().join("fake-ssh-keygen");
    std::fs::write(
        &program,
        "#!/bin/sh\ncat > /dev/null\necho \"Couldn't find key in agent?\" >&2\nexit 255\n",
    )
    .unwrap();
    common::set_mode(&program, 0o755);
    git_ok(&root, &["config", "gpg.format", "ssh"]);
    git_ok(&root, &["config", "commit.gpgSign", "true"]);
    git_ok(
        &root,
        &["config", "gpg.ssh.program", program.to_str().unwrap()],
    );
    git_ok(
        &root,
        &[
            "config",
            "user.signingKey",
            "key::ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeFakeFakeFakeFakeFakeFakeFakeFakeFake",
        ],
    );
    let before = head(&root);
    let e = h.error(
        "git.commit",
        commit_params(
            &h,
            "Signed with ssh",
            json!([{"path": "src/new.txt"}]),
            true,
        ),
    );
    assert_eq!(e.code.as_str(), "signing-failed", "{e:?}");
    assert!(
        e.data.unwrap()["output"]
            .as_str()
            .unwrap()
            .contains("Couldn't find key in agent")
    );
    assert_eq!(head(&root), before, "nothing committed");
}

#[test]
fn locks_of_another_git_and_stale_selections_refuse_and_change_nothing() {
    let h = mine();
    let root = h.root.clone();
    let before = head(&root);
    // A ref's lock of another git: index-locked.
    std::fs::write(root.join(".git/refs/heads/main.lock"), "").unwrap();
    let e = h.error(
        "git.commit",
        commit_params(&h, "Locked", json!([{"path": "src/new.txt"}]), true),
    );
    assert_eq!(e.code.as_str(), "index-locked", "{e:?}");
    assert!(
        root.join(".git/refs/heads/main.lock").exists(),
        "someone else's lock stays"
    );
    std::fs::remove_file(root.join(".git/refs/heads/main.lock")).unwrap();
    assert_eq!(head(&root), before);
    // A file changed since it was shown.
    let params = commit_params(&h, "Stale", json!([{"path": "src/new.txt"}]), true);
    std::fs::write(root.join("src/new.txt"), "changed meanwhile\n").unwrap();
    let e = h.error("git.commit", params);
    assert_eq!(e.code.as_str(), "stale-selection");
    assert_eq!(e.data.unwrap()["paths"], json!(["src/new.txt"]));
    // HEAD moved since it was shown.
    let params = commit_params(&h, "Stale", json!([{"path": "src/new.txt"}]), true);
    git_ok(&root, &["commit", "-q", "--allow-empty", "-m", "elsewhere"]);
    let e = h.error("git.commit", params);
    assert_eq!(e.code.as_str(), "stale-selection");
    assert_eq!(e.data.unwrap()["paths"], json!([]));
    // A binary file: its bytes hash tells a change.
    let params = commit_params(&h, "Binary", json!([{"path": "image.bin"}]), true);
    std::fs::write(root.join("image.bin"), b"BIN\x00changed").unwrap();
    assert_eq!(h.code("git.commit", params), "stale-selection");
    // Refusals of the parameters and of the selection.
    let mut p = commit_params(&h, "x", json!([{"path": "src/new.txt"}]), true);
    p["expect"]["files"] = json!([]);
    assert_eq!(h.code("git.commit", p), "invalid-params");
    assert_eq!(
        h.code(
            "git.commit",
            commit_params(&h, "  ", json!([{"path": "src/new.txt"}]), true)
        ),
        "invalid-params"
    );
    assert_eq!(
        h.code("git.commit", commit_params(&h, "x", json!([]), true)),
        "nothing-selected"
    );
    assert_eq!(
        h.code(
            "git.commit",
            commit_params(&h, "x", json!([{"path": "docs/readme.md"}]), true)
        ),
        "nothing-selected",
        "no change against HEAD"
    );
    for bad in [
        ".git/config",
        "../outside/secret.txt",
        "/etc/hosts",
        "src/../x",
    ] {
        let mut p = commit_params(&h, "x", json!([]), true);
        p["selection"] = json!([{"path": bad}]);
        p["expect"]["files"] = json!([{"path": bad, "diskHash": null}]);
        let code = h.code("git.commit", p);
        assert!(
            ["protected-path", "invalid-path", "outside-project"].contains(&code.as_str()),
            "{bad}: {code}"
        );
    }
    let mut p = commit_params(
        &h,
        "x",
        json!([{"path": "src/new.txt", "chunks": []}]),
        true,
    );
    p["runHooks"] = json!(true);
    assert_eq!(h.code("git.commit", p), "invalid-params");
    for extra in ["author", "amend", "signOff", "noVerify"] {
        let mut p = commit_params(&h, "x", json!([{"path": "src/new.txt"}]), true);
        p[extra] = json!(true);
        assert_eq!(h.code("git.commit", p), "invalid-params", "{extra}");
    }
    // Hunks of a file that is committed whole only.
    h.line_hunks("image.bin", json!([]));
    std::fs::write(root.join("image.bin"), b"BIN\x00again").unwrap();
    let e = h.error(
        "git.commit",
        commit_params(&h, "x", json!([{"path": "image.bin", "chunks": [0]}]), true),
    );
    assert_eq!(e.code.as_str(), "hunks-unsupported");
    assert_eq!(e.data.unwrap()["reason"], "binary");
    assert_eq!(
        head(&root).as_deref(),
        Some(git_ok(&root, &["rev-parse", "HEAD"]).trim())
    );
}

#[test]
fn a_merge_in_progress_is_finished_in_a_terminal() {
    let h = mine();
    let head = head(&h.root).unwrap();
    std::fs::write(h.root.join(".git/MERGE_HEAD"), format!("{head}\n")).unwrap();
    let e = h.error(
        "git.commit",
        commit_params(&h, "x", json!([{"path": "src/new.txt"}]), true),
    );
    assert_eq!(e.code.as_str(), "operation-in-progress");
    assert_eq!(e.data.unwrap()["operation"], "merge");
}

#[test]
fn undo_takes_back_the_last_commit_unless_it_was_pushed_or_is_a_merge_or_the_first() {
    let h = mine();
    let root = h.root.clone();
    std::fs::write(root.join("docs/other.md"), "staged elsewhere\n").unwrap();
    git_ok(&root, &["add", "docs/other.md"]);
    let before = head(&root).unwrap();
    let r = h.result(
        "git.commit",
        commit_params(
            &h,
            "To be undone\n\nwith a body",
            json!([{"path": "src/new.txt"}]),
            true,
        ),
    );
    let sha = r["sha"].as_str().unwrap().to_owned();
    // Moved: another head than the page's.
    let e = h.error(
        "git.undoCommit",
        json!({"project": PROJECT, "headSha": before}),
    );
    assert_eq!(e.code.as_str(), "undo-unavailable");
    assert_eq!(e.data.unwrap()["reason"], "moved");
    let u = h.result(
        "git.undoCommit",
        json!({"project": PROJECT, "headSha": sha}),
    );
    assert_eq!(u["message"], "To be undone\n\nwith a body");
    assert_eq!(u["paths"], json!(["src/new.txt"]));
    assert_eq!(head(&root).as_deref(), Some(before.as_str()));
    let status = git_ok(&root, &["status", "--porcelain"]);
    assert!(
        status.contains("?? src/new.txt"),
        "uncommitted again, not staged: {status}"
    );
    assert!(
        status.contains("A  docs/other.md"),
        "what the person staged stays: {status}"
    );
    assert!(root.join("src/new.txt").exists());
    let line = h
        .journal()
        .into_iter()
        .rfind(|l| l.contains("git.undoCommit"))
        .unwrap();
    assert!(line.contains("\"files\":1"), "{line}");
    // Pushed: a remote branch holds it.
    let r = h.result(
        "git.commit",
        commit_params(&h, "Pushed", json!([{"path": "src/new.txt"}]), true),
    );
    let sha = r["sha"].as_str().unwrap().to_owned();
    git_ok(&root, &["update-ref", "refs/remotes/origin/main", &sha]);
    let e = h.error(
        "git.undoCommit",
        json!({"project": PROJECT, "headSha": sha}),
    );
    assert_eq!(e.data.unwrap()["reason"], "pushed");
    assert_eq!(head(&root).as_deref(), Some(sha.as_str()));
    // A merge.
    git_ok(&root, &["checkout", "-q", "-b", "side", "HEAD~1"]);
    git_ok(&root, &["commit", "-q", "--allow-empty", "-m", "side"]);
    git_ok(&root, &["checkout", "-q", "main"]);
    git_ok(&root, &["merge", "-q", "--no-edit", "--no-ff", "side"]);
    let merge = head(&root).unwrap();
    let e = h.error(
        "git.undoCommit",
        json!({"project": PROJECT, "headSha": merge}),
    );
    assert_eq!(e.data.unwrap()["reason"], "merge");
    // Detached.
    git_ok(&root, &["checkout", "-q", "--detach"]);
    let e = h.error(
        "git.undoCommit",
        json!({"project": PROJECT, "headSha": merge}),
    );
    assert_eq!(e.data.unwrap()["reason"], "detached");
    // The first commit of a repository.
    let fresh = h.dir.path().join("fresh");
    std::fs::create_dir_all(&fresh).unwrap();
    git_ok(&fresh, &["init", "-q", "-b", "main"]);
    git_ok(&fresh, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let mut ctx = h.sup.project(PROJECT).unwrap();
    ctx.root = fresh.canonical().unwrap();
    let (git, _) = h.sup.git_for(&ctx).unwrap();
    let first = head(&fresh).unwrap();
    let e = devtabd::git::undo::undo(&git, &first).unwrap_err();
    assert_eq!(e.data.unwrap()["reason"], "root");
}

/// `git.status.headUndoable` / `headUndoReason` as they are now, then what `git.undoCommit` of HEAD answers: the
/// two must agree — undone when undoable, else the same reason (`not-mine` as the error's code). Returns the
/// reason (`None` when undoable, and then HEAD was undone).
fn status_and_undo_agree(h: &Harness) -> Option<String> {
    let status = h.result("git.status", json!({"project": PROJECT}));
    let undoable = status["headUndoable"].as_bool().unwrap();
    let reason = status["headUndoReason"].as_str().map(str::to_owned);
    assert_eq!(undoable, reason.is_none(), "{status}");
    let Some(head) = head(&h.root) else {
        // No commit: the page has no headSha to send.
        assert_eq!(reason.as_deref(), Some("root"));
        return reason;
    };
    match h.call(
        "git.undoCommit",
        json!({"project": PROJECT, "headSha": head}),
    ) {
        ServerFrame::Result { .. } => {
            assert!(undoable, "undone though the status said {reason:?}");
        }
        ServerFrame::Error { error, .. } => {
            let answered = if error.code.as_str() == "undo-unavailable" {
                error.data.unwrap()["reason"].as_str().unwrap().to_owned()
            } else {
                error.code.as_str().to_owned()
            };
            assert_eq!(
                Some(answered),
                reason,
                "git.status and git.undoCommit disagree"
            );
        }
        other => panic!("{other:?}"),
    }
    reason
}

#[test]
fn git_status_says_beforehand_what_undo_commit_answers() {
    let h = mine();
    let root = h.root.clone();
    // A commit of the page's, not pushed: undoable (and undone).
    let r = h.result(
        "git.commit",
        commit_params(&h, "To undo", json!([{"path": "src/new.txt"}]), true),
    );
    assert_eq!(head(&root).as_deref(), r["sha"].as_str());
    assert_eq!(status_and_undo_agree(&h), None);
    assert!(root.join("src/new.txt").exists());
    // Pushed: a remote branch holds it.
    let r = h.result(
        "git.commit",
        commit_params(&h, "Pushed", json!([{"path": "src/new.txt"}]), true),
    );
    git_ok(
        &root,
        &[
            "update-ref",
            "refs/remotes/origin/main",
            r["sha"].as_str().unwrap(),
        ],
    );
    assert_eq!(status_and_undo_agree(&h).as_deref(), Some("pushed"));
    // A merge.
    git_ok(&root, &["checkout", "-q", "-b", "side", "HEAD~1"]);
    git_ok(&root, &["commit", "-q", "--allow-empty", "-m", "side"]);
    git_ok(&root, &["checkout", "-q", "main"]);
    git_ok(&root, &["merge", "-q", "--no-edit", "--no-ff", "side"]);
    assert_eq!(status_and_undo_agree(&h).as_deref(), Some("merge"));
    // Detached.
    git_ok(&root, &["checkout", "-q", "--detach"]);
    assert_eq!(status_and_undo_agree(&h).as_deref(), Some("detached"));
    // A branch without commits, then its first commit.
    git_ok(&root, &["checkout", "-q", "--orphan", "empty"]);
    assert_eq!(status_and_undo_agree(&h).as_deref(), Some("root"));
    git_ok(&root, &["commit", "-q", "--allow-empty", "-m", "first"]);
    assert_eq!(status_and_undo_agree(&h).as_deref(), Some("root"));
    // An ordinary commit on top of it: undoable again, and undone.
    git_ok(&root, &["commit", "-q", "--allow-empty", "-m", "second"]);
    assert_eq!(status_and_undo_agree(&h), None);
    assert_eq!(git_ok(&root, &["log", "-1", "--format=%s"]).trim(), "first");
    // A view project: `not-mine`, from the status as from the method; nothing changes.
    let view = Harness::new("gitw-undo-view");
    view.git_isolated(true);
    let before = head(&view.root);
    assert_eq!(status_and_undo_agree(&view).as_deref(), Some("not-mine"));
    assert_eq!(head(&view.root), before);
}

#[test]
fn git_hunks_of_a_file_not_in_head_is_new_file_as_the_commit_says() {
    let h = mine();
    let root = h.root.clone();
    app_hunks(&h);
    let tracked = h.result(
        "git.hunks",
        json!({"project": PROJECT, "path": "src/app.txt"}),
    );
    assert_eq!(tracked["chunkable"], true);
    assert_eq!(tracked["reason"], Value::Null);
    // Untracked, and added to the index only: whole files.
    std::fs::write(root.join("src/added.txt"), "one\ntwo\n").unwrap();
    git_ok(&root, &["add", "src/added.txt"]);
    for path in ["src/new.txt", "src/added.txt"] {
        h.line_hunks(
            path,
            json!([
                {"kind": "added", "start": 0, "lines": 1, "oldStart": 0, "oldLines": 0, "oldText": ""},
                {"kind": "added", "start": 1, "lines": 1, "oldStart": 0, "oldLines": 0, "oldText": ""},
            ]),
        );
        let hunks = h.result("git.hunks", json!({"project": PROJECT, "path": path}));
        assert_eq!(hunks["chunkable"], false, "{path}: {hunks}");
        assert_eq!(hunks["reason"], "new-file", "{path}");
        assert_eq!(hunks["hunks"], json!([]), "{path}");
        assert_eq!(hunks["headHash"], Value::Null, "{path}");
        assert_eq!(
            hunks["diskHash"],
            json!(hex(&std::fs::read(root.join(path)).unwrap())),
            "{path}"
        );
        // The commit refuses a choice of its hunks with the same word.
        let e = h.error(
            "git.commit",
            commit_params(&h, "Part", json!([{"path": path, "chunks": [0]}]), false),
        );
        assert_eq!(e.code.as_str(), "hunks-unsupported", "{path}");
        assert_eq!(e.data.unwrap()["reason"], "new-file", "{path}");
    }
}

#[test]
fn rollback_brings_files_back_to_head_through_the_write_policy_with_a_copy_first() {
    let h = mine();
    let root = h.root.clone();
    let head_app = git_ok(&root, &["show", "HEAD:src/app.txt"]);
    let modified = std::fs::read(root.join("src/app.txt")).unwrap();
    // A new file staged from a terminal, and a binary file changed.
    std::fs::write(root.join("added.txt"), "added\n").unwrap();
    git_ok(&root, &["add", "added.txt"]);
    std::fs::write(root.join("image.bin"), b"BIN\x00changed\x00").unwrap();
    let paths = ["src/app.txt", "gone.txt", "added.txt", "image.bin"];
    let files: Vec<Value> = paths.iter().map(|p| expect_file(&root, p)).collect();
    let r = h.result(
        "git.rollback",
        json!({"project": PROJECT, "paths": paths, "deleteAdded": false, "expect": {"files": files}}),
    );
    assert_eq!(r["rolledBack"], json!(paths));
    assert_eq!(r["trashed"], json!([]));
    assert_eq!(
        std::fs::read_to_string(root.join("src/app.txt")).unwrap(),
        head_app
    );
    assert_eq!(
        std::fs::read_to_string(root.join("gone.txt")).unwrap(),
        "This file will be deleted.\n"
    );
    assert_eq!(
        std::fs::read(root.join("image.bin")).unwrap(),
        b"BIN\x00\x01\x02\x03binary\x00\n"
    );
    assert!(root.join("added.txt").exists(), "a new file stays on disk");
    let status = git_ok(&root, &["status", "--porcelain"]);
    for p in ["src/app.txt", "gone.txt", "image.bin"] {
        assert!(!status.contains(p), "{p}: {status}");
    }
    assert!(
        status.contains("?? added.txt"),
        "out of the index: {status}"
    );
    // A copy before each.
    let points = h.sup.snapshots.points(PROJECT);
    let app = points.iter().find(|p| p.path == "src/app.txt").unwrap();
    assert_eq!(app.label, "Before rollback");
    assert_eq!(
        h.sup
            .snapshots
            .content(PROJECT, app.sha256.as_deref().unwrap())
            .unwrap(),
        modified
    );
    assert!(
        points
            .iter()
            .any(|p| p.path == "gone.txt" && p.label == "Before rollback")
    );
    // The journal: counts only.
    let line = h
        .journal()
        .into_iter()
        .rfind(|l| l.contains("git.rollback"))
        .unwrap();
    assert!(
        line.contains("\"files\":4") && !line.contains("app.txt"),
        "{line}"
    );
}

#[test]
fn rollback_refuses_what_the_write_policy_refuses_and_deletes_only_through_the_trash() {
    let h = mine();
    let root = h.root.clone();
    let call = |path: &str, delete_added: bool| {
        h.code(
            "git.rollback",
            json!({"project": PROJECT, "paths": [path], "deleteAdded": delete_added,
                   "expect": {"files": [expect_file(&root, path)]}}),
        )
    };
    // A secret, .git, a symlink, a new file to delete without a Trash.
    std::fs::write(root.join(".env"), "API_TOKEN=changed\n").unwrap();
    assert_eq!(call(".env", false), "secret-file");
    assert_eq!(call(".git/config", false), "protected-path");
    assert_eq!(call("link-in", false), "protected-path");
    assert_eq!(call("src/new.txt", true), "trash-unavailable");
    assert!(root.join("src/new.txt").exists(), "nothing deleted");
    // With a Trash (a scripted one; the real Trash is never used in a test).
    struct MoveTrash(std::path::PathBuf);
    impl devtabd::sys::Trash for MoveTrash {
        fn trash(&self, path: &Path) -> Result<(), devtabd::sys::TrashError> {
            std::fs::rename(path, self.0.join(path.file_name().unwrap()))
                .map_err(|_| devtabd::sys::TrashError::Unavailable)
        }
    }
    let bin = h.dir.path().join("trash");
    std::fs::create_dir_all(&bin).unwrap();
    h.sup
        .set_trash(Some(std::sync::Arc::new(MoveTrash(bin.clone()))));
    let r = h.result(
        "git.rollback",
        json!({"project": PROJECT, "paths": ["src/new.txt"], "deleteAdded": true,
               "expect": {"files": [expect_file(&root, "src/new.txt")]}}),
    );
    assert_eq!(r["trashed"], json!(["src/new.txt"]));
    assert!(bin.join("new.txt").exists() && !root.join("src/new.txt").exists());
    // A deleted file whose restoring would run a filter of the repository.
    std::fs::write(root.join(".gitattributes"), "*.txt filter=x\n").unwrap();
    git_ok(&root, &["config", "filter.x.smudge", "cat"]);
    assert_eq!(call("gone.txt", false), "protected-path");
    assert!(!root.join("gone.txt").exists());
    std::fs::remove_file(root.join(".gitattributes")).unwrap();
    // A file changed since it was shown.
    let p = json!({"project": PROJECT, "paths": ["src/app.txt"], "deleteAdded": false,
                   "expect": {"files": [expect_file(&root, "src/app.txt")]}});
    std::fs::write(root.join("src/app.txt"), "changed again\n").unwrap();
    assert_eq!(h.code("git.rollback", p), "stale-selection");
    assert_eq!(
        std::fs::read_to_string(root.join("src/app.txt")).unwrap(),
        "changed again\n"
    );
}

/// The companion's copies "Before rollback": (path, group, time, whether the content was kept), by path.
fn rollback_copies(h: &Harness) -> Vec<(String, Option<String>, u64, bool)> {
    let mut copies: Vec<_> = h
        .sup
        .snapshots
        .points(PROJECT)
        .into_iter()
        .filter(|p| p.label == "Before rollback")
        .map(|p| (p.path, p.group, p.time_ms, p.sha256.is_some()))
        .collect();
    copies.sort();
    copies
}

#[test]
fn a_rollback_of_several_files_is_one_group() {
    let h = mine();
    let root = h.root.clone();
    // Two changed files (one binary) and a new one staged from a terminal.
    std::fs::write(root.join("added.txt"), "added\n").unwrap();
    git_ok(&root, &["add", "added.txt"]);
    std::fs::write(root.join("image.bin"), b"BIN\x00changed\x00").unwrap();
    let paths = ["src/app.txt", "image.bin", "added.txt"];
    let files: Vec<Value> = paths.iter().map(|p| expect_file(&root, p)).collect();
    let r = h.result(
        "git.rollback",
        json!({"project": PROJECT, "paths": paths, "deleteAdded": false, "expect": {"files": files}}),
    );
    let time = r["groupTimeMs"].as_u64().unwrap();
    assert_eq!(r["group"], "Before discarding changes");
    let group = Some("Before discarding changes".to_owned());
    assert_eq!(
        rollback_copies(&h),
        [
            ("added.txt".to_owned(), group.clone(), time, true),
            ("image.bin".to_owned(), group.clone(), time, false),
            ("src/app.txt".to_owned(), group, time, true),
        ]
    );
    // The project's history names the group on each of them.
    let history = h.result("history.project", json!({"project": PROJECT}));
    let named: Vec<&Value> = history["points"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["label"] == "Before rollback")
        .collect();
    assert_eq!(named.len(), 3);
    assert!(
        named
            .iter()
            .all(|p| p["group"] == "Before discarding changes" && p["timeMs"] == time),
        "{named:?}"
    );
}

#[test]
fn two_rollbacks_with_the_clock_standing_are_two_groups() {
    let h = mine();
    let root = h.root.clone();
    // Two rollbacks one after the other, the clock standing: two keys.
    let rollback = |path: &str| {
        h.result(
            "git.rollback",
            json!({"project": PROJECT, "paths": [path], "deleteAdded": false,
                   "expect": {"files": [expect_file(&root, path)]}}),
        )
    };
    let first = rollback("src/app.txt");
    let second = rollback("gone.txt");
    assert_eq!(first["group"], second["group"]);
    let (a, b) = (
        first["groupTimeMs"].as_u64().unwrap(),
        second["groupTimeMs"].as_u64().unwrap(),
    );
    assert_eq!(b, a + 1);
    let times: Vec<u64> = rollback_copies(&h).iter().map(|c| c.2).collect();
    assert_eq!(times, [b, a], "gone.txt, then src/app.txt");
}

/// The marks the companion put after its own git operations: (operation, name, sha, branch), oldest first.
fn operation_marks(h: &Harness) -> Vec<(String, String, Option<String>, Option<String>)> {
    h.sup
        .snapshots
        .marks(PROJECT)
        .into_iter()
        .filter(|m| m.kind == "system")
        .map(|m| (m.operation.unwrap_or_default(), m.name, m.sha, m.branch))
        .collect()
}

#[test]
fn the_page_s_commit_and_undo_leave_marks() {
    let h = mine();
    let root = h.root.clone();
    // A commit on main: "Commit <sha7> to main".
    let r = h.result(
        "git.commit",
        commit_params(&h, "Add new.txt", json!([{"path": "src/new.txt"}]), true),
    );
    let sha = r["sha"].as_str().unwrap().to_owned();
    let short = &sha[..7];
    let main = Some("main".to_owned());
    assert_eq!(
        operation_marks(&h),
        [(
            "commit".to_owned(),
            format!("Commit {short} to main"),
            Some(sha.clone()),
            main.clone()
        )]
    );
    // Undone: "Undo commit <sha7>" on the same branch.
    h.result(
        "git.undoCommit",
        json!({"project": PROJECT, "headSha": sha}),
    );
    let marks = operation_marks(&h);
    assert_eq!(marks.len(), 2);
    assert_eq!(
        marks[1],
        (
            "undo-commit".to_owned(),
            format!("Undo commit {short}"),
            Some(sha.clone()),
            main
        )
    );
    // A hook that refuses: nothing committed, no mark.
    hook(&root, "pre-commit", "exit 1");
    assert_eq!(
        h.code(
            "git.commit",
            commit_params(&h, "Refused", json!([{"path": "src/new.txt"}]), true)
        ),
        "hook-failed"
    );
    assert_eq!(operation_marks(&h).len(), 2);
    no_hooks(&root);
    // On a detached HEAD: no branch.
    git_ok(&root, &["checkout", "-q", "--detach"]);
    let r = h.result(
        "git.commit",
        commit_params(&h, "Detached", json!([{"path": "src/new.txt"}]), true),
    );
    let detached = r["sha"].as_str().unwrap().to_owned();
    let last = operation_marks(&h).pop().unwrap();
    assert_eq!(
        last,
        (
            "commit".to_owned(),
            format!("Commit {}", &detached[..7]),
            Some(detached.clone()),
            None
        )
    );
    // The page sees them in the project's history, newest first; the journal names no branch for them.
    let page = h.result(
        "history.project",
        json!({"project": PROJECT, "marks": true}),
    );
    let names: Vec<&str> = page["marks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(
        page["marks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["kind"] == "system")
    );
    assert!(h.journal().iter().all(|l| !l.contains("Commit ")));
}

#[test]
fn a_mark_of_an_operation_is_skipped_at_the_limit_and_the_operation_goes_on() {
    let h = Harness::mine_with("gitw-limit", |c| c.limits.max_marks = 2);
    h.git_isolated(true);
    no_hooks(&h.root);
    for name in ["one", "two"] {
        h.sup
            .snapshots
            .put_mark(
                PROJECT,
                &|id| devtabd::snapshots::marks::StoredMark {
                    id,
                    time_ms: 1,
                    kind: "user".into(),
                    name: name.into(),
                    operation: None,
                    sha: None,
                    branch: None,
                    from: None,
                    remote: None,
                    commits: None,
                },
                2,
            )
            .unwrap();
    }
    let page = h.page(
        7,
        Some("chrome-extension://abcdefghijklmnopabcdefghijklmnop/"),
    );
    page.result("events.subscribe", json!({"project": PROJECT}));
    // The commit is made; its mark is not.
    let r = h.result(
        "git.commit",
        commit_params(&h, "Add new.txt", json!([{"path": "src/new.txt"}]), true),
    );
    assert_eq!(head(&h.root).as_deref(), r["sha"].as_str());
    assert!(operation_marks(&h).is_empty());
    assert_eq!(h.sup.snapshots.marks(PROJECT).len(), 2);
    // The next change of the marks is the first the page hears of: the commit told it nothing.
    let gone = h.sup.snapshots.marks(PROJECT)[0].id.clone();
    h.result(
        "history.deleteMark",
        json!({"project": PROJECT, "mark": gone}),
    );
    let mut heard = Vec::new();
    while let Some(frame) = page.waiting() {
        if let ServerFrame::Event { name, .. } = frame {
            heard.push(name);
        }
    }
    assert_eq!(heard, ["history.changed"]);
}

#[test]
fn an_operation_s_mark_tells_the_subscribed_pages() {
    let h = mine();
    let page = h.page(
        7,
        Some("chrome-extension://abcdefghijklmnopabcdefghijklmnop/"),
    );
    page.result("events.subscribe", json!({"project": PROJECT}));
    h.result(
        "git.commit",
        commit_params(&h, "Add new.txt", json!([{"path": "src/new.txt"}]), true),
    );
    // Told after the answer, without data.
    let told = loop {
        match page.recv() {
            ServerFrame::Event {
                name,
                project,
                data,
                ..
            } if name == "history.changed" => break (project, data),
            ServerFrame::Event { .. } => {}
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(told, (Some(PROJECT.to_owned()), json!({})));
    assert_eq!(operation_marks(&h).len(), 1);
}

#[test]
fn a_view_project_refuses_every_git_write_before_anything_runs() {
    let h = Harness::new("gitw-view");
    h.git_isolated(true);
    let mark = h.dir.path().join("ran");
    hook(
        &h.root,
        "pre-commit",
        &format!("touch '{}'", mark.display()),
    );
    let before = head(&h.root);
    assert_eq!(
        h.code(
            "git.commit",
            commit_params(&h, "x", json!([{"path": "src/new.txt"}]), true)
        ),
        "not-mine"
    );
    assert_eq!(
        h.code(
            "git.rollback",
            json!({"project": PROJECT, "paths": ["src/app.txt"], "deleteAdded": false, "expect": {"files": []}})
        ),
        "not-mine"
    );
    assert_eq!(
        h.code(
            "git.undoCommit",
            json!({"project": PROJECT, "headSha": before})
        ),
        "not-mine"
    );
    assert_eq!(h.code("git.messages", json!({"project": PROJECT})), "ok");
    assert!(!mark.exists());
    assert_eq!(head(&h.root), before);
    assert!(h.server.calls().is_empty(), "{:?}", h.server.calls());
}

#[test]
fn one_git_operation_at_a_time_in_a_project() {
    let h = mine();
    let turn = h.sup.git_turn(PROJECT).unwrap();
    let e = h.error(
        "git.commit",
        commit_params(&h, "x", json!([{"path": "src/new.txt"}]), true),
    );
    assert_eq!(e.code.as_str(), "rate-limited");
    drop(turn);
    assert_eq!(
        h.code(
            "git.commit",
            commit_params(&h, "x", json!([{"path": "src/new.txt"}]), true)
        ),
        "ok"
    );
}

/// S12: a repository whose own configuration names programs for fsmonitor, filters, hooks defined in the config, the
/// external diff, text conversion and signature verification. Outside `add` and the commit itself — the undo, the
/// rollback, the move of the person's index — the companion's git runs none of them. Plain git does (checked first,
/// so the test proves something).
#[test]
fn a_hostile_repository_configuration_runs_nothing_outside_add_and_the_commit() {
    let h = mine();
    let root = h.root.clone();
    let marks = h.dir.path().join("marks");
    std::fs::create_dir_all(&marks).unwrap();
    let program = |name: &str| {
        let p = h.dir.path().join(format!("prog-{name}"));
        std::fs::write(
            &p,
            format!("#!/bin/sh\ntouch '{}/{name}'\ncat\n", marks.display()),
        )
        .unwrap();
        common::set_mode(&p, 0o755);
        // git runs these through its shell, which reads `\` as an escape: `/` on Windows.
        common::slashed(&p)
    };
    for (key, name) in [
        ("core.fsmonitor", "fsmonitor"),
        ("filter.x.clean", "clean"),
        ("filter.x.smudge", "smudge"),
        ("diff.external", "external-diff"),
        ("diff.x.textconv", "textconv"),
        ("gpg.program", "gpg"),
        ("hook.cfg.command", "config-hook"),
    ] {
        git_ok(&root, &["config", key, &program(name)]);
    }
    git_ok(&root, &["config", "hook.cfg.event", "post-index-change"]);
    git_ok(&root, &["config", "log.showSignature", "true"]);
    std::fs::write(root.join(".git/info/attributes"), "*.md filter=x diff=x\n").unwrap();
    let clear = || {
        for e in std::fs::read_dir(&marks).unwrap().flatten() {
            std::fs::remove_file(e.path()).unwrap();
        }
    };
    let ran = || -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&marks)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    };
    // A commit with a forged signature at HEAD.
    let tree = git_ok(&root, &["rev-parse", "HEAD^{tree}"]);
    let parent = git_ok(&root, &["rev-parse", "HEAD"]);
    let forged = format!(
        "tree {}\nparent {}\nauthor A <a@example.invalid> 1767225600 +0000\ncommitter A <a@example.invalid> 1767225600 +0000\n\
         gpgsig -----BEGIN PGP SIGNATURE-----\n \n forged\n -----END PGP SIGNATURE-----\n\nForged\n",
        tree.trim(),
        parent.trim()
    );
    let path = h.dir.path().join("forged");
    std::fs::write(&path, forged).unwrap();
    let sha = git_ok(
        &root,
        &["hash-object", "-t", "commit", "-w", path.to_str().unwrap()],
    );
    git_ok(&root, &["update-ref", "refs/heads/main", sha.trim()]);
    // Plain git runs them: the configuration is hostile indeed.
    clear();
    let _ = plain_git(&root, &["log", "-1"]);
    let _ = plain_git(&root, &["status"]);
    let seen = ran();
    assert!(
        seen.contains(&"gpg".to_owned()) && seen.contains(&"fsmonitor".to_owned()),
        "{seen:?}"
    );
    // The undo of that commit: nothing runs.
    clear();
    let u = h.result(
        "git.undoCommit",
        json!({"project": PROJECT, "headSha": sha.trim()}),
    );
    assert_eq!(u["message"], "Forged");
    assert_eq!(
        ran(),
        Vec::<String>::new(),
        "undo ran a program of the configuration"
    );
    // A commit runs them as a terminal would (fsmonitor, the clean filter on add) — allowed.
    std::fs::write(root.join("docs/readme.md"), "# Readme\n\nchanged\n").unwrap();
    let r = h.result(
        "git.commit",
        commit_params(
            &h,
            "Through the filter",
            json!([{"path": "docs/readme.md"}]),
            true,
        ),
    );
    let new = r["sha"].as_str().unwrap().to_owned();
    // The move of the person's index alone, again: nothing runs.
    clear();
    let (git, _) = h.sup.git_for(&h.sup.project(PROJECT).unwrap()).unwrap();
    devtabd::git::realindex::after_commit(
        &git,
        Some(parent.trim()),
        &new,
        &["docs/readme.md".to_owned()],
    )
    .unwrap();
    assert_eq!(
        ran(),
        Vec::<String>::new(),
        "the index move ran a program of the configuration"
    );
    // A rollback of a changed text file and of a deleted one: nothing runs.
    std::fs::write(root.join("docs/readme.md"), "# Readme\n\nchanged after\n").unwrap();
    clear();
    let r = h.result(
        "git.rollback",
        json!({"project": PROJECT, "paths": ["docs/readme.md", "gone.txt"], "deleteAdded": false,
               "expect": {"files": [expect_file(&root, "docs/readme.md"), expect_file(&root, "gone.txt")]}}),
    );
    assert_eq!(r["rolledBack"], json!(["docs/readme.md", "gone.txt"]));
    assert_eq!(
        ran(),
        Vec::<String>::new(),
        "the rollback ran a program of the configuration"
    );
    // Reading the status and the hunks (the server's restricted git; the fake server here) and the messages: nothing
    // runs — the status's undo check (`headUndoable`) is the companion's git, guarded.
    clear();
    for (m, p) in [
        ("git.status", json!({"project": PROJECT})),
        ("git.messages", json!({"project": PROJECT})),
    ] {
        assert_eq!(h.code(m, p), "ok");
    }
    let status = h.result("git.status", json!({"project": PROJECT}));
    assert_ne!(status["headUndoReason"], "unknown", "the undo check ran");
    assert_eq!(ran(), Vec::<String>::new());
}

/// A hook that formats a file and adds it again (as lint-staged does): the commit holds the hook's version, and the
/// answer names the path in `hookChangedCommit` (the tree after the hooks differs from what was checked) and in
/// `changedAfter` (the file on disk changed while the commit ran).
#[test]
fn what_a_hook_changed_in_the_commit_and_on_disk_is_named() {
    let h = mine();
    hook(
        &h.root,
        "pre-commit",
        "printf 'formatted by the hook\\n' > src/new.txt\ngit add src/new.txt",
    );
    let r = h.result(
        "git.commit",
        commit_params(&h, "Formatted", json!([{"path": "src/new.txt"}]), true),
    );
    assert_eq!(r["hookChangedCommit"], json!(["src/new.txt"]));
    assert_eq!(r["changedAfter"], json!(["src/new.txt"]));
    let sha = r["sha"].as_str().unwrap();
    assert_eq!(
        git_ok(&h.root, &["show", &format!("{sha}:src/new.txt")]),
        "formatted by the hook\n"
    );
}
