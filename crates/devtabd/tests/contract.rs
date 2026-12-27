//! The contract shared with the extension (§11.3): `contract/companion-api-v1/vectors/*.json` — request and answer
//! pairs of every method, errors included, taken from the supervisor's dispatcher running the pinned server on the
//! fixture. Each answer is also parsed into its Rust type (strict: an unknown field fails). `DEVTAB_UPDATE_VECTORS=1`
//! (script/golden) writes them; otherwise they must match. The server runs in a process of its own
//! (`common::test_server`).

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

use common::{TempDir, workspace};
use devtab_companion_api::envelope::ServerFrame;
use devtab_companion_api::folder_window::{FolderAsked, FolderChosen, FolderWindowState};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::methods::{
    BranchCreated, BranchDeleted, BranchRenamed, CheckedOut, Claimed, ClassResult, CommitMessages,
    CommitResult, CompanionState, CompletionNames, CompletionPaths, Created, CreatedVia, Deleted,
    DiffSides, Empty, EnvCaptured, Fetched, FileHistory, FileRestored, FileSaved, FileText,
    FoundFile, GitBlame, GitBlockHistory, GitChanges, GitDiff, GitFileAt, GitGraphCompare,
    GitGraphContaining, GitGraphFind, GitGraphOpen, GitGraphRows, GitHunks, GitIdentity, GitLog,
    GitRefs, GitShow, GitStatus, HistoryContent, HistoryFile, HistoryProject, LocationMode,
    LocationSummary, LogWriteResult, OpenFileSummary, Outgoing, PendingOpens, ProjectClass,
    ProjectStateResult, ProjectSummary, Pulled, Pushed, RequestAdded, Restored, RolledBack, Saved,
    SearchDone, SearchFile, ServerRunState, SymbolsFound, SymbolsOutline, SymbolsStatus,
    TerminalAddressOpened, TerminalAttachEnd, TerminalAttachPart, TerminalImage, TerminalNotified,
    TerminalOpened, TerminalPathOpened, TerminalPathResolved, TerminalPositionSet, TerminalResized,
    TerminalSessionEnded, TerminalState, TreeList, UndoneCommit, Via, Written,
};
use devtab_companion_api::profile::{OwnProfile, ProfilesList};
use devtab_companion_api::scratch::{ScratchSummary, ScratchText};
use devtab_companion_api::updates::{UpdateChecked, UpdatePageStatus, UpdateRestarting};
use devtab_server_client::setup::ServerEnv;
use devtabd::api::conn::Conn;
use devtabd::api::handle_frame;
use devtabd::clock::{Clock, SystemClock};
use devtabd::config::{Config, ProjectEntry};
use devtabd::server::{ServerApi, ServerManager};
use devtabd::state::Supervisor;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

const PROJECT: &str = "p_abcdefgh23";

fn normalise(v: Value) -> Value {
    match v {
        // The fixture's `link-git` is a symlink to `.git/config`, whose size depends on the system: macOS's `git init`
        // adds `core.ignorecase` and `core.precomposeunicode`. Written as 0, as times are.
        Value::Object(mut m) => {
            if m.get("path").and_then(Value::as_str) == Some("link-git")
                && m.get("size").is_some_and(Value::is_number)
            {
                m.insert("size".into(), json!(0));
            }
            normalise_object(m)
        }
        Value::Array(a) => Value::Array(a.into_iter().map(normalise).collect()),
        other => other,
    }
}

fn normalise_object(m: serde_json::Map<String, Value>) -> Value {
    Value::Object(
        m.into_iter()
            .map(|(k, v)| {
                let v = match (k.as_str(), v) {
                    ("mtimeMs" | "lastFetchMs", Value::Number(_)) => json!(0),
                    // A gap's stretch: times of the run.
                    ("from" | "to", Value::Number(n))
                        if n.as_u64().is_some_and(|t| t > 1_790_000_000_000) =>
                    {
                        json!(0)
                    }
                    ("timeMs", Value::Number(n))
                        if n.as_u64().is_some_and(|t| t > 1_790_000_000_000) =>
                    {
                        json!(0)
                    }
                    ("point" | "restored" | "before", Value::String(s)) => {
                        json!(normalise_point(&s))
                    }
                    ("next", Value::String(_)) => json!("<CURSOR>"),
                    // Open files: random tokens and ids, times of the run.
                    ("token", Value::String(s)) if devtabd::open_files::valid_token(&s) => {
                        json!("<TOKEN>")
                    }
                    ("tokens", Value::Array(a)) => {
                        Value::Array(a.iter().map(|_| json!("<TOKEN>")).collect())
                    }
                    ("file", Value::String(s)) if devtabd::open_files::valid_id(&s) => {
                        json!("f_<ID>")
                    }
                    ("openedAt", Value::Number(_)) => json!(0),
                    // A switch with `mode`: the time of its copies, the commit of the stash it kept.
                    ("groupTimeMs", Value::Number(_)) => json!(0),
                    ("stash", Value::String(_)) => json!("<STASH>"),
                    // Scratches: ids given by the run, versions and times of the run's files.
                    ("id", Value::String(s)) if devtab_companion_api::scratch::valid_id(&s) => {
                        json!("s_<ID>")
                    }
                    // Browser profiles: ids given by the run, and its times.
                    ("id" | "profile", Value::String(s))
                        if devtab_companion_api::profile::valid_id(&s) =>
                    {
                        json!("b_<ID>")
                    }
                    ("namedMs" | "seenMs", Value::Number(n))
                        if n.as_u64().is_some_and(|t| t > 1_790_000_000_000) =>
                    {
                        json!(0)
                    }
                    // The marks of the history: ids given by the run.
                    ("id" | "mark", Value::String(s))
                        if devtabd::snapshots::marks::valid_id(&s) =>
                    {
                        json!("m_<ID>")
                    }
                    ("version" | "baseVersion" | "currentVersion", Value::String(_)) => {
                        json!("<VERSION>")
                    }
                    ("created" | "modified", Value::Number(_)) => json!(0),
                    // The vectors were taken on macOS: a sentence that names the system's file manager names
                    // Finder there.
                    ("message", Value::String(s)) => json!(
                        s.replace(
                            devtab_companion_api::platform::OPEN_WITH_MENU,
                            "Finder's Open With"
                        )
                        .replace(devtab_companion_api::platform::FILE_MANAGER, "Finder")
                    ),
                    // The vectors name one companion, whatever release this one is.
                    ("companion", Value::String(s))
                        if s == devtab_companion_api::COMPANION_VERSION =>
                    {
                        json!("0.1.0")
                    }
                    // The vectors were taken on macOS; `welcome.platform` names the system the companion runs on.
                    ("platform", Value::String(s)) if s == devtabd::sys::PLATFORM => json!("macos"),
                    (_, other) => normalise(other),
                };
                (k, v)
            })
            .collect(),
    )
}

/// Server points carry content ids and times of the run: `s:<ID>@0:<path>`; the companion's copies their content's
/// hash (the same in every run) and a time of the run: `c:<sha>@0:<path>`.
fn normalise_point(s: &str) -> String {
    if let Some((_, path)) = s
        .strip_prefix("s:")
        .and_then(|r| r.split_once('@'))
        .and_then(|(_, r)| r.split_once(':'))
    {
        return format!("s:<ID>@0:{path}");
    }
    if let Some(((sha, _), path)) = s.strip_prefix("c:").and_then(|r| {
        let (sha, rest) = r.split_once('@')?;
        let (ms, path) = rest.split_once(':')?;
        Some(((sha, ms), path))
    }) {
        return format!("c:{sha}@0:{path}");
    }
    if let Some((sha, _)) = s.strip_prefix("f:").and_then(|r| r.split_once('@')) {
        return format!("f:{sha}@0");
    }
    s.to_owned()
}

fn check_type(method: &str, frame: &Value) {
    let Some(result) = frame.get("result").cloned() else {
        return;
    };
    let ok = match method {
        "companion.state" => serde_json::from_value::<CompanionState>(result).is_ok(),
        "companion.pause" => serde_json::from_value::<Empty>(result).is_ok(),
        "projects.list" => serde_json::from_value::<Vec<ProjectSummary>>(result).is_ok(),
        "project.state" => serde_json::from_value::<ProjectStateResult>(result).is_ok(),
        "events.subscribe" | "events.unsubscribe" => {
            serde_json::from_value::<Empty>(result).is_ok()
        }
        "tree.list" => serde_json::from_value::<TreeList>(result).is_ok(),
        "file.read" => serde_json::from_value::<FileText>(result).is_ok(),
        "files.find" => serde_json::from_value::<Vec<FoundFile>>(result).is_ok(),
        "completion.names" => serde_json::from_value::<CompletionNames>(result).is_ok(),
        "completion.paths" => serde_json::from_value::<CompletionPaths>(result).is_ok(),
        "symbols.find" => serde_json::from_value::<SymbolsFound>(result).is_ok(),
        "symbols.outline" => serde_json::from_value::<SymbolsOutline>(result).is_ok(),
        "symbols.status" => serde_json::from_value::<SymbolsStatus>(result).is_ok(),
        "search.start" => serde_json::from_value::<SearchDone>(result).is_ok(),
        "git.status" => serde_json::from_value::<GitStatus>(result).is_ok(),
        "git.identity" => serde_json::from_value::<GitIdentity>(result).is_ok(),
        "diff.sides" => serde_json::from_value::<DiffSides>(result).is_ok(),
        "git.hunks" => serde_json::from_value::<GitHunks>(result).is_ok(),
        "git.refs" => serde_json::from_value::<GitRefs>(result).is_ok(),
        "git.log" => serde_json::from_value::<GitLog>(result).is_ok(),
        "git.show" => serde_json::from_value::<GitShow>(result).is_ok(),
        "git.changes" => serde_json::from_value::<GitChanges>(result).is_ok(),
        "git.diff" => serde_json::from_value::<GitDiff>(result).is_ok(),
        "git.fileAt" => serde_json::from_value::<GitFileAt>(result).is_ok(),
        "git.blame" => serde_json::from_value::<GitBlame>(result).is_ok(),
        "git.blockHistory" => serde_json::from_value::<GitBlockHistory>(result).is_ok(),
        "git.graph.open" => serde_json::from_value::<GitGraphOpen>(result).is_ok(),
        "git.graph.rows" => serde_json::from_value::<GitGraphRows>(result).is_ok(),
        "git.graph.find" => serde_json::from_value::<GitGraphFind>(result).is_ok(),
        "git.graph.containing" => serde_json::from_value::<GitGraphContaining>(result).is_ok(),
        "git.graph.compare" => serde_json::from_value::<GitGraphCompare>(result).is_ok(),
        "history.file" => serde_json::from_value::<HistoryFile>(result).is_ok(),
        "history.project" => serde_json::from_value::<HistoryProject>(result).is_ok(),
        "history.group" => {
            serde_json::from_value::<devtab_companion_api::methods::HistoryGroup>(result).is_ok()
        }
        "history.content" => serde_json::from_value::<HistoryContent>(result).is_ok(),
        "locations.list" => serde_json::from_value::<Vec<LocationSummary>>(result).is_ok(),
        "project.requestAdd" => serde_json::from_value::<RequestAdded>(result).is_ok(),
        "project.chooseFolder" => serde_json::from_value::<FolderAsked>(result).is_ok(),
        "project.requestMine" | "project.setView" => {
            serde_json::from_value::<ClassResult>(result).is_ok()
        }
        "project.remove" => serde_json::from_value::<Empty>(result).is_ok(),
        "profiles.list" => serde_json::from_value::<ProfilesList>(result).is_ok(),
        "profile.choose" | "profile.setName" => {
            serde_json::from_value::<OwnProfile>(result).is_ok()
        }
        "profile.setBrowser" => serde_json::from_value::<Empty>(result).is_ok(),
        "profile.addProject" => serde_json::from_value::<RequestAdded>(result).is_ok(),
        "env.requestCapture" => serde_json::from_value::<EnvCaptured>(result).is_ok(),
        "file.save" => serde_json::from_value::<Saved>(result).is_ok(),
        "file.create" => serde_json::from_value::<Created>(result).is_ok(),
        "folder.create" | "file.rename" => serde_json::from_value::<Written>(result).is_ok(),
        "file.delete" => serde_json::from_value::<Deleted>(result).is_ok(),
        "git.commit" => serde_json::from_value::<CommitResult>(result).is_ok(),
        "git.rollback" => serde_json::from_value::<RolledBack>(result).is_ok(),
        "git.undoCommit" => serde_json::from_value::<UndoneCommit>(result).is_ok(),
        "git.outgoing" => serde_json::from_value::<Outgoing>(result).is_ok(),
        "git.push" => serde_json::from_value::<Pushed>(result).is_ok(),
        "git.fetch" => serde_json::from_value::<Fetched>(result).is_ok(),
        "git.pull" => serde_json::from_value::<Pulled>(result).is_ok(),
        "git.checkout" => serde_json::from_value::<CheckedOut>(result).is_ok(),
        "git.createBranch" => serde_json::from_value::<BranchCreated>(result).is_ok(),
        "git.renameBranch" => serde_json::from_value::<BranchRenamed>(result).is_ok(),
        "git.deleteBranch" => serde_json::from_value::<BranchDeleted>(result).is_ok(),
        "git.messages" => serde_json::from_value::<CommitMessages>(result).is_ok(),
        "history.restore" => serde_json::from_value::<Restored>(result).is_ok(),
        "history.requestPurge" => serde_json::from_value::<Empty>(result).is_ok(),
        "history.putMark" | "history.renameMark" => {
            serde_json::from_value::<devtab_companion_api::methods::Mark>(result).is_ok()
        }
        "history.deleteMark" => serde_json::from_value::<Empty>(result).is_ok(),
        "page.activity" | "page.bringForward" | "openFile.forget" => {
            serde_json::from_value::<Empty>(result).is_ok()
        }
        "log.write" => serde_json::from_value::<LogWriteResult>(result).is_ok(),
        "scratch.list" => serde_json::from_value::<Vec<ScratchSummary>>(result).is_ok(),
        "scratch.read" => serde_json::from_value::<ScratchText>(result).is_ok(),
        "scratch.write" | "scratch.rename" => {
            serde_json::from_value::<ScratchSummary>(result).is_ok()
        }
        "scratch.delete" => serde_json::from_value::<Empty>(result).is_ok(),
        "openFile.pending" => serde_json::from_value::<PendingOpens>(result).is_ok(),
        "openFile.claim" => serde_json::from_value::<Claimed>(result).is_ok(),
        "openFile.list" => serde_json::from_value::<Vec<OpenFileSummary>>(result).is_ok(),
        "openFile.read" => serde_json::from_value::<FileText>(result).is_ok(),
        "openFile.save" => serde_json::from_value::<FileSaved>(result).is_ok(),
        "openFile.history" => serde_json::from_value::<FileHistory>(result).is_ok(),
        "openFile.historyContent" => serde_json::from_value::<HistoryContent>(result).is_ok(),
        "openFile.restore" => serde_json::from_value::<FileRestored>(result).is_ok(),
        "update.status" => serde_json::from_value::<UpdatePageStatus>(result).is_ok(),
        "update.check" => serde_json::from_value::<UpdateChecked>(result).is_ok(),
        "update.restart" => serde_json::from_value::<UpdateRestarting>(result).is_ok(),
        "terminal.state" => serde_json::from_value::<TerminalState>(result).is_ok(),
        "terminal.setPosition" => serde_json::from_value::<TerminalPositionSet>(result).is_ok(),
        "terminal.open" => serde_json::from_value::<TerminalOpened>(result).is_ok(),
        "terminal.attach" => serde_json::from_value::<TerminalAttachEnd>(result).is_ok(),
        "terminal.ack" | "terminal.input" => serde_json::from_value::<Empty>(result).is_ok(),
        "terminal.lease" => {
            serde_json::from_value::<devtab_companion_api::methods::TerminalLeased>(result).is_ok()
        }
        "terminal.setLostAfter" => {
            serde_json::from_value::<devtab_companion_api::methods::TerminalLostAfterSet>(result)
                .is_ok()
        }
        "terminal.resize" => serde_json::from_value::<TerminalResized>(result).is_ok(),
        "terminal.end" => serde_json::from_value::<TerminalSessionEnded>(result).is_ok(),
        "terminal.resolvePath" => serde_json::from_value::<TerminalPathResolved>(result).is_ok(),
        "terminal.findPath" => {
            serde_json::from_value::<devtab_companion_api::methods::TerminalPathFoundIn>(result)
                .is_ok()
        }
        "terminal.openPath" => serde_json::from_value::<TerminalPathOpened>(result).is_ok(),
        "terminal.openAddress" => serde_json::from_value::<TerminalAddressOpened>(result).is_ok(),
        "terminal.readImage" => serde_json::from_value::<TerminalImage>(result).is_ok(),
        "terminal.notify" => serde_json::from_value::<TerminalNotified>(result).is_ok(),
        _ => true,
    };
    assert!(ok, "{method}: the answer does not match its type: {frame}");
}

