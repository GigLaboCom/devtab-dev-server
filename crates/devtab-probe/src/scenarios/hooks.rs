//! `commit-hooks` (Д4): a commit in a repository with real hooks, one run for each tool found on this system —
//! gitleaks, the pre-commit framework, Node under nvm, under mise and on `PATH` (with husky and lint-staged when
//! `--network` allows installing them into the throwaway project). Each run: the companion's `PATH` without the
//! tool (what the page is told, word for word), then `devtab env path-add` as the person would, a clean commit and
//! one the hook refuses. A tool that is not here is skipped by name.

use crate::fixture::{Repo, which};
use crate::redact::sha256_hex;
use crate::scenario::{Cx, Flow, Kind, Meta, OrFail, Scenario, shell_quote};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct CommitHooks;

/// A tool found on this system.
struct Found {
    /// What the run is called in the report.
    label: String,
    /// The folder `devtab env path-add` puts in front of the companion's PATH.
    dir: PathBuf,
    kind: ToolKind,
}

#[derive(Clone, Copy)]
enum ToolKind {
    Gitleaks,
    PreCommit,
    Node,
}

/// The newest `<root>/<version>/bin` that holds `program`.
fn newest_bin(root: &Path, program: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path().join("bin"))
        .filter(|b| b.join(program).is_file())
        .collect();
    dirs.sort();
    dirs.pop()
}

fn find_tools() -> (Vec<Found>, Vec<String>) {
    let mut found = Vec::new();
    let mut missing = Vec::new();
    match which("gitleaks") {
        Some(dir) => found.push(Found {
            label: "gitleaks".into(),
            dir,
            kind: ToolKind::Gitleaks,
        }),
        None => missing.push("gitleaks".to_owned()),
    }
    match which("pre-commit") {
        Some(dir) => found.push(Found {
            label: "pre-commit (Python)".into(),
            dir,
            kind: ToolKind::PreCommit,
        }),
        None => missing.push("pre-commit (Python)".to_owned()),
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let nvm = newest_bin(&home.join(".nvm/versions/node"), "node");
    let mise = newest_bin(&home.join(".local/share/mise/installs/node"), "node");
    match &nvm {
        Some(dir) => found.push(Found {
            label: "Node under nvm".into(),
            dir: dir.clone(),
            kind: ToolKind::Node,
        }),
        None => missing.push("Node under nvm".to_owned()),
    }
    match &mise {
        Some(dir) => found.push(Found {
            label: "Node under mise".into(),
            dir: dir.clone(),
            kind: ToolKind::Node,
        }),
        None => missing.push("Node under mise".to_owned()),
    }
    if let Some(dir) = which("node").filter(|d| {
        Some(d) != nvm.as_ref() && Some(d) != mise.as_ref() && !d.starts_with(home.join(".nvm"))
    }) {
        found.push(Found {
            label: "Node on PATH".into(),
            dir,
            kind: ToolKind::Node,
        });
    }
    (found, missing)
}

/// A token-shaped secret gitleaks recognises, made at run time (no secret-shaped text in the sources).
fn fake_secret() -> String {
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let body = sha256_hex(seed.to_string().as_bytes());
    format!("{}{}_{}", "gh", "p", &body[..36])
}

impl Scenario for CommitHooks {
    fn meta(&self) -> Meta {
        Meta::new(
            "commit-hooks",
            Some("Д4"),
            Kind::Auto,
            "a commit with real hooks for each tool found: gitleaks, pre-commit, Node under nvm / mise (husky + lint-staged with --network); hook-tool-missing word for word",
        )
        .methods(&["git.commit", "git.status"])
        .needs(&["server", "git"])
        .tags(&["git", "hooks"])
        .changes()
    }

    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let (found, missing) = find_tools();
        for m in &missing {
            cx.note(format!("skipped: {m} is not on this system"));
        }
        if found.is_empty() {
            return cx.skip(format!(
                "none of the tools is on this system ({})",
                missing.join(", ")
            ));
        }
        for tool in &found {
            cx.note(format!("— {} ({}) —", tool.label, tool.dir.display()));
            if let Err(stop) = one_tool(cx, tool) {
                match stop {
                    crate::scenario::Stop::Skip(why) => {
                        cx.note(format!("{}: skipped — {why}", tool.label));
                    }
                    crate::scenario::Stop::Fail(why) => {
                        cx.check(format!("{}: the run went through", tool.label), false, why);
                    }
                }
            }
        }
        Ok(())
    }
}

