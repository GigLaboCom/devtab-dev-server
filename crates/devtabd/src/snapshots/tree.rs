//! What the companion last saw of each file of a project — the index (§5.3) — and when its own watching of the project
//! began and last checked the whole folder (§5.2). Both live in the project's folder of the store, 0600 in 0700,
//! written whole through a temporary file, so they count in the store's room and go with a purge:
//!
//! - `snapshots/<project id>/tree.json`: `{"version":1,"savedMs":…,"files":{"src/app.ts":{"s":1204,"m":…,"h":"…"}}}`
//!   — each path relative to the root as the disk spells it, its size and modification time (`lstat`), and the
//!   SHA-256 of its content when the companion read it (a point, a check); kept in memory, written when it changed
//!   (at most once a minute, and when the companion stops), never more than [`MAX_TREE_FILES`] paths. It is a cache,
//!   not history: lost or broken, the next check of the whole project builds it again.
//! - `snapshots/<project id>/watch.json`: `{"version":1,"sinceMs":…,"checkedMs":…,"complete":true}` — written when a
//!   field changes. No file: the project's own watching never started.
//!
//! A file that does not parse, or of a newer version, is put aside as `.bad` (an earlier one replaced) and read as
//! absent. Nothing here reads or writes anything else.

use super::store::Point;
use crate::dirs::{ensure_private_dir, write_private};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// The index's file, in the project's folder of the store.
pub const TREE_FILE: &str = "tree.json";
/// The file of the project's watching, beside it.
pub const WATCH_FILE: &str = "watch.json";
/// The version of both files this companion writes and reads.
pub const VERSION: u32 = 1;
/// Most paths in a project's index; past it the index is not complete.
pub const MAX_TREE_FILES: usize = 200_000;
/// The most bytes read of either file.
const MAX_FILE_BYTES: u64 = 64 << 20;

/// What the companion last saw of one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Its size in bytes (`lstat`).
    #[serde(rename = "s")]
    pub size: u64,
    /// Its modification time, ms.
    #[serde(rename = "m")]
    pub mtime_ms: u64,
    /// The SHA-256 of its content (lowercase hexadecimal), when the companion read that content; absent when it did
    /// not, or keeps no text of the file.
    #[serde(rename = "h", default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// A project's index: path → what was last seen there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tree {
    files: BTreeMap<String, Entry>,
    /// Read from `tree.json` (false: there was none, or it was put aside).
    found: bool,
    /// A path was refused for [`MAX_TREE_FILES`] since the index was read.
    full: bool,
    /// Changed since it was read or last written.
    changed: bool,
    /// The folded spelling of each path → the paths spelled so (built at the first lookup that folds, then kept).
    folded: Option<HashMap<String, Vec<String>>>,
    limit: usize,
}

impl Default for Tree {
    fn default() -> Self {
        Self::with_limit(MAX_TREE_FILES)
    }
}

/// The folded spelling of a relative path: each name as `policy::fold` compares names.
fn fold_path(rel: &str) -> String {
    rel.split('/')
        .map(crate::policy::fold::fold)
        .collect::<Vec<_>>()
        .join("/")
}

impl Tree {
    fn with_limit(limit: usize) -> Self {
        Self {
            files: BTreeMap::new(),
            found: false,
            full: false,
            changed: false,
            folded: None,
            limit,
        }
    }

    /// Whether the index was read from its file (false: none, or put aside as broken or newer).
    pub fn found(&self) -> bool {
        self.found
    }

    /// Whether a path was refused since the index was read: more than [`MAX_TREE_FILES`] files.
    pub fn full(&self) -> bool {
        self.full
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn get(&self, rel: &str) -> Option<&Entry> {
        self.files.get(rel)
    }

    /// Every path and entry, in the order of the paths.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &Entry)> {
        self.files.iter()
    }

