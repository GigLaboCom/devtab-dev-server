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
//! The folder is the default, `scratches/` in the state folder (as IDEs keep theirs in their own folder of
//! `~/Library/Application Support`), or the one the person chose (`[scratches] dir`, `devtab scratch dir`, the menu
//! bar's settings window; never the page). A chosen folder passes [`check_dir`] first: absolute, this user's, not a
//! symlink, not the root, the home folder or one holding it, not inside the state folder or an added project. A
//! change of folder ([`Scratches::switch`]) moves every scratch and deleted scratch there, one file at a time (a
//! rename on one volume; across volumes a copy flushed and renamed into place before the original goes); what cannot
//! move stays in the folder before and is named.
//!
//! One operation at a time (`Scratches::turn`): the check of a version and the rename that follows are not
//! interleaved with another write. A file the person moves into the folder under another name is not a scratch; a
//! scratch file whose record is gone (the record deleted, the file taken back from `.deleted/` alone) is listed under
//! its id, in the language of its extension.

use crate::sys::MetadataExt as _;
use devtab_companion_api::scratch::{
    DEFAULT_LANGUAGE, DEFAULT_NAME, ScratchDirSource, ScratchLeft, ScratchSummary, extension_of,
    language_of, valid_id,
};
use serde::{Deserialize, Serialize};
use std::io::{self, Read as _, Write as _};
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
struct Meta {
    name: String,
    language: String,
    created: u64,
    /// When it was deleted (only in `.deleted/`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deleted: Option<u64>,
    /// Keys of a later version, kept.
    #[serde(flatten)]
    other: serde_json::Map<String, serde_json::Value>,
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

/// The folder in effect, and whether the person chose it.
#[derive(Debug, Clone)]
struct Place {
    dir: PathBuf,
    chosen: bool,
}

/// The scratches' folder and its one operation at a time.
pub struct Scratches {
    /// The default folder (`Layout::scratches`).
    default: PathBuf,
    place: Mutex<Place>,
    turn: Mutex<()>,
}

/// What the system says of a file, as a version: 16 hexadecimal characters. `id` is the file's identity
/// (`sys::file_id`).
fn version_of(id: (u64, u64), meta: &std::fs::Metadata) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for n in [
        id.0,
        id.1,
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

/// Makes the scratches' folder usable: the default made 0700 with its parents if it is not there (and tightened to
/// 0700); a chosen one made 0700 if it is not there, its parent never made (a folder on a volume not mounted is
/// not made on the startup disk instead), its mode left as the person set it. Refused when it is a symlink, not a
/// folder or another user's.
fn open_folder(dir: &Path, chosen: bool) -> io::Result<()> {
    if !chosen {
        return crate::dirs::ensure_private_dir(dir);
    }
    match std::fs::symlink_metadata(dir) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            crate::sys::create_dir_with_mode(dir, 0o700)?;
        }
        Err(e) => return Err(e),
    }
    let meta = std::fs::symlink_metadata(dir)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            "not a folder (a symlink or a file)",
        ));
    }
    if crate::sys::owner_uid(dir, &meta) != crate::sys::uid() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the folder belongs to another user",
        ));
    }
    Ok(())
}

/// What [`check_dir`] needs besides the folder.
pub struct DirRules<'a> {
    /// The home folder, as the companion knows it (`Layout::home`).
    pub home: &'a Path,
    /// The state folder (`Layout::root`).
    pub state: &'a Path,
    /// The default scratches' folder (`Layout::scratches`).
    pub default: &'a Path,
    /// The added projects' roots (canonical, as `config.toml` keeps them).
    pub projects: Vec<PathBuf>,
    /// This user.
    pub uid: u32,
}

/// A folder [`check_dir`] accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedDir {
    /// The folder to keep and use: its parent with every symlink resolved (below the home folder, under the home
    /// folder's own name), then its own name.
    pub dir: PathBuf,
    /// It is the default folder: the setting goes away.
    pub is_default: bool,
    /// What the person should know: the system's guard of the folders of documents, others able to read it.
    pub warnings: Vec<String>,
}

/// Why a folder cannot hold the scratches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirRefusal {
    NotAbsolute,
    /// A `..` in it.
    Dotted,
    /// The root, the home folder or a folder holding it.
    TooBroad,
    /// Its parent is not there (or not a folder).
    NoParent,
    Symlink,
    NotAFolder,
    /// Another user's.
    NotYours,
    /// Inside the companion's state folder (the default folder itself is the default).
    InsideState,
    /// Inside an added project: the project's root, `~/…`.
    InsideProject(String),
    /// The system refused to say what it is.
    Unusable(String),
}

