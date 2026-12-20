//! Step 7: an archive the test makes in `script/package`'s layout lands whole in `versions/<version>/`; every entry that
//! is not a plain folder, file or the one link inside the top folder refuses the whole archive and leaves nothing.

use super::*;
use crate::Platform;
use crate::testing::TempDir;
use crate::testing::install::{Entry, HERE, archive, release_entries};

const MAC: Platform = Platform::MacosAarch64;
const WINDOWS: Platform = Platform::WindowsX64;
const TOP: &str = "devtab-0.2.0-macos-arm64";

/// Unpacks `entries` as `platform`'s archive into `<dir>/versions/0.2.0`.
fn unpacked(
    dir: &TempDir,
    entries: &[Entry],
    platform: Platform,
    limits: Limits,
) -> Result<PathBuf, Refused> {
    let file = dir.path().join("archive");
    fs::write(&file, archive(entries, platform)).unwrap();
    let into = dir.path().join("versions").join("0.2.0");
    let top = platform.archive_name("0.2.0");
    let top = top_folder(&top, platform.format()).unwrap();
    let exe = crate::install::prepare::exe(platform);
    unpack(&file, platform.format(), top, &into, exe, limits).map(|()| into)
}

fn nothing_left(dir: &TempDir) {
    let into = dir.path().join("versions").join("0.2.0");
    assert!(!into.exists() && !part_of(&into).exists());
}

#[cfg(unix)]
#[test]
fn a_release_archive_lands_in_its_version_folder() {
    let dir = TempDir::new("unpack-tar");
    let into =
        unpacked(&dir, &release_entries("0.2.0", MAC), MAC, Limits::default()).expect("unpacked");
    for program in ["devtabd", "devtab", "devtab-host", "devtab-open"] {
        let path = into.join("bin").join(program);
        assert_eq!(
            fs::read(&path).unwrap(),
            crate::testing::install::program(program, "0.2.0")
        );
        let mode = devtab_companion_api::platform::mode_bits(&fs::metadata(&path).unwrap());
        assert_eq!(mode & 0o7777, 0o755, "{program}");
    }
    for document in ["LICENSE.md", "README.md", "CHANGELOG.md"] {
        let mode =
            devtab_companion_api::platform::mode_bits(&fs::metadata(into.join(document)).unwrap());
        assert_eq!(mode & 0o7777, 0o644, "{document}");
    }
    assert!(into.join("bin/licenses/openidea-server/NOTICE").is_file());
    assert_eq!(
        fs::read_link(into.join("bin/devtab-git")).unwrap(),
        Path::new("devtab")
    );
    assert!(!part_of(&into).exists());
    assert!(
        !into.join(TOP).exists(),
        "the top folder's content, not the folder"
    );
}

/// Windows' zip: deflated, `devtab-git.exe` a copy, the programs `.exe`.
#[test]
fn a_windows_archive_lands_in_its_version_folder() {
    let dir = TempDir::new("unpack-zip");
    let into = unpacked(
        &dir,
        &release_entries("0.2.0", WINDOWS),
        WINDOWS,
        Limits::default(),
    )
    .expect("unpacked");
    for program in ["devtabd.exe", "devtab.exe", "devtab-git.exe"] {
        assert!(into.join("bin").join(program).is_file(), "{program}");
    }
    assert!(into.join("CHANGELOG.md").is_file());
}

/// A path that is not plain, or not inside the top folder: refused, nothing left. Red by joining the entry's path as
/// it comes.
#[test]
fn an_entry_outside_the_folder_or_not_plain_refuses_the_whole_archive() {
    let file = |path: &str| Entry::File(path.to_owned(), b"x".to_vec(), false);
    let cases = [
        ("../x".to_owned(), false),
        ("/etc/x".to_owned(), false),
        (format!("{TOP}/../x"), false),
        (format!("{TOP}/./x"), false),
        (format!("{TOP}/bin//x"), false),
        (format!("{TOP}/C:x"), false),
        (format!("{TOP}/bin/a\u{1}b"), false),
        (format!("{TOP}\\bin\\x"), false),
        ("devtab-0.1.0-macos-arm64/bin/x".to_owned(), true),
        ("x".to_owned(), true),
    ];
    for (path, outside) in cases {
        let mut entries = release_entries("0.2.0", MAC);
        entries.insert(3, file(&path));
        let dir = TempDir::new("unpack-path");
        let refused = unpacked(&dir, &entries, MAC, Limits::default()).unwrap_err();
        let expected = if outside {
            Refused::Outside(path.clone())
        } else {
            Refused::Path(path.clone())
        };
        assert_eq!(refused, expected, "{path:?}");
        nothing_left(&dir);
    }
    // A file in place of the top folder.
    let dir = TempDir::new("unpack-top");
    let mut entries = release_entries("0.2.0", MAC);
    entries[0] = file(TOP);
    assert_eq!(
        unpacked(&dir, &entries, MAC, Limits::default()),
        Err(Refused::Outside(TOP.to_owned()))
    );
    nothing_left(&dir);
}

