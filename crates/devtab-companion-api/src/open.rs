//! The protocol of `open.sock` (not part of the browser's API): the system's entry `devtab-open` — started by
//! "Open With" in Finder, or run as `devtab-open --file -- <path>` — sends one [`OpenRequest`] frame; the supervisor
//! answers [`OpenAnswer::Accepted`] once the opening is made, before any page is told or browser started (the
//! helper yields its activation to the browser named there), then one final [`OpenAnswer::Done`] or
//! [`OpenAnswer::Refused`]. A second request on the connection, an unknown field or another entry is refused.
//! Framed like Native Messaging.
//!
//! The path is a request, not a right: the supervisor checks it again ([`check_path`]), canonicalizes it and applies
//! the same rules as `devtab open`.

use crate::admin::BrowserStart;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;

/// The socket's file name inside `run/`.
pub const OPEN_SOCKET: &str = "open.sock";

/// The longest path accepted, in bytes (macOS's `PATH_MAX`).
pub const MAX_PATH_BYTES: usize = 1024;

/// The largest request frame the supervisor reads.
pub const MAX_REQUEST_BYTES: usize = 4096;

/// The largest answer frame.
pub const MAX_ANSWER_BYTES: usize = 64 * 1024;

/// The one request: open this file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenRequest {
    /// Which entry of the system: `file` ("Open With"). Links are a later version.
    pub entry: String,
    /// The file's absolute path, as the system gave it (checked by [`check_path`]).
    pub raw: String,
}

/// The entry of "Open With".
pub const ENTRY_FILE: &str = "file";

/// An answer frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum OpenAnswer {
    /// The opening is made and waits for a page; `activate` is the bundle identifier of the browser the page is
    /// expected in (the helper yields its activation to it), when one is known.
    Accepted {
        #[serde(default)]
        activate: Option<String>,
    },
    /// What happened, in plain words, and the facts.
    #[serde(rename_all = "camelCase")]
    Done {
        message: String,
        /// `file` or `project`.
        target: String,
        display_path: String,
        /// For a file: `edit` or `read`; for a project's file: the project's class.
        mode: String,
        #[serde(default)]
        reason: Option<String>,
        /// Whether a connected page was told.
        delivered: bool,
        #[serde(default)]
        browser: Option<BrowserStart>,
    },
    /// Nothing was opened: the code and the sentence.
    Refused { code: String, message: String },
}

/// Whether `bundle` has the shape of a bundle identifier: 3 to 155 characters `A–Z a–z 0–9 . -`, at least one dot,
/// no empty part.
pub fn valid_bundle_id(bundle: &str) -> bool {
    (3..=155).contains(&bundle.len())
        && bundle.contains('.')
        && bundle.split('.').all(|part| !part.is_empty())
        && bundle
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// A character never accepted in a path from the system: a control character (a newline included) or one that
/// changes the direction of text (it would make the path shown differ from the path opened).
fn hostile_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
        )
}

/// Checks a path from the system: absolute, at most [`MAX_PATH_BYTES`], no control or direction-changing
/// characters. The sentence says what is wrong.
pub fn check_path(path: &str) -> Result<(), &'static str> {
    if path.is_empty() {
        return Err("no file was named");
    }
    if path.len() > MAX_PATH_BYTES {
        return Err("the path is longer than the system allows (1024 bytes)");
    }
    if path.chars().any(hostile_char) {
        return Err(
            "the path holds a control character or one that changes the direction of text; such a file is not \
             opened",
        );
    }
    if !path.starts_with('/') {
        return Err("the path is not absolute; give the file's full path");
    }
    Ok(())
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// The path of a `file:` address: `file:///<path>` or `file://localhost/<path>`, percent-decoded; another host, a
/// query, a fragment, an encoded NUL or bytes that are not UTF-8 are refused.
fn path_of_file_url(url: &str) -> Result<String, &'static str> {
    let rest = url
        .get(..7)
        .filter(|s| s.eq_ignore_ascii_case("file://"))
        .map(|_| &url[7..])
        .ok_or("only a path or a file:// address is accepted")?;
    let rest = if rest.starts_with('/') {
        rest
    } else if rest
        .get(..10)
        .is_some_and(|s| s.eq_ignore_ascii_case("localhost/"))
    {
        &rest[9..]
    } else {
        return Err("a file:// address on another computer is not opened");
    };
    if rest.contains(['?', '#']) {
        return Err("a file:// address with a query or a fragment is not opened");
    }
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let (Some(h), Some(l)) = (
                bytes.get(i + 1).copied().and_then(hex),
                bytes.get(i + 2).copied().and_then(hex),
            ) else {
                return Err("the file:// address is not well formed");
            };
            let b = h * 16 + l;
            if b == 0 {
                return Err("the file:// address is not well formed");
            }
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "the file:// address does not name a UTF-8 path")
}

