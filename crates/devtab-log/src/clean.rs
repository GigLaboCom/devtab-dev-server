//! What never reaches a log, applied to the message and every value of every record — the companion's and the
//! server's alike (the server's warnings name paths):
//!
//! - credentials in addresses → `***` ([`crate::redact::redact`]);
//! - values that look like tokens or keys → `***`: known prefixes (`ghp_`, `github_pat_`, `sk-`, `xoxb-`, `AKIA`, a
//!   JWT's `eyJ`), runs of 32 or more characters of a key's alphabet that mix capitals, small letters and digits
//!   (40 or more when they hold a slash, which paths do), and everything from `-----BEGIN` on;
//! - the value of a field whose name says secret (`token`, `secret`, `password`, `authorization`, `cookie`, …) →
//!   `***`;
//! - paths: with `paths = "projects"` a path inside an added project is written `p_<id>:<relative>`, any other
//!   absolute path `<path>`; with `paths = "none"` every path `<path>`;
//! - the home folder → `~` ([`crate::redact::Home`]), for what is left.

use crate::config::Paths;
use crate::redact::{Home, MASK, redact};

/// What stands for a path a record may not hold.
pub const PATH_MASK: &str = "<path>";

/// Prefixes of well-known tokens: the word that starts with one, and is longer than it by 8 or more, is masked.
const TOKEN_PREFIXES: [&str; 13] = [
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "sk-",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "xoxr-",
    "AKIA",
    "eyJ",
];

/// Parts of a field's name that make its value a secret.
const SECRET_NAMES: [&str; 10] = [
    "token",
    "secret",
    "password",
    "passwd",
    "authorization",
    "cookie",
    "apikey",
    "api_key",
    "credential",
    "private_key",
];

/// The cleaner of one process: its home folder, the paths policy and the added projects.
#[derive(Debug, Clone, Default)]
pub struct Cleaner {
    home: Home,
    paths: Paths,
    /// `(root, id)`, the longest root first.
    projects: Vec<(String, String)>,
}

impl Cleaner {
    pub fn new(home: Home, paths: Paths) -> Self {
        Self {
            home,
            paths,
            projects: Vec::new(),
        }
    }

    pub fn set_paths(&mut self, paths: Paths) {
        self.paths = paths;
    }

    /// The added projects, `(root, id)`: a path inside one is written `p_<id>:<relative>`.
    pub fn set_projects(&mut self, projects: Vec<(String, String)>) {
        let mut projects: Vec<(String, String)> = projects
            .into_iter()
            .map(|(root, id)| (separated(&root).trim_end_matches('/').to_owned(), id))
            .filter(|(root, _)| !root.is_empty())
            .collect();
        projects.sort_by_key(|(root, _)| std::cmp::Reverse(root.len()));
        self.projects = projects;
    }

    /// A message or a value, cleaned.
    pub fn clean(&self, text: &str) -> String {
        self.clean_as(text, self.paths)
    }

    /// The same, every path written `<path>` whatever the policy (the message of a browser's record: paths only in
    /// its fields).
    pub fn clean_without_paths(&self, text: &str) -> String {
        self.clean_as(text, Paths::None)
    }

    fn clean_as(&self, text: &str, paths: Paths) -> String {
        let text = self.clean_paths(&redact(text), paths);
        self.home.shorten(&mask_tokens(&text))
    }

    /// A field's value: `***` when its name says secret, else [`Self::clean`].
    pub fn clean_field(&self, name: &str, value: &str) -> String {
        if secret_name(name) {
            MASK.to_owned()
        } else {
            self.clean(value)
        }
    }

    fn clean_paths(&self, text: &str, paths: Paths) -> String {
        let mut out = String::with_capacity(text.len());
        let mut chars = text.char_indices().peekable();
        let mut previous: Option<char> = None;
        while let Some((i, c)) = chars.next() {
            let starts = previous.is_none_or(path_may_follow);
            if starts && let Some(len) = path_at(&text[i..]) {
                out.push_str(&self.path(&text[i..i + len], paths));
                while chars.peek().is_some_and(|(j, _)| *j < i + len) {
                    chars.next();
                }
                previous = text[..i + len].chars().next_back();
                continue;
            }
            out.push(c);
            previous = Some(c);
        }
        out
    }

    fn path(&self, path: &str, paths: Paths) -> String {
        if paths == Paths::Projects {
            let expanded = match path.strip_prefix('~') {
                Some(rest) => self.home.spellings().first().map(|h| format!("{h}{rest}")),
                None => None,
            };
            let full = separated(expanded.as_deref().unwrap_or(path));
            let full = full.as_str();
            for (root, id) in &self.projects {
                if full == root {
                    return format!("{id}:");
                }
                if let Some(rest) = full.strip_prefix(root.as_str())
                    && let Some(rest) = rest.strip_prefix('/')
                {
                    return format!("{id}:{rest}");
                }
            }
        }
        PATH_MASK.to_owned()
    }
}

