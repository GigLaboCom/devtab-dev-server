//! Capturing the environment (§6.3, S10, row 4.4) with a stand-in login shell — the real login shell never runs in
//! a test: only `PATH` (cleaned), `LANG`, `LC_CTYPE`, `GNUPGHOME` are kept; a secret the shell exports is in no file
//! of the companion; the shell runs in the home folder; a shell that does not finish is stopped with everything it
//! started; the page's request needs the window.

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

use common::{Harness, fake_shell};
use devtab_companion_api::admin::{AdminRequest, AdminResponse};
use serde_json::{Value, json};
use std::time::Duration;

fn every_file(dir: &std::path::Path, out: &mut String) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            every_file(&p, out);
        } else if let Ok(text) = std::fs::read_to_string(&p) {
            out.push_str(&text);
        }
    }
}

#[test]
fn only_the_named_variables_are_kept_and_the_shell_runs_at_home() {
    let h = Harness::new("env");
    let shell_dir = h.dir.path().join("shell");
    let shell = fake_shell(
        &shell_dir,
        "export PATH=\":relative/bin:/opt/tools/bin:/usr/bin:.:/opt/tools/bin\"\n\
         export LANG=en_US.UTF-8\nexport LC_CTYPE=UTF-8\nexport GNUPGHOME=/somewhere/gnupg\n\
         export API_TOKEN=secret-token-value\nexport GIT_CONFIG_COUNT=1\nexport DYLD_INSERT_LIBRARIES=/x.dylib\n\
         echo 'motd: welcome'",
    );
    h.sup.set_login_shell(Some(shell.clone()));
    // Asked from a project's folder: the shell still runs in the home folder.
    let answer = h.admin_no_tty(AdminRequest::EnvCapture, Some(&h.root));
    let AdminResponse::Ok { result } = answer else {
        panic!("{answer:?}")
    };
    assert_eq!(result["path"], json!(["/opt/tools/bin", "/usr/bin"]));
    assert_eq!(
        result["vars"],
        json!([
            ["GNUPGHOME", "/somewhere/gnupg"],
            ["LANG", "en_US.UTF-8"],
            ["LC_CTYPE", "UTF-8"]
        ])
    );
    assert_eq!(result["git"], "/usr/bin/git");
    assert_eq!(result["shell"], shell.to_string_lossy().as_ref());
    let pwd = std::fs::read_to_string(shell_dir.join("pwd")).unwrap();
    assert_eq!(
        pwd.trim(),
        h.home().canonicalize().unwrap().to_str().unwrap()
    );
    let mut everything = String::new();
    every_file(&h.sup.layout.root, &mut everything);
    for leaked in [
        "secret-token-value",
        "API_TOKEN",
        "GIT_CONFIG_COUNT",
        "DYLD_INSERT",
        "motd",
    ] {
        assert!(
            !everything.contains(leaked),
            "{leaked} is in the companion's files"
        );
    }
    let config = std::fs::read_to_string(h.sup.layout.config()).unwrap();
    assert!(
        config.contains("[env]") && config.contains("/opt/tools/bin"),
        "{config}"
    );
    let journal = h.journal().join("\n");
    assert!(
        journal.contains(r#""method":"env.capture""#) && journal.contains(r#""pathEntries":2"#),
        "{journal}"
    );
    // What the page sees.
    let state = h.result("companion.state", json!({}));
    assert_eq!(state["env"]["path"], json!(["/opt/tools/bin", "/usr/bin"]));
    let shown = h.admin_no_tty(AdminRequest::EnvShow, None);
    let AdminResponse::Ok { result: shown } = shown else {
        panic!()
    };
    assert_eq!(shown["path"], result["path"]);
}

#[test]
fn a_shell_that_does_not_finish_is_stopped_with_what_it_started() {
    let h = Harness::new("env-timeout");
    let shell_dir = h.dir.path().join("shell");
    let pid_file = shell_dir.join("child.pid");
    let shell = fake_shell(
        &shell_dir,
        &format!("sleep 300 &\necho $! > '{}'\nsleep 300", pid_file.display()),
    );
    h.sup.set_login_shell(Some(shell));
    // Long enough for the shell to start its background process on a busy machine, far below the real limit.
    *devtabd::state::lock(&h.sup.capture_limit) = Duration::from_secs(5);
    let answer = h.admin_no_tty(AdminRequest::EnvCapture, None);
    let AdminResponse::Error { code, message } = answer else {
        panic!("{answer:?}")
    };
    assert_eq!(code, "failed");
    assert!(
        message.contains("did not finish within 10 seconds"),
        "{message}"
    );
    let child: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let alive = std::process::Command::new("kill")
        .args(["-0", &child.to_string()])
        .status()
        .unwrap()
        .success();
    assert!(!alive, "the shell's background process survived");
    assert!(devtabd::state::lock(&h.sup.config).env.is_none());
}

#[test]
fn no_known_shell_and_a_shell_that_prints_nothing_are_failures() {
    let h = Harness::new("env-none");
    let answer = h.admin_no_tty(AdminRequest::EnvCapture, None);
    assert_eq!(h.admin_code(&answer), "failed");
    let dir = h.dir.path().join("silent");
    std::fs::create_dir_all(&dir).unwrap();
    let silent = dir.join("sh");
    std::fs::write(&silent, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&silent, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    h.sup.set_login_shell(Some(silent));
    let AdminResponse::Error { message, .. } = h.admin_no_tty(AdminRequest::EnvCapture, None)
    else {
        panic!()
    };
    assert!(message.contains("printed no environment"), "{message}");
}

#[test]
fn the_page_s_request_needs_the_window_and_runs_nothing_without_it() {
    let h = Harness::new("env-page");
    let shell_dir = h.dir.path().join("shell");
    let shell = fake_shell(&shell_dir, "export LANG=C");
    h.sup.set_login_shell(Some(shell));
    let e = h.error("env.requestCapture", json!({}));
    assert_eq!(e.code.as_str(), "confirmation-unavailable");
    assert!(
        !shell_dir.join("pwd").exists(),
        "the shell ran without the window"
    );
    let state: Value = h.result("companion.state", json!({}));
    assert_eq!(state["env"]["capturedAt"], Value::Null);
}
