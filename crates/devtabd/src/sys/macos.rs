//! The macOS implementation of the system boundary (`sys/mod.rs` names the interface), and the only module of the
//! companion with `unsafe` code: thin, audited calls into the C library that the standard library does not offer.
//! Each function checks its arguments and the call's result; nothing here keeps raw pointers past the call.
//!
//! - peer credentials of a unix socket: `getsockopt(SOL_LOCAL, LOCAL_PEERCRED | LOCAL_PEERPID | LOCAL_PEERTOKEN)`
//!   (public API, `<sys/un.h>`);
//! - whether the peer is sandboxed: `sandbox_check_by_audit_token`, an exported symbol of `libsystem_sandbox`
//!   **without a public header** (private API), looked up with `dlsym` so that its absence is a known state, not
//!   a crash;
//! - a process's executable path: `proc_pidpath` (`<libproc.h>`);
//! - a process's current folder and whether it has a controlling terminal: `proc_pidinfo` with
//!   `PROC_PIDVNODEPATHINFO` / `PROC_PIDTBSDINFO` (`<libproc.h>`) — the `devtab` on the other end of `admin.sock`
//!   is judged by what the system says, not by what it claims;
//! - the person's login shell from the user database: `getpwuid_r`;
//! - process groups of the children it starts (the login shell, git and the hooks git runs): a new group at spawn
//!   (`setpgid` through the standard library), `kill(-pgid, SIGTERM | SIGKILL)`, `kill(-pgid, 0)` to see whether
//!   one is gone;
//! - whether a volume is local and case-sensitive, and its free space: `statfs`, `pathconf(_PC_CASE_SENSITIVE)`;
//! - the process's file creation mask: `umask`;
//! - close-on-exec for descriptors the process inherited; for every descriptor above 2 in a child it starts, between
//!   fork and exec (`pre_exec`), so that no child gets one another thread was just making (S19) — the `fcntl` and
//!   `proc_pidinfo(PROC_PIDLISTFDS)` of that sweep are in the crate `devtab-fds`, shared with `devtab-git`;
//! - the process's environment, replaced once at start while it has one thread (`std::env::set_var` and
//!   `remove_var`, `unsafe` since Rust 2024), the number of its threads checked first with `proc_pidinfo`
//!   (`PROC_PIDTASKINFO`).
//!
//! - registering the helper of "Open With" with Launch Services and asking whether it knows it: `LSRegisterURL`,
//!   `LSCopyApplicationURLsForBundleIdentifier` (`CoreServices`, public API), `lsregister -u` to unregister
//!   (`integration`).
//!
//! - whether a browser runs, before it is started through Launch Services: `proc_listallpids` and `proc_pidpath`
//!   (`<libproc.h>`).
//!
//! Without `unsafe`: where the Chromium browsers keep their data and executables (`browsers`), starting a browser
//! (`launch`: one that is not running through Launch Services, `open -a … --args`; else a process group of its own
//! like git's) and telling the person (`notify`: through the companion's menu
//! bar program, whose application bundle posts the notification).

#![allow(unsafe_code)]

use std::ffi::{CString, c_char, c_int, c_void};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const SOL_LOCAL: c_int = 0;
const LOCAL_PEERCRED: c_int = 0x001;
const LOCAL_PEERPID: c_int = 0x002;
const LOCAL_PEERTOKEN: c_int = 0x006;
const PC_CASE_SENSITIVE: c_int = 11;
const PROC_PIDPATHINFO_MAXSIZE: usize = 4096;

/// `audit_token_t`: eight 32-bit words; word 5 is the pid, word 7 the pid version.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AuditToken {
    pub val: [u32; 8],
}

/// What the kernel says about the other end of a unix socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerCred {
    pub uid: u32,
    pub pid: i32,
    pub token: AuditToken,
}