/// Whether a field's name says its value is a secret.
pub fn secret_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase().replace('-', "_");
    SECRET_NAMES.iter().any(|s| lower.contains(s))
}

/// A path may start after these (and at the start of the text).
fn path_may_follow(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\'' | '"' | '(' | '[' | '<' | '=' | ',' | ':' | '`')
}

/// A character that ends a path.
fn ends_path(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\'' | '"' | ')' | ']' | '>' | ',' | ';' | '`')
}

/// A path with `/` between its parts. On Windows `\` is a separator too, and a drive letter is written in capitals
/// (`c:\a\b` and `C:/a/b` are one path); elsewhere the path as it is.
fn separated(path: &str) -> String {
    if cfg!(windows) {
        let mut s = path.replace('\\', "/");
        if s.as_bytes().get(1) == Some(&b':') {
            s[..1].make_ascii_uppercase();
        }
        s
    } else {
        path.to_owned()
    }
}

/// Windows: the rest of `text` after the root of a path of Windows — a drive's (`C:\`, `C:/`), the home folder's
/// `~\`, or the start of a network path (`\\server\`). Elsewhere none: there `C:\` is not a path.
fn windows_root(text: &str) -> Option<&str> {
    if !cfg!(windows) {
        return None;
    }
    let b = text.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') {
        return Some(&text[3..]);
    }
    if let Some(rest) = text.strip_prefix("~\\") {
        return Some(rest);
    }
    let rest = text.strip_prefix("\\\\")?;
    let next = rest.chars().next()?;
    (next != '\\' && !ends_path(next)).then_some(rest)
}

/// The length of the path `text` starts with: `/x…` or `~/…` (not `//`, which is an address's), on Windows also
/// `C:\…`, `C:/…`, `~\…` and `\\server\…`, up to whitespace or a quote; a full stop or a colon at its very end is
/// the sentence's.
fn path_at(text: &str) -> Option<usize> {
    let body = if let Some(rest) = text.strip_prefix("~/") {
        rest
    } else if let Some(rest) = windows_root(text) {
        rest
    } else {
        let rest = text.strip_prefix('/')?;
        let next = rest.chars().next()?;
        if next == '/' || ends_path(next) {
            return None;
        }
        rest
    };
    let lead = text.len() - body.len();
    let mut len = lead + body.find(ends_path).unwrap_or(body.len());
    while len > lead && text[..len].ends_with(['.', ':']) {
        len -= 1;
    }
    Some(len)
}

/// A character of a key's alphabet (base64 without its padding, base64url, hex, and the separators of tokens).
fn key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '_' | '-')
}

