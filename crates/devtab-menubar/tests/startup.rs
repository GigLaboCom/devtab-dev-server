//! Windows: the program started as its task starts it (`--from-task`) ends at once, before it draws anything, while
//! the person's Quit of this sign-in holds or another program runs; a start by hand ends that Quit. The program runs
//! with `HOME` in a temporary folder; every case here ends before GPUI, so nothing is drawn. `--quit` is not run: it
//! would ask the person's own tray program on this desktop to quit.

#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use devtab_companion_api::layout::Layout;
use std::fs::OpenOptions;
use std::path::Path;
use std::process::{Command, ExitStatus};
use std::time::{Duration, Instant};

/// Runs the program with `args` for the home folder `home`; panics when it has not ended long after it should have
/// (it would be running GPUI: the case failed), and ends it then.
fn program(home: &Path, args: &[&str]) -> ExitStatus {
    let mut child = Command::new(env!("CARGO_BIN_EXE_devtab-menubar"))
        .args(args)
        .env("HOME", home)
        .spawn()
        .unwrap();
    // Only against a hang: a case here ends before anything is drawn.
    let until = Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() > until {
            let _ = child.kill();
            panic!("devtab-menubar {args:?} did not end: it went on to draw");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_start_by_the_task_ends_at_once_while_the_quit_holds_or_another_program_runs() {
    let home = std::env::temp_dir().join(format!("dtmb-start-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let layout = Layout::for_home(&home);
    std::fs::create_dir_all(layout.run()).unwrap();
    // The person's Quit in this sign-in (the program runs in the test's own logon session).
    devtab_menubar::startup::note_quit(&layout);
    let marker = layout.menu_bar_stop_marker();
    assert!(program(&home, &["--from-task"]).success());
    // Ended before anything else: the Quit still holds, no lock was taken.
    assert!(marker.is_file());
    assert!(!layout.menu_bar_lock().exists());
    // Another program runs (here: the test holds its lock). A start by hand ends the Quit, then ends at once.
    let lock = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(layout.menu_bar_lock())
        .unwrap();
    lock.try_lock().unwrap();
    assert!(program(&home, &[]).success());
    assert!(!marker.exists());
    // The task's start beside it ends at once too.
    assert!(program(&home, &["--from-task"]).success());
    drop(lock);
    // An argument it does not know: the usage, exit code 2.
    assert_eq!(program(&home, &["--nope"]).code(), Some(2));
    // What `devtab menubar on` asks before it registers the task (`windows::menu_bar_knows_task_keys`): the task's keys
    // before `--help` are known, so the usage and 0; nothing runs, and no log is made.
    let log = layout.menu_bar_stderr_log();
    let _ = std::fs::remove_file(&log);
    assert!(program(&home, &["--from-task", "--quit", "--help"]).success());
    assert!(!log.exists());
    std::fs::remove_dir_all(&home).unwrap();
}
