//! What may be a project root (§5.2): after `realpath`, a git repository (a `.git` folder, or a `.git` file of a
//! worktree whose main repository is already added), not the home folder or above it, not inside sensitive or
//! system folders or the companion's own state, on a local volume.

use crate::sys;
use std::path::{Path, PathBuf};

/// Why a folder cannot be a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootRefused(pub String);

impl std::fmt::Display for RootRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The context the rules need.
pub struct RootRules<'a> {
    pub home: &'a Path,
    pub state_dir: &'a Path,
    /// Canonical roots of the projects already added.
    pub added: &'a [PathBuf],
}

/// Folders under the home folder that never hold a project (the system's list).
const SENSITIVE_UNDER_HOME: &[&str] = sys::folders::PRIVATE_IN_HOME;
/// System folders that never hold a project (the system's list).
const SYSTEM: &[&str] = sys::folders::SYSTEM_WITHOUT_PROJECTS;

fn refuse(text: impl Into<String>) -> Result<PathBuf, RootRefused> {
    Err(RootRefused(text.into()))
}

/// Checks `path` and returns its canonical form.
pub fn check(path: &Path, rules: &RootRules<'_>) -> Result<PathBuf, RootRefused> {
    let Ok(root) = devtab_companion_api::platform::canonicalize(path) else {
        return refuse("no such folder");
    };
    if !root.is_dir() {
        return refuse("not a folder");
    }
    let home = devtab_companion_api::platform::canonicalize(rules.home)
        .unwrap_or_else(|_| rules.home.to_path_buf());
    let state = devtab_companion_api::platform::canonicalize(rules.state_dir)
        .unwrap_or_else(|_| rules.state_dir.to_path_buf());
    if root == Path::new("/") || home.starts_with(&root) {
        return refuse("the home folder and the folders above it cannot be projects");
    }
    for name in SENSITIVE_UNDER_HOME {
        if root.starts_with(home.join(name)) {
            return refuse(format!("folders inside ~/{name} cannot be projects"));
        }
    }
    if root.starts_with(&state) {
        return refuse("the companion's own state cannot be a project");
    }
    // A home folder under /private (unusual, but possible) is checked by the rules above, not refused as system.
    if !root.starts_with(&home) {
        for sys_dir in SYSTEM {
            if root.starts_with(sys_dir) {
                return refuse(format!("system folders ({sys_dir}) cannot be projects"));
            }
        }
    }
    check_git(&root, rules)?;
    match sys::is_local_volume(&root) {
        Ok(true) => {}
        Ok(false) => {
            return refuse(
                "the folder is on a network volume: file events and history do not work there",
            );
        }
        Err(_) => return refuse("the volume of the folder cannot be checked"),
    }
    Ok(root)
}

/// The main repository's root of a worktree (a root whose `.git` is a file pointing into
/// `<main>/.git/worktrees/<name>`); `None` for anything else.
pub fn worktree_main(root: &Path) -> Option<PathBuf> {
    let dot_git = root.join(".git");
    if !std::fs::symlink_metadata(&dot_git).ok()?.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let target = text.trim().strip_prefix("gitdir:")?.trim();
    let target = devtab_companion_api::platform::canonicalize(root.join(target)).ok()?;
    let worktrees = target.parent()?;
    let main_git = worktrees.parent()?;
    (worktrees.file_name()? == "worktrees" && main_git.file_name()? == ".git")
        .then(|| main_git.parent().map(Path::to_path_buf))
        .flatten()
}

fn check_git(root: &Path, rules: &RootRules<'_>) -> Result<(), RootRefused> {
    let dot_git = root.join(".git");
    let Ok(meta) = std::fs::symlink_metadata(&dot_git) else {
        return Err(RootRefused(
            "not a git repository (no .git in the folder)".into(),
        ));
    };
    if meta.is_dir() {
        return Ok(());
    }
    if !meta.is_file() {
        return Err(RootRefused(
            ".git is neither a folder nor a worktree file".into(),
        ));
    }
    // A worktree: `gitdir: <main>/.git/worktrees/<name>`, with the link back, and the main repository added.
    let text =
        std::fs::read_to_string(&dot_git).map_err(|_| RootRefused(".git cannot be read".into()))?;
    let target = text
        .trim()
        .strip_prefix("gitdir:")
        .map(str::trim)
        .ok_or_else(|| RootRefused(".git file without gitdir".into()))?;
    let target = if Path::new(target).is_absolute() {
        PathBuf::from(target)
    } else {
        root.join(target)
    };
    let target = devtab_companion_api::platform::canonicalize(&target)
        .map_err(|_| RootRefused("the worktree's gitdir does not exist".into()))?;
    let worktrees = target
        .parent()
        .ok_or_else(|| RootRefused("bad worktree gitdir".into()))?;
    let main_git = worktrees
        .parent()
        .ok_or_else(|| RootRefused("bad worktree gitdir".into()))?;
    let main = main_git
        .parent()
        .ok_or_else(|| RootRefused("bad worktree gitdir".into()))?;
    let is_worktree_dir = worktrees.file_name().is_some_and(|n| n == "worktrees")
        && main_git.file_name().is_some_and(|n| n == ".git");
    if !is_worktree_dir {
        return Err(RootRefused(
            "the .git file points somewhere other than a worktree of a repository".into(),
        ));
    }
    let back = std::fs::read_to_string(target.join("gitdir"))
        .map_err(|_| RootRefused("the worktree has no link back".into()))?;
    let back = devtab_companion_api::platform::canonicalize(back.trim())
        .map_err(|_| RootRefused("the worktree's link back is broken".into()))?;
    if back != dot_git {
        return Err(RootRefused(
            "the worktree's link back names another folder".into(),
        ));
    }
    if !rules.added.iter().any(|r| r == main) {
        return Err(RootRefused(
            "add the worktree's main repository first".into(),
        ));
    }
    Ok(())
}
