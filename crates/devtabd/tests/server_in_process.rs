//! The server inside the process, as `devtabd` runs it (D51), in a test process of its own with its own `main` (no
//! test harness: no other thread runs when the environment is replaced, and one server per process):
//!
//! - `adopt_server_environment` makes the process's environment exactly the server's (and the system's own variables,
//!   `sys::SYSTEM_VARIABLES`), while what the supervisor reads of its own environment (`env::inherited`: its git's
//!   `USER`, `SHELL`, `SSH_AUTH_SOCK`, …) stays as it was;
//! - a program the server starts sees what it saw from a separate server process: the same variables and the same
//!   descriptors as from `devtab-server-stdio` started with the same environment — not the test runner's variables;
//! - the server's counters start with this process: its first document is number 1.
//!
//! The program is git: `OPENIDEA_GIT` (read once by the server's library) names a stand-in that writes down its
//! environment and its descriptors, then runs the real git. It is the one variable added for this test, to both
//! servers alike.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // test code

mod common;

use devtab_companion_api::layout::Layout;
use devtab_companion_api::methods::ServerRunState;
use devtab_server_client::handshake::handshake;
use devtab_server_client::pin::Pin;
use devtab_server_client::rpc::Client;
use devtab_server_client::stdio::child_command;
use devtab_server_client::{AbsPath, Command, Window};
use devtabd::server::{ServerApi, ServerManager};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What the stand-in git saw over every run: `NAME=value` lines and descriptor numbers.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    env: BTreeSet<String>,
    fds: BTreeSet<String>,
}

fn seen(dir: &Path) -> Seen {
    let mut env = BTreeSet::new();
    let mut fds = BTreeSet::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let text = std::fs::read_to_string(entry.path()).unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        let into = if Path::new(&name).extension().is_some_and(|e| e == "env") {
            &mut env
        } else {
            &mut fds
        };
        into.extend(text.lines().map(str::to_owned));
    }
    assert!(!env.is_empty(), "the stand-in git never ran");
    Seen { env, fds }
}

fn clear(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
}

/// Opens the project, asks for its status and a file's log (git runs) and opens a document; returns the document's
/// number.
fn exercise(invoke: &dyn Fn(&Command) -> serde_json::Value, root: &Path) -> u64 {
    invoke(&Command::OpenProject {
        path: AbsPath::new(root).unwrap(),
    });
    invoke(&Command::VcsStatus);
    invoke(&Command::VcsLog {
        repo: AbsPath::new(root).unwrap(),
        query: devtab_server_client::commands::LogQuery::file(
            AbsPath::new(root.join("src/app.txt")).unwrap(),
            5,
        ),
    });
    let doc = invoke(&Command::DocOpen {
        path: AbsPath::new(root.join("docs/readme.md")).unwrap(),
    });
    doc["id"].as_u64().unwrap()
}

