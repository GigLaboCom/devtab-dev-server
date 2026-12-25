//! Everything the supervisor needs from the operating system, behind one boundary. The companion is built for macOS
//! Linux and Windows: the rest of the supervisor uses only the names this module exports, and each system has one
//! implementation file — `macos.rs`, `linux.rs` and `windows.rs`; what every unix answers the same way (the standard
//! library's unix extensions) is in `unix.rs`. The implementations are the supervisor's only
//! module with `unsafe` code; the sweep of descriptors it makes in a child before exec is the crate `devtab-fds`'s,
//! which `devtab-git` (the server's git) shares.
//!
//! The interface:
//!
//! | Name | What it answers or does |
//! |---|---|
//! | `PLATFORM` | the system's name in `welcome.platform` |
//! | `PeerCred`, `AuditToken`, `peer_cred` | who is on the other end of a unix socket (user, process, audit token) |
//! | `sandboxed`, `sandbox_detection_available` | whether that process runs in a sandbox, if the system can tell |
//! | `process_path`, `process_cwd`, `has_controlling_tty` | a process's executable, current folder, terminal |
//! | `user_shell` | the person's login shell from the user database |
//! | `SYSTEM_BASH_WITHOUT_ENV` | the system's own bash when it reads no `ENV` in an interactive shell, not even in POSIX mode (macOS's `/bin/bash`, Apple's bash 3.2) |
//! | `new_process_group`, `new_session`, `term_group`, `kill_group`, `group_alive` | the process group of a child the supervisor starts: made at spawn (or a session of its own, without a terminal), stopped (SIGTERM, then SIGKILL), gone or not |
//! | `hangup_group`, `kill_process` (unix) | SIGHUP to a terminal session's process group (its terminal hung up); SIGKILL to its program alone |
//! | `has_child_processes` (Windows) | whether a terminal session's shell runs another program: Windows has no foreground process group |
//! | `pass_only_standard_descriptors` | a child the supervisor starts gets descriptors 0–2 and nothing else, whatever another thread is opening (`new_process_group` and `new_session` include it) |
//! | `is_local_volume`, `case_sensitive`, `free_bytes` | about the volume of a path |
//! | `drive_device` (Windows) | what a drive letter stands for, without asking the drive |
//! | `open_read_nofollow` | opens a file for reading without following a symlink in its last component |
//! | `create_new_nofollow` | creates a new file, never over an existing entry nor through a symlink |
//! | `set_umask`, `close_inherited_on_exec`, `uid`, `thread_count`, `replace_environment`, `SYSTEM_VARIABLES` | the process itself (the environment is replaced once, at start, while the process has one thread; the system's own variables stay) |
//! | `folders` | the system's folders that never hold a project or a trusted folder; the default `PATH` and git of the companion's own git; the secret places and the files that run by themselves, for open files |
//! | [`Trash`], [`trash`] | moving a file to the person's Trash (the Recycle Bin on Windows; none yet on macOS and Linux: see [`trash`]) |
//! | `browsers` | where the Chromium browsers keep their data folders and executables, their bundle identifiers, how their profile folders are found |
//! | [`profile_folders`], [`listing_refused`] | a data folder's profile folders, by its listing or by name only ([`ProfileSearch`]); whether the system refuses the listing |
//! | `launch`, `notify`, `take_notifications`, `recorded_notifications` | starting a browser (on macOS one that is not running is started through Launch Services); telling the person (on macOS through the menu bar program's bundle, which takes the messages with `menu-bar`) |
//! | `reveal`, `open_address`, `open_file`, [`Opener`], [`SystemOpener`], [`Unavailable`] | what the person clicked in a terminal's output: a path shown in the system's file manager, an address opened in the system's default browser, a file handed to the system's default program for its type — never through a shell; tests set a recording [`Opener`] |
//! | `integration`, [`Registrar`] | the system's entries ("Open With", links): the helpers' items, where `devtab integrate on` puts them, the registrar that tells the system about them and lists who else claims the companion's scheme |
//! | `UnixListener`, `UnixStream`, `bind_socket`, `is_socket`, `end_refused` | the local sockets: the system's unix sockets (on Windows those of Windows 10 1803 and later), a listener made private and not inherited, whether an entry is one, the end of a connection refused before its request was read |
//! | `spawn` | starts a child set up by `new_process_group` or `new_session` (on Windows its job object is made here) |
//! | `MetadataExt`, `file_id`, `file_id_of`, `runs_as_hook`, `TEMP_VARIABLES`, `DEFAULT_TEMP`, `mtime_parts`, `writable_by_me`, `keep_permissions`, `set_mode`, `mode_of`, `is_executable`, `executable_name` | about one file: its identity (volume, number), when it changed, whether the person may write it, its permission bits, whether it runs |
//! | `make_private_dir`, `make_private_file`, `privacy_mode`, `open_private`, `create_dir_with_mode` | files and folders only this user may open (0700 / 0600; on Windows a private access list the state folder's files inherit) |
//! | `started_by_service_manager`, `random_bytes`, `symlink_file`, `symlink_dir` | whether the service manager started the supervisor; the system's random bytes; symlinks for tests and fixtures |
//! | `persons_environment` (Linux only) | the environment of what the companion starts for the person: the kept one with what `systemd --user` has now over it |
//! | `note_stopped`, `stays_stopped` | a stop the person asked for, which the service manager must not undo (on Windows the task's repetition; launchd and systemd do not start a clean exit again) |
//! | `attach_console`, `stderr_to_log` (Windows only) | where the supervisor's own output goes: it is a program of the Windows subsystem, with no console window; a terminal's console when started from one, else its stderr into `logs\devtabd.stderr.log` |
//! | `awake_ms` | a clock of the time the machine is awake, which stands still while it sleeps (a session without a view, a page's lease) |

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
compile_error!(
    "the companion has a system implementation for macOS, Linux and Windows only: add one in crates/devtabd/src/sys/ for this system"
);

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
use linux as imp;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as imp;

