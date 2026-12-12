//! The write policy (§5.4), applied to every path a write names — both ends of a rename — after the class check
//! (a view project never gets here) and before any server command. On the canonical path (§5.2а):
//!
//! 1. the text rules of §4.5, and no segment that folds to `.git`, at any depth (S5): `protected-path`, rule
//!    `git-dir` — a repository made of plain files inside the project would run its own configuration;
//! 2. the folders on the way are resolved (`realpath`) inside the root, with no `.git` among them:
//!    `outside-project` / `protected-path`;
//! 3. the entry itself, by `lstat`: a symlink is never written, renamed or deleted (`protected-path`, rule
//!    `symlink`); `write_atomic` of the server writes through one;
//! 4. secrets (§5.3, Р19) are never written — saved, created, renamed to or from, deleted — nor a folder that holds
//!    one: `secret-file`;
//! 5. a new name: no control characters, no `/`, does not end with a space or a dot (`invalid-path`);
//! 6. files that run code (`protected.toml`, the folder of `core.hooksPath`) are allowed and marked with the rule's
//!    name (Р25).
//!
//! After the server wrote, [`written_inside`] checks again that what was written is inside the root (S20): a
//! folder that turned into a symlink between the check and the write is caught there.

use super::fold::is_git;
use super::paths::{self, RelPath, has_git_segment, not_found, outside, protected_git};
use super::secrets::{SecretNames, in_hooks_path, protected_rule};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::limits::Limits;
use devtab_server_client::AbsPath;
use serde_json::json;
use std::path::{Path, PathBuf};

/// What the rules need to know about the project.
pub struct WriteRules<'a> {
    /// Canonical root.
    pub root: &'a Path,
    pub limits: &'a Limits,
    /// The folder `core.hooksPath` names, relative to the root, when inside the project.
    pub hooks_path: Option<String>,
    /// The effective list of secret names (`Supervisor::secret_names`).
    pub secrets: SecretNames,
}

/// The kind of an existing entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
}

/// An existing file or folder that may be written (saved, renamed, deleted).
#[derive(Debug, Clone)]
pub struct Existing {
    /// The canonical path (what the server is given).
    pub abs: AbsPath,
    /// The canonical path relative to the root.
    pub rel: String,
    pub kind: Kind,
    /// The rule that marks it as running code.
    pub protected: Option<String>,
    /// Device and inode, to tell a case-only rename from a rename over another file.
    pub id: (u64, u64),
}

/// A path to be created (a file, a folder, the target of a rename).
#[derive(Debug, Clone)]
pub struct New {
    pub abs: AbsPath,
    pub rel: String,
    pub protected: Option<String>,
    /// Set when the path already exists: its device and inode (a create answers `exists`; a rename may be a
    /// case-only rename of the same entry).
    pub existing: Option<(u64, u64)>,
}

/// What a folder about to be renamed or deleted holds.
#[derive(Debug, Clone, Default)]
pub struct FolderScan {
    /// Every file (and symlink) inside, relative to the root.
    pub files: Vec<String>,
    /// Of them, the regular files (by `lstat`).
    pub regular: Vec<String>,
    /// Of them, the symlinks.
    pub symlinks: Vec<String>,
    /// The first rule that marks one of them.
    pub protected: Option<String>,
}

pub fn symlink_refused() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::ProtectedPath,
        "the companion never writes through a symlink or to one",
    )
    .with_data(json!({"rule": "symlink"}))
}

pub fn secret_refused() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::SecretFile,
        "secret files are shown read-only and never written from the browser; edit them in your own editor",
    )
}

pub fn exists() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Exists,
        "a file or folder with that name exists already",
    )
}

pub fn read_only_refused() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::ProtectedPath,
        "the file is read-only on disk; the companion does not change that",
    )
    .with_data(json!({"rule": "read-only-file"}))
}

fn invalid_name(message: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::InvalidPath, message)
}

