//! The images `terminal.openPath` opened for a page (`terminal.readImage`, `#/projects/images/<id>`): kept in the
//! supervisor's memory until the companion restarts, at most [`MAX_OPEN_IMAGES`], each for the extension of the
//! connection that opened it. The file is read again by every `terminal.readImage`; nothing of it is kept here.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// Open images remembered; one more forgets the one opened (or opened again) longest ago.
pub const MAX_OPEN_IMAGES: usize = 64;

/// An image opened for a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenImage {
    /// `i_` and 10 base32 characters.
    pub id: String,
    pub canonical: PathBuf,
    /// The path as the text named it, joined to its folder: its place is judged again on both.
    pub given: PathBuf,
    /// The extension of the connection that opened it: only a page of the same one reads it.
    pub origin: String,
    pub opened_ms: u64,
}

/// The open images, the one opened longest ago first.
#[derive(Debug, Default)]
pub struct Images {
    open: Mutex<VecDeque<OpenImage>>,
}

impl Images {
    /// Keeps `canonical` open for `origin` and gives its id: the one it has for that extension already (opened again,
    /// it becomes the newest), else a new one from `new_id`, the oldest forgotten beyond [`MAX_OPEN_IMAGES`].
    ///
    /// # Errors
    /// When `new_id` gives no id (the system gave no random bytes).
    pub fn keep(
        &self,
        canonical: PathBuf,
        given: PathBuf,
        origin: &str,
        now_ms: u64,
        new_id: impl FnOnce(&dyn Fn(&str) -> bool) -> std::io::Result<String>,
    ) -> std::io::Result<String> {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let image = if let Some(at) = open
            .iter()
            .position(|i| i.canonical == canonical && i.origin == origin)
        {
            let mut image = open.remove(at).unwrap_or_else(|| unreachable!());
            image.given = given;
            image.opened_ms = now_ms;
            image
        } else {
            let id = new_id(&|id| open.iter().any(|i| i.id == id))?;
            OpenImage {
                id,
                canonical,
                given,
                origin: origin.to_owned(),
                opened_ms: now_ms,
            }
        };
        let id = image.id.clone();
        open.push_back(image);
        while open.len() > MAX_OPEN_IMAGES {
            open.pop_front();
        }
        Ok(id)
    }

    /// The image `id` if it was opened for `origin`; `None` for one not there, forgotten or another extension's.
    pub fn get(&self, id: &str, origin: &str) -> Option<OpenImage> {
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        open.iter()
            .find(|i| i.id == id && i.origin == origin)
            .cloned()
    }

    /// How many are open.
    pub fn len(&self) -> usize {
        self.open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Whether none is.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Whether `text` has the form of an open image's id: `i_` and 10 base32 characters (`a`–`z`, `2`–`7`).
pub fn is_image_id(text: &str) -> bool {
    text.strip_prefix("i_").is_some_and(|rest| {
        rest.len() == 10
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
    const OTHER: &str = "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/";

    fn counter() -> impl FnMut(&dyn Fn(&str) -> bool) -> std::io::Result<String> {
        let mut n = 0u32;
        move |taken| loop {
            n += 1;
            let id = format!("i_{n:a>10}");
            if !taken(&id) {
                return Ok(id);
            }
        }
    }

    #[test]
    fn the_same_file_keeps_its_id_per_extension_and_the_oldest_goes() {
        let images = Images::default();
        let mut make = counter();
        let mut keep = |path: &str, origin: &str, now: u64| {
            images
                .keep(
                    PathBuf::from(path),
                    PathBuf::from(path),
                    origin,
                    now,
                    &mut make,
                )
                .unwrap()
        };
        let first = keep("/a.png", ORIGIN, 1);
        assert_eq!(keep("/a.png", ORIGIN, 2), first);
        let other = keep("/a.png", OTHER, 3);
        assert_ne!(other, first);
        assert_eq!(images.len(), 2);
        assert_eq!(images.get(&first, ORIGIN).unwrap().opened_ms, 2);
        assert_eq!(images.get(&first, OTHER), None);
        assert_eq!(images.get(&other, OTHER).unwrap().origin, OTHER);
        // Opened again, `first` is the newest: the one opened longest ago is `other`.
        keep("/a.png", ORIGIN, 4);
        for n in 0..MAX_OPEN_IMAGES - 1 {
            keep(&format!("/{n}.png"), ORIGIN, 5);
        }
        assert_eq!(images.len(), MAX_OPEN_IMAGES);
        assert_eq!(images.get(&other, OTHER), None);
        assert!(images.get(&first, ORIGIN).is_some());
    }

    #[test]
    fn an_id_without_random_bytes_is_an_error_and_keeps_nothing() {
        let images = Images::default();
        let none = |_: &dyn Fn(&str) -> bool| Err(std::io::Error::other("no random bytes"));
        assert!(
            images
                .keep(
                    PathBuf::from("/a.png"),
                    PathBuf::from("/a.png"),
                    ORIGIN,
                    1,
                    none
                )
                .is_err()
        );
        assert!(images.is_empty());
    }

    #[test]
    fn ids_have_their_form() {
        assert!(is_image_id("i_q4m2x7aa3b"));
        assert!(is_image_id("i_aaaaaaaaaa"));
        for bad in [
            "x",
            "",
            "i_",
            "i_q4m2x7aa3",
            "i_q4m2x7aa3bc",
            "i_Q4M2X7AA3B",
            "i_q4m2x7aa1b",
            "t_q4m2x7aa3b",
        ] {
            assert!(!is_image_id(bad), "{bad}");
        }
    }
}
