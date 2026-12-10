//! The texts of links in a terminal's output (`terminal.resolvePath`, `terminal.openPath`, `terminal.openAddress`):
//! what the page read on the screen under the pointer, taken apart into a path and the line and column after it, or
//! checked as a web address. Pure functions: nothing here looks at the disk or the network; the method layer joins
//! the path to its folder and asks the file system.

use std::path::{Path, PathBuf};

/// A path read in a terminal's output and the place in the file it names, counted from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPath {
    pub path: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// Whether `path` names a network root, which text in a terminal never makes the companion look up (D88,
/// specs/terminal/21-links.md): a log or a program over ssh can print a path that names another computer, and a
/// lookup there contacts it (SMB on Windows, an NFS mount by autofs). On Windows (`windows`, a parameter so that both
/// are tested everywhere) every path that begins with two separators: `\\server\share`, `//server/share`,
/// `\\?\UNC\…`, `\\.\…`, except the local drive forms `\\?\C:\` and `\\.\C:\`. On macOS and Linux `/net/…`, the
/// automounter's map of hosts. Mapped drive letters and mounted folders (`/Volumes`, GVFS) are left: the person
/// connected them, the text names no new computer. Nothing is looked up.
pub fn network_root(path: &str, windows: bool) -> bool {
    if windows {
        let c: Vec<char> = path.chars().take(7).collect();
        let sep = |i: usize| matches!(c.get(i), Some('\\' | '/'));
        if !(sep(0) && sep(1)) {
            return false;
        }
        let local_drive = matches!(c.get(2), Some('?' | '.'))
            && sep(3)
            && c.get(4).is_some_and(char::is_ascii_alphabetic)
            && c.get(5) == Some(&':')
            && (c.len() == 6 || sep(6));
        return !local_drive;
    }
    // The path's own names, `.` and `..` worked out on the text: `/a/../net/h` and `//net/h` are `/net/h` too.
    if !path.starts_with('/') {
        return false;
    }
    let mut names: Vec<&str> = Vec::new();
    for n in path.split('/') {
        match n {
            "" | "." => {}
            ".." => {
                names.pop();
            }
            n => names.push(n),
        }
        // `/net` itself is a folder; a host under it is mounted when looked up.
        if names.len() >= 2 && names[0] == "net" {
            return true;
        }
    }
    false
}

/// Whether a text the page sent may be taken apart at all: 1 to `max_chars` characters, none of them a control
/// character.
pub fn text_allowed(text: &str, max_chars: u64) -> bool {
    let chars = text.chars().count() as u64;
    (1..=max_chars).contains(&chars) && !text.chars().any(char::is_control)
}

/// Takes a line and a column off the end of a path: `:<line>`, `:<line>:<column>`, `(<line>)`, `(<line>,<column>)`
/// (with or without a space after the comma), counted from 1. Zero or something not a number is no suffix: the
/// whole text is the path then. `None` when no path is left (an empty text, or a suffix alone).
pub fn parse_path_text(text: &str) -> Option<ParsedPath> {
    let (path, line, column) = paren_suffix(text)
        .or_else(|| colon_suffix(text))
        .unwrap_or((text, None, None));
    (!path.is_empty()).then(|| ParsedPath {
        path: path.to_owned(),
        line,
        column,
    })
}

/// A number counted from 1: ASCII digits only, not zero.
fn counted(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u32>().ok().filter(|n| *n > 0)
}

type Split<'a> = (&'a str, Option<u32>, Option<u32>);

/// `path(12)`, `path(12,5)`, `path(12, 5)`.
fn paren_suffix(text: &str) -> Option<Split<'_>> {
    let inner = text.strip_suffix(')')?;
    let open = inner.rfind('(')?;
    let (path, numbers) = (&inner[..open], &inner[open + 1..]);
    match numbers.split_once(',') {
        None => Some((path, Some(counted(numbers)?), None)),
        Some((line, column)) => {
            let column = column.strip_prefix(' ').unwrap_or(column);
            Some((path, Some(counted(line)?), Some(counted(column)?)))
        }
    }
}

/// `path:12`, `path:12:5`.
fn colon_suffix(text: &str) -> Option<Split<'_>> {
    let (rest, last) = text.rsplit_once(':')?;
    let last = counted(last)?;
    if let Some((path, line)) = rest.rsplit_once(':')
        && let Some(line) = counted(line)
    {
        return Some((path, Some(line), Some(last)));
    }
    Some((rest, Some(last), None))
}