fn getsockopt_into<T: Copy + Default>(stream: &UnixStream, option: c_int) -> io::Result<T> {
    let mut value = T::default();
    let mut len = libc::socklen_t::try_from(size_of::<T>())
        .map_err(|_| io::Error::other("option too large"))?;
    // SAFETY: `value` is a valid, writable `T` of `len` bytes for the duration of the call; the kernel writes at
    // most `len` bytes and reports how many in `len`, which is checked below.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            SOL_LOCAL,
            option,
            (&raw mut value).cast::<c_void>(),
            &raw mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if len as usize != size_of::<T>() {
        return Err(io::Error::other("short socket option"));
    }
    Ok(value)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XuCred {
    version: u32,
    uid: u32,
    ngroups: i16,
    groups: [u32; 16],
}

impl Default for XuCred {
    fn default() -> Self {
        Self {
            version: 0,
            uid: u32::MAX,
            ngroups: 0,
            groups: [0; 16],
        }
    }
}

/// The peer's user id, pid and audit token.
pub fn peer_cred(stream: &UnixStream) -> io::Result<PeerCred> {
    let cred: XuCred = getsockopt_into(stream, LOCAL_PEERCRED)?;
    let pid: i32 = getsockopt_into(stream, LOCAL_PEERPID)?;
    let token: AuditToken = getsockopt_into(stream, LOCAL_PEERTOKEN)?;
    Ok(PeerCred {
        uid: cred.uid,
        pid,
        token,
    })
}

type SandboxCheckByAuditToken =
    unsafe extern "C" fn(AuditToken, *const c_char, c_int, ...) -> c_int;

fn sandbox_check_fn() -> Option<SandboxCheckByAuditToken> {
    static FN: OnceLock<Option<usize>> = OnceLock::new();
    let addr = *FN.get_or_init(|| {
        let name = c"sandbox_check_by_audit_token";
        // SAFETY: `RTLD_DEFAULT` searches the loaded images; `name` is a valid NUL-terminated string.
        let ptr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
        (!ptr.is_null()).then_some(ptr as usize)
    });
    // SAFETY: the address is that of the exported function `sandbox_check_by_audit_token`, whose C signature is
    // `int (audit_token_t, const char *, enum sandbox_filter_type, ...)`.
    addr.map(|a| unsafe { std::mem::transmute::<usize, SandboxCheckByAuditToken>(a) })
}

/// Whether the process behind `token` runs in a sandbox (App Sandbox or a `sandbox-exec` profile). `None` when
/// the private function is missing or fails: the state "cannot tell".
pub fn sandboxed(token: AuditToken) -> Option<bool> {
    let check = sandbox_check_fn()?;
    // SAFETY: a null operation with filter type 0 (`SANDBOX_FILTER_NONE`) asks only whether the process is
    // sandboxed; no variadic arguments follow.
    let rc = unsafe { check(token, std::ptr::null(), 0) };
    match rc {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Whether sandbox detection is available on this system.
pub fn sandbox_detection_available() -> bool {
    sandbox_check_fn().is_some()
}

/// The executable of a running process.
pub fn process_path(pid: i32) -> Option<PathBuf> {
    let mut buf = vec![0u8; PROC_PIDPATHINFO_MAXSIZE];
    let size = u32::try_from(buf.len()).ok()?;
    // SAFETY: `buf` is writable for `size` bytes; `proc_pidpath` writes at most that many and returns the length.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast::<c_void>(), size) };
    let n = usize::try_from(n)
        .ok()
        .filter(|&n| n > 0 && n <= buf.len())?;
    buf.truncate(n);
    Some(PathBuf::from(
        <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(buf),
    ))
}

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in path"))
}

fn statfs(path: &Path) -> io::Result<libc::statfs> {
    let c = c_path(path)?;
    // SAFETY: `statfs` is plain data; zeroed is a valid value that the call overwrites.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is NUL-terminated and `st` is writable.
    let rc = unsafe { libc::statfs(c.as_ptr(), &raw mut st) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(st)
}

/// Whether `path` is on a local volume (`MNT_LOCAL`): file events (`FSEvents`), and so history, need one.
pub fn is_local_volume(path: &Path) -> io::Result<bool> {
    Ok(statfs(path)?.f_flags & (libc::MNT_LOCAL as u32) != 0)
}

/// The bytes free for this user on the volume of `path` (`f_bavail × f_bsize`).
pub fn free_bytes(path: &Path) -> io::Result<u64> {
    let st = statfs(path)?;
    Ok(st.f_bavail.saturating_mul(u64::from(st.f_bsize)))
}

/// Opens a file for reading without following a symlink in its last component (`O_NOFOLLOW`): a symlink there is
/// an error, never its target.
pub fn open_read_nofollow(path: &Path) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

/// Creates a new file for writing, never over anything that exists and never through a symlink in its last
/// component (`O_CREAT | O_EXCL | O_NOFOLLOW`), with the given permission bits (the process's umask still applies).
pub fn create_new_nofollow(path: &Path, mode: u32) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

/// Whether names on the volume of `path` are case-sensitive; `None` when the system cannot tell.
pub fn case_sensitive(path: &Path) -> Option<bool> {
    let c = c_path(path).ok()?;
    // SAFETY: `c` is NUL-terminated.
    let rc = unsafe { libc::pathconf(c.as_ptr(), PC_CASE_SENSITIVE) };
    match rc {
        0 => Some(false),
        r if r > 0 => Some(true),
        _ => None,
    }
}

/// Sets the file creation mask of the process (inherited by the server) and returns the previous one.
pub fn set_umask(mask: u16) -> u16 {
    // SAFETY: `umask` cannot fail.
    unsafe { libc::umask(libc::mode_t::from(mask)) }
}

/// Marks every descriptor above 2 close-on-exec: whatever the process inherited (from launchd, a terminal, a test
/// runner) is not passed on to the server or any other child. Called first thing at start.
pub fn close_inherited_on_exec() {
    // SAFETY: `getdtablesize` cannot fail.
    let max = unsafe { libc::getdtablesize() };
    for fd in 3..max.min(65_536) {
        devtab_fds::mark_close_on_exec(fd);
    }
}

/// Makes the child of `command` get only descriptors 0–2 (S19), however the supervisor's descriptors were made: in
/// the child, after fork and before exec, every descriptor above 2 is marked close-on-exec, so exec closes it.
///
/// Close-on-exec at creation is not enough on macOS: it has no `pipe2`, `accept4` or `SOCK_CLOEXEC`, so the
/// standard library and mio make a pipe, a socket or an accepted connection first and mark it a moment later. A
/// child that another thread starts in that moment (the supervisor has many: browser connections, the history jobs,
/// the server inside it) inherits the descriptor, and git passes it on to the hooks it runs. The child is one
/// thread with a copy of the table taken at fork, so this sweep misses nothing that thread might still be making.
/// Descriptors already close-on-exec stay so: the standard library's pipe that reports a failed exec still works.
///
/// The cost is a fork instead of `posix_spawn` and, in the child, one listing of its descriptors
/// (`proc_pidinfo(PROC_PIDLISTFDS)`) and one `fcntl` for each. The sweep itself is `devtab_fds`'s, the same one
/// `devtab-git` makes before it execs the server's git.
pub fn pass_only_standard_descriptors(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt as _;
    // SAFETY: the closure runs in the child between fork and exec, where the process has one thread and only
    // async-signal-safe calls may be made: it calls `getpid`, `proc_pidinfo` (one system call, `proc_info`, into a
    // buffer on its own stack; no lock, no allocation), `getdtablesize` (`getrlimit`) and `fcntl`.
    unsafe {
        command.pre_exec(|| {
            devtab_fds::mark_all_above_stderr_close_on_exec();
            Ok(())
        });
    }
}

/// The number of threads of this process, as the system counts them.
pub fn thread_count() -> Option<u32> {
    // SAFETY: `proc_taskinfo` is plain data; zeroed is a valid value that the call overwrites.
    let zeroed: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
    let info = pid_info(
        i32::try_from(std::process::id()).ok()?,
        libc::PROC_PIDTASKINFO,
        zeroed,
    )?;
    u32::try_from(info.pti_threadnum).ok()
}

/// The variables the system sets in every process for itself and that [`replace_environment`] keeps: CoreFoundation
/// puts the user's text encoding into the environment of each process that loads it, so a separate server process,
/// started with an empty environment, had it too and passed it on.
pub const SYSTEM_VARIABLES: &[&str] = &["__CF_USER_TEXT_ENCODING"];

/// Replaces this process's environment with `vars` and the system's own variables ([`SYSTEM_VARIABLES`]), nothing
/// else; returns `false` and changes nothing when the process has more than one thread (or the count is unknown).
/// `devtabd` calls it first thing in `main`: the server inside it reads the process's environment and passes it on to
/// every program it starts (D51).
pub fn replace_environment(vars: &[(&str, String)]) -> bool {
    if thread_count() != Some(1) {
        return false;
    }
    let names: Vec<std::ffi::OsString> = std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| !SYSTEM_VARIABLES.iter().any(|s| name.as_os_str() == *s))
        .collect();
    for name in names {
        // SAFETY: the process has one thread (checked above), so nothing else reads the environment meanwhile.
        unsafe { std::env::remove_var(name) };
    }
    for (name, value) in vars {
        // SAFETY: as above.
        unsafe { std::env::set_var(name, value) };
    }
    true
}

/// The real user id of this process.
pub fn uid() -> u32 {
    // SAFETY: `getuid` cannot fail.
    unsafe { libc::getuid() }
}

fn pid_info<T: Copy>(pid: i32, flavor: c_int, zeroed: T) -> Option<T> {
    let mut info = zeroed;
    let size = c_int::try_from(size_of::<T>()).ok()?;
    // SAFETY: `info` is a writable `T` of `size` bytes; `proc_pidinfo` writes at most `size` bytes and returns the
    // number written, which is checked to be the whole structure.
    let n = unsafe { libc::proc_pidinfo(pid, flavor, 0, (&raw mut info).cast::<c_void>(), size) };
    (n == size).then_some(info)
}

/// The current folder of a running process of this user.
pub fn process_cwd(pid: i32) -> Option<PathBuf> {
    // SAFETY: `proc_vnodepathinfo` is plain data; zeroed is a valid value that the call overwrites.
    let zeroed: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let info = pid_info(pid, libc::PROC_PIDVNODEPATHINFO, zeroed)?;
    let raw: Vec<u8> = info
        .pvi_cdir
        .vip_path
        .iter()
        .flatten()
        .map(|&c| c.cast_unsigned())
        .take_while(|&b| b != 0)
        .collect();
    if raw.is_empty() {
        return None;
    }
    Some(PathBuf::from(
        <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(raw),
    ))
}

/// Whether a running process of this user has a controlling terminal.
pub fn has_controlling_tty(pid: i32) -> Option<bool> {
    // SAFETY: `proc_bsdinfo` is plain data; zeroed is a valid value that the call overwrites.
    let zeroed: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let info = pid_info(pid, libc::PROC_PIDTBSDINFO, zeroed)?;
    // `NODEV` (all bits set) when there is none.
    Some(info.e_tdev != u32::MAX && info.e_tdev != 0)
}

/// The system's own bash, which reads no `ENV` when it starts as an interactive `bash`, not even in POSIX mode: Apple's
/// bash 3.2 reads the login files there, or else the `--rcfile`, in place of `ENV` (its `run_startup_files`).
pub const SYSTEM_BASH_WITHOUT_ENV: Option<&str> = Some("/bin/bash");

/// The login shell of this user in the user database.
pub fn user_shell() -> Option<PathBuf> {
    // SAFETY: `passwd` is plain data (pointers included); zeroed is a valid value that the call overwrites.
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    let mut buf = vec![0 as c_char; 16 * 1024];
    // SAFETY: `pwd`, `buf` (of the given length) and `result` are writable for the call; on success `result`
    // points to `pwd`, whose string pointers point into `buf`, which outlives their use below.
    let rc = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &raw mut pwd,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut result,
        )
    };
    if rc != 0 || result.is_null() || pwd.pw_shell.is_null() {
        return None;
    }
    // SAFETY: `pw_shell` is a NUL-terminated string inside `buf`, alive here.
    let shell = unsafe { std::ffi::CStr::from_ptr(pwd.pw_shell) };
    let path = PathBuf::from(std::ffi::OsStr::from_bytes(shell.to_bytes()));
    path.is_absolute().then_some(path)
}

