//! Which paths named by a terminal's text are looked up at all (D88, specs/terminal/21-links.md): a log, or a program
//! over ssh, can print a path that names another computer, and a lookup there would contact it (SMB on Windows, an NFS
//! mount by autofs elsewhere). Two steps, the first on the text alone:
//!
//! 1. [`allowed`]: on Windows only a plain drive path (`X:\…`) passes, rebuilt from its names with `.` and `..` worked
//!    out, so that nothing Windows reads in a special way is left in it; everything else (`\\server\share`, `\\?\UNC\…`,
//!    `\\.\C:\..\UNC\…`, a device) is refused without being named one by one. On unix an absolute path passes.
//! 2. [`Resolver`]: the links on the way are followed here, one name at a time, instead of by the system: a link to a
//!    share, or a way into a folder where autofs mounts the host a name spells (`/net/<host>`), is seen before anything
//!    touches it, however the path gets there (`..`, a link, a base).
//!
//! Mapped drive letters and mounted folders (`/Volumes`, GVFS) are left: the person connected them, the text names no
//! new computer.

use crate::terminal::path_worker;
use std::collections::{HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

/// Links followed for one path, as the systems do.
const MAX_LINKS: u32 = 40;

fn sep(c: char) -> bool {
    matches!(c, '/' | '\\')
}

/// The drive letter of an extended or device form of a drive path on Windows (`\\?\C:\`, `\\.\C:\`, either slash) at
/// the beginning of `s`; the path inside the drive begins at [`EXTENDED_DRIVE_CHARS`].
pub fn extended_drive(s: &[char]) -> Option<char> {
    let seps = [0, 1, 3, 6]
        .iter()
        .all(|&k| s.get(k).is_some_and(|&c| sep(c)));
    (seps && matches!(s[2], '?' | '.') && s[4].is_ascii_alphabetic() && s[5] == ':').then(|| s[4])
}

/// The characters of `\\?\C:\`.
pub const EXTENDED_DRIVE_CHARS: usize = 7;

/// Whether Windows may take a name in a path for a device, in whatever folder it is (opening `C:\x\COM1` opens the
/// serial port): what is before the first dot or colon, without the spaces at its end, in any case.
fn device_name(name: &str) -> bool {
    let name = name.split(['.', ':']).next().unwrap_or_default();
    let name = name.trim_end_matches(' ').to_ascii_uppercase();
    if matches!(
        name.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let mut digits = match name
        .strip_prefix("COM")
        .or_else(|| name.strip_prefix("LPT"))
    {
        Some(digits) => digits.chars(),
        None => return false,
    };
    matches!(digits.next(), Some('1'..='9' | '¹' | '²' | '³')) && digits.next().is_none()
}

/// A volume's own path on Windows, `\\?\Volume{…}\`, and what is after it.
fn volume_path(text: &str) -> Option<(&str, &str)> {
    let id = text.strip_prefix(r"\\?\Volume{")?;
    let len = id.find('}')?;
    let plain = id[..len].chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    (plain && id[len..].starts_with(r"}\")).then(|| text.split_at(text.len() - id.len() + len + 2))
}

/// A Windows path as a plain drive path, `X:\a\b`; `None` for any other: a share, a device, a path relative to a drive
/// or without one, one with a device's name in it. Text only, so that it is tested on every system.
pub fn drive_path(path: &str) -> Option<String> {
    let chars: Vec<char> = path.chars().collect();
    let (drive, names) = match chars.as_slice() {
        s if extended_drive(s).is_some() => (s[4], &s[EXTENDED_DRIVE_CHARS..]),
        [drive, ':', c, names @ ..] if drive.is_ascii_alphabetic() && sep(*c) => (*drive, names),
        _ => return None,
    };
    let mut kept: Vec<String> = Vec::new();
    for name in names.split(|c| sep(*c)) {
        match name {
            [] | ['.'] => {}
            // Never above the drive.
            ['.', '.'] => {
                kept.pop();
            }
            name => {
                let name: String = name.iter().collect();
                if device_name(&name) {
                    return None;
                }
                kept.push(name);
            }
        }
    }
    Some(format!("{drive}:\\{}", kept.join("\\")))
}

/// The path to look up for one the text named, joined to its folder; `None` for one never looked up. Nothing is
/// looked up here.
pub fn allowed(path: &Path) -> Option<PathBuf> {
    if cfg!(windows) {
        path.to_str().and_then(drive_path).map(PathBuf::from)
    } else {
        path.is_absolute().then(|| path.to_path_buf())
    }
}

/// The folders where the system's automounter mounts the host a name in them spells.
pub fn automount_roots() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        // `/net` is a link to the second there.
        vec!["/net".into(), "/System/Volumes/Data/net".into()]
    } else if cfg!(windows) {
        Vec::new()
    } else {
        vec!["/net".into()]
    }
}

/// Whether `path` (no `..` in it) is inside one of `roots`; the root itself is not.
fn inside(path: &Path, roots: &[PathBuf], any_case: bool) -> bool {
    let same = |a: Component, b: Component| {
        a == b || (any_case && a.as_os_str().eq_ignore_ascii_case(b.as_os_str()))
    };
    roots.iter().any(|root| {
        let mut names = path.components();
        root.components()
            .all(|r| names.next().is_some_and(|n| same(n, r)))
            && names.next().is_some()
    })
}

/// What a name on the way is.
enum Step {
    Missing,
    /// A file or a folder.
    Plain,
    /// It may be a link, and where it leads cannot be read: the system would follow it.
    Unread,
    Link(PathBuf),
}

/// Asks the disk about the last name of `path`; a link is not followed.
fn step(path: &Path) -> Step {
    let said = std::fs::read_link(path);
    if let Err(e) = &said {
        path_worker::note(e);
    }
    match said {
        // A volume mounted in a folder (Windows): local, and no path to go on with.
        Ok(target)
            if cfg!(windows)
                && target
                    .to_str()
                    .and_then(volume_path)
                    .is_some_and(|(_, rest)| rest.is_empty()) =>
        {
            Step::Plain
        }
        Ok(target) => Step::Link(target),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Step::Missing
        }
        Err(e) if no_link(e.raw_os_error(), cfg!(windows)) => Step::Plain,
        Err(_) => Step::Unread,
    }
}

/// Whether an error of reading a link (the system's code) says that the name is none: on unix `EINVAL`; on Windows
/// "not a reparse point" (4390), a volume that has none ("incorrect function" 1, "not supported" 50, "invalid
/// parameter" 87), or a reparse point that is no link (`OneDrive`'s files), an error of the standard library's own.
fn no_link(code: Option<i32>, windows: bool) -> bool {
    match code {
        None => true,
        Some(code) if windows => matches!(code, 1 | 50 | 87 | 4390),
        Some(code) => code == 22,
    }
}

enum Name {
    Up,
    Down(OsString),
}

/// The names of a path after its root.
fn names(path: &Path) -> impl DoubleEndedIterator<Item = Name> + '_ {
    path.components().filter_map(|c| match c {
        Component::ParentDir => Some(Name::Up),
        Component::Normal(n) => Some(Name::Down(n.to_os_string())),
        _ => None,
    })
}

