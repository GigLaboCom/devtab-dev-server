//! git's failures as the API's codes (§4.11, §6.3, §6.4, §6.6, §6.7). What the page gets, and only that:
//!
//! - `identity-missing` — no `user.name`/`user.email`; git's own text (it carries a guessed `account@host`
//!   address) is never passed on, nor journaled;
//! - `signing-failed {output}` — the signing program failed;
//! - `index-locked` — a lock file of the repository is someone else's;
//! - `hook-tool-missing {hook, tool, output, pathCapturedAt}` — a hook could not find a program (`command not
//!   found`, `No such file or directory`, exit 127);
//! - `hook-failed {hook, exitCode, output}` — a hook exited with another code;
//! - `hook-timeout {hook, afterMs}` — the time limit ran out and git was stopped with everything it started;
//! - `cancelled` — the page cancelled.
//!
//! Output is cut to its last `limits.maxHookOutputBytes` bytes (the start is replaced by a marked line) and
//! decoded lossily, credentials in addresses replaced and the home folder written `~` (`super::redact`); it reaches
//! the page only, never the journal.

use super::redact::{Home, for_page};
use super::run::{Output, Stopped};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use serde_json::json;

/// The hooks a commit may run, in the order git runs them.
pub const COMMIT_HOOKS: &[&str] = &[
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
];

/// The hooks `--no-verify` skips.
pub const SKIPPED_BY_NO_VERIFY: &[&str] = &["pre-commit", "commit-msg"];

/// Output for the page: the last `limit` bytes, decoded, the cut marked.
pub fn output_text(out: &Output, limit: u64) -> String {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let bytes = &out.combined;
    let (cut, tail) = if bytes.len() > limit {
        (true, &bytes[bytes.len() - limit..])
    } else {
        (out.combined_cut, &bytes[..])
    };
    let text = String::from_utf8_lossy(tail).into_owned();
    if cut {
        format!("[… the beginning of the output was cut]\n{text}")
    } else {
        text
    }
}

/// git's output for the page: credentials replaced and the home folder written `~` (`super::redact`), then its
/// last `limit` bytes (the cut marked). A run whose kept output lost its beginning drops its first word too (its
/// first line, when the home folder's name has whitespace), which may be the end of an address or of the home folder
/// cut in the middle.
pub fn output_for_page(out: &Output, limit: u64, home: &Home) -> String {
    let mut combined = String::from_utf8_lossy(&out.combined).into_owned();
    let first_end = if home.has_whitespace() {
        combined.find(['\n', '\r'])
    } else {
        combined.find(char::is_whitespace)
    };
    if out.combined_cut
        && let Some(i) = first_end
    {
        combined.drain(..i);
    }
    let redacted = Output {
        combined: for_page(&combined, home).into_bytes(),
        combined_cut: out.combined_cut,
        ..Output::default()
    };
    output_text(&redacted, limit)
}

pub fn identity_missing() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::IdentityMissing,
        "git has no user name or email for this repository; set them in a terminal: git config --global \
         user.name \"Your Name\" and git config --global user.email you@example.com",
    )
}

pub fn index_locked() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::IndexLocked,
        "another git process holds a lock in this repository (.git/index.lock or a ref's lock); if no git is \
         running, remove the lock file in a terminal",
    )
}

pub fn cancelled() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Cancelled,
        "the commit was cancelled; nothing was committed",
    )
}

/// The tool a hook could not find, from its output: `sh: npx: command not found`, `zsh: command not found: npx`,
/// `env: node: No such file or directory`, `sh: 1: npx: not found`.
pub fn missing_tool(text: &str) -> Option<String> {
    for line in text.lines().rev() {
        let line = line.trim();
        if let Some(rest) = line.strip_suffix(": command not found") {
            return rest.rsplit(": ").next().map(str::to_owned);
        }
        if let Some((_, tool)) = line.split_once("command not found: ") {
            return Some(tool.trim().to_owned());
        }
        if let Some(rest) = line.strip_suffix(": No such file or directory")
            && let Some(rest) = rest.strip_prefix("env: ")
        {
            return Some(rest.to_owned());
        }
        if let Some(rest) = line.strip_suffix(": not found") {
            let tool = rest.rsplit(": ").next()?;
            if !tool.contains(' ') {
                return Some(tool.to_owned());
            }
        }
    }
    None
}

fn names_signing(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("gpg failed to sign")
        || lower.contains("failed to sign the data")
        || lower.contains("error: unable to sign")
        || lower.contains("couldn't sign")
        || lower.contains("signing failed")
        || (lower.contains("ssh-keygen") && lower.contains("sign"))
        // gpg.format = ssh: ssh-keygen -Y sign through the agent or with a key file.
        || lower.contains("couldn't find key in agent")
        || lower.contains("couldn't load public key")
        || lower.contains("no private key found")
}

