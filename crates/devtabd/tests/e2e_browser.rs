//! The real path, end to end: a client speaking Chrome's framing to the relay `devtab-host`, the relay to
//! `devtabd`, `devtabd` to the server inside it on the fixture. Who may connect (S2), the connection limit (S16), the
//! empty trust list, a server that fails: `devtabd` ends (D51) and the page is told; and the terminal: a shell the
//! page opens, types into and ends.

// Unix only for now: its stand-in browsers and login shell are shell scripts, which Windows does not start.
#![cfg(unix)]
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

use common::{TempDir, fixture};
use devtab_companion_api::envelope::ServerFrame;
use devtab_companion_api::errors::ErrorCode;
use devtab_companion_api::frames::{read_frame, write_frame};
use devtab_companion_api::test_clock;
use serde_json::{Value, json};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

const ORIGIN: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";

fn bin(name: &str) -> Option<PathBuf> {
    let p = Path::new(env!("CARGO_BIN_EXE_devtabd")).with_file_name(name);
    if p.is_file() {
        Some(p)
    } else {
        eprintln!(
            "SKIPPED: {name} is not built; run the workspace's tests (`cargo test --workspace`)"
        );
        None
    }
}

struct Companion {
    dir: TempDir,
    home: PathBuf,
    repo: PathBuf,
    daemon: Child,
}

impl Companion {
    fn start(label: &str) -> Self {
        Self::start_with(label, &[])
    }

    /// With variables added to `devtabd`'s environment.
    fn start_with(label: &str, vars: &[(&str, &str)]) -> Self {
        Self::start_at(label, vars, None)
    }

