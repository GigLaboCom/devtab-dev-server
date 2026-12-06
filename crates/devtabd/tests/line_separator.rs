//! D60: the line ends of new files with the pinned server. Their order (`devtabd::line_ends`): `.editorconfig`
//! (`end_of_line`) > `.gitattributes` (`eol`, `text=auto`, by path) > the project's settings layer
//! (`editor.codeStyle.lineSeparator`) > the companion's `[server] line_separator` (`lf`, the default; `crlf`;
//! `system`). For each value of the setting and each system — `system` is resolved by the companion, so the Windows
//! branch runs on macOS and Linux too (`devtabd::new_line_ends_on`, `Supervisor::set_line_ends_windows`) — one
//! supervisor with the real server and these writable projects:
//!
//! - `plain`: `file.create` writes the page's LF text with the setting's line ends and `file.read` reads it back with
//!   the page's hash; a CRLF file and an LF file keep their own through a save; an empty file the page writes text
//!   into gets the setting's;
//! - `layered`: its `.openidea/settings.toml` names the other line ends: it is opened, and they win;
//! - `editorconfig`: its `.editorconfig` asks for the other line ends: they win;
//! - `attributes`: a repository with `* text eol=<other>`: they win;
//! - `by-path`: a repository with `*.bat text eol=crlf`, `*.sh text eol=lf`: by path, and a file no pattern names gets
//!   the setting's;
//! - `auto`: a repository with `* text=auto`: the system's line ends, whatever the setting;
//! - `stacked`: everything at once — a layer naming the setting's line ends, `.gitattributes` the other ones and
//!   `.editorconfig` for `*.sh` and `*.bat` — `.editorconfig` wins for the paths it names, `.gitattributes` for the
//!   rest.
//!
//! The server runs in a process of its own (`common::test_server`), its settings written as `devtabd` writes them for
//! its own server (`common::stdio_server_with`); the companion's git never reads the machine's configuration.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // test code

mod common;

use common::TempDir;
use devtab_companion_api::admin::LineSeparator;
use devtab_companion_api::layout::Layout;
use devtab_companion_api::methods::{ProjectClass, ProjectRunState, ServerRunState, Via};
use devtab_server_client::setup::ServerEnv;
use devtabd::api::conn::Conn;
use devtabd::api::{handle_frame, text_hash};
use devtabd::clock::{Clock, SystemClock};
use devtabd::config::{Config, ProjectEntry};
use devtabd::server::{ServerApi, ServerManager};
use devtabd::state::Supervisor;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

/// The projects: id and folder.
const PROJECTS: &[(&str, &str)] = &[
    ("p_abcdefgh23", "plain"),
    ("p_abcdefgh24", "layered"),
    ("p_abcdefgh25", "editorconfig"),
    ("p_abcdefgh26", "attributes"),
    ("p_abcdefgh27", "by-path"),
    ("p_abcdefgh32", "auto"),
    ("p_abcdefgh33", "stacked"),
];

fn id(name: &str) -> &'static str {
    PROJECTS.iter().find(|(_, n)| *n == name).unwrap().0
}

struct Live {
    dir: TempDir,
    sup: Arc<Supervisor>,
    conn: Arc<Conn>,
    out: Receiver<Vec<u8>>,
    next: u64,
}

fn repository(root: &Path, attributes: &str) {
    let out = common::plain_git(root, &["init", "-q"]);
    assert!(out.status.success(), "{out:?}");
    std::fs::write(root.join(".gitattributes"), attributes).unwrap();
}

