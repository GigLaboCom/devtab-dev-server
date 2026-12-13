//! Step 7 of the specification's §3: the verified archive unpacked into `<state>/versions/<version>/`, entry by entry,
//! or not at all.
//!
//! The archive is what `script/package` makes: one top folder `devtab-<version>-<os>-<arch>/` holding `bin/` (the
//! programs, `devtab-git` — a symbolic link to `devtab` on macOS and Linux, a copy on Windows —, the helpers, the
//! server's licences) and `LICENSE.md`, `README.md`, `CHANGELOG.md`. What is inside the top folder lands in
//! `versions/<version>/`: `versions/<version>/bin/…` and the three documents beside it.
//!
//! Every entry must be a folder, a regular file, or the one link `bin/devtab-git → devtab`, at a relative path inside
//! the top folder: an absolute path, `..`, `.`, a drive or a `:`, a control character, a device, a FIFO, a hard link,
//! any other link, a second entry for the same file, or more entries or bytes than [`Limits`] allows refuses the whole
//! archive and leaves nothing behind. Files are written new (never through anything already there), `0755` when the
//! archive marks them executable and `0644` otherwise; nothing keeps a set-uid bit. The link is made last, after every
//! file, so nothing is ever written through it. The archive is signed and ours: these are bounds, not a sandbox.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};

use crate::Format;

/// The one link an archive may hold, relative to its top folder, and where it points.
pub const LINK: (&str, &str) = ("bin/devtab-git", "devtab");

/// What an archive may expand to, as data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Entries (folders, files, the link). A release holds a few hundred.
    pub entries: usize,
    /// Bytes written, all files together. A release is about 200 MB unpacked.
    pub bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            entries: 20_000,
            bytes: 2 * 1024 * 1024 * 1024,
        }
    }
}

/// Why an archive was not unpacked. Each leaves nothing behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// An entry outside the top folder `devtab-<version>-<os>-<arch>/`.
    Outside(String),
    /// A path that is absolute, holds `..`, `.`, a drive, a `:`, a backslash in a `.tar.gz`, a control character, or
    /// is not UTF-8.
    Path(String),
    /// An entry that is neither a folder, a regular file nor the one link: a device, a FIFO, a hard link…
    EntryType(String),
    /// A link other than `bin/devtab-git → devtab`, or an entry under it.
    Link(String),
    /// A second entry for a file already written.
    Duplicate(String),
    /// More entries than [`Limits::entries`].
    TooManyEntries,
    /// More bytes than [`Limits::bytes`].
    TooLarge,
    /// The archive lacks a program every release has (`bin/devtabd`, `bin/devtab`).
    Incomplete(String),
    /// The archive cannot be read: not gzip, not tar, not zip, cut short.
    Corrupt(String),
    /// The folder could not be written.
    Write(io::ErrorKind),
}

impl Refused {
    /// The word of the journal.
    pub fn code(&self) -> &'static str {
        match self {
            Refused::Outside(_) => "outside",
            Refused::Path(_) => "path",
            Refused::EntryType(_) => "entry-type",
            Refused::Link(_) => "link",
            Refused::Duplicate(_) => "duplicate",
            Refused::TooManyEntries => "too-many-entries",
            Refused::TooLarge => "too-large",
            Refused::Incomplete(_) => "incomplete",
            Refused::Corrupt(_) => "corrupt",
            Refused::Write(_) => "write",
        }
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Outside(p) => write!(f, "an entry outside the archive's folder: {p}"),
            Refused::Path(p) => write!(f, "an entry's path is not a plain relative path: {p:?}"),
            Refused::EntryType(p) => {
                write!(f, "an entry is not a folder, a file or the one link: {p}")
            }
            Refused::Link(p) => write!(f, "a link the archive may not hold: {p}"),
            Refused::Duplicate(p) => write!(f, "a second entry for {p}"),
            Refused::TooManyEntries => f.write_str("more entries than an archive may hold"),
            Refused::TooLarge => f.write_str("more bytes than an archive may expand to"),
            Refused::Incomplete(p) => write!(f, "the archive lacks {p}"),
            Refused::Corrupt(why) => write!(f, "the archive cannot be read: {why}"),
            Refused::Write(kind) => write!(f, "the folder cannot be written: {kind:?}"),
        }
    }
}

impl std::error::Error for Refused {}

/// What one entry is.
enum Kind {
    Folder,
    File { executable: bool },
    Link(String),
}

