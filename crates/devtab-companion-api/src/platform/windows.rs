//! Windows: the state in `%LOCALAPPDATA%\DevTab.Dev` (`AppData\Local` under the home folder, which is where Windows
//! puts it for every account), the supervisor's task in the Task Scheduler (its definition written next to the state
//! and registered by `schtasks`), browsers' Native Messaging hosts named in the registry
//! (`HKCU\Software\<browser>\NativeMessagingHosts\<name>`, whose default value is the manifest's path).

/// The companion's state folder, relative to the home folder (`%USERPROFILE%`).
pub const STATE_IN_HOME: &str = r"AppData\Local\DevTab.Dev";
/// Where the supervisor's task definition goes, relative to the home folder: the Task Scheduler keeps its own copy;
/// this one is what `devtab init` showed and registered.
pub const AGENT_DIR_IN_HOME: &str = r"AppData\Local\DevTab.Dev\agent";
/// The program that registers the task and asks the Task Scheduler to start the supervisor. Windows is assumed on
/// `C:` (the default of every installation); a system elsewhere is named by `%SystemRoot%`, which the programs
/// read first.
pub const SERVICE_MANAGER: &str = r"C:\Windows\System32\schtasks.exe";
/// The Task Scheduler's folder of the companion's tasks.
pub const TASK_FOLDER: &str = r"\DevTab.Dev";
/// The service manager as the person reads it, and its program's name.
pub const SERVICE_MANAGER_NAME: &str = "Task Scheduler";
pub const SERVICE_TOOL: &str = "schtasks";
/// What the service manager calls the supervisor's registration.
pub const AGENT_KIND: &str = "scheduled task";

/// The file name of an agent `label`'s task definition, inside [`AGENT_DIR_IN_HOME`].
pub fn agent_file_name(label: &str) -> String {
    format!("{label}.xml")
}

/// The task's name in the Task Scheduler: `\DevTab.Dev\<label>`.
pub fn task_name(label: &str) -> String {
    format!(r"{TASK_FOLDER}\{label}")
}

/// The commands (arguments of [`SERVICE_MANAGER`]) for `action` on the task of the agent `label` whose definition
/// is the file `file`, in order. Windows has no user id here: the task belongs to the person who registers it.
pub fn service_commands(
    action: super::ServiceAction,
    label: &str,
    _uid: u32,
    file: &str,
) -> Vec<Vec<String>> {
    use super::ServiceAction as A;
    let task = task_name(label);
    let one = |args: &[&str]| {
        args.iter()
            .map(|a| (*a).to_owned())
            .collect::<Vec<String>>()
    };
    match action {
        A::Loaded => vec![one(&["/query", "/tn", &task])],
        A::Load => vec![
            one(&["/create", "/tn", &task, "/xml", file, "/f"]),
            one(&["/run", "/tn", &task]),
        ],
        A::Start => vec![one(&["/run", "/tn", &task])],
        A::Restart => vec![one(&["/end", "/tn", &task]), one(&["/run", "/tn", &task])],
        // Deleting a task leaves its running program running (`devtab menubar off` left the icon in the
        // notification area): it is ended first, as launchd's `bootout` and systemd's `disable --now` stop theirs.
        // `/end` succeeds when nothing runs.
        A::Unload => vec![
            one(&["/end", "/tn", &task]),
            one(&["/delete", "/tn", &task, "/f"]),
        ],
    }
}

/// The commands to run after a task's definition was written while the task is registered: none, the Task Scheduler
/// takes the definition when the task is registered (one of another build is registered again: `devtab init`).
pub fn reload_commands() -> Vec<Vec<String>> {
    Vec::new()
}

/// The canonical form of a path (every link resolved, absolute), as `C:\…` whenever Windows can name it so: the
/// standard library gives `\\?\C:\…`, which no path under the home folder (`USERPROFILE`) starts with.
pub fn canonicalize(path: impl AsRef<std::path::Path>) -> std::io::Result<std::path::PathBuf> {
    dunce::canonicalize(path)
}

/// `options` that create a file: Windows has no permission bits, and a new file takes the access list of its folder
/// (the state folder's lets only its user in once the supervisor started); `mode` is not used.
pub fn with_mode(options: &mut std::fs::OpenOptions, _mode: u32) -> &mut std::fs::OpenOptions {
    options
}

