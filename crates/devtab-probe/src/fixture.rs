//! Throwaway projects: git repositories the tool makes inside the run's folder with git of its own — never the
//! machine's configuration, identity, hooks or keys (no system file, an empty global one, a home folder that does
//! not exist, a fixed identity).

use crate::target::CmdOut;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The tool's own git in `dir`.
pub fn git(dir: &Path, args: &[&str]) -> CmdOut {
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    crate::target::run(
        Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("HOME", dir.join(".no-home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", null)
            .env("GIT_AUTHOR_NAME", "Probe")
            .env("GIT_AUTHOR_EMAIL", "probe@example.invalid")
            .env("GIT_COMMITTER_NAME", "Probe")
            .env("GIT_COMMITTER_EMAIL", "probe@example.invalid")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE"),
    )
}

/// A throwaway repository.
#[derive(Debug, Clone)]
pub struct Repo {
    /// Its canonical root.
    pub root: PathBuf,
    pub name: String,
}

impl Repo {
    /// `git init` of a new folder `parent/name` (refused if it exists), branch `main`.
    pub fn init(parent: &Path, name: &str) -> Result<Self, String> {
        let root = parent.join(name);
        if root.exists() {
            return Err(format!("{} exists already", root.display()));
        }
        std::fs::create_dir_all(&root)
            .map_err(|e| format!("cannot create {}: {e}", root.display()))?;
        let out = git(&root, &["-c", "init.defaultBranch=main", "init", "-q"]);
        if out.code != 0 {
            return Err(format!("git init: {}", out.text().trim()));
        }
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let repo = Self {
            root,
            name: name.to_owned(),
        };
        repo.git(&["config", "core.autocrlf", "false"])?;
        Ok(repo)
    }

    /// The tool's git in this repository; its standard output, or the failure.
    pub fn git(&self, args: &[&str]) -> Result<String, String> {
        let out = git(&self.root, args);
        if out.code == 0 {
            Ok(out.stdout)
        } else {
            Err(format!("git {}: {}", args.join(" "), out.text().trim()))
        }
    }

    /// Writes a file (and its folders).
    pub fn write(&self, rel: &str, bytes: impl AsRef<[u8]>) -> Result<PathBuf, String> {
        let path = self.root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, bytes).map_err(|e| format!("cannot write {rel}: {e}"))?;
        Ok(path)
    }

    pub fn read(&self, rel: &str) -> Result<Vec<u8>, String> {
        std::fs::read(self.root.join(rel)).map_err(|e| format!("cannot read {rel}: {e}"))
    }

    pub fn remove(&self, rel: &str) -> Result<(), String> {
        std::fs::remove_file(self.root.join(rel)).map_err(|e| format!("cannot remove {rel}: {e}"))
    }

    /// Commits everything; the new HEAD.
    pub fn commit_all(&self, message: &str) -> Result<String, String> {
        self.git(&["add", "-A"])?;
        self.git(&["commit", "-q", "--no-verify", "-m", message])?;
        self.head()
    }

    pub fn head(&self) -> Result<String, String> {
        Ok(self.git(&["rev-parse", "HEAD"])?.trim().to_owned())
    }

    /// An executable hook in `.git/hooks/`.
    pub fn hook(&self, name: &str, body: &str) -> Result<(), String> {
        let path = self.root.join(".git/hooks").join(name);
        std::fs::write(&path, body).map_err(|e| e.to_string())?;
        set_executable(&path, true)
    }

    /// The number of commits on HEAD.
    pub fn commit_count(&self) -> Result<usize, String> {
        self.git(&["rev-list", "--count", "HEAD"])?
            .trim()
            .parse()
            .map_err(|e| format!("{e}"))
    }
}

/// Sets or clears the executable bits (Unix; elsewhere nothing).
pub fn set_executable(path: &Path, on: bool) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if on { 0o755 } else { 0o644 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(unix))]
    let _ = (path, on);
    Ok(())
}

/// Makes a file read-only on disk.
pub fn set_read_only(path: &Path) -> Result<(), String> {
    let mut perms = std::fs::metadata(path)
        .map_err(|e| e.to_string())?
        .permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(path, perms).map_err(|e| e.to_string())
}

/// Whether a program is on the tool's `PATH`; its folder.
pub fn which(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|dir| {
        let candidate = dir.join(format!("{program}{}", std::env::consts::EXE_SUFFIX));
        candidate.is_file().then_some(dir)
    })
}