/// Writes the entries of one archive into a folder.
struct Writer<'a> {
    top: &'a str,
    into: &'a Path,
    limits: Limits,
    entries: usize,
    bytes: u64,
    files: BTreeSet<String>,
    link: Option<String>,
}

impl Writer<'_> {
    /// One entry at `name` (the archive's own spelling), of `kind`, with `data`.
    fn entry(&mut self, name: &str, kind: Kind, data: &mut dyn Read) -> Result<(), Refused> {
        self.entries += 1;
        if self.entries > self.limits.entries {
            return Err(Refused::TooManyEntries);
        }
        let Some(relative) = self.relative(name)? else {
            // The top folder itself.
            return match kind {
                Kind::Folder => Ok(()),
                _ => Err(Refused::Outside(name.to_owned())),
            };
        };
        if relative == LINK.0 || relative.starts_with(&format!("{}/", LINK.0)) {
            return match kind {
                Kind::Link(target) if relative == LINK.0 && target == LINK.1 => {
                    if self.link.replace(target).is_some() {
                        return Err(Refused::Duplicate(relative));
                    }
                    Ok(())
                }
                _ => Err(Refused::Link(relative)),
            };
        }
        let path = self.into.join(&relative);
        match kind {
            Kind::Folder => fs::create_dir_all(&path).map_err(|e| Refused::Write(e.kind())),
            Kind::Link(_) => Err(Refused::Link(relative)),
            Kind::File { executable } => {
                if !self.files.insert(relative.clone()) {
                    return Err(Refused::Duplicate(relative));
                }
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(|e| Refused::Write(e.kind()))?;
                }
                self.file(&path, executable, data)
            }
        }
    }

    /// The entry's path under the top folder, `None` for the top folder itself; refused when it is not a plain
    /// relative path inside it. `/` separates; in a zip `\` does too (Windows' tools write it).
    fn relative(&self, name: &str) -> Result<Option<String>, Refused> {
        let bad = || Refused::Path(name.to_owned());
        if name.is_empty() || name.starts_with('/') || name.starts_with('\\') {
            return Err(bad());
        }
        let mut parts = name
            .trim_end_matches(['/', '\\'])
            .split(['/', '\\'])
            .peekable();
        let first = parts.next().ok_or_else(bad)?;
        let plain = |part: &str| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.contains(':')
                && !part.chars().any(char::is_control)
        };
        if !plain(first) {
            return Err(bad());
        }
        if first != self.top {
            return Err(Refused::Outside(name.to_owned()));
        }
        if parts.peek().is_none() {
            return Ok(None);
        }
        let mut relative = Vec::new();
        for part in parts {
            if !plain(part) {
                return Err(bad());
            }
            relative.push(part);
        }
        Ok(Some(relative.join("/")))
    }

    fn file(&mut self, path: &Path, executable: bool, data: &mut dyn Read) -> Result<(), Refused> {
        let mode = if executable { 0o755 } else { 0o644 };
        let mut file = devtab_companion_api::platform::with_mode(
            fs::OpenOptions::new().write(true).create_new(true),
            mode,
        )
        .open(path)
        .map_err(|e| Refused::Write(e.kind()))?;
        let left = self.limits.bytes.saturating_sub(self.bytes);
        let mut limited = data.take(left.saturating_add(1));
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let read = match limited.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(Refused::Corrupt(e.to_string())),
            };
            self.bytes = self
                .bytes
                .saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
            if self.bytes > self.limits.bytes {
                return Err(Refused::TooLarge);
            }
            file.write_all(&buffer[..read])
                .map_err(|e| Refused::Write(e.kind()))?;
        }
        file.sync_all().map_err(|e| Refused::Write(e.kind()))
    }

    /// After every entry: the link, then what every release has.
    fn finish(&self, exe: &str) -> Result<(), Refused> {
        if let Some(target) = &self.link {
            super::sys::symlink(Path::new(target), &self.into.join(LINK.0))
                .map_err(|_| Refused::Link(LINK.0.to_owned()))?;
        }
        for program in ["devtabd", "devtab"] {
            let name = format!("bin/{program}{exe}");
            if !self.files.contains(&name) {
                return Err(Refused::Incomplete(name));
            }
        }
        Ok(())
    }
}

/// The archive's top folder: its file name without the format's extension.
pub fn top_folder(file: &str, format: Format) -> Option<&str> {
    file.strip_suffix(&format!(".{}", format.token()))
        .filter(|top| !top.is_empty())
}

