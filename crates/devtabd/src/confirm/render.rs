//! What the person reads in a confirmation (§3.3, S13, S12) — the same content for the companion's window and the
//! terminal:
//! - where the request comes from (the page or the command line) and what it is for;
//! - the canonical path with `~` for the home folder; a path with control, invisible or bidirectional characters
//!   is refused rather than shown; a long path is shortened in the middle; the last segment and the trusted
//!   folder's name on lines of their own;
//! - "inside the project …" when the root lies inside another added project (S5);
//! - the branch and every other string from the repository with invisible characters escaped;
//! - the hooks, and the keys of the repository's own config that name programs (S12);
//! - what the new class lets the page do, in one sentence.
//!
//! The texts are working texts; their final wording is the owner's.

use super::{Asked, Origin};
use crate::policy::fold::is_deceptive;
use std::fmt::Write as _;
use std::path::Path;

/// The content of one confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub title: String,
    pub lines: Vec<String>,
    /// What the person types on a terminal to confirm: the folder's last segment.
    pub answer: String,
}

/// Why a confirmation is not shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotShown(pub &'static str);

/// What a confirmation is about.
#[derive(Debug, Clone, Default)]
pub struct Subject {
    /// The folder, `~`-shortened (`Layout::display` of the canonical path).
    pub display_path: String,
    /// The trusted folder it lies in, by name.
    pub location_name: Option<String>,
    /// The added project it lies inside (`~`-shortened root).
    pub nested_in: Option<String>,
    /// Facts read from the repository, when it is one.
    pub git: Option<GitFacts>,
    /// For a request to trust a parent folder: the folder offered, `~`-shortened.
    pub offer_trust_parent: Option<String>,
    /// The login shell, for a capture.
    pub shell: Option<String>,
}

/// What the supervisor reads from a repository for the person (its own reading of files, git is never run).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitFacts {
    pub branch: Option<String>,
    pub worktree: bool,
    pub hooks: Vec<String>,
    /// Keys of the repository's config that name programs.
    pub programs: Vec<String>,
}

/// The longest path shown whole.
const MAX_PATH_CHARS: usize = 64;

/// A path for a person: refused with control or invisible characters, shortened in the middle when long.
pub fn show_path(path: &str) -> Result<String, NotShown> {
    if path.chars().any(is_deceptive) {
        return Err(NotShown(
            "the path has control, invisible or bidirectional characters",
        ));
    }
    let n = path.chars().count();
    if n <= MAX_PATH_CHARS {
        return Ok(path.to_owned());
    }
    let head = 24;
    let tail = MAX_PATH_CHARS - head - 1;
    let start: String = path.chars().take(head).collect();
    let end: String = path.chars().skip(n - tail).collect();
    Ok(format!("{start}…{end}"))
}

/// A string from a repository, invisible characters escaped (`\u{202e}`), at most 80 characters.
pub fn escape(text: &str) -> String {
    let short: String = text.chars().take(80).collect();
    let mut out = escape_all(&short);
    if text.chars().count() > 80 {
        out.push('…');
    }
    out
}

