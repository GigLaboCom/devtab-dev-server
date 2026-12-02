//! A log file that rotates at a size (`devtabd.log` → `devtabd.log.1` → … → `devtabd.log.<keep>`, the oldest
//! dropped) and a budget for the whole folder: after a rotation, while the folder holds more than its budget, the
//! oldest rotated file of any log there goes. A file being written is never removed, so the folder may go over its
//! budget by what the current files hold. The file is opened for each append, so a log removed by `devtab log
//! clear` or moved away comes back with the next line. A failed write is counted, never an error of the caller.

use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// Opens a file for appending, created only for its owner (0600 on unix): the caller's, which knows the system.
pub type Opener = Arc<dyn Fn(&Path) -> std::io::Result<File> + Send + Sync>;

/// An opener that creates files with the process's own mode (for tests, and a process under `umask 077`).
pub fn plain_opener() -> Opener {
    Arc::new(|path: &Path| File::options().create(true).append(true).open(path))
}

/// The most rotated files looked for when rotating (more than any `keep`).
const MAX_ROTATED: usize = 64;

/// Sizes of a rotating file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub rotate_at: u64,
    pub keep: usize,
    /// The whole folder; `u64::MAX` for none.
    pub max_total: u64,
}

/// A rotating file.
pub struct Rotating {
    path: PathBuf,
    limits: Mutex<Limits>,
    opener: Opener,
    /// Held while rotating and appending: one line at a time, whole.
    lock: Mutex<()>,
    failed: AtomicU64,
}