#[cfg(target_os = "windows")]
mod mailbox;
#[cfg(target_os = "linux")]
pub use linux::{persons_environment, started_by_service_manager};
#[cfg(target_os = "windows")]
pub use windows::{attach_console, started_by_service_manager, stderr_to_log};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as each;
#[cfg(target_os = "windows")]
use windows as each;

pub use each::{
    DEFAULT_TEMP, MetadataExt, PATH_SEPARATOR, TEMP_VARIABLES, UnixListener, UnixStream,
    bind_socket, create_dir_with_mode, end_refused, executable_name, file_id, file_id_of,
    is_executable, is_socket, keep_permissions, make_private_dir, make_private_file, mode_of,
    mtime_parts, note_stopped, open_private, owner_uid, privacy_mode, random_bytes, runs_as_hook,
    set_mode, spawn, stays_stopped, symlink_dir, symlink_file, writable_by_me,
};
#[cfg(target_os = "macos")]
use macos as imp;

pub use imp::{
    AuditToken, PLATFORM, PeerCred, SYSTEM_BASH_WITHOUT_ENV, SYSTEM_VARIABLES, browsers,
    case_sensitive, close_inherited_on_exec, create_new_nofollow, folders, free_bytes, group_alive,
    hangup_group, has_controlling_tty, integration, is_local_volume, kill_group, launch,
    new_process_group, new_session, notify, open_read_nofollow, pass_only_standard_descriptors,
    peer_cred, process_cwd, process_path, recorded_notifications, replace_environment,
    sandbox_detection_available, sandboxed, set_umask, take_notifications, term_group,
    thread_count, uid, user_shell,
};
pub use imp::{open_address, open_file, reveal};

pub use each::awake_ms;
#[cfg(test)]
pub use imp::inheritable_pipe;
#[cfg(unix)]
pub use imp::kill_process;
#[cfg(all(test, target_os = "windows"))]
pub use imp::{WatchedProcess, child_processes};
#[cfg(target_os = "windows")]
pub use imp::{drive_device, has_child_processes};

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// At most this many profile folders are taken from one data folder's listing, and the numbered names looked up
/// one by one go up to `Profile 100` (a browser numbers its profiles in the order they were made and never reuses a
/// number, so a person who made and removed many may have a higher one: `devtab browser set --profile` names it).
pub const MAX_PROFILES: usize = 100;