/// The whole string with control, invisible and bidirectional characters escaped (`\u{202e}`): what the terminal
/// shows of a remote's address the window refuses to show (`devtab push-allow`).
pub fn escape_all(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if is_deceptive(c) {
            let _ = write!(out, "\\u{{{:04x}}}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out
}

/// Builds the content of a confirmation.
#[allow(clippy::too_many_lines)]
pub fn prompt(origin: Origin, asked: Asked, subject: &Subject) -> Result<Prompt, NotShown> {
    let path = show_path(&subject.display_path)?;
    // On Windows a path outside the home folder is shown with `\`.
    let last = subject
        .display_path
        .rsplit(|c| c == '/' || (cfg!(windows) && c == '\\'))
        .next()
        .unwrap_or_default()
        .to_owned();
    let from = match origin {
        Origin::Browser => "The extension's Projects page asks",
        Origin::Terminal => "The command line asks",
        Origin::Link => "A link — from a web page, a message or another program — asks",
    };
    if asked == Asked::Push {
        return Err(NotShown("a push is shown by push_prompt"));
    }
    if asked == Asked::ShortenHistory {
        return Err(NotShown("a shorter term is shown by shorten_prompt"));
    }
    if asked == Asked::OpenLink {
        if last.is_empty() {
            return Err(NotShown("the file has no name"));
        }
        return Ok(Prompt {
            title: "Open a file from a link?".into(),
            lines: vec![
                format!("{from} to show a file on the DevTab.Dev page."),
                format!("  File:           {path}"),
                format!("  Name:           {last}"),
                "Read-only: the page can read this file and show it, and change nothing. Choose Cancel unless you \
                 just opened this link yourself."
                    .into(),
            ],
            answer: last,
        });
    }
    let (title, action) = match asked {
        Asked::OpenLink | Asked::Push | Asked::ShortenHistory => unreachable!("answered above"),
        Asked::AddProject => ("Add a project?", "to add a project"),
        Asked::MakeWritable => ("Make a project writable?", "to make a project writable"),
        Asked::TrustFolder => ("Trust a folder?", "to trust a folder"),
        Asked::CaptureEnv => (
            "Capture the environment?",
            "to capture your login shell's environment",
        ),
        Asked::ChangeEnv => (
            "Change the environment of a project's hooks?",
            "to change the environment git and the hooks of a project run with",
        ),
        Asked::PurgeHistory => (
            "Delete a project's local history?",
            "to delete the local history of a project",
        ),
    };
    let mut lines = vec![format!("{from} {action}.")];
    if asked == Asked::CaptureEnv {
        lines.push(format!(
            "Runs {} once, in your home folder, and keeps only PATH, LANG, LC_CTYPE and GNUPGHOME for git hooks; \
             everything else it prints is dropped.",
            escape(subject.shell.as_deref().unwrap_or("your login shell"))
        ));
        return Ok(Prompt {
            title: title.into(),
            lines,
            answer: "capture".into(),
        });
    }
    lines.push(format!("  Folder:         {path}"));
    lines.push(format!("  Name:           {last}"));
    if let Some(name) = &subject.location_name {
        lines.push(format!("  Trusted folder: {}", escape(name)));
    }
    if let Some(outer) = &subject.nested_in {
        lines.push(format!("  Inside the project {}", show_path(outer)?));
    }
    if let Some(git) = &subject.git {
        if git.worktree {
            lines.push("  A worktree: its .git is a file".into());
        }
        if let Some(branch) = &git.branch {
            lines.push(format!("  Branch:         {}", escape(branch)));
        }
        if !git.hooks.is_empty() {
            lines.push(format!("  Hooks:          {}", git.hooks.join(", ")));
        }
        if !git.programs.is_empty() {
            lines.push(format!(
                "  This repository's config names programs: {}",
                git.programs.join(", ")
            ));
        }
    }
    lines.push(match asked {
        Asked::AddProject => {
            "Read-only (\"view\"): the page can read every file here, secrets such as .env included, and change \
             nothing."
                .to_owned()
        }
        Asked::MakeWritable => {
            "Writable (\"mine\"): the page can change, create and rename files here — files that run code too \
             (hooks, .envrc, package.json); only .git and secrets stay closed, and a copy of each file is kept before \
             it is written. The page can also commit here: a commit runs this repository's hooks with the \
             environment captured from your login shell. Pushing to a remote needs your permission once per \
             remote."
                .to_owned()
        }
        Asked::TrustFolder => {
            "Every project you or the page add inside this folder becomes writable (\"mine\") without asking."
                .to_owned()
        }
        Asked::ChangeEnv => {
            "When this project commits, git and its hooks run with what you add here: a folder in front of PATH, or \
             a variable with its value."
                .to_owned()
        }
        Asked::PurgeHistory => {
            "Every earlier version the companion and its server kept of this project's files is deleted, the copies \
             kept before the page's writes too; it cannot be undone. The files themselves and their git history are \
             not touched."
                .to_owned()
        }
        Asked::CaptureEnv | Asked::OpenLink | Asked::Push | Asked::ShortenHistory => String::new(),
    });
    if let Some(parent) = &subject.offer_trust_parent {
        lines.push(format!(
            "  [ ] Trust all projects in {} (not ticked)",
            show_path(parent)?
        ));
    }
    if last.is_empty() {
        return Err(NotShown("the folder has no name"));
    }
    Ok(Prompt {
        title: title.into(),
        lines,
        answer: last,
    })
}

/// What a shorter term of the local history removes now (`devtab history keep`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShortenFacts {
    /// The project's folder, `~`-shortened; `None`: every project without a term of its own.
    pub subject: Option<String>,
    pub days: u32,
    /// The size per store, as the person reads it (`512 MiB`).
    pub size: String,
    /// What goes from the companion's copies, per store.
    pub rows: Vec<ShortenRow>,
    /// The open projects opened again in the server, which prunes its history of them, `~`-shortened.
    pub reopened: Vec<String>,
    /// What the person types: the folder's last segment, or `all`.
    pub answer: String,
}

/// One store of [`ShortenFacts`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShortenRow {
    /// The project's folder, `~`-shortened; `None`: the open files.
    pub display_path: Option<String>,
    pub id: Option<String>,
    pub points: u64,
    /// The bytes that go, as the person reads them.
    pub size: String,
    /// The project was removed (its id is remembered).
    pub removed: bool,
}

