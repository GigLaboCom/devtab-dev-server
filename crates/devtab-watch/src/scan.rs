//! The walk of a project's folder by the rules of the watching: the folders a [`Watcher`](crate::Watcher) would
//! watch, the entries it would report. For a check of the whole folder against what the caller last saw (after
//! events were lost, after a stop): names and `lstat` only, no file is opened, no link followed.

use crate::watch::{EventFilter, is_atomic_temp};
use std::fs::Metadata;
use std::io;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

/// How a walk ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scanned {
    /// The visit stopped the walk before its end.
    pub stopped: bool,
    /// Folders the walk could not read (no permission, gone meanwhile): what the caller knew below them is not known
    /// to be gone.
    pub unread: Vec<PathBuf>,
}

/// Walks the folder at `root` depth first, in the order of names, by the rules of the watching with `excludes`: it
/// enters no folder the watcher would not watch (ignored by git, excluded, `.git`, a link to a folder) and calls
/// `visit` with each entry below the others that the watcher would report — a regular file, a link or a special file,
/// told apart by its `lstat` metadata — and its absolute path under the canonical root, as a batch names it. `visit`
/// may stop the walk. Fails only when the root cannot be resolved.
pub fn scan(
    root: &Path,
    excludes: &[String],
    visit: impl FnMut(&Path, &Metadata) -> ControlFlow<()>,
) -> io::Result<Scanned> {
    let root = dunce::canonicalize(root)?;
    Ok(walk_below(&root, root.clone(), excludes, visit))
}

/// [`scan`] of the part of the folder at `root` below `start`, a folder inside it named under the canonical root (as a
/// batch names it): the rules of the whole folder, those of the folders on the way to `start` included. Nothing is
/// visited when `start` is not under the root, is ignored or excluded, or is not a folder of its own (a link to one is
/// not entered). Fails only when the root cannot be resolved.
pub fn scan_from(
    root: &Path,
    start: &Path,
    excludes: &[String],
    visit: impl FnMut(&Path, &Metadata) -> ControlFlow<()>,
) -> io::Result<Scanned> {
    let root = dunce::canonicalize(root)?;
    let inside = start.starts_with(&root) && std::fs::symlink_metadata(start).is_ok_and(|m| m.is_dir());
    if !inside {
        return Ok(Scanned::default());
    }
    Ok(walk_below(&root, start.to_path_buf(), excludes, visit))
}

