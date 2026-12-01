//! Two logs without contents (§2.7, §5.7): the action journal (`journal/actions.jsonl`: time, channel, method,
//! project id, outcome code, duration) and the debug log (`logs/devtabd.log`). Never: paths, URLs, file
//! contents, git output or identities, environment values. Each file rotates at 1 MiB, five files kept; so does the
//! server's log (`logs/server.log`, [`ServerLog`]), which may hold paths (§2.7).

use crate::clock::Clock;
use crate::dirs::open_private_append;
use serde::Serialize;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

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

struct RotatingFile {
    path: PathBuf,
    lock: Mutex<()>,
}

impl RotatingFile {
    fn append(&self, line: &str) {
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        self.append_bytes(&bytes);
    }

    /// Appends `bytes` as they are (whole lines), rotating first when the file has reached its size.
    fn append_bytes(&self, bytes: &[u8]) {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        if std::fs::metadata(&self.path).is_ok_and(|m| m.len() >= ROTATE_AT) {
            for i in (1..KEEP).rev() {
                let from = rotated(&self.path, i - 1);
                let _ = std::fs::rename(&from, rotated(&self.path, i));
            }
        }
        if let Ok(mut f) = open_private_append(&self.path) {
            let _ = f.write_all(bytes);
        }
    }
}

/// The server's log (`logs/server.log`): what the server inside writes through `tracing`, rotated as the debug log
/// is. Each event comes as one write of whole lines.
pub struct ServerLog {
    file: RotatingFile,
}

impl ServerLog {
    pub fn new(dir: &Path) -> Self {
        Self {
            file: RotatingFile {
                path: dir.join("server.log"),
                lock: Mutex::new(()),
            },
        }
    }
}

impl std::io::Write for ServerLog {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.file.append_bytes(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn rotated(path: &Path, i: usize) -> PathBuf {
    if i == 0 {
        path.to_path_buf()
    } else {
        PathBuf::from(format!("{}.{i}", path.display()))
    }
}

/// The action journal.
pub struct Journal {
    file: RotatingFile,
    clock: Arc<dyn Clock>,
}

impl Journal {
    pub fn new(dir: &Path, clock: Arc<dyn Clock>) -> Self {
        Self {
            file: RotatingFile {
                path: dir.join("actions.jsonl"),
                lock: Mutex::new(()),
            },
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
        if let Ok(line) = serde_json::to_string(action) {
            self.file.append(&line);
        }
    }

    /// The last `n` lines, oldest first.
    pub fn tail(&self, n: usize) -> Vec<String> {
        let text = std::fs::read_to_string(&self.file.path).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(n)..]
            .iter()
            .map(|s| (*s).to_owned())
            .collect()
    }
}

/// The debug log: short English lines without paths or contents.
pub struct DebugLog {
    file: RotatingFile,
    clock: Arc<dyn Clock>,
    echo: bool,
}

impl DebugLog {
    /// `echo` also writes each line to stderr (a supervisor run in a terminal).
    pub fn new(dir: &Path, clock: Arc<dyn Clock>, echo: bool) -> Self {
        Self {
            file: RotatingFile {
                path: dir.join("devtabd.log"),
                lock: Mutex::new(()),
            },
            clock,
            echo,
        }
    }

    pub fn info(&self, message: &str) {
        self.write("info", message);
    }

    pub fn warn(&self, message: &str) {
        self.write("warn", message);
    }

    fn write(&self, level: &str, message: &str) {
        let line = format!(
            "{} [{}] {level} {message}",
            self.clock.now_ms(),
            std::process::id()
        );
        if self.echo {
            eprintln!("devtabd: {level} {message}");
        }
        self.file.append(&line);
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
        let big = "x".repeat(1024);
        for _ in 0..1100 {
            j.file.append(&big);
        }
        assert!(dir.join("actions.jsonl.1").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_server_log_rotates_and_keeps_five_files() {
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("devtabd-server-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut log = ServerLog::new(&dir);
        let line = format!("{}\n", "w".repeat(1023));
        for _ in 0..(6 * 1024 + 10) {
            log.write_all(line.as_bytes()).unwrap();
        }
        for i in 1..KEEP {
            assert!(dir.join(format!("server.log.{i}")).exists(), "{i}");
        }
        assert!(!dir.join(format!("server.log.{KEEP}")).exists());
        let size = std::fs::metadata(dir.join("server.log")).unwrap().len();
        assert!(size <= ROTATE_AT + 1024, "{size}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