impl DirRefusal {
    /// The sentence `devtab scratch dir` and the settings window show.
    pub fn sentence(&self) -> String {
        match self {
            DirRefusal::NotAbsolute => "the folder must be an absolute path".into(),
            DirRefusal::Dotted => "the folder must not contain `..`: name it plainly".into(),
            DirRefusal::TooBroad => {
                "not the root, your home folder or a folder holding it: choose a folder of its own, such as \
                 ~/scratches"
                    .into()
            }
            DirRefusal::NoParent => {
                "the folder that would hold it is not there: make it first (only the last folder is made)".into()
            }
            DirRefusal::Symlink => {
                "the folder is a symlink: choose the folder it points to (nothing here follows a symlink)".into()
            }
            DirRefusal::NotAFolder => "that is a file, not a folder".into(),
            DirRefusal::NotYours => "the folder belongs to another user of this computer".into(),
            DirRefusal::InsideState => {
                "not inside the companion's own folder: choose the default (`devtab scratch dir --default`) or a \
                 folder elsewhere"
                    .into()
            }
            DirRefusal::InsideProject(root) => format!(
                "the folder is inside the added project {root}: scratches are files of no project, so they live \
                 outside every project"
            ),
            DirRefusal::Unusable(e) => format!("the folder cannot be used: {e}"),
        }
    }
}

/// `path` with symlinks resolved as far as it exists: the canonical parent and the last name.
fn resolved(path: &Path) -> PathBuf {
    devtab_companion_api::platform::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Whether `dir` may hold the scratches, and the form of it to keep (S6: nothing followed later). The rules: an
/// absolute path without `..`; not the root, the home folder or a folder holding it; its parent there; not a
/// symlink, a file or another user's folder; not inside the state folder (but the default folder itself) or an
/// added project. It need not exist: it is made 0700 at first use.
pub fn check_dir(dir: &Path, rules: &DirRules<'_>) -> Result<CheckedDir, DirRefusal> {
    if !dir.is_absolute() {
        return Err(DirRefusal::NotAbsolute);
    }
    if dir
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(DirRefusal::Dotted);
    }
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
        return Err(DirRefusal::TooBroad);
    };
    let parent =
        devtab_companion_api::platform::canonicalize(parent).map_err(|_| DirRefusal::NoParent)?;
    if !parent.is_dir() {
        return Err(DirRefusal::NoParent);
    }
    let canonical = parent.join(name);
    let home = resolved(rules.home);
    if home.starts_with(&canonical) {
        return Err(DirRefusal::TooBroad);
    }
    let meta = match std::fs::symlink_metadata(&canonical) {
        Ok(m) if m.file_type().is_symlink() => return Err(DirRefusal::Symlink),
        Ok(m) if !m.is_dir() => return Err(DirRefusal::NotAFolder),
        Ok(m) if crate::sys::owner_uid(&canonical, &m) != rules.uid => {
            return Err(DirRefusal::NotYours);
        }
        Ok(m) => Some(m),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(DirRefusal::Unusable(e.to_string())),
    };
    let state = resolved(rules.state);
    let default = rules
        .default
        .file_name()
        .map_or_else(|| resolved(rules.default), |n| state.join(n));
    let is_default = canonical == default;
    if !is_default && canonical.starts_with(&state) {
        return Err(DirRefusal::InsideState);
    }
    // Below the home folder, kept under the home folder's own name (`~/…` in what the person reads).
    let kept = canonical
        .strip_prefix(&home)
        .map_or_else(|_| canonical.clone(), |rest| rules.home.join(rest));
    if let Some(root) = rules
        .projects
        .iter()
        .find(|root| canonical.starts_with(root))
    {
        // `~/` and the rest with `/`, as the page's `displayPath` (on Windows too).
        let shown = root.strip_prefix(&home).map_or_else(
            |_| root.display().to_string(),
            |r| {
                format!(
                    "~/{}",
                    r.display()
                        .to_string()
                        .replace(std::path::MAIN_SEPARATOR, "/")
                )
            },
        );
        return Err(DirRefusal::InsideProject(shown));
    }
    let mut warnings = Vec::new();
    let guarded = devtab_companion_api::platform::SYSTEM_GUARDED_IN_HOME
        .iter()
        .map(|(rel, words)| (home.join(rel), *words))
        .chain(
            devtab_companion_api::platform::SYSTEM_GUARDED
                .iter()
                .map(|(abs, words)| (PathBuf::from(abs), *words)),
        )
        .find(|(at, _)| canonical.starts_with(at));
    if let Some((_, words)) = guarded {
        warnings.push(format!(
            "the folder is in {words}, which macOS guards from programs in the background: the companion (a \
             launchd agent) may be asked about it, or refused, until you allow it in System Settings, Privacy & \
             Security, Files and Folders (or Full Disk Access); meanwhile the page keeps its scratches in the \
             browser. A folder elsewhere, such as ~/scratches, needs nothing."
        ));
    }
    if let Some(m) = &meta
        && crate::sys::privacy_mode(&canonical, m) & 0o077 != 0
    {
        warnings.push(format!(
            "other users of this computer can look into the folder (mode {:o}): each scratch is private (0600), but \
             their ids show; `chmod 700` the folder to close it",
            crate::sys::privacy_mode(&canonical, m)
        ));
    }
    Ok(CheckedDir {
        dir: if is_default {
            rules.default.to_path_buf()
        } else {
            kept
        },
        is_default,
        warnings,
    })
}