fn names_identity(text: &str) -> bool {
    text.contains("Please tell me who you are")
        || text.contains("unable to auto-detect email address")
        || text.contains("empty ident name")
        || text.contains("no email was given")
        || text.contains("no name was given")
}

fn names_lock(text: &str) -> bool {
    text.contains(".lock': File exists") || text.contains("Another git process seems to be running")
}

/// What failed in a commit that did not succeed.
pub struct Failure<'a> {
    pub out: &'a Output,
    /// The hooks that could have run (present, executable, not skipped by `--no-verify`).
    pub hooks: Vec<String>,
    /// Whether git wrote the message file in this run: then `pre-commit` had passed.
    pub message_written: bool,
    /// Whether `commit.gpgSign` is on.
    pub signing: bool,
    /// When the environment was captured (for `hook-tool-missing`).
    pub captured_ms: Option<u64>,
    pub limit: u64,
    /// The home folder, written `~` in the output.
    pub home: &'a Home,
}

impl Failure<'_> {
    /// The hook that most likely failed: `pre-commit` when the message was not written yet, else
    /// `commit-msg` or `prepare-commit-msg`, whichever is there.
    fn hook(&self) -> Option<String> {
        let has = |h: &str| self.hooks.iter().any(|x| x == h);
        if !self.message_written && has("pre-commit") {
            return Some("pre-commit".into());
        }
        ["commit-msg", "prepare-commit-msg"]
            .into_iter()
            .find(|h| has(h))
            .map(str::to_owned)
    }

    /// The page's error.
    pub fn classify(&self) -> ErrorBody {
        let text = String::from_utf8_lossy(&self.out.combined).into_owned();
        let output = output_for_page(self.out, self.limit, self.home);
        match self.out.stopped {
            Some(Stopped::Cancelled) => return cancelled(),
            Some(Stopped::TimedOut) => {
                return ErrorBody::new(
                    ErrorCode::HookTimeout,
                    "the commit ran out of time; git and the hooks it started were stopped and nothing was \
                     committed",
                )
                .with_data(json!({"hook": self.hook(), "afterMs": self.out.ms}));
            }
            None => {}
        }
        if names_identity(&text) {
            return identity_missing();
        }
        if names_lock(&text) {
            return index_locked();
        }
        // Signing is on, the hooks before the message passed, and git could not write the commit object: the
        // signing program failed, whatever its words (gpg's, ssh-keygen's, another program's).
        let signing_stopped_it = self.signing
            && self.message_written
            && (text.contains("gpg") || text.contains("failed to write commit object"));
        if names_signing(&text) || signing_stopped_it {
            return ErrorBody::new(
                ErrorCode::SigningFailed,
                "signing the commit failed; nothing was committed. Check the signing program and its agent \
                 (commit.gpgSign, gpg.format, gpg.program in your git configuration)",
            )
            .with_data(json!({"output": output}));
        }
        let hook = self.hook();
        let tool = missing_tool(&text);
        if let (Some(hook), Some(tool)) = (&hook, &tool) {
            return ErrorBody::new(
                ErrorCode::HookToolMissing,
                format!(
                    "the {hook} hook could not find `{tool}`; the companion runs hooks with the PATH captured \
                     from your login shell. Add the folder that holds it (`devtab env path-add --project <id> \
                     <folder>`) or capture again (`devtab env capture`); nothing was committed"
                ),
            )
            .with_data(json!({"hook": hook, "tool": tool, "output": output, "pathCapturedAt": self.captured_ms}));
        }
        if let Some(hook) = hook {
            return ErrorBody::new(
                ErrorCode::HookFailed,
                format!("the {hook} hook stopped the commit; nothing was committed"),
            )
            .with_data(json!({"hook": hook, "exitCode": self.out.code, "output": output}));
        }
        ErrorBody::new(
            ErrorCode::Internal,
            "git could not make the commit; nothing was committed. Try the same commit in a terminal",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(text: &str, code: i32) -> Output {
        Output {
            code: Some(code),
            combined: text.as_bytes().to_vec(),
            ..Output::default()
        }
    }

    fn failure(o: &Output, hooks: &[&str], written: bool) -> ErrorBody {
        failure_signing(o, hooks, written, false)
    }

    fn failure_signing(o: &Output, hooks: &[&str], written: bool, signing: bool) -> ErrorBody {
        Failure {
            out: o,
            hooks: hooks.iter().map(|h| (*h).to_owned()).collect(),
            message_written: written,
            signing,
            captured_ms: Some(5),
            limit: 64,
            home: &Home::default(),
        }
        .classify()
    }

    #[test]
    fn a_missing_tool_is_named() {
        for (text, tool) in [
            (
                ".git/hooks/pre-commit: line 2: npx-not-here: command not found\n",
                "npx-not-here",
            ),
            ("zsh: command not found: npx\n", "npx"),
            ("env: node: No such file or directory\n", "node"),
            ("sh: 1: lint-staged: not found\n", "lint-staged"),
        ] {
            assert_eq!(missing_tool(text).as_deref(), Some(tool), "{text}");
        }
        assert_eq!(missing_tool("all fine\n"), None);
        let e = failure(
            &out("sh: npx: command not found\n", 1),
            &["pre-commit"],
            false,
        );
        assert_eq!(e.code, ErrorCode::HookToolMissing);
        let data = e.data.unwrap();
        assert_eq!(data["tool"], "npx");
        assert_eq!(data["hook"], "pre-commit");
        assert_eq!(data["pathCapturedAt"], 5);
    }

    #[test]
    fn the_failed_hook_and_its_output() {
        let e = failure(
            &out("secret found\n", 1),
            &["pre-commit", "commit-msg"],
            false,
        );
        assert_eq!(e.code, ErrorCode::HookFailed);
        assert_eq!(e.data.as_ref().unwrap()["hook"], "pre-commit");
        let e = failure(
            &out("bad message\n", 1),
            &["pre-commit", "commit-msg"],
            true,
        );
        assert_eq!(e.data.as_ref().unwrap()["hook"], "commit-msg");
        // Long output keeps its end.
        let long = format!("{}THE END\n", "x".repeat(500));
        let e = failure(&out(&long, 1), &["pre-commit"], false);
        let text = e.data.unwrap()["output"].as_str().unwrap().to_owned();
        assert!(text.starts_with("[… the beginning of the output was cut]\n"));
        assert!(text.ends_with("THE END\n"));
    }

    #[test]
    fn identity_lock_and_signing() {
        let e = failure(
            &out(
                "Author identity unknown\n\n*** Please tell me who you are.\n\nfatal: unable to auto-detect email \
                 address (got 'someone@machine.(none)')\n",
                128,
            ),
            &[],
            false,
        );
        assert_eq!(e.code, ErrorCode::IdentityMissing);
        assert!(e.data.is_none(), "git's text is not passed on");
        assert!(!e.message.contains("machine"));
        let e = failure(
            &out(
                "fatal: Unable to create '/r/.git/index.lock': File exists.\n",
                128,
            ),
            &[],
            false,
        );
        assert_eq!(e.code, ErrorCode::IndexLocked);
        let e = failure(
            &out(
                "error: gpg failed to sign the data\nfatal: failed to write commit object\n",
                128,
            ),
            &["pre-commit"],
            true,
        );
        assert_eq!(e.code, ErrorCode::SigningFailed);
        let e = failure(&out("fatal: something else\n", 128), &[], false);
        assert_eq!(e.code, ErrorCode::Internal);
    }

    #[test]
    fn ssh_signing_that_fails_is_signing_failed() {
        // ssh-keygen through an agent without the key, as git prints it.
        let agent = out(
            "error: Couldn't find key in agent?\n\nfatal: failed to write commit object\n",
            128,
        );
        let e = failure(&agent, &[], true);
        assert_eq!(e.code, ErrorCode::SigningFailed);
        assert!(
            e.data.unwrap()["output"]
                .as_str()
                .unwrap()
                .contains("agent")
        );
        // Words of no known program, but signing is on and the object could not be written.
        let other = out(
            "error: whatever\nfatal: failed to write commit object\n",
            128,
        );
        assert_eq!(
            failure_signing(&other, &["pre-commit"], true, true).code,
            ErrorCode::SigningFailed
        );
        // Without signing the same words are not a signing failure.
        assert_eq!(
            failure_signing(&other, &[], true, false).code,
            ErrorCode::Internal
        );
    }

    #[test]
    fn a_stopped_run() {
        let mut o = out("", 0);
        o.stopped = Some(Stopped::TimedOut);
        o.ms = 2000;
        let e = failure(&o, &["pre-commit"], false);
        assert_eq!(e.code, ErrorCode::HookTimeout);
        assert_eq!(e.data.unwrap()["afterMs"], 2000);
        o.stopped = Some(Stopped::Cancelled);
        assert_eq!(failure(&o, &[], false).code, ErrorCode::Cancelled);
    }
}
