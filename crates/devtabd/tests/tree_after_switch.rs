//! What the page reads right after a switch, with the pinned server: `tree.list` gives the new branch's tree at
//! once — the server lists the disk itself, there is nothing of its own to bring up to date — without the files the
//! branch does not have; and a folder that git leaves behind holding only ignored files (a package's
//! `node_modules`) is marked ignored, not shown as part of the branch. The server runs in a process of its own
//! (`common::test_server`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // test code

mod common;

use common::{TempDir, git_ok};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::methods::{ProjectClass, ProjectRunState, ServerRunState, Via};
use devtab_server_client::setup::ServerEnv;
use devtabd::api::conn::Conn;
use devtabd::api::handle_frame;
use devtabd::clock::{Clock, SystemClock};
use devtabd::config::{Config, ProjectEntry};
use devtabd::server::{ServerApi, ServerManager};
use devtabd::state::Supervisor;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

const PROJECT: &str = "p_abcdefgh23";

struct Live {
    _dir: TempDir,
    root: PathBuf,
    sup: Arc<Supervisor>,
    conn: Arc<Conn>,
    out: Receiver<Vec<u8>>,
    next: u64,
}

impl Live {
    /// A supervisor with the real server and the fixture as a writable project; the companion's git reads no
    /// configuration of the machine.
    fn start(test: &str) -> Self {
        let binary = common::test_server();
        let dir = TempDir::new(test);
        let root = common::fixture(&dir.path().join("fx"));
        let layout = Layout::for_home(dir.path());
        devtabd::dirs::prepare(&layout).unwrap();
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let server_log = layout.logs().join("server.log");
        let env = ServerEnv {
            home: dir.path().to_path_buf(),
            tmpdir: std::env::temp_dir(),
            server_home: layout.server_home(),
            git: None,
        };
        let manager = ServerManager::new(
            common::stdio_server(&binary, env, server_log),
            Arc::new(|_, _| {}),
        );
        let mut config = Config::default();
        config.limits.writes_per_second = 1000;
        config.limits.reads_per_second = 1000;
        config.limits.disk_floor_bytes = 0;
        config.projects.push(ProjectEntry {
            id: PROJECT.into(),
            root: root.clone(),
            class: ProjectClass::Mine,
            via: Via::Terminal,
            added_ms: 0,
            env: devtabd::config::ProjectEnv::default(),
        });
        let server: Arc<dyn ServerApi> = manager.clone();
        let sup = Supervisor::new(layout, config, server, clock, None);
        let weak = Arc::downgrade(&sup);
        manager.set_on_ready(Box::new(move || {
            if let Some(s) = weak.upgrade() {
                s.open_all();
            }
        }));
        manager.start();
        let deadline = Instant::now() + common::PATIENCE;
        while sup.server.status().state != ServerRunState::Running
            || sup.project_state(PROJECT) != ProjectRunState::Open
        {
            assert!(Instant::now() < deadline, "the server did not start");
            std::thread::sleep(Duration::from_millis(100));
        }
        let home = dir.path().join("git-home");
        std::fs::create_dir_all(&home).unwrap();
        let gitconfig = home.join(".gitconfig");
        std::fs::write(&gitconfig, "[commit]\n\tgpgsign = false\n").unwrap();
        sup.set_git_base(devtabd::env::compose::Base {
            home,
            from_process: vec![("USER".into(), "tester".into())],
            test_only: vec![
                ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
                (
                    "GIT_CONFIG_GLOBAL".into(),
                    gitconfig.to_string_lossy().into_owned(),
                ),
            ],
        });
        let (tx, out) = mpsc::sync_channel(4096);
        let conn = Arc::new(Conn::new(1, tx, 900 * 1024, Some(false)));
        let live = Self {
            _dir: dir,
            root,
            sup,
            conn,
            out,
            next: 1,
        };
        handle_frame(
            &live.sup,
            &live.conn,
            json!({"type": "hello", "extension": "test", "api": [1]})
                .to_string()
                .as_bytes(),
        );
        live.out.recv_timeout(common::PATIENCE).unwrap();
        live
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        let request = json!({"type": "call", "id": id, "method": method, "params": params});
        handle_frame(&self.sup, &self.conn, request.to_string().as_bytes());
        loop {
            let frame: Value = serde_json::from_slice(
                &self.out.recv_timeout(common::PATIENCE).expect("an answer"),
            )
            .unwrap();
            if frame["type"] == "result" || frame["type"] == "error" {
                return frame;
            }
        }
    }

