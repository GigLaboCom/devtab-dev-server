//! Scratches on disk (`scratch.*`, `devtab scratch`): the companion's own folder `scratches/` (0700), one file per
//! scratch, `<id>.<extension>` (0600, never executable), its name, language and time of creation beside it in
//! `.meta/<id>.json`, deleted scratches in `.deleted/` for a while. The page names a scratch only by its id; every
//! path here is built from an id of the companion's shape and an extension of its own table
//! (`devtab_companion_api::scratch`), so no request can reach outside the folder. Nothing here follows a symlink:
//! files are opened with `O_NOFOLLOW`, written into a new temporary file (`O_EXCL`) and renamed over the scratch, and a
//! name in the folder that is not a regular file is not a scratch.
//!
//! The text's `version` is a digest of what the system says about the file (volume, inode, size, time of the last
//! change of its content): a write gives a new inode, an edit outside the page a new time, a rename neither. No
//! content is hashed to list.
//!
//! One operation at a time (`Scratches::turn`): the check of a version and the rename that follows are not
//! interleaved with another write. A file the person moves into the folder under another name is not a scratch; a
//! scratch file whose record is gone (the record deleted, the file taken back from `.deleted/` alone) is listed under
//! its id, in the language of its extension.

use devtab_companion_api::scratch::{
    DEFAULT_LANGUAGE, DEFAULT_NAME, ScratchSummary, extension_of, language_of, valid_id,
};
use serde::{Deserialize, Serialize};
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The record beside each scratch, in `.meta/` (`<id>.json`).
const META: &str = ".meta";
/// The record of a deleted scratch, beside its file in `.deleted/`: `<id>.meta.json` (a JSON scratch's file is
/// `<id>.json`).
const DELETED_RECORD: &str = ".meta.json";
/// Where deleted scratches go.
const DELETED: &str = ".deleted";
/// How long a deleted scratch is kept, in milliseconds (30 days).
pub const DELETED_KEPT_MS: u64 = 30 * 24 * 3600 * 1000;
/// The most deleted scratches kept: the oldest go first.
pub const DELETED_KEPT: usize = 200;
/// The largest record read.
const META_MAX: u64 = 4096;

/// A scratch's record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Meta {
    name: String,
    language: String,
    created: u64,
    /// When it was deleted (only in `.deleted/`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deleted: Option<u64>,
}

/// One scratch as found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub summary: ScratchSummary,
    /// Its file.
    pub path: PathBuf,
}

/// Why an operation did nothing.
#[derive(Debug)]
pub enum Refused {
    /// No such scratch.
    NotFound,
    /// Its text is no longer the version named; its version now.
    Conflict(String),
    /// As many scratches as allowed already.
    TooMany,
    /// The disk (or the folder) failed.
    Io(io::Error),
}

impl From<io::Error> for Refused {
    fn from(e: io::Error) -> Self {
        Refused::Io(e)
    }
}

/// The scratches' folder and its one operation at a time.
pub struct Scratches {
    dir: PathBuf,
    turn: Mutex<()>,
}

/// What the system says of a file, as a version: 16 hexadecimal characters.
fn version_of(meta: &std::fs::Metadata) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for n in [
        meta.dev(),
        meta.ino(),
        meta.size(),
        meta.mtime().cast_unsigned(),
        meta.mtime_nsec().cast_unsigned(),
    ] {
        h.update(n.to_le_bytes());
    }
    devtab_server_client::pin::hex(&h.finalize()[..8])
}

/// Milliseconds since the epoch of a time the system gives in seconds and nanoseconds.
fn ms(seconds: i64, nanos: i64) -> u64 {
    let s = u64::try_from(seconds).unwrap_or(0);
    s.saturating_mul(1000)
        .saturating_add(u64::try_from(nanos).unwrap_or(0) / 1_000_000)
}

/// The id and extension of a scratch file's name: `<id>.<extension>`, the extension 1 to 10 of `a–z 0–9`.
fn split_name(file: &str) -> Option<(&str, &str)> {
    let (id, ext) = file.split_once('.')?;
    let ext_ok = (1..=10).contains(&ext.len())
        && ext
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    (valid_id(id) && ext_ok).then_some((id, ext))
}