/// Starts the child of `command` in a new process group of its own (its pid is the group's id), so that the
/// supervisor can stop it with everything it started; it gets only descriptors 0–2
/// ([`pass_only_standard_descriptors`]).
pub fn new_process_group(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt as _;
    command.process_group(0);
    pass_only_standard_descriptors(command);
}

/// Starts the child of `command` in a new session of its own (`setsid`): its pid is the session's and the process
/// group's id, as with [`new_process_group`], and it has no controlling terminal — nothing it starts (ssh, a
/// credential helper) can open `/dev/tty` and wait there for an answer nobody gives. It gets only descriptors 0–2
/// ([`pass_only_standard_descriptors`]).
pub fn new_session(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt as _;
    // SAFETY: the closure runs in the child between fork and exec and calls only `setsid`, which is
    // async-signal-safe, and reads `errno` on failure.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    pass_only_standard_descriptors(command);
}

/// Sends SIGKILL to a process group (one the supervisor started with its own group); `pgid` must be positive.
pub fn kill_group(pgid: i32) {
    if pgid > 1 {
        // SAFETY: `kill` with a negative pid signals the group; it only returns an error when there is none.
        unsafe { libc::kill(-pgid, libc::SIGKILL) };
    }
}

/// Sends SIGKILL to one process: a terminal session's program right after it was started, before it made its own
/// session (and group), which a signal to the group would miss.
pub fn kill_process(pid: i32) {
    if pid > 1 {
        // SAFETY: `kill` of one positive pid; it only returns an error when there is none.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
}

/// Sends SIGHUP to a process group: a terminal session's program and the one in front of it (the terminal hung up).
pub fn hangup_group(pgid: i32) {
    if pgid > 1 {
        // SAFETY: as in `kill_group`.
        unsafe { libc::kill(-pgid, libc::SIGHUP) };
    }
}

/// Sends SIGTERM to a process group the supervisor started: git removes its lock files when it gets it.
pub fn term_group(pgid: i32) {
    if pgid > 1 {
        // SAFETY: as in `kill_group`.
        unsafe { libc::kill(-pgid, libc::SIGTERM) };
    }
}

/// Whether any process of the group is still there (zombies of this process included until they are reaped).
pub fn group_alive(pgid: i32) -> bool {
    if pgid <= 1 {
        return false;
    }
    // SAFETY: signal 0 only checks whether the group exists and may be signalled.
    let rc = unsafe { libc::kill(-pgid, 0) };
    rc == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// The system's name in `welcome.platform`.
pub const PLATFORM: &str = "macos";

/// The Trash: none in this version (probe Д8 is open), see `sys::trash`.
pub fn trash() -> Option<std::sync::Arc<dyn super::Trash>> {
    None
}

/// The system's folders that never hold a project or a trusted folder (§5.2, §3.7). The rules that use them are in
/// `policy::roots` and `policy::locations`.
pub mod folders {
    /// Folders under the home folder that never hold a project, nor are trusted, nor anything inside them.
    pub const PRIVATE_IN_HOME: &[&str] = &["Library", ".ssh", ".gnupg", ".config", ".aws", ".kube"];
    /// Folders under the home folder that are never trusted themselves (they are synced, downloads land in them);
    /// a folder inside them can be.
    pub const SYNCED_IN_HOME: &[&str] = &["Desktop", "Documents", "Downloads"];
    /// System folders that never hold a project.
    pub const SYSTEM_WITHOUT_PROJECTS: &[&str] = &[
        "/System",
        "/usr",
        "/etc",
        "/private",
        "/bin",
        "/sbin",
        "/dev",
        "/Library",
        "/Applications",
    ];
    /// System folders that are never trusted, nor anything inside them (unless the home folder itself is inside
    /// one).
    pub const SYSTEM_NEVER_TRUSTED: &[&str] = &[
        "/System",
        "/usr",
        "/etc",
        "/private",
        "/var",
        "/tmp",
        "/bin",
        "/sbin",
        "/dev",
        "/opt",
        "/cores",
        "/Library",
        "/Applications",
    ];
    /// The folder of all the accounts' home folders.
    pub const HOMES: &str = "/Users";
    /// The folder where other volumes are mounted.
    pub const VOLUMES: &str = "/Volumes";
    /// The `PATH` of the companion's git and the hooks it runs when no environment was captured (§6.3).
    pub const DEFAULT_TOOL_PATH: &[&str] = &[
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ];
    /// The git the companion runs when the captured `PATH` holds none.
    pub const DEFAULT_GIT: &str = "/usr/bin/git";
    /// Secret places under the home folder (§4.2 of the opening of files): an open file inside one, or one of them,
    /// is read-only. Folders and files alike.
    pub const SECRET_IN_HOME: &[&str] = &[
        ".ssh",
        ".gnupg",
        ".aws",
        ".kube",
        ".azure",
        ".docker/config.json",
        ".config/gh",
        ".config/gcloud",
        "Library/Keychains",
        // The browsers' data folders.
        "Library/Application Support/Google",
        "Library/Application Support/Chromium",
        "Library/Application Support/BraveSoftware",
        "Library/Application Support/Microsoft Edge",
        "Library/Application Support/Vivaldi",
        "Library/Application Support/Arc",
        "Library/Application Support/Firefox",
        "Library/Safari",
        "Library/Containers/com.apple.Safari",
    ];
    /// Files under the home folder that run by themselves (a shell's start-up files, git's configuration): an open
    /// file that is one of them is marked `executes`.
    pub const EXECUTES_IN_HOME: &[&str] = &[
        ".zshrc",
        ".zshenv",
        ".zprofile",
        ".zlogin",
        ".zlogout",
        ".bashrc",
        ".bash_profile",
        ".bash_login",
        ".bash_logout",
        ".profile",
        ".gitconfig",
        ".config/git/config",
    ];
    /// Folders under the home folder whose files run by themselves (launch agents, autostart entries, user units,
    /// the fish configuration): an open file inside one is marked `executes`.
    pub const EXECUTES_FOLDERS_IN_HOME: &[&str] = &[
        "Library/LaunchAgents",
        ".config/fish",
        ".config/autostart",
        ".config/systemd/user",
    ];
}

/// Where the Chromium browsers keep their data folders and executables. Every answer is built from the roots it is
/// given, so tests use fake trees; nothing here looks at the system by itself.
pub mod browsers {
    use devtab_companion_api::admin::BrowserKind;
    use std::path::{Path, PathBuf};

    /// How the profile folders are found: by name only, in every browser alike. Since macOS 27 the data folder of a
    /// protected browser (Chrome, Edge and Brave among others, by a list Apple updates between system updates) can be neither
    /// listed nor read by another program, only looked up by an exact path (D68).
    pub const PROFILE_SEARCH: crate::sys::ProfileSearch = crate::sys::ProfileSearch::ByName;
    /// Who keeps a data folder closed, as a sentence names it.
    pub const CLOSED_BY: &str = devtab_companion_api::platform::DATA_CLOSED_BY;

    /// A browser's data folder (the one holding `Local State` and the profile folders), relative to the home folder.
    pub fn data_in_home(kind: BrowserKind) -> &'static str {
        match kind {
            BrowserKind::Chrome => "Library/Application Support/Google/Chrome",
            BrowserKind::Edge => "Library/Application Support/Microsoft Edge",
            BrowserKind::Brave => "Library/Application Support/BraveSoftware/Brave-Browser",
            BrowserKind::Vivaldi => "Library/Application Support/Vivaldi",
            BrowserKind::Chromium => "Library/Application Support/Chromium",
            BrowserKind::Firefox => devtab_companion_api::platform::FIREFOX_DATA_IN_HOME[0],
        }
    }

    /// The executable inside the browser's application bundle, relative to an applications folder.
    pub fn executable_in_apps(kind: BrowserKind) -> &'static str {
        match kind {
            BrowserKind::Chrome => "Google Chrome.app/Contents/MacOS/Google Chrome",
            BrowserKind::Edge => "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            BrowserKind::Brave => "Brave Browser.app/Contents/MacOS/Brave Browser",
            BrowserKind::Vivaldi => "Vivaldi.app/Contents/MacOS/Vivaldi",
            BrowserKind::Chromium => "Chromium.app/Contents/MacOS/Chromium",
            BrowserKind::Firefox => "Firefox.app/Contents/MacOS/firefox",
        }
    }

    /// The bundle identifier of a browser's application: what the helper of "Open With" yields its activation to
    /// (data shared with the menu bar program: `platform::browser_bundle_id`).
    pub fn bundle_id(kind: BrowserKind) -> &'static str {
        devtab_companion_api::platform::browser_bundle_id(kind)
    }

    /// The applications folders searched for a browser, for the home folder `home`: `/Applications`, then
    /// `~/Applications`. A debug build (the tests, the development passes) takes them from `DEVTAB_APPLICATIONS`
    /// (folders separated by `:`) when it is set, so that it never looks at the machine's own.
    pub fn applications(home: &Path) -> Vec<PathBuf> {
        if cfg!(debug_assertions)
            && let Some(list) = crate::env::inherited::var_os("DEVTAB_APPLICATIONS")
        {
            return std::env::split_paths(&list)
                .filter(|p| p.is_absolute())
                .collect();
        }
        vec![PathBuf::from("/Applications"), home.join("Applications")]
    }
}