    /// `tree.list` of `path`: each entry's name and whether it is ignored.
    fn list(&mut self, path: &str) -> BTreeMap<String, bool> {
        let frame = self.call("tree.list", json!({"project": PROJECT, "path": path}));
        assert_eq!(frame["type"], "result", "{frame}");
        frame["result"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    e["name"].as_str().unwrap().to_owned(),
                    e["ignored"].as_bool().unwrap(),
                )
            })
            .collect()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.sup.server.stop();
    }
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A commit of only `paths` (whatever else is staged stays staged), by a test identity, past the fixture's hook.
fn commit(root: &Path, message: &str, paths: &[&str]) {
    let mut args = vec![
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
        "commit",
        "-q",
        "--no-verify",
        "-m",
        message,
        "--",
    ];
    args.extend(paths);
    git_ok(
        root,
        &["add", "--"]
            .iter()
            .chain(paths)
            .copied()
            .collect::<Vec<_>>(),
    );
    git_ok(root, &args);
}

#[test]
fn after_a_switch_the_tree_is_the_new_branchs_and_leftover_folders_are_ignored() {
    let mut live = Live::start("tree-switch");
    let root = live.root.clone();
    // main: `node_modules` ignored; then a package, a folder with a file of the branch, and a file at the top.
    let ignore = std::fs::read_to_string(root.join(".gitignore")).unwrap();
    write(&root, ".gitignore", &format!("{ignore}node_modules/\n"));
    commit(&root, "Ignore node_modules", &[".gitignore"]);
    git_ok(&root, &["branch", "slim"]);
    write(&root, "pkg/a/package.json", "{}\n");
    write(&root, "pkg/a/index.ts", "export {};\n");
    write(&root, "keep/x.ts", "export {};\n");
    write(&root, "only-main.txt", "only on main\n");
    commit(&root, "A package", &["pkg", "keep", "only-main.txt"]);
    // What git does not track: the package's dependencies (ignored) and a note of the person's (not ignored).
    write(
        &root,
        "pkg/a/node_modules/dep/index.js",
        "module.exports = 1;\n",
    );
    write(&root, "keep/notes.txt", "my notes\n");

    let before = live.list("");
    assert_eq!(before.get("pkg"), Some(&false), "{before:?}");
    assert_eq!(before.get("keep"), Some(&false), "{before:?}");
    assert!(before.contains_key("only-main.txt"));
    assert_eq!(before.get("build"), Some(&true), "{before:?}");

    let switched = live.call(
        "git.checkout",
        json!({"project": PROJECT, "branch": "slim"}),
    );
    assert_eq!(switched["type"], "result", "{switched}");
    assert_eq!(switched["result"]["files"], 4);

    // At once, with nothing waited for: the new branch's tree.
    let after = live.list("");
    assert!(!after.contains_key("only-main.txt"), "{after:?}");
    // The package's folder stays (git does not remove ignored files) and is shown as ignored, two levels down.
    assert_eq!(after.get("pkg"), Some(&true), "{after:?}");
    assert_eq!(
        live.list("pkg/a"),
        BTreeMap::from([("node_modules".to_owned(), true)])
    );
    // A folder with a file of the person's that git does not ignore is the person's: not ignored.
    assert_eq!(after.get("keep"), Some(&false), "{after:?}");
    assert_eq!(
        live.list("keep"),
        BTreeMap::from([("notes.txt".to_owned(), false)])
    );
    assert_eq!(after.get("build"), Some(&true), "{after:?}");

    // Back: the package is the branch's again.
    let back = live.call(
        "git.checkout",
        json!({"project": PROJECT, "branch": "main"}),
    );
    assert_eq!(back["type"], "result", "{back}");
    let again = live.list("");
    assert!(again.contains_key("only-main.txt"), "{again:?}");
    assert_eq!(again.get("pkg"), Some(&false), "{again:?}");
}