/// What a change of folder did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Moved {
    /// Scratches moved, and deleted ones (`.deleted/`).
    pub moved: u64,
    pub moved_deleted: u64,
    /// What stayed in the folder before, and why.
    pub left: Vec<ScratchLeft>,
}

/// Moves the file `from` into `to_dir` under `name`, never over a file there: a rename on the same volume (atomic);
/// across volumes [`copy_across`].
fn move_file(from: &Path, to_dir: &Path, name: &str) -> io::Result<()> {
    let target = to_dir.join(name);
    match std::fs::symlink_metadata(&target) {
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "a file of that name is already there",
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    match std::fs::rename(from, &target) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => copy_across(from, to_dir, name),
        other => other,
    }
}

/// The move of a file to another volume: its bytes into a new temporary file beside the target (never through a
/// symlink), 0600, with its time of change kept, flushed and renamed into place; then the original removed. Until
/// the rename the target is not there; after it, at worst the original is there too.
fn copy_across(from: &Path, to_dir: &Path, name: &str) -> io::Result<()> {
    let mut source = crate::sys::open_read_nofollow(from)?;
    let meta = source.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let suffix = crate::open_files::random_hex(8)?;
    let tmp = to_dir.join(format!(".{name}.{suffix}.tmp"));
    let copied = (|| -> io::Result<()> {
        let mut f = crate::sys::create_new_nofollow(&tmp, 0o600)?;
        io::copy(&mut source, &mut f)?;
        f.set_modified(meta.modified()?)?;
        f.sync_all()
    })();
    let placed = copied.and_then(|()| std::fs::rename(&tmp, to_dir.join(name)));
    if let Err(e) = placed {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::remove_file(from)
}

/// Moves a scratch's file and its record (`record` in `from_records`, named `record_name` in `to_records`): the
/// record copied first, the file moved, then the record before removed; a file that cannot move takes its copied
/// record back. `Err` names why the scratch stayed.
fn move_scratch(
    file: &Path,
    to: &Path,
    record: &Path,
    to_records: &Path,
    record_name: &str,
) -> Result<(), String> {
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "its file has no name".to_owned())?
        .to_owned();
    let copied = match read_small(record, META_MAX) {
        Some(bytes) => {
            crate::dirs::ensure_private_dir(to_records).map_err(|e| e.to_string())?;
            write_atomic(to_records, record_name, &bytes).map_err(|e| e.to_string())?;
            true
        }
        None => false,
    };
    if let Err(e) = move_file(file, to, &name) {
        if copied {
            let _ = std::fs::remove_file(to_records.join(record_name));
        }
        return Err(e.to_string());
    }
    if copied {
        let _ = std::fs::remove_file(record);
    }
    Ok(())
}

impl Scratches {
    /// The scratches in the default folder.
    pub fn new(default: PathBuf) -> Self {
        Self::at(default, None)
    }

    /// The scratches in the folder the person chose (`[scratches] dir`), else in the default one.
    pub fn at(default: PathBuf, chosen: Option<PathBuf>) -> Self {
        let place = match chosen {
            Some(dir) => Place { dir, chosen: true },
            None => Place {
                dir: default.clone(),
                chosen: false,
            },
        };
        Self {
            default,
            place: Mutex::new(place),
            turn: Mutex::new(()),
        }
    }