/// Starts a browser executable with `args`, each one argument (no shell), with no stdin, stdout or stderr and `/` as
/// its folder.
///
/// A browser that is not running is started through Launch Services — `open -a <its application bundle> --args
/// <args>` — so that the system takes it for an application started on its own: it answers for itself to the
/// system's privacy checks of its whole session (camera, microphone, the Downloads folder), not the supervisor that
/// asked for it, which as a bare executable would be refused them without a question (D68). Launch Services passes
/// the arguments only to an application it starts, so a running browser — and an executable outside an application
/// bundle — gets the command line directly, in a process group of its own, which the supervisor does not wait for (a
/// thread reaps it): the started process hands the command line to the running browser and exits at once.
///
/// Only a release build asks Launch Services; a debug build (the tests, the development passes) starts the
/// executable directly unless `DEVTAB_OPENER` names a stand-in for `open`, so that no test registers a fake
/// application with the system.
pub fn launch(exe: &Path, args: &[String]) -> io::Result<u32> {
    match launch_plan(exe, opener(), || running(exe)) {
        Launch::Direct => launch_direct(exe, args),
        Launch::Services { opener, bundle } => {
            let mut command = std::process::Command::new(&opener);
            let mut child = crate::env::inherited::restore(&mut command)
                .args(open_arguments(&bundle, args))
                .current_dir("/")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()?;
            let pid = child.id();
            // `open` returns once Launch Services started the application (or could not).
            let status = child.wait()?;
            if status.success() {
                Ok(pid)
            } else {
                Err(io::Error::other(format!(
                    "Launch Services did not start the browser ({status})"
                )))
            }
        }
    }
}

/// How [`launch`] starts a browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Launch {
    /// The executable itself, as on the other systems.
    Direct,
    /// `<opener> -a <bundle> --args …`.
    Services { opener: PathBuf, bundle: PathBuf },
}

