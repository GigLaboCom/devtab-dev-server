//! The protocol of `open.sock` (not part of the browser's API): the system's entries in `devtab-open` — "Open With"
//! in Finder or `devtab-open --file -- <path>` (entry `file`), a link of the companion's scheme or
//! `devtab-open --url -- <link>` (entry `url`) — send one [`OpenRequest`] frame; the supervisor answers
//! [`OpenAnswer::Accepted`] once the opening is made, before any page is told or browser started (the helper yields
//! its activation to the browser named there), then one final [`OpenAnswer::Done`] or [`OpenAnswer::Refused`]. A
//! second request on the connection, an unknown field or another entry is refused. Framed like Native Messaging.
//!
//! The path is a request, not a right: the supervisor checks it again ([`check_path`], [`parse_link`]),
//! canonicalizes it and applies its rules — those of `devtab open` for a file, the stricter ones of links for a link.
//!
//! **The link** has one form, and says only "show this file, at this line and column":
//!
//! ```text
//! devtab://file/<absolute path, percent-encoded as in a file:// address>[?line=<N>[&column=<M>]]
//! ```
//!
//! `N` and `M` count from 1. Anything else is refused: another host, a fragment, another or a repeated parameter, a
//! column without a line, characters a URL does not hold (a space, a quote, anything not ASCII: percent-encode them),
//! more than [`MAX_LINK_BYTES`], and — once decoded — an encoded NUL, bytes that are not UTF-8, control, invisible
//! or bidirectional characters, `.` or `..` segments, or a path longer than [`MAX_PATH_BYTES`].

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

/// The longest link accepted, in bytes: the longest path percent-encoded, and the rest.
pub const MAX_LINK_BYTES: usize = 3 * MAX_PATH_BYTES + 128;

/// The companion's URL scheme.
pub const LINK_SCHEME: &str = "devtab";

/// The one request: open this file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenRequest {
    /// Which entry of the system: [`ENTRY_FILE`] ("Open With") or [`ENTRY_URL`] (a link).
    pub entry: String,
    /// For `file`: the file's absolute path, as the system gave it (checked by [`check_path`]); for `url`: the link
    /// as it came (checked by [`parse_link`]).
    pub raw: String,
}

/// The entry of "Open With".
pub const ENTRY_FILE: &str = "file";

/// The entry of links.
pub const ENTRY_URL: &str = "url";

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

/// A character some file systems ignore in names: zero-width and format characters, variation selectors, the byte
/// order mark.
pub fn ignorable(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

/// Whether a character must not be shown to a person as part of a path or a name: control characters, the
/// invisible and bidirectional ones (U+202E would show `exe.txt` as `txt.exe`), the line and paragraph separators.
pub fn deceptive(c: char) -> bool {
    c.is_control() || ignorable(c) || matches!(c, '\u{2028}' | '\u{2029}')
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
    crate::platform::check_absolute(path)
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
    decode_path(rest)
        .map(crate::platform::path_of_url_path)
        .map_err(|e| match e {
            Undecodable::Malformed => "the file:// address is not well formed",
            Undecodable::NotUtf8 => "the file:// address does not name a UTF-8 path",
        })
}

/// Why a percent-encoded path does not decode.
enum Undecodable {
    /// A `%` not followed by two hexadecimal digits, or an encoded NUL.
    Malformed,
    NotUtf8,
}

/// A percent-encoded path (of a `file:` address or of a link), decoded.
fn decode_path(rest: &str) -> Result<String, Undecodable> {
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let (Some(h), Some(l)) = (
                bytes.get(i + 1).copied().and_then(hex),
                bytes.get(i + 2).copied().and_then(hex),
            ) else {
                return Err(Undecodable::Malformed);
            };
            let b = h * 16 + l;
            if b == 0 {
                return Err(Undecodable::Malformed);
            }
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| Undecodable::NotUtf8)
}

/// What a link asks: the file's absolute path (decoded and checked, not yet canonical) and the place to show, both
/// 0-based (the link counts from 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub path: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// What every link starts with (the scheme and the host in any case).
const LINK_PREFIX: &str = "devtab://file/";