    /// The same, `devtabd`'s clock standing still at `still` (milliseconds since the Unix epoch) until the test
    /// moves it ([`Companion::set_clock`]); without, it follows the system clock.
    fn start_at(label: &str, vars: &[(&str, &str)], still: Option<u64>) -> Self {
        let dir = TempDir::new(label);
        if let Some(at) = still {
            test_clock::write(&dir.path().join("clock"), &at.to_string()).unwrap();
        }
        let repo = fixture(dir.path());
        let home = dir.path().join("home");
        let state = home.join(devtab_companion_api::platform::STATE_IN_HOME);
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("config.toml"), "version = 1\n").unwrap();
        std::fs::write(
            state.join("host.toml"),
            format!("allowed_origins = [\"{ORIGIN}\"]\nmanifests = []\n"),
        )
        .unwrap();
        let daemon = spawn_devtabd(dir.path(), &home, vars);
        let c = Self {
            dir,
            home,
            repo,
            daemon,
        };
        c.wait_for(|s| s.contains("server     running"), common::PATIENCE);
        c
    }

    fn devtab(&self, args: &[&str], cwd: &Path) -> (i32, String) {
        // A stand-in launchctl first on PATH: the tests never ask the real launchd anything.
        let stand_in = self.home.join("bin");
        if !stand_in.join("launchctl").exists() {
            std::fs::create_dir_all(&stand_in).unwrap();
            std::fs::write(stand_in.join("launchctl"), "#!/bin/sh\nexit 1\n").unwrap();
            common::set_mode(stand_in.join("launchctl"), 0o755);
        }
        let out = Command::new(bin("devtab").unwrap())
            .args(args)
            .env("HOME", &self.home)
            .env("PATH", format!("{}:/usr/bin:/bin", stand_in.display()))
            .current_dir(cwd)
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }

    fn wait_for(&self, ok: impl Fn(&str) -> bool, limit: Duration) {
        let deadline = Instant::now() + limit;
        loop {
            let (_, out) = self.devtab(&["status"], &self.home);
            if ok(&out) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the companion did not reach the state; last status:\n{out}"
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Moves `devtabd`'s clock to `at` (never back).
    fn set_clock(&self, at: u64) {
        test_clock::write(&self.dir.path().join("clock"), &at.to_string()).unwrap();
    }

    /// Another `devtabd` in the same home, as launchd or the relay start one after the last ended; not waited for.
    fn start_again(&mut self) {
        self.daemon = spawn_devtabd(self.dir.path(), &self.home, &[]);
    }

    fn run_dir(&self) -> PathBuf {
        self.home
            .join(devtab_companion_api::platform::STATE_IN_HOME)
            .join("run")
    }

    fn stop(mut self) {
        self.halt();
    }

    /// `devtab stop`, waited for; the companion can be started again.
    fn halt(&mut self) {
        let (code, out) = self.devtab(&["stop"], &self.home.clone());
        assert_eq!(code, 0, "{out}");
        let deadline = Instant::now() + common::PATIENCE;
        while self.daemon.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "devtabd did not stop");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// `devtabd` in `home`, with variables added to its environment; its server runs git through `devtab-git` next to
/// it (`[server] git`'s default).
fn spawn_devtabd(dir: &Path, home: &Path, vars: &[(&str, &str)]) -> Child {
    common::devtab_git();
    spawn_devtabd_at(Path::new(env!("CARGO_BIN_EXE_devtabd")), dir, home, vars)
}

/// The same, started by the path `program` (a link to the built `devtabd`: it looks for `devtab-git` there).
fn spawn_devtabd_at(program: &Path, dir: &Path, home: &Path, vars: &[(&str, &str)]) -> Child {
    Command::new(program)
        .env("HOME", home)
        // Never the machine's browsers: an applications folder of the test's own (none in it).
        .env("DEVTAB_APPLICATIONS", dir.join("Applications"))
        // A stand-in login shell: the real one never runs in a test.
        .env(
            "SHELL",
            common::fake_shell(&dir.join("shell"), "export LANG=en_US.UTF-8"),
        )
        // The test's clock: the system's unless the test stops it (`Companion::start_at`).
        .env(test_clock::VAR, dir.join("clock"))
        .envs(vars.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

impl Drop for Companion {
    fn drop(&mut self) {
        if self.daemon.try_wait().ok().flatten().is_none() {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }
}

/// A connection the way Chrome makes one: the relay started with the origin, frames on its stdio.
struct Port {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: ChildStdout,
    next: u64,
}

impl Port {
    fn open(home: &Path, origin: &str) -> Self {
        let mut child = Command::new(bin("devtab-host").unwrap())
            .arg(origin)
            .env("HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        Self {
            child,
            stdin,
            stdout,
            next: 1,
        }
    }

    fn send(&mut self, v: &Value) {
        write_frame(
            self.stdin.as_mut().unwrap(),
            v.to_string().as_bytes(),
            64 << 20,
        )
        .unwrap();
    }

    fn recv(&mut self) -> Option<(usize, ServerFrame)> {
        let bytes = read_frame(&mut self.stdout, 1 << 20).ok()??;
        Some((bytes.len(), serde_json::from_slice(&bytes).unwrap()))
    }

    fn hello(&mut self) -> ServerFrame {
        self.send(&json!({"type": "hello", "extension": "test", "api": [1]}));
        self.recv().unwrap().1
    }

    /// Sends a call and returns its id, without waiting for the answer.
    fn send_call(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"type": "call", "id": id, "method": method, "params": params}));
        id
    }

    /// A call's final frame, the size of the largest frame on the way, and the events seen.
    fn call(&mut self, method: &str, params: Value) -> (ServerFrame, usize) {
        let id = self.send_call(method, params);
        let mut largest = 0;
        let mut chunks = String::new();
        loop {
            let (size, frame) = self.recv().expect("an answer");
            largest = largest.max(size);
            match frame {
                ServerFrame::Chunk { data, last, .. } => {
                    chunks.push_str(&data);
                    if last {
                        return (
                            serde_json::from_str(&std::mem::take(&mut chunks)).unwrap(),
                            largest,
                        );
                    }
                }
                ServerFrame::Result { id: i, .. } | ServerFrame::Error { id: Some(i), .. }
                    if i == id =>
                {
                    return (frame, largest);
                }
                _ => {}
            }
        }
    }

    fn close(mut self) -> i32 {
        drop(self.stdin.take());
        self.child.wait().unwrap().code().unwrap_or(-1)
    }
}

fn result(frame: ServerFrame) -> Value {
    match frame {
        ServerFrame::Result { result, .. } => result,
        other => panic!("{other:?}"),
    }
}

#[test]
fn browser_to_server_end_to_end() {
    if bin("devtab-host").is_none() || bin("devtab").is_none() {
        return;
    }
    let c = Companion::start("e2e");
    let (code, out) = c.devtab(&["add"], &c.repo);
    assert_eq!(code, 0, "{out}");
    std::fs::write(c.repo.join("src/large.txt"), "ab\u{e9}\"\n".repeat(600_000)).unwrap();

    let mut port = Port::open(&c.home, ORIGIN);
    let ServerFrame::Welcome(w) = port.hello() else {
        panic!()
    };
    assert_eq!((w.api, w.server.as_str()), (1, "0.1.44"));
    let projects = result(port.call("projects.list", json!({})).0);
    let pid = projects[0]["id"].as_str().unwrap().to_owned();
    let tree = result(
        port.call("tree.list", json!({"project": pid, "path": ""}))
            .0,
    );
    let names: Vec<&str> = tree["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"src") && !names.contains(&".git"),
        "{names:?}"
    );
    let (frame, largest) = port.call(
        "file.read",
        json!({"project": pid, "path": "src/large.txt"}),
    );
    assert_eq!(result(frame)["text"].as_str().unwrap().len(), 3_600_000);
    assert!(
        largest > 100_000 && largest <= 900 * 1024,
        "largest frame {largest}"
    );
    let (frame, _) = port.call(
        "file.read",
        json!({"project": pid, "path": "../outside/secret.txt"}),
    );
    assert!(
        matches!(&frame, ServerFrame::Error { error, .. } if error.code == ErrorCode::InvalidPath)
    );

    // Four connections at most (S16): the fifth is refused while four are open.
    let mut others: Vec<Port> = (0..3).map(|_| Port::open(&c.home, ORIGIN)).collect();
    for p in &mut others {
        assert!(matches!(p.hello(), ServerFrame::Welcome(_)));
    }
    let mut fifth = Port::open(&c.home, ORIGIN);
    fifth.send(&json!({"type": "hello", "extension": "test", "api": [1]}));
    let (_, frame) = fifth.recv().unwrap();
    assert!(
        matches!(&frame, ServerFrame::Error { id: None, error } if error.code == ErrorCode::TooManyConnections),
        "{frame:?}"
    );
    assert_eq!(fifth.close(), 0);
    for p in others {
        assert_eq!(p.close(), 0);
    }

    // A wrong origin: the relay refuses before connecting.
    let mut wrong = Port::open(
        &c.home,
        "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/",
    );
    let (_, frame) = wrong.recv().unwrap();
    assert!(
        matches!(&frame, ServerFrame::Error { error, .. } if error.code == ErrorCode::PeerNotAllowed)
    );
    assert_eq!(wrong.close(), 3);

    // A process that is not the relay — this test — on the browser socket (S2). (Connecting by name changes the
    // working directory; every path in this file is absolute.)
    let mut direct =
        devtab_companion_api::layout::connect_in(&c.run_dir(), "browser.sock").unwrap();
    let answer = read_frame(&mut direct, 1 << 20).unwrap().unwrap();
    let frame: ServerFrame = serde_json::from_slice(&answer).unwrap();
    assert!(
        matches!(&frame, ServerFrame::Error { error, .. } if error.code == ErrorCode::PeerNotAllowed),
        "{frame:?}"
    );
    let mut rest = Vec::new();
    let _ = direct.read_to_end(&mut rest);
    assert!(rest.is_empty(), "the socket closed after the refusal");

    let tree = result(
        port.call("tree.list", json!({"project": pid, "path": "src"}))
            .0,
    );
    assert!(!tree["entries"].as_array().unwrap().is_empty());
    assert_eq!(port.close(), 0);

    // The supervisor's checks: the server trusts nothing, sockets 0600, folders 0700.
    let (code, out) = c.devtab(&["doctor"], &c.home);
    assert!(out.contains("ok    server trust list: empty"), "{out}");
    assert!(
        out.contains("ok    browser socket: 600") && out.contains("ok    run folder: 700"),
        "{out}"
    );
    assert!(code == 0 || code == 1, "{out}");
    let journal = c.devtab(&["journal", "--lines", "500"], &c.home).1;
    assert!(
        journal.contains("peer-not-allowed") && journal.contains("too-many-connections"),
        "{journal}"
    );
    assert!(
        !journal.contains(c.repo.to_str().unwrap()),
        "a path in the journal"
    );
    c.stop();
}

/// Classes and trusted folders through the real sockets, the real `devtab` and the relay, with the pinned server:
/// trusting, adding read-only and writable, the page's requests inside and outside a trusted folder, what the page
/// sees, removing the folder — and the server still trusts nothing (`project_trust_list` empty: no `folder: true`).
#[test]
fn classes_and_trusted_folders_end_to_end() {
    if bin("devtab-host").is_none() || bin("devtab").is_none() {
        return;
    }
    let c = Companion::start("e2e-classes");
    let work = c.home.join("work");
    let git_init = |dir: &Path| {
        std::fs::create_dir_all(dir).unwrap();
        let out = Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success());
        dir.canonical().unwrap()
    };
    let shop = git_init(&work.join("shop"));
    let deep = git_init(&work.join("client/a/site"));
    let (code, out) = c.devtab(&["trust", ".", "--name", "Work"], &work);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Trusted ~/work as \"Work\" (write)"), "{out}");
    // Another folder from this test (no terminal): trusting is refused, not asked.
    let other = git_init(&c.home.join("other/app"));
    let (code, out) = c.devtab(&["trust", "other"], &c.home);
    assert_eq!(code, 3, "{out}");
    let (code, out) = c.devtab(&["add"], &shop);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("writable (mine, via location, in the trusted folder Work)"),
        "{out}"
    );
    let (code, out) = c.devtab(&["add", "--write", other.to_str().unwrap()], &c.home);
    assert_eq!(code, 3, "{out}");
    assert!(out.contains("devtab add --write"), "{out}");
    let (code, out) = c.devtab(&["add"], &c.repo);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("read-only (view, via terminal)"), "{out}");

    let mut port = Port::open(&c.home, ORIGIN);
    let ServerFrame::Welcome(w) = port.hello() else {
        panic!()
    };
    for m in [
        "locations.list",
        "project.requestAdd",
        "project.requestMine",
        "project.setView",
        "project.remove",
        "env.requestCapture",
    ] {
        assert!(w.methods.iter().any(|x| x == m), "{m} is not in welcome");
    }
    let added = result(port.call("project.requestAdd", json!({"path": deep})).0);
    assert_eq!(
        (added["class"].clone(), added["via"].clone()),
        (json!("mine"), json!("location"))
    );
    let (frame, _) = port.call("project.requestAdd", json!({"path": other}));
    assert!(
        matches!(&frame, ServerFrame::Error { error, .. } if error.code == ErrorCode::ConfirmationUnavailable),
        "{frame:?}"
    );
    let locations = result(port.call("locations.list", json!({})).0);
    assert_eq!(locations[0]["name"], "Work");
    assert_eq!(locations[0]["projects"], 2);
    let projects = result(port.call("projects.list", json!({})).0);
    let by_path = |suffix: &str| {
        projects
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["displayPath"].as_str().unwrap().ends_with(suffix))
            .unwrap()
            .clone()
    };
    assert_eq!(by_path("/shop")["location"], "~/work");
    assert_eq!(by_path("/shop")["locationName"], "Work");
    assert_eq!(by_path("/site")["via"], "location");
    assert_eq!(by_path("/repo")["location"], Value::Null);
    let shop_id = by_path("/shop")["id"].as_str().unwrap().to_owned();
    let (frame, _) = port.call("project.setView", json!({"project": shop_id}));
    assert_eq!(result(frame)["class"], "view");
    let (frame, _) = port.call("project.requestMine", json!({"project": shop_id}));
    assert!(
        matches!(&frame, ServerFrame::Error { error, .. } if error.code == ErrorCode::ConfirmationUnavailable),
        "the person's read-only is not undone by the folder: {frame:?}"
    );
    assert_eq!(port.close(), 0);

    let (code, out) = c.devtab(&["trust", "--list"], &c.home);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Work") && out.contains("~/work"), "{out}");
    let (code, out) = c.devtab(&["untrust", "Work"], &c.home);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("1 project(s) writable only through it are read-only now"),
        "{out}"
    );
    let (_, out) = c.devtab(&["list"], &c.home);
    assert!(!out.contains("mine"), "{out}");
    // The server never trusted anything along the way.
    let (_, out) = c.devtab(&["doctor"], &c.home);
    assert!(out.contains("ok    server trust list: empty"), "{out}");
    let journal = c.devtab(&["journal", "--lines", "500"], &c.home).1;
    assert!(
        journal.contains(r#""method":"untrust""#) && journal.contains("location:l_"),
        "{journal}"
    );
    assert!(
        !journal.contains(work.to_str().unwrap()),
        "a path in the journal"
    );
    c.stop();
}

