//! Purging a project's history (§7.4): the server's protocol has no command for it, so the supervisor closes the
//! project in the server, removes the server's history folder of that project and its own copies, and opens the
//! project again.
//!
//! What is removed, and nothing else: inside the server's state folder of the companion,
//! `data/history/<key>/` — a folder (not a symlink) whose name is 16 lowercase hexadecimal characters and whose
//! `project-root` file holds exactly the project's canonical root (the server keys the folder by a hash of the root
//! and writes the root into it); and `snapshots/<project id>/` of the companion's own state folder. The server's
//! index of the project goes too, by the rules of `crate::server_index`.

use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

/// The server's history folders, under its home.
pub fn server_history_root(server_home: &Path) -> PathBuf {
    server_home.join("data").join("history")
}

fn is_key(name: &str) -> bool {
    name.len() == 16
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The server's history folders of the project at `root` (normally one).
pub fn server_history_dirs(server_home: &Path, root: &Path) -> Vec<PathBuf> {
    let base = server_history_root(server_home);
    let Ok(entries) = std::fs::read_dir(&base) else {
        return Vec::new();
    };
    let want = root.to_string_lossy();
    entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(is_key))
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| {
            let mut text = String::new();
            crate::sys::open_read_nofollow(&e.path().join("project-root"))
                .and_then(|f| f.take(64 * 1024).read_to_string(&mut text))
                .is_ok()
                && text == want
        })
        .map(|e| e.path())
        .collect()
}

/// Removes the server's history folders of the project at `root`; returns how many there were.
pub fn remove_server_history(server_home: &Path, root: &Path) -> io::Result<usize> {
    let dirs = server_history_dirs(server_home, root);
    for dir in &dirs {
        // Checked again right before: a folder, not a symlink, directly in the server's history folder.
        let meta = std::fs::symlink_metadata(dir)?;
        if !meta.file_type().is_dir()
            || dir.parent() != Some(server_history_root(server_home).as_path())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not the server's history folder",
            ));
        }
        std::fs::remove_dir_all(dir)?;
    }
    Ok(dirs.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_server_s_folder_of_this_root_is_removed() {
        let dir = std::env::temp_dir().join(format!("devtabd-purge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.join("server-home");
        let base = server_history_root(&home);
        let mine = base.join("0123456789abcdef");
        let other = base.join("fedcba9876543210");
        let odd = base.join("not-a-key");
        let outside = dir.join("outside");
        for d in [&mine, &other, &odd, &outside] {
            std::fs::create_dir_all(d.join("blobs")).unwrap();
        }
        std::fs::write(mine.join("project-root"), "/w/app").unwrap();
        std::fs::write(other.join("project-root"), "/w/app2").unwrap();
        std::fs::write(odd.join("project-root"), "/w/app").unwrap();
        std::fs::write(outside.join("project-root"), "/w/app").unwrap();
        crate::sys::symlink_dir(&outside, &base.join("aaaaaaaaaaaaaaaa")).unwrap();
        assert_eq!(
            server_history_dirs(&home, Path::new("/w/app")),
            std::slice::from_ref(&mine)
        );
        assert_eq!(
            remove_server_history(&home, Path::new("/w/app")).unwrap(),
            1
        );
        assert!(!mine.exists() && other.exists() && odd.exists() && outside.exists());
        assert_eq!(
            remove_server_history(&home, Path::new("/w/app")).unwrap(),
            0
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
