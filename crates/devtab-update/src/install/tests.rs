//! What never installs (spec §4.4), each by name; and the build's kind.

use std::fs;

use super::*;
use crate::testing::install::Home;

fn situation<'a>(home: &'a Home, program: &'a Path) -> Situation<'a> {
    Situation {
        layout: &home.layout,
        build: Build::Release,
        program,
        service_manager: true,
        team: Team::NotNeeded,
    }
}

#[test]
fn a_release_from_its_own_bin_under_a_service_manager_installs() {
    let home = Home::installed("may", "0.1.1", false);
    let program = home.layout.bin().join("devtabd");
    assert_eq!(may_install(&situation(&home, &program)), Ok(()));
    let signed = Situation {
        team: Team::Of("ABCDE12345".to_owned()),
        ..situation(&home, &program)
    };
    assert_eq!(may_install(&signed), Ok(()));
}

/// Each reason a build never installs, alone. Red by dropping a check.
#[test]
fn what_never_installs_is_refused_by_name() {
    let home = Home::installed("never", "0.1.1", false);
    let program = home.layout.bin().join("devtabd");
    let elsewhere = home.layout.root.join("devtabd");
    for (changed, reason) in [
        (
            Situation {
                build: Build::Development,
                ..situation(&home, &program)
            },
            NeverInstalls::Development,
        ),
        (situation(&home, &elsewhere), NeverInstalls::NotThisInstall),
        (
            Situation {
                service_manager: false,
                ..situation(&home, &program)
            },
            NeverInstalls::NoServiceManager,
        ),
        (
            Situation {
                team: Team::None,
                ..situation(&home, &program)
            },
            NeverInstalls::NotSigned,
        ),
    ] {
        assert_eq!(may_install(&changed), Err(reason.clone()), "{reason:?}");
        assert!(!reason.code().is_empty() && !reason.to_string().is_empty());
    }
    // A program in a package manager's folder whose name happens to be `bin` is not this installation's.
    let other = home.layout.root.join("usr/lib/devtab/bin");
    fs::create_dir_all(&other).unwrap();
    assert_eq!(
        may_install(&situation(&home, &other.join("devtabd"))),
        Err(NeverInstalls::NotThisInstall)
    );
}

/// A state folder or `bin` the person cannot write: refused. (The permission is taken away from a temporary folder of
/// the test's own, and given back.)
#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_written_never_installs() {
    let home = Home::installed("never-write", "0.1.1", false);
    let program = home.layout.bin().join("devtabd");
    for folder in [home.layout.bin(), home.layout.root.clone()] {
        devtab_companion_api::platform::set_mode(&folder, 0o555).unwrap();
        let refused = may_install(&situation(&home, &program));
        devtab_companion_api::platform::set_mode(&folder, 0o755).unwrap();
        assert_eq!(
            refused,
            Err(NeverInstalls::NotWritable),
            "{}",
            folder.display()
        );
    }
    assert!(writable(&home.layout.bin()));
}

/// The tests' own build is not a release, and the stand-in variable is not set here.
#[test]
fn this_build_is_a_development_build() {
    assert_eq!(Build::this(), Build::Development);
    assert!(!runs_from(Path::new("/"), Path::new("/")));
}