/// Compares two names as a tree of files sorts them: without case, a run of digits by its value (`scratch_2`
/// before `scratch_10`).
pub fn compare_names(left: &str, right: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    /// A run of digits, taken from the front.
    fn digits(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
        let mut run = String::new();
        while let Some(digit) = chars.peek().copied().filter(char::is_ascii_digit) {
            run.push(digit);
            chars.next();
        }
        run
    }
    let (mut left, mut right) = (left.chars().peekable(), right.chars().peekable());
    loop {
        match (left.peek().copied(), right.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(l), Some(r)) if l.is_ascii_digit() && r.is_ascii_digit() => {
                let (dl, dr) = (digits(&mut left), digits(&mut right));
                let (nl, nr) = (dl.trim_start_matches('0'), dr.trim_start_matches('0'));
                let order = nl.len().cmp(&nr.len()).then_with(|| nl.cmp(nr));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(l), Some(r)) => {
                let order = l.to_lowercase().cmp(r.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                left.next();
                right.next();
            }
        }
    }
}

/// The file name a scratch is shown and downloaded under: its name and its language's extension.
pub fn file_name(name: &str, language: &str) -> String {
    format!("{name}.{}", extension_of(language))
}

/// Reads a small file without following a symlink; `None` when it is not there or not readable.
fn read_small(path: &Path, max: u64) -> Option<Vec<u8>> {
    let file = crate::sys::open_read_nofollow(path).ok()?;
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}

