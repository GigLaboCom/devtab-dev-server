//! The store of the companion's own copies (§7.3) and the editing sessions that decide when a "before" copy is
//! taken (§8.6а, S16).
//!
//! `snapshots/<project id>/points.jsonl` lists the points (when, which path, why, the content's SHA-256 and size)
//! and `snapshots/<project id>/blobs/` holds the contents ([`super::blob`]); folders 0700, files 0600. Every write
//! from the browser records a point first; the baseline, the reconciliation after a stop and the top-up beyond the
//! server's limits record theirs (`super::baseline`, `super::reconcile`, `super::topup`). Retention rewrites the
//! index and removes the contents no point refers to any more (`super::retention`); a purge removes the project's
//! folder (`super::purge`). `snapshots/<project id>/marks.jsonl` holds the project's marks ([`super::marks`]), under
//! the same lock as the points. `snapshots/<project id>/renames.jsonl` holds the links of the renames the page made
//! ([`super::renames`]), one line each, appended under the same lock; a link goes with its anchor, the copy "Before
//! rename" ([`Store::retain_renames`]).
//!
//! A session is the supervisor's, never the page's: a file's session ends after `limits.editSessionMs` without a
//! write to it. One copy is taken when a session starts, and another whenever the file on disk is no longer what the
//! companion last wrote (someone else changed it) — so a page that sends a new `session` with every save gets no
//! more copies, and an outside change is never overwritten without a copy.

use super::blob;
use super::marks::{self, MarkError, MarkLine, StoredMark};
pub use super::renames::Rename;
use crate::dirs::{ensure_private_dir, open_private_append};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// The label of the copy taken before a rename from the page: the anchor of the rename's link.
pub const BEFORE_RENAME: &str = "Before rename";
/// The file of a project's links of renames, in its folder of the store.
const RENAMES: &str = "renames.jsonl";

/// A project's links as last read, with the size and time of the file they were read from.
struct ReadRenames {
    stamp: (u64, Option<std::time::SystemTime>),
    links: Vec<Rename>,
}

/// What was at the path before a write.
pub enum Before<'a> {
    /// A file's bytes: kept.
    Bytes(&'a [u8]),
    /// Nothing (a file or folder about to be created).
    Nothing,
    /// A folder (renamed): its files move with it, nothing is overwritten.
    Folder,
    /// A file whose content is not kept: binary or above the text limit (renaming moves it unchanged).
    NotKept { size: u64 },
}

/// One point of the store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    /// `c:<sha256>@<ms>` (`c:none@<ms>` without content): the form of a history point of the API.
    pub point: String,
    pub time_ms: u64,
    /// The canonical path relative to the project root.
    pub path: String,
    /// `Before edit`, `Before save`, `Before create`, `Before rename`, `Before delete`, `Before rollback`,
    /// `Before restore`, `Uncommitted when added`, `Uncommitted when made writable`, `Changed while away`,
    /// `Deleted while away`, `External change`.
    pub label: String,
    /// The method that wrote, or what took the copy (`baseline`, `reconcile`, `top-up`).
    pub method: String,
    /// `file`, `folder` or `none`.
    pub kind: String,
    pub sha256: Option<String>,
    pub size: Option<u64>,
    /// The action that took this point with others (D77), named as the history shows it (`Before switching init →
    /// main`): the points of one action have the same `group` and `time_ms`. Absent for a point of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// What retention reads of one line of the index: its time, label, content and group, nothing else. A line it reads
/// this way is written back as it was read; a field or a kind of record it does not know is kept as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecordView {
    /// `timeMs`, when it is a number; a record without one is never removed by retention.
    pub time_ms: Option<u64>,
    pub label: Option<String>,
    /// `sha256`: the only way a record refers to a content in `blobs/`.
    pub sha256: Option<String>,
    /// `group`: with the time, the key of the action whose copies are kept or removed together.
    pub group: Option<String>,
}

impl RecordView {
    fn of(object: &serde_json::Map<String, serde_json::Value>) -> Self {
        Self {
            time_ms: object.get("timeMs").and_then(serde_json::Value::as_u64),
            label: object
                .get("label")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            sha256: object
                .get("sha256")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            group: object
                .get("group")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
        }
    }
}

/// What one pass of retention over a project did (or, not applied, would do).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Retained {
    /// Records removed.
    pub removed: usize,
    /// Bytes of the contents only the removed records referred to.
    pub removed_bytes: u64,
    /// Lines that are not a JSON object (cut short by a crash), dropped when the index is written again.
    pub broken: usize,
    /// Records without a time, kept.
    pub untimed: usize,
}

/// The store, for every project.
pub struct Store {
    root: PathBuf,
    /// Bytes of the whole store, counted once and then kept up to date.
    used: Mutex<Option<u64>>,
    write: Mutex<()>,
    /// The projects whose contents no record refers to were removed since this process started: the first
    /// retention of each removes them even when it removes no record (what a crash between writing the index and
    /// removing the contents left).
    swept: Mutex<std::collections::HashSet<String>>,
    /// The links of each project as last read: every `history.file` reads them, and they are read again only when
    /// the file changed (its size or time, or a write of this process).
    renames_read: Mutex<HashMap<String, ReadRenames>>,
    /// The time of each project's latest group (`None`: it has none), once read from its index: a new group takes the
    /// next millisecond without reading the index again ([`Store::begin_group`]).
    last_group: Mutex<HashMap<String, Option<u64>>>,
    /// Appends to an index of points (each with its `fsync`) since the store was made, for the tests' counts.
    index_writes: std::sync::atomic::AtomicU64,
    /// Counts each point recorded: a day with one is a working session (`super::report`).
    report: Arc<super::report::Report>,
}

/// One point of a batch recorded by [`Store::record_many`].
pub struct NewPoint<'a> {
    /// The canonical path relative to the project root.
    pub path: &'a str,
    pub label: &'a str,
    pub method: &'a str,
    pub before: Before<'a>,
    pub time_ms: u64,
    /// The action that took this point with others (D77); `None` for a point of its own.
    pub group: Option<&'a str>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Bytes of the files under `dir` (nothing is followed through a symlink).
pub fn folder_bytes(dir: &Path) -> u64 {
    tree_bytes(dir)
}