/// Through Launch Services when there is an opener, the executable is inside an application bundle and that
/// browser is not running (`running` is asked last: it walks the process list).
pub(crate) fn launch_plan(
    exe: &Path,
    opener: Option<PathBuf>,
    running: impl FnOnce() -> bool,
) -> Launch {
    let Some(opener) = opener else {
        return Launch::Direct;
    };
    let Some(bundle) = bundle_of(exe) else {
        return Launch::Direct;
    };
    if running() {
        return Launch::Direct;
    }
    Launch::Services { opener, bundle }
}

/// The arguments of `open`: the application bundle and, after `--args`, the browser's own arguments, each one
/// argument.
pub(crate) fn open_arguments(bundle: &Path, args: &[String]) -> Vec<std::ffi::OsString> {
    let mut out: Vec<std::ffi::OsString> = vec!["-a".into(), bundle.into(), "--args".into()];
    out.extend(args.iter().map(Into::into));
    out
}

/// The application bundle an executable is the main program of: `<name>.app/Contents/MacOS/<executable>`.
pub(crate) fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension()? == "app"
        && exe.file_name().is_some())
    .then(|| bundle.to_path_buf())
}

/// `open`, which asks Launch Services: `/usr/bin/open` in a release build; in a debug build only the stand-in
/// `DEVTAB_OPENER` names (an absolute path), else none.
fn opener() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        return crate::env::inherited::var_os("DEVTAB_OPENER")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
    }
    Some(PathBuf::from("/usr/bin/open"))
}

/// Whether a process of this machine runs `exe` (compared by canonical path): `proc_listallpids`, then
/// `proc_pidpath` of each. A process whose path cannot be read (another user's) does not count.
pub(crate) fn running(exe: &Path) -> bool {
    let Ok(exe) = devtab_companion_api::platform::canonicalize(exe) else {
        return false;
    };
    all_pids().into_iter().any(|pid| {
        process_path(pid).is_some_and(|p| {
            p == exe
                || (p.file_name() == exe.file_name()
                    && devtab_companion_api::platform::canonicalize(&p).is_ok_and(|p| p == exe))
        })
    })
}

/// Every process id of the machine, as `proc_listallpids` gives them (a process started meanwhile may be missing).
fn all_pids() -> Vec<i32> {
    // SAFETY: a null buffer of size 0 asks only for the number of processes.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    // Room for the processes started since.
    let mut pids = vec![0i32; count + 64];
    let Ok(bytes) = c_int::try_from(pids.len() * std::mem::size_of::<i32>()) else {
        return Vec::new();
    };
    // SAFETY: `pids` is writable for `bytes` bytes; the call writes at most that many and returns how many ids.
    let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast::<c_void>(), bytes) };
    let Ok(n) = usize::try_from(n) else {
        return Vec::new();
    };
    pids.truncate(n.min(pids.len()));
    pids.retain(|&p| p > 0);
    pids
}

/// The executable itself, in a process group of its own; not waited for (a thread reaps it).
fn launch_direct(exe: &Path, args: &[String]) -> io::Result<u32> {
    let mut command = std::process::Command::new(exe);
    new_process_group(&mut command);
    let mut child = crate::env::inherited::restore(&mut command)
        .args(args)
        .current_dir("/")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let pid = child.id();
    let _ = std::thread::Builder::new()
        .name("browser-reaper".into())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(pid)
}

/// `open`, which asks Launch Services, for what the person clicked in a terminal's output: the debug build's stand-in
/// `variable` names, else `/usr/bin/open`.
fn services_opener(variable: &str) -> PathBuf {
    super::stand_in(variable).unwrap_or_else(|| PathBuf::from("/usr/bin/open"))
}

/// Runs `open` (or its stand-in) as [`launch`] asks Launch Services: the environment `devtabd` was started with, `/`
/// as its folder, no stdin, stdout or stderr, each argument one argument (no shell); waits only for `open` itself,
/// which returns once Launch Services started what it asked for (or could not): a code other than 0 is a failure.
fn run_open(program: &Path, args: &[&std::ffi::OsStr]) -> Result<(), super::Unavailable> {
    let mut command = std::process::Command::new(program);
    let status = crate::env::inherited::restore(&mut command)
        .args(args)
        .current_dir("/")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|_| super::Unavailable::Failed)?;
    if status.success() {
        Ok(())
    } else {
        Err(super::Unavailable::Failed)
    }
}

/// Whether Finder shows `path` selected in its folder (`open -R`) rather than opening it (`open <folder>`): a file,
/// and a folder with a name extension — it may be a package (`.app`, `.xcodeproj`, `.bundle`), which `open` would
/// start or hand to its program, while Finder only selects it.
pub(crate) fn reveal_selects(path: &Path, folder: bool) -> bool {
    !folder || path.extension().is_some()
}

/// Shows `path` (canonical, existing) in Finder: `open -R <path>` (selected in its folder), or `open <folder>` for a
/// plain folder.
pub fn reveal(path: &Path) -> Result<(), super::Unavailable> {
    let folder = std::fs::metadata(path).is_ok_and(|m| m.is_dir());
    let program = services_opener("DEVTAB_REVEALER");
    if reveal_selects(path, folder) {
        run_open(&program, &[std::ffi::OsStr::new("-R"), path.as_os_str()])
    } else {
        run_open(&program, &[path.as_os_str()])
    }
}

/// Opens an `http` or `https` address (checked by the caller) in the default browser: `open <address>` — Launch
/// Services gives it to the default handler of its scheme; no browser or profile is chosen here.
pub fn open_address(url: &str) -> Result<(), super::Unavailable> {
    run_open(
        &services_opener("DEVTAB_URL_OPENER"),
        &[std::ffi::OsStr::new(url)],
    )
}

/// Hands a file (canonical, existing) to the default program for its type: `open <file>`. What runs is Launch
/// Services' choice.
pub fn open_file(path: &Path) -> Result<(), super::Unavailable> {
    run_open(&services_opener("DEVTAB_FILE_OPENER"), &[path.as_os_str()])
}

/// The system's entry "Open With": the helper's application bundle, where `devtab integrate on open-with` puts it,
/// and the registrar that tells Launch Services about it. Every path is built from the roots given; nothing here
/// looks at the system by itself but [`LaunchServices`], which tests never use.
pub mod integration {