/// Creates `dir` and its parents (they take their parent's access list; `mode` is not used).
pub fn create_dirs_with_mode(dir: &std::path::Path, _mode: u32) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

/// Gives the file at `path` the permission bits `mode`: on Windows only "read-only" (no write bit for the owner).
pub fn set_mode(path: &std::path::Path, mode: u32) -> std::io::Result<()> {
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_readonly(mode & 0o200 == 0);
    std::fs::set_permissions(path, permissions)
}

/// The permission bits of a file as far as Windows has them: 0o400 for a read-only file, else 0o600 — the rest of
/// what 0600 says (nobody else may open it) is the access list of the folder, which `devtab doctor` checks through
/// the supervisor (the state folder).
pub fn mode_bits(meta: &std::fs::Metadata) -> u32 {
    if meta.permissions().readonly() {
        0o400
    } else {
        0o600
    }
}

/// The file name of the program `name`: `devtabd` is `devtabd.exe`.
pub fn exe_name(name: &str) -> String {
    format!("{name}{EXE_SUFFIX}")
}

/// Whether `meta` (followed, of `path`) is a file Windows runs: a regular file whose extension is one of `PATHEXT`.
pub fn is_executable(path: &std::path::Path, meta: &std::fs::Metadata) -> bool {
    let Some(ext) = path.extension().and_then(std::ffi::OsStr::to_str) else {
        return false;
    };
    let list = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned());
    meta.is_file()
        && list
            .split(';')
            .filter_map(|e| e.strip_prefix('.'))
            .any(|e| e.eq_ignore_ascii_case(ext))
}

/// The user id of the owner of the home folder: Windows has none (`0`, as `devtabd`'s `sys::uid`).
pub fn user_id(_home: &std::path::Path) -> Option<u32> {
    Some(0)
}
/// The folder holding the browsers' data folders, relative to the home folder.
pub const BROWSER_PROFILES_IN_HOME: &str = r"AppData\Local";
/// Browsers and their data folders inside [`BROWSER_PROFILES_IN_HOME`]: a browser counts as installed for this
/// person when its data folder exists.
pub const BROWSERS: &[(&str, &str)] = &[
    ("Google Chrome", r"Google\Chrome\User Data"),
    ("Google Chrome Beta", r"Google\Chrome Beta\User Data"),
    ("Google Chrome Canary", r"Google\Chrome SxS\User Data"),
    ("Chromium", r"Chromium\User Data"),
    ("Brave", r"BraveSoftware\Brave-Browser\User Data"),
    ("Microsoft Edge", r"Microsoft\Edge\User Data"),
];
/// Browsers in a sandbox that cannot start a Native Messaging host (Linux: Snap, Flatpak): none here.
pub const SANDBOXED_BROWSERS: &[(&str, &str)] = &[];
/// Where each browser of [`BROWSERS`] looks for host manifests: a key under `HKEY_CURRENT_USER\Software`, whose
/// subkey named after the host holds the manifest's path. Chrome's three channels share Google's key.
pub const NATIVE_HOSTS_IN_REGISTRY: &[(&str, &str)] = &[
    (
        "Google Chrome",
        r"Software\Google\Chrome\NativeMessagingHosts",
    ),
    (
        "Google Chrome Beta",
        r"Software\Google\Chrome\NativeMessagingHosts",
    ),
    (
        "Google Chrome Canary",
        r"Software\Google\Chrome\NativeMessagingHosts",
    ),
    ("Chromium", r"Software\Chromium\NativeMessagingHosts"),
    (
        "Brave",
        r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts",
    ),
    (
        "Microsoft Edge",
        r"Software\Microsoft\Edge\NativeMessagingHosts",
    ),
];
/// The folder that holds the host manifest on this system: the state folder's own (the registry names the file, so
/// it is not inside a browser's profile).
pub const NATIVE_HOSTS_DIR: &str = "NativeMessagingHosts";
/// Firefox's folders of profiles, relative to the home folder: Firefox counts as installed for this person when one
/// exists. Not one of [`BROWSERS`]: Firefox's manifest has a form of its own.
pub const FIREFOX_DATA_IN_HOME: &[&str] = &[r"AppData\Roaming\Mozilla\Firefox"];
/// The folder of the manifest for Firefox, relative to the state folder: beside the other browsers' manifest, whose
/// file has the same name.
pub const FIREFOX_HOSTS_IN_HOME: &str = r"NativeMessagingHosts\firefox";
/// The key of the person's registry whose subkeys name the host manifests to Firefox.
pub const FIREFOX_HOSTS_IN_REGISTRY: &str = r"Software\Mozilla\NativeMessagingHosts";
/// The menu bar program relative to the folder of the companion's binaries: on Windows its icon is in the
/// notification area, and the program is started by its own task of the Task Scheduler.
pub const MENU_BAR_IN_BIN: &str = "devtab-menubar.exe";
/// Where the menu bar program's icon is, as the person reads it.
pub const MENU_BAR_PLACE: &str = "notification area";
/// Folders the system guards from a program in the background: none by default on Windows (Controlled folder
/// access, when the person turns it on, guards Documents, Pictures and the Desktop from programs it does not know,
/// and asks in its own notification, which the companion cannot tell beforehand).
pub const SYSTEM_GUARDED_IN_HOME: &[(&str, &str)] = &[];
/// Absolute folders the system guards the same way: none.
pub const SYSTEM_GUARDED: &[(&str, &str)] = &[];