/// Whether a byte may stand in a link as it is: the characters RFC 3986 allows in a URL (unreserved, reserved and
/// `%`). A space, a quote, a backslash, `<`, `>`, a control byte or anything not ASCII must be percent-encoded.
fn url_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&b)
}

/// A number of a link: 1 to 999 999 999, decimal digits only, no leading zero; 0-based once read.
fn link_number(value: &str) -> Option<u32> {
    (!value.is_empty()
        && value.len() <= 9
        && value.bytes().all(|b| b.is_ascii_digit())
        && !value.starts_with('0'))
    .then(|| value.parse::<u32>().ok())
    .flatten()
    .map(|n| n - 1)
}

/// Reads a link of the companion's scheme, as untrusted data: the one form of the module's documentation, or a
/// sentence that says what is wrong. The path is checked as [`check_path`] checks one, and more strictly: no
/// invisible character, no `.` or `..` segment, no empty segment.
pub fn parse_link(raw: &str) -> Result<Link, &'static str> {
    if raw.is_empty() {
        return Err("no link was given");
    }
    if raw.len() > MAX_LINK_BYTES {
        return Err("the link is longer than the companion accepts");
    }
    if !raw.bytes().all(url_byte) {
        return Err(
            "the link holds a character a link cannot hold as it is (a space, a quote, a control or non-ASCII \
             character): percent-encode it",
        );
    }
    let rest = raw
        .get(..LINK_PREFIX.len())
        .filter(|p| p.eq_ignore_ascii_case(LINK_PREFIX))
        .map(|_| &raw[LINK_PREFIX.len() - 1..])
        .ok_or(
            "only devtab://file/<absolute path>[?line=N[&column=M]] is a link of the companion",
        )?;
    if rest.contains('#') {
        return Err("a link with a fragment (#) is not opened");
    }
    let (encoded, query) = match rest.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (rest, None),
    };
    let path = decode_path(encoded)
        .map(crate::platform::path_of_url_path)
        .map_err(|e| match e {
            Undecodable::Malformed => "the link is not well formed",
            Undecodable::NotUtf8 => "the link does not name a UTF-8 path",
        })?;
    check_path(&path)?;
    if path.chars().any(deceptive) {
        return Err(
            "the link's path holds an invisible character or one that changes the direction of text; it is not \
             opened",
        );
    }
    if crate::platform::path_segments(&path)
        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        return Err(
            "the link's path has an empty, . or .. segment; give the file's canonical path",
        );
    }
    let (line, column) = match query {
        None => (None, None),
        Some(query) => {
            let mut parts = query.split('&');
            let line = parts
                .next()
                .and_then(|p| p.strip_prefix("line="))
                .and_then(link_number)
                .ok_or("a link takes only ?line=N, then &column=M, counted from 1")?;
            let column = match parts.next() {
                None => None,
                Some(p) => Some(
                    p.strip_prefix("column=")
                        .and_then(link_number)
                        .ok_or("a link takes only ?line=N, then &column=M, counted from 1")?,
                ),
            };
            if parts.next().is_some() {
                return Err("a link takes only ?line=N, then &column=M, counted from 1");
            }
            (Some(line), column)
        }
    };
    Ok(Link { path, line, column })
}

/// The link of a file at a place (1-based line and column, as in a link): the inverse of [`parse_link`], for help
/// texts, tests and the companion's own messages.
pub fn link_of(path: &str, line: Option<u32>, column: Option<u32>) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("devtab://file");
    for b in crate::platform::url_path_of(path).bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    if let Some(l) = line {
        let _ = write!(out, "?line={l}");
        if let Some(c) = column {
            let _ = write!(out, "&column={c}");
        }
    }
    out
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