/// The root of an absolute path: `/`, `X:\`.
fn root(path: &Path) -> Option<PathBuf> {
    path.is_absolute()
        .then(|| path.ancestors().last().map(Path::to_path_buf))?
}

/// Follows the links of paths without going to another computer. Folders already followed are kept: one is made for
/// one question.
pub struct Resolver {
    roots: Vec<PathBuf>,
    folders: HashMap<PathBuf, Option<PathBuf>>,
}

impl Resolver {
    /// `roots`: [`automount_roots`], others in tests.
    pub fn new(roots: Vec<PathBuf>) -> Resolver {
        Resolver {
            roots,
            folders: HashMap::new(),
        }
    }

    /// The same place as `path` with no link on the way; `None` when it is not there, or is never looked up.
    pub fn resolve(&mut self, path: &Path) -> Option<PathBuf> {
        let path = allowed(path)?;
        if !path_worker::may_touch(&path) {
            return None;
        }
        let (Some(folder), Some(Component::Normal(name))) =
            (path.parent(), path.components().next_back())
        else {
            return self.follow(root(&path)?, names(&path).collect());
        };
        let known = if let Some(known) = self.folders.get(folder) {
            known.clone()
        } else {
            let made = self.follow(root(folder)?, names(folder).collect());
            self.folders.insert(folder.to_path_buf(), made.clone());
            made
        };
        self.follow(known?, VecDeque::from([Name::Down(name.to_os_string())]))
    }

