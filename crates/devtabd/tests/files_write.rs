//! Writing files with the pinned server (§4.6, gate З5, probe К4): a CRLF file, a file with a byte order mark and a
//! `windows-1252` file keep their bytes through a save, apart from the change itself; a character the encoding
//! cannot hold is refused and nothing is written; a change on disk since the read is a conflict; `file.read` says
//! the line ends of the file itself; `.editorconfig` files — in the project and above it — change neither what is
//! read nor what is written; creating, folders, renaming; a copy before every write. Needs `DEVTAB_TEST_SERVER`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // test code

mod common;

use common::{TempDir, real_server};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::methods::{ProjectClass, ProjectRunState, ServerRunState, Via};
use devtab_server_client::spawn::ServerEnv;
use devtabd::api::conn::Conn;
use devtabd::api::{handle_frame, text_hash};
use devtabd::clock::{Clock, SystemClock};
use devtabd::config::{Config, ProjectEntry};
use devtabd::journal::DebugLog;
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
    /// A supervisor with the real server and the fixture as a writable project. `.editorconfig` files above the
    /// root and in it ask for LF, a UTF-8 BOM and trimmed lines: the companion's server must ignore them.
    fn start(test: &str) -> Option<Self> {
        let binary = real_server(test)?;
        let dir = TempDir::new(test);
        let fx = dir.path().join("fx");
        let root = common::fixture(&fx);
        std::fs::write(
            fx.join(".editorconfig"),
            "root = true\n\n[*]\nend_of_line = lf\ncharset = utf-8-bom\n",
        )
        .unwrap();
        std::fs::write(
            root.join(".editorconfig"),
            "[*.txt]\nend_of_line = lf\ninsert_final_newline = true\ntrim_trailing_whitespace = true\n",
        )
        .unwrap();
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
        config.limits.writes_per_second = 1000;
        config.limits.min_save_interval_ms = 0;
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
        let sup = Supervisor::new(layout, config, server, clock, log, None);
        let weak = Arc::downgrade(&sup);
        manager.set_on_ready(Box::new(move |_| {
            if let Some(s) = weak.upgrade() {
                s.open_all();
            }
        }));
        manager.start();
        let deadline = Instant::now() + Duration::from_secs(120);
        while sup.server.status().state != ServerRunState::Running
            || sup.project_state(PROJECT) != ProjectRunState::Open
        {
            assert!(Instant::now() < deadline, "the server did not start");
            std::thread::sleep(Duration::from_millis(100));
        }
        let (tx, out) = mpsc::sync_channel(4096);
        let conn = Arc::new(Conn::new(1, tx, 900 * 1024));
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
        live.out.recv_timeout(Duration::from_secs(30)).unwrap();
        Some(live)
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        let request = json!({"type": "call", "id": id, "method": method, "params": params});
        handle_frame(&self.sup, &self.conn, request.to_string().as_bytes());
        loop {
            let frame: Value = serde_json::from_slice(
                &self
                    .out
                    .recv_timeout(Duration::from_secs(60))
                    .expect("an answer"),
            )
            .unwrap();
            if frame["type"] == "result" || frame["type"] == "error" {
                return frame;
            }
        }
    }

    fn read(&mut self, path: &str) -> Value {
        let f = self.call("file.read", json!({"project": PROJECT, "path": path}));
        f["result"].clone()
    }

    fn save(&mut self, path: &str, text: &str) -> Value {
        let base = self.read(path)["hash"].as_str().unwrap().to_owned();
        self.call(
            "file.save",
            json!({"project": PROJECT, "path": path, "baseHash": base, "text": text}),
        )
    }

    fn bytes(&self, path: &str) -> Vec<u8> {
        std::fs::read(self.root.join(path)).unwrap()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.sup.server.stop();
    }
}

