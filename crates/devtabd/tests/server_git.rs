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
//!
//! Windows has handles, not descriptors: a child gets every handle marked inheritable, and keeps it marked. The
//! child is started directly and first clears the mark of every handle, as `devtabd` does; the standard library
//! never makes an inheritable handle, so no control can leave one on purpose, and the check is that every git the
//! child starts holds only its standard handles. The stand-in git is this program copied as `git.exe`: it writes
//! down the handles it holds marked inheritable (`devtab_fds::inheritable_handles`) and its arguments, and runs the
//! real git.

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
use devtabd::server::{ServerApi, ServerManager};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The descriptor the parent's shell holds open, without close-on-exec, in the child.
#[cfg_attr(windows, allow(dead_code))] // the shell of unix only
const HELD: &str = "7";

const WAYS: [&str; 2] = ["devtab-git", "direct"];

fn main() {
    #[cfg(windows)]
    if std::env::current_exe().is_ok_and(|me| me.file_stem().is_some_and(|stem| stem == "git")) {
        return stand_in_git();
    }
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("child") => child(&args[2], Path::new(&args[3]), false),
        Some("time") => child(&args[2], Path::new(&args[3]), true),
        _ => parent(),
    }
}

/// Windows: the stand-in git (this program as `stand-in\\git.exe`): writes down in `seen-<pid>` of the test's folder
/// the handles it holds marked inheritable — `standard` or `other` — then runs the real git with its arguments and
/// standard streams, and ends with git's code.
#[cfg(windows)]
fn stand_in_git() {
    use std::fmt::Write as _;
    let me = std::env::current_exe().unwrap();
    let dir = me.parent().and_then(Path::parent).unwrap();
    let mut seen = String::new();
    for h in devtab_fds::inheritable_handles() {
        let which = if h.standard { "standard" } else { "other" };
        let _ = writeln!(seen, "{which} {} {}", h.value, h.kind);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::fs::write(
        dir.join(format!("seen-{}", std::process::id())),
        format!("args {}\n{seen}", args.join(" ")),
    )
    .unwrap();
    let status = std::process::Command::new(devtabd::sys::folders::DEFAULT_GIT)
        .args(std::env::args_os().skip(1))
        .status()
        .unwrap();
    std::process::exit(status.code().unwrap_or(1));
}

/// This test's program again, through `/bin/sh` with the write end of a pipe on [`HELD`] (its standard output
/// moved there): the pipe's end is reached only when every holder closed it. Windows: started directly, its
/// standard output a pipe.
fn again(role: &str, way: &str, dir: &Path) -> std::process::Output {
    #[cfg(windows)]
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([role, way])
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()
        .unwrap();
    #[cfg(unix)]
    let out = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("exec {HELD}>&1 1>&2; exec \"$0\" \"$@\""))
        .arg(std::env::current_exe().unwrap())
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
    #[cfg(unix)]
    {
        std::fs::write(
            stand_in.join("git"),
            format!(
                "#!/bin/sh\nls /dev/fd > '{}'/seen-$$\nexec /usr/bin/git \"$@\"\n",
                dir.path().display()
            ),
        )
        .unwrap();
        common::set_mode(stand_in.join("git"), 0o755);
    }
    #[cfg(windows)]
    std::fs::copy(std::env::current_exe().unwrap(), stand_in.join("git.exe")).unwrap();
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
    #[cfg(unix)]
    {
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
    }
    // Windows: no way of the child leaves a handle inheritable on purpose (the standard library never makes one),
    // so there is no control; every git started in either way — the server's, the git that the server's git library
    // starts itself to find git's own configuration, and the companion's own — holds only its standard handles.
    #[cfg(windows)]
    for (way, seen) in [("through devtab-git", through), ("directly", direct)] {
        assert!(
            !seen.iter().any(|l| l.starts_with("other "))
                && seen.iter().any(|l| l.starts_with("standard ")),
            "{way}, git gets only its standard handles: {seen:?}"
        );
    }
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
    #[cfg(unix)]
    assert!(
        Path::new("/dev/fd").join(HELD).exists(),
        "the shell did not leave descriptor {HELD} open"
    );
    // Windows: what `devtabd` does first (no handle inherited from the test's runner is passed on), as the
    // control below cannot make a handle inheritable on purpose.
    #[cfg(windows)]
    devtabd::sys::close_inherited_on_exec();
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
        vars[0].1 = format!(
            "{}{}{SERVER_PATH}",
            dir.join("stand-in").display(),
            devtabd::sys::PATH_SEPARATOR
        );
        assert!(devtabd::sys::replace_environment(&vars));
    }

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
    let invoke = |c: &Command| manager.invoke(&w, c).unwrap();
    invoke(&Command::OpenProject {
        path: AbsPath::new(&root).unwrap(),
    });
    let log_of = Command::VcsLog {
        repo: AbsPath::new(&root).unwrap(),
        query: devtab_server_client::commands::LogQuery::file(
            AbsPath::new(root.join("src/app.txt")).unwrap(),
            5,
        ),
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