/// How a path read in the output is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathForm<'a> {
    /// `/…`; on Windows `C:\…`, `C:/…`, `\\server\…` (there `/…` names no drive: it is joined to the folder, as
    /// any relative path).
    Absolute,
    /// `~/…` (on Windows also `~\…`): what follows the home folder.
    Home(&'a str),
    /// Anything else: from the folder of the session's program in front.
    Relative,
}

/// How `path` is written.
pub fn form(path: &str) -> PathForm<'_> {
    if let Some(rest) = path
        .strip_prefix("~/")
        .or_else(|| path.strip_prefix(r"~\").filter(|_| cfg!(windows)))
    {
        return PathForm::Home(rest);
    }
    if Path::new(path).is_absolute() {
        PathForm::Absolute
    } else {
        PathForm::Relative
    }
}

/// The path a text names, joined to the home folder or to the folder of the program in front (`folder`); `None`
/// for a relative path when that folder is not known. Nothing is looked up.
pub fn locate(path: &str, home: &Path, folder: Option<&Path>) -> Option<PathBuf> {
    match form(path) {
        PathForm::Absolute => Some(PathBuf::from(path)),
        PathForm::Home(rest) => Some(home.join(rest)),
        PathForm::Relative => folder.map(|f| f.join(path)),
    }
}

/// Checks an address the page asks the system's browser to open: 1 to `max_chars` characters, no control character
/// and no white space, the scheme `http` or `https` (in any case) before `://`, then a host that is not empty. The
/// scheme in lowercase, or `None`. The companion's own reading, no library: it never fetches the address.
pub fn address_scheme(url: &str, max_chars: u64) -> Option<&'static str> {
    let chars = url.chars().count() as u64;
    if !(1..=max_chars).contains(&chars) || url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let scheme = if scheme.eq_ignore_ascii_case("https") {
        "https"
    } else if scheme.eq_ignore_ascii_case("http") {
        "http"
    } else {
        return None;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // The host: after any user information, before any port.
    let host = authority.rsplit('@').next().unwrap_or_default();
    let host = if let Some(bracketed) = host.strip_prefix('[') {
        bracketed.split(']').next().unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or_default()
    };
    (!host.is_empty()).then_some(scheme)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> (String, Option<u32>, Option<u32>) {
        let p = parse_path_text(text).unwrap();
        (p.path, p.line, p.column)
    }

    #[test]
    fn network_roots_are_never_looked_up() {
        for p in [
            r"\\server\share\x",
            "//server/share/x",
            r"\\?\UNC\server\share\x",
            r"\\.\UNC\server\share",
            r"\\.\PhysicalDrive0",
            r"\\?\Volume{1}\x",
            r"\\192.168.1.2\s",
        ] {
            assert!(network_root(p, true), "{p}");
        }
        for p in [
            r"C:\x",
            "C:/x",
            r"\\?\C:\x",
            r"\\.\d:\",
            r"\\?\C:",
            r"\x",
            "/net/h",
            "rel",
        ] {
            assert!(!network_root(p, true), "{p}");
        }
        for p in [
            "/net/host/x",
            "/net/host",
            "//net/h",
            "/a/../net/h",
            "/./net/h/x",
        ] {
            assert!(network_root(p, false), "{p}");
        }
        for p in [
            "/net",
            "/net/",
            "/net/../x",
            "/Volumes/s/x",
            "/srv/net/h",
            "net/h",
            "//server/share",
        ] {
            assert!(!network_root(p, false), "{p}");
        }
    }

    #[test]
    fn parse_suffixes() {
        assert_eq!(parsed("a.rs:12"), ("a.rs".into(), Some(12), None));
        assert_eq!(parsed("a.rs:12:5"), ("a.rs".into(), Some(12), Some(5)));
        assert_eq!(parsed("a.rs(12)"), ("a.rs".into(), Some(12), None));
        assert_eq!(parsed("a.rs(12, 5)"), ("a.rs".into(), Some(12), Some(5)));
        assert_eq!(parsed("a.rs(12,5)"), ("a.rs".into(), Some(12), Some(5)));
        // Zero, or not a number: no suffix, the whole text is the path.
        assert_eq!(parsed("a.rs:0"), ("a.rs:0".into(), None, None));
        assert_eq!(parsed("a.rs:x"), ("a.rs:x".into(), None, None));
        assert_eq!(parsed("a.rs:12:0"), ("a.rs:12:0".into(), None, None));
        assert_eq!(parsed("a.rs(0)"), ("a.rs(0)".into(), None, None));
        assert_eq!(parsed("a.rs(12,  5)"), ("a.rs(12,  5)".into(), None, None));
        assert_eq!(parsed("a.rs:+3"), ("a.rs:+3".into(), None, None));
        assert_eq!(
            parsed("a.rs:99999999999"),
            ("a.rs:99999999999".into(), None, None)
        );
        // A column alone after a part that is not a line: that part stays in the path.
        assert_eq!(parsed("a:b.rs:7"), ("a:b.rs".into(), Some(7), None));
        assert_eq!(
            parsed(r"C:\x\y.rs:3:4"),
            (r"C:\x\y.rs".into(), Some(3), Some(4))
        );
        assert_eq!(parsed("src/"), ("src/".into(), None, None));
        // Nothing left of the path.
        assert_eq!(parse_path_text(""), None);
        assert_eq!(parse_path_text(":12"), None);
        assert_eq!(parse_path_text("(3)"), None);
    }

    #[test]
    fn text_rules() {
        assert!(text_allowed("a", 1024));
        assert!(
            text_allowed(&"é".repeat(1024), 1024),
            "characters, not bytes"
        );
        assert!(!text_allowed(&"a".repeat(1025), 1024));
        assert!(!text_allowed("", 1024));
        assert!(!text_allowed("a\u{7}b", 1024));
        assert!(!text_allowed("a\nb", 1024));
        assert!(!text_allowed("a\u{9b}b", 1024));
    }

    #[test]
    fn forms_and_folders() {
        let home = Path::new("/h/someone");
        let here = Path::new("/w/project");
        assert_eq!(form("~/notes/x.md"), PathForm::Home("notes/x.md"));
        assert_eq!(form("~"), PathForm::Relative);
        assert_eq!(form("./a"), PathForm::Relative);
        assert_eq!(form("../a"), PathForm::Relative);
        assert_eq!(form("a/b.c"), PathForm::Relative);
        assert_eq!(
            locate("~/notes/x.md", home, None),
            Some(home.join("notes/x.md"))
        );
        assert_eq!(locate("a/b.c", home, Some(here)), Some(here.join("a/b.c")));
        assert_eq!(locate("a/b.c", home, None), None);
        #[cfg(windows)]
        {
            assert_eq!(form(r"C:\x"), PathForm::Absolute);
            assert_eq!(form("C:/x"), PathForm::Absolute);
            assert_eq!(form(r"\\server\share\x"), PathForm::Absolute);
            assert_eq!(form(r"~\x"), PathForm::Home("x"));
            assert_eq!(form(r".\x"), PathForm::Relative);
        }
        #[cfg(not(windows))]
        {
            assert_eq!(form("/etc/hosts"), PathForm::Absolute);
            assert_eq!(
                locate("/etc/hosts", home, None),
                Some(PathBuf::from("/etc/hosts"))
            );
            assert_eq!(form(r"~\x"), PathForm::Relative);
        }
    }

    #[test]
    fn addresses() {
        let at = |url: &str| address_scheme(url, 2048);
        assert_eq!(at("https://example.com/a?b=1"), Some("https"));
        assert_eq!(at("HTTP://Example.com"), Some("http"));
        assert_eq!(at("http://[::1]:8080/x"), Some("http"));
        assert_eq!(at("https://user@host"), Some("https"));
        for refused in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "chrome://settings",
            "data:text/html,x",
            "devtab://open/x",
            "ftp://a.b",
            "https://",
            "https:/a.b",
            "https://:80/x",
            "https://user@/x",
            "https://[]/x",
            "https://a b",
            "https://a\u{0}b",
            "https://a\u{a0}b",
            "",
        ] {
            assert_eq!(at(refused), None, "{refused:?}");
        }
        let long = format!("https://e.com/{}", "a".repeat(2048 - 14));
        assert_eq!(long.chars().count(), 2048);
        assert_eq!(at(&long), Some("https"));
        assert_eq!(at(&format!("{long}a")), None);
    }
}
