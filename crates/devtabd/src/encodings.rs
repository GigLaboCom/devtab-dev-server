//! The encoding each file that is not UTF-8 was shown in, so that it stays the same from one read to the next.
//!
//! The server guesses a single-byte encoding from a file's bytes at every `doc_open`, and for a short file the
//! guess changes with the content: `caf\xe9` reads as `windows-1252`, `na\xefve` as `iso-8859-4`. A page that read
//! the file in one encoding and saved it would then read it back in another — another text, another hash, and the
//! next save a `conflict`. The companion remembers the encoding a file was first read in (by its path) and, when the
//! server guesses another for a file that is still not UTF-8, has it read the file again in the remembered one
//! (`doc_set_encoding` with `reload`, which writes nothing). A file that became UTF-8 (or UTF-16, or has a byte order
//! mark) is taken as it is and forgotten, and so is a path the page renamed away or deleted. Kept in memory only: after a
//! restart the first read guesses again. A file replaced outside the companion at the same path by another one in
//! another single-byte encoding keeps the first one's until then.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

/// At most this many files are remembered; the oldest go first.
pub const CAPACITY: usize = 4096;

/// Whether an encoding the server reports is its guess for a file that is not UTF-8 (no byte order mark).
pub fn is_guessed(encoding: &str, has_bom: bool) -> bool {
    let e = encoding.to_ascii_lowercase();
    !has_bom && !matches!(e.as_str(), "utf-8" | "utf8" | "utf-16le" | "utf-16be")
}

#[derive(Default)]
struct Inner {
    by_path: HashMap<String, String>,
    order: VecDeque<String>,
}

/// The remembered encodings, by absolute path.
#[derive(Default)]
pub struct Remembered {
    inner: Mutex<Inner>,
}

impl Remembered {
    /// What the companion should do with a document the server opened with `encoding`: `Some(other)` to read it
    /// again as `other`; `None` to take it as it is (and remember it, when it is a guess).
    pub fn decide(&self, path: &str, encoding: &str, has_bom: bool) -> Option<String> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !is_guessed(encoding, has_bom) {
            if inner.by_path.remove(path).is_some() {
                inner.order.retain(|p| p != path);
            }
            return None;
        }
        match inner.by_path.get(path) {
            Some(known) if !known.eq_ignore_ascii_case(encoding) => Some(known.clone()),
            Some(_) => None,
            None => {
                if inner.order.len() >= CAPACITY
                    && let Some(oldest) = inner.order.pop_front()
                {
                    inner.by_path.remove(&oldest);
                }
                inner.by_path.insert(path.to_owned(), encoding.to_owned());
                inner.order.push_back(path.to_owned());
                None
            }
        }
    }

    /// Forgets a file (the server refused its remembered encoding).
    pub fn forget(&self, path: &str) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if inner.by_path.remove(path).is_some() {
            inner.order.retain(|p| p != path);
        }
    }

    /// Forgets a path that was renamed away or deleted, and when it was a folder, every file under it: what comes
    /// to the same path later is another file.
    pub fn forget_under(&self, path: &std::path::Path) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let gone = |p: &String| std::path::Path::new(p).starts_with(path);
        if inner.by_path.keys().any(gone) {
            inner.by_path.retain(|p, _| !gone(p));
            inner.order.retain(|p| !gone(p));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_guess_stays_until_the_file_becomes_utf8() {
        let r = Remembered::default();
        assert_eq!(r.decide("/p/a.txt", "windows-1252", false), None);
        assert_eq!(r.decide("/p/a.txt", "windows-1252", false), None);
        assert_eq!(
            r.decide("/p/a.txt", "iso-8859-4", false),
            Some("windows-1252".to_owned())
        );
        // UTF-8 now: taken as it is, and forgotten.
        assert_eq!(r.decide("/p/a.txt", "utf-8", false), None);
        assert_eq!(r.decide("/p/a.txt", "iso-8859-4", false), None);
        // A byte order mark is not a guess.
        assert_eq!(r.decide("/p/b.txt", "utf-8", true), None);
        assert!(!is_guessed("UTF-16LE", false));
        assert!(is_guessed("gbk", false));
    }

    #[test]
    fn a_path_that_went_away_is_forgotten_with_what_was_under_it() {
        let r = Remembered::default();
        for p in [
            "/p/dir/a.txt",
            "/p/dir/sub/b.txt",
            "/p/dir2/c.txt",
            "/p/d.txt",
        ] {
            assert_eq!(r.decide(p, "windows-1252", false), None);
        }
        r.forget_under(std::path::Path::new("/p/dir"));
        r.forget_under(std::path::Path::new("/p/d.txt"));
        // Forgotten: another guess is taken as it is.
        assert_eq!(r.decide("/p/dir/a.txt", "iso-8859-4", false), None);
        assert_eq!(r.decide("/p/dir/sub/b.txt", "iso-8859-4", false), None);
        assert_eq!(r.decide("/p/d.txt", "iso-8859-4", false), None);
        // A folder whose name only starts the same way is not under it.
        assert_eq!(
            r.decide("/p/dir2/c.txt", "iso-8859-4", false),
            Some("windows-1252".to_owned())
        );
    }

    #[test]
    fn the_oldest_go_first() {
        let r = Remembered::default();
        for i in 0..=CAPACITY {
            r.decide(&format!("/p/{i}"), "windows-1252", false);
        }
        // The first one was dropped: its next guess is taken as it is.
        assert_eq!(r.decide("/p/0", "iso-8859-4", false), None);
        assert_eq!(
            r.decide(&format!("/p/{CAPACITY}"), "iso-8859-4", false),
            Some("windows-1252".to_owned())
        );
    }
}