impl Port {
    /// The token of the next `open.requested` this port is sent.
    fn open_requested(&mut self) -> String {
        loop {
            match self.recv().expect("an event").1 {
                ServerFrame::Event { name, data, .. } if name == "open.requested" => {
                    return data["token"].as_str().unwrap().to_owned();
                }
                _ => {}
            }
        }
    }
}

/// Open files on the real path: `devtab open` in a terminal, the relay naming each page's origin, the page with the
/// latest focus told, a page of another extension unable to claim; reading and saving through the supervisor; and,
/// with no page, the one sentence saying the file waits.
#[test]
fn open_files_end_to_end() {
    const OTHER: &str = "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/";
    if bin("devtab-host").is_none() || bin("devtab").is_none() {
        return;
    }
    let c = Companion::start("e2e-open");
    std::fs::write(
        c.home
            .join(devtab_companion_api::platform::STATE_IN_HOME)
            .join("host.toml"),
        format!("allowed_origins = [\"{ORIGIN}\", \"{OTHER}\"]\nmanifests = []\n"),
    )
    .unwrap();
    let notes = c.home.join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    std::fs::write(notes.join("todo.md"), "- one\r\n").unwrap();
    let mut ours = Port::open(&c.home, ORIGIN);
    let ServerFrame::Welcome(w) = ours.hello() else {
        panic!()
    };
    assert!(w.methods.iter().any(|m| m == "openFile.claim"));
    let mut other = Port::open(&c.home, OTHER);
    other.hello();
    result(
        ours.call(
            "page.activity",
            json!({"visible": true, "focusedAt": 1_767_225_600_000_u64}),
        )
        .0,
    );
    let (code, out) = c.devtab(&["open", "todo.md", "--line", "1"], &notes);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("Opened ~/notes/todo.md on the DevTab.Dev page: editable."),
        "{out}"
    );
    let token = ours.open_requested();
    let (frame, _) = other.call("openFile.claim", json!({"token": token}));
    assert!(
        matches!(&frame, ServerFrame::Error { error, .. } if error.code == ErrorCode::NotFound),
        "another extension claimed it: {frame:?}"
    );
    let claimed = result(ours.call("openFile.claim", json!({"token": token})).0);
    assert_eq!(
        (claimed["kind"].clone(), claimed["line"].clone()),
        (json!("file"), json!(0))
    );
    let file = claimed["file"].clone();
    let text = result(ours.call("openFile.read", json!({"file": file})).0);
    result(
        ours.call(
            "openFile.save",
            json!({"file": file, "baseHash": text["hash"], "text": "- one\n- two\n"}),
        )
        .0,
    );
    assert_eq!(
        std::fs::read(notes.join("todo.md")).unwrap(),
        b"- one\r\n- two\r\n"
    );
    assert_eq!(ours.close(), 0);
    assert_eq!(other.close(), 0);
    // No page: the file waits, and nothing starts a browser.
    let (code, out) = c.devtab(&["open", "todo.md"], &notes);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("~/notes/todo.md waits two minutes for the DevTab.Dev page to be opened"),
        "{out}"
    );
    let (code, out) = c.devtab(&["files", "list"], &c.home);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("edit") && out.contains("~/notes/todo.md"),
        "{out}"
    );
    let (code, out) = c.devtab(&["files", "forget", "notes/todo.md"], &c.home);
    assert_eq!(code, 0, "{out}");
    let (_, out) = c.devtab(&["files", "list"], &c.home);
    assert!(out.contains("No open files"), "{out}");
    let journal = c.devtab(&["journal", "--lines", "500"], &c.home).1;
    assert!(journal.contains(r#""method":"open""#), "{journal}");
    assert!(!journal.contains("todo.md"), "a path in the journal");
    c.stop();
}

/// A server that fails ends `devtabd` (D51): the server's library keeps state for the whole process, so only a new
/// process has a clean server. A debug build's server panics on its thread when asked (`DEVTAB_TEST_PANIC_MS`, on
/// `devtabd`'s clock, which this test moves): `devtabd` ends with its own exit code, its debug log and its journal
/// say why, its sockets are gone, and a page connected through the relay is told that the companion stopped
/// (launchd or the relay starts it again).
#[test]
fn a_server_that_panics_ends_devtabd_and_the_page_is_told() {
    if bin("devtab-host").is_none() || bin("devtab").is_none() {
        return;
    }
    // `devtabd`'s time stands still: the panic comes when the test moves it on, after the page connected, however
    // long the start took.
    let start = 1_800_000_000_000_u64;
    let mut c = Companion::start_at("panic", &[("DEVTAB_TEST_PANIC_MS", "4000")], Some(start));
    let mut port = Port::open(&c.home, ORIGIN);
    assert!(matches!(port.hello(), ServerFrame::Welcome(_)));
    c.set_clock(start + 4000);
    let deadline = Instant::now() + common::PATIENCE;
    let status = loop {
        if let Some(status) = c.daemon.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "devtabd did not end");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(
        status.code(),
        Some(i32::from(devtabd::server::EXIT_SERVER_FAILED))
    );
    let (_, frame) = port.recv().expect("the relay's last frame");
    assert!(
        matches!(&frame, ServerFrame::Error { id: None, error } if error.code == ErrorCode::NotRunning),
        "{frame:?}"
    );
    assert_eq!(port.close(), 1);
    let state = c.home.join(devtab_companion_api::platform::STATE_IN_HOME);
    let log = std::fs::read_to_string(state.join("logs/devtabd.log")).unwrap();
    assert!(
        log.contains(&format!(
            "stopping: the server's thread panicked; {} or the relay starts the companion again",
            devtab_companion_api::platform::SERVICE_MANAGER_NAME
        )),
        "{log}"
    );
    let journal = std::fs::read_to_string(state.join("journal/actions.jsonl")).unwrap();
    assert!(
        journal.contains(r#""channel":"companion","method":"stop""#)
            && journal.contains(r#""outcome":"server-panicked""#),
        "{journal}"
    );
    assert!(!c.run_dir().join("browser.sock").exists());

    // The failure is counted for the next process (`restarts`), at the time of `devtabd`'s clock. As if it had been
    // the fourth in a row, the next devtabd waits 8 s of its clock before it starts its server: its sockets answer,
    // the server is restarting until the test moves the time on.
    let failed_at = start + 4000;
    let failures = state.join("server-failures.json");
    let record = std::fs::read_to_string(&failures).unwrap();
    assert_eq!(
        record,
        format!(r#"{{"failures":1,"lastMs":{failed_at}}}"#),
        "{record}"
    );
    std::fs::write(
        &failures,
        format!(r#"{{"failures":4,"lastMs":{failed_at}}}"#),
    )
    .unwrap();
    c.start_again();
    c.wait_for(|s| s.contains("server     restarting"), common::PATIENCE);
    let log = std::fs::read_to_string(state.join("logs/devtabd.log")).unwrap();
    assert!(
        log.contains("the server failed before (4 in a row): starting it in 8000 ms"),
        "{log}"
    );
    c.set_clock(failed_at + 8000);
    c.wait_for(|s| s.contains("server     running"), common::PATIENCE);
    c.stop();
}

/// D52: `[server] git = "devtab-git"` (the default) without `devtab-git` next to `devtabd`: the server is not started
/// (`refused`, the reason in words), `devtab doctor` fails and names the repair and the switch, `devtab server git
/// --use direct` says that it takes effect after a restart, and after one the server runs git directly; with
/// `devtab-git` back and the setting too, through it again.
#[test]
fn without_devtab_git_the_server_is_refused_and_the_way_out_is_named() {
    if bin("devtab-host").is_none() || bin("devtab").is_none() {
        return;
    }
    let dir = TempDir::new("e2e-server-git");
    let repo = fixture(dir.path());
    let home = dir.path().join("home");
    let state = home.join(devtab_companion_api::platform::STATE_IN_HOME);
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join("config.toml"), "version = 1\n").unwrap();
    // devtabd started by a link in a folder of its own: it looks for devtab-git there, by the path it was started by.
    // On Linux the running program's path is `/proc/self/exe`, which resolves a symlink to the build's folder (where
    // devtab-git is): a hard link keeps the path it was started by.
    let alone = dir.path().join("alone");
    std::fs::create_dir_all(&alone).unwrap();
    let devtabd = alone.join("devtabd");
    #[cfg(target_os = "linux")]
    std::fs::hard_link(env!("CARGO_BIN_EXE_devtabd"), &devtabd)
        .or_else(|_| std::fs::copy(env!("CARGO_BIN_EXE_devtabd"), &devtabd).map(drop))
        .unwrap();
    #[cfg(not(target_os = "linux"))]
    common::symlink(env!("CARGO_BIN_EXE_devtabd"), &devtabd).unwrap();
    let daemon = spawn_devtabd_at(&devtabd, dir.path(), &home, &[]);
    let mut c = Companion {
        dir,
        home,
        repo,
        daemon,
    };
    c.wait_for(|s| s.contains("server     refused"), common::PATIENCE);
    let here = c.home.clone();
    let (_, status) = c.devtab(&["status"], &here);
    assert!(
        status.contains("problem    devtab-git is missing next to devtabd")
            && status.contains("the server is not started")
            && status.contains("devtab server git --use direct"),
        "{status}"
    );
    let (code, doctor) = c.devtab(&["doctor"], &here);
    assert_eq!(code, 1, "{doctor}");
    assert!(
        doctor.contains("fail  server: devtab-git is missing next to devtabd")
            && doctor.contains("fail  server git: devtab-git is missing next to devtabd")
            && doctor.contains("Install the companion again")
            && doctor.contains(
                "`devtab server git --use direct`, then `devtab stop` and `devtab start`"
            ),
        "{doctor}"
    );
    let (code, shown) = c.devtab(&["server", "git"], &here);
    assert_eq!(code, 0, "{shown}");
    assert!(
        shown.contains("runs git through devtab-git")
            && shown.contains("Refused: devtab-git is missing next to devtabd"),
        "{shown}"
    );

    // The switch: written, and said to wait for a restart.
    let (code, switched) = c.devtab(&["server", "git", "--use", "direct"], &here);
    assert_eq!(code, 0, "{switched}");
    assert!(
        switched.contains("From the companion's next start, the server runs git directly")
            && switched.contains("([server] git = \"direct\")")
            && switched.contains(
                "The companion is running and started through devtab-git: restart it with `devtab stop`, then \
                 `devtab start`."
            )
            && switched.contains("To undo: devtab server git --use devtab-git")
            && !switched.contains("Refused"),
        "{switched}"
    );
    let config = std::fs::read_to_string(state.join("config.toml")).unwrap();
    assert!(config.contains("[server]\ngit = \"direct\""), "{config}");
    let (_, doctor) = c.devtab(&["doctor"], &here);
    assert!(
        doctor.contains(
            "warn  server git setting: config.toml says direct, this companion started with devtab-git: it \
             takes effect when the companion starts again (`devtab stop`, then `devtab start`)"
        ),
        "{doctor}"
    );

    // After a restart: the server runs, git directly.
    c.halt();
    c.daemon = spawn_devtabd_at(&devtabd, c.dir.path(), &c.home, &[]);
    c.wait_for(|s| s.contains("server     running"), common::PATIENCE);
    let (_, verbose) = c.devtab(&["status", "--verbose"], &here);
    assert!(verbose.contains("runs git directly"), "{verbose}");
    let (_, doctor) = c.devtab(&["doctor"], &here);
    assert!(
        doctor.contains("warn  server git: direct ([server] git = \"direct\")")
            && doctor.contains("a known limitation"),
        "{doctor}"
    );

    // devtab-git back next to it and the setting too: through it again after a restart.
    common::symlink(bin("devtab").unwrap(), alone.join("devtab-git")).unwrap();
    let (code, back) = c.devtab(&["server", "git", "--use", "devtab-git"], &here);
    assert_eq!(code, 0, "{back}");
    c.halt();
    c.daemon = spawn_devtabd_at(&devtabd, c.dir.path(), &c.home, &[]);
    c.wait_for(|s| s.contains("server     running"), common::PATIENCE);
    let (_, doctor) = c.devtab(&["doctor"], &here);
    assert!(
        doctor.contains("ok    server git: through ")
            && doctor.contains("every descriptor above 2 is closed before git runs"),
        "{doctor}"
    );
    let (_, shown) = c.devtab(&["server", "git"], &here);
    assert!(
        shown.contains(
            "The server inside the companion runs git through devtab-git, which closes every descriptor"
        ) && !shown.contains("not started"),
        "{shown}"
    );
    assert!(
        !std::fs::read_to_string(state.join("config.toml"))
            .unwrap()
            .contains("git ="),
        "the default is not written"
    );
    c.stop();
}

/// D60: `[server] line_separator` reaches the server inside `devtabd` — its settings file names the line ends of new
/// files when it starts — and `devtab server line-separator` changes it from the next start: written to
/// `config.toml`, said to wait for a restart, shown by `devtab doctor` (a warning until the restart); after one the
/// server's settings name the new line ends (`system`: LF on macOS and Linux).
#[test]
fn the_line_ends_of_new_files_reach_the_server_and_change_from_the_next_start() {
    if bin("devtab-host").is_none() || bin("devtab").is_none() {
        return;
    }
    let mut c = Companion::start("e2e-line-separator");
    let here = c.home.clone();
    let state = c.home.join(devtab_companion_api::platform::STATE_IN_HOME);
    let server_settings = devtab_companion_api::layout::Layout::for_home(&c.home)
        .server_home()
        .join("config/settings.toml");
    let settings = || {
        let text = std::fs::read_to_string(&server_settings).unwrap();
        let table: toml::Table = text.parse().unwrap();
        table["editor"]["codeStyle"]["lineSeparator"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(settings(), "lf");
    let (code, shown) = c.devtab(&["server", "line-separator"], &here);
    assert_eq!(code, 0, "{shown}");
    assert!(
        shown.contains("New files get LF line ends ([server] line_separator = \"lf\").")
            && shown.contains("A file that exists keeps its own line ends."),
        "{shown}"
    );
    let (_, doctor) = c.devtab(&["doctor"], &here);
    assert!(
        doctor.contains(
            "ok    line ends of new files: LF ([server] line_separator = \"lf\", the default)"
        ),
        "{doctor}"
    );

    // The change: written, and said to wait for a restart.
    let (code, switched) = c.devtab(&["server", "line-separator", "--use", "crlf"], &here);
    assert_eq!(code, 0, "{switched}");
    assert!(
        switched.contains(
            "From the companion's next start, new files get CRLF line ends ([server] line_separator = \"crlf\")."
        ) && switched.contains(
            "The companion is running and gives new files LF: restart it with `devtab stop`, then `devtab start`."
        ) && switched.contains("To undo: devtab server line-separator --use lf"),
        "{switched}"
    );
    let config = std::fs::read_to_string(state.join("config.toml")).unwrap();
    assert!(
        config.contains("[server]\nline_separator = \"crlf\""),
        "{config}"
    );
    assert_eq!(
        settings(),
        "lf",
        "the running server keeps what it started with"
    );
    let (_, doctor) = c.devtab(&["doctor"], &here);
    assert!(
        doctor.contains(
            "warn  line ends setting: config.toml says crlf, this companion started with lf: it takes effect \
             when the companion starts again (`devtab stop`, then `devtab start`)"
        ),
        "{doctor}"
    );

    // After a restart: the server's settings name CRLF.
    c.halt();
    c.start_again();
    c.wait_for(|s| s.contains("server     running"), common::PATIENCE);
    assert_eq!(settings(), "crlf");
    let (_, doctor) = c.devtab(&["doctor"], &here);
    assert!(
        doctor.contains("ok    line ends of new files: CRLF ([server] line_separator = \"crlf\")")
            && !doctor.contains("line ends setting"),
        "{doctor}"
    );

    // `system`: resolved by the companion, never left to the server.
    let (code, _) = c.devtab(&["server", "line-separator", "--use", "system"], &here);
    assert_eq!(code, 0);
    c.halt();
    c.start_again();
    c.wait_for(|s| s.contains("server     running"), common::PATIENCE);
    assert_eq!(settings(), if cfg!(windows) { "crlf" } else { "lf" });
    let (_, shown) = c.devtab(&["server", "line-separator"], &here);
    let system = if cfg!(windows) { "CRLF" } else { "LF" };
    assert!(
        shown.contains(&format!(
            "New files get {system}, the system's line ends ([server] line_separator = \"system\")."
        )),
        "{shown}"
    );
    let (code, _) = c.devtab(&["server", "line-separator", "--use", "lf"], &here);
    assert_eq!(code, 0);
    assert!(
        !std::fs::read_to_string(state.join("config.toml"))
            .unwrap()
            .contains("line_separator"),
        "the default is not written"
    );
    c.stop();
}

/// On Linux a session has the display `systemd --user` knows when it opens: the companion's unit started before the
/// desktop gave it one. The next session is asked for anew. The cgroup, `busctl` and the shell are stand-ins.
#[cfg(target_os = "linux")]
#[test]
fn a_terminal_session_has_the_display_the_manager_has_now() {
    use std::os::unix::fs::PermissionsExt as _;
    if bin("devtab-host").is_none() || bin("devtab").is_none() {
        return;
    }
    let stand_ins = TempDir::new("e2e-terminal-display-stand-ins");
    let at = |name: &str| stand_ins.path().join(name).display().to_string();
    let exe = |name: &str, text: String| {
        std::fs::write(at(name), text).unwrap();
        std::fs::set_permissions(at(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    std::fs::write(
        at("cgroup"),
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/dev.devtab.companion.service\n",
    )
    .unwrap();
    exe(
        "busctl",
        format!("#!/bin/sh\nexec cat '{}'\n", at("answer")),
    );
    exe(
        "sh",
        format!(
            "#!/bin/sh\n[ \"$1\" = -l ] || exec /bin/sh \"$@\"\necho \"$WAYLAND_DISPLAY\" >> '{}'\nexec cat\n",
            at("displays")
        ),
    );
    let c = Companion::start_with(
        "e2e-terminal-display",
        &[
            ("SHELL", &at("sh")),
            ("DEVTAB_CGROUP", &at("cgroup")),
            ("DEVTAB_BUSCTL", &at("busctl")),
            ("DEVTAB_SYSTEMD_RUN", "/bin/false"),
        ],
    );
    let (code, out) = c.devtab(&["terminal", "allow"], &c.home);
    assert_eq!(code, 0, "{out}");
    let mut port = Port::open(&c.home, ORIGIN);
    assert!(matches!(port.hello(), ServerFrame::Welcome(_)));
    let open = json!({"columns": 80, "rows": 24, "start": {"kind": "home"}});
    let deadline = Instant::now() + common::PATIENCE;
    for (n, display) in ["first", "second"].into_iter().enumerate() {
        std::fs::write(
            at("answer"),
            format!("{{\"type\":\"as\",\"data\":[\"WAYLAND_DISPLAY={display}\"]}}\n"),
        )
        .unwrap();
        result(port.call("terminal.open", open.clone()).0);
        let shown = loop {
            let text = std::fs::read_to_string(at("displays")).unwrap_or_default();
            if text.lines().count() > n {
                break text;
            }
            assert!(Instant::now() < deadline, "the shell did not start");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(shown.lines().nth(n), Some(display));
    }
    assert_eq!(port.close(), 0);
    c.stop();
}

/// The terminal through the real path: the position raised on `admin.sock` of the same home (`devtab terminal
/// allow`), then through the relay a shell opened in the home folder, attached to, typed into, its output read in
/// the stream, ended — the stream ends with `ended`; once the position is `off`, an open is refused. The shell is the
/// one the start environment names (`SHELL=/bin/sh`), in the test's home: no file of the person's is read.
#[test]
fn terminal_through_the_relay() {
    if bin("devtab-host").is_none() || bin("devtab").is_none() {
        return;
    }
    let c = Companion::start_with("e2e-terminal", &[("SHELL", "/bin/sh")]);
    let (code, out) = c.devtab(&["terminal", "allow"], &c.home);
    assert_eq!(code, 0, "{out}");
    let mut port = Port::open(&c.home, ORIGIN);
    assert!(matches!(port.hello(), ServerFrame::Welcome(_)));
    // A guard against a hang only: should no frame come, the relay ends and the read below fails.
    let (done, guard) = std::sync::mpsc::channel::<()>();
    let relay = port.child.id().to_string();
    std::thread::spawn(move || {
        if guard.recv_timeout(common::PATIENCE).is_err() {
            let _ = Command::new("kill").arg(&relay).status();
        }
    });

    let open = json!({"columns": 80, "rows": 24, "start": {"kind": "home"}});
    let opened = result(port.call("terminal.open", open.clone()).0);
    assert_eq!(opened["title"], "sh", "{opened}");
    let session = opened["session"].as_str().unwrap().to_owned();

    // The stream and the calls on its way answer on the same connection, frame by frame.
    let attach = port.send_call("terminal.attach", json!({"session": session}));
    let mut input = None;
    let mut typed = false;
    let mut output = Vec::new();
    // The terminal echoes the line typed (one `ok`), maybe before the shell's first prompt; the shell answers another.
    let said_ok = |output: &[u8]| String::from_utf8_lossy(output).matches("ok").count() >= 2;
    while !(typed && said_ok(&output)) {
        match port.recv().expect("a frame").1 {
            ServerFrame::Stream { id, data, .. } if id == attach => match data["kind"].as_str() {
                Some("start") => {
                    assert_eq!(data["input"], true, "{data}");
                    let attachment = data["attachment"].as_str().unwrap();
                    let bytes = devtab_companion_api::base64::encode(b"echo ok\r");
                    input = Some(port.send_call(
                        "terminal.input",
                        json!({"attachment": attachment, "data": bytes}),
                    ));
                }
                Some("output") => output.extend(
                    devtab_companion_api::base64::decode(data["data"].as_str().unwrap()).unwrap(),
                ),
                _ => {}
            },
            ServerFrame::Result { id, .. } if Some(id) == input => typed = true,
            frame @ (ServerFrame::Result { .. } | ServerFrame::Error { .. }) => {
                panic!(
                    "{frame:?}; the output: {:?}",
                    String::from_utf8_lossy(&output)
                )
            }
            _ => {}
        }
    }

    // The end: its answer, and the stream's result.
    let end = port.send_call("terminal.end", json!({"session": session}));
    let (mut ended, mut reason) = (None, None);
    while ended.is_none() || reason.is_none() {
        match port.recv().expect("a frame").1 {
            ServerFrame::Result { id, result } if id == end => ended = Some(result),
            ServerFrame::Result { id, result } if id == attach => reason = Some(result),
            frame @ (ServerFrame::Result { .. } | ServerFrame::Error { .. }) => panic!("{frame:?}"),
            _ => {}
        }
    }
    assert_eq!(ended.unwrap(), json!({"ended": true}));
    assert_eq!(reason.unwrap()["reason"], "ended");

    // `off`: no shell any more.
    let (code, out) = c.devtab(&["terminal", "off"], &c.home);
    assert_eq!(code, 0, "{out}");
    let (frame, _) = port.call("terminal.open", open);
    assert!(
        matches!(&frame, ServerFrame::Error { error, .. }
            if error.code == ErrorCode::TerminalNotAllowed
                && error.data.as_ref().is_some_and(|d| d["position"] == "off")),
        "{frame:?}"
    );
    let _ = done.send(());
    assert_eq!(port.close(), 0);
    let journal = c.devtab(&["journal", "--lines", "500"], &c.home).1;
    assert!(
        !journal.contains("echo ok"),
        "what was typed is never journaled"
    );
    c.stop();
}