/// `text` with every word that looks like a token or a key written `***`, and everything from a PEM block's
/// `-----BEGIN` on.
fn mask_tokens(text: &str) -> String {
    let (text, pem) = match text.find("-----BEGIN") {
        Some(at) => (&text[..at], true),
        None => (text, false),
    };
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if looks_like_token(word) {
            out.push_str(MASK);
        } else {
            out.push_str(word);
        }
        word.clear();
    };
    for c in text.chars() {
        if key_char(c) {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    if pem {
        out.push_str(MASK);
    }
    out
}

fn looks_like_token(word: &str) -> bool {
    let trimmed = word.trim_start_matches(['/', '-']);
    if TOKEN_PREFIXES
        .iter()
        .any(|p| trimmed.starts_with(p) && trimmed.len() >= p.len() + 8)
    {
        return true;
    }
    // A run with slashes is more often a path than a key: only a longer one counts, with few slashes.
    let slashes = trimmed.chars().filter(|c| *c == '/').count();
    let long = if slashes == 0 { 32 } else { 40 };
    trimmed.len() >= long
        && slashes < 3
        && trimmed.chars().any(|c| c.is_ascii_uppercase())
        && trimmed.chars().any(|c| c.is_ascii_lowercase())
        && trimmed.chars().any(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cleaner(paths: Paths) -> Cleaner {
        let mut c = Cleaner::new(Home::from_spellings(&["/Volumes/D/anna"]), paths);
        c.set_projects(vec![
            ("/Volumes/D/anna/work/app".into(), "p_abcdefgh23".into()),
            ("/srv/repo/".into(), "p_bcdefghi34".into()),
        ]);
        c
    }

    #[test]
    fn paths_inside_projects_are_relative_and_others_hidden() {
        let c = cleaner(Paths::Projects);
        for (text, want) in [
            (
                "rust-analyzer: workspace root /Volumes/D/anna/work/app/crates/x is gone",
                "rust-analyzer: workspace root p_abcdefgh23:crates/x is gone",
            ),
            // A path ends at whitespace: the rest of a name with a space stays (it holds no folder).
            (
                "cannot read '/srv/repo/a b.rs'",
                "cannot read 'p_bcdefghi34:a b.rs'",
            ),
            (
                "cannot read '/srv/repo/a.rs': denied",
                "cannot read 'p_bcdefghi34:a.rs': denied",
            ),
            ("opened /srv/repo.", "opened p_bcdefghi34:."),
            (
                "ledger at /Volumes/D/anna/.config/x.json failed",
                "ledger at <path> failed",
            ),
            (
                "ledger at ~/work/app/x.json",
                "ledger at p_abcdefgh23:x.json",
            ),
            ("HOME=/Volumes/D/anna", "HOME=<path>"),
            ("/usr/bin/git: exit 1", "<path>: exit 1"),
            // Not paths: an address, a ratio, a lone slash, a word with a slash inside.
            (
                "fetched https://example.invalid/a/b",
                "fetched https://example.invalid/a/b",
            ),
            ("1/2 done, a / b, read/write", "1/2 done, a / b, read/write"),
        ] {
            assert_eq!(c.clean(text), want, "{text}");
        }
    }

    /// Windows: paths of Windows, with either separator and a drive letter in either case, are paths too.
    #[test]
    #[cfg(windows)]
    fn paths_of_windows_inside_projects_are_relative_and_others_hidden() {
        let mut c = Cleaner::new(Home::from_spellings(&[r"C:\Users\anna"]), Paths::Projects);
        c.set_projects(vec![(r"D:\work\app".into(), "p_abcdefgh23".into())]);
        for (text, want) in [
            (
                r"save of D:\work\app\src/x.rs failed",
                "save of p_abcdefgh23:src/x.rs failed",
            ),
            (r"read d:/work/app/a.rs", "read p_abcdefgh23:a.rs"),
            (r"opened 'D:\work\app'", "opened 'p_abcdefgh23:'"),
            (r"ledger at C:\Users\anna\x.json", "ledger at <path>"),
            (r"share \\server\s\a.txt gone", "share <path> gone"),
            (r"D:\work\application\a.rs", "<path>"),
            ("ratio 3:2, C: drive", "ratio 3:2, C: drive"),
        ] {
            assert_eq!(c.clean(text), want, "{text}");
        }
    }

    #[test]
    fn with_paths_none_every_path_is_hidden() {
        let c = cleaner(Paths::None);
        assert_eq!(
            c.clean("saved /Volumes/D/anna/work/app/a.rs and ~/b"),
            "saved <path> and <path>"
        );
    }

    #[test]
    fn credentials_tokens_and_secret_fields_are_masked() {
        let c = cleaner(Paths::Projects);
        for (text, want) in [
            (
                "push to https://u:tok@example.invalid/r.git",
                "push to https://***@example.invalid/r.git",
            ),
            (
                "token ghp_abcdefghijklmnopqrstuvwxyz0123456789",
                "token ***",
            ),
            (
                "Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig",
                "Bearer ***.***.sig",
            ),
            (
                "x=Zm9vYmFyYmF6cXV4UVdFUlRZVUlPUDEyMzQ1Njc4OTA end",
                "x=*** end",
            ),
            ("key: -----BEGIN OPENSSH PRIVATE KEY-----\nabc", "key: ***"),
            // A commit's hash, a short word, a long name of small letters: kept.
            (
                "at 0123456789abcdef0123456789abcdef01234567",
                "at 0123456789abcdef0123456789abcdef01234567",
            ),
            ("sk-short", "sk-short"),
            (
                "the_language_server_initialization_options",
                "the_language_server_initialization_options",
            ),
        ] {
            assert_eq!(c.clean(text), want, "{text}");
        }
        // Made at run time, so that no scanner of secrets takes the test for a key.
        let aws = format!("key AKIA{} here", "ABCDEFGHIJKLMNOP");
        assert_eq!(c.clean(&aws), "key *** here");
        assert_eq!(c.clean_field("githubToken", "abc"), "***");
        assert_eq!(c.clean_field("Authorization", "Basic x"), "***");
        assert_eq!(c.clean_field("x-api-key", "v"), "***");
        assert_eq!(c.clean_field("attempt", "2"), "2");
    }

    #[test]
    fn the_home_folder_is_written_tilde_in_what_is_left() {
        let mut c = Cleaner::new(Home::from_spellings(&["/Volumes/D/anna"]), Paths::Projects);
        c.set_projects(Vec::new());
        assert_eq!(c.clean("file:///Volumes/D/anna/r.git"), "file://~/r.git");
    }
}
