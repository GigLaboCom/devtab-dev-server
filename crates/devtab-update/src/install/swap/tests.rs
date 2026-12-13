//! The leftovers of earlier updates go once nothing needs them; what waits and what is live stays.

use super::*;
use crate::testing::install::Home;

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        },
    );
    names.sort();
    names
}

#[test]
fn leftovers_go_and_what_is_needed_stays() {
    let home = Home::installed("tidy", "0.3.0", true);
    let layout = &home.layout;
    // In bin: two renamed-aside programs and a file that only looks like one.
    for name in [
        "devtabd.old-0.3.0",
        "devtab-host.exe.failed-0.2.9",
        "notes.old-x",
    ] {
        fs::write(layout.bin().join(name), "x").unwrap();
    }
    // Versions and downloads: older, live, waiting, unfinished, not a version.
    for folder in [layout.versions(), layout.updates()] {
        for name in ["0.2.0", "0.3.0", "0.4.0", "0.4.0.part", "junk"] {
            fs::create_dir_all(folder.join(name)).unwrap();
        }
    }
    tidy(layout);
    assert!(names(&layout.bin()).contains(&"notes.old-x".to_owned()));
    assert!(
        !names(&layout.bin())
            .iter()
            .any(|n| n.contains(".old-0") || n.contains(".failed-"))
    );
    for folder in [layout.versions(), layout.updates()] {
        assert_eq!(names(&folder), ["0.3.0", "0.4.0"], "{}", folder.display());
    }
}

/// In the link mode, the folders `bin` and `bin.previous` link to stay, whatever their versions.
#[cfg(unix)]
#[test]
fn the_folders_the_links_name_stay() {
    let home = Home::installed("tidy-links", "0.1.0", true);
    let layout = &home.layout;
    for version in ["0.1.0", "0.2.0", "0.3.0"] {
        let bin = layout.versions().join(version).join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join(VERSION_MARKER), version).unwrap();
    }
    fs::remove_dir_all(layout.bin()).unwrap();
    sys::symlink(Path::new("versions/0.3.0/bin"), &layout.bin()).unwrap();
    sys::symlink(Path::new("versions/0.1.0/bin"), &layout.bin_previous()).unwrap();
    tidy(layout);
    assert_eq!(names(&layout.versions()), ["0.1.0", "0.3.0"]);
    assert_eq!(live_version(layout).as_deref(), Some("0.3.0"));
}

#[test]
fn a_leftover_is_a_name_and_a_version() {
    for name in [
        "devtabd.old-0.2.0",
        "devtab-host.exe.failed-1.0.0-beta.1",
        "helpers.noindex.old-0.2.0",
    ] {
        assert!(leftover(name), "{name}");
    }
    for name in [
        "devtabd",
        ".old-0.2.0",
        "devtabd.old-",
        "devtabd.old-x",
        "devtabd.older-0.2.0",
    ] {
        assert!(!leftover(name), "{name}");
    }
    assert_eq!(marker(Path::new("/nonexistent")), None);
}
