//! The recent commit messages of each project (§6.1 step 8): `messages/<project id>.json` in the supervisor's state
//! (0600), the last 20, newest first, a message given again moving to the front. Kept for the page's message
//! history only: never in the journal, never in the extension's history of tools.

use devtab_companion_api::later::Listed;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// How many messages a project keeps.
pub const KEPT: usize = 20;

/// The store.
pub struct Messages {
    dir: PathBuf,
    lock: Mutex<()>,
}

impl Messages {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            lock: Mutex::new(()),
        }
    }

    fn file(&self, project: &str) -> PathBuf {
        self.dir.join(format!("{project}.json"))
    }

    /// The project's messages, newest first.
    pub fn list(&self, project: &str) -> Vec<String> {
        let _one = self
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        read(&self.file(project)).to_vec()
    }

    /// Puts a message in front.
    pub fn remember(&self, project: &str, message: &str) -> std::io::Result<()> {
        let _one = self
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let file = self.file(project);
        // An entry of a later version stays in the file.
        let mut list = read(&file);
        list.retain(|m| m != message);
        list.insert(0, message.to_owned());
        list.truncate(KEPT);
        crate::dirs::ensure_private_dir(&self.dir)?;
        let text = serde_json::to_vec(&list).map_err(std::io::Error::other)?;
        crate::dirs::write_private(&file, &text)
    }
}

fn read(file: &Path) -> Listed<String> {
    std::fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_twenty_newest_first_and_private() {
        let dir = std::env::temp_dir().join(format!("devtabd-messages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let m = Messages::new(dir.clone());
        assert!(m.list("p_a").is_empty());
        for i in 0..25 {
            m.remember("p_a", &format!("message {i}")).unwrap();
        }
        m.remember("p_a", "message 10").unwrap();
        let list = m.list("p_a");
        assert_eq!(list.len(), KEPT);
        assert_eq!(list[0], "message 10");
        assert_eq!(list[1], "message 24");
        assert_eq!(list.iter().filter(|x| *x == "message 10").count(), 1);
        assert_eq!(crate::dirs::mode(&dir.join("p_a.json")), Some(0o600));
        assert!(m.list("p_b").is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