    use std::ffi::c_void;
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    /// The helper's bundle of "Open With": its folder name, its bundle identifier and the executable inside it.
    pub const OPEN_WITH_ITEM: &str = "DevTab.Dev Open.app";
    pub const OPEN_WITH_ID: &str = "dev.devtab.open";
    pub const HELPER_IN_ITEM: &str = "Contents/MacOS/devtab-open";
    /// The helper's bundle of links: the same executable, declaring only the URL scheme (research of "Open With",
    /// §2.1: one bundle per entry, so that each is turned on and off on its own).
    pub const LINK_ITEM: &str = "DevTab.Dev Link.app";
    pub const LINK_ID: &str = "dev.devtab.link";
    /// Where `on` puts it, relative to the home folder: a folder of its own in `~/Applications`, where Launch
    /// Services sees an application without being told (research of "Open With", §2.1; the owner's probe Н1 may move
    /// it inside the companion's own bundle).
    pub const PLACE_IN_HOME: &str = "Applications/DevTab.Dev";
    /// The folder next to `devtabd` that holds the assembled helper: its name ends in `.noindex`, which Spotlight
    /// does not index, so that the system does not find the helper there by itself and list it in Open With before
    /// `devtab integrate on`.
    pub const ASSEMBLED_IN: &str = "helpers.noindex";
    /// Whether `devtab init` copies a placed helper again when it is not the build next to `devtabd`: yes. The bundle
    /// is compared file by file (every build calls itself 0.1.0 in its `Info.plist`); the copy keeps the linker's
    /// signature of its executable, and registering it again (`LSRegisterURL` with `update`) has Launch Services read
    /// the new bundle at the same path.
    pub const COPIED_AGAIN_BY_INIT: bool = true;
    /// What the registrar writes into a placed item: nothing here.
    pub const REGISTRAR_NOTES: &[&str] = &[];

    /// The bundle identifier an application bundle declares (`CFBundleIdentifier` of its `Contents/Info.plist`, an
    /// XML property list), read without following a symlink; `None` when there is none or the folder is a symlink.
    pub fn item_id(item: &Path) -> Option<String> {
        if !std::fs::symlink_metadata(item).is_ok_and(|m| m.file_type().is_dir()) {
            return None;
        }
        let plist = item.join("Contents/Info.plist");
        if !std::fs::symlink_metadata(&plist)
            .is_ok_and(|m| m.file_type().is_file() && m.len() < 1 << 20)
        {
            return None;
        }
        let text = std::fs::read_to_string(plist).ok()?;
        let after = text.split("<key>CFBundleIdentifier</key>").nth(1)?;
        let value = after.trim_start().strip_prefix("<string>")?;
        Some(value.split("</string>").next()?.trim().to_owned())
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: *const c_void,
            buffer: *const u8,
            length: isize,
            is_directory: u8,
        ) -> *const c_void;
        fn CFURLGetFileSystemRepresentation(
            url: *const c_void,
            resolve: u8,
            buffer: *mut u8,
            max: isize,
        ) -> u8;
        fn CFStringCreateWithBytes(
            allocator: *const c_void,
            bytes: *const u8,
            length: isize,
            encoding: u32,
            external: u8,
        ) -> *const c_void;
        fn CFStringGetCString(
            string: *const c_void,
            buffer: *mut u8,
            size: isize,
            encoding: u32,
        ) -> u8;
        fn CFArrayGetCount(array: *const c_void) -> isize;
        fn CFArrayGetValueAtIndex(array: *const c_void, index: isize) -> *const c_void;
        fn CFRelease(object: *const c_void);
    }

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn LSRegisterURL(url: *const c_void, update: u8) -> i32;
        fn LSCopyApplicationURLsForBundleIdentifier(
            id: *const c_void,
            error: *mut *const c_void,
        ) -> *const c_void;
        fn LSCopyAllHandlersForURLScheme(scheme: *const c_void) -> *const c_void;
    }

    const UTF8: u32 = 0x0800_0100;
    const LSREGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

    /// A Core Foundation object owned here, released when dropped.
    struct Owned(*const c_void);

    impl Drop for Owned {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: the pointer came from a Core Foundation "Create" or "Copy" function and is released once.
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn url_of(path: &Path) -> io::Result<Owned> {
        let bytes = path.as_os_str().as_bytes();
        let len = isize::try_from(bytes.len()).map_err(|_| io::Error::other("path too long"))?;
        // SAFETY: `bytes` is valid for `len` bytes during the call; a null allocator is the default one.
        let url = unsafe {
            CFURLCreateFromFileSystemRepresentation(std::ptr::null(), bytes.as_ptr(), len, 1)
        };
        if url.is_null() {
            return Err(io::Error::other("the path cannot be a URL"));
        }
        Ok(Owned(url))
    }

    fn path_of(url: *const c_void) -> Option<PathBuf> {
        let mut buf = vec![0u8; 4096];
        let max = isize::try_from(buf.len()).ok()?;
        // SAFETY: `url` is a valid CFURL for the duration of the call (owned by the array that holds it); `buf` is
        // writable for `max` bytes and receives a NUL-terminated path.
        let ok = unsafe { CFURLGetFileSystemRepresentation(url, 1, buf.as_mut_ptr(), max) };
        if ok == 0 {
            return None;
        }
        let end = buf.iter().position(|&b| b == 0)?;
        buf.truncate(end);
        Some(PathBuf::from(
            <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(buf),
        ))
    }

    /// Launch Services: `LSRegisterURL` to register, the `lsregister -u` tool to unregister (there is no public
    /// call for it), `LSCopyApplicationURLsForBundleIdentifier` (with the identifier the bundle's `Info.plist`
    /// declares) to see whether the system knows the bundle, `LSCopyAllHandlersForURLScheme` to list every
    /// application claiming the companion's scheme. Only a release build uses it
    /// (`crate::integration::RealIntegration`); no test, and no development pass, ever does.
    pub struct LaunchServices;

    impl super::super::Registrar for LaunchServices {
        fn register(&self, item: &Path) -> io::Result<()> {
            let url = url_of(item)?;
            // SAFETY: `url.0` is a valid CFURL; `update` = true asks to register even a bundle seen before.
            let status = unsafe { LSRegisterURL(url.0, 1) };
            if status == 0 {
                Ok(())
            } else {
                Err(io::Error::other(format!(
                    "Launch Services refused it (status {status})"
                )))
            }
        }

        fn unregister(&self, item: &Path) -> io::Result<()> {
            let mut command = std::process::Command::new(LSREGISTER);
            super::pass_only_standard_descriptors(&mut command);
            let status = crate::env::inherited::restore(&mut command)
                .arg("-u")
                .arg(item)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()?;
            if status.success() {
                Ok(())
            } else {
                Err(io::Error::other(format!(
                    "lsregister -u ended with {status}"
                )))
            }
        }

        fn known(&self, item: &Path) -> Option<bool> {
            let string = cf_string(&item_id(item)?)?;
            let mut error: *const c_void = std::ptr::null();
            // SAFETY: `string.0` is a valid CFString; `error` receives an owned CFError or stays null.
            let urls = Owned(unsafe {
                LSCopyApplicationURLsForBundleIdentifier(string.0, &raw mut error)
            });
            let _error = Owned(error);
            if urls.0.is_null() {
                return Some(false);
            }
            let want = std::fs::canonicalize(item).ok()?;
            // SAFETY: `urls.0` is a valid CFArray of CFURLs owned here.
            let count = unsafe { CFArrayGetCount(urls.0) };
            Some((0..count).any(|i| {
                // SAFETY: `i` is within the array's bounds; the value is borrowed from the array.
                let url = unsafe { CFArrayGetValueAtIndex(urls.0, i) };
                path_of(url)
                    .and_then(|p| std::fs::canonicalize(p).ok())
                    .is_some_and(|p| p == want)
            }))
        }

        fn scheme_handlers(&self, scheme: &str) -> Option<Vec<String>> {
            let string = cf_string(scheme)?;
            // SAFETY: `string.0` is a valid CFString; the answer is an owned CFArray of CFStrings, or null.
            let ids = Owned(unsafe { LSCopyAllHandlersForURLScheme(string.0) });
            if ids.0.is_null() {
                return Some(Vec::new());
            }
            // SAFETY: `ids.0` is a valid CFArray owned here.
            let count = unsafe { CFArrayGetCount(ids.0) };
            Some(
                (0..count)
                    .filter_map(|i| {
                        // SAFETY: `i` is within the array's bounds; the value is borrowed from the array.
                        string_of(unsafe { CFArrayGetValueAtIndex(ids.0, i) })
                    })
                    .collect(),
            )
        }
    }

    /// A `CFString` of `text`, owned.
    fn cf_string(text: &str) -> Option<Owned> {
        let bytes = text.as_bytes();
        // SAFETY: `bytes` is valid UTF-8 for its length during the call; a null allocator is the default one.
        let string = Owned(unsafe {
            CFStringCreateWithBytes(
                std::ptr::null(),
                bytes.as_ptr(),
                isize::try_from(bytes.len()).ok()?,
                UTF8,
                0,
            )
        });
        (!string.0.is_null()).then_some(string)
    }

    /// The text of a borrowed `CFString` (at most 1 KiB, which a bundle identifier never reaches).
    fn string_of(string: *const c_void) -> Option<String> {
        if string.is_null() {
            return None;
        }
        let mut buf = vec![0u8; 1024];
        let max = isize::try_from(buf.len()).ok()?;
        // SAFETY: `string` is a valid CFString for the duration of the call; `buf` is writable for `max` bytes and
        // receives a NUL-terminated string.
        let ok = unsafe { CFStringGetCString(string, buf.as_mut_ptr(), max, UTF8) };
        if ok == 0 {
            return None;
        }
        let end = buf.iter().position(|&b| b == 0)?;
        buf.truncate(end);
        String::from_utf8(buf).ok()
    }

    /// The system's registrar.
    pub fn registrar() -> std::sync::Arc<dyn super::super::Registrar> {
        std::sync::Arc::new(LaunchServices)
    }

    /// The executables of the helper's bundle `item`.
    pub fn helper_in(item: &Path) -> PathBuf {
        item.join(HELPER_IN_ITEM)
    }
}

