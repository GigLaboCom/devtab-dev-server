//! How names are compared (§5.2а, S4): after Unicode NFC, case folding, and with default-ignorable characters
//! removed. APFS without case sensitivity opens `.git` for `.GIT`, `.Git` and an NFD spelling, so every rule that
//! names files is applied to the folded name — on a case-sensitive volume too, which is stricter than the file
//! system. Ignorable characters (zero-width joiners and the like) are removed because HFS+ ignores them.

use devtab_companion_api::open::ignorable;
use unicode_normalization::UnicodeNormalization;

/// Whether a character must not be shown to a person as part of a path or a name (S13): control characters, and
/// the invisible and bidirectional ones (U+202E would show `exe.txt` as `txt.exe`). The lists are shared with the
/// check of links (`devtab_companion_api::open`).
pub fn is_deceptive(c: char) -> bool {
    devtab_companion_api::open::deceptive(c)
}

/// The folded form of one name.
pub fn fold(name: &str) -> String {
    let composed: String = name.nfc().filter(|c| !ignorable(*c)).collect();
    composed.to_lowercase().nfc().collect()
}

/// Whether a path segment is `.git` in any case, normalisation or with ignorable characters.
pub fn is_git(name: &str) -> bool {
    fold(name) == ".git"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spelling_of_dot_git_is_dot_git() {
        for name in [
            ".git",
            ".GIT",
            ".Git",
            ".gIt",
            ".g\u{200C}it",
            ".git\u{FEFF}",
            "\u{200B}.git",
        ] {
            assert!(is_git(name), "{name:?}");
        }
        for name in [".gitignore", "git", ".git.", ".git ", ".gıt", "x.git"] {
            assert!(!is_git(name), "{name:?}");
        }
    }

    #[test]
    fn nfd_and_nfc_fold_alike() {
        assert_eq!(fold("Cafe\u{301}"), fold("caf\u{e9}"));
        assert_eq!(fold(".ENV"), ".env");
        assert_eq!(fold("ID_RSA"), "id_rsa");
    }
}