/// The path to send for one command-line argument (the one after `--`): a path, or a `file:` address turned into
/// one; then [`check_path`]. A relative path is refused rather than resolved against a folder the caller chose.
pub fn path_from_argument(argument: &OsStr) -> Result<String, &'static str> {
    let text = argument
        .to_str()
        .ok_or("the path is not UTF-8; macOS file names are")?;
    let path = if text
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
    {
        path_of_file_url(text)?
    } else {
        text.to_owned()
    };
    check_path(&path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    fn arg(s: &str) -> Result<String, &'static str> {
        path_from_argument(OsStr::new(s))
    }

    #[test]
    fn plain_absolute_paths_pass_unchanged() {
        assert_eq!(arg("/h/a/notes/todo.md").unwrap(), "/h/a/notes/todo.md");
        assert_eq!(arg("/tmp/-rf").unwrap(), "/tmp/-rf");
        assert_eq!(
            arg("/a/it's \"quoted\".txt").unwrap(),
            "/a/it's \"quoted\".txt"
        );
        assert_eq!(arg("/a/b/../c.txt").unwrap(), "/a/b/../c.txt");
    }

    #[test]
    fn hostile_arguments_are_refused() {
        for bad in [
            "",
            "-rf",
            "--help",
            "notes/todo.md",
            "./x.md",
            "~/x.md",
            "/a/line\nbreak.md",
            "/a/tab\t.md",
            "/a/\u{202E}dm.exe",
            "/a/nul\u{0}.md",
        ] {
            assert!(arg(bad).is_err(), "{bad:?}");
        }
        let long = format!("/{}", "a".repeat(MAX_PATH_BYTES));
        assert!(arg(&long).unwrap_err().contains("longer"));
        assert!(
            path_from_argument(OsStr::from_bytes(b"/a/caf\xe9.md"))
                .unwrap_err()
                .contains("UTF-8")
        );
    }

    #[test]
    fn file_addresses_become_paths_or_are_refused() {
        assert_eq!(
            arg("file:///h/a/My%20Notes.md").unwrap(),
            "/h/a/My Notes.md"
        );
        assert_eq!(arg("FILE://localhost/tmp/x.txt").unwrap(), "/tmp/x.txt");
        assert_eq!(arg("file:///a/caf%C3%A9.md").unwrap(), "/a/café.md");
        for bad in [
            "file://server/share/x.md",
            "file:relative.md",
            "file:///a/x.md?q=1",
            "file:///a/x.md#top",
            "file:///a/%00.md",
            "file:///a/%zz.md",
            "file:///a/%e9.md",
            "file:///a/%0A.md",
            "http://example.invalid/x.md",
        ] {
            assert!(arg(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn bundle_identifiers_have_their_shape() {
        assert!(valid_bundle_id("com.google.Chrome"));
        assert!(valid_bundle_id("org.chromium.Chromium"));
        for bad in ["", "chrome", "com..x", ".com.x", "com.x;rm", "com.x y"] {
            assert!(!valid_bundle_id(bad), "{bad}");
        }
    }

    #[test]
    fn the_request_refuses_unknown_fields_and_answers_round_trip() {
        assert!(
            serde_json::from_str::<OpenRequest>(r#"{"entry":"file","raw":"/a","line":3}"#).is_err()
        );
        assert!(serde_json::from_str::<OpenRequest>(r#"{"entry":"file"}"#).is_err());
        let a = OpenAnswer::Accepted {
            activate: Some("com.google.Chrome".into()),
        };
        let text = serde_json::to_string(&a).unwrap();
        assert_eq!(
            text,
            r#"{"type":"accepted","activate":"com.google.Chrome"}"#
        );
        assert_eq!(serde_json::from_str::<OpenAnswer>(&text).unwrap(), a);
    }
}