/// The messages for the person the menu bar program has not taken yet, and when it last asked.
struct Mailbox {
    waiting: Vec<(std::time::Instant, String, String)>,
    asked: Option<std::time::Instant>,
}

static MAILBOX: std::sync::Mutex<Mailbox> = std::sync::Mutex::new(Mailbox {
    waiting: Vec::new(),
    asked: None,
});

/// The menu bar program counts as there when it asked this recently (it asks every three seconds).
const LISTENING: std::time::Duration = std::time::Duration::from_secs(10);
/// A message not taken in this long is dropped: told late, it would be about something long over.
const KEPT: std::time::Duration = std::time::Duration::from_secs(120);
/// At most this many messages wait.
const MAX_WAITING: usize = 20;

fn mailbox() -> std::sync::MutexGuard<'static, Mailbox> {
    MAILBOX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Tells the person something outside the terminal. On macOS a notification comes from an application bundle, and
/// the supervisor is a bare executable: the message waits here for the companion's menu bar program
/// (`DevTab.Dev Companion.app`), which takes it with the request `menu-bar` every few seconds and posts it with
/// `UNUserNotificationCenter` under the bundle's name and icon. Returns whether it will be shown: the menu bar
/// program asked within the last ten seconds. Otherwise the message still waits two minutes (the last 20), for a
/// menu bar program that starts meanwhile.
pub fn notify(title: &str, body: &str) -> bool {
    let now = std::time::Instant::now();
    let mut m = mailbox();
    m.waiting.push((now, title.to_owned(), body.to_owned()));
    let over = m.waiting.len().saturating_sub(MAX_WAITING);
    m.waiting.drain(..over);
    m.asked
        .is_some_and(|asked| now.saturating_duration_since(asked) <= LISTENING)
}

/// The messages waiting for the menu bar program, oldest first, taken: each is given once. Notes that the menu bar
/// program asked.
pub fn take_notifications() -> Vec<(String, String)> {
    let now = std::time::Instant::now();
    let mut m = mailbox();
    m.asked = Some(now);
    std::mem::take(&mut m.waiting)
        .into_iter()
        .filter(|(at, _, _)| now.saturating_duration_since(*at) <= KEPT)
        .map(|(_, title, body)| (title, body))
        .collect()
}

/// The messages waiting for the menu bar program, oldest first, left in place.
pub fn recorded_notifications() -> Vec<(String, String)> {
    mailbox()
        .waiting
        .iter()
        .map(|(_, title, body)| (title.clone(), body.clone()))
        .collect()
}