impl Rotating {
    pub fn new(path: PathBuf, limits: Limits, opener: Opener) -> Self {
        Self {
            path,
            limits: Mutex::new(limits),
            opener,
            lock: Mutex::new(()),
            failed: AtomicU64::new(0),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn set_limits(&self, limits: Limits) {
        *self.limits.lock().unwrap_or_else(PoisonError::into_inner) = limits;
    }

    pub fn limits(&self) -> Limits {
        *self.limits.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many appends failed since the start.
    pub fn failed(&self) -> u64 {
        self.failed.load(Ordering::Relaxed)
    }

    /// Appends whole lines, rotating first when the file has reached its size.
    pub fn append(&self, bytes: &[u8]) {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let limits = self.limits();
        if std::fs::metadata(&self.path).is_ok_and(|m| m.len() >= limits.rotate_at) {
            self.rotate(limits);
        }
        let written = (self.opener)(&self.path).and_then(|mut f| f.write_all(bytes));
        if written.is_err() {
            self.failed.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn rotate(&self, limits: Limits) {
        let keep = limits.keep.max(1);
        for i in keep..=MAX_ROTATED {
            let _ = std::fs::remove_file(rotated(&self.path, i));
        }
        for i in (1..keep).rev() {
            let _ = std::fs::rename(rotated(&self.path, i), rotated(&self.path, i + 1));
        }
        let _ = std::fs::rename(&self.path, rotated(&self.path, 1));
        if let Some(dir) = self.path.parent() {
            enforce_budget(dir, limits.max_total);
        }
    }
}

/// `path.<i>`, or `path` for 0.
pub fn rotated(path: &Path, i: usize) -> PathBuf {
    if i == 0 {
        path.to_path_buf()
    } else {
        PathBuf::from(format!("{}.{i}", path.display()))
    }
}

/// Whether a file's name is a rotated log's: `<name>.<digits>`.
fn is_rotated(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Each regular file in `dir`: name, size, time of the last change.
pub fn files(dir: &Path) -> Vec<(String, u64, std::time::SystemTime)> {
    let mut out: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            meta.is_file().then(|| {
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    meta.len(),
                    meta.modified().unwrap_or(std::time::UNIX_EPOCH),
                )
            })
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Removes the oldest rotated files of `dir` until it holds `max_total` or less (or no rotated file is left).
pub fn enforce_budget(dir: &Path, max_total: u64) {
    let all = files(dir);
    let mut total: u64 = all.iter().map(|(_, len, _)| len).sum();
    if total <= max_total {
        return;
    }
    let mut rotated: Vec<_> = all
        .into_iter()
        .filter(|(name, _, _)| is_rotated(name))
        .collect();
    rotated.sort_by_key(|(_, _, modified)| *modified);
    for (name, len, _) in rotated {
        if total <= max_total {
            break;
        }
        if std::fs::remove_file(dir.join(&name)).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("devtab-log-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn line(n: usize) -> Vec<u8> {
        let mut l = vec![b'x'; n - 1];
        l.push(b'\n');
        l
    }

    #[test]
    fn a_file_rotates_at_its_size_and_keeps_its_count() {
        let dir = temp("rotate");
        let path = dir.join("devtabd.log");
        let w = Rotating::new(
            path.clone(),
            Limits {
                rotate_at: 1000,
                keep: 3,
                max_total: u64::MAX,
            },
            plain_opener(),
        );
        for _ in 0..100 {
            w.append(&line(100));
        }
        let names: Vec<String> = files(&dir).into_iter().map(|f| f.0).collect();
        assert_eq!(
            names,
            [
                "devtabd.log",
                "devtabd.log.1",
                "devtabd.log.2",
                "devtabd.log.3"
            ]
        );
        for (_, len, _) in files(&dir) {
            assert!(len <= 1000, "{len}");
        }
        // Fewer kept from now on: the next rotation drops the rest.
        w.set_limits(Limits {
            rotate_at: 1000,
            keep: 1,
            max_total: u64::MAX,
        });
        for _ in 0..10 {
            w.append(&line(100));
        }
        let names: Vec<String> = files(&dir).into_iter().map(|f| f.0).collect();
        assert_eq!(names, ["devtabd.log", "devtabd.log.1"]);
        assert_eq!(w.failed(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_folder_keeps_to_its_budget_and_the_oldest_rotated_file_goes_first() {
        let dir = temp("budget");
        // Another log's rotated files, older: an hour ago, set rather than waited for.
        std::fs::write(dir.join("server.log.1"), vec![b'o'; 3000]).unwrap();
        std::fs::write(dir.join("server.log"), vec![b'o'; 500]).unwrap();
        let an_hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        for name in ["server.log.1", "server.log"] {
            std::fs::File::options()
                .write(true)
                .open(dir.join(name))
                .unwrap()
                .set_modified(an_hour_ago)
                .unwrap();
        }
        let w = Rotating::new(
            dir.join("devtabd.log"),
            Limits {
                rotate_at: 1000,
                keep: 5,
                max_total: 3000,
            },
            plain_opener(),
        );
        for _ in 0..30 {
            w.append(&line(100));
        }
        let all = files(&dir);
        let names: Vec<&str> = all.iter().map(|f| f.0.as_str()).collect();
        assert!(!names.contains(&"server.log.1"), "{names:?}");
        assert!(
            names.contains(&"server.log"),
            "a file being written stays: {names:?}"
        );
        let total: u64 = all.iter().map(|f| f.1).sum();
        assert!(total <= 3000 + 1000, "{total} {names:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_removed_log_comes_back_and_a_failed_write_is_counted() {
        let dir = temp("removed");
        let path = dir.join("devtabd.log");
        let w = Rotating::new(
            path.clone(),
            Limits {
                rotate_at: 1 << 20,
                keep: 5,
                max_total: u64::MAX,
            },
            plain_opener(),
        );
        w.append(b"a\n");
        std::fs::remove_file(&path).unwrap();
        w.append(b"b\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "b\n");
        std::fs::remove_dir_all(&dir).unwrap();
        w.append(b"c\n");
        assert_eq!(w.failed(), 1);
    }

    #[test]
    fn rotated_names_are_told_apart() {
        assert!(is_rotated("devtabd.log.1"));
        assert!(is_rotated("server.log.12"));
        assert!(!is_rotated("devtabd.log"));
        assert!(!is_rotated("devtabd.stderr.log"));
        assert!(!is_rotated("logging.toml"));
    }
}