    /// Goes down `left` from `at`, a path with no link in it.
    fn follow(&self, mut at: PathBuf, mut left: VecDeque<Name>) -> Option<PathBuf> {
        let mut links = 0;
        while let Some(name) = left.pop_front() {
            let name = match name {
                Name::Up => {
                    at.pop();
                    continue;
                }
                Name::Down(name) => name,
            };
            if cfg!(windows) && name.to_str().is_none_or(device_name) {
                return None;
            }
            let next = at.join(&name);
            if inside(&next, &self.roots, cfg!(target_os = "macos")) {
                return None;
            }
            if !path_worker::may_touch(&next) {
                return None;
            }
            match step(&next) {
                Step::Missing | Step::Unread => return None,
                Step::Plain => at = next,
                Step::Link(target) => {
                    links += 1;
                    if links > MAX_LINKS {
                        return None;
                    }
                    let target = link_target(&at, target.as_os_str())?;
                    if target.is_absolute() {
                        at = root(&target)?;
                    }
                    for name in names(&target).rev() {
                        left.push_front(name);
                    }
                }
            }
        }
        Some(at)
    }
}

/// Where a link in the folder `at` leads: an absolute path that may be looked up, or names from `at`.
fn link_target(at: &Path, target: &OsStr) -> Option<PathBuf> {
    let target = Path::new(target);
    if !cfg!(windows) {
        return Some(target.to_path_buf());
    }
    let text = target.to_str()?;
    if let Some((volume, rest)) = volume_path(text) {
        // Its names one at a time, as any other's; `..` does not climb over the volume.
        let mut at = PathBuf::from(volume);
        for name in rest.split(sep) {
            match name {
                "" | "." => {}
                ".." => {
                    at.pop();
                }
                name => at.push(name),
            }
        }
        return Some(at);
    }
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        // `\a`: from the root of the drive the link is on.
        (Some(a), b) if sep(a) && !b.is_some_and(sep) => allowed(&root(at)?.join(target)),
        (Some(a), Some(b)) if sep(a) && sep(b) || b == ':' => allowed(target),
        _ => Some(target.to_path_buf()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_drive_path_passes_on_windows() {
        for (text, plain) in [
            (r"C:\x", r"C:\x"),
            ("c:/x//y/./z/", r"c:\x\y\z"),
            (r"C:\", r"C:\"),
            (r"\\?\C:\x", r"C:\x"),
            (r"\\.\d:\x y\z", r"d:\x y\z"),
            // `..` never climbs over the drive: none of these is the share it would be otherwise.
            (r"\\.\C:\..\UNC\host\share\x", r"C:\UNC\host\share\x"),
            ("//?/C:/../UNC/host/share/x", r"C:\UNC\host\share\x"),
            ("//./C:/../UNC/host/share/x", r"C:\UNC\host\share\x"),
            (r"\\?\C:\a\..\..\..\UNC\host\s", r"C:\UNC\host\s"),
            (r"C:\a\..\..\\\host\s", r"C:\host\s"),
        ] {
            assert_eq!(drive_path(text).as_deref(), Some(plain), "{text}");
        }
        for text in [
            r"\\host\share\x",
            "//host/share/x",
            r"/\host\share",
            r"\\?\UNC\host\share\x",
            r"\\.\UNC\host\share\x",
            r"\??\UNC\host\share",
            r"\??\C:\x",
            r"\\?\GLOBALROOT\Device\Mup\host\share",
            r"\\.\GLOBALROOT\Device\Mup\host\share",
            r"\\.\PhysicalDrive0",
            r"\\.\pipe\x",
            r"\\?\Volume{1}\x",
            r"\\?\C:",
            r"\\?\C:x",
            "C:x",
            "C:",
            r"\x",
            "/x",
            "x",
            "",
            r"é:\x",
            // A device, in whatever folder.
            r"C:\COM1",
            "c:/a/aux/b",
            r"C:\Nul.txt",
            r"C:\con :x",
            r"C:\PRN  .x.y",
            r"C:\LPT9:",
            r"C:\com¹",
            r"C:\CONIN$",
            r"C:\conout$.x",
            r"\\?\C:\COM3",
            r"C:\NUL\..\x",
        ] {
            assert_eq!(drive_path(text), None, "{text}");
        }
    }

    #[test]
    fn only_devices_are_devices() {
        for name in [
            "COM", "COM0", "COM10", "LPT", "console", "xCOM1", "x.COM1", " NUL", "AUXx", "null",
        ] {
            assert!(!device_name(name), "{name}");
        }
    }

    #[test]
    fn a_volume_s_path_and_what_is_after_it() {
        let id = "{0a1b-22}";
        let of = |rest: &str| {
            let text = format!(r"\\?\Volume{id}{rest}");
            volume_path(&text).map(|(v, r)| (v.len(), r.to_owned()))
        };
        let len = r"\\?\Volume\".len() + id.len();
        assert_eq!(of(r"\"), Some((len, String::new())));
        assert_eq!(of(r"\a\link"), Some((len, r"a\link".into())));
        // A device, not a folder.
        assert_eq!(of(""), None);
        assert_eq!(of("x"), None);
        for text in [
            r"\\?\Volume{x}\",
            r"\\h\Volume{1}\",
            r"C:\",
            r"\\?\Volume{1",
        ] {
            assert_eq!(volume_path(text), None, "{text}");
        }
    }

    #[test]
    fn a_link_that_cannot_be_read_is_not_a_plain_name() {
        for code in [None, Some(4390), Some(1), Some(50), Some(87)] {
            assert!(no_link(code, true), "{code:?}");
        }
        // Access denied, sharing, the network's.
        for code in [5, 32, 53, 59, 64, 65, 67, 121, 1231, 1326] {
            assert!(!no_link(Some(code), true), "{code}");
        }
        assert!(no_link(Some(22), false));
        for code in [1, 5, 13] {
            assert!(!no_link(Some(code), false), "{code}");
        }
    }

    #[test]
    fn the_drive_of_an_extended_path() {
        let of = |s: &str| extended_drive(&s.chars().collect::<Vec<_>>());
        for s in [r"\\?\C:\x", "//./C:/x", r"//?\C:/"] {
            assert_eq!(of(s), Some('C'), "{s}");
        }
        for s in [r"\\?\C:", r"\\?\UNC\h", r"\\h\C:\x", r"\?\\C:\", r"C:\x"] {
            assert_eq!(of(s), None, "{s}");
        }
    }

    #[test]
    fn inside_an_automount_root() {
        let roots = ["/net".into(), "/System/Volumes/Data/net".into()];
        let is = |p: &str, any_case| inside(Path::new(p), &roots, any_case);
        for p in ["/net/h", "/net/h/x", "/System/Volumes/Data/net/h"] {
            assert!(is(p, false) && is(p, true), "{p}");
        }
        for p in ["/", "/net", "/netx/h", "/srv/net/h", "/System/Volumes/Data"] {
            assert!(!is(p, false) && !is(p, true), "{p}");
        }
        assert!(!is("/NET/h", false) && is("/NET/h", true));
    }

    /// Every way into the folder that stands in for `/net`: what is in it is there, and is never found.
    #[cfg(unix)]
    #[test]
    fn links_and_dots_are_followed_before_the_system_does() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("devtabd-local-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let top = dir.canonicalize().unwrap();
        for d in ["net/host", "a/b", "far/b"] {
            std::fs::create_dir_all(top.join(d)).unwrap();
        }
        for f in ["net/host/x", "a/f", "far/b/g"] {
            std::fs::write(top.join(f), b"x").unwrap();
        }
        symlink("../net", top.join("a/up")).unwrap();
        symlink(top.join("net/host"), top.join("a/abs")).unwrap();
        symlink(top.join("far/b"), top.join("a/far")).unwrap();
        symlink("loop", top.join("a/loop")).unwrap();
        let mut r = Resolver::new(vec![top.join("net")]);
        for p in [
            "net/host/x",
            "net/host",
            "a/../net/host/x",
            "a/b/../../net/host/x",
            "a/up/host/x",
            "a/abs/x",
            "a/abs",
            // The system's `..`: from where the link leads, not from where it is.
            "a/far/../../net/host/x",
            "a/loop",
            "a/none",
            "a/f/x",
        ] {
            assert_eq!(r.resolve(&top.join(p)), None, "{p}");
        }
        for (p, at) in [
            ("a/f", "a/f"),
            ("a/../a/f", "a/f"),
            ("a/far/g", "far/b/g"),
            ("a/far/..", "far"),
            ("net", "net"),
            ("a/up", "net"),
        ] {
            assert_eq!(r.resolve(&top.join(p)), Some(top.join(at)), "{p}");
        }
        assert_eq!(r.resolve(Path::new("/")), Some("/".into()));
        assert_eq!(r.resolve(Path::new("a/f")), None);
        std::fs::remove_dir_all(&top).unwrap();
    }
}
