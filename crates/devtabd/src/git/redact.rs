//! What of git's output may reach the page (§6.9, F10, and the rule of the API that no answer carries the home
//! folder): before any of git's or a hook's output reaches the page (a stream, an error's `output`), credentials in
//! addresses are replaced and the home folder is written `~`.
//!
//! - **Credentials**: an address with a user or a password — `https://user:token@host/…`, `https://token@host/…`,
//!   `ssh://user@host/…` — is written `scheme://***@host/…`, and a bare `user:password@host` `***@host`; nothing of
//!   it ever reaches the journal. `git@host:path` (a user without a password, no scheme) and mail addresses stay as
//!   they are.
//! - **The home folder** ([`Home`]), as `displayPath` writes it: `<HOME>/work/app` → `~/work/app`, a local remote
//!   `file://<HOME>/remotes/app.git` → `file://~/remotes/app.git`, with the canonical spelling of the folder too. A
//!   path outside the home folder stays as git wrote it, as `displayPath` keeps a file outside it.
//!
//! The stream is redacted in pieces that never cut an address or the home folder: [`Stream`] holds back what follows
//! the last whitespace (the last line end, when the home folder's name has whitespace) until more comes, and drops a
//! run longer than [`MAX_HELD`] rather than pass on a part of it.

use std::path::Path;

/// Most bytes held back waiting for whitespace; a longer run without any is dropped (marked).
pub const MAX_HELD: usize = 64 * 1024;

/// What stands for the credentials.
pub const MASK: &str = "***";

/// Characters that end a word an address can be part of.
fn ends_word(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '\'' | '"' | '<' | '>' | '(' | ')' | '[' | ']' | '`' | ',' | ';'
        )
}

/// The text with every credential in an address replaced by [`MASK`].
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    // Whole words only: a word is redacted on its own, whatever surrounds it.
    let mut word_start = 0;
    for (i, c) in text.char_indices() {
        if ends_word(c) {
            out.push_str(&redact_word(&text[word_start..i]));
            out.push(c);
            word_start = i + c.len_utf8();
        }
    }
    out.push_str(&redact_word(&text[word_start..]));
    out
}

/// One word: `scheme://userinfo@rest` → `scheme://***@rest`; `user:password@rest` (no `/` before the `@`) →
/// `***@rest`. The last `@` before the end of the authority counts (a password may hold an `@`).
fn redact_word(word: &str) -> std::borrow::Cow<'_, str> {
    if !word.contains('@') {
        return word.into();
    }
    if let Some(scheme_end) = word.find("://") {
        let authority_start = scheme_end + 3;
        let rest = &word[authority_start..];
        let authority_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..authority_len];
        if let Some(at) = authority.rfind('@')
            && at > 0
        {
            let mut out = String::with_capacity(word.len());
            out.push_str(&word[..authority_start]);
            out.push_str(MASK);
            out.push_str(&rest[at..]);
            return out.into();
        }
        return word.into();
    }
    // No scheme: only `user:password@host`, never `git@host:path` or an address of mail.
    if let Some(at) = word.rfind('@') {
        let before = &word[..at];
        if before.contains(':') && !before.contains('/') && !before.is_empty() {
            let mut out = String::with_capacity(word.len());
            out.push_str(MASK);
            out.push_str(&word[at..]);
            return out.into();
        }
    }
    word.into()
}

/// The home folder, to be written `~` in what reaches the page: its spellings (as given, and canonical when that
/// differs), longest first. Empty for `/` or an empty path, which would match every path.
#[derive(Debug, Clone, Default)]
pub struct Home {
    spellings: Vec<String>,
}

impl Home {
    pub fn new(home: &Path) -> Self {
        let mut spellings = Vec::new();
        let mut add = |p: &Path| {
            let s = p.to_string_lossy().trim_end_matches('/').to_owned();
            if !s.is_empty() && !spellings.contains(&s) {
                spellings.push(s);
            }
        };
        add(home);
        if let Ok(canonical) = std::fs::canonicalize(home) {
            add(&canonical);
        }
        spellings.sort_by_key(|s| std::cmp::Reverse(s.len()));
        Self { spellings }
    }