/// Commits `file` with hooks; the exchange's error, if any.
fn commit(cx: &mut Cx, project: &str, file: &str, message: &str) -> Flow<crate::port::Exchange> {
    let (_, expect) = cx.expect_for(project, &[file])?;
    let opts = crate::port::CallOpts {
        timeout: std::time::Duration::from_secs(120),
        cancel_after: None,
    };
    cx.call_with(
        "git.commit",
        json!({"project": project, "message": message, "runHooks": true, "selection": [{"path": file}], "expect": expect}),
        opts,
    )
}

fn set_up(cx: &mut Cx, tool: &Found, repo: &Repo) -> Flow<bool> {
    match tool.kind {
        ToolKind::Gitleaks => {
            repo.hook(
                "pre-commit",
                "#!/bin/sh\nif gitleaks git --help >/dev/null 2>&1; then\n  exec gitleaks git --pre-commit --staged --no-banner --redact\nfi\nexec gitleaks protect --staged --no-banner --redact\n",
            )
            .or_fail()?;
        }
        ToolKind::PreCommit => {
            repo.write(
                ".pre-commit-config.yaml",
                "repos:\n- repo: local\n  hooks:\n  - id: no-forbidden\n    name: no FORBIDDEN\n    entry: FORBIDDEN\n    language: pygrep\n    files: \\.txt$\n",
            )
            .or_fail()?;
            repo.commit_all("pre-commit configuration").or_fail()?;
            let out = crate::target::run(
                std::process::Command::new(tool.dir.join("pre-commit"))
                    .arg("install")
                    .current_dir(&repo.root)
                    .env("HOME", cx.target.home.clone())
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .env("GIT_CONFIG_NOSYSTEM", "1"),
            );
            cx.record_command(
                "pre-commit install",
                &out,
                crate::scenario::StepStatus::Info,
            );
            if out.code != 0 {
                return cx.fail("pre-commit install failed");
            }
        }
        ToolKind::Node => {
            repo.write(
                "scripts/check.js",
                "const fs = require('fs');\nconst bad = process.argv.slice(2).filter(f => fs.readFileSync(f, 'utf8').includes('FORBIDDEN'));\nif (bad.length) { console.error('FORBIDDEN in ' + bad.join(', ')); process.exit(1); }\n",
            )
            .or_fail()?;
            if cx.opts.network && which_in(&tool.dir, "npm") {
                return husky(cx, tool, repo);
            }
            // husky's layout without its package: core.hooksPath and a hook in .husky/ that needs node.
            repo.write(
                ".husky/pre-commit",
                "#!/usr/bin/env sh\nnode scripts/check.js $(git diff --cached --name-only --diff-filter=ACM -- '*.txt')\n",
            )
            .or_fail()?;
            crate::fixture::set_executable(&repo.root.join(".husky/pre-commit"), true).or_fail()?;
            repo.git(&["config", "core.hooksPath", ".husky"])
                .or_fail()?;
            repo.commit_all("husky-style hook").or_fail()?;
            cx.note("husky's layout by hand (core.hooksPath .husky, a hook that runs node); real husky and lint-staged need --network");
        }
    }
    Ok(true)
}

fn which_in(dir: &Path, program: &str) -> bool {
    dir.join(program).is_file()
}

/// husky and lint-staged for real: installed from the public registry into the throwaway project, with the
/// isolated home's npm configuration (never the person's `~/.npmrc`).
fn husky(cx: &mut Cx, tool: &Found, repo: &Repo) -> Flow<bool> {
    repo.write(
        "package.json",
        "{\n  \"name\": \"probe-hooks\",\n  \"private\": true,\n  \"lint-staged\": { \"*.txt\": \"node scripts/check.js\" }\n}\n",
    )
    .or_fail()?;
    let npm_home = cx.target.work.join("npm-home");
    std::fs::create_dir_all(&npm_home).or_fail()?;
    let path = format!("{}:/usr/bin:/bin", tool.dir.display());
    let run = |cx: &mut Cx, program: &str, args: &[&str]| {
        let out = crate::target::run(
            std::process::Command::new(tool.dir.join(program))
                .args(args)
                .current_dir(&repo.root)
                .env("HOME", &npm_home)
                .env("PATH", &path)
                .env("npm_config_registry", "https://registry.npmjs.org/")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1"),
        );
        cx.record_command(
            &format!("{program} {}", args.join(" ")),
            &out,
            crate::scenario::StepStatus::Info,
        );
        out.code == 0
    };
    if !run(
        cx,
        "npm",
        &[
            "install",
            "--no-audit",
            "--no-fund",
            "--save-exact",
            "husky@9.1.7",
            "lint-staged@15.2.10",
        ],
    ) {
        return cx.skip("npm install of husky and lint-staged failed (network?)");
    }
    if !run(cx, "npx", &["--no-install", "husky", "init"]) {
        return cx.fail("husky init failed");
    }
    repo.write(".husky/pre-commit", "npx --no-install lint-staged\n")
        .or_fail()?;
    repo.write(".gitignore", "node_modules/\n").or_fail()?;
    repo.commit_all("husky and lint-staged").or_fail()?;
    Ok(true)
}