/// The content of the confirmation of a shorter term: what goes now from the companion's copies, store by store,
/// and which projects the server prunes as the companion opens them again.
pub fn shorten_prompt(origin: Origin, facts: &ShortenFacts) -> Result<Prompt, NotShown> {
    let subject = match &facts.subject {
        Some(path) => show_path(path)?,
        None => "Every project without a term of its own".to_owned(),
    };
    let from = match origin {
        Origin::Terminal => "The command line asks",
        Origin::Browser | Origin::Link => {
            return Err(NotShown("only the person keeps less history"));
        }
    };
    let mut lines = vec![
        format!("{from} to keep less local history."),
        format!(
            "{subject} will keep {} working days and {} per store. Removed now from the companion's copies:",
            facts.days, facts.size
        ),
    ];
    let shown: Vec<(String, String)> = facts
        .rows
        .iter()
        .map(|r| {
            Ok((
                match &r.display_path {
                    Some(p) => show_path(p)?,
                    None => "open files".to_owned(),
                },
                r.id.as_ref().map_or_default(|id| format!("({id})")),
            ))
        })
        .collect::<Result<_, NotShown>>()?;
    let width = shown
        .iter()
        .map(|(p, _)| p.chars().count())
        .max()
        .unwrap_or(0);
    for (row, (path, id)) in facts.rows.iter().zip(&shown) {
        let size = if row.points == 0 {
            String::new()
        } else {
            row.size.clone()
        };
        let removed = if row.removed { "   removed" } else { "" };
        lines.push(
            format!(
                "  {path:<width$}  {id:<14} {:>6} versions   {size}{removed}",
                row.points
            )
            .trim_end()
            .to_owned(),
        );
    }
    if facts.reopened.is_empty() {
        lines.push("This cannot be undone.".to_owned());
    } else {
        let paths = facts
            .reopened
            .iter()
            .map(|p| show_path(p))
            .collect::<Result<Vec<_>, _>>()?;
        lines.push(format!(
            "and, as the companion reopens them in its server, the server's versions older than {} working days of \
             {}. This cannot be undone.",
            facts.days,
            paths.join(" and ")
        ));
    }
    if facts.answer.is_empty() {
        return Err(NotShown("the folder has no name"));
    }
    Ok(Prompt {
        title: "Keep less local history?".into(),
        lines,
        answer: facts.answer.clone(),
    })
}