fn tree_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => tree_bytes(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

/// A project's id, or an open file's: the copies of an open file are kept in a folder of its own,
/// `snapshots/<file id>/` (path `""` in its points).
fn valid_project(id: &str) -> bool {
    devtab_server_client::Window::for_project(id).is_some() || crate::open_files::valid_id(id)
}

impl Store {
    /// A store whose points are counted by a report of its own that is never written (tests).
    pub fn new(root: PathBuf) -> Self {
        Self::with_report(root, Arc::new(super::report::Report::in_memory(0)))
    }

    /// A store whose points are counted in the supervisor's history report.
    pub fn with_report(root: PathBuf, report: Arc<super::report::Report>) -> Self {
        Self {
            root,
            used: Mutex::new(None),
            write: Mutex::new(()),
            swept: Mutex::new(std::collections::HashSet::new()),
            renames_read: Mutex::new(HashMap::new()),
            last_group: Mutex::new(HashMap::new()),
            index_writes: std::sync::atomic::AtomicU64::new(0),
            report,
        }
    }

    fn project_dir(&self, project: &str) -> io::Result<PathBuf> {
        if valid_project(project) {
            Ok(self.root.join(project))
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a project id",
            ))
        }
    }

    /// Bytes the store takes now.
    pub fn used_bytes(&self) -> u64 {
        *lock(&self.used).get_or_insert_with(|| tree_bytes(&self.root))
    }

    /// Records a point before a write: the content (when there is one) first, then the line of the index.
    pub fn record(
        &self,
        project: &str,
        path: &str,
        label: &str,
        method: &str,
        before: &Before<'_>,
        now_ms: u64,
    ) -> io::Result<Point> {
        self.record_in(project, path, label, method, before, now_ms, None)
    }

    /// [`Store::record`] of a point of the action `group` (D77).
    // The point's whole description; a struct would only rename these.
    #[allow(clippy::too_many_arguments)]
    pub fn record_in(
        &self,
        project: &str,
        path: &str,
        label: &str,
        method: &str,
        before: &Before<'_>,
        now_ms: u64,
        group: Option<&str>,
    ) -> io::Result<Point> {
        let one = NewPoint {
            path,
            label,
            method,
            before: match before {
                Before::Bytes(bytes) => Before::Bytes(bytes),
                Before::Nothing => Before::Nothing,
                Before::Folder => Before::Folder,
                Before::NotKept { size } => Before::NotKept { size: *size },
            },
            time_ms: now_ms,
            group,
        };
        self.record_many(project, std::slice::from_ref(&one))?
            .pop()
            .ok_or_else(|| io::Error::other("no point was recorded"))
    }

    /// Records several points of a project at once: the content of each (when there is one) first, then all their
    /// lines of the index in the order given, with one append and one `fsync`. Nothing is written for none.
    pub fn record_many(&self, project: &str, points: &[NewPoint<'_>]) -> io::Result<Vec<Point>> {
        let dir = self.project_dir(project)?;
        if points.is_empty() {
            return Ok(Vec::new());
        }
        let _guard = lock(&self.write);
        let used = self.used_bytes();
        ensure_private_dir(&self.root)?;
        ensure_private_dir(&dir)?;
        let mut added = 0;
        let mut lines = String::new();
        let mut recorded = Vec::with_capacity(points.len());
        for p in points {
            let (kind, sha, size) = match p.before {
                Before::Bytes(bytes) => {
                    let stored = blob::put(&dir.join("blobs"), bytes)?;
                    added += stored.added_bytes;
                    ("file", Some(stored.sha256), Some(bytes.len() as u64))
                }
                Before::Nothing => ("none", None, None),
                Before::Folder => ("folder", None, None),
                Before::NotKept { size } => ("file", None, Some(size)),
            };
            let point = Point {
                point: format!("c:{}@{}", sha.as_deref().unwrap_or("none"), p.time_ms),
                time_ms: p.time_ms,
                path: p.path.to_owned(),
                label: p.label.to_owned(),
                method: p.method.to_owned(),
                kind: kind.to_owned(),
                sha256: sha,
                size,
                group: p.group.map(str::to_owned),
            };
            lines.push_str(&serde_json::to_string(&point).map_err(io::Error::other)?);
            lines.push('\n');
            recorded.push(point);
        }
        let mut index = open_private_append(&dir.join("points.jsonl"))?;
        index.write_all(lines.as_bytes())?;
        index.sync_all()?;
        self.index_writes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *lock(&self.used) = Some(used + added + lines.len() as u64);
        // Kept only once read from the index: until then the index holds it, these points too.
        if let Some(last) = lock(&self.last_group).get_mut(project) {
            for p in points.iter().filter(|p| p.group.is_some()) {
                *last = Some(last.map_or(p.time_ms, |l| l.max(p.time_ms)));
            }
        }
        for p in points {
            self.report.point(project, p.time_ms);
        }
        Ok(recorded)
    }

    /// Appends to an index of points since the store was made (each one append and one `fsync`).
    pub fn index_writes(&self) -> u64 {
        self.index_writes.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The time of a new group of the project's points: `now_ms`, or one millisecond after the latest group's when that
    /// is not earlier — so that no two groups of a project share a time, and a group's key (`group`, `time_ms`) is one.
    /// Every copy of the action is then kept with this time ([`Store::record_in`]); the actions that keep a group hold
    /// the project's one write at a time throughout, so no other group comes in between. The latest group's time is
    /// read from the index once, then kept in memory as points of groups are recorded.
    pub fn begin_group(&self, project: &str, now_ms: u64) -> u64 {
        let _guard = lock(&self.write);
        let mut known = lock(&self.last_group);
        let last = *known.entry(project.to_owned()).or_insert_with(|| {
            self.points(project)
                .iter()
                .filter(|p| p.group.is_some())
                .map(|p| p.time_ms)
                .max()
        });
        last.map_or(now_ms, |last| now_ms.max(last.saturating_add(1)))
    }

    /// Every point of a project, oldest first.
    pub fn points(&self, project: &str) -> Vec<Point> {
        let Ok(dir) = self.project_dir(project) else {
            return Vec::new();
        };
        std::fs::read_to_string(dir.join("points.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    /// The bytes kept for a point's content.
    pub fn content(&self, project: &str, sha256: &str) -> io::Result<Vec<u8>> {
        blob::get(&self.project_dir(project)?.join("blobs"), sha256)
    }

    /// The content of the latest point of each path that has one (`None` for a point without content).
    pub fn last_contents(&self, project: &str) -> HashMap<String, Option<String>> {
        let mut last = HashMap::new();
        for p in self.points(project) {
            last.insert(p.path, p.sha256);
        }
        last
    }

    /// The point a history point of the API names: its content (`None` for none), time and path.
    pub fn find(
        &self,
        project: &str,
        sha: Option<&str>,
        time_ms: u64,
        path: &str,
    ) -> Option<Point> {
        self.points(project)
            .into_iter()
            .rev()
            .find(|p| p.time_ms == time_ms && p.path == path && p.sha256.as_deref() == sha)
    }

    /// Bytes the project's folder takes.
    pub fn project_bytes(&self, project: &str) -> u64 {
        self.project_dir(project).map_or(0, |d| tree_bytes(&d))
    }

    /// Keeps the records `keep` marks (it gets them in the index's order, oldest first) and removes the contents no
    /// kept record refers to by its `sha256`. The index is read line by line: a line that is a JSON object is seen
    /// as a [`RecordView`] and, when kept, written back byte for byte as it was read; a line that is not (cut short
    /// by a crash) is dropped when the index is written again. Nothing is written when no record goes — but the
    /// first pass over a project after the process started removes the contents no record refers to all the same.
    /// With `apply` false nothing changes: the answer is what would go.
    pub fn retain(
        &self,
        project: &str,
        keep: &dyn Fn(&[RecordView]) -> Vec<bool>,
        apply: bool,
    ) -> io::Result<Retained> {
        let dir = self.project_dir(project)?;
        let _guard = lock(&self.write);
        let text = match std::fs::read(dir.join("points.jsonl")) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        let mut lines: Vec<&[u8]> = Vec::new();
        let mut views = Vec::new();
        let mut broken = 0;
        for line in text.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
            match serde_json::from_slice::<serde_json::Value>(line) {
                Ok(serde_json::Value::Object(object)) => {
                    lines.push(line);
                    views.push(RecordView::of(&object));
                }
                _ => broken += 1,
            }
        }
        let mask = keep(&views);
        if mask.len() != views.len() {
            return Ok(Retained::default());
        }
        let removed = mask.iter().filter(|k| !**k).count();
        let referenced: std::collections::HashSet<&str> = views
            .iter()
            .zip(&mask)
            .filter_map(|(v, k)| if *k { v.sha256.as_deref() } else { None })
            .collect();
        let blobs = dir.join("blobs");
        let gone: std::collections::HashSet<&str> = views
            .iter()
            .zip(&mask)
            .filter_map(|(v, k)| if *k { None } else { v.sha256.as_deref() })
            .filter(|sha| !referenced.contains(sha) && blob::valid_sha(sha))
            .collect();
        let removed_bytes = gone
            .iter()
            .map(|sha| std::fs::symlink_metadata(blob::path_of(&blobs, sha)).map_or(0, |m| m.len()))
            .sum();
        let retained = Retained {
            removed,
            removed_bytes,
            broken: if removed > 0 { broken } else { 0 },
            untimed: views.iter().filter(|v| v.time_ms.is_none()).count(),
        };
        if !apply {
            return Ok(retained);
        }
        let first = lock(&self.swept).insert(project.to_owned());
        if removed > 0 {
            let mut kept = Vec::with_capacity(text.len());
            for (line, _) in lines.iter().zip(&mask).filter(|(_, k)| **k) {
                kept.extend_from_slice(line);
                kept.push(b'\n');
            }
            crate::dirs::write_private(&dir.join("points.jsonl"), &kept)?;
        }
        if removed > 0 || first {
            blob::remove_unreferenced(&blobs, &referenced)?;
            *lock(&self.used) = None;
        }
        Ok(retained)
    }

    /// Every mark of a project, oldest first; a line that is not one of this version's marks is left out.
    pub fn marks(&self, project: &str) -> Vec<StoredMark> {
        self.mark_lines(project)
            .into_iter()
            .filter_map(|l| l.mark)
            .collect()
    }

    /// Every line of a project's marks that is a JSON object, of any version, oldest first.
    pub fn mark_lines(&self, project: &str) -> Vec<MarkLine> {
        let Ok(dir) = self.project_dir(project) else {
            return Vec::new();
        };
        marks::lines(&std::fs::read(dir.join(marks::FILE)).unwrap_or_default()).0
    }

    /// Appends a mark made by `make` from a new id, unless the project keeps `max` marks already (`Full`): every line
    /// with an id counts, whatever its version.
    pub fn put_mark(
        &self,
        project: &str,
        make: &dyn Fn(String) -> StoredMark,
        max: u64,
    ) -> Result<StoredMark, MarkError> {
        let dir = self.project_dir(project)?;
        let _guard = lock(&self.write);
        let used = self.used_bytes();
        let path = dir.join(marks::FILE);
        let text = read_or_empty(&path)?;
        let taken = marks::ids(&text);
        if taken.len() as u64 >= max {
            return Err(MarkError::Full { limit: max });
        }
        ensure_private_dir(&self.root)?;
        ensure_private_dir(&dir)?;
        let id = crate::config::new_mark_id(&|id| taken.iter().any(|t| t == id))?;
        let mark = make(id);
        let mut bytes = Vec::new();
        // A line cut short by a crash ends here, so that the new one stands on a line of its own.
        if text.last().is_some_and(|b| *b != b'\n') {
            bytes.push(b'\n');
        }
        bytes.extend(serde_json::to_vec(&mark).map_err(io::Error::other)?);
        bytes.push(b'\n');
        let mut file = open_private_append(&path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        *lock(&self.used) = Some(used + bytes.len() as u64);
        Ok(mark)
    }

    /// Keeps the marks `keep` marks (given oldest first, with the lines of other versions); rewrites only on a change.
    /// A kept line is written back byte for byte; a line that is not a JSON object is dropped when the file is written.
    /// The number of lines removed.
    pub fn retain_marks(
        &self,
        project: &str,
        keep: &dyn Fn(&[MarkLine]) -> Vec<bool>,
    ) -> io::Result<usize> {
        let dir = self.project_dir(project)?;
        let _guard = lock(&self.write);
        let path = dir.join(marks::FILE);
        let (lines, _) = marks::lines(&read_or_empty(&path)?);
        let mask = keep(&lines);
        let removed = mask.iter().filter(|k| !**k).count();
        if mask.len() != lines.len() || removed == 0 {
            return Ok(0);
        }
        let kept: Vec<MarkLine> = lines
            .into_iter()
            .zip(mask)
            .filter_map(|(l, k)| k.then_some(l))
            .collect();
        write_marks(&path, &kept)?;
        *lock(&self.used) = None;
        Ok(removed)
    }

    /// Renames a user mark: the mark before and after (time and id stay); `Ok(None)` when there is no such mark;
    /// `Err(System)` for a system one.
    pub fn rename_mark(
        &self,
        project: &str,
        id: &str,
        name: &str,
    ) -> Result<Option<(StoredMark, StoredMark)>, MarkError> {
        self.change_mark(project, id, |lines, i| {
            let before = lines[i].mark.clone().ok_or(MarkError::System)?;
            if before.kind != "user" {
                return Err(MarkError::System);
            }
            let mut after = before.clone();
            name.clone_into(&mut after.name);
            lines[i] = MarkLine::of(&after)?;
            Ok((before, after))
        })
    }

    /// Deletes a mark of either kind: the mark deleted; `Ok(None)` when there is no such mark.
    pub fn delete_mark(&self, project: &str, id: &str) -> Result<Option<StoredMark>, MarkError> {
        self.change_mark(project, id, |lines, i| {
            let gone = lines.remove(i);
            gone.mark.ok_or(MarkError::System)
        })
    }

    /// Changes the line of the mark `id` (one of this version's) under the store's lock and writes the file anew:
    /// the other lines as they were, a line cut short dropped. `Ok(None)` when there is no such mark.
    fn change_mark<T>(
        &self,
        project: &str,
        id: &str,
        change: impl FnOnce(&mut Vec<MarkLine>, usize) -> Result<T, MarkError>,
    ) -> Result<Option<T>, MarkError> {
        let dir = self.project_dir(project)?;
        let _guard = lock(&self.write);
        let path = dir.join(marks::FILE);
        let (mut lines, _) = marks::lines(&read_or_empty(&path)?);
        let Some(i) = lines
            .iter()
            .position(|l| l.mark.as_ref().is_some_and(|m| m.id == id))
        else {
            return Ok(None);
        };
        let changed = change(&mut lines, i)?;
        write_marks(&path, &lines)?;
        *lock(&self.used) = None;
        Ok(Some(changed))
    }

    /// Appends the link of a rename the page made. A project keeps at most [`super::renames::MAX_RENAMES`] links:
    /// above it, the file is written anew with the newest ones and this one (a new temporary file renamed over it).
    pub fn record_rename(&self, project: &str, rename: &Rename) -> io::Result<()> {
        let dir = self.project_dir(project)?;
        let _guard = lock(&self.write);
        let used = self.used_bytes();
        ensure_private_dir(&self.root)?;
        ensure_private_dir(&dir)?;
        let path = dir.join(RENAMES);
        let text = read_or_empty(&path)?;
        let line = serde_json::to_vec(rename).map_err(io::Error::other)?;
        let lines = object_lines(&text);
        let max = super::renames::MAX_RENAMES;
        if lines.len() >= max {
            let mut kept = Vec::with_capacity(text.len());
            for l in &lines[lines.len() + 1 - max..] {
                kept.extend_from_slice(l);
                kept.push(b'\n');
            }
            kept.extend_from_slice(&line);
            kept.push(b'\n');
            crate::dirs::write_private(&path, &kept)?;
            self.forget_renames(project);
            *lock(&self.used) = None;
            return Ok(());
        }
        let mut bytes = Vec::with_capacity(line.len() + 2);
        // A line cut short by a crash ends here, so that the new one stands on a line of its own.
        if text.last().is_some_and(|b| *b != b'\n') {
            bytes.push(b'\n');
        }
        bytes.extend_from_slice(&line);
        bytes.push(b'\n');
        let mut file = open_private_append(&path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        self.forget_renames(project);
        *lock(&self.used) = Some(used + bytes.len() as u64);
        Ok(())
    }

    /// The links of the renames the page made in a project, in the order they were kept; a line that is not one is
    /// left out. Read again only when the file changed since the last read.
    pub fn renames(&self, project: &str) -> Vec<Rename> {
        let Ok(dir) = self.project_dir(project) else {
            return Vec::new();
        };
        let path = dir.join(RENAMES);
        let mut read = lock(&self.renames_read);
        let Ok(meta) = std::fs::metadata(&path) else {
            read.remove(project);
            return Vec::new();
        };
        let stamp = (meta.len(), meta.modified().ok());
        if let Some(r) = read.get(project)
            && r.stamp == stamp
        {
            return r.links.clone();
        }
        let links: Vec<Rename> = object_lines(&std::fs::read(&path).unwrap_or_default())
            .into_iter()
            .filter_map(|l| serde_json::from_slice(l).ok())
            .collect();
        read.insert(
            project.to_owned(),
            ReadRenames {
                stamp,
                links: links.clone(),
            },
        );
        links
    }

    /// Keeps the links whose anchor — the copy "Before rename" of `from` at the link's time — is still among the
    /// points, and drops the others (retention or a previous version removed their anchor). A line without `from` and
    /// `timeMs` (another version's) stays; a kept line is written back byte for byte, a line that is not a JSON object
    /// is dropped; nothing is written when no link goes. The number of links removed.
    pub fn retain_renames(&self, project: &str) -> io::Result<usize> {
        let dir = self.project_dir(project)?;
        let _guard = lock(&self.write);
        let path = dir.join(RENAMES);
        let text = read_or_empty(&path)?;
        if text.is_empty() {
            return Ok(0);
        }
        let anchors: std::collections::HashSet<(String, u64)> = self
            .points(project)
            .into_iter()
            .filter(|p| p.label == BEFORE_RENAME)
            .map(|p| (p.path, p.time_ms))
            .collect();
        let mut kept = Vec::with_capacity(text.len());
        let mut removed = 0;
        for line in object_lines(&text) {
            let anchor = serde_json::from_slice::<serde_json::Value>(line)
                .ok()
                .and_then(|v| {
                    Some((
                        v.get("from")?.as_str()?.to_owned(),
                        v.get("timeMs")?.as_u64()?,
                    ))
                });
            if anchor.is_some_and(|a| !anchors.contains(&a)) {
                removed += 1;
            } else {
                kept.extend_from_slice(line);
                kept.push(b'\n');
            }
        }
        if removed > 0 {
            crate::dirs::write_private(&path, &kept)?;
            self.forget_renames(project);
            *lock(&self.used) = None;
        }
        Ok(removed)
    }

    /// Forgets the links read of a project: its file changed.
    fn forget_renames(&self, project: &str) {
        lock(&self.renames_read).remove(project);
    }

    /// Removes the project's folder: its points, contents and known state. Only the folder named by the project's
    /// id directly in the store is removed, and only when it is a folder (not a symlink).
    pub fn remove_project(&self, project: &str) -> io::Result<()> {
        let dir = self.project_dir(project)?;
        let _guard = lock(&self.write);
        self.forget_renames(project);
        lock(&self.last_group).remove(project);
        let result = match std::fs::symlink_metadata(&dir) {
            Ok(m) if m.file_type().is_dir() => std::fs::remove_dir_all(&dir),
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the project's snapshot folder is not a folder",
            )),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        };
        *lock(&self.used) = None;
        result
    }

    /// The store's own folder.
    pub fn root(&self) -> &Path {
        &self.root
    }
}

/// A file's bytes; none when it is not there.
fn read_or_empty(path: &Path) -> io::Result<Vec<u8>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// The lines of a file that are JSON objects, in order; a line cut short by a crash is left out.
fn object_lines(text: &[u8]) -> Vec<&[u8]> {
    text.split(|b| *b == b'\n')
        .filter(|l| {
            !l.is_empty()
                && matches!(
                    serde_json::from_slice::<serde_json::Value>(l),
                    Ok(serde_json::Value::Object(_))
                )
        })
        .collect()
}

/// Writes the marks' file anew with these lines, each as it is (a new temporary file renamed over it).
fn write_marks(path: &Path, lines: &[MarkLine]) -> io::Result<()> {
    let mut text = Vec::new();
    for line in lines {
        text.extend_from_slice(line.text.as_bytes());
        text.push(b'\n');
    }
    crate::dirs::write_private(path, &text)
}

/// One file's editing session.
#[derive(Debug, Clone)]
struct Session {
    last_ms: u64,
    /// The hash of the text the companion last wrote.
    last_hash: String,
    /// Writes in this session that the journal has not counted yet.
    unjournaled: u32,
}

/// The editing sessions, by project and canonical path.
#[derive(Default)]
pub struct Sessions {
    map: Mutex<HashMap<(String, String), Session>>,
}

/// What the journal is told about a write of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalTurn {
    /// A line for this write.
    Line,
    /// No line: counted, and told when the session ends.
    Counted,
}

impl Sessions {
    /// Whether a write of the file, whose text on disk has `disk_hash` now, needs a "before" copy: no session, an
    /// ended one, or the file is not what the companion last wrote.
    pub fn needs_copy(
        &self,
        project: &str,
        path: &str,
        disk_hash: &str,
        now_ms: u64,
        session_ms: u64,
    ) -> bool {
        let map = lock(&self.map);
        map.get(&(project.to_owned(), path.to_owned()))
            .is_none_or(|s| {
                now_ms.saturating_sub(s.last_ms) > session_ms || s.last_hash != disk_hash
            })
    }

    /// When the companion last wrote the file, if in a session.
    pub fn last_write_ms(&self, project: &str, path: &str) -> Option<u64> {
        lock(&self.map)
            .get(&(project.to_owned(), path.to_owned()))
            .map(|s| s.last_ms)
    }

    /// Notes a write that left `hash` on disk; `auto` writes after the first of a session are counted, not
    /// journaled one by one.
    pub fn wrote(
        &self,
        project: &str,
        path: &str,
        hash: &str,
        now_ms: u64,
        session_ms: u64,
        auto: bool,
    ) -> JournalTurn {
        let mut map = lock(&self.map);
        let key = (project.to_owned(), path.to_owned());
        let continues = map
            .get(&key)
            .is_some_and(|s| now_ms.saturating_sub(s.last_ms) <= session_ms);
        let session = map.entry(key).or_insert_with(|| Session {
            last_ms: now_ms,
            last_hash: String::new(),
            unjournaled: 0,
        });
        if !continues {
            session.unjournaled = 0;
        }
        session.last_ms = now_ms;
        hash.clone_into(&mut session.last_hash);
        if continues && auto {
            session.unjournaled += 1;
            JournalTurn::Counted
        } else {
            JournalTurn::Line
        }
    }

    /// Forgets a path (renamed or deleted).
    pub fn forget(&self, project: &str, path: &str) {
        lock(&self.map).remove(&(project.to_owned(), path.to_owned()));
    }

    /// Ends the sessions idle for longer than `session_ms`: for each project, the writes they did that the journal
    /// has not counted yet.
    pub fn end_idle(&self, now_ms: u64, session_ms: u64) -> Vec<(String, u32)> {
        let mut map = lock(&self.map);
        let mut counted: HashMap<String, u32> = HashMap::new();
        map.retain(|(project, _), s| {
            let idle = now_ms.saturating_sub(s.last_ms) > session_ms;
            if idle && s.unjournaled > 0 {
                *counted.entry(project.clone()).or_default() += s.unjournaled;
            }
            !idle
        });
        let mut out: Vec<(String, u32)> = counted.into_iter().collect();
        out.sort();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: &str = "p_abcdefgh23";
    const MIN: u64 = 60_000;

    #[test]
    fn a_session_is_the_supervisor_s_and_an_outside_change_gets_its_copy() {
        let s = Sessions::default();
        assert!(s.needs_copy(P, "a.txt", "h0", 0, 10 * MIN));
        assert_eq!(
            s.wrote(P, "a.txt", "h1", 0, 10 * MIN, true),
            JournalTurn::Line
        );
        // The page's own session names do not matter: 100 saves within the session, one copy.
        let mut copies = 0;
        let mut disk = "h1".to_owned();
        for i in 1..=100u64 {
            if s.needs_copy(P, "a.txt", &disk, i * 1000, 10 * MIN) {
                copies += 1;
            }
            disk = format!("h{}", i + 1);
            assert_eq!(
                s.wrote(P, "a.txt", &disk, i * 1000, 10 * MIN, true),
                JournalTurn::Counted
            );
        }
        assert_eq!(copies, 0);
        // Someone else changed the file: a copy.
        assert!(s.needs_copy(P, "a.txt", "outside", 101_000, 10 * MIN));
        // Ten idle minutes end the session; its counted writes go to the journal once.
        assert_eq!(
            s.end_idle(101_000 + 10 * MIN + 1, 10 * MIN),
            [(P.to_owned(), 100)]
        );
        assert!(s.needs_copy(P, "a.txt", &disk, 101_000 + 10 * MIN + 2, 10 * MIN));
        assert!(s.end_idle(u64::MAX, 10 * MIN).is_empty());
    }

    #[test]
    fn the_first_retention_after_a_start_sweeps_orphaned_contents() {
        let dir = std::env::temp_dir().join(format!("devtabd-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.join("snapshots"));
        let kept = store
            .record(
                P,
                "a.txt",
                "Before save",
                "file.save",
                &Before::Bytes(b"a\n"),
                5,
            )
            .unwrap()
            .sha256
            .unwrap();
        let blobs = dir.join("snapshots").join(P).join("blobs");
        // Contents no record refers to: what a crash between writing the index and removing them leaves.
        let orphan = blob::put(&blobs, b"orphan\n").unwrap().sha256;
        let all = |records: &[RecordView]| vec![true; records.len()];
        let retained = store.retain(P, &all, true).unwrap();
        assert_eq!(retained.removed, 0);
        assert!(blob::path_of(&blobs, &kept).exists());
        assert!(!blob::path_of(&blobs, &orphan).exists());
        // Only the first pass after a start sweeps when nothing goes.
        let later = blob::put(&blobs, b"later\n").unwrap().sha256;
        store.retain(P, &all, true).unwrap();
        assert!(blob::path_of(&blobs, &later).exists());
        // A dry pass changes nothing, even the first.
        let restarted = Store::new(dir.join("snapshots"));
        restarted.retain(P, &all, false).unwrap();
        assert!(blob::path_of(&blobs, &later).exists());
        restarted.retain(P, &all, true).unwrap();
        assert!(!blob::path_of(&blobs, &later).exists());
        assert!(blob::path_of(&blobs, &kept).exists());
        assert_eq!(store.points(P).len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn link(from: &str, to: &str, time_ms: u64) -> Rename {
        Rename {
            time_ms,
            from: from.into(),
            to: to.into(),
            kind: "file".into(),
            method: "file.rename".into(),
            files: Vec::new(),
        }
    }

    fn temp_store(label: &str) -> (PathBuf, Store) {
        let dir =
            std::env::temp_dir().join(format!("devtabd-links-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.join("snapshots"));
        (dir, store)
    }

    #[test]
    fn links_are_kept_privately_in_order_and_a_broken_line_is_skipped() {
        let (dir, store) = temp_store("kept");
        assert!(store.renames(P).is_empty());
        let file = dir.join("snapshots").join(P).join(RENAMES);
        let first = link("src/old.txt", "lib/new.txt", 1_765_540_800_123);
        store.record_rename(P, &first).unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "{\"timeMs\":1765540800123,\"from\":\"src/old.txt\",\"to\":\"lib/new.txt\",\"kind\":\"file\",\"method\":\"file.rename\"}\n"
        );
        let folder = Rename {
            kind: "folder".into(),
            files: vec!["button.ts".into(), "deep/menu.ts".into()],
            ..link("src/widgets", "src/parts", 1_765_540_900_456)
        };
        // A line cut short by a crash: skipped when read; the next link stands on a line of its own.
        let mut text = std::fs::read(&file).unwrap();
        text.extend_from_slice(b"{\"timeMs\":12,\"fr");
        std::fs::write(&file, &text).unwrap();
        store.record_rename(P, &folder).unwrap();
        // A newer version's field is read past.
        let mut text = std::fs::read(&file).unwrap();
        text.extend_from_slice(
            b"{\"timeMs\":7,\"from\":\"a\",\"to\":\"b\",\"kind\":\"file\",\"method\":\"file.rename\",\"note\":1}\n",
        );
        std::fs::write(&file, &text).unwrap();
        assert_eq!(
            store.renames(P),
            [first.clone(), folder.clone(), link("a", "b", 7)]
        );
        assert!(
            std::fs::read_to_string(&file)
                .unwrap()
                .contains("\"files\":[\"button.ts\",\"deep/menu.ts\"]")
        );
        let mode = |p: &Path| crate::sys::privacy_mode(p, &std::fs::metadata(p).unwrap());
        assert_eq!(mode(&dir.join("snapshots").join(P)), 0o700);
        assert_eq!(mode(&file), 0o600);
        assert!(store.record_rename("../x", &first).is_err());
        assert!(store.renames("../x").is_empty());
        // A purge takes them with the project's folder.
        store.remove_project(P).unwrap();
        assert!(store.renames(P).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_cap_keeps_the_newest_links() {
        let (dir, store) = temp_store("cap");
        let max = super::super::renames::MAX_RENAMES;
        store.record_rename(P, &link("a0", "b0", 0)).unwrap();
        let file = dir.join("snapshots").join(P).join(RENAMES);
        let mut text = String::new();
        for i in 0..max {
            text.push_str(&serde_json::to_string(&link(&format!("a{i}"), "b", i as u64)).unwrap());
            text.push('\n');
        }
        std::fs::write(&file, &text).unwrap();
        assert_eq!(store.renames(P).len(), max);
        // One more: the oldest goes, the file holds the newest ones and the new link.
        store.record_rename(P, &link("new", "b", 99_999)).unwrap();
        let links = store.renames(P);
        assert_eq!(links.len(), max);
        assert_eq!(links[0].from, "a1");
        assert_eq!(links[max - 2].from, format!("a{}", max - 1));
        assert_eq!(links[max - 1].from, "new");
        assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), max);
        let mode = |p: &Path| crate::sys::privacy_mode(p, &std::fs::metadata(p).unwrap());
        assert_eq!(mode(&file), 0o600);
        // Below the cap a link is appended.
        store.record_rename(P, &link("next", "b", 100_000)).unwrap();
        assert_eq!(store.renames(P).len(), max);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_points_index_keeps_the_format_the_previous_version_reads() {
        let (dir, store) = temp_store("format");
        store
            .record(
                P,
                "src/old.txt",
                BEFORE_RENAME,
                "file.rename",
                &Before::Bytes(b"old\n"),
                5,
            )
            .unwrap();
        store
            .record(P, "src/w", BEFORE_RENAME, "file.rename", &Before::Folder, 6)
            .unwrap();
        store
            .record_rename(P, &link("src/old.txt", "lib/new.txt", 5))
            .unwrap();
        let index =
            std::fs::read_to_string(dir.join("snapshots").join(P).join("points.jsonl")).unwrap();
        let keys: Vec<Vec<String>> = index
            .lines()
            .map(|l| {
                let v: serde_json::Value = serde_json::from_str(l).unwrap();
                v.as_object().unwrap().keys().cloned().collect()
            })
            .collect();
        let mut previous = [
            "point", "timeMs", "path", "label", "method", "kind", "sha256", "size",
        ]
        .map(str::to_owned)
        .to_vec();
        previous.sort_unstable();
        for mut k in keys {
            k.sort_unstable();
            assert_eq!(k, previous);
        }
        // The links are not points, and the points are not links.
        let points = store.points(P);
        assert_eq!(points.len(), 2);
        assert!(points.iter().all(|p| p.label == BEFORE_RENAME));
        assert_eq!(store.renames(P).len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn retention_drops_links_whose_anchor_an_earlier_version_removed() {
        let (dir, store) = temp_store("orphans");
        // Two renames with their anchors; a previous version's retention then removed one anchor (its index rewritten
        // without the line), and nothing else is left to remove.
        for (path, at) in [("a.txt", 5u64), ("b.txt", 9)] {
            store
                .record(
                    P,
                    path,
                    BEFORE_RENAME,
                    "file.rename",
                    &Before::Bytes(b"x\n"),
                    at,
                )
                .unwrap();
            store.record_rename(P, &link(path, "c.txt", at)).unwrap();
        }
        let index = dir.join("snapshots").join(P).join("points.jsonl");
        let kept: Vec<String> = std::fs::read_to_string(&index)
            .unwrap()
            .lines()
            .filter(|l| !l.contains("\"a.txt\""))
            .map(|l| format!("{l}\n"))
            .collect();
        std::fs::write(&index, kept.concat()).unwrap();
        // A copy of the same path and time with another label is no anchor.
        store
            .record(
                P,
                "a.txt",
                "Before save",
                "file.save",
                &Before::Bytes(b"y\n"),
                5,
            )
            .unwrap();
        // The pass over the points removes none; the link without its anchor goes all the same.
        let all = |records: &[RecordView]| vec![true; records.len()];
        assert_eq!(store.retain(P, &all, true).unwrap().removed, 0);
        assert_eq!(store.retain_renames(P).unwrap(), 1);
        let left: Vec<String> = store.renames(P).into_iter().map(|l| l.from).collect();
        assert_eq!(left, ["b.txt"]);
        let mode = |p: &Path| crate::sys::privacy_mode(p, &std::fs::metadata(p).unwrap());
        assert_eq!(mode(&dir.join("snapshots").join(P).join(RENAMES)), 0o600);
        // A project without links: nothing to do, no file made.
        assert_eq!(store.retain_renames("p_k2m4n6p7q2").unwrap(), 0);
        assert!(!dir.join("snapshots").join("p_k2m4n6p7q2").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_group_s_points_share_one_time_while_the_clock_moves() {
        use crate::clock::{Clock as _, ManualClock};
        let (dir, store) = temp_store("group-time");
        let clock = ManualClock::at(5_000);
        let time = store.begin_group(P, clock.now_ms());
        assert_eq!(time, 5_000);
        // The clock moves while the copies of one action are kept: every copy has the group's time.
        for (path, text) in [("a.txt", "a\n"), ("b.txt", "b\n"), ("c.bin", "")] {
            clock.advance(7);
            let before = if text.is_empty() {
                Before::NotKept { size: 20 }
            } else {
                Before::Bytes(text.as_bytes())
            };
            store
                .record_in(
                    P,
                    path,
                    "Before delete",
                    "file.delete",
                    &before,
                    time,
                    Some("Before deleting the folder src"),
                )
                .unwrap();
        }
        let points = store.points(P);
        assert_eq!(points.len(), 3);
        assert!(
            points.iter().all(|p| p.time_ms == 5_000
                && p.group.as_deref() == Some("Before deleting the folder src")),
            "{points:?}"
        );
        assert_eq!(clock.now_ms(), 5_021);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_group_never_shares_the_time_of_an_older_one() {
        let (dir, store) = temp_store("group-key");
        let group = |time: u64| {
            store
                .record_in(
                    P,
                    "a.txt",
                    "Before rollback",
                    "git.rollback",
                    &Before::Nothing,
                    time,
                    Some("Before discarding changes"),
                )
                .unwrap();
        };
        // The clock stands at 1000: each new group takes the next millisecond.
        let mut times = Vec::new();
        for _ in 0..3 {
            let t = store.begin_group(P, 1_000);
            group(t);
            times.push(t);
        }
        assert_eq!(times, [1_000, 1_001, 1_002]);
        // The clock ahead: its time.
        assert_eq!(store.begin_group(P, 9_000), 9_000);
        // A point without a group after the last group does not count: the clock's time, or the next millisecond
        // after the last group's.
        store
            .record(
                P,
                "b.txt",
                "Before save",
                "file.save",
                &Before::Nothing,
                1_500,
            )
            .unwrap();
        assert_eq!(store.begin_group(P, 1_500), 1_500);
        assert_eq!(store.begin_group(P, 1_001), 1_003);
        // Another project's groups are its own.
        assert_eq!(store.begin_group("p_k2m4n6p7q2", 1_000), 1_000);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn new_point<'a>(path: &'a str, before: Before<'a>, group: Option<&'a str>) -> NewPoint<'a> {
        NewPoint {
            path,
            label: "External change",
            method: "watch",
            before,
            time_ms: 7_000,
            group,
        }
    }

    #[test]
    fn several_points_take_one_write_of_the_index_after_their_contents() {
        let (dir, store) = temp_store("many");
        let index = dir.join("snapshots").join(P).join("points.jsonl");
        assert!(store.record_many(P, &[]).unwrap().is_empty());
        assert!(!index.exists());
        assert_eq!(store.index_writes(), 0);
        let group = Some("External change");
        let points = store
            .record_many(
                P,
                &[
                    new_point("b.txt", Before::Bytes(b"b\n"), group),
                    new_point("a.txt", Before::Bytes(b"a\n"), group),
                    new_point("gone.txt", Before::Nothing, group),
                    new_point("big.bin", Before::NotKept { size: 9 }, group),
                    new_point("same.txt", Before::Bytes(b"b\n"), group),
                ],
            )
            .unwrap();
        assert_eq!(store.index_writes(), 1);
        // In the order given, as the index holds them; one content for the same bytes.
        assert_eq!(store.points(P), points);
        let paths: Vec<&str> = points.iter().map(|p| p.path.as_str()).collect();
        assert_eq!(paths, ["b.txt", "a.txt", "gone.txt", "big.bin", "same.txt"]);
        assert_eq!(points[0].sha256, points[4].sha256);
        assert_eq!(points[2].kind, "none");
        assert_eq!(
            (points[3].sha256.as_deref(), points[3].size),
            (None, Some(9))
        );
        assert!(
            points
                .iter()
                .all(|p| p.time_ms == 7_000 && p.group == group.map(str::to_owned))
        );
        assert_eq!(
            store
                .content(P, points[1].sha256.as_deref().unwrap())
                .unwrap(),
            b"a\n"
        );
        // A content that cannot be kept: no line is written for any point of the batch.
        let sha = blob::sha256_hex(b"blocked\n");
        std::fs::write(
            dir.join("snapshots").join(P).join("blobs").join(&sha[..2]),
            "",
        )
        .unwrap();
        let lines = std::fs::read_to_string(&index).unwrap();
        assert!(
            store
                .record_many(
                    P,
                    &[
                        new_point("c.txt", Before::Bytes(b"c\n"), None),
                        new_point("d.txt", Before::Bytes(b"blocked\n"), None),
                    ],
                )
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(&index).unwrap(), lines);
        assert_eq!(store.index_writes(), 1);
        // A single point is one write too.
        store
            .record(
                P,
                "e.txt",
                "Before save",
                "file.save",
                &Before::Bytes(b"e\n"),
                8_000,
            )
            .unwrap();
        assert_eq!(store.index_writes(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_time_of_a_new_group_is_read_from_the_index_once() {
        let (dir, store) = temp_store("group-once");
        let index = dir.join("snapshots").join(P).join("points.jsonl");
        // The index holds a group of an earlier run.
        let earlier = Store::new(dir.join("snapshots"));
        earlier
            .record_in(
                P,
                "a.txt",
                "Before rollback",
                "git.rollback",
                &Before::Nothing,
                5_000,
                Some("g"),
            )
            .unwrap();
        assert_eq!(store.begin_group(P, 1_000), 5_001);
        // From now on it is not read: emptied behind the store's back, it still answers from what it read and kept.
        std::fs::write(&index, "").unwrap();
        assert_eq!(store.begin_group(P, 1_000), 5_001);
        store
            .record_many(
                P,
                &[new_point("b.txt", Before::Nothing, Some("External change"))],
            )
            .unwrap();
        assert_eq!(store.begin_group(P, 1_000), 7_001);
        // A point of its own is no group.
        store
            .record(
                P,
                "c.txt",
                "Before save",
                "file.save",
                &Before::Nothing,
                9_000,
            )
            .unwrap();
        assert_eq!(store.begin_group(P, 1_000), 7_001);
        // A project without a group: read once as well.
        let other = "p_k2m4n6p7q2";
        assert_eq!(store.begin_group(other, 3_000), 3_000);
        earlier
            .record_in(
                other,
                "x.txt",
                "Before rollback",
                "git.rollback",
                &Before::Nothing,
                8_000,
                Some("g"),
            )
            .unwrap();
        assert_eq!(store.begin_group(other, 3_000), 3_000);
        // A purge forgets it.
        store.remove_project(P).unwrap();
        assert_eq!(store.begin_group(P, 1_000), 1_000);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn points_and_contents_are_kept_private() {
        let dir = std::env::temp_dir().join(format!("devtabd-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.join("snapshots"));
        let p = store
            .record(
                P,
                "a.txt",
                "Before edit",
                "file.save",
                &Before::Bytes(b"old\r\n"),
                5,
            )
            .unwrap();
        assert!(p.point.starts_with("c:") && p.point.ends_with("@5"));
        store
            .record(
                P,
                "new.txt",
                "Before create",
                "file.create",
                &Before::Nothing,
                6,
            )
            .unwrap();
        let points = store.points(P);
        assert_eq!(points.len(), 2);
        assert_eq!(
            store
                .content(P, points[0].sha256.as_deref().unwrap())
                .unwrap(),
            b"old\r\n"
        );
        assert_eq!(points[1].kind, "none");
        assert!(store.used_bytes() > 0);
        let mode = |p: &Path| crate::sys::privacy_mode(p, &std::fs::metadata(p).unwrap());
        assert_eq!(mode(&dir.join("snapshots").join(P)), 0o700);
        assert_eq!(
            mode(&dir.join("snapshots").join(P).join("points.jsonl")),
            0o600
        );
        assert!(
            store
                .record("../x", "a", "x", "x", &Before::Nothing, 1)
                .is_err()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
