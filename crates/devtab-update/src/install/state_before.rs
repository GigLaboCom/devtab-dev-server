//! The small state files a new version may rewrite when it starts, kept before the swap and put back on a rollback
//! (research §3.9, "the carrying of formats"), so that the version taken back finds files it can read.
//!
//! Before it swaps `bin`, the helper copies each of [`FILES`] that exists into `updates/<version>/state-before/`
//! (the folder 0700, the files 0600) with a list of the names it found there (`kept.json`). On a rollback — the
//! helper's, or the next start's after a helper died — each file listed is put back over the one in the state
//! folder, and each file of [`FILES`] that did not exist before is removed (the older version never wrote it). A
//! healthy installation removes the folder with the rest of `updates/<version>/`.
//!
//! The large stores (the history's copies, the scratches, the journal, the logs, the server's own folders) are not
//! copied: they change their format only by adding, so that the previous released version still reads them
//! (`AGENTS.md`).

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use devtab_companion_api::layout::Layout;
use devtab_companion_api::platform::{create_dirs_with_mode, with_mode};

use crate::Version;

/// The folder of the copies in `updates/<version>/`.
pub const FOLDER: &str = "state-before";

/// The list of the names found.
const KEPT: &str = "kept.json";

/// The files of the state folder the supervisor (and the menu bar program) rewrite at a start or soon after: the
/// configuration, the browser host's, the terminal's position and its sessions' time without a view, the
/// integration's, the browser's, the open files, the pause, the scratches' languages, the debug log's setting, the
/// menu bar program's own. Not `update-state.json` (the helper's own), the counter of the server's failures nor the
/// local history's counts, `history-report.json` (the truth of what happened). The history's files in `snapshots/`
/// (`marks.jsonl`, `renames.jsonl`, `tree.json`, `watch.json`) belong to its large store, which changes only by adding.
/// Nor `profiles.json`, which browser profile holds what: a version that does not know it leaves it alone, it changes only
/// by adding, and a rollback, which removes a file that was not there before, would lose what each profile held. Nor
/// `firefox.json`, for the same reasons: it holds the person's choice of Firefox.
pub const FILES: [&str; 11] = [
    "config.toml",
    "host.toml",
    "terminal.json",
    "terminal-lost.json",
    "integration.json",
    "browser.json",
    "open-files.json",
    "pause.json",
    "scratch-languages.json",
    "logging.toml",
    devtab_companion_api::menubar::MENU_BAR_SETTINGS,
];

/// `updates/<version>/state-before/`.
pub fn folder(layout: &Layout, version: &Version) -> PathBuf {
    layout.updates().join(version.to_string()).join(FOLDER)
}

/// Copies each file of [`FILES`] that exists, and the list of them. An earlier copy is replaced.
pub fn keep(layout: &Layout, version: &Version) -> io::Result<()> {
    let into = folder(layout, version);
    let _ = crate::install::unpack::remove_all(&into);
    create_dirs_with_mode(&into, 0o700)?;
    let mut found = Vec::new();
    for name in FILES {
        match fs::read(layout.root.join(name)) {
            Ok(bytes) => {
                write_private(&into.join(name), &bytes)?;
                found.push(name.to_owned());
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    let list = serde_json::to_vec(&found).map_err(io::Error::other)?;
    write_private(&into.join(KEPT), &list)
}

/// Puts the files kept for `version` back over the state folder's, and removes those that did not exist then.
/// Nothing was kept (no list): nothing changes.
pub fn restore(layout: &Layout, version: &Version) -> io::Result<()> {
    let from = folder(layout, version);
    let list = match fs::read(from.join(KEPT)) {
        Ok(list) => list,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let found: Vec<String> = serde_json::from_slice(&list).map_err(io::Error::other)?;
    for name in FILES {
        let target = layout.root.join(name);
        if found.iter().any(|f| f == name) {
            let bytes = fs::read(from.join(name))?;
            let temporary = layout
                .root
                .join(format!(".{name}.{}.restore", std::process::id()));
            write_private(&temporary, &bytes)?;
            fs::rename(&temporary, &target)?;
        } else {
            match fs::remove_file(&target) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
    }
    Ok(())
}

/// A new file (0600) with `bytes`, flushed; one already there is replaced.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut file =
        with_mode(fs::OpenOptions::new().write(true).create_new(true), 0o600).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn layout(dir: &TempDir) -> Layout {
        let layout = Layout::for_home(dir.path());
        fs::create_dir_all(&layout.root).unwrap();
        layout
    }

    /// The new version rewrote one file and wrote another the old one never had: both go back to what was.
    #[test]
    fn a_rollback_puts_the_files_back() {
        let dir = TempDir::new("state-before");
        let layout = layout(&dir);
        let v = Version::new(0, 2, 0);
        fs::write(layout.config(), "version = 1\n").unwrap();
        fs::write(layout.terminal(), "{\"position\":\"off\"}").unwrap();
        keep(&layout, &v).unwrap();
        // The new version's start.
        fs::write(layout.config(), "version = 2\n[newer]\n").unwrap();
        fs::write(layout.pause(), "{}").unwrap();
        fs::remove_file(layout.terminal()).unwrap();
        restore(&layout, &v).unwrap();
        assert_eq!(
            fs::read_to_string(layout.config()).unwrap(),
            "version = 1\n"
        );
        assert_eq!(
            fs::read_to_string(layout.terminal()).unwrap(),
            "{\"position\":\"off\"}"
        );
        assert!(!layout.pause().exists(), "the old version never wrote it");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&folder(&layout, &v)), 0o700);
            assert_eq!(mode(&folder(&layout, &v).join("config.toml")), 0o600);
            assert_eq!(mode(&layout.config()), 0o600);
        }
        let left: Vec<_> = fs::read_dir(&layout.root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".restore"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    /// Nothing kept: a rollback changes nothing.
    #[test]
    fn nothing_kept_changes_nothing() {
        let dir = TempDir::new("state-before-none");
        let layout = layout(&dir);
        fs::write(layout.config(), "x").unwrap();
        restore(&layout, &Version::new(0, 2, 0)).unwrap();
        assert_eq!(fs::read_to_string(layout.config()).unwrap(), "x");
    }

    /// The list is the state folder's small files the code has today.
    #[test]
    fn the_files_are_the_layouts() {
        let dir = TempDir::new("state-before-names");
        let layout = layout(&dir);
        for path in [
            layout.config(),
            layout.host_config(),
            layout.terminal(),
            layout.terminal_lost(),
            layout.integration(),
            layout.browser(),
            layout.open_files(),
            layout.pause(),
            layout.scratch_languages(),
            layout.menu_bar_settings(),
            layout.root.join("logging.toml"),
        ] {
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(FILES.contains(&name), "{name}");
            assert_eq!(path.parent(), Some(layout.root.as_path()));
        }
    }
}
