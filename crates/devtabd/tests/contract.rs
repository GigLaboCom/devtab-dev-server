//! The contract shared with the extension (§11.3): `contract/companion-api-v1/vectors/*.json` — request and answer
//! pairs of every method, errors included, taken from the supervisor's dispatcher running the pinned server on the
//! fixture. Each answer is also parsed into its Rust type (strict: an unknown field fails). `DEVTAB_UPDATE_VECTORS=1`
//! (script/golden) writes them; otherwise they must match. Needs `DEVTAB_TEST_SERVER`.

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

use common::{TempDir, real_server, workspace};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::methods::{
    ClassResult, CompanionState, Created, CreatedVia, Deleted, DiffSides, Empty, EnvCaptured,
    FileText, FoundFile, GitHunks, GitIdentity, GitStatus, HistoryContent, HistoryFile,
    HistoryProject, LocationMode, LocationSummary, ProjectClass, ProjectStateResult,
    ProjectSummary, RequestAdded, Saved, SearchDone, SearchFile, ServerRunState, TreeList, Via,
    Written,
};
use devtab_server_client::spawn::ServerEnv;
use devtabd::api::conn::Conn;
use devtabd::api::handle_frame;
use devtabd::clock::{Clock, SystemClock};
use devtabd::config::{Config, ProjectEntry};
use devtabd::journal::DebugLog;
use devtabd::server::{ServerApi, ServerManager};
use devtabd::state::Supervisor;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

const PROJECT: &str = "p_abcdefgh23";

fn normalise(v: Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.into_iter()
                .map(|(k, v)| {
                    let v = match (k.as_str(), v) {
                        ("mtimeMs", Value::Number(_)) => json!(0),
                        ("timeMs", Value::Number(n))
                            if n.as_u64().is_some_and(|t| t > 1_790_000_000_000) =>
                        {
                            json!(0)
                        }
                        ("point" | "next", Value::String(s)) => json!(normalise_point(&s)),
                        (_, other) => normalise(other),
                    };
                    (k, v)
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.into_iter().map(normalise).collect()),
        other => other,
    }
}

/// Server points carry content ids and times of the run: `s:<ID>@0:<path>`.
fn normalise_point(s: &str) -> String {
    match s
        .strip_prefix("s:")
        .and_then(|r| r.split_once('@'))
        .and_then(|(_, r)| r.split_once(':'))
    {
        Some((_, path)) => format!("s:<ID>@0:{path}"),
        None => s.to_owned(),
    }
}

fn check_type(method: &str, frame: &Value) {
    let Some(result) = frame.get("result").cloned() else {
        return;
    };
    let ok = match method {
        "companion.state" => serde_json::from_value::<CompanionState>(result).is_ok(),
        "projects.list" => serde_json::from_value::<Vec<ProjectSummary>>(result).is_ok(),
        "project.state" => serde_json::from_value::<ProjectStateResult>(result).is_ok(),
        "events.subscribe" | "events.unsubscribe" => {
            serde_json::from_value::<Empty>(result).is_ok()
        }
        "tree.list" => serde_json::from_value::<TreeList>(result).is_ok(),
        "file.read" => serde_json::from_value::<FileText>(result).is_ok(),
        "files.find" => serde_json::from_value::<Vec<FoundFile>>(result).is_ok(),
        "search.start" => serde_json::from_value::<SearchDone>(result).is_ok(),
        "git.status" => serde_json::from_value::<GitStatus>(result).is_ok(),
        "git.identity" => serde_json::from_value::<GitIdentity>(result).is_ok(),
        "diff.sides" => serde_json::from_value::<DiffSides>(result).is_ok(),
        "git.hunks" => serde_json::from_value::<GitHunks>(result).is_ok(),
        "history.file" => serde_json::from_value::<HistoryFile>(result).is_ok(),
        "history.project" => serde_json::from_value::<HistoryProject>(result).is_ok(),
        "history.content" => serde_json::from_value::<HistoryContent>(result).is_ok(),
        "locations.list" => serde_json::from_value::<Vec<LocationSummary>>(result).is_ok(),
        "project.requestAdd" => serde_json::from_value::<RequestAdded>(result).is_ok(),
        "project.requestMine" | "project.setView" => {
            serde_json::from_value::<ClassResult>(result).is_ok()
        }
        "project.remove" => serde_json::from_value::<Empty>(result).is_ok(),
        "env.requestCapture" => serde_json::from_value::<EnvCaptured>(result).is_ok(),
        "file.save" => serde_json::from_value::<Saved>(result).is_ok(),
        "file.create" => serde_json::from_value::<Created>(result).is_ok(),
        "folder.create" | "file.rename" => serde_json::from_value::<Written>(result).is_ok(),
        "file.delete" => serde_json::from_value::<Deleted>(result).is_ok(),
        _ => true,
    };
    assert!(ok, "{method}: the answer does not match its type: {frame}");
}

