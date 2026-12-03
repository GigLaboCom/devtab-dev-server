//! Windows: whether a start of the program goes on. Its task of the Task Scheduler starts it at sign-in and then every
//! minute while it is not running (the task's repetition, which `IgnoreNew` drops while it runs): after a crash it is
//! back within a minute. The person's Quit must hold all the same, as launchd's and systemd's keep a clean exit: the
//! program writes its own marker `run\menubar-stopped` naming the sign-in, and a start by the task (`--from-task`) in
//! that sign-in ends at once — before GPUI, a window or an icon. Any other start ends that Quit: by hand, or the
//! task after a new sign-in; `devtab menubar on` (a step of `devtab init`) and `devtab start` remove the file before
//! they start the task.
//!
//! Its own marker, not the supervisor's `run\stopped`: `devtab stop` leaves the program running (its menu starts the
//! companion again); the relay starts the companion when a page needs it and removes `stopped`, which must not bring
//! back a program the person quit; and a Quit while the companion is not running writes no `stopped`.
//!
//! The lock `run\menubar.lock`, held while the program runs, keeps the repetition from starting a second program
//! beside one started by hand.

use crate::win32;
use devtab_companion_api::layout::{Layout, stop_mark, stop_mark_names};
use std::fs::{File, OpenOptions, TryLockError};

/// What a start does.
#[derive(Debug)]
pub enum Start {
    /// Goes on, holding the lock (none when the state folder's `run\` is not there yet or the file cannot be made:
    /// as before there was one).
    Run(Option<File>),
    /// Started by the task in a sign-in whose Quit holds: ends at once, saying nothing.
    StaysQuit,
    /// Another program holds the lock: ends at once.
    Running,
}

/// Whether this start goes on; `from_task`: the task started it (`--from-task`, its argument).
pub fn start(layout: &Layout, from_task: bool) -> Start {
    let marker = layout.menu_bar_stop_marker();
    if let Ok(text) = std::fs::read_to_string(&marker) {
        if from_task && win32::sign_in().is_some_and(|now| stop_mark_names(&text, now)) {
            return Start::StaysQuit;
        }
        let _ = std::fs::remove_file(&marker);
    }
    // The supervisor makes `run\` private; the program does not make it.
    if !layout.run().is_dir() {
        return Start::Run(None);
    }
    let Ok(file) = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(layout.menu_bar_lock())
    else {
        return Start::Run(None);
    };
    match file.try_lock() {
        Ok(()) => Start::Run(Some(file)),
        Err(TryLockError::WouldBlock) => Start::Running,
        Err(TryLockError::Error(_)) => Start::Run(None),
    }
}

/// The person chose Quit: the task's starts in this sign-in end at once ([`start`]).
pub fn note_quit(layout: &Layout) {
    if let Some(now) = win32::sign_in() {
        let _ = std::fs::write(layout.menu_bar_stop_marker(), stop_mark(now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quit_holds_a_start_by_the_task_in_its_sign_in_only_and_one_program_runs() {
        let home = std::env::temp_dir().join(format!("dtmb-startup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let layout = Layout::for_home(&home);
        // No state folder yet: goes on, without a lock, and makes nothing.
        assert!(matches!(start(&layout, true), Start::Run(None)));
        assert!(!layout.root.exists());
        std::fs::create_dir_all(layout.run()).unwrap();
        note_quit(&layout);
        let marker = layout.menu_bar_stop_marker();
        assert!(marker.is_file());
        // The task's start in this sign-in: ends at once, the Quit still holds.
        assert!(matches!(start(&layout, true), Start::StaysQuit));
        assert!(marker.is_file());
        // A Quit of another sign-in, or of another start of the system: over.
        let (session, boot) = win32::sign_in().unwrap();
        for other in [(session + 1, boot), (session, boot + 3600)] {
            std::fs::write(&marker, stop_mark(other)).unwrap();
            let Start::Run(Some(lock)) = start(&layout, true) else {
                panic!("a Quit of another sign-in holds");
            };
            assert!(!marker.exists());
            drop(lock);
        }
        // A start by hand ends this sign-in's Quit, and holds the lock: the task's start meanwhile ends at once.
        note_quit(&layout);
        let Start::Run(Some(lock)) = start(&layout, false) else {
            panic!("a start by hand does not go on");
        };
        assert!(!marker.exists());
        assert!(matches!(start(&layout, true), Start::Running));
        assert!(matches!(start(&layout, false), Start::Running));
        drop(lock);
        assert!(matches!(start(&layout, true), Start::Run(Some(_))));
        std::fs::remove_dir_all(&home).unwrap();
    }
}