#[allow(clippy::too_many_lines)] // a tool's run, in its order
fn one_tool(cx: &mut Cx, tool: &Found) -> Flow<()> {
    let repo = cx.repo("hooks")?;
    repo.write("notes.txt", "clean\n").or_fail()?;
    repo.commit_all("First").or_fail()?;
    set_up(cx, tool, &repo)?;
    let p = cx.add(&repo, true)?;

    // 1. The companion's PATH without the tool.
    repo.write("notes.txt", "clean, changed\n").or_fail()?;
    let ex = commit(cx, &p, "notes.txt", "Probe: without the tool on PATH")?;
    match ex.error() {
        Some(e) if e.code.as_str() == "hook-tool-missing" => {
            let data = e.data.clone().unwrap_or(Value::Null);
            cx.check(
                format!(
                    "{}: without it on the companion's PATH, hook-tool-missing",
                    tool.label
                ),
                true,
                format!("tool {}", data["tool"]),
            );
            cx.note(format!(
                "what the page is told, word for word: {}",
                e.message
            ));
            cx.note(format!("pathCapturedAt {}", data["pathCapturedAt"]));
        }
        Some(e) => {
            cx.check(
                format!(
                    "{}: without it on the companion's PATH, hook-tool-missing",
                    tool.label
                ),
                false,
                format!(
                    "{} — {}; output {}",
                    e.code.as_str(),
                    e.message,
                    e.data.clone().unwrap_or(Value::Null)["output"]
                ),
            );
        }
        None => cx.note(format!(
            "{}: the commit passed without path-add (the tool is on the captured PATH)",
            tool.label
        )),
    }

    // 2. The person adds the tool's folder for this project.
    let dir = tool.dir.to_string_lossy().into_owned();
    let undo = format!(
        "cd {} && devtab env path-add --project . --remove {}",
        shell_quote(&repo.root.to_string_lossy()),
        shell_quote(&dir)
    );
    cx.person(
        &["env", "path-add", "--project", ".", &dir],
        &repo.root,
        Some(undo),
    )?;
    if ex.result().is_none() {
        let ex = commit(
            cx,
            &p,
            "notes.txt",
            "Probe: a clean commit through the hook",
        )?;
        cx.check(
            format!(
                "{}: with path-add, a clean commit passes the hook",
                tool.label
            ),
            ex.result().is_some(),
            ex.summary(),
        );
        if let Some(e) = ex.error() {
            cx.note(format!(
                "output: {}",
                e.data.clone().unwrap_or(Value::Null)["output"]
            ));
        }
    }

    // 3. What the hook refuses.
    let bad = match tool.kind {
        ToolKind::Gitleaks => format!("token = \"{}\"\n", fake_secret()),
        ToolKind::PreCommit | ToolKind::Node => "FORBIDDEN text\n".to_owned(),
    };
    repo.write("notes.txt", bad).or_fail()?;
    let before = repo.head().or_fail()?;
    let ex = commit(cx, &p, "notes.txt", "Probe: what the hook refuses")?;
    let failed = ex.error_code() == Some("hook-failed");
    cx.check(
        format!("{}: the hook refuses — hook-failed", tool.label),
        failed,
        ex.summary(),
    );
    if let Some(e) = ex.error() {
        let data = e.data.clone().unwrap_or(Value::Null);
        cx.note(format!("hook {}, exit {}", data["hook"], data["exitCode"]));
    }
    cx.check(
        format!("{}: nothing was committed", tool.label),
        repo.head().or_fail()? == before,
        "",
    );
    if cx.target.is_isolated() {
        cx.devtab(
            &["env", "path-add", "--project", ".", "--remove", &dir],
            &repo.root,
        );
    }
    Ok(())
}
