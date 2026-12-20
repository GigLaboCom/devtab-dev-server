//! Steps 7–8: a prepared version is unpacked, its programs say its version, on macOS everything that runs is signed by
//! the running program's team, and its `bin` carries the marker; anything else is refused and removed.

use super::*;
use crate::install::Team;
use crate::install::swap::marker;
use crate::testing::install::{Entry, FakeChecks, HERE, Home, archive, offer_of, release_entries};

/// `entries` written as the downloaded archive of `version` for `platform`; its offer and the archive's path.
fn downloaded(
    home: &Home,
    entries: &[Entry],
    version: &str,
    platform: Platform,
) -> (Offer, PathBuf) {
    let bytes = archive(entries, platform);
    let offer = offer_of(version, platform, &bytes);
    let path = crate::download::place(&home.layout.root, &offer);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, &bytes).unwrap();
    (offer, path)
}

#[test]
fn a_checked_version_is_ready_with_its_marker() {
    // Every platform's archive where links can be made; Windows' own on Windows.
    let platforms: &[Platform] = if cfg!(unix) {
        &[
            Platform::MacosAarch64,
            Platform::LinuxX64,
            Platform::WindowsX64,
        ]
    } else {
        &[Platform::WindowsX64]
    };
    for &platform in platforms {
        let home = Home::installed("prepare-ok", "0.1.1", false);
        let (offer, path) = downloaded(
            &home,
            &release_entries("0.2.0", platform),
            "0.2.0",
            platform,
        );
        let checks = FakeChecks::default();
        let prepared = prepare(
            &home.layout,
            &offer,
            &path,
            &Team::NotNeeded,
            &checks,
            Limits::default(),
        )
        .expect("prepared");
        assert_eq!(prepared.dir, home.layout.versions().join("0.2.0"));
        assert_eq!(marker(&prepared.dir.join("bin")).as_deref(), Some("0.2.0"));
        assert!(
            checks.signed.borrow().is_empty(),
            "no code signature off macOS"
        );
    }
}

/// A program that says another version (or none) refuses the version, and nothing of it stays. Red by not running
/// the programs.
#[test]
fn a_program_of_another_version_is_refused() {
    for program in ["devtabd", "devtab"] {
        let home = Home::installed("prepare-version", "0.1.1", false);
        let mut entries = release_entries("0.2.0", HERE);
        for entry in &mut entries {
            if let Entry::File(path, bytes, _) = entry
                && path.ends_with(&format!("/bin/{program}{}", crate::testing::install::exe()))
            {
                *bytes = crate::testing::install::program(program, "0.2.1");
            }
        }
        let (offer, path) = downloaded(&home, &entries, "0.2.0", HERE);
        let refused = prepare(
            &home.layout,
            &offer,
            &path,
            &Team::NotNeeded,
            &FakeChecks::default(),
            Limits::default(),
        )
        .unwrap_err();
        assert_eq!(
            refused,
            PrepareError::Check(CheckFailed::Version {
                program: program.to_owned(),
                said: format!("{program} 0.2.1"),
            })
        );
        assert_eq!(refused.code(), "version");
        assert!(!home.layout.versions().join("0.2.0").exists());
    }
}

/// macOS: everything under `bin` that can run is held to the running program's team, before any of it runs; a Mach-O or
/// a script in a program's place that is not refuses the version; a
/// running program with no team refuses it outright.
#[cfg(unix)]
#[test]
fn everything_that_runs_is_held_to_the_running_programs_team() {
    let mach_o = |name: &str| {
        let mut bytes = 0xCFFA_EDFE_u32.to_be_bytes().to_vec();
        bytes.extend_from_slice(b"rest of a program");
        Entry::File(
            format!("devtab-0.2.0-macos-arm64/bin/helpers.noindex/A.app/Contents/MacOS/{name}"),
            bytes,
            true,
        )
    };
    let mut entries = release_entries("0.2.0", Platform::MacosAarch64);
    entries.push(mach_o("helper"));
    entries.push(mach_o("other"));
    let home = Home::installed("prepare-sign", "0.1.1", false);
    let (offer, path) = downloaded(&home, &entries, "0.2.0", Platform::MacosAarch64);
    let team = Team::Of("ABCDE12345".to_owned());
    let checks = FakeChecks::default();
    prepare(
        &home.layout,
        &offer,
        &path,
        &team,
        &checks,
        Limits::default(),
    )
    .expect("prepared");
    let signed: Vec<String> = checks
        .signed
        .borrow()
        .iter()
        .map(|(file, team)| format!("{} {team}", file.file_name().unwrap().to_string_lossy()))
        .collect();
    assert_eq!(
        signed,
        [
            "devtab ABCDE12345",
            "devtab-host ABCDE12345",
            "devtab-open ABCDE12345",
            "devtabd ABCDE12345",
            "helper ABCDE12345",
            "other ABCDE12345"
        ]
    );

    // `devtabd` here is a script, not a Mach-O: held to the team as well, and nothing ran before that was known.
    let checks = FakeChecks {
        unsigned: vec!["devtabd".to_owned()],
        ..FakeChecks::default()
    };
    let refused = prepare(
        &home.layout,
        &offer,
        &path,
        &team,
        &checks,
        Limits::default(),
    )
    .unwrap_err();
    assert!(
        matches!(&refused, PrepareError::Check(CheckFailed::Signature { file, .. }) if file == "devtabd")
    );
    assert!(checks.ran.borrow().is_empty(), "nothing of it ran");
    assert!(!home.layout.versions().join("0.2.0").exists());

    let checks = FakeChecks {
        unsigned: vec!["other".to_owned()],
        ..FakeChecks::default()
    };
    let refused = prepare(
        &home.layout,
        &offer,
        &path,
        &team,
        &checks,
        Limits::default(),
    )
    .unwrap_err();
    assert!(
        matches!(&refused, PrepareError::Check(CheckFailed::Signature { file, .. }) if file.ends_with("MacOS/other"))
    );
    assert_eq!(refused.code(), "code-signature");
    assert!(!home.layout.versions().join("0.2.0").exists());

    let refused = prepare(
        &home.layout,
        &offer,
        &path,
        &Team::None,
        &FakeChecks::default(),
        Limits::default(),
    )
    .unwrap_err();
    assert_eq!(refused, PrepareError::Check(CheckFailed::NotSigned));
    assert!(!home.layout.versions().join("0.2.0").exists());
}