    /// Sets what was seen at `rel`; false when `rel` is new and the index holds [`MAX_TREE_FILES`] paths already
    /// (the index is then not complete).
    pub fn put(&mut self, rel: &str, entry: Entry) -> bool {
        if let Some(old) = self.files.get_mut(rel) {
            if *old != entry {
                *old = entry;
                self.changed = true;
            }
            return true;
        }
        if self.files.len() >= self.limit {
            self.full = true;
            return false;
        }
        self.files.insert(rel.to_owned(), entry);
        if let Some(folded) = &mut self.folded {
            folded
                .entry(fold_path(rel))
                .or_default()
                .push(rel.to_owned());
        }
        self.changed = true;
        true
    }

    /// Forgets the path `rel` and every path under it as a folder; what was there, in the order of the paths.
    pub fn remove(&mut self, rel: &str) -> Vec<(String, Entry)> {
        let mut gone = Vec::new();
        if let Some(entry) = self.files.remove(rel) {
            gone.push((rel.to_owned(), entry));
        }
        let under: Vec<String> = self.under(rel).map(|(k, _)| k.clone()).collect();
        for key in under {
            if let Some(entry) = self.files.remove(&key) {
                gone.push((key, entry));
            }
        }
        if !gone.is_empty() {
            self.changed = true;
            if let Some(folded) = &mut self.folded {
                for (key, _) in &gone {
                    let f = fold_path(key);
                    if let Some(keys) = folded.get_mut(&f) {
                        keys.retain(|k| k != key);
                        if keys.is_empty() {
                            folded.remove(&f);
                        }
                    }
                }
            }
        }
        gone
    }

    /// The paths under `rel` as a folder (not `rel` itself), in their order.
    pub fn under<'a>(&'a self, rel: &str) -> impl Iterator<Item = (&'a String, &'a Entry)> {
        let start = format!("{rel}/");
        // `0` follows `/`: every path that starts with `rel/` sorts before `rel0`.
        let end = format!("{rel}0");
        self.files.range(start..end)
    }

    /// Moves what was seen at `from`, and under it as a folder, to `to` (a rename the page made); the number of paths
    /// moved. A path that would pass [`MAX_TREE_FILES`] stays out.
    pub fn rename(&mut self, from: &str, to: &str) -> usize {
        let gone = self.remove(from);
        let moved = gone.len();
        for (key, entry) in gone {
            let new = format!("{to}{}", &key[from.len()..]);
            self.put(&new, entry);
        }
        moved
    }

    /// The path of the index spelled as `rel` once names are folded: `rel` itself when the index has it, else one
    /// spelled otherwise (for a path gone from a volume that does not tell case apart).
    pub fn find_folded(&mut self, rel: &str) -> Option<String> {
        if self.files.contains_key(rel) {
            return Some(rel.to_owned());
        }
        let folded = self.folded.get_or_insert_with(|| {
            let mut map: HashMap<String, Vec<String>> = HashMap::new();
            for key in self.files.keys() {
                map.entry(fold_path(key)).or_default().push(key.clone());
            }
            map
        });
        folded
            .get(&fold_path(rel))
            .and_then(|keys| keys.first().cloned())
    }

    /// Takes the content of the latest point of each indexed path whose point is newer than when the index was
    /// written (`saved_ms`) — a point kept after the index was last written, before a stop — when that point holds the
    /// file after a change (not a copy taken before a write, not one without content). The number of paths taken.
    pub fn fill_from_points(&mut self, points: &[Point], saved_ms: u64) -> usize {
        let mut latest: HashMap<&str, &str> = HashMap::new();
        for p in points {
            if p.time_ms <= saved_ms || p.label.starts_with("Before ") {
                continue;
            }
            match p.sha256.as_deref() {
                Some(sha) => latest.insert(p.path.as_str(), sha),
                None => latest.remove(p.path.as_str()),
            };
        }
        let mut taken = 0;
        for (path, sha) in latest {
            if let Some(entry) = self.files.get_mut(path)
                && entry.sha256.as_deref() != Some(sha)
            {
                entry.sha256 = Some(sha.to_owned());
                self.changed = true;
                taken += 1;
            }
        }
        taken
    }
}

