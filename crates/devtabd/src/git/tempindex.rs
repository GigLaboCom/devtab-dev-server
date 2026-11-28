//! The commit's own index (§6.1 step 4): a file in the supervisor's `run/git/` folder (0700; the file 0600 under
//! the supervisor's `umask 077`), never in the repository's `.git/`. It starts as HEAD (`read-tree`, guarded);
//! whole files are added with the person's full configuration (`add -A`, as in a terminal: a new file is added, a
//! deleted one removed); chosen hunks are applied as a patch (`apply --cached --unidiff-zero`, guarded). Dropping
//! it removes the file and its lock. The person's real index is not touched by any of this.

use super::{Entry, Git, GitError, parse_entries};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A temporary index, removed when dropped.
#[derive(Debug)]
pub struct TempIndex {
    path: PathBuf,
}

impl TempIndex {
    /// A new, not yet written index file in `dir` (created 0700 if missing).
    pub fn new(dir: &Path) -> std::io::Result<Self> {
        static N: AtomicU64 = AtomicU64::new(0);
        crate::dirs::ensure_private_dir(dir)?;
        let n = N.fetch_add(1, Ordering::SeqCst);
        let path = dir.join(format!("commit-{}-{n}.index", std::process::id()));
        let _ = std::fs::remove_file(&path);
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Fills it with `head`'s tree, or leaves it empty for an unborn branch (guarded: runs nothing).
    pub fn read_tree(&self, git: &Git, head: Option<&str>) -> Result<(), GitError> {
        match head {
            Some(h) => git.guarded(&["read-tree", h], Some(&self.path), None)?,
            None => git.guarded(&["read-tree", "--empty"], Some(&self.path), None)?,
        };
        Ok(())
    }

    /// Adds whole files with the person's configuration (clean filters and fsmonitor run, as in a terminal).
    pub fn add_whole(
        &self,
        git: &Git,
        paths: &[String],
        limit: std::time::Duration,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<(), GitError> {
        for batch in paths.chunks(200) {
            let mut args: Vec<&OsStr> = vec![
                OsStr::new("--literal-pathspecs"),
                OsStr::new("add"),
                OsStr::new("-A"),
                OsStr::new("--"),
            ];
            args.extend(batch.iter().map(OsStr::new));
            let out = git.full(
                &args,
                Some(&self.path),
                None,
                limit,
                cancel,
                1 << 20,
                &mut |_| {},
            )?;
            if !out.ok() {
                return Err(GitError::Failed(Box::new(out)));
            }
        }
        Ok(())
    }

    /// Applies a patch of chosen hunks (guarded).
    pub fn apply(&self, git: &Git, patch: Vec<u8>) -> Result<(), GitError> {
        git.guarded(
            &[
                "apply",
                "--cached",
                "--unidiff-zero",
                "--whitespace=nowarn",
                "-",
            ],
            Some(&self.path),
            Some(patch),
        )?;
        Ok(())
    }

    /// The tree it holds (guarded).
    pub fn write_tree(&self, git: &Git) -> Result<String, GitError> {
        let out = git.guarded(&["write-tree"], Some(&self.path), None)?;
        Ok(String::from_utf8_lossy(&out).trim().to_owned())
    }

    /// Its entries for `paths` (guarded).
    pub fn entries(&self, git: &Git, paths: &[String]) -> Result<Vec<Entry>, GitError> {
        let out = git.guarded_paths(&["ls-files", "-s", "-z"], paths, Some(&self.path))?;
        Ok(parse_entries(&out, true))
    }
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let mut lock = self.path.clone().into_os_string();
        lock.push(".lock");
        let _ = std::fs::remove_file(PathBuf::from(lock));
    }
}

/// The entry of one path in a tree (guarded): `None` when the tree does not hold it.
pub fn tree_entry(git: &Git, tree: &str, path: &str) -> Result<Option<Entry>, GitError> {
    let out = git.guarded(
        &["ls-tree", "-z", "--full-tree", tree, "--", path],
        None,
        None,
    )?;
    Ok(parse_entries(&out, false)
        .into_iter()
        .find(|e| e.path == path))
}

/// The bytes of a blob (guarded; `cat-file blob` applies no filter and no text conversion).
pub fn blob(git: &Git, oid: &str) -> Result<Vec<u8>, GitError> {
    git.guarded(&["cat-file", "blob", oid], None, None)
}
