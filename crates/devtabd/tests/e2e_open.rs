//! "Open With" end to end with the built programs in a temporary HOME: `devtab-open --file -- <path>` (its
//! command-line mode; the Apple-event mode is never started in a test) → `open.sock` of a running `devtabd` → the
//! opening → a page connected through the relay `devtab-host` is told, claims and saves; with no page, the scripted
//! fake browser in a temporary applications folder is started and the page it "opens" claims. Refusals: a type not
//! accepted, a sandboxed helper, a process that is not the helper. A supervisor that is not running is started
//! through a stand-in `launchctl`, as the relay does it. Links: `devtab-open --url -- <link>` to a project's file
//! (opened as that project's file), outside the projects and to a secret (refused), and a hostile link (refused by the
//! helper). No server is needed: the supervisor runs without one.

// Unix only for now: its stand-in browser and login shell are shell scripts, which Windows does not start.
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

use common::TempDir;
use devtab_companion_api::envelope::ServerFrame;
use devtab_companion_api::frames::{read_frame, write_frame};
use devtab_companion_api::test_clock;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

const ID: &str = "abcdefghijklmnopabcdefghijklmnop";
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

fn write_exe(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    common::set_mode(path, 0o755);
}

struct Companion {
    dir: TempDir,
    home: PathBuf,
    daemon: Option<Child>,
}

impl Companion {
    /// A temporary HOME with the development extension allowed, a stand-in login shell, an applications folder of
    /// its own; the supervisor started unless `started` is false.
    fn new(label: &str, started: bool) -> Self {
        let dir = TempDir::new(label);
        let home = dir.path().join("home");
        let state = home.join(devtab_companion_api::platform::STATE_IN_HOME);
        std::fs::create_dir_all(&state).unwrap();
        // No server: the supervisor runs without one, and opening a file needs none.
        std::fs::write(
            state.join("config.toml"),
            format!(
                "version = 1\n\n[server]\nbinary = \"{}\"\n",
                dir.path().join("no-server").display()
            ),
        )
        .unwrap();
        std::fs::write(
            state.join("host.toml"),
            format!("allowed_origins = [\"{ORIGIN}\"]\nmanifests = []\n"),
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("Applications")).unwrap();
        common::fake_shell(&dir.path().join("shell"), "export LANG=C");
        let mut c = Self {
            dir,
            home,
            daemon: None,
        };
        if started {
            c.daemon = Some(c.devtabd().spawn().unwrap());
            c.wait_for_socket();
        }
        c
    }

