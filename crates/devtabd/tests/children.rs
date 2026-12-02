//! S19: children of the supervisor see only file descriptors 0–2 — not its sockets, locks, logs or the pipes of
//! another child. The supervisor marks every descriptor it inherited close-on-exec at start
//! (`sys::close_inherited_on_exec`) and opens its own close-on-exec, so neither the programs it starts nor those the
//! server inside it starts (git, a language server) get them; here a child started as the tests start their server
//! processes (`stdio::child_command`). The supervisor's own children are also swept before exec, against
//! descriptors another thread is making at that moment (`sys::pass_only_standard_descriptors`, tested in
//! `git::run`). Windows has handles, not descriptors: a child gets every handle marked inheritable, and keeps it
//! marked so; the supervisor clears the mark of every handle it inherited (`sys::close_inherited_on_exec`), and the
//! child there lists the handles it holds marked inheritable (`devtab_fds::inheritable_handles`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::unnecessary_wraps,
    clippy::match_same_arms
)] // test code

use devtab_server_client::stdio::child_command;
use devtabd::sys::{UnixListener, UnixStream};
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// The test's folder in the temporary folder (a socket's path must be short), removed when dropped — after a failure
/// too.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("devtab-children-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Descriptors of every kind the supervisor holds: many files (any leaked one would show in the child with its
/// own, high, number), listening and connected sockets, a journal, a lock, a pipe.
struct Held {
    _many: Vec<std::fs::File>,
    _listener: UnixListener,
    _pair: (UnixStream, UnixStream),
    _file: std::fs::File,
    _lock: std::fs::File,
    _pipe: (std::io::PipeReader, std::io::PipeWriter),
}

fn hold(dir: &Path) -> Held {
    let lock = std::fs::File::create(dir.join("lock")).unwrap();
    lock.try_lock().unwrap();
    Held {
        _many: (0..50)
            .map(|i| std::fs::File::create(dir.join(format!("f{i}"))).unwrap())
            .collect(),
        _listener: UnixListener::bind(dir.join("l.sock")).unwrap(),
        _pair: UnixStream::pair().unwrap(),
        _file: std::fs::File::create(dir.join("journal")).unwrap(),
        _lock: lock,
        _pipe: std::io::pipe().unwrap(),
    }
}

#[test]
#[cfg(unix)] // `/dev/fd`; Windows: `a_child_inherits_only_its_standard_handles`
fn a_child_sees_only_stdin_stdout_and_stderr() {
    let guard = Dir::new();
    let dir = &guard.0;
    let held = hold(dir);
    let stderr = std::fs::File::create(dir.join("stderr")).unwrap();
    // What devtabd does first: descriptors it inherited (here, from the test runner) are not passed on.
    devtabd::sys::close_inherited_on_exec();
    // `ls` lists the descriptors it has: 0–2 and the one or two it opens itself to read the folder. An inherited
    // descriptor keeps its number (above 50 here) across exec.
    let mut child = child_command(
        std::path::Path::new("/bin/ls"),
        &[("PATH", "/usr/bin:/bin".to_owned())],
        stderr,
    )
    .arg("/dev/fd/")
    .spawn()
    .unwrap();
    drop(child.stdin.take());
    let mut out = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    assert!(child.wait().unwrap().success());
    let fds: Vec<u32> = out.split_whitespace().map(|f| f.parse().unwrap()).collect();
    assert!(fds.starts_with(&[0, 1, 2]), "{out}");
    assert!(
        fds.iter().all(|&f| f <= 4),
        "the child inherited descriptors: {fds:?}"
    );
    drop(held);
}

/// Where the child of [`a_child_inherits_only_its_standard_handles`] writes the handles it holds marked inheritable.
#[cfg(windows)]
const PROBE: &str = "DEVTAB_TEST_HANDLES_PROBE";

/// Windows: a child started as the tests start their server processes holds marked inheritable only its standard
/// input, output and error — the three it was given, which the probe must see (else it would see nothing at all).
/// The child is this test program again, running only [`the_child_lists_the_handles_it_inherited`].
#[test]
#[cfg(windows)]
fn a_child_inherits_only_its_standard_handles() {
    let guard = Dir::new();
    let dir = &guard.0;
    let held = hold(dir);
    let stderr = std::fs::File::create(dir.join("stderr")).unwrap();
    devtabd::sys::close_inherited_on_exec();
    let listed = dir.join("handles");
    let mut child = child_command(
        &std::env::current_exe().unwrap(),
        &[
            (PROBE, listed.to_string_lossy().into_owned()),
            (
                "SystemRoot",
                std::env::var("SystemRoot").unwrap_or_default(),
            ),
        ],
        stderr,
    )
    .args([
        "--exact",
        "the_child_lists_the_handles_it_inherited",
        "--test-threads=1",
        "--quiet",
    ])
    .spawn()
    .unwrap();
    drop(child.stdin.take());
    let mut out = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    assert!(child.wait().unwrap().success(), "{out}");
    let listed = std::fs::read_to_string(&listed).unwrap();
    let (standard, other): (Vec<&str>, Vec<&str>) =
        listed.lines().partition(|l| l.starts_with("standard "));
    assert_eq!(standard.len(), 3, "{listed}");
    assert!(other.is_empty(), "the child inherited handles: {listed}");
    drop(held);
}

/// The child of [`a_child_inherits_only_its_standard_handles`]: writes where [`PROBE`] says the handles it holds
/// marked inheritable. Run by the test runner itself (no [`PROBE`]), it does nothing.
#[test]
#[cfg(windows)]
fn the_child_lists_the_handles_it_inherited() {
    use std::fmt::Write as _;
    let Some(listed) = std::env::var_os(PROBE) else {
        return;
    };
    let mut text = String::new();
    for h in devtab_fds::inheritable_handles() {
        let which = if h.standard { "standard" } else { "other" };
        let _ = writeln!(text, "{which} {} {}", h.value, h.kind);
    }
    std::fs::write(listed, text).unwrap();
}
