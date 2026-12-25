//! The relay as Chrome starts it, with no supervisor running: it asks launchd to start the agent (S15: it never
//! starts `devtabd` itself), at most once in 10 seconds (of a test clock: `DEVTAB_TEST_CLOCK`), waits, and tells the
//! page `not-running` before it exits.
//! A wrong origin (in Firefox a wrong id) is refused before anything else. `launchctl` is a stand-in that records its
//! arguments (debug
//! builds only take `DEVTAB_LAUNCHCTL`).

// Unix only for now: the stand-in service manager is a shell script.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use devtab_companion_api::envelope::ServerFrame;
use devtab_companion_api::errors::ErrorCode;
use devtab_companion_api::frames::read_frame;
use devtab_companion_api::test_clock;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const ORIGIN: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";

fn scratch(label: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.state/test-tmp")
        .join(format!("relay-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let state = dir
        .join("home")
        .join(devtab_companion_api::platform::STATE_IN_HOME);
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("host.toml"),
        format!("allowed_origins = [\"{ORIGIN}\"]\n"),
    )
    .unwrap();
    let launchctl = dir.join("launchctl");
    std::fs::write(
        &launchctl,
        format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\n",
            dir.join("calls").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&launchctl, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir.canonicalize().unwrap()
}

fn relay(dir: &Path, origin: &str) -> (i32, ServerFrame) {
    relay_called(dir, &[origin])
}

fn relay_called(dir: &Path, args: &[&str]) -> (i32, ServerFrame) {
    let out = Command::new(env!("CARGO_BIN_EXE_devtab-host"))
        .args(args)
        .env("HOME", dir.join("home"))
        .env("DEVTAB_LAUNCHCTL", dir.join("launchctl"))
        .env(test_clock::VAR, dir.join("clock"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let frame = read_frame(&mut out.stdout.as_slice(), 1 << 20)
        .unwrap()
        .unwrap();
    (
        out.status.code().unwrap(),
        serde_json::from_slice(&frame).unwrap(),
    )
}

#[test]
fn without_a_supervisor_the_relay_asks_launchd_and_then_says_not_running() {
    let dir = scratch("down");
    // The relay's time stands still until the test moves it: "within 10 seconds" does not depend on how fast the
    // machine starts the second relay.
    let start = 1_800_000_000_000_u64;
    test_clock::write(&dir.join("clock"), &start.to_string()).unwrap();
    let (code, frame) = relay(&dir, ORIGIN);
    assert_eq!(code, 1);
    assert!(
        matches!(&frame, ServerFrame::Error { id: None, error } if error.code == ErrorCode::NotRunning),
        "{frame:?}"
    );
    let calls = std::fs::read_to_string(dir.join("calls")).unwrap();
    let uid = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(dir.join("home")).unwrap());
    let command = devtab_companion_api::platform::service_commands(
        devtab_companion_api::platform::ServiceAction::Start,
        "dev.devtab.companion",
        uid,
        "",
    );
    assert_eq!(calls.trim(), command[0].join(" "));
    // A second port within 10 seconds does not ask again; one 10 seconds later does.
    let calls = || {
        std::fs::read_to_string(dir.join("calls"))
            .unwrap()
            .lines()
            .count()
    };
    test_clock::write(&dir.join("clock"), &(start + 9_999).to_string()).unwrap();
    let (code, _) = relay(&dir, ORIGIN);
    assert_eq!(code, 1);
    assert_eq!(calls(), 1);
    test_clock::write(&dir.join("clock"), &(start + 10_000).to_string()).unwrap();
    let (code, _) = relay(&dir, ORIGIN);
    assert_eq!(code, 1);
    assert_eq!(calls(), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_wrong_origin_is_refused_before_anything_else() {
    let dir = scratch("origin");
    for origin in [
        "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/",
        "https://example.com/",
        "",
    ] {
        let (code, frame) = relay(&dir, origin);
        assert_eq!(code, 3, "{origin}");
        assert!(
            matches!(&frame, ServerFrame::Error { error, .. } if error.code == ErrorCode::PeerNotAllowed)
        );
    }
    assert!(
        !dir.join("calls").exists(),
        "launchd was asked for a refused origin"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Firefox names the manifest it read and the extension's id. Only that id gets in, and only by a manifest `devtab
/// install-host` wrote; the refusal comes before anything else, as for a wrong origin.
#[test]
fn firefox_gets_in_with_the_extension_s_id_and_a_registered_manifest_only() {
    let dir = scratch("firefox");
    let layout = devtab_companion_api::layout::Layout::for_home(&dir.join("home"));
    let manifest = devtab_companion_api::firefox::manifest_file(&layout);
    std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    std::fs::write(&manifest, "{}").unwrap();
    let id = devtab_companion_api::firefox::EXTENSION_ID;
    let path = manifest.to_str().unwrap();
    // Firefox not registered yet: the host allows only the Chromium id.
    let (code, frame) = relay_called(&dir, &[path, id]);
    assert_eq!(code, 3);
    assert!(
        matches!(&frame, ServerFrame::Error { error, .. } if error.code == ErrorCode::PeerNotAllowed)
    );
    std::fs::write(
        layout.host_config(),
        format!("allowed_origins = [\"{ORIGIN}\"]\nmanifests = [\"{path}\"]\n"),
    )
    .unwrap();
    let other = dir.join("dev.devtab.companion.json");
    std::fs::write(&other, "{}").unwrap();
    for refused in [
        vec![path, "other@example.com"],
        vec![path],
        vec![id],
        vec![path, id, "more"],
        vec![other.to_str().unwrap(), id],
    ] {
        let (code, frame) = relay_called(&dir, &refused);
        assert_eq!(code, 3, "{refused:?}");
        assert!(
            matches!(&frame, ServerFrame::Error { error, .. } if error.code == ErrorCode::PeerNotAllowed)
        );
    }
    assert!(
        !dir.join("calls").exists(),
        "launchd was asked for a refused caller"
    );
    // Let in: it goes on to the supervisor, which does not run here.
    let (code, frame) = relay_called(&dir, &[path, id]);
    assert_eq!(code, 1);
    assert!(
        matches!(&frame, ServerFrame::Error { error, .. } if error.code == ErrorCode::NotRunning)
    );
    assert!(dir.join("calls").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}
