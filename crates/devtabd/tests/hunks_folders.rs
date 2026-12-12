//! `git.hunks` with the pinned server on entries of `git.status` that are folders, not files: a repository inside the
//! project (an agent's worktree, a clone) that git lists as one untracked entry, a submodule, any folder. The server,
//! asked for such a path's text at HEAD, fails (`invalidInput`); `git.hunks` answers before it asks — no chunks,
//! `reason: "submodule"` — where it used to answer `internal` on every refresh of the page's Commit view. The server
//! runs in a process of its own (`common::test_server`).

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
use std::path::PathBuf;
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

    fn hunks(&mut self, path: &str) -> Value {
        self.call("git.hunks", json!({"project": PROJECT, "path": path}))
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.sup.server.stop();
    }
}

#[test]
fn git_hunks_of_a_folder_in_the_status_says_it_has_no_chunks() {
    let mut live = Live::start("hunks-folder");
    let root = live.root.clone();
    // A repository inside the project, as an agent's worktree or a clone: git lists it as one untracked entry.
    let nested = root.join("agents/worktree-1");
    std::fs::create_dir_all(&nested).unwrap();
    git_ok(&nested, &["init", "-q"]);
    std::fs::write(nested.join("notes.md"), "one\n").unwrap();
    let status = live.call("git.status", json!({"project": PROJECT}));
    assert_eq!(status["type"], "result", "{status}");
    let listed = status["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["path"] == "agents/worktree-1" && f["change"] == "untracked");
    assert!(listed, "the nested repository is not one entry: {status}");
    // It, and a tracked folder, answer without chunks; nothing of them was read as a file.
    for path in ["agents/worktree-1", "src"] {
        let frame = live.hunks(path);
        assert_eq!(frame["type"], "result", "{path}: {frame}");
        assert_eq!(
            frame["result"],
            json!({
                "hunks": [],
                "headHash": null,
                "diskHash": null,
                "chunkable": false,
                "reason": "submodule",
            }),
            "{path}"
        );
    }
    // A file beside them still has its chunks.
    std::fs::write(
        root.join("src/app.txt"),
        std::fs::read_to_string(root.join("src/app.txt")).unwrap() + "one more\n",
    )
    .unwrap();
    let frame = live.hunks("src/app.txt");
    assert_eq!(frame["type"], "result", "{frame}");
    assert_eq!(frame["result"]["chunkable"], true, "{frame}");
    assert!(
        !frame["result"]["hunks"].as_array().unwrap().is_empty(),
        "{frame}"
    );
}