/// A zip may separate with `\` (Windows' tools); `..` there is refused all the same.
#[test]
fn a_zip_may_separate_with_backslashes_but_not_climb_out() {
    let top = "devtab-0.2.0-windows-x86_64";
    let dir = TempDir::new("unpack-zip-backslash");
    let mut entries = release_entries("0.2.0", WINDOWS);
    entries.push(Entry::File(
        format!("{top}\\bin\\extra.txt"),
        b"x".to_vec(),
        false,
    ));
    let into = unpacked(&dir, &entries, WINDOWS, Limits::default()).expect("unpacked");
    assert!(into.join("bin/extra.txt").is_file());
    let dir = TempDir::new("unpack-zip-climb");
    let mut entries = release_entries("0.2.0", WINDOWS);
    entries.push(Entry::File(
        format!("{top}\\..\\evil.txt"),
        b"x".to_vec(),
        false,
    ));
    assert!(matches!(
        unpacked(&dir, &entries, WINDOWS, Limits::default()),
        Err(Refused::Path(_))
    ));
    nothing_left(&dir);
}

/// A hard link, a character or block device, a FIFO: refused. Red by writing any entry type as a file.
#[test]
fn an_entry_that_is_no_folder_file_or_link_is_refused() {
    for kind in *b"1346" {
        let path = format!("{TOP}/bin/odd");
        let mut entries = release_entries("0.2.0", MAC);
        entries.insert(3, Entry::Other(path.clone(), kind));
        let dir = TempDir::new("unpack-type");
        assert_eq!(
            unpacked(&dir, &entries, MAC, Limits::default()),
            Err(Refused::EntryType(path)),
            "{}",
            char::from(kind)
        );
        nothing_left(&dir);
    }
}

/// Only `bin/devtab-git → devtab`: any other link, another target, an entry under it, or it twice is refused. Red by
/// making any link the archive names.
#[test]
fn only_the_one_link_is_made() {
    let link = |path: &str, target: &str| Entry::Link(format!("{TOP}/{path}"), target.to_owned());
    for (extra, expected) in [
        (
            link("bin/devtab-host2", "devtab"),
            Refused::Link("bin/devtab-host2".to_owned()),
        ),
        (
            link("README2.md", "/etc/passwd"),
            Refused::Link("README2.md".to_owned()),
        ),
        (
            Entry::File(format!("{TOP}/bin/devtab-git/x"), b"x".to_vec(), false),
            Refused::Link("bin/devtab-git/x".to_owned()),
        ),
        (
            link("bin/devtab-git", "devtab"),
            Refused::Duplicate("bin/devtab-git".to_owned()),
        ),
    ] {
        let mut entries = release_entries("0.2.0", MAC);
        entries.push(extra.clone());
        let dir = TempDir::new("unpack-link");
        assert_eq!(
            unpacked(&dir, &entries, MAC, Limits::default()),
            Err(expected),
            "{extra:?}"
        );
        nothing_left(&dir);
    }
    for target in ["/usr/bin/git", "../devtab", "devtabd"] {
        let mut entries = release_entries("0.2.0", MAC);
        for entry in &mut entries {
            if let Entry::Link(_, t) = entry {
                *t = target.to_owned();
            }
        }
        let dir = TempDir::new("unpack-target");
        assert_eq!(
            unpacked(&dir, &entries, MAC, Limits::default()),
            Err(Refused::Link("bin/devtab-git".to_owned())),
            "{target}"
        );
        nothing_left(&dir);
    }
}

#[test]
fn a_second_entry_for_a_file_is_refused() {
    let mut entries = release_entries("0.2.0", MAC);
    entries.push(Entry::File(
        format!("{TOP}/README.md"),
        b"again".to_vec(),
        false,
    ));
    let dir = TempDir::new("unpack-dup");
    assert_eq!(
        unpacked(&dir, &entries, MAC, Limits::default()),
        Err(Refused::Duplicate("README.md".to_owned()))
    );
    nothing_left(&dir);
}