    fn devtabd(&self) -> Command {
        // Its server runs git through `devtab-git` next to it (`[server] git`'s default).
        common::devtab_git();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_devtabd"));
        cmd.env("HOME", &self.home)
            .env("DEVTAB_APPLICATIONS", self.dir.path().join("Applications"))
            // The test's clock: the system's unless the test stops it (`Companion::stop_clock`).
            .env(test_clock::VAR, self.clock())
            .env("SHELL", self.dir.path().join("shell/fake-shell"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd
    }

    fn clock(&self) -> PathBuf {
        self.dir.path().join("clock")
    }

    /// Stops `devtabd`'s time where it is; the time it stands at.
    fn stop_clock(&self) -> u64 {
        let at = test_clock::system_ms();
        test_clock::write(&self.clock(), &at.to_string()).unwrap();
        at
    }

    fn run_dir(&self) -> PathBuf {
        self.home
            .join(devtab_companion_api::platform::STATE_IN_HOME)
            .join("run")
    }

    fn wait_for_socket(&self) {
        let deadline = Instant::now() + common::PATIENCE;
        while !self.run_dir().join("open.sock").exists() {
            assert!(Instant::now() < deadline, "devtabd did not bind open.sock");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn note(&self, rel: &str, text: &str) -> PathBuf {
        let p = self.home.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        p
    }

    /// The helper's command line, with a stand-in `launchctl` (never the real one).
    fn helper(&self, args: &[&str]) -> Command {
        let launchctl = self.dir.path().join("launchctl");
        if !launchctl.exists() {
            write_exe(&launchctl, "#!/bin/sh\nexit 1\n");
        }
        let mut cmd = Command::new(bin("devtab-open").unwrap());
        cmd.args(args)
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", "/usr/bin:/bin")
            .env("DEVTAB_LAUNCHCTL", &launchctl)
            .stdin(Stdio::null());
        cmd
    }

    fn open(&self, path: &Path) -> (i32, String) {
        let out = self
            .helper(&["--file", "--", path.to_str().unwrap()])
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

    fn journal(&self) -> String {
        std::fs::read_to_string(
            self.home
                .join(devtab_companion_api::platform::STATE_IN_HOME)
                .join("journal/actions.jsonl"),
        )
        .unwrap_or_default()
    }
}

impl Drop for Companion {
    fn drop(&mut self) {
        if let Some(mut d) = self.daemon.take() {
            let _ = d.kill();
            let _ = d.wait();
        }
    }
}

/// A page connected the way Chrome connects one: the relay started with the origin, frames on its stdio.
struct Page {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: ChildStdout,
    next: u64,
}

impl Page {
    fn open(home: &Path) -> Self {
        let mut child = Command::new(bin("devtab-host").unwrap())
            .arg(ORIGIN)
            .env("HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        let mut page = Self {
            child,
            stdin,
            stdout,
            next: 1,
        };
        page.send(&json!({"type": "hello", "extension": "e2e", "api": [1]}));
        assert!(matches!(page.recv(), ServerFrame::Welcome(_)));
        page
    }

    fn send(&mut self, v: &Value) {
        write_frame(
            self.stdin.as_mut().unwrap(),
            v.to_string().as_bytes(),
            1 << 20,
        )
        .unwrap();
    }

    fn recv(&mut self) -> ServerFrame {
        let bytes = read_frame(&mut self.stdout, 1 << 20).unwrap().unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"type": "call", "id": id, "method": method, "params": params}));
        loop {
            match self.recv() {
                ServerFrame::Result { id: i, result } if i == id => return result,
                ServerFrame::Error { id: Some(i), error } if i == id => {
                    panic!("{method}: {error:?}")
                }
                _ => {}
            }
        }
    }

    /// The next event about this page's work. `server.restarted` is skipped: the supervisor sends it to every
    /// connected page once its in-process server is ready, which may come after the page connected.
    fn next_event(&mut self) -> (String, Value) {
        loop {
            if let ServerFrame::Event { name, data, .. } = self.recv()
                && name != "server.restarted"
            {
                return (name, data);
            }
        }
    }

    fn close(mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

#[test]
fn the_helper_opens_a_file_on_the_connected_page_which_claims_and_saves() {
    if bin("devtab-open").is_none() || bin("devtab-host").is_none() {
        return;
    }
    let c = Companion::new("e2e-open-page", true);
    let mut page = Page::open(&c.home);
    page.call("page.activity", json!({"visible": true, "focusedAt": 1}));
    let file = c.note("notes/todo.md", "- one\n");
    let (code, out) = c.open(&file);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        out.trim_end(),
        "Opened ~/notes/todo.md on the DevTab.Dev page: editable."
    );
    let (name, data) = page.next_event();
    assert_eq!(name, "open.requested");
    let claimed = page.call("openFile.claim", json!({"token": data["token"]}));
    assert_eq!(claimed["kind"], json!("file"));
    assert_eq!(claimed["mode"], json!("edit"));
    let id = claimed["file"].clone();
    let read = page.call("openFile.read", json!({ "file": id }));
    assert_eq!(read["text"], json!("- one\n"));
    page.call(
        "openFile.save",
        json!({"file": id, "baseHash": read["hash"], "text": "- one\n- two\n"}),
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "- one\n- two\n");
    let list = page.call("openFile.list", json!({}));
    assert_eq!(list[0]["via"], json!("open-with"));
    // A file:// address is a path too.
    let other = c.note("notes/My Notes.txt", "x\n");
    let url = format!("file://{}", other.to_str().unwrap().replace(' ', "%20"));
    let out = c.helper(&["--file", "--", &url]).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("~/notes/My Notes.txt"));
    page.close();
    let journal = c.journal();
    assert!(
        journal.contains("\"channel\":\"open-with\"")
            && journal.contains("\"entry\":\"open-with\""),
        "{journal}"
    );
    assert!(!journal.contains("todo.md"), "{journal}");
}

#[test]
fn with_no_page_the_scripted_browser_is_started_and_its_page_claims() {
    scripted_browser_is_started_and_its_page_claims("e2e-open-browser", false, &[]);
}

/// The same through a stand-in for Launch Services' `open` (macOS, D68): a browser that is not running is started
/// with `open -a <its application bundle> --args <its arguments>`; the stand-in records what it was given and starts
/// the bundle's executable with the arguments after `--args`, as Launch Services would.
#[cfg(target_os = "macos")]
#[test]
fn with_no_page_a_browser_not_running_is_started_through_launch_services() {
    scripted_browser_is_started_and_its_page_claims("e2e-open-services", true, &[]);
}

/// The companion of the service manager (Linux) starts the browser in a scope of its own, so that it does not end with
/// the companion's unit, and on the display `systemd --user` has now, which the companion was started without; one
/// started from a terminal starts it directly and asks no manager, and so does one that can make no scope. The browser
/// is started once each time. The cgroup, `systemd-run` and `busctl` are stand-ins.
#[cfg(target_os = "linux")]
#[test]
fn only_the_companion_of_the_service_manager_starts_the_browser_in_a_scope() {
    const RUNS: &str = "while [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"";
    if bin("devtab-open").is_none() || bin("devtab-host").is_none() {
        return;
    }
    let tried = "--user --scope --collect --quiet --expand-environment=no -- true";
    let shows = r#"echo '{"type":"as","data":["WAYLAND_DISPLAY=of-the-manager"]}'"#;
    let unit = "dev.devtab.companion.service";
    for (name, unit, runner, calls, manager, display) in [
        ("unit", unit, RUNS, 2, shows, "of-the-manager"),
        ("terminal", "vte-spawn-1.scope", RUNS, 0, shows, "kept"),
        ("no-scope", unit, "exit 1", 2, shows, "of-the-manager"),
        ("no-answer", unit, RUNS, 2, "exit 1", "kept"),
    ] {
        let stand_ins = TempDir::new(&format!("e2e-scope-{name}"));
        let [cgroup, run, log, busctl, asked] =
            ["cgroup", "systemd-run", "calls", "busctl", "asked"].map(|n| stand_ins.path().join(n));
        std::fs::write(
            &cgroup,
            format!("0::/user.slice/user-1000.slice/user@1000.service/app.slice/{unit}\n"),
        )
        .unwrap();
        write_exe(
            &run,
            &format!("#!/bin/sh\necho \"$*\" >> '{}'\n{runner}\n", log.display()),
        );
        write_exe(
            &busctl,
            &format!(
                "#!/bin/sh\necho asked >> '{}'\n{manager}\n",
                asked.display()
            ),
        );
        let shown_on = scripted_browser_is_started_and_its_page_claims(
            &format!("e2e-open-{name}"),
            false,
            &[
                ("DEVTAB_CGROUP", &cgroup),
                ("DEVTAB_SYSTEMD_RUN", &run),
                ("DEVTAB_BUSCTL", &busctl),
                ("WAYLAND_DISPLAY", Path::new("kept")),
            ],
        );
        assert_eq!(shown_on.trim_end(), display, "{name}");
        assert_eq!(asked.exists(), name != "terminal", "{name}");
        let given = std::fs::read_to_string(&log).unwrap_or_default();
        let given: Vec<&str> = given.lines().collect();
        assert_eq!(given.len(), calls, "{name}: {given:?}");
        assert!(calls == 0 || given[0] == tried, "{name}: {given:?}");
        assert_eq!(
            given
                .iter()
                .any(|call| call.contains("chrome-extension://")),
            name == "unit" || name == "no-answer",
            "{name}: {given:?}"
        );
    }
}

/// The `WAYLAND_DISPLAY` the browser was started with, one line for each start.
fn scripted_browser_is_started_and_its_page_claims(
    label: &str,
    through_opener: bool,
    vars: &[(&str, &Path)],
) -> String {
    if bin("devtab-open").is_none() || bin("devtab-host").is_none() {
        return String::new();
    }
    let mut c = Companion::new(label, false);
    let opener_calls = c.dir.path().join("opener-calls.txt");
    let mut devtabd = c.devtabd();
    devtabd.envs(vars.iter().copied());
    if through_opener {
        let opener = c.dir.path().join("open");
        write_exe(
            &opener,
            &format!(
                "#!/bin/sh\nfor a in \"$@\"; do echo \"$a\"; done >> '{}'\n[ \"$1\" = -a ] || exit 64\nbundle=\"$2\"\n\
                 shift 2\n[ \"$1\" = --args ] || exit 64\nshift\nexec \"$bundle/Contents/MacOS/$(basename \"$bundle\" .app)\" \"$@\"\n",
                opener_calls.display()
            ),
        );
        devtabd.env("DEVTAB_OPENER", &opener);
    }
    c.daemon = Some(devtabd.spawn().unwrap());
    c.wait_for_socket();
    let calls = c.dir.path().join("browser-calls.txt");
    let displays = c.dir.path().join("browser-displays.txt");
    // The fake browser only records its display and its arguments, one per line, and exits.
    write_exe(
        &c.dir
            .path()
            .join("Applications")
            .join(devtabd::sys::browsers::executable_in_apps(
                devtab_companion_api::admin::BrowserKind::Chrome,
            )),
        &format!(
            "#!/bin/sh\necho \"$WAYLAND_DISPLAY\" >> '{}'\nfor a in \"$@\"; do echo \"$a\"; done >> '{}'\n",
            displays.display(),
            calls.display()
        ),
    );
    let profile = c
        .home
        .join(devtabd::sys::browsers::data_in_home(
            devtab_companion_api::admin::BrowserKind::Chrome,
        ))
        .join("Default");
    std::fs::create_dir_all(profile.join("Extensions").join(ID).join("1.0.0_0")).unwrap();
    std::fs::write(profile.join("Preferences"), "{}").unwrap();
    let file = c.note("notes/todo.md", "- one\n");
    // `devtabd` waits five seconds of its clock for the page to claim before it starts the browser again: its time
    // stands still until the page claimed, however long the machine takes to get there.
    let at = c.stop_clock();
    let helper = c
        .helper(&["--file", "--", file.to_str().unwrap()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + common::PATIENCE;
    let args = loop {
        let text = std::fs::read_to_string(&calls).unwrap_or_default();
        if text.lines().count() >= 2 {
            break text.lines().map(str::to_owned).collect::<Vec<_>>();
        }
        assert!(
            Instant::now() < deadline,
            "the fake browser was not started"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(args[0], "--profile-directory=Default");
    let token = args[1].rsplit('/').next().unwrap().to_owned();
    assert_eq!(
        args[1],
        format!("chrome-extension://{ID}/src/app/index.html#/projects/open/{token}")
    );
    if through_opener {
        let given = std::fs::read_to_string(&opener_calls).unwrap();
        let given: Vec<&str> = given.lines().collect();
        assert_eq!(given.len(), 5, "{given:?}");
        assert_eq!(given[0], "-a");
        assert!(
            given[1].ends_with("/Applications/Google Chrome.app"),
            "{given:?}"
        );
        assert_eq!(given[2], "--args");
        assert_eq!(given[3..], args[..]);
    } else {
        assert!(!opener_calls.exists());
    }
    let mut page = Page::open(&c.home);
    let claimed = page.call("openFile.claim", json!({ "token": token }));
    assert_eq!(claimed["displayPath"], json!("~/notes/todo.md"));
    // Its wait looks again a moment of its clock later, and finds the opening claimed.
    test_clock::write(&c.clock(), &(at + 1000).to_string()).unwrap();
    let out = helper.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim_end(),
        "Started Google Chrome; the DevTab.Dev page opened ~/notes/todo.md: editable."
    );
    page.close();
    let calls = std::fs::read_to_string(&calls).unwrap();
    assert_eq!(calls.lines().count(), 2, "started once: {calls}");
    std::fs::read_to_string(&displays).unwrap()
}

#[test]
fn refusals_a_type_not_accepted_a_sandboxed_helper_and_a_process_that_is_not_the_helper() {
    if bin("devtab-open").is_none() {
        return;
    }
    let c = Companion::new("e2e-open-refuse", true);
    let png = c.note("notes/photo.png", "text\n");
    let (code, out) = c.open(&png);
    assert_eq!(code, 3, "{out}");
    assert!(
        out.contains("~/notes/photo.png is not a type of file Open With opens here"),
        "{out}"
    );
    // A secret opens read-only (no page: it waits).
    let key = c.note(".ssh/notes.txt", "secret\n");
    let (code, out) = c.open(&key);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("~/.ssh/notes.txt waits two minutes") && out.contains("read-only (a secret)"),
        "{out}"
    );
    // The same helper inside a sandbox.
    let note = c.note("notes/a.md", "a\n");
    #[cfg(target_os = "macos")]
    let out = Command::new("/usr/bin/sandbox-exec")
        .args(["-p", "(version 1)(allow default)"])
        .arg(bin("devtab-open").unwrap())
        .args(["--file", "--", note.to_str().unwrap()])
        .env_clear()
        .env("HOME", &c.home)
        .env("DEVTAB_LAUNCHCTL", "/usr/bin/false")
        .output()
        .unwrap();
    #[cfg(target_os = "linux")]
    let out = {
        let mut helper = Command::new(bin("devtab-open").unwrap());
        helper
            .args(["--file", "--", note.to_str().unwrap()])
            .env_clear()
            .env("HOME", &c.home)
            .env("DEVTAB_LAUNCHCTL", "/usr/bin/false");
        under_a_seccomp_filter(&mut helper);
        helper.output().unwrap()
    };
    let err = String::from_utf8_lossy(&out.stderr);
    if err.contains("sandbox_apply") {
        eprintln!("SKIPPED the sandboxed helper: sandbox-exec cannot apply a profile here ({err})");
    } else {
        assert_eq!(out.status.code(), Some(3), "{err}");
        assert!(
            err.contains("may not use the companion's socket of Open With"),
            "{err}"
        );
    }
    // Another program on the socket: nc speaks the frame, and is refused.
    let mut request = Vec::new();
    write_frame(
        &mut request,
        json!({"entry": "file", "raw": note.to_str().unwrap()})
            .to_string()
            .as_bytes(),
        1 << 20,
    )
    .unwrap();
    #[cfg(target_os = "macos")]
    let answer = {
        let mut nc = Command::new("/usr/bin/nc")
            .args(["-U", "open.sock"])
            .current_dir(c.run_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(nc.stdin.as_mut().unwrap(), &request).unwrap();
        let mut stdout = nc.stdout.take().unwrap();
        let answer = read_frame(&mut stdout, 1 << 20).unwrap().unwrap();
        let _ = nc.kill();
        let _ = nc.wait();
        answer
    };
    // On Linux the refusal comes at once and the connection closes; nc may end at the closed socket before it reads
    // the answer. This test process is another program too: it speaks the frame itself.
    #[cfg(target_os = "linux")]
    let answer = {
        // sun_path holds 108 bytes and the test's state folder is deeper: a short link in /tmp names the socket.
        let short = PathBuf::from(format!("/tmp/devtab-e2e-open-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&short);
        std::os::unix::fs::symlink(c.run_dir().join("open.sock"), &short).unwrap();
        let connected = std::os::unix::net::UnixStream::connect(&short);
        let _ = std::fs::remove_file(&short);
        let mut other = connected.unwrap();
        let _ = std::io::Write::write_all(&mut other, &request);
        read_frame(&mut other, 1 << 20).unwrap().unwrap()
    };
    let answer: Value = serde_json::from_slice(&answer).unwrap();
    assert_eq!(answer["type"], json!("refused"));
    assert_eq!(answer["code"], json!("peer-not-allowed"));
    // Only the secret was opened.
    let journal = c.journal();
    assert_eq!(
        journal
            .matches("\"channel\":\"open-with\",\"method\":\"open\",\"project\":null,\"file\"")
            .count(),
        1,
        "{journal}"
    );
}

#[test]
fn a_companion_that_is_not_running_is_started_through_launchd_as_the_relay_does() {
    if bin("devtab-open").is_none() {
        return;
    }
    let mut c = Companion::new("e2e-open-start", false);
    // The stand-in launchctl: `kickstart` starts devtabd the way the registered agent would.
    let devtabd = c.devtabd();
    let env: Vec<String> = devtabd
        .get_envs()
        .filter_map(|(k, v)| Some(format!("{}='{}'", k.to_str()?, v?.to_str()?)))
        .collect();
    let pid_file = c.dir.path().join("devtabd.pid");
    // It returns once the supervisor listens (at most the tests' patience): the helper's own short wait for the
    // socket then never races the start of a debug build on a busy machine.
    let socket = c.run_dir().join("open.sock");
    write_exe(
        &c.dir.path().join("launchctl"),
        &format!(
            "#!/bin/sh\n{}\n{} nohup '{}' >/dev/null 2>&1 &\necho $! > '{}'\n\
             i=0\nwhile [ ! -S '{}' ] && [ $i -lt {} ]; do sleep 0.1; i=$((i+1)); done\n",
            START_GUARD,
            env.join(" "),
            env!("CARGO_BIN_EXE_devtabd"),
            pid_file.display(),
            socket.display(),
            common::PATIENCE.as_secs() * 10
        ),
    );
    let file = c.note("notes/todo.md", "- one\n");
    let (code, out) = c.open(&file);
    let pid = std::fs::read_to_string(&pid_file).unwrap_or_default();
    // The started supervisor is stopped by this test whatever happened.
    if let Ok(pid) = pid.trim().parse::<i32>() {
        c.daemon = None;
        let deadline = Instant::now() + Duration::from_secs(5);
        let _ = Command::new("/bin/kill").arg(pid.to_string()).status();
        while Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .status()
            .is_ok_and(|s| s.success())
        {
            if Instant::now() > deadline {
                let _ = Command::new("/bin/kill")
                    .args(["-9", &pid.to_string()])
                    .status();
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("~/notes/todo.md waits two minutes"), "{out}");
}

#[test]
fn a_link_handed_over_by_the_helper_opens_a_project_s_file_and_the_rest_is_refused() {
    if bin("devtab-open").is_none() || bin("devtab-host").is_none() {
        return;
    }
    let mut c = Companion::new("e2e-link", false);
    let project = c.dir.path().join("shop");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("main.rs"), "fn main() {}\n").unwrap();
    let project = project.canonical().unwrap();
    let config = c
        .home
        .join(devtab_companion_api::platform::STATE_IN_HOME)
        .join("config.toml");
    let text = format!(
        "{}\n[[projects]]\nid = \"p_abcdefgh23\"\nroot = \"{}\"\nclass = \"view\"\nvia = \"terminal\"\nadded_ms = 0\n\n\
         [integration.url]\non = true\n",
        std::fs::read_to_string(&config).unwrap(),
        project.display()
    );
    std::fs::write(&config, text).unwrap();
    c.daemon = Some(c.devtabd().spawn().unwrap());
    c.wait_for_socket();
    let mut page = Page::open(&c.home);
    page.call("page.activity", json!({"visible": true, "focusedAt": 1}));
    let url = |path: &Path, line: Option<u32>| {
        devtab_companion_api::open::link_of(path.to_str().unwrap(), line, None)
    };
    let run = |args: &[&str]| {
        let out = c.helper(args).output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    let (code, out) = run(&["--url", "--", &url(&project.join("main.rs"), Some(2))]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("on the DevTab.Dev page: in the project p_abcdefgh23 (read-only)."),
        "{out}"
    );
    let (name, data) = page.next_event();
    assert_eq!(name, "open.requested");
    let claimed = page.call("openFile.claim", json!({"token": data["token"]}));
    assert_eq!(
        (&claimed["kind"], &claimed["path"], &claimed["line"]),
        (&json!("project"), &json!("main.rs"), &json!(1))
    );
    // Outside the projects: refused (no window in this version); a secret: no such file.
    let outside = c.note("notes/todo.md", "- one\n").canonical().unwrap();
    let (code, out) = run(&["--url", "--", &url(&outside, None)]);
    assert_eq!(code, 3, "{out}");
    assert!(
        out.contains("links open only files of the added projects"),
        "{out}"
    );
    let key = c.note(".ssh/id_rsa", "KEY\n").canonical().unwrap();
    let (code, out) = run(&["--url", "--", &url(&key, None)]);
    assert_eq!((code, out.trim_end()), (3, "devtab-open: no such file"));
    // A link that asks for anything else is refused by the helper before anything is sent.
    let (code, out) = run(&["--url", "--", "devtab://file/x.md?command=rm"]);
    assert_eq!(code, 2, "{out}");
    page.close();
    let journal = c.journal();
    assert_eq!(
        journal
            .lines()
            .filter(|l| l.contains("\"channel\":\"link\""))
            .count(),
        3,
        "{journal}"
    );
    assert!(
        !journal.contains("main.rs") && !journal.contains("todo.md") && !journal.contains(".ssh"),
        "{journal}"
    );
}

/// The first line of a stand-in service manager that starts devtabd only when asked to start the agent:
/// `launchctl kickstart …` on macOS, `systemctl --user start …` on Linux.
#[cfg(target_os = "macos")]
const START_GUARD: &str = "[ \"$1\" = kickstart ] || exit 1";
#[cfg(target_os = "linux")]
const START_GUARD: &str = "[ \"$1\" = --user ] && [ \"$2\" = start ] || exit 1";

/// Linux: starts the child of `command` under a seccomp filter that allows every system call — the mark a sandbox
/// leaves in `/proc/<pid>/status` (`Seccomp: 2`) — which needs no privilege once `no_new_privs` is set. This machine's
/// kernel may refuse the user namespaces bubblewrap needs (Ubuntu 24.04 restricts them), a filter it never refuses.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn under_a_seccomp_filter(command: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    // SAFETY: the closure runs in the child between fork and exec and makes only `prctl` calls, which are
    // async-signal-safe; the one-instruction program (BPF_RET | BPF_K, SECCOMP_RET_ALLOW) lives on the child's stack
    // for the duration of the call, and the kernel copies it.
    unsafe {
        command.pre_exec(|| {
            let allow = [libc::sock_filter {
                code: 0x06,
                jt: 0,
                jf: 0,
                k: 0x7fff_0000,
            }];
            let program = libc::sock_fprog {
                len: 1,
                filter: allow.as_ptr().cast_mut(),
            };
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::prctl(
                    libc::PR_SET_SECCOMP,
                    libc::SECCOMP_MODE_FILTER,
                    &raw const program,
                ) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}
