//! S19: children of the supervisor see only file descriptors 0–2 — not its sockets, locks, logs or the pipes of
//! another child. The supervisor marks every descriptor it inherited close-on-exec at start
//! (`sys::close_inherited_on_exec`) and opens its own close-on-exec, so neither the programs it starts nor those the
//! server inside it starts (git, a language server) get them; here a child started as the tests start their server
//! processes (`stdio::child_command`). The supervisor's own children are also swept before exec, against
//! descriptors another thread is making at that moment (`sys::pass_only_standard_descriptors`, tested in
//! `git::run`).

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
use std::io::Read as _;
use std::os::unix::net::{UnixListener, UnixStream};

#[test]
fn a_child_sees_only_stdin_stdout_and_stderr() {
    let dir = std::env::temp_dir().join(format!("devtab-children-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Many descriptors, so that any leaked one would show in the child with its own (high) number.
    let _many: Vec<std::fs::File> = (0..50)
        .map(|i| std::fs::File::create(dir.join(format!("f{i}"))).unwrap())
        .collect();
    // Descriptors of every kind the supervisor holds: listening and connected sockets, files, pipes, a lock.
    let _listener = UnixListener::bind(dir.join("l.sock")).unwrap();
    let _pair = UnixStream::pair().unwrap();
    let _file = std::fs::File::create(dir.join("journal")).unwrap();
    let lock = std::fs::File::create(dir.join("lock")).unwrap();
    lock.try_lock().unwrap();
    let (_r, _w) = std::io::pipe().unwrap();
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
    std::fs::remove_dir_all(&dir).unwrap();
}