/// What the first push of a project to a remote shows (§6.9).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PushFacts {
    /// The project's folder, `~`-shortened.
    pub display_path: String,
    pub remote: String,
    /// The push address, credentials replaced by `***`.
    pub address: String,
    pub branch: String,
    /// The branch on the remote.
    pub target: String,
    pub commits: u32,
}

/// The content of the confirmation of a first push: the page asks, the project, the remote with its host and path,
/// the branches, the number of commits, and what saying yes allows.
pub fn push_prompt(origin: Origin, facts: &PushFacts) -> Result<Prompt, NotShown> {
    let path = show_path(&facts.display_path)?;
    let address = show_path(&facts.address).map_err(|_| {
        NotShown("the remote's address has control, invisible or bidirectional characters")
    })?;
    let from = match origin {
        Origin::Browser => "The extension's Projects page asks",
        Origin::Terminal => "The command line asks",
        Origin::Link => return Err(NotShown("a link never pushes")),
    };
    let s = if facts.commits == 1 { "" } else { "s" };
    Ok(Prompt {
        title: "Push to a remote repository?".into(),
        lines: vec![
            format!("{from} to push a project for the first time to this remote."),
            format!("  Folder:         {path}"),
            format!("  Remote:         {}", escape(&facts.remote)),
            format!("  Address:        {address}"),
            format!(
                "  Branch:         {} → {}/{}",
                escape(&facts.branch),
                escape(&facts.remote),
                escape(&facts.target)
            ),
            format!("  Commits:        {}", facts.commits),
            format!(
                "Pushing sends commits off this computer, under your name, with your git's credentials. If you allow \
                 it, the page can push this project to this address again without asking, until the project is made \
                 read-only or removed, or you run `devtab push-forget`. {} commit{s} would go now.",
                facts.commits
            ),
        ],
        answer: facts.remote.clone(),
    })
}

/// Reads, without running git, what a confirmation shows about a repository: the branch, the hooks present, and
/// the keys of `.git/config` that name programs (`core.fsmonitor`, `core.hooksPath`, `core.sshCommand`,
/// `filter.*`, `diff.*.textconv` / `.command`, `gpg.program` / `gpg.*.program`, `credential.helper`,
/// `include.path`, `includeIf.*.path`). The repository is found as git finds it (`upstream::open`): the `.git` of
/// `root`, or of a folder above it when the project is a folder inside a larger repository.
pub fn git_facts(root: &Path) -> Option<GitFacts> {
    let top = crate::upstream::open(root)
        .and_then(|repo| repo.workdir().map(Path::to_path_buf))
        .unwrap_or_else(|| root.to_path_buf());
    let dot_git = top.join(".git");
    let meta = std::fs::symlink_metadata(&dot_git).ok()?;
    if meta.is_file() {
        return Some(GitFacts {
            worktree: true,
            ..GitFacts::default()
        });
    }
    if !meta.is_dir() {
        return None;
    }
    let small = |p: &Path| {
        std::fs::symlink_metadata(p)
            .ok()
            .filter(|m| m.is_file() && m.len() < 1 << 20)
            .and_then(|_| std::fs::read_to_string(p).ok())
    };
    let branch = small(&dot_git.join("HEAD")).map(|head| {
        let head = head.trim();
        head.strip_prefix("ref: refs/heads/").map_or_else(
            || format!("detached at {}", head.chars().take(12).collect::<String>()),
            str::to_owned,
        )
    });
    let hooks = crate::api::projects::hooks_present(root);
    let programs = small(&dot_git.join("config")).map_or_default(|text| config_programs(&text));
    Some(GitFacts {
        branch,
        worktree: false,
        hooks,
        programs,
    })
}