/// What stands for a browser's application where macOS has a bundle identifier: Windows has none, so it is the
/// executable's file name (what a helper lets bring a window forward).
pub fn browser_bundle_id(kind: crate::admin::BrowserKind) -> &'static str {
    use crate::admin::BrowserKind;
    match kind {
        BrowserKind::Chrome | BrowserKind::Chromium => "chrome.exe",
        BrowserKind::Edge => "msedge.exe",
        BrowserKind::Brave => "brave.exe",
        BrowserKind::Vivaldi => "vivaldi.exe",
        BrowserKind::Firefox => "firefox.exe",
    }
}

/// Who keeps a browser's data folder closed to the companion, as a sentence names it at its start.
pub const DATA_CLOSED_BY: &str = "The system";

/// The file manager and its menu of "Open With", as the companion's sentences name them.
pub const FILE_MANAGER: &str = "Explorer";
pub const OPEN_WITH_MENU: &str = "Explorer's Open With";
/// The suffix of an executable's file name.
pub const EXE_SUFFIX: &str = ".exe";
/// The variables that name the home folder, in order: `HOME` first (the tests and the development passes move it),
/// then `USERPROFILE`, which Windows sets for every process of a signed-in person.
pub const HOME_VARIABLES: &[&str] = &["HOME", "USERPROFILE"];

/// The names Windows keeps for devices in every folder, with or without an extension (`NUL`, `nul.txt`): a file of
/// such a name is the device, not a file.
const RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "COM1", "COM2", "COM3", "COM4", "COM5",
    "COM6", "COM7", "COM8", "COM9", "COM¹", "COM²", "COM³", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5",
    "LPT6", "LPT7", "LPT8", "LPT9", "LPT¹", "LPT²", "LPT³",
];

/// Whether `segment` names a device whatever folder it is in.
pub fn reserved_name(segment: &str) -> bool {
    let stem = segment
        .split('.')
        .next()
        .unwrap_or(segment)
        .trim_end_matches(' ');
    RESERVED_NAMES.iter().any(|r| stem.eq_ignore_ascii_case(r))
}

/// The length of the root of an absolute path: `X:\` (or `X:/`) of a drive, or `\\server\share\` of a network
/// share; `None` for anything else.
fn root_len(path: &str) -> Option<usize> {
    let b = path.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') {
        return Some(3);
    }
    let rest = path.strip_prefix(r"\\")?;
    let mut parts = rest.splitn(3, ['\\', '/']);
    let server = parts
        .next()
        .filter(|s| !s.is_empty() && *s != "?" && *s != ".")?;
    let share = parts.next().filter(|s| !s.is_empty())?;
    parts.next()?;
    Some(2 + server.len() + 1 + share.len() + 1)
}