/// Writes `bytes` to `dir/name` atomically: a new temporary file beside it (never over anything, never through a
/// symlink), 0600, flushed, renamed over the name. Returns what the system says of the new file.
fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<std::fs::Metadata> {
    let suffix = crate::open_files::random_hex(8)?;
    let tmp = dir.join(format!(".{name}.{suffix}.tmp"));
    let written = (|| -> io::Result<()> {
        let mut f = crate::sys::create_new_nofollow(&tmp, 0o600)?;
        f.write_all(bytes)?;
        f.sync_all()
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    let target = dir.join(name);
    if let Err(e) = std::fs::rename(&tmp, &target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::symlink_metadata(&target)
}

impl Scratches {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            turn: Mutex::new(()),
        }
    }

    /// The folder (`devtab scratch path`, `devtab doctor`).
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn turn(&self) -> MutexGuard<'_, ()> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The folder, made 0700 if it is not there; refused when it is a symlink or not a folder.
    fn folder(&self) -> io::Result<&Path> {
        crate::dirs::ensure_private_dir(&self.dir)?;
        Ok(&self.dir)
    }

    fn sub(&self, name: &str) -> io::Result<PathBuf> {
        let dir = self.folder()?.join(name);
        crate::dirs::ensure_private_dir(&dir)?;
        Ok(dir)
    }

    fn read_meta(path: &Path) -> Option<Meta> {
        let bytes = read_small(path, META_MAX)?;
        serde_json::from_slice(&bytes).ok()
    }

    fn write_meta(&self, id: &str, meta: &Meta) -> io::Result<()> {
        let dir = self.sub(META)?;
        let bytes = serde_json::to_vec(meta).map_err(io::Error::other)?;
        write_atomic(&dir, &format!("{id}.json"), &bytes).map(|_| ())
    }

    /// The scratch a file of the folder is, with what the system says of it.
    fn entry(&self, id: &str, ext: &str, meta: &std::fs::Metadata) -> Entry {
        let record = Self::read_meta(&self.dir.join(META).join(format!("{id}.json")));
        let (name, language, created) = match record {
            Some(m) => (m.name, m.language, m.created),
            // The record is gone: the scratch under its id, in its extension's language.
            None => (
                id.to_owned(),
                language_of(ext).to_owned(),
                ms(meta.mtime(), meta.mtime_nsec()),
            ),
        };
        Entry {
            summary: ScratchSummary {
                id: id.to_owned(),
                name,
                language,
                size: meta.size(),
                created,
                modified: ms(meta.mtime(), meta.mtime_nsec()),
                version: version_of(meta),
            },
            path: self.dir.join(format!("{id}.{ext}")),
        }
    }

    /// Every scratch, by file name (then by when it was made).
    pub fn list(&self) -> io::Result<Vec<Entry>> {
        let mut out: Vec<Entry> = Vec::new();
        let dir = match std::fs::read_dir(self.folder()?) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(e),
        };
        for item in dir.flatten() {
            let file = item.file_name();
            let Some((id, ext)) = file.to_str().and_then(split_name) else {
                continue;
            };
            // Not a scratch unless a regular file: a symlink or a folder of that name is left alone.
            let Ok(meta) = std::fs::symlink_metadata(item.path()) else {
                continue;
            };
            if !meta.file_type().is_file() || out.iter().any(|e| e.summary.id == id) {
                continue;
            }
            out.push(self.entry(id, ext, &meta));
        }
        out.sort_by(|a, b| {
            compare_names(
                &file_name(&a.summary.name, &a.summary.language),
                &file_name(&b.summary.name, &b.summary.language),
            )
            .then(a.summary.created.cmp(&b.summary.created))
            .then(a.summary.id.cmp(&b.summary.id))
        });
        Ok(out)
    }

    /// One scratch by its id.
    pub fn find(&self, id: &str) -> Result<Entry, Refused> {
        if !valid_id(id) {
            return Err(Refused::NotFound);
        }
        self.list()?
            .into_iter()
            .find(|e| e.summary.id == id)
            .ok_or(Refused::NotFound)
    }

    /// The bytes of a scratch's file, at most `max` (more is `Ok(None)`), and the scratch as read: the version is
    /// what the system said of the file read.
    pub fn read(&self, id: &str, max: u64) -> Result<(Entry, Option<Vec<u8>>), Refused> {
        let mut entry = self.find(id)?;
        let file = crate::sys::open_read_nofollow(&entry.path).map_err(|_| Refused::NotFound)?;
        let meta = file.metadata()?;
        if !meta.file_type().is_file() {
            return Err(Refused::NotFound);
        }
        entry.summary.size = meta.size();
        entry.summary.version = version_of(&meta);
        entry.summary.modified = ms(meta.mtime(), meta.mtime_nsec());
        let mut bytes = Vec::new();
        file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max {
            return Ok((entry, None));
        }
        Ok((entry, Some(bytes)))
    }

    /// The name a new scratch in `language` gets: the first of `scratch`, `scratch_1`, … whose file name is free.
    pub fn new_name(&self, language: &str) -> io::Result<String> {
        let taken: std::collections::HashSet<String> = self
            .list()?
            .iter()
            .map(|e| file_name(&e.summary.name, &e.summary.language).to_lowercase())
            .collect();
        // One more name than there are scratches is always enough.
        Ok((0..=taken.len())
            .map(|n| {
                if n == 0 {
                    DEFAULT_NAME.to_owned()
                } else {
                    format!("{DEFAULT_NAME}_{n}")
                }
            })
            .find(|name| !taken.contains(&file_name(name, language).to_lowercase()))
            .unwrap_or_else(|| DEFAULT_NAME.to_owned()))
    }

    /// Makes a scratch: at most `max_count`; its text first, then its record.
    pub fn create(
        &self,
        name: &str,
        language: &str,
        text: &[u8],
        max_count: u64,
        now: u64,
    ) -> Result<Entry, Refused> {
        let _turn = self.turn();
        let all = self.list()?;
        if all.len() as u64 >= max_count {
            return Err(Refused::TooMany);
        }
        let id = crate::config::new_scratch_id(&|id| all.iter().any(|e| e.summary.id == id))?;
        let ext = extension_of(language);
        write_atomic(self.folder()?, &format!("{id}.{ext}"), text)?;
        self.write_meta(
            &id,
            &Meta {
                name: name.to_owned(),
                language: language.to_owned(),
                created: now,
                deleted: None,
            },
        )?;
        self.find(&id)
    }

    /// An empty scratch in plain text, named as the page names a new one (`devtab scratch new`).
    pub fn create_default(&self, max_count: u64, now: u64) -> Result<Entry, Refused> {
        let name = self.new_name(DEFAULT_LANGUAGE)?;
        self.create(&name, DEFAULT_LANGUAGE, b"", max_count, now)
    }

    /// Writes a scratch's new text if its version is still `base`; a new name or language too, when given (the
    /// file's extension follows the language).
    pub fn write(
        &self,
        id: &str,
        base: &str,
        text: &[u8],
        name: Option<&str>,
        language: Option<&str>,
    ) -> Result<Entry, Refused> {
        let _turn = self.turn();
        let entry = self.find(id)?;
        if entry.summary.version != base {
            return Err(Refused::Conflict(entry.summary.version));
        }
        let language_now = language.unwrap_or(&entry.summary.language);
        let ext = extension_of(language_now);
        let dir = self.folder()?;
        // The last look before the rename, as for an open file: an edit outside the page between the two is the
        // remaining race.
        let suffix = crate::open_files::random_hex(8)?;
        let tmp = dir.join(format!(".{id}.{suffix}.tmp"));
        let written = (|| -> io::Result<()> {
            let mut f = crate::sys::create_new_nofollow(&tmp, 0o600)?;
            f.write_all(text)?;
            f.sync_all()
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        let current = std::fs::symlink_metadata(&entry.path).ok();
        if current.as_ref().map(version_of).as_deref() != Some(base) {
            let _ = std::fs::remove_file(&tmp);
            return match current {
                Some(m) if m.file_type().is_file() => Err(Refused::Conflict(version_of(&m))),
                _ => Err(Refused::NotFound),
            };
        }
        let target = dir.join(format!("{id}.{ext}"));
        if let Err(e) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        if target != entry.path {
            // The language changed: the old file is the text just replaced.
            let _ = std::fs::remove_file(&entry.path);
        }
        if name.is_some() || language.is_some() {
            self.write_meta(
                id,
                &Meta {
                    name: name.unwrap_or(&entry.summary.name).to_owned(),
                    language: language_now.to_owned(),
                    created: entry.summary.created,
                    deleted: None,
                },
            )?;
        }
        self.find(id)
    }

    /// A new name, and a new language when given (the file is renamed to its extension: the same inode, so the
    /// version stays).
    pub fn rename(&self, id: &str, name: &str, language: Option<&str>) -> Result<Entry, Refused> {
        let _turn = self.turn();
        let entry = self.find(id)?;
        let language_now = language.unwrap_or(&entry.summary.language);
        let target = self
            .folder()?
            .join(format!("{id}.{}", extension_of(language_now)));
        if target != entry.path {
            std::fs::rename(&entry.path, &target)?;
        }
        self.write_meta(
            id,
            &Meta {
                name: name.to_owned(),
                language: language_now.to_owned(),
                created: entry.summary.created,
                deleted: None,
            },
        )?;
        self.find(id)
    }

    /// Moves a scratch's file and record to `.deleted/` (the record says when), then empties `.deleted/` of what is
    /// older than [`DELETED_KEPT_MS`] and beyond [`DELETED_KEPT`].
    pub fn delete(&self, id: &str, now: u64) -> Result<(), Refused> {
        let _turn = self.turn();
        let entry = self.find(id)?;
        let deleted = self.sub(DELETED)?;
        let file = entry.path.file_name().ok_or(Refused::NotFound)?.to_owned();
        let meta = Meta {
            name: entry.summary.name.clone(),
            language: entry.summary.language.clone(),
            created: entry.summary.created,
            deleted: Some(now),
        };
        let bytes = serde_json::to_vec(&meta).map_err(io::Error::other)?;
        write_atomic(&deleted, &format!("{id}{DELETED_RECORD}"), &bytes)?;
        std::fs::rename(&entry.path, deleted.join(file))?;
        let _ = std::fs::remove_file(self.dir.join(META).join(format!("{id}.json")));
        Self::prune_deleted(&deleted, now);
        Ok(())
    }

    /// Empties `.deleted/` of scratches deleted more than [`DELETED_KEPT_MS`] ago, and of the oldest beyond
    /// [`DELETED_KEPT`].
    fn prune_deleted(deleted: &Path, now: u64) {
        let Ok(items) = std::fs::read_dir(deleted) else {
            return;
        };
        let mut found: Vec<(u64, String, PathBuf)> = Vec::new();
        for item in items.flatten() {
            let file = item.file_name();
            // Records (`<id>.meta.json`) do not have a scratch file's shape.
            let Some((id, _)) = file.to_str().and_then(split_name) else {
                continue;
            };
            let Ok(meta) = std::fs::symlink_metadata(item.path()) else {
                continue;
            };
            if !meta.file_type().is_file() {
                continue;
            }
            let record = deleted.join(format!("{id}{DELETED_RECORD}"));
            let when = Self::read_meta(&record)
                .and_then(|m| m.deleted)
                .unwrap_or_else(|| ms(meta.ctime(), meta.ctime_nsec()));
            found.push((when, id.to_owned(), item.path()));
        }
        found.sort_by_key(|f| std::cmp::Reverse(f.0));
        for (i, (when, id, path)) in found.iter().enumerate() {
            if i >= DELETED_KEPT || now.saturating_sub(*when) > DELETED_KEPT_MS {
                let _ = std::fs::remove_file(path);
                let _ = std::fs::remove_file(deleted.join(format!("{id}{DELETED_RECORD}")));
            }
        }
    }

    /// How many scratches and their bytes (`devtab doctor`, `disk-low`).
    pub fn usage(&self) -> io::Result<(usize, u64)> {
        let all = self.list()?;
        Ok((all.len(), all.iter().map(|e| e.summary.size).sum()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("devtabd-scratch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        Dir(d)
    }

    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path)
            .unwrap()
            .permissions()
            .mode()
            & 0o7777
    }

    #[test]
    fn made_written_renamed_and_deleted_on_disk_privately() {
        let d = dir("life");
        let s = Scratches::new(d.0.join("scratches"));
        let made = s
            .create("notes", "python", b"print(1)\n", 200, 1000)
            .unwrap();
        assert!(valid_id(&made.summary.id));
        assert_eq!(made.summary.name, "notes");
        assert_eq!(made.summary.size, 9);
        assert_eq!(made.path.extension().unwrap(), "py");
        assert_eq!(mode(&s.dir), 0o700);
        assert_eq!(mode(&made.path), 0o600);
        assert_eq!(mode(&s.dir.join(META)), 0o700);
        // A write needs the version it started from.
        let id = made.summary.id.clone();
        let v1 = made.summary.version.clone();
        let w = s.write(&id, &v1, b"print(2)\n", None, None).unwrap();
        assert_ne!(w.summary.version, v1);
        assert!(matches!(
            s.write(&id, &v1, b"lost\n", None, None),
            Err(Refused::Conflict(v)) if v == w.summary.version
        ));
        assert_eq!(std::fs::read(&w.path).unwrap(), b"print(2)\n");
        // A rename keeps the version; a new language moves the file to its extension.
        let r = s.rename(&id, "renamed", Some("markdown")).unwrap();
        assert_eq!(r.summary.version, w.summary.version);
        assert_eq!(r.path.extension().unwrap(), "md");
        assert!(!w.path.exists());
        assert_eq!(r.summary.language, "markdown");
        // A write with a language writes the new file and leaves no old one.
        let w2 = s
            .write(&id, &r.summary.version, b"# x\n", None, Some("rust"))
            .unwrap();
        assert_eq!(w2.path.extension().unwrap(), "rs");
        assert!(!r.path.exists());
        assert_eq!(mode(&w2.path), 0o600);
        // An edit outside the page gives a new version.
        std::thread::sleep(std::time::Duration::from_millis(5));
        std::fs::write(&w2.path, b"outside\n").unwrap();
        let outside = s.find(&id).unwrap();
        assert_ne!(outside.summary.version, w2.summary.version);
        assert!(matches!(
            s.write(&id, &w2.summary.version, b"x", None, None),
            Err(Refused::Conflict(_))
        ));
        // Deleting keeps the file in `.deleted/` with its record.
        s.delete(&id, 5000).unwrap();
        assert!(matches!(s.find(&id), Err(Refused::NotFound)));
        let kept = s.dir.join(DELETED).join(format!("{id}.rs"));
        assert_eq!(std::fs::read(&kept).unwrap(), b"outside\n");
        let record: Meta = serde_json::from_slice(
            &std::fs::read(s.dir.join(DELETED).join(format!("{id}{DELETED_RECORD}"))).unwrap(),
        )
        .unwrap();
        assert_eq!(record.deleted, Some(5000));
        assert_eq!(record.name, "renamed");
        assert_eq!(mode(&s.dir.join(DELETED)), 0o700);
        // Older than the time kept, it goes at the next delete.
        let other = s.create("b", "text", b"", 200, 1).unwrap();
        s.delete(&other.summary.id, 5000 + DELETED_KEPT_MS + 1)
            .unwrap();
        assert!(!kept.exists());
        assert!(
            s.dir
                .join(DELETED)
                .join(format!("{}.txt", other.summary.id))
                .exists()
        );
    }

    #[test]
    fn at_most_the_limit_and_new_names_as_the_page_gives_them() {
        let d = dir("limit");
        let s = Scratches::new(d.0.join("scratches"));
        assert_eq!(s.new_name("text").unwrap(), "scratch");
        s.create_default(3, 1).unwrap();
        s.create_default(3, 2).unwrap();
        assert_eq!(s.new_name("text").unwrap(), "scratch_2");
        // Another language's `scratch` is free.
        assert_eq!(s.new_name("python").unwrap(), "scratch");
        s.create_default(3, 3).unwrap();
        assert!(matches!(s.create_default(3, 4), Err(Refused::TooMany)));
        let names: Vec<String> = s
            .list()
            .unwrap()
            .into_iter()
            .map(|e| e.summary.name)
            .collect();
        assert_eq!(names, ["scratch", "scratch_1", "scratch_2"]);
    }

    #[test]
    fn nothing_but_regular_files_of_the_companion_s_shape_is_a_scratch_and_a_symlinked_folder_is_refused()
     {
        let d = dir("shape");
        let s = Scratches::new(d.0.join("scratches"));
        let made = s.create("a", "text", b"x", 200, 1).unwrap();
        let outside = d.0.join("outside.txt");
        std::fs::write(&outside, b"secret").unwrap();
        std::os::unix::fs::symlink(&outside, s.dir.join("s_aaaaaaaaaa.txt")).unwrap();
        std::fs::write(s.dir.join("notes.txt"), b"mine").unwrap();
        std::fs::write(s.dir.join("s_bbbbbbbbbb.TXT"), b"odd").unwrap();
        std::fs::create_dir(s.dir.join("s_cccccccccc.txt")).unwrap();
        let ids: Vec<String> = s
            .list()
            .unwrap()
            .into_iter()
            .map(|e| e.summary.id)
            .collect();
        assert_eq!(ids, std::slice::from_ref(&made.summary.id));
        assert!(matches!(s.find("s_aaaaaaaaaa"), Err(Refused::NotFound)));
        assert!(matches!(s.find("../outside"), Err(Refused::NotFound)));
        // The record gone: listed under its id, in its extension's language.
        std::fs::remove_file(s.dir.join(META).join(format!("{}.json", made.summary.id))).unwrap();
        let e = s.find(&made.summary.id).unwrap();
        assert_eq!(e.summary.name, made.summary.id);
        assert_eq!(e.summary.language, "text");
        // The folder itself a symlink: refused, nothing read through it.
        let d2 = dir("shape-link");
        std::fs::create_dir_all(&d2.0).unwrap();
        let link = d2.0.join("scratches");
        std::os::unix::fs::symlink(&s.dir, &link).unwrap();
        assert!(Scratches::new(link).list().is_err());
    }

    #[test]
    fn names_sort_as_a_tree_of_files() {
        let mut names = vec!["scratch_10.txt", "Scratch_2.txt", "scratch.txt", "a.py"];
        names.sort_by(|a, b| compare_names(a, b));
        assert_eq!(
            names,
            ["a.py", "scratch.txt", "Scratch_2.txt", "scratch_10.txt"]
        );
    }
}
