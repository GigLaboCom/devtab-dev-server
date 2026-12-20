//! The limits of an update's helper on every system (`devtab_cli::update`): one question to the supervisor
//! (`ask_within`) has one limit for all of it — none there, one that takes the connection and says nothing, one whose
//! answer comes byte by byte and never ends — and a program that does not end is ended (`status_within`). The question
//! is one test in a process of its own: the socket is bound and reached by its name inside its folder, through the
//! process's current folder.

#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use std::io::{self, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use devtab_cli::update::{ask_within, status_within};
use devtab_companion_api::layout::{ADMIN_SOCKET, Layout};
use devtab_companion_api::platform::net::UnixListener;
use devtab_update::install::apply::{Asked, Clock, SystemClock};
use devtab_update::testing::install::ManualClock;

/// Any limit does: what is asked here never answers.
const LIMIT_MS: u64 = 300;

#[test]
fn a_question_ends_at_its_limit_whatever_the_other_side_does() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.state/test-tmp")
        .join(format!("ask-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let layout = Layout::for_home(&dir.canonicalize().unwrap());
    std::fs::create_dir_all(layout.run()).unwrap();
    let here = std::env::current_dir().unwrap();
    let clock = SystemClock::new();
    let ask = || ask_within(&layout, &clock, LIMIT_MS);

    assert_eq!(ask(), Asked::Nobody);

    std::env::set_current_dir(layout.run()).unwrap();
    let listener = UnixListener::bind(ADMIN_SOCKET).unwrap();
    std::env::set_current_dir(&here).unwrap();
    // Nothing accepts it: the system alone takes the connection and the question.
    assert_eq!(ask(), Asked::Silent);

    let (_silent, _) = listener.accept().unwrap();
    std::thread::spawn(move || {
        let (mut dripping, _) = listener.accept().unwrap();
        // An answer of 1 MiB, announced and begun; each byte comes well within the limit.
        dripping.write_all(&(1u32 << 20).to_ne_bytes()).unwrap();
        while dripping.write_all(b" ").is_ok() {
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    assert_eq!(ask(), Asked::Silent);

    std::env::set_current_dir(&here).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A clock on which no time passes.
struct Still;

impl Clock for Still {
    fn now_ms(&self) -> u64 {
        0
    }

    fn pause(&self, _: u64) {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `sort` reads all of its input before it says anything, on every system: with an input that stays open it never
/// ends by itself. Red by a wait without a limit.
#[test]
fn a_program_that_does_not_end_is_ended_at_the_limit() {
    let clock = ManualClock::new(0);
    let mut sort = Command::new("sort");
    sort.stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let error = status_within(&mut sort, &clock, 120_000).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert_eq!(
        error.to_string(),
        "did not end in 120 seconds and was ended"
    );
    assert_eq!(clock.paused.get(), 120_000);

    // One that ends in time is told by its own status.
    sort.stdin(Stdio::null());
    assert!(status_within(&mut sort, &Still, 1).unwrap().success());
    let missing = status_within(&mut Command::new("devtab-no-such-program"), &Still, 1);
    assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::NotFound);
}
