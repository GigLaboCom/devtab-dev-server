//! The server's index of a project on disk (`server-home/data/index/<key>/`, the database `index.redb` that
//! completion and navigation by name read): removed with the project (`devtab remove`, `project.remove`) and by a
//! purge of its history (`devtab history purge`), after the project was closed in the server. The server rebuilds it
//! when the project is opened again.
//!
//! What is removed, and nothing else: `data/index/<key>/` of the server's state folder of the companion, where
//! `<key>` is computed from the project's canonical root as the server computes it (below), and only when it is a
//! folder (not a symlink) directly inside `data/index/`, itself a folder and not a symlink. Nothing is read from the
//! folder to choose it: unlike the history folder, the server writes no root into it.

use std::io;
use std::path::{Path, PathBuf};

/// The server's index folders, under its home (the server's `local_data_dir` is `data/`, `crates/devtab-server`).
pub fn root(server_home: &Path) -> PathBuf {
    server_home.join("data").join("index")
}

/// The name of the index folder of the project at the canonical `root`, as the pinned server names it
/// (`ide-host`'s `project_key`, private to it): FNV-1a (64 bits) of the root's text, 16 lowercase hexadecimal
/// characters. The server canonicalizes the root it is given as `platform::canonicalize` does (`dunce` on
/// Windows), and the companion keeps roots canonical, so the text is the same. A test with the server itself
/// (`tests/history.rs`) holds this to the pinned server.
pub fn key(root: &Path) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in root.to_string_lossy().as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The index folder of the project at the canonical `root` (it may not exist).
pub fn dir(server_home: &Path, root: &Path) -> PathBuf {
    self::root(server_home).join(key(root))
}

/// Removes the index folder of the project at the canonical `root`; returns whether there was one. Call it only
/// once the project is closed in the server (on Windows an open database cannot be deleted; elsewhere the server
/// would go on writing into a file no longer there).
pub fn remove(server_home: &Path, root: &Path) -> io::Result<bool> {
    let base = self::root(server_home);
    let dir = dir(server_home, root);
    let refuse = |what: &str| Err(io::Error::new(io::ErrorKind::InvalidData, what.to_owned()));
    match std::fs::symlink_metadata(&base) {
        Ok(meta) if meta.file_type().is_dir() => {}
        Ok(_) => return refuse("the server's index folder is not a folder"),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    }
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) if meta.file_type().is_dir() => {}
        Ok(_) => return refuse("the project's index folder is not a folder"),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    }
    if dir.parent() != Some(base.as_path()) {
        return refuse("not inside the server's index folder");
    }
    // `remove_dir_all` does not follow a symlink inside the folder: it removes the link.
    std::fs::remove_dir_all(&dir)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_fnv_1a_of_the_root_s_text() {
        // FNV-1a 64 of "" is its offset basis; of "a", the published test value.
        assert_eq!(key(Path::new("")), "cbf29ce484222325");
        assert_eq!(key(Path::new("a")), "af63dc4c8601ec8c");
        assert_ne!(key(Path::new("/w/app")), key(Path::new("/w/app2")));
        assert_eq!(key(Path::new("/w/app")).len(), 16);
    }

    #[test]
    fn only_the_index_folder_of_this_root_is_removed() {
        let dir = std::env::temp_dir().join(format!("devtabd-index-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.join("server-home");
        let app = Path::new("/w/app");
        // No index folder at all, none for the project: nothing to do.
        assert!(!remove(&home, app).unwrap());
        let mine = super::dir(&home, app);
        let other = super::dir(&home, Path::new("/w/app2"));
        let outside = dir.join("outside");
        for d in [&mine, &other, &outside] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("index.redb"), "db").unwrap();
        }
        // A symlink inside the project's folder is removed, not followed.
        crate::sys::symlink_dir(&outside, &mine.join("link")).unwrap();
        assert!(remove(&home, app).unwrap());
        assert!(!mine.exists());
        assert!(other.join("index.redb").exists() && outside.join("index.redb").exists());
        assert!(!remove(&home, app).unwrap());
        // The project's folder a symlink to elsewhere: refused, nothing removed.
        crate::sys::symlink_dir(&outside, &mine).unwrap();
        assert!(remove(&home, app).is_err());
        assert!(outside.join("index.redb").exists());
        std::fs::remove_file(&mine)
            .or_else(|_| std::fs::remove_dir(&mine))
            .unwrap();
        // `data/index` itself a symlink to elsewhere: refused, nothing removed there.
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(elsewhere.join(key(app))).unwrap();
        std::fs::remove_dir_all(root(&home)).unwrap();
        crate::sys::symlink_dir(&elsewhere, &root(&home)).unwrap();
        assert!(remove(&home, app).is_err());
        assert!(elsewhere.join(key(app)).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
