//! `devtab doctor --commit <PATH|ID>` (§6.3): the dry run of a writable project's commit. The supervisor composes
//! the environment git and the hooks get and runs the project's `pre-commit` hook as a commit would (`git hook run
//! pre-commit`, a temporary index holding HEAD, the commit's time limit); this prints what it found and, when the
//! hook could not find a program, what is missing and how to add it.

use crate::run::{EXIT_FAILED, Fail, admin, project_key};
use devtab_companion_api::admin::{AdminRequest, CommitCheck};
use devtab_companion_api::layout::Layout;

/// When the environment was captured, and from where; on Windows (no login shell) the answer does not say whether it
/// was what Windows built at sign-in or a shell `SHELL` names, so neither does this.
fn captured(at: Option<u64>, windows: bool) -> String {
    match at {
        Some(ms) => format!(
            "captured{} at {} (Unix time, seconds)",
            if windows {
                ""
            } else {
                " from your login shell"
            },
            ms / 1000
        ),
        None => "not captured: the default PATH is used (run `devtab env capture`)".to_owned(),
    }
}

/// Prints the check of one project's commit; fails when the hook failed.
pub fn commit(layout: &Layout, project: &str) -> Result<(), Fail> {
    let value = admin(
        layout,
        &AdminRequest::DoctorCommit {
            project: project_key(project)?,
        },
    )?;
    let c: CommitCheck = serde_json::from_value(value).map_err(|_| {
        Fail(
            EXIT_FAILED,
            "the companion's answer was not understood".into(),
        )
    })?;
    let (lines, failure) = report(&c);
    for line in lines {
        println!("{line}");
    }
    match failure {
        Some(message) => Err(Fail(EXIT_FAILED, message)),
        None => Ok(()),
    }
}

fn code(c: Option<i32>) -> String {
    c.map_or_else(|| "none".to_owned(), |c| c.to_string())
}

/// What `devtab doctor --commit` prints, and the failure when the hook did not pass.
pub fn report(c: &CommitCheck) -> (Vec<String>, Option<String>) {
    let mut out = vec![
        format!("project    {} ({})", c.id, c.display_path),
        format!("git        {}", c.git),
        format!("PATH       {}", captured(c.captured_at, cfg!(windows))),
    ];
    out.extend(c.path.iter().map(|d| format!("           {d}")));
    out.push(format!("variables  {}", c.names.join(" ")));
    if c.hooks.is_empty() {
        out.push("hooks      none: a commit runs no hook".into());
    } else {
        out.push(format!("hooks      {}", c.hooks.join(", ")));
    }
    if !c.ran {
        out.push("ok    pre-commit: there is none, nothing was run".into());
        return (out, None);
    }
    out.push(format!(
        "ran        git hook run pre-commit (a real run, with a temporary index holding HEAD), {} ms",
        c.ms
    ));
    if !c.output.is_empty() {
        out.push("--- output of the hook ---".into());
        out.extend(c.output.lines().map(str::to_owned));
        out.push("--- end of the output ---".into());
    }
    if c.timed_out {
        out.push(
            "fail  pre-commit: it ran out of time and was stopped with everything it started"
                .into(),
        );
        return (
            out,
            Some("the hook did not finish within the commit's time limit (limits.commitTimeoutMs in config.toml)".into()),
        );
    }
    match (c.exit_code, &c.tool_missing) {
        (Some(0), _) => {
            out.push(
                "ok    pre-commit: exit code 0, a commit from the page would pass this hook".into(),
            );
            (out, None)
        }
        (exit, Some(tool)) => {
            out.push(format!(
                "fail  pre-commit: exit code {}; the hook could not find `{tool}`",
                code(exit)
            ));
            out.push(format!(
                "      The companion runs hooks with the PATH above ({}).",
                captured(c.captured_at, cfg!(windows))
            ));
            out.push(format!(
                "      Find the folder that holds it, in your terminal:  command -v {tool}"
            ));
            out.push(format!(
                "      Then add that folder for this project:            devtab env path-add --project {} <folder>",
                c.id
            ));
            out.push(
                "      Or capture your shell's environment again:        devtab env capture".into(),
            );
            (
                out,
                Some(format!(
                    "the pre-commit hook needs `{tool}`, which is not on the companion's PATH"
                )),
            )
        }
        (exit, None) => {
            out.push(format!(
                "fail  pre-commit: exit code {} — the hook itself refused (its output above says why)",
                code(exit)
            ));
            (out, Some("the pre-commit hook failed".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check() -> CommitCheck {
        CommitCheck {
            id: "p_abcdefgh23".into(),
            display_path: "~/code/app".into(),
            git: "/usr/bin/git".into(),
            path: vec!["/usr/bin".into(), "/bin".into()],
            captured_at: Some(1_700_000_000_000),
            names: vec!["HOME".into(), "PATH".into()],
            hooks: vec!["pre-commit".into()],
            ran: true,
            exit_code: Some(1),
            timed_out: false,
            ms: 12,
            output: ".git/hooks/pre-commit: line 2: npx: command not found\n".into(),
            tool_missing: Some("npx".into()),
        }
    }

    #[test]
    fn a_hook_that_needs_a_tool_says_what_is_missing_and_how_to_add_it() {
        let (lines, failure) = report(&check());
        let text = lines.join("\n");
        assert!(text.contains("could not find `npx`"), "{text}");
        assert!(text.contains("command -v npx"));
        assert!(text.contains("devtab env path-add --project p_abcdefgh23 <folder>"));
        assert!(text.contains("devtab env capture"));
        assert!(
            text.contains("npx: command not found"),
            "the hook's output is shown"
        );
        assert!(failure.unwrap().contains("npx"));
    }

    #[test]
    fn only_unix_has_a_login_shell() {
        let at = Some(1_700_000_000_000);
        assert_eq!(
            captured(at, false),
            "captured from your login shell at 1700000000 (Unix time, seconds)"
        );
        assert_eq!(
            captured(at, true),
            "captured at 1700000000 (Unix time, seconds)"
        );
        assert!(crate::run::would_capture(false).contains("your login shell"));
        assert!(!crate::run::would_capture(true).contains("login shell"));
    }

    #[test]
    fn a_passing_hook_and_no_hook() {
        let mut c = check();
        c.exit_code = Some(0);
        c.tool_missing = None;
        assert!(report(&c).1.is_none());
        c.ran = false;
        c.hooks.clear();
        let (lines, failure) = report(&c);
        assert!(failure.is_none());
        assert!(lines.join("\n").contains("hooks      none"));
        c.ran = true;
        c.exit_code = Some(1);
        assert_eq!(report(&c).1.as_deref(), Some("the pre-commit hook failed"));
    }
}