    /// Whether a spelling has whitespace (then a stream holds back whole lines).
    pub fn has_whitespace(&self) -> bool {
        self.spellings
            .iter()
            .any(|s| s.chars().any(char::is_whitespace))
    }

    /// `text` with every occurrence of the home folder that is a whole path, or the start of one, written `~`.
    pub fn shorten(&self, text: &str) -> String {
        let mut out = text.to_owned();
        for home in &self.spellings {
            out = shorten_one(&out, home);
        }
        out
    }
}

/// A character that may continue a folder's name (so `<HOME>` is not the start of `<HOME>bel`).
fn continues_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '~' | '+' | '@')
}

fn shorten_one(text: &str, home: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = 0;
    let mut from = 0;
    while let Some(found) = text[from..].find(home) {
        let at = from + found;
        let end = at + home.len();
        let before = &text[..at];
        // The start of a path: at the start, after a character that is not part of a path, or after `scheme://`.
        let starts = before.ends_with("://")
            || before
                .chars()
                .next_back()
                .is_none_or(|c| !continues_name(c) && c != '/');
        // The end of a name: anything that cannot continue one, or a full stop that ends a sentence.
        let mut after = text[end..].chars();
        let ends = match after.next() {
            None => true,
            Some('.') => after.next().is_none_or(char::is_whitespace),
            Some(c) => !continues_name(c),
        };
        if starts && ends {
            out.push_str(&text[rest..at]);
            out.push('~');
            rest = end;
        }
        from = end;
    }
    out.push_str(&text[rest..]);
    out
}

/// git's text for the page: credentials replaced, the home folder written `~`.
pub fn for_page(text: &str, home: &Home) -> String {
    home.shorten(&redact(text))
}

/// Redacts a stream of output given in pieces: only whole words (whole lines, when the home folder's name has
/// whitespace) are passed on.
#[derive(Debug, Default)]
pub struct Stream {
    home: Home,
    held: Vec<u8>,
    dropped: bool,
}

impl Stream {
    pub fn new(home: Home) -> Self {
        Self {
            home,
            held: Vec::new(),
            dropped: false,
        }
    }