/// Whether `path` has the shape of an absolute path of this system that names a file and nothing else: a drive's
/// `X:\…` or a network share's `\\server\share\…` (opened read-only, as every volume that is not local); never the
/// device namespaces `\\?\` and `\\.\`, a relative or drive-relative path (`C:file`, `\file`), a segment that names
/// a device (`NUL`, `com1.txt`), one that ends in a dot or a space (Windows drops them, so two names would be one
/// file) or a `:` after the drive (an alternate data stream of a file).
pub fn check_absolute(path: &str) -> Result<(), &'static str> {
    if path.starts_with(r"\\?\") || path.starts_with(r"\\.\") || path.starts_with("//") {
        return Err("a path of the device namespace (\\\\?\\ or \\\\.\\) is not opened");
    }
    let Some(root) = root_len(path) else {
        return Err("the path is not absolute; give the file's full path, with its drive letter");
    };
    for segment in path[root..].split(['\\', '/']) {
        if segment.contains(':') {
            return Err(
                "the path names a stream of a file (a `:` after the drive); it is not opened",
            );
        }
        if reserved_name(segment) {
            return Err("the path names a device of Windows (CON, NUL, COM1…), not a file");
        }
        if segment.ends_with('.') && segment != "." && segment != ".." || segment.ends_with(' ') {
            return Err(
                "a name in the path ends with a dot or a space, which Windows drops; give the file's own name",
            );
        }
    }
    Ok(())
}

/// The path a `file:` address or a link names, from its decoded path part: `/C:/work/x` is `C:\work\x`; any
/// other text is left as it is (and then refused as not absolute).
pub fn path_of_url_path(decoded: String) -> String {
    let b = decoded.as_bytes();
    if b.len() >= 4 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' && b[3] == b'/' {
        decoded[1..].replace('/', "\\")
    } else {
        decoded
    }
}

/// The path part of a link for an absolute path: `C:\work\x` is `/C:/work/x`, the inverse of
/// [`path_of_url_path`].
pub fn url_path_of(path: &str) -> std::borrow::Cow<'_, str> {
    let b = path.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') {
        std::borrow::Cow::Owned(format!("/{}", path.replace('\\', "/")))
    } else {
        std::borrow::Cow::Borrowed(path)
    }
}

/// The segments of an absolute path that passed [`check_absolute`], after its root.
pub fn path_segments(path: &str) -> impl Iterator<Item = &str> {
    path[root_len(path).unwrap_or(0)..].split(['\\', '/'])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taking_a_task_back_ends_its_program_before_the_task_is_deleted() {
        let commands = service_commands(
            super::super::ServiceAction::Unload,
            "dev.devtab.menubar",
            0,
            "",
        );
        assert_eq!(
            commands,
            [
                vec!["/end", "/tn", r"\DevTab.Dev\dev.devtab.menubar"],
                vec!["/delete", "/tn", r"\DevTab.Dev\dev.devtab.menubar", "/f"],
            ]
        );
    }

    #[test]
    fn absolute_paths_of_windows_and_its_hostile_shapes() {
        for good in [
            r"C:\h\a\notes\todo.md",
            "c:/work/a/b.txt",
            r"\\server\share\dir\f.txt",
            r"D:\it's (quoted).txt",
        ] {
            assert_eq!(check_absolute(good), Ok(()), "{good}");
        }
        for bad in [
            r"\\?\C:\Windows\x",
            r"\\.\PhysicalDrive0",
            r"\\server\share",
            r"C:relative.txt",
            r"\no-drive\f.txt",
            "relative/f.txt",
            "/unix/style",
            r"C:\dir\NUL",
            r"C:\dir\nul.txt",
            r"C:\dir\COM1.log",
            r"C:\dir\con \x",
            r"C:\dir\f.txt:secret",
            r"C:\dir\f.txt.",
            r"C:\dir\f.txt ",
        ] {
            assert!(check_absolute(bad).is_err(), "{bad}");
        }
        assert!(!reserved_name("console.txt"));
        assert!(reserved_name("Lpt3.tar.gz"));
    }

    #[test]
    fn a_url_path_with_a_drive_becomes_a_windows_path() {
        assert_eq!(
            path_of_url_path("/C:/h/a b/x.txt".into()),
            r"C:\h\a b\x.txt"
        );
        assert_eq!(
            path_of_url_path("/server/share/x".into()),
            "/server/share/x"
        );
        assert_eq!(
            path_segments(r"C:\a\..\b").collect::<Vec<_>>(),
            vec!["a", "..", "b"]
        );
    }
}
