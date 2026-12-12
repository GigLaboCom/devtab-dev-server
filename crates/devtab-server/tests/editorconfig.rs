//! The `EditorConfig` probe, kept as a test against the pinned server. With its default settings `openidea-server`
//! 0.1.44 resolves `.editorconfig` files on every `doc_open` — in the project and in the folders above it — and
//! takes `end_of_line` as the document's line ends, so `doc_save` rewrites a CRLF file as LF, gives an LF file CRLF
//! when a folder above the project says so, and `fs_create_file` writes the `charset` BOM. The settings the
//! companion writes for its server (`setup::server_settings`) switch that off: line ends, the byte order mark and
//! trailing spaces stay as they are in the file. A project's own `.openidea/settings.toml` can switch it on again;
//! that is why the supervisor does not open a project whose settings layer names it (S8). Each probe runs the
//! companion's start-up of the server in a process of its own (`devtab-server-stdio`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // test code

use devtab_server_client::rpc::{read_message, write_message};
use devtab_server_client::setup::{NewLineEnds, ServerEnv, ServerKeep, prepare_home};
use devtab_server_client::stdio::child_command;
use serde_json::{Value, json};
use std::io::BufReader;
use std::path::{Path, PathBuf};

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

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A raw session with the server (as the supervisor's client speaks it, any command).
struct Raw {
    child: std::process::Child,
    reader: BufReader<std::process::ChildStdout>,
    stdin: std::process::ChildStdin,
    id: u64,
}

impl Raw {
    fn start(dir: &Path, binary: &Path) -> Self {
        std::fs::create_dir_all(dir.join("home")).unwrap();
        let env = ServerEnv {
            home: dir.join("home"),
            tmpdir: std::env::temp_dir(),
            server_home: dir.join("server-home"),
            git: None,
        };
        let stderr = std::fs::File::create(dir.join("server.log")).unwrap();
        let mut child = child_command(binary, &env.vars(), stderr)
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
        write_message(
            &mut self.stdin,
            &json!({"jsonrpc": "2.0", "id": id, "method": "invoke", "params": {"window": "p_abcdefgh23", "cmd": cmd, "args": args}}),
        )
        .unwrap();
        loop {
            let m: Value =
                serde_json::from_slice(&read_message(&mut self.reader).unwrap().unwrap()).unwrap();
            if m.get("id").and_then(Value::as_u64) == Some(id) && m.get("method").is_none() {
                assert!(m.get("error").is_none(), "{cmd}: {m}");
                return m["result"].clone();
            }
        }
    }

    /// Opens a file as a document, appends a line, saves, closes; returns the line ends `doc_open` reported.
    fn append_and_save(&mut self, path: &Path, line: &str) -> String {
        let doc = self.invoke("doc_open", json!({"path": path}));
        let len = doc["text"].as_str().unwrap().encode_utf16().count();
        self.invoke(
            "doc_edit",
            json!({"doc": doc["id"], "baseVersion": doc["version"],
                   "changes": {"changes": [{"from": len, "to": len, "insert": line}]}}),
        );
        self.invoke("doc_save", json!({"doc": doc["id"]}));
        self.invoke("doc_close", json!({"doc": doc["id"]}));
        doc["lineEnding"].as_str().unwrap().to_ascii_lowercase()
    }

    fn stop(mut self) {
        drop(self.stdin);
        assert!(self.child.wait().unwrap().success());
    }
}

/// What one session did to the probe's files.
#[derive(Debug, PartialEq)]
struct Seen {
    crlf_reported: String,
    crlf_after: Vec<u8>,
    md_reported: String,
    md_after: Vec<u8>,
    created: Vec<u8>,
}

/// `outer/.editorconfig` (`root = true`, Markdown → CRLF) above the project `outer/proj`, whose own
/// `.editorconfig` asks for LF, a UTF-8 BOM, a final newline and no trailing spaces in `*.txt`.
fn probe(dir: &Path, binary: &Path, companion_settings: bool, project_layer: Option<&str>) -> Seen {
    let _ = std::fs::remove_dir_all(dir);
    let outer = dir.join("outer");
    let proj = outer.join("proj");
    std::fs::create_dir_all(proj.join(".git")).unwrap();
    std::fs::write(
        outer.join(".editorconfig"),
        "root = true\n\n[*.md]\nend_of_line = crlf\n",
    )
    .unwrap();
    std::fs::write(
        proj.join(".editorconfig"),
        "[*.txt]\nend_of_line = lf\ncharset = utf-8-bom\ninsert_final_newline = true\ntrim_trailing_whitespace = true\n",
    )
    .unwrap();
    std::fs::write(proj.join("crlf.txt"), b"first  \r\nsecond\r\n").unwrap();
    std::fs::write(proj.join("notes.md"), b"one\ntwo\n").unwrap();
    if let Some(layer) = project_layer {
        std::fs::create_dir_all(proj.join(".openidea")).unwrap();
        std::fs::write(proj.join(".openidea/settings.toml"), layer).unwrap();
    }
    if companion_settings {
        prepare_home(
            &dir.join("server-home"),
            NewLineEnds::Lf,
            ServerKeep::default(),
        )
        .unwrap();
    }
    let mut raw = Raw::start(dir, binary);
    raw.invoke("open_project", json!({"path": proj}));
    let crlf_reported = raw.append_and_save(&proj.join("crlf.txt"), "added\n");
    let md_reported = raw.append_and_save(&proj.join("notes.md"), "added\n");
    raw.invoke("fs_create_file", json!({"path": proj.join("new.txt")}));
    raw.invoke("close_project", json!({}));
    raw.stop();
    Seen {
        crlf_reported,
        crlf_after: std::fs::read(proj.join("crlf.txt")).unwrap(),
        md_reported,
        md_after: std::fs::read(proj.join("notes.md")).unwrap(),
        created: std::fs::read(proj.join("new.txt")).unwrap(),
    }
}

#[test]
fn editorconfig_changes_line_ends_unless_the_companion_turns_it_off() {
    let binary = server();
    let base = workspace()
        .join(".state/test-tmp")
        .join(format!("editorconfig-{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    let base = base.canonical().unwrap();
    let _keep = Scratch(base.clone());

    // The server's defaults: EditorConfig on, folders above the project root included.
    let default = probe(&base.join("default"), &binary, false, None);
    assert_eq!(
        default,
        Seen {
            crlf_reported: "lf".into(),
            crlf_after: b"first  \nsecond\nadded\n".to_vec(),
            md_reported: "crlf".into(),
            md_after: b"one\r\ntwo\r\nadded\r\n".to_vec(),
            created: vec![0xEF, 0xBB, 0xBF],
        },
        "the pinned server's EditorConfig behaviour changed: re-read setup::server_settings"
    );

    // The companion's settings: the file's own line ends are kept, trailing spaces too; new files are empty UTF-8.
    let companion = probe(&base.join("companion"), &binary, true, None);
    assert_eq!(
        companion,
        Seen {
            crlf_reported: "crlf".into(),
            crlf_after: b"first  \r\nsecond\r\nadded\r\n".to_vec(),
            md_reported: "lf".into(),
            md_after: b"one\ntwo\nadded\n".to_vec(),
            created: Vec::new(),
        }
    );

    // A project's own settings layer switches it on again (the supervisor refuses to open such a project, S8).
    let layered = probe(
        &base.join("layered"),
        &binary,
        true,
        Some("[editor.codeStyle]\neditorconfig = true\n"),
    );
    assert_eq!(layered.crlf_reported, "lf");
    assert_eq!(layered.crlf_after, b"first  \nsecond\nadded\n");
}
