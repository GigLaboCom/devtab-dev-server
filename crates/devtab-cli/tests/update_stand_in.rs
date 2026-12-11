//! Not a test: a stand-in of the release service and GitHub on the loopback address, for a live update by hand on a
//! test machine (the report's "What another machine must verify"). It runs only when asked:
//!
//! ```sh
//! DEVTAB_STAND_IN_PROGRAMS=<folder of a build whose programs say a higher version> \
//!   cargo test -p devtab-cli --test update_stand_in -- --ignored --nocapture
//! ```
//!
//! It packages the programs of that folder (`devtabd`, `devtab`, `devtab-host`, `devtab-open`, with `.exe` on
//! Windows) as this system's release archive of `DEVTAB_STAND_IN_VERSION` (default 9.0.0), signs it with a key made
//! for the run, serves both sources, prints the variables to give a debug build of the companion
//! (`DEVTAB_UPDATE_BASE`, `DEVTAB_UPDATE_TEST_KEY`, `DEVTAB_UPDATE_TEST_RELEASE`), and serves until the file it names
//! is created. Without `DEVTAB_STAND_IN_PROGRAMS` it serves a version whose `devtabd` never starts (a stand-in script
//! on macOS and Linux), to watch a rollback.

#![allow(clippy::unwrap_used, clippy::expect_used)] // a tool for a person

use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use devtab_update::Platform;
use devtab_update::testing::install::{Entry, archive, release_entries};
use devtab_update::testing::{Release, Server, World};

#[test]
#[ignore = "a tool for a live update by hand, not a test"]
fn serve_a_release_for_a_hand_run() {
    let platform = Platform::this().unwrap();
    let version = std::env::var("DEVTAB_STAND_IN_VERSION").unwrap_or_else(|_| "9.0.0".to_owned());
    let exe = if platform == Platform::WindowsX64 {
        ".exe"
    } else {
        ""
    };
    let programs = std::env::var_os("DEVTAB_STAND_IN_PROGRAMS");
    let entries: Vec<Entry> = release_entries(&version, platform)
        .into_iter()
        .map(|entry| match (entry, &programs) {
            (Entry::File(path, bytes, true), Some(folder)) => {
                let name = path.rsplit('/').next().unwrap().to_owned();
                // `devtab-git.exe` is a copy of `devtab.exe` on Windows.
                let from = if name == format!("devtab-git{exe}") {
                    format!("devtab{exe}")
                } else {
                    name
                };
                let file = Path::new(folder).join(&from);
                let bytes = std::fs::read(&file).unwrap_or(bytes);
                Entry::File(path, bytes, true)
            }
            (Entry::File(path, _, true), None) if path.ends_with(&format!("/bin/devtabd{exe}")) => {
                Entry::File(
                    path,
                    format!("#!/bin/sh\ncase \"$1\" in --version) echo 'devtabd {version}' ;; *) exit 1 ;; esac\n")
                        .into_bytes(),
                    true,
                )
            }
            (entry, _) => entry,
        })
        .collect();
    let server = Server::start();
    let world = World::loopback(
        server.port(),
        vec![Release::new(
            &version,
            platform,
            &archive(&entries, platform),
        )],
    );
    server.routes(&world.routes());
    let key = world
        .signer
        .public()
        .raw()
        .iter()
        .fold(String::new(), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        });
    let stop = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.state/test-tmp")
        .join(format!("stand-in-stop-{}", std::process::id()));
    let _ = std::fs::remove_file(&stop);
    println!(
        "Serving DevTab.Dev companion {version} for {}.",
        platform.id()
    );
    println!("Give the companion (a debug build) these variables:");
    println!("  DEVTAB_UPDATE_BASE=http://127.0.0.1:{}", server.port());
    println!("  DEVTAB_UPDATE_TEST_KEY={key}");
    println!("  DEVTAB_UPDATE_TEST_RELEASE=1");
    println!("To stop: create {}", stop.display());
    while !stop.exists() {
        std::thread::sleep(Duration::from_millis(500));
    }
    let _ = std::fs::remove_file(&stop);
    println!("{} requests served.", server.requests().len());
}
