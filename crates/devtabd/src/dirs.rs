//! The state directory (§2.5): created 0700 (and tightened to 0700 if it exists looser), files 0600, the whole
//! process under `umask 077`, one supervisor per user through a lock.

use crate::sys;
use devtab_companion_api::layout::Layout;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

/// Creates `dir` and its parents as needed and makes `dir` 0700.
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "not a directory",
        ));
    }
    sys::make_private_dir(dir, &meta)
}

/// Every directory of the state, 0700. The default scratches' folder too, also when the person chose another: a
/// chosen one is made by its store at first use (`crate::scratches`).
pub fn prepare(layout: &Layout) -> io::Result<()> {
    for dir in [
        layout.root.clone(),
        layout.run(),
        layout.server_home(),
        layout.snapshots(),
        layout.messages(),
        layout.scratches(),
        layout.git_run(),
        layout.journal(),
        layout.logs(),
    ] {
        ensure_private_dir(&dir)?;
    }
    Ok(())
}

/// Opens a file for appending, created 0600.
pub fn open_private_append(path: &Path) -> io::Result<File> {
    sys::open_private(OpenOptions::new().create(true).append(true), path)
}

/// The most `logs/devtabd.stderr.log` keeps across a start: launchd appends to it and never rotates it.
pub const STDERR_LOG_LIMIT: u64 = 1024 * 1024;

/// launchd's file of the supervisor's stderr (`StandardErrorPath`): created by launchd with its own mode (0644), so
/// made 0600 here, and emptied at start once it holds more than [`STDERR_LOG_LIMIT`] (launchd keeps its descriptor,
/// opened to append, so the next line lands at the new end).
pub fn tidy_stderr_log(path: &Path) -> io::Result<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !meta.is_file() {
        return Ok(());
    }
    sys::make_private_file(path, &meta)?;
    if meta.len() > STDERR_LOG_LIMIT {
        OpenOptions::new().write(true).open(path)?.set_len(0)?;
    }
    Ok(())
}

/// Writes a file atomically (temporary file, then rename), 0600.
pub fn write_private(path: &Path, contents: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    {
        let mut f = sys::open_private(
            OpenOptions::new().create(true).write(true).truncate(true),
            &tmp,
        )?;
        f.write_all(contents)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

/// The supervisor's lock: held for the life of the process (the kernel releases it on exit).
pub struct Lock {
    _file: File,
}

/// Takes the lock, or fails when another supervisor holds it.
pub fn lock(layout: &Layout) -> io::Result<Lock> {
    let file = sys::open_private(
        OpenOptions::new().create(true).truncate(false).write(true),
        &layout.lock(),
    )?;
    match file.try_lock() {
        Ok(()) => Ok(Lock { _file: file }),
        Err(std::fs::TryLockError::WouldBlock) => Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "another devtabd is running for this user",
        )),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

/// Whether another supervisor holds the lock now (taking it for a moment when none does).
pub fn held_by_another(layout: &Layout) -> bool {
    matches!(lock(layout), Err(e) if e.kind() == io::ErrorKind::WouldBlock)
}

/// The permission bits of a path, for `devtab doctor`.
pub fn mode(path: &Path) -> Option<u32> {
    std::fs::symlink_metadata(path)
        .ok()
        .map(|m| sys::privacy_mode(path, &m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_dirs_are_tightened_to_0700() {
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("devtabd-dirs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        ensure_private_dir(&dir).unwrap();
        assert_eq!(mode(&dir), Some(0o700));
        let f = dir.join("a.toml");
        write_private(&f, b"x").unwrap();
        assert_eq!(mode(&f), Some(0o600));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_stderr_log_is_made_private_and_emptied_when_long() {
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("devtabd-stderr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("devtabd.stderr.log");
        tidy_stderr_log(&f).unwrap();
        assert!(!f.exists());
        std::fs::write(&f, b"a panic\n").unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        tidy_stderr_log(&f).unwrap();
        assert_eq!(mode(&f), Some(0o600));
        assert_eq!(std::fs::read(&f).unwrap(), b"a panic\n");
        let len = usize::try_from(STDERR_LOG_LIMIT).unwrap() + 1;
        std::fs::write(&f, vec![b'x'; len]).unwrap();
        tidy_stderr_log(&f).unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().len(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_second_lock_is_refused() {
        let home = std::env::temp_dir().join(format!("devtabd-lock-{}", std::process::id()));
        let layout = Layout::for_home(&home);
        prepare(&layout).unwrap();
        let first = lock(&layout).unwrap();
        assert_eq!(
            lock(&layout).err().map(|e| e.kind()),
            Some(io::ErrorKind::WouldBlock)
        );
        assert!(held_by_another(&layout));
        drop(first);
        assert!(!held_by_another(&layout));
        assert!(lock(&layout).is_ok());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