struct Run {
    sup: Arc<Supervisor>,
    conn: Arc<Conn>,
    out: Receiver<Vec<u8>>,
    next: u64,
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
            let bytes = self
                .out
                .recv_timeout(Duration::from_secs(30))
                .expect("an answer");
            let frame: Value = serde_json::from_slice(&bytes).unwrap();
            match frame["type"].as_str() {
                Some("stream") => stream.push(frame),
                Some("event") => {}
                _ => return (request, frame, stream),
            }
        }
    }
}

#[test]
fn contract_vectors_of_every_method() {
    let Some(binary) = real_server("contract_vectors_of_every_method") else {
        return;
    };
    let dir = TempDir::new("contract");
    let root = common::fixture(&dir.path().join("fx"));
    let layout = Layout::for_home(dir.path());
    devtabd::dirs::prepare(&layout).unwrap();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let log = Arc::new(DebugLog::new(&layout.logs(), clock.clone(), false));
    let env = ServerEnv {
        binary,
        home: dir.path().to_path_buf(),
        tmpdir: std::env::temp_dir(),
        server_home: layout.server_home(),
        stderr_log: layout.logs().join("server.log"),
    };
    let manager = ServerManager::new(env, clock.clone(), log.clone(), Arc::new(|_, _| {}));
    let mut config = Config::default();
    // Vectors must not depend on how fast the machine is: the write rates and the free space are out of the way
    // (their refusals have their own tests in tests/policy.rs).
    config.limits.writes_per_second = 1000;
    config.limits.min_save_interval_ms = 0;
    config.limits.disk_floor_bytes = 0;
    config.projects.push(ProjectEntry {
        id: PROJECT.into(),
        root: root.clone(),
        class: ProjectClass::View,
        via: Via::Terminal,
        added_ms: 0,
    });
    // The fixture lies in a trusted folder (`~/fx`): the project is writable through it.
    config.locations.push(devtabd::config::LocationEntry {
        id: "l_abcdefgh23".into(),
        path: dir.path().join("fx").canonicalize().unwrap(),
        name: "fx".into(),
        mode: LocationMode::Write,
        created_ms: 0,
        created_via: CreatedVia::Terminal,
    });
    let server: Arc<dyn ServerApi> = manager.clone();
    let sup = Supervisor::new(layout, config, server, clock, log, None);
    let weak = Arc::downgrade(&sup);
    manager.set_on_ready(Box::new(move |_| {
        if let Some(s) = weak.upgrade() {
            s.open_all();
        }
    }));
    manager.start();
    let deadline = Instant::now() + Duration::from_secs(60);
    while sup.server.status().state != ServerRunState::Running
        || sup.project_state(PROJECT) != devtab_companion_api::methods::ProjectRunState::Open
    {
        assert!(Instant::now() < deadline, "the server did not start");
        std::thread::sleep(Duration::from_millis(100));
    }
    // A change on disk, so that the server's history has a point.
    std::thread::sleep(Duration::from_millis(500));
    std::fs::write(root.join("docs/readme.md"), "# Readme\n\nchanged on disk\n").unwrap();
    std::thread::sleep(Duration::from_millis(2500));

    let (tx, out) = mpsc::sync_channel(4096);
    let conn = Arc::new(Conn::new(1, tx, 900 * 1024));
    let mut run = Run {
        sup: sup.clone(),
        conn,
        out,
        next: 1,
    };
    let mut vectors: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let hello = json!({"type": "hello", "extension": "1.4.0", "api": [1]});
    handle_frame(&run.sup, &run.conn, hello.to_string().as_bytes());
    let welcome: Value = serde_json::from_slice(&run.out.recv().unwrap()).unwrap();
    vectors
        .entry("hello".into())
        .or_default()
        .push(json!({"request": hello, "response": welcome}));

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
        ("history.file", p("docs/readme.md")),
        ("history.file", p("link-in")),
        ("history.project", json!({"project": PROJECT, "limit": 10})),
        (
            "git.commit",
            json!({"project": PROJECT, "message": "x", "selection": []}),
        ),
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
        // A method this companion does not offer (git writes come later) is filed under its error.
        let file = if method == "git.commit" {
            "unknown-method"
        } else {
            method
        };
        vectors.entry(file.to_owned()).or_default().push(vector);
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
    }
    sup.server.stop();

    let dir_out = workspace().join("contract/companion-api-v1/vectors");
    let update = std::env::var_os("DEVTAB_UPDATE_VECTORS").is_some();
    let mut drift = Vec::new();
    // `project.requestAdd` takes an absolute path: the run's home folder becomes `<HOME>`.
    let home = dir.path().to_str().unwrap().to_owned();
    for (method, list) in &vectors {
        let file = dir_out.join(format!("{method}.json"));
        let text = format!(
            "{}\n",
            serde_json::to_string_pretty(&Value::Array(list.clone())).unwrap()
        )
        .replace(&home, "<HOME>");
        assert!(
            !text.contains(dir.path().to_str().unwrap()) && !text.contains("/Users/"),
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