/// How the supervisor finds a browser's profile folders, by system (`browsers::PROFILE_SEARCH`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileSearch {
    /// The data folder's listing (Linux, Windows); the browser's `Local State` and the extension's own settings
    /// folder may be read too. A listing the system refuses is looked into as [`ProfileSearch::ByName`].
    List,
    /// Only `lstat` of the names a browser gives its profile folders — `Default`, `Profile 1` to `Profile 100` —
    /// and of what the folder must hold; nothing is listed and nothing is read (macOS: since macOS 27 another
    /// program may neither list nor read a browser's data folder, only look up an exact path in it; D68).
    ByName,
}

/// The profile folders found in one data folder, and whether they were looked up by name only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileFolders {
    pub folders: Vec<String>,
    pub by_name: bool,
}

/// The profile folders of a Chromium browser's data folder: its folders (not symlinks) that hold a `Preferences`
/// file, named in UTF-8, without the browser's own `System Profile` and `Guest Profile`; `Default` first, then
/// `Profile N` by number, then the others by name. Only `lstat` and, with [`ProfileSearch::List`], the folder's
/// listing; nothing is read.
pub fn profile_folders(data: &Path, search: ProfileSearch) -> ProfileFolders {
    if search == ProfileSearch::List {
        match std::fs::read_dir(data) {
            Ok(entries) => {
                return ProfileFolders {
                    folders: listed(data, entries),
                    by_name: false,
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
            Err(_) => return ProfileFolders::default(),
        }
    }
    ProfileFolders {
        folders: std::iter::once("Default".to_owned())
            .chain((1..=MAX_PROFILES).map(|n| format!("Profile {n}")))
            .filter(|name| is_profile(data, name))
            .collect(),
        by_name: true,
    }
}

/// Whether the system refuses to list a data folder that is there (macOS 27 and later keeps the protected browsers'
/// data closed to other programs). Only `devtab doctor` and `devtab browser detect` ask, to tell "closed" from "no
/// profile"; what the listing would hold is never used.
pub fn listing_refused(data: &Path) -> bool {
    matches!(std::fs::read_dir(data), Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied)
}

fn is_profile(data: &Path, name: &str) -> bool {
    std::fs::symlink_metadata(data.join(name)).is_ok_and(|m| m.file_type().is_dir())
        && std::fs::symlink_metadata(data.join(name).join("Preferences"))
            .is_ok_and(|m| m.file_type().is_file())
}

fn listed(data: &Path, entries: std::fs::ReadDir) -> Vec<String> {
    let mut found: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| !matches!(name.as_str(), "System Profile" | "Guest Profile"))
        .filter(|name| is_profile(data, name))
        .take(MAX_PROFILES)
        .collect();
    let rank = |name: &str| -> (u8, u64, String) {
        if name == "Default" {
            (0, 0, String::new())
        } else if let Some(n) = name
            .strip_prefix("Profile ")
            .and_then(|n| n.parse::<u64>().ok())
        {
            (1, n, String::new())
        } else {
            (2, 0, name.to_owned())
        }
    };
    found.sort_by_key(|n| rank(n));
    found
}

/// Tells the system about an item of one of its entries, forgets it, and says whether it knows it: on macOS the
/// helper's application bundle and Launch Services; on Linux a `.desktop` file and the desktop database, on Windows
/// the registry's classes — later, as new implementations. The real one only in a release build
/// (`crate::integration`); tests and development passes use a scripted one.
pub trait Registrar: Send + Sync {
    fn register(&self, item: &Path) -> std::io::Result<()>;
    fn unregister(&self, item: &Path) -> std::io::Result<()>;
    /// `None` when it cannot tell.
    fn known(&self, item: &Path) -> Option<bool>;
    /// Every application the system lists for a URL scheme, as the system names it (macOS: bundle identifiers;
    /// Linux: desktop file ids; Windows: the command lines of the person's and the machine's registration); `None`
    /// when it cannot tell (the default).
    fn scheme_handlers(&self, _scheme: &str) -> Option<Vec<String>> {
        None
    }
    /// Whether `handler`, one of [`Registrar::scheme_handlers`], is the companion's own registration: the item `item`,
    /// which declares `id`. By default the name is the identifier (macOS's bundle identifier); Linux names a handler
    /// by its desktop file id, so there it is the id of the entry inside `item`; Windows names it by its command
    /// line, so there it is the helper of `item` that the command starts.
    fn is_own_handler(&self, handler: &str, _item: &Path, id: &str) -> bool {
        handler.eq_ignore_ascii_case(id)
    }
}

/// Why a file was not moved to the Trash. Nothing was deleted in any of these cases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrashError {
    /// The system has no Trash for this file (another volume, no session, no permission).
    Unavailable,
    /// The file changed or vanished while it was being moved.
    Gone,
}

