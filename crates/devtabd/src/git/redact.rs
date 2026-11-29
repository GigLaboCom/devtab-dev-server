//! Credentials out of what git says (§6.9, F10): an address with a user or a password — `https://user:token@host/…`,
//! `https://token@host/…`, `ssh://user@host/…` — is written `scheme://***@host/…`, and a bare `user:password@host`
//! `***@host`, before any of git's output reaches the page (the stream, an error's `output`) — and nothing of it ever
//! reaches the journal. `git@host:path` (a user without a password, no scheme) and mail addresses stay as they are.
//!
//! The stream is redacted in pieces that never cut an address: [`Stream`] holds back what follows the last
//! whitespace until more comes (an address has no whitespace), and drops a run without whitespace longer than
//! [`MAX_HELD`] rather than pass on a part of it.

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

/// Redacts a stream of output given in pieces: only whole words are passed on.
#[derive(Debug, Default)]
pub struct Stream {
    held: Vec<u8>,
    dropped: bool,
}

impl Stream {
    /// Takes a piece; returns the redacted text that may go now (possibly empty).
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.held.extend_from_slice(bytes);
        // Up to and including the last whitespace byte (ASCII: whitespace never sits inside a UTF-8 character).
        let cut = self
            .held
            .iter()
            .rposition(u8::is_ascii_whitespace)
            .map(|i| i + 1);
        match cut {
            Some(cut) => {
                let ready: Vec<u8> = self.held.drain(..cut).collect();
                redact(&String::from_utf8_lossy(&ready))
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
        redact(&String::from_utf8_lossy(&rest))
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
}
