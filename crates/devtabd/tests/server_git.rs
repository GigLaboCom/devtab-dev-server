//! D52, S19: the git the server inside the process starts, in both ways of `[server] git` — through `devtab-git`
//! (the default) it sees descriptors 0–2 only; directly it sees a descriptor that was not close-on-exec, which shows
//! that this test catches exactly that.
//!
//! The server keeps its git for the whole process (`OPENIDEA_GIT` is read once), and one server runs per process, so
//! each way runs in a process of its own: this test's `main` starts itself again through `/bin/sh`, which holds a
//! pipe on descriptor 7 without close-on-exec — as a pipe another thread of `devtabd` has just made is for a moment
//! on macOS. That process makes its environment the server's as `devtabd` does (with `OPENIDEA_GIT` naming
//! `devtab-git`, a link to the built `devtab`, or without it), starts the server inside itself and asks for a file's
//! log and the status. The server's `PATH` starts with a folder holding a stand-in `git`, which writes down the
//! descriptors it has and runs the real git: found there by the server itself (directly) or by `devtab-git`.
//!
//! With `DEVTAB_TIME_SERVER_GIT=<runs>` it also times `vcs_log` and `vcs_status` in both ways, with the server's
//! own `PATH` and the real git (no stand-in), and prints the medians.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // test code

mod common;

use devtab_companion_api::layout::Layout;
use devtab_companion_api::methods::ServerRunState;
use devtab_server_client::setup::SERVER_PATH;
use devtab_server_client::{AbsPath, Command, Window};
use devtabd::clock::{Clock, SystemClock};
use devtabd::journal::DebugLog;
use devtabd::server::{ServerApi, ServerManager};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The descriptor the parent's shell holds open, without close-on-exec, in the child.
const HELD: &str = "7";

const WAYS: [&str; 2] = ["devtab-git", "direct"];

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("child") => child(&args[2], Path::new(&args[3]), false),
        Some("time") => child(&args[2], Path::new(&args[3]), true),
        _ => parent(),
    }
}

/// This test's program again, through `/bin/sh` with the write end of a pipe on [`HELD`] (its standard output
/// moved there): the pipe's end is reached only when every holder closed it.
fn again(role: &str, way: &str, dir: &Path) -> std::process::Output {
    let me = std::env::current_exe().unwrap();
    let out = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("exec {HELD}>&1 1>&2; exec \"$0\" \"$@\""))
        .arg(&me)
        .args([role, way])
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()
        .unwrap();
    assert!(out.status.success(), "the {role} for {way} failed");
    out
}

fn parent() {
    let dir = common::TempDir::new("server-git");
    common::fixture(&dir.path().join("fx"));
    // The stand-in git: the descriptors it has (`ls` adds the two it reads `/dev/fd` with: 3 and 4), then the real git.
    let stand_in = dir.path().join("stand-in");
    std::fs::create_dir_all(&stand_in).unwrap();
    std::fs::write(
        stand_in.join("git"),
        format!(
            "#!/bin/sh\nls /dev/fd > '{}'/seen-$$\nexec /usr/bin/git \"$@\"\n",
            dir.path().display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(
        stand_in.join("git"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    // Built next to devtabd: `devtab`, and its link `devtab-git`.
    let devtab_git = common::devtab_git();

    let mut seen = Vec::new();
    for way in WAYS {
        clear_seen(dir.path());
        again("child", way, dir.path());
        let fds: BTreeSet<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("seen-"))
            .flat_map(|e| {
                std::fs::read_to_string(e.path())
                    .unwrap()
                    .lines()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .collect();
        assert!(!fds.is_empty(), "{way}: the server ran no git");
        seen.push((way, fds));
    }
    let (_, through) = &seen[0];
    let (_, direct) = &seen[1];
    assert!(
        direct.contains(HELD),
        "directly, git gets the descriptor that was not close-on-exec: {direct:?}"
    );
    assert!(
        !through.contains(HELD)
            && through
                .iter()
                .all(|fd| fd.parse::<u32>().is_ok_and(|n| n <= 4)),
        "through devtab-git, git gets 0–2 (and the two `ls` opens): {through:?}"
    );
    println!(
        "server_git: through {} git saw {through:?}, directly {direct:?}",
        devtab_git.display()
    );

    if std::env::var_os("DEVTAB_TIME_SERVER_GIT").is_some() {
        for way in WAYS {
            again("time", way, dir.path());
        }
    }
}

fn clear_seen(dir: &Path) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.file_name().to_string_lossy().starts_with("seen-") {
            std::fs::remove_file(e.path()).unwrap();
        }
    }
}

/// One way, in a process of its own: the server's environment, the server inside, a log and the status (or, to
/// time them, many of each).
fn child(way: &str, dir: &Path, time: bool) {
    assert!(
        Path::new("/dev/fd").join(HELD).exists(),
        "the shell did not leave descriptor {HELD} open"
    );
    let root = dir.join("fx/repo");
    let home = dir.join(format!("home-{way}-{}", if time { "time" } else { "seen" }));
    std::fs::create_dir_all(&home).unwrap();
    let layout = Layout::for_home(&home);
    devtabd::dirs::prepare(&layout).unwrap();
    let git: Option<PathBuf> = (way == "devtab-git").then(common::devtab_git);

    assert!(devtabd::adopt_server_environment(&layout, git.as_deref()));
    if !time {
        // The stand-in first on the server's `PATH`, the rest as `devtabd` sets it.
        let mut vars = devtabd::server_env(&layout, git.as_deref()).vars();
        vars[0].1 = format!("{}:{SERVER_PATH}", dir.join("stand-in").display());
        assert!(devtabd::sys::replace_environment(&vars));
    }

    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let log = Arc::new(DebugLog::new(&layout.logs(), clock, false));
    let manager = ServerManager::new(
        devtabd::server::in_process(layout.server_home()),
        log,
        Arc::new(|_, _| {}),
    );
    manager.start();
    let deadline = Instant::now() + Duration::from_secs(60);
    while manager.status().state != ServerRunState::Running {
        assert!(Instant::now() < deadline, "{:?}", manager.status());
        std::thread::sleep(Duration::from_millis(20));
    }
    let w = Window::for_project("p_abcdefgh23").unwrap();
    let invoke = |c: &Command| manager.invoke(&w, c).unwrap();
    invoke(&Command::OpenProject {
        path: AbsPath::new(&root).unwrap(),
    });
    let log_of = Command::VcsLog {
        repo: AbsPath::new(&root).unwrap(),
        path: AbsPath::new(root.join("src/app.txt")).unwrap(),
        limit: 5,
    };
    let entries = invoke(&log_of);
    assert!(
        entries.as_array().is_some_and(|a| !a.is_empty()),
        "{entries}"
    );
    invoke(&Command::VcsStatus);
    if time {
        // The process's environment is the server's now; what it was started with is kept apart.
        let runs: usize = devtabd::env::inherited::var("DEVTAB_TIME_SERVER_GIT")
            .unwrap()
            .parse()
            .unwrap();
        for (name, command) in [("vcs_log", &log_of), ("vcs_status", &Command::VcsStatus)] {
            let mut ms: Vec<f64> = (0..runs)
                .map(|_| {
                    let started = Instant::now();
                    invoke(command);
                    started.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            ms.sort_by(f64::total_cmp);
            eprintln!(
                "server_git: {way:<10} {name:<10} median {:6.2} ms, min {:6.2} ms over {runs} runs",
                ms[ms.len() / 2],
                ms[0]
            );
        }
    }
    manager.stop();
}