/// More entries or bytes than the limits: refused; at the limits: unpacked.
#[test]
fn an_archive_over_its_limits_is_refused() {
    let entries = release_entries("0.2.0", HERE);
    let count = entries.len();
    let dir = TempDir::new("unpack-count");
    let limits = Limits {
        entries: count - 1,
        ..Limits::default()
    };
    assert_eq!(
        unpacked(&dir, &entries, HERE, limits),
        Err(Refused::TooManyEntries)
    );
    nothing_left(&dir);
    let limits = Limits {
        entries: count,
        ..Limits::default()
    };
    assert!(unpacked(&TempDir::new("unpack-count-ok"), &entries, HERE, limits).is_ok());

    let bytes: u64 = entries
        .iter()
        .map(|e| match e {
            Entry::File(_, data, _) => u64::try_from(data.len()).unwrap(),
            _ => 0,
        })
        .sum();
    let dir = TempDir::new("unpack-bytes");
    let limits = Limits {
        bytes: bytes - 1,
        ..Limits::default()
    };
    assert_eq!(
        unpacked(&dir, &entries, HERE, limits),
        Err(Refused::TooLarge)
    );
    nothing_left(&dir);
    let limits = Limits {
        bytes,
        ..Limits::default()
    };
    assert!(unpacked(&TempDir::new("unpack-bytes-ok"), &entries, HERE, limits).is_ok());
}

/// An archive without a program every release has, or that is not an archive at all.
#[test]
fn an_incomplete_or_damaged_archive_is_refused() {
    // This system's own archive: Windows makes no link of another system's (`bin/devtab-git`).
    let program = format!("bin/devtab{}", crate::install::prepare::exe(HERE));
    let mut entries = release_entries("0.2.0", HERE);
    entries.retain(|e| !matches!(e, Entry::File(p, _, _) if p.ends_with(&format!("/{program}"))));
    let dir = TempDir::new("unpack-missing");
    assert_eq!(
        unpacked(&dir, &entries, HERE, Limits::default()),
        Err(Refused::Incomplete(program))
    );
    nothing_left(&dir);
    for platform in [HERE, WINDOWS] {
        let dir = TempDir::new("unpack-corrupt");
        let file = dir.path().join("archive");
        let into = dir.path().join("versions").join("0.2.0");
        let whole = archive(&release_entries("0.2.0", platform), platform);
        for bytes in [
            b"<html>not an archive</html>".to_vec(),
            whole[..whole.len() / 2].to_vec(),
        ] {
            fs::write(&file, &bytes).unwrap();
            let top = platform.archive_name("0.2.0");
            let top = top_folder(&top, platform.format()).unwrap();
            let exe = crate::install::prepare::exe(platform);
            let refused =
                unpack(&file, platform.format(), top, &into, exe, Limits::default()).unwrap_err();
            assert!(
                matches!(refused, Refused::Corrupt(_) | Refused::Incomplete(_)),
                "{refused:?}"
            );
            nothing_left(&dir);
        }
    }
}

/// What an earlier attempt left at `versions/<version>/` or its `.part` is replaced, never merged.
#[test]
fn an_earlier_attempt_is_replaced() {
    let dir = TempDir::new("unpack-stale");
    let into = dir.path().join("versions").join("0.2.0");
    fs::create_dir_all(into.join("bin")).unwrap();
    fs::write(into.join("bin/stale"), "x").unwrap();
    fs::create_dir_all(part_of(&into)).unwrap();
    fs::write(part_of(&into).join("stale"), "x").unwrap();
    let into = unpacked(
        &dir,
        &release_entries("0.2.0", HERE),
        HERE,
        Limits::default(),
    )
    .unwrap();
    assert!(!into.join("bin/stale").exists());
    assert!(!part_of(&into).exists());
}

#[test]
fn the_top_folder_is_the_archives_name_without_its_extension() {
    assert_eq!(
        top_folder("devtab-0.2.0-macos-arm64.tar.gz", crate::Format::TarGz),
        Some("devtab-0.2.0-macos-arm64")
    );
    assert_eq!(
        top_folder("devtab-0.2.0-windows-x86_64.zip", crate::Format::Zip),
        Some("devtab-0.2.0-windows-x86_64")
    );
    assert_eq!(top_folder("devtab.zip", crate::Format::TarGz), None);
    assert_eq!(top_folder(".tar.gz", crate::Format::TarGz), None);
    for (refused, code) in [
        (Refused::Outside(String::new()), "outside"),
        (Refused::Path(String::new()), "path"),
        (Refused::EntryType(String::new()), "entry-type"),
        (Refused::Link(String::new()), "link"),
        (Refused::Duplicate(String::new()), "duplicate"),
        (Refused::TooManyEntries, "too-many-entries"),
        (Refused::TooLarge, "too-large"),
        (Refused::Incomplete(String::new()), "incomplete"),
        (Refused::Corrupt(String::new()), "corrupt"),
        (Refused::Write(io::ErrorKind::Other), "write"),
    ] {
        assert_eq!(refused.code(), code);
        assert!(!refused.to_string().is_empty());
    }
}
