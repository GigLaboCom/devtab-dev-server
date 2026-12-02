//! Credentials in addresses and the home folder, for every text that leaves a part of the companion: git's output
//! for the page (`devtabd::git::redact`) and every record of a log ([`crate::clean`]).
//!
//! - **Credentials**: an address with a user or a password — `https://user:token@host/…`, `https://token@host/…`,
//!   `ssh://user@host/…` — is written `scheme://***@host/…`, and a bare `user:password@host` `***@host`.
//!   `git@host:path` (a user without a password, no scheme) and mail addresses stay as they are.
//! - **The home folder** ([`Home`]): `<HOME>/work/app` → `~/work/app`, `file://<HOME>/remotes/app.git` →
//!   `file://~/remotes/app.git`, with the canonical spelling of the folder too. A path outside the home folder stays.

use std::path::Path;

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
        #[cfg(unix)]
        let mut add = |p: &Path| {
            let s = p.to_string_lossy().trim_end_matches('/').to_owned();
            if !s.is_empty() && !spellings.contains(&s) {
                spellings.push(s);
            }
        };
        // Windows: a drive's root matches every path; the canonical form drops `\\?\`; git and its hooks often
        // write the same folder with `/` (`C:/Users/x`), so that spelling is added too.
        #[cfg(windows)]
        let mut add = |p: &Path| {
            if p.parent().is_none() {
                return;
            }
            let text = p.to_string_lossy();
            let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
            let s = text.trim_end_matches(['/', '\\']).to_owned();
            for s in [s.clone(), s.replace('\\', "/")] {
                if s.len() > 3 && !spellings.contains(&s) {
                    spellings.push(s);
                }
            }
        };
        add(home);
        if let Ok(canonical) = std::fs::canonicalize(home) {
            add(&canonical);
        }
        spellings.sort_by_key(|s| std::cmp::Reverse(s.len()));
        Self { spellings }
    }

    /// From spellings already known (a test's), longest first.
    pub fn from_spellings(spellings: &[&str]) -> Self {
        let mut spellings: Vec<String> = spellings
            .iter()
            .map(|s| s.trim_end_matches('/').to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        spellings.sort_by_key(|s| std::cmp::Reverse(s.len()));
        Self { spellings }
    }

    /// Whether it matches nothing (a home folder `/` or empty).
    pub fn is_empty(&self) -> bool {
        self.spellings.is_empty()
    }

    /// Its spellings, longest first.
    pub fn spellings(&self) -> &[String] {
        &self.spellings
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