    fn place(&self) -> Place {
        self.place
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The folder in effect (`devtab scratch path`, `devtab doctor`).
    pub fn dir(&self) -> PathBuf {
        self.place().dir
    }

    /// Where the folder comes from.
    pub fn source(&self) -> ScratchDirSource {
        if self.place().chosen {
            ScratchDirSource::Setting
        } else {
            ScratchDirSource::Default
        }
    }

    /// The default folder.
    pub fn default_dir(&self) -> &Path {
        &self.default
    }

    /// Makes `dir` usable as the folder (`chosen`: the person's) without changing anything else: what
    /// `devtab scratch dir` does before it writes the setting.
    pub fn prepare(dir: &Path, chosen: bool) -> io::Result<()> {
        open_folder(dir, chosen)
    }

    fn turn(&self) -> MutexGuard<'_, ()> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The folder: the default made 0700 if it is not there; a chosen one made 0700 if it is not there (its parent
    /// must be). Refused when it is a symlink, not a folder or another user's.
    fn folder(&self) -> io::Result<PathBuf> {
        let place = self.place();
        open_folder(&place.dir, place.chosen)?;
        Ok(place.dir)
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
        let name = format!("{id}.json");
        // What a later version wrote about the scratch stays with it.
        let mut meta = meta.clone();
        if let Some(before) = Self::read_meta(&dir.join(&name)) {
            meta.other = before.other;
        }
        let bytes = serde_json::to_vec(&meta).map_err(io::Error::other)?;
        write_atomic(&dir, &name, &bytes).map(|_| ())
    }

    /// The scratch a file of the folder `dir` is, with what the system says of it.
    fn entry(dir: &Path, id: &str, ext: &str, meta: &std::fs::Metadata) -> Entry {
        let record = Self::read_meta(&dir.join(META).join(format!("{id}.json")));
        let (name, language, created) = match record {
            Some(m) => (m.name, m.language, m.created),
            // The record is gone: the scratch under its id, in its extension's language.
            None => (
                id.to_owned(),
                language_of(ext).to_owned(),
                ms(meta.mtime(), meta.mtime_nsec()),
            ),
        };
        let path = dir.join(format!("{id}.{ext}"));
        Entry {
            summary: ScratchSummary {
                id: id.to_owned(),
                name,
                language,
                size: meta.size(),
                created,
                modified: ms(meta.mtime(), meta.mtime_nsec()),
                version: version_of(crate::sys::file_id(&path, meta), meta),
            },
            path,
        }
    }

    /// Every scratch, by file name (then by when it was made).
    pub fn list(&self) -> io::Result<Vec<Entry>> {
        Self::list_in(&self.folder()?)
    }

    /// Every scratch of the folder `folder`.
    fn list_in(folder: &Path) -> io::Result<Vec<Entry>> {
        let mut out: Vec<Entry> = Vec::new();
        let dir = match std::fs::read_dir(folder) {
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
            out.push(Self::entry(folder, id, ext, &meta));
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
        entry.summary.version = version_of(crate::sys::file_id_of(&file)?, &meta);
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
        write_atomic(&self.folder()?, &format!("{id}.{ext}"), text)?;
        self.write_meta(
            &id,
            &Meta {
                name: name.to_owned(),
                language: language.to_owned(),
                created: now,
                deleted: None,
                other: serde_json::Map::new(),
            },
        )?;
        self.find(&id)
    }

    /// An empty scratch in plain text, named as the page names a new one.
    pub fn create_default(&self, max_count: u64, now: u64) -> Result<Entry, Refused> {
        self.create_new(DEFAULT_LANGUAGE, max_count, now)
    }

    /// An empty scratch in `language` (a [`valid_language`](devtab_companion_api::scratch::valid_language)), named
    /// as the page names a new one (`devtab scratch new [--language]`, the menu bar's New Scratch…).
    pub fn create_new(&self, language: &str, max_count: u64, now: u64) -> Result<Entry, Refused> {
        let name = self.new_name(language)?;
        self.create(&name, language, b"", max_count, now)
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
        let version = |m: &std::fs::Metadata| version_of(crate::sys::file_id(&entry.path, m), m);
        if current.as_ref().map(version).as_deref() != Some(base) {
            let _ = std::fs::remove_file(&tmp);
            return match current {
                Some(m) if m.file_type().is_file() => Err(Refused::Conflict(version(&m))),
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
                    other: serde_json::Map::new(),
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
                other: serde_json::Map::new(),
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
            other: Self::read_meta(&self.dir().join(META).join(format!("{id}.json")))
                .map_or_default(|m| m.other),
        };
        let bytes = serde_json::to_vec(&meta).map_err(io::Error::other)?;
        write_atomic(&deleted, &format!("{id}{DELETED_RECORD}"), &bytes)?;
        std::fs::rename(&entry.path, deleted.join(file))?;
        let _ = std::fs::remove_file(self.dir().join(META).join(format!("{id}.json")));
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

    /// Makes `to` the folder (`chosen`: the person's, else the default), moving every scratch and deleted scratch of
    /// the folder before into it, each with its record, one file at a time ([`move_file`]). A scratch whose id is
    /// already there, or whose file cannot move, stays where it was and is named in [`Moved::left`]; the folder
    /// before stays (its emptied `.meta/` and `.deleted/` removed). Nothing moves when `to` cannot be used.
    pub fn switch(&self, to: PathBuf, chosen: bool) -> io::Result<Moved> {
        let _turn = self.turn();
        let from = self.dir();
        let mut moved = Moved::default();
        if from != to {
            open_folder(&to, chosen)?;
            let usable = std::fs::symlink_metadata(&from)
                .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink());
            if usable {
                Self::move_live(&from, &to, &mut moved);
                Self::move_deleted(&from, &to, &mut moved);
                let _ = std::fs::remove_dir(from.join(META));
                let _ = std::fs::remove_dir(from.join(DELETED));
            }
        }
        *self.place.lock().unwrap_or_else(PoisonError::into_inner) = Place { dir: to, chosen };
        Ok(moved)
    }

    /// The scratches of `from` into `to`.
    fn move_live(from: &Path, to: &Path, moved: &mut Moved) {
        let Ok(old) = Self::list_in(from) else {
            return;
        };
        let there: std::collections::HashSet<String> = Self::list_in(to)
            .unwrap_or_default()
            .into_iter()
            .map(|e| e.summary.id)
            .collect();
        for entry in old {
            let id = entry.summary.id;
            let outcome = if there.contains(&id) {
                Err("a scratch with the same id is already in the new folder".to_owned())
            } else {
                move_scratch(
                    &entry.path,
                    to,
                    &from.join(META).join(format!("{id}.json")),
                    &to.join(META),
                    &format!("{id}.json"),
                )
            };
            match outcome {
                Ok(()) => moved.moved += 1,
                Err(reason) => moved.left.push(ScratchLeft {
                    id,
                    deleted: false,
                    reason,
                }),
            }
        }
    }

    /// The deleted scratches of `from` (`.deleted/`) into `to`'s.
    fn move_deleted(from: &Path, to: &Path, moved: &mut Moved) {
        let (old, new) = (from.join(DELETED), to.join(DELETED));
        let Ok(items) = std::fs::read_dir(&old) else {
            return;
        };
        let mut files: Vec<(String, PathBuf)> = Vec::new();
        for item in items.flatten() {
            let file = item.file_name();
            let Some((id, _)) = file.to_str().and_then(split_name) else {
                continue;
            };
            if std::fs::symlink_metadata(item.path()).is_ok_and(|m| m.file_type().is_file()) {
                files.push((id.to_owned(), item.path()));
            }
        }
        files.sort();
        for (id, path) in files {
            let taken = std::fs::read_dir(&new).is_ok_and(|items| {
                items.flatten().any(|i| {
                    i.file_name()
                        .to_str()
                        .and_then(split_name)
                        .is_some_and(|(other, _)| other == id)
                })
            });
            let outcome = if taken {
                Err("a deleted scratch with the same id is already in the new folder".to_owned())
            } else {
                crate::dirs::ensure_private_dir(&new)
                    .map_err(|e| e.to_string())
                    .and_then(|()| {
                        let record = format!("{id}{DELETED_RECORD}");
                        move_scratch(&path, &new, &old.join(&record), &new, &record)
                    })
            };
            match outcome {
                Ok(()) => moved.moved_deleted += 1,
                Err(reason) => moved.left.push(ScratchLeft {
                    id,
                    deleted: true,
                    reason,
                }),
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

    /// A symlink of the target's kind (Windows tells files and folders apart).
    fn make_link(target: impl AsRef<Path>, at: impl AsRef<Path>) -> io::Result<()> {
        let (target, at) = (target.as_ref(), at.as_ref());
        if target.is_dir() {
            crate::sys::symlink_dir(target, at)
        } else {
            crate::sys::symlink_file(target, at)
        }
    }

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

    /// The permission bits of `path`, as the system has them (`sys::privacy_mode`: on Windows 0700 or 0600 for a
    /// private folder or file).
    fn mode(path: &Path) -> u32 {
        crate::sys::privacy_mode(path, &std::fs::symlink_metadata(path).unwrap())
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
        assert_eq!(mode(&s.dir()), 0o700);
        assert_eq!(mode(&made.path), 0o600);
        assert_eq!(mode(&s.dir().join(META)), 0o700);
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
        // An edit outside the page gives a new version (its time set a second later, not waited for).
        let before = std::fs::metadata(&w2.path).unwrap().modified().unwrap();
        std::fs::write(&w2.path, b"outside\n").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&w2.path)
            .unwrap()
            .set_modified(before + std::time::Duration::from_secs(1))
            .unwrap();
        let outside = s.find(&id).unwrap();
        assert_ne!(outside.summary.version, w2.summary.version);
        assert!(matches!(
            s.write(&id, &w2.summary.version, b"x", None, None),
            Err(Refused::Conflict(_))
        ));
        // Deleting keeps the file in `.deleted/` with its record.
        s.delete(&id, 5000).unwrap();
        assert!(matches!(s.find(&id), Err(Refused::NotFound)));
        let kept = s.dir().join(DELETED).join(format!("{id}.rs"));
        assert_eq!(std::fs::read(&kept).unwrap(), b"outside\n");
        let record: Meta = serde_json::from_slice(
            &std::fs::read(s.dir().join(DELETED).join(format!("{id}{DELETED_RECORD}"))).unwrap(),
        )
        .unwrap();
        assert_eq!(record.deleted, Some(5000));
        assert_eq!(record.name, "renamed");
        assert_eq!(mode(&s.dir().join(DELETED)), 0o700);
        // Older than the time kept, it goes at the next delete.
        let other = s.create("b", "text", b"", 200, 1).unwrap();
        s.delete(&other.summary.id, 5000 + DELETED_KEPT_MS + 1)
            .unwrap();
        assert!(!kept.exists());
        assert!(
            s.dir()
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
        make_link(&outside, s.dir().join("s_aaaaaaaaaa.txt")).unwrap();
        std::fs::write(s.dir().join("notes.txt"), b"mine").unwrap();
        std::fs::write(s.dir().join("s_bbbbbbbbbb.TXT"), b"odd").unwrap();
        std::fs::create_dir(s.dir().join("s_cccccccccc.txt")).unwrap();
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
        std::fs::remove_file(s.dir().join(META).join(format!("{}.json", made.summary.id))).unwrap();
        let e = s.find(&made.summary.id).unwrap();
        assert_eq!(e.summary.name, made.summary.id);
        assert_eq!(e.summary.language, "text");
        // The folder itself a symlink: refused, nothing read through it.
        let d2 = dir("shape-link");
        std::fs::create_dir_all(&d2.0).unwrap();
        let link = d2.0.join("scratches");
        make_link(s.dir(), &link).unwrap();
        assert!(Scratches::new(link).list().is_err());
    }

    /// A home folder with the companion's state folder and an added project in it, in a canonical temporary folder.
    struct Home {
        _dir: Dir,
        /// The home folder itself.
        root: PathBuf,
        state: PathBuf,
        default: PathBuf,
        project: PathBuf,
    }

    fn home(name: &str) -> Home {
        let d = dir(name);
        std::fs::create_dir_all(&d.0).unwrap();
        let home = devtab_companion_api::platform::canonicalize(&d.0)
            .unwrap()
            .join("home");
        let state = home.join(devtab_companion_api::platform::STATE_IN_HOME);
        let project = home.join("code/project");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(&project).unwrap();
        Home {
            _dir: d,
            default: state.join("scratches"),
            root: home,
            state,
            project,
        }
    }

    impl Home {
        fn rules(&self) -> DirRules<'_> {
            DirRules {
                home: &self.root,
                state: &self.state,
                default: &self.default,
                projects: vec![self.project.clone()],
                uid: crate::sys::uid(),
            }
        }
    }

    #[test]
    fn a_chosen_folder_is_refused_as_a_symlink_inside_a_project_another_user_s_or_too_broad() {
        let h = home("rules");
        let rules = h.rules();
        let refused = |p: &Path| check_dir(p, &rules).unwrap_err();
        assert_eq!(refused(Path::new("notes")), DirRefusal::NotAbsolute);
        assert_eq!(
            refused(&h.root.join("code/../scratches")),
            DirRefusal::Dotted
        );
        // The root (of the home folder's file system: a drive's on Windows), the home folder and a folder holding
        // it.
        let root = h.root.ancestors().last().unwrap();
        assert_eq!(refused(root), DirRefusal::TooBroad);
        assert_eq!(refused(&h.root), DirRefusal::TooBroad);
        assert_eq!(refused(h.root.parent().unwrap()), DirRefusal::TooBroad);
        // Only the last folder is made.
        assert_eq!(
            refused(&h.root.join("missing/scratches")),
            DirRefusal::NoParent
        );
        // A symlink, even to a good folder; a file.
        let real = h.root.join("real");
        std::fs::create_dir(&real).unwrap();
        make_link(&real, h.root.join("link")).unwrap();
        assert_eq!(refused(&h.root.join("link")), DirRefusal::Symlink);
        std::fs::write(h.root.join("file"), b"x").unwrap();
        assert_eq!(refused(&h.root.join("file")), DirRefusal::NotAFolder);
        // Inside an added project, or the project itself.
        assert_eq!(
            refused(&h.project.join("scratches")),
            DirRefusal::InsideProject("~/code/project".into())
        );
        assert_eq!(
            refused(&h.project),
            DirRefusal::InsideProject("~/code/project".into())
        );
        // Inside the companion's own folder, but its default folder.
        assert_eq!(refused(&h.state.join("snapshots")), DirRefusal::InsideState);
        let default = check_dir(&h.default, &rules).unwrap();
        assert!(default.is_default);
        // Another user's folder.
        let theirs = DirRules {
            uid: crate::sys::uid() + 1,
            ..h.rules()
        };
        assert_eq!(check_dir(&real, &theirs).unwrap_err(), DirRefusal::NotYours);
        #[cfg(unix)]
        if crate::sys::uid() != 0 {
            assert_eq!(refused(Path::new("/usr/share")), DirRefusal::NotYours);
        }
        // Every refusal says what to do in a sentence.
        for r in [
            DirRefusal::NotAbsolute,
            DirRefusal::TooBroad,
            DirRefusal::Symlink,
            DirRefusal::InsideProject("~/p".into()),
        ] {
            assert!(r.sentence().len() > 20, "{r:?}");
        }
    }

    #[test]
    fn a_chosen_folder_is_kept_without_symlinks_and_warned_about_where_the_system_guards_it() {
        let h = home("accepted");
        let rules = h.rules();
        // Not there yet: accepted, made at first use.
        let fresh = check_dir(&h.root.join("scratches"), &rules).unwrap();
        assert_eq!(fresh.dir, h.root.join("scratches"));
        assert!(!fresh.is_default && fresh.warnings.is_empty());
        // A symlink on the way is resolved: the folder kept is the real one.
        let real = h.root.join("notes");
        std::fs::create_dir(&real).unwrap();
        make_link(&real, h.root.join("n")).unwrap();
        assert_eq!(
            check_dir(&h.root.join("n/scratches"), &rules).unwrap().dir,
            real.join("scratches")
        );
        // Documents: macOS asks a program in the background first; Linux guards no folder.
        std::fs::create_dir(h.root.join("Documents")).unwrap();
        let guarded = check_dir(&h.root.join("Documents/scratches"), &rules).unwrap();
        if cfg!(target_os = "macos") {
            assert_eq!(guarded.warnings.len(), 1);
            assert!(
                guarded.warnings[0].contains("the Documents folder"),
                "{guarded:?}"
            );
        } else {
            assert!(guarded.warnings.is_empty(), "{guarded:?}");
        }
        // A folder others can look into is accepted with a warning; its mode is the person's (unix bits).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();
            let open = check_dir(&real, &rules).unwrap();
            assert!(open.warnings[0].contains("mode 755"), "{open:?}");
        }
    }

    #[test]
    fn a_chosen_folder_is_made_0700_without_its_parent_and_never_through_a_symlink() {
        let h = home("made");
        let chosen = h.root.join("scratches");
        let s = Scratches::at(h.default.clone(), Some(chosen.clone()));
        assert_eq!(s.source(), ScratchDirSource::Setting);
        s.create("a", "text", b"x", 200, 1).unwrap();
        assert_eq!(mode(&chosen), 0o700);
        // An existing folder keeps its mode.
        let open = h.root.join("open");
        std::fs::create_dir(&open).unwrap();
        crate::sys::set_mode(&open, 0o755).unwrap();
        let before = mode(&open);
        Scratches::at(h.default.clone(), Some(open.clone()))
            .list()
            .unwrap();
        assert_eq!(mode(&open), before);
        // On a volume not mounted: nothing is made on the startup disk instead.
        let unmounted = h.root.join("Volume/scratches");
        assert!(
            Scratches::at(h.default.clone(), Some(unmounted))
                .list()
                .is_err()
        );
        assert!(!h.root.join("Volume").exists());
        // A symlink in its place: refused, nothing read through it.
        let link = h.root.join("link");
        make_link(&chosen, &link).unwrap();
        assert!(Scratches::at(h.default.clone(), Some(link)).list().is_err());
    }

    #[test]
    fn a_change_of_folder_moves_every_scratch_with_its_record_and_leaves_what_cannot_move() {
        let h = home("move");
        let s = Scratches::new(h.default.clone());
        let kept = s.create("notes", "python", b"print(1)\n", 200, 1).unwrap();
        let gone = s.create("old", "text", b"bye", 200, 2).unwrap();
        s.delete(&gone.summary.id, 3).unwrap();
        let to = h.root.join("scratches");
        let moved = s.switch(to.clone(), true).unwrap();
        assert_eq!(
            moved,
            Moved {
                moved: 1,
                moved_deleted: 1,
                left: Vec::new()
            }
        );
        assert_eq!(s.dir(), to);
        assert_eq!(s.source(), ScratchDirSource::Setting);
        // The same scratch: its name, its text, its version (a rename on one volume keeps the file).
        let now = s.find(&kept.summary.id).unwrap();
        assert_eq!(now.summary.name, "notes");
        assert_eq!(now.summary.version, kept.summary.version);
        assert_eq!(now.path, to.join(format!("{}.py", kept.summary.id)));
        assert!(
            to.join(DELETED)
                .join(format!("{}{DELETED_RECORD}", gone.summary.id))
                .is_file()
        );
        // Nothing of it left in the folder before.
        assert!(Scratches::list_in(&h.default).unwrap().is_empty());
        assert!(!h.default.join(META).exists() && !h.default.join(DELETED).exists());
        // Back to the default, with a scratch of the same id already there: it stays, named; the other moves.
        let other = s.create("other", "text", b"2", 200, 4).unwrap();
        std::fs::write(
            h.default.join(format!("{}.py", kept.summary.id)),
            b"older\n",
        )
        .unwrap();
        let back = s.switch(h.default.clone(), false).unwrap();
        assert_eq!(back.moved, 1);
        assert_eq!(back.moved_deleted, 1);
        assert_eq!(back.left.len(), 1);
        assert_eq!(back.left[0].id, kept.summary.id);
        assert!(!back.left[0].deleted);
        assert_eq!(s.source(), ScratchDirSource::Default);
        assert_eq!(
            std::fs::read(to.join(format!("{}.py", kept.summary.id))).unwrap(),
            b"print(1)\n"
        );
        assert_eq!(s.find(&other.summary.id).unwrap().summary.name, "other");
        // The folder the scratches go to cannot be made: nothing moves, the folder stays.
        let before = s.list().unwrap().len();
        assert!(s.switch(h.root.join("missing/x"), true).is_err());
        assert_eq!(s.dir(), h.default);
        assert_eq!(s.list().unwrap().len(), before);
    }

    #[test]
    fn across_volumes_a_scratch_is_copied_flushed_and_renamed_with_its_time_then_the_original_goes()
    {
        let h = home("across");
        let (from, to) = (h.root.join("a"), h.root.join("b"));
        std::fs::create_dir(&from).unwrap();
        std::fs::create_dir(&to).unwrap();
        let file = from.join("s_aaaaaaaaaa.txt");
        std::fs::write(&file, b"text").unwrap();
        let when = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(when)
            .unwrap();
        copy_across(&file, &to, "s_aaaaaaaaaa.txt").unwrap();
        let moved = to.join("s_aaaaaaaaaa.txt");
        assert_eq!(std::fs::read(&moved).unwrap(), b"text");
        assert_eq!(mode(&moved), 0o600);
        assert_eq!(std::fs::metadata(&moved).unwrap().modified().unwrap(), when);
        assert!(!file.exists());
        // Never over a file there, never from a symlink.
        std::fs::write(&file, b"again").unwrap();
        assert!(move_file(&file, &to, "s_aaaaaaaaaa.txt").is_err());
        make_link(&moved, from.join("s_bbbbbbbbbb.txt")).unwrap();
        assert!(copy_across(&from.join("s_bbbbbbbbbb.txt"), &to, "s_bbbbbbbbbb.txt").is_err());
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

    #[test]
    fn what_a_later_version_says_of_a_scratch_stays_with_it() {
        let d = dir("later");
        let s = Scratches::new(d.0.join("scratches"));
        let made = s.create("one", "text", b"1", 100, 4).unwrap();
        let id = made.summary.id;
        let record = s.dir().join(META).join(format!("{id}.json"));
        let read = |path: &Path| -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
        };
        let mut meta = read(&record);
        meta["later"] = serde_json::json!({"a": 1});
        std::fs::write(&record, meta.to_string()).unwrap();
        assert_eq!(s.find(&id).unwrap().summary.name, "one");
        s.rename(&id, "two", None).unwrap();
        assert_eq!(read(&record)["name"], "two");
        assert_eq!(read(&record)["later"], meta["later"]);
        s.delete(&id, 200).unwrap();
        let gone = s.dir().join(DELETED).join(format!("{id}{DELETED_RECORD}"));
        assert_eq!(read(&gone)["later"], meta["later"]);
    }
}