fn main() {
    // As `devtabd::run` does first: what this process inherited (a CI runner leaves descriptors such as 131-146
    // open without close-on-exec) is not passed on to either server's children.
    devtabd::sys::close_inherited_on_exec();
    let dir = common::TempDir::new("in-process");
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let layout = Layout::for_home(&home);
    devtabd::dirs::prepare(&layout).unwrap();
    let root = common::fixture(&dir.path().join("fx"));

    // The test runner's environment has variables the server's has not: cargo sets them for every test.
    let started_with: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR");
    assert!(manifest_dir.is_some());
    let git_base = devtabd::env::compose::Base::from_process(&home);

    assert!(devtabd::adopt_server_environment(&layout, None));
    // The system's own variables stay as they were (`sys::SYSTEM_VARIABLES`); everything else is the server's.
    // Windows' names have no case, and a shell may have changed it (Git Bash gives `SYSTEMROOT`).
    let same = |a: &str, b: &str| {
        if cfg!(windows) {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    let system = |k: &str| devtabd::sys::SYSTEM_VARIABLES.iter().any(|s| same(s, k));
    for name in devtabd::sys::SYSTEM_VARIABLES {
        assert_eq!(
            std::env::var_os(name),
            started_with
                .iter()
                .find(|(k, _)| k.to_str().is_some_and(|k| same(k, name)))
                .map(|(_, v)| v.clone())
        );
    }
    let mut now: Vec<(String, String)> = std::env::vars().filter(|(k, _)| !system(k)).collect();
    now.sort();
    let mut want: Vec<(String, String)> = devtabd::server_env(&layout, None)
        .vars()
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
    want.sort();
    assert_eq!(now, want, "the process's environment is the server's");
    assert_eq!(
        devtabd::env::compose::Base::from_process(&home),
        git_base,
        "the supervisor's own git takes the same variables as before"
    );
    assert_eq!(
        devtabd::env::inherited::var_os("CARGO_MANIFEST_DIR"),
        manifest_dir
    );
    assert_eq!(devtabd::env::inherited::vars(), started_with);

    // The stand-in git, and the environment with it.
    let marks = dir.path().join("seen");
    clear(&marks);
    #[cfg(unix)]
    let git = dir.path().join("git");
    #[cfg(unix)]
    std::fs::write(
        &git,
        format!(
            "#!/bin/sh\nout='{}'/$$\n/usr/bin/env > \"$out.env\"\nls /dev/fd > \"$out.fd\"\nexec /usr/bin/git \"$@\"\n",
            marks.display()
        ),
    )
    .unwrap();
    // Windows: the stand-in is a batch file (what Windows starts without a shell of unix); it writes the
    // environment down (`set`), has no list of descriptors to write (an empty one: Windows passes handles, not
    // numbered descriptors), then runs Git for Windows with the same arguments.
    #[cfg(windows)]
    let git = dir.path().join("git.cmd");
    #[cfg(windows)]
    std::fs::write(
        &git,
        format!(
            "@echo off\r\nset > \"{marks}\\%RANDOM%%RANDOM%.env\"\r\ntype nul > \"{marks}\\%RANDOM%%RANDOM%.fd\"\r\n\"{git}\" %*\r\n",
            marks = marks.display(),
            git = devtabd::sys::folders::DEFAULT_GIT,
        ),
    )
    .unwrap();
    common::set_mode(&git, 0o755);
    let mut vars = devtabd::server_env(&layout, None).vars();
    vars.push(("OPENIDEA_GIT", git.to_string_lossy().into_owned()));
    assert!(devtabd::sys::replace_environment(&vars));

    // Inside: the server as `devtabd` starts it.
    let manager = ServerManager::new(
        devtabd::server::in_process(
            layout.server_home(),
            devtab_server_client::setup::NewLineEnds::Lf,
            devtab_server_client::setup::ServerKeep::default(),
            Arc::new(devtabd::clock::SystemClock),
        ),
        Arc::new(|_, _| {}),
    );
    manager.start();
    let deadline = Instant::now() + common::PATIENCE;
    while manager.status().state != ServerRunState::Running {
        assert!(Instant::now() < deadline, "{:?}", manager.status());
        std::thread::sleep(Duration::from_millis(20));
    }
    let w = Window::for_project("p_abcdefgh23").unwrap();
    let first_doc = exercise(&|c| manager.invoke(&w, c).unwrap(), &root);
    assert_eq!(first_doc, 1, "the server's first document in this process");
    manager.stop();
    let inside = seen(&marks);

    // A separate server process with the same environment, as the companion ran it before.
    clear(&marks);
    let stderr = std::fs::File::create(dir.path().join("outside.log")).unwrap();
    // Windows: the system's own variables (`sys::SYSTEM_VARIABLES`) are what every process of the account starts
    // with, and the supervisor keeps them; the separate process gets them as Windows would give them.
    #[cfg(windows)]
    let vars: Vec<(&str, String)> = vars
        .iter()
        .cloned()
        .chain(
            std::env::vars()
                .filter(|(k, _)| system(k))
                .map(|(k, v)| (&*k.leak(), v)),
        )
        .collect();
    let mut child = child_command(&common::test_server(), &vars, stderr)
        .arg("--stdio")
        .spawn()
        .unwrap();
    let client = Client::start(
        child.stdout.take().unwrap(),
        child.stdin.take().unwrap(),
        Box::new(|_, _| {}),
        Box::new(|| {}),
    );
    handshake(&client, &Pin::pinned()).unwrap();
    exercise(&|c| client.invoke(&w, c, common::PATIENCE).unwrap(), &root);
    client.close_input();
    assert!(child.wait().unwrap().success());
    let outside = seen(&marks);

    assert_eq!(
        inside, outside,
        "a program the server starts sees the same inside devtabd as from a server process"
    );
    assert!(
        !inside
            .env
            .iter()
            .any(|l| l.starts_with("CARGO_MANIFEST_DIR=")),
        "the test runner's environment reached the server's child"
    );
    // git gets its own `LANG` and `LC_ALL` from the library; the rest of the server's set reaches it as it is.
    for (k, v) in vars.iter().filter(|(k, _)| *k != "LANG") {
        assert!(inside.env.contains(&format!("{k}={v}")), "{k} is missing");
    }
    assert!(
        inside
            .fds
            .iter()
            .all(|fd| fd.parse::<u32>().is_ok_and(|n| n <= 4)),
        "descriptors beyond the child's own: {:?}",
        inside.fds
    );
    println!(
        "server_in_process: ok — the server's child saw {} variables and descriptors {:?}, the same as from a \
         server process",
        inside.env.len(),
        inside.fds
    );
}
