//! Written ahead for what the companion does not offer yet; each is skipped with one sentence until its method
//! appears in `welcome`, and then runs by itself.
//!
//! - `push-https`, `push-ssh`, `push-hook`, `push-asks`, `push-locked-keychain` (Д9–Д13): after stage 6a; the
//!   remote is a throwaway repository the person names with `--remote` (without it: skipped). The parameters follow
//!   the plan of stage 6a (`git.push` with `project`; the errors `push-*` of the contract) and are checked against
//!   the contract once it has the method.
//! - `trash` (Д8): when `companion.state.deletePolicy` is `trash`.

use crate::scenario::{Cx, Flow, Kind, Meta, OrFail, Scenario};
use serde_json::{Value, json};

/// One of the push scenarios.
pub struct Push {
    pub id: &'static str,
    pub probe: &'static str,
    pub summary: &'static str,
    pub variant: Variant,
}

#[derive(Clone, Copy)]
pub enum Variant {
    /// An `https://` remote with the person's credential helper.
    Https,
    /// An `ssh://` or `git@` remote through the person's agent.
    Ssh,
    /// A `pre-push` hook that refuses.
    Hook,
    /// git or ssh wants to ask in a terminal: `push-needs-input`.
    Asks,
    /// The keychain is locked: what the page gets.
    LockedKeychain,
}

pub fn all() -> Vec<Push> {
    vec![
        Push {
            id: "push-https",
            probe: "Д9",
            summary: "push to a throwaway https remote with the person's credential helper",
            variant: Variant::Https,
        },
        Push {
            id: "push-ssh",
            probe: "Д10",
            summary: "push to a throwaway ssh remote through the person's agent",
            variant: Variant::Ssh,
        },
        Push {
            id: "push-hook",
            probe: "Д11",
            summary: "a pre-push hook that refuses: what the page gets",
            variant: Variant::Hook,
        },
        Push {
            id: "push-asks",
            probe: "Д12",
            summary: "git or ssh wants to ask in a terminal: push-needs-input with the command",
            variant: Variant::Asks,
        },
        Push {
            id: "push-locked-keychain",
            probe: "Д13",
            summary: "the keychain is locked while pushing: what the page gets (asks the person to lock it)",
            variant: Variant::LockedKeychain,
        },
    ]
}

impl Scenario for Push {
    fn meta(&self) -> Meta {
        Meta::new(self.id, Some(self.probe), Kind::Later, self.summary)
            .methods(&["git.push", "git.commit"])
            .needs(&["server", "git", "--remote"])
            .tags(&["git", "push"])
            .changes()
    }

    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let Some(remote) = cx.opts.remote.clone() else {
            return cx.skip("needs a throwaway remote repository: --remote <url>");
        };
        let wanted_ssh = matches!(self.variant, Variant::Ssh);
        let is_ssh = remote.starts_with("ssh://") || remote.starts_with("git@");
        if matches!(self.variant, Variant::Https | Variant::Ssh) && wanted_ssh != is_ssh {
            return cx.skip(format!(
                "--remote is not an {} address",
                if wanted_ssh { "ssh" } else { "https" }
            ));
        }
        let repo = cx.repo("push")?;
        repo.write("notes.txt", "first\n").or_fail()?;
        repo.commit_all("First").or_fail()?;
        repo.git(&["remote", "add", "origin", &remote]).or_fail()?;
        if matches!(self.variant, Variant::Hook) {
            repo.hook(
                "pre-push",
                "#!/bin/sh\necho 'the probe refuses this push' >&2\nexit 1\n",
            )
            .or_fail()?;
        }
        if matches!(self.variant, Variant::Asks) {
            repo.git(&[
                "config",
                "core.sshCommand",
                "ssh -o StrictHostKeyChecking=ask",
            ])
            .or_fail()?;
        }
        let p = cx.add(&repo, true)?;
        repo.write("notes.txt", "pushed by the probe\n").or_fail()?;
        let (_, expect) = cx.expect_for(&p, &["notes.txt"])?;
        cx.ok(
            "git.commit",
            json!({"project": p, "message": "Probe: to push", "runHooks": true, "selection": [{"path": "notes.txt"}], "expect": expect}),
        )?;
        if matches!(self.variant, Variant::LockedKeychain) {
            let a = cx.ask(
                "locked",
                "Lock the login keychain now (Keychain Access → Lock), then answer: is it locked?",
            );
            if a.verdict != crate::ask::Verdict::Yes {
                return cx.skip("the keychain was not locked");
            }
        }
        let opts = crate::port::CallOpts {
            timeout: std::time::Duration::from_secs(120),
            cancel_after: None,
        };
        let ex = cx.call_with("git.push", json!({"project": p}), opts)?;
        let expected: &[&str] = match self.variant {
            Variant::Https | Variant::Ssh => &[],
            Variant::Hook => &["push-remote-rejected", "hook-failed"],
            Variant::Asks => &["push-needs-input"],
            Variant::LockedKeychain => &["push-auth-failed", "push-needs-input"],
        };
        if expected.is_empty() {
            cx.check("the push went through", ex.result().is_some(), ex.summary());
        } else {
            cx.check(
                format!("the push is refused with {}", expected.join(" or ")),
                ex.error_code().is_some_and(|c| expected.contains(&c)),
                ex.summary(),
            );
        }
        if let Some(e) = ex.error() {
            cx.note(format!(
                "what the page is told: {} {}",
                e.message,
                e.data.clone().unwrap_or(Value::Null)
            ));
        }
        Ok(())
    }
}

/// `trash` (Д8): deleting a file moves it to the Trash.
pub struct Trash;

impl Scenario for Trash {
    fn meta(&self) -> Meta {
        Meta::new(
            "trash",
            Some("Д8"),
            Kind::Later,
            "file.delete moves a file to the Trash when deletePolicy is trash",
        )
        .methods(&["file.delete"])
        .needs(&["server"])
        .tags(&["files"])
        .changes()
    }

    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let state = cx.ok("companion.state", json!({}))?;
        if state["deletePolicy"] != "trash" {
            return cx.skip(format!(
                "companion.state.deletePolicy is {}, not trash",
                state["deletePolicy"]
            ));
        }
        let repo = cx.repo("trash")?;
        repo.write("keep.txt", "keep\n").or_fail()?;
        repo.write("bin.txt", "to the Trash\n").or_fail()?;
        repo.commit_all("First").or_fail()?;
        let p = cx.add(&repo, true)?;
        let read = cx.ok("file.read", json!({"project": p, "path": "bin.txt"}))?;
        let deleted = cx.ok(
            "file.delete",
            json!({"project": p, "path": "bin.txt", "baseHash": read["hash"]}),
        )?;
        cx.check(
            "the file left the project",
            !repo.root.join("bin.txt").exists(),
            "",
        );
        cx.check(
            "the answer says it went to the Trash",
            deleted["trashed"] == true || deleted["trashed"].is_array(),
            format!("{deleted}"),
        );
        cx.confirm(
            "in-trash",
            "Is bin.txt in the Trash (Finder → Trash), with “Put Back” offered?",
        );
        Ok(())
    }
}
