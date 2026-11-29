//! What never goes into a report: the contents of files (only their length and a hash), opening tokens (their
//! first four characters), the full path of the home folder (`~`), credentials inside a remote's address. A report
//! is meant to be forwarded whole.

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// Keys whose string values are the text of a file (in params and results alike).
const TEXT_KEYS: &[&str] = &["text", "left", "right", "content", "baseText", "old", "new"];

/// A longer string under any other key is taken for a file's text too (a report keeps no long texts).
const LONG: usize = 400;

/// Replaces private parts of what a report records.
#[derive(Debug, Clone, Default)]
pub struct Redactor {
    /// (what, with) — longest first.
    paths: Vec<(String, String)>,
}

impl Redactor {
    /// `paths`: a folder and what to write instead (`~`, `<sandbox>`); both the given and the canonical spelling
    /// are replaced.
    pub fn new(paths: &[(std::path::PathBuf, &str)]) -> Self {
        let mut pairs: Vec<(String, String)> = Vec::new();
        for (path, with) in paths {
            let mut spellings = vec![path.to_string_lossy().into_owned()];
            if let Ok(c) = path.canonicalize() {
                spellings.push(c.to_string_lossy().into_owned());
            }
            for s in spellings {
                let s = s.trim_end_matches('/').to_owned();
                if s.len() > 1 && !pairs.iter().any(|(p, _)| *p == s) {
                    pairs.push((s, (*with).to_owned()));
                }
            }
        }
        pairs.sort_by_key(|(p, _)| std::cmp::Reverse(p.len()));
        Self { paths: pairs }
    }

    /// A line of text with paths, tokens and credentials replaced.
    pub fn text(&self, s: &str) -> String {
        let mut out = s.to_owned();
        for (path, with) in &self.paths {
            if out.contains(path.as_str()) {
                out = out.replace(path.as_str(), with);
            }
        }
        credentials(&shorten_tokens(&out))
    }

    /// A JSON value as a report may keep it: file texts as their digest, every string through [`Redactor::text`].
    pub fn value(&self, v: &Value) -> Value {
        self.walk(v, None, true)
    }

    /// The same, keeping `text` fields (the output of git and hooks in `stream` frames is not a file's text).
    pub fn value_keep_text(&self, v: &Value) -> Value {
        self.walk(v, None, false)
    }

    fn walk(&self, v: &Value, key: Option<&str>, digest_texts: bool) -> Value {
        match v {
            Value::String(s) => {
                if digest_texts && (key.is_some_and(|k| TEXT_KEYS.contains(&k)) || s.len() > LONG) {
                    Value::String(digest(s))
                } else if key == Some("token") {
                    Value::String(short_token(s))
                } else {
                    Value::String(self.text(s))
                }
            }
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|i| self.walk(i, key, digest_texts))
                    .collect(),
            ),
            Value::Object(map) => {
                let mut out = Map::new();
                for (k, item) in map {
                    out.insert(k.clone(), self.walk(item, Some(k), digest_texts));
                }
                Value::Object(out)
            }
            other => other.clone(),
        }
    }
}

/// `<text: N bytes, sha256 0123abcd>`.
pub fn digest(s: &str) -> String {
    format!(
        "<text: {} bytes, sha256 {}>",
        s.len(),
        &sha256_hex(s.as_bytes())[..8]
    )
}

/// SHA-256 as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let hash = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in hash {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// The first four characters of a token, then `…`.
pub fn short_token(s: &str) -> String {
    let head: String = s.chars().take(4).collect();
    format!("{head}…")
}

/// Every run of exactly 32 lowercase hex characters (an opening's token: 128 random bits) shortened.
fn shorten_tokens(s: &str) -> String {
    let bytes = s.as_bytes();
    let is_hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut copied = 0;
    while i < bytes.len() {
        if is_hex(bytes[i]) {
            let start = i;
            while i < bytes.len() && is_hex(bytes[i]) {
                i += 1;
            }
            let bounded = (start == 0 || !bytes[start - 1].is_ascii_alphanumeric())
                && (i == bytes.len() || !bytes[i].is_ascii_alphanumeric());
            if i - start == 32 && bounded {
                out.push_str(&s[copied..start]);
                out.push_str(&s[start..start + 4]);
                out.push('…');
                copied = i;
            }
        } else {
            i += 1;
        }
    }
    out.push_str(&s[copied..]);
    out
}

/// `scheme://user:secret@host` → `scheme://***@host`.
fn credentials(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find("://") {
        let (head, tail) = rest.split_at(pos + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c == '/' || c.is_whitespace() || c == '"')
            .unwrap_or(tail.len());
        if let Some(at) = tail[..end].rfind('@') {
            out.push_str("***");
            rest = &tail[at..];
        } else {
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn paths_tokens_and_credentials_are_replaced() {
        let r = Redactor::new(&[
            ("/h/someone".into(), "~"),
            ("/h/someone/work/.state/probe/run-1".into(), "<sandbox>"),
        ]);
        assert_eq!(
            r.text("/h/someone/work/.state/probe/run-1/home/x and /h/someone/notes"),
            "<sandbox>/home/x and ~/notes"
        );
        assert_eq!(
            r.text("#/projects/open/0123456789abcdef0123456789abcdef end"),
            "#/projects/open/0123… end"
        );
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(r.text(sha), sha, "a commit's sha is not a token");
        assert_eq!(
            r.text("https://user:pa55@example.invalid/r.git and ssh://git@host/x"),
            "https://***@example.invalid/r.git and ssh://***@host/x"
        );
    }

    #[test]
    fn file_texts_become_their_digest() {
        let r = Redactor::default();
        let v = r
            .value(&json!({"text": "secret body", "token": "abcdef0123", "path": "a.txt", "n": 3}));
        assert_eq!(v["text"], json!(digest("secret body")));
        assert!(
            v["text"]
                .as_str()
                .unwrap()
                .starts_with("<text: 11 bytes, sha256 ")
        );
        assert_eq!(v["token"], "abcd…");
        assert_eq!(v["path"], "a.txt");
        let kept = r.value_keep_text(&json!({"text": "git output"}));
        assert_eq!(kept["text"], "git output");
    }
}
