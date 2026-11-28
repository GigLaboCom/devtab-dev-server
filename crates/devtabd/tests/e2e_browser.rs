//! The real path, end to end: a client speaking Chrome's framing to the relay `devtab-host`, the relay to
//! `devtabd`, `devtabd` to the pinned server on the fixture. Who may connect (S2), the connection limit (S16), a
//! server restart, what the server's process inherits (S19), and the empty trust list. Needs the pinned server
//! (`DEVTAB_TEST_SERVER`); the refused-pin case does not.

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

use common::{TempDir, fixture, real_server};
use devtab_companion_api::envelope::ServerFrame;
use devtab_companion_api::errors::ErrorCode;
use devtab_companion_api::frames::{read_frame, write_frame};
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
    _dir: TempDir,
    home: PathBuf,
    repo: PathBuf,
    daemon: Child,
}

impl Companion {
    fn start(label: &str, server: &Path) -> Self {
        let dir = TempDir::new(label);
        let repo = fixture(dir.path());
        let home = dir.path().join("home");
        let state = home.join("Library/Application Support/DevTab.Dev");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(
            state.join("config.toml"),
            format!(
                "version = 1\n\n[server]\nbinary = \"{}\"\n",
                server.display()
            ),
        )
        .unwrap();
        std::fs::write(
            state.join("host.toml"),
            format!("allowed_origins = [\"{ORIGIN}\"]\nmanifests = []\n"),
        )
        .unwrap();
        let daemon = Command::new(env!("CARGO_BIN_EXE_devtabd"))
            .env("HOME", &home)
            // Never the machine's browsers: an applications folder of the test's own (none in it).
            .env("DEVTAB_APPLICATIONS", dir.path().join("Applications"))
            // A stand-in login shell: the real one never runs in a test.
            .env(
                "SHELL",
                common::fake_shell(&dir.path().join("shell"), "export LANG=en_US.UTF-8"),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let c = Self {
            _dir: dir,
            home,
            repo,
            daemon,
        };
        c.wait_for(
            |s| s.contains("server     running"),
            Duration::from_secs(60),
        );
        c
    }

    fn devtab(&self, args: &[&str], cwd: &Path) -> (i32, String) {
        // A stand-in launchctl first on PATH: the tests never ask the real launchd anything.
        let stand_in = self.home.join("bin");
        if !stand_in.join("launchctl").exists() {
            std::fs::create_dir_all(&stand_in).unwrap();
            std::fs::write(stand_in.join("launchctl"), "#!/bin/sh\nexit 1\n").unwrap();
            std::fs::set_permissions(
                stand_in.join("launchctl"),
                std::os::unix::fs::PermissionsExt::from_mode(0o755),
            )
            .unwrap();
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

    fn run_dir(&self) -> PathBuf {
        self.home.join("Library/Application Support/DevTab.Dev/run")
    }

    fn server_pid(&self) -> Option<u32> {
        let out = Command::new("pgrep")
            .args(["-P", &self.daemon.id().to_string()])
            .output()
            .ok()?;
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()?
            .trim()
            .parse()
            .ok()
    }

    fn stop(mut self) {
        let (code, out) = self.devtab(&["stop"], &self.home.clone());
        assert_eq!(code, 0, "{out}");
        let deadline = Instant::now() + Duration::from_secs(15);
        while self.daemon.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "devtabd did not stop");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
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

    /// A call's final frame, the size of the largest frame on the way, and the events seen.
    fn call(&mut self, method: &str, params: Value) -> (ServerFrame, usize) {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"type": "call", "id": id, "method": method, "params": params}));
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
    let Some(server) = real_server("browser_to_server_end_to_end") else {
        return;
    };
    if bin("devtab-host").is_none() || bin("devtab").is_none() {
        return;
    }
    let c = Companion::start("e2e", &server);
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

    // The server's process holds none of the supervisor's sockets, lock or logs (S19).
    let server_pid = c.server_pid().expect("the server runs as devtabd's child");
    let lsof = Command::new("/usr/sbin/lsof")
        .args(["-n", "-P", "-p", &server_pid.to_string()])
        .output()
        .unwrap();
    let fds = String::from_utf8_lossy(&lsof.stdout);
    for leak in [
        "browser.sock",
        "admin.sock",
        "devtabd.lock",
        "actions.jsonl",
        "devtabd.log",
    ] {
        assert!(!fds.contains(leak), "the server inherited {leak}:\n{fds}");
    }

    // The server dies: devtabd starts a new one and tells every connection.
    let (frame, _) = port.call("events.subscribe", json!({"project": pid}));
    result(frame);
    Command::new("kill")
        .arg("-9")
        .arg(server_pid.to_string())
        .status()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let (_, frame) = port.recv().expect("the connection stays open");
        if matches!(&frame, ServerFrame::Event { name, .. } if name == "server.restarted") {
            break;
        }
        assert!(Instant::now() < deadline, "no server.restarted");
    }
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
    let Some(server) = real_server("classes_and_trusted_folders_end_to_end") else {
        return;
    };
    if bin("devtab-host").is_none() || bin("devtab").is_none() {
        return;
    }
    let c = Companion::start("e2e-classes", &server);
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
        dir.canonicalize().unwrap()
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
    let Some(server) = real_server("open_files_end_to_end") else {
        return;
    };
    if bin("devtab-host").is_none() || bin("devtab").is_none() {
        return;
    }
    let c = Companion::start("e2e-open", &server);
    std::fs::write(
        c.home
            .join("Library/Application Support/DevTab.Dev/host.toml"),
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

#[test]
fn a_server_binary_that_breaks_the_pin_is_refused() {
    if bin("devtab").is_none() {
        return;
    }
    let dir = TempDir::new("pin");
    let fake = dir.path().join("openidea-server");
    std::fs::write(&fake, "#!/bin/sh\necho not the server\n").unwrap();
    let c = Companion::start_refused("pin-refused", &fake);
    let (code, out) = c.devtab(&["doctor"], &c.home);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("does not match its pin"), "{out}");
    c.stop();
}

impl Companion {
    fn start_refused(label: &str, server: &Path) -> Self {
        let dir = TempDir::new(label);
        let home = dir.path().join("home");
        let state = home.join("Library/Application Support/DevTab.Dev");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(
            state.join("config.toml"),
            format!(
                "version = 1\n\n[server]\nbinary = \"{}\"\n",
                server.display()
            ),
        )
        .unwrap();
        let daemon = Command::new(env!("CARGO_BIN_EXE_devtabd"))
            .env("HOME", &home)
            .env("DEVTAB_APPLICATIONS", dir.path().join("Applications"))
            .env(
                "SHELL",
                common::fake_shell(&dir.path().join("shell"), "export LANG=C"),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let repo = dir.path().to_path_buf();
        let c = Self {
            _dir: dir,
            home,
            repo,
            daemon,
        };
        c.wait_for(
            |s| s.contains("server     refused"),
            Duration::from_secs(60),
        );
        c
    }
}