/// `watch.json`: when the project's own watching began and last checked the whole folder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Watched {
    /// When the companion's own watching of the project first recorded: from then on the server's history of it is
    /// not served. Set once; again after a purge and after a return from the server's history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<u64>,
    /// When the last check of the whole project ended (where a gap of lost events begins).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_ms: Option<u64>,
    /// False until the first walk reached its end, and when the index passed [`MAX_TREE_FILES`].
    #[serde(default)]
    pub complete: bool,
}

#[derive(Serialize)]
struct TreeOut<'a> {
    version: u32,
    #[serde(rename = "savedMs")]
    saved_ms: u64,
    files: &'a BTreeMap<String, Entry>,
}

#[derive(Deserialize)]
struct TreeIn {
    version: u32,
    #[serde(rename = "savedMs", default)]
    saved_ms: u64,
    files: BTreeMap<String, Entry>,
}

#[derive(Serialize, Deserialize)]
struct WatchedFile {
    version: u32,
    #[serde(flatten)]
    watched: Watched,
    #[serde(flatten)]
    other: serde_json::Map<String, serde_json::Value>,
}

/// One project's index and watching, as loaded.
struct Loaded {
    tree: Tree,
    /// When `tree.json` was last written (`savedMs`), 0 when never.
    saved_ms: u64,
    watched: Option<Watched>,
    /// Keys of `watch.json` of a later version, kept.
    other: serde_json::Map<String, serde_json::Value>,
}

/// The index and watching of every project, kept in memory once read.
pub struct Trees {
    root: PathBuf,
    projects: Mutex<HashMap<String, Loaded>>,
    limit: usize,
}

/// The project's folder in the store, for a project id only.
fn folder_of(root: &Path, project: &str) -> io::Result<PathBuf> {
    devtab_server_client::Window::for_project(project)
        .map(|_| root.join(project))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a project id"))
}