/// Moves one file or folder to the person's Trash, or fails without deleting anything (S9). The supervisor never
/// deletes in any other way: `fs_delete` of the server, which deletes for good when its Trash fails, is not in the
/// command enum.
pub trait Trash: Send + Sync {
    fn trash(&self, path: &Path) -> Result<(), TrashError>;
}

/// The system's Trash, when the companion has one: on Windows the Recycle Bin (`sys/windows/recycle.rs`). None on
/// macOS — whether a background agent can use its Trash (`NSFileManager trashItemAtURL`) is an open probe (Д8) — and
/// on Linux in this version: there `file.delete` answers `trash-unavailable` and is not announced in
/// `welcome.methods`. Only a release build uses the system's Trash, as only it uses the system's registrar
/// (`crate::integration`): no test and no development pass moves a person's files to it (tests set a scripted one,
/// `Supervisor::set_trash`; the Recycle Bin's own tests call it directly).
pub fn trash() -> Option<Arc<dyn Trash>> {
    if cfg!(debug_assertions) {
        return None;
    }
    imp::trash()
}

/// Why the system's file manager, default browser or default program was not started for what the person clicked
/// in a terminal's output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// Nothing to start it with: on Linux no `xdg-open` in `/usr/bin` or `/usr/local/bin`, or no graphical session
    /// (neither `DISPLAY` nor `WAYLAND_DISPLAY` in the environment `devtabd` was started with, nor in the one that
    /// `systemd --user` has now when it started it).
    NoOpener,
    /// The system has no program for the file's type (Windows: `SE_ERR_NOASSOC`; Linux: `xdg-open` exits 3, "no
    /// method available").
    NoAssociation,
    /// It did not start, or said it failed.
    Failed,
}

/// What the person clicked in a terminal's output, handed to the system (step 21): a path shown in its file manager
/// ([`reveal`]), an address opened in its default browser ([`open_address`]), a file opened with its default program
/// for the file's type ([`open_file`] — what runs is the system's choice). The paths are canonical and absolute and
/// the address is checked before any of these is called; each is one argument of a known program, never a shell's
/// command line. The supervisor's is [`SystemOpener`]; a test sets a recording one (`Supervisor::set_opener`), so
/// that nothing is ever opened on the machine.
pub trait Opener: Send + Sync {
    fn reveal(&self, path: &Path) -> Result<(), Unavailable>;
    fn open_address(&self, url: &str) -> Result<(), Unavailable>;
    fn open_file(&self, path: &Path) -> Result<(), Unavailable>;
    /// Whether [`Opener::bring_forward`] does anything on this system.
    fn brings_forward(&self) -> bool;
    /// Brings the window of the browser that started the relay `relay` (its process id) before the other programs'
    /// ones, where the browser itself is refused that (Windows); true when it is there.
    fn bring_forward(&self, relay: i32) -> bool;
}

/// The system's file manager, default browser and default program ([`reveal`], [`open_address`], [`open_file`]).
pub struct SystemOpener;

impl Opener for SystemOpener {
    fn reveal(&self, path: &Path) -> Result<(), Unavailable> {
        reveal(path)
    }

    fn open_address(&self, url: &str) -> Result<(), Unavailable> {
        open_address(url)
    }

    fn open_file(&self, path: &Path) -> Result<(), Unavailable> {
        open_file(path)
    }

    fn brings_forward(&self) -> bool {
        cfg!(windows)
    }