impl Live {
    /// A supervisor whose server was given the line ends of `setting` on Windows (`windows`) or elsewhere, with the
    /// projects above; `other` (`lf` or `crlf`) is what the layer, `.editorconfig` and `.gitattributes` ask for.
    fn start(test: &str, setting: LineSeparator, windows: bool, other: &str) -> Self {
        let binary = common::test_server();
        let dir = TempDir::new(test);
        let root = |name: &str| {
            let root = dir.path().join(name);
            std::fs::create_dir_all(&root).unwrap();
            root
        };
        let layer = format!("[editor.codeStyle]\nlineSeparator = \"{other}\"\n");
        let plain = root("plain");
        std::fs::write(plain.join("crlf.txt"), b"one\r\ntwo\r\n").unwrap();
        std::fs::write(plain.join("lf.txt"), b"one\ntwo\n").unwrap();
        std::fs::write(plain.join("empty.txt"), b"").unwrap();
        let layered = root("layered");
        std::fs::create_dir_all(layered.join(".openidea")).unwrap();
        std::fs::write(layered.join(".openidea/settings.toml"), &layer).unwrap();
        std::fs::write(
            root("editorconfig").join(".editorconfig"),
            format!("root = true\n\n[*]\nend_of_line = {other}\n"),
        )
        .unwrap();
        repository(&root("attributes"), &format!("* text eol={other}\n"));
        repository(
            &root("by-path"),
            "*.bat text eol=crlf\n*.cmd text eol=crlf\n*.sh text eol=lf\n",
        );
        repository(&root("auto"), "* text=auto\n");
        let stacked = root("stacked");
        repository(&stacked, &format!("* text eol={other}\n"));
        // Its layer names the setting's own line ends, so that `.gitattributes` is seen to win over it.
        let same = if other == "lf" { "crlf" } else { "lf" };
        std::fs::create_dir_all(stacked.join(".openidea")).unwrap();
        std::fs::write(
            stacked.join(".openidea/settings.toml"),
            format!("[editor.codeStyle]\nlineSeparator = \"{same}\"\n"),
        )
        .unwrap();
        std::fs::write(
            stacked.join(".editorconfig"),
            "root = true\n\n[*.sh]\nend_of_line = lf\n\n[*.bat]\nend_of_line = crlf\n",
        )
        .unwrap();

        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let gitconfig = home.join(".gitconfig");
        std::fs::write(&gitconfig, "").unwrap();
        let layout = Layout::for_home(&home);
        devtabd::dirs::prepare(&layout).unwrap();
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let server_log = layout.logs().join("server.log");
        let env = ServerEnv {
            home: home.clone(),
            tmpdir: std::env::temp_dir(),
            server_home: layout.server_home(),
            git: None,
        };
        let manager = ServerManager::new(
            common::stdio_server_with(
                &binary,
                env,
                server_log,
                devtabd::new_line_ends_on(setting, windows),
            ),
            Arc::new(|_, _| {}),
        );
        let mut config = Config::default();
        config.server.line_separator = setting;
        config.limits.writes_per_second = 1000;
        config.limits.min_save_interval_ms = 0;
        config.limits.disk_floor_bytes = 0;
        for (id, name) in PROJECTS {
            config.projects.push(ProjectEntry {
                id: (*id).into(),
                root: dir.path().join(name),
                class: ProjectClass::Mine,
                via: Via::Terminal,
                added_ms: 0,
                env: devtabd::config::ProjectEnv::default(),
            });
        }
        let server: Arc<dyn ServerApi> = manager.clone();
        let sup = Supervisor::new(layout, config, server, clock, None);
        sup.set_line_ends_windows(windows);
        sup.set_git_base(devtabd::env::compose::Base {
            home: home.clone(),
            from_process: vec![(
                "TMPDIR".into(),
                std::env::temp_dir().to_string_lossy().into_owned(),
            )],
            test_only: vec![
                ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
                (
                    "GIT_CONFIG_GLOBAL".into(),
                    gitconfig.to_string_lossy().into_owned(),
                ),
            ],
        });
        let weak = Arc::downgrade(&sup);
        manager.set_on_ready(Box::new(move || {
            if let Some(s) = weak.upgrade() {
                s.open_all();
            }
        }));
        manager.start();
        let deadline = Instant::now() + common::PATIENCE;
        while sup.server.status().state != ServerRunState::Running
            || PROJECTS
                .iter()
                .any(|(id, _)| sup.project_state(id) != ProjectRunState::Open)
        {
            assert!(
                Instant::now() < deadline,
                "the server or a project did not open: {:?}",
                sup.all_problems()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        let (tx, out) = mpsc::sync_channel(4096);
        let conn = Arc::new(Conn::new(1, tx, 900 * 1024, Some(false)));
        let live = Self {
            dir,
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
        handle_frame(
            &self.sup,
            &self.conn,
            json!({"type": "call", "id": id, "method": method, "params": params})
                .to_string()
                .as_bytes(),
        );
        loop {
            let frame: Value = serde_json::from_slice(
                &self.out.recv_timeout(common::PATIENCE).expect("an answer"),
            )
            .unwrap();
            if frame["type"] == "result" || frame["type"] == "error" {
                assert_eq!(frame["type"], "result", "{method}: {frame}");
                return frame["result"].clone();
            }
        }
    }

    /// Creates `path` in the project `name` with the page's text `a\nb\n`; returns the bytes on disk.
    fn create(&mut self, name: &str, path: &str) -> Vec<u8> {
        let created = self.call(
            "file.create",
            json!({"project": id(name), "path": path, "text": "a\nb\n"}),
        );
        assert_eq!(created["hash"], text_hash("a\nb\n"), "{name}/{path}");
        self.bytes(name, path)
    }

    fn save(&mut self, name: &str, path: &str, text: &str) {
        let base = self.call("file.read", json!({"project": id(name), "path": path}))["hash"]
            .as_str()
            .unwrap()
            .to_owned();
        self.call(
            "file.save",
            json!({"project": id(name), "path": path, "baseHash": base, "text": text}),
        );
    }

    fn bytes(&self, name: &str, path: &str) -> Vec<u8> {
        std::fs::read(self.dir.path().join(name).join(path)).unwrap()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.sup.server.stop();
    }
}

const LF: &[u8] = b"a\nb\n";
const CRLF: &[u8] = b"a\r\nb\r\n";

fn run(setting: LineSeparator, windows: bool) {
    let crlf = setting.crlf_on(windows);
    let (ends, other, other_name) = if crlf {
        (CRLF, LF, "lf")
    } else {
        (LF, CRLF, "crlf")
    };
    let system = if windows { CRLF } else { LF };
    let label = format!(
        "eol-{}-{}",
        setting.as_str(),
        if windows { "windows" } else { "unix" }
    );
    let case = format!(
        "{setting:?} on {}",
        if windows {
            "Windows"
        } else {
            "macOS and Linux"
        }
    );
    let mut live = Live::start(&label, setting, windows, other_name);

    // The setting: the page's LF text, with its line ends on disk; read back as the page sent it.
    assert_eq!(live.create("plain", "new.txt"), ends, "{case}");
    let read = live.call(
        "file.read",
        json!({"project": id("plain"), "path": "new.txt"}),
    );
    assert_eq!(
        read["lineEnding"],
        if crlf { "crlf" } else { "lf" },
        "{case}: {read}"
    );
    assert_eq!(read["hash"], text_hash("a\nb\n"), "{case}");
    assert_eq!(read["text"], "a\nb\n", "{case}");
    // A file that exists keeps its own line ends, whatever the setting; an empty one gets the new file's.
    live.save("plain", "crlf.txt", "one\ntwo\nthree\n");
    live.save("plain", "lf.txt", "one\ntwo\nthree\n");
    live.save("plain", "empty.txt", "a\nb\n");
    assert_eq!(
        live.bytes("plain", "crlf.txt"),
        b"one\r\ntwo\r\nthree\r\n",
        "{case}"
    );
    assert_eq!(
        live.bytes("plain", "lf.txt"),
        b"one\ntwo\nthree\n",
        "{case}"
    );
    assert_eq!(live.bytes("plain", "empty.txt"), ends, "{case}");

    // The project's layer, `.editorconfig` and `.gitattributes`, each over the setting.
    assert_eq!(live.create("layered", "new.txt"), other, "{case}: layer");
    assert_eq!(
        live.create("editorconfig", "deep/new.txt"),
        other,
        "{case}: .editorconfig"
    );
    assert_eq!(
        live.create("attributes", "new.txt"),
        other,
        "{case}: * text eol={other_name}"
    );
    // By path: *.bat and *.cmd CRLF, *.sh LF, the rest the setting's.
    for (path, want) in [
        ("run.bat", CRLF),
        ("tools/run.cmd", CRLF),
        ("run.sh", LF),
        ("notes.txt", ends),
    ] {
        assert_eq!(live.create("by-path", path), want, "{case}: {path}");
    }
    // text=auto: the system's.
    assert_eq!(live.create("auto", "new.txt"), system, "{case}: text=auto");
    // All at once: .editorconfig for the paths it names, then .gitattributes over the layer.
    for (path, want) in [("run.sh", LF), ("run.bat", CRLF), ("notes.txt", other)] {
        assert_eq!(live.create("stacked", path), want, "{case}: stacked {path}");
    }
}

#[test]
fn lf_gives_new_files_lf_on_every_system_unless_the_project_says_otherwise() {
    run(LineSeparator::Lf, false);
    run(LineSeparator::Lf, true);
}

#[test]
fn crlf_gives_new_files_crlf_on_every_system_unless_the_project_says_otherwise() {
    run(LineSeparator::Crlf, false);
    run(LineSeparator::Crlf, true);
}

#[test]
fn system_gives_new_files_lf_on_macos_and_linux_and_crlf_on_windows() {
    run(LineSeparator::System, false);
    run(LineSeparator::System, true);
}
