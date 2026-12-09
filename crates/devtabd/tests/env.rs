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
#[allow(unused_imports)]
use common::Canonical as _;

use common::Harness;
#[cfg(unix)]
use common::fake_shell;
use devtab_companion_api::admin::{AdminRequest, AdminResponse};
#[cfg(unix)]
use serde_json::{Value, json};

#[cfg(unix)]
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
#[cfg(unix)] // the stand-in login shell is a shell script
fn only_the_named_variables_are_kept_and_the_shell_runs_at_home() {
    let h = Harness::new("env");
    let shell_dir = h.dir.path().join("shell");
    // A DYLD_ variable that does not stop programs from loading: on a machine without SIP (GitHub's macOS
    // runners) DYLD_INSERT_LIBRARIES with a missing library kills /bin/sh and env before they print anything.
    let shell = fake_shell(
        &shell_dir,
        "export PATH=\":relative/bin:/opt/tools/bin:/usr/bin:.:/opt/tools/bin\"\n\
         export LANG=en_US.UTF-8\nexport LC_CTYPE=UTF-8\nexport GNUPGHOME=/somewhere/gnupg\n\
         export API_TOKEN=secret-token-value\nexport GIT_CONFIG_COUNT=1\nexport DYLD_FALLBACK_LIBRARY_PATH=/nowhere/lib\n\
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
    assert_eq!(pwd.trim(), h.home().canonical().unwrap().to_str().unwrap());
    let mut everything = String::new();
    every_file(&h.sup.layout.root, &mut everything);
    for leaked in [
        "secret-token-value",
        "API_TOKEN",
        "GIT_CONFIG_COUNT",
        "DYLD_FALLBACK",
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
#[cfg(unix)] // the stand-in login shell is a shell script
fn a_shell_that_does_not_finish_is_stopped_with_what_it_started() {
    let h = Harness::new("env-timeout");
    let shell_dir = h.dir.path().join("shell");
    let pid_file = shell_dir.join("child.pid");
    let shell = fake_shell(
        &shell_dir,
        &format!("sleep 300 &\necho $! > '{}'\nsleep 300", pid_file.display()),
    );
    h.sup.set_login_shell(Some(shell));
    // The limit is on the supervisor's clock: it runs out when the test moves the time on, once the shell has
    // started its background process — however long the machine took to start it.
    let sup = h.sup.clone();
    let capture = std::thread::spawn(move || {
        let none = devtabd::confirm::TtyConfirmer::new(false, Box::new(common::NoPrompt));
        devtabd::admin::handle(
            &sup,
            &AdminRequest::EnvCapture,
            &devtabd::admin::AdminCaller::default(),
            &none,
        )
    });
    common::wait_until("the shell did not start its background process", || {
        std::fs::read_to_string(&pid_file).is_ok_and(|t| t.ends_with('\n'))
    });
    let limit = *devtabd::state::lock(&h.sup.capture_limit);
    h.clock.advance(u64::try_from(limit.as_millis()).unwrap());
    let answer = capture.join().unwrap();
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
    // With no known shell: on Windows the environment is read from the registry and that works; elsewhere it fails.
    #[cfg(windows)]
    assert_eq!(h.admin_code(&answer), "ok");
    #[cfg(not(windows))]
    assert_eq!(h.admin_code(&answer), "failed");
    let dir = h.dir.path().join("silent");
    std::fs::create_dir_all(&dir).unwrap();
    // A program that prints nothing and succeeds: a shell script, on Windows a batch file.
    #[cfg(unix)]
    let silent = {
        let silent = dir.join("sh");
        std::fs::write(&silent, "#!/bin/sh\nexit 0\n").unwrap();
        common::set_mode(&silent, 0o755);
        silent
    };
    #[cfg(windows)]
    let silent = {
        let silent = dir.join("sh.cmd");
        std::fs::write(&silent, "@exit /b 0\r\n").unwrap();
        silent
    };
    h.sup.set_login_shell(Some(silent));
    let AdminResponse::Error { message, .. } = h.admin_no_tty(AdminRequest::EnvCapture, None)
    else {
        panic!()
    };
    assert!(message.contains("printed no environment"), "{message}");
}

#[test]
#[cfg(unix)] // the stand-in login shell is a shell script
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

/// A text as JSON and TOML's basic strings write it: `\\` for each `\` (Windows's paths hold them).
fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\")
}

fn path_add(
    h: &Harness,
    folder: &str,
    project: Option<&str>,
    inside: bool,
    cwd: &std::path::Path,
) -> AdminResponse {
    h.admin_no_tty(
        AdminRequest::EnvPathAdd {
            folder: folder.into(),
            project: project.map(str::to_owned),
            inside_project: inside,
            remove: false,
            tty: false,
        },
        Some(cwd),
    )
}

fn keep(
    h: &Harness,
    name: &str,
    value: Option<&str>,
    project: Option<&str>,
    cwd: &std::path::Path,
) -> AdminResponse {
    h.admin_no_tty(
        AdminRequest::EnvKeep {
            name: name.into(),
            value: value.map(str::to_owned),
            project: project.map(str::to_owned),
            remove: false,
            tty: false,
        },
        Some(cwd),
    )
}

/// S10 (gate З6): `devtab env keep` refuses what changes what git runs or where it looks, and the supervisor's own
/// variables; `devtab env path-add` takes no relative folder and no folder inside a project unless told; for
/// another project than the current folder's it needs the terminal.
#[test]
fn env_keep_and_path_add_refuse_what_would_change_git_or_the_supervisor_s_own() {
    let h = Harness::mine("env-add");
    let root = h.root.clone();
    let id = common::PROJECT;
    for (name, value) in [
        ("GIT_CONFIG_COUNT", "1"),
        ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
        ("GIT_CONFIG_PARAMETERS", "'core.fsmonitor'='x'"),
        ("GIT_SSH_COMMAND", "evil"),
        ("GIT_DIR", "/tmp/x"),
        ("GIT_INDEX_FILE", "/tmp/x"),
        ("GIT_TRACE", "1"),
        ("DYLD_INSERT_LIBRARIES", "/x.dylib"),
        ("NODE_OPTIONS", "--require /x.js"),
        ("BASH_ENV", "/x"),
        ("XDG_CONFIG_HOME", "/x"),
        ("HOME", "/x"),
        ("USER", "someone"),
        ("TMPDIR", "/x"),
        ("SSH_AUTH_SOCK", "/x"),
        ("GIT_TERMINAL_PROMPT", "1"),
        ("SSH_ASKPASS", "/x"),
        ("PATH", "/x"),
        ("A-B", "x"),
    ] {
        let a = keep(&h, name, Some(value), Some(id), &root);
        assert_eq!(h.admin_code(&a), "refused", "{name}");
        let a = keep(&h, name, None, None, &root);
        assert_eq!(h.admin_code(&a), "refused", "{name} for every project");
    }
    let a = keep(&h, "NODE_ENV", Some("a\u{1b}b"), Some(id), &root);
    assert_eq!(
        h.admin_code(&a),
        "refused",
        "a control character in a value"
    );
    // Relative, with a `..` segment, with the separator of PATH, empty.
    #[cfg(unix)]
    let bad = ["relative/bin", "./bin", "/a/../b", "/a:b", ""];
    #[cfg(windows)]
    let bad = [
        r"relative\bin",
        r".\bin",
        r"C:\a\..\b",
        r"C:\a;b",
        "",
        "/a/b",
    ];
    for folder in bad {
        assert_eq!(
            h.admin_code(&path_add(&h, folder, None, false, &root)),
            "refused",
            "{folder:?}"
        );
    }
    let inside = root.join("node_modules/.bin");
    let inside = inside.to_str().unwrap();
    assert_eq!(
        h.admin_code(&path_add(&h, inside, Some(id), false, &root)),
        "refused"
    );
    assert_eq!(
        h.admin_code(&path_add(&h, inside, Some(id), true, &root)),
        "ok"
    );
    // Accepted ones land in config.toml and in the composed environment, in front of PATH and after the
    // supervisor's own variables cannot be overridden. A folder of tools outside every project, absolute on this
    // system.
    let tools = h.dir.path().join("tools").join("bin");
    let tools = tools.to_str().unwrap();
    assert_eq!(h.admin_code(&path_add(&h, tools, None, false, &root)), "ok");
    assert_eq!(
        h.admin_code(&keep(&h, "NODE_ENV", Some("test"), Some(id), &root)),
        "ok"
    );
    assert_eq!(
        h.admin_code(&keep(&h, "JAVA_HOME", None, None, &root)),
        "ok"
    );
    let composed = h.sup.composed_env(id);
    assert_eq!(&composed.path[..2], [inside.to_owned(), tools.to_owned()]);
    assert_eq!(composed.get("NODE_ENV"), Some("test"));
    assert_eq!(composed.get("HOME"), Some(h.home().to_str().unwrap()));
    let config = std::fs::read_to_string(h.sup.layout.config()).unwrap();
    assert!(
        config.contains("JAVA_HOME")
            && (config.contains(tools) || config.contains(&escaped(tools)))
            && config.contains("NODE_ENV")
    );
    // Another project than the current folder's: the terminal is needed.
    let elsewhere = h.dir.path().to_path_buf();
    let a = keep(&h, "NODE_ENV", Some("other"), Some(id), &elsewhere);
    assert_eq!(h.admin_code(&a), "confirmation-unavailable");
    let (tty, asked) = common::tty(&["repo"]);
    let a = h.admin(
        AdminRequest::EnvKeep {
            name: "NODE_ENV".into(),
            value: Some("other".into()),
            project: Some(id.into()),
            remove: false,
            tty: true,
        },
        Some(&elsewhere),
        &tty,
    );
    assert_eq!(h.admin_code(&a), "ok", "{a:?}");
    assert!(asked.lock().unwrap()[0].iter().any(|l| l.contains("hooks")));
    assert_eq!(h.sup.composed_env(id).get("NODE_ENV"), Some("other"));
    // Removing.
    let a = h.admin_no_tty(
        AdminRequest::EnvKeep {
            name: "NODE_ENV".into(),
            value: None,
            project: Some(id.into()),
            remove: true,
            tty: false,
        },
        Some(&root),
    );
    assert_eq!(h.admin_code(&a), "ok");
    assert_eq!(h.sup.composed_env(id).get("NODE_ENV"), None);
    // The journal names what changed without values or paths.
    let journal = h.journal().join("\n");
    assert!(journal.contains("env.keep") && journal.contains("env.path-add"));
    assert!(!journal.contains(&escaped(tools)) && !journal.contains(tools));
    assert!(!journal.contains("\"test\""));
}

/// A captured `PATH` entry inside an added project is dropped when git's environment is composed.
#[test]
fn a_captured_path_into_a_project_is_dropped() {
    let h = Harness::mine("env-into");
    // A folder of this system's own tools (`/usr/local/bin` on Linux, Git for Windows's on Windows).
    let system_bin = devtabd::sys::folders::DEFAULT_TOOL_PATH[0].to_owned();
    devtabd::state::lock(&h.sup.config).env = Some(devtabd::config::CapturedEnv {
        captured_ms: 1,
        path: vec![
            h.root.join("bin").to_string_lossy().into_owned(),
            system_bin.clone(),
        ],
        vars: std::collections::BTreeMap::new(),
        git: None,
    });
    let composed = h.sup.composed_env(common::PROJECT);
    assert_eq!(composed.path, [system_bin]);
}