/// A pipe neither end of which is close-on-exec, as a pipe or socket another thread has just made is for a moment
/// on macOS: what the tests of [`pass_only_standard_descriptors`] hold while they start a child.
#[cfg(test)]
pub fn inheritable_pipe() -> (std::os::fd::OwnedFd, std::os::fd::OwnedFd) {
    use std::os::fd::FromRawFd as _;
    let mut fds: [c_int; 2] = [-1; 2];
    // SAFETY: `fds` is two writable ints; `pipe` fills both on success.
    let rc = unsafe { libc::pipe(fds.as_mut_ptr()) };
    assert_eq!(rc, 0, "pipe: {}", io::Error::last_os_error());
    // SAFETY: both are open descriptors just made, owned by nothing else.
    unsafe {
        (
            std::os::fd::OwnedFd::from_raw_fd(fds[0]),
            std::os::fd::OwnedFd::from_raw_fd(fds[1]),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browsers_are_found_only_under_the_roots_given() {
        use devtab_companion_api::admin::BrowserKind;
        let home = Path::new("/h/someone");
        assert_eq!(
            home.join(browsers::data_in_home(BrowserKind::Chrome)),
            Path::new("/h/someone/Library/Application Support/Google/Chrome")
        );
        for kind in BrowserKind::CHROMIUM
            .into_iter()
            .chain([BrowserKind::Firefox])
        {
            assert!(browsers::data_in_home(kind).starts_with("Library/Application Support/"));
            assert!(
                browsers::executable_in_apps(kind).contains(".app/Contents/MacOS/"),
                "{kind:?}"
            );
            assert!(devtab_companion_api::open::valid_bundle_id(
                browsers::bundle_id(kind)
            ));
        }
    }

    #[test]
    fn a_bundle_s_identifier_is_read_from_its_info_plist_never_through_a_symlink() {
        let dir = std::env::temp_dir().join(format!("devtabd-item-{}", std::process::id()));
        let item = dir.join(integration::OPEN_WITH_ITEM);
        std::fs::create_dir_all(item.join("Contents")).unwrap();
        std::fs::write(
            item.join("Contents/Info.plist"),
            "<plist><dict>\n\t<key>CFBundleIdentifier</key>\n\t<string>dev.devtab.open</string>\n</dict></plist>",
        )
        .unwrap();
        assert_eq!(
            integration::item_id(&item).as_deref(),
            Some(integration::OPEN_WITH_ID)
        );
        std::os::unix::fs::symlink(&item, dir.join("link.app")).unwrap();
        assert_eq!(integration::item_id(&dir.join("link.app")), None);
        assert_eq!(integration::item_id(&dir.join("missing.app")), None);
        assert!(
            integration::helper_in(&item)
                .ends_with("DevTab.Dev Open.app/Contents/MacOS/devtab-open")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // One test for the whole mailbox: it belongs to the process, and tests run on threads of one process.
    #[test]
    fn notify_waits_for_the_menu_bar_program_which_takes_each_message_once() {
        let _ = take_notifications();
        mailbox().asked = None;
        // Nobody asked yet: kept, not shown.
        assert!(!notify("DevTab.Dev", "a test message"));
        assert!(
            recorded_notifications()
                .iter()
                .any(|(_, b)| b == "a test message")
        );
        let taken = take_notifications();
        assert!(
            taken
                .iter()
                .any(|(t, b)| t == "DevTab.Dev" && b == "a test message")
        );
        assert!(take_notifications().is_empty());
        // The menu bar program asked just now: shown.
        assert!(notify("DevTab.Dev", "a second message"));
        // Too old to tell, or too many: dropped.
        mailbox().waiting[0].0 = std::time::Instant::now()
            .checked_sub(KEPT + std::time::Duration::from_secs(1))
            .unwrap();
        assert!(take_notifications().is_empty());
        for n in 0..MAX_WAITING + 5 {
            notify("DevTab.Dev", &format!("message {n}"));
        }
        let kept = take_notifications();
        assert_eq!(kept.len(), MAX_WAITING);
        assert_eq!(kept[0].1, "message 5");
    }

    #[test]
    fn free_space_and_reading_without_following_a_symlink() {
        assert!(free_bytes(&std::env::temp_dir()).unwrap() > 0);
        let dir = std::env::temp_dir().join(format!("devtabd-sys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("f"), b"x").unwrap();
        std::os::unix::fs::symlink(dir.join("f"), dir.join("l")).unwrap();
        assert!(open_read_nofollow(&dir.join("f")).is_ok());
        assert!(open_read_nofollow(&dir.join("l")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_socket_pair_reports_this_process() {
        let (a, _b) = UnixStream::pair().unwrap();
        let cred = peer_cred(&a).unwrap();
        assert_eq!(cred.uid, uid());
        assert_eq!(cred.pid, i32::try_from(std::process::id()).unwrap());
        assert_eq!(cred.token.val[5], std::process::id());
        let exe = process_path(cred.pid).unwrap();
        assert_eq!(
            exe.canonicalize().unwrap(),
            std::env::current_exe().unwrap().canonicalize().unwrap()
        );
    }

    #[test]
    fn the_test_process_is_not_sandboxed() {
        let (a, _b) = UnixStream::pair().unwrap();
        let cred = peer_cred(&a).unwrap();
        // The tests run outside any sandbox; where the private function is missing the answer is "cannot tell".
        assert_ne!(sandboxed(cred.token), Some(true));
    }

    #[test]
    fn the_current_folder_and_the_terminal_of_a_process() {
        let me = i32::try_from(std::process::id()).unwrap();
        let cwd = process_cwd(me).unwrap();
        assert_eq!(
            cwd.canonicalize().unwrap(),
            std::env::current_dir().unwrap().canonicalize().unwrap()
        );
        assert!(has_controlling_tty(me).is_some());
        assert!(process_cwd(-5).is_none());
        assert!(user_shell().is_none_or(|s| s.is_absolute()));
    }

    #[test]
    fn a_browser_not_running_is_started_through_launch_services_with_its_arguments_after_args() {
        let exe = Path::new("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
        let open = PathBuf::from("/usr/bin/open");
        assert_eq!(
            bundle_of(exe).as_deref(),
            Some(Path::new("/Applications/Google Chrome.app"))
        );
        assert_eq!(
            launch_plan(exe, Some(open.clone()), || false),
            Launch::Services {
                opener: open.clone(),
                bundle: PathBuf::from("/Applications/Google Chrome.app"),
            }
        );
        // Running: Launch Services would only bring it to the front and drop the arguments.
        assert_eq!(
            launch_plan(exe, Some(open.clone()), || true),
            Launch::Direct
        );
        // No opener (a debug build without the stand-in): the process list is not even walked.
        assert_eq!(
            launch_plan(exe, None, || panic!("asked whether it runs")),
            Launch::Direct
        );
        // An executable outside an application bundle.
        for outside in [
            "/opt/chromium/chrome",
            "/Applications/Chromium/Contents/MacOS/Chromium",
            "/Applications/Chromium.app/Contents/Chromium",
            "/Applications/Chromium.app/MacOS/Chromium",
        ] {
            assert_eq!(bundle_of(Path::new(outside)), None, "{outside}");
            assert_eq!(
                launch_plan(Path::new(outside), Some(open.clone()), || false),
                Launch::Direct,
                "{outside}"
            );
        }
        // The browser's arguments follow `--args`, each one argument, whatever they hold.
        let args = vec![
            "--profile-directory=Profile 6".to_owned(),
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/src/app/index.html".to_owned(),
        ];
        assert_eq!(
            open_arguments(Path::new("/Applications/Google Chrome.app"), &args),
            vec![
                std::ffi::OsString::from("-a"),
                "/Applications/Google Chrome.app".into(),
                "--args".into(),
                "--profile-directory=Profile 6".into(),
                "chrome-extension://abcdefghijklmnopabcdefghijklmnop/src/app/index.html".into(),
            ]
        );
    }

    #[test]
    fn this_test_s_own_executable_runs_and_a_file_nobody_runs_does_not() {
        assert!(running(&std::env::current_exe().unwrap()));
        let dir = std::env::temp_dir().join(format!("devtabd-running-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("browser"), b"#!/bin/sh\n").unwrap();
        assert!(!running(&dir.join("browser")));
        assert!(!running(&dir.join("missing")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn volume_queries_answer_for_the_temporary_directory() {
        assert!(is_local_volume(&std::env::temp_dir()).unwrap());
        assert!(case_sensitive(&std::env::temp_dir()).is_some());
    }

    #[test]
    fn finder_selects_a_file_and_a_package_and_opens_a_plain_folder() {
        assert!(reveal_selects(Path::new("/w/notes.txt"), false));
        assert!(reveal_selects(Path::new("/w/Tool.app"), true));
        assert!(reveal_selects(Path::new("/w/App.xcodeproj"), true));
        assert!(!reveal_selects(Path::new("/w/build"), true));
    }
}