/// The name rules of a new entry (§5.4): beyond the text rules, no name ends with a space or a dot.
fn check_new_name(name: &str) -> Result<(), ErrorBody> {
    if name.ends_with(' ') || name.ends_with('.') {
        return Err(invalid_name(
            "a new name must not end with a space or a dot",
        ));
    }
    if name.chars().any(paths::is_control) || name.contains('/') {
        return Err(invalid_name("a new name must not hold control characters"));
    }
    Ok(())
}

impl WriteRules<'_> {
    /// Rule 6: the rule that marks the canonical project-relative path `rel` as running code — the folder of
    /// `core.hooksPath` (`hooks-path`), else a rule of `protected.toml`. The one classification: every write's
    /// `protected`, and `file.read.protected` and `tree.list`'s `protected` before any write.
    pub fn marked(&self, rel: &str) -> Option<String> {
        if let Some(hooks) = &self.hooks_path
            && in_hooks_path(rel, hooks)
        {
            return Some("hooks-path".to_owned());
        }
        protected_rule(rel).map(|r| r.name.clone())
    }

    fn parse(&self, raw: &str) -> Result<RelPath, ErrorBody> {
        let rel = paths::parse(raw, self.limits)?;
        if rel.is_root() {
            return Err(invalid_name("the project's root itself cannot be written"));
        }
        Ok(rel)
    }

    /// The parent of `rel`, resolved inside the root with no `.git` on the way.
    fn parent(&self, rel: &RelPath) -> Result<(PathBuf, String), ErrorBody> {
        let segments = rel.segments();
        let parent: PathBuf = segments[..segments.len() - 1]
            .iter()
            .fold(self.root.to_path_buf(), |p, s| p.join(s));
        let canonical =
            devtab_companion_api::platform::canonicalize(&parent).map_err(|_| not_found())?;
        let inner = canonical.strip_prefix(self.root).map_err(|_| outside())?;
        if has_git_segment(inner) {
            return Err(protected_git());
        }
        let inner = paths::rel_text(inner).ok_or_else(not_found)?;
        Ok((canonical, inner))
    }

    /// An existing file or folder that a write may change. `secret-file` for a secret; a folder is not scanned here
    /// (see [`Self::scan_folder`]).
    pub fn existing(&self, raw: &str) -> Result<Existing, ErrorBody> {
        let rel = self.parse(raw)?;
        let (parent, parent_rel) = self.parent(&rel)?;
        let leaf = rel.leaf().ok_or_else(not_found)?;
        let path = parent.join(leaf);
        let meta = std::fs::symlink_metadata(&path).map_err(|_| not_found())?;
        if meta.file_type().is_symlink() {
            return Err(symlink_refused());
        }
        let kind = if meta.is_dir() {
            Kind::Folder
        } else if meta.is_file() {
            Kind::File
        } else {
            return Err(not_found());
        };
        // The name as the disk spells it (a case-insensitive volume finds `.ENV` for `.env`).
        let canonical =
            devtab_companion_api::platform::canonicalize(&path).map_err(|_| not_found())?;
        if canonical.parent() != Some(parent.as_path()) {
            return Err(outside());
        }
        let disk_leaf = canonical
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(not_found)?
            .to_owned();
        if is_git(&disk_leaf) {
            return Err(protected_git());
        }
        if kind == Kind::File
            && (self.secrets.is_secret(leaf) || self.secrets.is_secret(&disk_leaf))
        {
            return Err(secret_refused());
        }
        let rel = join(&parent_rel, &disk_leaf);
        Ok(Existing {
            abs: AbsPath::new(canonical).ok_or_else(not_found)?,
            protected: self.marked(&rel),
            rel,
            kind,
            id: crate::sys::file_id(&path, &meta),
        })
    }

    /// A path to create: each missing segment passes the name rules, the existing part is resolved inside the root
    /// with no `.git`, a file name that is a secret is refused when `file` (a folder may be named anything else).
    pub fn new_path(&self, raw: &str, file: bool) -> Result<New, ErrorBody> {
        let rel = self.parse(raw)?;
        let segments = rel.segments();
        // The deepest folder on the way that exists.
        let mut existing_depth = 0;
        let mut at = self.root.to_path_buf();
        for (i, seg) in segments[..segments.len() - 1].iter().enumerate() {
            let next = at.join(seg);
            match std::fs::symlink_metadata(&next) {
                Ok(_) => {
                    at = next;
                    existing_depth = i + 1;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(_) => return Err(not_found()),
            }
        }
        for seg in &segments[existing_depth..] {
            check_new_name(seg)?;
        }
        let base = devtab_companion_api::platform::canonicalize(&at).map_err(|_| not_found())?;
        let inner = base.strip_prefix(self.root).map_err(|_| outside())?;
        if has_git_segment(inner) {
            return Err(protected_git());
        }
        if !base.is_dir() {
            return Err(invalid_name("a folder on the way is a file"));
        }
        let base_rel = super::paths::rel_text(inner).ok_or_else(not_found)?;
        let rest = &segments[existing_depth..];
        let abs = rest.iter().fold(base.clone(), |p, s| p.join(s));
        let rel_new = rest.iter().fold(base_rel, |p, s| join(&p, s));
        let leaf = rel.leaf().ok_or_else(not_found)?;
        if file && self.secrets.is_secret(leaf) {
            return Err(secret_refused());
        }
        let existing = match std::fs::symlink_metadata(&abs) {
            Ok(m) if m.file_type().is_symlink() => return Err(symlink_refused()),
            Ok(m) => Some(crate::sys::file_id(&abs, &m)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err(not_found()),
        };
        Ok(New {
            abs: AbsPath::new(abs).ok_or_else(not_found)?,
            protected: self.marked(&rel_new),
            rel: rel_new,
            existing,
        })
    }

    /// Everything inside a folder that is about to be renamed or deleted, without following symlinks: a `.git`
    /// anywhere inside is `protected-path`, a secret is `secret-file`, more than `limits.maxFolderFiles` entries is
    /// `too-many-files`.
    pub fn scan_folder(&self, folder: &Existing) -> Result<FolderScan, ErrorBody> {
        let limit = self.limits.max_folder_files;
        let mut scan = FolderScan::default();
        let mut stack = vec![(folder.abs.as_path().to_path_buf(), folder.rel.clone())];
        let mut seen: u64 = 0;
        while let Some((dir, rel)) = stack.pop() {
            for entry in std::fs::read_dir(&dir).map_err(|_| not_found())?.flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    return Err(invalid_name("a name inside the folder is not valid UTF-8"));
                };
                if is_git(name) {
                    return Err(protected_git());
                }
                let child_rel = join(&rel, name);
                let kind = entry.file_type().map_err(|_| not_found())?;
                seen += 1;
                if seen > limit {
                    return Err(ErrorBody::new(
                        ErrorCode::TooManyFiles,
                        "the folder holds more files than the companion moves at once",
                    )
                    .with_data(json!({"size": seen, "limit": limit})));
                }
                if kind.is_dir() {
                    stack.push((entry.path(), child_rel));
                } else {
                    if self.secrets.is_secret(name) {
                        return Err(secret_refused());
                    }
                    if scan.protected.is_none() {
                        scan.protected = self.marked(&child_rel);
                    }
                    if kind.is_file() {
                        scan.regular.push(child_rel.clone());
                    } else if kind.is_symlink() {
                        scan.symlinks.push(child_rel.clone());
                    }
                    scan.files.push(child_rel);
                }
            }
        }
        if scan.protected.is_none() {
            scan.protected.clone_from(&folder.protected);
        }
        Ok(scan)
    }
}

fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}

/// The check after a write (S20): the written path resolves inside the root with no `.git` on the way, and is
/// what was meant — a plain file (or a folder) and not a symlink.
pub fn written_inside(root: &Path, abs: &AbsPath, kind: Kind) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(abs.as_path()) else {
        return false;
    };
    let right_kind = match kind {
        Kind::File => meta.file_type().is_file(),
        Kind::Folder => meta.file_type().is_dir(),
    };
    right_kind
        && devtab_companion_api::platform::canonicalize(abs.as_path()).is_ok_and(|c| {
            c.strip_prefix(root)
                .is_ok_and(|inner| !inner.as_os_str().is_empty() && !has_git_segment(inner))
        })
}