    #[cfg(windows)]
    fn bring_forward(&self, relay: i32) -> bool {
        u32::try_from(relay).is_ok_and(windows::foreground::bring_forward)
    }

    #[cfg(not(windows))]
    fn bring_forward(&self, _relay: i32) -> bool {
        false
    }
}

/// The stand-in a debug build starts instead of the system's program (`DEVTAB_REVEALER`, `DEVTAB_URL_OPENER`,
/// `DEVTAB_FILE_OPENER`; Linux: `DEVTAB_SYSTEMD_RUN`, `DEVTAB_BUSCTL`), when `variable` names an absolute path: the end-to-end tests and the development passes
/// open nothing on the machine. A release build never reads them.
pub(crate) fn stand_in(variable: &str) -> Option<PathBuf> {
    if !cfg!(debug_assertions) {
        return None;
    }
    crate::env::inherited::var_os(variable)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

/// The first of `folders` holding a file `name` (Linux: `xdg-open` in `/usr/bin` or `/usr/local/bin`, as a
/// browser's start command is looked for).
#[cfg(any(target_os = "linux", test))]
pub(crate) fn find_program(name: &str, folders: &[PathBuf]) -> Option<PathBuf> {
    folders
        .iter()
        .map(|f| f.join(name))
        .find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file()))
}

/// Whether an environment has a graphical session to show a window in (Linux: `DISPLAY` or `WAYLAND_DISPLAY`, not
/// empty).
#[cfg(any(target_os = "linux", test))]
pub(crate) fn graphical_session(vars: &[(std::ffi::OsString, std::ffi::OsString)]) -> bool {
    vars.iter()
        .any(|(k, v)| (k == "DISPLAY" || k == "WAYLAND_DISPLAY") && !v.is_empty())
}

/// What the value `ShellExecuteW` returns means (Windows): above 32 the program started; `SE_ERR_NOASSOC` (31): no
/// program for the file's type; anything else: it failed.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn shell_execute_outcome(code: usize) -> Result<(), Unavailable> {
    const SE_ERR_NOASSOC: usize = 31;
    match code {
        c if c > 32 => Ok(()),
        SE_ERR_NOASSOC => Err(Unavailable::NoAssociation),
        _ => Err(Unavailable::Failed),
    }
}

#[cfg(test)]
mod opener_tests {
    use super::*;

    #[test]
    fn xdg_open_is_looked_for_in_the_folders_given_only() {
        let dir = std::env::temp_dir().join(format!("devtabd-find-{}", std::process::id()));
        let (empty, with) = (dir.join("empty"), dir.join("with"));
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::create_dir_all(with.join("xdg-open-folder")).unwrap();
        // A folder of that name is not the program.
        std::fs::create_dir_all(empty.join("xdg-open")).unwrap();
        assert_eq!(find_program("xdg-open", std::slice::from_ref(&empty)), None);
        assert_eq!(find_program("xdg-open", &[]), None);
        std::fs::write(with.join("xdg-open"), "").unwrap();
        assert_eq!(
            find_program("xdg-open", &[empty.clone(), with.clone()]),
            Some(with.join("xdg-open"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_graphical_session_is_display_or_wayland_display() {
        let vars = |pairs: &[(&str, &str)]| -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
            pairs
                .iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect()
        };
        assert!(graphical_session(&vars(&[("DISPLAY", ":0")])));
        assert!(graphical_session(&vars(&[(
            "WAYLAND_DISPLAY",
            "wayland-0"
        )])));
        assert!(!graphical_session(&vars(&[("DISPLAY", "")])));
        assert!(!graphical_session(&vars(&[("HOME", "/h")])));
    }

    #[test]
    fn shell_execute_codes() {
        assert_eq!(shell_execute_outcome(42), Ok(()));
        assert_eq!(shell_execute_outcome(33), Ok(()));
        assert_eq!(shell_execute_outcome(31), Err(Unavailable::NoAssociation));
        for failed in [0, 2, 3, 5, 8, 26, 27, 28, 29, 30, 32] {
            assert_eq!(
                shell_execute_outcome(failed),
                Err(Unavailable::Failed),
                "{failed}"
            );
        }
    }
}