/// The bytes of `path` (never through a symlink), `None` when it is not there or cannot be read.
fn read_file(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    crate::sys::open_read_nofollow(path)
        .ok()?
        .take(MAX_FILE_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

/// Puts a file that did not parse, or of a newer version, aside as `<name>.bad`, replacing an earlier one.
fn put_aside(dir: &Path, name: &str, project: &str) {
    let _ = std::fs::rename(dir.join(name), dir.join(format!("{name}.bad")));
    tracing::debug!("{project}: {name} did not parse or is of a newer version; kept as {name}.bad");
}

impl Trees {
    pub fn new(root: PathBuf) -> Self {
        Self::with_limit(root, MAX_TREE_FILES)
    }

    fn with_limit(root: PathBuf, limit: usize) -> Self {
        Self {
            root,
            projects: Mutex::new(HashMap::new()),
            limit,
        }
    }

    fn load(&self, project: &str) -> io::Result<Loaded> {
        let dir = folder_of(&self.root, project)?;
        let mut tree = Tree::with_limit(self.limit);
        let mut saved_ms = 0;
        if let Some(bytes) = read_file(&dir.join(TREE_FILE)) {
            match serde_json::from_slice::<TreeIn>(&bytes) {
                Ok(read) if read.version <= VERSION => {
                    tree.files = read.files;
                    tree.found = true;
                    saved_ms = read.saved_ms;
                }
                _ => put_aside(&dir, TREE_FILE, project),
            }
        }
        let (watched, other) = read_file(&dir.join(WATCH_FILE)).map_or_default(|bytes| {
            match serde_json::from_slice::<WatchedFile>(&bytes) {
                Ok(read) if read.version <= VERSION => (Some(read.watched), read.other),
                _ => {
                    put_aside(&dir, WATCH_FILE, project);
                    (None, serde_json::Map::new())
                }
            }
        });
        Ok(Loaded {
            tree,
            saved_ms,
            watched,
            other,
        })
    }

    /// Runs `f` on the project's index, read first when it is not in memory yet; when the index refused a path for
    /// its limit, the project's watching is noted as not complete. `f` also gets when `tree.json` was last written.
    pub fn with<T>(&self, project: &str, f: impl FnOnce(&mut Tree, u64) -> T) -> io::Result<T> {
        let mut projects = self.projects.lock().unwrap_or_else(PoisonError::into_inner);
        if !projects.contains_key(project) {
            let loaded = self.load(project)?;
            projects.insert(project.to_owned(), loaded);
        }
        let Some(loaded) = projects.get_mut(project) else {
            return Err(io::Error::other("the index was not kept"));
        };
        let out = f(&mut loaded.tree, loaded.saved_ms);
        if loaded.tree.full
            && let Some(watched) = loaded.watched.filter(|w| w.complete)
        {
            let next = Watched {
                complete: false,
                ..watched
            };
            self.write_watched(project, &next, &loaded.other)?;
            loaded.watched = Some(next);
        }
        Ok(out)
    }

    /// The project's watching, `None` when it never started.
    pub fn watched(&self, project: &str) -> io::Result<Option<Watched>> {
        self.with(project, |_, _| ())?;
        let projects = self.projects.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(projects.get(project).and_then(|l| l.watched))
    }

    /// Changes the project's watching (a new one when it never started) and writes it when it changed.
    pub fn set_watched(&self, project: &str, f: impl FnOnce(&mut Watched)) -> io::Result<Watched> {
        self.with(project, |_, _| ())?;
        let mut projects = self.projects.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(loaded) = projects.get_mut(project) else {
            return Err(io::Error::other("the index was not kept"));
        };
        let mut next = loaded.watched.unwrap_or_default();
        f(&mut next);
        if loaded.watched != Some(next) {
            self.write_watched(project, &next, &loaded.other)?;
            loaded.watched = Some(next);
        }
        Ok(next)
    }

    fn write_watched(
        &self,
        project: &str,
        watched: &Watched,
        other: &serde_json::Map<String, serde_json::Value>,
    ) -> io::Result<()> {
        let dir = folder_of(&self.root, project)?;
        ensure_private_dir(&self.root)?;
        ensure_private_dir(&dir)?;
        let text = serde_json::to_vec(&WatchedFile {
            version: VERSION,
            watched: *watched,
            other: other.clone(),
        })
        .map_err(io::Error::other)?;
        write_private(&dir.join(WATCH_FILE), &text)
    }

    /// Writes the project's index when it changed since it was read or last written; whether it wrote.
    pub fn save(&self, project: &str, now_ms: u64) -> io::Result<bool> {
        let mut projects = self.projects.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(loaded) = projects.get_mut(project) else {
            return Ok(false);
        };
        if !loaded.tree.changed {
            return Ok(false);
        }
        let dir = folder_of(&self.root, project)?;
        ensure_private_dir(&self.root)?;
        ensure_private_dir(&dir)?;
        let text = serde_json::to_vec(&TreeOut {
            version: VERSION,
            saved_ms: now_ms,
            files: &loaded.tree.files,
        })
        .map_err(io::Error::other)?;
        write_private(&dir.join(TREE_FILE), &text)?;
        loaded.tree.changed = false;
        loaded.saved_ms = now_ms;
        Ok(true)
    }

    /// Writes the index of every project in memory that changed; how many it wrote. A project whose index cannot be
    /// written keeps it in memory, to be written next time.
    pub fn save_all(&self, now_ms: u64) -> usize {
        let projects: Vec<String> = self
            .projects
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect();
        let mut written = 0;
        for project in projects {
            match self.save(&project, now_ms) {
                Ok(true) => written += 1,
                Ok(false) => {}
                Err(e) => tracing::warn!("{project}: the index cannot be written: {}", e.kind()),
            }
        }
        written
    }

    /// Forgets a project's index and watching in memory (its folder was removed).
    pub fn forget(&self, project: &str) {
        self.projects
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(project);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: &str = "p_abcdefgh23";

    fn temp(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("devtabd-tree-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn entry(size: u64, mtime_ms: u64, sha: Option<&str>) -> Entry {
        Entry {
            size,
            mtime_ms,
            sha256: sha.map(str::to_owned),
        }
    }

    fn sha(c: char) -> String {
        std::iter::repeat_n(c, 64).collect()
    }

    fn mode(p: &Path) -> u32 {
        crate::sys::privacy_mode(p, &std::fs::metadata(p).unwrap())
    }

    #[test]
    fn the_index_and_the_watching_are_written_privately_and_read_back() {
        let dir = temp("round");
        let trees = Trees::new(dir.join("snapshots"));
        assert!(trees.watched(P).unwrap().is_none());
        let h = sha('a');
        trees
            .with(P, |t, saved| {
                assert!(!t.found() && t.is_empty() && saved == 0);
                t.put("src/app.ts", entry(1204, 1_797_152_500_123, Some(&h)));
                t.put("docs/a.png", entry(48_211, 1_797_120_000_000, None));
            })
            .unwrap();
        trees
            .set_watched(P, |w| {
                w.since_ms = Some(1_797_152_520_000);
                w.checked_ms = Some(1_797_170_520_000);
                w.complete = true;
            })
            .unwrap();
        assert!(trees.save(P, 1_797_170_600_000).unwrap());
        let folder = dir.join("snapshots").join(P);
        assert_eq!(
            std::fs::read_to_string(folder.join(TREE_FILE)).unwrap(),
            format!(
                "{{\"version\":1,\"savedMs\":1797170600000,\"files\":{{\"docs/a.png\":{{\"s\":48211,\"m\":1797120000000}},\
                 \"src/app.ts\":{{\"s\":1204,\"m\":1797152500123,\"h\":\"{h}\"}}}}}}"
            )
        );
        assert_eq!(
            std::fs::read_to_string(folder.join(WATCH_FILE)).unwrap(),
            "{\"version\":1,\"sinceMs\":1797152520000,\"checkedMs\":1797170520000,\"complete\":true}"
        );
        assert_eq!(mode(&folder), 0o700);
        assert_eq!(mode(&folder.join(TREE_FILE)), 0o600);
        assert_eq!(mode(&folder.join(WATCH_FILE)), 0o600);
        // Another companion reads them back.
        let again = Trees::new(dir.join("snapshots"));
        let (found, saved, app) = again
            .with(P, |t, saved| {
                (t.found(), saved, t.get("src/app.ts").cloned())
            })
            .unwrap();
        assert!(found);
        assert_eq!(saved, 1_797_170_600_000);
        assert_eq!(app, Some(entry(1204, 1_797_152_500_123, Some(&h))));
        assert_eq!(
            again.watched(P).unwrap(),
            Some(Watched {
                since_ms: Some(1_797_152_520_000),
                checked_ms: Some(1_797_170_520_000),
                complete: true,
            })
        );
        assert!(again.with("../x", |_, _| ()).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_broken_or_newer_file_is_put_aside_and_read_as_absent() {
        let dir = temp("bad");
        let folder = dir.join("snapshots").join(P);
        std::fs::create_dir_all(&folder).unwrap();
        for (label, tree, watch) in [
            (
                "broken",
                "{\"version\":1,\"files\":{\"a\":{\"s\":1",
                "{\"version\":",
            ),
            (
                "newer",
                "{\"version\":2,\"files\":{}}",
                "{\"version\":2,\"sinceMs\":5,\"complete\":true}",
            ),
        ] {
            std::fs::write(folder.join(TREE_FILE), tree).unwrap();
            std::fs::write(folder.join(WATCH_FILE), watch).unwrap();
            let trees = Trees::new(dir.join("snapshots"));
            assert!(!trees.with(P, |t, _| t.found()).unwrap(), "{label}");
            assert!(trees.watched(P).unwrap().is_none(), "{label}");
            assert!(!folder.join(TREE_FILE).exists(), "{label}");
            // The earlier .bad is replaced.
            assert_eq!(
                std::fs::read_to_string(folder.join("tree.json.bad")).unwrap(),
                tree,
                "{label}"
            );
            assert_eq!(
                std::fs::read_to_string(folder.join("watch.json.bad")).unwrap(),
                watch,
                "{label}"
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_rename_moves_a_file_or_every_file_under_a_folder() {
        let mut t = Tree::default();
        for rel in [
            "src/a.ts",
            "src/w/b.ts",
            "src/w/deep/c.ts",
            "src/w.ts",
            "src/wx/d.ts",
        ] {
            t.put(rel, entry(1, 2, None));
        }
        assert_eq!(t.rename("src/a.ts", "lib/a.ts"), 1);
        assert_eq!(t.rename("src/w", "src/parts"), 2);
        assert_eq!(t.rename("src/nothing", "src/else"), 0);
        let keys: Vec<&str> = t.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            [
                "lib/a.ts",
                "src/parts/b.ts",
                "src/parts/deep/c.ts",
                "src/w.ts",
                "src/wx/d.ts"
            ]
        );
    }

    #[test]
    fn a_folder_s_paths_go_with_it_and_only_its_own() {
        let mut t = Tree::default();
        for rel in [
            "a/x.txt",
            "a/b/y.txt",
            "a.txt",
            "a-b/z.txt",
            "a0/w.txt",
            "ab/v.txt",
        ] {
            t.put(rel, entry(1, 2, None));
        }
        let gone: Vec<String> = t.remove("a").into_iter().map(|(k, _)| k).collect();
        assert_eq!(gone, ["a/b/y.txt", "a/x.txt"]);
        let gone: Vec<String> = t.remove("a.txt").into_iter().map(|(k, _)| k).collect();
        assert_eq!(gone, ["a.txt"]);
        assert!(t.remove("nothing").is_empty());
        let keys: Vec<&str> = t.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["a-b/z.txt", "a0/w.txt", "ab/v.txt"]);
    }

    #[test]
    fn a_gone_path_is_found_in_another_spelling() {
        let mut t = Tree::default();
        t.put("Src/README.md", entry(1, 2, None));
        t.put("src/cafe\u{301}.txt", entry(1, 2, None));
        assert_eq!(
            t.find_folded("Src/README.md").as_deref(),
            Some("Src/README.md")
        );
        assert_eq!(
            t.find_folded("src/readme.MD").as_deref(),
            Some("Src/README.md")
        );
        assert_eq!(
            t.find_folded("SRC/CAF\u{c9}.TXT").as_deref(),
            Some("src/cafe\u{301}.txt")
        );
        assert_eq!(t.find_folded("src/other.md"), None);
        // Kept as the index changes.
        t.put("Docs/Guide.md", entry(1, 2, None));
        assert_eq!(
            t.find_folded("docs/guide.md").as_deref(),
            Some("Docs/Guide.md")
        );
        t.remove("Src");
        assert_eq!(t.find_folded("src/readme.md"), None);
    }

    #[test]
    fn past_its_limit_the_index_takes_no_new_path_and_the_watching_is_not_complete() {
        let dir = temp("full");
        let trees = Trees::with_limit(dir.join("snapshots"), 3);
        trees.set_watched(P, |w| w.complete = true).unwrap();
        let stored = trees
            .with(P, |t, _| {
                (0..3).all(|i| t.put(&format!("f{i}"), entry(1, 2, None)))
                    && t.put("f0", entry(9, 9, None))
                    && !t.full()
            })
            .unwrap();
        assert!(stored);
        assert!(trees.watched(P).unwrap().unwrap().complete);
        assert!(
            !trees
                .with(P, |t, _| t.put("f3", entry(1, 2, None)))
                .unwrap()
        );
        assert!(trees.with(P, |t, _| t.full() && t.len() == 3).unwrap());
        assert!(!trees.watched(P).unwrap().unwrap().complete);
        let again = Trees::new(dir.join("snapshots"));
        assert!(!again.watched(P).unwrap().unwrap().complete);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn point(path: &str, label: &str, time_ms: u64, sha: Option<&str>) -> Point {
        Point {
            point: format!("c:{}@{time_ms}", sha.unwrap_or("none")),
            time_ms,
            path: path.into(),
            label: label.into(),
            method: "test".into(),
            kind: if sha.is_some() { "file" } else { "none" }.into(),
            sha256: sha.map(str::to_owned),
            size: None,
            group: None,
        }
    }

    #[test]
    fn hashes_are_taken_from_the_points_kept_after_the_index_was_written() {
        let (old, new, before) = (sha('1'), sha('2'), sha('3'));
        let mut t = Tree::default();
        for rel in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"] {
            t.put(rel, entry(1, 2, Some(&old)));
        }
        t.put("f.txt", entry(1, 2, None));
        let points = [
            // Older than the index: already in it.
            point("a.txt", "External change", 900, Some(&new)),
            // Newer: taken.
            point("b.txt", "External change", 1100, Some(&new)),
            point("f.txt", "Saved", 1200, Some(&new)),
            // A copy before a write holds the file before it: not taken.
            point("c.txt", "Before save", 1100, Some(&before)),
            // The latest point has no content: nothing to take.
            point("d.txt", "External change", 1100, Some(&new)),
            point("d.txt", "Deleted", 1300, None),
            // Not in the index.
            point("z.txt", "External change", 1100, Some(&new)),
        ];
        assert_eq!(t.fill_from_points(&points, 1000), 2);
        let h = |rel: &str| t.get(rel).unwrap().sha256.clone();
        assert_eq!(h("a.txt"), Some(old.clone()));
        assert_eq!(h("b.txt"), Some(new.clone()));
        assert_eq!(h("f.txt"), Some(new.clone()));
        assert_eq!(h("c.txt"), Some(old.clone()));
        assert_eq!(h("d.txt"), Some(old.clone()));
        assert_eq!(h("e.txt"), Some(old));
        assert!(t.get("z.txt").is_none());
    }

    #[test]
    fn the_index_is_written_only_when_it_changed() {
        let dir = temp("changed");
        let trees = Trees::new(dir.join("snapshots"));
        let file = dir.join("snapshots").join(P).join(TREE_FILE);
        // Nothing read, nothing changed: nothing written.
        assert!(!trees.save(P, 1).unwrap());
        trees.with(P, |_, _| ()).unwrap();
        assert!(!trees.save(P, 2).unwrap());
        assert!(!file.exists());
        trees
            .with(P, |t, _| t.put("a.txt", entry(1, 2, None)))
            .unwrap();
        assert_eq!(trees.save_all(3), 1);
        assert!(file.exists());
        // The same again changes nothing; the file is not written again.
        std::fs::remove_file(&file).unwrap();
        trees
            .with(P, |t, _| t.put("a.txt", entry(1, 2, None)))
            .unwrap();
        assert_eq!(trees.save_all(4), 0);
        assert!(!file.exists());
        trees
            .with(P, |t, _| t.put("a.txt", entry(5, 6, None)))
            .unwrap();
        assert!(trees.save(P, 5).unwrap());
        assert!(file.exists());
        // Forgotten (a purge removed the folder): read again from what is on disk.
        std::fs::remove_dir_all(dir.join("snapshots").join(P)).unwrap();
        trees.forget(P);
        assert!(!trees.with(P, |t, _| t.found()).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn keys_of_a_later_version_are_passed_over_and_those_of_the_watching_stay() {
        let dir = temp("later");
        let folder = dir.join("snapshots").join(P);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join(TREE_FILE),
            r#"{"version":1,"savedMs":4,"later":1,"files":{"a":{"s":1,"m":2,"later":3}}}"#,
        )
        .unwrap();
        std::fs::write(
            folder.join(WATCH_FILE),
            r#"{"version":1,"sinceMs":5,"complete":true,"later":{"a":1}}"#,
        )
        .unwrap();
        let trees = Trees::new(dir.join("snapshots"));
        assert!(trees.with(P, |t, _| t.found()).unwrap());
        trees.set_watched(P, |w| w.checked_ms = Some(6)).unwrap();
        let written: serde_json::Value =
            serde_json::from_slice(&std::fs::read(folder.join(WATCH_FILE)).unwrap()).unwrap();
        assert_eq!(
            written,
            serde_json::json!({"version": 1, "sinceMs": 5, "checkedMs": 6, "complete": true, "later": {"a": 1}})
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