// The paths of these tests are unix paths; Windows's own shapes are tested in `windows_tests` below and in
// `platform/windows.rs`.
#[cfg(all(test, unix))]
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

    fn link(path: &str, line: Option<u32>, column: Option<u32>) -> Link {
        Link {
            path: path.into(),
            line,
            column,
        }
    }

    #[test]
    fn the_one_form_of_a_link_reads_as_a_path_and_a_place() {
        assert_eq!(
            parse_link("devtab://file/Volumes/work/shop/src/main.rs").unwrap(),
            link("/Volumes/work/shop/src/main.rs", None, None)
        );
        assert_eq!(
            parse_link("devtab://file/opt/notes/My%20Notes.md?line=42").unwrap(),
            link("/opt/notes/My Notes.md", Some(41), None)
        );
        assert_eq!(
            parse_link("DEVTAB://File/opt/caf%C3%A9.md?line=1&column=7").unwrap(),
            link("/opt/café.md", Some(0), Some(6))
        );
        assert_eq!(
            parse_link("devtab://file/opt/it's%20(1)%20$x.txt?line=999999999").unwrap(),
            link("/opt/it's (1) $x.txt", Some(999_999_998), None)
        );
        for path in ["/opt/a b/c.md", "/opt/caf\u{e9}/x?#%.txt", "/opt/-rf"] {
            let made = link_of(path, Some(3), Some(4));
            assert_eq!(
                parse_link(&made).unwrap(),
                link(path, Some(2), Some(3)),
                "{made}"
            );
        }
    }

    #[test]
    fn hostile_links_are_refused() {
        let long_path = format!("devtab://file/{}", "a".repeat(MAX_PATH_BYTES));
        let too_long = format!("devtab://file/{}", "%41".repeat(MAX_LINK_BYTES / 3));
        for bad in [
            "",
            "devtab:",
            "devtab://",
            "devtab://file",
            "devtab://file/",
            "devtab:/file/opt/a.md",
            "devtab:///opt/a.md",
            "devtab://open/opt/a.md",
            "devtab://files/opt/a.md",
            "devtab://file.evil/opt/a.md",
            "devtab://user@file/opt/a.md",
            "devtab://file:80/opt/a.md",
            "file:///opt/a.md",
            "vscode://file/opt/a.md",
            "http://file/opt/a.md",
            // Characters a link does not hold as they are.
            "devtab://file/opt/a b.md",
            "devtab://file/opt/a\"b.md",
            "devtab://file/opt/a\\b.md",
            "devtab://file/opt/a\nb.md",
            "devtab://file/opt/a\u{0}b.md",
            "devtab://file/opt/caf\u{e9}.md",
            "devtab://file/opt/a`id`.md",
            "devtab://file/opt/<a>.md",
            // Decoded: NUL, control, invisible, bidirectional, not UTF-8, malformed.
            "devtab://file/opt/a%00.md",
            "devtab://file/opt/a%0Ab.md",
            "devtab://file/opt/a%09b.md",
            "devtab://file/opt/a%7Fb.md",
            "devtab://file/opt/s%E2%80%8Bsh/id",
            "devtab://file/opt/%E2%80%AEdm.exe",
            "devtab://file/opt/%EF%BB%BFa.md",
            "devtab://file/opt/a%E2%80%A8b.md",
            "devtab://file/opt/caf%E9.md",
            "devtab://file/opt/%zz.md",
            "devtab://file/opt/%4",
            // Segments.
            "devtab://file/opt/../etc/passwd",
            "devtab://file/opt/%2E%2E/etc/passwd",
            "devtab://file/opt/a%2F..%2Fb",
            "devtab://file/opt/./a.md",
            "devtab://file//opt/a.md",
            "devtab://file/opt/notes/",
            // The place: only line, then column; numbers from 1.
            "devtab://file/opt/a.md?",
            "devtab://file/opt/a.md?line=",
            "devtab://file/opt/a.md?line=0",
            "devtab://file/opt/a.md?line=01",
            "devtab://file/opt/a.md?line=-1",
            "devtab://file/opt/a.md?line=+1",
            "devtab://file/opt/a.md?line=1.5",
            "devtab://file/opt/a.md?line=1000000000",
            "devtab://file/opt/a.md?line=4294967296",
            "devtab://file/opt/a.md?column=3",
            "devtab://file/opt/a.md?column=3&line=1",
            "devtab://file/opt/a.md?line=1&line=2",
            "devtab://file/opt/a.md?line=1&column=2&column=3",
            "devtab://file/opt/a.md?line=1&",
            "devtab://file/opt/a.md?line=1&column=",
            "devtab://file/opt/a.md?LINE=1",
            "devtab://file/opt/a.md?line=1;column=2",
            "devtab://file/opt/a.md?line=1#top",
            "devtab://file/opt/a.md#line=1",
            // Anything that is not "open and show".
            "devtab://file/opt/a.md?command=rm",
            "devtab://file/opt/a.md?line=1&run=1",
            "devtab://file/opt/a.md?mode=edit",
            "devtab://file/opt/a.md?install=x",
            "devtab://file/opt/a.md?url=https://example.invalid/x",
            "devtab://clone/https://example.invalid/r.git",
            "devtab://ssh-remote+evil/opt/a.md",
            "devtab://file/opt/a.md?line=1&column=2&profile=Default",
            "--help",
            "-rf",
        ] {
            assert!(parse_link(bad).is_err(), "{bad:?}");
        }
        assert!(parse_link(&long_path).unwrap_err().contains("longer"));
        assert!(parse_link(&too_long).unwrap_err().contains("longer"));
        // The longest path a link names: 1024 bytes with its leading slash.
        assert!(parse_link(&format!("devtab://file/{}", "a".repeat(MAX_PATH_BYTES - 1))).is_ok());
    }

    #[test]
    fn invisible_characters_are_deceptive_ordinary_ones_are_not() {
        for c in [
            '\u{200B}',
            '\u{202E}',
            '\u{2066}',
            '\u{FEFF}',
            '\n',
            '\u{2028}',
            '\u{E0041}',
        ] {
            assert!(deceptive(c), "{c:?}");
        }
        for c in ['a', 'é', ' ', '-', '日'] {
            assert!(!deceptive(c), "{c:?}");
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
        assert!(
            serde_json::from_str::<OpenRequest>(
                r#"{"entry":"url","raw":"devtab://file/a","mode":"edit"}"#
            )
            .is_err()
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

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    fn arg(s: &str) -> Result<String, &'static str> {
        path_from_argument(OsStr::new(s))
    }

    #[test]
    fn windows_paths_and_file_addresses_pass_and_hostile_ones_are_refused() {
        assert_eq!(
            arg(r"C:\h\a\notes\todo.md").unwrap(),
            r"C:\h\a\notes\todo.md"
        );
        assert_eq!(
            arg("file:///C:/h/a/My%20Notes.md").unwrap(),
            r"C:\h\a\My Notes.md"
        );
        for bad in [
            "",
            "-rf",
            "notes.md",
            "/h/a/unix.md",
            r"C:notes.md",
            r"\\?\C:\x.md",
            r"\\.\pipe\x",
            r"C:\a\NUL",
            r"C:\a\com1.md",
            r"C:\a\x.md:secret",
            r"C:\a\x.md.",
            "C:\\a\\\u{202E}dm.exe",
            "file://server/share/x.md",
        ] {
            assert!(arg(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_link_of_a_windows_path_reads_back_as_that_path() {
        let link = link_of(r"C:\h\a\src\main.rs", Some(3), Some(7));
        assert_eq!(
            link,
            "devtab://file/C%3A/h/a/src/main.rs?line=3&column=7"
        );
        let back = parse_link(&link).unwrap();
        assert_eq!(back.path, r"C:\h\a\src\main.rs");
        assert_eq!((back.line, back.column), (Some(2), Some(6)));
        for bad in [
            "devtab://file/C:/h/a/../b.rs",
            "devtab://file/C:/h/a//b.rs",
            "devtab://file/C:/a/NUL",
            "devtab://file/h/a/b.rs",
        ] {
            assert!(parse_link(bad).is_err(), "{bad}");
        }
    }
}