#[test]
fn encodings_line_ends_and_byte_order_marks_are_kept_through_a_save() {
    let Some(mut live) = Live::start("write-k4") else {
        return;
    };
    // What file.read says: the file's own line ends, whatever .editorconfig asks for.
    let crlf = live.read("crlf.txt");
    assert_eq!(crlf["lineEnding"], "crlf");
    assert_eq!(crlf["text"], "first\nsecond\nthird\n");
    let bom = live.read("bom.txt");
    assert_eq!(
        (bom["bom"].as_bool(), bom["lineEnding"].as_str()),
        (Some(true), Some("lf"))
    );
    let latin = live.read("latin1.txt");
    assert_eq!(latin["encoding"], "windows-1252");
    assert_eq!(latin["text"], "caf\u{e9} au lait\n");

    // CRLF stays CRLF.
    let saved = live.save("crlf.txt", "first\nsecond\nthird\nfourth\n");
    assert_eq!(saved["type"], "result", "{saved}");
    assert_eq!(
        live.bytes("crlf.txt"),
        b"first\r\nsecond\r\nthird\r\nfourth\r\n"
    );
    assert_eq!(
        saved["result"]["hash"],
        text_hash("first\nsecond\nthird\nfourth\n")
    );
    assert_eq!(live.read("crlf.txt")["hash"], saved["result"]["hash"]);
    // The byte order mark stays.
    assert_eq!(
        live.save("bom.txt", "with a byte order mark\nmore\n")["type"],
        "result"
    );
    assert_eq!(
        live.bytes("bom.txt"),
        b"\xef\xbb\xbfwith a byte order mark\nmore\n"
    );
    // windows-1252 stays windows-1252.
    assert_eq!(
        live.save("latin1.txt", "caf\u{e9} au lait\ncr\u{e8}me\n")["type"],
        "result"
    );
    assert_eq!(live.bytes("latin1.txt"), b"caf\xe9 au lait\ncr\xe8me\n");
    // A character windows-1252 cannot hold: refused, nothing written.
    let refused = live.save("latin1.txt", "snow \u{2603}\n");
    assert_eq!(refused["error"]["code"], "not-encodable", "{refused}");
    assert_eq!(refused["error"]["data"]["encoding"], "windows-1252");
    assert_eq!(live.bytes("latin1.txt"), b"caf\xe9 au lait\ncr\xe8me\n");
    // LF stays LF; trailing spaces stay (no .editorconfig trimming).
    std::fs::write(live.root.join("spaces.txt"), b"keep  \nthis\n").unwrap();
    assert_eq!(
        live.save("spaces.txt", "keep  \nthis\nand  \n")["type"],
        "result"
    );
    assert_eq!(live.bytes("spaces.txt"), b"keep  \nthis\nand  \n");
    // Mixed line ends: said so; written with the line end most lines had.
    std::fs::write(live.root.join("mixed.txt"), b"a\r\nb\nc\r\n").unwrap();
    assert_eq!(live.read("mixed.txt")["lineEnding"], "mixed");
    assert_eq!(live.save("mixed.txt", "a\nb\nc\nd\n")["type"], "result");
    assert_eq!(live.bytes("mixed.txt"), b"a\r\nb\r\nc\r\nd\r\n");
    // Before each write, a copy of the bytes as they were.
    let points = live.sup.snapshots.points(PROJECT);
    let copy = |path: &str| {
        let p = points.iter().find(|p| p.path == path).unwrap();
        live.sup
            .snapshots
            .content(PROJECT, p.sha256.as_deref().unwrap())
            .unwrap()
    };
    assert_eq!(copy("crlf.txt"), b"first\r\nsecond\r\nthird\r\n");
    assert_eq!(copy("bom.txt"), b"\xef\xbb\xbfwith a byte order mark\n");
    assert_eq!(copy("latin1.txt"), b"caf\xe9 au lait\n");
    assert_eq!(copy("mixed.txt"), b"a\r\nb\nc\r\n");
}