    /// Takes a piece; returns the redacted text that may go now (possibly empty).
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.held.extend_from_slice(bytes);
        // Up to and including the last whitespace (or line end) byte: ASCII, never inside a UTF-8 character.
        let lines = self.home.has_whitespace();
        let cut = self
            .held
            .iter()
            .rposition(|b| {
                if lines {
                    matches!(b, b'\n' | b'\r')
                } else {
                    b.is_ascii_whitespace()
                }
            })
            .map(|i| i + 1);
        match cut {
            Some(cut) => {
                let ready: Vec<u8> = self.held.drain(..cut).collect();
                for_page(&String::from_utf8_lossy(&ready), &self.home)
            }
            None if self.held.len() > MAX_HELD => {
                self.held.clear();
                if self.dropped {
                    String::new()
                } else {
                    self.dropped = true;
                    "[… a long run of output without a line break was left out]\n".to_owned()
                }
            }
            None => String::new(),
        }
    }

    /// What is left at the end.
    pub fn finish(&mut self) -> String {
        let rest = std::mem::take(&mut self.held);
        for_page(&String::from_utf8_lossy(&rest), &self.home)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_in_addresses_are_replaced() {
        for (text, want) in [
            (
                "To https://user:token@example.invalid/r.git",
                "To https://***@example.invalid/r.git",
            ),
            (
                "fatal: unable to access 'https://ghp_abc123@github.example/o/r.git/': 403",
                "fatal: unable to access 'https://***@github.example/o/r.git/': 403",
            ),
            (
                "ssh://git@example.invalid:22/r.git",
                "ssh://***@example.invalid:22/r.git",
            ),
            (
                "pushing to https://u:p@ss@example.invalid/r",
                "pushing to https://***@example.invalid/r",
            ),
            (
                "ssh args: user:tok@example.invalid git-receive-pack",
                "ssh args: ***@example.invalid git-receive-pack",
            ),
            ("(https://a:b@h/x)", "(https://***@h/x)"),
        ] {
            assert_eq!(redact(text), want, "{text}");
        }
    }

    #[test]
    fn what_is_not_a_credential_stays() {
        for text in [
            "git@github.example:org/repo.git",
            "someone@example.invalid wrote",
            "https://example.invalid/a@b/c",
            "refs/heads/main@{u}",
            "file:///tmp/remote.git",
            "a plain line\n",
        ] {
            assert_eq!(redact(text), text, "{text}");
        }
    }

    #[test]
    fn a_stream_never_cuts_an_address() {
        let text = "To https://user:secret-token@example.invalid/r.git\n = refs/heads/main\n";
        for size in 1..text.len() {
            let mut s = Stream::default();
            let mut out = String::new();
            for piece in text.as_bytes().chunks(size) {
                out.push_str(&s.push(piece));
            }
            out.push_str(&s.finish());
            assert!(!out.contains("secret"), "{size}: {out}");
            assert_eq!(out, redact(text), "{size}");
        }
    }

    #[test]
    fn a_long_run_without_whitespace_is_dropped_not_cut() {
        let mut s = Stream::default();
        let mut out = s.push(b"https://user:secret@");
        out.push_str(&s.push(&vec![b'x'; MAX_HELD]));
        out.push_str(&s.push(b"more\n"));
        out.push_str(&s.finish());
        assert!(!out.contains("secret"), "{out}");
        assert!(out.contains("left out"), "{out}");
    }

    fn home(spellings: &[&str]) -> Home {
        Home {
            spellings: spellings.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn the_home_folder_is_written_as_displaypath_writes_it() {
        let h = home(&["/Volumes/D/anna"]);
        for (text, want) in [
            (
                "To file:///Volumes/D/anna/remotes/app.git",
                "To file://~/remotes/app.git",
            ),
            (
                "fatal: '/Volumes/D/anna/remotes/gone.git' does not appear to be a git repository",
                "fatal: '~/remotes/gone.git' does not appear to be a git repository",
            ),
            (
                "/Volumes/D/anna/work/app/src/a.ts:3:1 error",
                "~/work/app/src/a.ts:3:1 error",
            ),
            ("cd /Volumes/D/anna && ls", "cd ~ && ls"),
            ("HOME=/Volumes/D/anna\n", "HOME=~\n"),
            ("not a repository: /Volumes/D/anna.", "not a repository: ~."),
            // Not the home folder: another person's, a longer name, the same folder deeper in another path.
            ("/Volumes/D/annabel/x", "/Volumes/D/annabel/x"),
            ("/Volumes/D/anna.old/x", "/Volumes/D/anna.old/x"),
            ("/Volumes/b/Volumes/D/anna/x", "/Volumes/b/Volumes/D/anna/x"),
            ("/srv/git/app.git", "/srv/git/app.git"),
        ] {
            assert_eq!(h.shorten(text), want, "{text}");
        }
        // Both spellings, the longer first.
        let h = home(&["/private/var/h/hm", "/var/h/hm"]);
        assert_eq!(
            h.shorten("file:///private/var/h/hm/r.git and /var/h/hm/r.git"),
            "file://~/r.git and ~/r.git"
        );
        // A root or an empty home matches nothing.
        assert!(Home::new(Path::new("/")).spellings.is_empty());
        assert!(Home::new(Path::new("")).spellings.is_empty());
    }

    #[test]
    fn credentials_and_the_home_folder_both_go() {
        let h = home(&["/Volumes/D/anna"]);
        assert_eq!(
            for_page("https://u:tok@example.invalid/r.git /Volumes/D/anna/x", &h),
            "https://***@example.invalid/r.git ~/x"
        );
    }

    #[test]
    fn a_stream_never_cuts_the_home_folder() {
        for spelling in ["/Volumes/D/anna", "/Volumes/D/Anna Maria"] {
            let h = home(&[spelling]);
            let text = format!("To file://{spelling}/r.git\n{spelling}/work/a.ts: failed\n");
            for size in 1..text.len() {
                let mut s = Stream::new(h.clone());
                let mut out = String::new();
                for piece in text.as_bytes().chunks(size) {
                    out.push_str(&s.push(piece));
                }
                out.push_str(&s.finish());
                assert_eq!(
                    out, "To file://~/r.git\n~/work/a.ts: failed\n",
                    "{spelling} {size}"
                );
            }
        }
    }
}
