//! Shared by the supervisor's tests: throwaway folders under the repository's ignored `.state/`, the fixture
//! repository, a fake server that records every command, a supervisor wired to it, and the real server — the
//! companion's start-up of it in a process of its own (`devtab-server-stdio`), one per test.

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

pub mod update_stand;

use devtab_companion_api::admin::{AdminRequest, AdminResponse};
use devtab_companion_api::envelope::ServerFrame;
use devtab_companion_api::layout::Layout;
use devtab_companion_api::methods::{ProjectClass, Via};
use devtab_server_client::setup::{NewLineEnds, ServerEnv, ServerKeep, prepare_home};
use devtab_server_client::stdio::child_command;
use devtab_server_client::{Command, ServerError, StreamItem, Window};
use devtabd::api::conn::Conn;
use devtabd::api::{Flow, handle_frame};
use devtabd::clock::{Clock, ManualClock};
use devtabd::config::{Config, ProjectEntry};
use devtabd::server::{Failure, ServerApi, ServerStatus, Starter, Transport};
use devtabd::state::Supervisor;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

/// How long a test waits for what must come — a frame, a process, a file a hook writes: only a guard against a
/// hang, never a measure of the machine's speed (a test checks what came, and moves a clock instead of waiting
/// for time to pass).
pub const PATIENCE: std::time::Duration = std::time::Duration::from_secs(120);

/// Polls `ok` until it holds; fails the test after [`PATIENCE`] with `what`.
pub fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + PATIENCE;
    while !ok() {
        assert!(std::time::Instant::now() < deadline, "{what}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// `v` with the keys of every object in alphabetical order, as the contract's vectors are written and compared:
/// `serde_json` keeps the order the keys were put in when another crate of the same build turns on its
/// `preserve_order` (GPUI does, in `cargo test --workspace`), and sorts them otherwise.
pub fn sorted_keys(v: Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut entries: Vec<(String, Value)> = m.into_iter().collect();
            entries.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(k, v)| (k, sorted_keys(v)))
                    .collect(),
            )
        }
        Value::Array(a) => Value::Array(a.into_iter().map(sorted_keys).collect()),
        other => other,
    }
}

pub fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonical()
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
        Self(dir.canonical().unwrap())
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
    let mut command = std::process::Command::new("bash");
    command
        .arg(bash_arg(&workspace().join("tests/fixtures/make-repo.sh")))
        .arg(bash_arg(dir));
    // Git for Windows's `ln -s` copies the target unless told to make a symlink of Windows; `nativestrict` fails
    // rather than copy, so that the fixture's links are links (making one needs developer mode or an
    // administrator, as `symlink` does).
    #[cfg(windows)]
    command.env("MSYS", "winsymlinks:nativestrict");
    let out = command.output().unwrap();
    assert!(
        out.status.success(),
        "make-repo.sh: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    dir.join("repo").canonical().unwrap()
}

/// The companion's start-up of the server as a program of its own (`devtab-server-stdio` of `devtab-server`, built
/// next to `devtabd`). A supervisor built inside a test runs its server there, not in the test's process: the server's
/// library keeps state for the whole process, and the tests of one file share a process.
pub fn test_server() -> PathBuf {
    let program = Path::new(env!("CARGO_BIN_EXE_devtabd")).with_file_name(format!(
        "devtab-server-stdio{}",
        std::env::consts::EXE_SUFFIX
    ));
    assert!(
        program.is_file(),
        "{} is not built: run the workspace's tests (`cargo test --workspace`) or `cargo build -p devtab-server` first",
        program.display()
    );
    program
}

/// `devtab-git` next to the built `devtabd`, as the install puts it there (a link to `devtab`, D52): a `devtabd` a
/// test starts runs its server's git through it by default (`[server] git`), and a server a test starts is given it
/// in `OPENIDEA_GIT` to run that way. Made when missing; `devtab` must be built (`cargo test --workspace`).
pub fn devtab_git() -> PathBuf {
    let devtabd = Path::new(env!("CARGO_BIN_EXE_devtabd"));
    assert!(
        devtabd
            .with_file_name(format!("devtab{}", std::env::consts::EXE_SUFFIX))
            .is_file(),
        "devtab is not built next to devtabd: run the workspace's tests (`cargo test --workspace`) or `cargo build -p \
         devtab-cli` first"
    );
    let link = devtabd.with_file_name(format!("devtab-git{}", std::env::consts::EXE_SUFFIX));
    // Relative, as packaging/install-dev.sh makes it; another test making it at the same moment is as good.
    #[cfg(unix)]
    if std::fs::symlink_metadata(&link).is_err() {
        let _ = std::os::unix::fs::symlink("devtab", &link);
    }
    // Windows: a hard link, as packaging/install-dev.ps1 makes it. A build writes `devtab.exe` anew and the link
    // keeps the old file, so a link that is not `devtab.exe` any more is made again (under another name, then
    // renamed over it: another test may be making it at the same moment).
    #[cfg(windows)]
    {
        let devtab = devtabd.with_file_name("devtab.exe");
        let id = |p: &Path| {
            std::fs::metadata(p)
                .map(|m| devtabd::sys::file_id(p, &m))
                .ok()
        };
        if id(&link).is_none() || id(&link) != id(&devtab) {
            let fresh = link.with_extension(format!("{}.exe", std::process::id()));
            let _ = std::fs::remove_file(&fresh);
            if std::fs::hard_link(&devtab, &fresh).is_ok()
                && std::fs::rename(&fresh, &link).is_err()
            {
                let _ = std::fs::remove_file(&fresh);
            }
        }
    }
    link
}

/// How a supervisor built inside a test starts its server: `program` (`test_server`) over its stdio, with the
/// environment `env` and nothing else, its stderr appended to `log`; its end reported as `devtabd`'s server reports
/// it. New files get the default line ends (LF).
pub fn stdio_server(program: &Path, env: ServerEnv, log: PathBuf) -> Starter {
    stdio_server_with(program, env, log, NewLineEnds::default())
}

/// [`stdio_server`] whose server gives new files `line_ends`, as `devtabd` gives its own server those of `[server]
/// line_separator` (`devtabd::new_line_ends`).
pub fn stdio_server_with(
    program: &Path,
    env: ServerEnv,
    log: PathBuf,
    line_ends: NewLineEnds,
) -> Starter {
    let program = program.to_path_buf();
    Box::new(move |on_end| {
        prepare_home(&env.server_home, line_ends, ServerKeep::default())?;
        let stderr = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)?;
        let mut child = child_command(&program, &env.vars(), stderr)
            .arg("--stdio")
            .spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err(std::io::Error::other("no stdio pipes"));
        };
        let pid = child.id().to_string();
        std::thread::spawn(move || {
            let failure = match child.wait().map(|s| s.code()) {
                Ok(Some(code)) => Failure::Ended(code),
                _ => Failure::Panicked,
            };
            on_end(failure);
        });
        Ok(Transport {
            reader: Box::new(stdout),
            writer: Box::new(stdin),
            kill: Box::new(move || {
                let _ = std::process::Command::new("kill")
                    .args(["-9", &pid])
                    .status();
            }),
        })
    })
}

