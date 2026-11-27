//! Shared by the supervisor's tests: throwaway folders under the repository's ignored `.state/`, the fixture
//! repository, a fake server that records every command, a supervisor wired to it, and the real pinned server
//! when one is configured (`DEVTAB_TEST_SERVER`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::unnecessary_wraps,
    clippy::match_same_arms
)] // test code
#![allow(dead_code)]

use devtab_companion_api::envelope::ServerFrame;
use devtab_companion_api::layout::Layout;
use devtab_companion_api::methods::{ProjectClass, Via};
use devtab_server_client::{Command, ServerError, StreamItem, Window};
use devtabd::api::conn::Conn;
use devtabd::api::{Flow, handle_frame};
use devtabd::clock::{Clock, ManualClock};
use devtabd::config::{Config, ProjectEntry};
use devtabd::journal::DebugLog;
use devtabd::server::{ServerApi, ServerStatus};
use devtabd::state::Supervisor;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

pub fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// A folder under `.state/test-tmp/`, removed when dropped.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(label: &str) -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = workspace()
            .join(".state/test-tmp")
            .join(format!("{label}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir.canonicalize().unwrap())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Builds the fixture repository (`tests/fixtures/make-repo.sh`) in `dir`; returns its canonical root.
pub fn fixture(dir: &Path) -> PathBuf {
    let out = std::process::Command::new("bash")
        .arg(workspace().join("tests/fixtures/make-repo.sh"))
        .arg(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "make-repo.sh: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    dir.join("repo").canonicalize().unwrap()
}

/// The pinned server for tests that need it, or `None` with a message saying why the test is skipped.
pub fn real_server(test: &str) -> Option<PathBuf> {
    match std::env::var_os("DEVTAB_TEST_SERVER").map(PathBuf::from) {
        Some(p) if p.is_file() => Some(p),
        _ => {
            eprintln!(
                "SKIPPED {test}: no pinned openidea-server configured; set DEVTAB_TEST_SERVER to the binary \
                 (SHA-256 in pins/openidea-server.toml)"
            );
            None
        }
    }
}

type Answer = Box<dyn Fn(&Command) -> Result<Value, ServerError> + Send + Sync>;

/// A server that answers from the file system for the commands the policy tests reach, and records every
/// command it is sent.
pub struct FakeServer {
    pub calls: Mutex<Vec<String>>,
    pub answer: Mutex<Option<Answer>>,
}

impl FakeServer {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            answer: Mutex::new(None),
        })
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    pub fn clear(&self) {
        self.calls.lock().unwrap().clear();
    }

    /// Overrides the answers (falls back to the file system for `None`).
    pub fn set_answer(
        &self,
        f: impl Fn(&Command) -> Result<Value, ServerError> + Send + Sync + 'static,
    ) {
        *self.answer.lock().unwrap() = Some(Box::new(f));
    }

    fn default_answer(command: &Command) -> Result<Value, ServerError> {
        Ok(match command {
            Command::FsReadDir { path } => {
                let mut entries = Vec::new();
                for e in std::fs::read_dir(path.as_path()).unwrap().flatten() {
                    let meta = std::fs::symlink_metadata(e.path()).unwrap();
                    let kind = if meta.file_type().is_symlink() {
                        "symlink"
                    } else if meta.is_dir() {
                        "dir"
                    } else {
                        "file"
                    };
                    entries.push(json!({
                        "name": e.file_name().to_string_lossy(),
                        "path": e.path().to_string_lossy(),
                        "kind": kind, "size": meta.len(), "mtimeMs": 0.0, "ignored": false, "hidden": false,
                    }));
                }
                Value::Array(entries)
            }
            Command::FsProbe { path } => {
                json!({"binary": false, "size": std::fs::metadata(path.as_path()).unwrap().len()})
            }
            Command::DocOpen { path } => {
                let text = String::from_utf8_lossy(&std::fs::read(path.as_path()).unwrap())
                    .replace("\r\n", "\n");
                json!({"id": 1, "text": text, "encoding": "utf-8", "hasBom": false, "lineEnding": "lf", "large": false})
            }
            Command::VcsBranchInfo { .. } => {
                json!({"head": "main", "headCommit": "a5c8a8f", "upstream": null, "ahead": 0, "behind": 0})
            }
            Command::HistoryList { .. }
            | Command::VcsStatus
            | Command::FindFiles { .. }
            | Command::VcsLog { .. } => json!([]),
            Command::HistoryListDir { .. } => json!({"entries": [], "deleted": []}),
            _ => Value::Null,
        })
    }
}

impl ServerApi for FakeServer {
    fn invoke(&self, _window: &Window, command: &Command) -> Result<Value, ServerError> {
        self.calls.lock().unwrap().push(command.name().to_owned());
        if let Some(f) = self.answer.lock().unwrap().as_ref() {
            return f(command);
        }
        Self::default_answer(command)
    }

    fn invoke_stream(
        &self,
        window: &Window,
        command: &Command,
    ) -> Result<Receiver<StreamItem>, ServerError> {
        let value = self.invoke(window, command)?;
        let (tx, rx) = mpsc::channel();
        if let Value::Array(items) = value {
            for item in items {
                tx.send(StreamItem::Data(item)).unwrap();
            }
        }
        tx.send(StreamItem::Done(Ok(Value::Null))).unwrap();
        Ok(rx)
    }

    fn status(&self) -> ServerStatus {
        ServerStatus {
            state: devtab_companion_api::methods::ServerRunState::Running,
            version: Some("0.1.44".into()),
            problem: None,
        }
    }
}

/// A supervisor with one project (the fixture), a fake server and a manual clock.
pub struct Harness {
    pub dir: TempDir,
    pub root: PathBuf,
    pub sup: Arc<Supervisor>,
    pub server: Arc<FakeServer>,
    pub clock: Arc<ManualClock>,
    pub conn: Arc<Conn>,
    pub out: Receiver<Vec<u8>>,
    next: AtomicU64,
}

pub const PROJECT: &str = "p_abcdefgh23";

impl Harness {
    /// A harness whose rate limit does not get in the way (the manual clock does not move by itself).
    pub fn new(label: &str) -> Self {
        Self::with_rate(label, 1_000_000)
    }

    pub fn with_rate(label: &str, reads_per_second: u64) -> Self {
        let dir = TempDir::new(label);
        let root = fixture(dir.path());
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let layout = Layout::for_home(&home);
        devtabd::dirs::prepare(&layout).unwrap();
        let mut config = Config::default();
        config.limits.reads_per_second = reads_per_second;
        config.projects.push(ProjectEntry {
            id: PROJECT.into(),
            root: root.clone(),
            class: ProjectClass::View,
            via: Via::Terminal,
            added_ms: 0,
        });
        let server = FakeServer::new();
        let clock = Arc::new(ManualClock::at(1_000_000));
        let dyn_clock: Arc<dyn Clock> = clock.clone();
        let log = Arc::new(DebugLog::new(&layout.logs(), dyn_clock.clone(), false));
        let sup = Supervisor::new(layout, config, server.clone(), dyn_clock, log, None);
        let (tx, out) = mpsc::sync_channel(1024);
        let conn = Arc::new(Conn::new(1, tx, 900 * 1024));
        let h = Self {
            dir,
            root,
            sup,
            server,
            clock,
            conn,
            out,
            next: AtomicU64::new(1),
        };
        let flow = h.send(json!({"type": "hello", "extension": "test", "api": [1]}));
        assert_eq!(flow, Flow::Continue);
        let welcome = h.recv();
        assert!(matches!(welcome, ServerFrame::Welcome(_)), "{welcome:?}");
        h.server.clear();
        h
    }

    pub fn send(&self, frame: Value) -> Flow {
        handle_frame(&self.sup, &self.conn, frame.to_string().as_bytes())
    }

    pub fn recv(&self) -> ServerFrame {
        let bytes = self
            .out
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("a frame");
        serde_json::from_slice(&bytes).unwrap()
    }

    /// One call; its final frame (stream frames skipped).
    pub fn call(&self, method: &str, params: Value) -> ServerFrame {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        self.send(json!({"type": "call", "id": id, "method": method, "params": params}));
        loop {
            match self.recv() {
                ServerFrame::Stream { .. } | ServerFrame::Event { .. } => {}
                other => return other,
            }
        }
    }

    /// The error code of a call, or "ok".
    pub fn code(&self, method: &str, params: Value) -> String {
        match self.call(method, params) {
            ServerFrame::Error { error, .. } => error.code.as_str().to_owned(),
            ServerFrame::Result { .. } => "ok".to_owned(),
            other => panic!("unexpected {other:?}"),
        }
    }

    pub fn result(&self, method: &str, params: Value) -> Value {
        match self.call(method, params) {
            ServerFrame::Result { result, .. } => result,
            other => panic!("{method}: {other:?}"),
        }
    }
}
