//! Golden answers of the pinned server (§11.1): every command of the enum, run on the fixture repository, its
//! answer normalised (`<ROOT>`, `<OUTSIDE>`, `<HOME>`, times and content ids) and compared with
//! `tests/golden/0.1.44/`. A change in the shape of an answer fails here before it reaches the supervisor.
//! `DEVTAB_UPDATE_GOLDEN=1` (script/golden) writes them again; the writes of files in `tests/golden/0.1.44-writes/`.
//! Also: what the restricted server refuses, and that it snapshots a symlink's target (the gap S6 closes in the
//! supervisor). Each test runs the companion's start-up of the server in a process of its own
//! (`devtab-server-stdio`): the server's library keeps state for the whole process. The answers live with the
//! client, in `crates/devtab-server-client/tests/golden/`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::unnecessary_wraps,
    clippy::match_same_arms
)] // test code

use devtab_server_client::commands::{ConfigKey, Rev, SearchQuery};
use devtab_server_client::handshake::handshake;
use devtab_server_client::pin::Pin;
use devtab_server_client::rpc::{read_message, write_message};
use devtab_server_client::setup::ServerEnv;
use devtab_server_client::stdio::spawn;
use devtab_server_client::{AbsPath, Command, StreamItem, Window};
use serde_json::{Map, Value, json};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The canonical form of a path, as the companion makes it: on Windows without the `\\?\` prefix.
trait Canonical {
    fn canonical(&self) -> std::io::Result<PathBuf>;
}

impl Canonical for Path {
    fn canonical(&self) -> std::io::Result<PathBuf> {
        let c = self.canonicalize()?;
        #[cfg(windows)]
        if let Some(s) = c.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
            return Ok(PathBuf::from(s));
        }
        Ok(c)
    }
}

/// A path as an argument of Git for Windows's `bash` (which reads `\` as an escape): with `/` on Windows.
#[allow(dead_code)]
fn bash_arg(path: &Path) -> std::ffi::OsString {
    #[cfg(windows)]
    return path.to_string_lossy().replace('\\', "/").into();
    #[cfg(not(windows))]
    path.as_os_str().to_owned()
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonical()
        .unwrap()
}

/// The companion's start-up of the server as a program of its own.
fn server() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_devtab-server-stdio"))
}

/// The golden answers, kept with the client.
fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../devtab-server-client/tests/golden")
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(label: &str) -> (Scratch, PathBuf, PathBuf) {
    let dir = workspace()
        .join(".state/test-tmp")
        .join(format!("{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonical().unwrap();
    let out = std::process::Command::new("bash")
        .arg(bash_arg(&workspace().join("tests/fixtures/make-repo.sh")))
        .arg(bash_arg(&dir))
        .output()
        .unwrap();
    assert!(out.status.success());
    let repo = dir.join("repo");
    (Scratch(dir.clone()), dir, repo)
}

fn env_for(dir: &Path) -> ServerEnv {
    std::fs::create_dir_all(dir.join("home")).unwrap();
    ServerEnv {
        home: dir.join("home"),
        tmpdir: std::env::temp_dir(),
        server_home: dir.join("server-home"),
        git: None,
    }
}

/// `devtab-git` as the install makes it (a link named so to the built `devtab`, next to this crate's helper), in
/// `dir`: the server's git through it (D52).
fn devtab_git_in(dir: &Path) -> PathBuf {
    let devtab = server().with_file_name(format!("devtab{}", std::env::consts::EXE_SUFFIX));
    assert!(
        devtab.is_file(),
        "{} is not built: run the workspace's tests (`cargo test --workspace`) or `cargo build -p devtab-cli` first",
        devtab.display()
    );
    let link = dir
        .join("bin")
        .join(format!("devtab-git{}", std::env::consts::EXE_SUFFIX));
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    // On Windows a hard link: a symlink needs a right a person does not have by default.
    #[cfg(unix)]
    std::os::unix::fs::symlink(devtab, &link).unwrap();
    #[cfg(windows)]
    std::fs::hard_link(devtab, &link).unwrap();
    link
}

/// Replaces machine-specific values with placeholders.
fn normalise(v: Value, dir: &Path) -> Value {
    let root = dir.join("repo").to_string_lossy().into_owned();
    let outside = dir.join("outside").to_string_lossy().into_owned();
    let home = dir.join("home").to_string_lossy().into_owned();
    let server_home = dir.join("server-home").to_string_lossy().into_owned();
    fn walk(v: Value, f: &dyn Fn(&str, Value) -> Value) -> Value {
        match v {
            Value::Object(m) => Value::Object(
                m.into_iter()
                    .map(|(k, v)| {
                        let v = walk(v, f);
                        let v = f(&k, v);
                        (k, v)
                    })
                    .collect(),
            ),
            Value::Array(a) => Value::Array(a.into_iter().map(|v| walk(v, f)).collect()),
            other => other,
        }
    }
    let replace = |s: &str| {
        s.replace(&root, "<ROOT>")
            .replace(&outside, "<OUTSIDE>")
            .replace(&server_home, "<SERVER_HOME>")
            .replace(&home, "<HOME>")
    };
    let v = walk(v, &|key, v| match (key, v) {
        ("mtimeMs" | "timestampMs" | "elapsedMs", Value::Number(_)) => json!(0),
        ("id", Value::String(s)) if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) => {
            json!("<ID>")
        }
        (_, Value::String(s)) => Value::String(replace(&s)),
        (_, other) => other,
    });
    let v = match v {
        Value::String(s) => Value::String(replace(&s)),
        other => other,
    };
    system_neutral(v)
}

/// The fixture's `link-git` is a symlink to `.git/config`, and an entry of it carries that file's size, which
/// depends on the system git runs on: macOS's `git init` adds `core.ignorecase` and `core.precomposeunicode`
/// (45 bytes) that Linux's does not. The size of that one entry is written as 0, as times are.
fn system_neutral(v: Value) -> Value {
    match v {
        Value::Object(mut m) => {
            let is_link_git = m
                .get("path")
                .and_then(Value::as_str)
                .is_some_and(|p| p == "<ROOT>/link-git");
            if is_link_git && m.get("size").is_some_and(Value::is_number) {
                m.insert("size".into(), json!(0));
            }
            Value::Object(m.into_iter().map(|(k, v)| (k, system_neutral(v))).collect())
        }
        Value::Array(a) => Value::Array(a.into_iter().map(system_neutral).collect()),
        other => other,
    }
}

/// `v` with the keys of every object in alphabetical order, as the golden files are written and compared:
/// `serde_json` keeps the order the server put them in when another crate of the same build turns on its
/// `preserve_order` (GPUI does, in `cargo test --workspace`), and sorts them otherwise.
fn sorted_keys(v: Value) -> Value {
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

struct Recorder {
    dir: PathBuf,
    golden: PathBuf,
    update: bool,
    n: usize,
    failures: Vec<String>,
}

impl Recorder {
    fn record(&mut self, name: &str, args: Value, answer: Value) {
        self.n += 1;
        let doc = json!({"command": name, "args": normalise(args, &self.dir), "answer": normalise(answer, &self.dir)});
        let file = self.golden.join(format!("{:02}-{name}.json", self.n));
        let text = format!(
            "{}\n",
            serde_json::to_string_pretty(&sorted_keys(doc)).unwrap()
        );
        if self.update {
            std::fs::write(&file, text).unwrap();
        } else if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
            self.failures
                .push(format!("{} differs:\n{text}", file.display()));
        }
    }
}

/// How long a test waits for what must come: only a guard against a hang, never a measure of the machine's speed.
const PATIENCE: Duration = Duration::from_secs(120);

/// Polls `ok` until it holds; fails the test after [`PATIENCE`] with `what`.
fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !ok() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn abs(p: impl Into<PathBuf>) -> AbsPath {
    AbsPath::new(p).unwrap()
}

/// The settings blob of `open_project` changes with every server version and holds nothing the supervisor reads:
/// only its keys are kept, sorted (a map keeps the server's order in a build with `preserve_order`, see
/// [`sorted_keys`]).
fn trim_project(v: Value) -> Value {
    let Value::Object(mut m) = v else { return v };
    if let Some(Value::Object(settings)) = m.remove("settings") {
        let mut keys: Vec<&String> = settings.keys().collect();
        keys.sort_unstable();
        let keys: Vec<Value> = keys.into_iter().map(|k| json!(k)).collect();
        m.insert("settingsKeys".into(), Value::Array(keys));
    }
    Value::Object(m)
}

fn result_or_error(r: Result<Value, devtab_server_client::ServerError>) -> Value {
    match r {
        Ok(v) => json!({"result": v}),
        Err(devtab_server_client::ServerError::Ide { kind, .. }) => {
            json!({"error": {"kind": kind}})
        }
        Err(e) => json!({"error": e.to_string()}),
    }
}

#[test]
#[cfg_attr(
    windows,
    ignore = "the golden answers are taken on macOS and Linux and are not compared on Windows (D60)"
)]
fn golden_answers_of_the_pinned_server() {
    golden_answers(false);
}

/// The same answers, byte for byte, when the server runs git through `devtab-git` (`[server] git`'s default, D52):
/// what git prints reaches the server unchanged. Never writes the answers.
#[test]
#[cfg_attr(
    windows,
    ignore = "the golden answers are taken on macOS and Linux and are not compared on Windows (D60)"
)]
fn golden_answers_of_the_pinned_server_with_git_through_devtab_git() {
    if std::env::var_os("DEVTAB_UPDATE_GOLDEN").is_some() {
        eprintln!("SKIPPED while the answers are taken again: compared after");
        return;
    }
    golden_answers(true);
}

fn golden_answers(through_devtab_git: bool) {
    let binary = server();
    let (_keep, dir, repo) = scratch(if through_devtab_git {
        "golden-devtab-git"
    } else {
        "golden"
    });
    let update = !through_devtab_git && std::env::var_os("DEVTAB_UPDATE_GOLDEN").is_some();
    let golden = goldens().join(Pin::pinned().version);
    if update {
        let _ = std::fs::remove_dir_all(&golden);
        std::fs::create_dir_all(&golden).unwrap();
    }
    let mut env = env_for(&dir);
    if through_devtab_git {
        env.git = Some(devtab_git_in(&dir));
    }
    let w = Window::for_project("p_abcdefgh23").unwrap();
    // The server indexes an opened project on a thread of its own and answers `find_files` from what it has
    // indexed so far (an empty list at first); `indexState` with `indexing: false` says the first scan is complete.
    let indexed = Arc::new(AtomicBool::new(false));
    let on_event = {
        let (indexed, window) = (indexed.clone(), w.as_str().to_owned());
        move |from: Option<String>, event: Value| {
            if from.as_deref() == Some(window.as_str())
                && event["type"] == "indexState"
                && event["indexing"] == false
            {
                indexed.store(true, Ordering::SeqCst);
            }
        }
    };
    let running = spawn(
        &binary,
        &env,
        &dir.join("server.log"),
        Box::new(on_event),
        Box::new(|| {}),
    )
    .unwrap();
    let client = running.client.clone();
    assert_eq!(handshake(&client, &Pin::pinned()).unwrap(), "0.1.44");
    let t = PATIENCE;
    let mut rec = Recorder {
        dir: dir.clone(),
        golden,
        update,
        n: 0,
        failures: Vec::new(),
    };
    let run = |rec: &mut Recorder, c: Command, trim: bool| -> Value {
        let r = client.invoke(&w, &c, t);
        let shown = match &r {
            Ok(v) if trim => json!({"result": trim_project(v.clone())}),
            _ => result_or_error(r.clone()),
        };
        rec.record(c.name(), c.args(Some(0)), shown);
        r.unwrap_or(Value::Null)
    };
    run(&mut rec, Command::OpenProject { path: abs(&repo) }, true);
    run(&mut rec, Command::ProjectTrustList, false);
    run(&mut rec, Command::FsReadDir { path: abs(&repo) }, false);
    run(
        &mut rec,
        Command::FsReadDir {
            path: abs(repo.join("link-out")),
        },
        false,
    );
    run(
        &mut rec,
        Command::FsProbe {
            path: abs(repo.join("src/app.txt")),
        },
        false,
    );
    run(
        &mut rec,
        Command::FsProbe {
            path: abs(repo.join("image.bin")),
        },
        false,
    );
    let doc = run(
        &mut rec,
        Command::DocOpen {
            path: abs(repo.join("crlf.txt")),
        },
        false,
    );
    run(
        &mut rec,
        Command::DocClose {
            doc: doc["id"].as_u64().unwrap(),
        },
        false,
    );
    run(
        &mut rec,
        Command::DocOpen {
            path: abs(repo.join("latin1.txt")),
        },
        false,
    );
    run(&mut rec, Command::DocClose { doc: 999_999 }, false);
    // The answer of a complete index, not of the moment: waited for the server's own word that the scan is done.
    wait_until(
        "the server never said its index of the project is complete",
        || indexed.load(Ordering::SeqCst),
    );
    run(
        &mut rec,
        Command::FindFiles {
            query: "app".into(),
            limit: 10,
        },
        false,
    );
    run(&mut rec, Command::VcsStatus, false);
    run(&mut rec, Command::VcsBranchInfo { repo: abs(&repo) }, false);
    run(
        &mut rec,
        Command::VcsConfigGet {
            repo: abs(&repo),
            key: ConfigKey::UserName,
        },
        false,
    );
    run(
        &mut rec,
        Command::VcsFileAt {
            path: abs(repo.join("src/app.txt")),
            rev: Rev::Head,
        },
        false,
    );
    run(
        &mut rec,
        Command::VcsFileAt {
            path: abs(repo.join("src/app.txt")),
            rev: Rev::Index,
        },
        false,
    );
    run(
        &mut rec,
        Command::VcsFileAt {
            path: abs(repo.join("src/new.txt")),
            rev: Rev::Head,
        },
        false,
    );
    run(
        &mut rec,
        Command::VcsLineHunks {
            path: abs(repo.join("src/app.txt")),
        },
        false,
    );
    run(
        &mut rec,
        Command::VcsDiffHunks {
            old_text: "a\nb\nc\n".into(),
            new_text: "a\nB\nc\nd\n".into(),
        },
        false,
    );
    run(
        &mut rec,
        Command::VcsLog {
            repo: abs(&repo),
            query: devtab_server_client::commands::LogQuery::file(
                abs(repo.join("docs/readme.md")),
                10,
            ),
        },
        false,
    );
    // A change on disk while the project is open makes a history point: waited for in the server's history (asked
    // without recording), not for a while; written again now and then in case the watcher had not settled yet (the
    // same text makes no second point).
    let readme = repo.join("docs/readme.md");
    let points = || {
        client
            .invoke(&w, &Command::HistoryList { path: abs(&readme) }, t)
            .ok()
            .and_then(|v| v.as_array().map(Vec::len))
            .unwrap_or(0)
    };
    let before = points();
    let mut written: Option<Instant> = None;
    wait_until("the server's history has no point of the change", || {
        if points() > before {
            return true;
        }
        if written.is_none_or(|w| w.elapsed() >= Duration::from_secs(2)) {
            std::fs::write(&readme, "# Readme\n\nchanged on disk\n").unwrap();
            written = Some(Instant::now());
        }
        false
    });
    let list = run(
        &mut rec,
        Command::HistoryList {
            path: abs(repo.join("docs/readme.md")),
        },
        false,
    );
    run(
        &mut rec,
        Command::HistoryListDir { path: abs(&repo) },
        false,
    );
    let id = list[0]["id"].as_str().unwrap_or_default().to_owned();
    run(&mut rec, Command::HistoryContent { id }, false);
    let query = SearchQuery {
        pattern: "line 0".into(),
        is_regex: false,
        case_sensitive: false,
        whole_word: false,
        include: vec![],
        exclude: vec![],
        max_matches: 3,
    };
    let search = Command::SearchStart { request: 7, query };
    let rx = client.invoke_stream(&w, &search).unwrap();
    let mut values = Vec::new();
    for item in rx {
        match item {
            StreamItem::Data(v) => values.push(v),
            StreamItem::Done(r) => values.push(json!({"done": r.unwrap()})),
        }
    }
    rec.record("search_start", search.args(Some(0)), Value::Array(values));
    run(&mut rec, Command::CancelRequest { request: 7 }, false);
    // The entries of a folder in a commit (whether a commit holds a file): the root, a folder, a folder that the
    // commit does not have.
    for folder in [repo.clone(), repo.join("docs"), repo.join("notes")] {
        run(
            &mut rec,
            Command::VcsRevisionChildren {
                repo: abs(&repo),
                revision: Rev::commit("a5c8a8f38f555426b8634a56dac2a7423e9f3902").unwrap(),
                directory: abs(folder),
            },
            false,
        );
    }
    // The index of declarations (completion, D66): a file with some written last, so that no answer above sees it;
    // waited for in the index itself, not for a while.
    std::fs::write(
        repo.join("src/complete.rs"),
        "pub struct Completer;\n\nimpl Completer {\n    pub fn complete_word(&self) {}\n}\n",
    )
    .unwrap();
    let find = Command::FindSymbols {
        query: "comp".into(),
        limit: 10,
    };
    wait_until(
        "the index never found the declarations of the new file",
        || {
            client
                .invoke(&w, &find, t)
                .ok()
                .and_then(|v| v.as_array().map(Vec::len))
                == Some(2)
        },
    );
    run(&mut rec, Command::IndexStatus, false);
    run(&mut rec, find, false);
    // The outline of a file from its syntax (navigation, D64): in restricted mode no language server answers. The
    // document is opened and closed around it as the supervisor does; only the outline is recorded.
    let doc = client
        .invoke(
            &w,
            &Command::DocOpen {
                path: abs(repo.join("src/complete.rs")),
            },
            t,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    run(&mut rec, Command::DocOutline { doc }, false);
    client.invoke(&w, &Command::DocClose { doc }, t).unwrap();
    run(&mut rec, Command::CloseProject, false);
    run(&mut rec, Command::ProjectTrustList, false);
    client.close_input();
    let mut child = running.child;
    assert!(
        child.wait().unwrap().success(),
        "the server exits 0 when its stdin closes"
    );
    assert!(
        rec.failures.is_empty(),
        "golden answers drifted (script/golden writes them again):\n{}",
        rec.failures.join("\n")
    );
}

/// A raw JSON-RPC session — only here, in a test — to show what the restricted server refuses and what it does
/// with a symlink (commands the supervisor's enum cannot send).
struct Raw {
    child: std::process::Child,
    reader: BufReader<std::process::ChildStdout>,
    stdin: std::process::ChildStdin,
    id: u64,
}

impl Raw {
    fn start(dir: &Path, binary: &Path) -> Self {
        let env = env_for(dir);
        let stderr = std::fs::File::create(dir.join("raw-server.log")).unwrap();
        let mut child = devtab_server_client::stdio::child_command(binary, &env.vars(), stderr)
            .arg("--stdio")
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            reader,
            stdin,
            id: 0,
        }
    }

    fn invoke(&mut self, cmd: &str, args: Value) -> Value {
        self.id += 1;
        let id = self.id;
        write_message(&mut self.stdin, &json!({"jsonrpc": "2.0", "id": id, "method": "invoke", "params": {"window": "w", "cmd": cmd, "args": args}})).unwrap();
        loop {
            let m: Value =
                serde_json::from_slice(&read_message(&mut self.reader).unwrap().unwrap()).unwrap();
            if m.get("id").and_then(Value::as_u64) == Some(id) && m.get("method").is_none() {
                return m;
            }
        }
    }

    fn kind(m: &Value) -> String {
        let text = m["error"]["message"].as_str().unwrap_or_default();
        serde_json::from_str::<Map<String, Value>>(text)
            .ok()
            .and_then(|e| e.get("kind").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_default()
    }
}

#[test]
fn the_restricted_server_refuses_git_writes_and_snapshots_symlink_targets() {
    let binary = server();
    let (_keep, dir, repo) = scratch("raw");
    let mut raw = Raw::start(&dir, &binary);
    let root = repo.to_string_lossy().into_owned();
    assert!(raw.invoke("open_project", json!({"path": root}))["result"]["root"].is_string());
    // Git writes are refused while the project is not trusted — and the companion never trusts it.
    for (cmd, args) in [
        (
            "vcs_stage",
            json!({"repo": root, "paths": [format!("{root}/src/app.txt")]}),
        ),
        (
            "vcs_commit",
            json!({"repo": root, "message": "x", "options": {"amend": false, "signOff": false, "author": null, "runHooks": true}}),
        ),
        (
            "vcs_discard",
            json!({"repo": root, "paths": [format!("{root}/src/app.txt")]}),
        ),
    ] {
        let m = raw.invoke(cmd, args);
        assert_eq!(Raw::kind(&m), "unavailable", "{cmd}: {m}");
    }
    // The gap S6 closes in the supervisor: a symlink to a file outside becomes a history point of that file. Waited
    // for in the server's history, not for a while; made again now and then in case the watcher had not settled yet
    // (the same target makes no second point).
    let link = repo.join("docs/k");
    let mut made: Option<Instant> = None;
    let mut content = String::new();
    wait_until("the symlink's target has no history point", || {
        let list = raw.invoke("history_list", json!({"path": format!("{root}/docs/k")}));
        if let Some(id) = list["result"][0]["id"].as_str() {
            content = raw.invoke("history_content", json!({"id": id}))["result"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            return true;
        }
        if made.is_none_or(|m| m.elapsed() >= Duration::from_secs(2)) {
            let _ = std::fs::remove_file(&link);
            #[cfg(unix)]
            std::os::unix::fs::symlink("../../outside/secret.txt", &link).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_file(r"..\..\outside\secret.txt", &link).unwrap();
            made = Some(Instant::now());
        }
        false
    });
    assert_eq!(
        content, "outside secret: not for the page\n",
        "the pinned server's behaviour changed: re-read S6"
    );
    let trust = raw.invoke("project_trust_list", json!({}));
    assert_eq!(trust["result"]["locations"], json!([]));
    assert_eq!(trust["result"]["projects"], json!([]));
    drop(raw.stdin);
    assert!(raw.child.wait().unwrap().success());
}

/// Golden answers of the writes of files the supervisor may send (`fs_create_file`, `fs_create_dir`, `fs_rename`,
/// `doc_edit`, `doc_save`) with the settings the companion gives its server, in `tests/golden/<version>-writes/`.
/// Also: a save keeps CRLF, and a character the encoding cannot hold is refused with nothing written.
#[test]
#[cfg_attr(
    windows,
    ignore = "the golden answers are taken on macOS and Linux and are not compared on Windows (D60)"
)]
fn golden_answers_of_the_writes() {
    let binary = server();
    let (_keep, dir, repo) = scratch("golden-writes");
    let update = std::env::var_os("DEVTAB_UPDATE_GOLDEN").is_some();
    let golden = goldens().join(format!("{}-writes", Pin::pinned().version));
    if update {
        let _ = std::fs::remove_dir_all(&golden);
        std::fs::create_dir_all(&golden).unwrap();
    }
    let running = spawn(
        &binary,
        &env_for(&dir),
        &dir.join("server.log"),
        Box::new(|_, _| {}),
        Box::new(|| {}),
    )
    .unwrap();
    let client = running.client.clone();
    assert_eq!(handshake(&client, &Pin::pinned()).unwrap(), "0.1.44");
    let w = Window::for_project("p_abcdefgh23").unwrap();
    let t = PATIENCE;
    let mut rec = Recorder {
        dir: dir.clone(),
        golden,
        update,
        n: 0,
        failures: Vec::new(),
    };
    let run = |rec: &mut Recorder, c: Command, trim: bool| -> Value {
        let r = client.invoke(&w, &c, t);
        let shown = match &r {
            Ok(v) if trim => json!({"result": trim_project(v.clone())}),
            _ => result_or_error(r.clone()),
        };
        rec.record(c.name(), c.args(Some(0)), shown);
        r.unwrap_or(Value::Null)
    };
    run(&mut rec, Command::OpenProject { path: abs(&repo) }, true);
    let new = abs(repo.join("notes/new.txt"));
    run(&mut rec, Command::FsCreateFile { path: new.clone() }, false);
    run(&mut rec, Command::FsCreateFile { path: new.clone() }, false);
    assert_eq!(std::fs::read(new.as_path()).unwrap(), b"");
    let folder = abs(repo.join("notes/folder"));
    run(
        &mut rec,
        Command::FsCreateDir {
            path: folder.clone(),
        },
        false,
    );
    run(&mut rec, Command::FsCreateDir { path: folder }, false);
    let doc = run(
        &mut rec,
        Command::DocOpen {
            path: abs(repo.join("crlf.txt")),
        },
        false,
    );
    let id = doc["id"].as_u64().unwrap();
    let text = doc["text"].as_str().unwrap().to_owned();
    run(
        &mut rec,
        Command::DocEdit {
            doc: id,
            base_version: u32::try_from(doc["version"].as_u64().unwrap()).unwrap(),
            old_len: u32::try_from(text.encode_utf16().count()).unwrap(),
            text: format!("{text}fourth\n"),
        },
        false,
    );
    run(&mut rec, Command::DocSave { doc: id }, false);
    run(&mut rec, Command::DocClose { doc: id }, false);
    assert_eq!(
        std::fs::read(repo.join("crlf.txt")).unwrap(),
        b"first\r\nsecond\r\nthird\r\nfourth\r\n"
    );
    let doc = run(
        &mut rec,
        Command::DocOpen {
            path: abs(repo.join("latin1.txt")),
        },
        false,
    );
    let id = doc["id"].as_u64().unwrap();
    let len = doc["text"].as_str().unwrap().encode_utf16().count();
    run(
        &mut rec,
        Command::DocEdit {
            doc: id,
            base_version: 0,
            old_len: u32::try_from(len).unwrap(),
            text: "snow \u{2603}\n".into(),
        },
        false,
    );
    run(&mut rec, Command::DocSave { doc: id }, false);
    run(&mut rec, Command::DocClose { doc: id }, false);
    assert_eq!(
        std::fs::read(repo.join("latin1.txt")).unwrap(),
        b"caf\xe9 au lait\n"
    );
    let renamed = abs(repo.join("notes/renamed.txt"));
    run(
        &mut rec,
        Command::FsRename {
            from: new,
            to: renamed.clone(),
        },
        false,
    );
    run(
        &mut rec,
        Command::FsRename {
            from: renamed,
            to: abs(repo.join("crlf.txt")),
        },
        false,
    );
    run(&mut rec, Command::CloseProject, false);
    client.close_input();
    let mut child = running.child;
    assert!(child.wait().unwrap().success());
    assert!(
        rec.failures.is_empty(),
        "golden answers drifted (script/golden writes them again):\n{}",
        rec.failures.join("\n")
    );
}