struct Run {
    sup: Arc<Supervisor>,
    conn: Arc<Conn>,
    out: Receiver<Vec<u8>>,
    next: u64,
    /// The events that came between answers, in order.
    events: Vec<Value>,
}

impl Run {
    /// One call: its final frame and its stream frames.
    fn call(&mut self, method: &str, params: Value) -> (Value, Value, Vec<Value>) {
        let id = self.next;
        self.next += 1;
        let request = json!({"type": "call", "id": id, "method": method, "params": params});
        handle_frame(&self.sup, &self.conn, request.to_string().as_bytes());
        let mut stream = Vec::new();
        loop {
            let bytes = self.out.recv_timeout(common::PATIENCE).expect("an answer");
            let frame: Value = serde_json::from_slice(&bytes).unwrap();
            match frame["type"].as_str() {
                Some("stream") => stream.push(frame),
                Some("event") => self.events.push(frame),
                _ => return (request, frame, stream),
            }
        }
    }
}

/// The marks the page's own git operations left in the project's history, on a connection of their own so that the
/// ids of the other vectors stay as they were: after the commit and its undo, a branch made and checked out and a
/// switch back to main, all at HEAD — no file changes, so the page of the feed `since` the commit holds no point. The
/// switches leave HEAD's reflog as it was, so that the recent branches of the later vectors do not change. `since` is
/// written as times are.
fn operation_marks(
    run: &Run,
    vectors: &mut BTreeMap<String, Vec<Value>>,
    root: &std::path::Path,
    relay: &Value,
    hello: &Value,
    since: u64,
) {
    let (tx, out) = mpsc::sync_channel(4096);
    let conn = Arc::new(Conn::new(12, tx, 900 * 1024, Some(false)));
    handle_frame(&run.sup, &conn, relay.to_string().as_bytes());
    handle_frame(&run.sup, &conn, hello.to_string().as_bytes());
    let _welcome = out.recv().unwrap();
    let mut marked = Run {
        sup: run.sup.clone(),
        conn,
        out,
        next: 1,
        events: Vec::new(),
    };
    let made = marked.call(
        "git.createBranch",
        json!({"project": PROJECT, "name": "marked", "checkout": true}),
    );
    assert!(made.1["result"]["checkedOut"] == true, "{}", made.1);
    let back = marked.call(
        "git.checkout",
        json!({"project": PROJECT, "branch": "main"}),
    );
    assert!(back.1["result"]["branch"] == "main", "{}", back.1);
    common::git_ok(root, &["branch", "-q", "-D", "marked"]);
    for _ in 0..2 {
        common::git_ok(root, &["reflog", "delete", "HEAD@{0}"]);
    }
    let (mut request, response, _) = marked.call(
        "history.project",
        json!({"project": PROJECT, "since": since, "marks": true}),
    );
    check_type("history.project", &response);
    let names: Vec<&str> = response["result"]["marks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(names.len(), 4, "{response}");
    request["params"]["since"] = json!(0);
    vectors
        .entry("history.project".to_owned())
        .or_default()
        .push(json!({"request": request, "response": normalise(response)}));
}

#[test]
fn contract_vectors_of_every_method() {
    let binary = common::test_server();
    let dir = TempDir::new("contract");
    let root = common::fixture(&dir.path().join("fx"));
    let layout = Layout::for_home(dir.path());
    devtabd::dirs::prepare(&layout).unwrap();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let server_log = layout.logs().join("server.log");
    let env = ServerEnv {
        home: dir.path().to_path_buf(),
        tmpdir: std::env::temp_dir(),
        server_home: layout.server_home(),
        // As `devtabd` runs it by default: git through `devtab-git` (D52). The golden answers of the server are
        // compared in both ways (`crates/devtab-server/tests/golden.rs`).
        git: Some(common::devtab_git()),
    };
    // The server indexes an opened project on a thread of its own and answers `find_files` (`files.find`) from what
    // it has indexed so far (an empty list at first); `indexState` with `indexing: false` says the first scan is
    // complete.
    let indexed = Arc::new(AtomicBool::new(false));
    let on_event = {
        let indexed = indexed.clone();
        move |from: Option<String>, event: Value| {
            if from.as_deref() == Some(PROJECT)
                && event["type"] == "indexState"
                && event["indexing"] == false
            {
                indexed.store(true, Ordering::SeqCst);
            }
        }
    };
    let manager = ServerManager::new(
        common::stdio_server(&binary, env, server_log),
        Arc::new(on_event),
    );
    let mut config = Config::default();
    // Vectors must not depend on how fast the machine is: the read and write rates and the free space are out of the
    // way (their refusals have their own tests in tests/policy.rs).
    config.limits.reads_per_second = 1000;
    config.limits.writes_per_second = 1000;
    config.limits.min_save_interval_ms = 0;
    config.limits.min_fetch_interval_ms = 0;
    config.limits.disk_floor_bytes = 0;
    config.projects.push(ProjectEntry {
        id: PROJECT.into(),
        root: root.clone(),
        class: ProjectClass::View,
        via: Via::Terminal,
        added_ms: 0,
        env: devtabd::config::ProjectEnv::default(),
    });
    // The fixture lies in a trusted folder (`~/fx`): the project is writable through it.
    config.locations.push(devtabd::config::LocationEntry {
        id: "l_abcdefgh23".into(),
        path: dir.path().join("fx").canonical().unwrap(),
        name: "fx".into(),
        mode: LocationMode::Write,
        created_ms: 0,
        created_via: CreatedVia::Terminal,
        unread: false,
    });
    let server: Arc<dyn ServerApi> = manager.clone();
    let home = layout.home.clone();
    let sup = Supervisor::new(layout, config, server, clock, None);
    sup.set_browser_system(Arc::new(common::NoBrowser(home)));
    // The page of the vectors is of no browser's store.
    sup.set_store_ids(&[]);
    // The companion's own git: away from the machine's configuration, a test identity and fixed dates (the commit
    // ids in the vectors do not change from run to run).
    let gitconfig = dir.path().join("test.gitconfig");
    std::fs::write(
        &gitconfig,
        "[user]\n\tname = Contract\n\temail = contract@example.invalid\n[commit]\n\tgpgsign = false\n",
    )
    .unwrap();
    sup.set_git_base(devtabd::env::compose::Base {
        home: dir.path().to_path_buf(),
        from_process: Vec::new(),
        test_only: vec![
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            (
                "GIT_CONFIG_GLOBAL".into(),
                gitconfig.to_string_lossy().into_owned(),
            ),
            ("GIT_AUTHOR_DATE".into(), "2026-01-03T00:00:00Z".into()),
            ("GIT_COMMITTER_DATE".into(), "2026-01-03T00:00:00Z".into()),
        ],
    });
    let weak = Arc::downgrade(&sup);
    manager.set_on_ready(Box::new(move || {
        if let Some(s) = weak.upgrade() {
            s.server_ready();
        }
    }));
    // A page connected before the server is ready: told `server.restarted` when it is.
    let (early_tx, early_out) = mpsc::sync_channel(64);
    let early = Arc::new(Conn::new(3, early_tx, 900 * 1024, Some(false)));
    handle_frame(
        &sup,
        &early,
        json!({"type": "hello", "extension": "1.4.0", "api": [1]})
            .to_string()
            .as_bytes(),
    );
    let _welcome = early_out.recv().unwrap();
    manager.start();
    let deadline = Instant::now() + common::PATIENCE;
    while sup.server.status().state != ServerRunState::Running
        || sup.project_state(PROJECT) != devtab_companion_api::methods::ProjectRunState::Open
    {
        assert!(Instant::now() < deadline, "the server did not start");
        std::thread::sleep(Duration::from_millis(100));
    }
    let restarted: Value =
        serde_json::from_slice(&early_out.recv_timeout(common::PATIENCE).unwrap()).unwrap();
    assert_eq!(restarted["name"], "server.restarted", "{restarted}");
    drop(early);
    // The vector of `files.find` is the answer of a complete index, not of the moment: waited for the server's own
    // word that the scan is done.
    common::wait_until(
        "the server never said its index of the project is complete",
        || indexed.load(Ordering::SeqCst),
    );
    // A change on disk, so that the server's history has a point: waited for in the server's history itself, not
    // for a while. Written again now and then, in case the server's watcher had not settled yet (the same text
    // makes no second point).
    let readme = root.join("docs/readme.md");
    let has_point = || {
        devtabd::snapshots::purge::server_history_dirs(&sup.layout.server_home(), &root)
            .iter()
            .any(|d| {
                std::fs::read_to_string(d.join("index.jsonl"))
                    .is_ok_and(|t| t.contains("readme.md"))
            })
    };
    let mut written: Option<Instant> = None;
    common::wait_until("the server's history has no point of the change", || {
        if has_point() {
            return true;
        }
        if written.is_none_or(|w| w.elapsed() >= Duration::from_secs(2)) {
            std::fs::write(&readme, "# Readme\n\nchanged on disk\n").unwrap();
            written = Some(Instant::now());
        }
        false
    });
    // The companion's own watching (the default) starts now, as when an updated companion starts: the server's point
    // above is older than the switch and stays served, the server's later points are not. The history's worker does
    // not run here: what the watching notes waits, so that no vector depends on when the system reported a change.
    // Older by a whole millisecond at least: a point of the very millisecond of the switch is not served.
    std::thread::sleep(Duration::from_millis(5));
    sup.history.sync_watching(&sup);
    assert!(sup.history.own_since(&sup, PROJECT).is_some());

    let (tx, out) = mpsc::sync_channel(4096);
    let conn = Arc::new(Conn::new(1, tx, 900 * 1024, Some(false)));
    let mut run = Run {
        sup: sup.clone(),
        conn,
        out,
        next: 1,
        events: Vec::new(),
    };
    let mut vectors: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    vectors
        .entry("server.restarted".into())
        .or_default()
        .push(json!({"event": restarted}));
    // The relay's own first frame: the origin it checked (open files are offered only to a named extension).
    let relay =
        json!({"type": "relay", "origin": "chrome-extension://abcdefghijklmnopabcdefghijklmnop/"});
    handle_frame(&run.sup, &run.conn, relay.to_string().as_bytes());
    let hello = json!({"type": "hello", "extension": "1.4.0", "api": [1]});
    handle_frame(&run.sup, &run.conn, hello.to_string().as_bytes());
    let welcome: Value = serde_json::from_slice(&run.out.recv().unwrap()).unwrap();
    vectors
        .entry("hello".into())
        .or_default()
        .push(json!({"request": hello, "response": normalise(welcome)}));
    // A page that names its install number (optional, additive): the same welcome, and which browser profile it is.
    {
        let (tx, out) = mpsc::sync_channel(64);
        let conn = Arc::new(Conn::new(2, tx, 900 * 1024, Some(false)));
        handle_frame(&run.sup, &conn, relay.to_string().as_bytes());
        let hello = json!({"type": "hello", "extension": "1.5.0", "api": [1],
                           "install": "7c9e6679-7425-40de-944b-e07fc1f90ae7"});
        handle_frame(&run.sup, &conn, hello.to_string().as_bytes());
        let welcome: Value = serde_json::from_slice(&out.recv().unwrap()).unwrap();
        vectors
            .entry("hello".into())
            .or_default()
            .push(json!({"request": hello, "response": normalise(welcome)}));
    }
    // A page that names the languages of its editor (optional, additive; D34, D62): the same welcome; the companion
    // keeps the list for the menu bar's New Scratch….
    {
        let (tx, out) = mpsc::sync_channel(64);
        let conn = Arc::new(Conn::new(3, tx, 900 * 1024, Some(false)));
        handle_frame(&run.sup, &conn, relay.to_string().as_bytes());
        let hello = json!({"type": "hello", "extension": "1.6.0", "api": [1],
        "install": "7c9e6679-7425-40de-944b-e07fc1f90ae7",
        "languages": [
            {"id": "text", "label": "Plain text", "extensions": ["txt", "text", "log"]},
            {"id": "cpp", "label": "C++", "extensions": ["cpp", "cc", "cxx", "hpp", "hh", "hxx"]},
            {"id": "python", "label": "Python", "extensions": ["py", "pyi"]},
            {"id": "tsx", "label": "TSX / JSX", "extensions": ["tsx", "jsx"]}
        ]});
        handle_frame(&run.sup, &conn, hello.to_string().as_bytes());
        let welcome: Value = serde_json::from_slice(&out.recv().unwrap()).unwrap();
        vectors
            .entry("hello".into())
            .or_default()
            .push(json!({"request": hello, "response": normalise(welcome)}));
        assert_eq!(
            run.sup
                .scratch_languages
                .shown(&run.sup.limits)
                .languages
                .len(),
            4
        );
    }

    let p = |path: &str| json!({"project": PROJECT, "path": path});
    let head = {
        let (_, f, _) = run.call("git.status", json!({"project": PROJECT}));
        f["result"]["headSha"].as_str().unwrap().to_owned()
    };
    let calls: Vec<(&str, Value)> = vec![
        ("companion.state", json!({})),
        ("projects.list", json!({})),
        ("project.state", json!({"project": PROJECT})),
        ("events.subscribe", json!({"project": PROJECT})),
        ("events.unsubscribe", json!({"project": PROJECT})),
        ("tree.list", p("")),
        ("tree.list", p("docs")),
        ("tree.list", p("../outside")),
        ("tree.list", p(".GIT")),
        ("tree.list", p("link-out")),
        ("tree.list", p("no/such/folder")),
        ("tree.list", json!({"project": "p_zzzzzzzzzz", "path": ""})),
        ("file.read", p("src/app.txt")),
        ("file.read", p(".env")),
        ("file.read", p("crlf.txt")),
        ("file.read", p("image.bin")),
        ("file.read", p("big.txt")),
        ("file.read", p("/etc/hosts")),
        (
            "file.read",
            json!({"project": PROJECT, "path": "src/app.txt", "encoding": "latin1"}),
        ),
        (
            "files.find",
            json!({"project": PROJECT, "query": "app", "limit": 10}),
        ),
        (
            "search.start",
            json!({"project": PROJECT, "pattern": "line 0", "maxMatches": 3}),
        ),
        (
            "search.start",
            json!({"project": PROJECT, "pattern": "dummy"}),
        ),
        ("git.status", json!({"project": PROJECT})),
        ("git.identity", json!({"project": PROJECT})),
        (
            "diff.sides",
            json!({"project": PROJECT, "path": "src/app.txt", "base": "HEAD"}),
        ),
        (
            "diff.sides",
            json!({"project": PROJECT, "path": "src/app.txt", "base": "index"}),
        ),
        (
            "diff.sides",
            json!({"project": PROJECT, "path": "src/app.txt", "base": {"rev": head}}),
        ),
        (
            "diff.sides",
            json!({"project": PROJECT, "path": "gone.txt", "base": "HEAD"}),
        ),
        ("git.hunks", p("src/app.txt")),
        ("git.hunks", p("image.bin")),
        ("git.hunks", p("src/new.txt")),
        ("history.file", p("docs/readme.md")),
        ("history.file", p("link-in")),
        ("history.project", json!({"project": PROJECT, "limit": 10})),
        ("git.amend", json!({"project": PROJECT})),
    ];
    let mut server_point = None;
    for (method, params) in calls {
        let (request, response, stream) = run.call(method, params);
        check_type(method, &response);
        if method == "history.file" && server_point.is_none() {
            server_point = response["result"]["points"]
                .as_array()
                .and_then(|a| a.iter().find(|p| p["source"] == "server"))
                .and_then(|p| p["point"].as_str().map(str::to_owned));
        }
        for s in &stream {
            assert!(
                serde_json::from_value::<SearchFile>(s["data"].clone()).is_ok(),
                "{s}"
            );
        }
        let mut vector = json!({"request": request, "response": normalise(response)});
        if !stream.is_empty() {
            vector["stream"] = Value::Array(stream.into_iter().map(normalise).collect());
        }
        // A method this companion does not offer is filed under its error.
        let file = if method == "git.amend" {
            "unknown-method"
        } else {
            method
        };
        vectors.entry(file.to_owned()).or_default().push(vector);
    }
    // The git history (D71), on a connection of its own, so that the ids of the calls above stay as they were: the
    // fixture's two commits (the second changed docs/readme.md), and the files on disk as the fixture left them.
    {
        let (tx, out) = mpsc::sync_channel(4096);
        let conn = Arc::new(Conn::new(8, tx, 900 * 1024, Some(false)));
        handle_frame(&run.sup, &conn, relay.to_string().as_bytes());
        handle_frame(&run.sup, &conn, hello.to_string().as_bytes());
        let _welcome = out.recv().unwrap();
        let mut history = Run {
            sup: run.sup.clone(),
            conn,
            out,
            next: 1,
            events: Vec::new(),
        };
        let history_calls: Vec<(&str, Value)> = vec![
            ("git.refs", json!({"project": PROJECT})),
            ("git.log", json!({"project": PROJECT})),
            (
                "git.log",
                json!({"project": PROJECT, "path": "docs/readme.md", "limit": 1}),
            ),
            (
                "git.log",
                json!({"project": PROJECT, "path": "docs/readme.md", "limit": 1, "cursor": "o1"}),
            ),
            ("git.log", json!({"project": PROJECT, "text": "SECOND"})),
            ("git.log", json!({"project": PROJECT, "ref": "main"})),
            ("git.show", json!({"project": PROJECT, "sha": head})),
            ("git.show", json!({"project": PROJECT, "sha": "0000000"})),
            ("git.changes", json!({"project": PROJECT, "to": head})),
            ("git.changes", json!({"project": PROJECT, "to": "now"})),
            (
                "git.changes",
                json!({"project": PROJECT, "from": head, "to": "now", "mergeBase": true}),
            ),
            (
                "git.diff",
                json!({"project": PROJECT, "to": head, "path": "docs/readme.md"}),
            ),
            (
                "git.diff",
                json!({"project": PROJECT, "from": "HEAD", "to": "now", "path": "src/app.txt"}),
            ),
            (
                "git.diff",
                json!({"project": PROJECT, "to": "now", "path": "image.bin"}),
            ),
            (
                "git.fileAt",
                json!({"project": PROJECT, "rev": head, "path": "docs/readme.md"}),
            ),
            (
                "git.fileAt",
                json!({"project": PROJECT, "rev": "HEAD", "path": "gone.txt"}),
            ),
            (
                "git.fileAt",
                json!({"project": PROJECT, "rev": "HEAD", "path": "src/new.txt"}),
            ),
            (
                "git.fileAt",
                json!({"project": PROJECT, "rev": "HEAD", "path": "../outside/secret.txt"}),
            ),
            ("git.blame", p("docs/readme.md")),
            (
                "git.blame",
                json!({"project": PROJECT, "path": "src/app.txt", "rev": "HEAD"}),
            ),
            (
                "git.blockHistory",
                json!({"project": PROJECT, "path": "docs/readme.md", "start": 0, "end": 1}),
            ),
        ];
        for (method, params) in history_calls {
            let (request, response, _) = history.call(method, params);
            check_type(method, &response);
            vectors
                .entry(method.to_owned())
                .or_default()
                .push(json!({"request": request, "response": normalise(response)}));
        }
    }
    // The marks of the history, on a connection of their own for the same reason: a mark the companion keeps, in the
    // feed of the project's history when asked for.
    let mut marks = {
        let (tx, out) = mpsc::sync_channel(4096);
        let conn = Arc::new(Conn::new(9, tx, 900 * 1024, Some(false)));
        handle_frame(&run.sup, &conn, relay.to_string().as_bytes());
        handle_frame(&run.sup, &conn, hello.to_string().as_bytes());
        let _welcome = out.recv().unwrap();
        Run {
            sup: run.sup.clone(),
            conn,
            out,
            next: 1,
            events: Vec::new(),
        }
    };
    let now = run.sup.clock.now_ms();
    run.sup
        .snapshots
        .put_mark(
            PROJECT,
            &|id| devtabd::snapshots::marks::StoredMark {
                id,
                time_ms: now,
                kind: "user".into(),
                name: "before refactoring".into(),
                operation: None,
                sha: None,
                branch: None,
                from: None,
                remote: None,
                commits: None,
            },
            1000,
        )
        .unwrap();
    for (method, params) in [
        (
            "history.project",
            json!({"project": PROJECT, "limit": 10, "marks": true}),
        ),
        (
            "history.project",
            json!({"project": PROJECT, "since": 4_102_444_800_000_u64, "marks": true}),
        ),
    ] {
        let (request, response, _) = marks.call(method, params);
        check_type(method, &response);
        vectors
            .entry(method.to_owned())
            .or_default()
            .push(json!({"request": request, "response": normalise(response)}));
    }
    // A person's labels (writable through `~/fx`): put, refused names, renamed, a mark of the companion's own that is
    // not renamed, deleted; one that is not there.
    let system = run
        .sup
        .snapshots
        .put_mark(
            PROJECT,
            &|id| devtabd::snapshots::marks::StoredMark {
                id,
                time_ms: now,
                kind: "system".into(),
                name: "Commit 3f9a1c2 to main".into(),
                operation: Some("commit".into()),
                sha: None,
                branch: Some("main".into()),
                from: None,
                remote: None,
                commits: None,
            },
            1000,
        )
        .unwrap()
        .id;
    let label = |marks: &mut Run,
                 vectors: &mut BTreeMap<String, Vec<Value>>,
                 method: &str,
                 params: Value| {
        let (request, response, _) = marks.call(method, params);
        check_type(method, &response);
        vectors
            .entry(method.to_owned())
            .or_default()
            .push(json!({"request": normalise(request), "response": normalise(response.clone())}));
        response
    };
    let put = label(
        &mut marks,
        &mut vectors,
        "history.putMark",
        json!({"project": PROJECT, "name": "  tests pass "}),
    );
    let id = put["result"]["id"].clone();
    for name in ["", "two\nlines"] {
        label(
            &mut marks,
            &mut vectors,
            "history.putMark",
            json!({"project": PROJECT, "name": name}),
        );
    }
    label(
        &mut marks,
        &mut vectors,
        "history.renameMark",
        json!({"project": PROJECT, "mark": id, "name": "tests pass again"}),
    );
    label(
        &mut marks,
        &mut vectors,
        "history.renameMark",
        json!({"project": PROJECT, "mark": system, "name": "mine"}),
    );
    label(
        &mut marks,
        &mut vectors,
        "history.deleteMark",
        json!({"project": PROJECT, "mark": id}),
    );
    label(
        &mut marks,
        &mut vectors,
        "history.deleteMark",
        json!({"project": PROJECT, "mark": id}),
    );
    label(
        &mut marks,
        &mut vectors,
        "history.deleteMark",
        json!({"project": PROJECT, "mark": "label"}),
    );
    // A file's history with the labels it reaches: the server's point of the change holds the file at the label put
    // after it; a file whose only points are commits is as it is now.
    for path in ["docs/readme.md", "src/app.txt"] {
        label(
            &mut marks,
            &mut vectors,
            "history.file",
            json!({"project": PROJECT, "path": path, "marks": true}),
        );
    }
    let point = server_point.expect("a server history point for docs/readme.md");
    let (request, response, _) = run.call(
        "history.content",
        json!({"project": PROJECT, "point": point}),
    );
    check_type("history.content", &response);
    let mut request = request;
    request["params"]["point"] = json!(normalise_point(&point));
    vectors
        .entry("history.content".into())
        .or_default()
        .push(json!({"request": request, "response": normalise(response)}));
    // Writing files (the project is writable through the trusted folder `~/fx`).
    let crlf_hash = {
        let (_, f, _) = run.call("file.read", p("crlf.txt"));
        f["result"]["hash"].as_str().unwrap().to_owned()
    };
    let zero = "0".repeat(64);
    let writes: Vec<(&str, Value)> = vec![
        (
            "file.save",
            json!({"project": PROJECT, "path": "crlf.txt", "baseHash": crlf_hash, "text": "first\nsecond\nthird\nfourth\n", "session": "s-1", "reason": "auto"}),
        ),
        (
            "file.save",
            json!({"project": PROJECT, "path": "crlf.txt", "baseHash": zero, "text": "x\n"}),
        ),
        (
            "file.save",
            json!({"project": PROJECT, "path": ".env", "baseHash": zero, "text": "X=1\n"}),
        ),
        (
            "file.save",
            json!({"project": PROJECT, "path": ".git/config", "baseHash": zero, "text": "x"}),
        ),
        (
            "file.save",
            json!({"project": PROJECT, "path": "link-in", "baseHash": zero, "text": "x"}),
        ),
        (
            "file.create",
            json!({"project": PROJECT, "path": "notes/new.txt", "text": "made by the page\n"}),
        ),
        (
            "file.create",
            json!({"project": PROJECT, "path": "notes/new.txt", "text": ""}),
        ),
        (
            "file.create",
            json!({"project": PROJECT, "path": ".husky/pre-commit", "text": "#!/bin/sh\n"}),
        ),
        ("folder.create", p("notes/folder")),
        ("folder.create", p("notes/folder")),
        (
            "file.rename",
            json!({"project": PROJECT, "from": "notes/new.txt", "to": "notes/renamed.txt"}),
        ),
        (
            "file.rename",
            json!({"project": PROJECT, "from": "notes/renamed.txt", "to": "link-out/x"}),
        ),
        ("file.delete", p("notes/renamed.txt")),
    ];
    for (method, params) in writes {
        let (request, response, _) = run.call(method, params);
        check_type(method, &response);
        vectors
            .entry(method.to_owned())
            .or_default()
            .push(json!({"request": request, "response": normalise(response)}));
    }
    // Restoring from history (writable through `~/fx`): crlf.txt back to the copy kept before its save; a stale
    // view; a point of another file; purging asks the person (no window in this version).
    let before = {
        let (_, f, _) = run.call("history.file", p("crlf.txt"));
        f["result"]["points"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| {
                p["source"] == "companion"
                    && p["label"]
                        .as_str()
                        .is_some_and(|l| l.starts_with("Before "))
            })
            .and_then(|p| p["point"].as_str().map(str::to_owned))
            .expect("a copy of crlf.txt kept before its save")
    };
    let current = {
        let (_, f, _) = run.call("file.read", p("crlf.txt"));
        f["result"]["hash"].as_str().unwrap().to_owned()
    };
    let history_writes: Vec<(&str, Value)> = vec![
        (
            "history.restore",
            json!({"project": PROJECT, "path": "crlf.txt", "point": before, "currentHash": zero}),
        ),
        (
            "history.restore",
            json!({"project": PROJECT, "path": "docs/readme.md", "point": before, "currentHash": zero}),
        ),
        (
            "history.restore",
            json!({"project": PROJECT, "path": "crlf.txt", "point": before, "currentHash": current}),
        ),
        ("history.requestPurge", json!({"project": PROJECT})),
        // A file that is gone (renamed away), asked as before (without `renames`): a point with content ("Before
        // rename") and one without ("Before create"); the project's feed lists it in `deleted` whatever `since` keeps.
        ("history.file", p("notes/new.txt")),
        (
            "history.project",
            json!({"project": PROJECT, "since": 4_102_444_800_000_u64}),
        ),
    ];
    for (method, params) in history_writes {
        let (request, response, _) = run.call(method, params);
        check_type(method, &response);
        vectors
            .entry(method.to_owned())
            .or_default()
            .push(json!({"request": normalise(request), "response": normalise(response)}));
    }
    assert_eq!(
        std::fs::read(root.join("crlf.txt")).unwrap(),
        b"first\r\nsecond\r\nthird\r\n"
    );
    // The history across the rename the page made (notes/new.txt → notes/renamed.txt), on a connection of its own so
    // that the ids above stay as they were: the new path names where it came from, and with `renames: true` goes on
    // with the old path's points; the old path's earlier points went with it, and it is not among the deleted files.
    {
        // The server notes the new path when its watcher sees it ("External change"): waited for, so that the
        // vectors are the same on every run.
        let window = devtab_server_client::Window::for_project(PROJECT).unwrap();
        let renamed = devtab_server_client::AbsPath::new(root.join("notes/renamed.txt")).unwrap();
        common::wait_until("the server's point of notes/renamed.txt", || {
            run.sup
                .server
                .invoke(
                    &window,
                    &devtab_server_client::Command::HistoryList {
                        path: renamed.clone(),
                    },
                )
                .ok()
                .and_then(|v| v.as_array().map(|a| !a.is_empty()))
                .unwrap_or(false)
        });
        let (tx, out) = mpsc::sync_channel(4096);
        let conn = Arc::new(Conn::new(10, tx, 900 * 1024, Some(false)));
        handle_frame(&run.sup, &conn, relay.to_string().as_bytes());
        handle_frame(&run.sup, &conn, hello.to_string().as_bytes());
        let _welcome = out.recv().unwrap();
        let mut across = Run {
            sup: run.sup.clone(),
            conn,
            out,
            next: 1,
            events: Vec::new(),
        };
        for (method, params) in [
            ("history.file", p("notes/renamed.txt")),
            (
                "history.file",
                json!({"project": PROJECT, "path": "notes/renamed.txt", "renames": true}),
            ),
            (
                "history.file",
                json!({"project": PROJECT, "path": "notes/new.txt", "renames": true}),
            ),
            (
                "history.project",
                json!({"project": PROJECT, "since": 4_102_444_800_000_u64, "renames": true}),
            ),
        ] {
            let (request, response, _) = across.call(method, params);
            check_type(method, &response);
            vectors
                .entry(method.to_owned())
                .or_default()
                .push(json!({"request": request, "response": normalise(response)}));
        }
    }
    // A folder deleted from the page, on a connection of its own so that the ids above stay as they were: its copies
    // are one group of the history, which the answer names. The vectors have no Trash: one that moves into the test's
    // folder stands in for this call only, so that no other vector changes.
    let mut grouped = {
        let (tx, out) = mpsc::sync_channel(4096);
        let conn = Arc::new(Conn::new(11, tx, 900 * 1024, Some(false)));
        handle_frame(&run.sup, &conn, relay.to_string().as_bytes());
        handle_frame(&run.sup, &conn, hello.to_string().as_bytes());
        let _welcome = out.recv().unwrap();
        Run {
            sup: run.sup.clone(),
            conn,
            out,
            next: 1,
            events: Vec::new(),
        }
    };
    std::fs::create_dir_all(root.join("grouped/deep")).unwrap();
    std::fs::write(root.join("grouped/a.txt"), "a\n").unwrap();
    std::fs::write(root.join("grouped/deep/b.txt"), "b\n").unwrap();
    std::fs::write(root.join("grouped/logo.bin"), b"PNG\x00\x01\x02").unwrap();
    struct MoveTrash(std::path::PathBuf);
    impl devtabd::sys::Trash for MoveTrash {
        fn trash(&self, path: &std::path::Path) -> Result<(), devtabd::sys::TrashError> {
            std::fs::create_dir_all(&self.0).map_err(|_| devtabd::sys::TrashError::Unavailable)?;
            std::fs::rename(path, self.0.join(path.file_name().unwrap()))
                .map_err(|_| devtabd::sys::TrashError::Unavailable)
        }
    }
    run.sup
        .set_trash(Some(Arc::new(MoveTrash(dir.path().join("trash")))));
    let (request, response, _) = grouped.call("file.delete", p("grouped"));
    run.sup.set_trash(None);
    check_type("file.delete", &response);
    assert_eq!(response["result"]["files"], 3, "{response}");
    let group_time = response["result"]["groupTimeMs"].as_u64().unwrap();
    vectors
        .entry("file.delete".to_owned())
        .or_default()
        .push(json!({"request": request, "response": normalise(response)}));
    // The group folded in the project's history, and listed page by page. The page of the feed is the group's own
    // millisecond (`since` it, before the next one), so that no point the server notes on its own comes in; its times
    // and cursors are written as the other vectors write them.
    let folder = "Before deleting the folder grouped";
    let (mut request, response, _) = grouped.call(
        "history.project",
        json!({"project": PROJECT, "groups": true, "since": group_time,
               "cursor": format!("{}:~", group_time + 1)}),
    );
    check_type("history.project", &response);
    assert_eq!(response["result"]["groups"][0]["files"], 3, "{response}");
    request["params"]["since"] = json!(0);
    request["params"]["cursor"] = json!("<CURSOR>");
    vectors
        .entry("history.project".to_owned())
        .or_default()
        .push(json!({"request": request, "response": normalise(response)}));
    let mut cursor = Value::Null;
    for params in [
        json!({"project": PROJECT, "group": folder, "groupTimeMs": group_time, "limit": 2}),
        json!({"project": PROJECT, "group": folder, "groupTimeMs": group_time, "limit": 2, "cursor": "<NEXT>"}),
        json!({"project": PROJECT, "group": "Before deleting the folder nowhere", "groupTimeMs": group_time}),
        json!({"project": PROJECT, "group": folder, "groupTimeMs": group_time, "cursor": "c:none@1:61"}),
    ] {
        let mut params = params;
        if params["cursor"] == "<NEXT>" {
            params["cursor"] = cursor.clone();
        }
        let (mut request, response, _) = grouped.call("history.group", params);
        check_type("history.group", &response);
        if let Some(next) = response["result"]["next"].as_str() {
            cursor = json!(next);
        }
        if let Some(c) = request["params"]["cursor"].as_str() {
            request["params"]["cursor"] = json!(normalise_point(c));
        }
        vectors
            .entry("history.group".to_owned())
            .or_default()
            .push(json!({"request": normalise(request), "response": normalise(response)}));
    }
    // The git writes (the project is writable through `~/fx`): the fixture's pre-commit hook refuses every commit.
    let status =
        |run: &mut Run| run.call("git.status", json!({"project": PROJECT})).1["result"].clone();
    let disk_hash = |status: &Value, path: &str| -> Value {
        status["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == path)
            .map_or(Value::Null, |f| f["diskHash"].clone())
    };
    let st = status(&mut run);
    let head = st["headSha"].clone();
    let app = disk_hash(&st, "src/app.txt");
    let new = disk_hash(&st, "src/new.txt");
    let commit = |message: &str, selection: Value, run_hooks: bool, files: Value, head: &Value| {
        json!({"project": PROJECT, "message": message, "selection": selection, "runHooks": run_hooks,
               "expect": {"headSha": head, "files": files}})
    };
    let mut git_calls: Vec<(&str, Value)> = vec![
        ("git.messages", json!({"project": PROJECT})),
        (
            "git.commit",
            commit(
                "Add new.txt",
                json!([{"path": "src/new.txt"}]),
                true,
                json!([{"path": "src/new.txt", "diskHash": new}]),
                &head,
            ),
        ),
        (
            "git.commit",
            commit(
                "Stale",
                json!([{"path": "src/new.txt"}]),
                false,
                json!([{"path": "src/new.txt", "diskHash": zero}]),
                &head,
            ),
        ),
        (
            "git.commit",
            commit("Nothing", json!([]), false, json!([]), &head),
        ),
        (
            "git.commit",
            commit(
                "Change line 15 only",
                json!([{"path": "src/app.txt", "chunks": [1]}]),
                false,
                json!([{"path": "src/app.txt", "diskHash": app}]),
                &head,
            ),
        ),
    ];
    for (method, params) in git_calls.drain(..) {
        let (request, response, stream) = run.call(method, params);
        check_type(method, &response);
        let mut vector = json!({"request": request, "response": normalise(response)});
        if !stream.is_empty() {
            vector["stream"] = Value::Array(stream.into_iter().map(normalise).collect());
        }
        vectors.entry(method.to_owned()).or_default().push(vector);
    }
    let st = status(&mut run);
    let head2 = st["headSha"].clone();
    let new = disk_hash(&st, "src/new.txt");
    // From here the page's own git operations leave marks in the project's history (shown below).
    let marks_since = run.sup.clock.now_ms();
    let (request, response, stream) = run.call(
        "git.commit",
        commit(
            "Add new.txt",
            json!([{"path": "src/new.txt"}]),
            false,
            json!([{"path": "src/new.txt", "diskHash": new}]),
            &head2,
        ),
    );
    check_type("git.commit", &response);
    let added = response["result"]["sha"].clone();
    let mut vector = json!({"request": request, "response": normalise(response)});
    if !stream.is_empty() {
        vector["stream"] = Value::Array(stream.into_iter().map(normalise).collect());
    }
    vectors.entry("git.commit".into()).or_default().push(vector);
    let st = status(&mut run);
    let app = disk_hash(&st, "src/app.txt");
    let git_calls: Vec<(&str, Value)> = vec![
        ("git.messages", json!({"project": PROJECT})),
        // The page's commit, not pushed: `headUndoable` before `git.undoCommit` undoes it.
        ("git.status", json!({"project": PROJECT})),
        (
            "git.undoCommit",
            json!({"project": PROJECT, "headSha": head2}),
        ),
        (
            "git.undoCommit",
            json!({"project": PROJECT, "headSha": added}),
        ),
        (
            "git.rollback",
            json!({"project": PROJECT, "paths": ["src/app.txt", "gone.txt"], "deleteAdded": false,
                   "expect": {"files": [{"path": "src/app.txt", "diskHash": app}, {"path": "gone.txt", "diskHash": null}]}}),
        ),
        (
            "git.rollback",
            json!({"project": PROJECT, "paths": ["src/new.txt"], "deleteAdded": true,
                   "expect": {"files": [{"path": "src/new.txt", "diskHash": new}]}}),
        ),
        (
            "git.rollback",
            json!({"project": PROJECT, "paths": [".env"], "deleteAdded": false,
                   "expect": {"files": [{"path": ".env", "diskHash": null}]}}),
        ),
    ];
    for (method, params) in git_calls {
        if method == "git.rollback" && params["paths"][0] == "src/app.txt" {
            operation_marks(&run, &mut vectors, &root, &relay, &hello, marks_since);
        }
        let (request, response, _) = run.call(method, params);
        check_type(method, &response);
        vectors
            .entry(method.to_owned())
            .or_default()
            .push(json!({"request": request, "response": normalise(response)}));
    }
    // Push, to a bare repository in the test's folder (`file://`; addresses in the stream written `<HOME>`): what
    // would go, the first push without a window, `devtab push-allow` in the project's folder, the push, a stale
    // page, nothing left to go.
    let remote = dir.path().join("remote.git");
    let plain = |cwd: &std::path::Path, args: &[&str]| {
        common::git_ok(cwd, args);
    };
    plain(
        dir.path(),
        &["init", "-q", "--bare", "-b", "main", "remote.git"],
    );
    let remote = remote.canonical().unwrap();
    plain(
        &root,
        &[
            "remote",
            "add",
            "origin",
            &format!("file://{}", remote.display()),
        ],
    );
    let homes: Vec<String> = [dir.path().to_path_buf(), dir.path().canonical().unwrap()]
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    let neutral = |v: Value| -> Value {
        let mut text = v.to_string();
        for h in &homes {
            text = text.replace(h.as_str(), "<HOME>");
        }
        serde_json::from_str(&text).unwrap()
    };
    let push_vector =
        |vectors: &mut BTreeMap<String, Vec<Value>>, run: &mut Run, method: &str, params: Value| {
            let (request, response, stream) = run.call(method, params);
            check_type(method, &response);
            let mut vector =
                json!({"request": request, "response": neutral(normalise(response.clone()))});
            if let Some(first) = stream.first() {
                // git writes to two pipes: how its output is cut into frames differs from run to run, so the
                // vector holds it as one frame.
                let text: String = stream
                    .iter()
                    .map(|f| f["data"]["text"].as_str().unwrap_or_default())
                    .collect();
                let mut one = first.clone();
                one["data"]["text"] = json!(text);
                vector["stream"] = neutral(json!([one]));
            }
            vectors.entry(method.to_owned()).or_default().push(vector);
            response
        };
    let o = push_vector(
        &mut vectors,
        &mut run,
        "git.outgoing",
        json!({"project": PROJECT}),
    );
    let expect = json!({"project": PROJECT, "expect": {"headSha": o["result"]["headSha"],
                        "remote": "origin", "branch": o["result"]["branch"]}});
    push_vector(&mut vectors, &mut run, "git.push", expect.clone());
    let allowed = devtabd::admin::handle(
        &run.sup,
        &devtab_companion_api::admin::AdminRequest::PushAllow { remote: None },
        &devtabd::admin::AdminCaller {
            cwd: Some(root.clone()),
            sandboxed: Some(false),
        },
        &devtabd::confirm::UnavailableConfirmer,
    );
    assert!(
        matches!(
            allowed,
            devtab_companion_api::admin::AdminResponse::Ok { .. }
        ),
        "{allowed:?}"
    );
    push_vector(
        &mut vectors,
        &mut run,
        "git.outgoing",
        json!({"project": PROJECT}),
    );
    push_vector(
        &mut vectors,
        &mut run,
        "git.push",
        json!({"project": PROJECT,
        "expect": {"headSha": "0".repeat(40), "remote": "origin", "branch": o["result"]["branch"]}}),
    );
    push_vector(&mut vectors, &mut run, "git.push", expect.clone());
    push_vector(
        &mut vectors,
        &mut run,
        "git.outgoing",
        json!({"project": PROJECT}),
    );
    // Fetch and pull (D65): up to date first; a colleague's commit that changes a key the person changed on disk too
    // (fetched, then the pull refuses it: `local-changes`); the person's change undone, a second commit that puts
    // the key back and adds a file (fetched, pulled — a secret comes in as any committed file); a remote that is not
    // one. The colleague commits at fixed times, so that the ids are the same in every run.
    plain(
        dir.path(),
        &[
            "clone",
            "-q",
            &format!("file://{}", remote.display()),
            "other",
        ],
    );
    let other = dir.path().join("other");
    let colleague = |message: &str, day: &str| {
        let date = format!("2026-01-{day}T00:00:00Z");
        for args in [
            vec!["add", "-A", "-f"],
            vec!["commit", "-q", "-m", message],
            vec!["push", "-q", "origin", "main"],
        ] {
            let out = common::plain_git_command(&other, &args)
                .env("GIT_AUTHOR_DATE", &date)
                .env("GIT_COMMITTER_DATE", &date)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    };
    let key = std::fs::read(other.join("keys/id_rsa")).unwrap();
    std::fs::write(other.join("keys/id_rsa"), "a colleague's key\n").unwrap();
    colleague("Change the key", "04");
    std::fs::write(root.join("keys/id_rsa"), "the person's key\n").unwrap();
    let mut remote_calls: Vec<(&str, Value)> = vec![
        ("git.pull", json!({"project": PROJECT})),
        ("git.fetch", json!({"project": PROJECT})),
        ("git.pull", json!({"project": PROJECT})),
    ];
    for (method, params) in remote_calls.drain(..) {
        push_vector(&mut vectors, &mut run, method, params);
    }
    std::fs::write(root.join("keys/id_rsa"), &key).unwrap();
    std::fs::write(other.join("keys/id_rsa"), &key).unwrap();
    std::fs::write(other.join("incoming.txt"), "from a colleague\n").unwrap();
    colleague("Put the key back and add a file", "05");
    let remote_calls: Vec<(&str, Value)> = vec![
        ("git.fetch", json!({"project": PROJECT})),
        ("git.pull", json!({"project": PROJECT})),
        ("git.fetch", json!({"project": PROJECT, "remote": "nope"})),
    ];
    for (method, params) in remote_calls {
        push_vector(&mut vectors, &mut run, method, params);
    }
    assert_eq!(
        std::fs::read_to_string(root.join("incoming.txt")).unwrap(),
        "from a colleague\n"
    );
    // Completion (D66), on connections of its own (the ids of the vectors above stay as they were): paths being typed
    // in `src/app.txt`; then names, from files with declarations written here and removed again after, so that no
    // other vector sees them — waited for in the index itself (the server's watcher picks them up), not for a while.
    let connect = |n: u64| {
        let (tx, out) = mpsc::sync_channel(4096);
        let conn = Arc::new(Conn::new(n, tx, 900 * 1024, Some(false)));
        handle_frame(&sup, &conn, relay.to_string().as_bytes());
        handle_frame(&sup, &conn, hello.to_string().as_bytes());
        let _welcome = out.recv().unwrap();
        Run {
            sup: sup.clone(),
            conn,
            out,
            next: 1,
            events: Vec::new(),
        }
    };
    // Branches (D73), on a connection of its own: a branch made at HEAD; a colleague's branch, fetched by the person
    // and checked out through a local branch that tracks it (made at a fixed time, so that the ids are the same in
    // every run); the branches as `git.refs` gives them then; back to main; renamed and deleted; each refusal. The
    // project is back on main with no new branch after it, so that no vector below sees them.
    {
        let date = "2026-01-06T00:00:00Z";
        plain(&other, &["switch", "-q", "-c", "side-topic"]);
        std::fs::write(other.join("side.txt"), "a colleague's side topic\n").unwrap();
        for args in [
            vec!["add", "side.txt"],
            vec!["commit", "-q", "-m", "Side topic"],
            vec!["push", "-q", "origin", "side-topic"],
            vec!["switch", "-q", "main"],
        ] {
            let out = common::plain_git_command(&other, &args)
                .env("GIT_AUTHOR_DATE", date)
                .env("GIT_COMMITTER_DATE", date)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        plain(&root, &["fetch", "-q", "origin"]);
        let mut branches = connect(8);
        let branch_calls: Vec<(&str, Value)> = vec![
            (
                "git.createBranch",
                json!({"project": PROJECT, "name": "side", "checkout": false}),
            ),
            (
                "git.checkout",
                json!({"project": PROJECT, "branch": "origin/side-topic", "remote": true}),
            ),
            ("git.refs", json!({"project": PROJECT})),
            (
                "git.checkout",
                json!({"project": PROJECT, "branch": "main"}),
            ),
            (
                "git.renameBranch",
                json!({"project": PROJECT, "from": "side", "to": "side-renamed"}),
            ),
            (
                "git.deleteBranch",
                json!({"project": PROJECT, "name": "side-topic"}),
            ),
            (
                "git.deleteBranch",
                json!({"project": PROJECT, "name": "side-topic", "unmerged": true}),
            ),
            (
                "git.deleteBranch",
                json!({"project": PROJECT, "name": "side-renamed"}),
            ),
            (
                "git.deleteBranch",
                json!({"project": PROJECT, "name": "main"}),
            ),
            (
                "git.createBranch",
                json!({"project": PROJECT, "name": "origin/main", "checkout": false}),
            ),
            (
                "git.checkout",
                json!({"project": PROJECT, "branch": "nope"}),
            ),
            (
                "git.createBranch",
                json!({"project": PROJECT, "name": "-x", "checkout": true}),
            ),
        ];
        for (method, params) in branch_calls {
            let (request, response, _) = branches.call(method, params);
            check_type(method, &response);
            vectors
                .entry(method.to_owned())
                .or_default()
                .push(json!({"request": request, "response": neutral(normalise(response))}));
        }
        assert!(!root.join("side.txt").exists());
        // Smart and Force Checkout (D78), on a branch of their own (`mode-base`, which holds `modes/a.txt`) so that
        // main and its files stay as they are: a change in the way refused without a mode, put back with `smart`,
        // discarded with `force`; then a change and a new file `smart` cannot put back (the stash kept). The
        // fixture's own changes go along with every switch, untouched. Back on main after, with no branch or stash.
        let commit_env = |args: &[&str]| {
            let out = common::plain_git_command(&root, args)
                .env("GIT_AUTHOR_DATE", date)
                .env("GIT_COMMITTER_DATE", date)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        let lines = |changed: Option<(usize, &str)>| -> String {
            (1..=12)
                .map(|i| match changed {
                    Some((n, text)) if n == i => format!("{text}\n"),
                    _ => format!("mode line {i:02}\n"),
                })
                .collect()
        };
        let identity = [
            "-c",
            "user.name=Contract",
            "-c",
            "user.email=contract@example.invalid",
        ];
        let commit_modes = |message: &str| {
            let mut args: Vec<&str> = identity.to_vec();
            args.extend(["commit", "-q", "--no-verify", "-m", message, "--", "modes"]);
            commit_env(&args);
        };
        plain(&root, &["switch", "-q", "-c", "mode-base"]);
        std::fs::create_dir_all(root.join("modes")).unwrap();
        std::fs::write(root.join("modes/a.txt"), lines(None)).unwrap();
        plain(&root, &["add", "--", "modes"]);
        commit_modes("Modes");
        for (branch, changed) in [
            ("mode-a", (10, "mode line 10 on mode-a")),
            ("mode-b", (2, "mode line 02 on mode-b")),
        ] {
            plain(&root, &["switch", "-q", "-c", branch]);
            std::fs::write(root.join("modes/a.txt"), lines(Some(changed))).unwrap();
            if branch == "mode-b" {
                std::fs::write(root.join("modes/new.txt"), "on mode-b\n").unwrap();
                plain(&root, &["add", "--", "modes"]);
            }
            commit_modes(branch);
            plain(&root, &["switch", "-q", "mode-base"]);
        }
        std::fs::write(
            root.join("modes/a.txt"),
            lines(Some((2, "mode line 02 changed by the person"))),
        )
        .unwrap();
        let mode_calls: Vec<Value> = vec![
            json!({"project": PROJECT, "branch": "mode-a"}),
            json!({"project": PROJECT, "branch": "mode-a", "mode": "smart"}),
            json!({"project": PROJECT, "branch": "mode-base", "mode": "force"}),
        ];
        for params in mode_calls {
            let (request, response, _) = branches.call("git.checkout", params);
            check_type("git.checkout", &response);
            vectors
                .entry("git.checkout".to_owned())
                .or_default()
                .push(json!({"request": request, "response": neutral(normalise(response))}));
        }
        std::fs::write(
            root.join("modes/a.txt"),
            lines(Some((2, "mode line 02 changed by the person"))),
        )
        .unwrap();
        std::fs::write(root.join("modes/new.txt"), "the person's\n").unwrap();
        let (request, response, _) = branches.call(
            "git.checkout",
            json!({"project": PROJECT, "branch": "mode-b", "mode": "smart"}),
        );
        check_type("git.checkout", &response);
        assert_eq!(
            response["result"]["changes"]["restored"], false,
            "{response}"
        );
        vectors
            .entry("git.checkout".to_owned())
            .or_default()
            .push(json!({"request": request, "response": neutral(normalise(response))}));
        plain(&root, &["reset", "-q", "--", "modes"]);
        plain(&root, &["checkout", "-q", "--", "modes"]);
        plain(&root, &["switch", "-q", "main"]);
        plain(&root, &["stash", "drop", "-q"]);
        plain(
            &root,
            &["branch", "-q", "-D", "mode-a", "mode-b", "mode-base"],
        );
        assert!(!root.join("modes").exists());
    }
    let mut page = connect(5);
    for params in [
        json!({"project": PROJECT, "from": "src/app.txt", "prefix": ""}),
        json!({"project": PROJECT, "from": "src/app.txt", "prefix": "../D"}),
        json!({"project": PROJECT, "from": "src/app.txt", "prefix": "../."}),
        json!({"project": PROJECT, "from": "src/app.txt", "prefix": "/keys/"}),
        json!({"project": PROJECT, "from": "src/app.txt", "prefix": "../../", "limit": 5}),
        json!({"project": PROJECT, "from": "", "prefix": "a"}),
    ] {
        let (request, response, _) = page.call("completion.paths", params);
        check_type("completion.paths", &response);
        vectors
            .entry("completion.paths".into())
            .or_default()
            .push(json!({"request": request, "response": normalise(response)}));
    }
    std::fs::write(
        root.join("src/complete.rs"),
        "pub struct Completer;\n\nimpl Completer {\n    pub fn complete_word(&self) {}\n}\n\npub fn compute() {}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/repo.ts"),
        "export class Repo {\n  saveAll(): void {}\n}\n\nexport function completeAll(): void {}\n",
    )
    .unwrap();
    let mut poll = connect(6);
    let deadline = Instant::now() + common::PATIENCE;
    loop {
        let (_, found, _) = poll.call(
            "completion.names",
            json!({"project": PROJECT, "prefix": "comp"}),
        );
        if found["result"]["complete"] == true
            && found["result"]["items"]
                .as_array()
                .is_some_and(|items| items.len() == 4)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the index never found the declarations of the new files: {found}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    drop(poll);
    for params in [
        json!({"project": PROJECT, "prefix": "comp"}),
        json!({"project": PROJECT, "prefix": "COMP", "path": "src/complete.rs", "limit": 1}),
        json!({"project": PROJECT, "prefix": "save"}),
        json!({"project": PROJECT, "prefix": "Rea"}),
        json!({"project": PROJECT, "prefix": "a.b"}),
    ] {
        let (request, response, _) = page.call("completion.names", params);
        check_type("completion.names", &response);
        vectors
            .entry("completion.names".into())
            .or_default()
            .push(json!({"request": request, "response": normalise(response)}));
    }
    drop(page);
    // Navigation by name (D64), on a connection of its own, from the same files and the same built index.
    let mut nav = connect(7);
    let nav_calls: Vec<(&str, Value)> = vec![
        ("symbols.status", json!({"project": PROJECT})),
        (
            "symbols.find",
            json!({"project": PROJECT, "name": "complete_word"}),
        ),
        (
            "symbols.find",
            json!({"project": PROJECT, "name": "Repo", "kinds": ["class"]}),
        ),
        (
            "symbols.find",
            json!({"project": PROJECT, "name": "comp", "exact": false, "limit": 2}),
        ),
        (
            "symbols.find",
            json!({"project": PROJECT, "name": "Repo.saveAll"}),
        ),
        (
            "symbols.outline",
            json!({"project": PROJECT, "path": "src/complete.rs"}),
        ),
        (
            "symbols.outline",
            json!({"project": PROJECT, "path": "src/repo.ts"}),
        ),
        (
            "symbols.outline",
            json!({"project": PROJECT, "path": ".env"}),
        ),
        (
            "symbols.outline",
            json!({"project": PROJECT, "path": "image.bin"}),
        ),
        (
            "symbols.outline",
            json!({"project": PROJECT, "path": "../outside/secret.txt"}),
        ),
    ];
    for (method, params) in nav_calls {
        let (request, response, _) = nav.call(method, params);
        check_type(method, &response);
        vectors
            .entry(method.to_owned())
            .or_default()
            .push(json!({"request": request, "response": normalise(response)}));
    }
    drop(nav);
    std::fs::remove_file(root.join("src/complete.rs")).unwrap();
    std::fs::remove_file(root.join("src/repo.ts")).unwrap();
    lost_events_gap(&run, &mut vectors, &relay, &hello);
    // Classes and trusted folders; `project.remove` last.
    let fx = dir.path().join("fx");
    let classes: Vec<(&str, Value)> = vec![
        ("locations.list", json!({})),
        ("project.requestAdd", json!({"path": root})),
        ("project.requestAdd", json!({"path": fx.join("outside")})),
        (
            "project.requestAdd",
            json!({"path": fx.join("no-such-folder")}),
        ),
        ("project.requestAdd", json!({"path": "/no-such-folder/app"})),
        ("project.requestAdd", json!({"path": "relative/app"})),
        ("project.requestMine", json!({"project": PROJECT})),
        ("project.setView", json!({"project": PROJECT})),
        ("project.setView", json!({"project": PROJECT})),
        // Read-only now: `headUndoReason: not-mine`, as `git.undoCommit` answers `not-mine`.
        ("git.status", json!({"project": PROJECT})),
        ("project.requestMine", json!({"project": PROJECT})),
        ("env.requestCapture", json!({})),
        ("project.remove", json!({"project": PROJECT})),
        ("project.remove", json!({"project": PROJECT})),
    ];
    for (method, params) in classes {
        let (request, response, _) = run.call(method, params);
        check_type(method, &response);
        vectors
            .entry(method.to_owned())
            .or_default()
            .push(json!({"request": request, "response": normalise(response)}));
        // Read-only now: a label is not put (on the connection of the marks, whose ids stay as they were).
        if method == "git.status" {
            let (request, response, _) = marks.call(
                "history.putMark",
                json!({"project": PROJECT, "name": "in a read-only project"}),
            );
            vectors
                .entry("history.putMark".into())
                .or_default()
                .push(json!({"request": request, "response": normalise(response)}));
        }
    }
    // Open files (the server is not asked anything): a person opens a file outside the project and a secret; the page
    // that reported its focus gets `open.requested`, claims, reads, saves, sees the copies, restores, forgets.
    let note = dir.path().join("notes/todo.md");
    std::fs::create_dir_all(note.parent().unwrap()).unwrap();
    std::fs::write(&note, "- one\r\n- two\r\n").unwrap();
    let key = dir.path().join(".ssh/id_ed25519");
    std::fs::create_dir_all(key.parent().unwrap()).unwrap();
    std::fs::write(&key, "not a key\n").unwrap();
    let record =
        |vectors: &mut BTreeMap<String, Vec<Value>>, run: &mut Run, method: &str, params: Value| {
            let (request, response, _) = run.call(method, params);
            check_type(method, &response);
            vectors.entry(method.to_owned()).or_default().push(
                json!({"request": normalise(request), "response": normalise(response.clone())}),
            );
            response
        };
    record(
        &mut vectors,
        &mut run,
        "page.activity",
        json!({"visible": true, "focusedAt": 1_767_225_600_000_u64}),
    );
    let open_in_terminal = |path: &std::path::Path| {
        let no_terminal = devtabd::confirm::TtyConfirmer::new(false, Box::new(common::NoPrompt));
        let answer = devtabd::admin::handle(
            &sup,
            &devtab_companion_api::admin::AdminRequest::Open {
                path: path.to_string_lossy().into_owned(),
                line: Some(1),
                column: None,
                read_only: false,
            },
            &devtabd::admin::AdminCaller {
                cwd: None,
                sandboxed: Some(false),
            },
            &no_terminal,
        );
        assert!(
            matches!(
                answer,
                devtab_companion_api::admin::AdminResponse::Ok { .. }
            ),
            "{answer:?}"
        );
    };
    let event = |run: &mut Run| -> Value {
        loop {
            let frame: Value =
                serde_json::from_slice(&run.out.recv_timeout(common::PATIENCE).unwrap()).unwrap();
            if frame["name"] == "open.requested" {
                return frame;
            }
        }
    };
    open_in_terminal(&note);
    let requested = event(&mut run);
    assert_eq!(requested["name"], "open.requested", "{requested}");
    let token = requested["data"]["token"].clone();
    vectors
        .entry("open.requested".into())
        .or_default()
        .push(json!({"event": normalise(requested)}));
    record(&mut vectors, &mut run, "openFile.pending", json!({}));
    let claimed = record(
        &mut vectors,
        &mut run,
        "openFile.claim",
        json!({"token": token}),
    );
    record(
        &mut vectors,
        &mut run,
        "openFile.claim",
        json!({"token": token}),
    );
    record(
        &mut vectors,
        &mut run,
        "openFile.claim",
        json!({"token": "x"}),
    );
    let file = claimed["result"]["file"].clone();
    record(&mut vectors, &mut run, "openFile.list", json!({}));
    let text = record(
        &mut vectors,
        &mut run,
        "openFile.read",
        json!({"file": file}),
    );
    let base = text["result"]["hash"].clone();
    let saved = record(
        &mut vectors,
        &mut run,
        "openFile.save",
        json!({"file": file, "baseHash": base, "text": "- one\n- two\n- three\n"}),
    );
    record(
        &mut vectors,
        &mut run,
        "openFile.save",
        json!({"file": file, "baseHash": base, "text": "- lost\n"}),
    );
    let history = record(
        &mut vectors,
        &mut run,
        "openFile.history",
        json!({"file": file}),
    );
    let point = history["result"]["points"][0]["point"].clone();
    record(
        &mut vectors,
        &mut run,
        "openFile.historyContent",
        json!({"file": file, "point": point}),
    );
    record(
        &mut vectors,
        &mut run,
        "openFile.restore",
        json!({"file": file, "point": point, "currentHash": saved["result"]["hash"]}),
    );
    assert_eq!(std::fs::read(&note).unwrap(), b"- one\r\n- two\r\n");
    open_in_terminal(&key);
    let token = event(&mut run)["data"]["token"].clone();
    let secret = run.call("openFile.claim", json!({"token": token})).1["result"]["file"].clone();
    let text = run.call("openFile.read", json!({"file": secret})).1;
    record(
        &mut vectors,
        &mut run,
        "openFile.save",
        json!({"file": secret, "baseHash": text["result"]["hash"], "text": "changed\n"}),
    );
    record(
        &mut vectors,
        &mut run,
        "openFile.read",
        json!({"file": "f_zzzzzzzzzz"}),
    );
    // The pause of writing: the page pauses (every page is told), a write answers `paused`, the state says so; only
    // the terminal resumes.
    let pause = json!({"type": "call", "id": run.next, "method": "companion.pause", "params": {}});
    run.next += 1;
    handle_frame(&run.sup, &run.conn, pause.to_string().as_bytes());
    loop {
        let frame: Value =
            serde_json::from_slice(&run.out.recv_timeout(common::PATIENCE).unwrap()).unwrap();
        if frame["type"] == "event" {
            assert_eq!(frame["name"], "companion.paused", "{frame}");
            vectors
                .entry("companion.paused".into())
                .or_default()
                .push(json!({"event": frame}));
        } else {
            check_type("companion.pause", &frame);
            vectors
                .entry("companion.pause".into())
                .or_default()
                .push(json!({"request": pause, "response": frame}));
            break;
        }
    }
    record(&mut vectors, &mut run, "companion.pause", json!({}));
    record(
        &mut vectors,
        &mut run,
        "openFile.save",
        json!({"file": file, "baseHash": base, "text": "- paused\n"}),
    );
    record(&mut vectors, &mut run, "companion.state", json!({}));
    let no_terminal = devtabd::confirm::TtyConfirmer::new(false, Box::new(common::NoPrompt));
    let resumed = devtabd::admin::handle(
        &sup,
        &devtab_companion_api::admin::AdminRequest::Resume,
        &devtabd::admin::AdminCaller {
            cwd: None,
            sandboxed: Some(false),
        },
        &no_terminal,
    );
    assert!(
        matches!(
            resumed,
            devtab_companion_api::admin::AdminResponse::Ok { .. }
        ),
        "{resumed:?}"
    );
    let told: Value =
        serde_json::from_slice(&run.out.recv_timeout(common::PATIENCE).unwrap()).unwrap();
    assert_eq!(told["name"], "companion.resumed", "{told}");
    vectors
        .entry("companion.resumed".into())
        .or_default()
        .push(json!({"event": told}));
    record(
        &mut vectors,
        &mut run,
        "openFile.forget",
        json!({"file": file}),
    );
    // The page's diagnostics: no method until the person turns them on; then a batch written, one with a record of
    // the wrong shape and one too long, the state's level; at a rate of one a minute, part of a batch, then none.
    let diagnostics = |visit: &str, records: Value| json!({"visit": visit, "records": records});
    let autosave = json!({"t": 1_796_145_327_402_u64, "level": "warn", "cat": "projects.autosave",
        "msg": "save retried", "ctx": "page", "call": 42, "fields": {"attempt": 2, "code": "rate-limited"}});
    record(
        &mut vectors,
        &mut run,
        "log.write",
        diagnostics("v8Kq2Lr0", json!([autosave])),
    );
    let mut logging = devtab_log::config::LogConfig::default();
    logging.browser.accept = true;
    sup.browser_log.apply(&logging, &logging.directives);
    record(
        &mut vectors,
        &mut run,
        "log.write",
        diagnostics(
            "v8Kq2Lr0",
            json!([autosave, {"t": 1_796_145_327_410_u64, "level": "error", "cat": "uncaught", "ctx": "worker",
                "msg": "unhandled rejection", "fields": {"errorName": "TypeError", "errorMessage": "Failed to fetch"}}]),
        ),
    );
    record(
        &mut vectors,
        &mut run,
        "log.write",
        diagnostics(
            "v8Kq2Lr0",
            json!([
                {"t": 1_796_145_327_500_u64, "level": "info", "cat": "projects", "msg": "below the level", "ctx": "page"},
                {"t": 1_796_145_327_501_u64, "level": "warn", "cat": "projects", "msg": "a connection of its own", "ctx": "page", "conn": 99},
                {"t": 1_796_145_327_502_u64, "level": "error", "cat": "projects", "msg": "x".repeat(300), "ctx": "page"}
            ]),
        ),
    );
    record(&mut vectors, &mut run, "companion.state", json!({}));
    logging.browser.records_per_minute = 1;
    sup.browser_log.apply(&logging, &logging.directives);
    record(
        &mut vectors,
        &mut run,
        "log.write",
        diagnostics("v8Kq2Lr0", json!([autosave, autosave])),
    );
    record(
        &mut vectors,
        &mut run,
        "log.write",
        diagnostics("v8Kq2Lr0", json!([autosave])),
    );
    let written = std::fs::read_to_string(sup.browser_log.path()).unwrap();
    assert_eq!(written.lines().count(), 4, "{written}");
    // Scratches on disk: made, listed, read, written with its version and against a stale one, renamed with a new
    // language, a name against the rules, deleted, then no more. Each change is told to every page after the answer
    // (`scratch.changed`); the page says it claims scratches too (`page.activity.opens`).
    record(
        &mut vectors,
        &mut run,
        "page.activity",
        json!({"visible": true, "focusedAt": 1_767_225_600_000_u64, "opens": ["scratch"]}),
    );
    run.events.clear();
    record(&mut vectors, &mut run, "scratch.list", json!({}));
    let made = record(
        &mut vectors,
        &mut run,
        "scratch.write",
        json!({"name": "scratch", "language": "python", "text": "print(\"hi\")\n"}),
    );
    let id = made["result"]["id"].as_str().unwrap().to_owned();
    let first = made["result"]["version"].clone();
    record(&mut vectors, &mut run, "scratch.list", json!({}));
    record(&mut vectors, &mut run, "scratch.read", json!({"id": id}));
    record(
        &mut vectors,
        &mut run,
        "scratch.write",
        json!({"id": id, "baseVersion": first, "text": "print(\"hello\")\n"}),
    );
    record(
        &mut vectors,
        &mut run,
        "scratch.write",
        json!({"id": id, "baseVersion": first, "text": "lost\n"}),
    );
    record(
        &mut vectors,
        &mut run,
        "scratch.write",
        json!({"name": "a/b", "language": "text", "text": ""}),
    );
    record(
        &mut vectors,
        &mut run,
        "scratch.rename",
        json!({"id": id, "name": "notes", "language": "markdown"}),
    );
    record(&mut vectors, &mut run, "scratch.delete", json!({"id": id}));
    record(&mut vectors, &mut run, "scratch.read", json!({"id": id}));
    // A scratch made from the terminal or the menu bar: told, then offered to this page, which claims it.
    let entry = sup
        .scratches
        .create_new("rust", sup.limits.max_scratches, sup.clock.now_ms())
        .unwrap();
    sup.scratch_saw(&entry.summary);
    let (token, _) = sup
        .offer_scratch(&entry.summary.id)
        .expect("the page that claims scratches is offered the new one");
    let requested = loop {
        let frame: Value =
            serde_json::from_slice(&run.out.recv_timeout(common::PATIENCE).unwrap()).unwrap();
        if frame["name"] == "open.requested" {
            break frame;
        }
        run.events.push(frame);
    };
    assert_eq!(requested["data"]["token"], json!(token));
    vectors
        .entry("open.requested".into())
        .or_default()
        .push(json!({"event": normalise(requested)}));
    let claimed = record(
        &mut vectors,
        &mut run,
        "openFile.claim",
        json!({"token": token}),
    );
    assert_eq!(claimed["result"]["kind"], "scratch", "{claimed}");
    let told: Vec<Value> = std::mem::take(&mut run.events)
        .into_iter()
        .filter(|e| e["name"] == "scratch.changed")
        .collect();
    // Made, written, renamed, deleted; the stale write and the refused name told nothing; the one made outside.
    assert_eq!(told.len(), 5, "{told:?}");
    for event in told {
        vectors
            .entry("scratch.changed".into())
            .or_default()
            .push(json!({"event": normalise(event)}));
    }
    // The browser brought forward, as on Windows, for the scratch just claimed: once. (The opening's time is the
    // future's, so that a slow run is within the few seconds too.)
    let opener = common::RecordingOpener::default();
    opener.brings_forward.store(true, Ordering::SeqCst);
    sup.set_opener(Arc::new(opener));
    *run.conn.forward.lock().unwrap() = Some(u64::MAX);
    record(&mut vectors, &mut run, "page.bringForward", json!({}));
    record(&mut vectors, &mut run, "page.bringForward", json!({}));
    sup.history.watch().stop_all();
    sup.server.stop();
    write_or_compare(&vectors, dir.path());
}

/// A gap of the history with its cause (`lost-events`), on a connection of its own so that the ids of the other
/// vectors stay as they were: the system said it lost file events, so the companion checked the whole project against
/// what it last saw (`CheckWhy::Lost`, as the history's worker runs it); the subscribed page is told `history.gap`,
/// and the project's state and a file's history name the gap with its cause.
fn lost_events_gap(
    run: &Run,
    vectors: &mut BTreeMap<String, Vec<Value>>,
    relay: &Value,
    hello: &Value,
) {
    let (tx, out) = mpsc::sync_channel(4096);
    let conn = Arc::new(Conn::new(13, tx, 900 * 1024, Some(false)));
    handle_frame(&run.sup, &conn, relay.to_string().as_bytes());
    handle_frame(&run.sup, &conn, hello.to_string().as_bytes());
    let _welcome = out.recv().unwrap();
    let mut lost = Run {
        sup: run.sup.clone(),
        conn,
        out,
        next: 1,
        events: Vec::new(),
    };
    let (_, subscribed, _) = lost.call("events.subscribe", json!({"project": PROJECT}));
    assert_eq!(subscribed["type"], "result", "{subscribed}");
    run.sup
        .history
        .check(&run.sup, PROJECT, devtabd::snapshots::check::CheckWhy::Lost);
    let gap = loop {
        let frame: Value =
            serde_json::from_slice(&lost.out.recv_timeout(common::PATIENCE).unwrap()).unwrap();
        if frame["name"] == "history.gap" {
            break frame;
        }
    };
    assert_eq!(gap["data"]["cause"], "lost-events", "{gap}");
    vectors
        .entry("history.gap".into())
        .or_default()
        .push(json!({"event": normalise(gap)}));
    for (method, params) in [
        ("project.state", json!({"project": PROJECT})),
        (
            "history.file",
            json!({"project": PROJECT, "path": "docs/readme.md"}),
        ),
    ] {
        let (request, response, _) = lost.call(method, params);
        check_type(method, &response);
        vectors
            .entry(method.to_owned())
            .or_default()
            .push(json!({"request": request, "response": normalise(response)}));
    }
}

/// Writes the vectors of a run (`DEVTAB_UPDATE_VECTORS`) or compares them with the files, one file a method or event;
/// the run's home folder `home` is written `<HOME>`.
fn write_or_compare(vectors: &BTreeMap<String, Vec<Value>>, home_dir: &std::path::Path) {
    let dir_out = workspace().join("contract/companion-api-v1/vectors");
    let update = std::env::var_os("DEVTAB_UPDATE_VECTORS").is_some();
    // The vectors hold paths of unix (`<HOME>/fx/repo`, `/no-such-folder/app`), taken by script/golden on macOS or
    // Linux: on Windows every call above ran and every answer was parsed into its type, but the files are not
    // compared (D60, as the golden answers are not).
    if cfg!(windows) && !update {
        // Straight to the standard error, past the test runner's capture, so that every run shows it.
        let _ = std::io::Write::write_all(
            &mut std::io::stderr(),
            b"contract: the vectors are taken on macOS and Linux and are not compared on Windows (D60); every call \
              ran and every answer was parsed into its type\n",
        );
        return;
    }
    let mut drift = Vec::new();
    // `project.requestAdd` takes an absolute path: the run's home folder becomes `<HOME>`.
    let home = home_dir.to_str().unwrap().to_owned();
    for (method, list) in vectors {
        let file = dir_out.join(format!("{method}.json"));
        let text = format!(
            "{}\n",
            serde_json::to_string_pretty(&common::sorted_keys(Value::Array(list.clone()))).unwrap()
        )
        .replace(&home, "<HOME>");
        assert!(
            !text.contains(home.as_str()) && !text.contains("/Users/"),
            "a machine path in the vectors of {method}"
        );
        if update {
            std::fs::create_dir_all(&dir_out).unwrap();
            std::fs::write(&file, text).unwrap();
        } else if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
            drift.push(format!("{}:\n{text}", file.display()));
        }
    }
    assert!(
        drift.is_empty(),
        "contract vectors drifted (script/golden writes them again):\n{}",
        drift.join("\n")
    );
}

/// A snapshot's id is random: written `g_<ID>`, in the requests as in the answers.
fn normalise_snapshot(v: Value) -> Value {
    match v {
        Value::String(s) if s.len() == 12 && s.starts_with("g_") => json!("g_<ID>"),
        Value::Object(m) => Value::Object(
            m.into_iter()
                .map(|(k, v)| (k, normalise_snapshot(v)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.into_iter().map(normalise_snapshot).collect()),
        other => other,
    }
}

/// The vectors of the git graph, taken apart from the others (their own server and supervisor, a connection of their
/// own: the calls of the other vectors keep their numbers) on the repository of the graph
/// (`tests/fixtures/make-graph-repo.sh`): an opening in each order, a window and a list of rows, a commit found, the
/// branches that hold a row, two rows compared.
#[test]
fn contract_vectors_of_the_graph() {
    let binary = common::test_server();
    let dir = TempDir::new("contract-graph");
    let out = std::process::Command::new("bash")
        .arg(common::bash_arg(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/make-graph-repo.sh"),
        ))
        .arg(common::bash_arg(&dir.path().join("fx")))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "make-graph-repo.sh: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let root = dir.path().join("fx/repo").canonical().unwrap();
    let c00 = common::git_ok(&root, &["rev-parse", "--short=7", "v0.1"])
        .trim()
        .to_owned();
    let layout = Layout::for_home(dir.path());
    devtabd::dirs::prepare(&layout).unwrap();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let server_log = layout.logs().join("server.log");
    let env = ServerEnv {
        home: dir.path().to_path_buf(),
        tmpdir: std::env::temp_dir(),
        server_home: layout.server_home(),
        git: Some(common::devtab_git()),
    };
    let manager = ServerManager::new(
        common::stdio_server(&binary, env, server_log),
        Arc::new(|_, _| {}),
    );
    let mut config = Config::default();
    config.limits.reads_per_second = 1000;
    config.limits.disk_floor_bytes = 0;
    config.projects.push(ProjectEntry {
        id: PROJECT.into(),
        root,
        class: ProjectClass::View,
        via: Via::Terminal,
        added_ms: 0,
        env: devtabd::config::ProjectEnv::default(),
    });
    let server: Arc<dyn ServerApi> = manager.clone();
    let home = layout.home.clone();
    let sup = Supervisor::new(layout, config, server, clock, None);
    sup.set_browser_system(Arc::new(common::NoBrowser(home)));
    let weak = Arc::downgrade(&sup);
    manager.set_on_ready(Box::new(move || {
        if let Some(s) = weak.upgrade() {
            s.server_ready();
        }
    }));
    manager.start();
    let deadline = Instant::now() + common::PATIENCE;
    while sup.server.status().state != ServerRunState::Running
        || sup.project_state(PROJECT) != devtab_companion_api::methods::ProjectRunState::Open
    {
        assert!(Instant::now() < deadline, "the server did not start");
        std::thread::sleep(Duration::from_millis(100));
    }
    let (tx, out) = mpsc::sync_channel(4096);
    let conn = Arc::new(Conn::new(1, tx, 900 * 1024, Some(false)));
    let mut run = Run {
        sup: sup.clone(),
        conn,
        out,
        next: 1,
        events: Vec::new(),
    };
    let hello = json!({"type": "hello", "extension": "1.4.0", "api": [1]});
    handle_frame(&run.sup, &run.conn, hello.to_string().as_bytes());
    let _welcome = run.out.recv().unwrap();

    let mut vectors: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut record = |run: &mut Run, method: &str, params: Value| -> Value {
        let (request, response, _) = run.call(method, params);
        check_type(method, &response);
        assert_eq!(response["type"], "result", "{method}: {response}");
        vectors.entry(method.to_owned()).or_default().push(json!({
            "request": normalise_snapshot(request),
            "response": normalise_snapshot(normalise(response.clone())),
        }));
        response["result"].clone()
    };
    let opened = record(
        &mut run,
        "git.graph.open",
        json!({"project": PROJECT, "order": "date", "text": null, "author": null, "path": null}),
    );
    let snap = opened["snapshot"].as_str().unwrap().to_owned();
    record(
        &mut run,
        "git.graph.open",
        json!({"project": PROJECT, "order": "grouped"}),
    );
    record(
        &mut run,
        "git.graph.rows",
        json!({"project": PROJECT, "snapshot": snap, "start": 0, "count": 10}),
    );
    record(
        &mut run,
        "git.graph.rows",
        json!({"project": PROJECT, "snapshot": snap, "list": [0, 37, 38]}),
    );
    let found = record(
        &mut run,
        "git.graph.find",
        json!({"project": PROJECT, "snapshot": snap, "sha": c00}),
    );
    assert_eq!(found["row"], 48);
    record(
        &mut run,
        "git.graph.containing",
        json!({"project": PROJECT, "snapshot": snap, "row": 42}),
    );
    record(
        &mut run,
        "git.graph.compare",
        json!({"project": PROJECT, "snapshot": snap, "a": 4, "b": 3}),
    );
    sup.server.stop();
    write_or_compare(&vectors, dir.path());
}

/// Session, attachment and notification ids are random: written `t_<ID>`, `a_<ID>` and `n_<ID>`, in the requests as
/// in the answers.
fn normalise_terminal(v: Value) -> Value {
    match v {
        Value::String(s)
            if s.len() == 12
                && (s.starts_with("t_") || s.starts_with("a_") || s.starts_with("n_")) =>
        {
            json!(format!("{}<ID>", &s[..2]))
        }
        Value::Object(m) => Value::Object(
            m.into_iter()
                .map(|(k, v)| (k, normalise_terminal(v)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.into_iter().map(normalise_terminal).collect()),
        other => other,
    }
}

/// One connection's calls, whose frames may interleave (the streams of `terminal.attach` go on while other calls
/// are answered): frames are kept by call until asked for, events in the order they came.
struct Calls {
    page: common::Page,
    next: u64,
    held: Vec<Value>,
    events: Vec<Value>,
}

impl Calls {
    fn send(&mut self, method: &str, params: Value) -> (u64, Value) {
        let id = self.next;
        self.next += 1;
        let request = json!({"type": "call", "id": id, "method": method, "params": params});
        self.page.send(request.clone());
        (id, request)
    }

    /// The next frame of call `id`.
    fn frame(&mut self, id: u64) -> Value {
        if let Some(at) = self.held.iter().position(|f| f["id"] == id) {
            return self.held.remove(at);
        }
        loop {
            let frame = serde_json::to_value(self.page.recv()).unwrap();
            if frame["type"] == "event" {
                self.events.push(frame);
            } else if frame["id"] == id {
                return frame;
            } else {
                self.held.push(frame);
            }
        }
    }

    /// The next event of `name`.
    fn event(&mut self, name: &str) -> Value {
        if let Some(at) = self.events.iter().position(|e| e["name"] == name) {
            return self.events.remove(at);
        }
        loop {
            let frame = serde_json::to_value(self.page.recv()).unwrap();
            if frame["type"] == "event" && frame["name"] == name {
                return frame;
            }
            self.held.push(frame);
        }
    }

    /// One call to its end: the request, its final frame and its stream frames.
    fn call(&mut self, method: &str, params: Value) -> (Value, Value, Vec<Value>) {
        let (id, request) = self.send(method, params);
        let mut stream = Vec::new();
        loop {
            let frame = self.frame(id);
            if frame["type"] == "stream" {
                stream.push(frame);
            } else {
                return (request, frame, stream);
            }
        }
    }
}

/// The vectors of the terminal, taken apart from the others (a supervisor of a test, a connection of its own: the
/// calls of the other vectors keep their numbers), on the stand-in PTY and the manual clock: the state in `off` and
/// in `allow`, the refusal in `off`, the switch from the page, an opening, a whole stream, an acknowledgement, input,
/// the lead's and another attachment's size, an end, and `terminal.changed`.
#[test]
fn contract_vectors_of_the_terminal() {
    let h = common::Harness::new("contract-terminal");
    let host = h.fake_terminals();
    let mut calls = Calls {
        page: h.page(2, None),
        next: 1,
        held: Vec::new(),
        events: Vec::new(),
    };
    let mut vectors: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut keep = |method: &str, request: Value, response: Value, stream: Vec<Value>| {
        check_type(method, &response);
        let mut vector = json!({
            "request": normalise_terminal(request),
            "response": normalise_terminal(response),
        });
        if !stream.is_empty() {
            for frame in &stream {
                assert!(
                    serde_json::from_value::<TerminalAttachPart>(frame["data"].clone()).is_ok(),
                    "{method}: a stream frame that does not match its type: {frame}"
                );
            }
            vector["stream"] = normalise_terminal(Value::Array(stream));
        }
        vectors.entry(method.to_owned()).or_default().push(vector);
    };
    let mut record = |calls: &mut Calls, method: &str, params: Value| -> Value {
        let (request, response, stream) = calls.call(method, params);
        keep(method, request, response.clone(), stream);
        response
    };
    let home = json!({"columns": 120, "rows": 40, "start": {"kind": "home"}, "background": "dark"});
    record(&mut calls, "terminal.state", json!({}));
    let refused = record(&mut calls, "terminal.open", home.clone());
    assert_eq!(
        refused["error"]["code"], "terminal-not-allowed",
        "{refused}"
    );
    record(
        &mut calls,
        "terminal.setPosition",
        json!({"position": "allow"}),
    );
    let mut events = vec![calls.event("terminal.changed")];
    let session = record(&mut calls, "terminal.open", home)["result"]["session"]
        .as_str()
        .unwrap()
        .to_owned();
    events.push(calls.event("terminal.changed"));
    let shell = host.last().unwrap();
    // A session whose program wrote `hello` and exited, opened a second later without telling (the registry
    // itself): `terminal.state` lists it second.
    h.clock.advance(1000);
    let done = h
        .sup
        .terminals
        .open(devtabd::terminal::Start::Home, 80, 24)
        .unwrap()
        .session;
    let done_pty = host.last().unwrap();
    done_pty.push_output(b"hello\r\n");
    done_pty.exit(Some(0));
    common::wait_until("the program exited", || {
        h.sup
            .terminals
            .list()
            .iter()
            .any(|l| l.session == done && l.state == "exited")
    });
    record(&mut calls, "terminal.state", json!({}));
    let whole = record(&mut calls, "terminal.attach", json!({"session": done}));
    assert_eq!(whole["result"]["reason"], "exited", "{whole}");
    // Two attachments to the shell: the first leads.
    let (lead_call, _) = calls.send("terminal.attach", json!({"session": session}));
    let lead = calls.frame(lead_call)["data"]["attachment"]
        .as_str()
        .unwrap()
        .to_owned();
    let (other_call, _) = calls.send("terminal.attach", json!({"session": session, "from": 0}));
    let other = calls.frame(other_call)["data"]["attachment"]
        .as_str()
        .unwrap()
        .to_owned();
    // The shell had no view until the lead attached: that is told too.
    events.push(calls.event("terminal.changed"));
    shell.push_output(b"$ ");
    common::wait_until("the output in the ring", || {
        h.sup
            .terminals
            .list()
            .iter()
            .any(|l| l.session == session && l.end == 2)
    });
    h.clock.advance(4);
    assert_eq!(calls.frame(lead_call)["data"]["kind"], "output");
    record(
        &mut calls,
        "terminal.ack",
        json!({"attachment": lead, "bytes": 2}),
    );
    record(
        &mut calls,
        "terminal.input",
        json!({"attachment": lead, "data": "bHMK"}),
    );
    assert_eq!(shell.input(), b"ls\n");
    record(
        &mut calls,
        "terminal.resize",
        json!({"attachment": lead, "columns": 100, "rows": 30}),
    );
    record(
        &mut calls,
        "terminal.resize",
        json!({"attachment": other, "columns": 90, "rows": 20}),
    );
    // A notification in the companion's words while the menu bar program is not running; one in the program's own
    // words once it asked; one too soon after it; and a click on the second, which comes back to this connection.
    record(
        &mut calls,
        "terminal.notify",
        json!({"session": session, "kind": "finished", "seconds": 83}),
    );
    h.clock.advance(10_000);
    let _ = h.admin_no_tty(devtab_companion_api::admin::AdminRequest::MenuBar, None);
    let notified = record(
        &mut calls,
        "terminal.notify",
        json!({"session": session, "kind": "waiting", "need": "question",
               "text": {"title": "Deploy", "body": "Continue with the rollout?"}}),
    );
    assert_eq!(notified["result"]["menuBar"], "running", "{notified}");
    let too_soon = record(
        &mut calls,
        "terminal.notify",
        json!({"session": session, "kind": "message"}),
    );
    assert_eq!(too_soon["error"]["code"], "rate-limited", "{too_soon}");
    let notice = notified["result"]["notice"].as_str().unwrap().to_owned();
    let _ = h.admin_no_tty(
        devtab_companion_api::admin::AdminRequest::TerminalReveal { notice },
        None,
    );
    let reveal = calls.event("terminal.reveal");
    record(&mut calls, "terminal.end", json!({"session": session}));
    events.push(calls.event("terminal.changed"));
    // A shell the companion cannot mark without the person's files (the stand-in's is `/bin/sh`).
    let marked = record(
        &mut calls,
        "terminal.open",
        json!({"columns": 80, "rows": 24, "start": {"kind": "home"}, "shellMarks": true}),
    );
    // sh has no way to be marked; on Windows the shell is the system's: PowerShell (on) or cmd (unsupported).
    let can_be: &[&str] = if cfg!(windows) {
        &["on", "unsupported"]
    } else {
        &["unsupported"]
    };
    assert!(
        can_be.contains(&marked["result"]["marks"].as_str().unwrap_or_default()),
        "{marked}"
    );
    vectors.insert(
        "terminal.changed".into(),
        events
            .into_iter()
            .map(|e| json!({"event": normalise_terminal(e)}))
            .collect(),
    );
    vectors.insert(
        "terminal.reveal".into(),
        vec![json!({"event": normalise_terminal(reveal)})],
    );
    write_or_compare(&vectors, h.dir.path());
}

/// The vectors of the links in a terminal's output, on a connection of their own whose relay named the extension
/// (an opening for the editor is bound to it), the stand-in PTY and the recording opener: a project's file with its
/// line and column, a folder, a missing path, a relative path without a folder; an opening for the editor, a folder
/// shown, a file handed to the system's program, a secret refused, a file manager that is not there; an address
/// opened, a scheme refused, a browser that is not there.
#[test]
fn contract_vectors_of_the_links_in_a_terminal() {
    let h = common::Harness::new("contract-links");
    let _host = h.fake_terminals();
    h.sup
        .set_terminal_position(
            devtab_companion_api::admin::TerminalPosition::Allow,
            devtabd::terminal::switch::SetBy::Terminal,
            true,
        )
        .unwrap();
    let session = h
        .sup
        .terminals
        .open(devtabd::terminal::Start::Home, 80, 24)
        .unwrap()
        .session;
    std::fs::create_dir_all(h.home().join("notes")).unwrap();
    std::fs::write(h.home().join("notes/report.pdf"), "%PDF\n").unwrap();
    std::fs::write(h.home().join("notes/.env"), "A=1\n").unwrap();
    let mut calls = Calls {
        page: h.page(
            2,
            Some("chrome-extension://abcdefghijklmnopabcdefghijklmnop/"),
        ),
        next: 1,
        held: Vec::new(),
        events: Vec::new(),
    };
    // The token of an opening is random: written `<TOKEN>`.
    let normalise = |v: Value| {
        let mut v = normalise_terminal(v);
        if let Some(token) = v.pointer_mut("/result/token") {
            *token = json!("<TOKEN>");
        }
        v
    };
    let mut vectors: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut record = |calls: &mut Calls, method: &str, params: Value| -> Value {
        let (request, response, _) = calls.call(method, params);
        check_type(method, &response);
        vectors.entry(method.to_owned()).or_default().push(json!({
            "request": normalise(request),
            "response": normalise(response.clone()),
        }));
        response
    };
    let root = h.root.to_str().unwrap().to_owned();
    let resolve = |text: &str| json!({"session": session, "text": text});
    let found = record(
        &mut calls,
        "terminal.resolvePath",
        resolve(&format!("{root}/src/app.txt:12:5")),
    );
    assert_eq!(found["result"]["place"]["path"], "src/app.txt", "{found}");
    record(&mut calls, "terminal.resolvePath", resolve("~/notes"));
    record(&mut calls, "terminal.resolvePath", resolve("~/none.txt"));
    record(&mut calls, "terminal.resolvePath", resolve("src/app.txt"));
    let open =
        |text: &str, action: &str| json!({"session": session, "text": text, "action": action});
    let editor = record(
        &mut calls,
        "terminal.openPath",
        open(&format!("{root}/src/app.txt:12"), "editor"),
    );
    assert_eq!(editor["result"]["opened"], "editor", "{editor}");
    record(&mut calls, "terminal.openPath", open("~/notes", "reveal"));
    record(
        &mut calls,
        "terminal.openPath",
        open("~/notes/report.pdf", "system"),
    );
    record(
        &mut calls,
        "terminal.openPath",
        open("~/notes/.env", "editor"),
    );
    h.opener
        .fail_with(Some(devtabd::sys::Unavailable::NoOpener));
    record(&mut calls, "terminal.openPath", open("~/notes", "reveal"));
    record(
        &mut calls,
        "terminal.openAddress",
        json!({"url": "javascript:alert(1)"}),
    );
    record(
        &mut calls,
        "terminal.openAddress",
        json!({"url": "https://example.com/docs"}),
    );
    h.opener.fail_with(None);
    // Past the ten seconds of `limits.opensPerTenSeconds`: every click above counted.
    h.clock.advance(10_000);
    record(
        &mut calls,
        "terminal.openAddress",
        json!({"url": "https://example.com/docs"}),
    );
    let based = record(
        &mut calls,
        "terminal.openPath",
        json!({"session": session, "text": "report.pdf", "action": "reveal", "base": "~/notes"}),
    );
    assert_eq!(based["result"]["opened"], "reveal", "{based}");
    assert_eq!(h.opener.calls().len(), 6, "{:?}", h.opener.calls());
    write_or_compare(&vectors, h.dir.path());
}

/// Paths with spaces in a terminal's output (`terminal.findPath`), in a temporary home: a whole path, one in a
/// sentence, the longer of two names, U+202F on disk, shell escapes, a bare name in a base, a line and column, a
/// path that is not there and two refusals. Every text starts with `~/` or none, so the offsets are the same on
/// every machine.
#[test]
fn contract_vectors_of_paths_with_spaces() {
    let h = common::Harness::new("contract-find-path");
    let _host = h.fake_terminals();
    h.sup
        .set_terminal_position(
            devtab_companion_api::admin::TerminalPosition::Allow,
            devtabd::terminal::switch::SetBy::Terminal,
            true,
        )
        .unwrap();
    let session = h
        .sup
        .terminals
        .open(devtabd::terminal::Start::Home, 80, 24)
        .unwrap()
        .session;
    let home = h.home();
    let put = |rel: &str, bytes: &[u8]| {
        let path = home.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    put(
        "Desktop/screens/Screenshot 2023-03-03 at 19.29.00.png",
        &common::png(2, 2, 3),
    );
    put(
        "Desktop/screens/Screenshot 2023-03-10 at 7.05.12\u{202f}PM.png",
        &common::png(2, 2, 3),
    );
    put("decoy/report", b"decoy\n");
    put("decoy/report final.pdf", b"%PDF\n");
    put("notes/My Notes/todo list.md", b"# todo\n");
    let mut calls = Calls {
        page: h.page(
            2,
            Some("chrome-extension://abcdefghijklmnopabcdefghijklmnop/"),
        ),
        next: 1,
        held: Vec::new(),
        events: Vec::new(),
    };
    let mut vectors: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut record = |calls: &mut Calls, params: Value| -> Value {
        let (request, response, _) = calls.call("terminal.findPath", params);
        check_type("terminal.findPath", &response);
        vectors
            .entry("terminal.findPath".to_owned())
            .or_default()
            .push(json!({
                "request": normalise_terminal(request),
                "response": normalise_terminal(response.clone()),
            }));
        response
    };
    let chars = |t: &str, piece: &str| t[..t.find(piece).unwrap()].chars().count();
    let ask = |text: &str, on: &str, starts: Value, views: Value, bases: Value| {
        json!({"session": session, "text": text, "hover": chars(text, on) + 1, "starts": starts,
               "views": views, "bases": bases})
    };
    let shot = "~/Desktop/screens/Screenshot 2023-03-03 at 19.29.00.png";
    let root = |at: usize| json!([{"at": at, "kind": "root"}]);
    let plain = json!(["plain"]);
    let none = json!([]);
    let r = record(
        &mut calls,
        ask(shot, "19.29", root(0), plain.clone(), none.clone()),
    );
    assert_eq!(r["result"]["image"], true, "{r}");
    let text = format!("I saved it to {shot}, then resized it.");
    let r = record(
        &mut calls,
        ask(&text, "2023", root(14), plain.clone(), none.clone()),
    );
    assert_eq!(r["result"]["end"], chars(&text, ", then"), "{r}");
    let text = "See ~/decoy/report final.pdf for details.";
    let r = record(
        &mut calls,
        ask(text, "report", root(4), plain.clone(), none.clone()),
    );
    assert_eq!(r["result"]["end"], chars(text, " for"), "{r}");
    let text = "Found ~/Desktop/screens/Screenshot 2023-03-10 at 7.05.12 PM.png too.";
    let r = record(
        &mut calls,
        ask(text, "7.05", root(6), plain.clone(), none.clone()),
    );
    assert_eq!(r["result"]["found"], true, "{r}");
    let text = shot.replace(' ', "\\ ");
    let r = record(
        &mut calls,
        ask(
            &text,
            "19.29",
            root(0),
            json!(["plain", "unescaped"]),
            none.clone(),
        ),
    );
    assert_eq!(r["result"]["view"], "unescaped", "{r}");
    let text = "  ⎿  Screenshot 2023-03-03 at 19.29.00.png";
    let r = record(
        &mut calls,
        ask(
            text,
            "19.29",
            json!([{"at": 5, "kind": "line"}]),
            plain.clone(),
            json!(["~/Desktop/screens"]),
        ),
    );
    assert_eq!(r["result"]["base"], 0, "{r}");
    let text = "error: ~/notes/My Notes/todo list.md:12:3: bad";
    let r = record(
        &mut calls,
        ask(text, "list", root(7), plain.clone(), none.clone()),
    );
    assert_eq!(
        (&r["result"]["line"], &r["result"]["column"]),
        (&json!(12), &json!(3)),
        "{r}"
    );
    let text = "5. ~/Desktop/screens/Screenshot 2024-01-01 at 10.00.00.png";
    let r = record(
        &mut calls,
        ask(text, "10.00", root(3), plain.clone(), none.clone()),
    );
    assert_eq!(r["result"]["reason"], "missing", "{r}");
    let r = record(
        &mut calls,
        ask(shot, "19.29", json!([]), plain.clone(), none.clone()),
    );
    assert_eq!(r["error"]["data"]["field"], "starts", "{r}");
    let mut past = ask(shot, "19.29", root(0), plain, none);
    past["hover"] = json!(200);
    let r = record(&mut calls, past);
    assert_eq!(r["error"]["data"]["field"], "hover", "{r}");
    write_or_compare(&vectors, h.dir.path());
}

/// Images from a terminal's output, on a connection of their own: the mark of `terminal.resolvePath`, the `image`
/// opening of `terminal.openPath` and `terminal.readImage`, with a 4 × 3 PNG made by the test in its temporary home
/// (its time set, so that `mtimeMs` is the same at every run). The files are named for what they show:
/// `terminal.resolvePath.image`, `terminal.openPath.image`, `terminal.readImage`.
#[test]
fn contract_vectors_of_the_images_in_a_terminal() {
    let h = common::Harness::new("contract-images");
    let _host = h.fake_terminals();
    h.sup
        .set_terminal_position(
            devtab_companion_api::admin::TerminalPosition::Allow,
            devtabd::terminal::switch::SetBy::Terminal,
            true,
        )
        .unwrap();
    let session = h
        .sup
        .terminals
        .open(devtabd::terminal::Start::Home, 80, 24)
        .unwrap()
        .session;
    let pics = h.home().join("pics");
    std::fs::create_dir_all(&pics).unwrap();
    let logo = pics.join("logo.png");
    std::fs::write(&logo, common::png(4, 3, 7)).unwrap();
    // 490 224 hours: `mtimeMs` 1 764 806 400 000.
    std::fs::File::options()
        .write(true)
        .open(&logo)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_hours(490_224))
        .unwrap();
    let mut heic = vec![0, 0, 0, 0x18];
    heic.extend_from_slice(b"ftypheic\0\0\0\0mif1heic");
    std::fs::write(pics.join("photo.heic"), heic).unwrap();
    // A name with U+202F, opened from a base with a plain space (`terminal.openPath`'s `base`).
    std::fs::write(
        pics.join("Screenshot 2023-03-10 at 7.05.12\u{202f}PM.png"),
        common::png(2, 2, 3),
    )
    .unwrap();
    std::fs::write(
        pics.join("logo.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n",
    )
    .unwrap();
    let mut calls = Calls {
        page: h.page(
            2,
            Some("chrome-extension://abcdefghijklmnopabcdefghijklmnop/"),
        ),
        next: 1,
        held: Vec::new(),
        events: Vec::new(),
    };
    // An open image's id is random: written `i_<ID>` (the id never given, `i_aaaaaaaaaa`, stays as it is).
    fn normalise(v: Value) -> Value {
        match normalise_terminal(v) {
            Value::String(s) if s.len() == 12 && s.starts_with("i_") && s != "i_aaaaaaaaaa" => {
                json!("i_<ID>")
            }
            Value::Object(m) => {
                Value::Object(m.into_iter().map(|(k, v)| (k, normalise(v))).collect())
            }
            Value::Array(a) => Value::Array(a.into_iter().map(normalise).collect()),
            other => other,
        }
    }
    let mut vectors: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut record = |calls: &mut Calls, file: &str, method: &str, params: Value| -> Value {
        let (request, response, _) = calls.call(method, params);
        check_type(method, &response);
        vectors.entry(file.to_owned()).or_default().push(json!({
            "request": normalise(request),
            "response": normalise(response.clone()),
        }));
        response
    };
    let resolve = |text: &str| json!({"session": session, "text": text});
    let marked = record(
        &mut calls,
        "terminal.resolvePath.image",
        "terminal.resolvePath",
        resolve("~/pics/logo.png"),
    );
    assert_eq!(marked["result"]["image"], true, "{marked}");
    record(
        &mut calls,
        "terminal.resolvePath.image",
        "terminal.resolvePath",
        resolve("~/pics/logo.svg"),
    );
    let open = |text: &str| json!({"session": session, "text": text, "action": "editor"});
    let opened = record(
        &mut calls,
        "terminal.openPath.image",
        "terminal.openPath",
        open("~/pics/logo.png"),
    );
    let id = opened["result"]["image"].as_str().unwrap().to_owned();
    record(
        &mut calls,
        "terminal.openPath.image",
        "terminal.openPath",
        open("~/pics/photo.heic"),
    );
    let spaced = record(
        &mut calls,
        "terminal.openPath.image",
        "terminal.openPath",
        json!({"session": session, "text": "Screenshot 2023-03-10 at 7.05.12 PM.png", "action": "editor",
               "base": "~/pics"}),
    );
    assert_eq!(spaced["result"]["opened"], "image", "{spaced}");
    let read = record(
        &mut calls,
        "terminal.readImage",
        "terminal.readImage",
        json!({ "image": id }),
    );
    assert_eq!(read["result"]["type"], "image/png", "{read}");
    assert_eq!(
        read["result"]["mtimeMs"],
        json!(1_764_806_400_000.0),
        "{read}"
    );
    record(
        &mut calls,
        "terminal.readImage",
        "terminal.readImage",
        json!({"image": "i_aaaaaaaaaa"}),
    );
    record(
        &mut calls,
        "terminal.readImage",
        "terminal.readImage",
        json!({"image": "logo.png"}),
    );
    write_or_compare(&vectors, h.dir.path());
}

/// The vectors of sessions without a view, taken apart as the terminal's are: a lease that keeps an attachment and
/// one that drops another (its stream ends with `cancelled`), the setting from the page and a choice it does not
/// take.
#[test]
fn contract_vectors_of_sessions_without_a_view() {
    let h = common::Harness::new("contract-terminal-lost");
    let _host = h.fake_terminals();
    h.sup
        .set_terminal_position(
            devtab_companion_api::admin::TerminalPosition::Allow,
            devtabd::terminal::switch::SetBy::Terminal,
            true,
        )
        .unwrap();
    let mut calls = Calls {
        page: h.page(2, None),
        next: 1,
        held: Vec::new(),
        events: Vec::new(),
    };
    let mut vectors: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut record = |calls: &mut Calls, method: &str, params: Value| -> Value {
        let (request, response, _) = calls.call(method, params);
        check_type(method, &response);
        vectors.entry(method.to_owned()).or_default().push(json!({
            "request": normalise_terminal(request),
            "response": normalise_terminal(response.clone()),
        }));
        response
    };
    let session = h
        .sup
        .terminals
        .open(devtabd::terminal::Start::Home, 80, 24)
        .unwrap()
        .session;
    let attachment = |calls: &mut Calls| {
        let (id, _) = calls.send("terminal.attach", json!({"session": session}));
        let a = calls.frame(id)["data"]["attachment"]
            .as_str()
            .unwrap()
            .to_owned();
        (id, a)
    };
    let (_, kept) = attachment(&mut calls);
    let (gone_call, gone) = attachment(&mut calls);
    let none = record(
        &mut calls,
        "terminal.lease",
        json!({"attachments": [kept, gone]}),
    );
    assert_eq!(none["result"], json!({"dropped": []}), "{none}");
    // Two minutes on: the lease leaves the second out.
    h.clock.advance(120_000);
    let dropped = record(&mut calls, "terminal.lease", json!({"attachments": [kept]}));
    assert_eq!(dropped["result"], json!({"dropped": [gone]}), "{dropped}");
    assert_eq!(calls.frame(gone_call)["error"]["code"], "cancelled");
    let set = record(&mut calls, "terminal.setLostAfter", json!({"after": "8h"}));
    assert_eq!(
        set["result"],
        json!({"lostAfterMs": 28_800_000, "changed": true}),
        "{set}"
    );
    let refused = record(&mut calls, "terminal.setLostAfter", json!({"after": "2h"}));
    assert_eq!(refused["error"]["code"], "invalid-params", "{refused}");
    write_or_compare(&vectors, h.dir.path());
}

/// The vectors of the browser profiles, on a harness of their own: `welcome.profile` of the first page, of a second one
/// that is asked (`choose`) and of one that comes with a name (`hello.profile.json`), each method with its refusals, the
/// browser each says (before the choice and after it), a choice made, and `profiles.changed` as the page of a renamed profile hears it.
#[test]
fn contract_vectors_of_the_browser_profiles() {
    const EXTENSION: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
    let h = common::Harness::new("contract-profiles");
    let mut vectors: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut greet = |id: u64, install: &str, profile: Value| {
        let hello = json!({"type": "hello", "extension": "1.7.0", "api": [1], "install": install, "profile": profile});
        let (page, welcome) = h.page_welcomed(id, Some(EXTENSION), hello.clone());
        let welcome = serde_json::to_value(ServerFrame::Welcome(welcome)).unwrap();
        vectors
            .entry("hello.profile".into())
            .or_default()
            .push(json!({"request": hello, "response": normalise(welcome.clone())}));
        (page, welcome["profile"].clone())
    };
    let (first, chosen) = greet(
        2,
        "7c9e6679-7425-40de-944b-e07fc1f90ae7",
        json!({"name": "Work", "namedMs": 900_000}),
    );
    assert_eq!(chosen["state"], "chosen", "{chosen}");
    first.result("profile.setBrowser", json!({"browser": "chrome"}));
    let (second, choose) = greet(3, "0b9f3a52-6a1d-4c1e-9b7a-3f1f0f6a2c11", json!({}));
    assert_eq!(choose["state"], "choose", "{choose}");
    let work = chosen["id"].as_str().unwrap().to_owned();
    let mut next = 1;
    let mut record = |vectors: &mut BTreeMap<String, Vec<Value>>, method: &str, params: Value| {
        let response = serde_json::to_value(second.call(method, params.clone())).unwrap();
        check_type(method, &response);
        let request = json!({"type": "call", "id": next, "method": method, "params": params});
        next += 1;
        let mut request = normalise(request);
        // An id the test made up stays as it is; the run's own do not.
        if request["params"]["profile"] == "b_<ID>" && params["profile"] == "b_zzzzzzzzzz" {
            request["params"]["profile"] = json!("b_zzzzzzzzzz");
        }
        let mut answered = normalise(response.clone());
        answered["id"] = request["id"].clone();
        vectors
            .entry(method.to_owned())
            .or_default()
            .push(json!({"request": request, "response": answered}));
        response
    };
    let code = |response: &Value| {
        response["error"]["code"]
            .as_str()
            .unwrap_or("ok")
            .to_owned()
    };
    for (method, params, expected) in [
        // Before the choice.
        ("profiles.list", json!({}), "ok"),
        ("profile.setBrowser", json!({"browser": "firefox"}), "ok"),
        (
            "profile.setBrowser",
            json!({"browser": "netscape"}),
            "invalid-params",
        ),
        (
            "profile.setName",
            json!({"name": "Home"}),
            "profile-not-chosen",
        ),
        (
            "profile.addProject",
            json!({"project": PROJECT}),
            "profile-not-chosen",
        ),
        (
            "profile.choose",
            json!({"profile": "b_zzzzzzzzzz"}),
            "not-found",
        ),
        ("profile.choose", json!({}), "ok"),
        // After it.
        ("profile.choose", json!({"profile": work}), "profile-chosen"),
        ("profile.setName", json!({"name": "Home"}), "ok"),
        ("profile.setName", json!({"name": "a/b"}), "invalid-params"),
        (
            "profile.addProject",
            json!({"project": "p_zzzzzzzzzz"}),
            "not-found",
        ),
        ("profile.addProject", json!({"project": PROJECT}), "ok"),
        ("profiles.list", json!({}), "ok"),
    ] {
        let response = record(&mut vectors, method, params);
        assert_eq!(code(&response), expected, "{method} {response}");
    }
    // Renamed in the terminal: every page is told, each with its own profile.
    while first.waiting().is_some() {}
    h.admin_no_tty(
        devtab_companion_api::admin::AdminRequest::ProfileRename {
            profile: "Work".into(),
            name: "Office".into(),
        },
        None,
    );
    let told = serde_json::to_value(first.waiting().expect("told")).unwrap();
    assert_eq!(told["data"]["profile"]["name"], "Office", "{told}");
    vectors.insert(
        "profiles.changed".into(),
        vec![json!({"event": normalise(told)})],
    );
    write_or_compare(&vectors, h.dir.path());
}

/// The vectors of the window to choose a folder, on a harness of their own, the test in the place of the menu bar
/// program: `project.chooseFolder` with its refusals, `project.folderChosen` for each way the window ends, and
/// `companion.folderWindow` as the program starts and ends.
#[test]
fn contract_vectors_of_the_folder_window() {
    const EXTENSION: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
    /// The ids the run gives: the window's request, a project's, and a profile's in the command.
    fn normalise(v: Value) -> Value {
        match v {
            Value::Object(m) => Value::Object(
                m.into_iter()
                    .map(|(k, v)| {
                        let v = match (k.as_str(), v) {
                            ("request", Value::String(_)) => json!("w_<ID>"),
                            ("id", Value::String(_)) => json!("p_<ID>"),
                            ("command", Value::String(s)) => match s.split_once(" b_") {
                                Some((command, _)) => json!(format!("{command} b_<ID>")),
                                None => json!(s),
                            },
                            (_, v) => normalise(v),
                        };
                        (k, v)
                    })
                    .collect(),
            ),
            other => other,
        }
    }
    let h = common::Harness::new("contract-folder-window");
    let page = |id: u64, install: &str| {
        let hello = json!({"type": "hello", "extension": "1.7.0", "api": [1], "install": install, "profile": {}});
        h.page_with(id, Some(EXTENSION), hello)
    };
    let first = page(2, "7c9e6679-7425-40de-944b-e07fc1f90ae7");
    let second = page(3, "0b9f3a52-6a1d-4c1e-9b7a-3f1f0f6a2c11");
    let mut vectors: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut next = 1;
    let mut ask = |vectors: &mut BTreeMap<String, Vec<Value>>,
                   page: &common::Page,
                   params: Value,
                   expected: &str| {
        const METHOD: &str = "project.chooseFolder";
        let response = serde_json::to_value(page.call(METHOD, params.clone())).unwrap();
        check_type(METHOD, &response);
        let code = response["error"]["code"].as_str().unwrap_or("ok");
        assert_eq!(code, expected, "{response}");
        let mut answered = normalise(response);
        answered["id"] = json!(next);
        let request = json!({"type": "call", "id": next, "method": METHOD, "params": params});
        next += 1;
        vectors
            .entry(METHOD.into())
            .or_default()
            .push(json!({"request": request, "response": answered}));
    };
    let event = |vectors: &mut BTreeMap<String, Vec<Value>>, name: &str| {
        let data = first.until(name).1;
        assert!(
            match name {
                "project.folderChosen" =>
                    serde_json::from_value::<FolderChosen>(data.clone()).is_ok(),
                _ => serde_json::from_value::<FolderWindowState>(data.clone()).is_ok(),
            },
            "{data}"
        );
        let event = json!({"type": "event", "name": name, "project": null, "data": data});
        vectors
            .entry(name.into())
            .or_default()
            .push(json!({"event": normalise(event)}));
    };
    let v = &mut vectors;
    ask(v, &second, json!({}), "profile-not-chosen");
    second.result("profile.choose", json!({}));
    ask(v, &second, json!({}), "confirmation-unavailable");
    ask(v, &first, json!({}), "confirmation-unavailable");
    let mut bar = common::MenuBar::start(&h.sup);
    event(v, "companion.folderWindow");
    ask(v, &first, json!({"path": "/w/app"}), "invalid-params");
    let plain = h.dir.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    for (n, answer) in [
        json!({"outcome": "chosen", "path": common::repo(h.dir.path(), "app")}),
        json!({"outcome": "chosen", "path": plain}),
        json!({"outcome": "busy"}),
        json!({"outcome": "cancelled"}),
    ]
    .into_iter()
    .enumerate()
    {
        ask(v, &first, json!({}), "ok");
        if n == 0 {
            ask(v, &second, json!({}), "confirmation-busy");
        }
        bar.asked();
        bar.answer(answer);
        event(v, "project.folderChosen");
    }
    // One was closed above; after the fifth in ten minutes the next one waits.
    for _ in 1..devtabd::confirm::limits::WINDOWS_CLOSED {
        first.result("project.chooseFolder", json!({}));
        bar.asked();
        bar.answer(json!({"outcome": "cancelled"}));
        first.until("project.folderChosen");
    }
    ask(v, &first, json!({}), "rate-limited");
    bar.end();
    event(v, "companion.folderWindow");
    write_or_compare(&vectors, h.dir.path());
}

/// `hello.json` before the terminal, in bytes: the terminal's methods, event and limits add at most 4 KiB to it.
const HELLO_BEFORE_THE_TERMINAL: usize = 14_612;
/// What the marks of the history add to `hello.json`, in bytes, at most: their methods, event and limits in each of
/// its three welcomes.
const THE_MARKS: usize = 1024;
/// What the history across renames adds to `hello.json`, in bytes, at most: its limit in each of the three welcomes.
const THE_RENAMES: usize = 128;
/// What the groups of copies add to `hello.json`, in bytes, at most: their method in each of the three welcomes.
const THE_GROUPS: usize = 128;

/// What the browser profiles add to `hello.json`, in bytes, at most: their four methods, event and limit in each of its
/// three welcomes, and `profile` in the two of a page that names its install number.
const THE_PROFILES: usize = 1024;

/// What the window to choose a folder adds to `hello.json`, in bytes, at most: its method and two events in each of the
/// three welcomes.
const THE_FOLDER_WINDOW: usize = 512;

/// `hello.json` before the update (within the terminal's budget), in bytes: the update's three methods, two events
/// and one limit add at most 1 KiB to it.
const HELLO_BEFORE_THE_UPDATE: usize = 18_602;

/// The vectors of the companion's update, on a harness with a scripted update system (`common::update_stand`) that
/// serves 0.2.0 to a companion that is 0.1.1, in the mode `notify`: the state before and after a check, a check and
/// one too soon, a restart with nothing ready, with a git operation running, and the one that hands over (and
/// `companion.restarting`), a setting in the parameters, and `update.changed`.
#[test]
fn contract_vectors_of_the_update() {
    let (h, _stand) = common::update_stand::harness("contract-update", &["0.2.0"], Some("notify"));
    let mut vectors: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut next = 1;
    let mut call =
        |vectors: &mut BTreeMap<String, Vec<Value>>, method: &str, params: Value| -> Vec<Value> {
            let request = json!({"type": "call", "id": next, "method": method, "params": params});
            next += 1;
            handle_frame(&h.sup, &h.conn, request.to_string().as_bytes());
            let mut events = Vec::new();
            loop {
                let frame: Value =
                    serde_json::from_slice(&h.out.recv_timeout(common::PATIENCE).unwrap()).unwrap();
                if frame["type"] == "event" {
                    events.push(frame);
                    continue;
                }
                check_type(method, &frame);
                vectors
                    .entry(method.to_owned())
                    .or_default()
                    .push(json!({"request": request, "response": frame}));
                return events;
            }
        };
    call(&mut vectors, "update.status", json!({}));
    call(&mut vectors, "update.restart", json!({}));
    call(&mut vectors, "update.check", json!({}));
    call(&mut vectors, "update.check", json!({}));
    // The clock's thread downloads and prepares what the check found; the pages are told.
    h.sup.update_tick();
    let changed: Vec<Value> = std::iter::from_fn(|| h.out.try_recv().ok())
        .map(|bytes| serde_json::from_slice::<Value>(&bytes).unwrap())
        .filter(|frame| frame["name"] == "update.changed")
        .map(|frame| json!({"event": frame}))
        .collect();
    assert!(!changed.is_empty());
    vectors.insert("update.changed".into(), changed);
    call(&mut vectors, "update.status", json!({}));
    {
        let _git = h.sup.git_turn(common::PROJECT).unwrap();
        call(&mut vectors, "update.restart", json!({}));
    }
    call(&mut vectors, "update.restart", json!({"mode": "off"}));
    let events = call(
        &mut vectors,
        "update.restart",
        json!({"endBusySessions": false}),
    );
    vectors.insert(
        "companion.restarting".into(),
        events
            .into_iter()
            .filter(|e| e["name"] == "companion.restarting")
            .map(|e| json!({"event": e}))
            .collect(),
    );
    assert_eq!(vectors["companion.restarting"].len(), 1);
    write_or_compare(&vectors, h.dir.path());
}

#[test]
fn welcome_size() {
    let hello =
        std::fs::read(workspace().join("contract/companion-api-v1/vectors/hello.json")).unwrap();
    const { assert!(HELLO_BEFORE_THE_UPDATE <= HELLO_BEFORE_THE_TERMINAL + 4096) };
    assert!(
        hello.len()
            <= HELLO_BEFORE_THE_UPDATE
                + 1024
                + THE_MARKS
                + THE_RENAMES
                + THE_GROUPS
                + THE_PROFILES
                + THE_FOLDER_WINDOW,
        "hello.json is {} bytes",
        hello.len()
    );
}