/// A short file that is not UTF-8 keeps the encoding the page was shown: after a save whose bytes the server would
/// guess as another single-byte encoding (`na\xefve` reads as iso-8859-4 by itself), the file reads back as the
/// text that was saved, with the hash the save returned, and the next save is not a conflict. Found by
/// `devtab-probe`'s read-write scenario.
#[test]
fn a_file_that_is_not_utf8_keeps_its_encoding_from_one_read_to_the_next() {
    let Some(mut live) = Live::start("write-encoding") else {
        return;
    };
    std::fs::write(live.root.join("short.txt"), b"caf\xe9\n").unwrap();
    let first = live.read("short.txt");
    assert_eq!(first["encoding"], "windows-1252");
    let saved = live.save("short.txt", "na\u{ef}ve\n");
    assert_eq!(saved["type"], "result", "{saved}");
    assert_eq!(live.bytes("short.txt"), b"na\xefve\n");
    let again = live.read("short.txt");
    assert_eq!(again["encoding"], "windows-1252", "{again}");
    assert_eq!(again["text"], "na\u{ef}ve\n");
    assert_eq!(again["hash"], saved["result"]["hash"]);
    let next = live.call(
        "file.save",
        json!({"project": PROJECT, "path": "short.txt", "baseHash": saved["result"]["hash"], "text": "na\u{ef}ve!\n"}),
    );
    assert_eq!(next["type"], "result", "{next}");
    assert_eq!(live.bytes("short.txt"), b"na\xefve!\n");
    // git.status's version of the file is the same hash the page holds.
    let status = live.call("git.status", json!({"project": PROJECT}));
    let entry = status["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "short.txt")
        .unwrap()
        .clone();
    assert_eq!(entry["diskHash"], next["result"]["hash"], "{entry}");
}

#[test]
fn a_change_on_disk_since_the_read_is_a_conflict() {
    let Some(mut live) = Live::start("write-conflict") else {
        return;
    };
    let base = live.read("src/app.txt")["hash"]
        .as_str()
        .unwrap()
        .to_owned();
    std::fs::write(live.root.join("src/app.txt"), "changed outside\n").unwrap();
    let frame = live.call(
        "file.save",
        json!({"project": PROJECT, "path": "src/app.txt", "baseHash": base, "text": "from the page\n"}),
    );
    assert_eq!(frame["error"]["code"], "conflict", "{frame}");
    assert_eq!(
        frame["error"]["data"]["currentHash"],
        live.read("src/app.txt")["hash"]
    );
    assert_eq!(live.bytes("src/app.txt"), b"changed outside\n");
    // A change of only the line ends keeps the version: a save over it writes, in the file's line ends now.
    let base = live.read("docs/readme.md")["hash"]
        .as_str()
        .unwrap()
        .to_owned();
    let crlf = String::from_utf8(live.bytes("docs/readme.md"))
        .unwrap()
        .replace('\n', "\r\n");
    std::fs::write(live.root.join("docs/readme.md"), crlf).unwrap();
    let frame = live.call(
        "file.save",
        json!({"project": PROJECT, "path": "docs/readme.md", "baseHash": base, "text": "# Readme\n"}),
    );
    assert_eq!(frame["type"], "result", "{frame}");
    assert_eq!(live.bytes("docs/readme.md"), b"# Readme\r\n");
}

#[test]
fn create_folders_rename_and_what_is_refused() {
    let Some(mut live) = Live::start("write-create") else {
        return;
    };
    let created = live.call(
        "file.create",
        json!({"project": PROJECT, "path": "notes/today.txt", "text": "one\ntwo\n"}),
    );
    assert_eq!(
        created["result"]["hash"],
        text_hash("one\ntwo\n"),
        "{created}"
    );
    // New files are UTF-8 without a byte order mark, with LF — the .editorconfig above asks for a BOM, in vain.
    assert_eq!(live.bytes("notes/today.txt"), b"one\ntwo\n");
    let empty = live.call(
        "file.create",
        json!({"project": PROJECT, "path": "notes/empty.txt"}),
    );
    assert_eq!(empty["type"], "result", "{empty}");
    assert_eq!(live.bytes("notes/empty.txt"), b"");
    assert_eq!(
        live.call(
            "file.create",
            json!({"project": PROJECT, "path": "notes/today.txt", "text": ""})
        )["error"]["code"],
        "exists"
    );
    assert_eq!(
        live.call("folder.create", json!({"project": PROJECT, "path": "a/b"}))["type"],
        "result"
    );
    assert!(live.root.join("a/b").is_dir());
    assert_eq!(
        live.call(
            "file.rename",
            json!({"project": PROJECT, "from": "notes/today.txt", "to": "notes/renamed.txt"})
        )["type"],
        "result"
    );
    assert_eq!(live.bytes("notes/renamed.txt"), b"one\ntwo\n");
    assert_eq!(
        live.call(
            "file.rename",
            json!({"project": PROJECT, "from": "notes/renamed.txt", "to": "src/app.txt"})
        )["error"]["code"],
        "exists"
    );
    // Refusals of the policy with the real server.
    for (method, params, code) in [
        (
            "file.create",
            json!({"project": PROJECT, "path": "x/.git/config", "text": ""}),
            "protected-path",
        ),
        (
            "file.save",
            json!({"project": PROJECT, "path": ".env", "baseHash": text_hash("API_TOKEN=dummy-value-for-tests\n"), "text": "X=1\n"}),
            "secret-file",
        ),
        (
            "file.save",
            json!({"project": PROJECT, "path": "link-in", "baseHash": text_hash("x"), "text": "x"}),
            "protected-path",
        ),
        (
            "file.create",
            json!({"project": PROJECT, "path": "link-out/x", "text": ""}),
            "outside-project",
        ),
        (
            "file.delete",
            json!({"project": PROJECT, "path": "notes/renamed.txt"}),
            "trash-unavailable",
        ),
    ] {
        let frame = live.call(method, params);
        assert_eq!(frame["error"]["code"], code, "{method}: {frame}");
    }
    assert!(live.root.join("notes/renamed.txt").exists());
    let labels: Vec<String> = live
        .sup
        .snapshots
        .points(PROJECT)
        .into_iter()
        .map(|p| format!("{} {}", p.method, p.label))
        .collect();
    assert_eq!(
        labels,
        [
            "file.create Before create",
            "file.create Before create",
            "folder.create Before create",
            "file.rename Before rename",
        ]
    );
    // The server's trust list is still empty.
    assert_eq!(live.sup.server.trust_empty(), Some(true));
}
