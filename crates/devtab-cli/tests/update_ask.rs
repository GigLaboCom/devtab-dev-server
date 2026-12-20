//! The helper's question to the supervisor (`devtab_cli::update::ask_within`) has one limit for all of it, on every
//! system: none there, one that takes the connection and says nothing, one whose answer comes byte by byte and never
//! ends. One test in a process of its own: the socket is bound and reached by its name inside its folder, through the
//! process's current folder.

#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use std::io::Write as _;
use std::path::Path;
use std::time::Duration;

use devtab_cli::update::ask_within;
use devtab_companion_api::layout::{ADMIN_SOCKET, Layout};
use devtab_companion_api::platform::net::UnixListener;
use devtab_update::install::apply::Asked;

/// Any limit does: what is asked here never answers.
const LIMIT: Duration = Duration::from_millis(300);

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

    assert_eq!(ask_within(&layout, LIMIT), Asked::Nobody);

    std::env::set_current_dir(layout.run()).unwrap();
    let listener = UnixListener::bind(ADMIN_SOCKET).unwrap();
    std::env::set_current_dir(&here).unwrap();
    // Nothing accepts it: the system alone takes the connection and the question.
    assert_eq!(ask_within(&layout, LIMIT), Asked::Silent);

    let (_silent, _) = listener.accept().unwrap();
    std::thread::spawn(move || {
        let (mut dripping, _) = listener.accept().unwrap();
        // An answer of 1 MiB, announced and begun; each byte comes well within the limit.
        dripping.write_all(&(1u32 << 20).to_ne_bytes()).unwrap();
        while dripping.write_all(b" ").is_ok() {
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    assert_eq!(ask_within(&layout, LIMIT), Asked::Silent);

    std::env::set_current_dir(&here).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
