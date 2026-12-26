//! Trusted folders (§3.7, §3.7а): folders the person names in a terminal (`devtab trust`) inside which projects
//! are added without a window — writable by default, read-only when the folder is. A notion of the supervisor
//! only: the server trusts nothing, here as everywhere.
//!
//! The guard (every rule on canonical paths):
//! - a project is inside a folder only if its canonical root lies inside the folder's canonical path (a symlink
//!   inside the folder that leads out does not make its target trusted);
//! - the folder is stored canonical; if it moved or became a symlink, it is lost and trusts nothing until it is
//!   named again;
//! - folders too broad are refused: `/`, the home folder and the folders above it, `/Users`, `/Volumes` and
//!   volume roots, system folders, `~/Library`, `~/Desktop`, `~/Documents`, `~/Downloads`, the companion's state,
//!   `~/.ssh`, `~/.gnupg`, `~/.config`, `~/.aws`, `~/.kube` (and anything inside the last ones);
//! - a folder with more than 50 repositories, or on a network volume, is a warning, not a refusal;
//! - a folder does not weaken the rules of a project root (§5.2): every project inside passes them all.

use crate::config::LocationEntry;
use crate::policy::fold::{fold, is_deceptive};
use crate::sys;
use devtab_companion_api::methods::LocationMode;
use std::path::{Path, PathBuf};

/// Why a folder or a name is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn refuse<T>(text: impl Into<String>) -> Result<T, Refused> {
    Err(Refused(text.into()))
}

/// Folders under the home folder that are never trusted, and nothing inside them either (the system's list).
const NEVER_INSIDE_HOME: &[&str] = sys::folders::PRIVATE_IN_HOME;
/// Folders under the home folder that are never trusted themselves (they are synced, downloads land in them);
/// a folder inside them can be.
const NEVER_ITSELF_IN_HOME: &[&str] = sys::folders::SYNCED_IN_HOME;
/// System folders: never trusted, nor anything inside them (unless the home folder itself is inside one).
const SYSTEM: &[&str] = sys::folders::SYSTEM_NEVER_TRUSTED;

/// The rules' context.
pub struct FolderRules<'a> {
    pub home: &'a Path,
    pub state_dir: &'a Path,
}

fn canonical_or_self(p: &Path) -> PathBuf {
    devtab_companion_api::platform::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Checks a folder to trust and returns its canonical path.
pub fn check_folder(path: &Path, rules: &FolderRules<'_>) -> Result<PathBuf, Refused> {
    let Ok(folder) = devtab_companion_api::platform::canonicalize(path) else {
        return refuse("no such folder");
    };
    if !folder.is_dir() {
        return refuse("not a folder");
    }
    let shown = folder.to_string_lossy();
    if shown.chars().any(is_deceptive) {
        return refuse("the folder's path has control or invisible characters");
    }
    let home = canonical_or_self(rules.home);
    let state = canonical_or_self(rules.state_dir);
    let too_broad = "is too broad to trust: name a folder of projects inside it, such as ~/work";
    if folder == Path::new("/") || home.starts_with(&folder) {
        return refuse(format!(
            "{} {too_broad} (it is your home folder or a folder above it)",
            if folder == home { "~" } else { "this folder" }
        ));
    }
    if folder == Path::new(sys::folders::HOMES) || folder == Path::new(sys::folders::VOLUMES) {
        return refuse(format!("{} {too_broad}", folder.display()));
    }
    if folder.parent() == Some(Path::new(sys::folders::VOLUMES)) {
        return refuse(format!("the root of a volume {too_broad}"));
    }
    for name in NEVER_INSIDE_HOME {
        if folder.starts_with(home.join(name)) {
            return refuse(format!("folders inside ~/{name} cannot be trusted"));
        }
    }
    for name in NEVER_ITSELF_IN_HOME {
        if folder == home.join(name) {
            return refuse(format!(
                "~/{name} {too_broad} (files are downloaded and synced there)"
            ));
        }
    }
    if folder.starts_with(&state) || state.starts_with(&folder) {
        return refuse("the companion's own state cannot be trusted");
    }
    if !folder.starts_with(&home) {
        for sys_dir in SYSTEM {
            if folder.starts_with(sys_dir) {
                return refuse(format!("system folders ({sys_dir}) cannot be trusted"));
            }
        }
    }
    Ok(folder)
}

/// Warnings for a folder that is trusted all the same.
pub fn warnings(folder: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let repos = count_repositories(folder, 51);
    if repos > 50 {
        out.push(
            "it holds more than 50 git repositories: every one of them you or the page add becomes writable"
                .into(),
        );
    }
    if matches!(sys::is_local_volume(folder), Ok(false)) {
        out.push(
            "it is on a network volume: projects there cannot be added (no file events, no history)".into(),
        );
    }
    out
}

/// Counts folders holding a `.git`, three levels deep at most, stopping at `stop` (no symlink is followed).
fn count_repositories(folder: &Path, stop: usize) -> usize {
    let mut count = 0;
    let mut visited = 0;
    let mut level = vec![folder.to_path_buf()];
    for _ in 0..=3 {
        let mut next = Vec::new();
        for dir in level {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                visited += 1;
                if visited > 20_000 {
                    return count;
                }
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if entry.file_name() == ".git" {
                    count += 1;
                    if count >= stop {
                        return count;
                    }
                } else if kind.is_dir() {
                    next.push(entry.path());
                }
            }
        }
        level = next;
    }
    count
}

/// Checks a folder's name: 1 to 40 characters once trimmed, no control, invisible or bidirectional characters.
pub fn check_name(name: &str) -> Result<String, Refused> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return refuse("a trusted folder's name has 1 to 40 characters");
    }
    if name.chars().any(is_deceptive) {
        return refuse("a trusted folder's name cannot have control or invisible characters");
    }
    Ok(name.to_owned())
}

/// Whether two names are the same name (compared folded: `Work` and `work` are one).
pub fn same_name(a: &str, b: &str) -> bool {
    fold(a) == fold(b)
}

/// A folder that moved or became a symlink since it was trusted: it trusts nothing.
pub fn is_lost(location: &LocationEntry) -> bool {
    match devtab_companion_api::platform::canonicalize(&location.path) {
        Ok(c) => c != location.path || !c.is_dir(),
        Err(_) => true,
    }
}

/// The innermost trusted folder (not lost) that a canonical root lies in, or is. One whose entry this version does not
/// understand trusts nothing, and hides the wider ones from what lies in it.
pub fn containing<'a>(locations: &'a [LocationEntry], root: &Path) -> Option<&'a LocationEntry> {
    innermost(locations, root).filter(|l| !l.unread)
}

/// The same, understood or not.
pub fn innermost<'a>(locations: &'a [LocationEntry], root: &Path) -> Option<&'a LocationEntry> {
    locations
        .iter()
        .filter(|l| root.starts_with(&l.path))
        .filter(|l| !is_lost(l))
        .max_by_key(|l| l.path.components().count())
}

/// The same for a path that may not exist, compared as written (used only to answer every refusal of such a
/// path the same way).
pub fn lexically_inside(locations: &[LocationEntry], path: &Path) -> bool {
    locations.iter().any(|l| path.starts_with(&l.path))
}

/// The writable mode, as a word.
pub fn mode_name(mode: LocationMode) -> &'static str {
    match mode {
        LocationMode::Write => "write",
        LocationMode::ReadOnly => "read-only",
    }
}
