//! The tool against a real supervisor in a temporary home folder: `hello` and `call` of its command line, and the
//! automatic scenarios with the pinned server (`DEVTAB_TEST_SERVER`; SKIPPED without it) — every scenario passes,
//! except the checks that are known findings about the companion (listed below, each in the report of the task);
//! and the report holds no file's content, no whole token, no home path.

#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Checks that fail because of the companion, not the tool: found by this tool, reported, not fixed here.
const KNOWN: &[&str] = &[
    // A windows-1252 file saved by the companion reads back in another single-byte encoding (iso-8859-4): the
    // hash of the save is not the version the page reads next, so the next save is a conflict.
    "the hash file.save returned is the version file.read gives afterwards",
    // A committed file deleted on disk while the project is open does not appear in history.project.deleted.
    "history.project lists the file that is gone",
];

fn bins_ready() -> bool {
    let me = Path::new(env!("CARGO_BIN_EXE_devtab-probe"));
    for name in ["devtab", "devtabd", "devtab-host", "devtab-open"] {
        if !me.with_file_name(name).is_file() {
            eprintln!(
                "SKIPPED: {name} is not built; run the workspace's tests (`cargo test --workspace`)"
            );
            return false;
        }
    }
    true
}

fn work(label: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.state/test-tmp")
        .join(format!("probe-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn probe(args: &[&str], work: &Path, server: Option<&Path>) -> (i32, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_devtab-probe"));
    cmd.arg("--work-dir")
        .arg(work)
        .args(args)
        .stdin(Stdio::null());
    match server {
        Some(s) => cmd.arg("--server").arg(s),
        None => cmd.arg("--no-server"),
    };
    let out = cmd.output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

#[test]
fn hello_and_call_speak_through_the_relay() {
    if !bins_ready() {
        return;
    }
    let dir = work("cli");
    let (code, out) = probe(&["hello"], &dir, None);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("\"methods\"") && out.contains("companion.state: result"),
        "{out}"
    );
    let (code, out) = probe(&["call", "locations.list"], &dir, None);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("→ call locations.list {}") && out.contains("= result in"),
        "{out}"
    );
    assert!(out.contains("= the result matches the contract"), "{out}");
    let (code, out) = probe(&["call", "no.such.method"], &dir, None);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("unknown-method"), "{out}");
    // Nothing is left of the isolated companions.
    let left: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("run-"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Whether `text` holds a run of exactly 32 lowercase hex characters (an opening's token).
fn holds_token(text: &str) -> bool {
    let bytes = text.as_bytes();
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    let mut i = 0;
    while i < bytes.len() {
        if hex(bytes[i]) {
            let start = i;
            while i < bytes.len() && hex(bytes[i]) {
                i += 1;
            }
            let bounded = (start == 0 || !bytes[start - 1].is_ascii_alphanumeric())
                && (i == bytes.len() || !bytes[i].is_ascii_alphanumeric());
            if bounded && i - start == 32 {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

#[test]
fn the_automatic_scenarios_pass_against_the_real_supervisor() {
    let Some(server) = std::env::var_os("DEVTAB_TEST_SERVER")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
    else {
        eprintln!("SKIPPED: DEVTAB_TEST_SERVER is not set");
        return;
    };
    if !bins_ready() {
        return;
    }
    let dir = work("scenarios");
    let report = dir.join("report.md");
    let (_, out) = probe(
        &[
            "--report",
            report.to_str().unwrap(),
            "run",
            "state",
            "refusals",
            "read-write",
            "commit",
            "history",
            "open-file",
            "link",
            "limits",
            "read-docs",
        ],
        &dir,
        Some(&server),
    );
    let json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("report.json"))
            .unwrap_or_else(|_| panic!("no report:\n{out}")),
    )
    .unwrap();
    for s in json["scenarios"].as_array().unwrap() {
        let failing: Vec<&str> = s["steps"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|st| st["status"] == "fail")
            .map(|st| st["title"].as_str().unwrap())
            .collect();
        let unknown: Vec<&&str> = failing.iter().filter(|t| !KNOWN.contains(t)).collect();
        assert!(
            s["verdict"] == "passed"
                || (s["verdict"] == "failed" && !failing.is_empty() && unknown.is_empty()),
            "{}: {} {:?}; failing checks not known: {unknown:?}\n{out}",
            s["id"],
            s["verdict"],
            s["reason"]
        );
    }
    let md = std::fs::read_to_string(&report).unwrap();
    let text = format!(
        "{md}\n{}",
        std::fs::read_to_string(dir.join("report.json")).unwrap()
    );
    let home = std::env::var("HOME").unwrap();
    assert!(
        !text.contains(&home),
        "the home folder's path is in the report"
    );
    assert!(
        !text.contains(dir.to_str().unwrap()),
        "the run's folder is in the report"
    );
    for content in [
        "TOKEN=dummy-value-for-a-probe",
        "not for the page",
        "changed in a terminal",
    ] {
        assert!(
            !text.contains(content),
            "a file's content is in the report: {content}"
        );
    }
    assert!(!holds_token(&text), "a whole token is in the report");
    assert!(md.contains("| `state` | — | automatic | passed |"), "{md}");
    let _ = std::fs::remove_dir_all(&dir);
}