/// Unpacks the archive `archive` of `format`, whose top folder is `top`, into `into` (`versions/<version>/`): first
/// into `<into>.part`, renamed to `into` only when every entry passed; `exe` is the programs' suffix (`.exe` on
/// Windows). What was at `into` or `<into>.part` before is removed first; on a refusal nothing is left.
pub fn unpack(
    archive: &Path,
    format: Format,
    top: &str,
    into: &Path,
    exe: &str,
    limits: Limits,
) -> Result<(), Refused> {
    let part = part_of(into);
    for stale in [into, part.as_path()] {
        remove_all(stale).map_err(|e| Refused::Write(e.kind()))?;
    }
    fs::create_dir_all(&part).map_err(|e| Refused::Write(e.kind()))?;
    let mut writer = Writer {
        top,
        into: &part,
        limits,
        entries: 0,
        bytes: 0,
        files: BTreeSet::new(),
        link: None,
    };
    let result = match format {
        Format::TarGz => read_tar_gz(archive, &mut writer),
        Format::Zip => read_zip(archive, &mut writer),
    }
    .and_then(|()| writer.finish(exe))
    .and_then(|()| fs::rename(&part, into).map_err(|e| Refused::Write(e.kind())));
    if result.is_err() {
        let _ = remove_all(&part);
    }
    result
}

fn read_tar_gz(archive: &Path, writer: &mut Writer<'_>) -> Result<(), Refused> {
    let file = fs::File::open(archive).map_err(|e| Refused::Corrupt(e.to_string()))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(io::BufReader::new(file)));
    let entries = tar.entries().map_err(|e| Refused::Corrupt(e.to_string()))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| Refused::Corrupt(e.to_string()))?;
        let path = entry.path().map_err(|e| Refused::Corrupt(e.to_string()))?;
        let name = path
            .to_str()
            .ok_or_else(|| Refused::Path(path.to_string_lossy().into_owned()))?
            .to_owned();
        if name.contains('\\') {
            return Err(Refused::Path(name));
        }
        let header = entry.header();
        let kind = match header.entry_type() {
            tar::EntryType::Directory => Kind::Folder,
            tar::EntryType::Regular | tar::EntryType::Continuous => Kind::File {
                executable: header.mode().is_ok_and(|mode| mode & 0o111 != 0),
            },
            tar::EntryType::Symlink => {
                let target = entry
                    .link_name()
                    .map_err(|e| Refused::Corrupt(e.to_string()))?
                    .map_or_else(String::new, |t| t.to_string_lossy().into_owned());
                Kind::Link(target)
            }
            // A pax global header describes the archive, not a file: nothing to write.
            tar::EntryType::XGlobalHeader => continue,
            _ => return Err(Refused::EntryType(name)),
        };
        writer.entry(&name, kind, &mut entry)?;
    }
    Ok(())
}

fn read_zip(archive: &Path, writer: &mut Writer<'_>) -> Result<(), Refused> {
    let file = fs::File::open(archive).map_err(|e| Refused::Corrupt(e.to_string()))?;
    let mut zip = zip::ZipArchive::new(io::BufReader::new(file))
        .map_err(|e| Refused::Corrupt(e.to_string()))?;
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|e| Refused::Corrupt(e.to_string()))?;
        let name = entry
            .name()
            .map_err(|e| Refused::Corrupt(e.to_string()))?
            .into_owned();
        let kind = if entry.is_symlink() {
            let mut target = String::new();
            entry
                .by_ref()
                .take(4096)
                .read_to_string(&mut target)
                .map_err(|_| Refused::Link(name.clone()))?;
            Kind::Link(target)
        } else if entry.is_dir() {
            Kind::Folder
        } else if entry.is_file() {
            Kind::File {
                executable: entry.unix_mode().is_some_and(|mode| mode & 0o111 != 0),
            }
        } else {
            return Err(Refused::EntryType(name));
        };
        writer.entry(&name, kind, &mut entry)?;
    }
    Ok(())
}

/// `<into>.part`.
pub(crate) fn part_of(into: &Path) -> PathBuf {
    let mut name = into.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    into.with_file_name(name)
}

/// Removes `path` whatever it is (a folder with everything in it, a file, a link — never what a link points to);
/// nothing there is no error.
pub(crate) fn remove_all(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests;