/// An archive whose name is not its platform's archive of that version, or refused while unpacking.
#[test]
fn an_archive_not_this_platforms_or_refused_is_not_prepared() {
    let home = Home::installed("prepare-name", "0.1.1", false);
    let (mut offer, path) = downloaded(
        &home,
        &release_entries("0.2.0", Platform::LinuxX64),
        "0.2.0",
        Platform::LinuxX64,
    );
    offer.statement.file = "devtab-0.2.0-linux-arm64.tar.gz".to_owned();
    assert_eq!(
        prepare(
            &home.layout,
            &offer,
            &path,
            &Team::NotNeeded,
            &FakeChecks::default(),
            Limits::default()
        ),
        Err(PrepareError::NotThisArchive)
    );
    let mut entries = release_entries("0.2.0", Platform::LinuxX64);
    entries.push(Entry::File("../evil".to_owned(), b"x".to_vec(), false));
    let (offer, path) = downloaded(&home, &entries, "0.2.0", Platform::LinuxX64);
    let refused = prepare(
        &home.layout,
        &offer,
        &path,
        &Team::NotNeeded,
        &FakeChecks::default(),
        Limits::default(),
    )
    .unwrap_err();
    assert!(matches!(refused, PrepareError::Unpack(Refused::Path(_))));
    assert_eq!(refused.code(), "path");
    assert!(!home.layout.versions().join("0.2.0").exists());
}

/// The real check runs the unpacked programs (here stand-in scripts) and reads what they print.
#[cfg(unix)]
#[test]
fn the_real_check_runs_the_unpacked_programs() {
    let home = Home::installed("prepare-real", "0.1.1", false);
    let (offer, path) = downloaded(
        &home,
        &release_entries("0.2.0", Platform::LinuxX64),
        "0.2.0",
        Platform::LinuxX64,
    );
    prepare(
        &home.layout,
        &offer,
        &path,
        &Team::NotNeeded,
        &super::super::sys::Checks,
        Limits::default(),
    )
    .expect("the programs say 0.2.0");
    let bin = home.layout.versions().join("0.2.0").join("bin");
    assert_eq!(
        super::super::sys::Checks
            .version_line(&bin.join("devtabd"))
            .as_deref(),
        Ok("devtabd 0.2.0")
    );
    assert!(
        super::super::sys::Checks
            .version_line(&bin.join("missing"))
            .is_err()
    );
}

#[test]
fn mach_o_files_are_known_by_their_first_bytes_and_scripts_by_their_mark() {
    let dir = crate::testing::TempDir::new("mach-o");
    for (name, head) in [
        ("thin", 0xCFFA_EDFE_u32),
        ("thin-be", 0xFEED_FACF),
        ("universal", 0xCAFE_BABE),
        ("script", u32::from_be_bytes(*b"#!/b")),
    ] {
        fs::write(dir.path().join(name), head.to_be_bytes()).unwrap();
    }
    fs::write(dir.path().join("short"), b"ab").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let program = dir.path().join("a-marked-script");
        fs::write(&program, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let found: Vec<String> = code_files(dir.path())
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    let mut expected = vec!["thin", "thin-be", "universal"];
    if cfg!(unix) {
        expected.insert(0, "a-marked-script");
    }
    assert_eq!(found, expected);
    for (error, code) in [
        (PrepareError::NotThisArchive, "file"),
        (PrepareError::Write(io::ErrorKind::Other), "write"),
        (PrepareError::Check(CheckFailed::NotSigned), "not-signed"),
    ] {
        assert_eq!(error.code(), code);
        assert!(!error.to_string().is_empty());
    }
}