fn walk_below(
    root: &Path,
    start: PathBuf,
    excludes: &[String],
    mut visit: impl FnMut(&Path, &Metadata) -> ControlFlow<()>,
) -> Scanned {
    let filter = EventFilter::new(root.to_path_buf(), excludes);
    let mut scanned = Scanned::default();
    // As the watcher's own walk: a folder whose parent was entered takes the shorter check.
    let mut stack = vec![(start, false)];
    while let Some((dir, parent_ok)) = stack.pop() {
        let walked = if parent_ok { filter.should_watch_child_dir(&dir) } else { filter.should_watch_dir(&dir) };
        if !walked {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            scanned.unread.push(dir);
            continue;
        };
        let mut entries: Vec<PathBuf> = entries.filter_map(|entry| entry.ok().map(|entry| entry.path())).collect();
        entries.sort();
        let mut folders = Vec::new();
        for path in entries {
            // Gone since the folder was read: nothing to report.
            let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
            if meta.is_dir() {
                // Nothing below `.git` is reported; the watcher watches its few folders for its own sake.
                if path.file_name().is_some_and(|name| name != ".git") {
                    folders.push(path);
                }
            // The server's short-lived temporary files are never reported by the watcher either.
            } else if filter.is_reported(&path, false) && !is_atomic_temp(&path) && visit(&path, &meta).is_break() {
                scanned.stopped = true;
                return scanned;
            }
        }
        stack.extend(folders.into_iter().rev().map(|folder| (folder, true)));
    }
    scanned
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn rel(root: &Path, path: &Path) -> String {
        path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/")
    }

    /// What a whole walk named, from the root, and how it ended.
    fn walk(root: &Path, excludes: &[String]) -> (BTreeSet<String>, Scanned) {
        let mut named = BTreeSet::new();
        let scanned = scan(root, excludes, |path, _| {
            named.insert(rel(root, path));
            ControlFlow::Continue(())
        })
        .unwrap();
        (named, scanned)
    }

    fn write(root: &Path, files: &[&str]) {
        for file in files {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
    }

    #[test]
    fn the_scan_visits_what_the_watcher_would_report() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap().join("project");
        // Names no global excludes file of the machine is likely to know.
        write(
            &root,
            &[
                ".git/HEAD",
                ".git/refs/heads/main",
                "a.txt",
                ".a.txt.openidea-tmp-42-0",
                "left.skipme",
                "build/out.txt",
                "pkg/keep.rs",
                "pkg/x.tmp",
                "pkg/deep/inner.rs",
                "sub/.git/HEAD",
                "sub/x.skipme",
                "sub/y.gen",
                "sub/keep.rs",
                "node_modules/m/index.js",
                "pkg/node_modules/n/index.js",
            ],
        );
        std::fs::write(root.join(".gitignore"), "build/\n*.skipme\n").unwrap();
        std::fs::write(root.join("pkg/.gitignore"), "*.tmp\n").unwrap();
        std::fs::write(root.join("sub/.gitignore"), "*.gen\n").unwrap();
        // A link to a folder outside the project: named as a link, never entered.
        #[cfg(unix)]
        {
            write(tmp.path(), &["outside/far.txt"]);
            std::os::unix::fs::symlink(tmp.path().join("outside"), root.join("link")).unwrap();
        }
        let excludes = ["**/node_modules".to_owned()];

        let (named, scanned) = walk(&root, &excludes);
        let mut expected: BTreeSet<String> = [
            ".gitignore",
            "a.txt",
            "pkg/.gitignore",
            "pkg/deep/inner.rs",
            "pkg/keep.rs",
            // The nested repository has rules of its own: the project's `*.skipme` stops at its boundary.
            "sub/.gitignore",
            "sub/keep.rs",
            "sub/x.skipme",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        if cfg!(unix) {
            expected.insert("link".to_owned());
        }
        assert_eq!(named, expected);
        assert_eq!(scanned, Scanned::default());

        // Entry by entry over the whole tree, by the watcher's own rules: named exactly when every folder on the way
        // would be watched (`.git` aside) and the watcher would report the entry.
        let filter = EventFilter::new(root.clone(), &excludes);
        let mut stack = vec![(root.clone(), true)];
        let mut entered_none_unwatched = true;
        while let Some((dir, watched)) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                let meta = std::fs::symlink_metadata(&path).unwrap();
                if meta.is_dir() {
                    let watched = watched && path.file_name().unwrap() != ".git" && filter.should_watch_dir(&path);
                    entered_none_unwatched &= watched || !named.iter().any(|n| root.join(n).starts_with(&path));
                    stack.push((path, watched));
                } else {
                    let reported = watched && filter.is_reported(&path, false) && !is_atomic_temp(&path);
                    assert_eq!(named.contains(&rel(&root, &path)), reported, "{}", rel(&root, &path));
                }
            }
        }
        assert!(entered_none_unwatched, "{named:?}");
    }

    #[test]
    fn the_scan_stops_when_told() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        let files: Vec<String> = (0..10).map(|i| format!("d{}/f{i}.txt", i % 3)).collect();
        write(&root, &files.iter().map(String::as_str).collect::<Vec<_>>());

        let mut visited = Vec::new();
        let scanned = scan(&root, &[], |path, _| {
            visited.push(rel(&root, path));
            if visited.len() == 3 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
        })
        .unwrap();
        assert!(scanned.stopped);
        // Depth first, in the order of names.
        assert_eq!(visited, ["d0/f0.txt", "d0/f3.txt", "d0/f6.txt"]);

        let (named, scanned) = walk(&root, &[]);
        assert!(!scanned.stopped);
        assert_eq!(named.len(), 10);
    }

    #[test]
    fn a_part_of_the_folder_is_walked_by_the_rules_of_the_whole() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap().join("project");
        write(
            &root,
            &[
                ".git/HEAD",
                "top.txt",
                "pkg/a.rs",
                "pkg/x.skipme",
                "pkg/build/out.txt",
                "pkg/deep/b.rs",
                "pkg/deep/c.tmp",
                "pkg/node_modules/m/index.js",
                "build/inner.txt",
            ],
        );
        std::fs::write(root.join(".gitignore"), "build/\n*.skipme\n").unwrap();
        std::fs::write(root.join("pkg/deep/.gitignore"), "*.tmp\n").unwrap();
        let excludes = ["**/node_modules".to_owned()];
        let from = |start: &Path| {
            let mut named = BTreeSet::new();
            let scanned = scan_from(&root, start, &excludes, |path, _| {
                named.insert(rel(&root, path));
                ControlFlow::Continue(())
            })
            .unwrap();
            assert_eq!(scanned, Scanned::default());
            named
        };
        // The rules of the folders above apply below the start, and only what is below it is named.
        let expected: BTreeSet<String> =
            ["pkg/a.rs", "pkg/deep/.gitignore", "pkg/deep/b.rs"].into_iter().map(str::to_owned).collect();
        assert_eq!(from(&root.join("pkg")), expected);
        // The whole folder from its root is the scan's walk.
        assert_eq!(from(&root), walk(&root, &excludes).0);
        // An ignored folder, a file, a path that is not there or not under the root: nothing.
        for start in [root.join("build"), root.join("top.txt"), root.join("gone"), tmp.path().to_path_buf()] {
            assert!(from(&start).is_empty(), "{}", start.display());
        }
        // A link to a folder inside is not entered.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("pkg"), root.join("again")).unwrap();
            assert!(from(&root.join("again")).is_empty());
        }
    }

    #[test]
    fn the_scan_reads_no_file() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        write(&root, &["locked.txt", "open.txt", "shut/inner.txt"]);
        #[cfg(unix)]
        let restore = {
            use std::os::unix::fs::PermissionsExt;
            let set =
                |path: &Path, mode| std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
            set(&root.join("locked.txt"), 0o000);
            set(&root.join("shut"), 0o000);
            move |root: &Path| {
                set(&root.join("shut"), 0o700);
                set(&root.join("locked.txt"), 0o600);
            }
        };

        let mut sizes = Vec::new();
        let scanned = scan(&root, &[], |path, meta| {
            sizes.push((rel(&root, path), meta.len()));
            ControlFlow::Continue(())
        })
        .unwrap();
        // A file without the right to read it is named, with its size from `lstat`.
        assert!(sizes.contains(&("locked.txt".to_owned(), 1)), "{sizes:?}");
        assert!(sizes.contains(&("open.txt".to_owned(), 1)), "{sizes:?}");
        // A folder that cannot be read is said, not taken for empty (unless the user may read it anyway).
        if std::fs::read_dir(root.join("shut")).is_err() {
            assert_eq!(scanned.unread, vec![root.join("shut")]);
            assert_eq!(sizes.len(), 2, "{sizes:?}");
        }
        #[cfg(unix)]
        restore(&root);
    }
}