type Answer = Box<dyn Fn(&Command) -> Result<Value, ServerError> + Send + Sync>;

/// A server that answers from the file system for the commands the policy tests reach, and records every
/// command it is sent.
pub struct FakeServer {
    pub calls: Mutex<Vec<String>>,
    pub answer: Mutex<Option<Answer>>,
    /// Answers of `vcs_line_hunks` by the file's absolute path (the real server diffs; tests name the hunks).
    pub line_hunks: Mutex<std::collections::HashMap<PathBuf, Value>>,
    /// Answer `vcs_file_at` from the repository with plain git (set by `Harness::git_isolated`).
    pub real_file_at: std::sync::atomic::AtomicBool,
    /// Open documents of the writes: id → (path, text).
    docs: Mutex<std::collections::HashMap<u64, (PathBuf, String)>>,
    next_doc: AtomicU64,
}

fn already_exists() -> ServerError {
    ServerError::Ide {
        kind: "alreadyExists".into(),
        message: "exists".into(),
    }
}

impl FakeServer {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            answer: Mutex::new(None),
            line_hunks: Mutex::new(std::collections::HashMap::new()),
            real_file_at: std::sync::atomic::AtomicBool::new(false),
            docs: Mutex::new(std::collections::HashMap::new()),
            next_doc: AtomicU64::new(1),
        })
    }

    /// The writes, done on the file system the way the server does them (LF only; tests of encodings and line
    /// ends run against the pinned server).
    pub fn write_answer(&self, command: &Command) -> Option<Result<Value, ServerError>> {
        Some(match command {
            Command::DocOpen { path } => {
                let text = String::from_utf8_lossy(&std::fs::read(path.as_path()).unwrap())
                    .replace("\r\n", "\n");
                let read_only = std::fs::metadata(path.as_path())
                    .unwrap()
                    .permissions()
                    .readonly();
                let id = self.next_doc.fetch_add(1, Ordering::SeqCst);
                self.docs
                    .lock()
                    .unwrap()
                    .insert(id, (path.as_path().to_path_buf(), text.clone()));
                Ok(
                    json!({"id": id, "text": text, "version": 0, "encoding": "utf-8", "hasBom": false,
                          "lineEnding": "lf", "large": false, "readOnly": read_only}),
                )
            }
            Command::DocEdit { doc, text, .. } => {
                if let Some(entry) = self.docs.lock().unwrap().get_mut(doc) {
                    entry.1.clone_from(text);
                }
                Ok(json!(1))
            }
            Command::DocSave { doc } => {
                let (path, text) = self.docs.lock().unwrap().get(doc).cloned().unwrap();
                std::fs::write(path, text).unwrap();
                Ok(Value::Null)
            }
            Command::DocClose { doc } => {
                self.docs.lock().unwrap().remove(doc);
                Ok(Value::Null)
            }
            Command::FsCreateFile { path } => {
                let p = path.as_path();
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                match std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(p)
                {
                    Ok(_) => Ok(Value::Null),
                    Err(_) => Err(already_exists()),
                }
            }
            Command::FsCreateDir { path } => {
                if path.as_path().exists() {
                    Err(already_exists())
                } else {
                    std::fs::create_dir_all(path.as_path()).unwrap();
                    Ok(Value::Null)
                }
            }
            Command::FsRename { from, to } => {
                let same = std::fs::metadata(to.as_path())
                    .ok()
                    .zip(std::fs::metadata(from.as_path()).ok())
                    .is_some_and(|(a, b)| {
                        devtabd::sys::file_id(to.as_path(), &a)
                            == devtabd::sys::file_id(from.as_path(), &b)
                    });
                if std::fs::symlink_metadata(to.as_path()).is_ok() && !same {
                    Err(already_exists())
                } else {
                    std::fs::create_dir_all(to.as_path().parent().unwrap()).unwrap();
                    std::fs::rename(from.as_path(), to.as_path()).unwrap();
                    Ok(Value::Null)
                }
            }
            _ => return None,
        })
    }

    /// `vcs_file_at` from the repository holding `path`, read with plain git (the fixture's own configuration).
    pub fn file_at(path: &Path, rev: &devtab_server_client::commands::Rev) -> Value {
        use devtab_server_client::commands::Rev;
        let mut dir = path.parent().unwrap().to_path_buf();
        while !dir.join(".git").exists() {
            dir = dir.parent().unwrap().to_path_buf();
        }
        let rel = slashed(path.strip_prefix(&dir).unwrap());
        let spec = match rev {
            Rev::Head => format!("HEAD:{rel}"),
            Rev::Index => format!(":0:{rel}"),
            Rev::Commit(c) => format!("{c}:{rel}"),
        };
        let out = plain_git(&dir, &["cat-file", "blob", &spec]);
        if out.status.success() {
            Value::String(String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"))
        } else {
            Value::Null
        }
    }

    /// `vcs_revision_children` from the repository `repo`, read with plain git: the folder's entries in the
    /// commit, as the server lists them; an error when the commit has no such folder.
    pub fn revision_children(
        repo: &Path,
        revision: &devtab_server_client::commands::Rev,
        directory: &Path,
    ) -> Result<Value, ServerError> {
        use devtab_server_client::commands::Rev;
        let folder = slashed(directory.strip_prefix(repo).unwrap());
        let rev = match revision {
            Rev::Head | Rev::Index => "HEAD".to_owned(),
            Rev::Commit(c) => c.clone(),
        };
        let tree = if folder.is_empty() {
            rev
        } else {
            format!("{rev}:{folder}")
        };
        let out = plain_git(repo, &["ls-tree", "--", &tree]);
        if !out.status.success() {
            return Err(ServerError::Ide {
                kind: "notFound".into(),
                message: "no such folder in the commit".into(),
            });
        }
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        Ok(Value::Array(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .filter_map(|line| {
                    let (meta, name) = line.split_once('\t')?;
                    let slash = if meta.starts_with("040000 ") { "/" } else { "" };
                    Some(Value::String(format!("{prefix}{name}{slash}")))
                })
                .collect(),
        ))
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

    pub fn default_answer(command: &Command) -> Result<Value, ServerError> {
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
            Command::VcsBranchInfo { .. } => {
                json!({"head": "main", "headCommit": "a5c8a8f", "upstream": null, "ahead": 0, "behind": 0})
            }
            Command::HistoryList { .. }
            | Command::VcsStatus
            | Command::FindFiles { .. }
            | Command::VcsLog { .. } => json!([]),
            Command::HistoryListDir { .. } => json!({"entries": [], "deleted": []}),
            // No repository, unless a test answers otherwise.
            Command::VcsRoots => json!([]),
            // An index that is built and knows nothing, unless a test answers otherwise.
            Command::FindSymbols { .. } => json!([]),
            Command::IndexStatus => json!({"indexing": false, "files": 0, "symbols": 0}),
            // Every commit holds every file, unless a test answers otherwise.
            Command::VcsRevisionChildren { directory, .. } => {
                let names: Vec<Value> =
                    std::fs::read_dir(directory.as_path()).map_or_default(|entries| {
                        entries
                            .flatten()
                            .map(|e| Value::String(e.file_name().to_string_lossy().into_owned()))
                            .collect()
                    });
                Value::Array(names)
            }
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
        if let Some(answer) = self.write_answer(command) {
            return answer;
        }
        if let Command::VcsLineHunks { path } = command
            && let Some(v) = self.line_hunks.lock().unwrap().get(path.as_path())
        {
            return Ok(v.clone());
        }
        if let Command::VcsFileAt { path, rev } = command
            && self.real_file_at.load(Ordering::SeqCst)
        {
            return Ok(Self::file_at(path.as_path(), rev));
        }
        if let Command::VcsRevisionChildren {
            repo,
            revision,
            directory,
        } = command
            && self.real_file_at.load(Ordering::SeqCst)
        {
            return Self::revision_children(repo.as_path(), revision, directory.as_path());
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
    /// The browser part's system: the harness's home and an empty applications folder, a launcher that records.
    pub browser: Arc<ScriptedBrowser>,
    /// What a click in a terminal's output is handed to: records, opens nothing.
    pub opener: Arc<RecordingOpener>,
    next: AtomicU64,
}

/// The system's file manager, default browser and default program for tests (`sys::Opener`): records what each was
/// given and answers what the test set. Nothing is ever opened.
#[derive(Default)]
pub struct RecordingOpener {
    /// `("reveal" | "address" | "file", the one argument)`, in order.
    pub calls: Mutex<Vec<(&'static str, String)>>,
    /// What every call answers; `None`: it opened.
    pub fails: Mutex<Option<devtabd::sys::Unavailable>>,
    /// Whether this system refuses a browser the foreground (`page.bringForward` is offered); off, as on macOS and
    /// Linux.
    pub brings_forward: std::sync::atomic::AtomicBool,
    /// The relays whose browser was to come forward, in order.
    pub forward: Mutex<Vec<i32>>,
}

impl RecordingOpener {
    pub fn calls(&self) -> Vec<(&'static str, String)> {
        self.calls.lock().unwrap().clone()
    }

    pub fn fail_with(&self, why: Option<devtabd::sys::Unavailable>) {
        *self.fails.lock().unwrap() = why;
    }

    fn record(
        &self,
        what: &'static str,
        argument: String,
    ) -> Result<(), devtabd::sys::Unavailable> {
        self.calls.lock().unwrap().push((what, argument));
        self.fails.lock().unwrap().map_or(Ok(()), Err)
    }
}

impl devtabd::sys::Opener for RecordingOpener {
    fn reveal(&self, path: &Path) -> Result<(), devtabd::sys::Unavailable> {
        self.record("reveal", path.to_string_lossy().into_owned())
    }

    fn open_address(&self, url: &str) -> Result<(), devtabd::sys::Unavailable> {
        self.record("address", url.to_owned())
    }

    fn open_file(&self, path: &Path) -> Result<(), devtabd::sys::Unavailable> {
        self.record("file", path.to_string_lossy().into_owned())
    }

    fn brings_forward(&self) -> bool {
        self.brings_forward
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    fn bring_forward(&self, relay: i32) -> bool {
        self.forward.lock().unwrap().push(relay);
        true
    }
}

/// What a scripted launch does: given the launch's number (from 1) and its arguments.
pub type OnLaunch = Box<dyn Fn(usize, &[String]) + Send + Sync>;

/// A browser system for tests: fake roots, a launcher that records each command line (and the clock's time) and
/// runs `on_launch` instead of a browser, notifications recorded. Nothing is ever started.
pub struct ScriptedBrowser {
    pub roots: Mutex<devtabd::browser::Roots>,
    pub clock: Arc<ManualClock>,
    pub launches: Mutex<Vec<(PathBuf, Vec<String>, u64)>>,
    pub notes: Mutex<Vec<String>>,
    pub on_launch: Mutex<Option<OnLaunch>>,
    pub fail: std::sync::atomic::AtomicBool,
}

impl ScriptedBrowser {
    pub fn launches(&self) -> Vec<(PathBuf, Vec<String>, u64)> {
        self.launches.lock().unwrap().clone()
    }

    pub fn notes(&self) -> Vec<String> {
        self.notes.lock().unwrap().clone()
    }

    pub fn on_launch(&self, f: impl Fn(usize, &[String]) + Send + Sync + 'static) {
        *self.on_launch.lock().unwrap() = Some(Box::new(f));
    }

    /// Finds the profile folders the way `search` says, whatever the system's way.
    pub fn search(&self, search: devtabd::browser::ProfileSearch) {
        self.roots.lock().unwrap().profiles = search;
    }
}

impl devtabd::browser::BrowserSystem for ScriptedBrowser {
    fn roots(&self) -> devtabd::browser::Roots {
        self.roots.lock().unwrap().clone()
    }

    fn launch(&self, exe: &Path, args: &[String]) -> std::io::Result<()> {
        let n = {
            let mut l = self.launches.lock().unwrap();
            l.push((exe.to_path_buf(), args.to_vec(), self.clock.now_ms()));
            l.len()
        };
        if self.fail.load(Ordering::SeqCst) {
            return Err(std::io::Error::other("scripted failure"));
        }
        if let Some(f) = self.on_launch.lock().unwrap().as_ref() {
            f(n, args);
        }
        Ok(())
    }

    fn notify(&self, _title: &str, body: &str) -> bool {
        self.notes.lock().unwrap().push(body.to_owned());
        false
    }
}

/// A browser system that finds no executable and starts nothing, for supervisors built outside the harness.
pub struct NoBrowser(pub PathBuf);

impl devtabd::browser::BrowserSystem for NoBrowser {
    fn roots(&self) -> devtabd::browser::Roots {
        devtabd::browser::Roots {
            home: self.0.clone(),
            applications: Vec::new(),
            profiles: devtabd::sys::browsers::PROFILE_SEARCH,
        }
    }

    fn launch(&self, _exe: &Path, _args: &[String]) -> std::io::Result<()> {
        Err(std::io::Error::other("no browser in tests"))
    }

    fn notify(&self, _title: &str, _body: &str) -> bool {
        false
    }
}

/// The menu bar program's end of `folder-window`: the test is the program, and the person at its window.
pub struct MenuBar {
    stream: devtabd::sys::UnixStream,
    served: std::thread::JoinHandle<()>,
}

impl MenuBar {
    /// Starts a program that can show the window; the supervisor knows it when this returns.
    pub fn start(sup: &Arc<Supervisor>) -> Self {
        let (ours, theirs) = devtabd::sys::UnixStream::pair().unwrap();
        Self::served(sup, ours, theirs)
    }

    /// A program that reads nothing more, with no room left for the supervisor's next request, which therefore waits.
    /// Also the supervisor's end, to be kept as long as the program is.
    #[cfg(unix)]
    pub fn start_stuck(sup: &Arc<Supervisor>) -> (Self, devtabd::sys::UnixStream) {
        use std::io::Write as _;
        let (ours, theirs) = devtabd::sys::UnixStream::pair().unwrap();
        let mut way = theirs.try_clone().unwrap();
        let bar = Self::served(sup, ours, theirs);
        // By a short wait for room, not `set_nonblocking`: that is one for both ends of the clone, and the supervisor,
        // not yet reading, would take the program for gone.
        let wait = way.write_timeout().unwrap();
        way.set_write_timeout(Some(std::time::Duration::from_millis(20)))
            .unwrap();
        for size in [1024, 1] {
            let full = loop {
                if let Err(e) = way.write(&vec![0; size]) {
                    break e;
                }
            };
            assert_eq!(full.kind(), std::io::ErrorKind::WouldBlock, "{full}");
        }
        way.set_write_timeout(wait).unwrap();
        (bar, way)
    }

    fn served(
        sup: &Arc<Supervisor>,
        mut ours: devtabd::sys::UnixStream,
        theirs: devtabd::sys::UnixStream,
    ) -> Self {
        ours.set_read_timeout(Some(PATIENCE)).unwrap();
        let before = sup.folder_window.programs();
        let served = {
            let sup = sup.clone();
            std::thread::spawn(move || devtabd::folder_window::serve(&sup, theirs))
        };
        let answer = devtab_companion_api::frames::read_frame(&mut ours, 1 << 16).unwrap();
        let answer: AdminResponse = serde_json::from_slice(&answer.unwrap()).unwrap();
        assert_eq!(answer, AdminResponse::Ok { result: json!({}) });
        wait_until("the supervisor knows the program", || {
            sup.folder_window.programs() > before
        });
        // The pages are told just after that; `state` waits until they were, so that the news is not met later as a
        // frame the test did not expect.
        sup.folder_window.state();
        Self {
            stream: ours,
            served,
        }
    }

    /// The next request for the window, waited for.
    pub fn asked(&mut self) -> Value {
        let frame = devtab_companion_api::frames::read_frame(&mut self.stream, 1 << 16).unwrap();
        serde_json::from_slice(&frame.expect("the connection is open")).unwrap()
    }

    pub fn answer(&mut self, answer: Value) {
        devtab_companion_api::frames::write_frame(
            &mut self.stream,
            answer.to_string().as_bytes(),
            1 << 16,
        )
        .unwrap();
    }

    /// The person chooses this folder.
    pub fn choose(&mut self, folder: &Path) {
        self.answer(json!({"outcome": "chosen", "path": folder}));
    }

    /// The program ends; the supervisor is done with it when this returns.
    pub fn end(self) {
        drop(self.stream);
        self.served.join().unwrap();
    }

    /// The supervisor closed the connection.
    pub fn closed(mut self) {
        let frame = devtab_companion_api::frames::read_frame(&mut self.stream, 1 << 16);
        assert!(!matches!(frame, Ok(Some(_))), "{frame:?}");
        self.served.join().unwrap();
    }
}

pub const PROJECT: &str = "p_abcdefgh23";

impl Harness {
    /// A harness whose rate limit does not get in the way (the manual clock does not move by itself).
    pub fn new(label: &str) -> Self {
        Self::with_rate(label, 1_000_000)
    }

    pub fn with_rate(label: &str, reads_per_second: u64) -> Self {
        Self::with_config(label, |c| c.limits.reads_per_second = reads_per_second)
    }

    /// A harness whose project is writable ("mine", from the terminal).
    pub fn mine(label: &str) -> Self {
        Self::mine_with(label, |_| {})
    }

    /// A writable project whose changes outside the page the server's own history records, as before the companion's
    /// own watching (`[history] watch = "server"`, kept for one release): for the tests of that way.
    pub fn mine_server(label: &str) -> Self {
        Self::mine_with(label, |c| {
            c.history.watch = devtab_companion_api::admin::HistoryWatch::Server;
        })
    }

    /// The same, with the configuration changed first.
    pub fn mine_with(label: &str, change: impl FnOnce(&mut Config)) -> Self {
        Self::with_config(label, |c| {
            c.projects[0].class = ProjectClass::Mine;
            change(c);
        })
    }

    /// A harness whose configuration `change` adjusts (the rate limits and the disk floor out of the way first).
    pub fn with_config(label: &str, change: impl FnOnce(&mut Config)) -> Self {
        Self::build(label, change, None)
    }

    /// A harness whose `browser.sock` accepts `relay` as the relay (the harness's own supervisor has none).
    pub fn with_relay(label: &str, relay: PathBuf) -> Self {
        Self::build(label, |_| {}, Some(relay))
    }

    fn build(label: &str, change: impl FnOnce(&mut Config), relay: Option<PathBuf>) -> Self {
        let dir = TempDir::new(label);
        let root = fixture(dir.path());
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let layout = Layout::for_home(&home);
        devtabd::dirs::prepare(&layout).unwrap();
        let mut config = Config::default();
        config.limits.reads_per_second = 1_000_000;
        config.limits.completions_per_second = 1_000_000;
        config.limits.writes_per_second = 1_000_000;
        config.limits.terminal_calls_per_second = 1_000_000;
        config.limits.terminal_resolves_per_second = 1_000_000;
        // Tests do not depend on the machine's free space; `disk-low` has its own test.
        config.limits.disk_floor_bytes = 0;
        config.projects.push(ProjectEntry {
            id: PROJECT.into(),
            root: root.clone(),
            class: ProjectClass::View,
            via: Via::Terminal,
            added_ms: 0,
            env: devtabd::config::ProjectEnv::default(),
        });
        change(&mut config);
        let server = FakeServer::new();
        let clock = Arc::new(ManualClock::at(1_000_000));
        let dyn_clock: Arc<dyn Clock> = clock.clone();
        let sup = Supervisor::new(layout, config, server.clone(), dyn_clock, relay);
        // Never the machine's browsers: the harness's home and an applications folder of its own.
        let apps = dir.path().join("Applications");
        std::fs::create_dir_all(&apps).unwrap();
        let browser = Arc::new(ScriptedBrowser {
            roots: Mutex::new(devtabd::browser::Roots {
                home: home.clone(),
                applications: vec![apps],
                // The system's way; a test of the other way sets it (`ScriptedBrowser::search`).
                profiles: devtabd::sys::browsers::PROFILE_SEARCH,
            }),
            clock: clock.clone(),
            launches: Mutex::new(Vec::new()),
            notes: Mutex::new(Vec::new()),
            on_launch: Mutex::new(None),
            fail: std::sync::atomic::AtomicBool::new(false),
        });
        sup.set_browser_system(browser.clone());
        // No extension in a store, whatever this version knows; a test of one sets it.
        sup.set_store_ids(&[]);
        let opener = Arc::new(RecordingOpener::default());
        sup.set_opener(opener.clone());
        let (tx, out) = mpsc::sync_channel(1024);
        let conn = Arc::new(Conn::new(1, tx, 900 * 1024, Some(false)));
        let h = Self {
            dir,
            root,
            sup,
            server,
            clock,
            conn,
            out,
            browser,
            opener,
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
        let bytes = self.out.recv_timeout(PATIENCE).expect("a frame");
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

    /// The error of a call (panics on a result).
    pub fn error(&self, method: &str, params: Value) -> devtab_companion_api::errors::ErrorBody {
        match self.call(method, params) {
            ServerFrame::Error { error, .. } => error,
            other => panic!("{method}: expected an error, got {other:?}"),
        }
    }

    /// The page's confirmations go to a scripted confirmer.
    pub fn script(&self, confirmer: Arc<devtabd::confirm::ScriptedConfirmer>) {
        self.sup.set_browser_confirmer(confirmer);
    }

    /// A `devtab` request, from `cwd`, confirmed (when it needs it) by `confirmer`.
    pub fn admin(
        &self,
        request: AdminRequest,
        cwd: Option<&Path>,
        confirmer: &dyn devtabd::confirm::Confirmer,
    ) -> AdminResponse {
        devtabd::admin::handle(
            &self.sup,
            &request,
            &devtabd::admin::AdminCaller {
                cwd: cwd.map(Path::to_path_buf),
                sandboxed: Some(false),
            },
            confirmer,
        )
    }

    /// The same, without a terminal to confirm on.
    pub fn admin_no_tty(&self, request: AdminRequest, cwd: Option<&Path>) -> AdminResponse {
        let none = devtabd::confirm::TtyConfirmer::new(false, Box::new(NoPrompt));
        self.admin(request, cwd, &none)
    }

    /// The code of a `devtab` request's answer, or "ok".
    #[allow(clippy::unused_self)] // a method, so that tests read `h.admin_code(…)`
    pub fn admin_code(&self, answer: &AdminResponse) -> String {
        match answer {
            AdminResponse::Ok { .. } => "ok".into(),
            AdminResponse::Error { code, .. } => code.clone(),
            AdminResponse::Confirm { .. } => "confirm".into(),
        }
    }

    /// The home folder of the harness's supervisor.
    pub fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    /// The terminal's sessions on the stand-in PTY: no program ever starts. Their shell is `/bin/sh` (on Windows the
    /// system's), their home the harness's; only the shell's name is used: the stand-in runs nothing.
    pub fn fake_terminals(&self) -> Arc<devtabd::terminal::pty::FakePtyHost> {
        let host = devtabd::terminal::pty::FakePtyHost::new();
        self.sup.terminals.set_pty_host(host.clone());
        self.sup
            .terminals
            .set_launch(devtabd::terminal::shell::Launch {
                vars: vec![
                    ("HOME".into(), self.home().into_os_string()),
                    ("USERPROFILE".into(), self.home().into_os_string()),
                    ("SHELL".into(), "/bin/sh".into()),
                ],
            });
        host
    }

    /// A folder as the companion's commands for a terminal write it, written here on its own: on unix `~/…` under
    /// the harness's home or the whole path, which needs no quotes for the harness's folders; on Windows the whole
    /// path, in double quotes unless it is all letters, digits and `_./\-:`.
    pub fn folder_word(&self, folder: &Path) -> String {
        if cfg!(windows) {
            let path = folder.display().to_string();
            if path
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_./\\-:".contains(c))
            {
                path
            } else {
                format!("\"{path}\"")
            }
        } else {
            let display = self.sup.layout.display(folder);
            assert!(
                display
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "~_./-+@%:,".contains(c)),
                "the harness's folder needs quotes: {display}"
            );
            display
        }
    }

    /// The git command for a terminal that the companion names for `folder`: `git -C <folder> <rest>` on every
    /// system.
    pub fn git_command(&self, folder: &Path, rest: &str) -> String {
        format!("git -C {} {rest}", self.folder_word(folder))
    }

    /// The `devtab` command for a terminal that runs in `folder`: `cd <folder> && devtab <rest>` on unix,
    /// `pushd <folder> && devtab <rest>` on Windows (cmd changes the drive with `pushd`, not with `cd`).
    pub fn devtab_command(&self, folder: &Path, rest: &str) -> String {
        let go = if cfg!(windows) { "pushd" } else { "cd" };
        format!("{go} {} && devtab {rest}", self.folder_word(folder))
    }

    /// The effective class and via of a project, as `projects.list` says.
    pub fn class_of(&self, id: &str) -> (String, String) {
        let list = self.result("projects.list", json!({}));
        let p = list
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap_or_else(|| panic!("{id} is not listed: {list}"));
        (
            p["class"].as_str().unwrap().to_owned(),
            p["via"].as_str().unwrap().to_owned(),
        )
    }

    /// The id of the project at `root`, if added.
    pub fn id_of(&self, root: &Path) -> Option<String> {
        devtabd::state::lock(&self.sup.config)
            .project_by_root(&root.canonical().ok()?)
            .map(|p| p.id.clone())
    }

    /// The journal's lines.
    pub fn journal(&self) -> Vec<String> {
        self.sup.journal.tail(10_000)
    }

    /// The `detail` of each journal line that has one, parsed. Compare these, not the text: the order of a detail's
    /// fields is the order they were put in when another crate of the same build turns on `serde_json`'s
    /// `preserve_order` (GPUI does, in `cargo test --workspace`), and alphabetical otherwise.
    pub fn journal_details(&self) -> Vec<Value> {
        self.journal()
            .iter()
            .filter_map(|line| {
                let action: Value = serde_json::from_str(line).expect("a journal line is JSON");
                action.get("detail").cloned()
            })
            .collect()
    }

    /// Whether a journal line's `detail` has each of `fields` with that value, in any order.
    pub fn journal_has_detail(&self, fields: &Value) -> bool {
        let fields = fields.as_object().expect("the fields are an object");
        self.journal_details().iter().any(|detail| {
            detail
                .as_object()
                .is_some_and(|d| fields.iter().all(|(k, v)| d.get(k) == Some(v)))
        })
    }
}

/// A prompter for tests that are never asked.
pub struct NoPrompt;

impl devtabd::confirm::tty::Prompter for NoPrompt {
    fn ask(&mut self, _lines: &[String], _answer: &str) -> Option<String> {
        panic!("asked without a terminal")
    }
}

/// A terminal on which the person types the given lines.
pub struct Types(
    pub std::collections::VecDeque<&'static str>,
    pub Arc<Mutex<Vec<Vec<String>>>>,
);

impl devtabd::confirm::tty::Prompter for Types {
    fn ask(&mut self, lines: &[String], _answer: &str) -> Option<String> {
        self.1.lock().unwrap().push(lines.to_vec());
        self.0.pop_front().map(str::to_owned)
    }
}

/// A terminal confirmer typing `lines`; the questions it was asked land in the returned list.
pub fn tty(
    lines: &[&'static str],
) -> (devtabd::confirm::TtyConfirmer, Arc<Mutex<Vec<Vec<String>>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    (
        devtabd::confirm::TtyConfirmer::new(
            true,
            Box::new(Types(lines.iter().copied().collect(), asked.clone())),
        ),
        asked,
    )
}

/// A folder that passes the root rules (a `.git` folder is all they look for), created under `dir`.
pub fn repo(dir: &Path, rel: &str) -> PathBuf {
    let root = dir.join(rel);
    std::fs::create_dir_all(root.join(".git")).unwrap();
    root.canonical().unwrap()
}

/// A stand-in login shell: exports what `rc` holds (a secret among them), records its working folder in
/// `pwd`, then runs the companion's `-ilc` script — the real login shell never runs in a test.
#[cfg(unix)]
pub fn fake_shell(dir: &Path, rc: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).unwrap();
    let shell = dir.join("fake-shell");
    std::fs::write(
        &shell,
        format!(
            "#!/bin/sh\npwd -P > '{pwd}'\n{rc}\n[ \"$1\" = \"-ilc\" ] || exit 9\nexec /bin/sh -c \"$2\"\n",
            pwd = dir.join("pwd").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    shell
}

/// git as the tests run it themselves: in `dir`, away from the machine's configuration (no system file, an empty
/// global one, a home folder that does not exist), with a fixed identity.
pub fn plain_git(dir: &Path, args: &[&str]) -> std::process::Output {
    plain_git_command(dir, args).output().unwrap()
}

/// The command of [`plain_git`], for a test that gives it its input or starts it itself.
pub fn plain_git_command(dir: &Path, args: &[&str]) -> std::process::Command {
    #[cfg(unix)]
    let (git, path, null) = ("/usr/bin/git", "/usr/bin:/bin".to_owned(), "/dev/null");
    // Windows: Git for Windows in its default place, the system's folders, `NUL`; and `SystemRoot`, which every
    // process of Windows needs.
    #[cfg(windows)]
    let (git, path, null) = (
        devtabd::sys::folders::DEFAULT_GIT,
        devtabd::sys::folders::DEFAULT_TOOL_PATH.join(devtabd::sys::PATH_SEPARATOR),
        "NUL",
    );
    let mut command = std::process::Command::new(git);
    command
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("PATH", path)
        .env("HOME", dir.join(".no-home"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", null)
        .env("GIT_AUTHOR_NAME", "Fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "Fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid");
    // Windows: `SystemRoot`, which every process needs, and the temporary folder, where git writes a signature it
    // checks (without one Windows names its own folder, which the person may not write).
    #[cfg(windows)]
    for name in ["SystemRoot", "TEMP", "TMP"] {
        command.env(name, std::env::var_os(name).unwrap_or_default());
    }
    command
}

/// The same, asserting success; its stdout.
pub fn git_ok(dir: &Path, args: &[&str]) -> String {
    let out = plain_git(dir, args);
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

impl Harness {
    /// Points the companion's own git away from the machine's configuration: the test's home folder (with a
    /// `.gitconfig` naming a test identity, or none), no system file. The person's configuration, identity, hooks,
    /// helpers and keys are never read.
    pub fn git_isolated(&self, identity: bool) {
        let home = self.home();
        let gitconfig = home.join(".gitconfig");
        let text = if identity {
            "[user]\n\tname = Test Person\n\temail = test@example.invalid\n[commit]\n\tgpgsign = false\n"
        } else {
            "[user]\n\tuseConfigOnly = true\n[commit]\n\tgpgsign = false\n"
        };
        std::fs::write(&gitconfig, text).unwrap();
        self.server.real_file_at.store(true, Ordering::SeqCst);
        self.sup.set_git_base(devtabd::env::compose::Base {
            home: home.clone(),
            from_process: vec![
                ("USER".into(), "tester".into()),
                (
                    "TMPDIR".into(),
                    std::env::temp_dir().to_string_lossy().into_owned(),
                ),
            ],
            test_only: vec![
                ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
                (
                    "GIT_CONFIG_GLOBAL".into(),
                    gitconfig.to_string_lossy().into_owned(),
                ),
            ],
        });
    }

    /// The hunks the fake server answers for a file of the project.
    pub fn line_hunks(&self, rel: &str, hunks: Value) {
        self.server
            .line_hunks
            .lock()
            .unwrap()
            .insert(self.root.join(rel), hunks);
    }

    /// Another page's connection, through a relay that names `origin` first (none: a relay that names none).
    pub fn page(&self, id: u64, origin: Option<&str>) -> Page {
        self.page_with(
            id,
            origin,
            json!({"type": "hello", "extension": "test", "api": [1]}),
        )
    }

    /// The same, with its own `hello` frame.
    pub fn page_with(&self, id: u64, origin: Option<&str>, hello: Value) -> Page {
        self.page_of(id, origin, hello, Some(false))
    }

    /// The same, with the `welcome` it got.
    #[allow(dead_code)] // not every test file uses every helper
    pub fn page_welcomed(
        &self,
        id: u64,
        origin: Option<&str>,
        hello: Value,
    ) -> (Page, devtab_companion_api::envelope::Welcome) {
        self.page_greeted(id, origin, hello, Some(false))
    }

    /// The companion stopped and started again in the same home: what it keeps on disk is read again, the profiles are
    /// looked at as `devtabd` does at its start (`config_read`), and no page is connected.
    #[allow(dead_code)]
    pub fn restart(&mut self, config_read: bool) {
        let config = self.sup.config.lock().unwrap().clone();
        let clock: Arc<dyn Clock> = self.clock.clone();
        let sup = Supervisor::new(
            self.sup.layout.clone(),
            config,
            self.server.clone(),
            clock,
            None,
        );
        sup.set_browser_system(self.browser.clone());
        sup.set_store_ids(&[]);
        sup.set_opener(self.opener.clone());
        sup.profiles_started(config_read);
        let (tx, out) = mpsc::sync_channel(1024);
        self.sup = sup;
        self.conn = Arc::new(Conn::new(1, tx, 900 * 1024, Some(false)));
        self.out = out;
        self.send(json!({"type": "hello", "extension": "test", "api": [1]}));
        assert!(matches!(self.recv(), ServerFrame::Welcome(_)));
    }

    /// A page whose relay the system judged `sandboxed` (`None`: the system cannot tell).
    pub fn page_with_peer(&self, id: u64, sandboxed: Option<bool>) -> Page {
        self.page_of(
            id,
            None,
            json!({"type": "hello", "extension": "test", "api": [1]}),
            sandboxed,
        )
    }

    fn page_of(
        &self,
        id: u64,
        origin: Option<&str>,
        hello: Value,
        sandboxed: Option<bool>,
    ) -> Page {
        self.page_greeted(id, origin, hello, sandboxed).0
    }

    fn page_greeted(
        &self,
        id: u64,
        origin: Option<&str>,
        hello: Value,
        sandboxed: Option<bool>,
    ) -> (Page, devtab_companion_api::envelope::Welcome) {
        let (tx, out) = mpsc::sync_channel(1024);
        let conn = Arc::new(
            Conn::new(id, tx, 900 * 1024, sandboxed).of_relay(100 + i32::try_from(id).unwrap()),
        );
        if let Some(origin) = origin {
            let relay = json!({"type": "relay", "origin": origin}).to_string();
            assert_eq!(
                handle_frame(&self.sup, &conn, relay.as_bytes()),
                Flow::Continue
            );
        }
        let page = Page {
            sup: self.sup.clone(),
            conn,
            out,
            next: AtomicU64::new(1),
        };
        page.send(hello);
        match page.recv() {
            ServerFrame::Welcome(welcome) => (page, welcome),
            other => panic!("not a welcome: {other:?}"),
        }
    }

    /// `devtab open` from the terminal: its answer.
    pub fn open(&self, path: &Path, read_only: bool) -> AdminResponse {
        self.admin_no_tty(
            AdminRequest::Open {
                path: path.to_string_lossy().into_owned(),
                line: None,
                column: None,
                read_only,
            },
            None,
        )
    }

    /// The same, which must succeed: its result.
    pub fn opened(&self, path: &Path) -> Value {
        match self.open(path, false) {
            AdminResponse::Ok { result } => result,
            other => panic!("open {}: {other:?}", path.display()),
        }
    }
}

/// A page connected to the harness's supervisor.
pub struct Page {
    sup: Arc<Supervisor>,
    pub conn: Arc<Conn>,
    out: Receiver<Vec<u8>>,
    next: AtomicU64,
}

impl Page {
    pub fn send(&self, frame: Value) -> Flow {
        handle_frame(&self.sup, &self.conn, frame.to_string().as_bytes())
    }

    pub fn recv(&self) -> ServerFrame {
        let bytes = self.out.recv_timeout(PATIENCE).expect("a frame");
        serde_json::from_slice(&bytes).unwrap()
    }

    /// The next frame as it was sent.
    pub fn recv_raw(&self) -> Vec<u8> {
        self.out.recv_timeout(PATIENCE).expect("a frame")
    }

    /// One call's final frame; events that came meanwhile are dropped.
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

    pub fn result(&self, method: &str, params: Value) -> Value {
        match self.call(method, params) {
            ServerFrame::Result { result, .. } => result,
            other => panic!("{method}: {other:?}"),
        }
    }

    pub fn code(&self, method: &str, params: Value) -> String {
        match self.call(method, params) {
            ServerFrame::Error { error, .. } => error.code.as_str().to_owned(),
            ServerFrame::Result { .. } => "ok".to_owned(),
            other => panic!("unexpected {other:?}"),
        }
    }

    pub fn error(&self, method: &str, params: Value) -> devtab_companion_api::errors::ErrorBody {
        match self.call(method, params) {
            ServerFrame::Error { error, .. } => error,
            other => panic!("{method}: expected an error, got {other:?}"),
        }
    }

    /// The frame waiting now, if any (an event sent without a call).
    pub fn waiting(&self) -> Option<ServerFrame> {
        self.out
            .try_recv()
            .ok()
            .map(|bytes| serde_json::from_slice(&bytes).unwrap())
    }

    /// Waits for an event of this name: the names of the events before it, and its data.
    pub fn until(&self, wanted: &str) -> (Vec<String>, Value) {
        let mut before = Vec::new();
        loop {
            match self.recv() {
                ServerFrame::Event { name, data, .. } if name == wanted => return (before, data),
                ServerFrame::Event { name, .. } => before.push(name),
                other => panic!("not an event: {other:?}"),
            }
        }
    }

    /// The token of an `open.requested` event waiting now.
    pub fn open_requested(&self) -> Option<String> {
        match self.waiting()? {
            ServerFrame::Event { name, data, .. } if name == "open.requested" => {
                data["token"].as_str().map(str::to_owned)
            }
            other => panic!("not open.requested: {other:?}"),
        }
    }

    /// `page.activity`.
    pub fn focused(&self, visible: bool, focused_at: u64) {
        assert_eq!(
            self.code(
                "page.activity",
                json!({"visible": visible, "focusedAt": focused_at})
            ),
            "ok"
        );
    }
}

/// The home folder's private folder on this system, which never holds a project (`Library` on macOS, `.config` on
/// Linux: the first of `sys::folders::PRIVATE_IN_HOME`).
#[allow(dead_code)] // not every test file uses every helper
pub fn private_folder() -> &'static str {
    devtabd::sys::folders::PRIVATE_IN_HOME[0]
}

/// A system folder of this machine that never holds a project: the first of `sys::folders::SYSTEM_WITHOUT_PROJECTS`
/// that exists (`/usr` on Linux, `/System` on macOS, `C:\Windows` on Windows).
#[allow(dead_code)]
pub fn system_folder() -> &'static Path {
    devtabd::sys::folders::SYSTEM_WITHOUT_PROJECTS
        .iter()
        .map(Path::new)
        .find(|p| p.is_dir())
        .expect("a system folder of this machine")
}

/// The root of the file system `path` is on: `/` on macOS and Linux, its drive's root (`D:\`) on Windows.
#[allow(dead_code)]
pub fn file_system_root(path: &Path) -> PathBuf {
    path.ancestors().last().unwrap_or(path).to_path_buf()
}

/// A file under the home folder that runs by itself, inside a folder of such files, on this system.
#[allow(dead_code)]
#[cfg(target_os = "macos")]
pub const AGENT_FILE: &str = "Library/LaunchAgents/com.example.test.plist";
#[allow(dead_code)]
#[cfg(target_os = "linux")]
pub const AGENT_FILE: &str = ".config/autostart/com.example.test.desktop";
#[allow(dead_code)]
#[cfg(target_os = "windows")]
pub const AGENT_FILE: &str =
    "AppData/Roaming/Microsoft/Windows/Start Menu/Programs/Startup/example.cmd";

/// A file of Chrome's default profile, relative to the home folder, where this system keeps it.
#[allow(dead_code)]
pub fn chrome_file(name: &str) -> String {
    format!(
        "{}/Default/{name}",
        devtabd::sys::browsers::data_in_home(devtab_companion_api::admin::BrowserKind::Chrome)
    )
}

/// The mode bits of a file, from a shell script (`stat`: BSD on macOS, GNU on Linux).
#[allow(dead_code)]
#[cfg(target_os = "macos")]
pub const STAT_MODE: &str = "stat -f '%Lp'";
#[allow(dead_code)]
#[cfg(target_os = "linux")]
pub const STAT_MODE: &str = "stat -c '%a'";

/// The mode bits of a file, from a shell script: Git for Windows's `stat` is GNU's.
#[allow(dead_code)]
#[cfg(target_os = "windows")]
pub const STAT_MODE: &str = "stat -c '%a'";

/// A symlink at `link` to `target` (a file or a folder; on Windows the kind is the target's, and making one needs
/// the right to: an administrator or developer mode).
#[allow(dead_code)]
pub fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> std::io::Result<()> {
    let (target, link) = (target.as_ref(), link.as_ref());
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    {
        // A relative target is kept as written in the link: Windows follows it only with its own separator.
        let target = PathBuf::from(target.to_string_lossy().replace('/', "\\"));
        let target = target.as_path();
        let resolved = link
            .parent()
            .map_or_else(|| target.to_path_buf(), |p| p.join(target));
        if resolved.is_dir() {
            devtabd::sys::symlink_dir(target, link)
        } else {
            devtabd::sys::symlink_file(target, link)
        }
    }
}

/// Gives the file at `path` the permission bits `mode` (on Windows only "read-only").
#[allow(dead_code)]
pub fn set_mode(path: impl AsRef<Path>, mode: u32) {
    devtabd::sys::set_mode(path.as_ref(), mode).unwrap();
}

/// The permission bits of a file (`mode & 0o777`; on Windows 0o444 or 0o644).
#[allow(dead_code)]
pub fn mode_bits(path: impl AsRef<Path>) -> u32 {
    devtabd::sys::mode_of(&std::fs::metadata(path).unwrap()) & 0o777
}

/// The canonical form of a path as the companion makes it (`platform::canonicalize`: on Windows without the
/// `\\?\` prefix the standard library gives).
pub trait Canonical {
    fn canonical(&self) -> std::io::Result<PathBuf>;
}

impl Canonical for Path {
    fn canonical(&self) -> std::io::Result<PathBuf> {
        devtab_companion_api::platform::canonicalize(self)
    }
}

/// A path as git's addresses (`file://…`), its configuration and its shell take it: with `/` on Windows, where they
/// read `\` as an escape; as it is elsewhere.
#[allow(dead_code)]
pub fn slashed(path: &Path) -> String {
    bash_arg(path).to_string_lossy().into_owned()
}

/// A path as an argument of Git for Windows's `bash` (which reads `\` as an escape): with `/` on Windows.
#[allow(dead_code)]
pub fn bash_arg(path: &Path) -> std::ffi::OsString {
    #[cfg(windows)]
    return path.to_string_lossy().replace('\\', "/").into();
    #[cfg(not(windows))]
    path.as_os_str().to_owned()
}

/// The files the programs of [`hostile`] touched, by name.
pub fn marks_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// Makes a repository's configuration hostile (F13): fsmonitor, filters, an external diff, text conversion, signature
/// programs, hooks (a folder and the config's), `log.showSignature` with a forged signature on HEAD, an upstream; the
/// programs, written into `dir`, touch a file named after themselves in `marks`.
pub fn hostile(dir: &Path, root: &Path, marks: &Path) {
    std::fs::create_dir_all(marks).unwrap();
    // A commit-graph, which the count of ahead / behind reads too (HEAD, made below, is outside it).
    git_ok(root, &["commit-graph", "write", "--reachable"]);
    let program = |name: &str| {
        let p = dir.join(format!("prog-{name}"));
        std::fs::write(
            &p,
            format!("#!/bin/sh\ntouch '{}/{name}'\ncat\n", marks.display()),
        )
        .unwrap();
        set_mode(&p, 0o755);
        // git runs these through its shell, which reads `\` as an escape: `/` on Windows.
        slashed(&p)
    };
    for (key, name) in [
        ("core.fsmonitor", "fsmonitor"),
        ("filter.x.clean", "clean"),
        ("filter.x.smudge", "smudge"),
        ("filter.x.process", "process"),
        ("diff.external", "external-diff"),
        ("diff.x.textconv", "textconv"),
        ("gpg.program", "gpg"),
        ("gpg.ssh.program", "gpg-ssh"),
        ("hook.cfg.command", "config-hook"),
    ] {
        git_ok(root, &["config", key, &program(name)]);
    }
    git_ok(root, &["config", "hook.cfg.event", "post-index-change"]);
    git_ok(root, &["config", "log.showSignature", "true"]);
    let hooks = dir.join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    for name in [
        "post-index-change",
        "reference-transaction",
        "post-checkout",
        "pre-commit",
        "fsmonitor-watchman",
    ] {
        let h = hooks.join(name);
        std::fs::write(
            &h,
            format!("#!/bin/sh\ntouch '{}/hook-{name}'\n", marks.display()),
        )
        .unwrap();
        set_mode(&h, 0o755);
    }
    git_ok(root, &["config", "core.hooksPath", &slashed(&hooks)]);
    std::fs::write(root.join(".git/info/attributes"), "* filter=x diff=x\n").unwrap();
    // HEAD: a commit with a forged signature (its tree is the old HEAD's).
    let tree = git_ok(root, &["rev-parse", "HEAD^{tree}"]);
    let parent = git_ok(root, &["rev-parse", "HEAD"]);
    let forged = format!(
        "tree {}\nparent {}\nauthor A <a@example.invalid> 1767225600 +0000\ncommitter A <a@example.invalid> \
         1767225600 +0000\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n forged\n -----END PGP SIGNATURE-----\n\nForged\n",
        tree.trim(),
        parent.trim()
    );
    let file = dir.join("forged");
    std::fs::write(&file, forged).unwrap();
    let sha = git_ok(
        root,
        &["hash-object", "-t", "commit", "-w", file.to_str().unwrap()],
    );
    git_ok(root, &["update-ref", "refs/heads/main", sha.trim()]);
    // An upstream one commit behind (the forged one), on a remote that is never reached: `project.state` reads it
    // from the repository's files, also with this configuration.
    git_ok(
        root,
        &["remote", "add", "origin", "file:///nonexistent/remote.git"],
    );
    git_ok(root, &["config", "branch.main.remote", "origin"]);
    git_ok(root, &["config", "branch.main.merge", "refs/heads/main"]);
    git_ok(
        root,
        &["update-ref", "refs/remotes/origin/main", parent.trim()],
    );
}

/// A PNG of `width` × `height` RGBA pixels made here (nothing read from outside the test): each pixel `[x, y, seed,
/// 255]`, the image data in stored (uncompressed) deflate blocks, every checksum right.
pub fn png(width: u32, height: u32, seed: u8) -> Vec<u8> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    fn chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
        out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
        let start = out.len();
        out.extend_from_slice(&kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    let mut raw = Vec::new();
    for y in 0..height {
        raw.push(0); // no filter
        for x in 0..width {
            let low = |n: u32| n.to_le_bytes()[0];
            raw.extend_from_slice(&[low(x), low(y), seed, 255]);
        }
    }
    let mut zlib = vec![0x78, 0x01];
    let mut pieces = raw.chunks(65_535).peekable();
    while let Some(piece) = pieces.next() {
        zlib.push(u8::from(pieces.peek().is_none()));
        let len = u16::try_from(piece.len()).unwrap();
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(piece);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]); // 8 bits, RGBA, deflate, adaptive filters, no interlace
    chunk(&mut out, *b"IHDR", &header);
    chunk(&mut out, *b"IDAT", &zlib);
    chunk(&mut out, *b"IEND", &[]);
    out
}