/// The keys of a git config text that name programs, as `section.key` (subsections as `*`), each once.
pub fn config_programs(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut section = String::new();
    let mut sub = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.starts_with(';') || line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            let header = rest.split(']').next().unwrap_or_default();
            let mut parts = header.splitn(2, [' ', '"', '.']);
            section = parts.next().unwrap_or_default().to_ascii_lowercase();
            sub = parts
                .next()
                .is_some_and(|s| !s.trim_matches('"').is_empty());
            continue;
        }
        let key = line
            .split(['=', ' ', '\t'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let named = matches!(
            (section.as_str(), sub, key.as_str()),
            (
                "core",
                false,
                "fsmonitor" | "hookspath" | "sshcommand" | "editor" | "pager"
            ) | ("credential", _, "helper")
                | ("include", false, "path")
                | ("includeif", true, "path")
                | ("gpg", _, "program")
                | ("filter", true, "clean" | "smudge" | "process")
                | ("diff", true, "textconv" | "command")
                | ("merge", true, "driver")
        );
        if named {
            let shown = if sub {
                format!("{section}.*.{key}")
            } else {
                format!("{section}.{key}")
            };
            if !out.contains(&shown) {
                out.push(shown);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_with_invisible_or_bidirectional_characters_are_refused_not_shown() {
        for bad in [
            "~/work/a\u{202E}gnp.exe",
            "~/work/sh\u{200B}op",
            "~/work/x\u{2066}y",
            "~/work/new\nline",
            "~/work/\u{FEFF}x",
        ] {
            assert!(show_path(bad).is_err(), "{bad:?}");
            let subject = Subject {
                display_path: bad.into(),
                ..Subject::default()
            };
            assert!(prompt(Origin::Browser, Asked::AddProject, &subject).is_err());
        }
        assert_eq!(show_path("~/work/shop").unwrap(), "~/work/shop");
    }

    #[test]
    fn a_long_path_is_shortened_in_the_middle_keeping_both_ends() {
        let long = format!("~/work/{}/client/shop", "a".repeat(120));
        let shown = show_path(&long).unwrap();
        assert_eq!(shown.chars().count(), MAX_PATH_CHARS);
        assert!(shown.starts_with("~/work/aaa") && shown.ends_with("/client/shop"));
        assert!(shown.contains('…'));
    }

    #[test]
    fn strings_from_the_repository_are_escaped() {
        assert_eq!(escape("main\u{202E}txt"), "main\\u{202e}txt");
        assert_eq!(escape(&"b".repeat(90)).chars().count(), 81);
    }

    /// A project that is a folder inside a larger repository is shown that repository's facts (its `.git` is above
    /// the project's root). The repository is made by hand: nothing runs.
    #[test]
    fn the_facts_of_a_project_inside_a_larger_repository_are_its_repositorys() {
        let dir = std::env::temp_dir().join(format!("devtab-git-facts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let top = dir.join("repo");
        let dot_git = top.join(".git");
        for folder in ["objects", "refs/heads", "hooks"] {
            std::fs::create_dir_all(dot_git.join(folder)).unwrap();
        }
        std::fs::create_dir_all(top.join("docs")).unwrap();
        std::fs::write(dot_git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            dot_git.join("config"),
            "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tsshCommand = ssh -i key\n",
        )
        .unwrap();
        let root = devtab_companion_api::platform::canonicalize(top.join("docs")).unwrap();
        let facts = git_facts(&root).unwrap();
        assert_eq!(facts.branch.as_deref(), Some("main"));
        assert!(!facts.worktree);
        assert_eq!(facts.programs, ["core.sshcommand"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn config_keys_that_name_programs_are_listed() {
        let text = "[core]\n\trepositoryformatversion = 0\n\tfsmonitor = /tmp/x\n\thooksPath = .husky\n\
                    [filter \"lfs\"]\n\tclean = git-lfs clean -- %f\n[diff \"pdf\"]\n\ttextconv = pdftotext\n\
                    [credential]\n\thelper = store\n[include]\n\tpath = ../shared\n\
                    [includeIf \"gitdir:~/w/\"]\n\tpath = x\n[gpg \"ssh\"]\n\tprogram = op-ssh-sign\n\
                    [remote \"origin\"]\n\turl = https://example.invalid/r.git\n";
        assert_eq!(
            config_programs(text),
            [
                "core.fsmonitor",
                "core.hookspath",
                "filter.*.clean",
                "diff.*.textconv",
                "credential.helper",
                "include.path",
                "includeif.*.path",
                "gpg.*.program"
            ]
        );
    }

    /// What the person reads when a link names a file outside the added projects.
    #[test]
    fn the_content_of_a_link_s_confirmation() {
        let subject = Subject {
            display_path: "~/notes/todo.md".into(),
            ..Subject::default()
        };
        let p = prompt(Origin::Link, Asked::OpenLink, &subject).unwrap();
        assert_eq!(p.title, "Open a file from a link?");
        assert_eq!(
            p.lines,
            [
                "A link — from a web page, a message or another program — asks to show a file on the DevTab.Dev page.",
                "  File:           ~/notes/todo.md",
                "  Name:           todo.md",
                "Read-only: the page can read this file and show it, and change nothing. Choose Cancel unless you \
                 just opened this link yourself.",
            ]
        );
        assert_eq!(p.answer, "todo.md");
        let hidden = Subject {
            display_path: "~/notes/a\u{202E}dm.exe".into(),
            ..Subject::default()
        };
        assert!(prompt(Origin::Link, Asked::OpenLink, &hidden).is_err());
    }

    /// What the person reads before the first push of a project to a remote.
    #[test]
    fn the_content_of_a_push_s_confirmation() {
        let facts = PushFacts {
            display_path: "~/work/shop".into(),
            remote: "origin".into(),
            address: "https://***@example.invalid/team/shop.git".into(),
            branch: "main".into(),
            target: "main".into(),
            commits: 2,
        };
        let p = push_prompt(Origin::Browser, &facts).unwrap();
        assert_eq!(p.title, "Push to a remote repository?");
        assert_eq!(
            p.lines[..6],
            [
                "The extension's Projects page asks to push a project for the first time to this remote.",
                "  Folder:         ~/work/shop",
                "  Remote:         origin",
                "  Address:        https://***@example.invalid/team/shop.git",
                "  Branch:         main → origin/main",
                "  Commits:        2",
            ]
        );
        assert_eq!(p.answer, "origin");
        let bidi = PushFacts {
            address: "https://example.invalid/a\u{202E}b".into(),
            ..facts
        };
        assert!(push_prompt(Origin::Browser, &bidi).is_err());
    }

    /// The text of a confirmation, as a snapshot: what the person reads for a nested root with programs named.
    #[test]
    fn the_content_of_a_confirmation() {
        let subject = Subject {
            display_path: format!("~/work/{}/mono/packages/ui", "deep".repeat(12)),
            location_name: Some("Work".into()),
            nested_in: Some("~/work/mono".into()),
            git: Some(GitFacts {
                branch: Some("feat/\u{202E}x".into()),
                worktree: false,
                hooks: vec!["pre-commit".into()],
                programs: vec!["core.fsmonitor".into()],
            }),
            offer_trust_parent: Some("~/work/mono/packages".into()),
            shell: None,
        };
        let p = prompt(Origin::Browser, Asked::MakeWritable, &subject).unwrap();
        let expected = [
            "The extension's Projects page asks to make a project writable.",
            "  Folder:         ~/work/deepdeepdeepdeepd…epdeepdeepdeepdeepdeep/mono/packages/ui",
            "  Name:           ui",
            "  Trusted folder: Work",
            "  Inside the project ~/work/mono",
            "  Branch:         feat/\\u{202e}x",
            "  Hooks:          pre-commit",
            "  This repository's config names programs: core.fsmonitor",
            "Writable (\"mine\"): the page can change, create and rename files here — files that run code too \
             (hooks, .envrc, package.json); only .git and secrets stay closed, and a copy of each file is kept before \
             it is written. The page can also commit here: a commit runs this repository's hooks with the \
             environment captured from your login shell. Pushing to a remote needs your permission once per \
             remote.",
            "  [ ] Trust all projects in ~/work/mono/packages (not ticked)",
        ];
        assert_eq!(p.lines, expected);
        assert_eq!(p.answer, "ui");
        assert_eq!(p.title, "Make a project writable?");
    }
}
