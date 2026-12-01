//! The action journal (§2.7, §5.7): `journal/actions.jsonl`, one line per action — time, channel, method, project
//! id, outcome code, duration. Never: paths, URLs, file contents, git output or identities, environment values. It
//! rotates at 1 MiB, five files kept, outside every budget of the logs. The debug log is `tracing`'s (`logging`).

use crate::clock::Clock;
use devtab_log::writer::{Limits, Rotating};
use serde::Serialize;
use std::path::Path;
use std::sync::Arc;

const ROTATE_AT: u64 = 1024 * 1024;
const KEEP: usize = 5;

/// One line of the action journal.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    pub time_ms: u64,
    /// `browser`, `devtab`, or `companion` for what the companion does by itself (an open file dropped after 30
    /// days, or lowered to read-only because it was replaced; starting the browser for an opening, telling the
    /// person).
    pub channel: &'static str,
    pub method: String,
    pub project: Option<String>,
    /// The open file's id, for the methods and commands of open files (never its path).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// `ok` or an error code.
    pub outcome: String,
    pub ms: u64,
    /// For changes of a class or a trusted folder: before, after, how it was confirmed (`terminal-cwd`, `tty`,
    /// `dialog`, `location:<id>`, `person`), the folder's id — never a path or a name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<serde_json::Value>,
}

/// The action journal.
pub struct Journal {
    file: Rotating,
    clock: Arc<dyn Clock>,
}

impl Journal {
    pub fn new(dir: &Path, clock: Arc<dyn Clock>) -> Self {
        Self {
            file: Rotating::new(
                dir.join("actions.jsonl"),
                Limits {
                    rotate_at: ROTATE_AT,
                    // Five files: the current one and four rotated.
                    keep: KEEP - 1,
                    max_total: u64::MAX,
                },
                crate::logging::opener(),
            ),
            clock,
        }
    }

    pub fn record(
        &self,
        channel: &'static str,
        method: &str,
        project: Option<&str>,
        outcome: &str,
        ms: u64,
    ) {
        self.record_detail(channel, method, project, outcome, ms, None);
    }

    /// A line with a detail (see [`Action::detail`]).
    pub fn record_detail(
        &self,
        channel: &'static str,
        method: &str,
        project: Option<&str>,
        outcome: &str,
        ms: u64,
        detail: Option<serde_json::Value>,
    ) {
        self.append(&Action {
            time_ms: self.clock.now_ms(),
            channel,
            method: method.to_owned(),
            project: project.map(str::to_owned),
            file: None,
            outcome: outcome.to_owned(),
            ms,
            detail,
        });
    }

    /// A line about an open file, by its id.
    pub fn record_file(
        &self,
        channel: &'static str,
        method: &str,
        file: Option<&str>,
        outcome: &str,
        ms: u64,
        detail: Option<serde_json::Value>,
    ) {
        self.append(&Action {
            time_ms: self.clock.now_ms(),
            channel,
            method: method.to_owned(),
            project: None,
            file: file.map(str::to_owned),
            outcome: outcome.to_owned(),
            ms,
            detail,
        });
    }

    fn append(&self, action: &Action) {
        if let Ok(mut line) = serde_json::to_string(action) {
            line.push('\n');
            self.file.append(line.as_bytes());
        }
    }

    /// The last `n` lines, oldest first.
    pub fn tail(&self, n: usize) -> Vec<String> {
        let text = std::fs::read_to_string(self.file.path()).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(n)..]
            .iter()
            .map(|s| (*s).to_owned())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ManualClock;

    #[test]
    fn the_journal_keeps_no_paths_and_rotates() {
        let dir = std::env::temp_dir().join(format!("devtabd-journal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let j = Journal::new(&dir, Arc::new(ManualClock::at(5)));
        j.record("browser", "file.read", Some("p_abcdefgh23"), "ok", 3);
        let line = &j.tail(1)[0];
        assert_eq!(
            line,
            r#"{"timeMs":5,"channel":"browser","method":"file.read","project":"p_abcdefgh23","outcome":"ok","ms":3}"#
        );
        let big = format!("{}\n", "x".repeat(1023));
        for _ in 0..1100 {
            j.file.append(big.as_bytes());
        }
        assert!(dir.join("actions.jsonl.1").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
